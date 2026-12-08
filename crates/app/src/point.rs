//! The point lane: the short catalog reads the window makes one at a time (a file's path, its stamp, the library's
//! folders). It is a FIFO on its own thread, with its own read connection, opened on that thread when the lane starts and
//! dropped when the thread ends.
//!
//! A request is never dropped or replaced: the lane runs the requests in the order they were made, and each one is
//! answered, with its result or with an error (the connection couldn't be opened, the read failed or panicked, or the lane
//! has stopped). A reply is handed to the caller's closure on the lane's thread; the window posts it to its own thread
//! (`pump::deliver`) and drops it there when a newer request has superseded it (its ticket). The lane itself never decides
//! that a reply is stale.
//!
//! The connection keeps its page cache between requests. Its reads touch a few rows each, so it has no need to give the
//! pages back as the grid reader does after each list.

use std::collections::VecDeque;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use pg_catalog::{Catalog, Role};
use pg_model::grid::Entry;
use pg_model::ids::{FileId, FileStamp};
use pg_model::location::Location;
use pg_model::root::Root;
use pg_platform::mounts::Mounts;

use crate::catalogs::path_of;
use crate::error::{Error, Result};

/// The error a request gets when the lane has stopped.
const STOPPED: &str = "the point lane has stopped";

/// What a request is given to run with: the lane's connection, or why there is none.
enum Given<'a> {
    Connected(&'a Catalog),
    Unopened(String),
    Stopped,
}

/// A queued request. It runs its read and delivers its reply itself, so every request is answered by the time it returns.
type Job = Box<dyn FnOnce(Given<'_>) + Send>;

#[derive(Default)]
struct Queue {
    /// The requests waiting, oldest first, each with when it was queued (its wait is in its `point.job` record).
    jobs: VecDeque<(Instant, Job)>,
    /// Set by `stop`: nothing more is taken off the queue, and a request made from now on is answered at once.
    stop: bool,
}

/// What the lane's thread and its callers share.
struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
    catalog_path: PathBuf,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The lane's thread: takes the oldest request, runs it, and ends when `stop` is set. The connection is opened here,
    /// and opened again by a later request when that open failed.
    ///
    /// Each request is a `point.job` record (debug; info when it waited or ran for [`SLOW_JOB`] or more): how long it
    /// waited in the queue, how long it ran (its read and its reply), and the requests still behind it.
    fn run(&self) {
        let mut catalog = open(&self.catalog_path);
        loop {
            let (queued, job, behind) = {
                let mut queue = self.lock();
                loop {
                    if queue.stop {
                        return;
                    }
                    if let Some((queued, job)) = queue.jobs.pop_front() {
                        break (queued, job, queue.jobs.len());
                    }
                    // The lane waits for its next job: idle, not stalled.
                    let _idle = pg_span::idle_for("point_wait");
                    queue = self.wake.wait(queue).unwrap_or_else(PoisonError::into_inner);
                }
            };
            let began = Instant::now();
            if catalog.is_err() {
                catalog = open(&self.catalog_path);
            }
            job(match &catalog {
                Ok(connection) => Given::Connected(connection),
                Err(why) => Given::Unopened(why.clone()),
            });
            let waited = began.saturating_duration_since(queued);
            let ran = began.elapsed();
            let (waited_ms, ran_ms) = (millis(waited), millis(ran));
            if waited >= SLOW_JOB || ran >= SLOW_JOB {
                tracing::info!(waited_ms, ran_ms, behind, connected = catalog.is_ok(), "point.job: a slow request");
            } else {
                tracing::debug!(waited_ms, ran_ms, behind, connected = catalog.is_ok(), "point.job");
            }
        }
    }
}

/// A request that waited or ran this long is an info record (`point.job`), not a debug one: the window waits on it.
const SLOW_JOB: Duration = Duration::from_millis(250);

/// Milliseconds of `d`, saturated, for the records.
fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// The lane's connection: the catalog opened for reading (`Catalog::open`, as the other read connections are). The lane
/// makes no write, so it takes no part in the writer's queue.
fn open(path: &Path) -> std::result::Result<Catalog, String> {
    Catalog::open_for(path, pg_platform::native::PATH_RULES, Role::Pool, "app.point").map_err(|e| format!("{e:#}"))
}

/// The point lane, held by the app for its life. See the module comment.
pub struct Point {
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
    /// Where the volumes are mounted: a file's path on disk is made by it.
    mounts: Arc<Mounts>,
}

impl Point {
    /// Start the lane's thread on the catalog at `catalog_path`, its files' paths made where `mounts` puts them. An
    /// error if the thread can't be started.
    pub(crate) fn start(catalog_path: PathBuf, mounts: Arc<Mounts>) -> Result<Point> {
        let shared = Arc::new(Shared { queue: Mutex::default(), wake: Condvar::new(), catalog_path });
        let worker = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("point-lane".into())
            .spawn(move || worker.run())
            .map_err(|e| Error::Failed(format!("can't start the point lane: {e}")))?;
        Ok(Point { shared, thread: Mutex::new(Some(thread)), mounts })
    }

    /// Queue `read` behind the requests made before it, to run on the lane's connection, and give `reply` its result on
    /// the lane's thread. A request made after the lane has stopped is answered with an error at once.
    pub fn query<T: Send + 'static>(
        &self,
        read: impl FnOnce(&Catalog) -> pg_catalog::Result<T> + Send + 'static,
        reply: impl FnOnce(Result<T>) + Send + 'static,
    ) {
        let job: Job = Box::new(move |given| {
            let result = match given {
                // A panic is logged by the panic hook and reported here; the lane goes on serving the others.
                Given::Connected(catalog) => pg_jobs::panics::catch(AssertUnwindSafe(|| read(catalog)))
                    .map_err(|_| Error::Failed("the catalog read failed (an internal error)".to_string()))
                    .and_then(|read| read.map_err(Error::from)),
                Given::Unopened(why) => Err(Error::Failed(format!("the catalog can't be opened: {why}"))),
                Given::Stopped => Err(Error::Failed(STOPPED.to_string())),
            };
            if pg_jobs::panics::catch(AssertUnwindSafe(|| reply(result))).is_err() {
                tracing::error!("a reply panicked; the lane goes on");
            }
        });
        let mut queue = self.shared.lock();
        if queue.stop {
            drop(queue);
            job(Given::Stopped);
            return;
        }
        queue.jobs.push_back((Instant::now(), job));
        drop(queue);
        self.shared.wake.notify_one();
    }

    /// The read's result, waited for. For the app's open, which runs before the window exists: the window never waits on
    /// the lane.
    pub(crate) fn call<T: Send + 'static>(
        &self,
        read: impl FnOnce(&Catalog) -> pg_catalog::Result<T> + Send + 'static,
    ) -> Result<T> {
        let (answer, received) = mpsc::channel();
        self.query(read, move |result| {
            let _ = answer.send(result);
        });
        // Parked: the caller waits for the lane by design (the app's open, before the window exists).
        let _parked = pg_span::parked_for("point_call");
        received.recv().unwrap_or_else(|_| Err(Error::Failed(STOPPED.to_string())))
    }

    /// Stop the lane. Every request still waiting is answered with an error, and the thread ends after the request it is
    /// running, which is answered as usual. Waits for the thread to end. A second call does nothing.
    pub(crate) fn stop(&self) {
        let waiting = {
            let mut queue = self.shared.lock();
            queue.stop = true;
            std::mem::take(&mut queue.jobs)
        };
        self.shared.wake.notify_all();
        for (_, job) in waiting {
            job(Given::Stopped);
        }
        if let Some(thread) = self.thread.lock().unwrap_or_else(PoisonError::into_inner).take() {
            let _ = thread.join();
        }
    }

    /// A file's path on disk (`path_of`): `UnknownFile` when the catalog has no such file, and the original's failure
    /// when its drive isn't connected.
    pub fn file_path(&self, file_id: FileId, reply: impl FnOnce(Result<PathBuf>) + Send + 'static) {
        let mounts = self.mounts.clone();
        self.query(
            move |c| c.file_location(file_id),
            move |found| {
                let location = found.and_then(|location| location.ok_or(Error::UnknownFile(file_id)));
                reply(location.and_then(|location| path_of(&mounts.table(), &location)));
            },
        );
    }

    /// A file's stamp (its identity, size and mtime), for remembering the file across runs; `None` for a file the catalog
    /// doesn't have.
    pub fn stamp_of(&self, file_id: FileId, reply: impl FnOnce(Result<Option<FileStamp>>) + Send + 'static) {
        self.query(move |c| c.stamp_of(file_id), reply);
    }

    /// The file a remembered stamp names now, if it is still that file (`Catalog::find_by_stamp`).
    pub fn find_by_stamp(&self, stamp: FileStamp, reply: impl FnOnce(Result<Option<FileId>>) + Send + 'static) {
        self.query(move |c| c.find_by_stamp(stamp), reply);
    }

    /// The library's folders, each with its id and its path.
    pub fn roots(&self, reply: impl FnOnce(Result<Vec<Root>>) + Send + 'static) {
        self.query(|c| c.roots(), reply);
    }

    /// The grid entries of `files` as the catalog has them now (`Catalog::grid_entries`: one for each present link of a
    /// file), each file with its own result: none where the file is gone, and an error where it can't be read. One
    /// unreadable file doesn't fail the others.
    pub fn entries(
        &self,
        files: Vec<FileId>,
        reply: impl FnOnce(Result<Vec<(FileId, Result<Vec<Entry>>)>>) + Send + 'static,
    ) {
        self.query(
            move |c| {
                Ok(files.into_iter().map(|id| (id, c.grid_entries(&[id]).map_err(Error::from))).collect::<Vec<_>>())
            },
            reply,
        );
    }

    /// The removals not finished, each with its folder and how many of its changes are kept for an unfinished write (zero
    /// when it is only still removing): `Catalog::removal_markers`.
    pub fn removals(&self, reply: impl FnOnce(Result<Vec<(Location, u64)>>) + Send + 'static) {
        self.query(
            |c| c.removal_markers().map(|markers| markers.into_iter().map(|m| (m.location, m.deferred)).collect()),
            reply,
        );
    }
}

impl Drop for Point {
    /// A lane dropped without `stop` still ends its thread, so the connection is closed and the thread holds nothing.
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    use super::*;
    use crate::test_support::catalog_home;

    /// A lane on a catalog in a test folder of its own, and the folder.
    fn lane(name: &str) -> (Point, PathBuf) {
        let (dir, layout) = catalog_home(name);
        (Point::start(layout.catalog_path(), pg_platform::testing::system_mounts().0).unwrap(), dir)
    }

    fn got<T>(replies: &Receiver<T>) -> T {
        replies.recv_timeout(Duration::from_secs(20)).expect("replied")
    }

    // The requests run in the order they were made: each reply arrives in that order.
    #[test]
    fn the_requests_run_first_in_first_out() {
        let (point, dir) = lane("point-fifo");
        let (hold, held) = channel::<()>();
        let (answer, replies) = channel();
        // The first request waits, so the others queue behind it.
        let first = answer.clone();
        point.query(
            move |_| {
                let _ = held.recv();
                Ok(0)
            },
            move |r: Result<i32>| first.send(r).unwrap(),
        );
        for n in 1..=3 {
            let answer = answer.clone();
            point.query(move |_| Ok(n), move |r: Result<i32>| answer.send(r).unwrap());
        }
        drop(answer);
        hold.send(()).unwrap();
        let order: Vec<i32> = (0..4).map(|_| got(&replies).unwrap()).collect();
        assert_eq!(order, [0, 1, 2, 3]);
        point.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // A stopped lane answers every request still waiting with an error, and the one running is answered as usual; a
    // request made after the stop is answered at once.
    #[test]
    fn a_stopped_lane_answers_every_queued_request_with_an_error() {
        let (point, dir) = lane("point-stopped");
        let point = Arc::new(point);
        let (hold, held) = channel::<()>();
        let (started, running) = channel::<()>();
        let (answer, replies) = channel();
        let first = answer.clone();
        point.query(
            move |_| {
                // Says the request is running: a stop before this would answer it as waiting, not hold it.
                let _ = started.send(());
                let _ = held.recv();
                Ok(7)
            },
            move |r: Result<i32>| first.send(r).unwrap(),
        );
        running.recv_timeout(Duration::from_secs(20)).expect("the first request starts");
        for n in 1..=2 {
            let answer = answer.clone();
            point.query(move |_| Ok(n), move |r: Result<i32>| answer.send(r).unwrap());
        }
        let stopping = Arc::clone(&point);
        let stopper = std::thread::spawn(move || stopping.stop());
        // The two that waited are answered while the running one is still held.
        for _ in 0..2 {
            let reply = got(&replies);
            assert!(reply.is_err(), "a queued request is answered with an error");
        }
        let late = answer.clone();
        point.query(|_| Ok(9), move |r: Result<i32>| late.send(r).unwrap());
        assert!(got(&replies).is_err(), "a request after the stop is answered at once");
        hold.send(()).unwrap();
        assert_eq!(got(&replies).unwrap(), 7, "the running request is answered as usual");
        stopper.join().unwrap();
        point.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // The removals not finished are read on the lane too: a catalog with none says so.
    #[test]
    fn the_removals_are_read_on_the_lane() {
        let (point, dir) = lane("point-removals");
        let (answer, replies) = channel();
        point.removals(move |r| answer.send(r).unwrap());
        assert!(got(&replies).unwrap().is_empty());
        point.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // A file of the catalog is read by its path; one the catalog doesn't have is UnknownFile, not an empty path.
    #[test]
    fn a_file_path_is_read_on_the_lane_and_an_unknown_file_is_an_error() {
        let (point, dir) = lane("point-file-path");
        let (answer, replies) = channel();
        let unknown = answer.clone();
        point.file_path(FileId::new(99), move |r| unknown.send(r).unwrap());
        assert!(matches!(got(&replies), Err(Error::UnknownFile(id)) if id == FileId::new(99)));
        point.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
