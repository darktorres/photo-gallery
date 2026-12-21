//! The lines as typed values: each [`Message`] names its entry (`id`) and sets its values (`args`), and
//! [`render`] words it.

use fluent_bundle::FluentArgs;
use pg_model::notice::{Notice, Source};
use pg_model::refusal::RefusedReason;

use super::words::{plural_args, shown};

/// A value a message gives its entry (under the field's name), and a sample of it for the tests.
trait Arg {
    fn set<'a>(&'a self, key: &'static str, a: &mut FluentArgs<'a>);
    #[cfg(test)]
    fn sample() -> Self;
}

impl Arg for String {
    fn set<'a>(&'a self, key: &'static str, a: &mut FluentArgs<'a>) {
        a.set(key, self.as_str());
    }
    #[cfg(test)]
    fn sample() -> Self {
        "x".to_string()
    }
}

/// A range's end: a Fluent number, which a locale formats (`NUMBER()`).
impl Arg for f64 {
    fn set<'a>(&'a self, key: &'static str, a: &mut FluentArgs<'a>) {
        a.set(key, *self);
    }
    #[cfg(test)]
    fn sample() -> Self {
        1.5
    }
}

/// A count, for a plural entry (see [`plural_args`]).
impl Arg for usize {
    fn set<'a>(&'a self, key: &'static str, a: &mut FluentArgs<'a>) {
        plural_args(a, key, pg_model::num::count_u64(*self));
    }
    #[cfg(test)]
    fn sample() -> Self {
        1
    }
}

/// A count held as a `u64` (a catalog's, a notice's): the same plural entry as a `usize`.
impl Arg for u64 {
    fn set<'a>(&'a self, key: &'static str, a: &mut FluentArgs<'a>) {
        plural_args(a, key, *self);
    }
    #[cfg(test)]
    fn sample() -> Self {
        1
    }
}

/// The messages, from one table: each variant, its fields and its entry. A field's value is its entry's argument of the
/// same name ([`Arg`]). The notices' title and body and the inbox's categories are added by hand: their entries are
/// their kinds'.
macro_rules! messages {
    ($( $(#[$meta:meta])* $variant:ident $({ $( $(#[$fmeta:meta])* $field:ident: $ty:ty ),* })? => $id:literal, )*) => {
        /// A line of the front end's text: its entry in `locales/en/text.ftl` and the values it words. The variants are the
        /// lines the functions below make; a variant without an entry (or an entry without a variant) fails the test that
        /// lists them.
        #[derive(Clone, Debug, PartialEq)]
        pub enum Message {
            $( $(#[$meta])* $variant $({ $( $(#[$fmeta])* $field: $ty ),* })?, )*
            /// A notice's title (its inbox row, its toast), its locations shown by `places`. Its entry is its kind's
            /// (`msg-notice-<code>-title`).
            NoticeTitle {
                /// The notice.
                notice: Notice,
                /// How the notice's locations are shown (the mount table).
                places: crate::places::Places,
                /// Plain text: the paths are not bidi-isolated (the clipboard's text, which another program pastes).
                plain: bool,
            },
            /// A notice's details (`msg-notice-<code>-body`).
            NoticeBody {
                /// The notice.
                notice: Notice,
                /// How the notice's locations are shown (the mount table).
                places: crate::places::Places,
                /// Plain text: the paths are not bidi-isolated (see `NoticeTitle`).
                plain: bool,
            },
            /// An inbox category's name (`msg-source-<code>`).
            SourceLabel {
                /// The category.
                source: Source,
            },
        }

        impl Message {
            /// The entry this message is worded by in `locales/en/text.ftl`.
            #[expect(
                clippy::unneeded_field_pattern,
                reason = "the macro matches each struct variant's fields by name, with `_`: a `{ .. }` pattern on every variant \
                          trips `unnecessary_rest_pattern` on the unit variants, and a `{ .. }` on the fields' group does not compile \
                          in the macro's repetition"
            )]
            pub fn id(&self) -> &'static str {
                match self {
                    $( Message::$variant $({ $($field: _),* })? => $id, )*
                    Message::NoticeTitle { notice, .. } => notice.title_id(),
                    Message::NoticeBody { notice, .. } => notice.body_id(),
                    Message::SourceLabel { source } => super::notice::source_id(*source),
                }
            }

            /// The values the entry takes.
            fn args(&self) -> FluentArgs<'_> {
                let mut a = FluentArgs::new();
                match self {
                    $( Message::$variant $({ $($field),* })? => { $($( Arg::set($field, stringify!($field), &mut a); )*)? } )*
                    Message::NoticeTitle { notice, places, plain } | Message::NoticeBody { notice, places, plain } => {
                        let nested = super::notice::Nested {
                            refused: &refused_reason,
                            panicked: &file_panicked,
                            isolate: !*plain,
                        };
                        super::notice::args(notice, places, &nested, &mut a);
                    }
                    Message::SourceLabel { .. } => {}
                }
                a
            }

            /// Every variant, with sample values: the test that the entries and the variants match runs on this list.
            #[cfg(test)]
            pub(super) fn samples() -> Vec<Message> {
                let mut messages = vec![ $( Message::$variant $({ $($field: Arg::sample()),* })?, )* ];
                let places = crate::Places::rules(pg_model::rules::PathRules::Windows);
                for notice in Notice::samples() {
                    messages.push(Message::NoticeTitle { notice: notice.clone(), places: places.clone(), plain: false });
                    messages.push(Message::NoticeBody { notice, places: places.clone(), plain: false });
                }
                messages.extend(Source::ALL.into_iter().map(|source| Message::SourceLabel { source }));
                messages
            }
        }
    };
}

messages! {
    /// A still image's type, in the filter line and the info line.
    TypeImage => "msg-type-image",
    /// An animated image's type.
    TypeAnimated => "msg-type-animated",
    /// A video's type.
    TypeVideo => "msg-type-video",
    /// A landscape shape: wider than tall.
    ShapeLandscape => "msg-shape-landscape",
    /// A portrait shape: taller than wide.
    ShapePortrait => "msg-shape-portrait",
    /// A square shape.
    ShapeSquare => "msg-shape-square",
    /// A file imported into the catalog.
    StatusImported => "msg-status-imported",
    /// A file still waiting for its analysis.
    StatusPending => "msg-status-pending",
    /// A file whose import failed.
    StatusFailed => "msg-status-failed",
    /// A file with no border.
    BorderNone => "msg-border-none",
    /// A black border.
    BorderBlack => "msg-border-black",
    /// A white border.
    BorderWhite => "msg-border-white",
    /// A border of a colour.
    BorderColor => "msg-border-color",
    /// A blurred border.
    BorderBlur => "msg-border-blur",
    /// A file with no extension.
    ExtNone => "msg-ext-none",
    /// The filter that shows every file.
    FilterAll => "msg-filter-all",
    /// The filter that lists the rejected files too (the hide is off, and no verdict filter is chosen).
    FilterIncludingRejected => "msg-filter-including-rejected",
    /// The filter that shows the files with duplicates.
    FilterWithDuplicates => "msg-filter-with-duplicates",
    /// The filter that shows the files without duplicates.
    FilterWithoutDuplicates => "msg-filter-without-duplicates",
    /// The filter for files taken within a number of days.
    FilterTaken {
        /// The number of days, as text.
        days: String
    } => "msg-filter-taken",
    /// The filter for files modified within a number of days.
    FilterModified {
        /// The number of days, as text.
        days: String
    } => "msg-filter-modified",
    /// A span of days, `from` and `to` each a day or empty.
    /// A span of days, `from` and `to` each a day or empty.
    FilterDays {
        /// The first day, or empty.
        from: String,
        /// The last day, or empty.
        to: String
    } => "msg-filter-days",
    /// A range with both ends, in its unit: "2–5 MB". The ends are Fluent numbers; the unit is worded already.
    FilterRangeBoth {
        /// The lower end.
        from: f64,
        /// The upper end.
        to: f64,
        /// The unit, worded.
        unit: String
    } => "msg-filter-range-both",
    /// A range from a lower end: "2 MB or more".
    FilterRangeFrom {
        /// The lower end.
        from: f64,
        /// The unit, worded.
        unit: String
    } => "msg-filter-range-from",
    /// A range up to an upper end: "up to 5 MB".
    FilterRangeTo {
        /// The upper end.
        to: f64,
        /// The unit, worded.
        unit: String
    } => "msg-filter-range-to",
    /// The unit of a size, in megabytes.
    UnitMb => "msg-unit-mb",
    /// The unit of a size, in megapixels.
    UnitMp => "msg-unit-mp",
    /// The unit of a length, in seconds.
    UnitSeconds => "msg-unit-seconds",
    /// Between the values of one facet in the filter line.
    FilterListSeparator => "msg-filter-list-separator",
    /// Between the filter line's parts.
    FilterPartSeparator => "msg-filter-part-separator",
    /// The filter for the borders' values.
    FilterBorders {
        /// The border values, as text.
        values: String
    } => "msg-filter-borders",
    /// The filter for the files marked as having borders.
    FilterBordersMarked => "msg-filter-borders-marked",
    /// The filter for the files marked as not having borders.
    FilterBordersNotMarked => "msg-filter-borders-not-marked",
    /// The filter for files whose name matches.
    FilterName {
        /// The name typed, as text.
        name: String
    } => "msg-filter-name",
    /// The badge on a video, with its length.
    BadgeVideo {
        /// The length, as text.
        time: String
    } => "msg-badge-video",
    /// The badge on an animated PNG.
    BadgeApng => "msg-badge-apng",
    /// The info line of a file not imported yet.
    InfoNotImported => "msg-info-not-imported",
    /// A file's dimensions.
    InfoDims {
        /// The width, in pixels, as text.
        width: String,
        /// The height, in pixels, as text.
        height: String
    } => "msg-info-dims",
    /// A file's size, in MB.
    InfoSizeMb {
        /// The size, as text.
        size: String
    } => "msg-info-size-mb",
    /// A file's size, in KB.
    InfoSizeKb {
        /// The size, as text.
        size: String
    } => "msg-info-size-kb",
    /// A size in GB (a copy's, a log's).
    SizeGb {
        /// The size, as text.
        size: String
    } => "msg-size-gb",
    /// The info line that says a file is kept.
    InfoKept => "msg-info-kept",
    /// A file's info line, with its parts.
    InfoLine {
        /// The path, as text.
        path: String,
        /// Its dimensions, as text.
        dims: String,
        /// Its size, as text.
        size: String,
        /// Whether it is kept, as text.
        kept: String,
        /// Its borders, as text.
        borders: String
    } => "msg-info-line",
    /// The class of a border: black.
    ClassBlack => "msg-class-black",
    /// The class of a border: white.
    ClassWhite => "msg-class-white",
    /// The class of a border: a colour.
    ClassColor => "msg-class-color",
    /// The class of a border: blurred.
    ClassBlur => "msg-class-blur",
    /// The borders found on a file.
    BordersInfo {
        /// The sides with borders, as text.
        names: String,
        /// The border's size on the left, as text.
        left: String,
        /// The border's size on the top, as text.
        top: String,
        /// The border's size on the right, as text.
        right: String,
        /// The border's size on the bottom, as text.
        bottom: String,
        /// Whether the borders are marked, as text.
        marked: String
    } => "msg-borders-info",
    /// The borders marked by the user.
    BordersMarked => "msg-borders-marked",
    /// A scan pass's line, with the folder the scan is on.
    PassScan {
        /// The folder, as text.
        folder: String
    } => "msg-pass-scan",
    /// A scan's line: its name (`what`) and the images found so far.
    PassFound {
        /// The scan's name, as text.
        what: String,
        /// The images found so far, as text.
        count: String
    } => "msg-pass-found",
    /// The import pass's name.
    PassImport => "msg-pass-import",
    /// The hashes pass's name.
    PassHashes => "msg-pass-hashes",
    /// The pairing pass's name.
    PassPairing => "msg-pass-pairing",
    /// The borders pass's name.
    PassBorders => "msg-pass-borders",
    /// The crop pass's name.
    PassCrop => "msg-pass-crop",
    /// The thumbnails pass, at a height.
    PassThumbs {
        /// The height, as text.
        height: String
    } => "msg-pass-thumbs",
    /// The placeholders pass's name.
    PassPlaceholders => "msg-pass-placeholders",
    /// The removal pass's name.
    PassRemoving => "msg-pass-removing",
    /// The catalog upgrade's name.
    PassUpgrade => "msg-pass-upgrade",
    /// The catalog rebuild's name.
    PassRebuild => "msg-pass-rebuild",
    /// The catalog's preparation before the app reads it.
    PreparingCatalog => "msg-preparing-catalog",
    /// A preparation step: waiting for another process that prepares the same catalog.
    PrepareWait => "msg-prepare-wait",
    /// A preparation step: checking the file.
    PrepareCheck => "msg-prepare-check",
    /// A preparation step: waiting for the drives to be read.
    PrepareDrives => "msg-prepare-drives",
    /// A preparation step: reading the log a process that ended unexpectedly left.
    PrepareRecover {
        /// The log's size, with its unit.
        size: String
    } => "msg-prepare-recover",
    /// How far a preparation step is, in parts done one after the other: the one it is on, and how many there are.
    PreparePart {
        /// The part the step is on, from 1, as text.
        part: String,
        /// How many parts there are, as text.
        parts: String
    } => "msg-prepare-part",
    /// How far a preparation step is, in bytes.
    PrepareBytes {
        /// What is done, with its unit.
        done: String,
        /// The whole, with its unit.
        total: String
    } => "msg-prepare-bytes",
    /// How far a preparation step is, in hundredths: for rows, whose number is known only by the place of their keys.
    PreparePercent {
        /// The whole percent, as text.
        percent: String
    } => "msg-prepare-percent",
    /// A preparation step: copying the catalog aside.
    PrepareBackup => "msg-prepare-backup",
    /// A preparation step: a schema migration.
    PrepareMigrate {
        /// The schema version the migration starts from, as text.
        from: String,
        /// The schema version it takes the catalog to, as text.
        to: String
    } => "msg-prepare-migrate",
    /// A preparation step: carrying rows into a new layout.
    PrepareCarry => "msg-prepare-carry",
    /// A preparation step: making the catalog's indexes (a rebuild's, or the ones an earlier start left out).
    PrepareIndex => "msg-prepare-index",
    /// A preparation step: checking the carried rows.
    PrepareVerify => "msg-prepare-verify",
    /// A preparation step: recomputing the derived counts.
    PrepareDerive => "msg-prepare-derive",
    /// A preparation step: finishing the new catalog's triggers and tables.
    PrepareFinish => "msg-prepare-finish",
    /// A preparation step: merging the write-ahead log.
    PrepareCheckpoint => "msg-prepare-checkpoint",
    /// A preparation step: writing the catalog to disk.
    PrepareFsync => "msg-prepare-fsync",
    /// A preparation step: putting the new catalog in place.
    PrepareSwap => "msg-prepare-swap",
    /// A preparation step: compacting the catalog.
    PrepareVacuum => "msg-prepare-vacuum",
    /// The change journal scan's name.
    PassScanJournal => "msg-pass-scan-journal",
    /// The access reprobe's name.
    PassAccessReprobe => "msg-pass-access-reprobe",
    /// The names pass's name.
    PassNames => "msg-pass-names",
    /// A pass's progress, with its totals.
    PassWorking {
        /// The pass's name, as text.
        what: String,
        /// How much is done, as text.
        done: String,
        /// The total, as text.
        total: String,
        /// The rate, as text.
        rate: String,
        /// The time left, as text.
        eta: String
    } => "msg-pass-working",
    /// A pass's failures.
    PassFailed {
        /// How many failed, as text.
        count: String
    } => "msg-pass-failed",
    /// A time left, in seconds.
    EtaSeconds {
        /// The seconds, as text.
        seconds: String
    } => "msg-eta-seconds",
    /// A time left, in minutes.
    EtaMinutes {
        /// The minutes, as text.
        minutes: String
    } => "msg-eta-minutes",
    /// A time left, in hours and minutes.
    EtaHours {
        /// The hours, as text.
        hours: String,
        /// The minutes, as text.
        minutes: String
    } => "msg-eta-hours",
    /// The changes being written into the files.
    WritingChanges {
        /// How many, as a number.
        count: u64
    } => "msg-writing-changes",
    /// Changes that could not be written, and why.
    ChangesUnwritten {
        /// How many, as a number.
        count: u64,
        /// The error, as text.
        error: String
    } => "msg-changes-unwritten",
    /// The write queue failed.
    WriteQueueFailed {
        /// The error, as text.
        error: String
    } => "msg-write-queue-failed",
    /// Why a folder is refused (`pg_model::refusal::RefusedReason`): its code, which selects the words, with the file
    /// system's name or the system's error where the reason has one.
    RefusedReason {
        /// The refusal's code, which selects its words.
        code: String,
        /// The file system's name, where the reason names one.
        file_system: String,
        /// The system's error, where the reason has one.
        error: String
    } => "msg-refused-reason",
    /// A file's processing panicked, with its message.
    FilePanicked {
        /// The panic's message, as text.
        message: String
    } => "msg-file-panicked",
    /// The error a job reported on a file, in the system's or the library's own words, as the detail under the failure.
    FailureDetail {
        /// The error, as text.
        error: String
    } => "msg-failure-detail",
    /// Yandex asked for a captcha.
    YandexCaptcha => "msg-yandex-captcha",
    /// The photo is not still: it is animated.
    YandexNotStill => "msg-yandex-not-still",
    /// The upload to Yandex is in progress.
    YandexUploading => "msg-yandex-uploading",
    /// The other sizes of the photo are being looked up.
    YandexOtherSizes => "msg-yandex-other-sizes",
    /// The similar images are being looked up.
    YandexSimilar => "msg-yandex-similar",
    /// Yandex could not read the photo.
    YandexUnreadablePhoto {
        /// The error, as text.
        error: String
    } => "msg-yandex-unreadable-photo",
    /// The similar list stopped early.
    YandexSimilarStopped {
        /// How many were shown, as text.
        shown: String,
        /// Why it stopped, as text.
        reason: String
    } => "msg-yandex-similar-stopped",
    /// The similar lookup failed.
    YandexSimilarFailed {
        /// Why, as text.
        reason: String
    } => "msg-yandex-similar-failed",
    /// A search that did not start.
    YandexNotStarted {
        /// The error, as text.
        error: String
    } => "msg-yandex-not-started",
    /// A picture that could not be marked unavailable, because its file could not be kept in the marks folder.
    YandexMarkNotSaved {
        /// The marks folder, as text.
        path: String,
        /// The error, as text.
        error: String
    } => "msg-yandex-mark-not-saved",
    /// The folder dialog couldn't open or give its folder, so nothing was chosen.
    FolderDialogFailed {
        /// The error, as text.
        error: String
    } => "msg-folder-dialog-failed",
    /// The save was asked with nothing picked.
    YandexNothingPicked => "msg-yandex-nothing-picked",
    /// The save's folder dialog gave no folder, so nothing is saved.
    YandexNoFolder => "msg-yandex-no-folder",
    /// The app's own folder dialog can't list a folder.
    FolderUnreadable {
        /// The error, as text.
        error: String
    } => "msg-folder-unreadable",
    /// A path given to add (a folder, a file named on the command line) can't be opened.
    PathUnreadable {
        /// The path, as text.
        path: String,
        /// The error, as text.
        error: String
    } => "msg-path-unreadable",
    /// A path given has no path form under the rules (a NUL).
    NotAPath {
        /// The path, as text.
        path: String
    } => "msg-not-a-path",
    /// A lane's row while the lane is paused by itself and no pass of it runs.
    LanePaused => "msg-lane-paused",
    /// A paused lane's row in a pass with no known total: `status` is the pass's line.
    PausedPass {
        /// The pass's line, as text.
        status: String
    } => "msg-paused-pass",
    /// A paused lane's row in a pass with a known total: its name, and how far it is (no rate or time left).
    LanePausedPass {
        /// The pass's name, as text.
        what: String,
        /// How far it is, as text.
        done: String,
        /// The total, as text.
        total: String
    } => "msg-lane-paused-pass",
    /// A paused lane's row in a scan: its name and the images found so far.
    LanePausedFound {
        /// The scan's name, as text.
        what: String,
        /// The images found so far, as text.
        count: String
    } => "msg-lane-paused-found",
    /// A running lane's pass with a known total, without its rate or time left: the task indicator's line.
    PassProgress {
        /// The pass's name, as text.
        what: String,
        /// How far it is, as text.
        done: String,
        /// The total, as text.
        total: String
    } => "msg-pass-progress",
    /// A running pass's rate and time left, as text: the task indicator's card.
    PassRate {
        /// The rate, in whole units per second, as text.
        rate: String,
        /// The time left, as text.
        eta: String
    } => "msg-pass-rate",
    /// The task indicator's line when every lane is paused: the drives' labels, as text.
    TaskAllPaused {
        /// The drives, as text.
        drives: String
    } => "msg-task-all-paused",
    /// How many lanes run, as text (the indicator's counts).
    TaskRunning {
        /// The count, as text.
        count: String
    } => "msg-task-running",
    /// How many lanes are paused, as text (the indicator's counts).
    TaskPaused {
        /// The count, as text.
        count: String
    } => "msg-task-paused",
    /// How many lanes or folders wait, as text (the indicator's counts).
    TaskWaiting {
        /// The count, as text.
        count: String
    } => "msg-task-waiting",
    /// How many folders can't be read, as text (the indicator's counts).
    TaskUnavailable {
        /// The count, as text.
        count: String
    } => "msg-task-unavailable",
    /// A library folder whose drive has not answered yet, and how long it has been asked.
    UnlanedAsking {
        /// The time since the question, as text.
        time: String,
        /// The folder, as text.
        folder: String
    } => "msg-unlaned-asking",
    /// A library folder that waits for the lane on its drive.
    UnlanedBehind {
        /// That lane's drive label.
        drive: String,
        /// The folder, as text.
        folder: String
    } => "msg-unlaned-behind",
    /// A library folder that waits for the lane on its drive, when that lane has no label.
    UnlanedBehindUnnamed {
        /// The folder, as text.
        folder: String
    } => "msg-unlaned-behind-unnamed",
    /// A library folder that waits for the record of the paused drives.
    UnlanedPausesUnread {
        /// The folder, as text.
        folder: String
    } => "msg-unlaned-pauses-unread",
    /// A library folder whose drive can't be told.
    UnlanedUnknown {
        /// The folder, as text.
        folder: String,
        /// The drive's error, as text.
        error: String
    } => "msg-unlaned-unknown",
    /// A library folder missing from its mounted volume.
    UnlanedMissing {
        /// The folder, as text.
        folder: String,
        /// The refusal's words (`refused_reason`).
        reason: String
    } => "msg-unlaned-missing",
    /// A library folder on a drive that is not read.
    UnlanedUnsupported {
        /// The folder, as text.
        folder: String,
        /// The refusal's words (`refused_reason`).
        reason: String
    } => "msg-unlaned-unsupported",
    /// A wait of less than a minute.
    WaitedSeconds {
        /// The seconds, as text.
        seconds: String
    } => "msg-waited-seconds",
    /// A wait of less than an hour.
    WaitedMinutes {
        /// The minutes, as text.
        minutes: String
    } => "msg-waited-minutes",
    /// A wait of an hour or more.
    WaitedHours {
        /// The hours, as text.
        hours: String,
        /// The minutes past them, as text.
        minutes: String
    } => "msg-waited-hours",
    /// The Yandex panel's line while a search or a save starts.
    YandexStarting => "msg-yandex-starting",
    /// A save of `count` results about to start.
    YandexSaving {
        /// How many results, as a number.
        count: usize
    } => "msg-yandex-saving",
    /// The `n`th of `of` results being downloaded.
    YandexSavingFile {
        /// The result's number, as text.
        n: String,
        /// The total, as text.
        of: String
    } => "msg-yandex-saving-file",
    /// A save that wrote all its `count` files into `folder`.
    YandexSaved {
        /// How many files were written.
        count: usize,
        /// The folder they were written to.
        folder: String
    } => "msg-yandex-saved",
    /// A save in which some files failed: how many were written, how many failed, and the first failure.
    YandexSavedFailed {
        /// How many were written, as text.
        written: String,
        /// How many failed, as text.
        failed: String,
        /// The first failure, as text.
        error: String
    } => "msg-yandex-saved-failed",
    /// A save in which no file was written, and some failed: how many failed, and the first failure. Not "Saved 0".
    YandexSaveNothingWritten {
        /// How many failed, as text.
        failed: String,
        /// The first failure, as text.
        error: String
    } => "msg-yandex-save-nothing-written",
    /// A result that couldn't be downloaded.
    YandexDownloadFailed {
        /// The result's address.
        url: String,
        /// The error, as text.
        error: String
    } => "msg-yandex-download-failed",
    /// A downloaded result that couldn't be written to `path`.
    YandexWriteFailed {
        /// The result's address.
        url: String,
        /// The path it was to be written to.
        path: String,
        /// The error, as text.
        error: String
    } => "msg-yandex-write-failed",
    /// A search or a save stopped by an internal error (a panic), whose details are in `log`.
    YandexPanicked {
        /// Where the details are logged.
        log: String
    } => "msg-yandex-panicked",
    /// The folder list changed, as the panel shows it.
    FolderListChanged => "msg-folder-list-changed",
    /// The folder list changed before a folder's rescan was asked, so nothing was scanned, and the list is read again.
    FolderListChangedRescan => "msg-folder-list-changed-rescan",
    /// Yandex answered with an HTTP `status` other than success.
    YandexHttpStatus {
        /// The status, as text.
        status: String
    } => "msg-yandex-http-status",
    /// An HTTP status other than success from the server a result's file is on, which is not Yandex's.
    YandexFileHttpStatus {
        /// The status, as text.
        status: String
    } => "msg-yandex-file-http-status",
    /// A connection, TLS or timeout failure of a Yandex request.
    YandexTransport {
        /// The error, as text.
        error: String
    } => "msg-yandex-transport",
    /// A Yandex upload answer that is not JSON.
    YandexUploadNotJson => "msg-yandex-upload-not-json",
    /// A Yandex upload answer without the id of the upload.
    YandexUploadNoCbirId => "msg-yandex-upload-no-cbir-id",
    /// A Yandex upload answer without the original's address.
    YandexUploadNoOriginal => "msg-yandex-upload-no-original",
    /// A Yandex results page without its state.
    YandexResultsPageNoState => "msg-yandex-results-page-no-state",
    /// A Yandex results state that is not JSON.
    YandexResultsStateNotJson => "msg-yandex-results-state-not-json",
    /// A Yandex similar answer that is not JSON.
    YandexSimilarNotJson => "msg-yandex-similar-not-json",
    /// A Yandex similar answer without results.
    YandexSimilarNoResults => "msg-yandex-similar-no-results",
    /// The file is not an image.
    YandexNotAnImage => "msg-yandex-not-an-image",
    /// The image is too large for Yandex.
    YandexTooLarge => "msg-yandex-too-large",
    /// The search that held a result, or the save's files, is no longer shown.
    YandexNoSearch => "msg-yandex-no-search",
    /// A result's address is not an http or https address with a host and no user name.
    YandexNotWebAddress => "msg-yandex-not-web-address",
    /// The result's server is at an address the app does not fetch from: a local, private or reserved one.
    YandexAddressRefused => "msg-yandex-address-refused",
    /// A recorded Yandex session (the screenshot fixture's) that can't answer, for `error`.
    YandexRecorded {
        /// The error, as text.
        error: String
    } => "msg-yandex-recorded",
    /// A result's file that is not an image this app decodes, for `reason`.
    YandexUndecodable {
        /// Why, as text.
        reason: String
    } => "msg-yandex-undecodable",
    /// An animation's file could not be read or given, for `error`.
    PlayerUnreadable {
        /// The cause, as text.
        error: String
    } => "msg-player-unreadable",
    /// An animation's frames could not be decoded, for `error`.
    PlayerUndecodable {
        /// The cause, as text.
        error: String
    } => "msg-player-undecodable",
    /// A frame of an animation could not be decoded, for `error` (the frames before it still play).
    PlayerFrameUndecodable {
        /// The cause, as text.
        error: String
    } => "msg-player-frame-undecodable",
    /// An animation's player thread could not start, for `error`.
    PlayerThreadNotStarted {
        /// The cause, as text.
        error: String
    } => "msg-player-thread-not-started",
    /// An animation's player stopped on a failure, so it is no longer played.
    PlayerCrashed => "msg-player-crashed",
    /// What the window says while the app opens, outside the catalog's preparation.
    Opening => "msg-opening",
    /// What the window says while it waits for the app's last run, which is closing, to end.
    LastSession => "msg-last-session",
    /// The catalog couldn't be opened at start, for `error`: the window says it in place of its page.
    CatalogUnopened {
        /// The error, as text.
        error: String
    } => "msg-catalog-unopened",
    /// A catalog a later build made, at `path`: its schema is `found` and this build's is `current`. `built_by` is
    /// " by build X" when the file names the build, and empty when it does not.
    CatalogNewerSchema {
        /// The catalog's path.
        path: String,
        /// The schema version the file has, as text.
        found: String,
        /// The version this build expects, as text.
        current: String,
        /// " by build X" when the file names it, else empty.
        built_by: String
    } => "msg-catalog-newer-schema",
    /// A catalog a later build marked with an integer mark this build does not know the meaning of, at `path`: `mark` is
    /// the mark's name, `found` its value and `current` the highest this build knows. `built_by` as for the schema.
    CatalogNewerMark {
        /// The catalog's path.
        path: String,
        /// The mark's name.
        mark: String,
        /// The mark's value in the file, as text.
        found: String,
        /// The highest value this build knows, as text.
        current: String,
        /// " by build X" when the file names it, else empty.
        built_by: String
    } => "msg-catalog-newer-mark",
    /// A catalog whose schema is older than this build's, at `path`: `found` is its version and `current` this build's.
    /// A released catalog is not migrated, so it is restored from a backup.
    CatalogOlderSchema {
        /// The catalog's path.
        path: String,
        /// The schema version the file has, as text.
        found: String,
        /// The version this build expects, as text.
        current: String
    } => "msg-catalog-older-schema",
    /// A catalog of a released version whose schema differs from this build's, at `path` (`found`: its version, `detail`:
    /// the difference).
    CatalogDrift {
        /// The catalog's path.
        path: String,
        /// The schema version the file has, as text.
        found: String,
        /// The difference from this build's schema, as text.
        detail: String
    } => "msg-catalog-drift",
    /// A catalog without the `key_version` mark, whose schema differs from this build's, at `path`.
    CatalogPredatesKeyVersion {
        /// The catalog's path.
        path: String
    } => "msg-catalog-predates-key-version",
    /// A catalog at `path` made under other path rules: `detail` says how (or that they were not recorded), `wanted` names
    /// this build's rules.
    CatalogPathRules {
        /// The catalog's path.
        path: String,
        /// How its rules differ, or that they were not recorded, as text.
        detail: String,
        /// This build's rules, by name, as text.
        wanted: String
    } => "msg-catalog-path-rules",
    /// Another program has the catalog at `path` open, so it can't be changed.
    CatalogInUse {
        /// The catalog's path.
        path: String
    } => "msg-catalog-in-use",
    /// The catalog at `path` keeps an older layout's full paths, which need the drives' mount table, and no table has been
    /// read: it is rebuilt once one is.
    CatalogVolumesUnknown {
        /// The catalog's path.
        path: String
    } => "msg-catalog-volumes-unknown",
    /// The catalog's path at `path` is too long for the files it keeps beside it (Windows' limit).
    CatalogPathTooLong {
        /// The catalog's path.
        path: String
    } => "msg-catalog-path-too-long",
    /// The catalog at `path` needs a change, and can't be written (read-only, or permission denied).
    CatalogReadOnly {
        /// The catalog's path.
        path: String
    } => "msg-catalog-read-only",
    /// The catalog folder at `path` isn't there, and isn't made (most likely its drive isn't connected).
    CatalogFolderMissing {
        /// The folder's path.
        path: String
    } => "msg-catalog-folder-missing",
    /// The first line of the box for a panic that ends the app.
    InternalError => "msg-internal-error",
    /// The box's last line when the panic's details were written to `log`.
    DetailsInLog {
        /// Where the details are logged.
        log: String
    } => "msg-details-in-log",
    /// The box's last line when writing the details to `log` failed, for `error`.
    DetailsNotLogged {
        /// Where the details were to be logged.
        log: String,
        /// The error, as text.
        error: String
    } => "msg-details-not-logged",
    /// A notice as one line: its title, then its details.
    NoticeLine {
        /// The notice's title, as text.
        title: String,
        /// The notice's details, as text.
        body: String
    } => "msg-notice-line",
    /// How many of a ledger entry's failures came after the user dismissed it.
    LedgerSinceDismissed {
        /// How many, as a number.
        count: usize
    } => "msg-ledger-since-dismissed",
    /// A ledger's failed file, as Copy puts it: its path and its error.
    FailedFileLine {
        /// The file's path, as text.
        path: String,
        /// The error, as text.
        error: String
    } => "msg-failed-file-line",
    /// Why a folder of the scans' ledger failed, by its reason's code.
    FailedFolderReason {
        /// The reason's code, as text.
        reason: String
    } => "msg-failed-folder-reason",
    /// A folder of the scans' ledger, as Copy puts it: its path, why (`FailedFolderReason`'s words) and the error.
    FailedFolderLine {
        /// The folder's path, as text.
        path: String,
        /// Why it failed, in words.
        why: String,
        /// The error, as text.
        error: String
    } => "msg-failed-folder-line",
    /// The line above a library folder's failed folders, in a Copy.
    FailedFolderGroup {
        /// The library folder, as text.
        root: String
    } => "msg-failed-folder-group",
}

/// The line `message` reads as in the English words.
pub fn render(message: &Message) -> String {
    shown(message.id(), &message.args())
}

/// Why the scanner refuses a folder, as the refusal lines say it ("its drive is removable").
pub fn refused_reason(reason: &RefusedReason) -> String {
    let (file_system, error) = match reason {
        RefusedReason::NotNtfs { file_system }
        | RefusedReason::Pseudo { file_system }
        | RefusedReason::UnlistedFileSystem { file_system } => (file_system.clone(), ""),
        RefusedReason::Unreadable { error, .. } => (String::new(), error.as_str()),
        _ => (String::new(), ""),
    };
    render(&Message::RefusedReason { code: reason.key().to_string(), file_system, error: error.to_string() })
}

/// A file a job panicked on (caught, so the job went on), with the panic's message.
pub(super) fn file_panicked(message: &str) -> String {
    render(&Message::FilePanicked { message: message.to_string() })
}

#[cfg(test)]
mod tests {
    use fluent_bundle::FluentResource;

    use super::*;
    use crate::test_support::entries_in_file;
    use crate::words::ENGLISH;

    #[test]
    fn the_messages_and_the_english_entries_name_the_same_ids() {
        let mut in_file = entries_in_file();
        in_file.sort_unstable();
        let mut in_code: Vec<&str> = Message::samples().iter().map(Message::id).collect();
        in_code.sort_unstable();
        let unique = in_code.len();
        in_code.dedup();
        assert_eq!(in_code.len(), unique, "two messages share an id");
        assert_eq!(in_file, in_code, "the English file and the Message variants name different entries");
    }

    #[test]
    fn every_message_is_worded_by_its_entry() {
        for message in Message::samples() {
            let line = render(&message);
            assert!(!line.is_empty(), "{} renders empty", message.id());
            assert_ne!(line, message.id(), "{} has no entry", message.id());
        }
    }

    #[test]
    fn a_range_is_worded_with_its_unit_and_the_open_end_left_out() {
        let mb = render(&Message::UnitMb);
        assert_eq!(mb, "MB");
        assert_eq!(render(&Message::FilterRangeFrom { from: 2.0, unit: mb.clone() }), "2 MB or more");
        assert_eq!(render(&Message::FilterRangeTo { to: 20.0, unit: mb.clone() }), "up to 20 MB");
        assert_eq!(render(&Message::FilterRangeBoth { from: 2.0, to: 5.5, unit: mb }), "2–5.5 MB");
    }

    #[test]
    fn the_english_file_parses() {
        assert!(FluentResource::try_new(ENGLISH.to_string()).is_ok(), "text.ftl has a syntax error");
    }
}
