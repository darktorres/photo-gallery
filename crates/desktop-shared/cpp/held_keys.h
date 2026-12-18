// The window's key filter (src/bridges/held_keys.rs): it knows which keys are held down, so a repeat of a key that was never
// let go is a repeat whatever Qt flags it as, and the repeats of the keys held when a layer opened or closed go nowhere until
// they are let go. Installed on the application, so it outlives a live reload of the QML.
#pragma once

class QGuiApplication;

namespace pg {

// Install the filter on `app`. Call once, on the GUI thread, when the application is made.
void install_held_keys(QGuiApplication* app);

// The shell tells the filter that a layer opened or closed (a panel, or the viewer): the keys held down then are spent.
void held_keys_layer_changed();

}  // namespace pg
