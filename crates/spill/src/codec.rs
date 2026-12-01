//! The walk frames' block codec. A frame (a file's volume, its id on that volume, and its name) is written into blocks of at
//! most 64 KiB, and each block decodes on its own: a block resets the state the frames are coded against, so it can be read
//! from anywhere. Within a block a frame is:
//!
//! - a flags byte: bit 0 set when the suffix is UTF-16LE (else WTF-8), bit 1 set when the volume follows (it differs from
//!   the previous frame's);
//! - the shared prefix's length in code units, as a varint: the name starts with the previous frame's name, that long;
//! - the suffix's length in bytes, as a varint, and the suffix: the rest of the name, in the shorter of WTF-8 and UTF-16LE;
//! - the id's difference from the previous frame's id, zigzag-mapped, as a varint;
//! - the volume, as 8 little-endian bytes, only when bit 1 is set.
//!
//! The fixed parts are at most 25 bytes and the name at most 2 bytes per unit, so a worst frame is 27 + 2·units bytes, and
//! a name of at most [`MAX_NAME_UNITS`] units always fits a block by itself.

use crate::{Error, Result, widen};

/// The size of a block: a block closes before a frame would take it past this.
pub const BLOCK_BYTES: usize = 64 * 1024;

/// The longest name the codec takes, in UTF-16 code units. It is sized so that the worst frame fits an empty block.
pub const MAX_NAME_UNITS: usize = 32_000;

/// One walk frame: the volume of the file, its id on that volume, and its name as UTF-16 code units. A name may hold unpaired
/// surrogates, as a Windows name can.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// The volume the file is on.
    pub volume: u64,
    /// The file's id on its volume.
    pub id: u64,
    /// The name, as UTF-16 code units.
    pub name: Vec<u16>,
}

/// What a frame is coded against: the frame before it in its block, or the empty state at a block's start.
#[derive(Debug, Default)]
struct Prev {
    name: Vec<u16>,
    id: u64,
    volume: u64,
}

impl Prev {
    fn set(&mut self, frame: &Frame) {
        self.name.clear();
        self.name.extend_from_slice(&frame.name);
        self.id = frame.id;
        self.volume = frame.volume;
    }
}

/// Encodes frames into blocks. [`push`](Self::push) returns the block a frame closed, and [`finish`](Self::finish) the last one.
#[derive(Debug, Default)]
pub struct BlockEncoder {
    block: Vec<u8>,
    prev: Prev,
}

impl BlockEncoder {
    /// An encoder with no frames.
    pub fn new() -> BlockEncoder {
        BlockEncoder::default()
    }

    /// Adds `frame` to the current block. When it would take the block past [`BLOCK_BYTES`], the block is closed and returned,
    /// and `frame` starts the next one.
    pub fn push(&mut self, frame: &Frame) -> Result<Option<Vec<u8>>> {
        let start = self.block.len();
        encode_frame(&mut self.block, &self.prev, frame)?;
        if self.block.len() <= BLOCK_BYTES {
            self.prev.set(frame);
            return Ok(None);
        }
        self.block.truncate(start);
        let closed = std::mem::take(&mut self.block);
        self.prev = Prev::default();
        encode_frame(&mut self.block, &self.prev, frame)?;
        self.prev.set(frame);
        Ok(Some(closed))
    }

    /// The current block, when it holds a frame.
    pub fn finish(self) -> Option<Vec<u8>> {
        if self.block.is_empty() { None } else { Some(self.block) }
    }
}

/// Decodes one block, as [`BlockEncoder`] closed it, into its frames in order. Bytes that don't decode are `Corrupt`.
pub fn decode_block(bytes: &[u8]) -> Result<Vec<Frame>> {
    let mut reader = Reader { rest: bytes };
    let mut prev = Prev::default();
    let mut frames = Vec::new();
    while !reader.rest.is_empty() {
        let frame = decode_frame(&mut reader, &prev)?;
        prev.set(&frame);
        frames.push(frame);
    }
    Ok(frames)
}

/// Appends `frame`, coded against `prev`, to `out`. Nothing is appended when the name is too long.
fn encode_frame(out: &mut Vec<u8>, prev: &Prev, frame: &Frame) -> Result<()> {
    if frame.name.len() > MAX_NAME_UNITS {
        return Err(Error::TooLarge { len: frame.name.len(), max: MAX_NAME_UNITS });
    }
    let prefix = frame.name.iter().zip(&prev.name).take_while(|(a, b)| a == b).count();
    let suffix = frame.name.get(prefix..).unwrap_or(&[]);
    let utf16_bytes = suffix.len() * 2;
    let wtf8_bytes = wtf8_len(suffix);
    let utf16 = utf16_bytes < wtf8_bytes;
    let bytes = if utf16 { utf16_bytes } else { wtf8_bytes };
    let volume_changed = frame.volume != prev.volume;

    out.push(u8::from(utf16) | (u8::from(volume_changed) << 1));
    put_varint(out, widen(prefix));
    put_varint(out, widen(bytes));
    if utf16 {
        for unit in suffix {
            out.extend_from_slice(&unit.to_le_bytes());
        }
    } else {
        put_wtf8(out, suffix);
    }
    put_varint(out, zigzag(frame.id.cast_signed().wrapping_sub(prev.id.cast_signed())));
    if volume_changed {
        out.extend_from_slice(&frame.volume.to_le_bytes());
    }
    Ok(())
}

/// Reads one frame of a block from `reader`, coded against `prev`.
fn decode_frame(reader: &mut Reader<'_>, prev: &Prev) -> Result<Frame> {
    let flags = reader.byte()?;
    if flags & !0b11 != 0 {
        return Err(Error::Corrupt { what: "a frame's flags" });
    }
    let utf16 = (flags & 0b01) != 0;
    let volume_changed = (flags & 0b10) != 0;
    let prefix = usize_of(reader.varint()?)?;
    let bytes = usize_of(reader.varint()?)?;
    let suffix = reader.take(bytes)?;
    let mut name = prev.name.get(..prefix).ok_or(Error::Corrupt { what: "a frame's shared prefix" })?.to_vec();
    if utf16 {
        let pairs = suffix.chunks_exact(2);
        if !pairs.remainder().is_empty() {
            return Err(Error::Corrupt { what: "a UTF-16 suffix of odd length" });
        }
        for pair in pairs {
            let &[lo, hi] = pair else { return Err(Error::Corrupt { what: "a UTF-16 suffix" }) };
            name.push(u16::from_le_bytes([lo, hi]));
        }
    } else {
        decode_wtf8(suffix, &mut name)?;
    }
    let id = prev.id.cast_signed().wrapping_add(unzigzag(reader.varint()?)).cast_unsigned();
    let volume = if volume_changed {
        let raw: [u8; 8] = reader.take(8)?.try_into().map_err(|_| Error::Corrupt { what: "a frame's volume" })?;
        u64::from_le_bytes(raw)
    } else {
        prev.volume
    };
    Ok(Frame { volume, id, name })
}

/// A block's bytes, read from the front.
struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Result<u8> {
        let (&first, rest) = self.rest.split_first().ok_or_else(cut_short)?;
        self.rest = rest;
        Ok(first)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (head, rest) = self.rest.split_at_checked(n).ok_or_else(cut_short)?;
        self.rest = rest;
        Ok(head)
    }

    /// An unsigned LEB128 varint of at most ten bytes.
    fn varint(&mut self) -> Result<u64> {
        let mut value = 0u64;
        let mut shift = 0u32;
        loop {
            let byte = self.byte()?;
            let bits = u64::from(byte & 0x7F);
            if shift >= 64 || (shift == 63 && bits > 1) {
                return Err(Error::Corrupt { what: "a varint past 64 bits" });
            }
            value |= bits << shift;
            if (byte & 0x80) == 0 {
                return Ok(value);
            }
            shift += 7;
        }
    }
}

fn cut_short() -> Error {
    Error::Corrupt { what: "a frame cut short by the end of its block" }
}

/// A varint length as a `usize`.
fn usize_of(n: u64) -> Result<usize> {
    usize::try_from(n).map_err(|_| Error::Corrupt { what: "a length past the address space" })
}

/// Appends `value` as an unsigned LEB128 varint.
fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(low_byte(value & 0x7F) | 0x80);
        value >>= 7;
    }
    out.push(low_byte(value));
}

/// The zigzag map of a signed difference: small differences of either sign become small unsigned values.
fn zigzag(d: i64) -> u64 {
    ((d << 1) ^ (d >> 63)).cast_unsigned()
}

/// The inverse of [`zigzag`].
fn unzigzag(z: u64) -> i64 {
    (z >> 1).cast_signed() ^ -(z & 1).cast_signed()
}

/// The low byte of `x`. The callers pass values already within a byte, so nothing is lost.
fn low_byte(x: u64) -> u8 {
    let [byte, ..] = x.to_le_bytes();
    byte
}

/// The low byte of a `u32` (see [`low_byte`]).
fn byte_of(x: u32) -> u8 {
    low_byte(u64::from(x))
}

/// The code point at the start of `units`, and how many units it takes: a high surrogate followed by a low one is one code
/// point of two units; any other unit (a lone surrogate included) is one code point of one unit.
fn code_point_at(units: &[u16]) -> Option<(u32, usize)> {
    let &first = units.first()?;
    if (0xD800..=0xDBFF).contains(&first)
        && let Some(&second) = units.get(1)
        && (0xDC00..=0xDFFF).contains(&second)
    {
        let cp = 0x1_0000 + ((u32::from(first) - 0xD800) << 10) + (u32::from(second) - 0xDC00);
        return Some((cp, 2));
    }
    Some((u32::from(first), 1))
}

/// The bytes a code point takes in UTF-8 (surrogate code points included, as WTF-8 writes them).
fn utf8_len(cp: u32) -> usize {
    match cp {
        0..=0x7F => 1,
        0x80..=0x7FF => 2,
        0x800..=0xFFFF => 3,
        _ => 4,
    }
}

/// The bytes `units` take as WTF-8.
fn wtf8_len(units: &[u16]) -> usize {
    let mut rest = units;
    let mut len = 0;
    while let Some((cp, used)) = code_point_at(rest) {
        len += utf8_len(cp);
        rest = rest.get(used..).unwrap_or(&[]);
    }
    len
}

/// Appends `units` as WTF-8: a surrogate pair as its one four-byte code point, a lone surrogate as its three bytes.
fn put_wtf8(out: &mut Vec<u8>, units: &[u16]) {
    let mut rest = units;
    while let Some((cp, used)) = code_point_at(rest) {
        put_code_point(out, cp);
        rest = rest.get(used..).unwrap_or(&[]);
    }
}

/// Appends one code point in its UTF-8 form.
fn put_code_point(out: &mut Vec<u8>, cp: u32) {
    match utf8_len(cp) {
        1 => out.push(byte_of(cp)),
        2 => {
            out.push(0xC0 | byte_of(cp >> 6));
            out.push(0x80 | byte_of(cp & 0x3F));
        }
        3 => {
            out.push(0xE0 | byte_of(cp >> 12));
            out.push(0x80 | byte_of((cp >> 6) & 0x3F));
            out.push(0x80 | byte_of(cp & 0x3F));
        }
        _ => {
            out.push(0xF0 | byte_of(cp >> 18));
            out.push(0x80 | byte_of((cp >> 12) & 0x3F));
            out.push(0x80 | byte_of((cp >> 6) & 0x3F));
            out.push(0x80 | byte_of(cp & 0x3F));
        }
    }
}

/// Decodes WTF-8 `bytes` into UTF-16 code units, appended to `out`. A four-byte code point is a surrogate pair.
fn decode_wtf8(bytes: &[u8], out: &mut Vec<u16>) -> Result<()> {
    let bad = || Error::Corrupt { what: "a WTF-8 suffix" };
    let mut rest = bytes;
    while let Some((&lead, after_lead)) = rest.split_first() {
        let (extra, bits) = match lead {
            0x00..=0x7F => (0usize, u32::from(lead)),
            0xC0..=0xDF => (1, u32::from(lead & 0x1F)),
            0xE0..=0xEF => (2, u32::from(lead & 0x0F)),
            0xF0..=0xF7 => (3, u32::from(lead & 0x07)),
            _ => return Err(bad()),
        };
        let (continuation, after) = after_lead.split_at_checked(extra).ok_or_else(bad)?;
        let mut cp = bits;
        for &byte in continuation {
            if (byte & 0xC0) != 0x80 {
                return Err(bad());
            }
            cp = (cp << 6) | u32::from(byte & 0x3F);
        }
        rest = after;
        if cp > 0x10FFFF {
            return Err(bad());
        }
        if cp >= 0x1_0000 {
            let offset = cp - 0x1_0000;
            out.push(u16::try_from(0xD800 + (offset >> 10)).map_err(|_| bad())?);
            out.push(u16::try_from(0xDC00 + (offset & 0x3FF)).map_err(|_| bad())?);
        } else {
            out.push(u16::try_from(cp).map_err(|_| bad())?);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::collection::vec;
    use proptest::prelude::*;

    /// Frames whose names mix ordinary units, CJK, and unpaired and paired surrogates, with random 64-bit ids and volumes.
    fn frame_strategy() -> impl Strategy<Value = Frame> {
        let name =
            vec(prop_oneof![any::<u16>(), 0x4E00u16..0x9FFF, Just(0xD800u16), Just(0xDC00u16), 0x41u16..0x5B,], 0..40);
        (any::<u64>(), any::<u64>(), name).prop_map(|(volume, id, name)| Frame { volume, id, name })
    }

    /// Every block of `frames`, in order.
    fn encode_all(frames: &[Frame]) -> Vec<Vec<u8>> {
        let mut encoder = BlockEncoder::new();
        let mut blocks = Vec::new();
        for frame in frames {
            if let Some(block) = encoder.push(frame).unwrap() {
                blocks.push(block);
            }
        }
        blocks.extend(encoder.finish());
        blocks
    }

    proptest! {
        // Every block decodes on its own, to the frames that went in, in order, across block edges.
        #[test]
        fn frames_round_trip_through_independent_blocks(frames in vec(frame_strategy(), 0..300)) {
            let blocks = encode_all(&frames);
            let mut decoded = Vec::new();
            for block in &blocks {
                prop_assert!(block.len() <= BLOCK_BYTES);
                decoded.extend(decode_block(block).unwrap());
            }
            prop_assert_eq!(decoded, frames);
        }
    }

    // Names of every length up to the limit, with volumes that change: frames of 64 KiB-scale size cross block edges.
    #[test]
    fn long_names_round_trip_and_split_into_blocks() {
        let frames: Vec<Frame> = (0u64..200)
            .map(|n| Frame {
                volume: n / 50,
                id: n.wrapping_mul(0x9E37_79B9_7F4A_7C15),
                name: vec![0x4E2D; usize::try_from(n * 167).unwrap() % (MAX_NAME_UNITS + 1)],
            })
            .collect();
        let blocks = encode_all(&frames);
        assert!(blocks.len() > 1, "the frames need more than one block");
        let mut decoded = Vec::new();
        for block in &blocks {
            decoded.extend(decode_block(block).unwrap());
        }
        assert_eq!(decoded, frames);
    }

    // The worst frame (a longest name whose units cost two bytes each, a changed volume, a far id) fits one block, within
    // its bound of 27 + 2·units bytes.
    #[test]
    fn a_worst_frame_is_within_its_bound_and_fits_a_block() {
        let frame = Frame { volume: u64::MAX, id: 0x8000_0000_0000_0001, name: vec![0x4E2D; MAX_NAME_UNITS] };
        let mut encoder = BlockEncoder::new();
        assert!(encoder.push(&frame).unwrap().is_none());
        let block = encoder.finish().unwrap();
        assert!(block.len() <= 27 + 2 * MAX_NAME_UNITS, "{} bytes", block.len());
        assert_eq!(decode_block(&block).unwrap(), vec![frame]);
    }

    // A million NTFS-like frames (one volume, ids a step apart, names sharing a long prefix) take at most 20 bytes each on
    // average, blocks included.
    #[test]
    fn a_million_ntfs_like_frames_average_at_most_twenty_bytes() {
        let mut encoder = BlockEncoder::new();
        let mut total = 0usize;
        for i in 0u64..1_000_000 {
            let frame = Frame {
                volume: 0xABCD,
                id: 1_000_000 + i * 2,
                name: format!("IMG_{i:07}.JPG").encode_utf16().collect(),
            };
            if let Some(block) = encoder.push(&frame).unwrap() {
                total += block.len();
            }
        }
        total += encoder.finish().map_or(0, |block| block.len());
        assert!(total <= 20 * 1_000_000, "{total} bytes for a million frames");
    }

    // A block cut short is corrupt, and a name past the limit is refused before anything is written.
    #[test]
    fn a_cut_block_is_corrupt_and_a_long_name_is_refused() {
        let frame = Frame { volume: 3, id: 9, name: "cut".encode_utf16().collect() };
        let mut encoder = BlockEncoder::new();
        encoder.push(&frame).unwrap();
        let block = encoder.finish().unwrap();
        assert!(decode_block(&block[..block.len() - 1]).is_err());
        let long = Frame { volume: 0, id: 0, name: vec![0x61; MAX_NAME_UNITS + 1] };
        assert!(matches!(BlockEncoder::new().push(&long), Err(Error::TooLarge { .. })));
    }
}
