//! The words QML shows that it can't make itself, from `pg_wording`: the rating symbols, the timecodes, and the
//! front end's own literals (the labels and tooltips, by their `ui.ftl` id). One object per component that needs them,
//! made inside it (as the other facades are).

use crate::bridges::words_bridge::qobject;

use cxx_qt_lib::QString;

impl qobject::Words {
    /// The rating's symbol, for a rating from 0 to 5 (a value outside it is clamped).
    pub fn rating_symbol(&self, rating: i32) -> QString {
        let rating = u8::try_from(rating.clamp(0, 5)).unwrap_or(0);
        QString::from(&pg_wording::rating_symbol(rating).to_string())
    }

    /// The verdict's symbol, for a verdict code from 0 (none) to 3 (pick); a code outside it shows nothing.
    pub fn verdict_symbol(&self, verdict: i32) -> QString {
        let symbol = u8::try_from(verdict).map_or("", pg_wording::verdict_symbol);
        QString::from(&symbol.to_string())
    }

    /// The fix mark's symbol.
    pub fn fix_symbol(&self) -> QString {
        QString::from(&pg_wording::FIX_SYMBOL.to_string())
    }

    /// The timecode of `seconds` (a negative count is 0).
    pub fn timecode(&self, seconds: i32) -> QString {
        QString::from(&pg_wording::timecode(u64::try_from(seconds).unwrap_or(0)))
    }

    /// The count `n`, with its digits grouped (a negative count is 0).
    pub fn count(&self, n: i32) -> QString {
        QString::from(&pg_wording::group_digits(u64::try_from(n).unwrap_or(0)))
    }

    /// The front end's own literal `id` (its `ui.ftl` entry), with no values.
    pub fn text(&self, id: &QString) -> QString {
        QString::from(&pg_wording::ui(&String::from(id), 0.0, "", ""))
    }

    /// The entry `id` with its values: `count` is the number its plural selector reads (`$count ->`), and an entry with no
    /// selector takes 0 there, since the count is then not read. `value` fills `$text`, `second` fills `$other`.
    pub fn phrase(&self, id: &QString, count: f64, value: &QString, second: &QString) -> QString {
        QString::from(&pg_wording::ui(&String::from(id), count, &String::from(value), &String::from(second)))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::{Path, PathBuf};

    use pg_model::containers::SetExt as _;

    use crate::qml_source::{DESKTOP_CRATES, Qml};

    /// The QML files of the desktop's crates, in each crate's `qml` folder.
    fn qml_files() -> Vec<PathBuf> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        for krate in DESKTOP_CRATES {
            let dir = root.join(krate).join("qml");
            if !dir.is_dir() {
                continue;
            }
            for file in fs::read_dir(&dir).expect("a QML folder") {
                let path = file.expect("a QML file").path();
                if path.extension().is_some_and(|e| e == "qml") {
                    files.push(path);
                }
            }
        }
        files
    }

    /// The ids the QML asks the facade for: the first argument of each `words.text(` and `words.phrase(` call.
    fn ids_in_qml() -> BTreeSet<String> {
        let mut ids = BTreeSet::new();
        for path in qml_files() {
            let source = fs::read_to_string(&path).expect("a readable QML file");
            let qml = Qml::parse(&source);
            for callee in ["words.text", "words.phrase"] {
                ids.extend(qml.calls(callee).into_iter().flatten().map(String::from));
            }
        }
        ids
    }

    /// The ids the native front end asks for: `pg_wording::ui("id"` in the desktop's Rust sources, and `words.text("id"` in its
    /// C++ (the reload window's QML is written there).
    fn ids_in_native() -> BTreeSet<String> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut ids = BTreeSet::new();
        for krate in DESKTOP_CRATES {
            scan_for_ids(&root.join(krate).join("src"), "rs", r#"pg_wording::ui(""#, &mut ids);
            let cpp = root.join(krate).join("cpp");
            if cpp.is_dir() {
                scan_for_ids(&cpp, "cpp", r#"words.text(""#, &mut ids);
            }
        }
        ids
    }

    /// Adds the id after each `call` in the files of `dir` (and its subfolders) with the extension `ext`.
    fn scan_for_ids(dir: &Path, ext: &str, call: &str, ids: &mut BTreeSet<String>) {
        for entry in fs::read_dir(dir).expect("a source folder") {
            let path = entry.expect("a source entry").path();
            if path.is_dir() {
                scan_for_ids(&path, ext, call, ids);
                continue;
            }
            // This file names the calls in its own text (the patterns and the doc comments), so it is not scanned.
            if path.extension().is_none_or(|e| e != ext) || path.file_name().is_some_and(|n| n == "words.rs") {
                continue;
            }
            let source = fs::read_to_string(&path).expect("a readable source file");
            ids.extend(source.match_indices(call).map(|(at, _)| {
                let rest = source.get(at + call.len()..).unwrap_or_default();
                rest.split('"').next().unwrap_or_default().to_string()
            }));
        }
    }

    /// The entries of `ui.ftl`: the lines that start an entry (not a comment, a continuation or a variant).
    fn entries() -> BTreeSet<String> {
        include_str!("../../wording/locales/en/ui.ftl")
            .lines()
            .filter(|line| !line.starts_with(' ') && !line.starts_with('#'))
            .filter_map(|line| line.split_once(" =").map(|(id, _)| id.to_string()))
            .collect()
    }

    /// The entries of `ui.ftl` that other entries reference (`{ ui-id }`): the front end asks for those through the
    /// entry that references them, so they are not asked for by name.
    fn references() -> BTreeSet<String> {
        let source = include_str!("../../wording/locales/en/ui.ftl");
        source
            .match_indices("{ ui-")
            .map(|(at, _)| {
                let rest = source.get(at + "{ ".len()..).unwrap_or_default();
                rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>()
            })
            .collect()
    }

    /// The QML stub cannot read `pg_wording::RATING_SYMBOLS`, so its literal list is read here and must equal the Rust list:
    /// a change to one without the other fails this test rather than drifting.
    #[test]
    fn the_stub_rating_symbols_are_the_rust_ones() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../desktop/tests/qml/stubs/pg/gallery/Words.qml");
        let source = fs::read_to_string(&path).expect("the Words stub");
        let line = source
            .lines()
            .find(|line| line.contains("readonly property var symbols:"))
            .expect("the stub's symbols list");
        let stub: Vec<&str> = line.split('"').skip(1).step_by(2).collect();
        assert_eq!(stub, pg_wording::RATING_SYMBOLS);
    }

    /// The same check for the verdict symbols and the fix mark, which the stub also names by literal.
    #[test]
    fn the_stub_verdict_and_fix_symbols_are_the_rust_ones() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../desktop/tests/qml/stubs/pg/gallery/Words.qml");
        let source = fs::read_to_string(&path).expect("the Words stub");
        let line = source
            .lines()
            .find(|line| line.contains("readonly property var verdictSymbols:"))
            .expect("the stub's verdict symbols");
        let stub: Vec<&str> = line.split('"').skip(1).step_by(2).collect();
        assert_eq!(stub, pg_wording::VERDICT_SYMBOLS);
        // The function's body is on the lines after its header, so the symbol is read from the first `return` after it.
        let body = source.split("function fixSymbol()").nth(1).expect("the stub's fix symbol function");
        let fix = body.lines().find(|line| line.contains("return")).expect("the stub's fix symbol return");
        assert!(fix.contains(&format!("\"{}\"", pg_wording::FIX_SYMBOL)), "the stub's fix symbol: {fix}");
    }

    /// The QML stub of the `Mascots` count is read here, and must equal the constant the build counted: a stub that drifts
    /// from the files fails this test rather than the mascot tests passing on a wrong number.
    #[test]
    fn the_stub_mascot_count_is_the_build_count() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../desktop/tests/qml/stubs/pg/gallery/Mascots.qml");
        let source = fs::read_to_string(&path).expect("the Mascots stub");
        let line = source.lines().find(|line| line.contains("readonly property int count:")).expect("the stub's count");
        let stub: u32 =
            line.split("count:").nth(1).unwrap_or_default().trim().trim_end_matches(';').parse().expect("a number");
        assert_eq!(stub, crate::bridges::mascots_state::MASCOT_COUNT);
    }

    /// Every id the QML asks for is an entry of `ui.ftl`, and every entry is asked for by some QML. The key hint keys and
    /// labels, their separator and the selection line are worded by Rust (`pg_wording::hint`, the status bar), which hands
    /// the front end their text, so their ids count as asked for too.
    #[test]
    fn the_qml_words_and_the_ui_entries_are_the_same_set() {
        let mut used = ids_in_qml();
        used.extend(ids_in_native());
        for hint in pg_client::keys::Hint::ALL {
            used.put(hint.key_id().to_string());
            used.extend(hint.label_id().map(str::to_string));
        }
        used.extend(
            [
                pg_wording::HINT_SEPARATOR,
                pg_wording::SELECTION_LINE,
                // A volume that is not online: its tooltip (`volume_note`) and the status bar's word (`selection_volume_word`).
                pg_wording::VOLUME_OFFLINE,
                pg_wording::VOLUME_OFFLINE_NAMED,
                pg_wording::VOLUME_UNAVAILABLE,
                pg_wording::VOLUME_UNAVAILABLE_NAMED,
                pg_wording::SELECTION_OFFLINE,
                pg_wording::SELECTION_UNAVAILABLE,
                // An animation that couldn't be opened (`desktop-media`'s HUD words).
                pg_wording::PLAYER_OPEN_FAILED,
            ]
            .map(str::to_string),
        );
        used.extend(references());
        // The rating chips' and filter line's "Unrated" is worded by `pg_wording::choice_label`, which is not in the desktop's
        // sources, so it is named here. So are the verdict chips' words and the fix box's choices, which `choice_label`
        // and `describe` word.
        used.put("ui-unrated".to_string());
        // A range field's two ends are chosen by a ternary in `FilterPanel.qml` (`words.text(field.end === 0 ? … : …)`), which the
        // scan above does not read, so they are named here.
        used.extend(["ui-range-from", "ui-range-to"].map(str::to_string));
        used.extend(
            [
                "ui-verdict-unjudged",
                "ui-verdict-reject",
                "ui-verdict-maybe",
                "ui-verdict-pick",
                "ui-needs-work",
                "ui-not-marked-for-work",
            ]
            .map(str::to_string),
        );
        let known = entries();
        assert!(!used.is_empty(), "no words.text or words.phrase call found: is the QML folder right?");
        let missing: Vec<&String> = used.difference(&known).collect();
        let unused: Vec<&String> = known.difference(&used).collect();
        assert!(missing.is_empty(), "QML asks for ids that ui.ftl does not name: {missing:?}");
        assert!(unused.is_empty(), "ui.ftl names ids no QML asks for: {unused:?}");
    }

    /// A number reaches `words.phrase` through `words.count`, never as `"" + n`: the count is grouped there, and a raw
    /// number is not. Each `words.phrase(` call is one line, and none of them may concatenate a number.
    #[test]
    fn a_number_reaches_a_phrase_through_words_count() {
        for path in qml_files() {
            let source = fs::read_to_string(&path).expect("a readable QML file");
            for (at, _) in source.match_indices("words.phrase(") {
                let call = source.get(at..).unwrap_or_default().lines().next().unwrap_or_default();
                assert!(
                    !call.contains("\"\" +"),
                    "{}: a number is passed as \"\" + n, not words.count(n): {call}",
                    path.display()
                );
            }
        }
    }
}
