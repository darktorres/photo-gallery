//! The state of the `YandexSearch` QObject: the bridge's backing struct (the results of the app's search, and the preview).

use std::collections::BTreeMap;
use std::path::PathBuf;

use cxx_qt_lib::QString;
use pg_app::yandex::Hit;
use pg_client::layout::Frame;
use pg_client::results::Results;
use pg_client::revision::Revisions;

/// The `YandexSearch` QObject's backing struct.
#[derive(Default)]
pub struct YandexSearchRust {
    /// Whether the search or a save is running (`busy`).
    pub busy: bool,
    /// The status line's text.
    pub status: QString,
    /// Yandex's results page for the search on screen (`""` while there is none).
    pub search_page_url: QString,
    /// How many results are in the other sizes' group.
    pub other_count: i32,
    /// How many results are in the similar images' group.
    pub similar_count: i32,
    /// How many results are picked to be saved, in all.
    pub picked_count: i32,
    /// How many results of the other sizes' group are picked.
    pub other_picked: i32,
    /// How many results of the similar images' group are picked.
    pub similar_picked: i32,
    /// The result the preview shows (-1: none).
    pub preview_item: i32,
    /// The preview's picture URL (`""` for none).
    pub preview_url: QString,
    /// The URL of the previous result's picture, which the preview loads ahead (`""` when there is none).
    pub preview_prev_url: QString,
    /// The URL of the next result's picture, which the preview loads ahead (`""` when there is none).
    pub preview_next_url: QString,
    /// The preview item's file width in pixels (0 until the file is in).
    pub preview_width: i32,
    /// The preview item's file height in pixels (0 until the file is in).
    pub preview_height: i32,
    /// Whether the preview item is picked.
    pub preview_picked: bool,
    /// The URL of the preview item's original when it is an animation, `""` for a still.
    pub preview_animation_url: QString,
    /// Whether the preview item's frames are mirrored before their turns (its EXIF orientation).
    pub preview_mirrored: bool,
    /// The quarter turns of the preview item's file (its EXIF orientation).
    pub preview_turns: i32,
    /// The width the results are laid out in (the panel's list width).
    pub layout_width: f64,
    /// The height of the other sizes' block of frames.
    pub other_height: f64,
    /// The height of the similar images' block of frames.
    pub similar_height: f64,
    /// Whether the change pump runs: it starts with the first search or save, which subscribes before it starts one.
    pub pump: bool,
    /// The revision of the last photo asked for by a file id (`search_file`): a path that arrives after a newer request is
    /// dropped.
    pub file_reads: Revisions,
    /// The other sizes, then the similar images, as the latest search found them, and their picks.
    pub results: Results<Hit>,
    /// How many of `results` were taken off the grid since they were shown (their files died), summed over the polls that
    /// took them: the count the status line reports. Starts again with each new set of results.
    pub dropped: usize,
    /// Each result's frame in the panel's layout (`relayout`), by its index in `results`.
    pub frames: Vec<Frame>,
    /// The photo the panel is for: the one its last search was asked for, whose results and picks it shows.
    pub photo: Option<PathBuf>,
    /// The photo the app's latest accepted search is for. The panel shows that search's results, progress and status only
    /// while it is the panel's photo (`photo == searched`): a search of another photo never lands under this one.
    pub searched: Option<PathBuf>,
    /// The picks of each photo the panel showed, by the ids of its results: kept across a close and a reopen of that
    /// photo, and put back on its results when they come in (`restore_picks`).
    pub picks: BTreeMap<PathBuf, Vec<u64>>,
}
