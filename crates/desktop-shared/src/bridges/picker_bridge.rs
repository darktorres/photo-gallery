//! The cxx-qt bridge of [`crate::picker`]: the declarations alone, so that the allow the macro's output needs is
//! on the `bridges` module (`lib.rs`), not on anything written here.

use crate::bridges::picker_state::{PickerRust, Purpose};

impl Purpose {
    /// The bridge's value for this purpose, as the signals pass it to QML.
    pub fn to_qml(self) -> qobject::Purpose {
        match self {
            Purpose::AddFolder => qobject::Purpose::AddFolder,
            Purpose::SaveCrops => qobject::Purpose::SaveCrops,
            Purpose::YandexSave => qobject::Purpose::YandexSave,
        }
    }

    /// The purpose of the number QML passed (`pick`, `chooseCommandLine`: the `Purpose` value's number); `None` for a
    /// number that names none.
    pub fn from_qml(repr: i32) -> Option<Purpose> {
        [Purpose::AddFolder, Purpose::SaveCrops, Purpose::YandexSave]
            .into_iter()
            .find(|purpose| purpose.to_qml().repr == repr)
    }
}

/// The `FolderPicker` QObject: the folder dialogs' properties, signals and invokables.
#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// The Qt string the picker's messages and the folder it is in are passed as.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        /// The Qt string list the folder names are passed as.
        type QStringList = cxx_qt_lib::QStringList;

        include!("pg-desktop-shared/cpp/picker.h");
        /// The app's window's native handle (its HWND on Windows), 0 when none is shown: the folder dialog's owner.
        #[namespace = "pg"]
        fn main_window_handle() -> usize;
    }

    /// What a chosen folder is for. A `FolderPicker` takes it and passes it back on its signals, and QML names it
    /// (`FolderPicker.AddFolder`), so no number is written by hand. The domain's `Purpose` is the picker state's, and maps to
    /// and from this one there.
    #[qenum(FolderPicker)]
    enum Purpose {
        /// A folder added to the library.
        AddFolder,
        /// The folder the cropped copies are saved into.
        SaveCrops,
        /// The folder the Yandex pictures are saved into.
        YandexSave,
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        /// Whether the system's dialog is used (Windows). Otherwise `openInApp` asks QML to show the app's own dialog.
        #[qproperty(bool, native, READ, FINAL)]
        /// The app's dialog: the folders of the folder it is in (display names, in order).
        #[qproperty(QStringList, names, READ, WRITE, NOTIFY, FINAL)]
        /// The app's dialog: the folder it is in (display text).
        #[qproperty(QString, here, READ, WRITE, NOTIFY, FINAL)]
        /// The app's dialog: the row that takes the keys when its listing is shown (set before `names`, which the listing
        /// reacts to): the folder it came from when it went up, else -1.
        #[qproperty(i32, focus_row, cxx_name = "focusRow", READ, WRITE, NOTIFY, FINAL)]
        /// The app's dialog could not list the folder it was asked to show: why, inside the dialog (it keeps the folder it
        /// showed). Empty when it lists.
        #[qproperty(QString, list_error, cxx_name = "listError", READ, WRITE, NOTIFY, FINAL)]
        type FolderPicker = super::PickerRust;
    }

    unsafe extern "RustQt" {
        /// A folder was chosen for `purpose` (the `Purpose` value's number, `FolderPicker.Purpose`): the action takes it. The
        /// signals carry the number: cxx-qt declares a signal's handler at file scope, before the enum's alias exists, so a
        /// qenum parameter does not compile there (the invokables, inside the class, take the enum).
        #[qsignal]
        fn done(self: Pin<&mut FolderPicker>, purpose: i32);

        /// The app's own dialog should open for `purpose` (not on Windows, where the system's does).
        #[qsignal]
        #[cxx_name = "openInApp"]
        fn open_in_app(self: Pin<&mut FolderPicker>, purpose: i32);

        /// A folder dialog couldn't open, or couldn't give or list a folder, for `purpose`: `message` says why, and
        /// nothing was chosen.
        #[qsignal]
        fn failed(self: Pin<&mut FolderPicker>, purpose: i32, message: QString);

        /// Pick a folder for `purpose`: the system's dialog, or the app's (`openInApp`).
        #[qinvokable]
        fn pick(self: Pin<&mut FolderPicker>, purpose: i32);

        /// The folder from the command line for `purpose` (`--add-folder=…` for `AddFolder`, `--save-crops=…` for
        /// `SaveCrops`), chosen as the dialog would choose it (`done`), with no dialog.
        #[qinvokable]
        #[cxx_name = "chooseCommandLine"]
        fn choose_command_line(self: Pin<&mut FolderPicker>, purpose: i32);

        /// The app's dialog: open the listed folder at `row`.
        #[qinvokable]
        fn enter(self: Pin<&mut FolderPicker>, row: i32);

        /// The app's dialog: the folder above the one it is in.
        #[qinvokable]
        fn up(self: Pin<&mut FolderPicker>);

        /// The app's dialog: choose the listed folder at `row`.
        #[qinvokable]
        fn choose(self: Pin<&mut FolderPicker>, row: i32);

        /// The app's dialog: choose the folder it is in.
        #[qinvokable]
        #[cxx_name = "chooseHere"]
        fn choose_here(self: Pin<&mut FolderPicker>);

        /// The app's dialog: closed without a choice.
        #[qinvokable]
        fn cancel(self: Pin<&mut FolderPicker>);
    }
}
