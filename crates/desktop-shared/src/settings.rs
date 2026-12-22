//! What the window remembers. Every preference is `pg_app`'s, in one file (`gallery.json` in the data folder,
//! `PG_PREFS` overrides), so it outlives a catalog rebuild: `app::get().prefs()` reads it and `app::get().prefs().update`
//! changes and saves it. These properties hold no copy: each reads the preferences as they are and writes through them.
//! Nothing goes to the registry or `%LOCALAPPDATA%`, and nothing of ours is kept on C:.

use crate::bridges::settings_bridge::qobject;

use core::pin::Pin;

use cxx_qt_lib::QString;

use pg_desktop_core::{app, worker};
use pg_model::filter_style::FilterStyle;

use std::path::Path;

/// The file URL of an absolute folder path: `file:///C:/...`, each part percent-encoded, so a space or a `#` in a name is
/// kept and the drive's colon is part of the path. `None` for a path that is not absolute.
pub fn file_url(dir: &Path) -> Option<String> {
    url::Url::from_file_path(dir).ok().map(|url| url.to_string())
}

/// Change the preferences and save them. The change is in memory at once, and the file is written on the window's
/// writes (`worker`). A save that fails is a note on the app's bus (the window prints it), and the change holds in
/// memory until the app closes.
fn change_prefs(change: impl FnOnce(&mut pg_app::Prefs)) {
    save_prefs(app::get().prefs(), change);
}

/// Changes the preferences: the change is in memory at once, and the file is written on the window's writes (`worker`),
/// off the Qt thread. A failed write is posted as a notice by `PrefSave::write`, so the result needs no handling here.
pub fn save_prefs(prefs: &pg_app::PrefStore, change: impl FnOnce(&mut pg_app::Prefs)) {
    let save = prefs.change(change);
    worker::run(move || {
        if let Err(e) = save.write() {
            tracing::warn!("the preferences were not saved: {e}");
        }
    });
}

/// Saves a detection choice, when it differs from the stored one (`stored`), and tells the job, which ends the pass that
/// it turns off (after its batch). False when the choice is already `value`.
fn save_detect(stored: bool, value: bool, change: impl FnOnce(&mut pg_app::Prefs)) -> bool {
    if stored == value {
        return false;
    }
    change_prefs(change);
    app::get().library().set_features(app::get().prefs().get().features());
    true
}

impl qobject::Settings {
    /// The `write_back` preference, as stored.
    pub fn read_write_back(&self) -> bool {
        app::get().prefs().get().write_back
    }

    /// The `real_size` preference, as stored.
    pub fn read_real_size(&self) -> bool {
        app::get().prefs().get().real_size
    }

    /// Saves the `write_back` preference, and says so to QML when it changed.
    pub fn set_write_back_saved(self: Pin<&mut Self>, value: bool) {
        if app::get().prefs().get().write_back != value {
            change_prefs(|p| p.write_back = value);
            self.write_back_changed();
        }
    }

    /// Saves the `real_size` preference, and says so to QML when it changed.
    pub fn set_real_size_saved(self: Pin<&mut Self>, value: bool) {
        if app::get().prefs().get().real_size != value {
            change_prefs(|p| p.real_size = value);
            self.real_size_changed();
        }
    }

    /// The `detect_borders` preference: whether the border detection is on.
    pub fn read_detect_borders(&self) -> bool {
        app::get().prefs().get().detect_borders
    }

    /// The `detect_duplicates` preference: whether the duplicate detection is on.
    pub fn read_detect_duplicates(&self) -> bool {
        app::get().prefs().get().detect_duplicates
    }

    /// Saves the `detect_borders` preference, and says so to QML when it changed.
    pub fn set_detect_borders_saved(self: Pin<&mut Self>, value: bool) {
        if save_detect(app::get().prefs().get().detect_borders, value, |p| p.detect_borders = value) {
            self.detect_borders_changed();
        }
    }

    /// Saves the `detect_duplicates` preference, and says so to QML when it changed.
    pub fn set_detect_duplicates_saved(self: Pin<&mut Self>, value: bool) {
        if save_detect(app::get().prefs().get().detect_duplicates, value, |p| p.detect_duplicates = value) {
            self.detect_duplicates_changed();
        }
    }

    /// The `thumb_cache` preference: whether the thumbnail cache is on.
    pub fn read_thumb_cache(&self) -> bool {
        app::get().prefs().get().thumb_cache
    }

    /// Saves the choice and sets the cache's gate to it at once. The job runs a round: the thumbnail pass resumes from
    /// its checkpoint when the cache is back on, and a round while it is off skips that pass.
    pub fn set_thumb_cache_saved(self: Pin<&mut Self>, value: bool) {
        if app::get().prefs().get().thumb_cache != value {
            change_prefs(|p| p.thumb_cache = value);
            app::get().thumbs().set_suspended(!value);
            app::get().library().wake_job();
            self.thumb_cache_changed();
        }
    }

    /// The filter panel's style for this run: a start's `--filter-style`, else the saved choice, as its index in
    /// `FilterStyle::ALL` (the panel's style menu lists them in that order).
    pub fn read_filter_style(&self) -> i32 {
        crate::controller::with(|c| c.panels().filter_style().index())
    }

    /// Saves the style the user chose, and sets it for the run (replacing a start's). The panel is told at once. An index that
    /// is no style is ignored.
    pub fn set_filter_style_saved(self: Pin<&mut Self>, index: i32) {
        let Some(style) = FilterStyle::from_index(index) else {
            return;
        };
        let shown = crate::controller::with(|c| c.panels().filter_style());
        if app::get().prefs().get().filter_style != style {
            change_prefs(|p| p.filter_style = style);
        }
        if shown != style {
            crate::controller::set_filter_style(style);
            self.filter_style_changed();
        }
    }

    /// How many pictures the Yandex marks hold, as Qt's int.
    pub fn read_yandex_mark_count(&self) -> i32 {
        pg_desktop_core::rows::qt_int(app::get().yandex().mark_count())
    }

    /// The marked pictures' folder as the disk has it: empty when the marks are kept in memory.
    pub fn read_yandex_marks_folder(&self) -> QString {
        match app::get().yandex().marks_dir() {
            Some(dir) => QString::from(&dir.display().to_string()),
            None => QString::default(),
        }
    }

    /// The same folder as a file URL, for `Qt.openUrlExternally` (see [`file_url`]); empty when the marks are kept in
    /// memory.
    pub fn read_yandex_marks_folder_url(&self) -> QString {
        match app::get().yandex().marks_dir().as_deref().and_then(file_url) {
            Some(url) => QString::from(&url),
            None => QString::default(),
        }
    }

    /// Clears the Yandex marks, and says so to QML (its count).
    pub fn clear_yandex_marks(self: Pin<&mut Self>) {
        app::get().yandex().clear_marks();
        self.yandex_mark_count_changed();
    }

    /// Tells QML the Yandex mark count changed, so it reads the count again.
    pub fn refresh_yandex_mark_count(self: Pin<&mut Self>) {
        self.yandex_mark_count_changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder whose name has a space and a `#` is a file URL that starts with `file:///` and keeps both, encoded.
    #[test]
    fn a_folder_path_is_a_file_url_with_each_part_encoded() {
        let dir =
            pg_testkit::run_folder("scratch_desktop", "file-url").expect("a scratch folder").join("marks folder #1");
        let url = file_url(&dir).expect("an absolute path has a file URL");
        assert!(url.starts_with("file:///"), "{url}");
        assert!(url.ends_with("marks%20folder%20%231"), "{url}");
    }

    /// A relative path has no file URL: the property is then empty, and the open does nothing.
    #[test]
    fn a_relative_path_has_no_file_url() {
        assert_eq!(file_url(Path::new("marks")), None);
    }
}
