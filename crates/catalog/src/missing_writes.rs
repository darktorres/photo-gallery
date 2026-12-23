//! The missing-writer rule (plan 3.8, D10). The stored flag is a link's (`links.missing`); a file's (`files.missing`) is
//! derived from its links by the triggers (`links_file_*`). A folder-wide write of `links.missing` fans out through every
//! trigger on `links`, and through them on `files`, in one transaction, so the writes that set it are per row, and the few
//! that are not are named here; no statement writes `files.missing` at all. This module holds the source tests that
//! enforce both, and the fan-out pin of a missing flip. Tests only.

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    use pg_model::containers::SetExt as _;
    use rusqlite::Connection;

    use crate::fixture::{Fanout, assert_write_fanout};
    use crate::schema::{Hooks, SCHEMA, bring_to, current_version};
    use crate::test_support::ChangeRows as _;

    /// The files that may assign `missing` in the SET clause of an UPDATE of `links`, each with the tag of its sites, as paths
    /// under `crates/`. A file is listed once, and every listed file must still assign it (a stale entry fails the test).
    const ALLOWED: &[(&str, &str)] = &[
        (
            "catalog/src/writers.rs",
            "production: ScanWriter's displace (the file's links go missing) and its changed and moved link UPDATEs; tests",
        ),
        ("catalog/src/pair.rs", "production: the take of a place (a rebind and a replacement); no test sets it"),
        ("catalog/src/roots.rs", "production: write_marks, mark_missing per row in batches of SWEEP_BATCH; tests"),
        ("catalog/src/removal.rs", "production: the removal's hide, per row in pages of its own; tests"),
        ("catalog/src/lifecycle.rs", "test: mark_unheld_missing, the whole-table oracle of the held step; tests"),
        (
            "catalog/src/upgrade.rs",
            "production: the held step, one row at a time in id pages of BATCH_ROWS (plan 2.5, D10)",
        ),
        ("catalog/src/fixture/raw.rs", "fixture: a file set missing through its links, for the catalog's tests"),
        ("catalog/src/fixture/state.rs", "fixture: the state a test sets (mark_missing, a file moved to a volume)"),
        ("catalog/src/counts.rs", "test: the counts oracle sets missing per file"),
        ("catalog/src/cursors.rs", "test: the root sets' invariant flips missing per file"),
        ("catalog/src/ledger.rs", "test: the ledger tests set missing per file"),
        ("catalog/src/lookup.rs", "test: a lookup test sets missing per file"),
        ("catalog/src/schema.rs", "test: the trigger tests set missing per file"),
        ("catalog/src/browse/read/tests.rs", "test: a browse test sets missing per file"),
        (
            "catalog/examples/stmt_journal_probe.rs",
            "probe: the writer's statements, measured with its changed-link write",
        ),
        ("catalog/src/missing_writes.rs", "test: this module's fan-out pin and the scanner's own samples"),
        ("dbfile/src/write_tag.rs", "test: the authorizer's own test, an untagged and a tagged write of missing"),
    ];

    /// The files that may assign `files.missing`, which only the triggers write: none but tests of the rule itself.
    const FILES_ALLOWED: &[(&str, &str)] = &[
        ("catalog/src/missing_writes.rs", "test: the scanner's own samples"),
        ("dbfile/src/write_tag.rs", "test: the authorizer refuses a statement's write of the files' flag"),
    ];

    /// The rows one flip of `links.missing` changes, per row it flips (`sqlite3_total_changes`, the flipped row included),
    /// for the one link of a present file with no analysis, no failure and no queued write, in a folder (the fixture of
    /// these tests). Nine: the link's own row (1); `links_listing_changed`, which bumps `meta.seq` and the link's `changed`
    /// (2); `folders_present_move`, which takes the folder's present count (1); `links_file_updated`, which sets the file's
    /// `missing` (1), and through it `files_source_changed`, which bumps `meta.seq` and the file's `seq` and `changed` (2),
    /// and `counts_files_updated` and `counts_analysis_missing`, which both move the one counts row (2).
    /// `file_failures_hidden`, `hash_runs_file_missing` and `files_unpark_writes` change no row for this file, since it has
    /// no failure, no analysis and no queued write. The count is per row (the plan's P), not per page: the statement's rows
    /// times this.
    const ROWS_PER_FLIP: u64 = 9;

    /// The flip of the present links of folder 1 up to id `?1`: the degree of the write is the rows it selects.
    const FLIP_FOLDER: &str = "UPDATE links SET missing = 1 WHERE folder_id = 1 AND missing = 0 AND id <= ?1";
    /// The flip of one link (`?1`), as the scan's per-row writes make it (`roots.rs`'s `write_marks`).
    const FLIP_ONE: &str = "UPDATE links SET missing = 1 WHERE id = ?1 AND folder_id = 1 AND missing = 0";

    /// A catalog's schema, with one scan, volume, merged folder and folder (all id 1), and `files` present files (ids
    /// `1..=files`) in the folder, each with one link of its id.
    fn one_folder(files: i64) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        folder_of(&conn, files);
        conn
    }

    /// The schema brought to this build's version on `conn`, with the folder and its present files (see [`one_folder`]).
    fn folder_of(conn: &Connection, files: i64) {
        bring_to(conn, &SCHEMA, pg_platform::native::PATH_RULES, current_version().unwrap(), &Hooks::none()).unwrap();
        conn.execute_batch(
            "INSERT INTO volumes(id, serial) VALUES (1, 1);
             INSERT INTO mfolders(id, key) VALUES (1, x'01');
             INSERT INTO folders(id, parent_id, name, name_key, volume, path, path_key, mid)
                 VALUES (1, NULL, x'', x'', 1, x'', x'01', 1);
             INSERT INTO scans(id, folder_id, started) VALUES (1, 1, 0);",
        )
        .unwrap();
        let mut file = conn
            .prepare(
                "INSERT INTO files(id, volume, file_ref, kind, size, mtime, missing, pending, seq, changed, content_gen)
                      VALUES (?1, 1, ?1, 0, 1, 1, 0, 1, 0, 0, 1)",
            )
            .unwrap();
        let mut link = conn
            .prepare(
                "INSERT INTO links(id, file_id, folder_id, mid, name, ext, size, mtime, missing, changed)
                      VALUES (?1, ?1, 1, 1, x'61', 0, 1, 1, 0, 0)",
            )
            .unwrap();
        for id in 1..=files {
            assert_eq!(file.execute([id]).unwrap(), 1);
            assert_eq!(link.execute([id]).unwrap(), 1);
        }
    }

    /// P, the pages a driving row writes (plan §1.4 and §3.8): the page writes of a batch of driving rows, in one
    /// transaction and flushed, over the rows. Its bound is `F + 64·P`, so P is pinned here at the worst shape measured.
    /// The pin is twice the worst measured shape, in whole pages per row (a margin of 2, the plan's "with the margin the
    /// test states"). The measurement is the test below: a value above the pin fails there.
    const P_PIN: u64 = 2;

    /// The pages a 64-row batch of flips writes per row, measured on a file (pages reach the disk there, and the cache
    /// flush makes the count final), for the two shapes that differ: a flip of rows with nothing queued, and a flip of
    /// rows each with a parked write (its unpark and its stamp, see [`a_parked_write_adds_its_unpark_and_its_stamp_to_the_flip`]).
    #[test]
    fn a_driving_row_writes_no_more_pages_than_the_pin() {
        let dir = pg_testkit::run_folder("scratch_catalog", "pages-per-row").unwrap();
        let conn = Connection::open(dir.join("pages.sqlite")).unwrap();
        folder_of(&conn, 64);
        // The flush comes inside the transaction, before its commit: a commit's own writes are not cache writes, so a
        // count taken after the commit would be 0.
        // Returns the pages the batch wrote, in total.
        let flip_batch = |conn: &Connection| -> u64 {
            let before = pg_sqlite::cache_writes(conn).unwrap();
            conn.execute_batch("BEGIN").unwrap();
            assert_eq!(conn.execute(FLIP_FOLDER, [64_i64]).unwrap(), 64, "the batch flips its 64 present links");
            pg_sqlite::flush_cache(conn).unwrap();
            let pages = u64::from(pg_sqlite::cache_writes(conn).unwrap().wrapping_sub(before));
            conn.execute_batch("COMMIT").unwrap();
            pages
        };
        let plain_pages = flip_batch(&conn);
        conn.change(64, "UPDATE links SET missing = 0").unwrap();
        conn.change(
            64,
            "INSERT INTO file_writes(file_id, kind, value, queued, parked_folder)
                 SELECT id, 'rating', 3, 0, 1 FROM files",
        )
        .unwrap();
        let parked_pages = flip_batch(&conn);
        // A count of zero is the measure failing, not a cheap batch: the batch's pages must show.
        assert!(plain_pages > 0 && parked_pages > 0, "no pages counted (plain {plain_pages}, parked {parked_pages})");
        // Whole pages per row, rounded up: the bound is in pages, and a fraction of a page still costs one.
        let (plain, parked) = (plain_pages.div_ceil(64), parked_pages.div_ceil(64));
        let worst = plain.max(parked);
        eprintln!(
            "P measured: {plain_pages} pages over 64 rows plain ({plain}/row), {parked_pages} parked ({parked}/row), pin {P_PIN}"
        );
        assert!(worst <= P_PIN, "{worst} pages per row (plain {plain}, parked {parked}): above the pin of {P_PIN}");
    }

    /// The missing-flip of a folder's links changes [`ROWS_PER_FLIP`] rows per link it flips, at every degree: none at 0,
    /// and the same per link at 1, 10 and 1000, whether the links are one statement or the scan's one per row.
    #[test]
    fn a_missing_flip_changes_nine_rows_per_row_at_every_degree() {
        let conn = one_folder(1000);
        for degree in [0_i64, 1, 10, 1000] {
            let fanout = assert_write_fanout(&conn, FLIP_FOLDER, [degree], ROWS_PER_FLIP).unwrap();
            let rows = u64::try_from(degree).unwrap();
            assert_eq!(fanout, Fanout { primary: rows, total: ROWS_PER_FLIP * rows }, "degree {degree}");
        }
        let one = assert_write_fanout(&conn, FLIP_ONE, [1_i64], ROWS_PER_FLIP).unwrap();
        assert_eq!(one, Fanout { primary: 1, total: ROWS_PER_FLIP }, "one row, as the scan writes it");
    }

    /// A flip of a file with a queued write parked under its folder adds three rows: the write's own unpark (`files_unpark_writes`,
    /// the write's row), the stamp that the write's update makes (`file_writes_stamp_update`: `meta.seq` and the file's
    /// `changed`).
    #[test]
    fn a_parked_write_adds_its_unpark_and_its_stamp_to_the_flip() {
        let conn = one_folder(1);
        assert_eq!(
            conn.execute(
                "INSERT INTO file_writes(file_id, kind, value, queued, parked_folder) VALUES (1, 'rating', 3, 0, 1)",
                [],
            )
            .unwrap(),
            1
        );
        let fanout = assert_write_fanout(&conn, FLIP_ONE, [1_i64], ROWS_PER_FLIP + 3).unwrap();
        assert_eq!(fanout, Fanout { primary: 1, total: ROWS_PER_FLIP + 3 });
        let parked: i64 = conn
            .query_row("SELECT count(*) FROM file_writes WHERE parked_folder IS NOT NULL", [], |r| r.get(0))
            .unwrap();
        assert_eq!(parked, 1, "the measured flip is rolled back, with its unpark");
    }

    /// The UPDATEs of `table` in `text` whose SET clause assigns `missing`, as the 1-based lines they start on. A SET clause
    /// runs to the statement's `WHERE` or `RETURNING`, a `;`, or the `)` that closes the expression it is in. Only the
    /// clause's own level counts: a subquery's `missing` (inside parentheses) is not an assignment of the row.
    fn missing_assignments(text: &str, table: &[u8]) -> Vec<usize> {
        let bytes = text.as_bytes();
        let mut lines = Vec::new();
        let mut at = 0;
        while let Some(found) = text.get(at..).and_then(|rest| rest.find("UPDATE")) {
            let update = at + found;
            at = update + "UPDATE".len();
            if update > 0 && is_ident(bytes[update - 1]) {
                continue;
            }
            let Some(named) = word_after(bytes, at, table) else { continue };
            let Some(set) = word_after(bytes, named, b"SET") else { continue };
            let end = clause_end(bytes, set);
            if assigns(&bytes[set..end], b"missing") {
                lines.push(text.get(..update).map_or(0, |head| head.matches('\n').count()) + 1);
            }
        }
        lines
    }

    fn is_ident(b: u8) -> bool {
        b.is_ascii_alphanumeric() || b == b'_'
    }

    /// Whether `word` is at `i` as a whole word.
    fn keyword_at(bytes: &[u8], i: usize, word: &[u8]) -> bool {
        bytes[i..].starts_with(word)
            && (i == 0 || !is_ident(bytes[i - 1]))
            && !bytes.get(i + word.len()).is_some_and(|&b| is_ident(b))
    }

    /// The index just past `word` when it follows `at` after at least one whitespace byte, as a whole word.
    fn word_after(bytes: &[u8], at: usize, word: &[u8]) -> Option<usize> {
        let mut i = at;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i == at || !keyword_at(bytes, i, word) {
            return None;
        }
        Some(i + word.len())
    }

    /// The end of the SET clause that starts at `from`: its statement's `WHERE` or `RETURNING`, a `;`, or the `)` that closes
    /// the expression around it, each at parenthesis depth 0 (a subquery's own `WHERE` is inside its parentheses).
    fn clause_end(bytes: &[u8], from: usize) -> usize {
        let mut depth = 0usize;
        for i in from..bytes.len() {
            match bytes[i] {
                b'(' => depth += 1,
                b')' if depth == 0 => return i,
                b')' => depth -= 1,
                b';' if depth == 0 => return i,
                _ if depth == 0 && (keyword_at(bytes, i, b"WHERE") || keyword_at(bytes, i, b"RETURNING")) => return i,
                _ => {}
            }
        }
        bytes.len()
    }

    /// Whether `clause` assigns `column` at its own level: an assignment (the clause's start, or past a `,` at depth 0)
    /// that opens with the word, then `=` (not `==`). A `missing = 0` inside an assigned expression (a `CASE WHEN`) is a
    /// test of the column, not an assignment of it.
    fn assigns(clause: &[u8], column: &[u8]) -> bool {
        let mut depth = 0usize;
        let mut start = 0usize;
        let mut starts = Vec::new();
        for (i, &b) in clause.iter().enumerate() {
            match b {
                b'(' => depth += 1,
                b')' => depth = depth.saturating_sub(1),
                b',' if depth == 0 => {
                    starts.push(start);
                    start = i + 1;
                }
                _ => {}
            }
        }
        starts.push(start);
        starts.into_iter().any(|mut i| {
            while i < clause.len() && clause[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= clause.len() || !keyword_at(clause, i, column) {
                return false;
            }
            let mut j = i + column.len();
            while j < clause.len() && clause[j].is_ascii_whitespace() {
                j += 1;
            }
            clause.get(j) == Some(&b'=') && clause.get(j + 1) != Some(&b'=')
        })
    }

    /// Every `.rs` file under `dir`, except those in a `target` or a hidden folder.
    fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if path.is_dir() {
                if name != "target" && !name.starts_with('.') {
                    rust_files(&path, out);
                }
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    /// `path` as a `/`-separated path under `base`.
    fn relative(path: &Path, base: &Path) -> String {
        let rel = path.strip_prefix(base).expect("a source file under crates/");
        rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
    }

    /// The workspace's Rust sources that assign `table`'s `missing` are exactly `allowed`'s files: an unlisted one fails, and
    /// so does a listed one that no longer assigns it.
    fn assignments_are_listed(table: &[u8], allowed: &[(&str, &str)]) {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("the crates folder");
        let mut files = Vec::new();
        rust_files(crates, &mut files);
        let mut used: BTreeSet<&str> = BTreeSet::new();
        let mut unlisted = Vec::new();
        for path in &files {
            let text = std::fs::read_to_string(path).unwrap();
            let lines = missing_assignments(&text, table);
            if lines.is_empty() {
                continue;
            }
            let rel = relative(path, crates);
            match allowed.iter().find(|(file, _)| *file == rel.as_str()) {
                Some((file, _)) => used.put_new(*file),
                None => unlisted.push(format!("{rel}, at lines {lines:?}")),
            }
        }
        let table = String::from_utf8_lossy(table);
        assert!(unlisted.is_empty(), "these sources assign {table}.missing and are not on the allowlist: {unlisted:?}");
        let stale: Vec<&str> = allowed.iter().map(|(file, _)| *file).filter(|file| !used.contains(file)).collect();
        assert!(stale.is_empty(), "these allowlisted sources no longer assign {table}.missing: {stale:?}");
    }

    /// Every assignment of `links.missing` in the workspace's Rust sources is one of [`ALLOWED`]'s files, and every listed
    /// file still has one. A write that sets it in a new place fails here: it is a per-row write, or it is listed with the
    /// reason.
    #[test]
    fn every_assignment_of_missing_is_on_the_allowlist() {
        assignments_are_listed(b"links", ALLOWED);
    }

    /// No statement assigns `files.missing`: the triggers derive it from the links (`links_file_*`), and the only sources
    /// that name such a write are the tests of the rule ([`FILES_ALLOWED`]).
    #[test]
    fn only_the_triggers_assign_the_files_flag() {
        assignments_are_listed(b"files", FILES_ALLOWED);
    }

    /// The scanner reads the SET clause of an UPDATE of `files`, at its own level, and nothing else.
    #[test]
    fn the_scanner_reads_set_clauses_and_not_wheres() {
        let assigns_missing = |text: &str| !missing_assignments(text, b"files").is_empty();
        assert!(assigns_missing("UPDATE files SET missing = 1 WHERE id = ?1"));
        assert!(assigns_missing(
            "UPDATE files SET volume = (SELECT id FROM volumes WHERE serial = ?2), missing = 1 WHERE id = ?1"
        ));
        assert!(assigns_missing("UPDATE files SET folder_id = ?2,\n    missing = 0 WHERE id = ?1"));
        assert!(assigns_missing("c.conn.execute(\"UPDATE files SET missing = 1\", []).unwrap();"));
        assert!(!assigns_missing("UPDATE files SET pending = 1 WHERE missing = 0"), "a WHERE is not a SET");
        assert!(
            !assigns_missing("UPDATE files SET size = 2, missing_count = 1 WHERE id = 1"),
            "a longer name is not missing"
        );
        assert!(
            !assigns_missing("UPDATE files SET pending = (SELECT 1 FROM t WHERE missing = 0) WHERE id = 1"),
            "a subquery's"
        );
        assert!(!assigns_missing("UPDATE file_writes SET parked_folder = NULL WHERE file_id = 1"), "another table");
        assert!(
            !assigns_missing("UPDATE files SET borders_due = CASE WHEN missing = 0 THEN 2 ELSE 0 END WHERE id = 1"),
            "a test in an assigned expression"
        );
        assert_eq!(
            missing_assignments("x\n\nUPDATE files SET missing = 1 WHERE id = 1", b"files"),
            vec![3],
            "the line it starts on"
        );
        assert!(missing_assignments("UPDATE files SET missing = 1", b"links").is_empty(), "the table named");
    }
}
