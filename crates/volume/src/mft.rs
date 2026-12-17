//! A volume's MFT as a reader finds it, over a [`Device`] (the raw volume, an image, or a test's bytes): the geometry from
//! the boot sector, the `$MFT`'s own runs from record 0 (with the extension records its attribute list names, since a
//! large MFT's runs do not fit in one record), the bytes of a record by number, and a file's non-resident attribute
//! (`$Secure`'s `$SDS`).
//!
//! This is the random-access side, for one record at a time (a record read again after a failure). The sweep reads the
//! same records in disk order.

use std::io;

use pg_model::bytes::ByteUnits;

use crate::boot::{self, Boot};
use crate::record::{self, Body};
use crate::runs::{self, Run};

/// What a read can fail with: the device, or what it returned.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    /// The device failed.
    #[error("a volume read failed: {0}")]
    Io(#[from] io::Error),
    /// The bytes are not what they should be.
    #[error("a structure on the volume is malformed: {0}")]
    Parse(#[from] crate::Error),
}

/// The result of a read.
pub type ReadResult<T> = std::result::Result<T, ReadError>;

/// Random reads of a volume's bytes, at any offset and length (an adaptor aligns them for an unbuffered handle).
pub trait Device {
    /// Reads `buf.len()` bytes at `offset`.
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()>;
}

/// The largest value a resident-sized read takes (an attribute list): an attribute that says it is larger is malformed.
/// The MFT itself is read in pieces, never whole.
pub const MAX_SMALL_VALUE: u64 = 16 * u64::MIB;

/// A volume's MFT: its geometry and where its records are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mft {
    /// The volume's geometry.
    pub boot: Boot,
    /// The `$MFT`'s runs, in virtual cluster order, covering every record.
    pub runs: Vec<Run>,
    /// The bytes of the MFT in use (its valid data length): the records past it were never written.
    pub valid: u64,
}

impl Mft {
    /// Reads the boot sector and record 0 of `dev`, and the extension records of `$MFT`'s attribute list.
    pub fn open(dev: &impl Device) -> ReadResult<Self> {
        let mut sector = vec![0u8; 512];
        dev.read_at(0, &mut sector)?;
        let boot = boot::parse(&sector)?;
        let first = boot.mft_offset().ok_or(crate::Error::Malformed { what: "the MFT's place" })?;
        let mut rec =
            vec![0u8; usize::try_from(boot.record_size).map_err(|_| crate::Error::Malformed { what: "record size" })?];
        dev.read_at(first, &mut rec)?;
        let header = record::parse(&mut rec)?;
        let mut runs = Vec::new();
        let mut valid = None;
        let mut list = None;
        for a in record::attributes(&rec, &header) {
            let a = a?;
            match (a.kind, a.body) {
                (record::DATA, Body::NonResident { start_vcn, pairs, initialized, .. }) if a.name.is_empty() => {
                    if start_vcn == 0 {
                        valid = Some(initialized);
                    }
                    runs.extend(runs::decode(pairs, start_vcn)?);
                }
                (record::ATTRIBUTE_LIST, body) => list = Some(small_value(dev, &boot, body)?),
                _ => {}
            }
        }
        let valid = valid.ok_or(crate::Error::Malformed { what: "record 0 without its first $DATA segment" })?;
        let mut mft = Mft { boot, runs, valid };
        if let Some(list) = list {
            // The other segments of $DATA, each in the extension record the list names; those records lie in the part
            // of the MFT the first segment maps.
            let entries = record::list_entries(&list)?;
            for e in entries.iter().filter(|e| e.kind == record::DATA && e.name.is_empty() && e.record.record() != 0) {
                let mut ext = mft.read_record(dev, e.record.record())?;
                let h = record::parse(&mut ext)?;
                if h.base.record() != 0 {
                    return Err(crate::Error::Malformed { what: "an $MFT extension record of another file" }.into());
                }
                let mut found = Vec::new();
                for a in record::attributes(&ext, &h) {
                    let a = a?;
                    if let (record::DATA, Body::NonResident { start_vcn, pairs, .. }) = (a.kind, a.body)
                        && a.name.is_empty()
                        && start_vcn == e.start_vcn
                    {
                        found = runs::decode(pairs, start_vcn)?;
                    }
                }
                mft.runs.extend(found);
            }
        }
        mft.runs.sort_by_key(|r| r.vcn);
        mft.runs.dedup();
        check_contiguous(&mft.runs)?;
        let mapped = mft.runs.last().map_or(0, |r| r.vcn + r.clusters).saturating_mul(mft.boot.bytes_per_cluster);
        if mapped < mft.valid {
            return Err(crate::Error::Malformed { what: "the MFT's runs do not cover its valid data" }.into());
        }
        Ok(mft)
    }

    /// The count of records in use or once used (the valid data length over the record size).
    pub fn records(&self) -> u64 {
        self.valid / u64::from(self.boot.record_size)
    }

    /// The runs and the size of the non-resident attribute `kind` named `name` (UTF-16LE bytes; empty for the unnamed
    /// one) of file record `n`, with its segments in the extension records an attribute list names (`$Secure`'s `$SDS`
    /// on a volume with many descriptors). `None` when the file has no such attribute.
    pub fn attribute_runs(
        &self,
        dev: &impl Device,
        n: u64,
        kind: u32,
        name: &[u8],
    ) -> ReadResult<Option<(Vec<Run>, u64)>> {
        let mut rec = self.read_record(dev, n)?;
        let header = record::parse(&mut rec)?;
        let mut found = Vec::new();
        let mut size = None;
        let mut list = None;
        let take = |a: record::Attribute<'_>, size: &mut Option<u64>, found: &mut Vec<Run>| -> ReadResult<()> {
            if let (k, Body::NonResident { start_vcn, pairs, size: s, .. }) = (a.kind, a.body)
                && k == kind
                && a.name == name
            {
                if start_vcn == 0 {
                    *size = Some(s);
                }
                found.extend(runs::decode(pairs, start_vcn)?);
            }
            Ok(())
        };
        for a in record::attributes(&rec, &header) {
            let a = a?;
            if a.kind == record::ATTRIBUTE_LIST {
                list = Some(small_value(dev, &self.boot, a.body)?);
            }
            take(a, &mut size, &mut found)?;
        }
        if let Some(list) = list {
            let mut others: Vec<u64> = record::list_entries(&list)?
                .iter()
                .filter(|e| e.kind == kind && e.name == name && e.record.record() != n)
                .map(|e| e.record.record())
                .collect();
            others.sort_unstable();
            others.dedup();
            for e in others {
                let mut ext = self.read_record(dev, e)?;
                let h = record::parse(&mut ext)?;
                if h.base.record() != n {
                    return Err(crate::Error::Malformed { what: "an extension record of another file" }.into());
                }
                for a in record::attributes(&ext, &h) {
                    take(a?, &mut size, &mut found)?;
                }
            }
        }
        let Some(size) = size else { return Ok(None) };
        found.sort_by_key(|r| r.vcn);
        Ok(Some((found, size)))
    }

    /// The bytes of record `n` as on disk (fixups not applied: [`record::parse`] applies them).
    pub fn read_record(&self, dev: &impl Device, n: u64) -> ReadResult<Vec<u8>> {
        if n >= self.records() {
            return Err(crate::Error::Malformed { what: "a record number past the MFT" }.into());
        }
        let size = u64::from(self.boot.record_size);
        let mut buf = vec![0u8; usize::try_from(size).map_err(|_| crate::Error::Malformed { what: "record size" })?];
        read_virtual(dev, &self.boot, &self.runs, n * size, &mut buf)?;
        Ok(buf)
    }
}

/// Every run's first cluster follows the last one's end, from 0.
fn check_contiguous(runs: &[Run]) -> crate::Result<()> {
    let mut next = 0u64;
    for r in runs {
        if r.vcn != next {
            return Err(crate::Error::Malformed { what: "a gap or overlap in the MFT's runs" });
        }
        next = r.vcn + r.clusters;
    }
    Ok(())
}

/// Reads `buf.len()` bytes of a non-resident attribute from its byte `offset`, through `runs` (a sparse run reads as
/// zeros). An offset the runs don't map is an error.
pub fn read_virtual(dev: &impl Device, boot: &Boot, runs: &[Run], offset: u64, buf: &mut [u8]) -> ReadResult<()> {
    let cluster = boot.bytes_per_cluster;
    let mut done = 0usize;
    while done < buf.len() {
        let at = offset + u64::try_from(done).map_err(|_| crate::Error::Malformed { what: "an offset" })?;
        let vcn = at / cluster;
        let run = runs
            .iter()
            .find(|r| r.vcn <= vcn && vcn < r.vcn + r.clusters)
            .ok_or(crate::Error::Malformed { what: "a read past an attribute's runs" })?;
        let run_end = (run.vcn + run.clusters) * cluster;
        let take = usize::try_from((run_end - at).min(u64::try_from(buf.len() - done).unwrap_or(u64::MAX)))
            .map_err(|_| crate::Error::Malformed { what: "a length" })?;
        let piece = buf.get_mut(done..done + take).ok_or(crate::Error::Malformed { what: "a piece" })?;
        match run.lcn {
            Some(lcn) => {
                let disk = lcn
                    .checked_mul(cluster)
                    .and_then(|b| b.checked_add(at - run.vcn * cluster))
                    .ok_or(crate::Error::Malformed { what: "a run past the volume" })?;
                dev.read_at(disk, piece)?;
            }
            None => piece.fill(0),
        }
        done += take;
    }
    Ok(())
}

/// The bytes of a small attribute value (an attribute list): the resident value, or the non-resident one read through
/// its runs, at most [`MAX_SMALL_VALUE`] bytes.
fn small_value(dev: &impl Device, boot: &Boot, body: Body<'_>) -> ReadResult<Vec<u8>> {
    match body {
        Body::Resident(v) => Ok(v.to_vec()),
        Body::NonResident { start_vcn, pairs, size, .. } => {
            if size > MAX_SMALL_VALUE || start_vcn != 0 {
                return Err(crate::Error::Malformed { what: "a small attribute that is not small" }.into());
            }
            let runs = runs::decode(pairs, 0)?;
            let mut out = vec![0u8; usize::try_from(size).map_err(|_| crate::Error::Malformed { what: "a size" })?];
            read_virtual(dev, boot, &runs, 0, &mut out)?;
            Ok(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::{FileRef, namespace};
    use crate::synth;

    /// A volume image in memory.
    struct Image(Vec<u8>);

    impl Device for Image {
        fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
            let at = usize::try_from(offset).map_err(io::Error::other)?;
            let src = self.0.get(at..at + buf.len()).ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
            buf.copy_from_slice(src);
            Ok(())
        }
    }

    /// An image with 4 KiB clusters: the boot sector, an MFT of 64 records in two extents (clusters 4–11 and 20–27),
    /// record 0's second $DATA segment in extension record 3 (named by its attribute list), and file record 40 in the
    /// second extent.
    fn image() -> Image {
        let cluster = 4096usize;
        let mut img = vec![0u8; 64 * cluster];
        img[..512].copy_from_slice(&synth::boot_sector(512, 8, 4, -10, 9));
        let first = [Run { vcn: 0, lcn: Some(4), clusters: 8 }];
        let second = [Run { vcn: 8, lcn: Some(20), clusters: 8 }];
        let list =
            synth::attribute_list(&[(record::DATA, 0, FileRef(0), 0), (record::DATA, 8, FileRef(3 | (1 << 48)), 0)]);
        let rec0 = synth::record(
            1024,
            0,
            1,
            1,
            0,
            &[
                synth::resident(record::ATTRIBUTE_LIST, &[], &list),
                synth::non_resident(record::DATA, &[], 0, 7, &synth::encode_runs(&first), 64 * u64::KIB),
            ],
        );
        // Each segment's runs start their deltas from cluster 0.
        let rec3 = synth::record(
            1024,
            3,
            1,
            1,
            1 << 48,
            &[synth::non_resident(record::DATA, &[], 8, 15, &synth::encode_runs(&second), 0)],
        );
        let put = |img: &mut Vec<u8>, at: usize, bytes: &[u8]| img[at..at + bytes.len()].copy_from_slice(bytes);
        put(&mut img, 4 * cluster, &rec0);
        put(&mut img, 4 * cluster + 3 * rec0.len(), &rec3);
        // Record 40 is in the second extent: byte 40 KiB of the MFT, cluster 10 of it, the third cluster of the extent.
        let rec40 = synth::record(
            1024,
            40,
            2,
            1,
            0,
            &[
                synth::resident(record::STANDARD_INFORMATION, &[], &synth::standard_information(0x107)),
                synth::resident(
                    record::FILE_NAME,
                    &[],
                    &synth::file_name(FileRef(5 | (5 << 48)), "IMG_0001.jpg", 0x20, 0, namespace::WIN32),
                ),
            ],
        );
        put(&mut img, 22 * cluster, &rec40);
        Image(img)
    }

    #[test]
    fn the_mft_with_its_second_segment_and_a_record_in_it() {
        let dev = image();
        let mft = Mft::open(&dev).unwrap();
        assert_eq!(mft.runs, [Run { vcn: 0, lcn: Some(4), clusters: 8 }, Run { vcn: 8, lcn: Some(20), clusters: 8 }]);
        assert_eq!(mft.records(), 64);
        let mut rec = mft.read_record(&dev, 40).unwrap();
        let header = record::parse(&mut rec).unwrap();
        assert_eq!((header.number, header.sequence), (40, 2));
        let attrs: Vec<_> = record::attributes(&rec, &header).collect::<crate::Result<_>>().unwrap();
        let Body::Resident(si) = attrs[0].body else { panic!("resident") };
        assert_eq!(record::security_id(si), Some(0x107));
        let Body::Resident(name) = attrs[1].body else { panic!("resident") };
        assert_eq!(record::FileName::parse(name).unwrap().parent, FileRef(5 | (5 << 48)));
    }

    #[test]
    fn a_record_past_the_mft_is_an_error() {
        let dev = image();
        let mft = Mft::open(&dev).unwrap();
        assert!(mft.read_record(&dev, 64).is_err());
    }
}
