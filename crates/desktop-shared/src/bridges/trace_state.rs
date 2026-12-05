//! The state of the `Stages` QObject: the bridge's backing struct. It holds nothing; the stages are `pg-trace`'s.

/// The `Stages` object's state: nothing, since the stages are `pg-trace`'s.
#[derive(Default)]
pub struct StagesRust;
