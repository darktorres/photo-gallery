//! The write-lock holder of a database file, for the watchdog: while a write transaction holds a file's write lock, the
//! file's entry in `pg_span`'s holder registry says who holds it. The catalog's write transactions set it, and so can any
//! owner that writes a database file of its own (the thumbnail cache's writer), so a thread that waits on the lock is
//! shown what it waits for.

use pg_model::text::Text;
use rusqlite::Connection;

/// The holder mark of one write transaction ([`WriteHolder::begin`]): the file's entry in the holder registry while the
/// mark lives, cleared when it is dropped (on a commit, a rollback, or an error). An in-memory database has no file name
/// to key it by, so it has no mark.
pub struct WriteHolder(Option<String>);

impl WriteHolder {
    /// Marks the calling thread as the holder of `conn`'s database, if the thread has a pulse to name it by. Call it once
    /// the write lock is taken (after the `BEGIN IMMEDIATE`, or the first write of a deferred transaction), and keep the
    /// mark until the transaction ends.
    ///
    /// The text is `held by pulse <serial> since <mono_ms> ms`, then what is known of the holder: its thread's name, the
    /// span it began the transaction in, and the innermost step it had open then. The hold's age is the watchdog's clock
    /// (`pg_span::mono_ms`) less the `since`.
    pub fn begin(conn: &Connection) -> WriteHolder {
        let db = conn.path().filter(|p| !p.is_empty()).map(str::to_string);
        if let (Some(db), Some(pulse)) = (&db, pg_span::current()) {
            pg_span::set_write_lock_holder(db, Some(holder_text(&pulse, pg_span::mono_ms())));
        }
        WriteHolder(db)
    }
}

impl Drop for WriteHolder {
    fn drop(&mut self) {
        if let Some(db) = &self.0 {
            pg_span::set_write_lock_holder(db, None);
        }
    }
}

/// The holder text of the thread whose pulse is `pulse`, whose hold began at `since` (`pg_span::mono_ms`).
fn holder_text(pulse: &pg_span::Pulse, since: u64) -> String {
    let mut text = Text::new();
    text.add(format_args!("held by pulse {} since {since} ms", pulse.serial()));
    if let Some(name) = pulse.name() {
        text.add(format_args!(", thread {name}"));
    }
    if let Some(meta) = tracing::Span::current().metadata() {
        text.add(format_args!(", span {}", meta.name()));
    }
    if let Some(step) = pulse.open_steps().last() {
        text.add(format_args!(", step {}", step.name));
    }
    text.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file's holder is named while the mark lives, by the calling thread's pulse and the span it is in; an in-memory
    /// database is never named.
    #[test]
    fn a_holder_is_named_while_its_mark_lives() {
        let ((), records) = pg_testkit::capture(|| {
            let dir = pg_testkit::run_folder("scratch_dbfile", "holder").unwrap();
            let conn = Connection::open(dir.join("held.sqlite")).unwrap();
            let key = conn.path().unwrap().to_string();
            let named = || pg_span::write_lock_holders().into_iter().find(|(db, _)| *db == key).map(|(_, h)| h);
            let span = tracing::info_span!("dbfile.holder-test");
            let entered = span.enter();
            let before = pg_span::mono_ms();
            let mark = WriteHolder::begin(&conn);
            drop(entered);
            let me = pg_span::current().expect("the test thread has a pulse").serial();
            let text = named().expect("the mark names the holder");
            let prefix = format!("held by pulse {me} since ");
            let since = text
                .strip_prefix(prefix.as_str())
                .and_then(|rest| rest.split(" ms").next())
                .and_then(|ms| ms.parse::<u64>().ok());
            assert!(since.is_some_and(|since| since >= before), "{text}");
            assert!(text.contains(", span dbfile.holder-test"), "{text}");
            drop(mark);
            assert_eq!(named(), None, "the name goes with the mark");

            let memory = Connection::open_in_memory().unwrap();
            let unnamed = WriteHolder::begin(&memory);
            assert!(!pg_span::write_lock_holders().iter().any(|(db, _)| db.is_empty()));
            drop(unnamed);
        });
        // The span the mark was taken in closed inside the capture, so its close record is there.
        assert!(
            records.iter().any(|r| r.kind == pg_testkit::Kind::Close && r.name == "dbfile.holder-test"),
            "the span's close is captured: {records:?}"
        );
    }
}
