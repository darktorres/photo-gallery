//! The state of the `AnimationPlayer` QObject: the bridge's backing struct (the file played, whether it plays, the sink
//! and the player).

use cxx::UniquePtr;
use cxx_qt_lib::QString;
use pg_client::revision::Revisions;
use pg_model::player::PlayerError;
use pg_render::player::{Player, Sink};

use crate::bridges::frame_sink_bridge::ffi::SinkRef;
use crate::frame_sink::Frames;

/// An animation's sink: its frames go to the video sink (`Frames`), and the player's failures to `report`, which its owner
/// makes on the window's thread (an `AnimationPlayer`'s `playerError`, or a result player's): a failure of a run that is no
/// longer the one played is dropped there.
pub struct Watched {
    frames: Frames,
    report: Box<dyn Fn(String) + Send + Sync>,
}

impl Watched {
    /// A sink for `frames`, whose failures go to `report`.
    pub fn new(frames: Frames, report: Box<dyn Fn(String) + Send + Sync>) -> Watched {
        Watched { frames, report }
    }
}

impl Sink for Watched {
    fn present(&self, width: u32, height: u32, rgba: &[u8]) {
        self.frames.present(width, height, rgba);
    }

    fn failed(&self, error: PlayerError) {
        (self.report)(pg_wording::player_error(&error));
    }

    fn close(&self) {
        self.frames.close();
    }
}

/// The file played, its sink, and the player playing it into the sink (whose failures are its `playerError`).
pub struct AnimationPlayerRust {
    /// The file played, as QML's `real` (0 for none).
    pub file_id: f64,
    /// Whether the animation plays (false: paused). The worker follows it.
    pub playing: bool,
    /// The video sink the frames go to, once QML gives one.
    pub sink: Option<UniquePtr<SinkRef>>,
    /// The player running the file's frames into `sink`: none while the file is not started.
    pub worker: Option<Player<Watched>>,
    /// Why the file can't be played (empty for none), as `playerError` shows it.
    pub player_error: QString,
    /// The height the frames are shown at, in pixels (0 for the file's own size).
    pub height: i32,
    /// The revision of the last start: a file's path that arrives for an earlier start is dropped.
    pub starts: Revisions,
}

/// The state of a `ResultAnimationPlayer`: the result's URL, the sink, the player playing it into the sink, and the
/// generation of the run (a failure of a run that is no longer the one played is dropped).
#[derive(Default)]
pub struct ResultAnimationPlayerRust {
    /// The result's URL (`image://yandex/<id>/original`), empty for none.
    pub url: QString,
    /// The video sink the frames go to, once QML gives one.
    pub sink: Option<UniquePtr<SinkRef>>,
    /// The player running the result's frames into `sink`: none while there is no run.
    pub worker: Option<Player<Watched>>,
    /// Why the result can't be played (empty for none), as `playerError` shows it.
    pub player_error: QString,
    /// The run's generation: bumped on each restart, so a failure of an older run is dropped.
    pub generation: u64,
    /// The height the frames are shown at, in pixels (0 for the file's own size).
    pub height: i32,
}

impl Default for AnimationPlayerRust {
    fn default() -> Self {
        Self {
            file_id: 0.0,
            playing: true,
            sink: None,
            worker: None,
            player_error: QString::default(),
            height: 0,
            starts: Revisions::default(),
        }
    }
}
