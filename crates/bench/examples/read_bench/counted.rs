//! A file whose reads are counted, and its open: the read hint the environment's `FLAGS` names, and the whole file read.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use pg_model::num::count_u64;
use pg_platform::file::{ReadHint, open_read_hinted, range};
use pg_platform::native::{NativePath, set_os_str};

/// The reads of one thread's files: the bytes read and the calls that read them.
#[derive(Default)]
pub(crate) struct Reads {
    pub(crate) bytes: u64,
    pub(crate) calls: u64,
}

impl Reads {
    /// Adds `other` to these reads.
    pub(crate) fn merge(&mut self, other: &Reads) {
        self.bytes += other.bytes;
        self.calls += other.calls;
    }
}

/// The files a thread read on to their end, and the bytes those reads gave.
#[derive(Default)]
pub(crate) struct WholeReads {
    pub(crate) files: u64,
    pub(crate) bytes: u64,
}

impl WholeReads {
    /// Counts one file read to its end, by a read that gave `bytes`.
    pub(crate) fn add(&mut self, bytes: usize) {
        self.files += 1;
        self.bytes += count_u64(bytes);
    }

    /// Adds `other` to these reads.
    pub(crate) fn merge(&mut self, other: &WholeReads) {
        self.files += other.files;
        self.bytes += other.bytes;
    }
}

/// A file whose reads are counted into the thread's `Reads`.
pub(crate) struct Counted<'a> {
    file: File,
    reads: &'a mut Reads,
}

impl Read for Counted<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(buf)?;
        self.reads.bytes += u64::try_from(n).unwrap_or(0);
        self.reads.calls += 1;
        Ok(n)
    }
}

impl Seek for Counted<'_> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.file.seek(pos)
    }
}

/// The read hint the environment's `FLAGS` names: `random` or `seq` (the file's open flags, Windows), or nothing for the
/// plain open. Any other word is an error, so a typo is not a plain open.
pub(crate) fn hint_from_flags() -> io::Result<Option<ReadHint>> {
    match std::env::var("FLAGS").unwrap_or_default().as_str() {
        "" => Ok(None),
        "random" => Ok(Some(ReadHint::Random)),
        "seq" => Ok(Some(ReadHint::Sequential)),
        other => Err(io::Error::other(format!("FLAGS: {other:?} is not random or seq"))),
    }
}

/// The file at `path`, opened with `hint` (`None`: the plain open), its reads counted into `reads`.
pub(crate) fn open<'a>(path: &Path, hint: Option<ReadHint>, reads: &'a mut Reads) -> io::Result<Counted<'a>> {
    let mut native = NativePath::default();
    set_os_str(&mut native, path.as_os_str());
    Ok(Counted { file: open_read_hinted(&native, hint)?, reads })
}

/// The whole file, read from its start wherever the reads before left it.
pub(crate) fn whole(file: &mut Counted<'_>) -> io::Result<Vec<u8>> {
    range(file, 0, u64::MAX)
}
