//! Writing the user's changes into the files themselves: ratings as `XMP:Rating` (ExifTool), turns
//! losslessly (`pg_edit::rotate`). The catalog changed already when the user acted; this catches the files up,
//! from the `file_writes` queue, so a write survives quitting and a file that is offline waits for its drive.
//!
//! Files keep their NTFS identity, which is the catalog's identity for them. Writing a temp file and
//! renaming it over the original (what `exiftool -overwrite_original` and jpegtran-based tools do) would make the
//! file new to the catalog, and lose its rating. So every write has two steps:
//! 1. the new content is written, complete, to a temp file beside the original (one per kind of write), from the file
//!    as it was read; the temp is synced to disk;
//! 2. the original is opened for the copy, denying other writers, and checked to be as it was read (another program's
//!    save in between fails the attempt, and the next one reads the file again). Only then does the temp's path go in
//!    the queue row, with the temp's BLAKE3 and the original's (size, mtime) as they were read (`TempRecord`), all made
//!    durable: from there the original may be part-written. The temp is copied into it in place, the queue records the
//!    write, and the temp is deleted.
//!
//! A crash or a failure during step 2 leaves the row with its temp set: the next attempt (and the next start) finishes
//! the copy from it when the temp is the content its record hashes to. Otherwise the original says what the copy left:
//! the new content (the write is recorded as done), the content as it was read (the write is made again from the file),
//! or neither, in which case the file is told as possibly incomplete (`Notice::WriteCopyLost`) and the write is dropped.
//! A recorded temp is never deleted before the write is recorded, except on that last path, where no copy of the
//! content is left that could be made into the file.
//!
//! What the user is told is posted here, where it changes, through the writer's [`NoticeSink`]: its latest failure
//! (`write-failed`, kept until the next success or until the write it names is dropped; [`write_failed_notice`]), and
//! the writes it dropped because their files went (`write-dropped`, an event).

#![forbid(unsafe_code)]

use pg_model::ids::FileId;
use pg_model::orientation::Orientation;
use pg_model::turns::Turns;
use std::collections::BTreeMap;
use std::fs::File;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use pg_catalog::queue::{Answer, Job, MAX_ATTEMPTS, Rewrite, TempRecord, WriteEffect};
use pg_catalog::{Catalog, Role, WriteTarget};
use pg_edit::rotate::{Outcome, rotate};
use pg_exiftool::ExifTool;
use pg_jobs::NoticeSink;
use pg_jobs::events::{Bus, Watch};
use pg_jobs::panics;
use pg_jobs::service::{Notifier, Service, Waker, Woke};
use pg_metadata::{self, Meta, MetaScratch, patch_orientation};
use pg_model::analysis::FileHash;
use pg_model::format::Format;
use pg_model::job::{Cause, Change};
use pg_model::location::{Location, ShowLocation};
use pg_model::media::Kind;
use pg_model::notice::{ERROR_CAP, Notice, Trigger, tidy};

use pg_model::write::{Write, WriteError, WriteKind};
use pg_platform::clock::unix_now;
use pg_platform::file::Staged;
use pg_platform::mounts::{MountTable, Mounts};
use pg_platform::names::disk_path;
use pg_platform::names::set_path;
use pg_platform::native::NativePath;
use pg_thumbcache::{Made, ThumbCache};

mod error;
#[cfg(any(test, feature = "fault"))]
pub mod fault;
mod file;
pub mod input;

mod inplace;
mod prober;

pub use error::{Error, Result};
use error::{copy_started_temp, io_kind};

use file::{SNIFF_BYTES, copy_into, hash_file, read_head, remove_temp_file, stat, sync};
pub use file::{discard_temps, temp_of};
pub use inplace::{ReplaceError, replace};
use input::Inputs;
use prober::{PROBE_WAIT, Prober};

/// A rating is written once it has been left alone this long, so quick changes (triage) coalesce.
const SETTLE_SECS: i64 = 2;
/// The longest the writer waits without a wake: the idle check of the queue (retries), and the cap of every wait for a
/// parked folder's probe (`prober::wait_for`), so a clock that jumps is noticed within it.
const IDLE_CHECK: Duration = Duration::from_secs(30);

/// What the app shows about the queue.
#[derive(Clone, Default)]
pub struct WriteStatus {
    /// The writes queued, and not yet done.
    pub queued: u64,
    /// The latest failure, until the next success (or until the write it names is dropped), which the app words.
    pub error: Option<WriteError>,
    /// The file `error` is about, when it is a job's.
    pub error_file: Option<FileId>,
    /// Queued writes dropped so far because their file left the library (marked missing, or no longer listed).
    pub dropped: u64,
    /// The kind of the latest of them.
    pub last_dropped: Option<WriteKind>,
    /// The latest thumbnail that couldn't follow a rewritten file (the cache busy or closing), which the app words.
    pub thumbnail_error: Option<pg_model::notice::ThumbnailLag>,
}

/// The English words of a write error, for the command line and the queue's `error` column; the app words it through
/// `pg-wording`. (`WriteError` itself holds the facts, in the model.)
pub fn write_error_words(error: &WriteError) -> String {
    match error {
        WriteError::Failed(cause) => cause.to_string(),
        WriteError::CopyIncomplete { file, temp, cause } => format!(
            "{file} may be incomplete: copying its change into it failed ({cause}); the whole new content is in {temp}"
        ),
    }
}

/// The notice of the writer's failure `error`: its cause (a panic's message, or the error's text, capped as a notice
/// holds it), and for a copy that may be incomplete, the file and its copy.
pub fn write_failed_notice(error: &WriteError) -> Notice {
    let (cause, file, temp) = match error {
        WriteError::Failed(cause) => (cause, None, None),
        WriteError::CopyIncomplete { file, temp, cause } => (cause, Some(file.clone()), Some(temp.clone())),
    };
    let (error, panicked) = match cause {
        Cause::Error(text) => (tidy(text, ERROR_CAP), false),
        Cause::Panicked(message) => (tidy(message, ERROR_CAP), true),
    };
    Notice::WriteFailed { error, panicked, file, temp }
}

/// The writes a drain dropped because their files went, not yet told: how many, and the kind of the latest.
#[derive(Default)]
struct Dropped {
    count: u64,
    last: Option<WriteKind>,
}

/// The original a write changes, in the three forms its steps take: its disk path (std's calls), its path for the
/// system's open that denies other writers, and its path as the messages show it.
#[derive(Clone, Copy)]
struct Original<'a> {
    path: &'a Path,
    native: &'a NativePath,
    shown: &'a str,
}

/// The copy of a fresh job into its original, once its temp is recorded: the original, open for the copy; the temp that
/// holds the new content (streamed into the original, never held whole); the file's (size, mtime) as it was read; the
/// BLAKE3 of the new bytes (the temp's record); and the EXIF tag the new bytes carry, for a turn (`None` for a rating).
struct CopyInto<'a> {
    file: File,
    temp: &'a Path,
    before: (u64, i64),
    hash: FileHash,
    exif: Option<Orientation>,
}

struct Inner {
    catalog_path: PathBuf,
    /// The ExifTool program the writes start: read once, when the writer starts.
    exiftool: pg_exiftool::Program,
    /// Where the copies of the originals ExifTool reads are made (it never reads an original: `input`).
    inputs: Inputs,
    thumbs: Arc<ThumbCache>,
    status: Watch<WriteStatus>,
    /// Files turned so far: their pixels changed, so the app reloads them and the job re-analyzes them.
    turned: Watch<u64>,
    /// The files turned since the app last took them (`Writer::take_turned`): the job wakes the lanes of their volumes.
    turned_files: Mutex<Vec<FileId>>,
    /// Told what changed (`Change::Writes`, `Change::Turned`).
    changes: Arc<Bus<Change>>,
    /// Where what the user is told goes: the latest failure, and the writes dropped.
    notices: Arc<dyn NoticeSink>,
    /// Where the tests ask it to fail.
    #[cfg(any(test, feature = "fault"))]
    fault: Option<fault::Fault>,
    /// Whether a one-time fault has happened.
    #[cfg(any(test, feature = "fault"))]
    fault_fired: std::sync::atomic::AtomicBool,
    /// The prober of the parked folders and library folders (`prober`): its probes run on threads of their own, and
    /// it lives as long as the writer, so a probe in flight is not started again across drains.
    prober: Mutex<Prober>,
    /// Where the volumes are mounted: each job makes its file's full path from its location by the table as it is then
    /// (a drive plugged in, or taken out, while the writer runs).
    mounts: Arc<Mounts>,
}

impl Inner {
    /// Every change to the status goes through here: the latest failure is told when it comes or changes (once: the
    /// same failure again is not news), and its kept notice goes when it goes back to none (a write went through, or
    /// the write it names was dropped).
    fn update_status(&self, change: impl FnOnce(&mut WriteStatus)) {
        let error = self.status.update(|s| {
            let before = s.error.clone();
            change(s);
            (s.error != before).then(|| s.error.clone())
        });
        // Posted with the status let go: a post only queues.
        match error {
            Some(Some(error)) => self.notices.post(write_failed_notice(&error)),
            Some(None) => self.notices.resolve(Trigger::Status),
            None => {}
        }
        self.changes.publish(Change::Writes);
    }

    /// Tell the writes dropped since the last time, as one event.
    fn tell_dropped(&self, dropped: &mut Dropped) {
        let Dropped { count, last } = std::mem::take(dropped);
        if let Some(write) = last.filter(|_| count > 0) {
            self.notices.post(Notice::WriteDropped { write, count });
        }
    }

    fn turned_once(&self, file: FileId) {
        self.turned_files.lock().unwrap_or_else(PoisonError::into_inner).push(file);
        self.turned.update(|t| *t += 1);
        self.changes.publish(Change::Turned);
    }
}

/// The writer thread: wakes for the queue, and rechecks it every `IDLE_CHECK` (retries, offline drives).
pub struct Writer {
    inner: Arc<Inner>,
    service: Service,
}

impl Writer {
    /// Start the writer thread. What it changes is published on `changes` (`Change`), and what it tells the user goes to
    /// `notices`; `mounts` says where each file's volume is. An error if the thread can't be spawned.
    pub fn start(
        catalog_path: PathBuf,
        thumbs: Arc<ThumbCache>,
        changes: Arc<Bus<Change>>,
        notices: Arc<dyn NoticeSink>,
        mounts: Arc<Mounts>,
    ) -> Result<Writer> {
        Writer::spawn(Inner {
            inputs: Inputs::for_catalog(Some(&catalog_path))?,
            catalog_path,
            exiftool: pg_exiftool::Program::from_env(),
            thumbs,
            status: Watch::new(WriteStatus::default()),
            turned: Watch::new(0),
            turned_files: Mutex::new(Vec::new()),
            changes,
            notices,
            #[cfg(any(test, feature = "fault"))]
            fault: None,
            #[cfg(any(test, feature = "fault"))]
            fault_fired: std::sync::atomic::AtomicBool::new(false),
            prober: Mutex::new(Prober::new()),
            mounts,
        })
    }

    /// [`Writer::start`], with a writer that fails where `fault` says: for the tests of what a panic, or another
    /// program's save, does to it.
    #[cfg(any(test, feature = "fault"))]
    pub fn start_with_fault(
        catalog_path: PathBuf,
        thumbs: Arc<ThumbCache>,
        changes: Arc<Bus<Change>>,
        fault: fault::Fault,
        notices: Arc<dyn NoticeSink>,
        mounts: Arc<Mounts>,
    ) -> Result<Writer> {
        Writer::spawn(Inner {
            inputs: Inputs::for_catalog(Some(&catalog_path))?,
            catalog_path,
            exiftool: pg_exiftool::Program::from_env(),
            thumbs,
            status: Watch::new(WriteStatus::default()),
            turned: Watch::new(0),
            turned_files: Mutex::new(Vec::new()),
            changes,
            notices,
            fault: Some(fault),
            fault_fired: std::sync::atomic::AtomicBool::new(false),
            prober: Mutex::new(Prober::new()),
            mounts,
        })
    }

    fn spawn(inner: Inner) -> Result<Writer> {
        let inner = Arc::new(inner);
        let job = inner.clone();
        let span = pg_span::resident!("service.file_writer");
        let service = Service::start("file writer", span, move |waker| job.run(waker))
            .map_err(|e| Error::io("start the file writer", e))?;
        Ok(Writer { inner, service })
    }

    /// Something was queued.
    pub fn wake(&self) {
        self.service.wake_by("writeback.queued");
    }

    /// The drives changed: a drive that came back releases the rows parked on it (the writer's release is a level, so
    /// this only wakes it to look).
    pub fn mounts_changed(&self) {
        self.service.wake_by("writeback.mounts_changed");
    }

    /// Whether the writer thread is still running. A panic in a job is that job's failure and the writer goes on; a
    /// panic outside one (where it reads the queue) ends the thread, and whoever waits for the queue to empty stops
    /// waiting when this is `false`.
    pub fn is_running(&self) -> bool {
        self.service.is_running()
    }

    /// The queue's status, as the app shows it.
    pub fn status(&self) -> WriteStatus {
        self.inner.status.get()
    }

    /// The files turned since this was last called, taken: the app wakes the lanes of their volumes for them.
    pub fn take_turned(&self) -> Vec<FileId> {
        std::mem::take(&mut *self.inner.turned_files.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Counts files turned so far, for the app to notice.
    pub fn turned(&self) -> u64 {
        self.inner.turned.get()
    }

    /// Stop the thread after the write in progress (a queued write waits for the next start), and wait for it, for at
    /// most `timeout`. `false` if it is still running then: it ends with the process (dropping the writer waits for
    /// it), and a copy it was in is finished from its temp at the next start. Idempotent.
    pub fn stop(&self, timeout: Duration) -> bool {
        self.service.stop_within(timeout)
    }
}

impl Inner {
    fn run(&self, waker: &Waker<'_>) {
        let mut exiftool: Option<ExifTool> = None;
        // One connection for every drain; after a drain that failed, a new one.
        let mut catalog: Option<Catalog> = None;
        // Whether the stuck copies were given their attempts back (`Catalog::retry_write_copies`), once per start.
        let mut retried = false;
        while waker.wait_for(Some(IDLE_CHECK), "no write queued") != Woke::Quit {
            if let Err(e) = self.open_and_drain(waker, &mut catalog, &mut exiftool, &mut retried) {
                pg_platform::diag::failure("drain_failed", &format!("{e:#}"));
                self.update_status(|s| {
                    s.error = Some(WriteError::Failed(Cause::Error(format!("{e:#}"))));
                    s.error_file = None;
                });
            }
        }
    }

    /// One drain on the open catalog, or on one opened now. The first open of a start tries the stuck copies again.
    fn open_and_drain(
        &self,
        waker: &Waker<'_>,
        catalog: &mut Option<Catalog>,
        exiftool: &mut Option<ExifTool>,
        retried: &mut bool,
    ) -> Result<()> {
        let c = match catalog.take() {
            Some(c) => c,
            None => {
                Catalog::open_for(&self.catalog_path, pg_platform::native::PATH_RULES, Role::Pool, "writeback.drain")?
            }
        };
        if !*retried {
            let copies = c.retry_write_copies()?;
            // A job parked on a folder whose row a cascade removed is offered again (`release_orphan_parks`). The parked rows
            // below their offline mark are looked at again (`mark_parked_due`): a drive may be back, or a folder gone.
            let orphans = c.release_orphan_parks()?;
            tracing::debug!(copies, orphans, "writeback.retry");
            c.mark_parked_due()?;
            *retried = true;
        }
        self.drain(waker, &c, exiftool)?;
        *catalog = Some(c);
        Ok(())
    }

    /// Work through the queue until nothing is ready; then wait for what is still settling. The writes it dropped are
    /// told as one event, before it waits and when it ends.
    ///
    /// A panic in a job is that job's failure (`panics::guard`), counted as any other. A panic outside one is not
    /// caught: nothing would record it, so a writer kept running would meet it again at once. It ends the thread, which
    /// [`Writer::is_running`] reports.
    fn drain(&self, waker: &Waker<'_>, catalog: &Catalog, exiftool: &mut Option<ExifTool>) -> Result<()> {
        let mut dropped = Dropped::default();
        let mut failed_by_class: BTreeMap<&'static str, usize> = BTreeMap::new();
        let drained = self.drain_queue(waker, catalog, exiftool, &mut dropped, &mut failed_by_class);
        self.tell_dropped(&mut dropped);
        for (class, count) in &failed_by_class {
            tracing::warn!(class = *class, count = pg_model::num::count_u64(*count), "writeback.failed");
        }
        drained?;
        // The drain's writes are in the WAL: this thread moves them into the file at the end of its work (PASSIVE), so
        // no writer's commit pays for the checkpoint. After a failed drain the next one does it.
        let checkpoint = catalog.checkpoint_passive_by("writeback.drain")?;
        tracing::debug!(busy = checkpoint.busy, frames_left = checkpoint.frames_left(), "writeback.checkpoint");
        Ok(())
    }

    /// [`Inner::drain`]'s loop, counting the writes it drops into `dropped` and its failures by class into `failed`.
    ///
    /// An offline write is parked on its folder (`Catalog::park_write`), and the prober (`prober`) releases it when the
    /// folder is found again; the drain never holds a list of them. Deviations from the list it replaced (plan 4.3):
    /// an online write never waits behind an offline one (the offline ones are not offered at all, where the old list was
    /// re-tried at each settle time), and a share slower than `PROBE_WAIT` is parked, not counted as an attempt
    /// (`folder_away`). A probe that hangs is taken as absent at `PROBE_WAIT` and never blocks a tick (`prober`).
    fn drain_queue(
        &self,
        waker: &Waker<'_>,
        catalog: &Catalog,
        exiftool: &mut Option<ExifTool>,
        dropped: &mut Dropped,
        failed: &mut BTreeMap<&'static str, usize>,
    ) -> Result<()> {
        // The waker's clone for the probes, which wake the writer when they answer; the generation of the drives the online
        // serials were read at (`seen`), and those serials.
        let notifier = waker.notifier();
        let mut seen: Option<u64> = None;
        let mut online: Vec<i64> = Vec::new();
        loop {
            if waker.quitting() {
                return Ok(());
            }
            #[cfg(any(test, feature = "fault"))]
            fault::in_drain(self.fault);
            // One snapshot of the drives per pass: the release, the probes and the parks of this pass all read it. The
            // generation is read first, so a table replaced after it is read again on the next pass.
            let generation = self.mounts.generation();
            let drives = self.mounts.table();
            // Before the drives are read (the app's first moments) nothing is written and nothing is said to be away: every
            // change would be parked, with an error. The table's first read wakes the writer (`Writer::mounts_changed`).
            if !drives.known() {
                let queued = catalog.left_to_write()?;
                self.update_status(|s| s.queued = queued);
                if waker.wait_for(None, "the drives to be read") == Woke::Quit {
                    return Ok(());
                }
                continue;
            }
            if seen != Some(generation) {
                online = online_serials(&drives);
                seen = Some(generation);
            }
            // A drive that is connected again releases the rows parked until it was (a level, not an edge: the release is
            // not gated on the generation, so a row parked from a stale table, or by another process, is released too).
            // Two index seeks when nothing is parked on a connected drive.
            let released = catalog.release_parked_on(&online)?;
            if released > 0 {
                tracing::debug!(rows = released, "writeback.released_parked");
            }
            // The prober's pass: the answers it has are applied, and its due probes are started. It never waits for a
            // probe, so a probe that hangs holds nothing here.
            self.tick_prober(catalog, &drives, &notifier)?;
            // The writes still to try (`counts.writes_left`, 2.6): an O(1) read, where it was a count of the queue per job.
            let queued = catalog.left_to_write()?;
            self.update_status(|s| s.queued = queued);
            // Finishing interrupted copies first; then the oldest settled change (`Catalog::next_write`).
            let Some(job) = catalog.next_write(SETTLE_SECS)? else {
                // The prober's next wait: its next deadline or probe, or the pace of its starts. `None` is nothing in flight
                // and nothing due, not even parked: the writer then waits for a wake, as it does when idle.
                let pace = self.prober_wait(catalog)?;
                if catalog.writes_attemptable()? {
                    self.tell_dropped(dropped);
                    // Come back when the newest change has settled (or at once for a new one), or sooner for the prober; a
                    // stop ends the wait.
                    let settle = Duration::from_secs(u64::try_from(SETTLE_SECS).unwrap_or(u64::MAX));
                    let wait = pace.map_or(settle, |pace| pace.min(settle));
                    if waker.wait_for(Some(wait), "a change settling") == Woke::Quit {
                        return Ok(());
                    }
                    continue;
                }
                if let Some(pace) = pace {
                    // Only parked writes are left: their folders are probed as they come due, and the drain comes round at
                    // the prober's pace (a wake of any kind comes at once). Each try writes nothing.
                    self.tell_dropped(dropped);
                    if waker.wait_for(Some(pace), "parked writes") == Woke::Quit {
                        return Ok(());
                    }
                    continue;
                }
                return Ok(());
            };
            // A file the catalog marks missing, or no longer lists, can't be written. A fresh write is dropped, and the app
            // is told (`WriteStatus::dropped`); a failure the status still shows for it goes with it. A copy that may have
            // started is kept with its temp, the only whole copy of the new content while the original may be part-written:
            // it waits, offline (not an attempt), until the file is listed again.
            // A file under a removal of its folder (`Catalog::begin_removal`) is going: a copy that may have started
            // finishes while its folder is there (the original may be part-written, and the copy is the only whole one),
            // and otherwise waits; a write without a copy is dropped with no count, since the file is going anyway.
            let gone = catalog.file_gone(job.file_id)?;
            let removing = gone && catalog.under_marker(job.file_id)?;
            let finish_removing_copy =
                removing && job.temp.is_some() && self.folder_present(catalog, job.file_id, &drives);
            if gone && !finish_removing_copy {
                if let Some((temp, _)) = &job.temp {
                    let message = format!(
                        "{} is no longer in the library; the whole new content is kept in {} until it is back",
                        shown_file(catalog, &*self.mounts.table(), &job),
                        self.mounts.table().show(temp)
                    );
                    // Parked on its folder, so it is not offered at each settle time; a job that can't be parked counts as a
                    // failure, which bounds its retries.
                    let parked = catalog.park_write(&job, &|_: u64| Answer::Away, unix_now())?;
                    catalog.write_failed(&job, &message, parked)?;
                    tracing::trace!(
                        file = job.file_id.get(),
                        kind = ?job.kind(),
                        outcome = "waiting",
                        "writeback.file"
                    );
                    self.update_status(|s| {
                        s.error = Some(WriteError::Failed(Cause::Error(message)));
                        s.error_file = Some(job.file_id);
                    });
                    // Not returned from: the other jobs run now, and this one waits parked. Returning here would starve
                    // every write behind it while the drive is away.
                    continue;
                }
                tracing::trace!(file = job.file_id.get(), kind = ?job.kind(), outcome = "dropped", "writeback.file");
                catalog.drop_gone_write(&job)?;
                // A dropped turn is told as a turn, so the grid clears its pending mark (the file is not turned).
                if job.kind() == WriteKind::Rotation {
                    self.changes.publish(Change::Turned);
                }
                if !removing {
                    // A lost edit is a fact, told once as an event (with the others this drain dropped), not a condition.
                    dropped.count = dropped.count.saturating_add(1);
                    dropped.last = Some(job.kind());
                }
                self.update_status(|s| {
                    if !removing {
                        s.dropped = s.dropped.saturating_add(1);
                        s.last_dropped = Some(job.kind());
                    }
                    if s.error_file == Some(job.file_id) {
                        s.error = None;
                        s.error_file = None;
                    }
                });
                continue;
            }
            match panics::guard(AssertUnwindSafe(|| self.process(catalog, &job, exiftool))) {
                Ok(()) => {
                    tracing::trace!(
                        file = job.file_id.get(),
                        kind = ?job.kind(),
                        outcome = "written",
                        "writeback.file"
                    );
                    // The folder was there for it: the folder's other parked jobs are released (`release_folder_of`).
                    catalog.release_folder_of(job.file_id)?;
                    self.update_status(|s| {
                        s.error = None;
                        s.error_file = None;
                    })
                }
                Err(e) => {
                    let panicked = e.is_panic();
                    if panicked {
                        // ExifTool may have been left in the middle of a command: the next job starts a new one.
                        *exiftool = None;
                    }
                    // Offline: the drive (or the file's folder with it) is not there, and the job waits for it. A
                    // missing or refused file on a drive that is there (a read-only original, a folder the user
                    // can't write) is a failure, counted like any other, and so is a sharing violation (another
                    // program has the file open for writing) and a panic.
                    let away = if !panicked
                        && io_kind(&e).is_some_and(|kind| {
                            matches!(kind, std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::NotFound)
                        }) {
                        self.folder_away(catalog, job.file_id, &drives)
                    } else {
                        None
                    };
                    // A copy that may have started, whose original was deleted outside the app since its folder's removal
                    // began: there is nothing left to finish it into. Its temp is the only whole copy, so it stays where it
                    // is, the user is told where, and the write goes.
                    let original_gone = !panicked
                        && job.temp.is_some()
                        && io_kind(&e).is_some_and(|kind| kind == std::io::ErrorKind::NotFound);
                    if original_gone && catalog.under_marker(job.file_id)? {
                        if let (Some((temp, _)), Some(folder)) = (&job.temp, catalog.file_folder(job.file_id)?) {
                            self.notices.post(Notice::FolderRemovalUnfinished { folder, temp: temp.clone() });
                        }
                        tracing::trace!(
                            file = job.file_id.get(),
                            kind = ?job.kind(),
                            outcome = "original_gone",
                            "writeback.file"
                        );
                        catalog.drop_gone_write(&job)?;
                        self.update_status(|s| {
                            if s.error_file == Some(job.file_id) {
                                s.error = None;
                                s.error_file = None;
                            }
                        });
                        continue;
                    }
                    // An offline job is parked on its folder (`park_write`), and then its failure is not an attempt. One
                    // that can't be parked counts as an attempt, as any failure does.
                    let parked = match away {
                        Some(answer @ (Answer::Offline | Answer::Away)) => {
                            catalog.park_write(&job, &|_: u64| answer, unix_now())?
                        }
                        _ => false,
                    };
                    let cause = Cause::from(&e);
                    let at_cap = !parked && job.attempts.saturating_add(1) >= MAX_ATTEMPTS;
                    // At the cap, a copy that may have started says so: the original may be incomplete, and its temp
                    // (kept, with its record) holds the whole new content.
                    let table = self.mounts.table();
                    let error = match copy_temp(&*table, &job, &e) {
                        Some(temp) if at_cap => {
                            WriteError::CopyIncomplete { file: shown_file(catalog, &*table, &job), temp, cause }
                        }
                        _ => WriteError::Failed(cause),
                    };
                    catalog.write_failed(&job, &write_error_words(&error), parked)?;
                    if parked {
                        tracing::trace!(
                            file = job.file_id.get(),
                            kind = ?job.kind(),
                            outcome = "offline",
                            "writeback.file"
                        );
                    } else {
                        let class = match &error {
                            WriteError::CopyIncomplete { .. } => "copy_incomplete",
                            _ if panicked => "panic",
                            _ => "failed",
                        };
                        *failed.entry(class).or_default() += 1;
                        tracing::trace!(
                            file = job.file_id.get(),
                            kind = ?job.kind(),
                            outcome = class,
                            "writeback.file"
                        );
                    }
                    self.update_status(|s| {
                        s.error = Some(error);
                        s.error_file = Some(job.file_id);
                    });
                    if parked {
                        // The other jobs go on meanwhile; this one waits parked on its folder (`park_write`).
                        continue;
                    }
                    // The write reached its folder, so the folder is there: its other parked jobs are released.
                    catalog.release_folder_of(job.file_id)?;
                }
            }
        }
    }

    /// Whether the folder the file is in is there, so its drive is (see [`Inner::folder_away`]): every answer but the two
    /// away ones, and no answer at all.
    fn folder_present(&self, catalog: &Catalog, file_id: FileId, drives: &MountTable) -> bool {
        !matches!(self.folder_away(catalog, file_id, drives), Some(Answer::Offline | Answer::Away))
    }

    /// The answer for the file's folder, for the offline rule: [`Answer::Present`] when the folder is there; [`Answer::Offline`]
    /// when its drive is not connected (or shows no usable place for it: nothing to check); [`Answer::Away`] when the folder is
    /// not there, or does not answer within [`PROBE_WAIT`]. The check runs on a thread of its own, so a share that has
    /// stopped answering is away at the wait and the drain goes on (the check goes on, unwaited, on its thread). A slow share is
    /// parked, not counted as an attempt. `None` is no answer: a catalog error, or a thread that could not start. The
    /// failure is then not taken as offline, so it counts as an attempt and the job is retried.
    fn folder_away(&self, catalog: &Catalog, file_id: FileId, drives: &MountTable) -> Option<Answer> {
        let folder = match catalog.file_folder(file_id) {
            Ok(Some(folder)) => folder,
            Ok(None) => return Some(Answer::Away),
            Err(e) => {
                pg_platform::diag::failure("folder_check_failed", &e.to_string());
                return None;
            }
        };
        let volume = folder.volume();
        // A folder whose volume shows no place for it is not checked: it is offline, or away on a drive that shows nothing.
        let Some(full) = drives.full(&folder) else { return Some(prober::absent_answer(drives, volume)) };
        let path = disk_path(catalog.rules(), &full);
        let (answer, answered) = std::sync::mpsc::channel();
        let checked = std::thread::Builder::new().name("write-folder-check".into()).spawn(move || {
            // Registers this thread's pulse, so a check stuck on a sleeping drive is listed by the watchdog.
            pg_span::tick();
            // The wait ends at its timeout: a late answer has no receiver, and nothing waits for it.
            if answer.send(prober::is_there(&path)).is_err() {
                tracing::debug!("a folder check answered after its wait ended");
            }
        });
        match checked {
            Ok(_) => match answered.recv_timeout(PROBE_WAIT) {
                Ok(true) => Some(Answer::Present),
                Ok(false) => Some(prober::absent_answer(drives, volume)),
                Err(_) => Some(Answer::Away),
            },
            Err(e) => {
                pg_platform::diag::failure("folder_check_not_started", &e.to_string());
                None
            }
        }
    }

    /// The prober's pass ([`Prober::tick`]): the answers it has are applied and its due probes are started. Never waits
    /// for a probe.
    fn tick_prober(&self, catalog: &Catalog, drives: &MountTable, notifier: &Notifier) -> Result<()> {
        let mut prober = self.prober.lock().unwrap_or_else(PoisonError::into_inner);
        prober.tick(catalog, drives, notifier, Instant::now(), unix_now())
    }

    /// How long the writer may wait for the prober: until its next probe, deadline or start pace ([`Prober::wait`]), and
    /// `None` when nothing is in flight and nothing is parked to probe. Floored at a millisecond, so a bug in the schedule
    /// cannot make the writer spin.
    fn prober_wait(&self, catalog: &Catalog) -> Result<Option<Duration>> {
        let next = catalog.next_probe()?;
        let prober = self.prober.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(prober.wait(next, Instant::now(), unix_now(), IDLE_CHECK).map(|wait| wait.max(Duration::from_millis(1))))
    }

    fn process(&self, catalog: &Catalog, job: &Job, exiftool: &mut Option<ExifTool>) -> Result<()> {
        #[cfg(any(test, feature = "fault"))]
        fault::in_process(self.fault, job.file_id);
        let WriteTarget { location, format: known, kind } = catalog.write_target(job.file_id)?;

        // Videos aren't rewritten (a copy of GBs per change): a turn stays in the catalog. A rating isn't queued for
        // one (`pg_model::media::rating_in_file_possible` asks for an image first); one queued before that rule is done here.
        if kind == Kind::Video && job.temp.is_none() {
            match job.write {
                Write::Rotation(turns) => self.keep_turn_in_catalog(catalog, job, turns)?,
                Write::Rating(_) => {
                    Self::done_unrewritten(catalog, job, WriteEffect::Nothing)?;
                }
            }
            return Ok(());
        }
        // The file's full path where its volume is mounted now (a volume mounted nowhere is away: the job waits, offline),
        // its disk path (which std and ExifTool reach exactly, a folder whose name ends in a dot or a space included), its
        // path for the system's open, and its path as the messages show it.
        let rules = catalog.rules();
        let table = self.mounts.table();
        let path_rule = table.full(&location).ok_or_else(|| offline(&table, &location))?;
        let path = disk_path(rules, &path_rule);
        let mut native = NativePath::default();
        set_path(&mut native, &rules.join(&path_rule));
        let shown = rules.display(&path_rule);

        // A copy that may have started finishes.
        if let Some((temp, carried)) = &job.temp {
            let original = Original { path: &path, native: &native, shown: &shown };
            return self
                .finish_copy(catalog, &table, job, (temp, *carried), &original)
                .map_err(|e| Error::copy_started(table.show(temp), e));
        }

        // A rating for a format that can't hold one (known from the analysis) is done: the catalog keeps it.
        if job.kind() == WriteKind::Rating && known.is_some_and(|f| !pg_model::format::can_hold_rating(f)) {
            Self::done_unrewritten(catalog, job, WriteEffect::Nothing)?;
            return Ok(());
        }
        // Taken before the read: a save by another program after it shows when the original is opened for the copy.
        let before = stat(&path)?;
        // The original is read whole only for a turn, whose pixels `rotate` turns in memory. A format the analysis didn't
        // give is sniffed from the file's first bytes (`SNIFF_BYTES`), for either kind. A rating's new content is
        // ExifTool's, made from the file on disk, and never held here.
        let rotated = job.kind() == WriteKind::Rotation;
        let bytes = if rotated {
            pg_platform::file::read_keep_times(&path).map_err(|e| Error::io(format!("reading {shown}"), e))?
        } else {
            Vec::new()
        };
        let head = match known {
            Some(_) => Vec::new(),
            None if rotated => bytes.iter().take(SNIFF_BYTES).copied().collect(),
            None => read_head(&path).map_err(|e| Error::io(format!("reading {shown}"), e))?,
        };
        let format = match known.or_else(|| Format::sniff(&head)) {
            // Not a format the app reads (an analysis that failed, a file that isn't what its name says), or one that
            // can't hold a rating: a rating stays in the catalog, and the write is done. A turn can't be made.
            Some(f) if job.kind() == WriteKind::Rating && !pg_model::format::can_hold_rating(f) => {
                Self::done_unrewritten(catalog, job, WriteEffect::Nothing)?;
                return Ok(());
            }
            Some(f) => f,
            None if job.kind() == WriteKind::Rating => {
                tracing::trace!(file = job.file_id.get(), outcome = "unknown_format", "writeback.file");
                Self::done_unrewritten(catalog, job, WriteEffect::Nothing)?;
                return Ok(());
            }
            None => return Err(Error::invalid(format!("{shown}: unknown image format"))),
        };
        // The temp is beside the original: on its volume, at the full path of its folder's mount.
        let temp_location = temp_of(&location, job.kind());
        let temp_rule = table.full(&temp_location).ok_or_else(|| offline(&table, &temp_location))?;
        let temp = disk_path(rules, &temp_rule);
        let shown_temp = rules.display(&temp_rule);
        // Not recorded (the job has no temp), so not a copy that may have started: what is there is a leftover (a
        // crash before it was recorded, or a removal that failed after a write), and goes.
        remove_temp_file(&temp);

        // Step 1: the new content, complete, in the temp. Its effect's EXIF tag is what a turn's effect records: taken from
        // the bytes a turn made in memory (`exif_tag`), and none for a rating.
        let exif = match job.write {
            Write::Rating(rating) => {
                // ExifTool reads a copy of the original, so the original's last-access time is left alone (`input`).
                let input = self.inputs.copy_of(&path)?;
                let tool = ExifTool::running(exiftool, self.exiftool.as_os_str())?;
                // Unrated is written as 0 stars, and reads back as no rating.
                tool.write_rating(input.path(), &temp, rating.map_or(0, |stars| stars.get()))?;
                drop(input);
                // The read-back takes the temp whole (`Meta::read` reads a slice): the one whole-file read left in a
                // rating's write, and it is dropped before the copy.
                let written = pg_platform::file::read_keep_times(&temp)
                    .map_err(|e| Error::io(format!("reading {shown_temp}"), e))?;
                if Meta::read(&written, format, &mut MetaScratch::default()).rating != rating {
                    remove_temp_file(&temp);
                    return Err(Error::invalid(format!("{shown}: the rating didn't read back after writing it")));
                }
                drop(written);
                None
            }
            Write::Rotation(turns) => {
                // The turned bytes are made in memory by `rotate` (pg_edit), and written to the temp through a staged
                // file: complete and synced under the temp's name, or not there at all.
                let write_temp = |new: Vec<u8>| -> Result<Vec<u8>> {
                    let mut staged =
                        Staged::create(&temp).map_err(|e| Error::io(format!("writing {shown_temp}"), e))?;
                    std::io::Write::write_all(&mut staged, &new)
                        .map_err(|e| Error::io(format!("writing {shown_temp}"), e))?;
                    staged.commit().map_err(|e| Error::io(format!("writing {shown_temp}"), e))?;
                    Ok(new)
                };
                let data = match rotate(&bytes, format, turns)? {
                    Outcome::Rewritten(new) => write_temp(new)?,
                    Outcome::Orientation(o) => match patch_orientation(&bytes, format, o) {
                        Some(new) => write_temp(new)?,
                        None => {
                            // No tag to change: ExifTool adds one. A format it can't add EXIF to keeps the turn in
                            // the catalog.
                            // ExifTool reads a copy of the bytes read, not the original (`input`).
                            let input = self.inputs.with_bytes(&path, &bytes)?;
                            let tool = ExifTool::running(exiftool, self.exiftool.as_os_str())?;
                            let written = match tool.write_orientation(input.path(), &temp, o.get()) {
                                Ok(()) => Some(
                                    pg_platform::file::read_keep_times(&temp)
                                        .map_err(|e| Error::io(format!("reading {}", rules.display(&temp_rule)), e))?,
                                )
                                .filter(|written| pg_metadata::orientation(written, format) == o),
                                Err(e) => {
                                    pg_platform::diag::failure("orientation_tag_failed", &e.to_string());
                                    None
                                }
                            };
                            match written {
                                Some(written) => written,
                                None => {
                                    remove_temp_file(&temp);
                                    return self.keep_turn_in_catalog(catalog, job, turns);
                                }
                            }
                        }
                    },
                    Outcome::Catalog => return self.keep_turn_in_catalog(catalog, job, turns),
                };
                Some(exif_tag(&data))
            }
        };
        // The new content's hash, streamed from the temp: the copy and its record check the same bytes.
        let hash = hash_file(&temp).map_err(|e| Error::io(format!("reading {shown_temp}"), e))?;

        // Step 2: the original, open for the copy and as it was read, with the temp durable. Until it is recorded, a
        // failure leaves the original untouched: the temp goes, and the next attempt starts from the file.
        #[cfg(any(test, feature = "fault"))]
        fault::before_copy(self.fault, &self.fault_fired, job.file_id, &path).map_err(|e| Error::io("copying", e))?;
        let file = match Self::open_for_copy(&native, &temp, &shown, &shown_temp, before) {
            Ok(file) => file,
            Err(e) => {
                remove_temp_file(&temp);
                return Err(e);
            }
        };
        #[cfg(any(test, feature = "fault"))]
        fault::before_record(self.fault, &self.fault_fired, job, &self.catalog_path)?;
        // Nothing is recorded (the error, or the job's row gone since it was read): the original is not touched, and the
        // temp goes. A row gone means the write was cancelled; the job is over.
        let record = TempRecord { hash, before };
        let recorded = match catalog.record_write_temp(job, &temp_location, job.write, record) {
            Ok(recorded) => recorded,
            Err(e) => {
                drop(file);
                remove_temp_file(&temp);
                return Err(e.into());
            }
        };
        if !recorded {
            drop(file);
            remove_temp_file(&temp);
            return Ok(());
        }
        // From here until `done` records the write, readers know the file may be part-written
        // (pg_model::state::FileState::writing), and a failure leaves the temp for the next attempt to finish from.
        // Every failure from here on is one where the copy may have started, so it is given the temp (`CopyStarted`).
        let copy = CopyInto { file, temp: &temp, before, hash, exif };
        self.copy_and_done(catalog, job, &path, copy).map_err(|e| Error::copy_started(rules.display(&temp_rule), e))?;
        // The write is recorded: the temp is a leftover now, and one that can't be removed is cleared by the next
        // write of the file.
        remove_temp_file(&temp);
        Ok(())
    }

    /// The original opened for the copy, denying other writers, once it is checked to be as it was read (`before`) and
    /// the temp is synced to disk: the new content must be durable before the original is overwritten from it.
    fn open_for_copy(
        native: &NativePath,
        temp: &Path,
        shown: &str,
        shown_temp: &str,
        before: (u64, i64),
    ) -> Result<File> {
        let file = inplace::open_unchanged(native, shown, before)?;
        sync(temp).map_err(|e| Error::io(format!("writing {shown_temp}"), e))?;
        Ok(file)
    }

    /// The copy into the original, then the write recorded as done: the steps after a fresh job's temp is recorded.
    /// Every failure here is one where the copy may have started; the caller gives it `CopyStarted`.
    fn copy_and_done(&self, catalog: &Catalog, job: &Job, path: &Path, copy: CopyInto<'_>) -> Result<()> {
        #[cfg(any(test, feature = "fault"))]
        fault::in_copy(self.fault, job.file_id).map_err(|e| Error::io("copying", e))?;
        let CopyInto { file, temp, before, hash, exif } = copy;
        copy_into(temp, &file)?;
        drop(file);
        let after = stat(path)?;
        self.complete_write(catalog, job, before, &hash, exif, after)
    }

    /// The tail of a write whose new content is in the original, which now has (size, mtime) `after`: the write is
    /// recorded as done with what it changed (`before`, the state the copy read, and for a rating the BLAKE3 `hash` of
    /// the new bytes, so the analysis follows the file), then the file's thumbnails follow it. A rating's pixels are the
    /// same, so its thumbnails take the file's new mtime; a turn changed the pixels, which the app reloads. A fresh copy and
    /// a recovered one both end here. `exif` is the EXIF tag the new bytes carry, for a turn.
    fn complete_write(
        &self,
        catalog: &Catalog,
        job: &Job,
        before: (u64, i64),
        hash: &FileHash,
        exif: Option<Orientation>,
        after: (u64, i64),
    ) -> Result<()> {
        let metadata_only = matches!(job.write, Write::Rating(_)).then_some(*hash);
        let rewrite = Rewrite { before: Some(before), after, metadata_only };
        let generations = catalog.write_done(job, Self::rewrote(job, rewrite, exif))?;
        match job.write {
            Write::Rating(_) => {
                // The thumbnails made at the file's mtime and generation before the write move to the new ones. A file
                // no longer in the catalog has none to move. If the thumbnails can't follow the file (the cache busy or
                // closing), they are only made again: the write is done all the same.
                let Some(generations) = generations else { return Ok(()) };
                let old = Made { mtime: before.1, content_gen: generations.before };
                let new = Made { mtime: after.1, content_gen: generations.after };
                if let Err(e) = self.thumbs.retag(job.file_id, old, new) {
                    let lag = pg_model::notice::ThumbnailLag { file: job.file_id, error: pg_model::error::chain(&e) };
                    pg_platform::diag::failure("thumbnail_retag_failed", &lag.error);
                    self.update_status(|s| s.thumbnail_error = Some(lag));
                }
            }
            Write::Rotation(_) => self.pixels_changed(job.file_id),
        }
        Ok(())
    }

    /// Finish a copy that may have started (its temp recorded), from the record the temp was made with. The temp is copied
    /// in only when it is the content its record hashes to, and then the write is recorded as a fresh copy's is, with the
    /// value the temp carries, so a change made since stays queued. Otherwise the original tells what the copy left
    /// (`lost_temp`). The original isn't compared with the temp before the copy: it may already be partly the temp's.
    /// The caller gives every failure here `CopyStarted`, since the copy may have started.
    fn finish_copy(
        &self,
        catalog: &Catalog,
        table: &MountTable,
        job: &Job,
        (temp, carried): (&Location, Write),
        original: &Original<'_>,
    ) -> Result<()> {
        #[cfg(any(test, feature = "fault"))]
        fault::in_copy(self.fault, job.file_id).map_err(|e| Error::io("copying", e))?;
        let Original { path, native, shown } = *original;
        let rules = catalog.rules();
        let written = Job { write: carried, ..job.clone() };
        let temp_path = disk_path(rules, &table.full(temp).ok_or_else(|| offline(table, temp))?);
        let record = catalog.temp_record(job)?;
        // The temp is copied in only when it is the content its record hashes to. The check streams the temp, so the
        // temp is not held here. A temp without a record can't be checked, so it is not copied from.
        let copied = match record {
            Some(record) => match hash_file(&temp_path) {
                Ok(hash) if hash == record.hash => Some(record),
                Ok(_) => {
                    tracing::trace!(file = job.file_id.get(), outcome = "temp_unrecognized", "writeback.file");
                    None
                }
                // A temp that is gone is a copy that can't be made from; the original decides in `lost_temp`.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(Error::io(format!("reading {}", table.show(temp)), e)),
            },
            None => None,
        };
        let Some(verified) = copied else {
            return self.lost_temp(catalog, job, &written, record, (path, shown), &temp_path);
        };
        let file = inplace::open_original(native, shown)?;
        copy_into(&temp_path, &file)?;
        drop(file);
        let after = stat(path)?;
        let exif = Self::tag_of(&written, &temp_path)?;
        self.complete_write(catalog, &written, verified.before, &verified.hash, exif, after)?;
        remove_temp_file(&temp_path);
        Ok(())
    }

    /// Recovery when the temp can't be copied from (missing, torn, or recorded without its record): what the original holds
    /// says what the copy left. Holding the new content (the record's hash), the copy was complete and only the record of
    /// it was not: the write is recorded as done. Still as it was read (the record's before-state), the copy never changed
    /// it: the record goes, and the write is made again from the file. Neither, or no record to say which, the copy's
    /// content is lost (`copy_lost`).
    fn lost_temp(
        &self,
        catalog: &Catalog,
        job: &Job,
        written: &Job,
        record: Option<TempRecord>,
        (path, shown): (&Path, &str),
        temp_path: &Path,
    ) -> Result<()> {
        let Some(record) = record else { return self.copy_lost(catalog, job, shown, temp_path) };
        let now_hash = hash_file(path).map_err(|e| Error::io(format!("reading {shown}"), e))?;
        if now_hash == record.hash {
            let after = stat(path)?;
            let exif = Self::tag_of(written, path)?;
            self.complete_write(catalog, written, record.before, &record.hash, exif, after)?;
            remove_temp_file(temp_path);
            return Ok(());
        }
        if stat(path)? == record.before {
            catalog.clear_temp(job)?;
            remove_temp_file(temp_path);
            return Ok(());
        }
        self.copy_lost(catalog, job, shown, temp_path)
    }

    /// The copy's content is lost: the file is told as possibly incomplete (a kept notice, `Notice::WriteCopyLost`), its
    /// write dropped without recording the file's rating, and the temp that can't be copied from removed.
    fn copy_lost(&self, catalog: &Catalog, job: &Job, shown: &str, temp_path: &Path) -> Result<()> {
        self.notices.post(Notice::WriteCopyLost { file: shown.to_string() });
        catalog.drop_gone_write(job)?;
        remove_temp_file(temp_path);
        Ok(())
    }

    /// The effect of a job that rewrote its file: the rating it now holds, or the turns it shows, with the EXIF orientation
    /// tag the new bytes carry (`exif`, given for a turn).
    fn rewrote(job: &Job, rewrite: Rewrite, exif: Option<Orientation>) -> WriteEffect {
        match (job.write, exif) {
            (Write::Rating(rating), _) => WriteEffect::FileRating { rewrite, rating },
            (Write::Rotation(turns), tag) => {
                WriteEffect::TurnedBack { rewrite, turns, exif: tag.unwrap_or(Orientation::UPRIGHT) }
            }
        }
    }

    /// The EXIF orientation tag of the file at `path`, for a job's effect: `None` for a rating, which has none. A turn's
    /// tag is read from the file's bytes, which are whole here: only the recovery paths come this way, as a fresh write has
    /// its turned bytes in memory already.
    fn tag_of(job: &Job, path: &Path) -> Result<Option<Orientation>> {
        match job.write {
            Write::Rating(_) => Ok(None),
            Write::Rotation(_) => {
                let data = pg_platform::file::read_keep_times(path)
                    .map_err(|e| Error::io(format!("reading {}", pg_platform::names::shown(path)), e))?;
                Ok(Some(exif_tag(&data)))
            }
        }
    }

    /// A turn the file can't hold (`turns`, the job's) is kept in the catalog instead.
    fn keep_turn_in_catalog(&self, catalog: &Catalog, job: &Job, turns: Turns) -> Result<()> {
        tracing::trace!(file = job.file_id.get(), outcome = "kept_in_catalog", "writeback.file");
        Self::done_unrewritten(catalog, job, WriteEffect::KeptInCatalog(turns))?;
        self.pixels_changed(job.file_id);
        Ok(())
    }

    /// The job is written by an effect that rewrote no file (a rating the format can't hold, a turn the catalog keeps).
    /// The catalog gives file generations only for a rewrite, so for these it gives none: one that gave some is a bug,
    /// and is an error here.
    fn done_unrewritten(catalog: &Catalog, job: &Job, effect: WriteEffect) -> Result<()> {
        match catalog.write_done(job, effect)? {
            None => Ok(()),
            Some(_) => Err(Error::invalid(format!(
                "job {} of file {} came back with generations for an effect that rewrote no file",
                job.kind().key(),
                job.file_id.get()
            ))),
        }
    }

    fn pixels_changed(&self, file: FileId) {
        self.turned_once(file);
    }
}

/// The temp of a failed job whose copy into the original may have started (as the user sees its path): the job's
/// recorded temp, or the one recorded in the attempt that failed. `None` when the original wasn't touched.
fn copy_temp(show: &dyn ShowLocation, job: &Job, error: &pg_jobs::failure::Failed) -> Option<String> {
    copy_started_temp(error).or_else(|| job.temp.as_ref().map(|(temp, _)| show.show(temp)))
}

/// The serials of the connected drives, as the catalog stores them (the serial bit-cast to `i64`): the release's list.
fn online_serials(drives: &MountTable) -> Vec<i64> {
    drives.mounts().iter().map(|mount| mount.volume.cast_signed()).collect()
}

/// The error of a file or temp at `location` whose volume is mounted nowhere: not found, which the drain takes as its
/// folder away (`folder_away`), so the job waits, offline, instead of counting an attempt.
fn offline(table: &MountTable, location: &Location) -> Error {
    // The kind stays NotFound for every state: the drain waits on it, whichever the wording says.
    let why = table.reachability(location).reason(&table.show(location)).unwrap_or_default();
    Error::io(why, std::io::Error::from(std::io::ErrorKind::NotFound))
}

/// The job's file as the user sees its path, or its id when the catalog can't say.
/// The EXIF orientation tag `data` holds (1 when it holds none, or isn't an image): the file's own, without the catalog's
/// turns, as the analysis stores it.
fn exif_tag(data: &[u8]) -> pg_model::orientation::Orientation {
    Format::sniff(data)
        .map_or(pg_model::orientation::Orientation::UPRIGHT, |format| pg_metadata::orientation(data, format))
}

fn shown_file(catalog: &Catalog, show: &dyn ShowLocation, job: &Job) -> String {
    match catalog.file_location(job.file_id) {
        Ok(Some(location)) => show.show(&location),
        _ => format!("file {}", job.file_id.get()),
    }
}

#[cfg(test)]
mod tests {
    use pg_catalog::fixture::state::park_tree_on_disk;
    use pg_catalog::queue::ROOT_ABSENT;
    use pg_jobs::events::Subscription;
    use pg_jobs_testkit::{Call, Quiet, RecordingSink};
    use pg_model::bytes::ByteUnits;
    use pg_model::ids::RootId;
    use pg_platform::mounts::MountsWriter;
    use pg_platform::native::PATH_RULES;
    use pg_testkit::wait_until;

    use super::prober::{Probe, drive_d};
    use super::*;

    /// The writer's state without its thread, telling `sink`.
    fn writer_state(prefix: &str, sink: Arc<RecordingSink>) -> (Inner, Quiet<pg_thumbcache::Event>) {
        let dir = pg_testkit::run_folder("scratch_writeback", prefix).unwrap();
        let (events, quiet) = Quiet::bus();
        // A 1 MiB cap, not the thumbs' 1 GiB: this state holds a few small test thumbnails, far below either cap, so the
        // cap's size is not what its tests cover.
        let cache = ThumbCache::open(
            &dir.join("thumbs.sqlite"),
            "a catalog",
            pg_model::cache::ThumbCap::from_bytes(i64::MIB),
            pg_model::versions::THUMBS_VERSION,
            events,
        )
        .unwrap();
        let inner = Inner {
            inputs: Inputs::for_catalog(Some(&dir.join("catalog.sqlite"))).unwrap(),
            catalog_path: dir.join("catalog.sqlite"),
            exiftool: pg_exiftool::Program::from_env(),
            thumbs: Arc::new(cache),
            status: Watch::new(WriteStatus::default()),
            turned: Watch::new(0),
            turned_files: Mutex::new(Vec::new()),
            changes: Arc::new(Bus::new(16)),
            notices: sink,
            fault: None,
            fault_fired: std::sync::atomic::AtomicBool::new(false),
            prober: Mutex::new(Prober::new()),
            mounts: pg_platform::testing::system_mounts().0,
        };
        (inner, quiet)
    }

    /// A writer's drain ends with a PASSIVE checkpoint on the catalog it drained (section 11). The drain runs on a service
    /// that is asked to quit before it starts, so it returns at once, and what is measured is the checkpoint at its end.
    #[test]
    fn a_drain_checkpoints_the_wal_at_its_end() {
        let sink = RecordingSink::new();
        let (inner, _quiet) = writer_state("writeback-checkpoint", sink);
        drop(
            pg_catalog::Catalog::prepare(
                &inner.catalog_path,
                pg_catalog::Versions::current(),
                pg_platform::native::PATH_RULES,
            )
            .unwrap(),
        );
        let counted = Arc::new(std::sync::atomic::AtomicU64::new(u64::MAX));
        let seen = counted.clone();
        let span = pg_span::resident!("service.test");
        let service = Service::start("writeback-checkpoint-probe", span, move |waker| {
            let c = Catalog::open(&inner.catalog_path, pg_platform::native::PATH_RULES, Role::Pool).unwrap();
            let mut exiftool = None;
            inner.drain(waker, &c, &mut exiftool).unwrap();
            seen.store(c.passive_checkpoints(), std::sync::atomic::Ordering::SeqCst);
        })
        .unwrap();
        service.quit();
        assert!(service.stop_within(Duration::from_secs(10)), "the drain ends at once");
        assert_eq!(counted.load(std::sync::atomic::Ordering::SeqCst), 1, "the drain checkpointed once");
    }

    // The status's one choke point tells a failure when it comes or changes, not again while it holds, and clears it
    // when it goes; the drops are told as one event, with their count and the latest's kind.
    #[test]
    fn the_status_tells_a_failure_once_and_its_end_and_the_drops_as_one_event() {
        let sink = RecordingSink::new();
        let (inner, _quiet) = writer_state("writeback-status", sink.clone());
        let failed = |text: &str| WriteError::Failed(Cause::Error(text.into()));
        inner.update_status(|s| s.queued = 3);
        assert!(sink.take().is_empty(), "no failure, nothing told");
        inner.update_status(|s| s.error = Some(failed("disk full")));
        inner.update_status(|s| s.error = Some(failed("disk full")));
        inner.update_status(|s| s.error = Some(failed("read-only")));
        inner.update_status(|s| s.error = None);
        inner.update_status(|s| s.error = None);
        assert_eq!(
            sink.take(),
            [
                Call::Post(write_failed_notice(&failed("disk full"))),
                Call::Post(write_failed_notice(&failed("read-only"))),
                Call::Resolve(Trigger::Status),
            ]
        );
        let mut dropped = Dropped::default();
        inner.tell_dropped(&mut dropped);
        assert!(sink.take().is_empty(), "nothing dropped, nothing told");
        dropped = Dropped { count: 2, last: Some(WriteKind::Rotation) };
        inner.tell_dropped(&mut dropped);
        assert_eq!(sink.take(), [Call::Post(Notice::WriteDropped { write: WriteKind::Rotation, count: 2 })]);
        assert_eq!(dropped.count, 0, "told once");
    }

    #[test]
    fn a_failure_is_told_with_its_cause_capped_and_an_incomplete_copy_names_its_files() {
        let failed = WriteError::Failed(Cause::Error("x".repeat(ERROR_CAP + 10)));
        let Notice::WriteFailed { error, panicked, file, temp } = write_failed_notice(&failed) else {
            panic!("a write-failed notice")
        };
        assert!(error.len() <= ERROR_CAP && error.ends_with('…'), "{error}");
        assert_eq!((panicked, file, temp), (false, None, None));
        let incomplete = WriteError::CopyIncomplete {
            file: r"D:\p\a.jpg".into(),
            temp: r"D:\p\.a.jpg.rating.pg-write".into(),
            cause: Cause::Panicked("boom".into()),
        };
        assert_eq!(
            write_failed_notice(&incomplete),
            Notice::WriteFailed {
                error: "boom".into(),
                panicked: true,
                file: Some(r"D:\p\a.jpg".into()),
                temp: Some(r"D:\p\.a.jpg.rating.pg-write".into()),
            }
        );
    }

    #[test]
    fn an_incomplete_copy_names_the_file_and_its_temp() {
        let error = WriteError::CopyIncomplete {
            file: r"D:\p\a.jpg".into(),
            temp: r"D:\p\.a.jpg.rating.pg-write".into(),
            cause: Cause::Error("disk full".into()),
        };
        let text = write_error_words(&error);
        assert!(text.starts_with(r"D:\p\a.jpg may be incomplete: copying its change into it failed"), "{text}");
        assert!(text.contains("(disk full)"), "{text}");
        assert!(text.ends_with(r"the whole new content is in D:\p\.a.jpg.rating.pg-write"), "{text}");
    }

    #[test]
    fn a_failed_copy_is_known_from_its_context() {
        let io = std::io::Error::other("disk full");
        let e = Error::copy_started("t", io);
        assert_eq!(copy_started_temp(&e), Some("t".into()));
        assert_eq!(io_kind(&e), Some(std::io::ErrorKind::Other), "the offline rule still sees the I/O error");
    }

    /// The fake probe: it answers `there` to every check, and keeps the paths it was asked about. A library folder's disk
    /// path has no file name (the volume's root); a folder's has one.
    fn counting_probe(there: bool) -> (Probe, Arc<Mutex<Vec<PathBuf>>>) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        let probe: Probe = Arc::new(move |path: &Path| {
            seen.lock().unwrap_or_else(PoisonError::into_inner).push(path.to_path_buf());
            there
        });
        (probe, asked)
    }

    /// The library folder `D:` (root 1) and its folder, parked by `park_tree_on_disk`, the root absent. `due` makes the root
    /// due at once; otherwise it is parked until its drive is connected, as the catalog's offline answer leaves it. The
    /// folder is due 20 s on, so no probe of it falls in these tests.
    fn park_root(path: &Path, due: bool) {
        let now = unix_now();
        park_tree_on_disk(path, 1, ROOT_ABSENT, now + 20).unwrap();
        if !due {
            let c = Catalog::open(path, PATH_RULES, Role::Pool).unwrap();
            c.root_answer(RootId::new(1), Answer::Offline, now).unwrap();
        }
    }

    /// A writer over a prepared catalog (`park` puts its parked rows in it first), on the drives `table`, probing with
    /// `probe`. Spawned: its first pass runs at once, as a service's does.
    struct Rig {
        writer: Writer,
        drives: MountsWriter,
        /// The writer's change bus, subscribed before the writer started.
        changes: Subscription<Change>,
        path: PathBuf,
        _quiet: Quiet<pg_thumbcache::Event>,
    }

    fn writer_rig(prefix: &str, table: MountTable, probe: Probe, park: impl FnOnce(&Path)) -> Rig {
        let (mut inner, quiet) = writer_state(prefix, RecordingSink::new());
        drop(Catalog::prepare(&inner.catalog_path, pg_catalog::Versions::current(), PATH_RULES).unwrap());
        park(&inner.catalog_path);
        let (mounts, drives) = Mounts::with_writer(table);
        inner.mounts = mounts;
        inner.prober = Mutex::new(Prober::with_probe(probe));
        let changes = inner.changes.subscribe();
        let path = inner.catalog_path.clone();
        let writer = Writer::spawn(inner).unwrap();
        Rig { writer, drives, changes, path, _quiet: quiet }
    }

    /// Waits for the writer's next pass to finish: a pass publishes its queue's status (`Change::Writes`) after its release
    /// and its prober's tick, so the rows parked after this are the ones the next pass sees.
    fn wait_for_pass(rig: &Rig) {
        wait_until(
            Duration::from_secs(10),
            || "the writer's pass",
            || rig.changes.take().items.contains(&Change::Writes),
        );
    }

    /// A drive that connects releases its parked root through the writer's loop: the mount change wakes the writer
    /// (`Writer::mounts_changed`), the pass's release (`release_parked_on`) frees the root, and the root is probed as due.
    #[test]
    fn a_mount_change_releases_a_parked_root_through_the_writer() {
        let (probe, asked) = counting_probe(false);
        let rig =
            writer_rig("writeback-mount-change", MountTable::empty(PATH_RULES), probe, |path| park_root(path, false));
        wait_for_pass(&rig);
        assert!(
            asked.lock().unwrap_or_else(PoisonError::into_inner).is_empty(),
            "a root on an absent drive is not probed"
        );
        assert!(rig.drives.set(drive_d()).differs, "the drive's arrival changes the table");
        rig.writer.mounts_changed();
        wait_until(
            Duration::from_secs(10),
            || "the released root to be probed",
            || !asked.lock().unwrap_or_else(PoisonError::into_inner).is_empty(),
        );
        let first = asked.lock().unwrap_or_else(PoisonError::into_inner)[0].clone();
        assert!(first.file_name().is_none(), "the first probe is the library folder's, at the drive's root: {first:?}");
    }

    /// A row parked by another connection while the writer is idle is released by the writer's next pass though its drives
    /// have not changed: the release is a level, not gated on the drives' generation (`Inner::drain_queue`).
    #[test]
    fn a_row_parked_by_another_connection_is_released_without_a_drive_change() {
        let (probe, asked) = counting_probe(false);
        let rig = writer_rig("writeback-ungated", drive_d(), probe, |_| {});
        wait_for_pass(&rig);
        let generation = rig.writer.inner.mounts.generation();
        park_root(&rig.path, false);
        rig.writer.wake();
        wait_until(
            Duration::from_secs(10),
            || "the root parked by another connection to be probed",
            || !asked.lock().unwrap_or_else(PoisonError::into_inner).is_empty(),
        );
        assert_eq!(rig.writer.inner.mounts.generation(), generation, "no drive changed in between");
    }

    /// A probe's answer wakes the writer through its notifier: the pass that started the probe is followed by one that
    /// applies the answer, well before the idle check (`IDLE_CHECK`). The bound is short of the probe's deadline
    /// (`PROBE_WAIT`), which also wakes the writer, so only the notifier can meet it.
    #[test]
    fn a_probe_answer_wakes_the_writer_before_its_idle_check() {
        let (probe, _asked) = counting_probe(true);
        let rig = writer_rig("writeback-probe-wake", drive_d(), probe, |path| park_root(path, true));
        let check = Catalog::open(&rig.path, PATH_RULES, Role::Pool).unwrap();
        wait_until(
            PROBE_WAIT.checked_sub(Duration::from_secs(2)).expect("the probe wait is longer than two seconds"),
            || "the probe's answer to be applied",
            || !check.parked_roots_present().unwrap().is_empty(),
        );
    }
}
