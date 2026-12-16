// The local name a window answers at, so that a second start of the app shows it (src/bridges/instance_bridge.rs). Which run
// has the catalog is decided in Rust (src/instance.rs); this only reaches it.
#pragma once

#include <cstdint>

#include <QtCore/QString>

namespace pg {

// Answer at `name` from now on: a run that asks there has this run's window shown and brought to the front. True when this run
// answers (also when it did before). Call on the GUI thread, after the QGuiApplication exists.
bool instance_listen(const QString& name);

// Stop answering. Call on the GUI thread.
void instance_close();

// Ask the run that answers at `name` to show its window. False when none does within `timeout_ms`, for each step of the
// exchange. From any thread; it blocks.
bool instance_show_other(const QString& name, std::int32_t timeout_ms);

}  // namespace pg
