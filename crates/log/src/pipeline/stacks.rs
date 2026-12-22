//! Stack samples (F15): where a thread is, when the watchdog asks. A thread whose innermost step has been open for a
//! minute, or that a busy-quiet verdict names, is sampled about twenty times, 50 ms apart, on this module's own thread
//! (`pg-sampler`), never on the watchdog's; the samples are folded (identical stacks counted once) and appended to
//! `<run>.stacks` beside the run file, and a `stacks` record in the run file says where they are and gives the top ones.
//!
//! **The stacks file.** Plain text, one section per sampling:
//!
//! ```text
//! # sample t=<wall ms> tid=<tid> name=<thread name> reason=<why> samples=<taken>/<asked>
//! # module <index> 0x<base> 0x<size> <debug id or -> <path>
//! <root frame>;...;<innermost frame> <count>
//! ```
//!
//! A frame is `<module file name>+0x<offset>` (the offset into the module: an RVA on Windows, the ELF address on Linux,
//! which is what a PDB or `addr2line` is indexed by), or `0x<address>` for an address no module holds. The module lines
//! list the modules the section's frames use, with the debug id that names their symbols, so the file can be symbolised
//! offline, on another machine. The stacks are folded with the root first, as flame-graph tools read them.
//!
//! The requests wait in a map keyed by the thread (one pending request per thread), so the waiting set is bounded by the
//! live threads; the watchdog asks for a thread at most once per ten minutes. The sampler and its module table are made
//! once, on the first request.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::Path;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use pg_platform::sampler::{Frame, Module, Sampler};
use serde_json::{Value, json};

use super::file;
use super::install::{self};
use super::record::{Kind, Level, Record};
use super::watch::SampleRequest;

/// Samples taken of a thread per request.
pub const SAMPLES: u32 = 20;

/// The time between two samples of one request.
pub const INTERVAL: Duration = Duration::from_millis(50);

/// Stacks the `stacks` record lists (the most frequent).
const RECORD_TOP: usize = 3;

/// Frames of a stack the `stacks` record keeps (the innermost ones), so the record stays small.
const RECORD_FRAMES: usize = 24;

/// The bound on the watchdog's write of a `stacks` record into the queue (see `install::submit_within`).
const SUBMIT_WAIT: Duration = Duration::from_millis(500);

/// The requests not yet served, by the thread's pulse serial.
static PENDING: Mutex<BTreeMap<u64, SampleRequest>> = Mutex::new(BTreeMap::new());

/// Wakes the sampler thread when a request arrives.
static WAKE: Condvar = Condvar::new();

/// Asks for a sampling of the request's thread. Returns at once: the sampler's thread serves it. A request for a thread
/// that already has one pending replaces it.
pub(crate) fn request(req: SampleRequest) {
    start();
    // A request for a thread that has one pending replaces it (documented above), so the old value is not needed.
    file::lock(&PENDING).extend([(req.serial, req)]);
    WAKE.notify_one();
}

/// Starts the sampler thread, once per process. A thread that can't be started leaves the requests pending (bounded by
/// the threads).
fn start() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        if let Err(e) = std::thread::Builder::new().name("pg-sampler".to_string()).spawn(|| {
            sampler_loop();
        }) {
            file::post_failure(format!("the sampler thread could not start: {e}"));
        }
    });
}

/// The sampler thread: serves the requests one at a time, forever. It waits on `WAKE` when none is pending, and nothing
/// stops it before exit, so its return type says it never returns.
fn sampler_loop() -> ! {
    let mut sampler: Option<Sampler> = None;
    let mut unavailable: Option<String> = None;
    loop {
        let req = {
            let mut pending = file::lock(&PENDING);
            loop {
                if let Some((_, req)) = pending.pop_first() {
                    break req;
                }
                pending = WAKE.wait(pending).unwrap_or_else(std::sync::PoisonError::into_inner);
            }
        };
        if sampler.is_none() && unavailable.is_none() {
            match Sampler::new() {
                Ok(made) => sampler = Some(made),
                Err(e) => unavailable = Some(e.to_string()),
            }
        }
        let record = match sampler.as_mut() {
            Some(sampler) => serve(sampler, &req),
            None => failed_record(&req, unavailable.as_deref().unwrap_or("no sampler")),
        };
        install::submit_within(record, SUBMIT_WAIT);
    }
}

/// Samples one request's thread, appends the section to `<run>.stacks`, and returns the `stacks` record.
fn serve(sampler: &mut Sampler, req: &SampleRequest) -> Record {
    let folded = sample_thread(sampler, req.tid, SAMPLES, INTERVAL);
    let header = format!(
        "t={} tid={} name={} reason={} samples={}/{}",
        pg_platform::clock::unix_now_ms(),
        req.tid,
        req.name.as_deref().unwrap_or("-"),
        req.reason,
        folded.taken,
        SAMPLES
    );
    let mut record = Record::new(Kind::Stacks, Level::Info, "pg_log::watchdog", "stacks");
    put_request(&mut record, req);
    record.fields.extend([("samples".to_string(), json!(folded.taken))]);
    if let Some(error) = &folded.last_error {
        record.fields.extend([("error".to_string(), json!(error))]);
    }
    if folded.taken == 0 {
        return record;
    }
    if let Some(path) = file::side_path(file::STACKS_EXT) {
        match append(&path, &header, &folded, sampler.modules()) {
            Ok(offset) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                record.fields.extend([("file".to_string(), json!(name)), ("offset".to_string(), json!(offset))]);
            }
            Err(e) => file::post_failure(format!("stacks file: {e}")),
        }
    }
    let top: Vec<Value> = folded
        .ranked()
        .into_iter()
        .take(RECORD_TOP)
        .map(|(stack, count)| json!({ "count": count, "stack": innermost(stack, RECORD_FRAMES) }))
        .collect();
    record.fields.extend([("top".to_string(), Value::Array(top))]);
    record
}

/// The `stacks` record of a request that could not be sampled.
fn failed_record(req: &SampleRequest, error: &str) -> Record {
    let mut record = Record::new(Kind::Stacks, Level::Info, "pg_log::watchdog", "stacks");
    put_request(&mut record, req);
    record.fields.extend([("error".to_string(), json!(error))]);
    record
}

/// The request's thread and reason, as the record's fields.
fn put_request(record: &mut Record, req: &SampleRequest) {
    record.fields.extend([("tid".to_string(), json!(req.tid)), ("serial".to_string(), json!(req.serial))]);
    if let Some(name) = &req.name {
        record.fields.extend([("name".to_string(), json!(name))]);
    }
    record.fields.extend([("reason".to_string(), json!(req.reason))]);
}

/// The innermost `frames` frames of a folded stack (root first), with `...;` in front when some were cut.
fn innermost(stack: &str, frames: usize) -> String {
    let parts: Vec<&str> = stack.split(';').collect();
    if parts.len() <= frames {
        return stack.to_string();
    }
    let kept = parts.get(parts.len() - frames..).unwrap_or(&[]).join(";");
    format!("...;{kept}")
}

/// One thread's samples, folded: each distinct stack (root first) with how many samples had it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Folded {
    /// The distinct stacks, root first, with their counts.
    pub stacks: BTreeMap<String, u64>,
    /// The module indexes the stacks' frames use.
    pub modules: BTreeSet<u32>,
    /// Samples taken.
    pub taken: u32,
    /// Samples that failed.
    pub failed: u32,
    /// The last failure's text, if any.
    pub last_error: Option<String>,
}

impl Folded {
    /// The stacks, the most frequent first (ties by text).
    pub fn ranked(&self) -> Vec<(&str, u64)> {
        let mut ranked: Vec<(&str, u64)> = self.stacks.iter().map(|(stack, count)| (stack.as_str(), *count)).collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        ranked
    }

    /// Adds one sample's frames (innermost first, as the sampler gives them), with the module table they index.
    pub fn add(&mut self, frames: &[Frame], modules: &[Module]) {
        let mut text = String::new();
        for frame in frames.iter().rev() {
            if !text.is_empty() {
                text.push(';');
            }
            text.push_str(&frame_text(*frame, modules));
            if frame.module != Frame::NO_MODULE {
                self.modules.extend([frame.module]);
            }
        }
        *self.stacks.entry(text).or_default() += 1;
        self.taken += 1;
    }
}

/// One frame as the folded stacks write it: `<module file name>+0x<offset>`, or `0x<address>` with no module.
fn frame_text(frame: Frame, modules: &[Module]) -> String {
    let module = usize::try_from(frame.module).ok().and_then(|index| modules.get(index));
    match module {
        Some(module) if frame.module != Frame::NO_MODULE => {
            let name = module.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            format!("{name}+0x{:x}", frame.offset)
        }
        _ => format!("0x{:x}", frame.offset),
    }
}

/// Takes `count` samples of thread `tid`, `interval` apart, and folds them. A sample that fails is counted, not fatal.
pub fn sample_thread(sampler: &mut Sampler, tid: u64, count: u32, interval: Duration) -> Folded {
    let mut folded = Folded::default();
    for i in 0..count {
        if i > 0 {
            std::thread::sleep(interval);
        }
        match sampler.sample(tid) {
            Ok(stack) => folded.add(&stack.frames, sampler.modules()),
            Err(e) => {
                folded.failed += 1;
                folded.last_error = Some(e.to_string());
            }
        }
    }
    folded
}

/// Takes `rounds` rounds of samples, `interval` apart, each sampling every thread once, and folds each thread's: the
/// threads are sampled over the same window, not one after another (a thread sampled last would be sampled only after
/// the others' windows, when what it was doing may be over). `threads` lists the threads to sample; `None` lists the
/// process's threads again at each round, so a thread started during the sampling is sampled from its first round on. A
/// sample that fails (a thread that ended) is counted, not fatal. The threads are in the order they were first listed.
pub fn sample_rounds(
    sampler: &mut Sampler,
    threads: Option<&[u64]>,
    rounds: u32,
    interval: Duration,
) -> Vec<(u64, Folded)> {
    let mut folded: Vec<(u64, Folded)> = Vec::new();
    for round in 0..rounds {
        if round > 0 {
            std::thread::sleep(interval);
        }
        let listed = match threads {
            Some(threads) => threads.to_vec(),
            None => sampler.threads(),
        };
        for tid in listed {
            let at = match folded.iter().position(|(t, _)| *t == tid) {
                Some(at) => at,
                None => {
                    folded.push((tid, Folded::default()));
                    folded.len() - 1
                }
            };
            let sample = sampler.sample(tid);
            let Some((_, thread)) = folded.get_mut(at) else { continue };
            match sample {
                Ok(stack) => thread.add(&stack.frames, sampler.modules()),
                Err(e) => {
                    thread.failed += 1;
                    thread.last_error = Some(e.to_string());
                }
            }
        }
    }
    folded
}

/// Writes one section: the `# sample` header, the modules the stacks use, then the stacks, the most frequent first.
pub fn write_section(out: &mut dyn Write, header: &str, folded: &Folded, modules: &[Module]) -> io::Result<()> {
    writeln!(out, "# sample {header}")?;
    for index in &folded.modules {
        let Some(module) = usize::try_from(*index).ok().and_then(|i| modules.get(i)) else { continue };
        writeln!(
            out,
            "# module {index} 0x{:x} 0x{:x} {} {}",
            module.base,
            module.size,
            module.debug_id.as_deref().unwrap_or("-"),
            module.path.display()
        )?;
    }
    for (stack, count) in folded.ranked() {
        writeln!(out, "{stack} {count}")?;
    }
    writeln!(out)
}

/// Appends one section to the stacks file at `path`, and returns the offset it starts at.
fn append(path: &Path, header: &str, folded: &Folded, modules: &[Module]) -> io::Result<u64> {
    let mut text = Vec::new();
    write_section(&mut text, header, folded, modules)?;
    let mut out = OpenOptions::new().create(true).append(true).open(path)?;
    let offset = out.metadata()?.len();
    out.write_all(&text)?;
    Ok(offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn module(path: &str) -> Module {
        Module { path: path.into(), base: 0x1000, size: 0x2000, debug_id: Some("ABC1".into()) }
    }

    #[test]
    fn samples_fold_root_first_and_count_the_repeats() {
        let modules = vec![module("C:/app/gallery.exe"), module("C:/Windows/ntdll.dll")];
        let inner = Frame { module: 1, offset: 0x10 };
        let mid = Frame { module: 0, offset: 0x200 };
        let root = Frame { module: 0, offset: 0x30 };
        let mut folded = Folded::default();
        folded.add(&[inner, mid, root], &modules);
        folded.add(&[inner, mid, root], &modules);
        folded.add(&[Frame { module: Frame::NO_MODULE, offset: 0xdead }, root], &modules);
        let ranked = folded.ranked();
        assert_eq!(ranked[0], ("gallery.exe+0x30;gallery.exe+0x200;ntdll.dll+0x10", 2));
        assert_eq!(ranked[1], ("gallery.exe+0x30;0xdead", 1));
        assert_eq!(folded.modules, BTreeSet::from([0, 1]));
        let mut out = Vec::new();
        write_section(&mut out, "tid=7 reason=test", &folded, &modules).expect("a section");
        let text = String::from_utf8_lossy(&out);
        assert!(
            text.starts_with("# sample tid=7 reason=test\n# module 0 0x1000 0x2000 ABC1 C:/app/gallery.exe\n"),
            "{text}"
        );
        assert!(text.contains("\ngallery.exe+0x30;gallery.exe+0x200;ntdll.dll+0x10 2\n"), "{text}");
    }

    #[test]
    fn a_long_stack_keeps_its_innermost_frames_in_the_record() {
        assert_eq!(innermost("a;b;c;d", 2), "...;c;d");
        assert_eq!(innermost("a;b", 2), "a;b");
    }

    /// Rounds sample every thread once each: two threads that block for the whole window both give a sample in every
    /// round, and a thread that started after the first round is sampled from the round that lists it.
    #[cfg(any(all(windows, target_arch = "x86_64"), all(target_os = "linux", target_pointer_width = "64")))]
    #[test]
    fn rounds_sample_each_thread_once_per_round() {
        use std::sync::mpsc;
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let stop_rx = std::sync::Arc::new(Mutex::new(stop_rx));
        let start = |name: &str| {
            let (sent, received) = mpsc::channel();
            let stop = std::sync::Arc::clone(&stop_rx);
            let handle = std::thread::Builder::new()
                .name(name.to_string())
                .spawn(move || {
                    sent.send(pg_platform::process::current_thread_id()).unwrap();
                    // Blocks until the test ends: the thread lives through every round. Only the test drops the sender,
                    // so the receive ends with an error.
                    assert!(stop.lock().unwrap().recv().is_err(), "the stop channel closes only when the test ends");
                })
                .unwrap();
            (received.recv().unwrap(), handle)
        };
        let (first, first_handle) = start("pg-rounds-a");
        let (second, second_handle) = start("pg-rounds-b");
        let mut sampler = Sampler::new().unwrap();
        let sampled = sample_rounds(&mut sampler, Some(&[first, second]), 4, Duration::from_millis(5));
        assert_eq!(sampled.iter().map(|(tid, _)| *tid).collect::<Vec<_>>(), [first, second], "in the order listed");
        for (tid, folded) in &sampled {
            assert_eq!(folded.taken + folded.failed, 4, "thread {tid}: one sample per round: {folded:?}");
            assert!(folded.taken > 0, "thread {tid}: {folded:?}");
        }
        // Listed again each round: the whole process's threads include both, each sampled in every round.
        let listed = sample_rounds(&mut sampler, None, 2, Duration::from_millis(5));
        for tid in [first, second] {
            let folded = listed.iter().find(|(t, _)| *t == tid).map(|(_, f)| f.clone()).expect("listed");
            assert_eq!(folded.taken + folded.failed, 2, "{folded:?}");
        }
        drop(stop_tx);
        first_handle.join().unwrap();
        second_handle.join().unwrap();
    }
}
