//! The filter bar's counts: how many of a folder's files match each value of each facet.

use std::collections::BTreeMap;

use crate::core::Catalog;
use crate::error::Result;
use rusqlite::params_from_iter;
use rusqlite::types::Value;

use strum::{EnumCount, IntoEnumIterator};

use super::entry::FILE_JOINS;
use super::scope::{SCOPE_FROM, scope};
use pg_model::media::MediaType;
use pg_model::query::{BorderFacet, Query, VerdictFilter};
use pg_model::rules::Merged;
use pg_query::{Counted, MEDIA_CASE, border_counts, condition_without, verdict_counts};

use pg_model::facets::Facets;

impl Catalog {
    /// The facets, from one pass over the folder's files. Each count is the query without the facet that count is for
    /// (`condition_without`), so a file is counted in every condition it passes: the pass sums each condition per
    /// (type, extension), and the counts are sums of those. One scan where five statements read the folder's rows, and
    /// the joins, five times.
    pub fn facets(&self, folder: &Merged, recursive: bool, query: &Query) -> Result<Facets> {
        let conn = &self.conn;
        let (scope, scope_values) = scope(self.rules(), folder, recursive);
        let all = condition_without(query, None);
        let types = condition_without(query, Some(Counted::Types));
        let exts = condition_without(query, Some(Counted::Exts));
        let borders = condition_without(query, Some(Counted::Borders));
        let verdicts = condition_without(query, Some(Counted::Verdicts));

        // The select list, in order: the group's type and extension, the files, the matching files, the files of each
        // type and of each extension, of each border value, and of each verdict chip. Each condition's values are bound
        // where it appears.
        // The extension by its name (`pg_ext` of its stored code), grouped by the code.
        let mut select = vec![MEDIA_CASE.to_string(), "pg_ext(l.ext)".to_string(), "count(*)".to_string()];
        let mut values: Vec<Value> = Vec::new();
        for cond in [&all, &types, &exts] {
            select.push(format!("coalesce(sum(CASE WHEN ({}) THEN 1 ELSE 0 END), 0)", cond.sql));
            values.extend(cond.params.iter().cloned());
        }
        let border_terms = border_counts(&borders.sql);
        for term in &border_terms {
            select.push(term.clone());
            values.extend(borders.params.iter().cloned());
        }
        for term in verdict_counts(&verdicts.sql) {
            select.push(term);
            values.extend(verdicts.params.iter().cloned());
        }
        values.extend(scope_values);
        let sql = format!(
            "SELECT {} FROM {SCOPE_FROM} {FILE_JOINS} WHERE l.missing = 0 AND {scope} GROUP BY {MEDIA_CASE}, l.ext",
            select.join(", ")
        );

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(values), |r| {
            let mut sums = [0_i64; 3 + BorderFacet::COUNT + VerdictFilter::ALL.len()];
            for (i, sum) in sums.iter_mut().enumerate() {
                *sum = r.get(3 + i)?;
            }
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, sums))
        })?;

        let (mut total, mut matching) = (0, 0);
        let mut by_type: BTreeMap<String, i64> = BTreeMap::new();
        let mut by_ext: BTreeMap<String, i64> = BTreeMap::new();
        let mut by_border = [0_i64; BorderFacet::COUNT];
        let mut by_verdict = [0_i64; VerdictFilter::ALL.len()];
        for row in rows {
            let (media, ext, n, sums) = row?;
            let [all_n, types_n, exts_n] = [sums[0], sums[1], sums[2]];
            total += n;
            matching += all_n;
            *by_type.entry(media).or_default() += types_n;
            *by_ext.entry(ext).or_default() += exts_n;
            let (border_sums, verdict_sums) = sums[3..].split_at(BorderFacet::COUNT);
            for (sum, border) in by_border.iter_mut().zip(border_sums) {
                *sum += border;
            }
            for (sum, verdict) in by_verdict.iter_mut().zip(verdict_sums) {
                *sum += verdict;
            }
        }

        // Only the values some file has, as the grouped statements listed them.
        let mut types: Vec<(MediaType, i64)> = by_type
            .into_iter()
            .filter(|(_, n)| *n > 0)
            .filter_map(|(t, n)| Some((MediaType::from_key(&t)?, n)))
            .collect();
        types.sort();
        let mut exts: Vec<(String, i64)> = by_ext.into_iter().filter(|(_, n)| *n > 0).collect();
        exts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let borders = BorderFacet::iter().zip(by_border).collect();
        let verdicts = VerdictFilter::ALL.into_iter().zip(by_verdict).collect();
        Ok(Facets { total, matching, types, exts, borders, verdicts })
    }
}
