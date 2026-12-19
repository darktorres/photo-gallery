//! The filter panel's layouts: the seven styles the user switches between while the app runs. The style is a choice the
//! preferences keep (`pg_app::Prefs::filter_style`) and the panel reads; the front end lays the filters out in the style, and
//! the core only names it.

use serde::{Deserialize, Serialize};

/// The filter panel's layouts, in the order the panel's style menu lists them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilterStyle {
    /// One line per filter, which opens to show its values (the default).
    #[default]
    Lines,
    /// The filter names at the left, one filter's values at the right.
    Split,
    /// The values as tiles with a drawing and a word; the extensions as text tiles.
    Icons,
    /// The values as rows, each with a bar for its share of the largest count.
    Bars,
    /// The values as rows without boxes, like a folder tree.
    Rows,
    /// A button per filter, which opens a menu of its values.
    Menus,
    /// The active filters as tags, a search box, and every value in one list.
    Search,
}

impl FilterStyle {
    /// Every style, in the order the panel's style menu lists them. The index is the style's number in the front end.
    pub const ALL: [FilterStyle; 7] = [
        FilterStyle::Lines,
        FilterStyle::Split,
        FilterStyle::Icons,
        FilterStyle::Bars,
        FilterStyle::Rows,
        FilterStyle::Menus,
        FilterStyle::Search,
    ];

    /// The name the preferences file and the `--filter-style` option use.
    pub fn key(self) -> &'static str {
        match self {
            FilterStyle::Lines => "lines",
            FilterStyle::Split => "split",
            FilterStyle::Icons => "icons",
            FilterStyle::Bars => "bars",
            FilterStyle::Rows => "rows",
            FilterStyle::Menus => "menus",
            FilterStyle::Search => "search",
        }
    }

    /// The style a name is, or `None` for a name that is none of them.
    pub fn from_key(key: &str) -> Option<FilterStyle> {
        FilterStyle::ALL.into_iter().find(|style| style.key() == key)
    }

    /// The style at a front end's index (`FilterStyle::ALL`), or `None` past the end.
    pub fn from_index(index: i32) -> Option<FilterStyle> {
        usize::try_from(index).ok().and_then(|i| FilterStyle::ALL.get(i).copied())
    }

    /// This style's index in `FilterStyle::ALL`.
    pub fn index(self) -> i32 {
        FilterStyle::ALL.iter().position(|&style| style == self).and_then(|i| i32::try_from(i).ok()).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_styles_keep_their_names_and_their_order() {
        for (i, style) in FilterStyle::ALL.into_iter().enumerate() {
            let index = i32::try_from(i).unwrap();
            assert_eq!(FilterStyle::from_key(style.key()), Some(style));
            assert_eq!(FilterStyle::from_index(index), Some(style));
            assert_eq!(style.index(), index);
        }
        assert_eq!(FilterStyle::from_index(7), None);
        assert_eq!(FilterStyle::from_index(-1), None);
        assert_eq!(FilterStyle::from_key("LINES"), None, "the names are the file's, in lower case");
        assert_eq!(FilterStyle::default(), FilterStyle::Lines);
    }
}
