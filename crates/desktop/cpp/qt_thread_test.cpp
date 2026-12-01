// The Qt thread test's seam (crates/desktop/tests/qt_thread.rs): a QThread that Qt makes runs a Rust callback, and this
// returns once the thread has ended. The app never calls it; it is compiled with the rest of the desktop's C++.

#include <QtCore/QThread>

extern "C" void pg_qt_test_run_thread(void (*callback)(void* context), void* context) {
    QThread* thread = QThread::create(callback, context);
    thread->start();
    thread->wait();
    delete thread;
}
