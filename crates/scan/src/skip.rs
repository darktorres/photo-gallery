//! The folders the walk does not descend into, by name: the NTFS system folders on every rule set, the quarantine on
//! Windows, and the trash, cache, thumbnail and system folders of the usual file managers and NAS systems on Posix.

use pg_model::rules::PathRules;

/// A folder name the walk does not descend into.
struct NameRule {
    /// The name, or its start when `prefix` is set (`.Trash-` matches `.Trash-1000`).
    name: &'static str,
    prefix: bool,
    /// Whether ASCII case is ignored in the comparison (NTFS names are case-insensitive; Posix names are exact).
    ignore_case: bool,
}

impl NameRule {
    fn matches(&self, name: &[u8]) -> bool {
        let want = self.name.as_bytes();
        let head = if self.prefix { name.get(..want.len()) } else { (name.len() == want.len()).then_some(name) };
        head.is_some_and(|head| if self.ignore_case { head.eq_ignore_ascii_case(want) } else { head == want })
    }
}

/// Skipped under every rule set, without case: the NTFS system folders, which a drive Windows has used carries. Mounted on
/// Linux, their deleted files would be walked as the library's.
const SKIP_ANY: &[NameRule] = &[
    NameRule { name: "$RECYCLE.BIN", prefix: false, ignore_case: true },
    NameRule { name: "System Volume Information", prefix: false, ignore_case: true },
];

/// Skipped on Windows, without case (NTFS names).
const SKIP_WINDOWS: &[NameRule] = &[NameRule { name: "_quarantine", prefix: false, ignore_case: true }];

/// Skipped on Posix, exactly: the trash, cache, thumbnail and system folders of the usual file managers and NAS systems
/// (`Pics` and `pics` are different folders there).
const SKIP_POSIX: &[NameRule] = &[
    NameRule { name: "lost+found", prefix: false, ignore_case: false },
    NameRule { name: ".Trash", prefix: false, ignore_case: false },
    NameRule { name: ".Trash-", prefix: true, ignore_case: false },
    NameRule { name: ".Trashes", prefix: false, ignore_case: false },
    NameRule { name: ".cache", prefix: false, ignore_case: false },
    NameRule { name: ".thumbnails", prefix: false, ignore_case: false },
    NameRule { name: "@eaDir", prefix: false, ignore_case: false },
    NameRule { name: "_quarantine", prefix: false, ignore_case: false },
];

/// Whether the walk does not descend into a folder named `name` under `rules`.
pub(crate) fn skipped_name(rules: PathRules, name: &[u8]) -> bool {
    let own = match rules {
        PathRules::Windows => SKIP_WINDOWS,
        PathRules::Posix => SKIP_POSIX,
    };
    SKIP_ANY.iter().chain(own).any(|skip| skip.matches(name))
}
