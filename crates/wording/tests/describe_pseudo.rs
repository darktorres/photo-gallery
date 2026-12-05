//! The filter line in the pseudo-locale has no English word: every word of it is the bundle's.
//! A test binary of its own, as the pseudo-locale is a process-wide switch that the other tests' English
//! would see.

use pg_model::date::Day;
use pg_model::media::MediaType;
use pg_model::query::{BorderFacet, DateRange, ImportStatus, Query, Range, RatingFilter, Shape, VerdictFilter};
use pg_model::verdict::Verdict;
use pg_wording::{describe, set_pseudo};

#[test]
fn every_word_of_the_filter_line_is_the_bundles() {
    set_pseudo(true);
    let day = Day::parse("2024-01-02");
    // Every facet but the user's own text (an extension, a name needle), which no locale words.
    let q = Query {
        types: vec![MediaType::Image, MediaType::Video],
        ratings: vec![RatingFilter::Unrated, RatingFilter::try_from(5).unwrap()],
        size_mb: Range { min: Some(1.5), max: Some(20.0) },
        megapixels: Range { min: Some(2.0), max: None },
        shapes: vec![Shape::Landscape, Shape::Square],
        taken: DateRange { from: day, to: day },
        modified: DateRange { from: day, to: None },
        duration_s: Range { min: None, max: Some(30.0) },
        duplicates: Some(true),
        status: vec![ImportStatus::Imported, ImportStatus::Failed],
        borders: vec![BorderFacet::Black, BorderFacet::Blur],
        border_marked: Some(false),
        verdicts: vec![VerdictFilter::Unjudged, VerdictFilter::Is(Verdict::Pick)],
        fix: Some(true),
        ..Query::default()
    };
    // The hide off shows "including rejected", which the verdict filter above would hide: its own line.
    let shown = Query { hide_rejected: false, ..Query::default() };
    for line in [describe(&q), describe(&shown)] {
        // The pseudo-locale accents every ASCII letter, so a run of them is English that skipped the bundle.
        let english: Vec<&str> = line.split(|c: char| !c.is_ascii_alphabetic()).filter(|w| w.len() > 1).collect();
        assert!(english.is_empty(), "English in {line}: {english:?}");
    }
}
