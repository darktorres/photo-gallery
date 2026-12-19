//! The state of the `LaneModel` QObject: the rows the model holds, its two properties, and the fixture the screenshots read.

use cxx_qt_lib::QString;
use pg_app::LaneLines;
use pg_model::ids::RootId;

/// A row's identity: the crop thread (first, always), a lane by its number (`LaneProgress::number`, never reused), or a
/// library folder no lane reads, by its id (`UnlanedRoot::root`), after the lanes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RowKey {
    /// The crop thread's row.
    Crop,
    /// A lane's row, by the lane's number.
    Lane(usize),
    /// The row of a library folder with no lane, by the folder's id.
    Root(RootId),
}

/// What a row is doing, for the task indicator's counts and its card's badge: a lane's or the crop's pass is `Running` while it
/// has work, `Paused` while its pause is its own, `Unavailable` for a folder that can't be read, and `Waiting` otherwise (a
/// folder waiting for its drive or its lane, or a row only the hold keeps).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// The row's pass has work now.
    Running,
    /// The lane is paused by itself.
    Paused,
    /// A folder waiting for its drive or its lane, or a row the hold keeps for a moment.
    Waiting,
    /// A folder that can't be read (its drive, its path, its access).
    Unavailable,
}

impl RowKind {
    /// The code the model's `kind` role carries: 0 running, 1 paused, 2 waiting, 3 unavailable (the window's badge reads it).
    pub fn code(self) -> i32 {
        match self {
            RowKind::Running => 0,
            RowKind::Paused => 1,
            RowKind::Waiting => 2,
            RowKind::Unavailable => 3,
        }
    }
}

/// One row, as the model holds it: every role is a field, so a change of any of them is a `dataChanged` of the row.
#[derive(Clone, Debug, PartialEq)]
pub struct LaneRow {
    /// The row's identity (`RowKey`).
    pub key: RowKey,
    /// The lane's number, -1 for a row that is no lane's (`RowKey::Crop`, `RowKey::Root`).
    pub number: i32,
    /// Whether the row has a Pause: a lane's own pause. The crop thread and a folder with no lane have none.
    pub pausable: bool,
    /// The drive's label, empty when it can't be told, and for the crop row.
    pub label: String,
    /// The pass's line without the label, or the paused wording while the lane is paused itself; for a folder with no lane,
    /// why it has none.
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
    /// What the row is doing (`RowKind`), for the indicator's counts and the card's badge.
    pub kind: RowKind,
    /// The pass's failed files as a number (the status bar's link counts them), 0 when none.
    pub failed_count: u64,
    /// The row's line without its rate or time left: the pass and how far it is, the paused wording, or a folder's state.
    pub line: String,
    /// The pass's rate and time left (`pass_rate`); empty when there is none to tell (paused, idle, no known total).
    pub detail: String,
}

/// The state of the `LaneModel` QObject: the rows, whether the model is settling, and the fixture.
#[derive(Default)]
pub struct LaneRust {
    /// The rows as the model holds them, in order (the view's rows are these).
    pub rows: Vec<LaneRow>,
    /// Whether a row waits on the hold alone (`lane_model::settling`): the model is asked again until it has gone.
    pub settling: bool,
    /// Whether a folder's drive is being asked (`lane_model::asking`): the model is asked again for the time of its row.
    pub asking: bool,
    /// The fixture `--lane-rows` names, read once: the job's rows are not asked for while it is set.
    pub fixture: Option<LaneLines>,
    /// Whether the fixture has been read (once, at the first refresh).
    pub loaded: bool,
    /// The drives' registration: a change of the mount table brings the rows up to date, so a lane's drive name is the drive's
    /// name now. Made at the first refresh, and dropped with the object.
    pub drives: Option<pg_desktop_core::mount_events::Registration>,
    /// The task indicator's one line (`summary_of`): empty when there is no row to show.
    pub summary_text: QString,
    /// The failed files the indicator's line counts (the same rows' failed counts, summed).
    pub summary_failed: i32,
    /// The kind the indicator's icon shows (`summary_of`'s `kind`): -1 for none.
    pub summary_kind: i32,
}
