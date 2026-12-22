//! The file side of a write: the temp beside it, the check that it is as it was read (by its size and mtime,
//! `pg_platform::file::stat`), and the copy into it in place.

use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::path::Path;

use crate::error::{Error, Result};
use pg_model::analysis::FileHash;
use pg_model::bytes::ByteUnits;
use pg_model::location::{Location, ShowLocation};
use pg_model::rules::{Path as RulePath, PathRules};
use pg_model::write::WriteKind;
use pg_platform::mounts::MountTable;

/// The buffer the streamed copy and hash read through. A file of any size is held a buffer at a time: the copy and the
/// hash of a write never hold the whole file.
pub(crate) const STREAM_BUF: usize = usize::MIB;

/// The bytes a format is sniffed from: the magic of every format the app reads is within the first of them.
pub(crate) const SNIFF_BYTES: usize = 4096;

/// The first [`SNIFF_BYTES`] of the file at `path` (its disk path), for [`pg_model::format::Format::sniff`].
pub(crate) fn read_head(path: &Path) -> std::io::Result<Vec<u8>> {
    let file = pg_platform::file::open_path_keep_times(path, None, None)?;
    // Read through a buffer, a byte at a time: the head's length is the head's own, so no count of the read is kept.
    std::io::BufReader::new(file.take(u64::try_from(SNIFF_BYTES).unwrap_or(u64::MAX))).bytes().collect()
}

/// The BLAKE3 of the file at `path` (its disk path), streamed through a [`STREAM_BUF`] buffer. The file is closed on
/// return, before anything removes it. The same as `FileHash::of` on its bytes.
pub(crate) fn hash_file(path: &Path) -> std::io::Result<FileHash> {
    let mut file = pg_platform::file::open_path_keep_times(path, Some(pg_platform::file::ReadHint::Sequential), None)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; STREAM_BUF];
    loop {
        let n = read_some(&mut file, &mut buf)?;
        if n == 0 {
            break;
        }
        let Some(chunk) = buf.get(..n) else {
            return Err(std::io::Error::new(
                ErrorKind::InvalidData,
                "a read reported more bytes than its buffer holds",
            ));
        };
        // blake3's `Write` is its `update` (it takes every byte, and never fails).
        hasher.write_all(chunk)?;
    }
    Ok(FileHash(*hasher.finalize().as_bytes()))
}

/// Copies the complete temp at `source` into `target`, the original open for the copy, from its start, through a
/// [`STREAM_BUF`] buffer and at offsets (`write_at`: the handle's own position is not relied on). The original takes the
/// temp's length and is flushed. The temp is closed on return.
///
/// The original is written in place and not replaced: its NTFS identity is the catalog's identity for it, so a staged
/// rename (`Staged`) is not the way to copy into it.
pub(crate) fn copy_into(source: &Path, target: &File) -> Result<()> {
    let shown = pg_platform::names::shown(source);
    let mut from = pg_platform::file::open_path_keep_times(source, Some(pg_platform::file::ReadHint::Sequential), None)
        .map_err(|e| Error::io(format!("reading {shown}"), e))?;
    let mut buf = vec![0u8; STREAM_BUF];
    let mut at = 0u64;
    loop {
        let n = read_some(&mut from, &mut buf).map_err(|e| Error::io(format!("reading {shown}"), e))?;
        if n == 0 {
            break;
        }
        let Some(chunk) = buf.get(..n) else {
            return Err(Error::invalid("a read reported more bytes than its buffer holds"));
        };
        pg_platform::file::write_at(target, chunk, at).map_err(|e| Error::io("writing the copy", e))?;
        at += u64::try_from(n).map_err(|_| Error::invalid("the copy is too large for a file"))?;
    }
    target.set_len(at).map_err(|e| Error::io("sizing the copy", e))?;
    target.sync_all().map_err(|e| Error::io("flushing the copy", e))?;
    Ok(())
}

/// One read into `buf`, retried when interrupted: 0 at the end of the file.
fn read_some(file: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    loop {
        match file.read(buf) {
            // Interrupted: the read is made again.
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            other => return other,
        }
    }
}

/// The size and mtime of the file at `path` (its disk path), with the file named in the error.
pub(crate) fn stat(path: &Path) -> Result<(u64, i64)> {
    pg_platform::file::stat(path).map_err(|e| Error::io(format!("reading {}", pg_platform::names::shown(path)), e))
}

/// The original, opened for the copy (`now`, its size and mtime), is as it was when it was read (`before`): another
/// program's save in between fails the attempt, which counts, and the next one reads the file again.
pub(crate) fn unchanged(shown: &str, before: (u64, i64), now: (u64, i64)) -> Result<()> {
    if before != now {
        return Err(Error::invalid(format!(
            "{shown} changed while its change was being prepared: it is read again at the next try"
        )));
    }
    Ok(())
}

/// Delete the temp files `temps` of the writes queued for files a scan replaced, by their disk paths where `mounts` puts
/// them: a plain path would miss a temp in a folder whose name ends in a dot, or delete a sibling folder's file of the
/// same name. A temp already gone is no error; the ones that couldn't be deleted, with why (a temp whose volume is
/// mounted nowhere among them: it is left for later).
pub fn discard_temps(mounts: &MountTable, temps: &[Location]) -> Vec<(Location, std::io::Error)> {
    let kept: Vec<(Location, std::io::Error)> = temps
        .iter()
        .filter_map(|temp| {
            let removed = match mounts.full(temp) {
                Some(full) => remove_temp(mounts.path_rules(), &full),
                None => {
                    Err(std::io::Error::other(mounts.reachability(temp).reason(&mounts.show(temp)).unwrap_or_default()))
                }
            };
            match removed {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Some((temp.clone(), e)),
                _ => None,
            }
        })
        .collect();
    if !kept.is_empty() {
        tracing::warn!(class = "discard", count = pg_model::num::count_u64(kept.len()), "writeback.temps_kept");
    }
    kept
}

/// Unlinks one write temp, and only one: the name must be a temp's (`.<name>.<kind>.pg-write`), and the path a regular
/// file, not a link or a folder. Anything else is refused with `InvalidInput`, and nothing is removed.
fn remove_temp(rules: PathRules, temp: &RulePath) -> std::io::Result<()> {
    let disk = pg_platform::names::disk_path(rules, temp);
    let is_temp_name = disk
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with('.') && name.ends_with(".pg-write"));
    if !is_temp_name {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a write temp"));
    }
    if !std::fs::symlink_metadata(&disk)?.is_file() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a regular file"));
    }
    std::fs::remove_file(disk)
}

/// The temp file of a file for a kind of write: beside the original, so it is on the same drive, named by the
/// original's name with a dot in front and the kind's queue key and `.pg-write` after it (`.a.jpg.rating.pg-write`; the scanner
/// ignores the extension). A rating and a turn of one file each have theirs, so neither job touches the other's. Its
/// location is the original's folder's, on the original's volume.
pub fn temp_of(file: &Location, kind: WriteKind) -> Location {
    let suffix = match kind {
        WriteKind::Rating => ".rating.pg-write",
        WriteKind::Rotation => ".rotation.pg-write",
    };
    match file.split_last() {
        Some((folder, name)) => folder.child(&name.with_affixes(".", suffix)),
        None => file.clone(),
    }
}

/// Removes the write temp at `temp` (its disk path) once it is no longer wanted. A temp that isn't there is expected (a
/// write that never made one, or one already renamed into place): a trace. One that is there and can't be removed is a
/// failure, since the next write of the file has to clear it.
pub(crate) fn remove_temp_file(temp: &Path) {
    match std::fs::remove_file(temp) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            tracing::trace!(temp = %temp.display(), "writeback.temp_absent");
        }
        Err(e) => pg_platform::diag::failure("temp_not_removed", &format!("{}: {e}", temp.display())),
    }
}

/// Flush a file's content to disk (the file at its disk path).
pub(crate) fn sync(path: &Path) -> std::io::Result<()> {
    std::fs::OpenOptions::new().write(true).open(path)?.sync_all()
}

/// Write `data` into the original, open for the copy, in place (same file, same NTFS identity), and flush it. The
/// handle is closed on return, before anything stats the file.
pub(crate) fn write_into(mut file: File, data: &[u8]) -> Result<()> {
    file.write_all(data).map_err(|e| Error::io("writing the copy", e))?;
    let len = u64::try_from(data.len()).map_err(|_| Error::invalid("the copy is too large for a file"))?;
    file.set_len(len).map_err(|e| Error::io("sizing the copy", e))?;
    file.sync_all().map_err(|e| Error::io("flushing the copy", e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use pg_model::rules::PathRules;

    use super::*;

    #[test]
    fn a_file_changed_since_it_was_read_is_not_copied_into() {
        assert!(unchanged("a.jpg", (10, 100), (10, 100)).is_ok());
        let changed = unchanged("a.jpg", (10, 100), (12, 100)).unwrap_err().to_string();
        assert!(changed.contains("a.jpg changed while its change was being prepared"), "{changed}");
        assert!(unchanged("a.jpg", (10, 100), (10, 101)).is_err(), "a save of the same size");
    }

    #[test]
    fn each_kind_of_write_has_its_own_temp() {
        let file = Location::new(1, PathRules::Windows.parse(r"D:\p\a.jpg").unwrap().parts);
        let rating = temp_of(&file, WriteKind::Rating);
        let turns = temp_of(&file, WriteKind::Rotation);
        let parts = |location: &Location| location.parts().iter().map(|p| p.display().to_string()).collect::<Vec<_>>();
        assert_eq!(parts(&rating), ["p", ".a.jpg.rating.pg-write"]);
        assert_eq!(parts(&turns), ["p", ".a.jpg.rotation.pg-write"]);
        assert_eq!((rating.volume(), turns.volume()), (1, 1), "beside the file, on its volume");
    }

    /// The streamed hash is the whole-file one, and the streamed copy writes the same bytes into an original that was
    /// longer (it is truncated to the temp's length). The bytes span more than one buffer.
    #[test]
    fn a_streamed_copy_and_hash_are_the_whole_file_ones() {
        let dir = pg_testkit::run_folder("scratch_writeback", "streamed-copy").unwrap();
        let temp = dir.join(".a.bin.rating.pg-write");
        let original = dir.join("a.bin");
        let bytes: Vec<u8> = (0..STREAM_BUF + 4321).map(|i| u8::try_from(i % 251).unwrap()).collect();
        std::fs::write(&temp, &bytes).unwrap();
        std::fs::write(&original, vec![7u8; bytes.len() + 100]).unwrap();
        assert_eq!(hash_file(&temp).unwrap(), FileHash::of(&bytes));
        let target = std::fs::OpenOptions::new().write(true).open(&original).unwrap();
        copy_into(&temp, &target).unwrap();
        drop(target);
        assert_eq!(std::fs::read(&original).unwrap(), bytes);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The sniff reads the first [`SNIFF_BYTES`] of a file, not the file: a format is read from its head.
    #[test]
    fn the_sniff_reads_only_the_head_of_a_file() {
        let dir = pg_testkit::run_folder("scratch_writeback", "sniff-head").unwrap();
        let path = dir.join("big.jpg");
        let mut data = vec![0xFF, 0xD8, 0xFF];
        data.resize(3 * STREAM_BUF, 0);
        std::fs::write(&path, &data).unwrap();
        let head = read_head(&path).unwrap();
        assert_eq!(head.len(), SNIFF_BYTES);
        assert_eq!(pg_model::format::Format::sniff(&head), Some(pg_model::format::Format::Jpeg));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The copy and the hash of a 1 GB file: the bytes and the digest are the whole-file ones, and the process's working
    /// set, sampled every 10 ms through both, grows by less than 64 MiB. Ignored: it writes 1 GB of scratch and takes a
    /// while (`cargo test -p pg-writeback -- --ignored a_gigabyte`). The working set is the OS's resident figure, so a
    /// sample is an estimate of the peak, not the peak itself.
    #[test]
    #[ignore = "writes 1 GB of scratch; run with --ignored"]
    fn a_gigabyte_copies_and_hashes_in_a_bounded_working_set() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = pg_testkit::run_folder("scratch_writeback", "gigabyte").unwrap();
        let temp = dir.join(".big.bin.rating.pg-write");
        let original = dir.join("big.bin");
        let gigabyte = usize::GIB;
        {
            let mut out = File::create(&temp).unwrap();
            let chunk: Vec<u8> = (0..STREAM_BUF).map(|i| u8::try_from(i % 253).unwrap()).collect();
            for _ in 0..gigabyte / STREAM_BUF {
                out.write_all(&chunk).unwrap();
            }
        }
        std::fs::write(&original, b"old").unwrap();
        // The whole-file digest, streamed by the test's own hasher, to compare with the writer's.
        let expected = {
            let mut hasher = blake3::Hasher::new();
            let mut input = File::open(&temp).unwrap();
            let mut buf = vec![0u8; STREAM_BUF];
            loop {
                let n = input.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                hasher.write_all(&buf[..n]).unwrap();
            }
            FileHash(*hasher.finalize().as_bytes())
        };
        let before = pg_platform::process::stats().working_set;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_s = stop.clone();
        // The sampler keeps its peak on its own thread, and returns it when it is stopped.
        let sampler = std::thread::spawn(move || {
            let mut peak = 0_u64;
            while !stop_s.load(Ordering::SeqCst) {
                peak = peak.max(pg_platform::process::stats().working_set);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            peak
        });
        let hash = hash_file(&temp).unwrap();
        let target = std::fs::OpenOptions::new().write(true).open(&original).unwrap();
        copy_into(&temp, &target).unwrap();
        drop(target);
        stop.store(true, Ordering::SeqCst);
        let peak = sampler.join().unwrap();
        assert_eq!(hash, expected);
        assert_eq!(std::fs::metadata(&original).unwrap().len(), u64::try_from(gigabyte).unwrap());
        let grew = peak.saturating_sub(before);
        assert!(grew < 64 * u64::MIB, "the working set grew by {grew} bytes");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
