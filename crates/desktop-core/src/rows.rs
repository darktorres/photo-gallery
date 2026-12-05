//! Qt's number conventions at the bridges: a row, an item or a choice is an `int`, -1 (any negative) for none; a file id
//! is a `real` (QML holds it exactly to 2^53, where an `int` would truncate it), with 0 for none. The crates below take
//! `Option<usize>` and `FileId`; these convert at the bridge, one each way.
//!
//! This file is the one place the desktop narrows a number to Qt's `int`, and the rule is by kind. A count saturates
//! ([`qt_int`]): a Qt model holds no more rows than an int counts. An index, a row or a code that does not fit is none,
//! -1 ([`to_row`]): a position past an int is no row of any model. A size or a range that must fit exactly is refused
//! ([`qt_int_exact`]). A test refuses any other narrowing.

use pg_model::ids::FileId;

/// The largest whole number a QML `real` holds exactly (2^53): the largest file id that crosses the bridge.
const EXACT_REAL: f64 = 9_007_199_254_740_992.0;

/// A file id as QML gives it, a `real`. `None` for a value that is not a whole number from 1 to 2^53: ids start at 1, so
/// 0 is none (see [`file_real`]), and no other value is a file, so the caller shows nothing for it.
pub fn file_id_of(value: f64) -> Option<FileId> {
    if value.fract() == 0.0 && (1.0..=EXACT_REAL).contains(&value) {
        Some(FileId::new(pg_model::num::f64_to_i64(value)))
    } else {
        None
    }
}

/// A file id as the bridge's `real`: 0 for none, which [`file_id_of`] reads back as none.
pub fn file_real(file: Option<FileId>) -> f64 {
    file.map_or(0.0, |id| pg_model::num::signed(id.get()))
}

/// A row as Qt gives it: `None` for -1 (or any negative).
pub fn row_of(row: i32) -> Option<usize> {
    usize::try_from(row).ok()
}

/// A row, an index or a code as Qt takes it: -1 for none, and -1 too for one that does not fit an int.
pub fn to_row<T: TryInto<i32>>(row: Option<T>) -> i32 {
    row.and_then(|row| row.try_into().ok()).unwrap_or(-1)
}

/// A count, a row or a side in pixels as Qt's int, saturating: a Qt model holds no more rows than an int counts.
pub fn qt_int(n: impl TryInto<i32>) -> i32 {
    n.try_into().unwrap_or(i32::MAX)
}

/// A value that must be Qt's int exactly, or `None` when it is not: for a size or a range the caller refuses rather than
/// clamps (a clamped image or range would be a different one).
pub fn qt_int_exact(n: impl TryInto<i32>) -> Option<i32> {
    n.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    #[test]
    fn a_row_goes_both_ways_and_none_is_minus_one() {
        assert_eq!(row_of(-1), None);
        assert_eq!(row_of(-7), None);
        assert_eq!(row_of(3), Some(3));
        assert_eq!(to_row::<usize>(None), -1);
        assert_eq!(to_row(Some(3usize)), 3);
        assert_eq!(to_row(Some(7u32)), 7);
        assert_eq!(to_row(Some(usize::MAX)), -1, "a position past an int is no row");
    }

    #[test]
    fn a_count_saturates_and_a_negative_stays() {
        assert_eq!(qt_int(12usize), 12);
        assert_eq!(qt_int(usize::MAX), i32::MAX);
        assert_eq!(qt_int(-5i64), -5);
        assert_eq!(qt_int_exact(12usize), Some(12));
        assert_eq!(qt_int_exact(usize::MAX), None, "a size that does not fit is refused, not clamped");
    }

    #[test]
    fn a_file_id_is_a_whole_real_from_one_to_two_to_the_53() {
        assert_eq!(file_id_of(42.0), Some(FileId::new(42)));
        assert_eq!(file_id_of(EXACT_REAL), Some(FileId::new(1 << 53)));
        assert_eq!(file_id_of(0.0), None, "0 is none: ids start at 1");
        assert_eq!(file_id_of(1.5), None);
        assert_eq!(file_id_of(-1.0), None);
        assert_eq!(file_id_of(f64::NAN), None);
        assert_eq!(file_id_of(f64::INFINITY), None);
    }

    #[test]
    fn a_file_id_goes_both_ways_through_its_real() {
        for id in [1, 42, 1 << 40, 1 << 53] {
            assert_eq!(file_id_of(file_real(Some(FileId::new(id)))), Some(FileId::new(id)));
        }
        assert_eq!(file_real(None), 0.0);
        assert_eq!(file_id_of(file_real(None)), None);
    }

    /// Nothing in the desktop's sources narrows to Qt's `int` but this file: a new `i32::try_from` elsewhere is refused.
    /// Each file's code is read up to its test module, which holds the assertions' own narrowing. The desktop's source
    /// folder is the one beside this crate (`crates/desktop-core`), so both are read.
    #[test]
    fn only_rows_narrows_to_qts_int() {
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut dirs = vec![manifest.join("src"), manifest.join("../desktop/src")];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(&dir).expect("the desktop's source folder") {
                let path = entry.expect("a source entry").path();
                if path.is_dir() {
                    dirs.push(path);
                    continue;
                }
                if path.extension().is_none_or(|e| e != "rs") || path.file_name().is_some_and(|n| n == "rows.rs") {
                    continue;
                }
                let source = fs::read_to_string(&path).expect("a readable source file");
                let code = source.split("#[cfg(test)]").next().unwrap_or_default();
                assert!(!code.contains("i32::try_from("), "{}: narrow to Qt's int through rows.rs", path.display());
            }
        }
    }
}
