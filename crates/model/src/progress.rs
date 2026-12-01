//! How far a running pass is: its phase and its counts, as data the job layer reports (`pg_jobs::control`) and the front
//! ends word (`pg_wording::pass_status`). The time is the elapsed time when the
//! progress was read, so nothing here reads a clock.

use alloc::string::String;
use core::time::Duration;

use crate::num;
use crate::rules::Path as RulePath;
use crate::size::ThumbHeight;

/// What one lane of the job is doing: its drive's label for people (`E:`, empty when the drive can't be told), and its
/// progress.
#[derive(Clone, Debug, PartialEq)]
pub struct LaneProgress {
    /// The lane's number: its identity for `Runner::set_lane_paused` (numbers are not reused).
    pub number: usize,
    /// The lane's drive label, as the status bar shows it.
    pub label: String,
    /// The lane's progress in its current phase.
    pub progress: Progress,
    /// The time since this lane last had a phase running: `Some(ZERO)` while one runs, `None` before its first.
    pub since_work: Option<Duration>,
    /// Whether this lane is paused itself (not the run's global pause).
    pub paused: bool,
    /// The reads in flight its last tuned pass held (`pg_jobs::tuner`): `None` before one ran, or for a pinned lane.
    pub readers: Option<usize>,
}

/// The phase a pass is in, and what it works on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PassPhase {
    /// Nothing is running.
    Idle,
    /// The crop of the borders.
    Crop,
    /// The scan of a folder tree, under the catalog's rules: the folder the walk is on now, which starts as the root
    /// and moves to each subfolder the walk takes up.
    Scan {
        /// The folder the scan is on now.
        folder: RulePath,
    },
    /// The import of the files the scan found.
    Import,
    /// The duplicate hashes the import left out (the Hashes pass, `pg_import::hashes`).
    Hashes,
    /// The tier-1 pairs of the pictures analyzed (the pairing pass, `pg_import::pairs`).
    Pairing,
    /// Border detection.
    Borders,
    /// The thumbnails made at this height.
    Thumbs {
        /// The height of the thumbnails being made.
        height: ThumbHeight,
    },
    /// The ThumbHash placeholders the thumbnails left owing (the Placeholders pass, `pg_thumbs::placeholders`).
    Placeholders,
    /// A folder's removal from the library: its files, and their thumbnails, going from the catalog
    /// (`pg_library::removals`).
    Removing,
    /// The catalog's upgrade: the version recomputes it runs as paged steps before a pass reads the catalog (the Upgrade
    /// service, plan 2.5).
    Upgrade,
    /// The catalog's rebuild into a new file, when the layout or the schema changed (plan 2.2).
    Rebuild,
    /// The scan of a volume's change journal, instead of a walk of its folders (plan 3.9).
    ScanJournal,
    /// The access reprobe: the files' access is checked again, after a change that may have altered it.
    AccessReprobe,
    /// The names pass: the file names indexed for the name search (plan 7.16).
    Names,
}

/// The count at a time into a phase: where a rate's window starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mark {
    /// The phase's working time at the mark: the time it ran, not counting its pauses.
    pub at: Duration,
    /// The count the window starts from; files finished while paused are left out of the window.
    pub done: u64,
}

/// A pass's progress: its phase, its files done and in all, the failures and bytes so far, and how long it has run.
#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    /// What is running.
    pub phase: PassPhase,
    /// How many items the phase has done.
    pub done: u64,
    /// 0 when unknown (scanning).
    pub total: u64,
    /// How many items failed.
    pub failed: u64,
    /// How many bytes the phase has handled.
    pub bytes: u64,
    /// How long the phase had run when this was read, not counting the time it was paused.
    pub elapsed: Duration,
    /// Where the window the rate is taken over starts: the phase's start, or a mark a window back.
    pub since: Mark,
}

impl Progress {
    /// No pass running.
    pub fn idle() -> Progress {
        Progress {
            phase: PassPhase::Idle,
            done: 0,
            total: 0,
            failed: 0,
            bytes: 0,
            elapsed: Duration::ZERO,
            since: Mark::default(),
        }
    }

    /// Files per second over the window, from its start to now.
    pub fn rate(&self) -> f64 {
        let done = self.done.saturating_sub(self.since.done);
        let secs = self.elapsed.saturating_sub(self.since.at).as_secs_f64().max(1e-3);
        num::size(done) / secs
    }

    /// Seconds left at the rate over the window (0 when there is no rate yet or nothing is known).
    pub fn eta(&self) -> f64 {
        let rate = self.rate();
        if rate > 0.0 { num::size(self.total.saturating_sub(self.done)) / rate } else { 0.0 }
    }

    /// Done over total; `None` when the total is unknown (scanning).
    pub fn known_fraction(&self) -> Option<f64> {
        (self.total > 0).then(|| num::size(self.done) / num::size(self.total))
    }

    /// Done over total, 0 when the total is unknown.
    pub fn fraction(&self) -> f64 {
        self.known_fraction().unwrap_or(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rate_and_the_time_left_come_from_the_counts_and_the_elapsed_time() {
        let p = Progress {
            phase: PassPhase::Import,
            done: 100,
            total: 400,
            failed: 0,
            bytes: 0,
            elapsed: Duration::from_secs(4),
            since: Mark::default(),
        };
        assert_eq!(p.rate(), 25.0);
        assert_eq!(p.eta(), 12.0);
        assert_eq!(p.fraction(), 0.25);
        assert_eq!(Progress::idle().eta(), 0.0, "no rate yet");
        assert_eq!(Progress { total: 0, ..p }.fraction(), 0.0, "an unknown total");
    }

    #[test]
    fn a_known_fraction_is_none_only_when_the_total_is_unknown() {
        let p = Progress { total: 400, done: 100, ..Progress::idle() };
        assert_eq!(p.known_fraction(), Some(0.25));
        assert_eq!(Progress { total: 0, done: 7, ..Progress::idle() }.known_fraction(), None);
    }

    #[test]
    fn the_rate_is_over_the_window_from_its_start_not_the_whole_phase() {
        // 100 files in 4 s, but only 10 of them in the last 2 s: the recent rate is 5/s, so 300 files left take 60 s.
        let p = Progress {
            phase: PassPhase::Import,
            done: 100,
            total: 400,
            failed: 0,
            bytes: 0,
            elapsed: Duration::from_secs(4),
            since: Mark { at: Duration::from_secs(2), done: 90 },
        };
        assert_eq!(p.rate(), 5.0);
        assert_eq!(p.eta(), 60.0);
    }
}
