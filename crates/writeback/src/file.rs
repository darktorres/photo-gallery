//! The file side of a write: the temp beside it, the check that it is as it was read (by its size and mtime,
//! `pg_platform::file::stat`), and the copy into it in place.

use std::fs::File;
use std::io::Write;
use std::path::Path;

use crate::error::{Error, Result};
use pg_model::rules::{Path as RulePath, PathRules};
use pg_model::write::WriteKind;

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

/// Delete the temp files `temps` (under `rules`) of the writes queued for files a scan replaced, by their
/// disk paths: a plain path would miss a temp in a folder whose name ends in a dot, or delete a sibling folder's file of
/// the same name. A temp already gone is no error; the ones that couldn't be deleted, with why.
pub fn discard_temps(rules: PathRules, temps: &[RulePath]) -> Vec<(RulePath, std::io::Error)> {
    let kept: Vec<(RulePath, std::io::Error)> = temps
        .iter()
        .filter_map(|temp| match remove_temp(rules, temp) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Some((temp.clone(), e)),
            _ => None,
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
/// parts are the original's, but the last.
pub fn temp_of(path: &RulePath, kind: WriteKind) -> RulePath {
    let suffix = match kind {
        WriteKind::Rating => ".rating.pg-write",
        WriteKind::Rotation => ".rotation.pg-write",
    };
    let mut temp = path.clone();
    if let Some(name) = temp.parts.pop() {
        temp.parts.push(name.with_affixes(".", suffix));
    }
    temp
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
        let path = PathRules::Windows.parse(r"D:\p\a.jpg").unwrap();
        let rating = temp_of(&path, WriteKind::Rating);
        let turns = temp_of(&path, WriteKind::Rotation);
        assert_eq!(PathRules::Windows.display(&rating), r"D:\p\.a.jpg.rating.pg-write");
        assert_eq!(PathRules::Windows.display(&turns), r"D:\p\.a.jpg.rotation.pg-write");
    }
}
