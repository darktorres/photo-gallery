//! Moving a database file aside, replacing it and deleting it, each with its sidecars (`-wal`, `-shm`, `-journal`). The
//! renames never replace a file, except the replacement's rename over the path, which is the one step that changes what
//! the path holds (`pg_platform::file::move_parts` moves the parts, each by `rename_no_replace`).

use std::io;
use std::path::{Path, PathBuf};

use pg_platform::file::beside;

/// A database file's parts, the sidecars first: a `-wal` left beside a main file that moved would be replayed into
/// whatever takes the name next.
const PARTS: [&str; 4] = ["-wal", "-shm", "-journal", ""];

/// A database file's sidecars: [`PARTS`] without the main file.
const SIDECARS: &[&str] = &["-wal", "-shm", "-journal"];

/// Move the database at `path`, with its `-wal`, `-shm` and `-journal` files, aside to the first free name beside it:
/// `<name><mark>`, then `<name><mark>.1`, and so on (a catalog that is replaced, `.replaced`; a thumbnail cache that is
/// damaged, `.bad`). Returns the main file's new path. Nothing is deleted and nothing is overwritten: the user removes
/// the moved files when they are no longer wanted. The sidecars move first, so the main file is never left at `path`
/// without the changes its sidecars held. The parts share one name, so they are found free together; no connection to
/// the database may be open, and the caller holds its [`crate::Lock`] (and its exclusive [`crate::Live`]), so no other process of
/// ours takes a name between the check and the move. Each move never replaces a file all the same
/// (`pg_platform::file::rename_no_replace`): one another program made in between fails the move, and is kept.
pub fn move_aside(path: &Path, mark: &str) -> io::Result<PathBuf> {
    let kept = pg_platform::file::move_aside(path, &PARTS, mark)?;
    tracing::trace!(path = %path.display(), kept = %kept.display(), "database moved aside");
    Ok(kept)
}

/// Replace the database at `path` with the one at `replacement` (a file made beside it, flushed to disk), keeping the old
/// one. `path` holds a database at every point: first the old main file gets a second name, the first free `mark` name
/// beside `path` (as [`move_aside`] names it), by a hard link, or by a flushed copy where the volume has no links
/// (`pg_platform::file::link_or_copy`); then the old sidecars move beside that name; then the replacement is renamed over
/// `path`, and the folder is flushed. Returns the path of the kept old main file. Its sidecars are kept beside it with the
/// same suffixes.
///
/// Until the rename the old file is the one at `path`, so a failure before it puts the sidecars back and removes the
/// second name: `path` is as it was. A failed rename is an error and `path` still holds the old database. The caller has merged
/// the old file's `-wal` into it (so the sidecars it moves hold nothing the file lacks), and holds the exclusive
/// [`crate::Live`] with no connection open. The sidecars are moved, never deleted.
pub fn replace_database(path: &Path, replacement: &Path, mark: &str) -> io::Result<PathBuf> {
    replace_with(path, replacement, mark, |from, to| std::fs::rename(from, to))
}

/// [`replace_database`], with the rename of the replacement over `path` made by `rename` (a test injects a failure).
fn replace_with(
    path: &Path,
    replacement: &Path,
    mark: &str,
    rename: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let name = pg_platform::file::free_mark(path, PARTS.as_slice(), mark)?;
    let kept = beside(path, &name);
    pg_platform::file::link_or_copy(path, &kept)?;
    if let Err(e) = pg_platform::file::move_parts(path, SIDECARS, "", &name) {
        // `move_parts` has put back the sidecars it moved; the second name goes, and `path` is as it was.
        if let Err(cleanup) = std::fs::remove_file(&kept) {
            pg_platform::diag::failure("kept_database_not_removed", &format!("{}: {cleanup}", kept.display()));
        }
        return Err(e);
    }
    if let Err(e) = rename(replacement, path) {
        // The old file is at `path` again once its sidecars are back beside it, and the second name is gone. A sidecar
        // that stays under the kept name is a failure the log must show: `path` then has lost its changes.
        if let Err(restore) = pg_platform::file::move_parts(path, SIDECARS, &name, "") {
            tracing::warn!(
                path = %path.display(),
                error = %restore,
                "database sidecars not put back after a failed replacement"
            );
        }
        if let Err(cleanup) = std::fs::remove_file(&kept) {
            pg_platform::diag::failure("kept_database_not_removed", &format!("{}: {cleanup}", kept.display()));
        }
        return Err(e);
    }
    // The replacement is the catalog now. A folder that can't be flushed does not undo the rename, so its error is not
    // reported as the swap's failure; the old file is kept under `kept` either way.
    let dir = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    if let Err(flush) = pg_platform::file::sync_folder(dir) {
        tracing::warn!(path = %path.display(), error = %flush, "database folder not flushed after its replacement");
    }
    tracing::trace!(path = %path.display(), kept = %kept.display(), "database replaced");
    Ok(kept)
}

/// Delete the database at `path` with its sidecars, the sidecars first: a `-wal` left beside a new file of the name would
/// be replayed into it. A part that isn't there is no error. No connection to the database may be open, and the caller
/// holds its exclusive [`crate::Live`], so no other process has it open.
pub fn remove_database(path: &Path) -> io::Result<()> {
    for part in PARTS {
        let file = beside(path, part);
        match std::fs::remove_file(&file) {
            Ok(()) => tracing::trace!(file = %file.display(), "database part removed"),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                tracing::trace!(file = %file.display(), "database part absent");
            }
            Err(e) => return Err(io::Error::new(e.kind(), format!("can't delete {}: {e}", file.display()))),
        }
    }
    Ok(())
}

/// The files of every database [`move_aside`] moved to a `mark` name beside `path` (`<name><mark>`, `<name><mark>.1`, and so
/// on), each part of it. No other name is among them, whatever it begins with.
pub fn aside_files(path: &Path, mark: &str) -> io::Result<Vec<PathBuf>> {
    let dir = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    let moved = beside(path, mark);
    let Some(moved) = moved.file_name() else { return Ok(Vec::new()) };
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if name.as_encoded_bytes().strip_prefix(moved.as_encoded_bytes()).is_some_and(is_aside_suffix) {
            files.push(entry.path());
        }
    }
    Ok(files)
}

/// Whether `rest` is what follows the mark in a name [`move_aside`] makes: an optional `.<n>`, then one of [`PARTS`].
fn is_aside_suffix(rest: &[u8]) -> bool {
    let rest = match rest.strip_prefix(b".") {
        Some(numbered) => {
            let digits = numbered.iter().take_while(|b| b.is_ascii_digit()).count();
            if digits == 0 {
                return false;
            }
            numbered.get(digits..).unwrap_or_default()
        }
        None => rest,
    };
    PARTS.iter().any(|part| part.as_bytes() == rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every file moved aside under the mark is found, with its sidecars; the database itself, another mark's files and names
    /// that only begin alike are not.
    #[test]
    fn the_files_moved_aside_are_found_and_no_other_name_is() {
        let dir = pg_testkit::run_folder("scratch_dbfile", "dbfile-aside-files").unwrap();
        let path = dir.join("db.sqlite");
        for round in 0..2 {
            std::fs::write(&path, [round]).unwrap();
            std::fs::write(dir.join("db.sqlite-wal"), b"wal").unwrap();
            let kept = move_aside(&path, ".stale").unwrap();
            assert_eq!(kept, dir.join(if round == 0 { "db.sqlite.stale" } else { "db.sqlite.stale.1" }));
        }
        for name in ["db.sqlite", "db.sqlite.bad", "db.sqlite.stale.old", "db.sqlite.stale2"] {
            std::fs::write(dir.join(name), b"another's").unwrap();
        }
        let mut found = aside_files(&path, ".stale").unwrap();
        found.sort();
        let moved = ["db.sqlite.stale", "db.sqlite.stale-wal", "db.sqlite.stale.1", "db.sqlite.stale.1-wal"];
        assert_eq!(found, moved.map(|name| dir.join(name)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The main file and its sidecars move together to the first free name, and nothing already there is overwritten.
    #[test]
    fn moving_aside_takes_the_sidecars_and_never_overwrites() {
        let dir = pg_testkit::run_folder("scratch_dbfile", "dbfile-aside").unwrap();
        let path = dir.join("db.sqlite");
        std::fs::write(&path, b"first").unwrap();
        std::fs::write(dir.join("db.sqlite-wal"), b"first wal").unwrap();
        std::fs::write(dir.join("db.sqlite.bad-shm"), b"in the way").unwrap();
        // `.bad` is taken (one of its parts is there), so `.bad.1` is the first free name.
        let kept = move_aside(&path, ".bad").unwrap();
        assert_eq!(kept, dir.join("db.sqlite.bad.1"));
        assert_eq!(std::fs::read(&kept).unwrap(), b"first");
        assert_eq!(std::fs::read(dir.join("db.sqlite.bad.1-wal")).unwrap(), b"first wal");
        assert_eq!(std::fs::read(dir.join("db.sqlite.bad-shm")).unwrap(), b"in the way");
        assert!(!path.exists() && !dir.join("db.sqlite-wal").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn removing_takes_the_sidecars_and_a_missing_part_is_no_error() {
        let dir = pg_testkit::run_folder("scratch_dbfile", "dbfile-remove").unwrap();
        let path = dir.join("db.sqlite");
        std::fs::write(&path, b"main").unwrap();
        std::fs::write(dir.join("db.sqlite-wal"), b"wal").unwrap();
        remove_database(&path).unwrap();
        assert!(!path.exists() && !dir.join("db.sqlite-wal").exists());
        remove_database(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The replacement takes the name; the old file and its sidecars are kept under the first free name, and an earlier
    /// kept file is left alone.
    #[test]
    fn replacing_keeps_the_old_file_and_its_sidecars_under_a_free_name() {
        let dir = pg_testkit::run_folder("scratch_dbfile", "dbfile-replace").unwrap();
        let path = dir.join("db.sqlite");
        std::fs::write(&path, b"old").unwrap();
        std::fs::write(dir.join("db.sqlite-wal"), b"old wal").unwrap();
        std::fs::write(dir.join("db.sqlite.replaced"), b"earlier").unwrap();
        let replacement = dir.join("db.sqlite.building");
        std::fs::write(&replacement, b"new").unwrap();
        let kept = replace_database(&path, &replacement, ".replaced").unwrap();
        assert_eq!(kept, dir.join("db.sqlite.replaced.1"));
        assert_eq!(std::fs::read(&path).unwrap(), b"new", "the replacement takes the name");
        assert_eq!(std::fs::read(&kept).unwrap(), b"old", "the old file is kept whole");
        assert_eq!(std::fs::read(dir.join("db.sqlite.replaced.1-wal")).unwrap(), b"old wal", "with its sidecar");
        assert_eq!(std::fs::read(dir.join("db.sqlite.replaced")).unwrap(), b"earlier", "an earlier kept file stays");
        assert!(!dir.join("db.sqlite-wal").exists() && !replacement.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A failure at the final rename leaves the old database at the path, with its sidecars back beside it, and no kept
    /// name: the path never holds nothing, so no empty catalog can be made there. The injected rename sees the old file
    /// at the path, with no sidecar beside it, when it fails.
    #[test]
    fn a_failure_at_the_final_rename_leaves_the_old_database_in_place() {
        let dir = pg_testkit::run_folder("scratch_dbfile", "dbfile-replace-fails").unwrap();
        let path = dir.join("db.sqlite");
        std::fs::write(&path, b"old").unwrap();
        std::fs::write(dir.join("db.sqlite-wal"), b"old wal").unwrap();
        let replacement = dir.join("db.sqlite.building");
        std::fs::write(&replacement, b"new").unwrap();
        let injected = |_from: &Path, to: &Path| -> io::Result<()> {
            assert_eq!(std::fs::read(to).unwrap(), b"old", "the path holds the old database at the rename");
            assert!(!dir.join("db.sqlite-wal").exists(), "its sidecar has moved beside the kept name");
            Err(io::Error::other("injected failure at the rename"))
        };
        let error = replace_with(&path, &replacement, ".replaced", injected).unwrap_err();
        assert!(error.to_string().contains("injected"), "{error}");
        assert_eq!(std::fs::read(&path).unwrap(), b"old", "the old database holds the path");
        assert_eq!(std::fs::read(dir.join("db.sqlite-wal")).unwrap(), b"old wal", "its sidecar is back");
        assert!(!dir.join("db.sqlite.replaced").exists(), "the kept name is removed");
        assert!(!dir.join("db.sqlite.replaced-wal").exists(), "the kept sidecar is removed");
        assert!(replacement.exists(), "the replacement is kept for another try");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
