//! The library's part of the window: the folders the user added and the background work that keeps them in step with the
//! catalog (`library`), the folder tree (`folders`), a ledger's failed files (`failed_files`), the log view (`log_model`),
//! the lanes on the status bar (`lane_model`), the inbox's notices (`notices`) and the library panel's path lists
//! (`path_rows`). Their cxx-qt bridges are in `bridges`.
//! Their QML is the module `pg.gallery.library` (`FolderTree.qml` and `LogPanel.qml`), over the QObjects these modules name.

pub mod bridges;
pub mod failed_files;
pub mod folders;
pub mod lane_model;
pub mod library;
pub mod log_model;
pub mod notices;
pub mod path_rows;
