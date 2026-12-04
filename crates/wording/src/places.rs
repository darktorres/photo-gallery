//! The places the words show locations at. A leaf of the crate: the messages and the notices hold a `Places`, and the
//! crate root re-exports it, so neither depends on the root.

use std::sync::Arc;

use pg_model::location::{Location, ShowLocation};
use pg_model::rules::PathRules;

/// How the words show a location ([`ShowLocation`]): the mount table, or the rules alone (a test, a log). Owned, so a
/// `Message` holds it; two are equal when they are the same table (a message compares its notice's words, not the
/// table's contents).
#[derive(Clone)]
pub struct Places(Arc<dyn ShowLocation + Send + Sync>);

impl Places {
    /// The locations shown by `show` (the mount table the app holds).
    pub fn new(show: Arc<dyn ShowLocation + Send + Sync>) -> Places {
        Places(show)
    }

    /// The locations shown with no mount table (`PathRules::display_location`): a test's, or a log's.
    pub fn rules(rules: PathRules) -> Places {
        Places(Arc::new(rules))
    }

    /// `loc` as text.
    pub fn show(&self, loc: &Location) -> String {
        self.0.show(loc)
    }

    /// A full path as text, under the rules the locations are shown under.
    pub fn show_path(&self, path: &pg_model::rules::Path) -> String {
        self.0.rules().display(path)
    }
}

impl std::fmt::Debug for Places {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Places")
    }
}

impl PartialEq for Places {
    fn eq(&self, other: &Places) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
