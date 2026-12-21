/// The tests' result: any error of the crates they use.
pub(crate) type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
