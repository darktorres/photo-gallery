//! Where a pipeline's readers get their files' bytes: the seam between the pipeline and the disk. The pipeline opens a
//! file through a [`FileSource`], learns its size (the pool's admission is sized by it), and then reads it, whole or by a
//! gather, through the [`ReadSeek`] the source handed out. The default, [`OsFiles`], is the system's files, opened as
//! the pipeline always opened them; a test hands in a source of its own (files that read slowly, fail or stall), so the
//! reader gate is tested without real files.

use std::io;
use std::time::{Duration, Instant};

use pg_platform::native::NativePath;

/// A file the pipeline reads: its bytes, from its start, with seeks for a gather. Implemented for anything that is
/// both, so a `std::fs::File` and an in-memory cursor are one.
pub trait ReadSeek: io::Read + io::Seek {}

impl<T: io::Read + io::Seek + ?Sized> ReadSeek for T {}

/// How the file will be read, so the source can open it for that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Whole, from its start to its end: the system may read ahead.
    Sequential,
    /// Here and there (a gather): the system reads no further ahead than each read asks.
    Random,
}

/// An opened file: its reader, and its size in bytes (what the pool admits it by).
pub struct Opened {
    /// The file's bytes.
    pub file: Box<dyn ReadSeek + Send>,
    /// Its size.
    pub size: usize,
}

/// Opens the files a pipeline reads. One virtual call per file.
pub trait FileSource: Send + Sync {
    /// The file at `path`, opened for `access`, with its size. `volume` is the serial of the volume the item's feed says
    /// the file is on ([`crate::pipeline::Feed::volume`]), if it says. An error is the item's read error.
    fn open(&self, path: &NativePath, access: Access, volume: Option<u64>) -> io::Result<Opened>;
}

/// A file read through a meter: the time its reads and seeks spend in the source (the disk, for [`OsFiles`]), and the
/// reads and bytes they came to. A gather reads through one, so the pipeline tells its I/O (`pipeline.gather_disk`) from
/// its parse of the container (`pipeline.gather_parse`): a gather's own time is the two together. Each read ticks the
/// thread, so a long gather shows movement. Two clock reads per call: a gather makes a handful of calls per file.
pub(crate) struct Metered<'a> {
    file: &'a mut dyn ReadSeek,
    /// The time spent in the file's reads and seeks.
    pub(crate) io: Duration,
    /// The reads that returned bytes, and their bytes.
    pub(crate) reads: u64,
    pub(crate) bytes: u64,
}

impl<'a> Metered<'a> {
    /// `file`, metered from now.
    pub(crate) fn new(file: &'a mut dyn ReadSeek) -> Metered<'a> {
        Metered { file, io: Duration::ZERO, reads: 0, bytes: 0 }
    }
}

impl io::Read for Metered<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let reading = Instant::now();
        let read = self.file.read(buf);
        self.io += reading.elapsed();
        if let Ok(n) = read
            && n > 0
        {
            self.reads += 1;
            self.bytes = self.bytes.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
            pg_span::tick();
        }
        read
    }
}

impl io::Seek for Metered<'_> {
    fn seek(&mut self, pos: io::SeekFrom) -> io::Result<u64> {
        let seeking = Instant::now();
        let sought = self.file.seek(pos);
        self.io += seeking.elapsed();
        sought
    }
}

/// The system's files, opened as every read of an original is (`pg_platform::file::open_read_keep_times`, so the reads
/// leave the files' last-access times alone): with no hint for a whole read, as reads here and there for a gather; and
/// the size from the open handle's metadata.
pub struct OsFiles;

impl FileSource for OsFiles {
    fn open(&self, path: &NativePath, access: Access, volume: Option<u64>) -> io::Result<Opened> {
        let hint = match access {
            Access::Sequential => None,
            Access::Random => Some(pg_platform::file::ReadHint::Random),
        };
        let file = pg_platform::file::open_read_keep_times(path, hint, volume)?;
        let size =
            usize::try_from(file.metadata()?.len()).map_err(|e| io::Error::new(io::ErrorKind::FileTooLarge, e))?;
        Ok(Opened { file: Box::new(file), size })
    }
}
