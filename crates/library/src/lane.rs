//! One lane of the background job: a thread that runs the round of passes over its volumes, one lane per drive (`lanes`).
//! The coordinator (`coordinator`) makes the lanes, gives each its roots and its scans, and retires them; a lane only
//! does its round. The round is the passes in order (`passes`): the folders asked for are walked first, then the files are
//! imported, thumbnailed, placed, hashed, paired, and their borders looked for.
//!
//! A lane stops its round at a request (`Control::request_stop`), and waits while it is held (`Control::hold`): a crop or
//! a cut that changes this lane's volumes holds the lane, and waits until the round in progress has ended, before it works.

use std::panic::AssertUnwindSafe;
use std::time::{Duration, Instant};

use crate::Result;
use pg_catalog::{Catalog, Role, VolumeSet};
use pg_jobs::panics;
use pg_jobs::schedule::{self, Pass, Step};
use pg_jobs::service::{Waker, Woke};
use pg_model::notice::{ERROR_CAP, tidy};
use pg_platform::native::PATH_RULES;

use crate::inner::Inner;
use crate::mask::{PassKind, PassMask};
use crate::passes::{self, Cx};
use crate::tally::RoundEnd;

/// How long a walk refused by another walk's lease (an overlapping folder, in this process or another) waits before it
/// is tried again, with nothing else to wake the lane: a lease ends with its walk, or expires in
/// `pg_catalog::SCAN_LEASE_SECS`.
pub(crate) const BUSY_RETRY: Duration = Duration::from_secs(5);

/// The failed rounds in a row from which a round that fails under the same state again has its spans at debug (the
/// repeated-failure demotion, section 6).
pub(crate) const DEMOTE_AFTER: u32 = 3;
/// How often a lane whose rounds keep failing says so (the `repeated` record).
const REPEATED_EVERY: Duration = Duration::from_secs(600);

/// A round's place in its lane's failures: how many rounds failed in a row, and whether the round's spans are at debug
/// (`demoted`: the lane has failed [`DEMOTE_AFTER`] rounds in a row under the state this round runs under, and the state has
/// not changed since).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Streak {
    pub(crate) failures: u32,
    pub(crate) demoted: bool,
}

/// The streak a round starts with: `failures` rounds failed in a row, and the round is demoted once that is [`DEMOTE_AFTER`]
/// or more and it runs under the state the last failure ran under (`failed_in`). A changed state is a new round, not a
/// repeat of the failures.
pub(crate) fn streak_of<S: PartialEq>(failures: u32, failed_in: Option<&S>, state: &S) -> Streak {
    Streak { failures, demoted: failures >= DEMOTE_AFTER && failed_in == Some(state) }
}

/// The wait after `failures` failed rounds in a row: 5, 10, 20, 40 and then 60 seconds, from then on (the shared policy,
/// `pg_platform::backoff::Backoff`: the first wait after a failure is 5 seconds, each failure in a row doubles it, and a
/// failure that stays is tried once a minute, with no give-up). None after none.
pub(crate) fn failure_backoff(failures: u32) -> Option<Duration> {
    (failures > 0).then(|| pg_platform::backoff::Backoff::default().delay(failures))
}

/// The earliest of two deadlines, either of which may be absent.
fn earliest(a: Option<Duration>, b: Option<Duration>) -> Option<Duration> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, None) => a,
        (None, b) => b,
    }
}

/// Why a round failed: an error, a panic (which the lane reports, and goes on), or an error a pass has already said.
enum Fault {
    Failed(String),
    Panicked(String),
    Said,
}

impl Fault {
    /// The failure's text, as the log says it.
    fn text(&self) -> &str {
        match self {
            Fault::Failed(error) | Fault::Panicked(error) => error,
            Fault::Said => "a pass said its failure",
        }
    }

    /// The failure's class, as the log names it (`round_failed`'s `class`).
    fn class(&self) -> &'static str {
        match self {
            Fault::Failed(_) => "failed",
            Fault::Panicked(_) => "panicked",
            Fault::Said => "said",
        }
    }
}

/// A round that returned: how it ended, and whether a pass said a failure of its own (`Cx::said`), which makes the round a
/// failed one for the backoff, with no notice of the round's.
pub(crate) struct Ran {
    pub(crate) step: Step,
    pub(crate) said: bool,
}

/// What started a round, for its span (`round`'s `n`, `trigger`, `again`, `scans`): the lane's round number, what ended the
/// wait before it (the waker's tag, `busy_retry`, `backoff`, or `again` for a round right after a preempted one), whether it
/// follows a preempted round at once, and the walks queued when it began.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Trigger {
    pub(crate) n: u64,
    pub(crate) by: &'static str,
    pub(crate) again: bool,
    pub(crate) scans: usize,
}

/// Why a lane waits between rounds (`lane.wait`'s `reason`): for a wake only, for the busy retry of a walk refused by a lease,
/// or for the backoff after failed rounds. The busy retry wins when both are due, as its deadline is the shorter.
pub(crate) fn wait_reason(busy: Option<Duration>, backoff: Option<Duration>) -> &'static str {
    match (busy, backoff) {
        (Some(busy), Some(backoff)) if backoff < busy => "backoff",
        (Some(_), _) => "busy_retry",
        (None, Some(_)) => "backoff",
        (None, None) => "idle",
    }
}

/// The trigger of the round after a wait that ended as `woke` with the waker's tag `by`, for the wait's `reason`: the tag
/// when a wake ended it, else the wait's own reason (the busy retry or the backoff came due).
pub(crate) fn trigger_of(woke: &Woke, by: Option<&'static str>, reason: &'static str) -> &'static str {
    match woke {
        Woke::Work => by.unwrap_or(pg_jobs::service::UNSPECIFIED),
        Woke::Idle | Woke::Quit => reason,
    }
}

/// Milliseconds of `d`, saturated, for the records.
fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

impl Inner {
    /// The lane's thread: rounds, one after another, each started by a request, a wake, the busy retry or the backoff
    /// after a failed round.
    ///
    /// Each wait between rounds is a `lane.wait` record (its `reason`, its deadline, how it ended, who woke it and how long
    /// it took), and each admission that waited is a `lane.admit` record (a hold or a removal's park, its key, the holds,
    /// how long), so the time between two rounds is accounted for in the log.
    pub(crate) fn run(&self, waker: &Waker<'_>) {
        // One connection for every round; after a round that failed, a new one.
        let mut catalog: Option<Catalog> = None;
        // A round stopped by a new request starts the next one at once: the request is already queued.
        let mut again = false;
        // The rounds failed in a row: the next is tried after the backoff they make, or at once on a wake. A round that
        // runs to its end resets it; a preempted one leaves it.
        let mut failures: u32 = 0;
        // The state (volumes and passes) the last failed round ran under: a round under that same state, once the lane has
        // failed `DEMOTE_AFTER` rounds in a row, is a repeat and its spans are at debug (`Streak`).
        let mut failed_in: Option<(VolumeSet, PassMask)> = None;
        // When the lane last said that its rounds keep failing (`round_failed`).
        let mut repeated_at: Option<Instant> = None;
        // The lane's rounds so far, and what started the next one.
        let mut n: u64 = 0;
        let mut by: &'static str = "again";
        loop {
            if !again {
                // Going idle: what the lane learned of its drive is kept (when it learned something new).
                self.save_profiles();
                // One deadline: the busy retry while a walk waits for a lease, the backoff while rounds fail.
                let busy = (!self.busy().is_empty()).then_some(BUSY_RETRY);
                let backoff = failure_backoff(failures);
                let reason = wait_reason(busy, backoff);
                let deadline = earliest(busy, backoff);
                let began = Instant::now();
                let woke = waker.wait_for(deadline, reason);
                let woken_by = waker.woken_by();
                by = trigger_of(&woke, woken_by, reason);
                // A lease held elsewhere retries every few seconds for as long as it is held: those waits are debug, the rest
                // info (one per round at most).
                let (lane, wakes, waited_ms, deadline_ms) =
                    (self.number, waker.wakes(), ms(began.elapsed()), deadline.map(ms));
                if reason == "busy_retry" && woke == Woke::Idle {
                    tracing::debug!(lane, reason, deadline_ms, failures, woke = ?woke, woken_by, wakes, waited_ms, "lane.wait");
                } else {
                    tracing::info!(lane, reason, deadline_ms, failures, woke = ?woke, woken_by, wakes, waited_ms, "lane.wait");
                }
                if woke == Woke::Quit {
                    return;
                }
            }
            again = false;
            // The round is admitted in one step under the lane's lock (`Control::begin_round`). A held lane waits for its
            // hold to end (a crop or a cut works on its volumes meanwhile), and a removal parks the lanes on its folder's
            // volumes until it has hidden the folder's files, so a lane on one waits here, before any work (section 1, D5
            // and D6). The stop the last request set is cleared at admission, as each request queued its work. A quit ends
            // the lane. The park that blocked it first is kept for the admission's record.
            let park_key: std::cell::RefCell<Option<String>> = std::cell::RefCell::new(None);
            let blocked = || {
                let key = self.shared.parks.blocker(&self.shared.lane_volumes(self.number));
                let blocked = key.is_some();
                if blocked && park_key.borrow().is_none() {
                    *park_key.borrow_mut() = key;
                }
                #[cfg(test)]
                if blocked {
                    self.shared.hooks.count_parked_round();
                }
                blocked
            };
            let Some(round) = self.ctl.begin_round(&blocked, &|| waker.quitting()) else {
                return;
            };
            if let Some(waited) = round.waited() {
                tracing::info!(
                    lane = self.number,
                    reason = waited.reason.name(),
                    park_key = park_key.borrow().as_deref(),
                    holds = waited.holds,
                    waited_ms = ms(waited.waited),
                    "lane.admit"
                );
            }
            self.requeue_busy();
            let state = (self.shared.lane_volumes(self.number), self.shared.passes.get());
            let streak = streak_of(failures, failed_in.as_ref(), &state);
            n = n.saturating_add(1);
            let trigger = Trigger { n, by, again: by == "again", scans: self.scans().len() };
            let outcome = self.round_caught(&mut catalog, streak, trigger);
            by = "again";
            drop(round);
            let end = match outcome {
                // A round that ran to its end is the end of a failed one's notice, and of the backoff.
                Ok(Step::Done) => {
                    failures = 0;
                    repeated_at = None;
                    RoundEnd::Done
                }
                // A preempted round is not a failure, and clears none: the next round runs at once.
                Ok(Step::Preempted) => {
                    again = true;
                    self.shared.round_ended(self.number);
                    continue;
                }
                Err(fault) => {
                    failures = failures.saturating_add(1);
                    failed_in = Some(state);
                    self.round_failed(failures, fault.class(), fault.text(), &mut repeated_at);
                    match fault {
                        Fault::Failed(error) => RoundEnd::Failed(error),
                        Fault::Panicked(message) => RoundEnd::Panicked(message),
                        Fault::Said => RoundEnd::Said,
                    }
                }
            };
            self.shared.tally.round(self.number, end);
            self.shared.round_ended(self.number);
        }
    }

    /// A round, with a panic in it caught: the lane reports it (the inbox through the tally, and the log through the panic
    /// hook) and goes on with the next request. A round whose pass said its own failure is a failure too (`Fault::Said`).
    fn round_caught(
        &self,
        catalog: &mut Option<Catalog>,
        streak: Streak,
        trigger: Trigger,
    ) -> std::result::Result<Step, Fault> {
        match panics::catch(AssertUnwindSafe(|| self.round_with(catalog, streak, trigger))) {
            Ok(Ok(Ran { said: true, .. })) => Err(Fault::Said),
            Ok(Ok(Ran { step, said: false })) => Ok(step),
            Ok(Err(e)) => Err(Fault::Failed(tidy(&pg_model::error::chain(&e), ERROR_CAP))),
            Err(panic) => {
                // The connection a panicking pass held is not trusted: the next round opens a new one.
                *catalog = None;
                Err(Fault::Panicked(panics::message(&*panic).to_string()))
            }
        }
    }

    /// Logs a failed round, `failures` in a row: a warn at the first, tenth and hundredth, and from the `DEMOTE_AFTER`th on
    /// a `repeated` record every [`REPEATED_EVERY`] while the failures repeat.
    fn round_failed(&self, failures: u32, class: &'static str, error: &str, repeated_at: &mut Option<Instant>) {
        if matches!(failures, 1 | 10 | 100) {
            tracing::warn!(lane = self.number, failures, class, error, "a round failed");
        }
        if failures >= DEMOTE_AFTER && repeated_at.is_none_or(|at| at.elapsed() >= REPEATED_EVERY) {
            tracing::info!(lane = self.number, repeated = failures, class, error, "the lane's rounds keep failing");
            *repeated_at = Some(Instant::now());
        }
    }

    /// One round with no trigger of its own (a test's): [`Inner::round_with`].
    #[cfg(test)]
    pub(crate) fn round(&self, conn: &mut Option<Catalog>, streak: Streak) -> Result<Ran> {
        self.round_with(conn, streak, Trigger::default())
    }

    /// One round: the passes in order, on the connection the lane keeps between rounds. A pass that fails does not stop
    /// the others (`schedule::round`); the round returns the first error. `trigger` says what started it, for its span.
    pub(crate) fn round_with(&self, conn: &mut Option<Catalog>, streak: Streak, trigger: Trigger) -> Result<Ran> {
        let volumes = self.shared.lane_volumes(self.number);
        // The passes this round runs: the set the job holds now (`Runner::set_passes`), in round order. A pass left out is
        // not run, and what it owes stays owed for the next round that runs it.
        let mask = self.shared.passes.get();
        // The round's span in the log: the passes it runs are its children, and the catalog's open is timed apart. While the
        // lane's rounds keep failing it is at debug (`Streak::demoted`). It owns the tallies of what its thread does outside
        // a pass (`tally_scope`), so the open's and the checkpoint's transactions are not dropped.
        // The round's event (its step) goes at the round span's level, so a demoted round's is at debug with its span.
        let round = if streak.demoted {
            pg_span::pg_span!(
                tracing::Level::DEBUG,
                "round",
                lane = self.number,
                n = trigger.n,
                trigger = trigger.by,
                again = trigger.again,
                scans = trigger.scans,
                mask = ?mask,
                volumes = ?volumes,
                failures = streak.failures,
                tally_scope = true
            )
        } else {
            pg_span::pg_span!(
                tracing::Level::INFO,
                "round",
                lane = self.number,
                n = trigger.n,
                trigger = trigger.by,
                again = trigger.again,
                scans = trigger.scans,
                mask = ?mask,
                volumes = ?volumes,
                failures = streak.failures,
                tally_scope = true
            )
        };
        let _round = round.enter();
        let open = pg_span::pg_span!(tracing::Level::DEBUG, "round.open").entered();
        let mut catalog = match conn.take() {
            Some(c) => c,
            None => Catalog::open_for(&self.shared.catalog_path, PATH_RULES, Role::Lane, "lane.round")?,
        };
        drop(open);
        #[cfg(test)]
        self.shared.hooks.at_round(&volumes);
        let mut said = false;
        let step = {
            let mut cx =
                Cx { inner: self, catalog: &mut catalog, said: &mut said, import_reads: None, demoted: streak.demoted };
            let (mut scans, mut import, mut thumbs, mut placeholders) =
                (passes::Scans, passes::Import, passes::Thumbs, passes::Placeholders);
            let (mut hashes, mut pairing, mut borders) = (passes::Hashes, passes::Pairing, passes::Borders);
            let mut list: Vec<&mut dyn Pass<Cx<'_>>> = Vec::with_capacity(PassKind::ALL.len());
            if mask.contains(PassKind::Scans) {
                list.push(&mut scans);
            }
            if mask.contains(PassKind::Import) {
                list.push(&mut import);
            }
            if mask.contains(PassKind::Thumbs) {
                list.push(&mut thumbs);
            }
            if mask.contains(PassKind::Placeholders) {
                list.push(&mut placeholders);
            }
            if mask.contains(PassKind::Hashes) {
                list.push(&mut hashes);
            }
            if mask.contains(PassKind::Pairing) {
                list.push(&mut pairing);
            }
            if mask.contains(PassKind::Borders) {
                list.push(&mut borders);
            }
            // A pass the mask leaves out leaves a trace: its work stays owed, and the log says why it did not run.
            for kind in PassKind::ALL.iter().filter(|kind| !mask.contains(**kind)) {
                tracing::debug!(lane = self.number, pass = ?kind, "pass skipped by mask");
            }
            schedule::round(&mut list, &mut cx, |cx| cx.inner.ctl.stop_requested())
        };
        let step_name = match &step {
            Ok(Step::Done) => "done",
            Ok(Step::Preempted) => "preempted",
            Err(_) => "failed",
        };
        if streak.demoted {
            tracing::debug!(step = step_name, "round: the step ends");
        } else {
            tracing::info!(step = step_name, "round: the step ends");
        }
        // The round's writes are in the WAL: this thread moves them into the file at the end of its work, so no writer's
        // commit pays for the checkpoint. A round that failed is checkpointed too. The checkpoint is one statement the SQLite
        // handler cannot see into, so it is named as a statement, and its span is always on (a stall in it must show). Its
        // result (SQLite's row: busy, the WAL's frames and the frames moved, and the WAL's bytes before and after) is the
        // catalog's `catalog.checkpoint` record inside the span, with the caller `lane.round`.
        let checked = {
            let _checkpoint = pg_span::pg_span!(tracing::Level::INFO, "round.checkpoint", lane = self.number).entered();
            catalog.checkpoint_passive_by("lane.round").map(|_| ())
        };
        *conn = Some(catalog);
        let step = step?;
        checked?;
        Ok(Ran { step, said })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The backoff after failed rounds in a row: none before a failure, then 5, 10, 20, 40 and 60 seconds, and 60 from
    /// then on, with no give-up and no overflow at any count.
    #[test]
    fn the_backoff_doubles_from_five_seconds_to_a_minute_and_stays() {
        let secs = |n| failure_backoff(n).map(|d| d.as_secs());
        assert_eq!(secs(0), None);
        assert_eq!([1, 2, 3, 4, 5, 6].map(secs), [5, 10, 20, 40, 60, 60].map(Some));
        assert_eq!(secs(u32::MAX), Some(60));
    }

    /// The lane's deadline is the earliest of the busy retry and the backoff, either of which may be absent.
    #[test]
    fn the_deadline_is_the_earliest_of_the_two() {
        let s = Duration::from_secs;
        assert_eq!(earliest(Some(s(5)), Some(s(60))), Some(s(5)));
        assert_eq!(earliest(None, Some(s(10))), Some(s(10)));
        assert_eq!(earliest(Some(s(5)), None), Some(s(5)));
        assert_eq!(earliest(None, None), None);
    }

    /// A lane's wait is named by the deadline that ends it first: the busy retry, the backoff, or none (a wake only).
    #[test]
    fn a_wait_is_named_by_its_earliest_deadline() {
        let s = Duration::from_secs;
        assert_eq!(wait_reason(None, None), "idle");
        assert_eq!(wait_reason(Some(s(5)), None), "busy_retry");
        assert_eq!(wait_reason(None, Some(s(10))), "backoff");
        assert_eq!(wait_reason(Some(s(5)), Some(s(60))), "busy_retry", "the busy retry comes first");
        assert_eq!(wait_reason(Some(s(5)), Some(s(5))), "busy_retry", "a tie is the busy retry");
        assert_eq!(wait_reason(Some(BUSY_RETRY), failure_backoff(1)), "busy_retry");
    }

    /// The round after a wait is triggered by the waker's tag when a wake ended the wait, and by the wait's own reason
    /// when its time came; a wake with no tag is the unspecified one.
    #[test]
    fn a_round_is_triggered_by_the_wake_or_by_the_wait_that_came_due() {
        assert_eq!(trigger_of(&Woke::Work, Some("route"), "idle"), "route");
        assert_eq!(trigger_of(&Woke::Work, None, "idle"), pg_jobs::service::UNSPECIFIED);
        assert_eq!(trigger_of(&Woke::Idle, None, "busy_retry"), "busy_retry");
        assert_eq!(trigger_of(&Woke::Idle, Some("stale"), "backoff"), "backoff");
    }

    /// A round is demoted once `DEMOTE_AFTER` rounds have failed in a row under the state it runs under: not before, not
    /// under a changed state, and not with no failure at all.
    #[test]
    fn three_failures_in_a_row_under_one_state_demote_the_round() {
        let (under, other) = ("volumes and passes", "other volumes");
        assert!(!streak_of(DEMOTE_AFTER - 1, Some(&under), &under).demoted, "two failures are not a repeat");
        let demoted = streak_of(DEMOTE_AFTER, Some(&under), &under);
        assert!(demoted.demoted && demoted.failures == DEMOTE_AFTER);
        assert!(!streak_of(DEMOTE_AFTER, Some(&under), &other).demoted, "a changed state is a new round");
        assert!(!streak_of(DEMOTE_AFTER, None, &under).demoted, "a round after no failure is not demoted");
    }
}
