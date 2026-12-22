//! Saving cropped copies of real files: borders found by the import, cut off into copies in the file's own format
//! with the original's modification time; originals untouched; marked files and changed files skipped; a folder
//! whose copies would land in the library refused. And cutting the borders off the originals themselves, in place,
//! once confirmed (`pg_crop::cut`): replaced, kept by NTFS identity, exact (a JPEG is re-encoded at its own quality, a
//! TIFF losslessly), its tags kept (ExifTool), its borders stored as none with no mark, refused without the confirmation,
//! a file another program holds left intact.
//!
//! Files are made in a scratch folder (`PG_TEST_DIR`, or the temp folder's `scratch_rate`), never in a dataset.

#[path = "common/roots_location.rs"]
mod common;
mod crop_setup;

use std::path::{Path, PathBuf};

use common::opts;
use crop_setup::{BAR, H, W, with_borders};
use pg_catalog::Catalog;
use pg_catalog::fixture::state;
use pg_codec::decode::{Decoder, MinSize};
use pg_codec::fixtures::Encoding;
use pg_jobs::control::Control;
use pg_model::format::Format;
use pg_model::ids::FileId;
use pg_model::path::PathArena;
use pg_model::query::{Query, Sort};
use pg_model::turns::Turns;
use pg_platform::mounts::MountTable;

/// The tests' result: any error of the crates they use.
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn make_files(dir: &Path) -> Result<Vec<String>> {
    // Photo-like content between two black bars, as the detector's own tests have it.
    let img = pg_testkit::letterboxed_rgb(W, H, BAR);
    let mut out = Vec::new();
    for (name, encoding) in [
        ("a.jpg", Encoding::Jpeg),
        ("b.png", Encoding::Png),
        ("c.webp", Encoding::WebP),
        ("d.tif", Encoding::Tiff),
        ("sub/e.bmp", Encoding::Bmp),
    ] {
        let bytes = pg_codec::fixtures::encode(W, H, &img, encoding)?;
        let path = dir.join("images").join(name);
        std::fs::write(&path, &bytes)?;
        out.push(path.to_string_lossy().into_owned());
    }
    Ok(out)
}

fn ids(c: &Catalog) -> Result<Vec<(i64, String)>> {
    Ok(state::present_files(c)?.into_iter().map(|(id, name)| (id.get(), name)).collect())
}

/// The copies' folder for the library folder `root`, as `pg_crop::save` puts them: under `out`, a part that names the
/// root's volume (its label when no other mounted volume has it, else its serial in hex), then the root's place. The
/// library folder is taken as the catalog holds it (its canonical spelling), which is what the copies are written under.
fn place_in(out: &Path, root: &pg_model::location::Location) -> PathBuf {
    let mounts = common::mounts();
    let label = mounts.mount_of(root.volume()).map(|m| m.label.clone()).unwrap_or_default();
    let shared = mounts.mounts().iter().filter(|m| m.label.eq_ignore_ascii_case(&label)).count() > 1;
    let mut place = out.to_path_buf();
    if label.is_empty() || shared {
        place.push(format!("{:016X}", root.volume()));
    } else {
        place.push(label);
    }
    for part in root.parts() {
        place.push(pg_platform::names::os_name(part));
    }
    place
}

#[test]
fn cropped_copies_cut_the_borders_and_leave_the_originals() {
    // The TIFF's metadata is copied with it.
    if !pg_testkit::require_exiftool() {
        return;
    }
    let dir = pg_testkit::run_folder_with("scratch_library", "crop", &["images/sub"]).unwrap();
    let files = make_files(&dir).unwrap();
    let mut c =
        Catalog::prepare(&dir.join("catalog.sqlite"), pg_library::versions(), pg_platform::native::PATH_RULES).unwrap();
    let ctl = Control::new();
    let root = common::location(&dir.join("images")).unwrap();
    assert!(c.add_root(&root).unwrap(), "the images folder is added to a new catalog");
    assert!(pg_scan::scan(&mut c, &root, &common::mounts(), &ctl).unwrap().complete, "the scan completes");
    let opts = opts();
    let roots = common::roots(&c);
    let imported = pg_import::import(&mut c, &common::mounts(), &opts, &roots, &ctl).unwrap();
    assert!(imported.complete, "the import completes");
    for (id, _) in ids(&c).unwrap() {
        assert!(
            c.crop_source(FileId::new(id), &mut PathArena::default()).unwrap().is_none(),
            "the import doesn't look for borders"
        );
    }
    let found = pg_borders::find(&mut c, &common::mounts(), &opts, &roots, &ctl).unwrap();
    assert!(found.complete, "the borders pass completes");
    let files_ids = ids(&c).unwrap();
    assert_eq!(files_ids.len(), files.len());
    // The bars, and the safety margin past the seam.
    let mut cuts = std::collections::BTreeMap::new();
    for (id, name) in &files_ids {
        let source = c
            .crop_source(FileId::new(*id), &mut PathArena::default())
            .unwrap()
            .unwrap_or_else(|| panic!("{name}: no borders found"));
        let [l, t, r, b] = source.cut;
        assert!(
            l == 0 && r == 0 && (BAR..BAR + 3).contains(&t) && (BAR..BAR + 3).contains(&b),
            "{name}: {:?}",
            source.cut
        );
        assert!(cuts.insert(name.clone(), source.cut).is_none(), "{name} is listed once");
    }
    let originals: Vec<Vec<u8>> = files.iter().map(|p| std::fs::read(p).unwrap()).collect();
    let all: Vec<FileId> = files_ids.iter().map(|(id, _)| FileId::new(*id)).collect();

    // Into the library: refused, nothing written.
    assert!(
        pg_crop::save(&c, &common::mounts(), &all, &dir.join("images"), &opts, &ctl).is_err(),
        "copies into the library were not refused: folder {:?}, the library's root {:?}, the catalog's roots {:?}",
        dir.join("images"),
        root,
        c.roots().unwrap()
    );
    // Copies go into a folder named by their library folder's whole path, so saving into the parent doesn't reach the
    // library any more; a folder inside a library folder still does.
    assert!(
        pg_crop::save(&c, &common::mounts(), &all, &dir.join("images").join("sub"), &opts, &ctl).is_err(),
        "copies into the library"
    );

    // One marked as not a border, one changed since: both skipped.
    let id_of = |name: &str| files_ids.iter().find(|(_, n)| n == name).unwrap().0;
    c.set_border_mark(FileId::new(id_of("b.png")), true).unwrap();
    let webp = &files[2];
    let mut changed = std::fs::read(webp).unwrap();
    changed.extend_from_slice(b"\0\0");
    std::fs::write(webp, &changed).unwrap();

    let out = dir.join("out");
    // The copies of the library folder `images`: under the copies' folder, in the library folder's place.
    let copies = place_in(&out, &root);
    let s = pg_crop::save(&c, &common::mounts(), &all, &out, &opts, &ctl).unwrap();
    // The marked one is skipped (nothing to crop); the changed one is counted as changed, not as nothing to crop (UI-128).
    assert_eq!((s.saved, s.skipped, s.changed, s.failed), (3, 1, 1, 0), "{:?}", s.failures);
    assert!(s.remaining.is_empty());
    for (i, path) in files.iter().enumerate() {
        if i != 2 {
            assert_eq!(&std::fs::read(path).unwrap(), &originals[i], "{path} changed");
        }
    }
    // The catalog keeps a file's name without its folder, so the cuts are keyed by the name alone.
    for name in ["a.jpg", "d.tif", "sub/e.bmp"] {
        let relative = Path::new(name);
        let key = relative.file_name().unwrap().to_string_lossy().into_owned();
        let copy = copies.join(relative);
        let bytes = std::fs::read(&copy).unwrap_or_else(|e| panic!("{}: {e}", copy.display()));
        let d = pg_render::display::decode(&mut Decoder::new().unwrap(), &bytes, MinSize::Full, Turns::NONE).unwrap();
        // JPEG: the top cut moves inward to the 8 or 16 px grid, the bottom is exact.
        let [_, top, _, bottom] = cuts[&key];
        assert_eq!(u32::try_from(d.image.width).unwrap(), W, "{name}");
        let cut_top = H - bottom - u32::try_from(d.image.height).unwrap();
        if name == "a.jpg" {
            assert!(
                cut_top >= top && cut_top - top < 16 && cut_top.is_multiple_of(8),
                "{name}: top {top} cut at {cut_top}"
            );
        } else {
            assert_eq!(cut_top, top, "{name}");
        }
        let original = dir.join("images").join(name);
        assert_eq!(
            std::fs::metadata(&copy).unwrap().modified().unwrap(),
            std::fs::metadata(&original).unwrap().modified().unwrap(),
            "{name}: the copy keeps the original's time"
        );
        assert_eq!(Format::sniff(&bytes), Format::sniff(&std::fs::read(&original).unwrap()));
    }
    assert!(!copies.join("b.png").exists() && !copies.join("c.webp").exists());
}

/// A cut of originals on a drive that isn't connected writes nothing, and counts them `offline`: they had borders to
/// cut, so they are not "skipped", and they are not missing (their drive may come back).
#[test]
fn a_cut_of_originals_on_an_offline_drive_counts_them_offline() {
    if !pg_testkit::require_exiftool() {
        return;
    }
    let dir = pg_testkit::run_folder_with("scratch_library", "cut-offline", &["images/sub"]).unwrap();
    let files = make_files(&dir).unwrap();
    let (c, found) = library_with_borders(&dir).unwrap();
    let all: Vec<FileId> = found.iter().map(|(id, _)| FileId::new(*id)).collect();
    let originals: Vec<Vec<u8>> = files.iter().map(std::fs::read).collect::<std::io::Result<_>>().unwrap();
    let none = MountTable::empty(common::mounts().path_rules());
    let s = pg_crop::cut(&c, &none, &all, true, &opts(), &Control::new(), &|_: FileId| Ok(true)).unwrap();
    assert_eq!((s.saved, s.skipped, s.offline, s.failed), (0, 0, all.len(), 0), "{:?}", s.failures);
    for (path, original) in files.iter().zip(&originals) {
        assert_eq!(
            &std::fs::read(path).unwrap(),
            original,
            "{path}: an original on an offline drive is left as it was"
        );
    }
}

/// A save of files on a drive that isn't connected copies nothing, and counts them `offline`, not `missing`.
#[test]
fn a_save_of_files_on_an_offline_drive_copies_nothing_and_counts_them_offline() {
    if !pg_testkit::require_exiftool() {
        return;
    }
    let dir = pg_testkit::run_folder_with("scratch_library", "save-offline", &["images/sub"]).unwrap();
    assert_eq!(make_files(&dir).unwrap().len(), 5, "the five pictures are made");
    let (c, found) = library_with_borders(&dir).unwrap();
    let all: Vec<FileId> = found.iter().map(|(id, _)| FileId::new(*id)).collect();
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let none = MountTable::empty(common::mounts().path_rules());
    let s = pg_crop::save(&c, &none, &all, &out, &opts(), &Control::new()).unwrap();
    assert_eq!((s.saved, s.skipped, s.missing, s.offline), (0, 0, 0, all.len()), "{:?}", s.failures);
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0, "no copy is made from an offline drive");
}

/// The files of `make_files`' library folder, scanned, imported and looked at for borders: the catalog, and the files'
/// ids and names as the catalog has them.
fn library_with_borders(dir: &Path) -> Result<(Catalog, Vec<(i64, String)>)> {
    let c = with_borders(dir, &[dir.join("images")])?;
    let found = ids(&c)?;
    Ok((c, found))
}

/// Write the ImageDescription `value` into `path`, with ExifTool.
fn tag(path: &Path, value: &str) -> Result<()> {
    let out = std::process::Command::new(pg_env::exiftool_program())
        .arg("-overwrite_original")
        .arg(format!("-ImageDescription={value}"))
        .arg(path)
        .output()?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into_owned().into());
    }
    Ok(())
}

/// The ImageDescription ExifTool reads from `path`.
fn description(path: &Path) -> Result<String> {
    let out =
        std::process::Command::new(pg_env::exiftool_program()).args(["-s3", "-ImageDescription"]).arg(path).output()?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Cut off the originals once confirmed: each one is replaced by its cut (the same file, in its place), TIFF included,
/// and exact: the JPEG's top is cut where the borders are, not on a grid. The tags the JPEG and the TIFF carry survive
/// the cut. The catalog stores each cut file's borders as none, with no mark, so the next scan sees no change, no missing
/// file and no replacement (the file kept its identity); and the next import and border pass, which look at the cut
/// files, find no border.
#[test]
fn cut_originals_lose_their_borders_and_are_replaced_in_place() {
    if !pg_testkit::require_exiftool() {
        return;
    }
    let dir = pg_testkit::run_folder_with("scratch_library", "cut", &["images/sub"]).unwrap();
    let files = make_files(&dir).unwrap();
    tag(&dir.join("images").join("a.jpg"), "pg cut test").unwrap();
    tag(&dir.join("images").join("d.tif"), "pg cut test").unwrap();
    let (mut c, found) = library_with_borders(&dir).unwrap();
    let ctl = Control::new();
    let opts = opts();
    let root = common::location(&dir.join("images")).unwrap();
    let all: Vec<FileId> = found.iter().map(|(id, _)| FileId::new(*id)).collect();
    let originals: Vec<Vec<u8>> = files.iter().map(std::fs::read).collect::<std::io::Result<_>>().unwrap();
    let mut cuts = std::collections::BTreeMap::new();
    for (id, name) in &found {
        if let Some(source) = c.crop_source(FileId::new(*id), &mut PathArena::default()).unwrap() {
            assert!(cuts.insert(name.clone(), source.cut).is_none(), "{name} is listed once");
        }
    }

    let s = pg_crop::cut(&c, &common::mounts(), &all, true, &opts, &ctl, &|_| Ok(true)).unwrap();
    assert_eq!((s.saved, s.skipped, s.failed), (5, 0, 0), "{:?}", s.failures);
    assert_eq!(s.cut.len(), 5);
    assert!(s.remaining.is_empty());

    for (i, path) in files.iter().enumerate() {
        let bytes = std::fs::read(path).unwrap();
        let name = Path::new(path).file_name().unwrap().to_string_lossy().into_owned();
        assert_ne!(bytes, originals[i], "{name}: not replaced");
        let d = pg_render::display::decode(&mut Decoder::new().unwrap(), &bytes, MinSize::Full, Turns::NONE).unwrap();
        // The same frame as the copy keeps: the width is the stored one, and the cut heights add up. Exact: the top
        // is cut where the borders are, for the JPEG too.
        let [_, top, _, bottom] = cuts[&name];
        assert_eq!(u32::try_from(d.image.width).unwrap(), W, "{name}");
        let cut_top = H - bottom - u32::try_from(d.image.height).unwrap();
        assert_eq!(cut_top, top, "{name}: the cut is exact");
        assert_eq!(Format::sniff(&bytes), Format::sniff(&originals[i]), "{name}: the format stays");
    }
    assert_eq!(description(&dir.join("images").join("a.jpg")).unwrap(), "pg cut test", "the JPEG keeps its tag");
    assert_eq!(description(&dir.join("images").join("d.tif")).unwrap(), "pg cut test", "the TIFF keeps its tag");

    // Stored as none, with no mark: nothing to cut, no sides, and no review mark (the grid's borders are None).
    let all_entries = |c: &Catalog, q: Query| -> Vec<pg_model::grid::Entry> {
        c.list_grid(&pg_model::rules::Merged::default(), true, &q, Sort::default()).unwrap()
    };
    for (id, name) in &found {
        assert!(c.crop_source(FileId::new(*id), &mut PathArena::default()).unwrap().is_none(), "{name}: still to cut");
        assert!(c.border_sides(FileId::new(*id)).unwrap().is_empty(), "{name}: sides stored");
    }
    let shown = all_entries(&c, Query::default());
    assert_eq!(shown.len(), 5);
    assert!(shown.iter().all(|e| e.borders == pg_model::grid::Borders::None), "stored as none, not marked");
    assert!(all_entries(&c, Query { border_marked: Some(true), ..Query::default() }).is_empty(), "no mark");

    // The next scan sees them as they are: unchanged, not missing, not replaced.
    assert!(!c.add_root(&root).unwrap(), "the setup added this root already, so it is not added again");
    let s = pg_scan::scan(&mut c, &root, &common::mounts(), &ctl).unwrap();
    assert_eq!((s.changed, s.missing, s.pairing.replaced), (0, 0, 0));

    // The next import analyzes the cut files, and the border pass looks at them: it finds no border in any.
    let roots = common::roots(&c);
    let imported = pg_import::import(&mut c, &common::mounts(), &opts, &roots, &ctl).unwrap();
    assert!(imported.complete, "the import completes");
    let looked = pg_borders::find(&mut c, &common::mounts(), &opts, &roots, &ctl).unwrap();
    assert!(looked.complete, "the border pass completes");
    for (id, name) in &found {
        assert!(c.border_sides(FileId::new(*id)).unwrap().is_empty(), "{name}: a border found in the cut");
        assert!(c.crop_source(FileId::new(*id), &mut PathArena::default()).unwrap().is_none(), "{name}: cut again");
    }
}

/// A stop asked while the first original is about to be written (in `present`, which the pass asks before each one) ends
/// the pass with every original it rewrote recorded as cut: the in-flight writes are not lost, the files not started are
/// `remaining`, and no file is both.
#[test]
fn a_stop_during_a_cut_records_every_original_it_rewrote() {
    if !pg_testkit::require_exiftool() {
        return;
    }
    let dir = pg_testkit::run_folder_with("scratch_library", "cut-stop", &["images/sub"]).unwrap();
    let files = make_files(&dir).unwrap();
    let (c, found) = library_with_borders(&dir).unwrap();
    let ctl = Control::new();
    let opts = opts();
    let all: Vec<FileId> = found.iter().map(|(id, _)| FileId::new(*id)).collect();
    let originals: Vec<Vec<u8>> = files.iter().map(std::fs::read).collect::<std::io::Result<_>>().unwrap();

    let asked = std::sync::atomic::AtomicBool::new(false);
    let present = |_: FileId| -> pg_catalog::Result<bool> {
        if !asked.swap(true, std::sync::atomic::Ordering::SeqCst) {
            ctl.request_stop();
        }
        Ok(true)
    };
    let s = pg_crop::cut(&c, &common::mounts(), &all, true, &opts, &ctl, &present).unwrap();

    let rewritten: Vec<&(i64, String)> = found
        .iter()
        .filter(|(_, name)| {
            let i = files
                .iter()
                .position(|p| Path::new(p).file_name().unwrap().to_string_lossy().into_owned() == *name)
                .unwrap();
            std::fs::read(&files[i]).unwrap() != originals[i]
        })
        .collect();
    assert!(!rewritten.is_empty(), "the first original was written past the stop");
    for (id, name) in rewritten {
        assert!(s.cut.contains(&FileId::new(*id)), "{name}: rewritten, but not recorded as cut");
        assert!(c.crop_source(FileId::new(*id), &mut PathArena::default()).unwrap().is_none(), "{name}: still to cut");
    }
    assert_eq!(s.cut.len(), s.saved, "every saved original is recorded");
    assert!(s.remaining.iter().all(|id| !s.cut.contains(id)), "no file is both cut and remaining");
    assert_eq!(s.saved + s.skipped + s.failed + s.remaining.len(), all.len(), "every file is accounted for");
}

/// A file a folder's removal takes away while the pass runs is not written: the pass counts it as skipped, its original
/// is left as it was, and the others are cut.
#[test]
fn a_file_removed_before_its_cut_is_not_written() {
    if !pg_testkit::require_exiftool() {
        return;
    }
    let dir = pg_testkit::run_folder_with("scratch_library", "cut-removed", &["images/sub"]).unwrap();
    let files = make_files(&dir).unwrap();
    let (c, found) = library_with_borders(&dir).unwrap();
    let ctl = Control::new();
    let opts = opts();
    let all: Vec<FileId> = found.iter().map(|(id, _)| FileId::new(*id)).collect();
    let (gone_id, gone_name) = found[0].clone();
    let originals: Vec<Vec<u8>> = files.iter().map(std::fs::read).collect::<std::io::Result<_>>().unwrap();

    let present = |id: FileId| -> pg_catalog::Result<bool> { Ok(id.get() != gone_id) };
    let s = pg_crop::cut(&c, &common::mounts(), &all, true, &opts, &ctl, &present).unwrap();
    assert_eq!((s.saved, s.skipped, s.failed), (all.len() - 1, 1, 0), "{:?}", s.failures);
    for (path, original) in files.iter().zip(&originals) {
        let name = Path::new(path).file_name().unwrap().to_string_lossy().into_owned();
        let unchanged = std::fs::read(path).unwrap() == *original;
        assert_eq!(unchanged, name == gone_name, "{name}: the removed file is left as it was, the others are cut");
    }
}

/// A presence check that fails fails its file, and nothing is written for it: the pass counts it as failed, its original
/// is left as it was and is not in the cut list (no replace was attempted), and the others are cut.
#[test]
fn a_failed_presence_check_fails_its_file_and_writes_nothing() {
    if !pg_testkit::require_exiftool() {
        return;
    }
    let dir = pg_testkit::run_folder_with("scratch_library", "cut-check-fails", &["images/sub"]).unwrap();
    let files = make_files(&dir).unwrap();
    let (c, found) = library_with_borders(&dir).unwrap();
    let ctl = Control::new();
    let opts = opts();
    let all: Vec<FileId> = found.iter().map(|(id, _)| FileId::new(*id)).collect();
    let (failing_id, failing_name) = found[0].clone();
    let originals: Vec<Vec<u8>> = files.iter().map(std::fs::read).collect::<std::io::Result<_>>().unwrap();

    let check = |id: FileId| -> pg_catalog::Result<bool> {
        if id.get() == failing_id {
            return Err(pg_catalog::Error::Io(std::io::Error::other("the presence check failed")));
        }
        Ok(true)
    };
    let s = pg_crop::cut(&c, &common::mounts(), &all, true, &opts, &ctl, &check).unwrap();
    assert_eq!((s.saved, s.skipped, s.failed), (all.len() - 1, 0, 1), "{:?}", s.failures);
    assert!(!s.cut.contains(&FileId::new(failing_id)), "no replace was attempted, so nothing is forgotten for it");
    assert!(s.remaining.is_empty(), "the failed file is not left to do");
    for (path, original) in files.iter().zip(&originals) {
        let name = Path::new(path).file_name().unwrap().to_string_lossy().into_owned();
        let unchanged = std::fs::read(path).unwrap() == *original;
        assert_eq!(unchanged, name == failing_name, "{name}: only the file whose check failed is left as it was");
    }
}

/// Refused without the user's confirmation: nothing is written, and the catalog still has the borders to cut.
#[test]
fn an_unconfirmed_cut_writes_nothing() {
    let dir = pg_testkit::run_folder_with("scratch_library", "cut-unconfirmed", &["images/sub"]).unwrap();
    let files = make_files(&dir).unwrap();
    let (c, found) = library_with_borders(&dir).unwrap();
    let ctl = Control::new();
    let opts = opts();
    let all: Vec<FileId> = found.iter().map(|(id, _)| FileId::new(*id)).collect();
    let originals: Vec<Vec<u8>> = files.iter().map(std::fs::read).collect::<std::io::Result<_>>().unwrap();

    assert!(
        pg_crop::cut(&c, &common::mounts(), &all, false, &opts, &ctl, &|_| Ok(true)).is_err(),
        "a cut without the confirmation was not refused"
    );
    for (path, original) in files.iter().zip(&originals) {
        assert_eq!(&std::fs::read(path).unwrap(), original, "{path} changed");
    }
    let a = found.iter().find(|(_, n)| n == "a.jpg").expect("a.jpg is in the library").0;
    assert!(c.crop_source(FileId::new(a), &mut PathArena::default()).unwrap().is_some());
    assert!(!dir.join("images").join(".a.jpg.cut.pg-write").exists());
}

/// A TIFF is cut in place like the others: re-encoded losslessly without its metadata, which ExifTool copies over before
/// the original is replaced, so its tag is still there. Its cut is exact, and it is still a TIFF.
#[test]
fn a_tiff_is_cut_and_keeps_its_metadata() {
    if !pg_testkit::require_exiftool() {
        return;
    }
    let dir = pg_testkit::run_folder_with("scratch_library", "cut-tiff", &["images/sub"]).unwrap();
    let files = make_files(&dir).unwrap();
    tag(Path::new(&files[3]), "pg tiff tag").unwrap();
    let (c, found) = library_with_borders(&dir).unwrap();
    let ctl = Control::new();
    let opts = opts();
    let tiff = found.iter().find(|(_, n)| n == "d.tif").expect("d.tif is in the library").0;
    let [_, top, _, bottom] =
        c.crop_source(FileId::new(tiff), &mut PathArena::default()).unwrap().expect("d.tif has borders to cut").cut;
    let before = std::fs::read(&files[3]).unwrap();

    let s = pg_crop::cut(&c, &common::mounts(), &[FileId::new(tiff)], true, &opts, &ctl, &|_| Ok(true)).unwrap();
    assert_eq!((s.saved, s.failed), (1, 0), "{:?}", s.failures);
    assert_eq!(s.cut, [FileId::new(tiff)]);
    let bytes = std::fs::read(&files[3]).unwrap();
    assert_ne!(bytes, before);
    assert_eq!(Format::sniff(&bytes), Some(Format::Tiff));
    let d = pg_render::display::decode(&mut Decoder::new().unwrap(), &bytes, MinSize::Full, Turns::NONE).unwrap();
    assert_eq!(
        (u32::try_from(d.image.width).unwrap(), H - bottom - u32::try_from(d.image.height).unwrap()),
        (W, top),
        "exact"
    );
    assert_eq!(description(Path::new(&files[3])).unwrap(), "pg tiff tag", "the metadata is copied over");
    assert!(
        std::fs::read_dir(dir.join("images"))
            .unwrap()
            .flatten()
            .all(|e| !e.file_name().to_string_lossy().contains("cut")),
        "no temporary is left beside the original"
    );
}

/// A failure before the copy into the original leaves the original as it was, and the temp is gone. Another program holds
/// `a.jpg` open, sharing it with readers only, so the cut can't open it for writing: that file fails, and the others are
/// cut.
#[cfg(windows)]
#[test]
fn a_failure_mid_write_leaves_the_original_intact_and_the_rest_go_on() {
    use std::os::windows::fs::OpenOptionsExt;
    if !pg_testkit::require_exiftool() {
        return;
    }
    let dir = pg_testkit::run_folder_with("scratch_library", "cut-held", &["images/sub"]).unwrap();
    let files = make_files(&dir).unwrap();
    let (c, found) = library_with_borders(&dir).unwrap();
    let ctl = Control::new();
    let opts = opts();
    let all: Vec<FileId> = found.iter().map(|(id, _)| FileId::new(*id)).collect();
    let originals: Vec<Vec<u8>> = files.iter().map(std::fs::read).collect::<std::io::Result<_>>().unwrap();

    // FILE_SHARE_READ only: no other handle may write the file while this one is open.
    let holder = std::fs::OpenOptions::new().read(true).share_mode(0x1).open(&files[0]).unwrap();
    let s = pg_crop::cut(&c, &common::mounts(), &all, true, &opts, &ctl, &|_| Ok(true)).unwrap();
    drop(holder);

    assert_eq!((s.saved, s.failed), (4, 1), "{:?}", s.failures);
    let shown = pg_model::location::ShowLocation::show(&*common::mounts(), &s.failures[0].path);
    assert!(shown.ends_with("a.jpg"), "{:?}", s.failures);
    assert_eq!(std::fs::read(&files[0]).unwrap(), originals[0], "the held original is intact");
    assert!(!dir.join("images").join(".a.jpg.cut.pg-write").exists(), "the temp is removed");
    assert_ne!(std::fs::read(&files[1]).unwrap(), originals[1], "the rest are cut");
}

/// A cut of originals in the run's log (section 3.7 of the import tracing plan): the pass's thread is covered by its
/// steps (the plan, the pipeline's), its flows balance (every file asked for is done, left, failed, or not planned), and
/// it ends with its `crop.finished` record.
#[test]
fn a_cut_is_covered_by_its_steps_and_its_flows_balance() {
    if !pg_testkit::require_exiftool() {
        return;
    }
    let dir = pg_testkit::run_folder_with("scratch_library", "cut-coverage", &["images/sub"]).unwrap();
    assert_eq!(make_files(&dir).unwrap().len(), 5, "the five pictures are made");
    let (c, found) = library_with_borders(&dir).unwrap();
    let all: Vec<FileId> = found.iter().map(|(id, _)| FileId::new(*id)).collect();
    let (cut, records) = pg_testkit::capture_records(|| {
        pg_crop::cut(&c, &common::mounts(), &all, true, &opts(), &Control::new(), &|_: FileId| Ok(true))
    });
    let s = cut.unwrap();
    assert_eq!((s.saved, s.failed), (all.len(), 0), "{:?}", s.failures);
    pg_testkit::assert_coverage(&records, "pass.cut", 0.8);
    let text: Vec<String> = records.iter().map(ToString::to_string).collect();
    assert!(!text.iter().any(|r| r.contains("flow imbalance")), "the cut's flows balance");
    assert!(text.iter().any(|r| r.contains("crop.finished")), "the cut says what it did");
    assert!(text.iter().any(|r| r.contains("crop.exiftool.copy") || r.contains("crop.cut")), "its steps are tallied");
}
