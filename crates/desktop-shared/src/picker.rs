//! The folder pickers: the folder the user picks for a library folder, for the copies of cropped photos, or for a Yandex
//! save. On Windows the system's dialog opens (`pg_platform::picker`); on the other systems the app's own does
//! (`FolderPickerDialog.qml`, over the folders listed here). Either way the chosen folder is kept here, exact, and the
//! screen only learns that one was chosen for a purpose (`done`): the action that purpose names takes it (`take`). So
//! the path never crosses to QML as text.
use crate::bridges::picker_state::{Listing, PickerRust, Purpose};

use crate::bridges::picker_bridge::qobject;

use core::pin::Pin;
use std::cell::RefCell;
use std::path::{Path, PathBuf};

use cxx_qt::CxxQtType;
use cxx_qt_lib::{QString, QStringList};
use pg_model::notice::Notice;
use pg_wording::Message;

// Here and not beside `Purpose`: the bridge uses that module (`picker_state`), so a use of the bridge there is a cycle.
impl Purpose {
    /// The bridge's value for this purpose, as the signals pass it to QML.
    fn to_qml(self) -> qobject::Purpose {
        match self {
            Purpose::AddFolder => qobject::Purpose::AddFolder,
            Purpose::SaveCrops => qobject::Purpose::SaveCrops,
            Purpose::YandexSave => qobject::Purpose::YandexSave,
        }
    }

    /// The purpose of the number QML passed (`pick`, `chooseCommandLine`: the `Purpose` value's number); `None` for a
    /// number that names none.
    fn from_qml(repr: i32) -> Option<Purpose> {
        [Purpose::AddFolder, Purpose::SaveCrops, Purpose::YandexSave]
            .into_iter()
            .find(|purpose| purpose.to_qml().repr == repr)
    }
}

/// The folder chosen and not yet taken, with its purpose.
type Chosen = (Purpose, PathBuf);

thread_local! {
    // GUI thread only, like the other Qt-facing state (`crate::controller`). One picker chooses and another QObject
    // takes it (the library, the gallery's edits, the Yandex panel); cxx-qt default-constructs both, so nothing hands
    // one a reference to the other.
    static CHOSEN: RefCell<Option<Chosen>> = const { RefCell::new(None) };
}

/// The folder chosen for `purpose`, taken (it is then none). None when no folder was chosen for it.
pub fn take(purpose: Purpose) -> Option<PathBuf> {
    CHOSEN.with(|chosen| {
        let mut chosen = chosen.borrow_mut();
        match chosen.take() {
            Some((p, path)) if p == purpose => Some(path),
            other => {
                *chosen = other;
                None
            }
        }
    })
}

/// The folder the dialog for `purpose` opens in: its purpose's own (a Yandex save's is the folder saved into last, or
/// the photo's: `pg_app::yandex::Yandex::start_folder`) while it is still a folder, else the user's folder, in the form
/// the system's dialog takes (`pg_platform::picker::start_folder`).
fn start_for(purpose: Purpose) -> Option<PathBuf> {
    let requested = match purpose {
        Purpose::YandexSave => pg_desktop_core::app::get().yandex().start_folder(),
        Purpose::AddFolder | Purpose::SaveCrops => None,
    };
    pg_platform::picker::start_folder(requested, pg_env::process)
}

/// The display names of the listing's folders (the names as text: a dialog shows them, and the path is kept apart).
fn names_of(folders: &[PathBuf]) -> QStringList {
    folders.iter().map(|p| QString::from(p.file_name().unwrap_or_default().to_string_lossy().as_ref())).collect()
}

/// The row of `came_from` in `folders` (the listing of the folder above it), or -1 when that folder is not listed. Folders
/// in one folder have distinct names, so the name finds the row.
fn row_of(folders: &[PathBuf], came_from: &Path) -> i32 {
    let Some(name) = came_from.file_name() else { return -1 };
    folders
        .iter()
        .position(|folder| folder.file_name() == Some(name))
        .and_then(|row| i32::try_from(row).ok())
        .unwrap_or(-1)
}

/// The window the system's dialog belongs to: the app's (`main_window_handle`), None when no window is shown.
fn owner() -> Option<usize> {
    Some(qobject::main_window_handle()).filter(|handle| *handle != 0)
}

impl Default for PickerRust {
    fn default() -> Self {
        PickerRust {
            native: native_dialog(),
            names: QStringList::default(),
            here: QString::default(),
            list_error: QString::default(),
            focus_row: -1,
            listing: None,
        }
    }
}

/// Whether the system's dialog is the one used: it is Windows' (the other systems use the app's own, `openInApp`).
fn native_dialog() -> bool {
    pg_platform::picker::NATIVE
}

impl qobject::FolderPicker {
    /// Picks a folder for `purpose` (`pick`): the system's dialog runs here on Windows; otherwise the app's dialog lists
    /// the folder it starts in and is opened (`openInApp`).
    pub fn pick(mut self: Pin<&mut Self>, purpose: i32) {
        let Some(purpose) = Purpose::from_qml(purpose) else { return };
        let start = start_for(purpose);
        if pg_platform::picker::NATIVE {
            // The system's dialog runs its own loop, which runs app code (the deadlines and the events): nothing of the
            // picker's is borrowed across it.
            let owner = owner();
            match pg_platform::picker::pick(start.as_deref(), owner) {
                Ok(Some(path)) => self.choose_path((purpose, path)),
                Ok(None) => {}
                Err(e) => {
                    let call = pg_platform::picker::failed_call(&e).unwrap_or("the dialog");
                    tracing::warn!("{purpose:?}: {call}: {e:#} (start folder {start:?}, owner window {owner:?})");
                    pg_desktop_core::app::post(Notice::PickerFailed { error: pg_model::notice::error_text(&e) });
                    let message =
                        QString::from(&pg_wording::render(&Message::FolderDialogFailed { error: e.to_string() }));
                    self.as_mut().failed(purpose.to_qml().repr, message);
                }
            }
            return;
        }
        let here = start.unwrap_or_else(|| PathBuf::from("/"));
        let folders = match pg_platform::dir::folders_in(&here) {
            Ok(folders) => folders,
            // The dialog is not opened: the caller's status line says why, as a failed dialog does.
            Err(e) => return self.report_start_unlisted(purpose, &here, &e),
        };
        let names = names_of(&folders);
        self.as_mut().set_here(QString::from(here.to_string_lossy().as_ref()));
        self.as_mut().set_focus_row(-1);
        self.as_mut().set_names(names);
        self.as_mut().set_list_error(QString::default());
        self.as_mut().rust_mut().listing = Some(Listing { purpose, here, folders });
        self.open_in_app(purpose.to_qml().repr);
    }

    /// The folder from the command line for `purpose` (`--add-folder` or `--save-crops`), chosen with no dialog.
    pub fn choose_command_line(self: Pin<&mut Self>, purpose: i32) {
        let Some(purpose) = Purpose::from_qml(purpose) else { return };
        let name = match purpose {
            Purpose::AddFolder => "add-folder",
            Purpose::SaveCrops => "save-crops",
            Purpose::YandexSave => return,
        };
        if let Some(path) = crate::command_line::path(name) {
            self.choose_path((purpose, path.to_path_buf()));
        }
    }

    /// The app's dialog: opens the listed folder at `row`.
    pub fn enter(mut self: Pin<&mut Self>, row: i32) {
        let Some(next) = self.listing.as_ref().and_then(|l| l.folders.get(usize::try_from(row).ok()?).cloned()) else {
            return;
        };
        self.as_mut().show_folder(next, None);
    }

    /// The app's dialog: opens the folder above the one it is in, with the keys on the folder it came from.
    pub fn up(mut self: Pin<&mut Self>) {
        let listing = self.listing.as_ref().map(|l| (l.here.parent().map(Path::to_path_buf), l.here.clone()));
        if let Some((Some(parent), came_from)) = listing {
            self.as_mut().show_folder(parent, Some(came_from));
        }
    }

    /// The app's dialog: chooses the listed folder at `row`.
    pub fn choose(self: Pin<&mut Self>, row: i32) {
        let chosen =
            self.listing.as_ref().and_then(|l| Some((l.purpose, l.folders.get(usize::try_from(row).ok()?)?.clone())));
        if let Some(chosen) = chosen {
            self.choose_path(chosen);
        }
    }

    /// The app's dialog: chooses the folder it is in.
    pub fn choose_here(self: Pin<&mut Self>) {
        let chosen = self.listing.as_ref().map(|l| (l.purpose, l.here.clone()));
        if let Some(chosen) = chosen {
            self.choose_path(chosen);
        }
    }

    /// The app's dialog: closed without a choice.
    pub fn cancel(self: Pin<&mut Self>) {
        self.rust_mut().listing = None;
    }

    /// The app's dialog can't list `folder` at its start (`error`): the inbox and the purpose's picker say so (`failed`).
    fn report_start_unlisted(self: Pin<&mut Self>, purpose: Purpose, folder: &Path, error: &std::io::Error) {
        pg_desktop_core::app::post(Notice::PickerFailed {
            error: pg_model::notice::tidy(
                &format!("{}: {}", folder.display(), pg_model::error::chain(error)),
                pg_model::notice::ERROR_CAP,
            ),
        });
        let message = QString::from(&pg_wording::render(&Message::FolderUnreadable { error: error.to_string() }));
        self.failed(purpose.to_qml().repr, message);
    }

    /// The app's dialog was asked to show `folder`, which it can't list (`error`): the inbox says so, and the dialog says
    /// why inside itself (`listError`), keeping the folder it showed. The status line behind the dialog is not used.
    fn report_unlisted(mut self: Pin<&mut Self>, folder: &Path, error: &std::io::Error) {
        pg_desktop_core::app::post(Notice::PickerFailed {
            error: pg_model::notice::tidy(
                &format!("{}: {}", folder.display(), pg_model::error::chain(error)),
                pg_model::notice::ERROR_CAP,
            ),
        });
        let message = QString::from(&pg_wording::render(&Message::FolderUnreadable { error: error.to_string() }));
        self.as_mut().set_list_error(message);
    }

    /// The app's dialog now shows `folder` (and its folders). `came_from` is the folder it went up from, which the keys go
    /// to in the listing (`focusRow`); none when it went into a folder, whose keys go to the first row.
    fn show_folder(mut self: Pin<&mut Self>, folder: PathBuf, came_from: Option<PathBuf>) {
        let folders = match pg_platform::dir::folders_in(&folder) {
            Ok(folders) => folders,
            Err(e) => return self.report_unlisted(&folder, &e),
        };
        let names = names_of(&folders);
        let row = came_from.as_deref().map_or(-1, |from| row_of(&folders, from));
        self.as_mut().set_here(QString::from(folder.to_string_lossy().as_ref()));
        self.as_mut().set_focus_row(row);
        self.as_mut().set_names(names);
        self.as_mut().set_list_error(QString::default());
        if let Some(listing) = self.as_mut().rust_mut().listing.as_mut() {
            listing.here = folder;
            listing.folders = folders;
        }
    }

    /// `chosen` is the folder for its purpose: kept for the action, which is told by `done`. The app's dialog is closed.
    fn choose_path(mut self: Pin<&mut Self>, chosen: Chosen) {
        let purpose = chosen.0;
        CHOSEN.with(|slot| *slot.borrow_mut() = Some(chosen));
        self.as_mut().rust_mut().listing = None;
        self.as_mut().set_names(QStringList::default());
        self.done(purpose.to_qml().repr);
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Purpose, row_of};

    /// Every purpose goes to the bridge's value and comes back as itself: the mapping is one-to-one, so no purpose is lost
    /// on its way to QML and back.
    #[test]
    fn a_purpose_goes_to_qml_and_back() {
        for purpose in [Purpose::AddFolder, Purpose::SaveCrops, Purpose::YandexSave] {
            assert_eq!(Purpose::from_qml(purpose.to_qml().repr), Some(purpose));
        }
    }

    /// The folder the dialog went up from is the row the keys go to: its name finds its row in the listing above.
    #[test]
    fn going_up_puts_the_keys_on_the_folder_it_came_from() {
        let parent = Path::new("pics");
        let folders = ["alpha", "beta", "gamma"].map(|name| parent.join(name));
        assert_eq!(row_of(&folders, &parent.join("beta")), 1);
        assert_eq!(row_of(&folders, &parent.join("alpha")), 0);
    }

    /// A folder the listing above does not have gives no row, so the keys go to the first row.
    #[test]
    fn a_folder_not_listed_above_gives_no_row() {
        let parent = Path::new("pics");
        let folders = ["alpha", "beta"].map(|name| parent.join(name));
        assert_eq!(row_of(&folders, &parent.join("delta")), -1);
        assert_eq!(row_of(&[], &parent.join("alpha")), -1);
    }
}
