//! The state of the `Mascots` QObject: the mascots' count, which is fixed for the run (build.rs counts the files).

/// The count as Qt's int: the constant `Mascots.count` reads.
pub struct MascotsRust {
    pub(crate) count: i32,
}

impl Default for MascotsRust {
    fn default() -> Self {
        MascotsRust { count: crate::rows::qt_int(crate::MASCOT_COUNT) }
    }
}
