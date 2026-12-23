//! The pairing pass: the tier-1 pairs of the pictures that owe them (a `pairs_owed` row, set by the import, of a file
//! present and not pending), against every picture with stored hashes, whatever its file's state
//! (`Catalog::pairing_work`). The join (`pg_dedup::join::Joiner`) holds every picture's stored orientations,
//! built once, and finds the pairs in slices of the owed pictures; each slice is written in short transactions: a pair
//! with its guards (`PairsWriter`), then the picture marked done. A stop or a crash keeps what was written; what is
//! left stays owed, and the next pass makes it. With several slices (a library above [`SLICE`] owed pictures), the next
//! slice's join runs on a thread of its own while this one's pairs are written; the writes stay on the calling thread,
//! which holds the catalog.
//!
//! Which pairs a picture owns: a pair (a, b) with `a < b` (by file id) is owned by `b` if `b` is owed, else by `a` (it is
//! owed: the pass never pairs two pictures that owe nothing). The owner's slice is the one that queries it, so each pair
//! is found and written once, and a picture is done only after every pair it owns is written.
//!
//! **Tracing.** The pass's span is `pairing.run` (inside the lane's `pass.pairing`), and its phase begins before the load,
//! so the load and the store's build are in it. Each stage is a step of the thread it runs on, added as it ends: the load
//! (`pairing.load`, on threads `pair-load-k`), the store (`pairing.store`, on `dedup-k-store`), each slice's join
//! (`pairing.join`, on `pair-join-k`, with its parts `pairing.join_sort`, `_scan`, `_starved`, `_paused`), the lane
//! thread's wait for it (`pairing.join_wait`, idle), each slice's sort (`pairing.sort`), and each write transaction's
//! statements and commit (`pairing.write`, `pairing.commit`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::{PassLevel, Result};
use pg_catalog::{Catalog, PairingWork, PairsBatch};
use pg_dedup::join::{JoinTimes, Joined, Joiner, Pair, Tuning};
use pg_jobs::control::Control;
use pg_jobs::pipeline::Options;
use pg_model::bytes::ByteUnits;
use pg_model::num::{count_u64, index};
use pg_model::progress::PassPhase;
use pg_platform::priority;
use pg_span::{Counts as _, set_field};

// The pairing's steps, on the threads they run on, added to the pass's span as each ends.
/// The lane's thread: the probe of whether anything is owed.
const PROBE: pg_span::Class = pg_span::Class::step("pairing.has_owed");
/// The lane's thread: the load (the id sets read there while the parts scan `analysis`, and the wait for the parts).
const LOAD: pg_span::Class = pg_span::Class::step("pairing.load");
/// The lane's thread: the malformed pictures made pending again.
const REPEND: pg_span::Class = pg_span::Class::step("pairing.repend");
/// The lane's thread: the join's store built on its threads (the wait for them is idle).
const STORE: pg_span::Class = pg_span::Class::step("pairing.store");
/// A join's thread: one slice's join (items: its pairs).
const JOIN: pg_span::Class = pg_span::Class::step("pairing.join");
/// A slice's join's parts, summed over its team's threads (thread time): its sorts, its scans, its waits with nothing to
/// take, and its time in the pass's control (a pause, mostly).
const JOIN_SORT: pg_span::Class = pg_span::Class::nested("pairing.join_sort");
const JOIN_SCAN: pg_span::Class = pg_span::Class::nested("pairing.join_scan");
const JOIN_STARVED: pg_span::Class = pg_span::Class::nested("pairing.join_starved");
const JOIN_PAUSED: pg_span::Class = pg_span::Class::nested("pairing.join_paused");
/// The lane's thread: waiting for a slice's join (idle).
const JOIN_WAIT: pg_span::Class = pg_span::Class::step("pairing.join_wait");
/// The lane's thread: a slice's pairs sorted by owner (items: its pairs).
const SORT: pg_span::Class = pg_span::Class::step("pairing.sort");
/// The lane's thread: a write transaction's statements (items: its pairs), and its commit.
const CLASS_WRITE: pg_span::Class = pg_span::Class::step("pairing.write");
const COMMIT: pg_span::Class = pg_span::Class::step("pairing.commit");

/// The owed pictures per slice of the join: bounds a slice's query side and pairs in memory, and makes the writes
/// incremental. Every slice sorts the whole stored side again and sets up every probe again, so fewer, larger slices
/// cost less (docs/reference/PROFILING.md, "The pairing pass", gate G5).
pub const SLICE: usize = 200_000;
/// The page cache of the pass's connections, in bytes: the load's read connection, and the catalog's own while the pass
/// writes (`Catalog::bounded_cache`). The load reads `analysis` once, in order, and the writes look rows up by key, so
/// neither needs the app's 256 MB. Measured on 187,804 pictures (docs/reference/PROFILING.md, "The pairing pass"): 16,
/// 32, 64 and 256 MB gave a peak commit of 131, 150, 184 and 214 MB, the load and the writes no faster above 16.
pub const CACHE: u64 = 16 * u64::MIB;
/// The owed pictures per write transaction: the most whose write holds the catalog's write lock no longer than a
/// transaction of 2,000 did before the pairing plan's second round, step 7 (with its guard read row by row, ~3.6 ms;
/// one picture's statements and commit now take ~0.88 µs, so ~4,050 fit; docs/reference/PROFILING.md, "The settings
/// again"). A stop lands between two transactions, so it waits no longer either.
pub const WRITE: usize = 4_000;

/// What a pass may be tuned by: the defaults are [`SLICE`], [`CACHE`], [`WRITE`], the join's own ([`Tuning`]), a
/// load in as many parts as the join has threads, and no forced guard. The tests and the probe (`PG_PROBE_SLICE`,
/// `PG_PROBE_CACHE_KIB`, `PG_PROBE_WRITE`, `PG_PROBE_LOAD_PARTS`, `PG_PROBE_FEW`, `PG_PROBE_WIDTHS`, `PG_PROBE_BLOCK`, `PG_PROBE_GUARD`)
/// set others: a small slice runs the multi-slice path, with its write overlap, on a small library. The probes, which
/// live in pg-catalog's examples, take the cache and the write batch from `PG_PROBE_CACHE_KIB` and `PG_PROBE_WRITE`
/// (they have no default, so a measurement names the values it used).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// The owed pictures per slice (at least 1).
    pub slice: usize,
    /// The page cache of the pass's connections, in bytes.
    pub cache: u64,
    /// The owed pictures per write transaction (at least 1).
    pub write: usize,
    /// The parts the load reads `analysis` in (`Reader::pairing_work_split`); `None`: the join's threads.
    pub load_parts: Option<usize>,
    /// The join's few-owed threshold and head widths.
    pub join: Tuning,
    /// Every write reads its pictures' analyses (`PairsWritten::guarded`), as when the catalog changed after the load:
    /// the guard's path, tested and timed on a catalog nothing changes.
    pub guard: bool,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { slice: SLICE, cache: CACHE, write: WRITE, load_parts: None, join: Tuning::default(), guard: false }
    }
}

/// What a pass did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PairStats {
    /// The owed pictures paired (their pairs stored where they are found, and marked done).
    pub files: usize,
    /// The pairs stored.
    pub pairs: usize,
    /// The analyses left out for having no stored hashes (`PairingWork::legacy`).
    pub legacy: u64,
    /// The analyses left out for stored hashes that don't read as this build's (`PairingWork::malformed`).
    pub malformed: usize,
    /// Of those, the files made pending, to be analysed again (`PairsWriter::repend_malformed`).
    pub repended: usize,
    /// The write transactions that read their pictures' analyses (`PairsWritten::guarded`): something the pairs depend
    /// on changed after the load.
    pub guarded: usize,
    /// Whether every owed picture was paired (false: the pass was stopped, or the catalog's pairing became another
    /// build's).
    pub complete: bool,
    /// Where the pass's time went.
    pub timings: Timings,
}

/// Where a pass's time went (wall clock). The joins run on a thread of their own and the writes on the calling thread,
/// so with several slices the two overlap, and their sum is more than the pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Timings {
    /// Reading the pictures (`Catalog::pairing_work`).
    pub load: Duration,
    /// Building the join's store (`Joiner::new_on`: every picture's hashes permuted, on the join's threads).
    pub store: Duration,
    /// The joins.
    pub join: Duration,
    /// The joins' parts, summed over the slices.
    pub joins: JoinTimes,
    /// The write statements, their transactions' commits left out.
    pub write: Duration,
    /// The commits of the write transactions.
    pub commit: Duration,
}

/// Pairs what is owed, with the default [`Settings`]. Nothing owed is one probe, and no hash is read.
pub fn pair(catalog: &mut Catalog, opts: &Options, ctl: &Control) -> Result<PairStats> {
    pair_with(catalog, opts, Settings::default(), ctl)
}

/// Sets the pass's own stop and wakes a paused join to see it, when the pass leaves however it leaves (the slices are
/// done, a stop, a write's error, a panic): a join still running for the next slice then ends, and the scope that runs
/// it is not held until the user resumes.
struct AbortOnDrop<'a> {
    abort: &'a AtomicBool,
    ctl: &'a Control,
}

impl Drop for AbortOnDrop<'_> {
    fn drop(&mut self) {
        self.abort.store(true, Ordering::SeqCst);
        self.ctl.wake();
    }
}

/// [`pair`] with `settings`.
pub fn pair_with(catalog: &mut Catalog, opts: &Options, settings: Settings, ctl: &Control) -> Result<PairStats> {
    pair_at(catalog, opts, settings, ctl, PassLevel::Info)
}

/// [`pair_with`], its span and records at `level` (the lane's round's).
pub fn pair_at(
    catalog: &mut Catalog,
    opts: &Options,
    settings: Settings,
    ctl: &Control,
    level: PassLevel,
) -> Result<PairStats> {
    // The pass's span. Each stage is a step added to it as it ends (on the thread it ran on); its transactions' time is
    // rolled up into it at each child's close.
    let pass = run_span!(
        level,
        "pairing.run",
        pass = "pairing",
        tally_scope = true,
        malformed = tracing::field::Empty,
        repended = tracing::field::Empty,
        pairs = tracing::field::Empty,
        guarded = tracing::field::Empty,
        slices = tracing::field::Empty,
        complete = tracing::field::Empty
    );
    let _pass = pass.enter();
    let workers = opts.workers.get();
    let parts = settings.load_parts.unwrap_or(workers);
    at_level!(
        level,
        slice = settings.slice,
        cache_bytes = settings.cache,
        write = settings.write,
        load_parts = parts,
        workers,
        guard = settings.guard,
        join = ?settings.join,
        "pairing.config"
    );
    let paused_before = ctl.paused_total();
    let owed = {
        let _probe = pg_span::tally_timer(PROBE);
        catalog.has_owed_pairs()?
    };
    if !owed {
        return Ok(PairStats { complete: true, ..PairStats::default() });
    }
    // The phase begins before the load, so the load and the store's build are in it: its total is the owed pictures,
    // known once the load has read them. It ends when this is dropped, however the pass leaves.
    let _phase = ctl.begin(PassPhase::Pairing, 0);
    let start = || priority::set_current_thread(opts.priority);
    let loading = Instant::now();
    // The load's step: the cache bounded, and the pictures read.
    let load = pg_span::tally_timer(LOAD);
    // The catalog's cache is bounded until the pass returns, however it leaves.
    let mut catalog = catalog.bounded_cache(settings.cache)?;
    // Read on connections of their own, `analysis` in as many parts as the join has threads, closed (their caches
    // freed) as soon as the pictures are read.
    // Gated on the Upgrade's pairing step (D32): while it waits, the pass has nothing to pair and is not complete.
    let read = pg_catalog::skip_while_upgrading(catalog.reader(settings.cache)?.pairing_work_split(parts, &start))?;
    drop(load);
    let Some(mut work) = read else {
        tracing::debug!(pass = "pairing", reason = "upgrade pending", "pass.skipped");
        return Ok(PairStats { complete: false, ..PairStats::default() });
    };
    if settings.guard {
        // An epoch no catalog has: every write finds another.
        work.marks.epoch = -1;
    }
    let mut stats = PairStats { legacy: work.legacy, complete: true, ..PairStats::default() };
    stats.timings.load = loading.elapsed();
    let owed_count = work.owed.iter().filter(|&&o| o).count();
    at_level!(
        level,
        pictures = work.ids.len(),
        owed = owed_count,
        legacy = work.legacy,
        malformed = work.malformed.len(),
        version_matches = work.marks.version == pg_model::versions::PAIRING_VERSION,
        load_ms = stats.timings.load.as_secs_f64() * 1e3,
        "pairing.loaded"
    );
    // Another build prepared the catalog since this one did: its pairing owes the pairs, and these would not be its.
    if work.marks.version != pg_model::versions::PAIRING_VERSION {
        stats.complete = false;
        set_field(&pass, "complete", false);
        return Ok(stats);
    }
    // The stored hashes that don't read (section 6) were left out of the load, and are counted, said once per pass (its
    // span), and analysed again: their owed rows go and their files are pending, so no pass loads them again as they are.
    stats.malformed = work.malformed.len();
    if !work.malformed.is_empty() {
        let _repend = pg_span::tally_timer(REPEND);
        set_field(&pass, "malformed", count_u64(stats.malformed));
        let tx = catalog.tx()?;
        stats.repended = tx.pairs_writer()?.repend_malformed(&work)?;
        tx.commit()?;
        set_field(&pass, "repended", count_u64(stats.repended));
    }
    let owed: Vec<usize> = work.owed.iter().enumerate().filter(|&(_, &o)| o).map(|(i, _)| i).collect();
    // The owed pictures are the pass's total, and its `pending` record.
    pass.total(count_u64(owed.len()));
    pg_span::live(&pass).total(count_u64(owed.len()));
    ctl.raise_total(count_u64(owed.len()));
    let pending = count_u64(owed.len());
    if pending > 0 {
        at_level!(level, count = pending, "pending.pairing");
    } else {
        tracing::debug!(count = pending, "pending.pairing");
    }
    if owed.is_empty() {
        set_field(&pass, "complete", true);
        return Ok(stats);
    }
    let building = Instant::now();
    // The join's store is the only copy of the hashes from here on: the load's (24 MB on 187,804 pictures) goes as soon
    // as the store is made, freed on a thread of its own beside the first join (on the pass's thread it took 1.9 ms, a
    // proven 1% of a one-worker join for 300 owed), and the guard asks the join for a picture's (`Joiner::original`).
    let hashes = std::mem::take(&mut work.hashes);
    let joiner = {
        let mut step = pg_span::tally_timer(STORE);
        step.items(count_u64(hashes.len()));
        Joiner::new_on(&hashes, &work.owed, workers, &start)?.tuned(settings.join)
    };
    stats.timings.store = building.elapsed();

    // The joins stop for the user's stop and pause, and for the pass's own stop (`AbortOnDrop`).
    let abort = AtomicBool::new(false);
    let control = || {
        pg_span::tick();
        ctl.checkpoint_until(&abort)
    };
    // A join's thread panicked: the pass stops (the panic resumes on it), and a thread paused in `control` is woken to
    // see the stop.
    let stop = || {
        abort.store(true, Ordering::SeqCst);
        ctl.wake();
    };
    // On a thread of its own at the pass's priority: the join's preparation (the slice's owed pictures) runs there. The
    // join is a step of that thread; its parts, summed over its team, are the pass's as they end.
    let join = |slice: &[usize]| -> (Option<Joined>, Duration) {
        start();
        let mut step = pg_span::tally_timer(JOIN);
        let joining = Instant::now();
        let joined = match (slice.first(), slice.last()) {
            (Some(&first), Some(&last)) => joiner.join(first..last + 1, workers, &start, &control, &stop),
            _ => Some(Joined { pairs: Vec::new(), times: JoinTimes::default() }),
        };
        if let Some(joined) = &joined {
            step.items(count_u64(joined.pairs.len()));
            let times = joined.times;
            let parts = [
                (JOIN_SORT, times.sort),
                (JOIN_SCAN, times.scan),
                (JOIN_STARVED, times.starved),
                (JOIN_PAUSED, times.paused),
            ];
            for (class, took) in parts {
                pg_span::tally_here(class, Some(took), 0);
            }
        }
        (joined, joining.elapsed())
    };
    let slices: Vec<&[usize]> = owed.chunks(settings.slice.max(1)).collect();
    set_field(&pass, "slices", count_u64(slices.len()));
    std::thread::scope(|scope| -> Result<()> {
        // Dropped when this closure returns, before the scope joins a join still running.
        let _abort = AbortOnDrop { abort: &abort, ctl };
        // The thread frees the load's hashes on its own, beside the joins. It is joined where the closure ends (below).
        let free = spawn_named(scope, "pair-free".to_string(), pass.clone(), move || {
            start();
            drop(hashes);
        });
        let join = &join;
        let mut next = slices
            .first()
            .map(|&slice| spawn_named(scope, "pair-join-0".to_string(), pass.clone(), move || join(slice)));
        for (k, &slice) in slices.iter().enumerate() {
            let Some(running) = next.take() else { break };
            // The lane's thread waits for the slice's join: a step of its own, marked idle.
            let (joined, took) = {
                let _step = pg_span::tally_timer(JOIN_WAIT);
                let _idle = pg_span::idle_for("pair join");
                running.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            };
            stats.timings.join += took;
            let Some(joined) = joined else {
                stats.complete = false;
                break;
            };
            stats.timings.joins += joined.times;
            tracing::debug!(
                slice = k,
                pictures = slice.len(),
                pairs = joined.pairs.len(),
                join_ms = took.as_secs_f64() * 1e3,
                "pairing.slice"
            );
            // The next slice's join runs while this one's pairs are written (a pair can come from any chunk, so no
            // picture is done before its slice's join ends).
            next = slices
                .get(k + 1)
                .map(|&slice| spawn_named(scope, format!("pair-join-{}", k + 1), pass.clone(), move || join(slice)));
            let batches = slice.chunks(settings.write.max(1));
            if !write_slice(&mut catalog, &work, &joiner, batches, joined.pairs, ctl, &mut stats)? {
                stats.complete = false;
                break;
            }
        }
        free.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        Ok(())
    })?;
    pass.items(count_u64(stats.files));
    set_field(&pass, "pairs", count_u64(stats.pairs));
    set_field(&pass, "guarded", count_u64(stats.guarded));
    set_field(&pass, "complete", stats.complete);
    pass.paused(ctl.paused_total().saturating_sub(paused_before));
    Ok(stats)
}

/// Writes one slice's pairs and marks its pictures done, one transaction for each of `batches` (the slice's owed
/// pictures, ascending, in runs of `Settings::write`). False when a stop came between two transactions, or the catalog's
/// pairing became another build's: what was written stays, and the rest stays owed. The sort is a `pairing.sort` step,
/// and each transaction's statements and commit are `pairing.write` and `pairing.commit` steps.
fn write_slice(
    catalog: &mut Catalog,
    work: &PairingWork,
    joiner: &Joiner<'_>,
    batches: std::slice::Chunks<'_, usize>,
    mut pairs: Vec<Pair>,
    ctl: &Control,
    stats: &mut PairStats,
) -> Result<bool> {
    {
        let mut step = pg_span::tally_timer(SORT);
        step.items(count_u64(pairs.len()));
        pairs.sort_unstable_by_key(|p| owner(p, &work.owed));
    }
    // The stored hashes as the guard compares them (`analysis.pdq_dihedral`), from the join's store.
    let hashes = |i: usize| joiner.original(i).map(|h| pg_model::pdq::to_blob(&h));
    let mut at = 0;
    let mut owned: Vec<(usize, usize, u32)> = Vec::new();
    for owners in batches {
        pg_span::tick();
        if !ctl.checkpoint() {
            return Ok(false);
        }
        // The pairs the batch's owners own: the slice's pairs are sorted by owner, and its owners ascend, so they are the
        // next run. Every pair a picture owns is in its transaction, so a picture done has all its pairs written.
        let last = owners.last().copied().unwrap_or(0);
        let end = at + pairs.get(at..).map_or(0, |rest| rest.partition_point(|p| owner(p, &work.owed) <= last));
        owned.clear();
        owned.extend(pairs.get(at..end).unwrap_or(&[]).iter().map(|p| (index(p.a), index(p.b), p.distance)));
        at = end;
        let writing = Instant::now();
        let mut step = pg_span::tally_timer(CLASS_WRITE);
        step.items(count_u64(owned.len()));
        let tx = catalog.tx()?;
        let Some(written) = tx.pairs_writer()?.write(work, PairsBatch { owners, pairs: &owned }, &hashes)? else {
            // The pairing version is another build's: nothing of this batch was written (the transaction rolls back).
            return Ok(false);
        };
        drop(step);
        let committing = Instant::now();
        {
            let _step = pg_span::tally_timer(COMMIT);
            tx.commit()?;
        }
        let commit = committing.elapsed();
        let write = committing.duration_since(writing);
        stats.timings.commit += commit;
        stats.timings.write += write;
        tracing::debug!(
            pairs = count_u64(written.pairs),
            files = count_u64(written.done),
            guarded = written.guarded,
            write_ms = write.as_secs_f64() * 1e3,
            commit_ms = commit.as_secs_f64() * 1e3,
            "pairing.batch"
        );
        stats.pairs += written.pairs;
        stats.files += written.done;
        stats.guarded += usize::from(written.guarded);
        ctl.set_done(count_u64(stats.files));
    }
    Ok(true)
}

/// Spawns a scoped thread named `name` (a Linux thread name holds 15 bytes), which adopts `span` before its work: the
/// thread's records and movement belong to the pass that spawned it. A thread the OS refuses to start is the same
/// failure a `Scope::spawn` is, so it resumes the unwinding with the OS error.
fn spawn_named<'scope, T: Send + 'scope>(
    scope: &'scope std::thread::Scope<'scope, '_>,
    name: String,
    span: tracing::Span,
    work: impl FnOnce() -> T + Send + 'scope,
) -> std::thread::ScopedJoinHandle<'scope, T> {
    // On a lane's thread, the name carries the lane (`lane-K-pair-join-0`).
    let name = pg_jobs::pipeline::lane_named(name);
    let spawned = std::thread::Builder::new().name(name).spawn_scoped(scope, move || {
        pg_span::adopt(&span);
        work()
    });
    spawned.unwrap_or_else(|error| std::panic::resume_unwind(Box::new(error)))
}

/// The picture that owns the pair (see the module doc).
fn owner(pair: &Pair, owed: &[bool]) -> usize {
    let b = index(pair.b);
    if owed.get(b).copied().unwrap_or(false) { b } else { index(pair.a) }
}
