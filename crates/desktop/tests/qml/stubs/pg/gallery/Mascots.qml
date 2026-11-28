// A stub of the Mascots object (crates/desktop/src/bridges/mascots_bridge.rs): the mascots' count, which the real one takes
// from build.rs. A Rust test (words.rs) checks this number against the constant `MASCOT_COUNT`, so the two agree.
import QtQuick

QtObject {
    readonly property int count: 40
}
