//! The cxx-qt bridges of the library's QML module (`pg.gallery.library`): the library, the folder tree, the failed files of
//! a ledger, the log view, the lanes, the inbox's notices and the library panel's path lists. Each `<name>_bridge` is the
//! bridge of `crate::<name>`, and
//! each `<name>_state` is the state that bridge's QObject holds (the struct its generated code names in a public
//! interface, so it is `pub` and lives here with it). They sit in one directory because cxx-qt-build takes one directory
//! per QML module (build.rs lists the files).

pub mod failed_files_bridge;
pub mod failed_files_state;
pub mod folders_bridge;
pub mod folders_state;
pub mod lane_model_bridge;
pub mod lane_model_state;
pub mod library_bridge;
pub mod library_state;
pub mod log_model_bridge;
pub mod log_model_state;
pub mod notices_bridge;
pub mod notices_state;
pub mod path_rows_bridge;
pub mod path_rows_state;
