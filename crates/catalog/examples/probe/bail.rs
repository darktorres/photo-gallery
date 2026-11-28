//! `bail!`: fails the probe with the formatted words.

/// Fails the probe with the formatted words.
macro_rules! bail {
    ($($arg:tt)*) => {
        return Err(format!($($arg)*).into())
    };
}
