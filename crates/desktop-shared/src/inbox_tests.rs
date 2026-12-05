//! The inbox's QML against the ledgers' codes. The inbox names the scan folders' code as a constant, which must be the
//! ledger's code (`pg_desktop_core::ledgers::kind_code`). The QML is this crate's (`qml/InboxPanel.qml`), so the test is here,
//! and not in the core crate, which holds the codes.

use pg_desktop_core::ledgers::kind_code;
use pg_model::notice::LedgerKind;

#[test]
fn the_inbox_names_the_scan_folders_code() {
    let qml = include_str!("../qml/InboxPanel.qml");
    let code = kind_code(Some(LedgerKind::ScanFolders));
    let line = format!("readonly property int scanFoldersCode: {code}");
    assert!(qml.lines().any(|l| l.trim() == line), "InboxPanel.qml does not declare `{line}`");
}
