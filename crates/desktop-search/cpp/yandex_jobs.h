// The Yandex picture jobs: a request for a result's picture (the grid's, or a preview's original) is held by its job while
// the result's file is still coming in, not by a pool thread. The provider's threads only decode.
//
// A job's life: the provider queues a fresh job (`YandexQueue::resume`); a pool thread takes the newest queued job and hands
// it to the loader, which is Rust's answer (`load_yandex`). If the picture is in, the answer is delivered and the job ends.
// Otherwise Rust keeps the job in a waiter, and the waiter gives it back (`resume`) when the result settles, the images
// stop, or the scheduler fails, and the job runs again. Exactly one holder has a job at any time, so each request is
// delivered exactly once, and nothing is shared with a map of parked jobs.
//
// This header has no Rust and no Quick: the queue and the job are tested on their own (tests/qml_host/tst_yandex_jobs.cpp).
#pragma once

#include <QtCore/QMutex>
#include <QtCore/QMutexLocker>
#include <QtCore/QRunnable>
#include <QtCore/QString>
#include <QtCore/QThreadPool>
#include <QtGui/QImage>

#include <atomic>
#include <functional>
#include <memory>
#include <vector>

namespace pg {

class YandexQueue;

// What a job and its response share: the sink that delivers the picture to the response (empty once the response is gone),
// and whether the request was cancelled. The sink is called under `mutex`, and it only queues the delivery.
struct YandexLink {
    QMutex mutex;
    std::function<void(QImage)> sink;
    std::atomic<bool> cancelled{false};
};

// A request's job. It has one holder at a time: the queue, the pool thread that runs it, or a waiter in Rust.
class YandexJob {
public:
    YandexJob(QString id, std::shared_ptr<YandexLink> link, std::shared_ptr<YandexQueue> queue)
        : m_id(std::move(id)), m_link(std::move(link)), m_queue(std::move(queue)) {}

    const QString& id() const { return m_id; }
    bool cancelled() const { return m_link->cancelled.load(); }
    const std::shared_ptr<YandexQueue>& queue() const { return m_queue; }

    // Delivers the picture to the response, if it is still there.
    void deliver(QImage image) const {
        QMutexLocker lock(&m_link->mutex);
        if (m_link->sink) m_link->sink(std::move(image));
    }

private:
    QString m_id;
    std::shared_ptr<YandexLink> m_link;
    std::shared_ptr<YandexQueue> m_queue;
};

// The queue of a Yandex provider: the jobs ready to run, newest first, and the loader that hands one to the answer. Its
// threads are the provider's pool. A closing queue starts nothing and drops what it holds.
class YandexQueue : public std::enable_shared_from_this<YandexQueue> {
public:
    // Hands a job to its answer, on the pool thread that runs it.
    using Loader = std::function<void(std::unique_ptr<YandexJob>)>;

    YandexQueue(QThreadPool* pool, Loader load) : m_pool(pool), m_load(std::move(load)) {}

    // Queues `job` (a fresh request, or one a waiter gives back) and starts a pump for it. A closing queue drops it.
    void resume(std::unique_ptr<YandexJob> job) {
        {
            QMutexLocker lock(&m_mutex);
            if (m_closing) return;
            m_waiting.push_back(std::move(job));
        }
        m_pool->start(new YandexPump(shared_from_this()));
    }

    // Runs the newest queued job, if there is one (what a pump does on its thread).
    void run_newest() {
        std::unique_ptr<YandexJob> job;
        {
            QMutexLocker lock(&m_mutex);
            if (m_closing || m_waiting.empty()) return;
            job = std::move(m_waiting.back());
            m_waiting.pop_back();
        }
        // A request cancelled while it waited is dropped unrun.
        if (job->cancelled()) return;
        m_load(std::move(job));
    }

    // The provider is closing: nothing starts from now on, and the queued jobs are dropped (outside the lock).
    void close() {
        std::vector<std::unique_ptr<YandexJob>> dropped;
        {
            QMutexLocker lock(&m_mutex);
            m_closing = true;
            dropped.swap(m_waiting);
        }
    }

private:
    // One is started on the pool for each resume. When it runs it takes the newest queued job, so the jobs start newest first.
    class YandexPump : public QRunnable {
    public:
        explicit YandexPump(std::shared_ptr<YandexQueue> queue) : m_queue(std::move(queue)) {}
        void run() override { m_queue->run_newest(); }

    private:
        std::shared_ptr<YandexQueue> m_queue;
    };

    QMutex m_mutex;
    // The jobs ready to run, oldest first.
    std::vector<std::unique_ptr<YandexJob>> m_waiting;
    bool m_closing = false;
    QThreadPool* m_pool;
    Loader m_load;
};

}  // namespace pg
