// Debug builds: QML edits show in the running app without a rebuild (src/bridges/live_reload.rs).
#pragma once

#include <QtCore/QString>
#include <QtCore/QStringList>
#include <QtCore/QUrl>
#include <QtQml/QQmlApplicationEngine>

#include "pg-desktop-media/cpp/gpu_device.h"

namespace pg {

// Keep a load that fails visible: a window with the error and a Quit, rather than an app with no window. A fixed file
// loads the window again (reload_on_change). Call before the first load.
void keep_window_on_load_failure(QQmlApplicationEngine& engine);

// Fetch the QML and JS files of the qrc: folder `qrc_folder` (a URL ending in '/') from `source_dir` instead. Call for each
// module's folder, the app's own included, before the first load.
void map_qml_folder(QQmlApplicationEngine& engine, const QUrl& qrc_folder, const QString& source_dir);

// The local file the engine reads for the QML file `url` with the folders mapped; empty when it reads none. Makes no window.
QString intercepted_qml_file(const QQmlApplicationEngine& engine, const QUrl& url);

// Load `main` again (in place of the window it made) whenever a file in one of `source_dirs` changes; the new window is
// shown with show_windows. `gpu` outlives the engine.
void reload_on_change(QQmlApplicationEngine& engine, const QUrl& main, const QStringList& source_dirs, GpuDevice& gpu);

}  // namespace pg
