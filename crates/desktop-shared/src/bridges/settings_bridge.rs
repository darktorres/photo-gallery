//! The cxx-qt bridge of [`crate::settings`]: the declarations alone, so that the allow the macro's output needs is
//! on this module's line in `bridges.rs`, not on anything written here.

use crate::bridges::settings_state::SettingsRust;

/// The `Settings` QObject: the remembered preferences, read and written by the QML.
#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// The Qt string the settings' folder paths and URLs are passed as.
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        /// Write ratings and turns into the files too (on by default); off keeps them in the catalog only.
        #[qproperty(bool, write_back, cxx_name = "writeBack", READ = read_write_back, WRITE = set_write_back_saved, NOTIFY, FINAL)]
        /// The viewer opens images at 1:1 instead of fitted (a rating app's Real Size), across images and runs.
        #[qproperty(bool, real_size, cxx_name = "realSize", READ = read_real_size, WRITE = set_real_size_saved, NOTIFY, FINAL)]
        /// Detect the borders of the files, in the background (on by default). Off: the borders pass waits.
        #[qproperty(bool, detect_borders, cxx_name = "detectBorders", READ = read_detect_borders, WRITE = set_detect_borders_saved, NOTIFY, FINAL)]
        /// Detect the duplicates (on by default): the Hashes pass hashes the files and the pairing pass pairs them. Off: both wait.
        #[qproperty(bool, detect_duplicates, cxx_name = "detectDuplicates", READ = read_detect_duplicates, WRITE = set_detect_duplicates_saved, NOTIFY, FINAL)]
        /// Keep the grid's thumbnails in the thumbnail cache (on by default). Off: every thumbnail is decoded from its original.
        #[qproperty(bool, thumb_cache, cxx_name = "thumbCache", READ = read_thumb_cache, WRITE = set_thumb_cache_saved, NOTIFY, FINAL)]
        /// The filter panel's style, as its index in the styles' order (lines, split, icons, bars, rows, menus, search). A start's
        /// `--filter-style` shows its own style for that run; choosing one saves it.
        #[qproperty(i32, filter_style, cxx_name = "filterStyle", READ = read_filter_style, WRITE = set_filter_style_saved, NOTIFY, FINAL)]
        /// How many pictures are marked unavailable on Yandex's results.
        #[qproperty(i32, yandex_mark_count, cxx_name = "yandexMarkCount", READ = read_yandex_mark_count, NOTIFY, FINAL)]
        /// The folder the marked unavailable pictures are kept in, as the path the disk has (empty when they are kept in memory).
        #[qproperty(QString, yandex_marks_folder, cxx_name = "yandexMarksFolder", READ = read_yandex_marks_folder, FINAL)]
        /// The same folder as a file URL, for `Qt.openUrlExternally` (empty when the marks are kept in memory).
        #[qproperty(QString, yandex_marks_folder_url, cxx_name = "yandexMarksFolderUrl", READ = read_yandex_marks_folder_url, FINAL)]
        type Settings = super::SettingsRust;
    }

    unsafe extern "RustQt" {
        fn read_write_back(self: &Settings) -> bool;
        fn read_real_size(self: &Settings) -> bool;
        fn read_detect_borders(self: &Settings) -> bool;
        fn read_detect_duplicates(self: &Settings) -> bool;
        fn read_thumb_cache(self: &Settings) -> bool;
        fn read_filter_style(self: &Settings) -> i32;
        fn read_yandex_mark_count(self: &Settings) -> i32;
        fn read_yandex_marks_folder(self: &Settings) -> QString;
        fn read_yandex_marks_folder_url(self: &Settings) -> QString;

        /// Unmark every picture: the results they hid are shown again in the searches after this one.
        #[qinvokable]
        #[cxx_name = "clearYandexMarks"]
        fn clear_yandex_marks(self: Pin<&mut Settings>);

        /// Announce the mark count again: the Yandex panel marks pictures, which this object is not told of.
        #[qinvokable]
        #[cxx_name = "refreshYandexMarkCount"]
        fn refresh_yandex_mark_count(self: Pin<&mut Settings>);
        fn set_write_back_saved(self: Pin<&mut Settings>, value: bool);
        fn set_real_size_saved(self: Pin<&mut Settings>, value: bool);
        fn set_detect_borders_saved(self: Pin<&mut Settings>, value: bool);
        fn set_detect_duplicates_saved(self: Pin<&mut Settings>, value: bool);
        fn set_thumb_cache_saved(self: Pin<&mut Settings>, value: bool);
        fn set_filter_style_saved(self: Pin<&mut Settings>, index: i32);
    }
}
