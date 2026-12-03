//! Cropped copies of two library folders that have the same last name: each copy is kept, none overwritten.

#[expect(dead_code, reason = "this file takes only the options and the mounts from the shared setup")]
mod common;
mod crop_setup;

use common::opts;
use crop_setup::{BAR, H, W, with_borders};
use pg_catalog::fixture::state;
use pg_jobs::control::Control;
use pg_model::ids::FileId;
use pg_testkit::files_under;

#[test]
fn library_folders_with_one_name_keep_their_copies_apart() {
    let dir = pg_testkit::run_folder("scratch_library", "crop-roots").unwrap();

    // Two folders, both called "images", with different pictures (the same bars, so both are cut the same way).
    let folders = [dir.join("one").join("images"), dir.join("two").join("images")];
    for (folder, pixel) in folders.iter().zip([[255u8, 0, 0], [0u8, 0, 255]]) {
        std::fs::create_dir_all(folder).unwrap();
        let img = pg_testkit::letterboxed_marked_rgb(W, H, BAR, pixel);
        let png = pg_codec::fixtures::encode(W, H, &img, pg_codec::fixtures::Encoding::Png).unwrap();
        std::fs::write(folder.join("a.png"), png).unwrap();
    }
    let c = with_borders(&dir, &folders).unwrap();
    let ctl = Control::new();
    let opts = opts();

    let ids: Vec<FileId> = state::present_files(&c).unwrap().into_iter().map(|(id, _)| id).collect();
    assert_eq!(ids.len(), 2);

    let out = dir.join("out");
    let s = pg_crop::save(&c, &common::mounts(), &ids, &out, &opts, &ctl).unwrap();
    assert_eq!((s.saved, s.failed), (2, 0), "{:?}", s.failures);
    assert_eq!(files_under(&out).len(), 2, "both copies are kept: {:?}", files_under(&out));
}
