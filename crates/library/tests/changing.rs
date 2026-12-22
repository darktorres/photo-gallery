//! A file that changes while the import reads it: a copy still being written, and a photo turned in the app. What the
//! import read is then no version of the file, or the version before, so it must not stay stored as the file's analysis:
//! the file is due again, and the import that follows stores the file as it is.

mod common;

use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use common::{Result, opts, scanned};
use pg_catalog::fixture::state;
use pg_catalog::queue::WriteEffect;
use pg_catalog::{Catalog, Role};
use pg_jobs::control::Control;
use pg_jobs::pipeline::Options;
use pg_jobs::source::{Access, FileSource, Opened, OsFiles};
use pg_model::bytes::ByteUnits;
use pg_model::turns::Turns;
use pg_platform::native::{NativePath, PATH_RULES};
use pg_testkit::ONE_PASS;

/// What happens to a file once, between its open and its read.
type Act = Box<dyn FnOnce() + Send>;

/// The system's files, with an act done once the first of them is open (its size measured) and before its bytes are read.
struct Meanwhile(Mutex<Option<Act>>);

impl FileSource for Meanwhile {
    fn open(&self, path: &NativePath, access: Access, volume: Option<u64>) -> std::io::Result<Opened> {
        let opened = OsFiles.open(path, access, volume)?;
        let act = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(act) = act {
            act();
        }
        Ok(opened)
    }
}

/// The options of a pass whose first file has `act` done to it while it is read.
fn with(act: impl FnOnce() + Send + 'static) -> Options {
    let mut opts = opts();
    opts.source = Arc::new(Meanwhile(Mutex::new(Some(Box::new(act)))));
    opts
}

/// The import of the library folder, with `opts`.
fn import(c: &mut Catalog, opts: &Options, ctl: &Control) -> Result<pg_import::ImportStats> {
    let roots = common::roots(c);
    Ok(pg_import::import(c, &common::mounts(), opts, &roots, ctl)?)
}

/// The library folder scanned again.
fn rescan(c: &mut Catalog, dir: &Path, ctl: &Control) -> Result<()> {
    let root = common::location(&dir.join("images"))?;
    if !pg_scan::scan(c, &root, &common::mounts(), ctl)?.complete {
        return Err("the rescan was stopped".into());
    }
    Ok(())
}

/// A PNG of `side` pixels a side that doesn't compress: its file is about as long as its pixels.
fn noise(side: u32) -> Result<Vec<u8>> {
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let pixels: Vec<u8> = (0..side * side * 3)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed.to_le_bytes()[7]
        })
        .collect();
    Ok(pg_codec::fixtures::png_rgb(side, side, &pixels)?)
}

/// A copy in two halves, the second written while the import reads the first (section 7). A file read whole is not
/// stored: the bytes are no version of it. The next scan finds the whole file, and the import stores it.
#[test]
fn a_copy_still_being_written_is_not_stored_until_it_is_whole() {
    let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
    let whole = noise(64).unwrap();
    let (first, rest) = whole.split_at(whole.len() / 2);
    let (mut c, ctl, dir) = scanned("copy-halves", |images| Ok(std::fs::write(images.join("a.png"), first)?)).unwrap();
    let (copy, rest) = (dir.join("images").join("a.png"), rest.to_vec());
    let finish_copy = move || {
        std::fs::File::options().append(true).open(&copy).unwrap().write_all(&rest).unwrap();
    };
    let during = import(&mut c, &with(finish_copy), &ctl).unwrap();
    assert_eq!((during.changed, during.files, during.failed), (1, 0, 0), "{during:?}");
    assert!(state::analysis_sizes(&c).unwrap().is_empty(), "no analysis of a part of the file");

    rescan(&mut c, &dir, &ctl).unwrap();
    let after = import(&mut c, &opts(), &ctl).unwrap();
    assert_eq!((after.files, after.failed, after.changed), (1, 0, 0), "{after:?}");
    assert_eq!(state::analysis_sizes(&c).unwrap(), [(64, 64)], "the whole file's");
}

/// The same for a file large enough to be read by its header alone: the copy's length is not checked then (its header is
/// in the first half), and what makes the file right is the next scan, which finds another size and has it analysed again.
#[test]
fn a_large_copy_read_by_its_header_is_analysed_again_once_whole() {
    let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
    let whole = noise(600).unwrap();
    let (first, rest) = whole.split_at(whole.len() / 2);
    assert!(first.len() > 256 * usize::KIB, "{} bytes are read whole", first.len());
    let (mut c, ctl, dir) = scanned("copy-header", |images| Ok(std::fs::write(images.join("a.png"), first)?)).unwrap();
    let (copy, rest) = (dir.join("images").join("a.png"), rest.to_vec());
    let finish_copy = move || {
        std::fs::File::options().append(true).open(&copy).unwrap().write_all(&rest).unwrap();
    };
    let during = import(&mut c, &with(finish_copy), &ctl).unwrap();
    assert_eq!(during.failed, 0, "{during:?}");

    rescan(&mut c, &dir, &ctl).unwrap();
    let after = import(&mut c, &opts(), &ctl).unwrap();
    assert_eq!((after.pending, after.files, after.failed), (1, 1, 0), "the whole file is due: {after:?}");
    assert_eq!(state::analysis_sizes(&c).unwrap(), [(600, 600)]);
}

/// A photo turned in the app while a round imports it (section 8): the analysis made of the photo as it was listed is
/// refused by the writer's guard, the file stays due, and the next import stores it as it is turned. The turn is written
/// as the writer leaves one the file can't hold: kept in the catalog.
#[test]
fn a_photo_turned_while_it_is_imported_is_imported_again_as_turned() {
    let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
    let png = noise(64).unwrap();
    let (mut c, ctl, dir) = scanned("turn-import", |images| Ok(std::fs::write(images.join("a.png"), &png)?)).unwrap();
    let id = state::file_id(&c, "a.png").unwrap();
    let catalog_path = dir.join("catalog.sqlite");
    let turn = move || {
        let c = Catalog::open(&catalog_path, PATH_RULES, Role::Keeper).unwrap();
        // The turn is the file's only queued one, and the writer keeps it in the catalog (no rewrite, so no generations).
        assert_eq!(c.queue_rotation(id, Turns::new(1)).unwrap().0, Turns::new(1), "one quarter turn is queued");
        let job = c.next_write(0).unwrap().expect("the turn is queued");
        assert!(c.write_done(&job, WriteEffect::KeptInCatalog(Turns::new(1))).unwrap().is_none());
    };
    let during = import(&mut c, &with(turn), &ctl).unwrap();
    assert_eq!((during.guard_rejected, during.files, during.failed), (1, 0, 0), "{during:?}");
    assert!(state::analysis_sizes(&c).unwrap().is_empty(), "nothing is stored of the photo before the turn");

    let after = import(&mut c, &opts(), &ctl).unwrap();
    assert_eq!((after.files, after.failed, after.guard_rejected), (1, 0, 0), "due without a scan: {after:?}");
    assert_eq!(state::analysis_rotation(&c, id).unwrap(), Turns::new(1));
}
