//! What the app is opened with: the data folders (`pg_library::layout::Layout`), the thumbnail cache's cap, where
//! the Yandex search gets its calls, and the mount table the catalog's locations are opened by. The
//! environment is read here, once (`from_env`); the owner may change a field before the app is opened.

use std::path::Path;
use std::sync::Arc;

use pg_library::layout::Layout;
use pg_platform::mounts::{MountSource, MountTable, Mounts, SystemReader};

use crate::library::StartConfig;
use crate::yandex::YandexSource;

/// Where the volumes are mounted, for the app: the system's table, which the watch's thread reads as the app opens (the open
/// does not wait for it) and follows as drives come and go; a source and reader a caller made (a test's fake drives, a
/// platform's own); or a holder a caller made, which nothing changes.
pub enum MountsSource {
    /// The system's mounted volumes, read with the platform's listing and identity read, and followed through the platform's
    /// source of volume events (`pg_platform::mounts::system_source`). Where the platform has none, the drives are read when
    /// the app asks.
    System,
    /// A source of volume events and the reader of its volumes, taken once when the app opens. The app starts its mount
    /// watch from them, so a test with a fake source runs the whole path.
    Injected(MountParts),
    /// A holder the caller has (`Mounts::fixed`, or `Mounts::with_writer` for a test that changes it itself): the app opens
    /// no writer of its own, and the holder's table is the one every part of the app reads.
    Fixed(Arc<Mounts>),
}

/// A source of volume events and the reader of the volumes it reports (see [`MountsSource::Injected`]).
pub struct MountParts {
    /// The source of volume events.
    pub source: Box<dyn MountSource>,
    /// The reader of the volumes, with its listing and identity read.
    pub reader: SystemReader,
}

impl std::fmt::Debug for MountsSource {
    /// The variant only: a holder's table is large, and the settings' text should not carry it.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MountsSource::System => f.write_str("System"),
            MountsSource::Injected(_) => f.write_str("Injected(..)"),
            MountsSource::Fixed(_) => f.write_str("Fixed(..)"),
        }
    }
}

/// The app's settings as the app starts with them: the layout of its data folders and the choices the user has made.
#[derive(Debug)]
pub struct Config {
    /// The data folders and the files in them (`PG_HOME`, or the default): the catalog folder, the preferences
    /// (`gallery.json`), the run logs (`Layout::logs_dir`), SQLite's aliases.
    pub layout: Layout,
    /// The thumbnail cache's cap; `None` keeps the cap the cache has.
    pub thumb_cap: Option<pg_model::cache::ThumbCap>,
    /// Where the Yandex search gets its calls: Yandex, unless the front end was given a recorded session.
    pub yandex: YandexSource,
    /// How the library's job starts: its settings (the pinned counts, the passes a round runs) and whether its writer runs.
    /// The app's default runs the writer; a headless run turns it off (`StartConfig::writer`).
    pub start: StartConfig,
    /// Where the volumes are mounted: the system's table, or a holder of a test's drives. Every part of the app opens the
    /// catalog's locations by it.
    pub mounts: MountsSource,
}

impl Config {
    /// The configuration of the environment (`PG_HOME`, `PG_CATALOG_DIR`, `PG_PREFS`, and the platform's default folder).
    /// An error when no folder can be found for the data.
    pub fn from_env() -> Result<Config, String> {
        Ok(Config::from_layout(Layout::resolve(pg_env::process)?))
    }

    /// The configuration of a resolved layout, with the thumbnail cache's cap unset, the live Yandex search and the
    /// system's mounts (read as the app opens, not here).
    pub fn from_layout(layout: Layout) -> Config {
        Config::with_mounts(layout, MountsSource::System)
    }

    /// The configuration of everything under one `home` folder, as the defaults give it (for tests and scratch runs). Its
    /// volumes are a table nobody has read: every volume reads online until a test gives it drives.
    pub fn in_home(home: &Path) -> Config {
        let unread = Mounts::fixed(MountTable::unknown(pg_platform::native::PATH_RULES));
        Config::with_mounts(Layout::in_home(home), MountsSource::Fixed(unread))
    }

    /// The configuration of `layout` with `mounts`, and the defaults for the rest.
    fn with_mounts(layout: Layout, mounts: MountsSource) -> Config {
        Config { layout, thumb_cap: None, yandex: YandexSource::Live, start: StartConfig::default(), mounts }
    }
}
