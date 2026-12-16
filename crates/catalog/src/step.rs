//! The Upgrade's steps, by name: a leaf module. The error type names them (`Error::UpgradePending`, `Error::Step`) and the
//! Upgrade runs them, so they live apart from both (the upgrade module depends on the error type, not the other way round).

use std::fmt;

/// One of the Upgrade's steps: one version mark's recompute, or one count's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The folders' keys follow this build's key algorithm (`key_version`), and the name index is rebuilt.
    Keys,
    /// The files the held extensions exclude are missing (`held_exts`).
    Held,
    /// The import's flags follow this build's import version (`import_version`).
    Import,
    /// The borders' flags follow this build's detector (`borders_version`).
    Borders,
    /// The taken values follow this system's zone (`taken_zone`).
    Taken,
    /// The owed pairs follow this build's pairing (`pairing_version`).
    Pairing,
    /// The thumbnails' failures are listed again (`thumbs_version`).
    Thumbs,
    /// The lane totals count every file (`root_sets`): owed by a catalog from before they were kept. No pass waits for it,
    /// and the totals are unknown until it is done.
    RootSets,
}

impl Step {
    /// The steps, in the order the service runs them: the folders' keys first, then the flags the lists read, and last the one
    /// no pass waits for.
    pub const ALL: [Step; 8] =
        [Step::Keys, Step::Held, Step::Import, Step::Borders, Step::Taken, Step::Pairing, Step::Thumbs, Step::RootSets];

    /// Whether some pass has work only once this step has landed: a list it gates, or files it makes due or lists again. The
    /// lanes are woken when the last of these has landed, not when the count behind them has.
    pub(crate) fn passes_wait(self) -> bool {
        self != Step::RootSets
    }

    /// The step's name, for the messages and the status line.
    pub fn name(self) -> &'static str {
        match self {
            Step::Keys => "keys",
            Step::Held => "held",
            Step::Import => "import",
            Step::Borders => "borders",
            Step::Taken => "taken",
            Step::Pairing => "pairing",
            Step::Thumbs => "thumbs",
            Step::RootSets => "root_sets",
        }
    }

    /// The step's seeded `meta` key (`baseline.sql`, and version 6 for the lane totals').
    pub(crate) fn key(self) -> &'static str {
        match self {
            Step::Keys => "upgrade_keys",
            Step::Held => "upgrade_held",
            Step::Import => "upgrade_import",
            Step::Borders => "upgrade_borders",
            Step::Taken => "upgrade_taken",
            Step::Pairing => "upgrade_pairing",
            Step::Thumbs => "upgrade_thumbs",
            Step::RootSets => "upgrade_root_sets",
        }
    }
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The steps' names, joined, for the message of [`crate::error::Error::UpgradePending`].
pub(crate) fn steps_text(steps: &[Step]) -> String {
    steps.iter().map(|step| step.name()).collect::<Vec<_>>().join(", ")
}
