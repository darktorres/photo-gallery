//! File record segments (the MFT's records) and their attributes. A record is parsed after its fixups are applied
//! ([`parse`] applies them): its header says whether it is in use, a directory, or an extension of another record, and
//! its attributes follow, each with a header and a resident value or a non-resident run list.
//!
//! The typed values the MFT read takes: `$FILE_NAME` ([`FileName`]), `$STANDARD_INFORMATION`'s security ID
//! ([`security_id`]), `$REPARSE_POINT`'s tag ([`reparse_tag`]) and `$ATTRIBUTE_LIST` ([`list_entries`], read for the
//! MFT's own record and `$Secure`'s only).

use crate::bytes::{i64_at, offset, slice, u8_at, u16_at, u32_at, u64_at};
use crate::error::{Error, Result};
use crate::fixup;

/// `$STANDARD_INFORMATION`.
pub const STANDARD_INFORMATION: u32 = 0x10;
/// `$ATTRIBUTE_LIST`.
pub const ATTRIBUTE_LIST: u32 = 0x20;
/// `$FILE_NAME`.
pub const FILE_NAME: u32 = 0x30;
/// `$SECURITY_DESCRIPTOR` (a volume from before NTFS 3.0 keeps the descriptor in the record).
pub const SECURITY_DESCRIPTOR: u32 = 0x50;
/// `$DATA`.
pub const DATA: u32 = 0x80;
/// `$REPARSE_POINT`.
pub const REPARSE_POINT: u32 = 0xC0;
/// The marker after the last attribute.
const END: u32 = 0xFFFF_FFFF;

/// The `$FILE_NAME` namespaces.
pub mod namespace {
    /// POSIX: case-sensitive, any character but NUL and `/` (`CreateHardLink` makes these).
    pub const POSIX: u8 = 0;
    /// Win32.
    pub const WIN32: u8 = 1;
    /// DOS 8.3, the short name of a file that has a Win32 name too: skipped, it is not a link.
    pub const DOS: u8 = 2;
    /// A name valid in both Win32 and DOS.
    pub const WIN32_AND_DOS: u8 = 3;
}

/// A file reference: the record number in its low 48 bits and the record's sequence number in its high 16 (the 64-bit
/// file ID Windows reports).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileRef(pub u64);

impl FileRef {
    /// The record number.
    pub fn record(self) -> u64 {
        self.0 & 0xFFFF_FFFF_FFFF
    }

    /// The sequence number.
    pub fn sequence(self) -> u16 {
        u16::try_from(self.0 >> 48).unwrap_or(u16::MAX)
    }
}

/// A record's header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// The sequence number: a file reference to this record matches it only with this sequence.
    pub sequence: u16,
    /// The count of hard links (the base record's `$FILE_NAME`s other than DOS names).
    pub links: u16,
    /// The flags: [`Header::in_use`] and [`Header::directory`].
    pub flags: u16,
    /// The base record, for an extension record; 0 for a base record.
    pub base: FileRef,
    /// The record number the record says it has (0 on volumes from before Windows XP).
    pub number: u32,
    /// Where the first attribute starts.
    first_attribute: usize,
    /// The bytes in use.
    used: usize,
}

impl Header {
    /// The record holds a file (else it is free).
    pub fn in_use(&self) -> bool {
        self.flags & 0x1 != 0
    }

    /// The record is a directory's (it has a file name index).
    pub fn directory(&self) -> bool {
        self.flags & 0x2 != 0
    }

    /// The record extends another one (its base); its attributes belong to the base.
    pub fn extension(&self) -> bool {
        self.base.0 != 0
    }
}

/// Applies the fixups of `record` (one record segment, in place) and reads its header.
pub fn parse(record: &mut [u8]) -> Result<Header> {
    fixup::apply(record, b"FILE", "file record")?;
    header(record)
}

/// The header of a record whose fixups are applied.
pub fn header(record: &[u8]) -> Result<Header> {
    let first_attribute = offset(u16_at(record, 0x14, "first attribute offset")?, "first attribute offset")?;
    let used = offset(u32_at(record, 0x18, "used size")?, "used size")?;
    if used > record.len() || first_attribute < 0x18 || first_attribute > used {
        return Err(Error::Malformed { what: "a record's sizes" });
    }
    Ok(Header {
        sequence: u16_at(record, 0x10, "sequence")?,
        links: u16_at(record, 0x12, "link count")?,
        flags: u16_at(record, 0x16, "flags")?,
        base: FileRef(u64_at(record, 0x20, "base record")?),
        number: u32_at(record, 0x2C, "record number").unwrap_or(0),
        first_attribute,
        used,
    })
}

/// An attribute: its type, its name (UTF-16LE bytes; empty for an unnamed attribute), and its value or runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attribute<'a> {
    /// The type ([`FILE_NAME`], [`DATA`], ...).
    pub kind: u32,
    /// The name, as UTF-16LE bytes (`$SDS` for `$Secure`'s stream; empty for a file's unnamed `$DATA`).
    pub name: &'a [u8],
    /// The attribute flags (compressed 0x1, encrypted 0x4000, sparse 0x8000).
    pub flags: u16,
    /// The attribute's ID in its record.
    pub id: u16,
    /// Its value.
    pub body: Body<'a>,
}

/// An attribute's value: in the record, or in clusters a run list names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Body<'a> {
    /// The value itself.
    Resident(&'a [u8]),
    /// A non-resident value: this segment's run list covers virtual clusters `start_vcn..=last_vcn`.
    NonResident {
        /// The first virtual cluster this segment maps.
        start_vcn: u64,
        /// The last virtual cluster this segment maps.
        last_vcn: u64,
        /// The mapping pairs ([`crate::runs::decode`]).
        pairs: &'a [u8],
        /// The bytes allocated (the first segment only; 0 in the others).
        allocated: u64,
        /// The value's length (the first segment only).
        size: u64,
        /// The bytes written so far (the valid data length; the first segment only).
        initialized: u64,
    },
}

/// The attributes of a record whose fixups are applied, in record order, up to the end marker. Each item is an attribute
/// or the error that ends the walk; a walk never reads past the record's used size.
pub fn attributes<'a>(record: &'a [u8], header: &Header) -> Attributes<'a> {
    Attributes { record, at: header.first_attribute, used: header.used, done: false }
}

/// The iterator of [`attributes`].
#[derive(Debug, Clone)]
pub struct Attributes<'a> {
    record: &'a [u8],
    at: usize,
    used: usize,
    done: bool,
}

impl<'a> Iterator for Attributes<'a> {
    type Item = Result<Attribute<'a>>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let step = self.step();
        match step {
            Ok(Some(attribute)) => Some(Ok(attribute)),
            Ok(None) => {
                self.done = true;
                None
            }
            Err(e) => {
                self.done = true;
                Some(Err(e))
            }
        }
    }
}

impl<'a> Attributes<'a> {
    fn step(&mut self) -> Result<Option<Attribute<'a>>> {
        let used = slice(self.record, 0, self.used, "record")?;
        let kind = u32_at(used, self.at, "attribute type")?;
        if kind == END {
            return Ok(None);
        }
        let len = offset(u32_at(used, self.at + 4, "attribute length")?, "attribute length")?;
        if len < 0x18 || len % 8 != 0 {
            return Err(Error::Malformed { what: "an attribute length" });
        }
        let a = slice(used, self.at, len, "attribute")?;
        self.at += len;
        let non_resident = u8_at(a, 8, "non-resident flag")? != 0;
        let name_len = usize::from(u8_at(a, 9, "name length")?) * 2;
        let name_at = offset(u16_at(a, 0x0A, "name offset")?, "name offset")?;
        let name = if name_len == 0 { &[][..] } else { slice(a, name_at, name_len, "attribute name")? };
        let flags = u16_at(a, 0x0C, "attribute flags")?;
        let id = u16_at(a, 0x0E, "attribute id")?;
        let body = if non_resident {
            let start_vcn = u64_at(a, 0x10, "start vcn")?;
            let last_vcn = u64_at(a, 0x18, "last vcn")?;
            let pairs_at = offset(u16_at(a, 0x20, "run list offset")?, "run list offset")?;
            let pairs =
                a.get(pairs_at..).ok_or(Error::Truncated { what: "run list", at: pairs_at, len: 0, size: len })?;
            Body::NonResident {
                start_vcn,
                last_vcn,
                pairs,
                allocated: u64_at(a, 0x28, "allocated size")?,
                size: u64_at(a, 0x30, "real size")?,
                initialized: u64_at(a, 0x38, "initialized size")?,
            }
        } else {
            let value_len = offset(u32_at(a, 0x10, "value length")?, "value length")?;
            let value_at = offset(u16_at(a, 0x14, "value offset")?, "value offset")?;
            Body::Resident(slice(a, value_at, value_len, "attribute value")?)
        };
        Ok(Some(Attribute { kind, name, flags, id, body }))
    }
}

/// A `$FILE_NAME` value: the name of one link and its parent directory, with the copy of the file's values its
/// directory's index keeps (the values a listing returns; the MFT read takes the file's own from
/// `$STANDARD_INFORMATION` and `$DATA` instead).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileName<'a> {
    /// The directory that holds this name.
    pub parent: FileRef,
    /// The creation time (FILETIME ticks).
    pub created: i64,
    /// The last write time.
    pub modified: i64,
    /// The last time the record changed.
    pub changed: i64,
    /// The last access time.
    pub accessed: i64,
    /// The bytes allocated.
    pub allocated: u64,
    /// The file's size.
    pub size: u64,
    /// The file attributes (`FILE_ATTRIBUTE_*`; a directory has 0x1000_0000 here, not 0x10).
    pub attributes: u32,
    /// The reparse tag when [`FileName::attributes`] has the reparse attribute (0x400), else the extended attributes'
    /// size: the value a listing returns in `EaSize`.
    pub reparse_or_ea: u32,
    /// The namespace ([`namespace`]).
    pub namespace: u8,
    /// The name, as UTF-16LE bytes.
    pub name: &'a [u8],
}

impl<'a> FileName<'a> {
    /// Parses a `$FILE_NAME` value.
    pub fn parse(value: &'a [u8]) -> Result<Self> {
        let units = usize::from(u8_at(value, 0x40, "name length")?);
        Ok(FileName {
            parent: FileRef(u64_at(value, 0, "parent")?),
            created: i64_at(value, 0x08, "creation time")?,
            modified: i64_at(value, 0x10, "write time")?,
            changed: i64_at(value, 0x18, "change time")?,
            accessed: i64_at(value, 0x20, "access time")?,
            allocated: u64_at(value, 0x28, "allocated size")?,
            size: u64_at(value, 0x30, "size")?,
            attributes: u32_at(value, 0x38, "file attributes")?,
            reparse_or_ea: u32_at(value, 0x3C, "reparse tag or EA size")?,
            namespace: u8_at(value, 0x41, "namespace")?,
            name: slice(value, 0x42, units * 2, "file name")?,
        })
    }

    /// The name's UTF-16 units.
    pub fn units(&self) -> impl Iterator<Item = u16> + '_ {
        self.name
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p.first().copied().unwrap_or(0), p.get(1).copied().unwrap_or(0)]))
    }
}

/// The security ID of a `$STANDARD_INFORMATION` value: the key of its descriptor in `$Secure` (NTFS 3.0 and later).
/// `None` for the short value of an older volume.
pub fn security_id(value: &[u8]) -> Option<u32> {
    u32_at(value, 0x34, "security id").ok()
}

/// The tag of a `$REPARSE_POINT` value.
pub fn reparse_tag(value: &[u8]) -> Result<u32> {
    u32_at(value, 0, "reparse tag")
}

/// An `$ATTRIBUTE_LIST` entry: where one attribute (segment) of a file lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListEntry<'a> {
    /// The attribute's type.
    pub kind: u32,
    /// The first virtual cluster of this segment (0 for a resident attribute).
    pub start_vcn: u64,
    /// The record that holds it.
    pub record: FileRef,
    /// The attribute's ID in that record.
    pub id: u16,
    /// The attribute's name (UTF-16LE bytes).
    pub name: &'a [u8],
}

/// The entries of an `$ATTRIBUTE_LIST` value. The MFT read uses it only to bootstrap the MFT's own runs and to find
/// `$Secure`'s `$SDS`: the other records' extensions name their base themselves.
pub fn list_entries(value: &[u8]) -> Result<Vec<ListEntry<'_>>> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < value.len() {
        let kind = u32_at(value, at, "list entry type")?;
        let len = usize::from(u16_at(value, at + 4, "list entry length")?);
        if len < 0x1A {
            return Err(Error::Malformed { what: "an attribute list entry length" });
        }
        let e = slice(value, at, len, "list entry")?;
        let name_len = usize::from(u8_at(e, 6, "list entry name length")?) * 2;
        let name_at = usize::from(u8_at(e, 7, "list entry name offset")?);
        out.push(ListEntry {
            kind,
            start_vcn: u64_at(e, 8, "list entry vcn")?,
            record: FileRef(u64_at(e, 0x10, "list entry record")?),
            id: u16_at(e, 0x18, "list entry id")?,
            name: if name_len == 0 { &[][..] } else { slice(e, name_at, name_len, "list entry name")? },
        });
        at += len;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth;

    #[test]
    fn a_file_record_with_its_attributes() {
        let name = synth::file_name(FileRef(5 | (5 << 48)), "IMG_0001.jpg", 0x20, 0, namespace::WIN32);
        let runs = [crate::runs::Run { vcn: 0, lcn: Some(77), clusters: 2 }];
        let mut rec = synth::record(
            1024,
            0x22,
            3,
            0x1,
            0,
            &[
                synth::resident(STANDARD_INFORMATION, &[], &synth::standard_information(0x105)),
                synth::resident(FILE_NAME, &[], &name),
                synth::non_resident(DATA, &[], 0, 1, &synth::encode_runs(&runs), 8000),
                synth::resident(REPARSE_POINT, &[], &0x8000_0017u32.to_le_bytes()),
            ],
        );
        let header = parse(&mut rec).unwrap();
        assert!(header.in_use() && !header.directory() && !header.extension());
        assert_eq!((header.sequence, header.number), (3, 0x22));
        let attrs: Vec<_> = attributes(&rec, &header).collect::<Result<_>>().unwrap();
        assert_eq!(
            attrs.iter().map(|a| a.kind).collect::<Vec<_>>(),
            [STANDARD_INFORMATION, FILE_NAME, DATA, REPARSE_POINT]
        );
        let Body::Resident(si) = attrs[0].body else { panic!("resident") };
        assert_eq!(security_id(si), Some(0x105));
        let Body::Resident(fname) = attrs[1].body else { panic!("resident") };
        let fname = FileName::parse(fname).unwrap();
        assert_eq!(String::from_utf16(&fname.units().collect::<Vec<_>>()).unwrap(), "IMG_0001.jpg");
        assert_eq!(fname.parent, FileRef(5 | (5 << 48)));
        assert!(attrs[2].name.is_empty());
        let Body::NonResident { pairs, size, .. } = attrs[2].body else { panic!("non-resident") };
        assert_eq!(size, 8000);
        assert_eq!(crate::runs::decode(pairs, 0).unwrap(), runs);
        let Body::Resident(tag) = attrs[3].body else { panic!("resident") };
        assert_eq!(reparse_tag(tag), Ok(0x8000_0017));
    }

    #[test]
    fn a_file_reference_splits_into_record_and_sequence() {
        let r = FileRef(0x00CE_0000_0014_DD1F);
        assert_eq!((r.record(), r.sequence()), (0x14_DD1F, 0xCE), "the plan's measured example");
    }

    #[test]
    fn an_attribute_that_overruns_the_record_ends_the_walk_with_an_error() {
        let mut rec = synth::record(1024, 1, 1, 1, 0, &[synth::resident(FILE_NAME, &[], &[0u8; 80])]);
        let header = parse(&mut rec).unwrap();
        let at = 0x38;
        rec[at + 4..at + 8].copy_from_slice(&4000u32.to_le_bytes());
        let walked: Vec<_> = attributes(&rec, &header).collect();
        assert_eq!(walked.len(), 1);
        assert!(walked[0].is_err());
    }

    #[test]
    fn an_attribute_list() {
        let list = synth::attribute_list(&[
            (DATA, 0, FileRef(0x10 | (1 << 48)), 3),
            (DATA, 900, FileRef(0x11 | (1 << 48)), 0),
        ]);
        let entries = list_entries(&list).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!((entries[1].kind, entries[1].start_vcn, entries[1].record.record()), (DATA, 900, 0x11));
    }
}
