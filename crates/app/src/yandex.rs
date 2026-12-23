//! Reverse image search on Yandex (`pg_yandex`): the other sizes of a photo and the images that look like it, and the
//! saving of the results the user picks: the app's [`Yandex`] service. The search and the saves run on background
//! threads. The front end subscribes ([`Yandex::subscribe`]) and calls [`Yandex::poll`] on each change, and shows what
//! comes back ([`Poll::busy`] says whether one is still running). Results and outcomes are typed values
//! (`pg_model::yandex`): nothing here formats text or prints. The files go into the folder the user picks, named after the photo (`IMG_1234 (yandex
//! 1920x1080).jpg`), and that folder is remembered in the preferences (`yandex_folder`) for the next save.
//!
//! A result's size is its file's, as it decodes once fetched ([`Poll::sized`]): never the one Yandex states, which can
//! be far off (`pg_yandex::OtherSize`). The results come in Yandex's order, which no size reorders.

use std::ffi::OsStr;
use std::io::{self, Read};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use pg_jobs::events::{Bus, Subscription};
use pg_jobs::failure::ChangedWhileRead;
use pg_model::containers::OptionExt as _;
use pg_model::format::Format;
use pg_model::notice::Notice;
use pg_model::num::count_u64;
use pg_model::orientation::Orientation;
use pg_model::size::RowHeight;
use pg_model::yandex::{SaveFailure, Saved, SearchError, SimilarNote, YandexPhase, YandexStatus};
use pg_platform::file::{append_rest, append_up_to};
use pg_platform::names::{disk_path, rule_path_of, shown};
use pg_platform::native::PATH_RULES;
use pg_yandex::{
    Client, DEFAULT_MAX_SIMILAR_PAGES, Fetcher, Gate, OtherSize, PER_SERVER, Similar, Upload, results_page,
};

use crate::inbox::Inbox;
use crate::makers::Makers;
use crate::prefs::PrefStore;

pub mod images;
use images::{Check, Fetched, Images, Marks, committed_hashes};
pub use images::{Fetch, Measured};
pub mod source;
pub use source::{Source, SourceError};
pub mod replay;
pub use replay::{Recording, Replay, ReplayFiles};
mod save;
use save::{saved_stem, stem_of, write_new};

impl Source for Client {
    fn upload(&mut self, image: &[u8]) -> Result<Upload, SourceError> {
        Ok(Client::upload(self, image)?)
    }

    fn other_sizes(&mut self, up: &Upload) -> Result<Vec<OtherSize>, SourceError> {
        Ok(Client::other_sizes(self, up)?)
    }

    fn similar(&mut self, up: &Upload, max_pages: u32) -> Result<Similar, SourceError> {
        Ok(Client::similar(self, up, max_pages)?)
    }
}

/// What a search gets from its front end: the source of its calls (Yandex's search, which runs on the search's thread),
/// and the fetcher of the results' files (shared by the threads that fetch them).
pub struct Connection {
    /// The source of the results: live, or a recording.
    pub source: Box<dyn Source + Send>,
    /// The fetcher of the results' files, shared by the threads that fetch them.
    pub fetch: Arc<dyn Fetch>,
}

/// Where the searches get their calls: Yandex (the default), or the recorded session in a folder (the `replay`
/// module's layout), which answers in its place and sends nothing. Only an explicit choice selects a recording, because
/// a search sends the photo to Yandex.
#[derive(Clone, Debug, Default)]
pub enum YandexSource {
    /// Yandex, live.
    #[default]
    Live,
    /// A recording replayed from the file.
    Replay(PathBuf),
}

/// Makes the connection for one search: [`client()`], or [`replay()`] for a recorded session.
pub type Factory = Arc<dyn Fn() -> Result<Connection, SourceError> + Send + Sync>;

/// The real Yandex client, made for each search. The default. Its result files are counted by `gate`, which the app shares
/// across every search (`Yandex::new`).
pub fn client(gate: Arc<Gate>) -> Factory {
    Arc::new(move || -> Result<Connection, SourceError> {
        let client = Client::new(pg_platform::clock::unix_now())?;
        Ok(Connection { source: Box::new(client), fetch: Arc::new(Fetcher::new(gate.clone())) })
    })
}

/// The recorded session in `dir` (the folder's layout is in the `replay` module), standing in for the client. It is read once, here; when it
/// can't be read, every search fails with the reason, so nothing is sent to Yandex in its place. Its files are counted by `gate`.
pub fn replay(dir: &Path, gate: Arc<Gate>) -> Factory {
    let recording = Recording::read(dir).map(Arc::new);
    Arc::new(move || match &recording {
        Ok(recording) => Ok(Connection {
            source: Box::new(Replay::new(recording.clone())),
            fetch: Arc::new(ReplayFiles::new(recording.clone(), gate.clone())),
        }),
        Err(why) => Err(SourceError::Recorded(why.clone())),
    })
}

/// The app's reverse image search: one [`Search`] at a time, its calls made by the configured source, its grid
/// pictures made by the app's makers, and the save folder remembered in the preferences.
pub struct Yandex {
    search: Search,
    factory: Factory,
    prefs: Arc<PrefStore>,
    makers: Arc<Makers>,
    /// Where a save that the close cut short reports what it left unwritten.
    inbox: Arc<Inbox>,
}

/// How long [`Yandex::stop`] waits for a search or a save to end. A search request to Yandex can't be cut short, so a slow
/// one is left to end with the process; a download is cut short between its reads (`Images::stop`), so a save ends soon.
const STOP_WAIT: Duration = Duration::from_secs(2);

impl Yandex {
    pub(crate) fn new(
        source: &YandexSource,
        prefs: Arc<PrefStore>,
        makers: Arc<Makers>,
        inbox: Arc<Inbox>,
        marks_dir: PathBuf,
    ) -> Yandex {
        // One gate for every search: a stopped search's downloads still hold their slots while they end, so a new search
        // counts against them, not beside them.
        let gate = Gate::new(PER_SERVER);
        let factory = match source {
            YandexSource::Live => client(gate),
            YandexSource::Replay(dir) => {
                tracing::info!("answering from the recorded session in {}; nothing is sent", dir.display());
                replay(dir, gate)
            }
        };
        // The user's marks are the files in the marks folder, and the committed list is in force for every search
        // (`images::committed_hashes`).
        let marks = Marks::open(marks_dir, committed_hashes());
        Yandex { search: Search::with_marks(Arc::new(marks)), factory, prefs, makers, inbox }
    }

    /// Start a search for the photo at `photo`, a local path, its results' grid pictures `grid_height` high (the panel's
    /// row height; `images::grid_picture` makes them that many pixels). False when a search or a save is running, or the
    /// service has stopped (nothing changes); an error when its thread couldn't start (nothing runs, and nothing stays busy).
    pub fn start(&self, photo: &Path, grid_height: RowHeight) -> io::Result<bool> {
        let makers = self.makers.clone();
        let check: Check = Arc::new(move |bytes| images::grid_picture(&makers, bytes, grid_height));
        self.search.start(photo, self.factory.clone(), check)
    }

    /// See [`Search::subscribe`].
    pub fn subscribe(&self) -> Subscription<()> {
        self.search.subscribe()
    }

    /// See [`Search::poll`].
    pub fn poll(&self) -> Poll {
        self.search.poll()
    }

    /// See [`Search::start_folder`].
    pub fn start_folder(&self) -> Option<PathBuf> {
        self.search.start_folder(&self.prefs)
    }

    /// See [`Search::save`].
    pub fn save(&self, hits: Vec<Hit>, folder: PathBuf) -> io::Result<bool> {
        self.search.save(&self.prefs, self.inbox.clone(), hits, folder)
    }

    /// The picture of the result `id` of the search on screen, for a waiter (see [`Search::image_or_wake`]). Never blocks.
    pub fn image_or_wake(&self, id: u64, waiter: Box<dyn images::Waiter>) -> Option<Result<Arc<Fetched>, SourceError>> {
        self.search.image_or_wake(id, waiter)
    }

    /// The file of the result `id` of the search on screen, if it is kept; never waits for a download (see
    /// [`images::Images::kept`]).
    pub fn kept_image(&self, id: u64) -> Option<Arc<Fetched>> {
        self.search.kept_image(id)
    }

    /// Marks the picture of the result `id` of the search on screen unavailable (see [`Search::mark`]).
    pub fn mark(&self, id: u64) -> Result<(), MarkError> {
        self.search.mark(id)
    }

    /// The marks folder the user's marks are kept in (`None` when they are kept in memory only).
    pub fn marks_dir(&self) -> Option<PathBuf> {
        self.search.marks.dir().map(Path::to_path_buf)
    }

    /// Unmarks every picture, removing their files from the marks folder (see [`Search::clear_marks`]). The results already
    /// taken off the grid come back with the next search.
    pub fn clear_marks(&self) {
        self.search.clear_marks();
    }

    /// How many pictures are marked.
    pub fn mark_count(&self) -> usize {
        self.search.mark_count()
    }

    /// No search or save starts from now on, and the files' fetches take no more results; waits a while for what runs to
    /// end. False when something still ran after the wait.
    pub(crate) fn stop(&self) -> bool {
        self.search.stop(STOP_WAIT)
    }
}

/// One result as the panel shows and saves it.
#[derive(Clone, Debug)]
pub struct Hit {
    /// The result's id: its search and its place in the search's results (`hit_id`). Its picture is kept under it.
    pub id: u64,
    /// The file the result is, at its host.
    pub url: String,
    /// The image's size, upright (width, height), in pixels, as its file decodes: `None` until the file is in
    /// ([`Poll::sized`]). The front end sets it.
    pub size: Option<(u32, u32)>,
    /// Whether the file is an animation, and its EXIF orientation: both as the file comes in (the front end sets them with
    /// `size`, from [`Poll::sized`]); `false` and upright until then.
    pub animated: bool,
    /// The file's EXIF orientation, as the file comes in (see `animated`).
    pub orientation: Orientation,
    /// Which list it is from, and its place in it: what its saved file's name says.
    pub label: Label,
}

/// What a result's saved file's name says after the photo's, inside the brackets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Label {
    /// One of the other sizes: `yandex 1920x1080`, its file's size as it decodes.
    OtherSize,
    /// The similar image at this place in Yandex's list, from 1: `yandex similar 3`.
    Similar(u32),
}

impl Label {
    /// The words inside the brackets, for a result whose file decodes to `size` (width, height).
    fn suffix(self, (width, height): (u32, u32)) -> String {
        match self {
            Label::OtherSize => format!("yandex {width}x{height}"),
            Label::Similar(n) => format!("yandex similar {n}"),
        }
    }
}

/// What a finished search found: the other sizes, then the similar images.
#[derive(Debug)]
pub struct Found {
    /// The other sizes of the image, as Yandex lists them.
    pub other: Vec<Hit>,
    /// The similar images found.
    pub similar: Vec<Hit>,
    /// The address of Yandex's results page for the photo, as a browser opens it (`None` when it can't be made).
    pub page: Option<String>,
}

/// The id of the result at `index` of the search numbered `generation` (numbered from 1, so no id is 0).
fn hit_id(generation: u64, index: usize) -> u64 {
    // A search has far fewer results than 2^32, so the index never reaches the generation's bits.
    (generation << 32) | u64::try_from(index).unwrap_or(u64::MAX)
}

/// What the front end reads on each poll.
#[derive(Debug)]
pub struct Poll {
    /// A search or a save is running.
    pub busy: bool,
    /// The status since the last poll, when it changed: data, which the front end words.
    pub status: Option<YandexStatus>,
    /// The results that came in since the last poll, once.
    pub found: Option<Found>,
    /// The results whose files could not be fetched or decoded since the last poll, once: take them off the grid.
    pub dead: Vec<u64>,
    /// The results whose files came in since the last poll, once, with the sizes they decode to: what the grid shows of
    /// them, and lays them out by.
    pub sized: Vec<Measured>,
    /// How many results the search on screen returned, all of them (0 with no search on screen): the count a dropped
    /// result is reported against.
    pub total: usize,
}

/// What the background threads share with [`Search::poll`].
#[derive(Default)]
struct Shared {
    busy: bool,
    /// How many searches have started: the results' ids say which search they are from ([`hit_id`]).
    generation: u64,
    /// The photo searched for: the saved files are named after it.
    photo: PathBuf,
    /// The latest status, not yet read by `poll`.
    status: Option<YandexStatus>,
    /// The results, not yet read by `poll`.
    found: Option<Found>,
    /// Set by [`Search::stop`]: nothing starts any more.
    closed: bool,
}

/// Why a picture was not marked unavailable (`Search::mark`).
#[derive(Debug)]
pub enum MarkError {
    /// The result has no picture to mark: its file is not kept, or no search is on screen.
    Picture(SourceError),
    /// The picture could not be kept in the marks folder, so it is not marked.
    NotSaved {
        /// The marks folder, as text (empty when the marks are kept in memory).
        path: String,
        /// The error, as text.
        error: String,
    },
}

/// One reverse image search at a time, and the saves of its results. A search or a save that starts while another runs
/// is refused. Every change to what `poll` reports is also announced on `changes`, so a front end need not poll.
pub struct Search {
    shared: Arc<Mutex<Shared>>,
    changes: Arc<Bus<()>>,
    /// The results' files of the search on screen: what the grid's picture requests and a save read. A new search
    /// replaces them.
    pictures: Arc<RwLock<Option<Arc<Images>>>>,
    /// The pictures marked unavailable, which every search's results are checked against.
    marks: Arc<Marks>,
}

impl Default for Search {
    fn default() -> Self {
        Search::with_marks(Arc::default())
    }
}

impl Search {
    /// A search with the pictures `marks` marks unavailable.
    fn with_marks(marks: Arc<Marks>) -> Search {
        // Each subscriber keeps a few changes; a slow one loses the oldest, and `poll` reads the whole state anyway.
        Search { shared: Arc::default(), changes: Arc::new(Bus::new(16)), pictures: Arc::default(), marks }
    }
}

/// How much of a file is read to tell its format ([`Format::sniff`] looks at no more).
const SNIFF_BYTES: u64 = 16;

/// What the search uploads of the photo at `path`: its bytes, read once from one open of the file. See
/// [`photo_bytes`].
fn read_photo(path: &Path) -> Result<Vec<u8>, SearchError> {
    let file = pg_platform::file::open_path_keep_times(path, None, None).map_err(unreadable)?;
    photo_bytes(file, |file| {
        let metadata = file.metadata()?;
        Ok(PhotoState { len: metadata.len(), modified: metadata.modified()? })
    })
}

/// The photo's file as its open handle tells it: a file that has the same state before and after a read, and gave as
/// many bytes as its length, is taken as not changed by another program during the read. A program that still has the
/// file open can have its write counted in the modified time only later, so such a write can be missed.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PhotoState {
    len: u64,
    modified: SystemTime,
}

/// The bytes to upload of the photo `file` holds, decided by its content, not its name. Its first bytes are read and
/// sniffed, and anything but a still image (a video, an unknown file) is refused before the rest is read. JPEG, PNG,
/// WebP, GIF and BMP are sent as they are: the set the search has always taken. A TIFF, which Yandex may refuse, is
/// sent as a JPEG of the same size ([`pg_render::transcode::to_jpeg`]). `state` tells the file's state, before the read
/// and after it: a photo that changed while it was read is unreadable, since its bytes may be of two versions.
fn photo_bytes<F: Read>(mut file: F, state: impl Fn(&F) -> io::Result<PhotoState>) -> Result<Vec<u8>, SearchError> {
    let opened = state(&file).map_err(unreadable)?;
    let mut bytes = Vec::new();
    append_up_to(&mut file, &mut bytes, SNIFF_BYTES).map_err(unreadable)?;
    let format = Format::sniff(&bytes).ok_or(SearchError::NotStill)?;
    append_rest(&mut file, &mut bytes).map_err(unreadable)?;
    let read = count_u64(bytes.len());
    if read != opened.len || state(&file).map_err(unreadable)? != opened {
        return Err(SearchError::Unreadable(ChangedWhileRead { opened: opened.len, read }.to_string()));
    }
    match format {
        Format::Jpeg | Format::Png | Format::Webp | Format::Gif | Format::Bmp => Ok(bytes),
        Format::Tiff => pg_render::transcode::to_jpeg(&bytes).map_err(|e| SearchError::Undecodable(format!("{e:#}"))),
    }
}

/// The photo could not be read: the error's text.
fn unreadable(e: io::Error) -> SearchError {
    SearchError::Unreadable(e.to_string())
}

/// A request that failed before any results came.
fn request(e: SourceError) -> SearchError {
    SearchError::Request(e.into())
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    // A thread that panicked must not stop the next search, so a poisoned lock is still used.
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn set_status(shared: &Mutex<Shared>, changes: &Bus<()>, status: YandexStatus) {
    lock(shared).status = Some(status);
    changes.publish(());
}

/// The search, on its own thread: upload, other sizes, similar. Returns what it found, with a note when the similar
/// images stopped or failed (the other sizes are still shown, as the crawler keeps them).
fn find_similar<S: Source + ?Sized>(
    photo: &Path,
    source: &mut S,
    shared: &Mutex<Shared>,
    changes: &Bus<()>,
) -> Result<(Found, Option<SimilarNote>), SearchError> {
    let bytes = read_photo(photo)?;
    set_status(shared, changes, YandexStatus::Working(YandexPhase::Uploading));
    let upload = source.upload(&bytes).map_err(request)?;
    set_status(shared, changes, YandexStatus::Working(YandexPhase::OtherSizes));
    let other = source.other_sizes(&upload).map_err(request)?;
    set_status(shared, changes, YandexStatus::Working(YandexPhase::Similar));
    let (similar, note) = match source.similar(&upload, DEFAULT_MAX_SIMILAR_PAGES) {
        Ok(list) => {
            let shown = list.items.len();
            let note = list.stopped.map(|error| SimilarNote::Stopped { shown, error: error.into() });
            (list.items, note)
        }
        Err(error) => (Vec::new(), Some(SimilarNote::Failed(error.into()))),
    };
    // The ids are numbered when the search's results are known (`number`).
    let found = Found {
        other: other
            .into_iter()
            .map(|s| Hit {
                id: 0,
                url: s.url.original().to_string(),
                size: None,
                animated: false,
                orientation: Orientation::UPRIGHT,
                label: Label::OtherSize,
            })
            .collect(),
        similar: similar
            .into_iter()
            .map(|s| Hit {
                id: 0,
                url: s.image_url.original().to_string(),
                size: None,
                animated: false,
                orientation: Orientation::UPRIGHT,
                label: Label::Similar(s.pos.saturating_add(1)),
            })
            .collect(),
        page: results_page(&upload),
    };
    Ok((found, note))
}

/// Gives the results of a search their ids: the search `generation` and each result's place, the other sizes first.
fn number(found: &mut Found, generation: u64) {
    let hits = found.other.iter_mut().chain(found.similar.iter_mut());
    for (index, hit) in hits.enumerate() {
        hit.id = hit_id(generation, index);
    }
}

/// Writes a result's file (kept by the search, or fetched now) into `folder`, named `<stem> (<label>)` so it sorts
/// next to the photo ([`write_new`]). An other size's label is the size the file decodes to.
fn save_one(images: &Arc<Images>, hit: &Hit, stem: &OsStr, folder: &Path) -> Result<(), SaveFailure> {
    let kept = images
        .get(hit.id, &hit.url)
        .map_err(|error| SaveFailure::Download { url: hit.url.clone(), error: error.into() })?;
    let suffix = hit.label.suffix(kept.size);
    write_new(folder, &saved_stem(stem, &suffix), kept.format.extension(), &kept.file.bytes).map(drop).map_err(
        |(path, error)| SaveFailure::Write { url: hit.url.clone(), path: shown(&path), error: error.to_string() },
    )
}

/// What a search found, its note, and the fetcher of its results' files.
type Searched = (Found, Option<SimilarNote>, Arc<dyn Fetch>);

/// The search on its thread: its connection is made first (a recorded session or the client), then the search runs on
/// its source. The fetcher goes with the results, for their files.
fn search(photo: &Path, make: &Factory, shared: &Mutex<Shared>, changes: &Bus<()>) -> Result<Searched, SearchError> {
    let mut connection = make().map_err(request)?;
    let (found, note) = find_similar(photo, &mut *connection.source, shared, changes)?;
    Ok((found, note, connection.fetch))
}

/// The outcome of a save with no search on screen to take its files from: nothing downloaded, every hit failed.
fn save_refused(hits: &[Hit], folder: &Path, error: SourceError) -> Saved {
    let failed = hits.len();
    Saved { folder: shown(folder), written: 0, failed, first_error: Some(SaveFailure::NoSearch(error.into())) }
}

/// Writes every hit into `folder`, one at a time, from the search's images. Once the service is closed, the hits not yet
/// written are not, and the count of them comes back with the outcome (`unfinished`): the close is not a failure, and the
/// caller reports it. A file cut short by the close is one of those.
fn save_all(
    hits: &[Hit],
    stem: &OsStr,
    folder: &Path,
    images: &Arc<Images>,
    shared: &Mutex<Shared>,
    changes: &Bus<()>,
) -> (Saved, u64) {
    let mut saved = Saved { folder: shown(folder), written: 0, failed: 0, first_error: None };
    let left_after = |i: usize| u64::try_from(hits.len() - i).unwrap_or(u64::MAX);
    for (i, hit) in hits.iter().enumerate() {
        if lock(shared).closed {
            return (saved, left_after(i));
        }
        set_status(shared, changes, YandexStatus::Working(YandexPhase::SavingFile { n: i + 1, of: hits.len() }));
        match save_one(images, hit, stem, folder) {
            Ok(()) => saved.written += 1,
            Err(_) if lock(shared).closed => return (saved, left_after(i)),
            Err(failure) => {
                saved.failed += 1;
                saved.first_error.keep_first(failure);
            }
        }
    }
    (saved, 0)
}

impl Search {
    /// The results' files of the search on screen, if there is one.
    fn pictures(&self) -> Option<Arc<Images>> {
        self.pictures.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Runs `work` (a search or a save, which has set `busy`) on a thread of its own, named `name`. When the system
    /// refuses the thread, `busy` and the status are cleared again, the change is announced, and the error returned:
    /// nothing ran, so the next search or save may start. Unlike a result file's fetch (`yandex/images.rs`, which fetches
    /// on demand when no thread can start), a search or a save has no fallback, so its failure is reported.
    fn spawn_worker(&self, name: &str, work: impl FnOnce() + Send + 'static) -> io::Result<bool> {
        let name = name.to_string();
        self.spawn_with(work, |work| thread::Builder::new().name(name).spawn(work).map(drop))
    }

    /// [`Search::spawn_worker`] with the spawn given as `spawn`, which the tests make fail.
    fn spawn_with<F: FnOnce() + Send + 'static>(
        &self,
        work: F,
        spawn: impl FnOnce(F) -> io::Result<()>,
    ) -> io::Result<bool> {
        match spawn(work) {
            Ok(()) => Ok(true),
            Err(e) => {
                let mut s = lock(&self.shared);
                s.busy = false;
                s.status = None;
                drop(s);
                self.changes.publish(());
                Err(e)
            }
        }
    }

    /// Start a search for the photo at `photo`, a local path, with the source `make` gives (the client, or a recorded
    /// session), its results' grid pictures made by `check`. False when a search or a save is running, or the search
    /// has stopped (nothing changes); an error when its thread couldn't start (nothing runs, and nothing stays busy).
    pub fn start(&self, photo: &Path, make: Factory, check: Check) -> io::Result<bool> {
        let photo = photo.to_path_buf();
        {
            let mut s = lock(&self.shared);
            if s.busy || s.closed {
                return Ok(false);
            }
            s.busy = true;
            s.photo = photo.clone();
            s.status = Some(YandexStatus::Working(YandexPhase::Starting));
        }
        self.changes.publish(());
        // The last search's results leave the screen as this one starts: their fetches stop now, not when this search ends.
        let last = self.pictures.write().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(last) = last {
            last.stop();
        }
        let shared = self.shared.clone();
        let changes = self.changes.clone();
        let slot = self.pictures.clone();
        let marks = self.marks.clone();
        self.spawn_worker("yandex-search", move || {
            // A panic here is logged (the hook), and the search ends with a status, so `busy` is always cleared.
            let outcome = pg_jobs::panics::catch(AssertUnwindSafe(|| search(&photo, &make, &shared, &changes)));
            let mut s = lock(&shared);
            // The results' files are fetched after the search ends, into this search's images (which replace the last
            // search's on screen).
            let mut fetching = None;
            // The images to stop once the lock is released (a stop wakes waiters, which must not run under `shared`).
            let mut stopping: Vec<Arc<Images>> = Vec::new();
            match outcome {
                Ok(Ok((mut found, note, fetch))) => {
                    s.generation += 1;
                    number(&mut found, s.generation);
                    let results: Vec<(u64, String)> =
                        found.other.iter().chain(&found.similar).map(|hit| (hit.id, hit.url.clone())).collect();
                    let pictures = Images::new(fetch, check, changes.clone(), marks);
                    let last = slot.write().unwrap_or_else(PoisonError::into_inner).replace(pictures.clone());
                    // The last search's fetches stop, because its results left the screen. A search that ends after the
                    // close keeps its results but fetches nothing. Stopping wakes the waiters, so it is done after the lock.
                    stopping.extend(last);
                    if s.closed {
                        stopping.push(Arc::clone(&pictures));
                    } else {
                        fetching = Some((pictures, results));
                    }
                    s.found = Some(found);
                    s.status = Some(YandexStatus::Searched(note));
                }
                Ok(Err(e)) => s.status = Some(YandexStatus::SearchFailed(e)),
                Err(_) => s.status = Some(YandexStatus::Panicked),
            }
            // Same lock as the results, so `poll()` never sees the search end before its results.
            s.busy = false;
            drop(s);
            for images in stopping {
                images.stop();
            }
            if let Some((pictures, results)) = fetching {
                pictures.prefetch(results);
            }
            changes.publish(());
        })
    }

    /// A subscriber's end of the change bus: an event each time what `poll` reports changes. Events are only a signal;
    /// the state is read with `poll`. Subscribe before `start` or `save`, or the first changes are missed.
    pub fn subscribe(&self) -> Subscription<()> {
        self.changes.subscribe()
    }

    /// The background state, read by the front end while `busy`: the results that came in, and the status since the last
    /// poll. Each result and status is returned once.
    pub fn poll(&self) -> Poll {
        let mut s = lock(&self.shared);
        let pictures = self.pictures();
        let dead = pictures.as_ref().map(|pictures| pictures.take_dead()).unwrap_or_default();
        let sized = pictures.as_ref().map(|pictures| pictures.take_sized()).unwrap_or_default();
        let total = pictures.as_ref().map_or(0, |pictures| pictures.count());
        Poll { busy: s.busy, status: s.status.take(), found: s.found.take(), dead, sized, total }
    }

    /// The picture of the result `id` of the search on screen, for a waiter: the answer if it is in, otherwise the waiter
    /// is registered and woken when the result settles (see [`images::Images::image_or_wake`]). Never blocks.
    pub fn image_or_wake(&self, id: u64, waiter: Box<dyn images::Waiter>) -> Option<Result<Arc<Fetched>, SourceError>> {
        match self.pictures() {
            Some(pictures) => pictures.image_or_wake(id, waiter),
            None => Some(Err(SourceError::NoSearch)),
        }
    }

    /// The file of the result `id`, if it is kept; never waits (`Images::kept`).
    pub fn kept_image(&self, id: u64) -> Option<Arc<Fetched>> {
        self.pictures()?.kept(id)
    }

    /// Marks the picture of the result `id` of the search on screen unavailable: its file is kept in the marks folder
    /// first (`Marks::insert`), then the results of its file come off the grid (on the grid already, or as they come in),
    /// and the searches after this one drop them as they come in. Nothing is marked when the picture is not kept or cannot
    /// be saved; the error says which.
    pub fn mark(&self, id: u64) -> Result<(), MarkError> {
        let pictures = self.pictures().ok_or(MarkError::Picture(SourceError::NoSearch))?;
        let picture = pictures.get_known(id).map_err(MarkError::Picture)?;
        self.marks.insert(&picture).map_err(|e| MarkError::NotSaved {
            path: self.marks.folder().map(|dir| dir.display().to_string()).unwrap_or_default(),
            error: e.to_string(),
        })?;
        pictures.mark(picture.hash);
        Ok(())
    }

    /// Unmarks every picture (see [`Marks::clear`]).
    pub fn clear_marks(&self) {
        self.marks.clear();
    }

    /// How many pictures are marked.
    pub fn mark_count(&self) -> usize {
        self.marks.count()
    }

    /// No search or save starts from now on, the files' fetches take no more results, and a save stops before its next
    /// file. Waits up to `wait` for the running search or save to end; false when one still ran after it. The fetches are
    /// not waited for: a download in flight is cut short at its next read, and nothing waiting for it is held up
    /// (`Images::stop`). No thread of the images is joined.
    pub fn stop(&self, wait: Duration) -> bool {
        lock(&self.shared).closed = true;
        if let Some(pictures) = self.pictures() {
            pictures.stop();
        }
        let deadline = Instant::now() + wait;
        loop {
            if !lock(&self.shared).busy {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Where the save dialog opens: the folder saved into last (`yandex_folder`) while it exists, or else the photo's
    /// folder. None when there is neither. In the form that reaches the folder exactly (`disk_path`); the dialog starts
    /// at the nearest folder the shell can name (`pg_platform::picker::start_folder`).
    pub fn start_folder(&self, prefs: &PrefStore) -> Option<PathBuf> {
        let last = prefs.get().yandex_folder.map(|folder| disk_path(PATH_RULES, &folder));
        if let Some(last) = last.filter(|last| last.is_dir()) {
            return Some(last);
        }
        let photo = lock(&self.shared).photo.clone();
        photo.parent().map(Path::to_path_buf)
    }

    /// Save the picked `hits` into `folder`, one file each, named after the photo, from the files the search kept. The
    /// folder is remembered in the preferences for the next save, whether or not every save works. False when nothing
    /// is picked, a search or a save is running, or the search has stopped (nothing changes); an error when its thread couldn't start (nothing
    /// is written, and nothing stays busy). The save's outcome comes from [`Search::poll`]. A save the close cut short
    /// records what it left unwritten in `inbox` (`Notice::YandexSaveUnfinished`).
    pub fn save(&self, prefs: &PrefStore, inbox: Arc<Inbox>, hits: Vec<Hit>, folder: PathBuf) -> io::Result<bool> {
        if hits.is_empty() {
            return Ok(false);
        }
        let stem = {
            let mut s = lock(&self.shared);
            if s.busy || s.closed {
                return Ok(false);
            }
            s.busy = true;
            s.status = Some(YandexStatus::Working(YandexPhase::Saving { files: hits.len() }));
            stem_of(&s.photo)
        };
        self.changes.publish(());
        // A preferences file that can't be written keeps the folder in memory for this run, and its write posts the
        // notice; the save goes on.
        #[expect(
            clippy::disallowed_methods,
            reason = "the folder the user picked, kept as they gave it: the preference has always been that"
        )]
        let chosen = rule_path_of(&folder);
        // The change is in memory now; its file is written by the save's worker, off the caller's thread.
        let folder_save = chosen.map(|chosen| prefs.change(|p| p.yandex_folder = Some(chosen)));
        let shared = self.shared.clone();
        let changes = self.changes.clone();
        let pictures = self.pictures();
        self.spawn_worker("yandex-save", move || {
            if let Some(folder_save) = folder_save {
                folder_save.write();
            }
            // A panic here is logged (the hook), and the save ends with a status, so `busy` is always cleared.
            let outcome = pg_jobs::panics::catch(AssertUnwindSafe(|| match pictures {
                Some(pictures) => save_all(&hits, &stem, &folder, &pictures, &shared, &changes),
                None => (save_refused(&hits, &folder, SourceError::NoSearch), 0),
            }));
            let status = match outcome {
                Ok((saved, unfinished)) => {
                    // Recorded before `busy` is cleared, so the close (which waits for the save) lands it in the inbox.
                    if unfinished > 0 {
                        let written = u64::try_from(saved.written).unwrap_or(u64::MAX);
                        inbox.post_notice(Notice::YandexSaveUnfinished { written, unfinished });
                    }
                    YandexStatus::Saved(saved)
                }
                Err(_) => YandexStatus::Panicked,
            };
            let mut s = lock(&shared);
            s.status = Some(status);
            s.busy = false;
            drop(s);
            changes.publish(());
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_that_cannot_start_clears_busy_and_the_status() {
        let search = Search::default();
        {
            let mut s = lock(&search.shared);
            s.busy = true;
            s.status = Some(YandexStatus::Working(YandexPhase::Starting));
        }
        let refused = search.spawn_with(|| {}, |_work| Err(io::Error::other("no threads left")));
        assert!(matches!(refused, Err(ref e) if e.to_string() == "no threads left"));
        let s = lock(&search.shared);
        assert!(!s.busy, "the next search or save may start");
        assert!(s.status.is_none(), "no status is left for a search that never ran");
    }

    #[test]
    fn a_stopped_search_starts_nothing() {
        let search = Search::default();
        assert!(search.stop(Duration::ZERO), "nothing ran");
        let check: Check = Arc::new(|_| {
            Ok(images::Picture { grid: Vec::new(), size: (1, 1), animated: false, orientation: Orientation::UPRIGHT })
        });
        let make: Factory = Arc::new(|| Err(SourceError::Closed));
        assert!(matches!(search.start(Path::new("photo.jpg"), make, check), Ok(false)));
        assert!(!lock(&search.shared).busy);
    }

    #[test]
    fn a_thread_that_starts_runs_its_work() {
        let search = Search::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let started = search.spawn_with(
            move || {
                tx.send(()).unwrap();
            },
            |work| thread::Builder::new().spawn(work).map(drop),
        );
        assert!(matches!(started, Ok(true)));
        assert!(rx.recv_timeout(std::time::Duration::from_secs(10)).is_ok(), "the work ran on its thread");
    }

    /// A reader that fails: what the photo's file gives past the bytes a test lets be read.
    struct Refuses;

    impl Read for Refuses {
        fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("read past the sniffed bytes"))
        }
    }

    /// The state of a file of `len` bytes, last modified `secs` seconds after the epoch.
    fn state(len: usize, secs: u64) -> PhotoState {
        PhotoState { len: count_u64(len), modified: SystemTime::UNIX_EPOCH + Duration::from_secs(secs) }
    }

    /// The photo of a file that holds `bytes` and does not change.
    fn unchanged(bytes: &[u8]) -> Result<Vec<u8>, SearchError> {
        photo_bytes(bytes, |_| Ok(state(bytes.len(), 1)))
    }

    /// The photo of a file that holds `bytes`, whose state is `before` when it is opened and `after` once it is read.
    fn changed(bytes: &[u8], before: PhotoState, after: PhotoState) -> Result<Vec<u8>, SearchError> {
        let opened = std::cell::Cell::new(false);
        photo_bytes(bytes, |_| Ok(if opened.replace(true) { after } else { before }))
    }

    #[test]
    fn a_still_image_is_sent_as_it_is() {
        let png = pg_codec::fixtures::png_rgb(2, 2, &[10; 12]).unwrap();
        assert_eq!(unchanged(&png).unwrap(), png);
    }

    #[test]
    fn a_photo_that_changed_while_it_was_read_is_unreadable() {
        let png = pg_codec::fixtures::png_rgb(2, 2, &[10; 12]).unwrap();
        let (len, longer) = (png.len(), png.len() + 1);
        for (what, before, after) in [
            ("it was cut short before its end was read", state(longer, 1), state(longer, 1)),
            ("it grew before its end was read", state(len - 1, 1), state(len, 2)),
            ("it grew after its end was read", state(len, 1), state(longer, 1)),
            ("it was rewritten at the same length", state(len, 1), state(len, 2)),
        ] {
            match changed(&png, before, after) {
                Err(SearchError::Unreadable(why)) => {
                    assert!(why.contains("changed while it was read"), "{what}: {why}");
                }
                other => panic!("{what}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_photo_is_read_from_its_file() {
        let folder = pg_testkit::run_folder("scratch_app", "yandex-photo").unwrap();
        let png = pg_codec::fixtures::png_rgb(2, 2, &[10; 12]).unwrap();
        let path = folder.join("photo.png");
        std::fs::write(&path, &png).unwrap();
        assert_eq!(read_photo(&path).unwrap(), png);
        pg_testkit::remove_app_folder(&folder).unwrap();
    }

    #[test]
    fn a_video_is_refused_on_its_first_bytes() {
        // An MP4's start (a `ftyp` box), and then a file that fails if it is read further.
        let head: &[u8] = b"\0\0\0\x18ftypmp42\0\0\0\0";
        assert_eq!(head.len(), 16);
        assert!(matches!(photo_bytes(head.chain(Refuses), |_| Ok(state(17, 1))), Err(SearchError::NotStill)));
        assert!(matches!(unchanged(b""), Err(SearchError::NotStill)), "an empty file too");
    }

    #[test]
    fn a_tiff_is_sent_as_a_jpeg_of_its_size() {
        let rgb: Vec<u8> = (0..6 * 4).flat_map(|_| [30u8, 120, 220]).collect();
        let tiff = pg_codec::fixtures::tiff_rgb(6, 4, &rgb).unwrap();
        let sent = unchanged(&tiff).unwrap();
        assert_eq!(Format::sniff(&sent), Some(Format::Jpeg));
        let mut decoder = pg_codec::decode::Decoder::new().unwrap();
        let decoded = pg_render::display::decode(
            &mut decoder,
            &sent,
            pg_codec::decode::MinSize::Full,
            pg_model::turns::Turns::NONE,
        )
        .unwrap();
        assert_eq!((decoded.info.format, decoded.image.width, decoded.image.height), (Format::Jpeg, 6, 4));
    }

    #[test]
    fn a_tiff_that_doesnt_decode_is_undecodable() {
        let mut broken = b"II\x2a\x00".to_vec();
        broken.extend_from_slice(&[0xFF; 32]);
        assert!(matches!(unchanged(&broken), Err(SearchError::Undecodable(_))));
    }

    #[test]
    fn a_missing_photo_is_unreadable() {
        let folder = pg_testkit::run_folder("scratch_app", "yandex-missing").unwrap();
        assert!(matches!(read_photo(&folder.join("gone.jpg")), Err(SearchError::Unreadable(_))));
        pg_testkit::remove_app_folder(&folder).unwrap();
    }

    /// The searches of one service share one gate: every connection's result files take their slots from it.
    #[test]
    fn every_search_of_a_service_counts_its_files_on_one_gate() {
        let dir = pg_testkit::run_folder("scratch_app", "yandex-gate").unwrap();
        std::fs::write(dir.join("upload.json"), "{}").unwrap();
        std::fs::write(dir.join("other_sizes.html"), "").unwrap();
        let gate = Gate::new(PER_SERVER);
        let make = replay(&dir, gate.clone());
        let first = make().unwrap();
        let second = make().unwrap();
        assert!(Arc::ptr_eq(first.fetch.gate(), &gate));
        assert!(Arc::ptr_eq(second.fetch.gate(), &gate));
        pg_testkit::remove_app_folder(&dir).unwrap();
    }
}
