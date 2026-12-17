//! A crop whose copy can't be given its tags (here ExifTool can't run) is a failure, and leaves no untagged copy at its
//! output, nor a temporary beside it; a cut whose tags can't be copied leaves its original as it was. The program that
//! can't run is given to the crop (`save_with`, `cut_with`), so no test reads or sets the environment for it.

#[expect(dead_code, reason = "this file takes only the options from the shared setup, not the scanned folder")]
mod common;
mod crop_setup;

use common::opts;
use crop_setup::{BAR, H, W, with_borders};
use pg_catalog::fixture::state;
use pg_jobs::control::Control;
use pg_model::path::PathArena;
use pg_testkit::files_under;

/// The tests' result: any error of the crates they use.
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The letterboxed picture (the crop tests' size and bars, from `crop_setup`) written as a TIFF.
fn letterboxed_tiff() -> pg_codec::Result<Vec<u8>> {
    pg_codec::fixtures::encode(W, H, &pg_testkit::letterboxed_rgb(W, H, BAR), pg_codec::fixtures::Encoding::Tiff)
}

/// The classes the pass's warn `message` (one a class of failed files) gave.
fn classes_of<'a>(records: &'a [pg_testkit::Captured], message: &str) -> Vec<&'a str> {
    records.iter().filter(|r| r.field("message") == Some(message)).filter_map(|r| r.field("class")).collect()
}

#[test]
fn a_copy_that_cannot_be_tagged_fails_and_leaves_nothing_behind() -> Result<()> {
    let dir = pg_testkit::run_folder_with("scratch_library", "crop-tags", &["images"]).unwrap();
    // A TIFF: the copy has no metadata of its own, so the crop copies the tags with ExifTool.
    std::fs::write(dir.join("images").join("d.tif"), letterboxed_tiff()?).unwrap();

    let c = with_borders(&dir, &[dir.join("images")])?;
    let ctl = Control::new();
    let opts = opts();
    let id = state::file_id(&c, "d.tif").unwrap();

    // ExifTool can't run: the copy is published, then its tags can't be copied into it.
    let missing = dir.join("no-such-exiftool");
    let out = dir.join("out");
    let (stats, records) = pg_testkit::capture(|| {
        pg_crop::save_with(missing.as_os_str(), &c, &common::mounts(), &[id], &out, &opts, &ctl).unwrap()
    });
    assert_eq!((stats.saved, stats.failed), (0, 1), "the copy's tags could not be written: a failure");
    assert_eq!(classes_of(&records, "crop.save.failed"), ["exiftool"], "counted under the step that failed");
    let left = files_under(&out);
    assert!(left.is_empty(), "no untagged copy and no temporary is left: {left:?}");
    Ok(())
}

/// A TIFF cut whose tags can't be copied (ExifTool can't run) fails, and the original is as it was: the bytes, no
/// temporary beside it, and the catalog still has its borders to cut.
#[test]
fn a_cut_that_cannot_be_tagged_leaves_the_original_as_it_was() -> Result<()> {
    let dir = pg_testkit::run_folder_with("scratch_library", "crop-tags-cut", &["images"]).unwrap();
    let images = dir.join("images");
    let path = images.join("d.tif");
    std::fs::write(&path, letterboxed_tiff()?).unwrap();

    let c = with_borders(&dir, std::slice::from_ref(&images))?;
    let ctl = Control::new();
    let opts = opts();
    let id = state::file_id(&c, "d.tif").unwrap();
    let before = std::fs::read(&path).unwrap();

    let missing = dir.join("no-such-exiftool");
    let mounts = common::mounts();
    let (stats, records) = pg_testkit::capture(|| {
        pg_crop::cut_with(missing.as_os_str(), &c, &mounts, &[id], true, &opts, &ctl, &|_| Ok(true)).unwrap()
    });
    assert_eq!((stats.saved, stats.failed), (0, 1), "the tags could not be copied: a failure ({:?})", stats.failures);
    assert_eq!(classes_of(&records, "crop.cut.failed"), ["exiftool"], "counted under the step that failed");
    assert_eq!(std::fs::read(&path).unwrap(), before, "the original is as it was");
    assert_eq!(files_under(&images), vec![path.clone()], "no temporary is left beside it");
    assert!(
        c.crop_source(id, &mut PathArena::default()).unwrap().is_some(),
        "the catalog still has the borders to cut"
    );
    Ok(())
}
