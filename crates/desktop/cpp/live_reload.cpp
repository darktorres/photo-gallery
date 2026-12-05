// QML live reload for debug builds.
//
// The files keep their qrc: names: a URL interceptor only changes where the engine reads them from, so imports and
// types (the pg.gallery module, the Ratings singleton) resolve exactly as with the compiled-in copy. A change
// deletes the window and loads Main.qml again, where the old window was. The Rust objects the QML made are made
// again; what lives in Rust statics (the catalog, the background job) carries on.

#include "live_reload.h"

#include <memory>

#include <QtCore/QDir>
#include <QtCore/QFileSystemWatcher>
#include <QtCore/QTimer>
#include <QtGui/QGuiApplication>
#include <QtQml/QQmlAbstractUrlInterceptor>
#include <QtQml/QQmlEngine>
#include <QtQml/QQmlError>
#include <QtQuick/QQuickWindow>

namespace pg {
namespace {

class SourceInterceptor : public QQmlAbstractUrlInterceptor {
public:
    // `folder` is the qrc: URL of a module's QML folder and `dir` the folder on disk, both ending in '/'. A URL is matched
    // by its scheme and its path, both taken from `folder`: every folder is given the same way.
    SourceInterceptor(QUrl folder, QString dir) : m_folder(std::move(folder)), m_dir(std::move(dir)) {}

    QUrl intercept(const QUrl& url, DataType type) override {
        if ((type != QmlFile && type != JavaScriptFile) || url.scheme() != m_folder.scheme()
            || !url.path().startsWith(m_folder.path()))
            return url;
        return QUrl::fromLocalFile(m_dir + url.path().mid(m_folder.path().size()));
    }

private:
    QUrl m_folder;
    QString m_dir;
};

// Reloading deletes the window, so the app doesn't quit on its last window closing: it quits when the user closes
// the window instead.
void quit_on_close(QObject* root) {
    if (auto* window = qobject_cast<QWindow*>(root)) {
        QObject::connect(window, &QWindow::visibleChanged, qApp, [](bool visible) {
            if (!visible) QCoreApplication::quit();
        });
    }
}

// The folder on disk, ending in '/'.
QString source_folder(const QString& source_dir) { return QDir(source_dir).absolutePath() + u'/'; }

// The window shown when the QML does not load (a syntax or binding error, saved in the middle of an edit): the error,
// and a Quit, so the app is not left running with no window. The words are the window's (Words); the error text is the
// engine's. The file watcher is still on, so a fixed file loads the window again as usual (reload_on_change).
const char kLoadFailureQml[] = R"(
import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts
import QtQuick.Window
import pg.gallery

Window {
    id: failure
    // The engine's errors, as text.
    property string detail: ""
    visible: true
    width: 560
    height: 360

    Words {
        id: words
    }
    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 16
        spacing: 12
        Label {
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            textFormat: Text.PlainText
            text: words.text("ui-dev-reload-failed")
        }
        TextArea {
            Layout.fillWidth: true
            Layout.fillHeight: true
            readOnly: true
            wrapMode: TextEdit.Wrap
            textFormat: TextEdit.PlainText
            text: failure.detail
        }
        Button {
            Layout.alignment: Qt.AlignRight
            text: words.text("ui-quit")
            onClicked: Qt.quit()
        }
    }
}
)";

void show_load_failure(QQmlApplicationEngine& engine, const QString& errors) {
    qWarning("the QML did not load: the window says so, with a Quit");
    engine.loadData(QByteArray(kLoadFailureQml));
    for (QObject* root : engine.rootObjects()) root->setProperty("detail", errors);
}

}  // namespace

void keep_window_on_load_failure(QQmlApplicationEngine& engine) {
    QGuiApplication::setQuitOnLastWindowClosed(false);
    // The errors of the load in progress: the engine reports them before it reports that the load failed.
    auto errors = std::make_shared<QString>();
    QObject::connect(&engine, &QQmlEngine::warnings, &engine, [errors](const QList<QQmlError>& list) {
        for (const QQmlError& error : list) *errors += error.toString() + u'\n';
    });
    QObject::connect(&engine, &QQmlApplicationEngine::objectCreated, &engine, [&engine, errors](QObject* root, const QUrl&) {
        if (root) {
            errors->clear();
            quit_on_close(root);
            return;
        }
        // A failed load: the window that says so is made once this load has returned (not from inside it).
        const QString text = *errors;
        errors->clear();
        QTimer::singleShot(0, &engine, [&engine, text] { show_load_failure(engine, text); });
    });
}

void map_qml_folder(QQmlApplicationEngine& engine, const QUrl& qrc_folder, const QString& source_dir) {
    // Never removed: the engine uses it until it is destroyed, at exit.
    engine.addUrlInterceptor(new SourceInterceptor(qrc_folder, source_folder(source_dir)));
}

QString intercepted_qml_file(const QQmlApplicationEngine& engine, const QUrl& url) {
    return engine.interceptUrl(url, QQmlAbstractUrlInterceptor::QmlFile).toLocalFile();
}

void reload_on_change(QQmlApplicationEngine& engine, const QUrl& main, const QStringList& source_dirs, GpuDevice& gpu) {
    QStringList dirs;
    for (const QString& source_dir : source_dirs) dirs << source_folder(source_dir);
    auto* watcher = new QFileSystemWatcher(&engine);
    // An editor that saves by writing a new file and renaming it over the old one ends the watch on that file: the
    // folder's change brings it back.
    auto watch_files = [watcher, dirs] {
        for (const QString& dir : dirs) {
            for (const QString& name : QDir(dir).entryList({"*.qml", "*.js"}, QDir::Files)) {
                if (!watcher->files().contains(dir + name)) watcher->addPath(dir + name);
            }
        }
    };
    for (const QString& dir : dirs) watcher->addPath(dir);
    watch_files();

    // One reload per save, however many change signals it makes.
    auto* settle = new QTimer(&engine);
    settle->setSingleShot(true);
    settle->setInterval(100);
    QObject::connect(watcher, &QFileSystemWatcher::fileChanged, settle, qOverload<>(&QTimer::start));
    QObject::connect(watcher, &QFileSystemWatcher::directoryChanged, settle, qOverload<>(&QTimer::start));

    QObject::connect(settle, &QTimer::timeout, &engine, [&engine, &gpu, main, watch_files] {
        watch_files();
        QVariantMap geometry;
        bool maximized = false;
        for (QObject* root : engine.rootObjects()) {
            if (auto* window = qobject_cast<QWindow*>(root)) {
                QObject::disconnect(window, &QWindow::visibleChanged, qApp, nullptr);
                maximized = window->visibility() == QWindow::Maximized;
                if (!maximized) {
                    geometry = {{"x", window->x()}, {"y", window->y()}, {"width", window->width()},
                                {"height", window->height()}};
                }
            }
            delete root;
        }
        // Only once nothing made from them is left: the cached components' bindings stop working.
        engine.clearComponentCache();
        engine.setInitialProperties(geometry);
        engine.load(main);
        // The old window's panels are not open in this one, and nothing closes them for the controller: its core is told
        // the window was reloaded, so it brings its mirror of the open panels in line (Shell.windowReloaded). A failed
        // load has no core (the window that says so has none).
        for (QObject* root : engine.rootObjects()) {
            if (QObject* core = root->property("shellCore").value<QObject*>())
                QMetaObject::invokeMethod(core, "windowReloaded");
        }
        // The window is declared hidden: it opens maximized, or where the old one was, when shown.
        if (maximized) {
            for (QObject* root : engine.rootObjects()) {
                if (auto* window = qobject_cast<QWindow*>(root)) window->setWindowStates(Qt::WindowMaximized);
            }
        }
        show_windows(engine, gpu);
    });
}

}  // namespace pg
