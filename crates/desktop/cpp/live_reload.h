// Debug builds: QML edits show in the running app without a rebuild (src/bridges/live_reload.rs).
#pragma once

#include <QtCore/QString>
#include <QtCore/QStringList>
#include <QtCore/QUrl>
#include <QtQml/QQmlApplicationEngine>

#include "pg-desktop-media/cpp/gpu_device.h"

namespace pg {

// Fetch the QML and JS files in `main`'s qrc: folder from `source_dir` instead. Call before the first load.
void read_qml_from_source(QQmlApplicationEngine& engine, const QUrl& main, const QString& source_dir);

// Fetch the QML and JS files in the qrc: folder `qrc_folder` (ending in '/') from `source_dir` instead: a module's folder
// besides the app's own (read_qml_from_source). Call before the first load.
void map_qml_folder(QQmlApplicationEngine& engine, const QString& qrc_folder, const QString& source_dir);

// Load `main` again (in place of the window it made) whenever a file in one of `source_dirs` changes; the new window is
// shown with show_windows. `gpu` outlives the engine.
void reload_on_change(QQmlApplicationEngine& engine, const QUrl& main, const QStringList& source_dirs, GpuDevice& gpu);

}  // namespace pg
