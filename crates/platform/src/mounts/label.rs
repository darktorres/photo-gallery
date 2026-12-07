//! A volume's label as the app shows it. A label is text the disk's owner chose, so it is cleaned where it is read: a label
//! cannot hide text (a bidi override), break a line, fake a path (`[name]place` is how an offline volume is shown), or run
//! on for a screen.

/// The longest label kept, in characters.
const MAX_CHARS: usize = 64;

/// The label as it is shown: control and bidi characters removed, every run of whitespace one space, the path separators
/// and brackets replaced with `_` (so a label cannot read as a path), and at most 64 characters. Empty when nothing is
/// left.
pub fn display_label(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(MAX_CHARS * 4));
    let mut pending_space = false;
    for c in raw.chars() {
        if c.is_whitespace() {
            pending_space = true;
            continue;
        }
        if c.is_control() || is_bidi_or_separator(c) {
            continue;
        }
        if pending_space && !out.is_empty() {
            out.push(' ');
        }
        pending_space = false;
        out.push(if matches!(c, '\\' | '/' | '[' | ']') { '_' } else { c });
    }
    out.chars().take(MAX_CHARS).collect()
}

/// The bidi controls, and the line and paragraph separators: they reorder or split what is shown, so they go.
fn is_bidi_or_separator(c: char) -> bool {
    matches!(
        c,
        '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}' | '\u{2028}' | '\u{2029}'
    )
}

#[cfg(test)]
mod tests {
    use super::display_label;

    #[test]
    fn a_plain_label_is_kept() {
        assert_eq!(display_label("Photos 2019"), "Photos 2019");
    }

    #[test]
    fn a_bidi_override_is_removed_so_the_text_cannot_be_reordered() {
        // U+202E (right-to-left override) would show "exe.txt" as "txt.exe".
        assert_eq!(display_label("safe\u{202E}exe.txt"), "safeexe.txt");
        assert_eq!(display_label("a\u{2066}b\u{2069}c\u{200F}d\u{061C}e"), "abcde");
    }

    #[test]
    fn control_characters_and_line_separators_are_removed_and_whitespace_is_one_space() {
        // The bell is removed; the tab, the CRLF and the two separators are whitespace, each run one space.
        assert_eq!(display_label("a\u{0007}b\tc\r\nd\u{2028}e\u{2029}f"), "ab c d e f");
        assert_eq!(display_label("   spaced   out   "), "spaced out");
    }

    #[test]
    fn separators_and_brackets_are_replaced_so_a_label_cannot_fake_a_path() {
        assert_eq!(display_label(r"a\b/c[d]"), "a_b_c_d_");
        assert_eq!(display_label("<b>x"), "<b>x", "markup is kept as text: the label is shown, not parsed");
    }

    #[test]
    fn a_long_label_is_cut_to_64_characters_at_a_character_edge() {
        let long: String = "é".repeat(200);
        let shown = display_label(&long);
        assert_eq!(shown.chars().count(), 64);
        assert!(shown.chars().all(|c| c == 'é'), "no half character");
    }

    #[test]
    fn a_label_of_nothing_is_empty() {
        assert_eq!(display_label(" \u{202E}\t\u{0000} "), "");
    }

    #[test]
    fn a_lone_surrogate_has_already_become_the_replacement_character() {
        // `String::from_utf16_lossy` turns a lone surrogate into U+FFFD before the label gets here: it is kept as text.
        let from_wide = String::from_utf16_lossy(&[0x41, 0xD800, 0x42]);
        assert_eq!(display_label(&from_wide), "A\u{FFFD}B");
    }
}
