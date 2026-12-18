//! A check of the QML's text: a `Label`, `Text` or `TextArea` shows its text as rich text when it looks like markup (Qt's
//! `AutoText`), so a file, folder or view name, a path or an error holding `<b>` or `<img>` would be drawn as HTML (and
//! defeat the elision). Each one whose text isn't fixed words (a `words.text` or `words.phrase` call, or a literal) sets
//! its `textFormat`: `Text.PlainText`, unless it means otherwise.
//!
//! ## Plain text
//!
//! A `Label` or `Text` shows a value that looks like markup as rich text (Qt's `AutoText`), so a name, a path or an error
//! holding `<b>` would be drawn as HTML. Every one whose text isn't fixed words sets `textFormat: Text.PlainText`; the test
//! `qml_text::every_label_that_shows_a_value_is_plain_text` (`crates/desktop-shared/src/qml_text.rs`) fails on one that doesn't.
//!
//! ## Colour literals
//!
//! `Theme.qml` is the only QML file with a colour literal: a component names its colour there and uses the token. The test
//! `qml_text::no_colour_literal_outside_theme` fails on a quoted hex colour (`"#rgb"`, `"#rgba"`, `"#rrggbb"` or
//! `"#aarrggbb"`) or a quoted `"white"` or `"black"` in any other file. `"transparent"` is no literal: it is no colour.
//!
//! The QML is read by its syntax tree (`crate::qml_source`), so a comment that names a colour or a `text:` binding is not
//! a literal or a binding.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use crate::qml_source::{DESKTOP_CRATES, Qml};

/// Whether a `text:` value is fixed words: one `words.text(..)` or `words.phrase(..)` call, or a string literal.
fn is_fixed(value: &str) -> bool {
    let value = value.trim();
    let call = ["words.text(", "words.phrase("].iter().any(|head| value.starts_with(head))
        && value.ends_with(')')
        && value.matches('(').count() == 1;
    let literal = value.len() >= 2 && value.starts_with('"') && value.ends_with('"') && value.matches('"').count() == 2;
    call || literal
}

/// Whether a quoted string is a colour literal: a hex colour ("#" and 3, 4, 6 or 8 hex digits), or "white" or "black".
fn is_colour_literal(text: &str) -> bool {
    let hex = text
        .strip_prefix('#')
        .is_some_and(|digits| matches!(digits.len(), 3 | 4 | 6 | 8) && digits.bytes().all(|b| b.is_ascii_hexdigit()));
    hex || text == "white" || text == "black"
}

/// The QML files of the desktop's crates' `qml` folders: each one's name and its source.
fn qml_files() -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut out = Vec::new();
    for krate in DESKTOP_CRATES {
        let dir = root.join(krate).join("qml");
        if !dir.is_dir() {
            continue;
        }
        for file in fs::read_dir(&dir).expect("a QML folder") {
            let path = file.expect("a QML file").path();
            if path.extension().is_none_or(|e| e != "qml") {
                continue;
            }
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
            out.push((name, fs::read_to_string(&path).expect("a readable QML file")));
        }
    }
    out
}

#[test]
fn every_label_that_shows_a_value_is_plain_text() {
    let mut unmarked = Vec::new();
    for (name, src) in qml_files() {
        for object in Qml::parse(&src).text_objects(&["Label", "Text", "TextArea"]) {
            if let Some(value) = &object.text
                && !is_fixed(value)
                && !object.text_format
            {
                unmarked.push(format!("{name}:{}: {value}", object.line));
            }
        }
    }
    assert!(unmarked.is_empty(), "these show a value without a textFormat (Text.PlainText): {unmarked:#?}");
}

#[test]
fn fixed_words_need_no_text_format_and_values_do() {
    assert!(is_fixed(r#"words.text("ui-close")"#));
    assert!(is_fixed(r#""1:1""#));
    assert!(!is_fixed("bar.message"));
    assert!(!is_fixed(r#"bar.paused ? words.text("ui-resume") : words.text("ui-pause")"#));
}

#[test]
fn a_text_binding_is_the_objects_own() {
    let src = "Label {\n  id: x\n  // text: not.a.binding\n  text: row.message\n  ToolTip.text: other\n}\n";
    let objects = Qml::parse(src).text_objects(&["Label"]);
    assert_eq!(objects.len(), 1);
    assert_eq!(objects[0].text.as_deref(), Some("row.message"));
    assert_eq!(objects[0].line, 1);
    assert!(!objects[0].text_format);
    let formatted =
        Qml::parse("Text {\n  text: row.message\n  textFormat: Text.PlainText\n}\n").text_objects(&["Text"]);
    assert!(formatted[0].text_format);
    assert!(Qml::parse("Label { id: x }").text_objects(&["Label"])[0].text.is_none());
}

#[test]
fn no_colour_literal_outside_theme() {
    let mut literals = Vec::new();
    for (name, src) in qml_files() {
        if name == "Theme.qml" {
            continue;
        }
        for (line, text) in Qml::parse(&src).strings() {
            if is_colour_literal(text) {
                literals.push(format!("{name}:{line}: \"{text}\""));
            }
        }
    }
    assert!(literals.is_empty(), "a colour literal outside Theme.qml (name it there as a token): {literals:#?}");
}

/// Qt's own controls. The window takes each one through its own set (plan 2.1, D1): a `Button` that the keys pass over, a list
/// that doesn't give them back, a field that doesn't put back its text.
const RAW_CONTROLS: &[&str] = &[
    "Button",
    "ToolButton",
    "CheckBox",
    "ComboBox",
    "TextField",
    "TextArea",
    "TextEdit",
    "SpinBox",
    "Slider",
    "ItemDelegate",
    "Menu",
    "MenuItem",
    "Dialog",
    "Popup",
];

/// The set itself: its files wrap Qt's controls, so they use them. ModalPanel is the panels' base, a `Popup` that gives the
/// keys to its content and back on close (plan 3.1); the panels build on it, so they use no popup of their own.
const CONTROL_SET: &[&str] = &[
    "KeyButton.qml",
    "KeyCheckBox.qml",
    "KeyDropDown.qml",
    "KeyField.qml",
    "KeyGroup.qml",
    "KeyItemDelegate.qml",
    "KeyNumberBox.qml",
    "KeySlider.qml",
    "KeyTextArea.qml",
    "KeyTextEdit.qml",
    "KeyToolButton.qml",
    "ModalPanel.qml",
];

/// The files that still use a raw control (plan 2.5): the list of what still has to move. It only gets shorter, and a file
/// is taken off it once its last raw control is gone (the test says so).
const STILL_RAW: &[&str] = &[
    // Phase 3 (the panels' popups): dialogs, the viewer's popup, and the menus.
    "ConfirmDialog.qml",
    "GalleryPage.qml",
    "ResultTile.qml",
    "SaveViewDialog.qml",
    "ViewsMenu.qml",
    "YandexPreview.qml",
    // Phase 5 (the tree, the log): the tree's rows (D2) and the log's run list, which is a drop-down's delegate.
    "FolderTree.qml",
    "LogPanel.qml",
];

#[test]
fn raw_qt_controls_only_in_the_control_set_and_the_listed_files() {
    let mut raw = Vec::new();
    let mut files = BTreeSet::new();
    for (name, src) in qml_files() {
        if CONTROL_SET.contains(&name.as_str()) {
            continue;
        }
        for (line, kind) in Qml::parse(&src).object_types() {
            if RAW_CONTROLS.contains(&kind) {
                raw.push(format!("{name}:{line}: {kind}"));
                files.insert(name.clone());
            }
        }
    }
    let unlisted: Vec<String> = raw
        .iter()
        .filter(|hit| !STILL_RAW.contains(&hit.split(':').next().unwrap_or_default()))
        .cloned()
        .collect();
    assert!(
        unlisted.is_empty(),
        "a raw Qt control outside the set (KeyButton, KeyDropDown, KeyField, KeyNumberBox): use the set's one, or list the file in STILL_RAW: {unlisted:#?}"
    );
    let stale: Vec<&&str> = STILL_RAW.iter().filter(|name| !files.contains(**name)).collect();
    assert!(stale.is_empty(), "these no longer use a raw control; take them off STILL_RAW: {stale:#?}");
}

#[test]
fn a_raw_control_is_found_as_an_object_and_in_an_inline_component() {
    // A component's own type is an object too; a control named in a comment or a string is not one.
    let src = "Item {\n  // Button { }\n  property string s: \"ComboBox {\"\n  Button { id: b }\n}\ncomponent Chip: ToolButton {\n}\n";
    let kinds: Vec<(usize, &str)> = Qml::parse(src).object_types();
    assert_eq!(kinds, [(1, "Item"), (4, "Button"), (6, "ToolButton")]);
}

#[test]
fn a_colour_literal_is_a_quoted_hex_or_named_colour_outside_a_comment() {
    // Wrapped in an object, so the snippet is QML, and ended by a newline, so a trailing `//` comment ends too.
    let colours = |property: &str| -> Vec<String> {
        Qml::parse(&format!("Item {{ {property}\n}}"))
            .strings()
            .into_iter()
            .map(|(_, text)| text)
            .filter(|text| is_colour_literal(text))
            .map(String::from)
            .collect()
    };
    assert_eq!(colours("color: \"#888888\""), ["#888888"]);
    assert_eq!(colours("border.color: \"#40ffffff\""), ["#40ffffff"]);
    assert_eq!(colours("styleColor: \"black\""), ["black"]);
    assert_eq!(colours("color: \"#abc\""), ["#abc"]);
    assert!(colours("color: Theme.hintText // was \"#888888\"").is_empty());
    assert!(colours("color: \"transparent\"").is_empty());
    assert!(colours("text: \"#1 of 2\"").is_empty());
    assert!(colours("text: \"#abcde\"").is_empty());
}

#[test]
fn apostrophes_braces_regexes_and_templates_are_read_as_the_grammar_reads_them() {
    // An apostrophe in a comment opens no string, and a brace in a string closes no block.
    let src = "Item {\n  // it's \"#888888\" here\n  property string s: \"}\"\n  color: \"#123456\"\n}\n";
    let strings: Vec<&str> = Qml::parse(src).strings().into_iter().map(|(_, text)| text).collect();
    assert_eq!(strings, ["}", "#123456"]);
    // A template literal and a regular expression are no string literal.
    assert!(Qml::parse("Item { property string t: `\"#888888\"` }").strings().is_empty());
    assert!(Qml::parse("Item { property var r: /\"#888888\"/ }").strings().is_empty());
}
