//! Synthetic NTFS structures for the tests: boot sectors, records with attributes, run lists and `$SDS` blocks, each laid
//! out as NTFS lays it out, with the update sequence fixups a block has on disk.

use crate::record::FileRef;
use crate::runs::Run;

/// Puts the update sequence on `block` as NTFS writes it: the array at `usa`, the number at the end of every 512-byte
/// stride, the bytes it replaces saved in the array.
pub(crate) fn protect(block: &mut [u8], usa: usize, number: u16) {
    let strides = block.len() / crate::fixup::STRIDE;
    block[4..6].copy_from_slice(&u16::try_from(usa).unwrap().to_le_bytes());
    block[6..8].copy_from_slice(&u16::try_from(strides + 1).unwrap().to_le_bytes());
    block[usa..usa + 2].copy_from_slice(&number.to_le_bytes());
    for i in 0..strides {
        let end = (i + 1) * crate::fixup::STRIDE - 2;
        let saved = [block[end], block[end + 1]];
        block[usa + 2 + 2 * i..usa + 4 + 2 * i].copy_from_slice(&saved);
        block[end..end + 2].copy_from_slice(&number.to_le_bytes());
    }
}

/// A boot sector (one cluster per index block, a field the parser does not read).
pub(crate) fn boot_sector(bps: u16, spc: u8, mft_lcn: u64, per_record: i8, serial: u64) -> Vec<u8> {
    let mut s = vec![0u8; 512];
    s[3..11].copy_from_slice(b"NTFS    ");
    s[0x0B..0x0D].copy_from_slice(&bps.to_le_bytes());
    s[0x0D] = spc;
    s[0x28..0x30].copy_from_slice(&(1u64 << 30).to_le_bytes());
    s[0x30..0x38].copy_from_slice(&mft_lcn.to_le_bytes());
    s[0x38..0x40].copy_from_slice(&2u64.to_le_bytes());
    s[0x40] = per_record.to_le_bytes()[0];
    s[0x44] = 1;
    s[0x48..0x50].copy_from_slice(&serial.to_le_bytes());
    s[510] = 0x55;
    s[511] = 0xAA;
    s
}

/// The mapping pairs of `runs`, with the terminating 0. Each offset is the smallest signed field for its delta.
pub(crate) fn encode_runs(runs: &[Run]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut prev: i64 = 0;
    for r in runs {
        let len = minimal_unsigned(r.clusters);
        let off = match r.lcn {
            None => Vec::new(),
            Some(lcn) => {
                let lcn = i64::try_from(lcn).unwrap();
                let delta = lcn - prev;
                prev = lcn;
                minimal_signed(delta)
            }
        };
        out.push(u8::try_from(len.len() | (off.len() << 4)).unwrap());
        out.extend(len);
        out.extend(off);
    }
    out.push(0);
    out
}

fn minimal_unsigned(v: u64) -> Vec<u8> {
    let bytes = v.to_le_bytes();
    let n = 8 - bytes.iter().rev().take_while(|&&b| b == 0).count();
    bytes[..n.max(1)].to_vec()
}

fn minimal_signed(v: i64) -> Vec<u8> {
    let bytes = v.to_le_bytes();
    for n in 1..=8 {
        let shift = 64 - 8 * n;
        if ((v << shift) >> shift) == v {
            return bytes[..n].to_vec();
        }
    }
    bytes.to_vec()
}

/// A `$FILE_NAME` value: size 1234, allocated 4096, times 1 to 4.
pub(crate) fn file_name(parent: FileRef, name: &str, attributes: u32, reparse_or_ea: u32, namespace: u8) -> Vec<u8> {
    let units: Vec<u16> = name.encode_utf16().collect();
    let mut v = vec![0u8; 0x42];
    v[0..8].copy_from_slice(&parent.0.to_le_bytes());
    for (i, t) in [1i64, 2, 3, 4].iter().enumerate() {
        v[8 + 8 * i..16 + 8 * i].copy_from_slice(&t.to_le_bytes());
    }
    v[0x28..0x30].copy_from_slice(&4096u64.to_le_bytes());
    v[0x30..0x38].copy_from_slice(&1234u64.to_le_bytes());
    v[0x38..0x3C].copy_from_slice(&attributes.to_le_bytes());
    v[0x3C..0x40].copy_from_slice(&reparse_or_ea.to_le_bytes());
    v[0x40] = u8::try_from(units.len()).unwrap();
    v[0x41] = namespace;
    for u in units {
        v.extend(u.to_le_bytes());
    }
    v
}

/// A resident attribute.
pub(crate) fn resident(kind: u32, name: &[u8], value: &[u8]) -> Vec<u8> {
    let name_at = 0x18;
    let value_at = (name_at + name.len()).next_multiple_of(8);
    let len = (value_at + value.len()).next_multiple_of(8);
    let mut a = vec![0u8; len];
    a[0..4].copy_from_slice(&kind.to_le_bytes());
    a[4..8].copy_from_slice(&u32::try_from(len).unwrap().to_le_bytes());
    a[9] = u8::try_from(name.len() / 2).unwrap();
    a[0x0A..0x0C].copy_from_slice(&u16::try_from(name_at).unwrap().to_le_bytes());
    a[0x10..0x14].copy_from_slice(&u32::try_from(value.len()).unwrap().to_le_bytes());
    a[0x14..0x16].copy_from_slice(&u16::try_from(value_at).unwrap().to_le_bytes());
    a[name_at..name_at + name.len()].copy_from_slice(name);
    a[value_at..value_at + value.len()].copy_from_slice(value);
    a
}

/// A non-resident attribute segment.
pub(crate) fn non_resident(kind: u32, name: &[u8], start_vcn: u64, last_vcn: u64, pairs: &[u8], size: u64) -> Vec<u8> {
    let name_at = 0x40;
    let pairs_at = (name_at + name.len()).next_multiple_of(8);
    let len = (pairs_at + pairs.len()).next_multiple_of(8);
    let mut a = vec![0u8; len];
    a[0..4].copy_from_slice(&kind.to_le_bytes());
    a[4..8].copy_from_slice(&u32::try_from(len).unwrap().to_le_bytes());
    a[8] = 1;
    a[9] = u8::try_from(name.len() / 2).unwrap();
    a[0x0A..0x0C].copy_from_slice(&u16::try_from(name_at).unwrap().to_le_bytes());
    a[0x10..0x18].copy_from_slice(&start_vcn.to_le_bytes());
    a[0x18..0x20].copy_from_slice(&last_vcn.to_le_bytes());
    a[0x20..0x22].copy_from_slice(&u16::try_from(pairs_at).unwrap().to_le_bytes());
    a[0x28..0x30].copy_from_slice(&size.next_multiple_of(4096).to_le_bytes());
    a[0x30..0x38].copy_from_slice(&size.to_le_bytes());
    a[0x38..0x40].copy_from_slice(&size.to_le_bytes());
    a[name_at..name_at + name.len()].copy_from_slice(name);
    a[pairs_at..pairs_at + pairs.len()].copy_from_slice(pairs);
    a
}

/// A `$STANDARD_INFORMATION` value (NTFS 3.0, 72 bytes) with `security_id`.
pub(crate) fn standard_information(security_id: u32) -> Vec<u8> {
    let mut v = vec![0u8; 72];
    v[0x34..0x38].copy_from_slice(&security_id.to_le_bytes());
    v
}

/// An `$ATTRIBUTE_LIST` value of unnamed entries `(type, start vcn, record, id)`.
pub(crate) fn attribute_list(entries: &[(u32, u64, FileRef, u16)]) -> Vec<u8> {
    let mut v = Vec::new();
    for &(kind, vcn, record, id) in entries {
        let mut e = vec![0u8; 0x20];
        e[0..4].copy_from_slice(&kind.to_le_bytes());
        e[4..6].copy_from_slice(&0x20u16.to_le_bytes());
        e[7] = 0x1A;
        e[8..16].copy_from_slice(&vcn.to_le_bytes());
        e[16..24].copy_from_slice(&record.0.to_le_bytes());
        e[24..26].copy_from_slice(&id.to_le_bytes());
        v.extend(e);
    }
    v
}

/// A file record of `size` bytes with `attributes`, its end marker and its fixups.
pub(crate) fn record(
    size: usize,
    number: u32,
    sequence: u16,
    flags: u16,
    base: u64,
    attributes: &[Vec<u8>],
) -> Vec<u8> {
    let mut r = vec![0u8; size];
    r[0..4].copy_from_slice(b"FILE");
    r[0x10..0x12].copy_from_slice(&sequence.to_le_bytes());
    r[0x12..0x14].copy_from_slice(&1u16.to_le_bytes());
    r[0x14..0x16].copy_from_slice(&0x38u16.to_le_bytes());
    r[0x16..0x18].copy_from_slice(&flags.to_le_bytes());
    r[0x1C..0x20].copy_from_slice(&u32::try_from(size).unwrap().to_le_bytes());
    r[0x20..0x28].copy_from_slice(&base.to_le_bytes());
    r[0x2C..0x30].copy_from_slice(&number.to_le_bytes());
    let mut at = 0x38;
    for a in attributes {
        r[at..at + a.len()].copy_from_slice(a);
        at += a.len();
    }
    r[at..at + 4].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    let used = at + 8;
    r[0x18..0x1C].copy_from_slice(&u32::try_from(used).unwrap().to_le_bytes());
    protect(&mut r, 0x30, 0x0101);
    r
}

/// A stand-in descriptor of 28 bytes carrying `seed` (the parser does not read a descriptor's content).
pub(crate) fn descriptor(seed: u32) -> Vec<u8> {
    let mut d = vec![1u8, 0, 0x04, 0x80];
    d.extend([0u8; 16]);
    d.extend(seed.to_le_bytes());
    d.extend(seed.to_le_bytes());
    d
}

/// A primary `$SDS` block at `block_offset` holding `entries` `(security id, descriptor)`.
pub(crate) fn sds_block(block_offset: u64, entries: &[(u32, &[u8])]) -> Vec<u8> {
    let mut b = vec![0u8; crate::sds::BLOCK];
    let mut at = 0usize;
    for &(id, sd) in entries {
        let len = 20 + sd.len();
        b[at..at + 4].copy_from_slice(&id.wrapping_mul(2_654_435_761).to_le_bytes());
        b[at + 4..at + 8].copy_from_slice(&id.to_le_bytes());
        b[at + 8..at + 16].copy_from_slice(&(block_offset + u64::try_from(at).unwrap()).to_le_bytes());
        b[at + 16..at + 20].copy_from_slice(&u32::try_from(len).unwrap().to_le_bytes());
        b[at + 20..at + len].copy_from_slice(sd);
        at = (at + len).next_multiple_of(16);
    }
    b
}
