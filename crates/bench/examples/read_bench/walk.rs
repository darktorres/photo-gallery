//! The files a read bench reads: the lines of its `LIST` file, or the folder's files that a filter takes.

use std::io;
use std::path::{Path, PathBuf};

/// The files under `dir` that `wanted` takes, depth first.
fn collect(dir: &Path, wanted: &dyn Fn(&Path) -> bool, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect(&path, wanted, out)?;
        } else if wanted(&path) {
            out.push(path);
        }
    }
    Ok(())
}

/// The files to read, in order: the lines of the `LIST` file as they are, or else the folder's files that `wanted` takes,
/// by name. Every `every`th of them (`every` is at least 1).
pub(crate) fn files(root: &Path, wanted: &dyn Fn(&Path) -> bool, every: usize) -> io::Result<Vec<PathBuf>> {
    let files: Vec<PathBuf> = if let Ok(list) = std::env::var("LIST") {
        std::fs::read_to_string(list)?.lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect()
    } else {
        let mut files = Vec::new();
        collect(root, wanted, &mut files)?;
        files.sort();
        files
    };
    Ok(files.into_iter().step_by(every).collect())
}
