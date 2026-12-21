//! What a view shows and in what order: a `Query` of facets and a `Sort` (`pg_model::query`, the data and
//! its typed editing). Facets combine with AND, the values inside one facet with OR, and an empty facet doesn't filter.
//! The reject hide (`Query::hide_rejected`) is not a facet, and it filters by default.
//! Both become SQL here, with every value the user typed bound as a parameter. The JSON they are saved and sessioned as
//! is read and written here too (`from_json`, `to_json`).
//!
//! The SQL expects the browse query's aliases: `l` the link (a grid entry: the file at one of its names), `f` its file,
//! `a` the file's analysis (joined only without an error), `r` its rating, `v` its verdict (every browse query joins
//! it: the hide and the unjudged filter test it in a `WHERE`), `x` its fix mark (only the entry columns read it), `m`
//! its border mark, `mf` the link's folder's merged key (`mfolders`); the name order is
//! `(mf.key, path_name_key(l.name), l.id)`. A chosen verdict and the fix filter are `EXISTS` subqueries on `vf` and
//! `xf`, never on `v` or `x`, which would shadow the joins. The stored kind, extension and border class are codes
//! (`pg_model::media::Kind::code`, `Ext::code`, `detection::Class::code`).

#![forbid(unsafe_code)]

// The exact readers of the Upgrade's flags (`pending_now!`, `taken_now!`, `upgrade_cursor!`): exported at the crate root.
mod exact;

use rusqlite::Connection;
use rusqlite::functions::FunctionFlags;
use rusqlite::types::{Value, ValueRef};
use serde::Serialize;
use serde::de::DeserializeOwned;
use strum::IntoEnumIterator;

use pg_model::bytes::ByteUnits;
use pg_model::group_distance;
use pg_model::media::{Ext, MediaType};
use pg_model::name::Name;
use pg_model::query::{BorderFacet, ImportStatus, Query, Range, RatingFilter, Shape, Sort, SortKey, VerdictFilter};
use pg_model::rules::PathRules;
use pg_model::verdict::Verdict;

// SQL used in more than one place is a macro, so every piece is a constant (`concat!`).

/// A file with borders found: its analysis cuts something off.
macro_rules! cut {
    () => {
        "a.cut_left + a.cut_top + a.cut_right + a.cut_bottom > 0"
    };
}

/// A file with borders found that the user didn't mark as not a border.
macro_rules! bordered {
    () => {
        concat!("(", cut!(), " AND m.file_id IS NULL)")
    };
}

/// The orientations that swap the picture's sides (`orientation::swaps_axes`), as an SQL list. The test beside
/// `key_sql` checks that it is that rule.
macro_rules! swapping_orientations {
    () => {
        "5, 6, 7, 8"
    };
}

/// `BorderFacet::None`: looked for (a still image), and nothing that counts.
macro_rules! border_none {
    () => {
        concat!("(a.cut_left IS NOT NULL AND NOT ", bordered!(), ")")
    };
}

/// A border class's facet, by the class's stored code (`detection::Class::code`; the test beside `border_sql` pins the
/// literals to the codes).
macro_rules! border_class {
    ($code:literal) => {
        concat!(
            "(",
            bordered!(),
            " AND EXISTS (SELECT 1 FROM border_sides s
                     WHERE s.class = ",
            $code,
            " AND s.file_id = f.id AND s.rejected IS NULL))"
        )
    };
}

macro_rules! pair {
    ($this:literal, $other:literal) => {
        concat!(
            "EXISTS (SELECT 1 FROM pdq_pairs p JOIN files o ON o.id = p.",
            $other,
            "
                     WHERE p.",
            $this,
            " = f.id AND p.distance <= ",
            group_distance!(),
            " AND o.missing = 0)"
        )
    };
}

/// The condition of a type's value.
fn media_sql(media: MediaType) -> &'static str {
    match media {
        MediaType::Image => concat!("(f.kind = ", pg_model::kind_image!(), " AND coalesce(a.frames, 1) <= 1)"),
        MediaType::Animated => concat!("(f.kind = ", pg_model::kind_image!(), " AND a.frames > 1)"),
        MediaType::Video => concat!("f.kind = ", pg_model::kind_video!()),
    }
}

/// The catalog's volumes that hold files, as their serials, ascending: the `thumb_volumes` view, which reads the interned
/// `volumes` table and probes the identity index once a volume, not a read of every file. `$view` is the view as the
/// statement names it: `"thumb_volumes"` in the catalog, `"cat.thumb_volumes"` over an attached catalog.
#[macro_export]
macro_rules! volumes_sql {
    ($view:literal) => {
        concat!("SELECT volume FROM ", $view, " ORDER BY volume")
    };
}

/// The type of a row, for the counts (`browse::read::facets`): a `MediaType`'s key, from the stored kind.
pub const MEDIA_CASE: &str = concat!(
    "CASE WHEN f.kind = ",
    pg_model::kind_video!(),
    " THEN 'video' WHEN a.frames > 1 THEN 'animated' ELSE 'image' END"
);

/// The condition of a shape's value. The `* 100` is a 1% margin, cross-multiplied so no division is needed; it is not a
/// fixed-point scale. The sort keys below are the module's fixed-point scale: millionths (`1e6`).
fn shape_sql(shape: Shape) -> &'static str {
    match shape {
        Shape::Landscape => "(a.width - a.height) * 100 > a.width",
        Shape::Portrait => "(a.height - a.width) * 100 > a.height",
        Shape::Square => "abs(a.width - a.height) * 100 <= max(a.width, a.height)",
    }
}

/// The condition of a status's value. Every file is one of the three: pending (what the import does next: not ready, by
/// `pending_now!`, the exact flag), else imported or failed by its current analysis.
fn status_sql(status: ImportStatus) -> &'static str {
    match status {
        // `a` is joined without an error (the module's aliases), so its presence is the analysis without one.
        ImportStatus::Imported => concat!("(NOT ", crate::pending_now!("f"), " AND a.file_id IS NOT NULL)"),
        ImportStatus::Pending => crate::pending_now!("f"),
        ImportStatus::Failed => concat!(
            "(NOT ",
            crate::pending_now!("f"),
            " AND EXISTS (SELECT 1 FROM analysis s WHERE s.file_id = f.id AND s.error IS NOT NULL))"
        ),
    }
}

/// The condition of a border value (a class's, `detection::Class`, or none).
pub fn border_sql(border: BorderFacet) -> &'static str {
    match border {
        BorderFacet::None => border_none!(),
        BorderFacet::Black => border_class!("0"),
        BorderFacet::White => border_class!("1"),
        BorderFacet::Color => border_class!("2"),
        BorderFacet::Blur => border_class!("3"),
    }
}

/// What `browse::read::facets` counts for borders, for the files that pass `cond` (the other facets' condition, as SQL):
/// one term per value, in `BorderFacet::iter()`'s order, each the number of those files it holds. A file with a black
/// and a blurred side counts for both.
pub fn border_counts(cond: &str) -> Vec<String> {
    BorderFacet::iter()
        .map(|b| format!("coalesce(sum(CASE WHEN ({cond}) AND {} THEN 1 ELSE 0 END), 0)", border_sql(b)))
        .collect()
}

/// The condition of a verdict value. A chosen verdict is an `EXISTS` on the alias `vf` (never `v`, the join's alias);
/// unjudged is `v.file_id IS NULL`, the join finding no row. Never `v.verdict IN (…)` in a `WHERE`: a null-rejecting
/// test may turn the `LEFT JOIN` into an inner join.
fn verdict_sql(filter: VerdictFilter) -> &'static str {
    match filter {
        VerdictFilter::Unjudged => "v.file_id IS NULL",
        VerdictFilter::Is(Verdict::Reject) => concat!(
            "EXISTS (SELECT 1 FROM verdicts vf WHERE vf.file_id = f.id AND vf.verdict = ",
            pg_model::verdict_reject!(),
            ")"
        ),
        VerdictFilter::Is(Verdict::Maybe) => {
            "EXISTS (SELECT 1 FROM verdicts vf WHERE vf.file_id = f.id AND vf.verdict = 2)"
        }
        VerdictFilter::Is(Verdict::Pick) => {
            "EXISTS (SELECT 1 FROM verdicts vf WHERE vf.file_id = f.id AND vf.verdict = 3)"
        }
    }
}

/// The value a verdict chip counts, over the join `v` (`FILE_JOINS`): no verdict row, or this verdict's number. A count
/// is a `SELECT` list, not a `WHERE`, so the test on the join is harmless there.
fn verdict_count_value(filter: VerdictFilter) -> String {
    match filter {
        VerdictFilter::Unjudged => "v.file_id IS NULL".to_string(),
        VerdictFilter::Is(verdict) => format!("v.verdict = {}", verdict.code()),
    }
}

/// What `browse::read::facets` counts for verdicts, for the files that pass `cond` (the other facets' condition, as
/// SQL): one term per chip, in `VerdictFilter::ALL`'s order (unjudged, then reject, maybe and pick), each the number of
/// those files it holds.
pub fn verdict_counts(cond: &str) -> Vec<String> {
    VerdictFilter::ALL
        .into_iter()
        .map(|v| format!("coalesce(sum(CASE WHEN ({cond}) AND {} THEN 1 ELSE 0 END), 0)", verdict_count_value(v)))
        .collect()
}

/// The first Unix second of the local day whose midnight is the wall-clock time bound to each `?` (the day's seconds,
/// as `Day::seconds` has them): the first instant at which the local clock reads that midnight or later. It is the
/// usual instant, or, where the zone's offset changes at midnight, the earlier of two instants that read it (a
/// repeated hour), or the change itself (a skipped midnight). The offsets just before and after the day tell which.
/// Every `?` takes the same value: bind it once per `?` (`matches('?')` counts them).
pub fn local_start_sql() -> String {
    let offset = |instant: &str| format!("(unixepoch({instant}, 'unixepoch', 'localtime') - {instant})");
    let before = offset("(? - 86400)");
    let after = offset("(? + 86400)");
    let at_before = "(? - ".to_string() + &before + ")";
    let at_after = "(? - ".to_string() + &after + ")";
    let fits_before = format!("{} = {before}", offset(&at_before));
    let fits_after = format!("{} = {after}", offset(&at_after));
    format!(
        "(CASE WHEN {fits_before} AND {fits_after} THEN min({at_before}, {at_after})
              WHEN {fits_before} THEN {at_before} WHEN {fits_after} THEN {at_after} ELSE {at_before} END)"
    )
}

/// One the user marked.
const MARKED: &str = concat!("(", cut!(), " AND m.file_id IS NOT NULL)");

/// A facet whose own values are left out when counting it (`Catalog::facets`): each value's count is what choosing it
/// would show, given the other facets.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Counted {
    /// The file types (formats) facet.
    Types,
    /// The file extensions facet.
    Exts,
    /// The borders facet: whether a file has borders, and what kind.
    Borders,
    /// The verdicts facet: its chips count each verdict as choosing it would show, so the verdict filter and the hide
    /// are left out (a chip counts the rejects, whatever the hide says).
    Verdicts,
}

/// A WHERE condition and the values it binds, in order.
pub struct Condition {
    /// The SQL text of the condition, with `?` placeholders for its values.
    pub sql: String,
    /// The values the placeholders bind, in order.
    pub params: Vec<Value>,
}

/// The condition of a query.
pub fn condition(query: &Query) -> Condition {
    condition_without(query, None)
}

/// The condition, leaving one facet out.
pub fn condition_without(query: &Query, skip: Option<Counted>) -> Condition {
    // Written into one string: each part ANDed on, a facet's values ORed in parentheses.
    let mut sql = String::new();
    let mut params: Vec<Value> = Vec::new();
    fn and(sql: &mut String) -> &mut String {
        if !sql.is_empty() {
            sql.push_str(" AND ");
        }
        sql
    }
    fn any<'a>(sql: &mut String, items: impl IntoIterator<Item = &'a str>) {
        let sql = and(sql);
        sql.push('(');
        for (i, item) in items.into_iter().enumerate() {
            if i > 0 {
                sql.push_str(" OR ");
            }
            sql.push_str(item);
        }
        sql.push(')');
    }
    /// `column IN (?, …)` for `n` values.
    fn among(sql: &mut String, column: &str, n: usize) {
        sql.push_str(column);
        sql.push_str(" IN (");
        for i in 0..n {
            sql.push_str(if i > 0 { ", ?" } else { "?" });
        }
        sql.push(')');
    }

    if !query.types.is_empty() && skip != Some(Counted::Types) {
        any(&mut sql, query.types.iter().map(|&t| media_sql(t)));
    }
    if !query.exts.is_empty() && skip != Some(Counted::Exts) {
        among(and(&mut sql), "l.ext", query.exts.len());
        // The stored codes of the extensions typed; one the library doesn't hold matches no file (no code is -1).
        params.extend(
            query
                .exts
                .iter()
                .map(|e| Value::Integer(Ext::of(&e.trim_start_matches('.').to_lowercase()).map_or(-1, Ext::code))),
        );
    }
    let unrated = query.ratings.contains(&RatingFilter::Unrated);
    let stars: Vec<u8> = query
        .ratings
        .iter()
        .filter_map(|&r| match r {
            RatingFilter::Stars(stars) => Some(stars.get()),
            RatingFilter::Unrated => None,
        })
        .collect();
    if unrated || !stars.is_empty() {
        let sql = and(&mut sql);
        sql.push('(');
        if unrated {
            sql.push_str("r.rating IS NULL");
        }
        if !stars.is_empty() {
            if unrated {
                sql.push_str(" OR ");
            }
            among(sql, "r.rating", stars.len());
            params.extend(stars.iter().map(|&n| Value::Integer(n.into())));
        }
        sql.push(')');
    }
    if !query.verdicts.is_empty() && skip != Some(Counted::Verdicts) {
        any(&mut sql, query.verdicts.iter().map(|&v| verdict_sql(v)));
    }
    let mut range = |column: &str, r: &Range, scale: f64| {
        for (end, op) in [(r.min, " >= ?"), (r.max, " <= ?")] {
            if let Some(v) = end {
                let sql = and(&mut sql);
                sql.push_str(column);
                sql.push_str(op);
                params.push(Value::Real(v * scale));
            }
        }
    };
    // The size filter's "MB" is a MiB, as Explorer counts file sizes.
    range("f.size", &query.size_mb, f64::MIB);
    range("a.width * a.height", &query.megapixels, 1e6);
    range("a.duration_ms", &query.duration_s, 1e3);
    if !query.shapes.is_empty() {
        any(&mut sql, query.shapes.iter().map(|&o| shape_sql(o)));
    }
    // Taken is wall-clock time (`analysis.taken`, already in this computer's zone): compared as is. Modified is a UTC
    // FILETIME: the local day's bounds are converted, to the instant the local clock first reads them (`local_start_sql`).
    let modified = |cmp: &str| {
        format!("f.mtime {cmp} ((({}) + {}) * 10000000)", local_start_sql(), pg_model::filetime_unix_seconds!())
    };
    let bounds = [
        (query.taken.from, format!("{} >= ?", crate::taken_now!("a")), 0),
        (query.taken.to, format!("{} < ?", crate::taken_now!("a")), 86_400),
        (query.modified.from, modified(">="), 0),
        (query.modified.to, modified("<"), 86_400),
    ];
    for (bound, condition, add) in bounds {
        if let Some(day) = bound {
            and(&mut sql).push_str(&condition);
            // The wall-clock seconds, once for each `?` of the condition.
            for _ in 0..condition.matches('?').count() {
                params.push(Value::Integer(day.seconds() + add));
            }
        }
    }
    match query.duplicates {
        Some(true) => and(&mut sql).push_str(DUPLICATES),
        Some(false) => and(&mut sql).push_str(NOT_DUPLICATES),
        None => {}
    }
    if !query.status.is_empty() {
        any(&mut sql, query.status.iter().map(|&s| status_sql(s)));
    }
    if !query.borders.is_empty() && skip != Some(Counted::Borders) {
        any(&mut sql, query.borders.iter().map(|&b| border_sql(b)));
    }
    match query.border_marked {
        Some(true) => and(&mut sql).push_str(MARKED),
        Some(false) => and(&mut sql).push_str(bordered!()),
        None => {}
    }
    match query.fix {
        Some(true) => and(&mut sql).push_str("EXISTS (SELECT 1 FROM fixes xf WHERE xf.file_id = f.id)"),
        Some(false) => and(&mut sql).push_str("NOT EXISTS (SELECT 1 FROM fixes xf WHERE xf.file_id = f.id)"),
        None => {}
    }
    let name = query.name.trim();
    if !name.is_empty() {
        and(&mut sql).push_str("pg_contains(l.name, ?)");
        params.push(Value::Text(name.to_string()));
    }
    // The hide rule (`Query::hides_rejected`), on the join `v` that `FILE_JOINS` makes: a NULL verdict passes, as does
    // every verdict but the reject. Outside the facets' guards, so a facet's count keeps it; the verdict chips skip it.
    if query.hides_rejected() && skip != Some(Counted::Verdicts) {
        and(&mut sql).push_str(concat!("v.verdict IS NOT ", pg_model::verdict_reject!()));
    }

    // No clause at all (no facet set, and the hide off or left out by the verdict chips): every row, as `1`.
    if sql.is_empty() {
        sql.push('1');
    }
    Condition { sql, params }
}

/// `T` as JSON, as a view's query or sort is saved and sessioned. A value that can't be written is an error: nothing is
/// stored in its place.
pub fn to_json<T: Serialize>(value: &T) -> serde_json::Result<String> {
    serde_json::to_string(value)
}

/// `T` from JSON. Text that doesn't read is an error, which the reader reports (the inbox, the command line's log): it is
/// never replaced by the default, so a stored listing that is bad is kept as it is, not made everything.
pub fn from_json<T: DeserializeOwned>(json: &str) -> serde_json::Result<T> {
    serde_json::from_str(json)
}

/// A file that shares its hash of `$kind` (`hash_runs.kind`: 0 the file hash, 1 the pixel hash), `$column` of its
/// analysis, with another present file. The run's key is the probe: `present` counts the present analyses holding the
/// hash, the file's own among them when the file is present, so the others are `present - (f.missing = 0)`. The EXISTS
/// forms it replaces (`analysis` joined on the hash) counted a partner without an error; a failed analysis has no hashes
/// (`writers`' failure row), so every analysis a run counts is one of them. A file without the hash matches no run.
macro_rules! hash_run {
    ($kind:literal, $column:literal) => {
        concat!(
            "EXISTS (SELECT 1 FROM hash_runs hr WHERE hr.kind = ",
            $kind,
            " AND hr.hash = a.",
            $column,
            " AND hr.present - (f.missing = 0) >= 1)"
        )
    };
}

/// A duplicate among the present files: identical bytes (tier 0a), identical pixels (0b) or a tier-1 pair within
/// `GROUP_DISTANCE`. The hashes are `hash_run` lookups (the run's primary key); the pairs are not yet (`pdq_near` is
/// step 5.0). The pair table's primary key is (a, b) and it has an index on b, hence one EXISTS per side.
macro_rules! duplicates {
    () => {
        concat!(
            "(",
            hash_run!(0, "file_hash"),
            " OR ",
            hash_run!(1, "pixel_hash"),
            " OR ",
            pair!("a", "b"),
            " OR ",
            pair!("b", "a"),
            ")"
        )
    };
}
const DUPLICATES: &str = duplicates!();
/// An imported file without one, while nothing is owed: a file's duplicate status is unknown until every file that can
/// be hashed has been hashed (the Hashes pass's `hashes_owed`, the files present and not pending, as in
/// `Catalog::has_owed_hashes`), and until the pairing pass has paired every owed file (`pairs_owed`, the same rule),
/// so none is listed as not a duplicate before then. The subqueries name nothing of the outer row, so each runs once per
/// query: a walk of the queue, a lookup of each file.
const NOT_DUPLICATES: &str = concat!(
    "a.file_id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM hashes_owed h WHERE h.file_id = a.file_id) AND NOT ",
    duplicates!(),
    " AND NOT EXISTS (SELECT 1 FROM hashes_owed owed_hash CROSS JOIN files hashed_file
        WHERE hashed_file.id = owed_hash.file_id AND hashed_file.missing = 0 AND NOT ",
    crate::pending_now!("hashed_file"),
    ")
      AND NOT EXISTS (SELECT 1 FROM pairs_owed owed CROSS JOIN files owed_file
        WHERE owed_file.id = owed.file_id AND owed_file.missing = 0 AND NOT ",
    crate::pending_now!("owed_file"),
    ")"
);

/// The value a sort orders by, as an integer expression over the file `f` and its analysis `a` (NULL: none, which
/// comes last either way); `None` for name order (the folder's merged key, the name key, then the id for files of the
/// same name in the same folder on two drives), which is also every other key's order for ties
/// (`browse::read::list_grid`).
pub fn key_sql(sort: Sort) -> Option<&'static str> {
    match sort.key {
        SortKey::Name => None,
        // The extension's place in name order among the held ones (`pg_ext_rank` of its stored code), so that every key is a
        // whole number, as the grid sorts them. Every stored file has an extension the library holds.
        SortKey::Extension => Some("pg_ext_rank(l.ext)"),
        SortKey::Size => Some("f.size"),
        SortKey::Modified => Some("f.mtime"),
        SortKey::Taken => Some(concat!(
            "coalesce(",
            crate::taken_now!("a"),
            ", unixepoch(f.mtime / 10000000 - ",
            pg_model::filetime_unix_seconds!(),
            ", 'unixepoch', 'localtime'))"
        )),
        SortKey::Created => Some("f.created"),
        SortKey::Rating => Some("r.rating"),
        SortKey::Megapixels => Some("a.width * a.height"),
        SortKey::Width => Some("a.width"),
        SortKey::Height => Some("a.height"),
        // In millionths, as the border depth is: a height of 0 (or none) is NULL, which comes last.
        SortKey::AspectRatio => Some("CAST(1e6 * a.width / a.height AS INTEGER)"),
        SortKey::Duration => Some("a.duration_ms"),
        SortKey::Frames => Some("a.frames"),
        // The stored number (1 reject, 2 maybe, 3 pick); an unjudged file is NULL, which sorts last either way.
        SortKey::Verdict => Some("v.verdict"),
        // In millionths. Cuts are in stored pixels: a quarter turn (orientation 5–8) swaps the upright sides.
        SortKey::Borders => Some(concat!(
            "CASE WHEN ",
            bordered!(),
            " THEN CAST(1e6 * max(
                1.0 * max(a.cut_left, a.cut_right) / CASE WHEN a.orientation IN (",
            swapping_orientations!(),
            ") THEN a.height ELSE a.width END,
                1.0 * max(a.cut_top, a.cut_bottom) / CASE WHEN a.orientation IN (",
            swapping_orientations!(),
            ") THEN a.width ELSE a.height END)
                AS INTEGER) END"
        )),
    }
}

/// SQL functions the conditions use, registered on every catalog connection (`Catalog::prepare`, `Catalog::open`, its
/// readers and the rebuild's), under the catalog's path rules:
///
/// - `path_name_key(name)`: a stored name's key under the rules (`PathRules::push_name_key`), which the `links_mn`
///   expression index holds. Deterministic and innocuous, as an index's function must be; a NULL is NULL. A connection
///   without it can read every table and index, but not write `links` or check or rebuild the index.
/// - `pg_ext(code)`: an extension's name from its stored code (`Ext::from_code`); NULL for a code this build doesn't
///   hold.
/// - `pg_ext_rank(code)`: the place of that name among the held extensions' names, in their byte order: the extension's
///   sort key, a whole number as every other key is (`key_sql`); NULL where `pg_ext` is.
/// - `pg_contains(name, text)`: the name filter.
pub fn register_functions(conn: &Connection, rules: PathRules) -> rusqlite::Result<()> {
    let pure = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC | FunctionFlags::SQLITE_INNOCUOUS;
    conn.create_scalar_function("path_name_key", 1, pure, move |ctx| {
        Ok(match ctx.get_raw(0) {
            ValueRef::Blob(name) | ValueRef::Text(name) => {
                let mut key = Vec::with_capacity(name.len());
                rules.push_name_key(&Name::from_raw(name), &mut key);
                Value::Blob(key)
            }
            _ => Value::Null,
        })
    })?;
    conn.create_scalar_function("pg_ext", 1, pure, |ctx| {
        Ok(match ctx.get_raw(0) {
            ValueRef::Integer(code) => Ext::from_code(code).map_or(Value::Null, |e| Value::Text(e.key().to_string())),
            _ => Value::Null,
        })
    })?;
    let ranks = ext_ranks();
    conn.create_scalar_function("pg_ext_rank", 1, pure, move |ctx| {
        Ok(match ctx.get_raw(0) {
            ValueRef::Integer(code) => usize::try_from(code).ok().and_then(|code| ranks.get(code)).copied(),
            _ => None,
        })
    })?;
    // Whether a name contains a text, ignoring case as Windows does (Unicode, unlike SQLite's LIKE). A name is its
    // stored bytes (`files.name` is a BLOB); it is matched as its display text, so an unpaired surrogate is U+FFFD.
    conn.create_scalar_function(
        "pg_contains",
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            // Borrowed from SQLite: a NULL (or a text, which is not a stored name) contains nothing.
            let (ValueRef::Blob(name), Ok(_)) = (ctx.get_raw(0), ctx.get_raw(1).as_str()) else {
                return Ok(false);
            };
            // The text is the statement's parameter: lowercased at the first row, and kept by SQLite with it for
            // the rest (auxiliary data).
            let needle = ctx.get_or_create_aux(1, |text| {
                text.as_str().map(Needle::new).map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { Box::new(e) })
            })?;
            Ok(needle.found_in(&String::from_utf8_lossy(name)))
        },
    )
}

/// `pg_ext_rank`'s answers, by stored code: each held extension's place among their names in byte order (`str`'s order, and
/// SQLite's for text).
fn ext_ranks() -> Vec<i64> {
    let mut by_name: Vec<Ext> = (0..).map_while(Ext::from_code).collect();
    by_name.sort_unstable_by_key(|e| e.key());
    let mut ranks = vec![0; by_name.len()];
    for (place, ext) in (0..).zip(&by_name) {
        if let Some(rank) = usize::try_from(ext.code()).ok().and_then(|code| ranks.get_mut(code)) {
            *rank = place;
        }
    }
    ranks
}

/// Whether `name` contains `text`, both in lower case (Unicode): `name.to_lowercase().contains(&text.to_lowercase())`.
#[cfg(test)]
pub fn contains_ignoring_case(name: &str, text: &str) -> bool {
    Needle::new(text).found_in(name)
}

/// A text looked for in names, in lower case.
struct Needle {
    lower: String,
    ascii: bool,
}

impl Needle {
    fn new(text: &str) -> Needle {
        let lower = text.to_lowercase();
        let ascii = lower.is_ascii();
        Needle { lower, ascii }
    }

    /// Whether `name` in lower case (`str::to_lowercase`) contains it, without allocating. Character by
    /// character, the lower case is `str::to_lowercase`'s for every character but Σ, whose lower case depends on
    /// where it stands (a final one is ς), so a name with one is lowercased whole.
    fn found_in(&self, name: &str) -> bool {
        let needle = self.lower.as_str();
        if self.ascii && name.is_ascii() {
            let (name, needle) = (name.as_bytes(), needle.as_bytes());
            return needle.is_empty() || name.windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle));
        }
        if name.contains('Σ') {
            return name.to_lowercase().contains(needle);
        }
        let mut rest = name.chars().flat_map(char::to_lowercase);
        loop {
            let mut at = rest.clone();
            if needle.chars().all(|c| at.next() == Some(c)) {
                return true;
            }
            if rest.next().is_none() {
                return false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_model::date::Day;
    use pg_model::query::DateRange;
    use strum::IntoEnumIterator;

    #[test]
    fn the_sql_swap_list_is_the_swap_rule() {
        // The borders sort reads the swap from SQL; the list must be exactly the orientations that swap the sides.
        let listed: Vec<u8> = swapping_orientations!().split(", ").map(|o| o.parse().unwrap()).collect();
        assert_eq!(
            listed,
            (1..=8).filter(|&o| pg_model::orientation::Orientation::from_tag(o).swaps_axes()).collect::<Vec<_>>()
        );
        let borders = Sort { key: SortKey::Borders, descending: false };
        assert!(key_sql(borders).unwrap().contains(concat!("IN (", swapping_orientations!(), ")")));
    }

    // Every name of up to 3 and text of up to 2 characters from a set chosen for their lower cases: ASCII,
    // İ (2 characters in lower case), Σ σ ς (the final sigma), Kelvin K (lower case ASCII), ß ẞ, a combining dot,
    // a space and a digit; and some longer ones. The function, and the same through SQL with the text as a
    // parameter, against `str::to_lowercase` on both.
    #[test]
    fn a_name_contains_a_text_as_their_lower_cases_do() {
        let set = ['a', 'B', 'i', 'I', 'İ', 'Σ', 'σ', 'ς', '\u{212A}', 'k', 'ß', 'ẞ', '\u{307}', ' ', '1'];
        let strings = |max: usize| {
            let mut all = vec![String::new()];
            let mut last = vec![String::new()];
            for _ in 0..max {
                last = last.iter().flat_map(|s| set.iter().map(move |c| format!("{s}{c}"))).collect();
                all.extend(last.iter().cloned());
            }
            all
        };
        let mut names = strings(3);
        names
            .extend(["ὈΔΥΣΣΕΎΣ", "ΣΊΣΥΦΟΣ.jpg", "İSTANBUL 2019", "Straße_STRASSE", "x\u{212A}elvin"].map(String::from));
        let mut texts = strings(2);
        texts.extend(["σσ", "ΣΣΕ", "ος", "i\u{307}st", "STRASS", "ße_s", "kelvin"].map(String::from));
        let conn = Connection::open_in_memory().unwrap();
        register_functions(&conn, PathRules::Windows).unwrap();
        let mut stmt = conn.prepare("SELECT pg_contains(CAST(value AS BLOB), ?1) FROM json_each(?2)").unwrap();
        let names_json = serde_json::to_string(&names).unwrap();
        for text in &texts {
            let want: Vec<bool> = names.iter().map(|n| n.to_lowercase().contains(&text.to_lowercase())).collect();
            let got: Vec<bool> = names.iter().map(|n| contains_ignoring_case(n, text)).collect();
            assert_eq!(got, want, "{text:?}");
            let sql: Vec<bool> =
                stmt.query_map((text, &names_json), |r| r.get(0)).unwrap().map(Result::unwrap).collect();
            assert_eq!(sql, want, "{text:?} through SQL");
        }
        // A NULL contains nothing, and a text is not a stored name (the names are blobs): it is found in nothing.
        // A blob is its bytes' display text.
        let one = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, bool>(0)).unwrap();
        assert!(!one("SELECT pg_contains(NULL, 'a')") && !one("SELECT pg_contains('a', NULL)"));
        assert!(!one("SELECT pg_contains('Ab', 'a')"));
        assert!(one("SELECT pg_contains(CAST('Ab' AS BLOB), 'a')") && !one("SELECT pg_contains(x'61', 'b')"));
        // A surrogate (WTF-8, `ED A0 80` for U+D800) shows as U+FFFD, which the text can match.
        assert!(one("SELECT pg_contains(x'61EDA080', char(65533))"));
    }

    // A name that is no UTF-8 is matched as its display text: its valid parts are found, and its bad bytes show as
    // U+FFFD. A query is text, so it can't name the bad bytes; it can find the text on either side of them only when
    // they are not between the two halves it asks for (`o.j` is not in `photo` + the bad bytes + `.jpg`).
    #[test]
    fn a_name_that_is_no_utf8_is_matched_by_its_valid_parts() {
        let conn = Connection::open_in_memory().unwrap();
        register_functions(&conn, PathRules::Windows).unwrap();
        let found = |name: &[u8], text: &str| -> bool {
            conn.query_row("SELECT pg_contains(?1, ?2)", (name, text), |r| r.get::<_, bool>(0)).unwrap()
        };
        // A lone surrogate (WTF-8 `ED A0 80`) between `photo` and `.jpg`, and a raw `0xFF` byte after `IMG_`.
        let surrogate: &[u8] = b"photo\xED\xA0\x80.jpg";
        assert!(found(surrogate, "photo") && found(surrogate, ".jpg"));
        assert!(found(surrogate, "\u{FFFD}") && !found(surrogate, "o.j"));
        let raw: &[u8] = b"IMG_\xFF";
        assert!(found(raw, "img_") && found(raw, "\u{FFFD}"));
    }

    /// `path_name_key` is the rules' name key, in SQL, for both rule sets; `pg_ext` names a stored code, and `pg_ext_rank`
    /// places it among the names. The key can be in an index (deterministic), and an expression index on it is used by a
    /// lookup that names the same expression.
    #[test]
    fn the_key_and_extension_functions_are_the_models() {
        for rules in [PathRules::Windows, PathRules::Posix] {
            let conn = Connection::open_in_memory().unwrap();
            register_functions(&conn, rules).unwrap();
            for name in [&b"Plain.JPG"[..], "ΑΣ ας.png".as_bytes(), b"a\xED\xA0\x80b", b"x\xFF"] {
                let sql: Vec<u8> = conn.query_row("SELECT path_name_key(?1)", [name], |r| r.get(0)).unwrap();
                assert_eq!(sql, rules.name_key(&Name::from_raw(name)), "{rules:?} {name:?}");
            }
            let null: Option<Vec<u8>> = conn.query_row("SELECT path_name_key(NULL)", [], |r| r.get(0)).unwrap();
            assert_eq!(null, None);
            conn.execute_batch(
                "CREATE TABLE t(name BLOB); CREATE INDEX t_key ON t(path_name_key(name));
                 INSERT INTO t VALUES (CAST('Ab' AS BLOB)), (CAST('aB' AS BLOB)), (CAST('c' AS BLOB));",
            )
            .unwrap();
            let same: i64 = conn
                .query_row(
                    "SELECT count(*) FROM t WHERE path_name_key(name) = path_name_key(CAST('AB' AS BLOB))",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(same, if rules == PathRules::Windows { 2 } else { 0 });
            let plan: String = conn
                .query_row("EXPLAIN QUERY PLAN SELECT name FROM t WHERE path_name_key(name) = ?1", [b"AB"], |r| {
                    r.get(3)
                })
                .unwrap();
            assert!(plan.contains("USING INDEX t_key"), "{plan}");
        }
        let conn = Connection::open_in_memory().unwrap();
        register_functions(&conn, PathRules::Windows).unwrap();
        let ext = |code: i64| -> Option<String> { conn.query_row("SELECT pg_ext(?1)", [code], |r| r.get(0)).unwrap() };
        assert_eq!(ext(Ext::of("png").unwrap().code()).as_deref(), Some("png"));
        assert_eq!(ext(-1), None);
        // The rank orders the codes as their names do, and is NULL where the name is.
        let rank =
            |code: i64| -> Option<i64> { conn.query_row("SELECT pg_ext_rank(?1)", [code], |r| r.get(0)).unwrap() };
        let mut codes: Vec<i64> = (0..).map_while(Ext::from_code).map(Ext::code).collect();
        let by_rank = {
            codes.sort_by_key(|&code| rank(code));
            codes.iter().map(|&code| ext(code).unwrap()).collect::<Vec<_>>()
        };
        let mut by_name = by_rank.clone();
        by_name.sort();
        assert_eq!(by_rank, by_name);
        let ranks: Vec<i64> = codes.iter().map(|&code| rank(code).unwrap()).collect();
        assert_eq!(ranks, (0..).take(codes.len()).collect::<Vec<i64>>(), "each place once");
        assert_eq!(rank(-1), None);
        assert_eq!(rank(i64::try_from(codes.len()).unwrap()), None);
    }

    /// The border facets' SQL literals are the classes' stored codes, and the kind literals the kinds'.
    #[test]
    fn the_sql_literals_are_the_stored_codes() {
        use pg_model::detection::Class;
        for (facet, class) in [
            (BorderFacet::Black, Class::Black),
            (BorderFacet::White, Class::White),
            (BorderFacet::Color, Class::Color),
            (BorderFacet::Blur, Class::Blur),
        ] {
            assert!(border_sql(facet).contains(&format!("s.class = {} ", class.code())), "{facet:?}");
        }
        assert!(media_sql(MediaType::Video).ends_with(&pg_model::media::Kind::Video.code().to_string()));
        assert_eq!(pg_model::verdict_reject!(), Verdict::Reject.code().to_string());
        for verdict in [Verdict::Reject, Verdict::Maybe, Verdict::Pick] {
            let sql = verdict_sql(VerdictFilter::Is(verdict));
            assert!(sql.ends_with(&format!("vf.verdict = {})", verdict.code())), "{verdict:?}");
        }
        let q = Query { exts: vec![".PNG".into(), "txt".into()], ..Query::default() };
        let c = condition(&q);
        assert_eq!(c.params, [Value::Integer(Ext::of("png").unwrap().code()), Value::Integer(-1)]);
    }

    #[test]
    fn json_round_trips() {
        let q = Query {
            types: vec![MediaType::Video, MediaType::Animated],
            exts: vec!["mp4".into()],
            ratings: vec![RatingFilter::Unrated, RatingFilter::try_from(5).unwrap()],
            size_mb: Range { min: Some(1.5), max: None },
            taken: DateRange { from: Day::parse("2024-01-01"), to: None },
            duplicates: Some(false),
            status: vec![ImportStatus::Failed],
            borders: vec![BorderFacet::None, BorderFacet::White],
            border_marked: Some(true),
            name: "cat".into(),
            ..Query::default()
        };
        assert_eq!(from_json::<Query>(&to_json(&q).unwrap()).unwrap(), q);
        assert_eq!(to_json(&Query::default()).unwrap(), "{}");
        assert!(from_json::<Query>("not json").is_err(), "bad text is an error, not the default");
        let s = Sort { key: SortKey::Taken, descending: true };
        assert_eq!(from_json::<Sort>(&to_json(&s).unwrap()).unwrap(), s);
        assert_eq!(from_json::<Sort>(r#"{"key":"size"}"#).unwrap(), Sort { key: SortKey::Size, descending: false });
        assert_eq!(MediaType::from_key("animated"), Some(MediaType::Animated));
    }

    #[test]
    fn the_hide_is_a_test_on_the_verdict_join_unless_rejects_are_shown_or_chosen() {
        assert_eq!(condition(&Query::default()).sql, "v.verdict IS NOT 1");
        assert!(condition(&Query::default()).params.is_empty());
        let shown = Query { hide_rejected: false, ..Query::default() };
        assert_eq!(condition(&shown).sql, "1");
        let chosen = Query { verdicts: vec![VerdictFilter::Is(Verdict::Reject)], ..Query::default() };
        assert!(!condition(&chosen).sql.contains("v.verdict IS NOT"));
        // The facets' own counts: the verdict chips leave the hide out, the other facets keep it.
        assert_eq!(condition_without(&Query::default(), Some(Counted::Verdicts)).sql, "1");
        assert_eq!(condition_without(&Query::default(), Some(Counted::Types)).sql, "v.verdict IS NOT 1");
        assert_eq!(condition_without(&Query::default(), Some(Counted::Borders)).sql, "v.verdict IS NOT 1");
    }

    #[test]
    fn a_stored_date_that_doesnt_parse_is_no_filter_and_keeps_the_rest() {
        // Hand-edited JSON with a day that doesn't exist: that end is open, and the other facets still filter.
        let stored: Query = from_json(r#"{"ratings":[0,5],"taken":{"from":"2024-02-30","to":"2024-03-01"}}"#).unwrap();
        assert_eq!(stored.ratings, vec![RatingFilter::Unrated, RatingFilter::try_from(5).unwrap()]);
        assert_eq!(stored.taken, DateRange { from: None, to: Day::parse("2024-03-01") });
        assert!(to_json(&stored).unwrap().contains(r#""taken":{"from":null,"to":"2024-03-01"}"#));
    }

    fn json<T: Serialize>(value: &T) -> String {
        serde_json::to_string(value).unwrap()
    }

    #[test]
    fn keys_are_the_json_names() {
        // The names the catalog and the saved views store, in the order the lists show them.
        assert_eq!(MediaType::iter().map(MediaType::key).collect::<Vec<_>>(), ["image", "animated", "video"]);
        assert_eq!(Shape::iter().map(Shape::key).collect::<Vec<_>>(), ["landscape", "portrait", "square"]);
        assert_eq!(ImportStatus::iter().map(ImportStatus::key).collect::<Vec<_>>(), ["imported", "pending", "failed"]);
        assert_eq!(
            BorderFacet::iter().map(BorderFacet::key).collect::<Vec<_>>(),
            ["none", "black", "white", "color", "blur"],
        );
        assert_eq!(
            SortKey::iter().map(SortKey::key).collect::<Vec<_>>(),
            [
                "name",
                "extension",
                "size",
                "modified",
                "taken",
                "created",
                "rating",
                "megapixels",
                "width",
                "height",
                "aspect_ratio",
                "duration",
                "frames",
                "verdict",
                "borders",
            ],
        );
        for t in [MediaType::Image, MediaType::Animated, MediaType::Video] {
            assert_eq!(json(&t), format!("\"{}\"", t.key()));
        }
        for o in Shape::iter() {
            assert_eq!(json(&o), format!("\"{}\"", o.key()));
            assert_eq!(Shape::from_key(o.key()), Some(o));
        }
        for s in ImportStatus::iter() {
            assert_eq!(json(&s), format!("\"{}\"", s.key()));
            assert_eq!(ImportStatus::from_key(s.key()), Some(s));
        }
        for b in BorderFacet::iter() {
            assert_eq!(json(&b), format!("\"{}\"", b.key()));
            assert_eq!(BorderFacet::from_key(b.key()), Some(b));
        }
        for c in pg_model::detection::Class::iter() {
            assert_eq!(BorderFacet::from_key(c.key()).map(BorderFacet::key), Some(c.key()));
        }
        for k in SortKey::iter() {
            assert_eq!(json(&k), format!("\"{}\"", k.key()));
            assert_eq!(SortKey::from_key(k.key()), Some(k));
        }
        assert_eq!(SortKey::from_key("nope"), None);
    }

    #[test]
    fn values_are_bound_not_spliced() {
        let q = Query { exts: vec!["jpg'); DROP TABLE files; --".into()], name: "a'b".into(), ..Query::default() };
        let c = condition(&q);
        assert!(!c.sql.contains("DROP") && !c.sql.contains("a'b"));
        assert_eq!(c.params.len(), 2);
    }

    #[test]
    fn border_counts_follow_the_condition_and_each_facet_sql() {
        let counts = border_counts("x = 1");
        assert_eq!(counts.len(), BorderFacet::iter().count());
        for (count, b) in counts.iter().zip(BorderFacet::iter()) {
            assert_eq!(count, &format!("coalesce(sum(CASE WHEN (x = 1) AND {} THEN 1 ELSE 0 END), 0)", border_sql(b)));
        }
        // Each class facet compares the stored class code of its own name (`detection::Class::code`).
        for b in BorderFacet::iter().skip(1) {
            let class = pg_model::detection::Class::from_key(b.key()).unwrap_or_else(|| panic!("{b:?}: no class"));
            assert!(border_sql(b).contains(&format!("s.class = {} ", class.code())), "{b:?}");
        }
    }

    // The local day's first instant, for every day from 2000 to 2030, in this machine's zone: the instant before it
    // reads earlier than midnight, and it reads midnight or later. A zone's changes at midnight (where the day has a
    // skipped or a repeated hour) are among these days wherever they fall.
    #[test]
    fn a_local_day_starts_where_its_clock_first_reads_midnight() {
        use rusqlite::params_from_iter;
        let c = Connection::open_in_memory().unwrap();
        let local = |instant: i64| -> i64 {
            c.query_row("SELECT unixepoch(?1, 'unixepoch', 'localtime')", [instant], |r| r.get(0)).unwrap()
        };
        let sql = format!("SELECT {}", local_start_sql());
        let days_2000_to_2030 = 10_957..=21_915;
        for day in days_2000_to_2030 {
            let midnight = day * 86_400;
            let values = vec![midnight; sql.matches('?').count()];
            let start: i64 = c.query_row(&sql, params_from_iter(values), |r| r.get(0)).unwrap();
            assert!(local(start) >= midnight, "day {day}: {start} reads {}", local(start));
            assert!(local(start - 1) < midnight, "day {day}: {start} is not the first");
        }
    }
}
