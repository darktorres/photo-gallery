// One window per catalog: how a second start of the app reaches the first's window, over a local socket (a named pipe on
// Windows). The exchange, one line each way and then one more:
//
//   the first   its process id
//   the second  "show"
//   the first   "shown", once its window is
//
// Windows lets a process take the foreground only when the one that has it allows it. The user has just started the second
// process, so that one has the right: it passes it on to the process id it is told, before it asks. It waits for "shown" so
// that it is still there when the right is used.

#include "instance.h"

#include <QtCore/QCoreApplication>
#include <QtCore/QPointer>
#include <QtGui/QGuiApplication>
#include <QtNetwork/QLocalServer>
#include <QtNetwork/QLocalSocket>
#include <QtQuick/QQuickWindow>

#ifdef Q_OS_WIN
#include <windows.h>

#pragma comment(lib, "user32.lib")
#endif

namespace pg {

namespace {

// A child of the application. Touched on the GUI thread only.
QPointer<QLocalServer> server;

// The app's window in front of the others, and no longer minimized. A window that isn't shown yet (the start is still going)
// is left: it comes up in front by itself.
void bring_to_front() {
    for (QWindow* window : QGuiApplication::topLevelWindows()) {
        if (!qobject_cast<QQuickWindow*>(window) || window->transientParent() || !window->isVisible())
            continue;
        if (window->windowStates() & Qt::WindowMinimized)
            window->setWindowStates(window->windowStates() & ~Qt::WindowMinimized);
        window->raise();
        window->requestActivate();
    }
}

void answer(QLocalSocket* asker) {
    QObject::connect(asker, &QLocalSocket::disconnected, asker, &QObject::deleteLater);
    QObject::connect(asker, &QLocalSocket::readyRead, asker, [asker] {
        if (!asker->canReadLine())
            return;
        if (asker->readLine().trimmed() == "show") {
            bring_to_front();
            asker->write("shown\n");
            asker->flush();
        }
        asker->disconnectFromServer();
    });
    asker->write(QByteArray::number(QCoreApplication::applicationPid()) + '\n');
    asker->flush();
}

}  // namespace

bool instance_listen(const QString& name) {
    if (server)
        return server->isListening();
    server = new QLocalServer(QCoreApplication::instance());
    server->setSocketOptions(QLocalServer::UserAccessOption);
    QObject::connect(server, &QLocalServer::newConnection, server, [] {
        while (QLocalSocket* asker = server->nextPendingConnection())
            answer(asker);
    });
    // The caller has the catalog's lock, so a socket file of this name is one that a run which ended unexpectedly left
    // (on Unix; a pipe ends with its process).
    QLocalServer::removeServer(name);
    return server->listen(name);
}

void instance_close() {
    delete server;
}

bool instance_show_other(const QString& name, std::int32_t timeout_ms) {
    QLocalSocket other;
    other.connectToServer(name);
    if (!other.waitForConnected(timeout_ms))
        return false;
    while (!other.canReadLine()) {
        if (!other.waitForReadyRead(timeout_ms))
            return false;
    }
    bool is_pid = false;
    [[maybe_unused]] const uint pid = other.readLine().trimmed().toUInt(&is_pid);
    if (!is_pid)
        return false;
#ifdef Q_OS_WIN
    AllowSetForegroundWindow(pid);
#endif
    other.write("show\n");
    if (!other.waitForBytesWritten(timeout_ms))
        return false;
    // It answered and was asked: its window is shown whether or not it says so in time.
    other.waitForReadyRead(timeout_ms);
    return true;
}

}  // namespace pg
