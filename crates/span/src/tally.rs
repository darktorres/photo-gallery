//! Tallies: a step repeated many times (a batch's write, a tier's query, a worker's wait), totalled across the threads
//! that run it. A tally's times are thread time (the sum over threads), so they can exceed the wall time of the span
//! that owns them.
//!
//! A tally belongs to a span that declares `tally_scope = true` (the subscriber gives that span a [`Scope`]). There are
//! two ways to reach one:
//!
//! - [`TallyHandle`]: created for a span the caller holds (the scan's walk span owns its counters this way).
//! - [`tally_here`] and [`tally_timer`]: a call from anywhere on the thread, credited to the nearest enabled scope
//!   above the thread's current span (a transaction's wait, hold and commit, which many callers reach). The scope is
//!   resolved once per thread and current span and then cached, so a repeated call costs a lookup of the current span
//!   and a cache probe, not a walk of the span tree.
//!
//! A [`Class`] says what a tally is: its name, its [`StepKind`] (an exclusive step partitions its thread's time, a nested
//! one runs inside another step, a flow only counts), whether its totals roll up into the enclosing spans' at each
//! close, whether a slow occurrence is an outlier worth a record (`outlier_ms`), and whether it reads the thread's CPU
//! time too. A timer of an exclusive or nested class is also an open step on its thread's step stack while it runs, so
//! the watchdog sees it before it ends.
//!
//! The totals are per thread: each thread that adds to a tally has its own cache-line-sized cell, made and registered at
//! its first add. Only that thread writes the cell, so an add is a load and a store, and a reading sums the cells of
//! every thread that has added. A per-entry loop uses [`Batched`], which adds locally and reaches the cell once per 1,024
//! adds.
//!
//! A tally of a span the filter disabled is inert but still counts the thread's movement.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use tracing_subscriber::registry::{LookupSpan, Registry};

use crate::breakdown;
use crate::clock;
use crate::names;
use crate::pulse;
use crate::steps::{StepKind, StepToken};
use crate::unit::Unit;

/// What a tally is: its name in the records, its kind, whether it always times, whether its totals roll up, its
/// outlier threshold and whether it reads CPU time. Build one with the constructors ([`Class::step`],
/// [`Class::nested`], [`Class::flow`], [`Class::untimed`]) and the modifiers ([`Class::rollup`], [`Class::outlier_ms`],
/// [`Class::cpu`]); they are `const`, so a class is a constant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Class {
    /// The tally's name in the records (`catalog.tx.wait`).
    pub name: &'static str,
    /// True: the tally times each occurrence. False: it counts always and times only while `timing` is on (the
    /// count-only uses of [`Class::untimed`]; the record marks such a tally `"timed": false`). A flow never times.
    pub timed: bool,
    /// True: at each child span's close, the child's totals are added to every enclosing span's totals too, so a pass
    /// that includes its transactions' waits reports them without a walk.
    pub rollup: bool,
    /// How the step's time relates to its thread's time.
    pub kind: StepKind,
    /// For a unit class: an occurrence that takes at least this many milliseconds is reported as an outlier (see
    /// [`UnitScope`](crate::UnitScope)). 0: never.
    pub outlier_ms: u32,
    /// True: each timed occurrence also reads the thread's CPU time at its start and its end (per-folder and per-batch
    /// steps only: the read is a system call).
    pub cpu: bool,
}

impl Class {
    /// An exclusive step, always timed: it partitions its thread's time (a folder's listing, a batch's write).
    pub const fn step(name: &'static str) -> Class {
        Class { name, timed: true, rollup: false, kind: StepKind::Exclusive, outlier_ms: 0, cpu: false }
    }

    /// A nested step, always timed: it runs inside another step (a transaction's hold inside a batch's write).
    pub const fn nested(name: &'static str) -> Class {
        Class { name, timed: true, rollup: false, kind: StepKind::Nested, outlier_ms: 0, cpu: false }
    }

    /// A flow: items through a stage, counted and never timed, never on the step stack. A span can declare a balance
    /// between flows ([`balance`]).
    pub const fn flow(name: &'static str) -> Class {
        Class { name, timed: false, rollup: false, kind: StepKind::Flow, outlier_ms: 0, cpu: false }
    }

    /// A count-only tally that is not a step: counts always, times only while the debug timing switch is on, and is
    /// never on the step stack. Only for uses that are not steps; a step is [`Class::step`] or [`Class::nested`].
    pub const fn untimed(name: &'static str) -> Class {
        Class { name, timed: false, rollup: false, kind: StepKind::Nested, outlier_ms: 0, cpu: false }
    }

    /// The same class, with its totals rolled up into the enclosing spans' at each close.
    pub const fn rollup(self) -> Class {
        Class { rollup: true, ..self }
    }

    /// The same class as a unit class: a [`UnitScope`](crate::UnitScope) of it that takes at least `ms` milliseconds is
    /// reported as an outlier.
    pub const fn outlier_ms(self, ms: u32) -> Class {
        Class { outlier_ms: ms, ..self }
    }

    /// The same class, also reading the thread's CPU time at each occurrence's start and end. Per-folder and per-batch
    /// steps only.
    pub const fn cpu(self) -> Class {
        Class { cpu: true, ..self }
    }

    /// Whether an occurrence starting now reads the clock: a timed step always, an untimed tally under the debug timing
    /// switch, a flow never.
    fn times_now(self) -> bool {
        !matches!(self.kind, StepKind::Flow) && (self.timed || clock::timing())
    }
}

/// One thread's cell of a tally's totals, alone on its cache line. Only the thread that made it writes it (see
/// [`Cells::mine`]), so its counters are plain loads and stores.
#[repr(align(64))]
#[derive(Default)]
struct Cell {
    count: AtomicU64,
    total_ns: AtomicU64,
    max_ns: AtomicU64,
    items: AtomicU64,
    cpu_ns: AtomicU64,
}

/// The cells of one tally: one per thread that has added to it. A cell is registered here when its thread first adds, and
/// a reading sums the cells.
#[derive(Default)]
struct Cells {
    list: Mutex<Vec<Arc<Cell>>>,
}

thread_local! {
    /// The calling thread's cell of each tally it has added to, by the tally's cell list. The list is weak: a tally that
    /// has closed is pruned the next time this thread makes a cell.
    static MINE: RefCell<Vec<(Weak<Cells>, Arc<Cell>)>> = const { RefCell::new(Vec::new()) };
}

impl Cells {
    /// The calling thread's cell in this tally, made and registered on the thread's first add. `None` when the thread is
    /// tearing down (it has no cells then, so nothing is added).
    fn mine(self: &Arc<Self>) -> Option<Arc<Cell>> {
        MINE.try_with(|mine| {
            let mut mine = mine.borrow_mut();
            if let Some((_, cell)) = mine.iter().find(|(owner, _)| owner.as_ptr() == Arc::as_ptr(self)) {
                return Arc::clone(cell);
            }
            let cell = Arc::new(Cell::default());
            lock(&self.list).push(Arc::clone(&cell));
            mine.retain(|(owner, _)| owner.strong_count() > 0);
            // The weak reference keeps this tally's allocation, so no other tally's address can equal `as_ptr` while
            // the entry is here.
            mine.push((Arc::downgrade(self), Arc::clone(&cell)));
            cell
        })
        .ok()
    }
}

/// Adds `n` to a counter that only the calling thread writes: a load and a store.
fn bump(counter: &AtomicU64, n: u64) {
    counter.store(counter.load(Ordering::Relaxed).saturating_add(n), Ordering::Relaxed);
}

/// Raises a counter that only the calling thread writes to `n`, if it is smaller.
fn raise(counter: &AtomicU64, n: u64) {
    if n > counter.load(Ordering::Relaxed) {
        counter.store(n, Ordering::Relaxed);
    }
}

/// One tally's totals, shared by every handle and every thread that adds to it.
pub struct TallyData {
    class: Class,
    cells: Arc<Cells>,
}

/// A point-in-time reading of a tally's totals.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Totals {
    /// Occurrences so far.
    pub count: u64,
    /// The sum of the timed occurrences, in milliseconds (thread time).
    pub total_ms: f64,
    /// The longest timed occurrence, in milliseconds.
    pub max_ms: f64,
    /// Items the occurrences processed.
    pub items: u64,
    /// The thread CPU time of the occurrences, in milliseconds (0 for a class that does not read CPU).
    pub cpu_ms: f64,
}

impl TallyData {
    /// A tally with nothing added yet.
    pub fn new(class: Class) -> TallyData {
        TallyData { class, cells: Arc::new(Cells::default()) }
    }

    /// The tally's class.
    pub fn class(&self) -> Class {
        self.class
    }

    /// Adds one occurrence that took `dur` (if it was timed) and processed `items`. Bumps the calling thread's movement.
    pub fn add(&self, dur: Option<Duration>, items: u64) {
        self.add_full(dur, items, None);
    }

    /// Adds one occurrence with its CPU time, if it was read.
    pub(crate) fn add_full(&self, dur: Option<Duration>, items: u64, cpu_ns: Option<u64>) {
        if let Some(cell) = self.cells.mine() {
            bump(&cell.count, 1);
            if items > 0 {
                bump(&cell.items, items);
            }
            if let Some(dur) = dur {
                let ns = clock::ns_of(dur);
                bump(&cell.total_ns, ns);
                raise(&cell.max_ns, ns);
            }
            if let Some(cpu) = cpu_ns {
                bump(&cell.cpu_ns, cpu);
            }
        }
        pulse::tick();
    }

    /// Adds a batch of occurrences summed by the caller ([`Batched`]). Does not bump movement: each add did.
    fn add_sums(&self, sums: &Sums) {
        if let Some(cell) = self.cells.mine() {
            bump(&cell.count, sums.count);
            bump(&cell.items, sums.items);
            bump(&cell.total_ns, sums.total_ns);
            raise(&cell.max_ns, sums.max_ns);
            bump(&cell.cpu_ns, sums.cpu_ns);
        }
    }

    /// Adds a child's totals (a rollup): counts, times and items, the maximum kept as the larger.
    pub fn absorb(&self, other: Totals) {
        if let Some(cell) = self.cells.mine() {
            bump(&cell.count, other.count);
            bump(&cell.items, other.items);
            bump(&cell.total_ns, clock::ns_of(from_ms(other.total_ms)));
            raise(&cell.max_ns, clock::ns_of(from_ms(other.max_ms)));
            bump(&cell.cpu_ns, clock::ns_of(from_ms(other.cpu_ms)));
        }
    }

    /// The totals now: the sum of the threads' cells (the maximum the largest).
    pub fn snapshot(&self) -> Totals {
        let mut count = 0u64;
        let mut total_ns = 0u64;
        let mut max_ns = 0u64;
        let mut items = 0u64;
        let mut cpu_ns = 0u64;
        for cell in lock(&self.cells.list).iter() {
            count = count.saturating_add(cell.count.load(Ordering::Relaxed));
            total_ns = total_ns.saturating_add(cell.total_ns.load(Ordering::Relaxed));
            max_ns = max_ns.max(cell.max_ns.load(Ordering::Relaxed));
            items = items.saturating_add(cell.items.load(Ordering::Relaxed));
            cpu_ns = cpu_ns.saturating_add(cell.cpu_ns.load(Ordering::Relaxed));
        }
        Totals {
            count,
            total_ms: clock::ms_of_ns(total_ns),
            max_ms: clock::ms_of_ns(max_ns),
            items,
            cpu_ms: clock::ms_of_ns(cpu_ns),
        }
    }
}

/// A duration from milliseconds, clamped to zero for a value that is negative or not finite.
fn from_ms(ms: f64) -> Duration {
    Duration::try_from_secs_f64(ms / 1000.0).unwrap_or_default()
}

/// A declared balance between a span's flows (F16): at the span's close, the `whole` flow's items should equal the sum
/// of the `parts`' items. The subscriber checks it and writes a `warn` record `flow imbalance` when it does not hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Balance {
    /// The flow that is split.
    pub whole: &'static str,
    /// The flows it splits into.
    pub parts: &'static [&'static str],
}

/// The tallies a scope span owns, by name, and its declared balances: the subscriber inserts one (as an `Arc<Scope>`
/// extension) for each span with `tally_scope = true`.
#[derive(Default)]
pub struct Scope {
    tallies: Mutex<BTreeMap<&'static str, Arc<TallyData>>>,
    balances: Mutex<Vec<Balance>>,
}

impl Scope {
    /// The tally named by `class`, created on first use. The scope lock is held only for the lookup. A name keeps the
    /// class it was first added with.
    pub(crate) fn get_or_insert(&self, class: Class) -> Arc<TallyData> {
        let mut tallies = lock(&self.tallies);
        Arc::clone(tallies.entry(class.name).or_insert_with(|| Arc::new(TallyData::new(class))))
    }

    /// Every tally of this scope, for the subscriber's close and rollup, cloned out under the lock.
    pub fn all(&self) -> Vec<Arc<TallyData>> {
        lock(&self.tallies).values().cloned().collect()
    }

    /// The balances declared on this scope's span ([`balance`]), one per whole flow (a later declaration of the same
    /// whole replaces the earlier one).
    pub fn balances(&self) -> Vec<Balance> {
        lock(&self.balances).clone()
    }

    /// Declares a balance, replacing an earlier one of the same whole.
    fn declare(&self, declared: Balance) {
        let mut balances = lock(&self.balances);
        match balances.iter_mut().find(|b| b.whole == declared.whole) {
            Some(existing) => *existing = declared,
            None => balances.push(declared),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The scope of `span` itself, if the subscriber gave it one (a span created with `tally_scope = true` under the run's
/// subscriber or a test's capture). A crate outside the subscriber stack reads a scope's tallies through this, without
/// the registry.
pub fn scope_of(span: &tracing::Span) -> Option<Arc<Scope>> {
    span.with_subscriber(|(id, dispatch)| {
        let registry = dispatch.downcast_ref::<Registry>()?;
        let span_ref = registry.span(id)?;
        span_ref.extensions().get::<Arc<Scope>>().cloned()
    })
    .flatten()
}

/// Declares that, in `span`, the flow `whole` balances the flows `parts` (see [`Balance`]). The span must be a tally
/// scope (`tally_scope = true`); on any other span, or a disabled one, the declaration is ignored. Declare it once,
/// where the span is created.
pub fn balance(span: &tracing::Span, whole: &'static str, parts: &'static [&'static str]) {
    if let Some(scope) = scope_of(span) {
        scope.declare(Balance { whole, parts });
    }
}

/// A tally of a span the caller holds. Adds go to the span's scope when the span is enabled; a disabled span's handle is
/// inert, but its adds still bump the thread's movement, so a filtered span's loop still shows progress.
pub struct TallyHandle {
    data: Option<Arc<TallyData>>,
    class: Class,
}

/// Creates the handle of `class` on `span`. The span must have been created with `tally_scope = true` by a subscriber
/// that gives scopes; otherwise (or when the span is disabled) the handle is inert.
pub fn handle(span: &tracing::Span, class: Class) -> TallyHandle {
    let data = scope_of(span).map(|scope| scope.get_or_insert(class));
    TallyHandle { data, class }
}

impl TallyHandle {
    /// Adds one occurrence that processed `items`, timed by the caller (`dur` only if the class times it).
    pub fn add(&self, dur: Option<Duration>, items: u64) {
        self.add_full(dur, items, None);
    }

    /// Adds one occurrence with its CPU time, if it was read.
    fn add_full(&self, dur: Option<Duration>, items: u64, cpu_ns: Option<u64>) {
        let dur = dur.filter(|_| self.class.times_now());
        match &self.data {
            Some(data) => data.add_full(dur, items, cpu_ns.filter(|_| dur.is_some())),
            None => pulse::tick(),
        }
    }

    /// The handle's class.
    pub fn class(&self) -> Class {
        self.class
    }

    /// The totals of this handle's tally now, or `None` when the handle is inert (its span is disabled).
    pub fn totals(&self) -> Option<Totals> {
        self.data.as_ref().map(|data| data.snapshot())
    }

    /// Times one occurrence: the timer adds it when dropped, and is an open step of the thread while it runs. Inert (no
    /// clock read, no step) when the class does not time now.
    pub fn timer(&self) -> Timer<'_> {
        Timer::begin(Owner::Handle(self), self.class, None)
    }

    /// A local accumulator for a per-entry loop: adds are summed on the calling thread and reach the tally every
    /// 1,024 adds and when it drops (see [`Batched`]).
    pub fn batched(&self) -> Batched<'_> {
        Batched { data: self.data.as_deref(), class: self.class, sums: Sums::default() }
    }
}

/// Adds one occurrence of `class` to the nearest enabled scope above the calling thread's current span. A thread with
/// no enabled scope above it counts nothing (its movement still counts).
pub fn tally_here(class: Class, dur: Option<Duration>, items: u64) {
    here_add(class, dur, items, None);
}

/// Times one occurrence of `class` on the calling thread: added to the nearest enabled scope when the timer drops. An
/// open step of the thread while it runs, as [`TallyHandle::timer`]'s.
pub fn tally_timer(class: Class) -> Timer<'static> {
    Timer::begin(Owner::Here, class, None)
}

/// Slots in the per-thread cache of the current scope's tallies.
const HERE_SLOTS: usize = 32;

/// The per-thread cache of `tally_here`'s scope: the current span it was resolved for, the scope found above it (weak,
/// so a closed scope is seen as gone), and that scope's tallies by name address and length.
struct Here {
    /// Whether `span` and `scope` hold a resolution.
    resolved: bool,
    /// The current span's id (0: no current span).
    span: u64,
    /// The nearest scope above it, if any.
    scope: Option<Weak<Scope>>,
    /// The scope's tallies used on this thread, direct-mapped by the class name's address and length.
    tallies: [Option<(usize, usize, Arc<TallyData>)>; HERE_SLOTS],
}

/// What a cached add did.
enum Added {
    /// Added to the scope's tally.
    Yes,
    /// There is no scope above the current span.
    NoScope,
    /// The cache was in use (a re-entrant call): the caller takes the slow path.
    Busy,
}

thread_local! {
    static HERE: RefCell<Here> = const {
        RefCell::new(Here { resolved: false, span: 0, scope: None, tallies: [const { None }; HERE_SLOTS] })
    };
}

impl Here {
    /// Runs `add` on the tally of `class` in the nearest scope above `span`, resolving and caching it as needed.
    fn add(&mut self, span: Option<u64>, class: Class, add: impl FnOnce(&TallyData)) -> Added {
        let key = span.unwrap_or(0);
        let valid = self.resolved && self.span == key && self.scope.as_ref().is_none_or(|w| w.strong_count() > 0);
        if !valid {
            let scope = span.and_then(resolve_scope);
            self.resolved = true;
            self.span = key;
            self.scope = scope.as_ref().map(Arc::downgrade);
            self.tallies.fill(None);
        }
        let Some(weak) = &self.scope else { return Added::NoScope };
        let addr = class.name.as_ptr().addr();
        let len = class.name.len();
        let index = (addr ^ (addr >> 6) ^ len.rotate_left(3)) % HERE_SLOTS;
        if let Some(Some((a, l, data))) = self.tallies.get(index)
            && *a == addr
            && *l == len
        {
            add(data);
            return Added::Yes;
        }
        let Some(scope) = weak.upgrade() else { return Added::NoScope };
        let data = scope.get_or_insert(class);
        add(&data);
        if let Some(slot) = self.tallies.get_mut(index) {
            *slot = Some((addr, len, data));
        }
        Added::Yes
    }
}

/// The id of the calling thread's current span, without cloning the span.
fn current_span_id() -> Option<u64> {
    tracing::dispatcher::get_default(|dispatch| dispatch.current_span().id().map(tracing::Id::into_u64))
}

/// The nearest scope at or above the span `id`.
fn resolve_scope(id: u64) -> Option<Arc<Scope>> {
    let id = tracing::Id::from_non_zero_u64(NonZeroU64::new(id)?);
    tracing::dispatcher::get_default(|dispatch| {
        let registry = dispatch.downcast_ref::<Registry>()?;
        let span_ref = registry.span(&id)?;
        span_ref.scope().find_map(|s| s.extensions().get::<Arc<Scope>>().cloned())
    })
}

/// Adds one occurrence of `class` to the nearest scope above the calling thread's current span (the cached path).
pub(crate) fn here_add(class: Class, dur: Option<Duration>, items: u64, cpu_ns: Option<u64>) {
    let dur = dur.filter(|_| class.times_now());
    let cpu_ns = cpu_ns.filter(|_| dur.is_some());
    let span = current_span_id();
    let added = HERE
        .try_with(|here| match here.try_borrow_mut() {
            Ok(mut here) => here.add(span, class, |data| data.add_full(dur, items, cpu_ns)),
            Err(_) => Added::Busy,
        })
        .unwrap_or(Added::Busy);
    match added {
        Added::Yes => {}
        Added::NoScope => pulse::tick(),
        Added::Busy => match span.and_then(resolve_scope) {
            Some(scope) => scope.get_or_insert(class).add_full(dur, items, cpu_ns),
            None => pulse::tick(),
        },
    }
}

/// Where a timer's occurrence goes: a handle's tally, or the nearest scope above the thread at the timer's end.
pub(crate) enum Owner<'a> {
    /// The handle's tally.
    Handle(&'a TallyHandle),
    /// The nearest scope above the thread.
    Here,
}

/// What a finished timer measured.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Finished {
    /// The occurrence's time, if it was timed.
    pub(crate) dur: Option<Duration>,
    /// Its CPU time, if it was read.
    pub(crate) cpu_ns: Option<u64>,
}

/// A timed occurrence, added when dropped, and an open step of its thread while it runs (for a step class:
/// [`Class::step`] or [`Class::nested`]; an untimed tally or a flow is never on the stack). Set the items it processed
/// with [`Timer::items`] or [`Timer::add_items`].
pub struct Timer<'a> {
    owner: Owner<'a>,
    class: Class,
    start: Option<Instant>,
    cpu_start: Option<u64>,
    items: u64,
    step: Option<StepToken>,
    done: bool,
    /// Time kept out of the occurrence's (a unit's pause, [`Timer::exclude`]).
    excluded: Duration,
    /// What the occurrence measured, set when it ends (read with [`Timer::measured`]).
    measured: Finished,
}

impl<'a> Timer<'a> {
    /// Starts an occurrence of `class`: reads the clock (and the CPU time) if the class times now, and pushes the step.
    pub(crate) fn begin(owner: Owner<'a>, class: Class, unit: Option<Unit>) -> Timer<'a> {
        let start = class.times_now().then(Instant::now);
        let cpu_start = if start.is_some() && class.cpu { clock::thread_cpu_ns() } else { None };
        let step = start
            .filter(|_| class.timed)
            .and_then(|at| pulse::push_step(names::code(class.name), class.kind, clock::us_of(at), unit));
        Timer {
            owner,
            class,
            start,
            cpu_start,
            items: 0,
            step,
            done: false,
            excluded: Duration::ZERO,
            measured: Finished::default(),
        }
    }

    /// The timer's class.
    pub(crate) fn class(&self) -> Class {
        self.class
    }

    /// Keeps `d` out of the occurrence's time (a unit's pause): its tally, its step's close and its caller see the time
    /// less `d`.
    pub(crate) fn exclude(&mut self, d: Duration) {
        self.excluded = self.excluded.saturating_add(d);
    }

    /// The timer's step, if it pushed one.
    pub(crate) fn token(&self) -> Option<StepToken> {
        self.step
    }

    /// Ends the occurrence: pops the step and adds the occurrence to its tally. Idempotent (the drop calls it too).
    /// What it measured is kept for [`Timer::measured`].
    pub(crate) fn finish(&mut self) {
        if self.done {
            return;
        }
        self.done = true;
        let dur = self.start.map(|s| s.elapsed().saturating_sub(self.excluded));
        let cpu_ns = self.cpu_start.and_then(|s| clock::thread_cpu_ns().map(|e| e.saturating_sub(s)));
        if let Some(token) = self.step {
            pulse::pop_step(token);
            breakdown::child_closed(token.level, token.code, dur.map_or(0, clock::ns_of));
        }
        match &self.owner {
            Owner::Handle(handle) => handle.add_full(dur, self.items, cpu_ns),
            Owner::Here => here_add(self.class, dur, self.items, cpu_ns),
        }
        self.measured = Finished { dur, cpu_ns };
    }

    /// What the occurrence measured: its time and CPU time, as [`Timer::finish`] found them (nothing before it ends).
    pub(crate) fn measured(&self) -> Finished {
        self.measured
    }
}

impl Timer<'_> {
    /// The items this occurrence processed.
    pub fn items(&mut self, n: u64) {
        self.items = n;
        if let Some(token) = self.step {
            pulse::set_step_items(token, n);
        }
    }

    /// Adds `n` to the items this occurrence processed. Visible live: the watchdog reads the open step's items.
    pub fn add_items(&mut self, n: u64) {
        self.items(self.items.saturating_add(n));
    }
}

impl Drop for Timer<'_> {
    fn drop(&mut self) {
        self.finish();
    }
}

/// Adds between two flushes of a [`Batched`].
pub const FLUSH_EVERY: u32 = 1024;

/// Occurrences summed locally.
#[derive(Debug, Clone, Copy, Default)]
struct Sums {
    count: u64,
    items: u64,
    total_ns: u64,
    max_ns: u64,
    cpu_ns: u64,
    /// Adds since the last flush.
    pending: u32,
}

impl Sums {
    /// Adds one occurrence of `class` (its time and CPU only if the class times now), and flushes into `data` every
    /// [`FLUSH_EVERY`] adds.
    fn add(&mut self, data: Option<&TallyData>, class: Class, dur: Option<Duration>, items: u64, cpu_ns: Option<u64>) {
        let dur = dur.filter(|_| class.times_now());
        self.count = self.count.saturating_add(1);
        self.items = self.items.saturating_add(items);
        if let Some(dur) = dur {
            let ns = clock::ns_of(dur);
            self.total_ns = self.total_ns.saturating_add(ns);
            self.max_ns = self.max_ns.max(ns);
            if let Some(cpu) = cpu_ns {
                self.cpu_ns = self.cpu_ns.saturating_add(cpu);
            }
        }
        self.pending = self.pending.saturating_add(1);
        pulse::tick();
        if self.pending >= FLUSH_EVERY {
            self.flush(data);
        }
    }

    /// Adds the sums to `data` and starts again from nothing.
    fn flush(&mut self, data: Option<&TallyData>) {
        if self.count > 0
            && let Some(data) = data
        {
            data.add_sums(self);
        }
        *self = Sums::default();
    }
}

/// A local accumulator of a tally's occurrences, for a per-entry loop: [`Batched::add`] and [`Batched::timer`] sum on
/// the calling thread with no atomic operation, and the sums reach the tally every [`FLUSH_EVERY`] adds, at
/// [`Batched::flush`] and when the accumulator drops. Each add still bumps the thread's movement.
pub struct Batched<'a> {
    data: Option<&'a TallyData>,
    class: Class,
    sums: Sums,
}

impl Batched<'_> {
    /// Adds one occurrence that processed `items`, timed by the caller (`dur` only if the class times it).
    pub fn add(&mut self, dur: Option<Duration>, items: u64) {
        self.sums.add(self.data, self.class, dur, items, None);
    }

    /// Times one occurrence: added to the local sums when the timer drops, and an open step of the thread while it runs.
    pub fn timer(&mut self) -> BatchedTimer<'_> {
        let class = self.class;
        let start = class.times_now().then(Instant::now);
        let cpu_start = if start.is_some() && class.cpu { clock::thread_cpu_ns() } else { None };
        let step = start
            .filter(|_| class.timed)
            .and_then(|at| pulse::push_step(names::code(class.name), class.kind, clock::us_of(at), None));
        BatchedTimer { sums: &mut self.sums, data: self.data, class, start, cpu_start, items: 0, step }
    }

    /// Adds the local sums to the tally now.
    pub fn flush(&mut self) {
        self.sums.flush(self.data);
    }
}

impl Drop for Batched<'_> {
    fn drop(&mut self) {
        self.flush();
    }
}

/// One occurrence timed into a [`Batched`]'s local sums.
pub struct BatchedTimer<'b> {
    sums: &'b mut Sums,
    data: Option<&'b TallyData>,
    class: Class,
    start: Option<Instant>,
    cpu_start: Option<u64>,
    items: u64,
    step: Option<StepToken>,
}

impl BatchedTimer<'_> {
    /// The items this occurrence processed.
    pub fn items(&mut self, n: u64) {
        self.items = n;
        if let Some(token) = self.step {
            pulse::set_step_items(token, n);
        }
    }

    /// Adds `n` to the items this occurrence processed. Visible live in the thread's open steps.
    pub fn add_items(&mut self, n: u64) {
        self.items(self.items.saturating_add(n));
    }
}

impl Drop for BatchedTimer<'_> {
    fn drop(&mut self) {
        let dur = self.start.map(|s| s.elapsed());
        let cpu_ns = self.cpu_start.and_then(|s| clock::thread_cpu_ns().map(|e| e.saturating_sub(s)));
        if let Some(token) = self.step {
            pulse::pop_step(token);
            breakdown::child_closed(token.level, token.code, dur.map_or(0, clock::ns_of));
        }
        self.sums.add(self.data, self.class, dur, self.items, cpu_ns);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLASS: Class = Class::step("test.tally");

    #[test]
    fn the_constructors_set_kind_timing_and_modifiers() {
        let c = Class::nested("test.c").rollup().outlier_ms(250).cpu();
        assert_eq!(c.kind, StepKind::Nested);
        assert!(c.timed && c.rollup && c.cpu);
        assert_eq!(c.outlier_ms, 250);
        let f = Class::flow("test.f");
        assert!(!f.timed && f.kind == StepKind::Flow && !f.times_now(), "a flow never times");
        let u = Class::untimed("test.u");
        assert!(!u.timed && u.kind == StepKind::Nested);
        assert_eq!(Class::step("test.s").kind, StepKind::Exclusive);
    }

    #[test]
    fn adds_accumulate_counts_items_and_times() {
        let data = TallyData::new(CLASS);
        data.add(Some(Duration::from_millis(3)), 2);
        data.add(Some(Duration::from_millis(5)), 1);
        data.add(None, 4);
        let t = data.snapshot();
        assert_eq!(t.count, 3);
        assert_eq!(t.items, 7);
        assert!((t.total_ms - 8.0).abs() < 1e-6);
        assert!((t.max_ms - 5.0).abs() < 1e-6);
    }

    #[test]
    fn adds_from_many_threads_sum_across_their_cells() {
        const THREADS: usize = 40;
        let data = Arc::new(TallyData::new(CLASS));
        let threads: Vec<_> = (0..THREADS)
            .map(|i| {
                let data = Arc::clone(&data);
                std::thread::spawn(move || {
                    for _ in 0..1000 {
                        data.add_full(Some(Duration::from_micros(1)), 2, Some(1_000));
                    }
                    data.add(Some(Duration::from_millis(u64::try_from(i).unwrap() + 1)), 0);
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let t = data.snapshot();
        let n = u64::try_from(THREADS).unwrap();
        assert_eq!(t.count, n * 1001);
        assert_eq!(t.items, n * 2000);
        assert!((t.max_ms - f64::from(u32::try_from(THREADS).unwrap())).abs() < 1e-6, "the largest across cells");
        assert!((t.cpu_ms - f64::from(u32::try_from(THREADS).unwrap())).abs() < 1e-6);
    }

    #[test]
    fn a_rollup_absorbs_a_child_total() {
        let parent = TallyData::new(CLASS);
        parent.absorb(Totals { count: 2, total_ms: 10.0, max_ms: 7.0, items: 3, cpu_ms: 4.0 });
        let t = parent.snapshot();
        assert_eq!((t.count, t.items), (2, 3));
        assert!((t.max_ms - 7.0).abs() < 1e-6);
        assert!((t.cpu_ms - 4.0).abs() < 1e-6);
    }

    #[test]
    fn a_tally_with_no_scope_counts_nothing_but_does_not_panic() {
        tally_here(CLASS, Some(Duration::from_millis(1)), 1);
        let _t = tally_timer(CLASS);
    }

    #[test]
    fn a_batch_flushes_every_1024_adds_and_on_drop() {
        let handle = TallyHandle { data: Some(Arc::new(TallyData::new(CLASS))), class: CLASS };
        {
            let mut batched = handle.batched();
            for _ in 0..FLUSH_EVERY - 1 {
                batched.add(Some(Duration::from_micros(10)), 1);
            }
            assert_eq!(handle.totals().map(|t| t.count), Some(0), "nothing reaches the tally before the flush");
            batched.add(Some(Duration::from_micros(10)), 1);
            assert_eq!(handle.totals().map(|t| t.count), Some(u64::from(FLUSH_EVERY)), "the 1,024th add flushes");
            {
                let mut timer = batched.timer();
                timer.add_items(3);
            }
            batched.add(None, 2);
            assert_eq!(handle.totals().map(|t| t.count), Some(u64::from(FLUSH_EVERY)));
        }
        let t = handle.totals().unwrap();
        assert_eq!(t.count, u64::from(FLUSH_EVERY) + 2, "the drop flushes the rest");
        assert_eq!(t.items, u64::from(FLUSH_EVERY) + 5);
    }

    #[test]
    fn a_timer_is_an_open_step_until_it_drops() {
        let pulse = pulse::current().unwrap();
        let handle = TallyHandle { data: Some(Arc::new(TallyData::new(CLASS))), class: CLASS };
        let before = pulse.open_steps().len();
        {
            let mut timer = handle.timer();
            timer.add_items(5);
            let open = pulse.open_steps();
            assert_eq!(open.len(), before + 1);
            let last = open.last().unwrap();
            assert_eq!((last.name, last.kind, last.items), ("test.tally", StepKind::Exclusive, 5));
            let flow = tally_timer(Class::flow("test.tally.flow"));
            assert_eq!(pulse.open_steps().len(), before + 1, "a flow is not a step");
            drop(flow);
        }
        assert_eq!(pulse.open_steps().len(), before);
        assert_eq!(handle.totals().map(|t| (t.count, t.items)), Some((1, 5)));
    }

    #[test]
    fn a_balance_is_kept_once_per_whole() {
        let scope = Scope::default();
        scope.declare(Balance { whole: "scan.entries", parts: &["scan.kept", "scan.ignored"] });
        scope.declare(Balance { whole: "scan.entries", parts: &["scan.kept"] });
        scope.declare(Balance { whole: "scan.kept", parts: &["scan.files", "scan.folders"] });
        let balances = scope.balances();
        assert_eq!(balances.len(), 2);
        assert_eq!(balances[0].parts, &["scan.kept"]);
    }
}
