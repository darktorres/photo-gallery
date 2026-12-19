//! The state of the `PathRows` QObject: the paths its rows show, in their order.

/// The rows of a `PathRows`: one path each, in the order the list it was given has them.
#[derive(Default)]
pub struct PathRowsRust {
    /// The paths the rows show, in their order.
    pub rows: Vec<String>,
}
