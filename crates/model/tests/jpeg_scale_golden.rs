//! The JPEG scale rule against its golden size table. eval/common.py (jpeg_scale_denom, through test_benches.py) and the
//! eval's JPEG decoder crate read the same table, so a change to the rule in pg-model fails here and in both of them.

use pg_model::analysis::{DECODE_MIN_LONG, DECODE_MIN_SHORT, jpeg_scale_denom};

const GOLDEN: &str = include_str!("data/jpeg_scale_golden.csv");

/// The table's rows, or the reason it cannot be read. The tests unwrap it; this helper has no panic of its own, so it
/// is held to the production panic lints like any other code here.
fn rows() -> Result<Vec<[usize; 5]>, String> {
    let mut lines = GOLDEN.lines();
    if lines.next() != Some("width,height,min_long,min_short,denom") {
        return Err("the golden table's header is not width,height,min_long,min_short,denom".to_owned());
    }
    lines
        .map(|line| {
            let fields = line
                .split(',')
                .map(|f| f.parse::<usize>().map_err(|e| format!("bad field {f:?} in {line:?}: {e}")))
                .collect::<Result<Vec<usize>, String>>()?;
            <[usize; 5]>::try_from(fields).map_err(|f| format!("five fields per row, got {} in {line:?}", f.len()))
        })
        .collect()
}

#[test]
fn the_rule_matches_every_golden_row() {
    let rows = rows().expect("the golden table");
    assert!(rows.len() >= 30, "the table covers the cases: {} rows", rows.len());
    for [w, h, min_long, min_short, denom] in rows {
        assert_eq!(jpeg_scale_denom(w, h, min_long, min_short), denom, "{w}x{h} with minimums {min_long}/{min_short}");
    }
}

#[test]
fn the_table_covers_every_denominator_and_both_orientations() {
    let rows = rows().expect("the golden table");
    for denom in [1, 2, 4, 8] {
        assert!(rows.iter().any(|r| r[4] == denom), "no row gives denominator {denom}");
    }
    assert!(rows.iter().any(|r| r[0] < r[1]), "no portrait row");
    assert!(rows.iter().any(|r| r[0] >= r[1]), "no landscape row");
}

#[test]
fn the_analysis_minimums_are_the_golden_tables_default_pair() {
    assert_eq!((DECODE_MIN_LONG, DECODE_MIN_SHORT), (512, 320));
    let rows = rows().expect("the golden table");
    assert!(rows.iter().any(|r| r[2] == DECODE_MIN_LONG && r[3] == DECODE_MIN_SHORT));
}
