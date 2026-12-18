//! The window's key filter (cpp/held_keys.cpp): the shell tells it when a layer opens or closes, so the keys held then are
//! spent. The filter itself is installed when the application is made (`new_gui_application`).

/// The filter's C++ calls (cpp/held_keys.h).
#[cxx_qt::bridge]
pub mod ffi {
    unsafe extern "C++" {
        include!("pg-desktop-shared/cpp/held_keys.h");

        /// A layer opened or closed: the keys held down now are spent, and their repeats go nowhere until they are let go.
        /// Call on the GUI thread.
        #[namespace = "pg"]
        fn held_keys_layer_changed();
    }
}
