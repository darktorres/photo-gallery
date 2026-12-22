//! The images the front end shows: thumbnails, placeholders, and the original as the viewer asks for it. Each image is made
//! from one consistent view of its file, never a mix: a thumbnail the cache keeps for the file as its key names it is
//! served from the key alone, turned by the key's turns; anything else is made from the file as the catalog has it now,
//! turned by the catalog's turns, and checked against the catalog before and after the file is read (`consistent`), so
//! that a write of the app's into the file at that moment is neither shown twice nor kept under the state before it.
//!
//! A thumbnail made on a miss goes to the cache's writer once it is shown, moved there rather than copied ([`Keep`]):
//! the front end hands it back with [`Images::keep`] once it is done with the bytes.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use pg_catalog::ledger::Failure;
use pg_model::ids::FileId;
use pg_model::image::{ImageKey, Version, View};
use pg_model::size::ThumbHeight;
use pg_model::state::FileSource;
use pg_model::turns::Turns;
use pg_render::display::{self, Rgba, Shown};
use pg_render::maker::MakeError;
use pg_thumbcache::{self as thumbs, ThumbCache};

use crate::catalogs::Catalogs;
use crate::error::{Error, Result, failed, made_error, original};
use crate::inbox::Inbox;
use crate::makers::Makers;

/// How long a request waits for a write of the app's into its file to end before it fails.
const WRITE_WAIT: Duration = Duration::from_secs(10);

/// How many of the thumbnails that failed lately are remembered, so one asked for again (at every scroll past it) is not
/// decoded, nor sent to the ledger, again.
const RECENT_FAILURES: usize = 256;

/// How many full-size decodes are kept, each of its own file: the image on screen and the one before it or after it.
const DECODES_KEPT: usize = 2;

/// The thumbnail cache's source of a key's version: the file as the grid showed it when the key was made.
fn source_of(v: Version) -> thumbs::Source {
    thumbs::Source { mtime: v.mtime, turns: v.turns, content_gen: v.content_gen }
}

/// The thumbnail cache's source of a file as the catalog has it now.
fn source_now(src: &FileSource) -> thumbs::Source {
    thumbs::Source { mtime: src.state.mtime, turns: src.state.turns, content_gen: src.state.content_gen }
}

/// The state a file's failure is remembered by: its id, mtime, size, turns and content generation.
type FailureKey = (i64, i64, u64, u8, i64);

/// The state of `src`'s file a failure is remembered by ([`Recent`]).
fn failure_key(file_id: FileId, src: &FileSource) -> FailureKey {
    (file_id.get(), src.state.mtime, src.state.size, src.state.turns.get(), src.state.content_gen)
}

/// A thumbnail that didn't decode, as its file was then, with the error it gave.
struct Recent {
    key: FailureKey,
    text: String,
}

/// What a thumbnail request found, as the catalog has the file.
enum Found {
    /// In the cache at this height: read into the caller's buffer.
    Kept(ThumbHeight),
    /// Made from the original.
    Made(Vec<u8>),
    /// The original can't be read (offline), or doesn't decode. The height of the best smaller thumbnail the cache keeps
    /// of the file as it is, if it was read into the caller's buffer.
    Unavailable(Error, Option<ThumbHeight>),
}

/// A thumbnail, as [`Images::thumbnail`] finds it.
pub struct Thumbnail {
    /// Quarter turns clockwise to show it turned by.
    pub turns: Turns,
    /// One made from the original: its bytes, and where the cache keeps it once it is shown. Otherwise the bytes are the
    /// cache's, in the buffer [`Images::thumbnail`] was given.
    pub made: Option<(Vec<u8>, Keep)>,
    /// For a cache's: the height it is kept at, to drop it ([`Images::forget_thumb`]) when it doesn't decode.
    pub kept_at: Option<ThumbHeight>,
}

/// Where the cache keeps a thumbnail made on a miss ([`Images::keep`]).
#[derive(Clone, Copy, Debug)]
pub struct Keep {
    /// The file the thumbnail is of.
    pub file_id: FileId,
    /// The height it is for.
    pub height: ThumbHeight,
    /// What it was made from.
    pub source: thumbs::Source,
}

/// A full-size decode, kept for the zoom regions that follow each other while the user zooms and pans one image, and for
/// the viewer's return to it. Two are kept (`DECODES_KEPT`): a 24 MP image is about 72 MB of RGB.
pub(crate) struct Decoded {
    file_id: FileId,
    mtime: i64,
    /// The file's size: a decode is reused only while the file still has it.
    size: u64,
    /// With the turns not yet written.
    turns: Turns,
    /// Upright, possibly DCT-scaled, with its full size.
    image: Arc<Shown>,
}

/// The images the front end shows: thumbnails, placeholders, and the viewer's original, as the catalog, the thumbnail cache
/// and the files have them.
pub struct Images {
    catalogs: Arc<Catalogs>,
    makers: Arc<Makers>,
    /// The thumbnail cache, shared with the library's threads (the app closes it at shutdown).
    thumbs: Arc<ThumbCache>,
    /// The full-size decodes last made (`Images::full_image`), most recent first.
    last_decodes: Mutex<VecDeque<Decoded>>,
    /// Where a thumbnail that doesn't decode is recorded (the thumbnails' failure ledger), and one made leaves it.
    inbox: Arc<Inbox>,
    /// The thumbnails that failed lately, as their files were, with the error: sent to the ledger once, and not decoded
    /// again while the file is as it was.
    recent: Mutex<VecDeque<Recent>>,
}

impl Images {
    pub(crate) fn new(
        catalogs: Arc<Catalogs>,
        makers: Arc<Makers>,
        thumbs: Arc<ThumbCache>,
        inbox: Arc<Inbox>,
    ) -> Images {
        Images {
            catalogs,
            makers,
            thumbs,
            last_decodes: Mutex::new(VecDeque::new()),
            inbox,
            recent: Mutex::new(VecDeque::new()),
        }
    }

    /// A thumbnail of the file as `src` has it that doesn't decode: recorded in the thumbnails' ledger (once while it is
    /// recent), and what the request found.
    fn undecodable(&self, file_id: FileId, src: &FileSource, e: MakeError, kept: Option<ThumbHeight>) -> Found {
        let error = made_error(e);
        if let Error::Undecodable(text) = &error {
            self.record_failure(file_id, src, text);
        }
        Found::Unavailable(error, kept)
    }

    /// A decode of the file as `src` has it that failed with `text`: recorded once while it is recent (the warning and the
    /// thumbnails' failure ledger), so the same file is not decoded again to fail the same way.
    fn record_failure(&self, file_id: FileId, src: &FileSource, text: &str) {
        let key = failure_key(file_id, src);
        let mut recent = self.recent.lock().unwrap_or_else(PoisonError::into_inner);
        if !recent.iter().any(|r| r.key == key) {
            if recent.len() >= RECENT_FAILURES {
                // The evicted failure's removal is the effect: it is dropped here, so the ledger holds the last ones
                // only.
                drop(recent.pop_front());
            }
            recent.push_back(Recent { key, text: text.to_string() });
            drop(recent);
            tracing::warn!(file = file_id.get(), error = text, "a thumbnail couldn't be made");
            let state = &src.state;
            self.inbox.thumb_failed(Failure {
                file_id,
                mtime: state.mtime,
                size: state.size,
                turns: state.turns,
                error: text.to_string(),
                // Tried again once the file changes, as the Thumbs pass records an undecodable file.
                retry: false,
            });
        }
    }

    /// The error a thumbnail of the file as `src` has is, if it failed to decode lately as it is now.
    fn recent_failure(&self, file_id: FileId, src: &FileSource) -> Option<String> {
        let key = failure_key(file_id, src);
        let recent = self.recent.lock().unwrap_or_else(PoisonError::into_inner);
        recent.iter().find(|r| r.key == key).map(|r| r.text.clone())
    }

    /// `read` of the file, consistent with the catalog: the file's state is read before and after it, and the result
    /// counts only when no write of the app's into the file was in progress and the state stayed the same. The writer
    /// marks a write before it rewrites the file and records it in the transaction that ends the mark, so a write that
    /// overlapped the read shows in one state or the other. Otherwise it is read again once the write is done.
    fn consistent<T>(
        &self,
        file_id: FileId,
        mut read: impl FnMut(&FileSource) -> Result<T>,
    ) -> Result<(FileSource, T)> {
        let start = Instant::now();
        loop {
            let src = self.source(file_id)?;
            if !src.state.writing {
                let result = read(&src);
                if self.catalogs.with_catalog(|c| c.file_state(file_id))? == Some(src.state) {
                    return result.map(|r| (src, r));
                }
            }
            if start.elapsed() > WRITE_WAIT {
                return Err(Error::Rewriting(file_id));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn source(&self, file_id: FileId) -> Result<FileSource> {
        self.catalogs.with_catalog(|c| c.file_source(file_id))?.ok_or(Error::UnknownFile(file_id))
    }

    /// A JPEG thumbnail `height` px high, and the quarter turns clockwise to show it turned by. When the cache keeps one at
    /// least that high for the file as the key's version names it, that one, turned by the version's turns: nothing else
    /// is read. Otherwise as the catalog has the file now: kept, or made from the original (and to be kept), and turned by
    /// the catalog's turns. With the original offline, the best smaller one.
    ///
    /// A kept one is read into `jpeg`, a buffer the caller keeps from one thumbnail to the next, so that showing a cached
    /// thumbnail makes no buffer for its bytes.
    pub fn thumbnail(&self, key: ImageKey, height: ThumbHeight, jpeg: &mut Vec<u8>) -> Result<Thumbnail> {
        let (file_id, named) = (key.file, key.version);
        let kept = |turns, at| Thumbnail { turns, made: None, kept_at: Some(at) };
        // The height of a smaller one of the file as named, read into `jpeg`.
        let mut smaller = None;
        if let Some(n) = named {
            match self.thumbs.show_nearest_into(file_id, height, source_of(n), jpeg) {
                Some(h) if h >= height => return Ok(kept(n.pending_turns, h)),
                Some(h) => smaller = Some(h),
                None => {}
            }
        }
        let (src, found) = self.consistent(file_id, |src| {
            let current = source_now(src);
            let kept_smaller = if named.is_some_and(|n| source_of(n) == current) {
                // Looked for already.
                None
            } else {
                match self.thumbs.show_nearest_into(file_id, height, current, jpeg) {
                    Some(h) if h >= height => return Ok(Found::Kept(h)),
                    found => {
                        // A read overwrote the named one's bytes.
                        if found.is_some() {
                            smaller = None;
                        }
                        found
                    }
                }
            };
            // A file that failed to decode as it is now fails the same way: it is not decoded again.
            if let Some(text) = self.recent_failure(file_id, src) {
                return Ok(Found::Unavailable(Error::Undecodable(text), kept_smaller));
            }
            // The file's disk path, which std and FFmpeg reach exactly. A file whose drive isn't connected is unreadable
            // as it is now, as a file gone is: an original's failure, no undecodable one.
            let path = match self.catalogs.path_of(&src.location) {
                Ok(path) => path,
                Err(e) => return Ok(Found::Unavailable(e, kept_smaller)),
            };
            // The maker's failures are the original's (gone, offline, not decodable), so the variant is made here:
            // `with_maker` would make any error its closure returns an `Error::Failed`.
            let made = if let Some(at) = src.poster_ms {
                // A video: its poster frame.
                self.makers.with_maker(|m| {
                    let height = pg_model::num::index(height.get());
                    m.load_frame(&path, at, current.turns, height).and_then(|()| m.encode_frame(height))
                })?
            } else {
                // Read and made on one maker: its buffer holds this file's bytes until the thumbnail is made.
                self.makers.with_maker(|m| m.make_of_file(&path, pg_model::num::index(height.get()), current.turns))?
            };
            Ok(match made {
                Ok(made) => Found::Made(made),
                Err(MakeError::Unreadable(e)) => Found::Unavailable(original(e), kept_smaller),
                Err(e @ MakeError::Undecodable(_)) => self.undecodable(file_id, src, e, kept_smaller),
            })
        })?;
        let turns = src.state.pending_turns;
        match found {
            Found::Kept(h) => Ok(kept(turns, h)),
            Found::Unavailable(_, Some(h)) => Ok(kept(turns, h)),
            Found::Made(made) => {
                // A file whose thumbnail failed (in a pass, or here) and is made now leaves the ledger.
                self.inbox.thumb_made(file_id);
                let source = source_now(&src);
                Ok(Thumbnail { turns, made: Some((made, Keep { file_id, height, source })), kept_at: None })
            }
            Found::Unavailable(e, None) => {
                let Some(n) = named else { return Err(e) };
                let at = match smaller {
                    Some(h) => Some(h),
                    // A read of the file as it is (an earlier try of `consistent`) overwrote it: read again.
                    None => self.thumbs.show_nearest_into(file_id, height, source_of(n), jpeg),
                };
                match at {
                    Some(h) => Ok(kept(n.pending_turns, h)),
                    None => Err(e),
                }
            }
        }
    }

    /// Drop the cache's thumbnail of `file_id` at `height`, one that doesn't decode: the next pass at that height makes
    /// it anew from the original ([`thumbs::ThumbCache::forget_height`]).
    pub fn forget_thumb(&self, file_id: FileId, height: ThumbHeight) -> Result<()> {
        self.thumbs.forget_height(file_id, height).map_err(failed)
    }

    /// Put a thumbnail made on a miss into the cache, in the background: it is shown whatever the write does.
    pub fn keep(&self, keep: Keep, data: Vec<u8>) {
        self.thumbs.put(thumbs::Thumb { file_id: keep.file_id, height: keep.height, source: keep.source, data });
    }

    /// A thumbnail (a JPEG) turned by `turns` quarter turns clockwise, for a turn not yet written into the file.
    pub fn turn_jpeg(&self, jpeg: &[u8], turns: Turns) -> Result<Rgba> {
        self.makers
            .with_maker(|m| display::decode_full(m.decoder(), jpeg, turns)?.rgba(View::Full, m.resizer()))?
            .map_err(failed)
    }

    /// The ThumbHash placeholder as a tiny image, shown as the catalog has the file now. A file with none yet (the
    /// Placeholders pass owes it) is a transparent square, not an error: the cell shows nothing until it is made.
    pub fn placeholder(&self, file_id: FileId) -> Result<Rgba> {
        let p = self.catalogs.with_catalog(|c| c.placeholder(file_id))?.ok_or(Error::UnknownFile(file_id))?;
        match p.hash {
            Some(hash) => display::placeholder(hash.as_slice(), p.shown_turns).map_err(failed),
            None => Ok(Rgba::transparent()),
        }
    }

    /// The original as the catalog has it now, upright (EXIF and catalog rotation, then the turns not yet written), as the
    /// viewer asks for it.
    pub fn full_image(&self, file_id: FileId, view: View) -> Result<Rgba> {
        let decoded = self.consistent(file_id, |src| {
            // A file that failed to decode as it is now fails the same way: it is not decoded again for every request (the
            // throttled zoom requests of an undecodable still).
            if let Some(text) = self.recent_failure(file_id, src) {
                return Err(Error::Undecodable(text));
            }
            self.decode(file_id, src, view).inspect_err(|e| match e {
                Error::Undecodable(text) => self.record_failure(file_id, src, text),
                // An original that can't be read, or a region that failed (the viewer keeps the view it has): logged, as
                // the viewer shows nothing for them.
                other => {
                    let what = if matches!(view, View::Region(..)) { "region" } else { "original" };
                    tracing::warn!(file = file_id.get(), part = what, error = %other, "a file's image can't be shown");
                }
            })
        });
        let (_, (img, fresh)) = match decoded {
            Ok(decoded) => decoded,
            // The original can't be read (its drive isn't connected, or it is gone): the whole picture is the largest thumbnail
            // of it the cache keeps, so the viewer shows that rather than nothing. A zoomed region is cut from the original, so
            // only the whole picture falls back.
            Err(unavailable @ Error::Original(_)) if matches!(view, View::Full) => {
                return self.kept_thumbnail(file_id, unavailable);
            }
            Err(e) => return Err(e),
        };
        // Kept once it is known to be of the file as the catalog has it.
        if let Some(fresh) = fresh {
            let mut last = self.last_decodes.lock().unwrap_or_else(PoisonError::into_inner);
            last.retain(|d| d.file_id != fresh.file_id);
            last.push_front(fresh);
            last.truncate(DECODES_KEPT);
        }
        // The decode stays shared (`last_decodes`); what is shown is made from it, on a worker's resizer.
        self.makers.with_maker(|m| img.rgba(view, m.resizer()))?.map_err(failed)
    }

    /// The whole picture of a file whose original can't be read (`unavailable` says why): the largest thumbnail of it the cache
    /// keeps, made from the file as the catalog has it now, turned by the turns not yet written. With no such thumbnail kept,
    /// `unavailable` stands.
    fn kept_thumbnail(&self, file_id: FileId, unavailable: Error) -> Result<Rgba> {
        let mut jpeg = Vec::new();
        let kept = self.consistent(file_id, |src| {
            // The cache gives the smallest kept at least as high as asked for, else the largest below it: asked for the largest
            // height, that is the largest kept.
            let largest = ThumbHeight::of::<2048>();
            let at = self.thumbs.show_nearest_into(file_id, largest, source_now(src), &mut jpeg);
            Ok((at.is_some(), src.state.pending_turns))
        });
        match kept {
            Ok((_, (true, turns))) => self.turn_jpeg(&jpeg, turns),
            _ => Err(unavailable),
        }
    }

    /// Decode what `view` needs (`display::min_size`), turned as the catalog says, reusing a decode of the file in that
    /// state when it is big enough. A new decode comes with what to keep of it: only one that is of the whole picture
    /// (`View::Full` and the zoomed regions, which are cut from it). A fit to the window is cheap to make again, and the
    /// viewer's neighbours are preloaded as fits, so keeping those would push out the decode the image on screen zooms in
    /// on.
    fn decode(&self, file_id: FileId, src: &FileSource, view: View) -> Result<(Arc<Shown>, Option<Decoded>)> {
        let rotation = src.state.turns.plus(src.state.pending_turns);
        {
            let last = self.last_decodes.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(d) = last.iter().find(|d| {
                d.file_id == file_id
                    && d.mtime == src.state.mtime
                    && d.size == src.state.size
                    && d.turns == rotation
                    && d.image.covers(view)
            }) {
                return Ok((d.image.clone(), None));
            }
        }
        // A file whose drive isn't connected fails as the original's failure (`path_of`).
        let path = self.catalogs.path_of(&src.location)?;
        let image = if let Some(at) = src.poster_ms {
            // A video: its poster frame stands for it until it plays.
            Arc::new(display::poster(&path, at, rotation).map_err(original)?)
        } else {
            // The read's and the decode's failures are the original's (gone, offline, not decodable), so the variant is
            // made here: `with_maker` would make any error its closure returns an `Error::Failed`. A maker that can't
            // be made is still that.
            let decoded = self.makers.with_maker(|m| m.decode_of_file(&path, view, rotation).map_err(made_error))??;
            Arc::new(decoded)
        };
        let whole = matches!(view, View::Full | View::Region(..));
        let kept = whole.then(|| Decoded {
            file_id,
            mtime: src.state.mtime,
            size: src.state.size,
            turns: rotation,
            image: Arc::clone(&image),
        });
        Ok((image, kept))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::app::App;
    use crate::config::Config;
    use std::collections::{BTreeMap, BTreeSet};

    use pg_catalog::fixture::{self, File};
    use pg_model::ids::FolderId;
    use pg_platform::mounts::MountTable;

    /// The app over the home `dir`, on the fixture's drives: a folder the fixture writes by its path text
    /// (`fixture::state::add_folder`) is opened at that path.
    fn open_app(dir: &std::path::Path) -> App {
        open_app_on(dir, fixture::test_mounts(pg_platform::native::PATH_RULES))
    }

    /// The app over the home `dir`, on the drives `table` gives.
    fn open_app_on(dir: &std::path::Path, table: MountTable) -> App {
        let mounts = pg_platform::mounts::Mounts::fixed(table);
        App::open(Config { mounts: crate::config::MountsSource::Fixed(mounts), ..Config::in_home(dir) }).unwrap()
    }

    // A file the catalog holds whose original is gone (deleted, or on a drive that is offline) is `Error::Original`,
    // which a caller can branch on, for the viewer's original and for a thumbnail alike; its text says so once.
    #[test]
    fn an_original_that_is_gone_is_error_original() {
        let dir = pg_testkit::run_folder("scratch_app", "original-gone").unwrap();
        let app = open_app(&dir);
        let folder = if cfg!(windows) { r"D:\pg-test-no-such-folder" } else { "/pg-test-no-such-folder" };
        app.catalogs()
            .with_catalog(|c| {
                fixture::state::add_scan(c, 1, folder).unwrap();
                fixture::state::add_folder(c, 1, folder).unwrap();
                fixture::insert(c, &[File::new(FileId::new(1), FolderId::new(1), "gone.jpg", 10, 0)]).unwrap();
                Ok(())
            })
            .unwrap();
        match app.images().full_image(FileId::new(1), View::Full) {
            Err(e @ Error::Original(_)) => {
                let text = e.to_string();
                assert!(text.starts_with("original unavailable: "), "{text}");
                assert_eq!(text.matches("original unavailable").count(), 1, "{text}");
            }
            Err(e) => panic!("not Error::Original: {e:?}"),
            Ok(_) => panic!("an image of a file that isn't there"),
        }
        let key = ImageKey { file: FileId::new(1), version: None };
        match app.images().thumbnail(key, ThumbHeight::of::<100>(), &mut Vec::new()) {
            Err(Error::Original(_)) => {}
            Err(e) => panic!("not Error::Original: {e:?}"),
            Ok(_) => panic!("a thumbnail of a file that isn't there"),
        }
        app.shutdown();
        drop(app);
        pg_testkit::remove_app_folder(&dir).unwrap();
        assert!(pg_testkit::only_scratch_left(&dir), "nothing of the app is left after the shutdown");
    }

    /// The thumbnails' ledger, once the inbox's writer holds `want` files (it writes in the background).
    fn ledger_until(app: &App, want: usize) -> Vec<FileId> {
        let held = || -> Vec<FileId> {
            app.catalogs()
                .with_catalog(|c| c.recorded_failures(pg_model::notice::FilePass::Thumbs))
                .unwrap()
                .into_iter()
                .collect()
        };
        pg_testkit::wait_until(Duration::from_secs(10), || "the ledger to hold the files", || held().len() == want);
        held()
    }

    // A still image that doesn't decode is `Error::Undecodable` (not an unavailable original), and its thumbnail's failure
    // is recorded in the ledger; once the file decodes, a thumbnail made of it takes it out.
    #[test]
    fn a_thumbnail_that_doesnt_decode_is_recorded_until_one_is_made() {
        let dir = pg_testkit::run_folder("scratch_app", "thumb-undecodable").unwrap();
        let images = dir.join("images");
        std::fs::create_dir_all(&images).unwrap();
        let file = images.join("bad.png");
        std::fs::write(&file, b"not a picture").unwrap();
        let app = open_app(&dir);
        let folder = images.to_str().unwrap();
        app.catalogs()
            .with_catalog(|c| {
                fixture::state::add_scan(c, 1, folder).unwrap();
                fixture::state::add_folder(c, 1, folder).unwrap();
                fixture::insert(c, &[File::new(FileId::new(1), FolderId::new(1), "bad.png", 10, 0)]).unwrap();
                Ok(())
            })
            .unwrap();
        let key = ImageKey { file: FileId::new(1), version: None };
        for _ in 0..2 {
            match app.images().thumbnail(key, ThumbHeight::of::<100>(), &mut Vec::new()) {
                Err(Error::Undecodable(_)) => {}
                Err(e) => panic!("not Error::Undecodable: {e:?}"),
                Ok(_) => panic!("a thumbnail of a file that doesn't decode"),
            }
        }
        assert_eq!(ledger_until(&app, 1), [FileId::new(1)]);
        assert_eq!(app.images().recent.lock().unwrap().len(), 1, "asked twice, sent once");
        let png = pg_codec::fixtures::png_rgb(8, 8, &[128; 192]).unwrap();
        std::fs::write(&file, &png).unwrap();
        // The scan that sees the new bytes records their size and mtime. Until then the failure holds for the old state.
        app.catalogs()
            .with_catalog(|c| {
                fixture::set_state(c, FileId::new(1), i64::try_from(png.len()).unwrap(), 1).unwrap();
                Ok(())
            })
            .unwrap();
        assert!(app.images().thumbnail(key, ThumbHeight::of::<100>(), &mut Vec::new()).unwrap().made.is_some());
        assert!(ledger_until(&app, 0).is_empty());
        app.stop().unwrap();
        app.shutdown();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// An app on a test folder whose catalog holds file `id`, `name` in the folder `images` (made), size 10 and mtime 0. Its
    /// thumbnail cache is open: the app opens it in the background, and a thumbnail given to it before that is not kept.
    fn app_with(name: &str, id: i64, file: &'static str) -> (App, std::path::PathBuf, std::path::PathBuf) {
        let dir = pg_testkit::run_folder("scratch_app", name).unwrap();
        let images = dir.join("images");
        std::fs::create_dir_all(&images).unwrap();
        let app = open_app(&dir);
        app.thumbs().wait_opened();
        let folder = images.to_str().unwrap();
        app.catalogs()
            .with_catalog(|c| {
                fixture::state::add_scan(c, 1, folder).unwrap();
                fixture::state::add_folder(c, 1, folder).unwrap();
                fixture::insert(c, &[File::new(FileId::new(id), FolderId::new(1), file, 10, 0)]).unwrap();
                Ok(())
            })
            .unwrap();
        (app, images, dir)
    }

    /// The thumbnails' ledger once the inbox's writer has written what was sent to it.
    fn ledger_now(app: &App) -> Vec<FileId> {
        assert!(app.inbox().settle());
        app.catalogs()
            .with_catalog(|c| c.recorded_failures(pg_model::notice::FilePass::Thumbs))
            .unwrap()
            .into_iter()
            .collect()
    }

    // Only a thumbnail that doesn't decode is recorded: an original that can't be read, a file being rewritten and a
    // file the catalog doesn't have are not (none of them says anything about the file's bytes).
    #[test]
    fn only_an_undecodable_thumbnail_is_recorded() {
        let (app, images, dir) = app_with("thumb-not-recorded", 1, "gone.jpg");
        let thumb = |id| {
            let key = ImageKey { file: FileId::new(id), version: None };
            app.images().thumbnail(key, ThumbHeight::of::<100>(), &mut Vec::new())
        };
        assert!(matches!(thumb(1), Err(Error::Original(_))));
        assert!(matches!(thumb(2), Err(Error::UnknownFile(_))));
        // A write of the app's whose copy is in progress (its temp recorded): the request waits, then gives up.
        std::fs::write(images.join("gone.jpg"), b"not a picture").unwrap();
        let rules = pg_platform::native::PATH_RULES;
        let temp = fixture::location(rules, images.join("gone.jpg.tmp").to_str().unwrap()).unwrap();
        let mounts = fixture::test_mounts(rules);
        app.catalogs()
            .with_catalog(|c| {
                fixture::state::queue_finished_copy(c, FileId::new(1), "rating", 3, &temp, &mounts).unwrap();
                Ok(())
            })
            .unwrap();
        assert!(matches!(thumb(1), Err(Error::Rewriting(_))));
        assert!(app.images().recent.lock().unwrap().is_empty());
        assert!(ledger_now(&app).is_empty());
        app.stop().unwrap();
        app.shutdown();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // A thumbnail that doesn't decode is recorded even when a smaller one the cache keeps is shown instead (the
    // record comes before the fallback), and it is logged once however often it is asked for.
    #[test]
    fn a_failure_is_recorded_before_the_smaller_fallback_and_logged_once() {
        const ID: i64 = 7301;
        let (app, images, dir) = app_with("thumb-fallback", ID, "bad.png");
        std::fs::write(images.join("bad.png"), b"not a picture").unwrap();
        let file = FileId::new(ID);
        // The fixture's file: never written (generation 1), at mtime 0.
        let source = thumbs::Source { mtime: 0, turns: Turns::NONE, content_gen: 1 };
        let fifty = ThumbHeight::new(50).expect("a height in range");
        app.images().keep(Keep { file_id: file, height: fifty, source }, b"a smaller thumbnail".to_vec());
        pg_testkit::wait_until(
            Duration::from_secs(10),
            || "the cache keeps the smaller thumbnail",
            || app.images().thumbs.get_nearest_into(file, fifty, source, &mut Vec::new()).unwrap().is_some(),
        );
        let ((), records) = pg_testkit::capture(|| {
            for _ in 0..3 {
                let mut jpeg = Vec::new();
                let shown = app
                    .images()
                    .thumbnail(ImageKey { file, version: None }, ThumbHeight::of::<100>(), &mut jpeg)
                    .unwrap();
                assert_eq!((shown.kept_at, jpeg.as_slice()), (Some(fifty), &b"a smaller thumbnail"[..]));
            }
        });
        assert_eq!(ledger_now(&app), [file]);
        // Warnings only: the thumbnail cache's own trace lines name the file too, and they are not the failure's log.
        let logged =
            records.iter().filter(|r| r.level <= tracing::Level::WARN && r.field("file") == Some("7301")).count();
        assert_eq!(logged, 1, "the failure is logged once; the log said {records:#?}");
        app.stop().unwrap();
        app.shutdown();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // A cache whose entries can't be read is a miss, not a failed request: the thumbnail is made from the file, and the
    // cache's failure is posted once however often it is asked for (RV-0740).
    #[test]
    fn a_cache_that_cannot_be_read_falls_back_to_the_file_and_is_posted_once() {
        const ID: i64 = 7410;
        let (app, images, dir) = app_with("thumb-cache-unread", ID, "good.png");
        let png = pg_codec::fixtures::png_rgb(8, 8, &[128; 192]).unwrap();
        std::fs::write(images.join("good.png"), &png).unwrap();
        app.catalogs()
            .with_catalog(|c| {
                fixture::set_state(c, FileId::new(ID), i64::try_from(png.len()).unwrap(), 1).unwrap();
                Ok(())
            })
            .unwrap();
        // Every read of the cache fails from here: its `data` table is gone.
        let cache = pg_library::layout::Layout::in_home(&dir).thumbs_path();
        pg_thumbcache::fault::break_reads(&cache).unwrap();
        let key = ImageKey { file: FileId::new(ID), version: None };
        let ((), records) = pg_testkit::capture(|| {
            for _ in 0..3 {
                let shown = app.images().thumbnail(key, ThumbHeight::of::<100>(), &mut Vec::new()).unwrap();
                assert!(shown.made.is_some(), "the thumbnail is made from the file");
            }
            // The cache's events reach the inbox on a thread of their own: the post is waited for, then written.
            pg_testkit::wait_until(
                Duration::from_secs(60),
                || "the cache's failure to reach the inbox",
                || {
                    let listed = app.inbox().listing();
                    listed.entries.iter().any(|e| matches!(e.notice, pg_model::notice::Notice::CacheNotRead { .. }))
                },
            );
            assert!(app.inbox().settle());
        });
        let posted = records
            .iter()
            .filter(|r| r.field("notice").is_some_and(|n| n.contains("\"kind\":\"cache-not-read\"")))
            .count();
        assert_eq!(posted, 1, "one failure, posted once; the log said {records:#?}");
        app.stop().unwrap();
        app.shutdown();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // The viewer's original: bytes that don't decode are `Undecodable`, an original that can't be opened is `Original`.
    #[test]
    fn the_full_image_tells_undecodable_from_unavailable() {
        let (app, images, dir) = app_with("full-undecodable", 1, "bad.jpg");
        assert!(matches!(app.images().full_image(FileId::new(1), View::Full), Err(Error::Original(_))));
        // A JPEG's start, then nothing it can decode.
        std::fs::write(images.join("bad.jpg"), b"\xFF\xD8\xFF\xE0 cut short").unwrap();
        assert!(matches!(app.images().full_image(FileId::new(1), View::Full), Err(Error::Undecodable(_))));
        app.stop().unwrap();
        app.shutdown();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    // A file whose original is gone shows its kept thumbnail as the whole picture: the viewer has something to show rather
    // than nothing. The thumbnail is the one the file made, kept under the source the catalog has now.
    #[test]
    fn a_gone_original_shows_its_kept_thumbnail_as_the_whole_picture() {
        const ID: i64 = 7420;
        let (app, images, dir) = app_with("full-kept-thumb", ID, "kept.png");
        let png = pg_codec::fixtures::png_rgb(8, 8, &[128; 192]).unwrap();
        std::fs::write(images.join("kept.png"), &png).unwrap();
        app.catalogs()
            .with_catalog(|c| {
                fixture::set_state(c, FileId::new(ID), i64::try_from(png.len()).unwrap(), 1).unwrap();
                Ok(())
            })
            .unwrap();
        let file = FileId::new(ID);
        let key = ImageKey { file, version: None };
        let made = app.images().thumbnail(key, ThumbHeight::of::<100>(), &mut Vec::new()).unwrap().made;
        let (bytes, keep) = made.expect("a thumbnail made from the file");
        app.images().keep(keep, bytes);
        pg_testkit::wait_until(
            Duration::from_secs(10),
            || "the cache keeps the thumbnail",
            || app.images().thumbs.get_nearest_into(file, keep.height, keep.source, &mut Vec::new()).unwrap().is_some(),
        );
        std::fs::remove_file(images.join("kept.png")).unwrap();
        assert!(app.images().full_image(file, View::Full).is_ok(), "the kept thumbnail stands for the gone original");
        app.stop().unwrap();
        app.shutdown();
        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    /// A folder on a drive the test's table does not have as connected: a file in it.
    fn drive_folder() -> &'static str {
        if cfg!(windows) { r"Q:\pg-test-drive" } else { "/pg-test-drive" }
    }

    /// The viewer's error for a photo in `drive_folder` on the drives `table` gives: its text, from an app over `table`.
    fn error_on_drive(name: &str, table: MountTable) -> String {
        let dir = pg_testkit::run_folder("scratch_app", name).unwrap();
        let app = open_app_on(&dir, table);
        let folder = drive_folder();
        app.catalogs()
            .with_catalog(|c| {
                fixture::state::add_scan(c, 1, folder).unwrap();
                fixture::state::add_folder(c, 1, folder).unwrap();
                fixture::insert(c, &[File::new(FileId::new(1), FolderId::new(1), "photo.jpg", 10, 0)]).unwrap();
                Ok(())
            })
            .unwrap();
        let text = match app.images().full_image(FileId::new(1), View::Full) {
            Err(e @ Error::Original(_)) => e.to_string(),
            Err(e) => panic!("not Error::Original: {e:?}"),
            Ok(_) => panic!("an image of a file on a drive that isn't connected"),
        };
        app.stop().unwrap();
        app.shutdown();
        pg_testkit::remove_app_folder(&dir).unwrap();
        text
    }

    // The viewer's message for a file on an offline drive comes from the reachability's answer, not from the gone original:
    // the drive isn't connected, and the file is not looked for on disk (`an_original_that_is_gone_is_error_original` covers
    // a connected drive whose file is missing).
    #[test]
    fn a_file_on_an_offline_drive_says_the_drive_is_not_connected() {
        let text = error_on_drive("viewer-offline-drive", MountTable::empty(pg_platform::native::PATH_RULES));
        assert!(text.starts_with("original unavailable: "), "{text}");
        assert!(text.contains("its drive isn't connected"), "{text}");
        assert!(!text.contains("locked"), "{text}");
    }

    // An unavailable drive (named by the records, its mount unreadable) says so: the reachability's other answer.
    #[test]
    fn a_file_on_an_unavailable_drive_says_the_drive_is_locked_or_unreadable() {
        let rules = pg_platform::native::PATH_RULES;
        let volume = fixture::location(rules, drive_folder()).unwrap().volume();
        let table = MountTable::empty(rules).with_overlay(&BTreeSet::from([volume]), &BTreeMap::new());
        let text = error_on_drive("viewer-unavailable-drive", table);
        assert!(text.starts_with("original unavailable: "), "{text}");
        assert!(text.contains("the drive is locked or unreadable"), "{text}");
        assert!(!text.contains("isn't connected"), "{text}");
    }
}
