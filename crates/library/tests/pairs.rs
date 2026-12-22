//! The pairing pass on real files: the import leaves the pictures' pairs owed (`pairs_owed`), the pass makes them,
//! a stop leaves what is owed owed, and a write that fails stores none of its batch, so the next pass makes them all.
//! A pair is made with a partner whose file is away (missing or pending), so it is there when the file is back
//! without a new analysis, however it comes back.

mod common;

use std::path::{Path, PathBuf};
use std::sync::PoisonError;
use std::time::Duration;

use common::{opts, scanned};
use pg_catalog::Catalog;
use pg_catalog::fixture::state;
use pg_catalog::queue::WriteEffect;
use pg_jobs::control::Control;
use pg_model::bytes::ByteUnits;
use pg_model::ids::FileId;
use pg_model::turns::Turns;

use pg_testkit::ONE_PASS;

/// The tests' result: any error of the crates they use, or a check of a helper that did not hold.
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// `Ok` when `holds`, else the error `what`: the checks of the helpers, which return their failures.
fn require(holds: bool, what: &str) -> Result<()> {
    if holds { Ok(()) } else { Err(what.into()) }
}

/// A run folder with `images/a.png` and `images/b.png` (the same textured picture) and `images/c.png` (another one),
/// scanned and imported into a catalog beside them: the catalog, the run's control, and the folder.
fn imported(prefix: &str) -> Result<(Catalog, Control, PathBuf)> {
    let png = pg_codec::fixtures::Encoding::Png;
    let same = pg_codec::fixtures::encode(96, 80, &pg_testkit::textured_rgb(96, 80), png)?;
    let other = pg_codec::fixtures::encode(96, 80, &pg_testkit::other_rgb(96, 80), png)?;
    let (mut c, ctl, dir) = scanned(prefix, |images| {
        std::fs::write(images.join("a.png"), &same)?;
        std::fs::write(images.join("b.png"), &same)?;
        Ok(std::fs::write(images.join("c.png"), &other)?)
    })?;
    let roots = common::roots(&c);
    let imported = pg_import::import(&mut c, &common::mounts(), &opts(), &roots, &ctl)?;
    require(imported.complete, "the import completes")?;
    // The Hashes pass makes the hashes the import leaves owed: the pairs are made from them.
    let hashed = pg_import::hashes::hash(&mut c, &common::mounts(), &opts(), &roots, &|| true, &ctl)?;
    require(hashed.complete, "the hashes pass completes")?;
    Ok((c, ctl, dir))
}

/// A scan of the run folder's `images`, as [`imported`] made it.
fn scan(c: &mut Catalog, dir: &Path, ctl: &Control) -> Result<()> {
    let root = common::location(&dir.join("images"))?;
    // The root is added once: a scan after the first one finds it a root already (`add_root` says false then). Either way
    // it is a root when the scan starts, which is what the check is for.
    let added = c.add_root(&root)?;
    require(added || c.roots()?.iter().any(|known| known.location == root), "the folder is a root")?;
    require(pg_scan::scan(c, &root, &common::mounts(), ctl)?.complete, "the scan completes")
}

/// The catalog of the run folder, opened again by a build of import version `import` (the others this build's).
fn reopened(c: Catalog, dir: &Path, import: i64) -> Result<Catalog> {
    drop(c);
    let versions = pg_catalog::Versions { import, ..pg_library::versions() };
    Ok(Catalog::prepare(&dir.join("catalog.sqlite"), versions, pg_platform::native::PATH_RULES)?)
}

/// `a.png` analysed again (made due, then imported): it owes its pairs, and the ones it had are gone.
fn analysed_again(c: &mut Catalog, ctl: &Control) -> Result<()> {
    analysed_file_again(c, "a.png", ctl)
}

/// The file called `name` analysed again (made due, then imported and hashed).
fn analysed_file_again(c: &mut Catalog, name: &str, ctl: &Control) -> Result<()> {
    let id = state::file_id(c, name)?;
    require(c.mark_pending(&[id])? == 1, "the file was made due")?;
    let roots = common::roots(c);
    let imported = pg_import::import(c, &common::mounts(), &opts(), &roots, ctl)?;
    require(imported.complete, "the import completes")?;
    let hashed = pg_import::hashes::hash(c, &common::mounts(), &opts(), &roots, &|| true, ctl)?;
    require(hashed.complete, "the hashes pass completes")
}

/// Whether the import would analyse the file called `name` now (`files.pending`, of a present file).
fn due(c: &Catalog, name: &str) -> Result<bool> {
    let id = state::file_id(c, name)?;
    Ok(import_now(c)?.iter().any(|i| i.id == id))
}

/// The files the import lists now, read a page at a time through the import cursor (the list the pass reads).
fn import_now(c: &Catalog) -> Result<Vec<pg_catalog::WorkItem>> {
    let roots = common::roots(c);
    let mut cursor = c.import_cursor(&roots)?;
    let mut items = Vec::new();
    while let Some(page) = cursor.take(pg_catalog::PAGE_ROWS)? {
        items.extend(page.items);
    }
    Ok(items)
}

/// Whether the file called `name` is present (not found missing).
fn present(c: &Catalog, name: &str) -> Result<bool> {
    Ok(state::present_files(c)?.iter().any(|(_, n)| n == name))
}

/// `b.png` turned `turns` quarter turns, as the writer leaves a turn the file can't hold: kept in the catalog.
fn turned(c: &Catalog, turns: u8) -> Result<()> {
    let queued = c.queue_rotation(state::file_id(c, "b.png")?, Turns::new(turns))?.0;
    require(queued == Turns::new(turns), "the turn is queued")?;
    let job = c.next_write(0)?.ok_or("b.png's turn is queued")?;
    require(c.write_done(&job, WriteEffect::KeptInCatalog(Turns::new(turns)))?.is_none(), "the turn is kept")
}

/// `b.png`'s file time, set to `mtime`.
fn touched(dir: &Path, mtime: std::time::SystemTime) -> Result<()> {
    Ok(std::fs::File::options().write(true).open(dir.join("images").join("b.png"))?.set_modified(mtime)?)
}

/// What a test does to the catalog of a run folder and the files in it, under the run's control.
type Step<'a> = &'a dyn Fn(Catalog, &Path, &Control) -> Catalog;

/// `a.png` and `b.png` (the same picture) paired; then `away`: `a.png` analysed again (it owes its pairs, and their
/// pair is gone) and `b.png` out of the pass (its file missing or pending) with its analysis kept, and not owing
/// anything; then the pass; then `back`: `b.png` back. A pair is a fact about two stored analyses, so the pass made it
/// with `b.png` away: shown again once `b.png` is back, with nothing owed. Had the pass left `b.png` out, nothing would
/// ever owe the pair again. `back_due` says whether `b.png` is back as it was analysed (nothing to analyse) or as a new
/// content generation (due for the import, its pair shown until then).
fn the_pair_is_made_while_its_partner_is_away(prefix: &str, away: Step, back: Step, back_due: bool) -> Result<()> {
    let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut c, ctl, dir) = imported(prefix)?;
    let made = pg_import::pairs::pair(&mut c, &opts(), &ctl)?;
    require(made.complete, "the pass completes")?;
    let (lo, hi) = the_twins(&c)?;
    let (a, b) = (state::file_id(&c, "a.png")?, state::file_id(&c, "b.png")?);
    require(state::shown_pairs(&c)?.contains(&(lo, hi, 0)), "the pair is shown once made")?;

    let mut c = away(c, &dir, &ctl);
    require(!state::pairs(&c)?.contains(&(lo, hi, 0)), "a.png's new analysis dropped its pairs")?;
    let work = c.pairing_work()?;
    let side = |id| work.ids.iter().position(|&i| i == id).and_then(|i| work.owed.get(i).copied());
    require(side(a) == Some(true), "a.png owes its pairs")?;
    require(side(b) == Some(false), "b.png is a partner, and owes nothing")?;
    let stats = pg_import::pairs::pair(&mut c, &opts(), &ctl)?;
    require(stats.complete, "the pass completes")?;
    require(state::pairs(&c)?.contains(&(lo, hi, 0)), "made with b.png away")?;

    let mut c = back(c, &dir, &ctl);
    require(state::shown_pairs(&c)?.contains(&(lo, hi, 0)), "shown, with b.png back")?;
    let due_now: Vec<FileId> = import_now(&c)?.iter().map(|i| i.id).collect();
    if back_due {
        require(due_now == [b], "b.png is back as a new content generation")?;
    } else {
        require(due_now.is_empty(), "b.png is back as it was analysed")?;
    }
    require(c.owed_pairs()? == 0, "nothing is owed")?;
    let again = pg_import::pairs::pair(&mut c, &opts(), &ctl)?;
    require(again.files == 0, "nothing for a pass to make")
}

/// A volume no scan of the tests sees: the old volume of a file whose volume came back renumbered.
const LOST_VOLUME: i64 = 0x0105_7000;

#[test]
fn a_pair_made_while_its_file_was_missing_is_there_when_a_rescan_finds_it() {
    let outside = |dir: &Path| dir.join("b.png");
    the_pair_is_made_while_its_partner_is_away(
        "away-missing",
        &|mut c, dir, ctl| {
            analysed_again(&mut c, ctl).unwrap();
            std::fs::rename(dir.join("images").join("b.png"), outside(dir)).unwrap();
            scan(&mut c, dir, ctl).unwrap();
            assert!(!present(&c, "b.png").unwrap());
            c
        },
        // The same file under the same identity: the scan's upsert finds the row and marks it present.
        &|mut c, dir, ctl| {
            std::fs::rename(outside(dir), dir.join("images").join("b.png")).unwrap();
            scan(&mut c, dir, ctl).unwrap();
            assert!(present(&c, "b.png").unwrap());
            c
        },
        false,
    )
    .unwrap();
}

#[test]
fn a_pair_made_while_its_volume_was_away_is_there_when_a_rebind_finds_it_by_name() {
    the_pair_is_made_while_its_partner_is_away(
        "away-rebind-name",
        &|mut c, _, ctl| {
            analysed_again(&mut c, ctl).unwrap();
            state::on_lost_volume(&c, state::file_id(&c, "b.png").unwrap(), LOST_VOLUME, "b.png").unwrap();
            c
        },
        // The file under a new identity, in the same folder under the same name: tier 1 rebinds its row.
        &|mut c, dir, ctl| {
            scan(&mut c, dir, ctl).unwrap();
            assert!(present(&c, "b.png").unwrap());
            c
        },
        false,
    )
    .unwrap();
}

#[test]
fn a_pair_made_while_its_volume_was_away_is_there_when_a_rebind_finds_it_by_file_id() {
    the_pair_is_made_while_its_partner_is_away(
        "away-rebind-id",
        &|mut c, _, ctl| {
            analysed_again(&mut c, ctl).unwrap();
            state::on_lost_volume(&c, state::file_id(&c, "b.png").unwrap(), LOST_VOLUME, "lost.png").unwrap();
            c
        },
        // The file under a new identity and another name than its row's: tier 2 rebinds the row by its file ID, on a
        // volume the scan did not see.
        &|mut c, dir, ctl| {
            scan(&mut c, dir, ctl).unwrap();
            assert!(present(&c, "b.png").unwrap());
            c
        },
        false,
    )
    .unwrap();
}

#[test]
fn a_pair_made_while_its_file_was_turned_is_there_when_the_turn_is_undone() {
    the_pair_is_made_while_its_partner_is_away(
        "away-turned",
        &|mut c, _, ctl| {
            analysed_again(&mut c, ctl).unwrap();
            turned(&c, 1).unwrap();
            assert!(due(&c, "b.png").unwrap(), "a turn makes its analysis stale");
            c
        },
        &|c, _, _| {
            turned(&c, 3).unwrap();
            c
        },
        false,
    )
    .unwrap();
}

#[test]
fn a_pair_made_while_its_file_had_another_time_is_there_when_the_time_is_put_back() {
    let mtime = |dir: &Path| std::fs::metadata(dir.join("images").join("b.png")).unwrap().modified().unwrap();
    // The time the file had when it was analysed, kept across the steps.
    let before = std::sync::OnceLock::new();
    the_pair_is_made_while_its_partner_is_away(
        "away-touched",
        &|mut c, dir, ctl| {
            analysed_again(&mut c, ctl).unwrap();
            let was = *before.get_or_init(|| mtime(dir));
            touched(dir, was + Duration::from_secs(3600)).unwrap();
            scan(&mut c, dir, ctl).unwrap();
            assert!(due(&c, "b.png").unwrap(), "another time makes its analysis stale");
            c
        },
        // The time it was analysed at is back, but each change of it was a new content generation: size and mtime
        // alone can't say the content is the one analysed, so the file is analysed again.
        &|mut c, dir, ctl| {
            touched(dir, *before.get().expect("b.png's analysed time was kept")).unwrap();
            scan(&mut c, dir, ctl).unwrap();
            c
        },
        true,
    )
    .unwrap();
}

#[test]
fn a_pair_made_while_another_build_found_its_analysis_stale_is_there_when_the_first_opens_the_catalog() {
    let ours = pg_library::versions().import;
    // An older build's version: the registry starts at 1, so 0 is never a build's own and stands for any older one.
    let older = 0;
    the_pair_is_made_while_its_partner_is_away(
        "away-import-version",
        // b.png analysed by an older build, which opens the catalog last; then this build opens it again, for which
        // that analysis is stale.
        &|mut c, dir, ctl| {
            analysed_again(&mut c, ctl).unwrap();
            state::set_analysis_version(&c, state::file_id(&c, "b.png").unwrap(), older).unwrap();
            let c = reopened(c, dir, ours).unwrap();
            assert!(due(&c, "b.png").unwrap() && !due(&c, "a.png").unwrap());
            c
        },
        // The older build refuses a catalog a later build has marked (its marks are newer than its own): it cannot open
        // it. This build opens it, and analyses b.png again, since the older build's analysis is not this build's.
        &|c, dir, ctl| {
            let older_versions = pg_catalog::Versions { import: older, ..pg_library::versions() };
            assert!(
                Catalog::prepare(&dir.join("catalog.sqlite"), older_versions, pg_platform::native::PATH_RULES).is_err(),
                "an older build refuses a catalog a later build marked"
            );
            let mut c = reopened(c, dir, ours).unwrap();
            analysed_file_again(&mut c, "b.png", ctl).unwrap();
            assert!(pg_import::pairs::pair(&mut c, &opts(), ctl).unwrap().complete);
            c
        },
        false,
    )
    .unwrap();
}

/// The pass's pairs of `a.png` and `b.png` (the same picture), in the order of their ids, as the pass stores them.
fn the_twins(c: &Catalog) -> Result<(i64, i64)> {
    let (a, b) = (state::file_id(c, "a.png")?.get(), state::file_id(c, "b.png")?.get());
    Ok((a.min(b), a.max(b)))
}

#[test]
fn the_import_owes_the_pairs_and_the_pass_makes_them() {
    let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut c, ctl, _dir) = imported("pass").unwrap();
    // Nothing is paired by the import; the pictures owe their pairs.
    assert!(state::pairs(&c).unwrap().is_empty());
    assert!(state::owes_pairs(&c, "a.png").unwrap());
    assert!(state::owes_pairs(&c, "b.png").unwrap());
    assert!(c.owed_pairs().unwrap() >= 2);

    let stats = pg_import::pairs::pair(&mut c, &opts(), &ctl).unwrap();
    assert!(stats.complete);
    let (lo, hi) = the_twins(&c).unwrap();
    assert!(state::pairs(&c).unwrap().contains(&(lo, hi, 0)), "the same picture pairs at distance 0");
    assert!(!state::owes_pairs(&c, "a.png").unwrap());
    assert!(!state::owes_pairs(&c, "b.png").unwrap());
    assert_eq!(c.owed_pairs().unwrap(), 0);

    // Nothing owed: the next pass is one probe, and makes nothing.
    let again = pg_import::pairs::pair(&mut c, &opts(), &ctl).unwrap();
    assert!(again.complete);
    assert_eq!(again.files, 0);
}

#[test]
fn a_stop_before_the_pass_writes_nothing_and_the_pairs_stay_owed() {
    let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut c, ctl, _dir) = imported("stop").unwrap();
    let owed = c.owed_pairs().unwrap();
    ctl.request_stop();
    let stopped = pg_import::pairs::pair(&mut c, &opts(), &ctl).unwrap();
    assert!(!stopped.complete, "a stop is not a complete pass");
    assert!(state::pairs(&c).unwrap().is_empty());
    assert_eq!(c.owed_pairs().unwrap(), owed);
    // The next pass, on a control of its own (a stop is not cleared: the next run has its own), makes them all.
    let next = Control::new();
    let resumed = pg_import::pairs::pair(&mut c, &opts(), &next).unwrap();
    assert!(resumed.complete);
    let (lo, hi) = the_twins(&c).unwrap();
    assert!(state::pairs(&c).unwrap().contains(&(lo, hi, 0)));
    assert_eq!(c.owed_pairs().unwrap(), 0);
}

/// The pass on a slice of one owed picture (a pass of several slices on this small library) makes the pairs one slice
/// makes, and a catalog's page cache is its own again after the pass, which bounded it while it ran.
#[test]
fn slices_of_one_make_the_pairs_one_slice_makes() {
    let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut c, ctl, _dir) = imported("slices").unwrap();
    let whole = pg_import::pairs::pair(&mut c, &opts(), &ctl).unwrap();
    let pairs = state::pairs(&c).unwrap();
    assert!(c.pairs_again().unwrap() > 0, "the pairs are owed again");
    let settings = pg_import::pairs::Settings { slice: 1, ..pg_import::pairs::Settings::default() };
    let sliced = pg_import::pairs::pair_with(&mut c, &opts(), settings, &ctl).unwrap();
    assert!(sliced.complete);
    assert_eq!((sliced.files, sliced.pairs), (whole.files, whole.pairs));
    assert_eq!(state::pairs(&c).unwrap(), pairs);
    assert_eq!(c.owed_pairs().unwrap(), 0);
    assert_eq!(state::cache_size(&c).unwrap(), 8 * u64::MIB, "the catalog's own cache, after the pass");
}

/// The guard's path (every write reads its pictures' analyses, `Settings::guard`, with the hashes it compares taken from
/// the join's store) makes what the unguarded path does, on one slice and on slices of one picture.
#[test]
fn a_guarded_pass_makes_the_pairs_an_unguarded_one_does() {
    let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut c, ctl, _dir) = imported("guarded").unwrap();
    let plain = pg_import::pairs::pair(&mut c, &opts(), &ctl).unwrap();
    assert_eq!(plain.guarded, 0, "nothing changed since the load");
    let pairs = state::pairs(&c).unwrap();
    for slice in [pg_import::pairs::SLICE, 1] {
        assert!(c.pairs_again().unwrap() > 0, "the pairs are owed again");
        let settings = pg_import::pairs::Settings { slice, guard: true, ..pg_import::pairs::Settings::default() };
        let guarded = pg_import::pairs::pair_with(&mut c, &opts(), settings, &ctl).unwrap();
        assert!(guarded.complete);
        assert!(guarded.guarded > 0);
        assert_eq!((guarded.files, guarded.pairs), (plain.files, plain.pairs));
        assert_eq!(state::pairs(&c).unwrap(), pairs);
        assert_eq!(c.owed_pairs().unwrap(), 0);
    }
}

/// A write that fails while the next slice's join runs (slices of one picture, so every write overlaps a join) is the
/// pass's error: the join is stopped and joined, nothing of the batch is stored, and the next pass makes it all.
#[test]
fn a_write_that_fails_while_the_next_join_runs_stops_it_and_is_the_error() {
    let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut c, ctl, _dir) = imported("overlap-fault").unwrap();
    let owed = c.owed_pairs().unwrap();
    assert!(owed >= 2, "a second slice to join while the first is written");
    let settings = pg_import::pairs::Settings { slice: 1, ..pg_import::pairs::Settings::default() };
    state::fail_pair_writes(&c).unwrap();
    assert!(pg_import::pairs::pair_with(&mut c, &opts(), settings, &ctl).is_err());
    assert!(state::pairs(&c).unwrap().is_empty());
    assert_eq!(state::cache_size(&c).unwrap(), 8 * u64::MIB, "the catalog's own cache, after a failed pass");
    state::allow_pair_writes(&c).unwrap();
    let made = pg_import::pairs::pair_with(&mut c, &opts(), settings, &ctl).unwrap();
    assert!(made.complete);
    let (lo, hi) = the_twins(&c).unwrap();
    assert!(state::pairs(&c).unwrap().contains(&(lo, hi, 0)));
    assert_eq!(c.owed_pairs().unwrap(), 0);
}

/// A picture whose stored hashes don't read (a blob of another length) doesn't fail the pass (section 6): the pass makes
/// the other pictures' pairs, counts the row, and has the picture analysed again, with no pair owed until then.
#[test]
fn a_malformed_row_is_counted_and_its_picture_is_analysed_again() {
    let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut c, ctl, _dir) = imported("malformed").unwrap();
    let id = state::file_id(&c, "c.png").unwrap();
    state::malform_hashes(&c, id).unwrap();
    assert!(state::owes_pairs(&c, "c.png").unwrap());
    let stats = pg_import::pairs::pair(&mut c, &opts(), &ctl).unwrap();
    assert!(stats.complete);
    assert_eq!((stats.malformed, stats.repended), (1, 1), "{stats:?}");
    assert!(!state::owes_pairs(&c, "c.png").unwrap(), "it owes nothing until it is analysed again");
    assert!(due(&c, "c.png").unwrap(), "the import analyses it again");
    let (lo, hi) = the_twins(&c).unwrap();
    assert!(state::pairs(&c).unwrap().contains(&(lo, hi, 0)), "the other pictures' pair is made");

    // Analysed again, its hashes read: the next pass pairs it, and counts nothing.
    let roots = common::roots(&c);
    let reimported = pg_import::import(&mut c, &common::mounts(), &opts(), &roots, &ctl).unwrap();
    assert!(reimported.complete, "the import completes");
    let hashed = pg_import::hashes::hash(&mut c, &common::mounts(), &opts(), &roots, &|| true, &ctl).unwrap();
    assert!(hashed.complete, "the hashes pass completes");
    assert!(state::owes_pairs(&c, "c.png").unwrap());
    let next = pg_import::pairs::pair(&mut c, &opts(), &ctl).unwrap();
    assert_eq!((next.complete, next.malformed, next.repended), (true, 0, 0), "{next:?}");
    assert_eq!(c.owed_pairs().unwrap(), 0);
}

#[test]
fn a_batch_that_cannot_be_written_stores_nothing_and_the_next_pass_makes_it_all() {
    let _one = ONE_PASS.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut c, ctl, _dir) = imported("fault").unwrap();
    let owed = c.owed_pairs().unwrap();
    state::fail_pair_writes(&c).unwrap();
    assert!(pg_import::pairs::pair(&mut c, &opts(), &ctl).is_err(), "the write's failure is the pass's");
    // The batch's transaction rolled back: no pair, and every picture still owes its pairs.
    assert!(state::pairs(&c).unwrap().is_empty());
    assert!(state::owes_pairs(&c, "a.png").unwrap());
    assert_eq!(c.owed_pairs().unwrap(), owed);
    state::allow_pair_writes(&c).unwrap();
    let made = pg_import::pairs::pair(&mut c, &opts(), &ctl).unwrap();
    assert!(made.complete);
    let (lo, hi) = the_twins(&c).unwrap();
    assert!(state::pairs(&c).unwrap().contains(&(lo, hi, 0)));
    assert_eq!(c.owed_pairs().unwrap(), 0);
}
