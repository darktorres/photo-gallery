//! The lanes the status bar shows, one row each (`StatusBar.qml` stacks them, `LaneRow.qml` shows one): a list model over the
//! job's rows (`LaneLines`), keyed by the crop thread and each lane's number. A row keeps its delegate, its bar and a Pause
//! press in flight when the rows around it change, since a change is an insert, a remove or a `dataChanged`, never a reset.
//!
//! The rows are a pure function of what the library reports (`rows_of`). Nothing here keeps a clock: a lane's row lasts
//! while the lane had work less than `HOLD` ago, which the library measures (`LaneProgress::since_work`). `settling` says
//! when a row exists only because of that hold, so the window asks again until it has gone (`GalleryPage.qml`'s timer).
//!
//! A library folder no lane reads has a row too, after the lanes' (`UnlanedRoot`, D-L6): why it has none, in place of a
//! pass. Its row goes when the folder has its lane. One whose drive is being asked is shown only once it has waited
//! `ASKED`, since most drives answer at once; `asking` says the window has such a folder to look at again.
//!
//! With `--lane-rows=<file>` (the screenshots' fixed lanes) the rows come from the file, through the same `rows_of`, and
//! the library is not asked.
use crate::bridges::lane_model_bridge::qobject;
// The row types live with the model's state (which the bridge names): this module names them there.
use crate::bridges::lane_model_state::{LaneRow, RowKey, RowKind};

use core::pin::Pin;
use std::time::Duration;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QList, QModelIndex, QString, QVariant};
use pg_app::LaneLines;
use pg_desktop_core::rows::{qt_int, to_row};
use pg_model::notice::{FilePass, LedgerKind};
use pg_model::progress::LaneProgress;
use pg_model::progress::{Mark, PassPhase, Progress, Unlaned, UnlanedRoot};
use pg_model::size::ThumbHeight;
use pg_wording::Places;

use crate::library::running;
use pg_desktop_core::ledgers::kind_code;
use pg_desktop_core::list_diff::{self, Op};
use pg_desktop_shared::command_line;

/// How long a lane's row lasts after its last work: longer than a pass's usual non-phase prelude (the pairing's load, the
/// thumbnails' cache check), so those don't blink the row. Tuned in the run.
pub const HOLD: Duration = Duration::from_secs(3);

/// How long a folder's drive is asked before the wait is a row: a drive that answers at once (every start asks every
/// folder's) would only blink one.
pub const ASKED: Duration = Duration::from_secs(1);

const ROLE_NUMBER: i32 = 256;
const ROLE_PAUSABLE: i32 = 257;
const ROLE_LABEL: i32 = 258;
const ROLE_STATUS: i32 = 259;
const ROLE_PAUSED: i32 = 260;
const ROLE_WORKING: i32 = 261;
const ROLE_PROGRESS: i32 = 262;
const ROLE_INDETERMINATE: i32 = 263;
const ROLE_FAILED: i32 = 264;
const ROLE_FAILED_PASS: i32 = 265;
const ROLE_KIND: i32 = 266;
const ROLE_FAILED_COUNT: i32 = 267;
const ROLE_LINE: i32 = 268;
const ROLE_DETAIL: i32 = 269;

/// The `number` of a key: the lane's, or -1 for a row that is no lane's.
fn number_of(key: RowKey) -> i32 {
    match key {
        RowKey::Crop | RowKey::Root(_) => -1,
        RowKey::Lane(number) => to_row(Some(number)),
    }
}

/// The ledger a pass's failed files are listed under: the thumbnails', the borders', the import's (a file that doesn't
/// decode is recorded there: the placeholders' failures are the thumbnails', the hashes' the import's), or -1 for a pass
/// with none (`ledgers::kind_code`).
fn failed_pass_of(phase: &PassPhase) -> i32 {
    let pass = match phase {
        PassPhase::Thumbs { .. } | PassPhase::Placeholders => Some(FilePass::Thumbs),
        PassPhase::Borders => Some(FilePass::Borders),
        PassPhase::Import | PassPhase::Hashes => Some(FilePass::Import),
        PassPhase::Idle
        | PassPhase::Scan { .. }
        | PassPhase::Crop
        | PassPhase::Pairing
        | PassPhase::Removing
        | PassPhase::Upgrade
        | PassPhase::Rebuild
        | PassPhase::ScanJournal
        | PassPhase::AccessReprobe
        | PassPhase::Names
        | PassPhase::PreparingCatalog
        | PassPhase::PreparingPhase { .. } => None,
    };
    kind_code(pass.map(LedgerKind::File))
}

/// One row from a progress: its status is the pass's line, or the paused wording while the lane is paused itself.
fn row_of(key: RowKey, label: String, progress: &Progress, paused: bool, places: &Places) -> LaneRow {
    let known = progress.known_fraction();
    let status = if paused {
        pg_wording::lane_paused_status(progress, places)
    } else {
        pg_wording::pass_status(progress, places)
    };
    let working = progress.phase != PassPhase::Idle;
    let kind = if paused {
        RowKind::Paused
    } else if working {
        RowKind::Running
    } else {
        RowKind::Waiting
    };
    LaneRow {
        key,
        number: number_of(key),
        pausable: matches!(key, RowKey::Lane(_)),
        label,
        status,
        failed: pg_wording::pass_failed(progress),
        failed_pass: failed_pass_of(&progress.phase),
        paused,
        working,
        progress: known.unwrap_or(0.0),
        indeterminate: known.is_none(),
        kind,
        failed_count: progress.failed,
        // A paused lane's line says it is paused, and it has no rate: its card says nothing of either.
        line: if paused {
            pg_wording::lane_paused_status(progress, places)
        } else {
            pg_wording::pass_line(progress, places)
        },
        detail: if paused { String::new() } else { pg_wording::pass_rate(progress) },
    }
}

/// The row of a library folder no lane reads: why, with no bar and no Pause.
fn unlaned_row(root: &UnlanedRoot, places: &Places) -> LaneRow {
    let key = RowKey::Root(root.root);
    LaneRow {
        key,
        number: number_of(key),
        pausable: false,
        label: root.label.clone(),
        status: pg_wording::unlaned_status(root, places),
        failed: String::new(),
        failed_pass: kind_code(None),
        paused: false,
        working: false,
        progress: 0.0,
        indeterminate: false,
        kind: match root.why {
            Unlaned::Unknown { .. } | Unlaned::FolderMissing { .. } | Unlaned::Unsupported { .. } => {
                RowKind::Unavailable
            }
            _ => RowKind::Waiting,
        },
        failed_count: 0,
        line: pg_wording::unlaned_status(root, places),
        detail: String::new(),
    }
}

/// What the task indicator shows: its one line, how many files failed over the rows, and the kind that is most important
/// among them (its icon): -1 for none, else a `RowKind` code (unavailable first, then running, paused and waiting).
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    /// The line (`summary_of`); empty when there is no row to show.
    pub text: String,
    /// The failed files of the rows, summed.
    pub failed: u64,
    /// The most important kind (`RowKind::code`), -1 when there is no row.
    pub kind: i32,
}

impl Default for Summary {
    fn default() -> Self {
        Summary { text: String::new(), failed: 0, kind: -1 }
    }
}

/// How much a kind matters to the indicator's icon: lower first.
fn importance(kind: RowKind) -> u8 {
    match kind {
        RowKind::Unavailable => 0,
        RowKind::Running => 1,
        RowKind::Paused => 2,
        RowKind::Waiting => 3,
    }
}

/// Whether a row is a lane's or the crop's that only the hold keeps: no work and no pause of its own (a folder's waiting is
/// not the hold's, and is counted).
fn held(row: &LaneRow) -> bool {
    row.kind == RowKind::Waiting && !matches!(row.key, RowKey::Root(_))
}

/// The indicator's summary of the rows, in words without rates: the one job's line with its drive ("D: · Importing 10 of 40");
/// the drives when every lane is paused ("Paused: D:, F:"); else the counts by state. Failed files follow, as a count. Rows
/// that only the hold keeps show the `previous` summary, as the rows have lost their last status by then. No rows, nothing.
pub fn summary_of(rows: &[LaneRow], previous: &Summary) -> Summary {
    if rows.is_empty() {
        return Summary::default();
    }
    if rows.iter().all(held) {
        return previous.clone();
    }
    let failed = rows.iter().fold(0u64, |sum, row| sum.saturating_add(row.failed_count));
    let kind = rows.iter().map(|row| row.kind).min_by_key(|&kind| importance(kind)).map_or(-1, RowKind::code);
    let line = if rows.iter().all(|row| row.kind == RowKind::Paused) {
        let drives: Vec<String> = rows.iter().map(|row| row.label.clone()).collect();
        pg_wording::task_all_paused(&drives)
    } else if let [only] = rows {
        if only.label.is_empty() { only.line.clone() } else { format!("{} · {}", only.label, only.line) }
    } else {
        let of = |kind: RowKind| rows.iter().filter(|row| row.kind == kind && !held(row)).count();
        pg_wording::task_counts(
            of(RowKind::Running),
            of(RowKind::Paused),
            of(RowKind::Waiting),
            of(RowKind::Unavailable),
        )
    };
    let text = match (line.is_empty(), failed) {
        (_, 0) => line,
        (true, _) => pg_wording::failed_count(failed),
        (false, _) => format!("{line} · {}", pg_wording::failed_count(failed)),
    };
    Summary { text, failed, kind }
}

/// The rows the job's lines show now, in order: the crop's first, then the lanes' by number, then the folders no lane reads.
/// The crop's row shows while it had work less than `HOLD` ago; a lane's while it is paused itself, or had work less than
/// `HOLD` ago. A lane never given a row by the library (`since_work` `None`, not paused) has none. A folder whose drive is
/// being asked has its row once it has waited `ASKED`.
pub fn rows_of(lines: &LaneLines, places: &Places) -> Vec<LaneRow> {
    let mut rows = Vec::new();
    if lines.crop_since_work.is_some_and(|since| since < HOLD) {
        rows.push(row_of(RowKey::Crop, String::new(), &lines.crop, false, places));
    }
    for lane in &lines.lanes {
        if lane.paused || lane.since_work.is_some_and(|since| since < HOLD) {
            rows.push(row_of(RowKey::Lane(lane.number), lane.label.clone(), &lane.progress, lane.paused, places));
        }
    }
    for root in &lines.unlaned {
        if !matches!(root.why, Unlaned::Asking { since } if since < ASKED) {
            rows.push(unlaned_row(root, places));
        }
    }
    rows.sort_by_key(|row| row.key);
    rows.dedup_by_key(|row| row.key);
    rows
}

/// Whether some row exists only because of the hold: it has no work now and no pause of its own. The model is asked
/// again until that row goes. The row of a folder with no lane is there for as long as that is so, not for the hold.
pub fn settling(rows: &[LaneRow]) -> bool {
    rows.iter().any(|row| !matches!(row.key, RowKey::Root(_)) && !row.working && !row.paused)
}

/// Whether a folder's drive is being asked now: its row comes after a while, and its time goes on, with no event to say so.
pub fn asking(lines: &LaneLines) -> bool {
    lines.unlaned.iter().any(|root| matches!(root.why, Unlaned::Asking { .. }))
}

/// The change from one list of rows to the next, as the model reports it.
#[derive(Debug, PartialEq)]
pub struct Plan {
    /// The removes, inserts and moves that make the old keys the new ones, in order (`list_diff::diff`).
    pub ops: Vec<Op>,
    /// The new list's indices whose key was already there and whose row differs: each is a `dataChanged`.
    pub changed: Vec<usize>,
    /// Whether a row exists only because of the hold (see [`settling`]).
    pub settling: bool,
}

/// The change from `old` to `new`. A row is changed when its key is in both and its content differs; its index is the
/// new list's, since the changes are applied first.
pub fn plan(old: &[LaneRow], new: &[LaneRow]) -> Plan {
    let old_keys: Vec<RowKey> = old.iter().map(|row| row.key).collect();
    let new_keys: Vec<RowKey> = new.iter().map(|row| row.key).collect();
    let changed = new
        .iter()
        .enumerate()
        .filter(|&(_, row)| old.iter().any(|kept| kept.key == row.key && kept != row))
        .map(|(at, _)| at)
        .collect();
    Plan { ops: list_diff::diff(&old_keys, &new_keys), changed, settling: settling(new) }
}

/// The fixture's lines (`--lane-rows`), parsed: one `number|label|paused|since_work|phase|done|total|elapsed` line per
/// lane and one `crop|since_work|phase|done|total|elapsed` line. `since_work` is seconds, or `-` for never. A `phase` is one
/// of `idle`, `import`, `hashes`, `pairing`, `borders`, `thumbs`, `placeholders`, `crop`.
/// Returns the lines, or the first line that doesn't parse, with its number.
pub fn parse_fixture(text: &str) -> Result<LaneLines, String> {
    let mut lines = no_lines();
    for (at, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let at = at + 1;
        let fields: Vec<&str> = line.split('|').map(str::trim).collect();
        match fields.as_slice() {
            ["crop", since, phase, done, total, elapsed] => {
                lines.crop = progress_of(phase, done, total, elapsed).map_err(|e| format!("line {at}: {e}"))?;
                lines.crop_since_work = since_of(since).map_err(|e| format!("line {at}: {e}"))?;
            }
            [number, label, paused, since, phase, done, total, elapsed] => {
                let number = number.parse::<usize>().map_err(|e| format!("line {at}: the number: {e}"))?;
                let lane = LaneProgress {
                    number,
                    label: (*label).to_string(),
                    progress: progress_of(phase, done, total, elapsed).map_err(|e| format!("line {at}: {e}"))?,
                    since_work: since_of(since).map_err(|e| format!("line {at}: {e}"))?,
                    paused: flag_of(paused).map_err(|e| format!("line {at}: {e}"))?,
                    readers: None,
                };
                lines.lanes.push(lane);
            }
            _ => return Err(format!("line {at}: not a lane or crop line")),
        }
    }
    Ok(lines)
}

/// The lines of a job with nothing to show.
fn no_lines() -> LaneLines {
    LaneLines { crop: Progress::idle(), crop_since_work: None, lanes: Vec::new(), unlaned: Vec::new() }
}

fn progress_of(phase: &str, done: &str, total: &str, elapsed: &str) -> Result<Progress, String> {
    Ok(Progress {
        phase: phase_of(phase).ok_or_else(|| format!("no phase {phase}"))?,
        done: done.parse::<u64>().map_err(|e| format!("done: {e}"))?,
        total: total.parse::<u64>().map_err(|e| format!("total: {e}"))?,
        failed: 0,
        bytes: 0,
        elapsed: seconds_of(elapsed)?,
        since: Mark::default(),
    })
}

fn phase_of(name: &str) -> Option<PassPhase> {
    Some(match name {
        "idle" => PassPhase::Idle,
        "import" => PassPhase::Import,
        "hashes" => PassPhase::Hashes,
        "pairing" => PassPhase::Pairing,
        "borders" => PassPhase::Borders,
        "thumbs" => PassPhase::Thumbs { height: ThumbHeight::new(256)? },
        "placeholders" => PassPhase::Placeholders,
        "crop" => PassPhase::Crop,
        _ => return None,
    })
}

fn seconds_of(text: &str) -> Result<Duration, String> {
    text.parse::<f64>()
        .ok()
        .and_then(|secs| Duration::try_from_secs_f64(secs).ok())
        .ok_or_else(|| format!("{text} is not a time in seconds"))
}

fn since_of(text: &str) -> Result<Option<Duration>, String> {
    if text == "-" { Ok(None) } else { seconds_of(text).map(Some) }
}

fn flag_of(text: &str) -> Result<bool, String> {
    match text {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => Err(format!("{text} is not 0 or 1")),
    }
}

/// The fixture `--lane-rows` names, read once. A file that can't be read or parsed shows no rows, and says why in the log.
fn load_fixture() -> Option<LaneLines> {
    let path = command_line::lane_rows()?;
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => {
            tracing::warn!("the lane rows {} can't be read: {e:#}", path.display());
            return Some(no_lines());
        }
    };
    match parse_fixture(&text) {
        Ok(fixture) => Some(fixture),
        Err(e) => {
            tracing::warn!("the lane rows {} don't parse: {e:#}", path.display());
            Some(no_lines())
        }
    }
}

impl qobject::LaneModel {
    /// The value of the row's `role` (the roles `role_names` names): the lane's number, label, status, pause, bar and failures.
    pub fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let Some(row) = usize::try_from(index.row()).ok().and_then(|at| self.rows.get(at)) else {
            return QVariant::default();
        };
        match role {
            ROLE_NUMBER => QVariant::from(&row.number),
            ROLE_PAUSABLE => QVariant::from(&row.pausable),
            ROLE_LABEL => QVariant::from(&QString::from(&row.label)),
            ROLE_STATUS => QVariant::from(&QString::from(&row.status)),
            ROLE_PAUSED => QVariant::from(&row.paused),
            ROLE_WORKING => QVariant::from(&row.working),
            ROLE_PROGRESS => QVariant::from(&row.progress),
            ROLE_INDETERMINATE => QVariant::from(&row.indeterminate),
            ROLE_FAILED => QVariant::from(&QString::from(&row.failed)),
            ROLE_FAILED_PASS => QVariant::from(&row.failed_pass),
            ROLE_KIND => QVariant::from(&row.kind.code()),
            ROLE_FAILED_COUNT => QVariant::from(&i32::try_from(row.failed_count).unwrap_or(i32::MAX)),
            ROLE_LINE => QVariant::from(&QString::from(&row.line)),
            ROLE_DETAIL => QVariant::from(&QString::from(&row.detail)),
            _ => QVariant::default(),
        }
    }

    /// The names of the roles `data` answers, for QML.
    pub fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        for (role, name) in [
            (ROLE_NUMBER, "number"),
            (ROLE_PAUSABLE, "pausable"),
            (ROLE_LABEL, "label"),
            (ROLE_STATUS, "status"),
            (ROLE_PAUSED, "paused"),
            (ROLE_WORKING, "working"),
            (ROLE_PROGRESS, "progress"),
            (ROLE_INDETERMINATE, "indeterminate"),
            (ROLE_FAILED, "failed"),
            (ROLE_FAILED_PASS, "failedPass"),
            (ROLE_KIND, "kind"),
            (ROLE_FAILED_COUNT, "failedCount"),
            (ROLE_LINE, "line"),
            (ROLE_DETAIL, "detail"),
        ] {
            roles.insert(role, QByteArray::from(name));
        }
        roles
    }

    /// How many lanes' rows the model holds.
    pub fn row_count(&self, _parent: &QModelIndex) -> i32 {
        qt_int(self.rows.len())
    }

    /// The drives' names follow the mount table: from the first refresh on, a change refreshes the rows (`drives_changed`, on the
    /// Qt thread). Made once; a second call is a no-op.
    fn follow_drives(mut self: Pin<&mut Self>) {
        if self.as_mut().rust_mut().drives.is_some() {
            return;
        }
        let model = self.qt_thread();
        let gate = pg_desktop_core::mount_events::Gate::new();
        let run = gate.clone();
        let registration = pg_desktop_core::app::mount_events().register(gate, move || {
            let run = run.clone();
            pg_desktop_core::pump::deliver(&model, move |lanes| {
                run.taken();
                lanes.drives_changed();
            });
        });
        self.as_mut().rust_mut().drives = Some(registration);
    }

    /// The mount table changed: the rows are brought up to date, so each lane names its drives as they are now.
    fn drives_changed(self: Pin<&mut Self>) {
        self.refresh();
    }

    /// Brings the rows up to the job now (or the fixture): the changes from the rows shown, each row whose content changed
    /// told so, then `settling` and `asking`. Asked on each progress pass, and by the timer while either is set.
    pub fn refresh(mut self: Pin<&mut Self>) {
        self.as_mut().follow_drives();
        if !self.loaded {
            let fixture = load_fixture();
            self.as_mut().rust_mut().fixture = fixture;
            self.as_mut().rust_mut().loaded = true;
        }
        let places = pg_desktop_core::app::places();
        let (new, asks): (Vec<LaneRow>, bool) = match &self.fixture {
            Some(lines) => (rows_of(lines, &places), false),
            None => match running() {
                Some(library) => {
                    let lines = library.lane_lines();
                    (rows_of(&lines, &places), asking(&lines))
                }
                None => (Vec::new(), false),
            },
        };
        let change = plan(&self.rows, &new);
        let root = QModelIndex::default();
        for &op in &change.ops {
            match op {
                Op::Remove { at, count } => {
                    self.as_mut().begin_remove_rows(&root, qt_int(at), qt_int(at + count - 1));
                    list_diff::apply(&mut self.as_mut().rust_mut().rows, op, &new);
                    self.as_mut().end_remove_rows();
                }
                Op::Insert { at, count } => {
                    self.as_mut().begin_insert_rows(&root, qt_int(at), qt_int(at + count - 1));
                    list_diff::apply(&mut self.as_mut().rust_mut().rows, op, &new);
                    self.as_mut().end_insert_rows();
                }
                Op::Move { from, to } => {
                    // A row moves up only (`to < from`), which Qt always takes.
                    let moved = self.as_mut().begin_move_rows(&root, qt_int(from), qt_int(from), &root, qt_int(to));
                    debug_assert!(moved, "Qt takes a row that moves up");
                    list_diff::apply(&mut self.as_mut().rust_mut().rows, op, &new);
                    self.as_mut().end_move_rows();
                }
            }
        }
        // The order is now the new one; the kept rows take their new content, which `dataChanged` then reports.
        self.as_mut().rust_mut().rows = new;
        for &at in &change.changed {
            let index = self.index(qt_int(at), 0, &root);
            self.as_mut().data_changed(&index, &index, &QList::default());
        }
        // The indicator's line, from the rows and the line it had (held while the rows only hold: `summary_of`).
        let previous = Summary {
            text: String::from(&self.summary_text),
            failed: u64::try_from(self.summary_failed).unwrap_or(0),
            kind: self.summary_kind,
        };
        let summary = summary_of(&self.rows, &previous);
        if summary != previous {
            let text = QString::from(&summary.text);
            if self.summary_text != text {
                self.as_mut().rust_mut().summary_text = text;
                self.as_mut().summary_text_changed();
            }
            let failed = i32::try_from(summary.failed).unwrap_or(i32::MAX);
            if self.summary_failed != failed {
                self.as_mut().rust_mut().summary_failed = failed;
                self.as_mut().summary_failed_changed();
            }
            if self.summary_kind != summary.kind {
                self.as_mut().rust_mut().summary_kind = summary.kind;
                self.as_mut().summary_kind_changed();
            }
        }
        // The fixture is still: it never asks to be refreshed again.
        let settling = change.settling && self.fixture.is_none();
        if self.settling != settling {
            self.as_mut().rust_mut().settling = settling;
            self.as_mut().settling_changed();
        }
        if self.asking != asks {
            self.as_mut().rust_mut().asking = asks;
            self.as_mut().asking_changed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_model::ids::RootId;
    use pg_model::location::Location;
    use pg_model::refusal::{Fact, RefusedReason};
    use pg_model::rules::PathRules as Rules;

    /// The places the rows are worded with: no mount table, Windows rules (a lane's rows name no location).
    fn places() -> pg_wording::Places {
        pg_wording::Places::rules(Rules::Windows)
    }

    fn working(done: u64, total: u64) -> Progress {
        Progress { phase: PassPhase::Import, done, total, ..Progress::idle() }
    }

    fn lane(number: usize, progress: Progress, since_work: Option<Duration>, paused: bool) -> LaneProgress {
        LaneProgress { number, label: format!("{number}:"), progress, since_work, paused, readers: None }
    }

    fn lines(crop_since: Option<Duration>, lanes: Vec<LaneProgress>) -> LaneLines {
        LaneLines { crop_since_work: crop_since, lanes, ..no_lines() }
    }

    /// A library folder with no lane, as the library reports it.
    fn unlaned(id: i64, why: Unlaned) -> UnlanedRoot {
        let folder = Location::new(1, vec![pg_model::name::Name::from("photos")]);
        UnlanedRoot { root: RootId::new(id), folder, label: "E:".into(), why }
    }

    /// A row with the given key and status, working, for the change tests.
    fn row(key: RowKey, status: &str) -> LaneRow {
        LaneRow {
            key,
            number: number_of(key),
            pausable: matches!(key, RowKey::Lane(_)),
            label: String::new(),
            status: status.into(),
            failed: String::new(),
            failed_pass: -1,
            paused: false,
            working: true,
            progress: 0.0,
            indeterminate: false,
            kind: RowKind::Running,
            failed_count: 0,
            line: status.into(),
            detail: String::new(),
        }
    }

    /// A row for the indicator's summary: its drive, its kind, its line and its failed files.
    fn summary_row(key: RowKey, label: &str, kind: RowKind, line: &str, failed: u64) -> LaneRow {
        LaneRow {
            label: label.into(),
            kind,
            line: line.into(),
            failed_count: failed,
            working: kind == RowKind::Running,
            paused: kind == RowKind::Paused,
            ..row(key, line)
        }
    }

    /// The indicator's line: one job with its drive and no rate; every lane paused names the drives; more jobs are counted
    /// by state, and a row only the hold keeps is not counted. Failed files follow as a count, and no rows is nothing.
    #[test]
    fn the_indicator_says_one_job_by_its_drive_then_the_paused_drives_then_the_counts() {
        let none = Summary::default();
        let one = [summary_row(RowKey::Lane(1), "D:", RowKind::Running, "Importing 10 of 40", 0)];
        let running = RowKind::Running.code();
        assert_eq!(
            summary_of(&one, &none),
            Summary { text: "D: · Importing 10 of 40".into(), failed: 0, kind: running }
        );
        let paused = [
            summary_row(RowKey::Lane(1), "D:", RowKind::Paused, "Paused", 0),
            summary_row(RowKey::Lane(2), "F:", RowKind::Paused, "Paused", 0),
        ];
        assert_eq!(summary_of(&paused, &none).text, "Paused: D:, F:");
        let several = [
            summary_row(RowKey::Lane(1), "D:", RowKind::Running, "Importing 10 of 40", 1234),
            summary_row(RowKey::Lane(2), "F:", RowKind::Paused, "Paused", 0),
            summary_row(RowKey::Lane(3), "G:", RowKind::Waiting, "", 0),
        ];
        assert_eq!(
            summary_of(&several, &none),
            Summary { text: "1 running, 1 paused · 1,234 failed".into(), failed: 1234, kind: running },
            "the hold's row is not counted, and the running one is the icon's"
        );
        assert_eq!(summary_of(&[], &none), Summary::default(), "no rows, nothing to show");
    }

    /// A row that only the hold keeps shows the line it had: its rows have lost their status by then.
    #[test]
    fn rows_that_only_the_hold_keeps_show_the_previous_line() {
        let previous = Summary { text: "D: · Importing 10 of 40".into(), failed: 3, kind: RowKind::Running.code() };
        let held = [summary_row(RowKey::Lane(1), "D:", RowKind::Waiting, "", 0)];
        assert_eq!(summary_of(&held, &previous), previous);
    }

    #[test]
    fn a_working_lane_and_a_paused_one_have_rows_and_a_quiet_one_has_none() {
        let working_lane = lane(1, working(1, 4), Some(Duration::ZERO), false);
        let paused_idle = lane(2, Progress::idle(), None, true);
        let quiet = lane(3, Progress::idle(), Some(Duration::from_secs(10)), false);
        let rows = rows_of(&lines(None, vec![working_lane, paused_idle, quiet]), &places());
        assert_eq!(rows.iter().map(|r| r.key).collect::<Vec<_>>(), vec![RowKey::Lane(1), RowKey::Lane(2)]);
        assert!(rows[0].working && !rows[0].paused);
        assert!(!rows[1].working && rows[1].paused, "the paused idle lane keeps its row, with no bar");
    }

    #[test]
    fn a_lane_in_its_hold_keeps_its_row_with_a_blank_status_until_the_hold_ends() {
        let holding = lane(1, Progress::idle(), Some(Duration::from_secs(1)), false);
        let rows = rows_of(&lines(None, vec![holding]), &places());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].status, "", "an idle lane's line is empty");
        assert!(!rows[0].working);
        let gone = lane(1, Progress::idle(), Some(HOLD), false);
        assert!(rows_of(&lines(None, vec![gone]), &places()).is_empty(), "at the hold's end the row goes");
    }

    #[test]
    fn the_crop_is_the_first_row_and_is_not_pausable() {
        let crop = Progress { phase: PassPhase::Crop, done: 2, total: 5, ..Progress::idle() };
        let lines = LaneLines {
            crop,
            crop_since_work: Some(Duration::ZERO),
            lanes: vec![lane(7, working(1, 4), Some(Duration::ZERO), false)],
            unlaned: Vec::new(),
        };
        let rows = rows_of(&lines, &places());
        assert_eq!(rows[0].key, RowKey::Crop);
        assert_eq!(rows[0].number, -1);
        assert!(!rows[0].pausable);
        assert_eq!(rows[1].key, RowKey::Lane(7));
        assert!(rows[1].pausable);
    }

    #[test]
    fn the_status_has_no_label_and_the_paused_wording_for_a_paused_lane() {
        let running = lines(None, vec![lane(1, working(1, 4), Some(Duration::ZERO), false)]);
        let rows = rows_of(&running, &places());
        assert!(!rows[0].status.contains("1:"), "the drive's label is the row's own");
        assert_eq!(rows[0].status, pg_wording::pass_status(&working(1, 4), &places()));
        let paused = lines(None, vec![lane(1, working(1, 4), Some(Duration::ZERO), true)]);
        assert_eq!(rows_of(&paused, &places())[0].status, pg_wording::lane_paused_status(&working(1, 4), &places()));
    }

    #[test]
    fn an_unknown_total_is_indeterminate_with_no_progress_and_a_known_one_is_not() {
        let unknown = lane(1, working(3, 0), Some(Duration::ZERO), false);
        let known = lane(2, working(1, 4), Some(Duration::ZERO), false);
        let rows = rows_of(&lines(None, vec![unknown, known]), &places());
        assert!(rows[0].indeterminate);
        assert_eq!(rows[0].progress, 0.0);
        assert!(!rows[1].indeterminate);
        assert_eq!(rows[1].progress, 0.25);
    }

    #[test]
    fn a_duplicate_key_is_dropped_and_the_order_is_the_crop_then_the_lane_numbers() {
        let a = lane(3, working(1, 4), Some(Duration::ZERO), false);
        let b = lane(1, working(1, 4), Some(Duration::ZERO), false);
        let again = lane(3, working(2, 4), Some(Duration::ZERO), false);
        let keys: Vec<RowKey> =
            rows_of(&lines(Some(Duration::ZERO), vec![a, b, again]), &places()).iter().map(|r| r.key).collect();
        assert_eq!(keys, vec![RowKey::Crop, RowKey::Lane(1), RowKey::Lane(3)]);
    }

    #[test]
    fn settling_is_for_a_row_that_exists_by_the_hold_alone() {
        assert!(!settling(&[row(RowKey::Lane(1), "")]), "a working row is not held");
        let mut held = row(RowKey::Lane(1), "");
        held.working = false;
        assert!(settling(&[held.clone()]));
        held.paused = true;
        assert!(!settling(&[held]), "a paused row is not waiting on the hold");
    }

    #[test]
    fn a_status_only_change_is_one_changed_row_and_no_change_of_order() {
        let old = vec![row(RowKey::Crop, "1"), row(RowKey::Lane(1), "a")];
        let new = vec![row(RowKey::Crop, "1"), row(RowKey::Lane(1), "b")];
        let plan = plan(&old, &new);
        assert!(plan.ops.is_empty());
        assert_eq!(plan.changed, vec![1]);
    }

    #[test]
    fn a_lane_appearing_is_one_insert_and_nothing_changed() {
        let old = vec![row(RowKey::Lane(1), "a")];
        let new = vec![row(RowKey::Lane(0), "z"), row(RowKey::Lane(1), "a")];
        let plan = plan(&old, &new);
        assert_eq!(plan.ops, vec![Op::Insert { at: 0, count: 1 }]);
        assert!(plan.changed.is_empty(), "the kept row is unchanged, so it is not told");
    }

    #[test]
    fn the_first_row_removed_and_the_second_changed_reports_the_new_index_of_the_changed_one() {
        let old = vec![row(RowKey::Lane(1), "a"), row(RowKey::Lane(2), "b")];
        let new = vec![row(RowKey::Lane(2), "c")];
        let plan = plan(&old, &new);
        assert_eq!(plan.ops, vec![Op::Remove { at: 0, count: 1 }]);
        assert_eq!(plan.changed, vec![0]);
    }

    #[test]
    fn a_row_carries_its_passes_failed_count_and_the_ledger_it_is_listed_under() {
        let import = Progress { phase: PassPhase::Import, done: 1, total: 4, failed: 3, ..Progress::idle() };
        let rows = rows_of(&lines(None, vec![lane(1, import.clone(), Some(Duration::ZERO), false)]), &places());
        assert_eq!(rows[0].failed, pg_wording::pass_failed(&import));
        assert!(!rows[0].failed.is_empty());
        assert_eq!(rows[0].failed_pass, kind_code(Some(LedgerKind::File(FilePass::Import))));
        let crop = Progress { phase: PassPhase::Crop, done: 1, total: 4, failed: 2, ..Progress::idle() };
        let rows = rows_of(&LaneLines { crop, crop_since_work: Some(Duration::ZERO), ..no_lines() }, &places());
        assert_eq!(rows[0].failed_pass, -1, "the crop lists its failures under no ledger");
    }

    /// Each folder with no lane has a row with its state and reason (D-L6), after the lanes' rows: no bar, no Pause, and not
    /// one the hold keeps.
    #[test]
    fn a_folder_with_no_lane_has_a_row_with_its_state_and_reason() {
        let missing = RefusedReason::Unreadable { fact: Fact::Folder, error: "not found".into() };
        let whys = [
            Unlaned::Asking { since: ASKED },
            Unlaned::Behind { lane: 1, label: "E:".into() },
            Unlaned::PausesUnread,
            Unlaned::Unknown { error: "no answer".into() },
            Unlaned::FolderMissing { reason: missing },
            Unlaned::Unsupported { reason: RefusedReason::OpaqueDisk },
        ];
        let roots: Vec<UnlanedRoot> = (1..).zip(whys).map(|(id, why)| unlaned(id, why)).collect();
        let lines = LaneLines {
            lanes: vec![lane(1, working(1, 4), Some(Duration::ZERO), false)],
            unlaned: roots.clone(),
            ..no_lines()
        };
        let rows = rows_of(&lines, &places());
        assert_eq!(rows.len(), 1 + roots.len(), "the lane's row and one for each folder");
        assert_eq!(rows[0].key, RowKey::Lane(1), "the lanes come first");
        for (row, root) in rows[1..].iter().zip(&roots) {
            assert_eq!(row.key, RowKey::Root(root.root));
            assert_eq!(row.status, pg_wording::unlaned_status(root, &places()));
            assert_eq!((row.number, row.label.as_str()), (-1, "E:"));
            assert!(!row.pausable && !row.working && !row.paused && !row.indeterminate);
        }
        assert!(!settling(&rows), "no row here goes by the hold");
        let statuses: std::collections::BTreeSet<&str> = rows.iter().map(|row| row.status.as_str()).collect();
        assert_eq!(statuses.len(), rows.len(), "each state reads apart from the others");
    }

    /// A drive that answers at once blinks no row: the wait is a row once it has lasted `ASKED`, and `asking` has the window
    /// look again from the start. The row goes when the folder has its lane.
    #[test]
    fn a_wait_for_a_drive_is_a_row_after_a_while_and_goes_when_its_folder_has_a_lane() {
        let wait = |since| LaneLines { unlaned: vec![unlaned(4, Unlaned::Asking { since })], ..no_lines() };
        let fresh = wait(ASKED.checked_sub(Duration::from_millis(1)).expect("a second is longer than a millisecond"));
        assert!(rows_of(&fresh, &places()).is_empty());
        assert!(asking(&fresh), "and the window looks again");
        let shown = rows_of(&wait(ASKED), &places());
        assert_eq!(shown.iter().map(|row| row.key).collect::<Vec<_>>(), vec![RowKey::Root(RootId::new(4))]);
        let later = rows_of(&wait(ASKED + Duration::from_secs(5)), &places());
        assert_eq!(plan(&shown, &later), Plan { ops: vec![], changed: vec![0], settling: false }, "its time goes on");
        let laned = lines(None, vec![lane(1, working(1, 4), Some(Duration::ZERO), false)]);
        assert!(!asking(&laned));
        let rows = rows_of(&laned, &places());
        assert_eq!(rows.iter().map(|row| row.key).collect::<Vec<_>>(), vec![RowKey::Lane(1)], "the folder's row went");
    }

    /// The bar across a restart, a re-key and a merge (D-T13 in `docs/reference/LANES.md`). The counts are what the jobs
    /// layer gives a resumed phase (`Control::begin_resumed`: the carried `done`, and that plus the pending as the total).
    /// The same work in a new round, or under a lane of another number, is the same bar. Two lanes' work in one lane is
    /// one bar of both: its count is their sum, and it is not behind the lane that was further from its end.
    #[test]
    fn a_lanes_bar_does_not_go_back_across_a_restart_a_rekey_or_a_merge() {
        let shown = |number: usize, done: u64, total: u64| {
            let rows =
                rows_of(&lines(None, vec![lane(number, working(done, total), Some(Duration::ZERO), false)]), &places());
            assert!(rows[0].working && !rows[0].indeterminate, "a carried total is a known one");
            rows[0].progress
        };
        let before = shown(1, 30, 100);
        // The round stopped at 30 of 100 and started again: 30 carried, 70 pending.
        assert_eq!(shown(1, 30, 30 + 70), before, "a restart");
        assert!(shown(1, 31, 30 + 70) > before, "and it goes on from there");
        assert_eq!(shown(2, 30, 30 + 70), before, "a lane made anew on the same drive");
        // Merged with a lane at 10 of 50: 40 done, 70 and 40 pending.
        let other = shown(3, 10, 50);
        let merged = shown(1, 30 + 10, (30 + 10) + (70 + 40));
        assert!(merged >= before.min(other), "the merged bar is not behind both");
        assert_eq!(merged, 40.0 / 150.0, "it is both lanes' work together");
    }

    #[test]
    fn a_fixture_parses_its_lanes_and_crop() {
        let text = "1|E:|0|0|import|10|40|5\r\n2|D:|1|-|hashes|3|0|2\r\ncrop|-|idle|0|0|0\r\n";
        let lines = parse_fixture(text).expect("the fixture parses");
        assert_eq!(lines.lanes.len(), 2);
        assert_eq!(lines.lanes[0].label, "E:");
        assert_eq!(lines.lanes[0].since_work, Some(Duration::ZERO));
        assert_eq!(lines.lanes[0].progress.total, 40);
        assert!(lines.lanes[1].paused);
        assert_eq!(lines.lanes[1].since_work, None);
        assert_eq!(lines.crop_since_work, None);
    }

    #[test]
    fn a_fixture_line_that_does_not_parse_is_an_error_with_its_number() {
        let error = |text: &str| parse_fixture(text).err().unwrap_or_default();
        assert!(error("1|E:|0|0|nosuchphase|1|2|3").contains("line 1"));
        assert!(error("\nnot|a|lane").contains("line 2"));
        assert!(error("1|E:").contains("line 1"));
    }
}
