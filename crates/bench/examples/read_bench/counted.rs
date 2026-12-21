//! A file whose reads are counted, and its open: the read hint the environment's `FLAGS` names, and the whole file read.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use pg_platform::file::{ReadHint, open_read_hinted};
use pg_platform::native::{NativePath, set_os_str};

pub(crate) static READ_BYTES: AtomicU64 = AtomicU64::new(0);
pub(crate) static READ_CALLS: AtomicU64 = AtomicU64::new(0);

/// A file whose reads are counted.
pub(crate) struct Counted(File);

impl Read for Counted {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(buf)?;
        READ_BYTES.fetch_add(u64::try_from(n).unwrap_or(0), Relaxed);
        READ_CALLS.fetch_add(1, Relaxed);
        Ok(n)
    }
}

impl Seek for Counted {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.0.seek(pos)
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

/// The file at `path`, opened with `hint` (`None`: the plain open), its reads counted.
pub(crate) fn open(path: &Path, hint: Option<ReadHint>) -> io::Result<Counted> {
    let mut native = NativePath::default();
    set_os_str(&mut native, path.as_os_str());
    Ok(Counted(open_read_hinted(&native, hint)?))
}

/// The whole file, read from its start.
pub(crate) fn whole(file: &mut Counted) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(0))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}
