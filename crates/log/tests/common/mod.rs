//! What the integration tests share. Each test binary is one scenario (the pipeline's install is process-wide), and reads the
//! fallback folder through these helpers. A binary that declares this module uses every helper in it.

use serde_json::Value;

/// The records, in every file of the fallback folder, whose text holds `marker`. A test marks its records with a value
/// unique to its process, so the records that earlier runs left in the same folder are not counted.
pub(crate) fn fallback_records_with(marker: &str) -> Vec<Value> {
    let folder = pg_platform::dirs::temp_folder().join("pg-gallery-fallback");
    let Ok(entries) = std::fs::read_dir(&folder) else { return Vec::new() };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let Ok(bytes) = std::fs::read(entry.path()) else { continue };
        let records = pg_log::pipeline::read::parse_lines(&bytes);
        found.extend(records.into_iter().filter(|record| record.to_string().contains(marker)));
    }
    found
}
