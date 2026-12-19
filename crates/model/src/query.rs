//! The query a view filters by and the order it sorts in: the data, and the edits a filter bar makes to it, as
//! typed values. Facets combine with AND, the values inside one list facet with OR, and an empty facet filters nothing.
//! The reject hide (`hide_rejected`) filters by default; it is a facet only as `QueryFacet::ShowRejectedToo`.
//! The SQL is the query compiler's (`pg-query`), and so is the JSON the views and the session store: the serde names
//! kept here are the stored ones. Text typed into a filter is read by the client (`pg_client::input`), which gives this
//! module values.

use alloc::string::String;
use alloc::vec::Vec;

use serde::{Deserialize, Deserializer, Serialize};

use crate::date::Day;
use crate::media::MediaType;
use crate::rating::{Rating, RatingError};
use crate::verdict::{Verdict, VerdictError};

/// Upright shape. Within 1% of square counts as square.
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
#[derive(strum::EnumString, strum::IntoStaticStr, strum::EnumIter)]
#[strum(serialize_all = "snake_case")]
pub enum Shape {
    /// Wider than it is tall.
    Landscape,
    /// Taller than it is wide.
    Portrait,
    /// As wide as it is tall.
    Square,
}

impl Shape {
    /// The name in JSON.
    pub fn key(self) -> &'static str {
        self.into()
    }

    /// The shape the name stands for, if it is one.
    pub fn from_key(key: &str) -> Option<Shape> {
        key.parse().ok()
    }
}

/// Where a file is in the import.
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
#[derive(strum::EnumString, strum::IntoStaticStr, strum::EnumIter)]
#[strum(serialize_all = "snake_case")]
pub enum ImportStatus {
    /// Analyzed, and the analysis is current.
    Imported,
    /// Not analyzed yet, or changed since (the background job will get to it).
    Pending,
    /// The import couldn't read or decode it.
    Failed,
}

impl ImportStatus {
    /// The name in JSON.
    pub fn key(self) -> &'static str {
        self.into()
    }

    /// The status the name stands for, if it is one.
    pub fn from_key(key: &str) -> Option<ImportStatus> {
        key.parse().ok()
    }
}

/// Borders, as the filter sees them: none found, or a side found of a class (`detection::Class`). Borders the user
/// marked as not a border count as none.
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[serde(rename_all = "lowercase")]
#[derive(strum::EnumString, strum::IntoStaticStr, strum::EnumIter, strum::EnumCount)]
#[strum(serialize_all = "snake_case")]
pub enum BorderFacet {
    /// No border found.
    None,
    /// A black border.
    Black,
    /// A white border.
    White,
    /// A border of a colour.
    Color,
    /// A blurred border.
    Blur,
}

impl BorderFacet {
    /// The name in JSON (a class's, `detection::Class::key`).
    pub fn key(self) -> &'static str {
        self.into()
    }

    /// The border facet the name stands for, if it is one.
    pub fn from_key(key: &str) -> Option<BorderFacet> {
        key.parse().ok()
    }
}

/// A rating the query keeps: unrated, or a number of stars. In JSON, 0 is unrated and 1 to 5 the stars.
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub enum RatingFilter {
    /// Not rated.
    Unrated,
    /// A number of stars, from 1 to 5.
    Stars(Rating),
}

impl TryFrom<u8> for RatingFilter {
    type Error = RatingError;

    /// 0 is unrated; a rating from 1 to 5 is its stars; anything else is refused as [`Rating`] refuses it.
    fn try_from(n: u8) -> Result<RatingFilter, RatingError> {
        match n {
            0 => Ok(RatingFilter::Unrated),
            n => Rating::try_from(n).map(RatingFilter::Stars),
        }
    }
}

impl From<RatingFilter> for u8 {
    fn from(rating: RatingFilter) -> u8 {
        match rating {
            RatingFilter::Unrated => 0,
            RatingFilter::Stars(stars) => stars.get(),
        }
    }
}

/// A verdict the query keeps: unjudged, or one verdict. In JSON, 0 is unjudged and 1 to 3 the verdicts
/// (`Verdict::code`). A verdict is the user's cull, catalog only; it is not a fact of the file.
#[cfg_attr(feature = "specta", derive(specta::Type), specta(type = u8))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub enum VerdictFilter {
    /// No verdict yet: the file has none (`Option::None` of a `Verdict`).
    Unjudged,
    /// The file has this verdict.
    Is(Verdict),
}

impl VerdictFilter {
    /// Every choice the filter bar offers, in its order: unjudged, then reject, maybe and pick.
    pub const ALL: [VerdictFilter; 4] = [
        VerdictFilter::Unjudged,
        VerdictFilter::Is(Verdict::Reject),
        VerdictFilter::Is(Verdict::Maybe),
        VerdictFilter::Is(Verdict::Pick),
    ];
}

impl TryFrom<u8> for VerdictFilter {
    type Error = VerdictError;

    /// 0 is unjudged; a number from 1 to 3 is its verdict; anything else is refused as [`Verdict`] refuses it.
    fn try_from(n: u8) -> Result<VerdictFilter, VerdictError> {
        match n {
            0 => Ok(VerdictFilter::Unjudged),
            n => Verdict::try_from(n).map(VerdictFilter::Is),
        }
    }
}

impl From<VerdictFilter> for u8 {
    fn from(filter: VerdictFilter) -> u8 {
        match filter {
            VerdictFilter::Unjudged => 0,
            VerdictFilter::Is(verdict) => verdict.code(),
        }
    }
}

/// What a view sorts by.
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
#[derive(strum::EnumString, strum::IntoStaticStr, strum::EnumIter)]
#[strum(serialize_all = "snake_case")]
pub enum SortKey {
    /// Folders together, in path order (all drives of a merged folder as one), then by name.
    Name,
    /// The file's extension (its type), in lower case: `jpg` before `png`; files without one last.
    Extension,
    /// The file's size in bytes.
    Size,
    /// When the file was last modified.
    Modified,
    /// When it was taken; files that don't say sort by their modified time (as local wall-clock time).
    Taken,
    /// When the file system says it was created; files that don't say last.
    Created,
    /// The stars it has; unrated files last.
    Rating,
    /// The number of megapixels.
    Megapixels,
    /// Upright width in pixels.
    Width,
    /// Upright height in pixels.
    Height,
    /// Width over height: the widest first, the tallest last.
    #[serde(rename = "aspect_ratio")]
    AspectRatio,
    /// The length of a video.
    Duration,
    /// Frames in the file: animated images and videos with the most first.
    Frames,
    /// The verdict: reject, maybe, then pick in ascending order (reversed when it runs down); unjudged files last
    /// either way.
    Verdict,
    /// The largest share of the image borders take on any one side; files without borders last.
    Borders,
}

impl SortKey {
    /// The name in JSON.
    pub fn key(self) -> &'static str {
        self.into()
    }

    /// The sort key the name stands for, if it is one.
    pub fn from_key(key: &str) -> Option<SortKey> {
        key.parse().ok()
    }
}

/// A sort: its key, and whether it runs down.
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub struct Sort {
    /// What to sort by.
    pub key: SortKey,
    /// Whether it runs down, from the largest or last to the smallest or first.
    #[serde(default)]
    pub descending: bool,
}

impl Default for Sort {
    fn default() -> Sort {
        Sort { key: SortKey::Name, descending: false }
    }
}

/// A numeric range; either end may be open. Both ends are included.
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[derive(Serialize, Deserialize, Clone, Copy, Default, PartialEq, Debug)]
#[serde(default)]
pub struct Range {
    /// The lower end, or `None` when it is open.
    pub min: Option<f64>,
    /// The upper end, or `None` when it is open.
    pub max: Option<f64>,
}

impl Range {
    /// Whether both ends are open.
    pub fn is_empty(&self) -> bool {
        self.min.is_none() && self.max.is_none()
    }
}

/// Calendar days, both included; either end may be open.
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[derive(Serialize, Deserialize, Clone, Copy, Default, PartialEq, Eq, Debug)]
#[serde(default)]
pub struct DateRange {
    /// Days in JSON are `YYYY-MM-DD`; a stored date that doesn't parse doesn't filter, as before.
    #[serde(deserialize_with = "lenient_day")]
    pub from: Option<Day>,
    /// The last day, or `None` when it is open.
    #[serde(deserialize_with = "lenient_day")]
    pub to: Option<Day>,
}

impl DateRange {
    /// Whether both ends are open.
    pub fn is_empty(&self) -> bool {
        self.from.is_none() && self.to.is_none()
    }
}

fn lenient_day<'de, D: Deserializer<'de>>(de: D) -> Result<Option<Day>, D::Error> {
    Ok(Option::<String>::deserialize(de)?.as_deref().and_then(Day::parse))
}

/// The facets a view filters by, and whether the rejected files are left out (`hide_rejected`).
/// `Query::default()` shows every file but the rejected ones.
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Query {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    /// The media types the query shows.
    pub types: Vec<MediaType>,
    /// Lower-case extensions without the dot.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exts: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    /// The ratings the query shows.
    pub ratings: Vec<RatingFilter>,
    /// The verdicts the query shows: unjudged, or one of the verdicts (catalog only).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub verdicts: Vec<VerdictFilter>,
    #[serde(skip_serializing_if = "Range::is_empty")]
    /// The size in megabytes.
    pub size_mb: Range,
    #[serde(skip_serializing_if = "Range::is_empty")]
    /// The size in megapixels.
    pub megapixels: Range,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    /// The shapes the query shows.
    pub shapes: Vec<Shape>,
    /// When it was taken (`analysis.taken`, wall-clock time).
    #[serde(skip_serializing_if = "DateRange::is_empty")]
    pub taken: DateRange,
    /// Last modified, in this computer's time zone.
    #[serde(skip_serializing_if = "DateRange::is_empty")]
    pub modified: DateRange,
    /// Seconds; videos only (anything without a duration is left out when set).
    #[serde(skip_serializing_if = "Range::is_empty")]
    pub duration_s: Range,
    /// Some(true): files with a duplicate among the present files (identical bytes, identical pixels or a tier-1
    /// pair within `pg_model::pdq::GROUP_DISTANCE`); Some(false): imported files without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duplicates: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    /// The import statuses the query shows.
    pub status: Vec<ImportStatus>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    /// The border facets the query shows.
    pub borders: Vec<BorderFacet>,
    /// The review: Some(true), files whose borders the user marked as not a border; Some(false), files with borders
    /// found and not marked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_marked: Option<bool>,
    /// The fix mark: Some(true), files marked as needing work; Some(false), files not marked (catalog only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<bool>,
    /// Whether the rejected files are left out (the default). Off, and with no reject in the verdict filter, the
    /// rejected files are listed too.
    #[serde(skip_serializing_if = "is_true")]
    pub hide_rejected: bool,
    /// Part of the file name, any case.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
}

/// Serde's `skip_serializing_if` for a flag that is on by default: the JSON leaves the default out.
fn is_true(on: &bool) -> bool {
    *on
}

impl Default for Query {
    /// Everything but the rejected files: the hide is on, and no facet filters.
    fn default() -> Query {
        Query {
            types: Vec::new(),
            exts: Vec::new(),
            ratings: Vec::new(),
            verdicts: Vec::new(),
            size_mb: Range::default(),
            megapixels: Range::default(),
            shapes: Vec::new(),
            taken: DateRange::default(),
            modified: DateRange::default(),
            duration_s: Range::default(),
            duplicates: None,
            status: Vec::new(),
            borders: Vec::new(),
            border_marked: None,
            fix: None,
            hide_rejected: true,
            name: String::new(),
        }
    }
}

/// A facet of the query: one filter the panel lists. `ALL` is the order the panel and the query's description list them
/// in, and a facet's index in it is how the window names it. Each is set or cleared on its own (`is_set`, `clear`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum QueryFacet {
    /// The media types.
    Types,
    /// The extensions.
    Exts,
    /// The ratings.
    Ratings,
    /// The verdicts.
    Verdicts,
    /// The rejected files, listed too (the hide off, with no verdict filter).
    ShowRejectedToo,
    /// The size in megabytes.
    SizeMb,
    /// The size in megapixels.
    Megapixels,
    /// The shapes.
    Shapes,
    /// When it was taken.
    Taken,
    /// When it was last modified.
    Modified,
    /// The length in seconds.
    DurationS,
    /// With a duplicate, or without one.
    Duplicates,
    /// The import statuses.
    Status,
    /// The borders' values.
    Borders,
    /// The review: borders marked as not a border, or not.
    BorderMarked,
    /// The fix mark: needs work, or not marked.
    Fix,
    /// Part of the file name.
    Name,
}

impl QueryFacet {
    /// Every facet, in the panel's order: the 17 that `Query::active` counts.
    pub const ALL: [QueryFacet; 17] = [
        QueryFacet::Types,
        QueryFacet::Exts,
        QueryFacet::Ratings,
        QueryFacet::Verdicts,
        QueryFacet::ShowRejectedToo,
        QueryFacet::SizeMb,
        QueryFacet::Megapixels,
        QueryFacet::Shapes,
        QueryFacet::Taken,
        QueryFacet::Modified,
        QueryFacet::DurationS,
        QueryFacet::Duplicates,
        QueryFacet::Status,
        QueryFacet::Borders,
        QueryFacet::BorderMarked,
        QueryFacet::Fix,
        QueryFacet::Name,
    ];
}

/// A list facet of the query: one field whose values the filter bar lists (`Choice::facet` says which a value is of;
/// the client keeps the bar's order, `pg_client::facets::ALL`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ListFacet {
    /// The media types.
    Types,
    /// The extensions.
    Exts,
    /// The ratings.
    Ratings,
    /// The verdicts.
    Verdicts,
    /// The shapes.
    Shapes,
    /// The import statuses.
    Status,
    /// The border facets.
    Borders,
}

/// A value a list facet chooses.
#[derive(Clone, PartialEq, Debug)]
pub enum Choice {
    /// A media type.
    Type(MediaType),
    /// An extension.
    Ext(String),
    /// A rating.
    Rating(RatingFilter),
    /// A verdict.
    Verdict(VerdictFilter),
    /// A shape.
    Shape(Shape),
    /// An import status.
    Status(ImportStatus),
    /// A border facet.
    Border(BorderFacet),
}

impl Choice {
    /// The list facet the value belongs to.
    pub fn facet(&self) -> ListFacet {
        match self {
            Choice::Type(_) => ListFacet::Types,
            Choice::Ext(_) => ListFacet::Exts,
            Choice::Rating(_) => ListFacet::Ratings,
            Choice::Verdict(_) => ListFacet::Verdicts,
            Choice::Shape(_) => ListFacet::Shapes,
            Choice::Status(_) => ListFacet::Status,
            Choice::Border(_) => ListFacet::Borders,
        }
    }
}

/// A range facet of the query: its numbers, as the filter bar edits them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RangeFacet {
    /// The size in megabytes.
    SizeMb,
    /// The size in megapixels.
    Megapixels,
    /// The length in seconds.
    DurationS,
}

/// A day facet of the query.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DateFacet {
    /// When it was taken.
    Taken,
    /// When it was last modified.
    Modified,
}

/// The end of a numeric range.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum End {
    /// The lower end.
    Min,
    /// The upper end.
    Max,
}

/// The end of a day range.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DayEnd {
    /// The first day.
    From,
    /// The last day.
    To,
}

impl Query {
    /// Whether it is `Query::default()`: no facet set and the reject hide on. The default still hides the rejected
    /// files, so an empty query is not one that filters nothing (`hide_rejected` off, with no facet, is that).
    pub fn is_empty(&self) -> bool {
        *self == Query::default()
    }

    /// Whether the query leaves the rejected files out: the one statement of the hide rule, which the SQL
    /// (`condition_without`) asks. Choosing the reject in the verdict filter lists them.
    pub fn hides_rejected(&self) -> bool {
        self.hide_rejected && !self.verdicts.contains(&VerdictFilter::Is(Verdict::Reject))
    }

    /// Whether the query lists the rejected files on purpose: the hide is off, and no verdict filter narrows the list.
    pub fn shows_rejected_too(&self) -> bool {
        !self.hide_rejected && self.verdicts.is_empty()
    }

    /// Whether `facet` filters: the one statement of what a facet's filter is, which `active` counts and `clear` undoes.
    pub fn is_set(&self, facet: QueryFacet) -> bool {
        match facet {
            QueryFacet::Types => !self.types.is_empty(),
            QueryFacet::Exts => !self.exts.is_empty(),
            QueryFacet::Ratings => !self.ratings.is_empty(),
            QueryFacet::Verdicts => !self.verdicts.is_empty(),
            QueryFacet::ShowRejectedToo => self.shows_rejected_too(),
            QueryFacet::SizeMb => !self.size_mb.is_empty(),
            QueryFacet::Megapixels => !self.megapixels.is_empty(),
            QueryFacet::Shapes => !self.shapes.is_empty(),
            QueryFacet::Taken => !self.taken.is_empty(),
            QueryFacet::Modified => !self.modified.is_empty(),
            QueryFacet::DurationS => !self.duration_s.is_empty(),
            QueryFacet::Duplicates => self.duplicates.is_some(),
            QueryFacet::Status => !self.status.is_empty(),
            QueryFacet::Borders => !self.borders.is_empty(),
            QueryFacet::BorderMarked => self.border_marked.is_some(),
            QueryFacet::Fix => self.fix.is_some(),
            QueryFacet::Name => !self.name.is_empty(),
        }
    }

    /// Filters nothing by `facet`, and leaves the others as they are. Clearing the rejected files' facet lists them no more:
    /// the hide is back on (the default).
    pub fn clear(&mut self, facet: QueryFacet) {
        match facet {
            QueryFacet::Types => self.types.clear(),
            QueryFacet::Exts => self.exts.clear(),
            QueryFacet::Ratings => self.ratings.clear(),
            QueryFacet::Verdicts => self.verdicts.clear(),
            QueryFacet::ShowRejectedToo => self.hide_rejected = true,
            QueryFacet::SizeMb => self.size_mb = Range::default(),
            QueryFacet::Megapixels => self.megapixels = Range::default(),
            QueryFacet::Shapes => self.shapes.clear(),
            QueryFacet::Taken => self.taken = DateRange::default(),
            QueryFacet::Modified => self.modified = DateRange::default(),
            QueryFacet::DurationS => self.duration_s = Range::default(),
            QueryFacet::Duplicates => self.duplicates = None,
            QueryFacet::Status => self.status.clear(),
            QueryFacet::Borders => self.borders.clear(),
            QueryFacet::BorderMarked => self.border_marked = None,
            QueryFacet::Fix => self.fix = None,
            QueryFacet::Name => self.name.clear(),
        }
    }

    /// How many facets filter (`is_set`, over `QueryFacet::ALL`).
    pub fn active(&self) -> usize {
        QueryFacet::ALL.into_iter().filter(|&facet| self.is_set(facet)).count()
    }

    /// The values chosen in a list facet, in the order they were chosen.
    pub fn chosen(&self, facet: ListFacet) -> Vec<Choice> {
        match facet {
            ListFacet::Types => self.types.iter().map(|&t| Choice::Type(t)).collect(),
            ListFacet::Exts => self.exts.iter().map(|e| Choice::Ext(e.clone())).collect(),
            ListFacet::Ratings => self.ratings.iter().map(|&r| Choice::Rating(r)).collect(),
            ListFacet::Verdicts => self.verdicts.iter().map(|&v| Choice::Verdict(v)).collect(),
            ListFacet::Shapes => self.shapes.iter().map(|&s| Choice::Shape(s)).collect(),
            ListFacet::Status => self.status.iter().map(|&s| Choice::Status(s)).collect(),
            ListFacet::Borders => self.borders.iter().map(|&b| Choice::Border(b)).collect(),
        }
    }

    /// Whether `choice` is chosen in its list facet. Tested in place: `chosen` would build the facet's list to ask.
    pub fn has(&self, choice: &Choice) -> bool {
        match choice {
            Choice::Type(t) => self.types.contains(t),
            Choice::Ext(e) => self.exts.contains(e),
            Choice::Rating(r) => self.ratings.contains(r),
            Choice::Verdict(v) => self.verdicts.contains(v),
            Choice::Shape(s) => self.shapes.contains(s),
            Choice::Status(s) => self.status.contains(s),
            Choice::Border(b) => self.borders.contains(b),
        }
    }

    /// Choose a value of a list facet, or unchoose it if it is chosen.
    pub fn toggle(&mut self, choice: Choice) {
        fn flip<T: PartialEq>(list: &mut Vec<T>, value: T) {
            match list.iter().position(|v| *v == value) {
                Some(i) => {
                    list.remove(i);
                }
                None => list.push(value),
            }
        }
        match choice {
            Choice::Type(t) => flip(&mut self.types, t),
            Choice::Ext(e) => flip(&mut self.exts, e),
            Choice::Rating(r) => flip(&mut self.ratings, r),
            Choice::Verdict(v) => flip(&mut self.verdicts, v),
            Choice::Shape(s) => flip(&mut self.shapes, s),
            Choice::Status(s) => flip(&mut self.status, s),
            Choice::Border(b) => flip(&mut self.borders, b),
        }
    }

    fn range(&self, facet: RangeFacet) -> &Range {
        match facet {
            RangeFacet::SizeMb => &self.size_mb,
            RangeFacet::Megapixels => &self.megapixels,
            RangeFacet::DurationS => &self.duration_s,
        }
    }

    fn range_mut(&mut self, facet: RangeFacet) -> &mut Range {
        match facet {
            RangeFacet::SizeMb => &mut self.size_mb,
            RangeFacet::Megapixels => &mut self.megapixels,
            RangeFacet::DurationS => &mut self.duration_s,
        }
    }

    fn day_range(&self, facet: DateFacet) -> &DateRange {
        match facet {
            DateFacet::Taken => &self.taken,
            DateFacet::Modified => &self.modified,
        }
    }

    fn day_range_mut(&mut self, facet: DateFacet) -> &mut DateRange {
        match facet {
            DateFacet::Taken => &mut self.taken,
            DateFacet::Modified => &mut self.modified,
        }
    }

    /// One end of a range facet; `None` when it is open.
    pub fn number(&self, facet: RangeFacet, end: End) -> Option<f64> {
        let range = self.range(facet);
        match end {
            End::Min => range.min,
            End::Max => range.max,
        }
    }

    /// Set one end of a range facet; `None` opens it.
    pub fn set_number(&mut self, facet: RangeFacet, end: End, value: Option<f64>) {
        let range = self.range_mut(facet);
        match end {
            End::Min => range.min = value,
            End::Max => range.max = value,
        }
    }

    /// One end of a day facet; `None` when it is open.
    pub fn day(&self, facet: DateFacet, end: DayEnd) -> Option<Day> {
        let range = self.day_range(facet);
        match end {
            DayEnd::From => range.from,
            DayEnd::To => range.to,
        }
    }

    /// Set one end of a day facet; `None` opens it.
    pub fn set_day(&mut self, facet: DateFacet, end: DayEnd, value: Option<Day>) {
        let range = self.day_range_mut(facet);
        match end {
            DayEnd::From => range.from = value,
            DayEnd::To => range.to = value,
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;
    use strum::IntoEnumIterator;

    use super::*;

    fn stars(n: u8) -> RatingFilter {
        RatingFilter::Stars(Rating::new(n).unwrap())
    }

    /// A query that sets `facet` and nothing else.
    fn only(facet: QueryFacet) -> Query {
        let mut q = Query::default();
        match facet {
            QueryFacet::Types => q.types.push(MediaType::Video),
            QueryFacet::Exts => q.exts.push("jpg".into()),
            QueryFacet::Ratings => q.ratings.push(stars(5)),
            QueryFacet::Verdicts => q.verdicts.push(VerdictFilter::Unjudged),
            QueryFacet::ShowRejectedToo => q.hide_rejected = false,
            QueryFacet::SizeMb => q.size_mb.min = Some(1.0),
            QueryFacet::Megapixels => q.megapixels.max = Some(12.0),
            QueryFacet::Shapes => q.shapes.push(Shape::Square),
            QueryFacet::Taken => q.taken.from = Day::parse("2024-01-01"),
            QueryFacet::Modified => q.modified.to = Day::parse("2024-01-31"),
            QueryFacet::DurationS => q.duration_s.min = Some(3.0),
            QueryFacet::Duplicates => q.duplicates = Some(true),
            QueryFacet::Status => q.status.push(ImportStatus::Failed),
            QueryFacet::Borders => q.borders.push(BorderFacet::Blur),
            QueryFacet::BorderMarked => q.border_marked = Some(false),
            QueryFacet::Fix => q.fix = Some(true),
            QueryFacet::Name => q.name = "cat".into(),
        }
        q
    }

    #[test]
    fn each_facet_is_set_and_cleared_on_its_own() {
        for facet in QueryFacet::ALL {
            let q = only(facet);
            assert!(q.is_set(facet), "{facet:?} is set by its own value");
            assert_eq!(q.active(), 1, "{facet:?} is the only filter");
            let mut cleared = q.clone();
            cleared.clear(facet);
            assert!(!cleared.is_set(facet), "{facet:?} is clear after its clear");
            assert!(cleared.is_empty(), "{facet:?}: clearing it gives the default query");
        }
    }

    #[test]
    fn a_clear_leaves_the_other_facets_set() {
        let mut q = only(QueryFacet::Types);
        q.name = "cat".into();
        q.hide_rejected = false;
        q.clear(QueryFacet::Types);
        assert!(!q.is_set(QueryFacet::Types));
        assert!(q.is_set(QueryFacet::Name) && q.is_set(QueryFacet::ShowRejectedToo));
        assert_eq!(q.active(), 2);
    }

    #[test]
    fn the_facets_are_each_listed_once() {
        for (i, facet) in QueryFacet::ALL.iter().enumerate() {
            assert!(!QueryFacet::ALL[i + 1..].contains(facet), "{facet:?} is listed twice");
        }
        assert_eq!(QueryFacet::ALL.len(), 17, "the facets Query::active counts");
    }

    #[test]
    fn list_facets_toggle() {
        let mut q = Query::default();
        q.toggle(Choice::Type(MediaType::Video));
        q.toggle(Choice::Rating(RatingFilter::Unrated));
        q.toggle(Choice::Rating(stars(5)));
        q.toggle(Choice::Ext("jpg".into()));
        q.toggle(Choice::Shape(Shape::Square));
        q.toggle(Choice::Status(ImportStatus::Failed));
        q.toggle(Choice::Border(BorderFacet::Blur));
        assert_eq!(q.borders, vec![BorderFacet::Blur]);
        q.toggle(Choice::Border(BorderFacet::Blur));
        assert_eq!(q.types, vec![MediaType::Video]);
        assert_eq!(q.ratings, vec![RatingFilter::Unrated, stars(5)]);
        assert!(q.has(&Choice::Rating(stars(5))) && q.has(&Choice::Ext("jpg".into())));
        assert!(!q.has(&Choice::Type(MediaType::Image)));
        assert_eq!(q.chosen(ListFacet::Ratings), vec![Choice::Rating(RatingFilter::Unrated), Choice::Rating(stars(5))]);
        assert_eq!(q.active(), 5);
        q.toggle(Choice::Rating(RatingFilter::Unrated));
        q.toggle(Choice::Type(MediaType::Video));
        assert_eq!(q.ratings, vec![stars(5)]);
        assert!(q.types.is_empty());
        assert_eq!(q.active(), 4);
    }

    #[test]
    fn a_rating_filter_is_zero_or_stars() {
        assert_eq!(RatingFilter::try_from(0), Ok(RatingFilter::Unrated));
        assert_eq!(RatingFilter::try_from(5), Ok(stars(5)));
        assert_eq!(RatingFilter::try_from(6), Err(RatingError::TooManyStars(6)));
        assert_eq!(u8::from(RatingFilter::Unrated), 0);
        assert_eq!(u8::from(stars(3)), 3);
    }

    #[test]
    fn range_facets_hold_their_ends() {
        let mut q = Query::default();
        q.set_number(RangeFacet::SizeMb, End::Min, Some(1.5));
        q.set_number(RangeFacet::Megapixels, End::Max, Some(12.0));
        q.set_day(DateFacet::Taken, DayEnd::From, Day::parse("2024-02-29"));
        assert_eq!(q.size_mb, Range { min: Some(1.5), max: None });
        assert_eq!(q.number(RangeFacet::Megapixels, End::Max), Some(12.0));
        assert_eq!(q.day(DateFacet::Taken, DayEnd::From), Day::parse("2024-02-29"));
        assert_eq!(q.day(DateFacet::Taken, DayEnd::To), None);
        assert_eq!(q.active(), 3);
        q.set_number(RangeFacet::SizeMb, End::Min, None);
        q.set_day(DateFacet::Taken, DayEnd::From, None);
        assert!(q.size_mb.is_empty() && q.taken.is_empty());
        assert_eq!(q.active(), 1);
    }

    #[test]
    fn the_sort_is_by_name_and_ascending_unless_told() {
        assert_eq!(Sort::default(), Sort { key: SortKey::Name, descending: false });
        assert_eq!(
            SortKey::iter().count(),
            15,
            "there are 15 sort keys: a new or removed key changes the sort menu and its stored views"
        );
    }

    #[test]
    fn a_verdict_filter_is_zero_for_unjudged_or_the_verdict() {
        assert_eq!(VerdictFilter::try_from(0), Ok(VerdictFilter::Unjudged));
        assert_eq!(VerdictFilter::try_from(3), Ok(VerdictFilter::Is(Verdict::Pick)));
        assert!(VerdictFilter::try_from(4).is_err());
        assert_eq!(u8::from(VerdictFilter::Unjudged), 0);
        assert_eq!(u8::from(VerdictFilter::Is(Verdict::Maybe)), 2);
        assert_eq!(VerdictFilter::ALL.len(), 4);
    }

    #[test]
    fn a_query_with_verdicts_and_a_fix_mark_round_trips_and_counts_them() {
        let q = Query {
            verdicts: vec![VerdictFilter::Unjudged, VerdictFilter::Is(Verdict::Reject)],
            fix: Some(true),
            ..Query::default()
        };
        assert_eq!(serde_json::to_string(&q).unwrap(), r#"{"verdicts":[0,1],"fix":true}"#);
        assert_eq!(serde_json::from_str::<Query>(&serde_json::to_string(&q).unwrap()).unwrap(), q);
        assert_eq!(q.active(), 2);
        assert_eq!(
            q.chosen(ListFacet::Verdicts),
            vec![Choice::Verdict(VerdictFilter::Unjudged), Choice::Verdict(VerdictFilter::Is(Verdict::Reject))]
        );
    }

    #[test]
    fn a_stored_query_without_verdicts_reads_as_before() {
        let old: Query = serde_json::from_str(r#"{"ratings":[5]}"#).unwrap();
        assert!(old.verdicts.is_empty() && old.fix.is_none());
        assert_eq!(serde_json::to_string(&Query::default()).unwrap(), "{}");
    }

    #[test]
    fn a_stored_verdict_that_is_no_verdict_fails_the_read() {
        assert!(serde_json::from_str::<Query>(r#"{"verdicts":[9]}"#).is_err());
        assert!(serde_json::from_str::<Query>(r#"{"verdicts":[-1]}"#).is_err());
    }

    #[test]
    fn the_hide_is_on_by_default_and_a_stored_query_without_it_reads_on() {
        let shown = Query { hide_rejected: false, ..Query::default() };
        assert!(Query::default().hide_rejected && Query::default().hides_rejected());
        assert_eq!(serde_json::to_string(&shown).unwrap(), r#"{"hide_rejected":false}"#);
        assert_eq!(serde_json::from_str::<Query>(r#"{"hide_rejected":false}"#).unwrap(), shown);
        let old: Query = serde_json::from_str(r#"{"ratings":[5]}"#).unwrap();
        assert!(old.hide_rejected && old.hides_rejected());
        assert_eq!(serde_json::to_string(&Query::default()).unwrap(), "{}");
    }

    #[test]
    fn a_reject_chosen_in_the_verdict_filter_lists_the_rejects_whatever_the_hide() {
        let reject = VerdictFilter::Is(Verdict::Reject);
        let chosen = Query { verdicts: vec![reject], ..Query::default() };
        assert!(chosen.hide_rejected && !chosen.hides_rejected() && !chosen.shows_rejected_too());
        let pick = Query { verdicts: vec![VerdictFilter::Is(Verdict::Pick)], ..Query::default() };
        assert!(pick.hides_rejected());
        let shown = Query { hide_rejected: false, ..Query::default() };
        assert!(!shown.hides_rejected() && shown.shows_rejected_too());
        assert!(!Query { hide_rejected: false, ..chosen }.shows_rejected_too());
    }

    #[test]
    fn active_counts_showing_the_rejects_only_while_no_verdict_is_chosen() {
        assert_eq!(Query::default().active(), 0);
        assert_eq!(Query { hide_rejected: false, ..Query::default() }.active(), 1);
        let with_reject =
            Query { hide_rejected: false, verdicts: vec![VerdictFilter::Is(Verdict::Reject)], ..Query::default() };
        assert_eq!(with_reject.active(), 1);
    }

    #[test]
    fn a_query_is_empty_only_as_the_default_is() {
        assert!(Query::default().is_empty());
        assert!(!Query { hide_rejected: false, ..Query::default() }.is_empty());
    }
}
