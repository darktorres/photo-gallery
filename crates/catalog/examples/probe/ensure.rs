//! `ensure!`: fails the probe with the formatted words unless the condition holds.

/// Fails the probe with the formatted words unless `cond` holds.
macro_rules! ensure {
    ($cond:expr, $($arg:tt)*) => {
        if !($cond) {
            return Err(format!($($arg)*).into());
        }
    };
}
