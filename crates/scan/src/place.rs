//! The walk's folders as the catalog holds them. The walk opens each folder by its full path (the root's full path,
//! which the mount table made from the root's location, then the names below it), and the catalog holds each by its
//! location: the root's location, then the same names. [`RootAt`] makes the one from the other where the walk reads or
//! writes the catalog.

use pg_model::location::Location;
use pg_model::rules::Path as RulePath;

/// The root of a walk: its location, and how many parts its full path has (the names below them are the location's
/// too).
#[derive(Clone, Debug)]
pub(crate) struct RootAt {
    location: Location,
    depth: usize,
}

impl RootAt {
    /// The root at `location`, opened at the full path `full`.
    pub(crate) fn new(location: Location, full: &RulePath) -> RootAt {
        RootAt { location, depth: full.parts.len() }
    }

    /// The root's location.
    pub(crate) fn location(&self) -> &Location {
        &self.location
    }

    /// The location of `path`, a folder or file the walk reached from the root (its full path starts with the root's).
    pub(crate) fn of(&self, path: &RulePath) -> Location {
        self.location.descendant(path.parts.get(self.depth..).unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use pg_model::rules::PathRules;

    use super::*;

    /// A folder under the root keeps the names below the root's full path, on the root's volume, whatever the root's full
    /// path is (a volume mounted in a folder of another drive).
    #[test]
    fn a_walked_path_is_the_root_s_location_and_the_names_below_it() {
        let rules = PathRules::Windows;
        let full = rules.parse(r"C:\mnt\d\Photos").unwrap();
        let root = RootAt::new(Location::new(9, rules.parse(r"X:\Photos").unwrap().parts), &full);
        let below = rules.parse(r"C:\mnt\d\Photos\2020\a.jpg").unwrap();
        assert_eq!(root.of(&below), Location::new(9, rules.parse(r"X:\Photos\2020\a.jpg").unwrap().parts));
        assert_eq!(root.of(&full), *root.location());
    }
}
