//! The state of the `FolderPicker` QObject: the bridge's backing struct, what a chosen folder is for, and the app's
//! dialog's listing.

use std::path::PathBuf;

use cxx_qt_lib::{QString, QStringList};

/// What a chosen folder is for. QML names it through the bridge's enum (`FolderPicker.AddFolder`); this is the domain's own,
/// and [`Purpose::to_qml`] and [`Purpose::from_qml`] (in the bridge, which owns the QML enum) map between the two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// A folder added to the library.
    AddFolder,
    /// The folder the cropped copies are saved into.
    SaveCrops,
    /// The folder the Yandex pictures are saved into.
    YandexSave,
}

/// The app's dialog: the purpose, the folder it is in, and the folders in it, in order.
pub(crate) struct Listing {
    pub(crate) purpose: Purpose,
    pub(crate) here: PathBuf,
    pub(crate) folders: Vec<PathBuf>,
}

pub struct PickerRust {
    pub(crate) native: bool,
    pub(crate) names: QStringList,
    pub(crate) here: QString,
    /// Why the app's dialog could not list the folder it was asked to show (`listError`), shown inside it; empty when it
    /// lists.
    pub(crate) list_error: QString,
    /// The app's dialog while it is open: this picker's own (each `FolderPicker` lists apart).
    pub(crate) listing: Option<Listing>,
}

#[cfg(test)]
mod tests {
    use super::Purpose;

    /// Every purpose goes to the bridge's value and comes back as itself: the mapping is one-to-one, so no purpose is lost
    /// on its way to QML and back.
    #[test]
    fn a_purpose_goes_to_qml_and_back() {
        for purpose in [Purpose::AddFolder, Purpose::SaveCrops, Purpose::YandexSave] {
            assert_eq!(Purpose::from_qml(purpose.to_qml().repr), Some(purpose));
        }
    }
}
