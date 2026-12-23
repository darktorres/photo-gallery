//! The cxx-qt bridge of the mascots' count: the declarations alone, so that the allow the macro's output needs is
//! on this module's line in `bridges.rs`, not on anything written here.

use crate::bridges::mascots_state::MascotsRust;

/// The `Mascots` QObject: the mascots' count.
#[cxx_qt::bridge]
pub mod qobject {
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        /// The mascots the window has: the files `01.png` to `NN.png` in resources/mascots, counted by build.rs. Fixed for
        /// the run, so Mascot.qml reads it rather than keeping a number of its own.
        #[qproperty(i32, count, READ, CONSTANT, FINAL)]
        type Mascots = super::MascotsRust;
    }
}
