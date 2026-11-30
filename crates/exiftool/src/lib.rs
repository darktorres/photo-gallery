//! ExifTool, kept running (`-stay_open`), for the writes that need its tags: a rating (`XMP:Rating`), an EXIF
//! orientation, and the metadata copied from a file to its copy. The program is the caller's (a path, or a name on
//! PATH); the process ends with this driver, and its console window is hidden (pg-platform).
//!
//! The file names go to ExifTool as their own bytes. Each argument is one line of its argument file, which carries
//! every name the probe tried (a leading space, a `#`, a raw non-UTF-8 byte, a lone surrogate on Windows), except one
//! with a line break or ending in whitespace: ExifTool reads such a line wrongly (see `needs_argv`), so a command with
//! such a name runs ExifTool once, with the names as its process arguments (exact on Unix; Windows can't hold such a
//! name).

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// What ExifTool couldn't do. A start, a pipe or a thread that the OS refused keeps the OS's error as its source, so a
/// caller can tell an offline drive or a file in use from a command ExifTool refused (the writer does).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The program couldn't be started (it is missing, or not an executable), with what it is for.
    #[error("starting {program} ({what})")]
    Start {
        /// The program that was to be run.
        program: String,
        /// What the program is for, in words.
        what: &'static str,
        /// Why it couldn't be started.
        #[source]
        source: std::io::Error,
    },
    /// A pipe of the running ExifTool failed (the process has exited, or its pipes broke): the OS's error.
    #[error("{what}")]
    Pipe {
        /// What the pipe was for, in words.
        what: String,
        /// The OS's error on the pipe.
        #[source]
        source: std::io::Error,
    },
    /// A thread that reads ExifTool's output couldn't be started.
    #[error("starting a thread to read ExifTool's output")]
    Thread(#[source] std::io::Error),
    /// ExifTool answered with a failure, or didn't answer (its timeout, or its exit): the message says what.
    #[error("{0}")]
    Failed(String),
}

/// The result of an ExifTool call.
pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// A pipe's failure, named by its own text.
    fn pipe(source: std::io::Error) -> Error {
        Error::Pipe { what: source.to_string(), source }
    }

    /// A failure ExifTool reported, as `message`.
    fn failed(message: impl Into<String>) -> Error {
        Error::Failed(message.into())
    }

    /// The class this failure is counted under in the log: the kind of step that failed.
    fn class(&self) -> &'static str {
        match self {
            Error::Start { .. } => "start",
            Error::Pipe { .. } => "pipe",
            Error::Thread(_) => "thread",
            Error::Failed(_) => "failed",
        }
    }
}

/// The failures counted for the process, by class. A leaf has no pass to count in, so the count is the process's: the
/// warn is at the 1st, 10th, 100th... of each class, and the pass that calls ExifTool counts its own.
static FAILURES: Mutex<BTreeMap<&'static str, u64>> = Mutex::new(BTreeMap::new());

/// Counts one failure (`error` is its text) and logs it: a trace, or a warn at its class's 1st, 10th, 100th...
fn count_failure(error: &Error) {
    let class = error.class();
    let count = {
        let mut counts = FAILURES.lock().unwrap_or_else(PoisonError::into_inner);
        let count = counts.entry(class).or_default();
        *count = count.saturating_add(1);
        *count
    };
    if count.checked_ilog10().is_some_and(|exp| 10u64.pow(exp) == count) {
        tracing::warn!(class, count, error = %error, "exiftool.failed");
    } else {
        tracing::trace!(class, count, error = %error, "exiftool.failed");
    }
}

/// How long one command may take, from its first byte to its last marker. A command past it fails, and its process is
/// killed: the next command starts a new one.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(120);
/// How long a closing ExifTool gets to exit after `-stay_open False` before it is killed.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

/// The ExifTool program a run starts: `PG_EXIFTOOL`, or `exiftool` on PATH. A run reads the environment once, when it
/// starts ([`Program::from_env`]), and the writer and the crop take the program they are given, so a test names its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program(OsString);

impl Program {
    /// The program the environment names, read now (see [`Program`]).
    pub fn from_env() -> Program {
        Program(pg_platform::env::exiftool_program())
    }

    /// The program at `path`.
    pub fn new(path: impl Into<OsString>) -> Program {
        Program(path.into())
    }

    /// The program, for [`ExifTool::start`] and [`ExifTool::running`].
    pub fn as_os_str(&self) -> &OsStr {
        &self.0
    }
}

/// One ExifTool kept running (`-stay_open`), as starting it costs ~0.3 s per call.
pub struct ExifTool {
    /// The program, for the commands that take the argument route.
    program: OsString,
    child: Child,
    stdin: ChildStdin,
    /// Each pipe's lines, read by a thread of its own (`pump`).
    stdout: Receiver<String>,
    stderr: Receiver<String>,
    next: u64,
    /// A command's pipe failed (the process exited or its pipes broke): this one can't be used again.
    broken: bool,
}

impl ExifTool {
    /// The running ExifTool in `slot`, starting one if the slot is empty, its process has failed, or its process has
    /// exited while idle. A failed command is an error for that write only: the next one gets a new process.
    pub fn running<'a>(slot: &'a mut Option<ExifTool>, program: &OsStr) -> Result<&'a mut ExifTool> {
        let tool = match slot.take() {
            Some(mut t) if !t.broken => match t.child.try_wait() {
                Ok(None) => t,
                Ok(Some(status)) => {
                    tracing::trace!(status = ?status, "exiftool.start: the idle process exited: a new one is started");
                    ExifTool::start(program).inspect_err(count_failure)?
                }
                Err(e) => {
                    pg_platform::diag::failure("exiftool_wait", &e.to_string());
                    ExifTool::start(program).inspect_err(count_failure)?
                }
            },
            _ => ExifTool::start(program).inspect_err(count_failure)?,
        };
        Ok(slot.insert(tool))
    }

    /// The ExifTool at `program` (a path, or a name on PATH), started for the commands to come.
    pub fn start(program: &OsStr) -> Result<ExifTool> {
        let mut cmd = Command::new(program);
        cmd.args(["-stay_open", "True", "-@", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        pg_platform::process::hide_console_window(&mut cmd);
        let mut child = pg_platform::process::spawn_background(cmd).map_err(|source| Error::Start {
            program: program.to_string_lossy().into_owned(),
            what: "ExifTool, needed to write ratings into files",
            source,
        })?;
        match ExifTool::pipes(&mut child) {
            Ok((stdin, stdout, stderr)) => {
                Ok(ExifTool { program: program.to_owned(), child, stdin, stdout, stderr, next: 1, broken: false })
            }
            // Started, but not usable: the process doesn't outlive the failure (a reader thread already started
            // ends at its pipe's end).
            Err(e) => {
                kill_discarded(&mut child);
                reap_discarded(&mut child);
                Err(e)
            }
        }
    }

    /// A started ExifTool's stdin, and its stdout and stderr each read by a thread of its own (`pump`).
    fn pipes(child: &mut Child) -> Result<(ChildStdin, Receiver<String>, Receiver<String>)> {
        let stdin = child.stdin.take().ok_or_else(|| Error::failed("ExifTool started without its stdin pipe"))?;
        let stdout =
            pump(child.stdout.take().ok_or_else(|| Error::failed("ExifTool started without its stdout pipe"))?)?;
        let stderr =
            pump(child.stderr.take().ok_or_else(|| Error::failed("ExifTool started without its stderr pipe"))?)?;
        Ok((stdin, stdout, stderr))
    }

    /// Run one command on the argument file; returns (stdout, stderr). A failure (a pipe broken, or no answer in time)
    /// marks the process broken and kills it: a process that failed mid-command would answer the next command out of
    /// step.
    fn run(&mut self, args: &[&[u8]]) -> Result<(String, String)> {
        let result = self.exchange(args);
        if result.is_err() {
            self.broken = true;
            kill_discarded(&mut self.child);
            reap_discarded(&mut self.child);
        }
        result
    }

    fn exchange(&mut self, args: &[&[u8]]) -> Result<(String, String)> {
        let n = self.next;
        self.next += 1;
        let deadline = Instant::now() + COMMAND_TIMEOUT;
        // File names as their own bytes (UTF-8 charset for them), one argument per line.
        let mut input = b"-charset\nfilename=utf8\n".to_vec();
        for a in args {
            input.extend_from_slice(a);
            input.push(b'\n');
        }
        input.extend_from_slice(format!("-echo4\n{{done{n}}}\n-execute{n}\n").as_bytes());
        self.stdin.write_all(&input).map_err(Error::pipe)?;
        self.stdin.flush().map_err(Error::pipe)?;
        let stdout = read_until(&self.stdout, &format!("{{ready{n}}}"), deadline)?;
        let stderr = read_until(&self.stderr, &format!("{{done{n}}}"), deadline)?;
        Ok((stdout, stderr))
    }

    /// One command: on the argument file, or as one process when an argument needs the argument route (`needs_argv`).
    fn exec(&mut self, args: &[&OsStr]) -> Result<(String, String)> {
        // A step that failed (the process, its pipes, its thread, or the command's timeout) is counted here; a command
        // ExifTool answered with a failure is counted by the write that asked it.
        let result = if needs_argv(args) {
            oneshot(&self.program, args)
        } else {
            let bytes: Vec<&[u8]> = args.iter().map(|a| a.as_encoded_bytes()).collect();
            self.run(&bytes)
        };
        result.inspect_err(count_failure)
    }

    /// Which rating fields `path` holds, by ExifTool's output: EXIF `Rating` (stars), EXIF `RatingPercent`, and XMP
    /// `MicrosoftPhoto:Rating` (a percent). XMP `xmp:Rating` is not among them: every write sets it.
    pub fn rating_fields(&mut self, path: &Path) -> Result<RatingFields> {
        let (stdout, _stderr) = self.exec(&[
            OsStr::new("-j"),
            OsStr::new("-G1"),
            OsStr::new("-EXIF:Rating"),
            OsStr::new("-EXIF:RatingPercent"),
            OsStr::new("-XMP-microsoft:RatingPercent"),
            path.as_os_str(),
        ])?;
        Ok(RatingFields {
            exif_stars: stdout.contains("\"IFD0:Rating\""),
            exif_percent: stdout.contains("\"IFD0:RatingPercent\""),
            xmp_percent: stdout.contains("\"XMP-microsoft:RatingPercent\""),
        })
    }

    /// Writes a rating (0 to 5 stars; 0 is unrated) into a copy of `path` at `out`. `XMP:Rating` is always set. Each
    /// other rating field the file holds is set to the same rating on its own scale, so no field is left to outrank the
    /// new rating (Windows and the reader take the first field the file holds). A field the file doesn't hold is not
    /// added. The original is not changed.
    pub fn write_rating(&mut self, path: &Path, out: &Path, rating: u8) -> Result<()> {
        let rating = rating.min(5);
        let fields = self.rating_fields(path)?;
        tracing::trace!(
            exif_stars = fields.exif_stars,
            exif_percent = fields.exif_percent,
            xmp_percent = fields.xmp_percent,
            "exiftool.rating"
        );
        let mut tags = vec![format!("-XMP:Rating={rating}")];
        if fields.exif_stars {
            tags.push(format!("-EXIF:Rating={rating}"));
        }
        let percent = percent_of_stars(rating);
        if fields.exif_percent {
            tags.push(format!("-EXIF:RatingPercent={percent}"));
        }
        if fields.xmp_percent {
            tags.push(format!("-XMP-microsoft:RatingPercent={percent}"));
        }
        let mut args: Vec<&OsStr> = tags.iter().map(|tag| OsStr::new(tag.as_str())).collect();
        args.extend([OsStr::new("-o"), out.as_os_str(), path.as_os_str()]);
        let (stdout, stderr) = self.exec(&args)?;
        if created(&stdout) {
            return Ok(());
        }
        if let Err(e) = std::fs::remove_file(out) {
            tracing::trace!(error = %e, "exiftool.write: the output of a failed write was not removed");
        }
        let error =
            Error::failed(format!("ExifTool couldn't write the rating into {}: {}", path.display(), stderr.trim()));
        count_failure(&error);
        Err(error)
    }

    /// Copy every tag `from` holds that `to` can carry (EXIF, XMP, IPTC, ICC profile) into `to`, in place.
    pub fn copy_tags(&mut self, from: &Path, to: &Path) -> Result<()> {
        let (stdout, stderr) = self.exec(&[
            OsStr::new("-tagsfromfile"),
            from.as_os_str(),
            OsStr::new("-all:all"),
            OsStr::new("-unsafe"),
            OsStr::new("-icc_profile"),
            OsStr::new("-overwrite_original"),
            to.as_os_str(),
        ])?;
        if stdout.contains("1 image files updated") || stdout.contains("1 image files unchanged") {
            return Ok(());
        }
        let error =
            Error::failed(format!("ExifTool couldn't copy the metadata of {}: {}", from.display(), stderr.trim()));
        count_failure(&error);
        Err(error)
    }

    /// Write an EXIF orientation into a copy of `path` at `out` (adding EXIF if the file has none).
    pub fn write_orientation(&mut self, path: &Path, out: &Path, orientation: u8) -> Result<()> {
        let tag = format!("-EXIF:Orientation={orientation}");
        let (stdout, stderr) =
            self.exec(&[OsStr::new("-n"), OsStr::new(&tag), OsStr::new("-o"), out.as_os_str(), path.as_os_str()])?;
        if created(&stdout) {
            return Ok(());
        }
        let error =
            Error::failed(format!("ExifTool couldn't set the orientation of {}: {}", path.display(), stderr.trim()));
        count_failure(&error);
        Err(error)
    }
}

/// Whether an argument can't go through the argument file as it is. ExifTool reads a line break in an argument as the
/// end of the argument, and drops the whitespace at its end, so a name with either fails there ("File not found", or
/// "Can't create PNG files from scratch"). Probed on ExifTool 13.50 (WSL): a leading space or tab, and a CR, tab or
/// space inside a name, come through. Such an argument takes the argument route, which hands ExifTool the exact bytes on
/// Unix. A name ending in whitespace still can't be written by either route: ExifTool takes the type from the extension,
/// which then ends in whitespace (refused by the test of that name).
fn needs_argv(args: &[&OsStr]) -> bool {
    args.iter().any(|a| {
        let bytes = a.as_encoded_bytes();
        bytes.contains(&b'\n') || bytes.last().is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | 0x0b | 0x0c))
    })
}

/// One ExifTool run with `args` as its process arguments (the names exact, on Unix). Its own process: the kept one is
/// not touched, so a failure here is the write's only. It has the kept process's deadline: a run that hasn't finished
/// by then is killed.
fn oneshot(program: &OsStr, args: &[&OsStr]) -> Result<(String, String)> {
    let mut cmd = Command::new(program);
    cmd.args(["-charset", "filename=utf8"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    pg_platform::process::hide_console_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|source| Error::Start {
        program: program.to_string_lossy().into_owned(),
        what: "ExifTool",
        source,
    })?;
    let deadline = Instant::now() + COMMAND_TIMEOUT;
    let answer = collect(&mut child, deadline).and_then(|answer| wait_until(&mut child, deadline).map(|()| answer));
    if answer.is_err() {
        kill_discarded(&mut child);
    }
    // Reaps the process: it has exited already when the answer is Ok.
    reap_discarded(&mut child);
    answer
}

/// Kills a process that is being discarded. It may have exited already, so a failure is only a trace.
fn kill_discarded(child: &mut Child) {
    if let Err(e) = child.kill() {
        tracing::trace!(error = %e, "exiftool: a discarded process was not killed");
    }
}

/// Reaps a process that is being discarded. A failure is only a trace (the process is no longer used either way).
fn reap_discarded(child: &mut Child) {
    if let Err(e) = child.wait() {
        tracing::trace!(error = %e, "exiftool: a discarded process was not reaped");
    }
}

/// The output of a run's two pipes, each read to its end by `deadline`.
fn collect(child: &mut Child, deadline: Instant) -> Result<(String, String)> {
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(Error::failed("ExifTool's output pipes weren't opened"));
    };
    let out = pump(stdout)?;
    let err = pump(stderr)?;
    Ok((until_closed(&out, deadline)?, until_closed(&err, deadline)?))
}

/// The lines of a pipe up to the pipe's end, which the process closes when it exits, by `deadline`.
fn until_closed(lines: &Receiver<String>, deadline: Instant) -> Result<String> {
    let mut out = String::new();
    loop {
        let wait = deadline.checked_duration_since(Instant::now()).unwrap_or_default();
        match lines.recv_timeout(wait) {
            Ok(line) => {
                out.push_str(&line);
                out.push('\n');
            }
            Err(RecvTimeoutError::Disconnected) => return Ok(out),
            Err(RecvTimeoutError::Timeout) => return Err(timed_out()),
        }
    }
}

/// Waits for the process to exit, by `deadline`.
fn wait_until(child: &mut Child, deadline: Instant) -> Result<()> {
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return Ok(()),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => return Err(timed_out()),
            Err(source) => return Err(Error::pipe(source)),
        }
    }
}

/// The failure of a command that ExifTool didn't answer by its deadline.
fn timed_out() -> Error {
    Error::failed(format!("ExifTool didn't answer within {}s", COMMAND_TIMEOUT.as_secs()))
}

/// A pipe's lines, read by a thread of its own. ExifTool's stdout and stderr fill as it runs: read in turn, a full
/// stderr would stop it before the stdout marker that is read first. The thread ends at the pipe's end. A line is
/// read as bytes: one with no UTF-8 form (a name in ExifTool's message) is shown with U+FFFD, and the answer goes on.
/// A thread that can't be started is an error (`thread::spawn` would panic).
fn pump(pipe: impl Read + Send + 'static) -> Result<Receiver<String>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("exiftool-pipe".into())
        .spawn(move || {
            let mut reader = BufReader::new(pipe);
            let mut line = Vec::new();
            loop {
                line.clear();
                match reader.read_until(b'\n', &mut line) {
                    Ok(0) => break,
                    Err(e) => {
                        tracing::trace!(error = %e, "exiftool: a pipe read failed: its lines end");
                        break;
                    }
                    Ok(_) => {}
                }
                if line.last() == Some(&b'\n') {
                    line.pop();
                }
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                if tx.send(String::from_utf8_lossy(&line).into_owned()).is_err() {
                    break;
                }
            }
        })
        .map_err(Error::Thread)?;
    Ok(rx)
}

/// The lines up to `marker` (not included). An ExifTool that exited ends the wait, and one that hasn't reached the
/// marker by `deadline` fails it.
fn read_until(lines: &Receiver<String>, marker: &str, deadline: Instant) -> Result<String> {
    let mut out = String::new();
    loop {
        let wait = deadline.checked_duration_since(Instant::now()).unwrap_or_default();
        let line = match lines.recv_timeout(wait) {
            Ok(line) => line,
            Err(RecvTimeoutError::Timeout) => return Err(timed_out()),
            Err(RecvTimeoutError::Disconnected) => return Err(Error::failed("ExifTool exited")),
        };
        if line.trim_end() == marker {
            return Ok(out);
        }
        out.push_str(&line);
        out.push('\n');
    }
}

/// "1 image files created" (with `-o`).
/// The percent each star count is written as (0 to 5 stars): ExifTool's mapping for XMP `MicrosoftPhoto:Rating`
/// (`lib/Image/ExifTool/Microsoft.pm`), which Windows shows as that many stars. Anything from 5 stars up is 99.
fn percent_of_stars(stars: u8) -> u8 {
    match stars {
        0 => 0,
        1 => 1,
        2 => 25,
        3 => 50,
        4 => 75,
        _ => 99,
    }
}

/// Which rating fields a file holds (see [`ExifTool::rating_fields`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RatingFields {
    /// EXIF `Rating`, in stars.
    pub exif_stars: bool,
    /// EXIF `RatingPercent`.
    pub exif_percent: bool,
    /// XMP `MicrosoftPhoto:Rating`, a percent.
    pub xmp_percent: bool,
}

fn created(stdout: &str) -> bool {
    stdout.lines().any(|l| l.trim().starts_with("1 image files created"))
}

impl Drop for ExifTool {
    /// Asks ExifTool to exit, and kills it when it hasn't within `CLOSE_TIMEOUT`: a process stuck on a command must
    /// not hold the app's shutdown.
    fn drop(&mut self) {
        // The process may have exited already (its pipe is then closed): these are expected, so a failure is a trace.
        if let Err(e) = self.stdin.write_all(b"-stay_open\nFalse\n") {
            tracing::trace!(error = %e, "exiftool: the close command was not written");
        }
        if let Err(e) = self.stdin.flush() {
            tracing::trace!(error = %e, "exiftool: the close command was not flushed");
        }
        let deadline = Instant::now() + CLOSE_TIMEOUT;
        while Instant::now() < deadline {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        kill_discarded(&mut self.child);
        reap_discarded(&mut self.child);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ExifTool at `program`, or None (the test is skipped) when it isn't there. `PG_REQUIRE_TOOLS` makes that a
    /// failure.
    fn start_or_skip(program: &OsStr) -> Option<ExifTool> {
        match ExifTool::start(program) {
            Ok(tool) => Some(tool),
            Err(_) => {
                // A program that is there and answers its version flag, but will not start, is a failure, not a skip.
                assert!(
                    !pg_platform::testing::require_tool("ExifTool", program, "-ver"),
                    "ExifTool at {program:?} answers -ver but did not start"
                );
                None
            }
        }
    }

    /// Whether `bytes` hold `XMP:Rating` as 4 (ExifTool writes it as an attribute or an element, close after the name).
    fn rated_4(bytes: &[u8]) -> bool {
        bytes
            .windows(6)
            .enumerate()
            .any(|(i, w)| w == b"Rating" && bytes[i + 6..(i + 40).min(bytes.len())].contains(&b'4'))
    }

    /// The name the system holds for the stored bytes `name`.
    fn file_name(name: &[u8]) -> OsString {
        pg_platform::names::os_name(&pg_model::name::Name::from_raw(name))
    }

    /// The names the file tests write a file as: spaces, a leading space, a `#` or `-`, a quote, a `[CSTR]` look-alike
    /// and a lone surrogate (its bytes are raw bytes on Unix); and, on Unix only, a raw non-UTF-8 byte, a line break (the
    /// argument route), a carriage return inside a name, and a double quote, which Windows can't hold in a name. A name
    /// ending in whitespace is refused instead
    /// (`a_name_whose_extension_ends_in_whitespace_is_refused_and_leaves_no_copy`).
    fn names() -> Vec<Vec<u8>> {
        let common = [
            b"plain.png".to_vec(),
            b"sp ace.png".to_vec(),
            b" lead.png".to_vec(),
            b"#hash.png".to_vec(),
            b"-dash.png".to_vec(),
            b"q'uote.png".to_vec(),
            b"[CSTR]x.png".to_vec(),
            b"w\xed\xa0\x80.png".to_vec(),
        ];
        #[cfg(unix)]
        let unix_only =
            vec![b"raw\xff.png".to_vec(), b"nl\nname.png".to_vec(), b"cr\rname.png".to_vec(), b"q\"uote.png".to_vec()];
        #[cfg(windows)]
        let unix_only: Vec<Vec<u8>> = Vec::new();
        common.into_iter().chain(unix_only).collect()
    }

    // A command's lines up to its marker are its answer; a marker that doesn't come by the deadline fails it.
    #[test]
    fn a_command_is_read_up_to_its_marker_or_times_out() {
        let (tx, rx) = mpsc::channel::<String>();
        for line in ["1 image files created", "{ready1}"] {
            tx.send(line.to_owned()).unwrap();
        }
        let answer = read_until(&rx, "{ready1}", Instant::now() + COMMAND_TIMEOUT).unwrap();
        assert_eq!(answer, "1 image files created\n");

        let err = read_until(&rx, "{ready2}", Instant::now() + Duration::from_millis(50)).unwrap_err();
        assert!(err.to_string().contains("didn't answer"), "{err}");
        drop(tx);
        let err = read_until(&rx, "{ready2}", Instant::now() + COMMAND_TIMEOUT).unwrap_err();
        assert!(err.to_string().contains("exited"), "{err}");
    }

    // A line that isn't UTF-8 (ExifTool's message about a name with no UTF-8 form) doesn't end the answer: it is shown
    // with U+FFFD, and the answer still ends at its marker.
    #[test]
    fn a_line_that_is_not_utf8_does_not_end_the_answer() {
        let lines = pump(std::io::Cursor::new(b"ab\xff\r\n{ready1}\n".to_vec())).unwrap();
        let answer = read_until(&lines, "{ready1}", Instant::now() + COMMAND_TIMEOUT).unwrap();
        assert_eq!(answer, "ab\u{FFFD}\n");
    }

    // A name with a line break, or ending in whitespace, takes the argument route; the others go through the argument
    // file as they are (the probe's cases, on either side of the rule).
    #[test]
    fn a_name_the_argument_file_cannot_carry_takes_the_argument_route() {
        for name in ["a\nb.jpg", "a.jpg\n", "a.jpg ", "a.jpg\t", "a.jpg\r", "a.jpg\x0b", "a.jpg\x0c"] {
            assert!(needs_argv(&[OsStr::new("-o"), OsStr::new(name)]), "{name:?} takes the argument route");
        }
        for name in ["a b.jpg", " lead.jpg", "a\rb.jpg", "a\tb.jpg", "#c'd\"e.jpg", "-dash.jpg", "[CSTR]x.jpg"] {
            assert!(!needs_argv(&[OsStr::new("-o"), OsStr::new(name)]), "{name:?} goes through the argument file");
        }
    }

    // A process that died is replaced by the next command, instead of failing every later write. Needs
    // ExifTool; skipped without it.
    #[test]
    fn a_dead_exiftool_is_replaced() {
        let program = pg_platform::env::exiftool_program();
        let Some(tool) = start_or_skip(&program) else { return };
        let mut slot = Some(tool);
        ExifTool::running(&mut slot, &program).unwrap();
        let tool = slot.as_mut().unwrap();
        tool.child.kill().unwrap();
        tool.child.wait().unwrap();
        assert!(tool.run(&[b"-ver".as_slice()]).is_err());
        assert!(slot.as_ref().unwrap().broken);

        ExifTool::running(&mut slot, &program).unwrap();
        let tool = slot.as_mut().unwrap();
        assert!(!tool.broken);
        assert!(tool.run(&[b"-ver".as_slice()]).is_ok());
    }

    // A process that exits while idle (no command failed) is not handed out: the next command runs on a new one.
    // Needs ExifTool; skipped without it.
    #[test]
    fn an_exiftool_that_exited_while_idle_is_replaced() {
        let program = pg_platform::env::exiftool_program();
        let Some(tool) = start_or_skip(&program) else { return };
        let mut slot = Some(tool);
        ExifTool::running(&mut slot, &program).unwrap();
        let tool = slot.as_mut().unwrap();
        tool.child.kill().unwrap();
        tool.child.wait().unwrap();
        assert!(!tool.broken);

        let tool = ExifTool::running(&mut slot, &program).unwrap();
        assert!(!tool.broken);
        assert!(tool.run(&[b"-ver".as_slice()]).is_ok());
    }

    // A rating is written into a copy of a file of each name, the names' own bytes: the spaces, a leading `#` or `-`,
    // a quote (Unix), a lone surrogate (Windows) or raw non-UTF-8 bytes (Unix), and a line break (Unix; the argument route).
    // The original is left as it was. Needs ExifTool; skipped without it.
    #[test]
    fn a_rating_is_written_into_a_file_of_each_name() {
        let program = pg_platform::env::exiftool_program();
        let Some(mut tool) = start_or_skip(&program) else { return };
        let dir = pg_testkit::run_folder("scratch_exiftool", "names").unwrap();
        let source = pg_codec::fixtures::png_rgb(2, 2, &[0; 12]).unwrap();
        for (i, name) in names().iter().enumerate() {
            let path = dir.join(file_name(name));
            std::fs::write(&path, &source).unwrap();
            let out = dir.join(format!("out-{i}.png"));
            tool.write_rating(&path, &out, 4).unwrap_or_else(|e| panic!("{}: {e:#}", path.display()));
            let written = std::fs::read(&out).unwrap();
            assert!(rated_4(&written), "{}: the written copy has no rating 4", path.display());
            assert_eq!(std::fs::read(&path).unwrap(), source, "{}: the original changed", path.display());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    // A file that holds a stale EXIF RatingPercent (a Windows rating) takes the new rating in that field too. The
    // percent outranks the stars, so a stale one would make the new rating read back as the old one. The original is
    // left as it was. Needs ExifTool; skipped without it.
    #[test]
    fn a_rating_is_written_over_a_stale_percent() {
        let program = pg_platform::env::exiftool_program();
        let Some(mut tool) = start_or_skip(&program) else { return };
        let dir = pg_testkit::run_folder("scratch_exiftool", "stale").unwrap();
        let source = pg_codec::fixtures::jpeg_rgb(2, 2, &[0; 12], 90, pg_codec::encode::Chroma::Half).unwrap();
        let path = dir.join("stale.jpg");
        std::fs::write(&path, &source).unwrap();
        // 4 stars in XMP and a Windows percent of 75 (also 4 stars) in EXIF.
        let (_, stderr) = tool
            .exec(&[
                OsStr::new("-XMP:Rating=4"),
                OsStr::new("-EXIF:RatingPercent=75"),
                OsStr::new("-overwrite_original"),
                path.as_os_str(),
            ])
            .unwrap();
        assert!(stderr.is_empty(), "{stderr}");
        let stale = std::fs::read(&path).unwrap();
        assert_eq!(
            tool.rating_fields(&path).unwrap(),
            RatingFields { exif_stars: false, exif_percent: true, xmp_percent: false }
        );

        let out = dir.join("out.jpg");
        tool.write_rating(&path, &out, 2).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), stale, "the original changed");
        let (json, _) = tool
            .exec(&[
                OsStr::new("-j"),
                OsStr::new("-G1"),
                OsStr::new("-EXIF:RatingPercent"),
                OsStr::new("-XMP:Rating"),
                out.as_os_str(),
            ])
            .unwrap();
        assert!(json.contains("\"IFD0:RatingPercent\": 25"), "{json}");
        assert!(json.contains("\"XMP-xmp:Rating\": 2"), "{json}");
        // The write-back check reads the copy back with the reader: the new rating must be the one it reads.
        let written = std::fs::read(&out).unwrap();
        let read =
            pg_metadata::Meta::read(&written, pg_model::format::Format::Jpeg, &mut pg_metadata::MetaScratch::default());
        assert_eq!(read.rating.map(|r| r.get()), Some(2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Each format the app writes ratings into: over the rating fields the format holds, the new rating reads back as
    // written, every rating field agrees with it, and the file's other metadata is kept. A GIF has no EXIF. Needs
    // ExifTool; skipped without it.
    #[test]
    fn a_rating_is_written_over_the_fields_each_format_holds() {
        use pg_model::format::Format;
        let program = pg_platform::env::exiftool_program();
        let Some(mut tool) = start_or_skip(&program) else { return };
        let dir = pg_testkit::run_folder("scratch_exiftool", "formats").unwrap();
        let px = [0u8; 12];
        let cases: [(&str, Format, Vec<u8>, bool); 5] = [
            (
                "a.jpg",
                Format::Jpeg,
                pg_codec::fixtures::jpeg_rgb(2, 2, &px, 90, pg_codec::encode::Chroma::Half).unwrap(),
                true,
            ),
            ("a.png", Format::Png, pg_codec::fixtures::png_rgb(2, 2, &px).unwrap(), true),
            ("a.webp", Format::Webp, pg_codec::fixtures::webp_lossless_rgb(2, 2, &px, None).unwrap(), true),
            ("a.gif", Format::Gif, pg_codec::fixtures::gif_rgb(2, 2, &px).unwrap(), false),
            ("a.tif", Format::Tiff, pg_codec::fixtures::tiff_rgb(2, 2, &px).unwrap(), true),
        ];
        for (name, format, source, has_exif) in cases {
            let path = dir.join(name);
            std::fs::write(&path, &source).unwrap();
            // The stale fields the format holds, with a description the write must keep.
            let mut stale = vec!["-XMP:Rating=4", "-XMP-microsoft:RatingPercent=75", "-XMP-dc:Description=keep"];
            if has_exif {
                stale.extend(["-EXIF:Rating=4", "-EXIF:RatingPercent=75"]);
            }
            let mut args: Vec<&OsStr> = stale.iter().map(|a| OsStr::new(*a)).collect();
            args.extend([OsStr::new("-overwrite_original"), path.as_os_str()]);
            let (_, stderr) = tool.exec(&args).unwrap();
            assert!(stderr.is_empty(), "{name}: {stderr}");
            let fields = tool.rating_fields(&path).unwrap();
            assert_eq!(fields.exif_stars, has_exif, "{name}: EXIF Rating");
            assert_eq!(fields.exif_percent, has_exif, "{name}: EXIF RatingPercent");
            assert!(fields.xmp_percent, "{name}: XMP MicrosoftPhoto percent");
            let before = std::fs::read(&path).unwrap();

            let out = dir.join(format!("out-{name}"));
            tool.write_rating(&path, &out, 2).unwrap_or_else(|e| panic!("{name}: {e:#}"));
            let written = std::fs::read(&out).unwrap();
            let read = pg_metadata::Meta::read(&written, format, &mut pg_metadata::MetaScratch::default());
            assert_eq!(read.rating.map(|r| r.get()), Some(2), "{name}: the reader's rating after the write");

            let (json, _) = tool
                .exec(&[
                    OsStr::new("-j"),
                    OsStr::new("-G1"),
                    OsStr::new("-XMP:Rating"),
                    OsStr::new("-XMP-microsoft:RatingPercent"),
                    OsStr::new("-XMP-dc:Description"),
                    OsStr::new("-EXIF:Rating"),
                    OsStr::new("-EXIF:RatingPercent"),
                    out.as_os_str(),
                ])
                .unwrap();
            assert!(json.contains("\"XMP-xmp:Rating\": 2"), "{name}: {json}");
            assert!(json.contains("\"XMP-microsoft:RatingPercent\": 25"), "{name}: {json}");
            assert!(json.contains("\"XMP-dc:Description\": \"keep\""), "{name}: the description was lost: {json}");
            if has_exif {
                assert!(json.contains("\"IFD0:Rating\": 2"), "{name}: {json}");
                assert!(json.contains("\"IFD0:RatingPercent\": 25"), "{name}: {json}");
            }
            assert!(std::fs::read(&path).unwrap() == before, "{name}: the original changed");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    // A clear writes 0 into every rating field the file holds, and reads back as unrated. A stale value left in any one
    // would keep the old rating, since the reader takes the first field the file holds. Needs ExifTool; skipped without it.
    #[test]
    fn a_clear_is_written_over_stale_fields_and_reads_back_unrated() {
        let program = pg_platform::env::exiftool_program();
        let Some(mut tool) = start_or_skip(&program) else { return };
        let dir = pg_testkit::run_folder("scratch_exiftool", "clear").unwrap();
        let source = pg_codec::fixtures::jpeg_rgb(2, 2, &[0; 12], 90, pg_codec::encode::Chroma::Half).unwrap();
        let path = dir.join("stale.jpg");
        std::fs::write(&path, &source).unwrap();
        let stale = [
            "-XMP:Rating=4",
            "-EXIF:Rating=5",
            "-EXIF:RatingPercent=75",
            "-XMP-microsoft:RatingPercent=75",
            "-overwrite_original",
        ];
        let mut args: Vec<&OsStr> = stale.iter().map(|a| OsStr::new(*a)).collect();
        args.push(path.as_os_str());
        let (_, stderr) = tool.exec(&args).unwrap();
        assert!(stderr.is_empty(), "{stderr}");
        assert_eq!(
            tool.rating_fields(&path).unwrap(),
            RatingFields { exif_stars: true, exif_percent: true, xmp_percent: true }
        );

        let out = dir.join("out.jpg");
        tool.write_rating(&path, &out, 0).unwrap();
        let written = std::fs::read(&out).unwrap();
        let read =
            pg_metadata::Meta::read(&written, pg_model::format::Format::Jpeg, &mut pg_metadata::MetaScratch::default());
        assert_eq!(read.rating, None, "the clear reads back as unrated");
        let (json, _) = tool
            .exec(&[
                OsStr::new("-j"),
                OsStr::new("-G1"),
                OsStr::new("-XMP:Rating"),
                OsStr::new("-XMP-microsoft:RatingPercent"),
                OsStr::new("-EXIF:Rating"),
                OsStr::new("-EXIF:RatingPercent"),
                out.as_os_str(),
            ])
            .unwrap();
        for field in [
            "\"XMP-xmp:Rating\": 0",
            "\"IFD0:Rating\": 0",
            "\"IFD0:RatingPercent\": 0",
            "\"XMP-microsoft:RatingPercent\": 0",
        ] {
            assert!(json.contains(field), "{field} missing: {json}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    // A rating write changes only the rating fields: every other tag the file holds (EXIF, XMP, IPTC) is as it was,
    // and so are the file-system tags' values, but for the file's own name and dates. Needs ExifTool; skipped without it.
    #[test]
    fn a_rating_write_keeps_every_other_tag() {
        let program = pg_platform::env::exiftool_program();
        let Some(mut tool) = start_or_skip(&program) else { return };
        let dir = pg_testkit::run_folder("scratch_exiftool", "keeps").unwrap();
        let path = dir.join("in.jpg");
        let source = pg_codec::fixtures::jpeg_rgb(2, 2, &[0; 12], 90, pg_codec::encode::Chroma::Half).unwrap();
        std::fs::write(&path, &source).unwrap();
        // Metadata of several kinds, with a stale percent for the write to replace.
        let tags = [
            "-EXIF:Make=TestMake",
            "-EXIF:DateTimeOriginal=2023:07:15 18:30:05",
            "-EXIF:Orientation=6",
            "-EXIF:RatingPercent=75",
            "-XMP:Rating=4",
            "-XMP-dc:Subject=alpha",
            "-XMP-photoshop:Headline=head",
            "-IPTC:Keywords=kw1",
            "-XMP-microsoft:RatingPercent=75",
            "-overwrite_original",
        ];
        let mut args: Vec<&OsStr> = tags.iter().map(|t| OsStr::new(*t)).collect();
        args.push(path.as_os_str());
        tool.exec(&args).unwrap();

        // The tags other than the rating's and the file's own (name, dates, size, path) that a write could change.
        let kept = |tool: &mut ExifTool, file: &Path| -> Vec<String> {
            let (json, _) = tool
                .exec(&[OsStr::new("-j"), OsStr::new("-G1"), OsStr::new("-a"), OsStr::new("-u"), file.as_os_str()])
                .unwrap();
            json.lines()
                .filter(|line| !line.contains("Rating") && !line.contains("\"System:") && !line.contains("SourceFile"))
                .map(str::to_owned)
                .collect()
        };
        let before = kept(&mut tool, &path);
        assert!(before.iter().any(|l| l.contains("TestMake")), "the fixture has its metadata: {before:?}");

        let out = dir.join("out.jpg");
        tool.write_rating(&path, &out, 2).unwrap();
        assert_eq!(kept(&mut tool, &out), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // A name whose last byte is whitespace or a CR can't be written by either route: the argument file trims it, and
    // the argument route passes the exact bytes, but ExifTool then takes the type from the extension (`png `), which it
    // doesn't write. The write fails with an error, no copy is left beside the original, and the original is unchanged.
    // Unix only (Windows can't hold such a name). Needs ExifTool; skipped without it.
    #[cfg(unix)]
    #[test]
    fn a_name_whose_extension_ends_in_whitespace_is_refused_and_leaves_no_copy() {
        let program = pg_platform::env::exiftool_program();
        let Some(mut tool) = start_or_skip(&program) else { return };
        let dir = pg_testkit::run_folder("scratch_exiftool", "refused").unwrap();
        let source = pg_codec::fixtures::png_rgb(2, 2, &[0; 12]).unwrap();
        for name in [&b"trail.png "[..], &b"endcr.png\r"[..], &b"trailtab.png\t"[..]] {
            let path = dir.join(file_name(name));
            std::fs::write(&path, &source).unwrap();
            let out = dir.join("refused-out.png");
            assert!(tool.write_rating(&path, &out, 4).is_err(), "{}: written", path.display());
            assert!(!out.exists(), "{}: a copy was left", path.display());
            assert_eq!(std::fs::read(&path).unwrap(), source, "{}: the original changed", path.display());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    // An orientation is written into a copy of a file of each name, and the tags of a rated file are copied into the
    // file of each name in place, and out of it into a plain file: the names' own bytes, as the rating's test. The
    // original of each copy is left as it was. Needs ExifTool; skipped without it.
    #[test]
    fn an_orientation_and_the_tags_are_written_for_a_file_of_each_name() {
        use pg_model::format::Format;
        use pg_model::orientation::Orientation;

        let program = pg_platform::env::exiftool_program();
        let Some(mut tool) = start_or_skip(&program) else { return };
        let dir = pg_testkit::run_folder("scratch_exiftool", "orientation-tags").unwrap();
        let source = pg_codec::fixtures::png_rgb(2, 2, &[0; 12]).unwrap();
        // A plain file with rating 4: the source of the tags.
        let input = dir.join("rated-in.png");
        std::fs::write(&input, &source).unwrap();
        let rated = dir.join("rated.png");
        tool.write_rating(&input, &rated, 4).unwrap();
        for (i, name) in names().iter().enumerate() {
            let path = dir.join(file_name(name));
            std::fs::write(&path, &source).unwrap();
            // The orientation goes into a copy.
            let turned = dir.join(format!("turned-{i}.png"));
            tool.write_orientation(&path, &turned, 6).unwrap_or_else(|e| panic!("{}: {e:#}", path.display()));
            let written = std::fs::read(&turned).unwrap();
            assert_eq!(
                pg_metadata::orientation(&written, Format::Png),
                Orientation::new(6).unwrap(),
                "{}: the written copy has no orientation 6",
                path.display()
            );
            assert_eq!(std::fs::read(&path).unwrap(), source, "{}: the original changed", path.display());
            // The rated file's tags go into the file, in place.
            tool.copy_tags(&rated, &path).unwrap_or_else(|e| panic!("{}: {e:#}", path.display()));
            assert!(rated_4(&std::fs::read(&path).unwrap()), "{}: the copied tags have no rating 4", path.display());
            // And the file's tags go out of it, into a plain file.
            let plain = dir.join(format!("plain-{i}.png"));
            std::fs::write(&plain, &source).unwrap();
            tool.copy_tags(&path, &plain).unwrap_or_else(|e| panic!("{}: {e:#}", path.display()));
            assert!(rated_4(&std::fs::read(&plain).unwrap()), "{}: nothing was copied out of it", path.display());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
