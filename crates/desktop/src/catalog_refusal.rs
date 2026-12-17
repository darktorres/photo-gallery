//! What the window says of a catalog that was refused.

use pg_model::refusal::CatalogRefusal;
use pg_wording::Message;

/// What the window says of a catalog file that was refused: worded by its kind, and the file is left as it was. `None` for
/// any other failure to open the catalog, which keeps its own text.
pub(crate) fn message(e: &pg_app::Error) -> Option<Message> {
    if let pg_app::Error::FolderMissing(folder) = e {
        return Some(Message::CatalogFolderMissing { path: folder.display().to_string() });
    }
    let (path, refusal) = e.catalog_refusal()?;
    let path = path.to_string();
    Some(match refusal {
        CatalogRefusal::NewerSchema { found, current, written_by } => Message::CatalogNewerSchema {
            path,
            found: found.to_string(),
            current: current.to_string(),
            built_by: written_by
                .as_deref()
                .filter(|b| !b.is_empty())
                .map(|b| format!(" by build {b}"))
                .unwrap_or_default(),
        },
        CatalogRefusal::Drift { found, why } => {
            Message::CatalogDrift { path, found: found.to_string(), detail: why.clone() }
        }
        CatalogRefusal::PredatesKeyVersion => Message::CatalogPredatesKeyVersion { path },
        CatalogRefusal::VolumesUnknown => Message::CatalogVolumesUnknown { path },
        CatalogRefusal::PathRules { detail, wanted } => {
            Message::CatalogPathRules { path, detail: detail.clone(), wanted: wanted.to_string() }
        }
        CatalogRefusal::OlderSchema { found, current } => {
            Message::CatalogOlderSchema { path, found: found.to_string(), current: current.to_string() }
        }
        CatalogRefusal::NewerMark { mark, found, current, written_by } => Message::CatalogNewerMark {
            path,
            mark: mark.to_string(),
            found: found.to_string(),
            current: current.to_string(),
            built_by: written_by
                .as_deref()
                .filter(|b| !b.is_empty())
                .map(|b| format!(" by build {b}"))
                .unwrap_or_default(),
        },
        CatalogRefusal::InUse => Message::CatalogInUse { path },
        CatalogRefusal::PathTooLong => Message::CatalogPathTooLong { path },
        CatalogRefusal::ReadOnly => Message::CatalogReadOnly { path },
    })
}
