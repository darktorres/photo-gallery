//! The raw volume as a `pg_volume::mft::Device`, for the examples: `pg_platform::mft`'s unbuffered reader, with each
//! read widened to the alignment an unbuffered handle needs.

use std::io;
use std::path::Path;

use pg_platform::mft::{ALIGN, AlignedBuf, VolumeReader};
use pg_volume::mft::Device;

/// A volume opened for unbuffered reads.
pub(crate) struct Volume(pub(crate) VolumeReader);

impl Volume {
    /// Opens the volume at `root` (`C:\`).
    pub(crate) fn open(root: &Path) -> io::Result<Self> {
        VolumeReader::open(root).map(Self)
    }
}

impl Device for Volume {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let align = u64::try_from(ALIGN).map_err(io::Error::other)?;
        let len = u64::try_from(buf.len()).map_err(io::Error::other)?;
        let start = offset / align * align;
        let end = (offset + len).next_multiple_of(align);
        let len = usize::try_from(end - start).map_err(io::Error::other)?;
        let mut aligned = AlignedBuf::new(len)?;
        self.0
            .read(start, &mut aligned, len)
            .map_err(|e| io::Error::new(e.kind(), format!("a read at {start}: {e}")))?;
        let skip = usize::try_from(offset - start).map_err(io::Error::other)?;
        let src =
            aligned.bytes().get(skip..skip + buf.len()).ok_or_else(|| io::Error::other("a short aligned read"))?;
        buf.copy_from_slice(src);
        Ok(())
    }
}
