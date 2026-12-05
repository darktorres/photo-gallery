// The Yandex picture jobs (crates/desktop-search/cpp/yandex_jobs.h), on their own: no Rust and no Quick. A test loader stands in for
// Rust's answer, and a job's picture is delivered to a counter standing in for the response. `just qmltest` builds and runs it.
#include <QtCore/QSemaphore>
#include <QtCore/QString>
#include <QtCore/QThreadPool>
#include <QtGui/QImage>
#include <QtTest/QtTest>

#include <atomic>
#include <memory>
#include <thread>
#include <vector>

#include "yandex_jobs.h"

using pg::YandexJob;
using pg::YandexLink;
using pg::YandexQueue;

namespace {

// What the test loader saw: the ids of the jobs it ran, in order, and how many ran.
struct Seen {
    QMutex mutex;
    QStringList order;
    std::atomic<int> runs{0};
};

// A loader that answers each job it is handed: it records the id and delivers a picture through the job's link.
YandexQueue::Loader answering(std::shared_ptr<Seen> seen) {
    return [seen](std::unique_ptr<YandexJob> job) {
        ++seen->runs;
        {
            QMutexLocker lock(&seen->mutex);
            seen->order << job->id();
        }
        job->deliver(QImage(1, 1, QImage::Format_RGB32));
    };
}

// A response's link with a counter for its deliveries.
struct Response {
    std::shared_ptr<YandexLink> link = std::make_shared<YandexLink>();
    std::shared_ptr<std::atomic<int>> delivered = std::make_shared<std::atomic<int>>(0);

    Response() {
        auto count = delivered;
        link->sink = [count](QImage) { ++*count; };
    }
};

// Occupies a pool thread until released, so that jobs queued behind it wait for their turn.
class Blocker : public QRunnable {
public:
    explicit Blocker(QSemaphore& release) : m_release(release) {}
    void run() override { m_release.acquire(); }

private:
    QSemaphore& m_release;
};

}  // namespace

class YandexJobsTest : public QObject {
    Q_OBJECT

private slots:
    // A resumed job is run once, and its answer reaches its response once.
    void a_resumed_job_runs_once_and_its_answer_is_delivered() {
        QThreadPool pool;
        auto seen = std::make_shared<Seen>();
        auto queue = std::make_shared<YandexQueue>(&pool, answering(seen));
        Response response;
        queue->resume(std::make_unique<YandexJob>(QStringLiteral("7"), response.link, queue));
        QVERIFY(pool.waitForDone(5000));
        QCOMPARE(seen->runs.load(), 1);
        QCOMPARE(response.delivered->load(), 1);
    }

    // A request cancelled before its job runs is dropped unrun: nothing is answered, and the loader is not called.
    void a_cancelled_job_is_not_run() {
        QThreadPool pool;
        auto seen = std::make_shared<Seen>();
        auto queue = std::make_shared<YandexQueue>(&pool, answering(seen));
        Response response;
        response.link->cancelled = true;
        queue->resume(std::make_unique<YandexJob>(QStringLiteral("7"), response.link, queue));
        QVERIFY(pool.waitForDone(5000));
        QCOMPARE(seen->runs.load(), 0);
        QCOMPARE(response.delivered->load(), 0);
    }

    // A closing queue starts nothing, and a job resumed into it is dropped, as at the provider's close.
    void a_closed_queue_runs_nothing_and_drops_what_it_resumes() {
        QThreadPool pool;
        auto seen = std::make_shared<Seen>();
        auto queue = std::make_shared<YandexQueue>(&pool, answering(seen));
        queue->close();
        Response response;
        queue->resume(std::make_unique<YandexJob>(QStringLiteral("7"), response.link, queue));
        QVERIFY(pool.waitForDone(5000));
        QCOMPARE(seen->runs.load(), 0);
        QCOMPARE(response.delivered->load(), 0);
    }

    // A response that is gone (its sink cleared, as its destructor does) takes no delivery: the job still runs, and nothing
    // is delivered anywhere.
    void a_job_whose_response_is_gone_delivers_nothing() {
        QThreadPool pool;
        auto seen = std::make_shared<Seen>();
        auto queue = std::make_shared<YandexQueue>(&pool, answering(seen));
        Response response;
        response.link->sink = nullptr;
        queue->resume(std::make_unique<YandexJob>(QStringLiteral("7"), response.link, queue));
        QVERIFY(pool.waitForDone(5000));
        QCOMPARE(seen->runs.load(), 1);
        QCOMPARE(response.delivered->load(), 0);
    }

    // The newest queued job runs first: with the one thread held, three jobs queue in the order they came, and run newest first.
    void the_newest_queued_job_runs_first() {
        QThreadPool pool;
        pool.setMaxThreadCount(1);
        QSemaphore release;
        pool.start(new Blocker(release));
        auto seen = std::make_shared<Seen>();
        auto queue = std::make_shared<YandexQueue>(&pool, answering(seen));
        std::vector<Response> responses(3);
        const char* ids[] = {"a", "b", "c"};
        for (int i = 0; i < 3; ++i) {
            queue->resume(std::make_unique<YandexJob>(QString::fromLatin1(ids[i]), responses[i].link, queue));
        }
        release.release();
        QVERIFY(pool.waitForDone(5000));
        QCOMPARE(seen->order, (QStringList{"c", "b", "a"}));
    }

    // A job is held by its holder until it is resumed: nothing runs for it in the meantime, and it runs once it is given back.
    void a_held_job_runs_only_once_it_is_resumed() {
        QThreadPool pool;
        auto seen = std::make_shared<Seen>();
        auto queue = std::make_shared<YandexQueue>(&pool, answering(seen));
        Response response;
        auto held = std::make_unique<YandexJob>(QStringLiteral("9"), response.link, queue);
        QVERIFY(pool.waitForDone(5000));
        QCOMPARE(seen->runs.load(), 0);
        queue->resume(std::move(held));
        QVERIFY(pool.waitForDone(5000));
        QCOMPARE(seen->runs.load(), 1);
        QCOMPARE(response.delivered->load(), 1);
    }

    // Many threads resume jobs at once: each resume runs its job exactly once, with nothing lost and nothing run twice.
    void concurrent_resumes_each_run_their_job_once() {
        constexpr int kThreads = 4;
        constexpr int kPerThread = 50;
        QThreadPool pool;
        pool.setMaxThreadCount(kThreads);
        auto seen = std::make_shared<Seen>();
        auto queue = std::make_shared<YandexQueue>(&pool, answering(seen));
        std::vector<std::shared_ptr<Response>> responses;
        for (int i = 0; i < kThreads * kPerThread; ++i) responses.push_back(std::make_shared<Response>());
        std::vector<std::thread> threads;
        for (int t = 0; t < kThreads; ++t) {
            threads.emplace_back([&, t] {
                for (int i = 0; i < kPerThread; ++i) {
                    const int index = t * kPerThread + i;
                    queue->resume(std::make_unique<YandexJob>(QString::number(index), responses[index]->link, queue));
                }
            });
        }
        for (auto& thread : threads) thread.join();
        QVERIFY(pool.waitForDone(10000));
        QCOMPARE(seen->runs.load(), kThreads * kPerThread);
        int delivered = 0;
        for (const auto& response : responses) delivered += response->delivered->load();
        QCOMPARE(delivered, kThreads * kPerThread);
    }
};

QTEST_APPLESS_MAIN(YandexJobsTest)

#include "tst_yandex_jobs.moc"
