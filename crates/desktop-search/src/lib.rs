//! The desktop's search: the filter bar's query and its list facets, the Yandex reverse image search from the viewer, and the
//! image providers that serve the search's pictures. Its Qt module is `pg.gallery.search` (FilterPanel.qml, YandexPanel.qml,
//! ResultTile.qml and YandexPreview.qml), over the `Filters`, `FacetChoices` and `YandexSearch` objects. The listing and the
//! catalog are read through `pg_desktop_shared` and `pg_desktop_core`; the App registers the image providers, and a fit's
//! outcome goes to the sink the gallery's model sets (`pg_desktop_core::fit`).

// The cxx-qt and cxx bridges and the state they hold (bridges.rs).
pub mod bridges;
pub mod facet_choices;
pub mod filters;
pub mod providers;
pub mod yandex;
