//! The state of the `Mascots` QObject: the mascots' count, which is fixed for the run (build.rs counts the files).

/// The mascots the window has: the files `01.png` to `NN.png` in resources/mascots, counted by build.rs (`PG_MASCOT_COUNT`).
/// The `--mascot` range, its error text and the `Mascots` object QML reads all take this one number. It lives here, with
/// the state that reports it, so the command line (which reads the range) names no root item.
pub const MASCOT_COUNT: u32 = match u32::from_str_radix(env!("PG_MASCOT_COUNT"), 10) {
    Ok(count) => count,
    Err(_) => panic!("build.rs sets PG_MASCOT_COUNT to the number of mascots"),
};

/// The count as Qt's int: the constant `Mascots.count` reads.
pub struct MascotsRust {
    /// The mascots' count, as Qt's int (`Mascots.count`).
    pub count: i32,
}

impl Default for MascotsRust {
    fn default() -> Self {
        MascotsRust { count: pg_desktop_core::rows::qt_int(MASCOT_COUNT) }
    }
}
