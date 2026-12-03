//! What the tests of the words and of the messages share.

use std::sync::Arc;

use pg_model::location::{Location, ShowLocation};
use pg_model::rules::PathRules;

use super::words::ENGLISH;

/// A test's drives (as the catalog's fixture has them): each letter its own volume, whose serial is the letter's code
/// (`D:` is 0x44), mounted at its drive. A location on one shows as the path the test wrote.
struct TestDrives;

impl ShowLocation for TestDrives {
    fn show(&self, loc: &Location) -> String {
        let letter = u8::try_from(loc.volume()).ok().filter(u8::is_ascii_uppercase);
        let place = PathRules::Windows.display(loc.place());
        match letter {
            Some(letter) => format!("{}:\\{}", char::from(letter), place.trim_start_matches('\\')),
            None => PathRules::Windows.display_location(loc),
        }
    }

    fn rules(&self) -> PathRules {
        PathRules::Windows
    }
}

/// The places of a test's drives ([`TestDrives`]).
pub(crate) fn drives() -> crate::Places {
    crate::Places::new(Arc::new(TestDrives))
}

/// The location a test names by its Windows path's text: its parts on its drive's volume ([`TestDrives`]).
pub(crate) fn at(text: &str) -> Location {
    let path = PathRules::Windows.parse(text).expect("a test path");
    let letter = path.anchor.as_bytes().first().copied().unwrap_or(b'?').to_ascii_uppercase();
    Location::new(u64::from(letter), path.parts)
}

/// The ids of the entries in the English file: the lines `id = ...` that start a message (not a comment, not a
/// variant's line of a select expression, which is indented).
pub(super) fn entries_in_file() -> Vec<&'static str> {
    entries_of(ENGLISH)
}

/// The ids of the entries in the Fluent source `source`, as [`entries_in_file`] reads them.
pub(super) fn entries_of(source: &'static str) -> Vec<&'static str> {
    source
        .lines()
        .filter(|line| !line.starts_with(' ') && !line.starts_with('#'))
        .filter_map(|line| line.split_once(" =").map(|(id, _)| id))
        .collect()
}
