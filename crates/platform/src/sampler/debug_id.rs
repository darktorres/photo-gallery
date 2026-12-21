//! The debug ids that name a module's symbols, read from the module's own headers: a PE image's CodeView record (the PDB's
//! signature and age, which a symbol server indexes PDBs by) and an ELF object's GNU build-id note (which `debuginfod` and
//! `/usr/lib/debug/.build-id` index debug files by). Both parsers read bytes only, through the caller's reader or slice,
//! so a malformed header gives `None`, never a fault.

/// The signature of a CodeView record that names a PDB 7.0 file.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
const RSDS: &[u8; 4] = b"RSDS";

/// The debug id of the PE image whose bytes `read` gives, at offsets from the image's base as it lies in memory (so a
/// relative virtual address is an offset): the PDB's GUID as 32 upper-case hex digits (its first three fields as numbers,
/// then its last eight bytes in order) followed by its age in upper-case hex, as a symbol server's path spells it. `read`
/// fills the buffer from the offset and says whether it could. `None` when the image has no CodeView record naming a PDB.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(super) fn pe(read: &mut dyn FnMut(u64, &mut [u8]) -> bool) -> Option<String> {
    /// `IMAGE_DEBUG_TYPE_CODEVIEW`.
    const CODEVIEW: u32 = 2;
    /// The size of an `IMAGE_DEBUG_DIRECTORY` entry.
    const ENTRY: usize = 28;
    /// The most debug directory entries looked at: an image has a handful.
    const MOST_ENTRIES: usize = 16;
    /// The data directory index of the debug directory.
    const DEBUG_DIRECTORY: usize = 6;

    let mut dos = [0u8; 64];
    if !read(0, &mut dos) || dos.get(..2)? != b"MZ" {
        return None;
    }
    let headers_at = u64::from(u32_at(&dos, 0x3c)?);
    // The signature (4 bytes), the file header (20) and the optional header up to the end of its data directories (240
    // for PE32+, 224 for PE32).
    let mut headers = [0u8; 4 + 20 + 240];
    if !read(headers_at, &mut headers) || headers.get(..4)? != b"PE\0\0" {
        return None;
    }
    let optional = 4 + 20;
    let (count_at, directories_at) = match u16_at(&headers, optional)? {
        0x10b => (optional + 92, optional + 96),
        0x20b => (optional + 108, optional + 112),
        _ => return None,
    };
    if usize::try_from(u32_at(&headers, count_at)?).ok()? <= DEBUG_DIRECTORY {
        return None;
    }
    let directory = directories_at + DEBUG_DIRECTORY * 8;
    let (rva, size) = (u64::from(u32_at(&headers, directory)?), u32_at(&headers, directory + 4)?);
    let entries = usize::try_from(size).ok()?.checked_div(ENTRY)?.min(MOST_ENTRIES);
    let mut entry = [0u8; ENTRY];
    for n in 0..entries {
        let at = rva.checked_add(u64::try_from(n * ENTRY).ok()?)?;
        if !read(at, &mut entry) {
            return None;
        }
        // Type at 12, SizeOfData at 16, AddressOfRawData (the data's RVA) at 20.
        if u32_at(&entry, 12)? != CODEVIEW {
            continue;
        }
        let (length, data) = (u32_at(&entry, 16)?, u32_at(&entry, 20)?);
        let mut record = [0u8; 24];
        if data == 0 || length < 24 || !read(u64::from(data), &mut record) || record.get(..4)? != RSDS {
            continue;
        }
        return pdb_id(&record);
    }
    None
}

/// A CodeView `RSDS` record's id: the GUID (bytes 4 to 20) and the age (bytes 20 to 24), spelt as [`pe`] says.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn pdb_id(record: &[u8; 24]) -> Option<String> {
    use std::fmt::Write as _;
    let first = u32_at(record, 4)?;
    let second = u16_at(record, 8)?;
    let third = u16_at(record, 10)?;
    // Writing to a String cannot fail.
    let rest = record.get(12..20)?.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02X}");
        out
    });
    let age = u32_at(record, 20)?;
    Some(format!("{first:08X}{second:04X}{third:04X}{rest}{age:X}"))
}

/// The GNU build id among the ELF notes in `notes` (the contents of a `PT_NOTE` segment), in lower-case hex; `None` when
/// none of them is one. Notes are in the object's byte order, which on the platforms sampled is this machine's.
#[cfg(any(test, all(target_os = "linux", target_pointer_width = "64")))]
pub(super) fn elf_build_id(notes: &[u8]) -> Option<String> {
    use std::fmt::Write as _;
    /// `NT_GNU_BUILD_ID`.
    const BUILD_ID: u32 = 3;
    let aligned = |length: usize| length.checked_add(3).map(|length| length & !3);
    let mut at = 0usize;
    while let Some(header) = notes.get(at..at.checked_add(12)?) {
        let name_length = usize::try_from(native_u32(header, 0)?).ok()?;
        let data_length = usize::try_from(native_u32(header, 4)?).ok()?;
        let kind = native_u32(header, 8)?;
        let name_at = at.checked_add(12)?;
        let data_at = name_at.checked_add(aligned(name_length)?)?;
        let next = data_at.checked_add(aligned(data_length)?)?;
        if kind == BUILD_ID && notes.get(name_at..name_at.checked_add(name_length)?)? == b"GNU\0" {
            let data = notes.get(data_at..data_at.checked_add(data_length)?)?;
            // Writing to a String cannot fail.
            return (!data.is_empty()).then(|| {
                data.iter().fold(String::new(), |mut out, byte| {
                    let _ = write!(out, "{byte:02x}");
                    out
                })
            });
        }
        at = next;
    }
    None
}

/// The little-endian u32 at `at` in `bytes`.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// The little-endian u16 at `at` in `bytes`.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

/// The native-endian u32 at `at` in `bytes`.
#[cfg(any(test, all(target_os = "linux", target_pointer_width = "64")))]
fn native_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_ne_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes `value`'s little-endian bytes into `image` at `at`.
    fn put(image: &mut [u8], at: usize, value: &[u8]) {
        image[at..at + value.len()].copy_from_slice(value);
    }

    /// A PE32+ image's headers with one CodeView debug entry, as it lies in memory.
    fn image_with_pdb(guid: [u8; 16], age: u32) -> Vec<u8> {
        let mut image = vec![0u8; 0x400];
        put(&mut image, 0, b"MZ");
        put(&mut image, 0x3c, &0x80u32.to_le_bytes());
        put(&mut image, 0x80, b"PE\0\0");
        let optional = 0x80 + 24;
        put(&mut image, optional, &0x20bu16.to_le_bytes());
        put(&mut image, optional + 108, &16u32.to_le_bytes());
        let debug = optional + 112 + 6 * 8;
        put(&mut image, debug, &0x200u32.to_le_bytes());
        put(&mut image, debug + 4, &56u32.to_le_bytes());
        // The first entry is not CodeView (type 13, POGO); the second is.
        put(&mut image, 0x200 + 12, &13u32.to_le_bytes());
        put(&mut image, 0x21c + 12, &2u32.to_le_bytes());
        put(&mut image, 0x21c + 16, &40u32.to_le_bytes());
        put(&mut image, 0x21c + 20, &0x300u32.to_le_bytes());
        put(&mut image, 0x300, b"RSDS");
        put(&mut image, 0x304, &guid);
        put(&mut image, 0x314, &age.to_le_bytes());
        put(&mut image, 0x318, b"app.pdb\0");
        image
    }

    fn reader(image: &[u8]) -> impl FnMut(u64, &mut [u8]) -> bool + '_ {
        move |at: u64, buffer: &mut [u8]| {
            let at = usize::try_from(at).unwrap();
            match image.get(at..at + buffer.len()) {
                Some(bytes) => {
                    buffer.copy_from_slice(bytes);
                    true
                }
                None => false,
            }
        }
    }

    #[test]
    fn a_pe_image_gives_its_pdb_guid_and_age_as_a_symbol_server_spells_them() {
        let guid = [0x78, 0x56, 0x34, 0x12, 0xbc, 0x9a, 0xf0, 0xde, 0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef];
        let image = image_with_pdb(guid, 0x2a);
        assert_eq!(pe(&mut reader(&image)).as_deref(), Some("123456789ABCDEF00123456789ABCDEF2A"));
    }

    #[test]
    fn a_pe_image_without_codeview_or_headers_gives_none() {
        let mut image = image_with_pdb([0; 16], 1);
        put(&mut image, 0x300, b"NB10");
        assert_eq!(pe(&mut reader(&image)), None);
        assert_eq!(pe(&mut reader(b"MZ")), None);
        assert_eq!(pe(&mut reader(&[0u8; 0x400])), None);
    }

    /// One ELF note: its header, its name and its data, each padded to 4 bytes.
    fn note(name: &[u8], kind: u32, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&u32::try_from(name.len()).unwrap().to_ne_bytes());
        out.extend_from_slice(&u32::try_from(data.len()).unwrap().to_ne_bytes());
        out.extend_from_slice(&kind.to_ne_bytes());
        out.extend_from_slice(name);
        out.resize(out.len().next_multiple_of(4), 0);
        out.extend_from_slice(data);
        out.resize(out.len().next_multiple_of(4), 0);
        out
    }

    #[test]
    fn the_gnu_build_id_note_is_found_among_others() {
        let mut notes = note(b"GNU\0", 1, &[0, 0, 0, 0, 3, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0]);
        notes.extend(note(b"stapsdt\0", 3, &[1, 2, 3]));
        notes.extend(note(b"GNU\0", 3, &[0xde, 0xad, 0xbe, 0xef, 0x01]));
        assert_eq!(elf_build_id(&notes).as_deref(), Some("deadbeef01"));
    }

    #[test]
    fn notes_without_a_build_id_or_cut_short_give_none() {
        let notes = note(b"GNU\0", 1, &[0; 16]);
        assert_eq!(elf_build_id(&notes), None);
        let cut = note(b"GNU\0", 3, &[1, 2, 3, 4]);
        assert_eq!(elf_build_id(&cut[..cut.len() - 2]), None);
        assert_eq!(elf_build_id(&[]), None);
    }
}
