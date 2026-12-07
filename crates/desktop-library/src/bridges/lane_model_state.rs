//! The state of the `LaneModel` QObject: the rows the model holds, its two properties, and the fixture the screenshots read.

use pg_app::LaneLines;

/// A row's identity: the crop thread (first, always) or a lane by its number (`LaneProgress::number`, never reused).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RowKey {
    /// The crop thread's row.
    Crop,
    /// A lane's row, by the lane's number.
    Lane(usize),
}

/// One row, as the model holds it: every role is a field, so a change of any of them is a `dataChanged` of the row.
#[derive(Clone, Debug, PartialEq)]
pub struct LaneRow {
    /// The row's identity (`RowKey`).
    pub key: RowKey,
    /// The lane's number, -1 for the crop row (`RowKey::Crop`).
    pub number: i32,
    /// Whether the row has a Pause: a lane's own pause. The crop thread has none.
    pub pausable: bool,
    /// The drive's label, empty when it can't be told, and for the crop row.
    pub label: String,
    /// The pass's line without the label, or the paused wording while the lane is paused itself.
    pub status: String,
    /// The pass's failed count ("2 failed"), empty when none.
    pub failed: String,
    /// The ledger the failed files are listed under (`ledgers::kind_code`), -1 when the pass has none.
    pub failed_pass: i32,
    /// The lane's own pause (what its button shows and sets).
    pub paused: bool,
    /// The lane is in a phase now: its bar shows.
    pub working: bool,
    /// Done over total, 0 when the total is unknown.
    pub progress: f64,
    /// The total is unknown: the bar is indeterminate while it runs.
    pub indeterminate: bool,
}

/// The state of the `LaneModel` QObject: the rows, whether the model is settling, and the fixture.
#[derive(Default)]
pub struct LaneRust {
    /// The rows as the model holds them, in order (the view's rows are these).
    pub rows: Vec<LaneRow>,
    /// Whether a row waits on the hold alone (`lane_model::settling`): the model is asked again until it has gone.
    pub settling: bool,
    /// The fixture `--lane-rows` names, read once: the job's rows are not asked for while it is set.
    pub fixture: Option<LaneLines>,
    /// Whether the fixture has been read (once, at the first refresh).
    pub loaded: bool,
    /// The drives' registration: a change of the mount table brings the rows up to date, so a lane's drive name is the drive's
    /// name now. Made at the first refresh, and dropped with the object.
    pub drives: Option<pg_desktop_core::mount_events::Registration>,
}
