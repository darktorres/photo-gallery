//! A lane's state: the data its thread, its passes and the coordinator share. The thread that runs the rounds is `lane`,
//! the passes are `passes`, and the coordinator routes requests to a lane through this state. A leaf of the lane's
//! layers: it names nothing above it, so the passes can take `&Inner` without the thread that calls them.

use std::collections::VecDeque;
#[cfg(test)]
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use pg_jobs::control::Control;
use pg_jobs::pipeline::{Options, Readers, Tuning};
use pg_jobs::tuner::{Decision, MAX_READERS, TunerConfig};
use pg_model::ids::RootId;
use pg_model::location::Location;
use pg_model::notice::{FilePass, Notice};
use pg_model::size::ThumbHeight;
use pg_platform::clock::unix_now;
use pg_platform::drive::Drive;
use pg_platform::mounts::MountTable;
use pg_thumbs::LedgerOutcome;

use crate::shared::Shared;
use crate::tuning::{Binding, LaneTuner, TunedPass};

/// What a lane hands the coordinator: news it cannot decide alone, since the coordinator owns the lanes and the roots' answers.
pub(crate) enum Handed {
    /// A folder whose volume was offline when its walk was refused. The coordinator holds the folder while its root's fingerprint
    /// still holds the refusal, taken from `table`: the table the walk saw, not one read later, so a volume that came back in
    /// between is not mistaken for an offline one.
    Refused { path: Location, table: Arc<MountTable> },
    /// A folder whose walk failed (`ScanError::Failed`): the coordinator asks the mounted roots of its lane again.
    Failed { path: Location },
    /// A first import's walk made again the indexes it had set aside (`pg_catalog::Catalog::indexes_built`): the passes
    /// other lanes skipped meanwhile can run, so every lane is woken.
    IndexesBuilt,
}

/// The hook a lane hands its news through: the coordinator's, which records the news and wakes itself.
pub(crate) type Hand = Arc<dyn Fn(Handed) + Send + Sync>;

/// A lane's state, shared by its thread and by whoever routes to it (the coordinator, the runner's requests).
pub(crate) struct Inner {
    pub(crate) shared: Arc<Shared>,
    /// The lane's number, as the tally knows it.
    pub(crate) number: usize,
    /// This lane's control: a child of the run's root (`Control::lane`), with its own stop, pause and holds.
    pub(crate) ctl: Arc<Control>,
    /// The lane's drive for people (`E:`), empty when it can't be told (see [`Inner::label`]).
    label: Mutex<String>,
    /// The roots this lane's passes read: the lane's roots on mounted volumes (D18). The coordinator gives them.
    roots: Mutex<Vec<RootId>>,
    /// The folders to walk, in order: the coordinator routes each request here.
    scans: Mutex<VecDeque<Location>>,
    /// The folder a scan is walking now (`Runner::stop_scans_under`).
    pub(crate) scanning: Mutex<Option<Location>>,
    /// The scans refused because another walk of an overlapping folder held its lease: back in the queue at the next
    /// round, which comes by the busy retry (`lane::BUSY_RETRY`) at the latest.
    busy: Mutex<Vec<Location>>,
    /// The folders whose walks lost their lease, each with the losses in a row (section 5): a complete walk ends the run.
    losses: Mutex<Vec<(Location, u32)>>,
    /// The lane's tuners, one per pass kind, and its drive (`tuning`).
    tuning: Mutex<LaneTuner>,
    /// The reads in flight its last tuned pass let through (0: none yet), for the lane's progress.
    readers_now: Arc<AtomicUsize>,
    /// The volume this lane is reading in a non-resumable full read (`None` when it is reading none). Nothing sets it until the
    /// MFT plan's full read exists: the coordinator then keeps the lane through a change that does not touch that volume
    /// (`coordinator::guards_full_read`, `change_keeps_full_read`), so the read is not restarted.
    full_read: Mutex<Option<u64>>,
    /// Where the lane hands the coordinator its news (`Handed`).
    hand: Hand,
}

impl Inner {
    pub(crate) fn new(shared: Arc<Shared>, number: usize, ctl: Arc<Control>, hand: Hand) -> Inner {
        Inner {
            shared,
            number,
            ctl,
            label: Mutex::new(String::new()),
            // A new lane reads nothing until the coordinator gives it its roots (`LANE_FORMATION_PLAN.md`, Phase 2).
            roots: Mutex::new(Vec::new()),
            scans: Mutex::new(VecDeque::new()),
            scanning: Mutex::new(None),
            busy: Mutex::new(Vec::new()),
            losses: Mutex::new(Vec::new()),
            tuning: Mutex::new(LaneTuner::new(TunerConfig::default())),
            readers_now: Arc::new(AtomicUsize::new(0)),
            full_read: Mutex::new(None),
            hand,
        }
    }

    /// Hands the coordinator `handed` (the hook wakes it).
    pub(crate) fn hand(&self, handed: Handed) {
        (self.hand)(handed);
    }

    /// The volume this lane is reading in a non-resumable full read, if it is. Always `None` until the MFT plan's full read
    /// sets it (the seam the coordinator's guards read).
    pub(crate) fn full_read(&self) -> Option<u64> {
        *self.full_read.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sets the volume the lane reads non-resumably (the tests stand for the MFT plan's full read).
    #[cfg(test)]
    pub(crate) fn set_full_read(&self, volume: Option<u64>) {
        *self.full_read.lock().unwrap_or_else(PoisonError::into_inner) = volume;
    }

    /// The run's pass options, with no tuner: for a pass that reads no file through the readers (the pairing).
    pub(crate) fn base_options(&self) -> Options {
        self.shared.options.clone()
    }

    /// Pass options for this lane's `pass`, below normal: [`Inner::base_options`], with the lane's tuner for the pass
    /// kind, unless the run pinned its readers.
    pub(crate) fn options(&self, pass: TunedPass) -> Options {
        let mut opts = self.base_options();
        if self.shared.pinned {
            return opts;
        }
        let tuner = self.tuning().tuner(pass, self.shared.profiles.as_deref(), unix_now());
        let first = tuner.lock().unwrap_or_else(PoisonError::into_inner).target().get();
        self.readers_now.store(first, Ordering::Relaxed);
        let readers_now = self.readers_now.clone();
        let log = self.shared.on_tuning.clone();
        let number = self.number;
        let drive = self.label();
        let on_change = move |decision: Decision| {
            readers_now.store(decision.target.get(), Ordering::Relaxed);
            if let Some(log) = &log {
                log(&format!(
                    "lane {number} ({drive}) {}: {} readers ({})",
                    pass.name(),
                    decision.target,
                    decision.reason.name()
                ));
            }
        };
        opts.readers = Readers::Auto(Tuning { max: MAX_READERS, tuner, on_change: Some(Arc::new(on_change)) });
        opts
    }

    fn tuning(&self) -> MutexGuard<'_, LaneTuner> {
        self.tuning.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Binds the lane's tuners to `drive` (the coordinator's probe of its roots): a different drive starts them again.
    /// Whether the drive changed.
    pub(crate) fn bind_drive(&self, drive: Option<&Drive>) -> bool {
        self.tuning().bind(drive.map(Binding::of))
    }

    /// The reads in flight the lane's last tuned pass let through, if one ran.
    pub(crate) fn readers_now(&self) -> Option<usize> {
        Some(self.readers_now.load(Ordering::Relaxed)).filter(|&n| n > 0)
    }

    /// Keeps what the lane learned of its drive in the run's store, if it has one and the run is not pinned: when the
    /// lane goes idle, and when it is retired. A failed write is not the lane's failure: the profile is a hint, so it is a
    /// `warn` record (`lane.profiles`) and the lane goes on. The write is a debug span of its own (`lane.profiles`): it
    /// reads and writes a file, so a slow disk shows there and not as the lane's idle time.
    pub(crate) fn save_profiles(&self) {
        if self.shared.pinned {
            return;
        }
        if let Some(store) = &self.shared.profiles {
            let _span = pg_span::pg_span!(tracing::Level::DEBUG, "lane.profiles", lane = self.number).entered();
            let written = self.tuning().write(store.as_ref(), unix_now());
            if let Err(error) = written {
                tracing::warn!(lane = self.number, error = %error, "lane.profiles: the drive profiles were not kept");
            }
        }
    }

    /// The roots this lane's passes read (D18: the roots on mounted volumes, given by the coordinator).
    pub(crate) fn roots(&self) -> Vec<RootId> {
        self.roots.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Gives the lane its roots; a round in progress keeps the ones it began with.
    pub(crate) fn set_roots(&self, roots: Vec<RootId>) {
        *self.roots.lock().unwrap_or_else(PoisonError::into_inner) = roots;
    }

    /// The folders to walk. A holder that panicked left it whole (a request is pushed or popped, or not).
    pub(crate) fn scans(&self) -> MutexGuard<'_, VecDeque<Location>> {
        self.scans.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the walk of `path` is the one under way in this lane (`scanning`).
    pub(crate) fn walking(&self, path: &Location) -> bool {
        self.scanning.lock().unwrap_or_else(PoisonError::into_inner).as_ref() == Some(path)
    }

    /// Puts `path` at the front of the queue, once: a walk stopped early goes back first, and a request for the same folder
    /// queued meanwhile is the same walk, not a second one.
    pub(crate) fn push_front_scan(&self, path: Location) {
        let mut scans = self.scans();
        scans.retain(|queued| *queued != path);
        scans.push_front(path);
    }

    /// The scans refused by another walk's lease, waiting for their retry.
    pub(crate) fn busy(&self) -> MutexGuard<'_, Vec<Location>> {
        self.busy.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The walk of `path` was refused by another walk's lease: it is tried again later (the busy retry).
    pub(crate) fn walk_busy(&self, path: Location) {
        let mut busy = self.busy();
        if !busy.contains(&path) {
            busy.push(path);
        }
    }

    /// The walk of `path` lost its lease: the losses of its walks in a row, this one counted.
    pub(crate) fn lease_lost(&self, path: &Location) -> u32 {
        let mut losses = self.losses.lock().unwrap_or_else(PoisonError::into_inner);
        match losses.iter_mut().find(|(lost, _)| lost == path) {
            Some((_, count)) => {
                *count = count.saturating_add(1);
                *count
            }
            None => {
                losses.push((path.clone(), 1));
                1
            }
        }
    }

    /// A walk of `path` completed: the run of its lost leases ends.
    pub(crate) fn lease_kept(&self, path: &Location) {
        self.losses.lock().unwrap_or_else(PoisonError::into_inner).retain(|(lost, _)| lost != path);
    }

    /// The scans refused by a lease go back to the end of the queue, for this round to try again.
    pub(crate) fn requeue_busy(&self) {
        let busy = std::mem::take(&mut *self.busy());
        if !busy.is_empty() {
            tracing::debug!(lane = self.number, retried = busy.len(), "walks refused by a lease are tried again");
        }
        let mut scans = self.scans();
        for path in busy {
            if !scans.contains(&path) {
                scans.push_back(path);
            }
        }
    }

    /// Everything the lane holds, given up when it is retired: its queued and refused scans, for the coordinator to route.
    pub(crate) fn take_scans(&self) -> Vec<Location> {
        let mut all: Vec<Location> = self.scans().drain(..).collect();
        all.append(&mut self.busy());
        all
    }

    pub(crate) fn notify(&self, notice: Notice) {
        self.shared.notices.post(notice);
    }

    /// A pass couldn't read `unreadable` of its files, and `complete` says whether it read the rest (`Tally::files_read`).
    pub(crate) fn files_read(&self, pass: FilePass, unreadable: usize, complete: bool) {
        let drive = self.label();
        self.shared.tally.files_read(self.number, &drive, pass, unreadable, complete);
    }

    /// The lane's drive for people (`E:`), set by the coordinator when it plans the lanes; empty when it can't be told.
    pub(crate) fn label(&self) -> String {
        self.label.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Sets the lane's drive label (see [`Inner::label`]).
    pub(crate) fn set_label(&self, label: String) {
        *self.label.lock().unwrap_or_else(PoisonError::into_inner) = label;
    }

    /// The thumbnail cache is full at `height`, after `made` thumbnails (`Tally::cache_full`).
    pub(crate) fn cache_full(&self, height: ThumbHeight, made: usize) {
        self.shared.tally.cache_full(self.number, height, made);
    }

    /// The thumbnails pass ended with the cache not full (`Tally::cache_room`).
    pub(crate) fn cache_room(&self) {
        self.shared.tally.cache_room(self.number);
    }

    /// The thumbnails' failure ledger write came to `outcome` (`Tally::ledger`).
    pub(crate) fn ledger_written(&self, outcome: LedgerOutcome) {
        self.shared.tally.ledger(self.number, outcome);
    }

    pub(crate) fn scanned(&self) {
        self.shared.scanned();
    }

    pub(crate) fn imported(&self) {
        self.shared.imported();
    }
}

#[cfg(test)]
mod pin_tests {
    use super::*;
    use crate::shared::{Pins, pinned_options};
    use pg_jobs::pipeline::{self, SizeRefused};
    use pg_platform::priority::Priority;

    fn n(count: usize) -> NonZeroUsize {
        NonZeroUsize::new(count).unwrap()
    }

    #[test]
    fn unpinned_options_are_sized_for_a_tuned_pass_below_normal() {
        let opts = pinned_options(Pins::default()).unwrap();
        let workers = pipeline::default_workers();
        assert_eq!((opts.readers.max(), opts.workers), (MAX_READERS, workers));
        assert_eq!(Some(opts.slots), Options::slots(MAX_READERS, workers));
        assert_eq!(opts.priority, Priority::BelowNormal);
    }

    #[test]
    fn pinned_counts_replace_the_defaults_and_the_slots_follow() {
        let pins = Pins { readers: Some(n(3)), workers: Some(n(2)) };
        let opts = pinned_options(pins).unwrap();
        assert_eq!((opts.readers.max(), opts.workers), (n(3), n(2)));
        assert_eq!(Some(opts.slots), Options::slots(n(3), n(2)));
    }

    #[test]
    fn pinned_counts_out_of_range_are_refused() {
        let pins = Pins { readers: None, workers: Some(n(pg_jobs::pipeline::MAX_SLOTS)) };
        assert_eq!(pinned_options(pins).err(), Some(SizeRefused::TooManySlots));
    }
}
