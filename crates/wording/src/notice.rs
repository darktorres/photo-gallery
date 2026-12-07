//! The values of a notice's entries (`msg-notice-<code>-title`, `-body`): each kind's fields, its paths under the rules they
//! were stored under, its codes as selectors, and the nested words (a refusal's reason) worded first, by the caller
//! ([`Nested`]: the words are `message.rs`'s, which calls this).
//!
//! A path is set bidi-isolated ([`isolated`]): a folder's name in Arabic or Hebrew would otherwise reorder the words
//! around it. The bundle's own isolation stays off (`words.rs`): it would isolate every value, the selectors' too, and
//! the counts; only a path is text of the user's that can run the other way.

use fluent_bundle::FluentArgs;
use pg_model::location::Location;
use pg_model::notice::{Carried, FileFailure, LedgerCounts, MountsFault, Notice, Source};
use pg_model::refusal::RefusedReason;
use pg_model::rules::Path as RulePath;
use pg_model::write::WriteKind;

use super::words::plural_args;
use crate::places::Places;

/// Opens a path's isolation (U+2068 FIRST STRONG ISOLATE): the path takes its direction from its own first strong
/// character, and the words around it keep theirs.
const ISOLATE: char = '\u{2068}';
/// Closes it (U+2069 POP DIRECTIONAL ISOLATE).
const POP: char = '\u{2069}';

/// `path` as a value: bidi-isolated when `isolate` (plain text takes it as it is). An empty one (a field the notice doesn't
/// have) stays empty.
fn isolated(path: &str, isolate: bool) -> String {
    if path.is_empty() || !isolate { path.to_string() } else { format!("{ISOLATE}{path}{POP}") }
}

/// A location, shown by `places` (the path it is mounted at, or its volume's name and its place), as a value.
fn shown(places: &Places, location: &Location, isolate: bool) -> String {
    isolated(&places.show(location), isolate)
}

/// A full path the user picked (a folder not yet located), shown under the rules of `places`, as a value.
fn shown_path(places: &Places, path: &RulePath, isolate: bool) -> String {
    isolated(&places.show_path(path), isolate)
}

/// An optional path as a value: isolated, or `none` (a selector, not a path) when there is none.
fn isolated_or_none(path: Option<&str>, isolate: bool) -> String {
    path.map_or_else(|| "none".to_string(), |path| isolated(path, isolate))
}

/// The words a notice's values nest, made by the caller: a refusal's reason, and a panicked file's error. `isolate`: whether
/// its paths are bidi-isolated (the words on screen), or plain (the clipboard's text).
pub(super) struct Nested<'n> {
    pub(super) refused: &'n dyn Fn(&RefusedReason) -> String,
    pub(super) panicked: &'n dyn Fn(&str) -> String,
    pub(super) isolate: bool,
}

/// The id of a source's name, `msg-source-<code>`.
pub(super) fn source_id(source: Source) -> &'static str {
    match source {
        Source::Scan => "msg-source-scan",
        Source::Import => "msg-source-import",
        Source::Borders => "msg-source-borders",
        Source::Thumbs => "msg-source-thumbs",
        Source::Crop => "msg-source-crop",
        Source::Writeback => "msg-source-writeback",
        Source::Prefs => "msg-source-prefs",
        Source::Catalog => "msg-source-catalog",
        Source::Cache => "msg-source-cache",
        Source::Folders => "msg-source-folders",
        Source::Library => "msg-source-library",
        Source::Edit => "msg-source-edit",
        Source::Update => "msg-source-update",
        Source::App => "msg-source-app",
    }
}

/// Set the values of `notice`'s entries in `a`. The title and the body take the same values; each uses those it needs.
pub(super) fn args(notice: &Notice, places: &Places, nested: &Nested<'_>, a: &mut FluentArgs<'_>) {
    let isolate = nested.isolate;
    match notice {
        Notice::ScanFailed { root, error, .. } => {
            a.set("root", shown(places, root, isolate));
            a.set("error", error.clone());
        }
        Notice::ScanWaits { root } => {
            a.set("root", shown(places, root, isolate));
        }
        Notice::TempWaits { path } => {
            a.set("path", shown(places, path, isolate));
        }
        Notice::ScanNote { root, note, count } => {
            a.set("root", shown(places, root, isolate));
            a.set("kind", note.key());
            plural_args(a, "count", *count);
        }
        Notice::RoundFailed { error }
        | Notice::CropFailed { error }
        | Notice::CutFailed { error }
        | Notice::CatalogNotClosed { error }
        | Notice::CacheTouchesNotWritten { error }
        | Notice::CacheNotStored { error }
        | Notice::CacheNotSwept { error }
        | Notice::CacheNotRead { error }
        | Notice::CacheWalNotMerged { error }
        | Notice::CacheDisabled { error }
        | Notice::FolderNotAdded { error }
        | Notice::FolderNotRemoved { error }
        | Notice::DiscardFailed { error }
        | Notice::RescanFailed { error }
        | Notice::LibraryUnavailable { error }
        | Notice::ChangesUnseen { error }
        | Notice::FoldersUnreadable { error }
        | Notice::PickerFailed { error }
        | Notice::ListingFailed { error }
        | Notice::RowReadFailed { error }
        | Notice::ReloadFailed { error }
        | Notice::FacetsFailed { error }
        | Notice::TreeFailed { error }
        | Notice::SessionNotSaved { error }
        | Notice::SessionNotRead { error } => {
            a.set("error", error.clone());
        }
        Notice::RoundPanicked { message } => {
            a.set("message", message.clone());
        }
        Notice::CacheFull { height, made } => {
            a.set("height", height.to_string());
            a.set("made", made.to_string());
        }
        Notice::BordersCut { saved, skipped, failed, failures, unfinished, offline } => {
            a.set("saved", saved.to_string());
            a.set("skipped", skipped.to_string());
            a.set("failed", *failed);
            // A number too: the entry says "not reached" only when there are some.
            a.set("unfinished", *unfinished);
            a.set("offline", *offline);
            first_failure(a, places, failures, isolate);
        }
        Notice::Cropped { folder, saved, skipped, failed, failures, unfinished, changed, missing, offline } => {
            a.set("folder", isolated(folder, isolate));
            a.set("saved", saved.to_string());
            a.set("skipped", skipped.to_string());
            // A number: the entry says "none failed" for 0.
            a.set("failed", *failed);
            a.set("unfinished", *unfinished);
            // Numbers too: the entry says them only when there are some.
            a.set("changed", *changed);
            a.set("missing", *missing);
            a.set("offline", *offline);
            first_failure(a, places, failures, isolate);
        }
        Notice::CatalogRebuilt { kept, why, carried } => {
            a.set("kept", isolated(kept, isolate));
            a.set("why", why.clone());
            match carried {
                Carried::Rows { files, folders } => {
                    a.set("carried", "rows");
                    a.set("files", files.to_string());
                    a.set("folders", folders.to_string());
                }
                Carried::Nothing { reason } => {
                    a.set("carried", "nothing");
                    a.set("reason", reason.clone());
                }
            }
        }
        Notice::PrefsUnreadable { path, error, kept, keep_error } => {
            a.set("path", isolated(path, isolate));
            a.set("error", error.clone());
            a.set("kept", isolated_or_none(kept.as_deref(), isolate));
            a.set("keep_error", keep_error.clone().unwrap_or_default());
        }
        Notice::PrefsNotRead { path, error } => {
            a.set("path", isolated(path, isolate));
            a.set("error", error.clone());
        }
        Notice::PrefsNotSaved { path, error } => {
            a.set("path", isolated(path, isolate));
            a.set("error", error.clone());
        }
        Notice::CacheTotalsFixed { kept_bytes, kept_count, bytes, count } => {
            a.set("kept_bytes", kept_bytes.to_string());
            a.set("kept_count", kept_count.to_string());
            a.set("bytes", bytes.to_string());
            a.set("count", count.to_string());
        }
        Notice::CacheStartedOver { reason, path, .. } => {
            a.set("reason", reason.key());
            a.set("path", isolated(path, isolate));
        }
        Notice::WriteFailed { error, panicked, file, temp } => {
            let error = if *panicked { (nested.panicked)(error) } else { error.clone() };
            a.set("error", error);
            a.set("file", isolated_or_none(file.as_deref(), isolate));
            a.set("temp", temp.as_deref().map(|temp| isolated(temp, isolate)).unwrap_or_default());
        }
        Notice::WriteCopyLost { file } => {
            a.set("file", isolated(file, isolate));
        }
        Notice::WriteStopped | Notice::FileNoLongerInLibrary | Notice::ToastFollowerFailed | Notice::Copied => {}
        Notice::NothingToDo { what } => {
            a.set("what", what.key());
        }
        Notice::TempLeftBehind { path } => {
            a.set("path", shown(places, path, isolate));
        }
        Notice::RevealRefusedRoot { folder } => {
            a.set("folder", shown(places, folder, isolate));
        }
        Notice::ThumbnailForgetFailed { count } => plural_args(a, "count", *count),
        Notice::InboxWriteFailed { action } => {
            a.set("action", action.key());
        }
        Notice::YandexSaveUnfinished { written, unfinished } => {
            a.set("written", written.to_string());
            plural_args(a, "count", *unfinished);
        }
        Notice::YandexResultsDropped { dropped, found } => {
            a.set("dropped", dropped.to_string());
            a.set("found", found.to_string());
        }
        Notice::CopyTruncated { shown: kept, total } => {
            a.set("shown", kept.to_string());
            a.set("total", total.to_string());
        }
        Notice::WriteDropped { write, count } => {
            plural_args(a, "count", *count);
            // A selector, not shown: the entry has the words for each kind.
            let kind = match write {
                WriteKind::Rating => "rating",
                WriteKind::Rotation => "rotation",
            };
            a.set("kind", kind);
        }
        Notice::FolderAlreadyAdded { folder } => {
            a.set("folder", shown_path(places, folder, isolate));
        }
        Notice::FolderRefused { folder, reason } => {
            a.set("folder", shown_path(places, folder, isolate));
            a.set("reason", (nested.refused)(reason));
        }
        Notice::MountsUnreadable { fault } => {
            // The body's select on `fault` (`msg-notice-mounts-unreadable-body`): a word, not the variant's name.
            a.set(
                "fault",
                match fault {
                    MountsFault::ReadFailed => "read",
                    MountsFault::DevicesUnavailable => "devices",
                },
            );
        }
        Notice::FolderRemovalUnfinished { folder, temp } => {
            a.set("folder", shown(places, folder, isolate));
            a.set("temp", shown(places, temp, isolate));
        }
        Notice::ViewsFailed { op, error } => {
            a.set("op", op.key());
            a.set("error", error.clone());
        }
        Notice::EditFailed { op, error } => {
            a.set("op", op.key());
            a.set("error", error.clone());
        }
        Notice::ThumbsFailed { counts }
        | Notice::BordersFailed { counts }
        | Notice::ImportFailed { counts }
        | Notice::ScanFoldersFailed { counts } => match counts {
            Some(LedgerCounts { new, earlier }) => {
                a.set("counted", "yes");
                a.set("new", new.to_string());
                a.set("earlier", earlier.to_string());
            }
            None => a.set("counted", "no"),
        },
        Notice::UnreadableFiles { pass, count, drives } => {
            a.set("pass", pass.key());
            plural_args(a, "count", *count);
            // " on E:" or " on E: and D:": the drives the files are on, when the job has named them.
            a.set(
                "where",
                match drives.as_slice() {
                    [] => String::new(),
                    [one] => format!(" on {one}"),
                    [rest @ .., last] => format!(" on {} and {last}", rest.join(", ")),
                },
            );
        }
        Notice::LedgerNotWritten { error } => {
            a.set("error", error.clone());
        }
        Notice::NoticesLost { count } => plural_args(a, "count", *count),
        Notice::UpdateAvailable { version } => {
            a.set("version", version.clone());
        }
        Notice::Unknown { code } => {
            a.set("code", code.clone());
        }
    }
}

/// The first of a notice's failures, as the entry's `path` and `error`: the entry shows the first; the list is kept for
/// the rest. Empty for none.
fn first_failure(a: &mut FluentArgs<'_>, places: &Places, failures: &[FileFailure], isolate: bool) {
    let (path, error) = match failures.first() {
        Some(FileFailure { path, error, .. }) => (shown(places, path, isolate), error.clone()),
        None => (String::new(), String::new()),
    };
    a.set("path", path);
    a.set("error", error);
}

#[cfg(test)]
mod tests {
    use fluent_bundle::FluentValue;
    use pg_model::notice::StartOverReason;

    use super::*;

    /// The values `notice` sets, under the Windows rules.
    fn values(notice: &Notice) -> FluentArgs<'static> {
        let refused = |_: &RefusedReason| "refused".to_string();
        let panicked = |e: &str| e.to_string();
        let nested = Nested { refused: &refused, panicked: &panicked, isolate: true };
        let mut a = FluentArgs::new();
        args(notice, &crate::test_support::drives(), &nested, &mut a);
        a
    }

    fn text<'a>(a: &'a FluentArgs<'_>, name: &'static str) -> &'a str {
        match a.get(name) {
            Some(FluentValue::String(s)) => s,
            other => panic!("{name} is {other:?}"),
        }
    }

    fn isolate(path: &str) -> String {
        format!("\u{2068}{path}\u{2069}")
    }

    /// Each path a notice names is set isolated, a library folder displayed under its rules; the selectors, the
    /// counts and the errors are not.
    #[test]
    fn a_notices_paths_are_bidi_isolated() {
        let folder = pg_model::rules::PathRules::Windows.parse(r"D:\صور").unwrap();
        let a = values(&Notice::FolderAlreadyAdded { folder });
        assert_eq!(text(&a, "folder"), isolate(r"D:\صور"));
        let root = crate::test_support::at(r"D:\صور");
        let a = values(&Notice::ScanFailed { root, error: "denied".into(), walk: true });
        assert_eq!(text(&a, "root"), isolate(r"D:\صور"));
        assert_eq!(text(&a, "error"), "denied");

        let a = values(&Notice::WriteFailed {
            error: "disk full".into(),
            panicked: false,
            file: Some(r"D:\a.jpg".into()),
            temp: Some(r"D:\.a.jpg.pg-write".into()),
        });
        assert_eq!(text(&a, "file"), isolate(r"D:\a.jpg"));
        assert_eq!(text(&a, "temp"), isolate(r"D:\.a.jpg.pg-write"));
        // No file: `none` is a selector, and stays one.
        let a = values(&Notice::WriteFailed { error: "e".into(), panicked: false, file: None, temp: None });
        assert_eq!(text(&a, "file"), "none");
        assert_eq!(text(&a, "temp"), "");

        let a = values(&Notice::PrefsUnreadable {
            path: r"D:\Gallery\gallery.json".into(),
            error: "bad".into(),
            kept: None,
            keep_error: None,
        });
        assert_eq!(text(&a, "path"), isolate(r"D:\Gallery\gallery.json"));
        assert_eq!(text(&a, "kept"), "none");

        let a = values(&Notice::Cropped {
            folder: r"D:\out".into(),
            saved: 1,
            skipped: 0,
            failed: 0,
            failures: Vec::new(),
            unfinished: 0,
            changed: 0,
            missing: 0,
            offline: 0,
        });
        assert_eq!(text(&a, "folder"), isolate(r"D:\out"));
        assert_eq!(text(&a, "path"), "", "no first failure: nothing to isolate");

        let a = values(&Notice::CacheStartedOver {
            reason: StartOverReason::Damaged,
            path: r"D:\thumbs.sqlite.bad".into(),
            detail: "d".into(),
        });
        assert_eq!(text(&a, "path"), isolate(r"D:\thumbs.sqlite.bad"));
        assert_eq!(text(&a, "reason"), "damaged");
    }
}
