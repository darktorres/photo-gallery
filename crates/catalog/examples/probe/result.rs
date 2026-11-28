//! The probe's result: any error, its words kept as text (a probe has no caller that matches on its errors).

/// The probe's result: any error, its words kept as text.
pub(crate) type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
