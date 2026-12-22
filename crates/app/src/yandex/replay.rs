//! A recorded Yandex session, standing in for the client: the offline fixture of `gallery --yandex-fixture=<dir>` (the
//! desktop's command line; see `pg_app::yandex::replay`). It is never the default: a search sends the photo to Yandex,
//! so the fixture is used only when that flag names a folder, and the window says so when it starts.
//!
//! The folder holds the answers of one session, as the client read them:
//!
//! - `upload.json`: the upload's answer (`cbir_id`, `sizes.orig.path`).
//! - `other_sizes.html`: the results page the other sizes are read from.
//! - `similar-0.json`, `similar-1.json`, …: the similar endpoint's pages, in order, read up to the first missing number.
//!   A page whose body is Yandex's captcha page (it contains `showcaptcha`) is a captcha, and the list stops there as
//!   it does with the client.
//! - `downloads.tsv`, optional: one line per result file, the URL, a tab, then the file's name in this folder. The
//!   file's bytes are what the save writes; its format is what they sniff as. A URL that has no line is an error.
//!
//! Nothing is read from the network. The files are read once, when the session is opened.

use std::collections::BTreeMap;
use std::path::{Component, Path};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use pg_model::format::Format;
use pg_yandex::{
    Download, Gate, OtherSize, Permit, ResultUrl, Similar, SimilarPage, Upload, YandexError, is_captcha_page,
    parse_other_sizes, parse_similar_page, parse_upload, read_similar_pages,
};

use super::images::Fetch;
use super::source::{Source, SourceError};

/// A recorded session, read into memory.
pub struct Recording {
    upload: String,
    other_sizes: String,
    similar: Vec<String>,
    downloads: BTreeMap<String, Vec<u8>>,
}

impl Recording {
    /// Read the session in `dir`. The error names the file that is missing or can't be read.
    pub fn read(dir: &Path) -> Result<Recording, String> {
        let file = |name: &str| dir.join(name);
        let text = |name: &str| {
            let path = file(name);
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
        };
        let upload = text("upload.json")?;
        let other_sizes = text("other_sizes.html")?;
        let mut similar = Vec::new();
        while let Ok(page) = std::fs::read_to_string(file(format!("similar-{}.json", similar.len()).as_str())) {
            similar.push(page);
        }
        let mut downloads = BTreeMap::new();
        if let Ok(list) = std::fs::read_to_string(file("downloads.tsv")) {
            for line in list.lines().filter(|line| !line.trim().is_empty()) {
                let (url, name) = line.split_once('\t').ok_or_else(|| format!("downloads.tsv: no tab in {line:?}"))?;
                if !is_session_file_name(name) {
                    return Err(format!("downloads.tsv: {name:?} is not a file name in the session folder"));
                }
                let bytes = std::fs::read(file(name)).map_err(|e| format!("{}: {e}", file(name).display()))?;
                *downloads.entry(url.to_string()).or_default() = bytes;
            }
        }
        Ok(Recording { upload, other_sizes, similar, downloads })
    }
}

/// Whether `name` is a file name that stays in the session folder: one plain component, with no separator, colon (a drive
/// prefix such as `C:name`, which `Path::join` resolves against that drive's own folder), root or `..` in it.
fn is_session_file_name(name: &str) -> bool {
    if name.contains(['/', '\\', ':']) {
        return false;
    }
    let mut parts = Path::new(name).components();
    matches!((parts.next(), parts.next()), (Some(Component::Normal(_)), None))
}

/// The source that answers from a recorded session. Its calls are the client's, in the same order.
pub struct Replay {
    recording: Arc<Recording>,
}

impl Replay {
    /// A replay of `recording`, from its start.
    pub fn new(recording: Arc<Recording>) -> Replay {
        Replay { recording }
    }
}

impl Source for Replay {
    fn upload(&mut self, _image: &[u8]) -> Result<Upload, SourceError> {
        Ok(parse_upload(&self.recording.upload)?)
    }

    fn other_sizes(&mut self, _up: &Upload) -> Result<Vec<OtherSize>, SourceError> {
        Ok(parse_other_sizes(&self.recording.other_sizes)?)
    }

    fn similar(&mut self, _up: &Upload, max_pages: u32) -> Result<Similar, SourceError> {
        let recording = &self.recording;
        Ok(read_similar_pages(max_pages, |page| match recording.similar.get(pg_model::num::index(page)) {
            // Past the recorded pages the list is over, as an empty page is for the client.
            None => Ok(SimilarPage { items: Vec::new(), has_next: false }),
            Some(body) if is_captcha_page(body) => Err(YandexError::Captcha),
            Some(body) => parse_similar_page(body),
        })?)
    }
}

/// The recorded result files, standing in for the fetcher's downloads. They take the slot of their server and give it
/// straight back, as a download does with its body read: nothing is on the wire, so nothing is counted for long.
pub struct ReplayFiles {
    recording: Arc<Recording>,
    gate: Arc<Gate>,
}

impl ReplayFiles {
    /// The recorded files of `recording`, fetched through the slots of `gate`.
    pub fn new(recording: Arc<Recording>, gate: Arc<Gate>) -> ReplayFiles {
        ReplayFiles { recording, gate }
    }
}

impl Fetch for ReplayFiles {
    fn gate(&self) -> &Arc<Gate> {
        &self.gate
    }

    fn fetch(&self, url: &ResultUrl, permit: Permit, _cancel: &AtomicBool) -> Result<(Download, Permit), SourceError> {
        // Keyed by the address as the recording has it: `original` is that text, where `as_str` is the normalised one.
        let bytes = self
            .recording
            .downloads
            .get(url.original())
            .ok_or_else(|| SourceError::Recorded(format!("no recorded result file for {}", url.original())))?;
        Ok((Download { bytes: bytes.clone(), format: Format::sniff(bytes) }, permit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::yandex::images::{Check, Images, Picture};
    use crate::yandex::{Hit, Label, find_similar, number, save_all};
    use pg_jobs::events::Bus;
    use pg_model::orientation::Orientation;
    use pg_model::yandex::{RequestError, Saved, SimilarNote};
    use std::sync::Mutex;

    /// Every file decodes, to this size (120×90, not the 714×320 the recorded page states): the check the images take.
    fn accepting() -> Check {
        Arc::new(|_| {
            Ok(Picture { grid: Vec::new(), size: (120, 90), animated: false, orientation: Orientation::UPRIGHT })
        })
    }

    /// A source that records the order of its calls, to check the search's.
    struct Logged {
        inner: Replay,
        calls: Vec<&'static str>,
    }

    impl Source for Logged {
        fn upload(&mut self, image: &[u8]) -> Result<Upload, SourceError> {
            self.calls.push("upload");
            self.inner.upload(image)
        }
        fn other_sizes(&mut self, up: &Upload) -> Result<Vec<OtherSize>, SourceError> {
            self.calls.push("other_sizes");
            self.inner.other_sizes(up)
        }
        fn similar(&mut self, up: &Upload, max_pages: u32) -> Result<Similar, SourceError> {
            self.calls.push("similar");
            self.inner.similar(up, max_pages)
        }
    }

    /// Writes the session the test searches: two similar items on page 0, a captcha on page 1, and the results' files.
    fn write_session(dir: &Path) {
        let other_sizes = r#"<html><body><div class="Root" id="ImagesApp-Q1" data-state="{&quot;initialState&quot;:{&quot;cbirOtherSizes&quot;:{&quot;items&quot;:{&quot;small_dups&quot;:[{&quot;text&quot;:&quot;714×320&quot;,&quot;url&quot;:&quot;https://i.example/a.jpg&quot;}]}}}}"></div></body></html>"#;
        let similar_0 = r#"{"blocks":[{},{"params":{"adapterData":{"serpList":{"items":{"entities":{
            "a":{"pos":0,"url":"/images/search?img_url=https%3A%2F%2Fa.example%2Fone.png","origWidth":640,"origHeight":480,"image":"//t.example/one.jpg"},
            "b":{"pos":1,"url":"/images/search?img_url=https%3A%2F%2Fb.example%2Ftwo.png","origWidth":300,"origHeight":200}
        }},"navi":{"next":"/images/search?p=1"}}}}}]}"#;
        let upload = r#"{"cbir_id":"CBIR1","sizes":{"orig":{"path":"https://avatars.example/orig"}}}"#;
        let files: [(&str, &[u8]); 7] = [
            ("upload.json", upload.as_bytes()),
            ("other_sizes.html", other_sizes.as_bytes()),
            ("similar-0.json", similar_0.as_bytes()),
            ("similar-1.json", b"<html>showcaptcha</html>"),
            ("one.png", b"\x89PNG\r\n\x1a\nresult one"),
            ("a.jpg", b"\xFF\xD8\xFF other size a"),
            ("downloads.tsv", b"https://a.example/one.png\tone.png\nhttps://i.example/a.jpg\ta.jpg\n"),
        ];
        for (name, bytes) in files {
            std::fs::write(dir.join(name), bytes).unwrap();
        }
    }

    #[test]
    fn a_recorded_search_keeps_what_came_before_a_captcha() {
        let dir = pg_testkit::run_folder("scratch_app", "yandex-replay").unwrap();
        write_session(&dir);
        let photo = dir.join("IMG_1234.jpg");
        // A JPEG's start, so the photo sniffs as a still; the recording answers, so the bytes are never decoded.
        std::fs::write(&photo, b"\xFF\xD8\xFF not decoded: the recording answers").unwrap();

        let recording = Arc::new(Recording::read(&dir).unwrap());
        let mut source = Logged { inner: Replay::new(recording.clone()), calls: Vec::new() };
        let shared = Mutex::new(Default::default());
        let changes: Arc<Bus<()>> = Arc::new(Bus::new(16));
        let (mut found, note) = find_similar(&photo, &mut source, &shared, &changes).unwrap();
        number(&mut found, 1);

        assert_eq!(source.calls, ["upload", "other_sizes", "similar"]);
        // No result has a size until its file is in: the 714×320 the page states is not read.
        assert_eq!(found.other.len(), 1);
        assert_eq!((found.other[0].label, found.other[0].size), (Label::OtherSize, None));
        let urls: Vec<&str> = found.similar.iter().map(|h| h.url.as_str()).collect();
        assert_eq!(urls, ["https://a.example/one.png", "https://b.example/two.png"]);
        assert_eq!(found.similar[0].label, Label::Similar(1));
        assert!(matches!(note, Some(SimilarNote::Stopped { shown: 2, error: RequestError::Captcha })));

        // The save path writes the recorded bytes of the results, from the search's images. The other size's name says
        // the size its file decodes to.
        let files = Arc::new(ReplayFiles::new(recording, Gate::new(pg_yandex::PER_SERVER)));
        let pictures = Images::new(files, accepting(), changes.clone(), Arc::default());
        let folder = dir.join("saved");
        std::fs::create_dir_all(&folder).unwrap();
        let hits: Vec<Hit> = found.other.into_iter().chain(found.similar.into_iter().take(1)).collect();
        let (saved, _unfinished): (Saved, u64) =
            save_all(&hits, std::ffi::OsStr::new("IMG_1234"), &folder, &pictures, &shared, &changes);
        assert_eq!((saved.written, saved.failed), (2, 0));
        let written = std::fs::read(folder.join("IMG_1234 (yandex similar 1).png")).unwrap();
        assert_eq!(written, b"\x89PNG\r\n\x1a\nresult one");
        let written = std::fs::read(folder.join("IMG_1234 (yandex 120x90).jpg")).unwrap();
        assert_eq!(written, b"\xFF\xD8\xFF other size a");

        pg_testkit::remove_app_folder(&dir).unwrap();
    }

    #[test]
    fn a_file_name_stays_in_the_session_folder() {
        assert!(is_session_file_name("one.png"));
        let escapes =
            ["", "..", "../x.png", "sub/x.png", "sub\\x.png", "C:x.png", "C:\\x.png", "\\\\server\\x.png", "/x.png"];
        for name in escapes {
            assert!(!is_session_file_name(name), "{name:?} would leave the session folder");
        }
    }

    #[test]
    fn a_replay_without_its_files_says_so_and_sends_nothing() {
        let dir = pg_testkit::run_folder("scratch_app", "yandex-replay-missing").unwrap();
        let why = Recording::read(&dir).err().unwrap();
        assert!(why.contains("upload.json"), "{why}");
        // The search reports the reason as its request failure; no client is made.
        let factory = super::super::replay(&dir, Gate::new(pg_yandex::PER_SERVER));
        assert!(matches!(factory(), Err(SourceError::Recorded(_))));
    }

    /// A recorded file is found by the address as the recording has it, though the address is requested normalised
    /// (`https://a.example` is requested as `https://a.example/`).
    #[test]
    fn a_recorded_file_is_found_by_the_address_as_recorded() {
        let url = ResultUrl::parse("https://a.example").unwrap();
        let mut downloads = BTreeMap::new();
        assert!(downloads.insert("https://a.example".to_string(), b"recorded".to_vec()).is_none());
        let recording =
            Arc::new(Recording { upload: String::new(), other_sizes: String::new(), similar: Vec::new(), downloads });
        let gate = Gate::new(pg_yandex::PER_SERVER);
        let permit = gate.try_acquire(url.server()).unwrap();
        let files = ReplayFiles::new(recording, gate);
        assert_eq!(files.fetch(&url, permit, &AtomicBool::new(false)).unwrap().0.bytes, b"recorded");
    }
}
