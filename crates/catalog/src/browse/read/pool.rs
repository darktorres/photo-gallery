//! A list read through several connections at once (GRID_LOAD_PLAN L5): the read is the wait, and eight connections read the
//! drive about five times as fast as one. One connection cuts the scope into pieces (the crate's own `pieces` module) and keeps
//! its read open to the end; the state it reads at is a snapshot ([`pg_sqlite::Snapshot`]), which the eight readers and the
//! totals' connection begin their reads at, so all read the same rows, whatever is written meanwhile. The pieces are handed on
//! in the list's order, as the one connection's read hands them on ([`Catalog::listed_grid_parts`]), and give the same parts.
//!
//! The pool's connections read through the read-ahead file layer ([`pg_sqlite::read_ahead`], L6), by the kind of the catalog's
//! drive (LD24), and share the page cache one list connection has.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::ScopedJoinHandle;

use pg_model::grid::{Entry, GridPart, GridSplit, GridTotals};
use pg_model::query::{Query, Sort};
use pg_model::rules::{Merged, PathRules};
use pg_platform::drive::Kind;
use pg_query::{condition, key_sql};
use pg_sqlite::{ReadAhead, Snapshot};
use rusqlite::types::Value;
use rusqlite::{Connection, InterruptHandle, params_from_iter};

use super::entry::entry_from_row;
use super::grid::{hidden_count, total_sql};
use super::pieces::{Cutter, Piece, PieceSql, cut_sql};
use super::scope::scope;
use super::sorted::{Key, Sorter, key_of};
use crate::core::Catalog;
use crate::error::{Error, Result};
use crate::role::{DEFAULT_CACHE, Role};

/// The connections that read a list's pieces (LD2).
/// A `u8`, so it widens to the cache's `u64` and to a count's `usize` without a cast.
pub const READERS: u8 = 8;

/// How many pieces each reader may be ahead of the one handed on next. With four, at most about 235,000 rows waited for their
/// turn, and the read was as fast as with no limit (L5).
const AHEAD: usize = 4;

/// The connections a list is read through, opened at its first list and kept: the cutter, the totals' connection and the
/// readers. Each list gives its pages back after it ([`ListPool::release_memory`]).
pub struct ListPool {
    path: PathBuf,
    rules: PathRules,
    ahead: ReadAhead,
    /// Set (from any thread) to stop the list being read: every connection's statements fail ([`Catalog::cancel_when`]).
    cancel: Option<Arc<AtomicBool>>,
    open: Option<Connections>,
    /// The piece whose read fails, for the tests of a failure's place. Only a test sets it.
    #[cfg(test)]
    pub(crate) fail_at: Option<usize>,
    /// Whether the last list was read through the pool, and not on the cutter alone ([`ListPool::shared`]).
    shared: bool,
}

struct Connections {
    cutter: Catalog,
    totals: Catalog,
    readers: Vec<Catalog>,
}

/// What a reader read of a piece: its entries, with their sort keys ([`key_of`]) when the list is sorted.
struct Read {
    entries: Vec<Entry>,
    keys: Vec<Key>,
}

impl ListPool {
    /// The pool of the catalog at `path`, whose files are stored under `rules`, on a drive of `drive`'s kind: a hard disk reads
    /// 1 MiB around each page, any other drive 64 KiB (LD24). Nothing is opened until the first list.
    pub fn new(path: &Path, rules: PathRules, drive: Kind) -> ListPool {
        let ahead = match drive {
            Kind::Rotational => ReadAhead::Large,
            Kind::Solid | Kind::Unknown => ReadAhead::Small,
        };
        ListPool {
            path: path.to_path_buf(),
            rules,
            ahead,
            cancel: None,
            open: None,
            #[cfg(test)]
            fail_at: None,
            shared: false,
        }
    }

    /// Whether the last list was read through the pool from one shared state; false when it was read on one connection, for want
    /// of a commit in the log (LD23), or when no list has been read.
    pub fn shared(&self) -> bool {
        self.shared
    }

    /// Stops the pool's statements while `cancel` is set, as [`Catalog::cancel_when`] does for one connection.
    pub fn cancel_when(&mut self, cancel: Arc<AtomicBool>) -> Result<()> {
        if let Some(open) = &mut self.open {
            for c in open.all_mut() {
                c.cancel_when(cancel.clone())?;
            }
        }
        self.cancel = Some(cancel);
        Ok(())
    }

    /// Gives back the page caches of the pool's connections, as the list's thread does after each list.
    pub fn release_memory(&self) -> Result<()> {
        if let Some(open) = &self.open {
            open.cutter.release_memory()?;
            open.totals.release_memory()?;
            open.readers.iter().try_for_each(Catalog::release_memory)?;
        }
        Ok(())
    }

    /// The pool's connections, opened if they are not: an error leaves none open, and the next list tries again.
    fn connections(&mut self) -> Result<&mut Connections> {
        if self.open.is_none() {
            let connect = |ahead: Option<ReadAhead>, cache: u64| -> Result<Catalog> {
                let mut c = Catalog::open_through(&self.path, self.rules, Role::Grid, "catalog.list_pool", ahead)?;
                c.set_cache_size(cache)?;
                if let Some(cancel) = &self.cancel {
                    c.cancel_when(cancel.clone())?;
                }
                Ok(c)
            };
            // The cutter reads the name index alone, and the totals a few rows: a small cache each. The readers share the one
            // a list connection has, so eight hold no more than one did.
            let share = Role::Grid.cache_size() / u64::from(READERS);
            let cutter = connect(Some(self.ahead), DEFAULT_CACHE)?;
            let totals = connect(None, DEFAULT_CACHE)?;
            let readers =
                (0..usize::from(READERS)).map(|_| connect(Some(self.ahead), share)).collect::<Result<Vec<_>>>()?;
            self.open = Some(Connections { cutter, totals, readers });
        }
        self.open.as_mut().ok_or_else(|| Error::bare(std::io::Error::other("the list's connections are not open")))
    }

    /// [`Catalog::listed_grid_parts`], read through the pool: the same parts, in the same order, from one state of the catalog.
    /// A failure keeps its place: the parts before it are handed on, then the error. A catalog whose log has had no commit since
    /// it was opened has no state to share (LD23): the list is then read on the cutter alone.
    pub fn listed_grid_parts(
        &mut self,
        folder: &Merged,
        recursive: bool,
        query: &Query,
        sort: Sort,
        split: GridSplit,
        mut emit: impl FnMut(GridPart) -> bool,
    ) -> Result<()> {
        #[cfg(test)]
        let fail_at = self.fail_at;
        self.shared = false;
        let rules = self.rules;
        let cancel = self.cancel.clone();
        let Connections { cutter, totals, readers } = self.connections()?;
        let key = key_sql(sort);
        let by_name_down = key.is_none() && sort.descending;
        let (scope, values) = scope(rules, folder, recursive);
        let cond = condition(query);
        let sql = PieceSql::new((&scope, values.clone()), (&cond.sql, cond.params), key, by_name_down);
        // Ended (rolled back) when it is dropped, at the end or at an error: it reads only.
        let tx = cutter.conn.unchecked_transaction()?;
        let mut cut = tx.prepare_cached(&cut_sql(&scope, by_name_down))?;
        let pieces = Cutter::new(cut.query(params_from_iter(&values))?)?;
        let Some(state) = Snapshot::take(&tx)? else {
            drop(pieces);
            drop(cut);
            drop(tx);
            tracing::warn!(
                "catalog.list_pool.no_snapshot: the catalog's log has had no commit; the list is read on one connection"
            );
            return cutter.listed_grid_parts(folder, recursive, query, sort, split, emit);
        };
        let keyed = key.map(|_| sort.descending);
        let job = Job {
            scope: &scope,
            values: &values,
            query,
            sql: &sql,
            keyed,
            state: &state,
            cancel,
            #[cfg(test)]
            fail_at,
        };
        let mut sorter = Sorter::new(split.rest);
        let ended = job.run(pieces, totals, readers, split, &mut sorter, &mut emit);
        drop(cut);
        drop(tx);
        drop(state);
        self.shared = true;
        let Ended::Read { examined } = ended? else { return Ok(()) };
        // A sorted list: every key is read, and the list follows in parts.
        if !sorter.hand_on(split, examined, &mut emit) {
            return Ok(());
        }
        Ok(())
    }
}

impl Connections {
    fn all_mut(&mut self) -> impl Iterator<Item = &mut Catalog> {
        [&mut self.cutter, &mut self.totals].into_iter().chain(self.readers.iter_mut())
    }
}

/// How a read through the pool ended, when it did not fail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ended {
    /// Every piece was read and handed on; `examined` links in all.
    Read { examined: usize },
    /// `emit` asked to stop.
    Stopped,
}

/// One list's read through the pool: what every connection reads with.
struct Job<'a> {
    scope: &'a str,
    values: &'a [Value],
    query: &'a Query,
    sql: &'a PieceSql,
    /// For a sorted list, whether its order is descending: its entries are read with their keys.
    keyed: Option<bool>,
    state: &'a Snapshot,
    cancel: Option<Arc<AtomicBool>>,
    #[cfg(test)]
    fail_at: Option<usize>,
}

impl Job<'_> {
    /// Cuts the pieces and hands each on as it is read, in order: entries as parts in name order, and into `sorter` for a sorted
    /// list. The totals come with the first part after the first that finds them read, or with one of their own after the last.
    fn run(
        &self,
        mut pieces: Cutter<'_>,
        totals: &mut Catalog,
        readers: &mut [Catalog],
        split: GridSplit,
        sorter: &mut Sorter,
        emit: &mut dyn FnMut(GridPart) -> bool,
    ) -> Result<Ended> {
        let stop = AtomicBool::new(false);
        let (work_tx, work_rx) = channel::<(usize, Piece)>();
        let work = Mutex::new(work_rx);
        let (read_tx, read_rx) = channel::<(usize, Result<Read>)>();
        let (totals_tx, totals_rx) = channel::<Result<GridTotals>>();
        let mut handles: Vec<InterruptHandle> = readers.iter().map(|c| c.conn.get_interrupt_handle()).collect();
        handles.push(totals.conn.get_interrupt_handle());
        // Each thread takes its connection (a connection is used by one thread at a time).
        std::thread::scope(|threads| {
            let totals_thread = threads.spawn(move || {
                // The receiver is gone when the list ended before its totals were asked for: nothing waits for them then.
                if totals_tx.send(self.totals(&totals.conn)).is_err() {
                    tracing::debug!("catalog.list_pool.totals_unclaimed");
                }
            });
            let mut reader_threads = Vec::with_capacity(readers.len());
            for reader in readers.iter_mut() {
                let read_tx = read_tx.clone();
                let (work, stop) = (&work, &stop);
                reader_threads.push(threads.spawn(move || self.read_pieces(&reader.conn, work, stop, &read_tx)));
            }
            drop(read_tx);
            let cancel = self.cancel.clone();
            let mut hand =
                Hand { next: 0, examined: 0, sizes: VecDeque::new(), early: BTreeMap::new(), totals: None, cancel };
            let ended = self.hand_on(&mut pieces, &work_tx, &read_rx, &totals_rx, split, &mut hand, sorter, emit);
            // The readers end with the piece they are reading: cut short, when the list is not read to its end.
            stop.store(true, Ordering::SeqCst);
            drop(work_tx);
            if !matches!(ended, Ok(Ended::Read { .. })) {
                handles.iter().for_each(InterruptHandle::interrupt);
            }
            for thread in reader_threads.into_iter().chain([totals_thread]) {
                join_thread(thread);
            }
            ended
        })
    }

    /// The main loop of [`Job::run`], on the list's own thread.
    #[expect(clippy::too_many_arguments, reason = "the loop's channels and its state, each used once")]
    fn hand_on(
        &self,
        pieces: &mut Cutter<'_>,
        work: &Sender<(usize, Piece)>,
        read: &Receiver<(usize, Result<Read>)>,
        totals: &Receiver<Result<GridTotals>>,
        split: GridSplit,
        hand: &mut Hand,
        sorter: &mut Sorter,
        emit: &mut dyn FnMut(GridPart) -> bool,
    ) -> Result<Ended> {
        let limit = usize::from(READERS) * AHEAD;
        let sorted = self.keyed.is_some();
        let (mut cut, mut size, mut cutting) = (0, split.first, true);
        loop {
            // The pieces are cut ahead of the readers, while fewer than the limit wait to be handed on; what is read meanwhile
            // is handed on between two cuts, so the first part does not wait for the cutting.
            while cutting && cut - hand.next < limit {
                match pieces.cut(size)? {
                    None => cutting = false,
                    Some(piece) => {
                        hand.sizes.push_back(piece.links);
                        work.send((cut, piece)).map_err(|_| ended_early())?;
                        cut += 1;
                        size = split.rest;
                    }
                }
                loop {
                    match read.try_recv() {
                        Ok((k, r)) => hand.keep(k, r)?,
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => return Err(ended_early()),
                    }
                }
                if !hand.give(sorted, totals, sorter, emit)? {
                    return Ok(Ended::Stopped);
                }
            }
            if !cutting && hand.next == cut {
                break;
            }
            let (k, r) = read.recv().map_err(|_| ended_early())?;
            hand.keep(k, r)?;
            if !hand.give(sorted, totals, sorter, emit)? {
                return Ok(Ended::Stopped);
            }
        }
        if hand.totals.is_none() {
            let told = totals.recv().map_err(|_| ended_early())??;
            if !emit(GridPart { entries: Vec::new(), examined: hand.examined, totals: Some(told) }) {
                return Ok(Ended::Stopped);
            }
        }
        Ok(Ended::Read { examined: hand.examined })
    }

    /// The totals, from the same state as the list.
    fn totals(&self, conn: &Connection) -> Result<GridTotals> {
        let read = || -> Result<GridTotals> {
            let links = conn.query_row(&total_sql(self.scope), params_from_iter(self.values), |r| r.get(0))?;
            Ok(GridTotals { links, hidden: hidden_count(conn, self.scope, self.values, self.query)? })
        };
        let result = begin_at(conn, self.state).and_then(|()| read());
        match end(conn) {
            Ok(()) => result,
            // The read's own error is the one reported when there is one; the end's error is logged then.
            Err(ended) => match result {
                Ok(_) => Err(ended),
                Err(error) => {
                    tracing::warn!(error = %ended, "catalog.list_pool.end_failed");
                    Err(error)
                }
            },
        }
    }

    /// A reader's loop: it takes the next piece and reads it, until there is none, the list stops, or the one that hands them
    /// on is gone. A reader that cannot begin at the list's state answers the first piece it takes with why, and ends.
    fn read_pieces(
        &self,
        conn: &Connection,
        work: &Mutex<Receiver<(usize, Piece)>>,
        stop: &AtomicBool,
        out: &Sender<(usize, Result<Read>)>,
    ) {
        let begun = begin_at(conn, self.state);
        loop {
            let next = work.lock().unwrap_or_else(PoisonError::into_inner).recv();
            let Ok((k, piece)) = next else { break };
            if stop.load(Ordering::SeqCst) {
                break;
            }
            let failed = |e: &Error| Error::step("the list's connection did not begin at the list's state", copy(e));
            let read = match &begun {
                #[cfg(test)]
                Ok(()) if self.fail_at == Some(k) => Err(Error::bare(std::io::Error::other("a test's failure"))),
                Ok(()) => self.read_piece(conn, &piece),
                Err(e) => Err(failed(e)),
            };
            let give_up = read.is_err();
            if out.send((k, read)).is_err() || give_up && begun.is_err() {
                break;
            }
        }
        // Nothing waits on this thread's end: a failure is logged, and the next `begin_at` on the connection fails on it.
        if let Err(e) = end(conn) {
            tracing::warn!(error = %e, "catalog.list_pool.end_failed");
        }
    }

    /// The entries of a piece, with their keys when the list is sorted.
    fn read_piece(&self, conn: &Connection, piece: &Piece) -> Result<Read> {
        let mut read = Read { entries: Vec::with_capacity(piece.links), keys: Vec::new() };
        self.sql.read(conn, piece, |r| {
            if let Some(descending) = self.keyed {
                read.keys.push(key_of(r, descending)?);
            }
            read.entries.push(entry_from_row(r)?);
            Ok(())
        })?;
        Ok(read)
    }
}

/// The pieces read and not yet handed on, and how far the hand-off is.
struct Hand {
    /// The next piece to hand on.
    next: usize,
    /// The links of the pieces handed on.
    examined: usize,
    /// The links of each piece cut and not handed on, in order.
    sizes: VecDeque<usize>,
    /// The pieces read before their turn.
    early: BTreeMap<usize, Result<Read>>,
    /// The totals, once handed on.
    totals: Option<GridTotals>,
    /// The pool's cancel ([`ListPool::cancel_when`]).
    cancel: Option<Arc<AtomicBool>>,
}

impl Hand {
    /// Keeps a read that came before its turn. Each piece is read once, so its key is not yet in `early`.
    fn keep(&mut self, k: usize, r: Result<Read>) -> Result<()> {
        match self.early.insert(k, r) {
            None => Ok(()),
            Some(_) => Err(Error::bare(std::io::Error::other("a piece was read twice"))),
        }
    }

    /// Hands on the pieces whose turn has come. False when `emit` asks to stop; the error of a piece that failed, in its turn.
    fn give(
        &mut self,
        sorted: bool,
        totals: &Receiver<Result<GridTotals>>,
        sorter: &mut Sorter,
        emit: &mut dyn FnMut(GridPart) -> bool,
    ) -> Result<bool> {
        while let Some(read) = self.early.remove(&self.next) {
            // A cancel stops the hand-off too: the readers' statements may all be done before they look at it.
            if self.cancel.as_ref().is_some_and(|c| c.load(Ordering::SeqCst)) {
                return Err(Error::Interrupted);
            }
            let read = read?;
            let first = self.next == 0;
            self.next += 1;
            self.examined += self.sizes.pop_front().unwrap_or(0);
            // The first part waits for no total; a later one takes them once they are read.
            let told = if first || self.totals.is_some() {
                None
            } else {
                match totals.try_recv() {
                    Ok(told) => Some(told?),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => return Err(ended_early()),
                }
            };
            self.totals = self.totals.or(told);
            let entries = if sorted {
                read.keys.into_iter().zip(read.entries).for_each(|(key, entry)| sorter.push(key, entry));
                Vec::new()
            } else {
                read.entries
            };
            if !emit(GridPart { entries, examined: self.examined, totals: told }) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// Begins `conn`'s read at `state`. A read left open by an earlier list that was cut short is ended first.
fn begin_at(conn: &Connection, state: &Snapshot) -> Result<()> {
    end(conn)?;
    conn.execute_batch("BEGIN")?;
    if let Err(open) = state.open_on(conn) {
        // The read that could not open is ended, so the connection is clean; the error to report is the open's.
        if let Err(ended) = end(conn) {
            tracing::warn!(error = %ended, "catalog.list_pool.end_failed");
        }
        return Err(open.into());
    }
    Ok(())
}

/// Ends `conn`'s read, if one is open. It only read, so nothing is lost.
fn end(conn: &Connection) -> Result<()> {
    if !conn.is_autocommit() {
        conn.execute_batch("ROLLBACK")?;
    }
    Ok(())
}

/// An error that said the same as `e`, for each piece a reader that could not begin answers.
fn copy(e: &Error) -> std::io::Error {
    std::io::Error::other(format!("{e:#}"))
}

/// Joins a thread of the scope, and passes on the panic it ended with, as the scope itself would.
fn join_thread(thread: ScopedJoinHandle<'_, ()>) {
    if let Err(panic) = thread.join() {
        std::panic::resume_unwind(panic);
    }
}

/// The error of a read whose threads ended before it did: one panicked.
fn ended_early() -> Error {
    Error::bare(std::io::Error::other("the list's readers ended before the list"))
}
