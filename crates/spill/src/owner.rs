//! The named users of scratch disk. Each owner has its own folder under a scratch root, and its claims are counted per owner.
//! A leaf module: the error type and the scratch root both name owners, so the type lives apart from either.

/// The named users of scratch disk. Each has its own folder under the root.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Owner {
    /// The catalog's SQLite temporary files.
    Sqlite,
    /// The scan's frames: the walk's pending folders.
    ScanFrames,
    /// The journal's runs.
    JournalRuns,
    /// The reorder buffer of ordered results.
    Reorder,
    /// The picker's runs.
    Picker,
    /// The tier-1 pass's runs.
    Tier1,
    /// The grid's runs.
    GridRuns,
    /// The tree's generations.
    TreeGenerations,
    /// The facet log.
    FacetLog,
    /// The copies of originals an outside tool reads (ExifTool), so its reads leave the originals' last-access times
    /// alone.
    ToolInputs,
}

impl Owner {
    /// Every owner.
    pub const ALL: [Owner; 10] = [
        Owner::Sqlite,
        Owner::ScanFrames,
        Owner::JournalRuns,
        Owner::Reorder,
        Owner::Picker,
        Owner::Tier1,
        Owner::GridRuns,
        Owner::TreeGenerations,
        Owner::FacetLog,
        Owner::ToolInputs,
    ];

    /// The owner's folder name under the root.
    pub fn folder(self) -> &'static str {
        match self {
            Owner::Sqlite => "sqlite",
            Owner::ScanFrames => "scan_frames",
            Owner::JournalRuns => "journal_runs",
            Owner::Reorder => "reorder",
            Owner::Picker => "picker",
            Owner::Tier1 => "tier1",
            Owner::GridRuns => "grid_runs",
            Owner::TreeGenerations => "tree_generations",
            Owner::FacetLog => "facet_log",
            Owner::ToolInputs => "tool_inputs",
        }
    }
}
