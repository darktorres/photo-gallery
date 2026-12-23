//! Where the volumes are mounted, for the one step of a preparation that needs it: the carry of a layout that stored full
//! paths (`rebuild::Locator`). The app opens its catalog while its drives are still being read (STARTUP_PLAN, 5.1), so the
//! table is asked for where it is needed, and waited for there only.

use std::sync::Arc;

use pg_model::progress::{PreparePhase, PrepareWatch};
use pg_platform::mounts::MountTable;

use crate::error::Result;
use crate::progress::go_on;

/// The one that reads the drives, as a preparation asks it.
pub trait DriveSource: Send + Sync {
    /// The table as it is now. It may be one nobody has read yet (`MountTable::known`).
    fn now(&self) -> Arc<MountTable>;

    /// The table once it has been read, waited for: for as long as is reasonable, and no longer than until `stopped` says to
    /// give up. One that is still not known says that the drives can't be read.
    fn wait(&self, stopped: &dyn Fn() -> bool) -> Arc<MountTable>;
}

/// A table a caller has, as it is: there is nothing to wait for.
impl DriveSource for Arc<MountTable> {
    fn now(&self) -> Arc<MountTable> {
        Arc::clone(self)
    }
    fn wait(&self, _stopped: &dyn Fn() -> bool) -> Arc<MountTable> {
        Arc::clone(self)
    }
}

/// What a preparation has to place an older layout's full paths by.
#[derive(Clone, Default)]
pub(crate) enum Drives<'a> {
    /// Nothing: such a layout is refused.
    #[default]
    Unset,
    /// A table the caller has.
    Table(Arc<MountTable>),
    /// The one that reads the drives.
    Source(&'a dyn DriveSource),
}

#[cfg(test)]
impl From<Option<Arc<MountTable>>> for Drives<'_> {
    fn from(table: Option<Arc<MountTable>>) -> Self {
        table.map_or(Drives::Unset, Drives::Table)
    }
}

impl Drives<'_> {
    /// The table, if one that was read can be had. A wait for it is told to `watch`, which can stop it; `during` is the
    /// phase that goes on after it.
    pub(crate) fn known(&self, watch: &dyn PrepareWatch, during: PreparePhase) -> Result<Option<Arc<MountTable>>> {
        let table = match self {
            Drives::Unset => return Ok(None),
            Drives::Table(table) => Arc::clone(table),
            Drives::Source(source) => {
                let now = source.now();
                if now.known() {
                    now
                } else {
                    watch.phase(PreparePhase::Drives);
                    pg_span::note("waiting for the drives to be read");
                    let read = source.wait(&|| watch.stopped());
                    go_on(watch)?;
                    watch.phase(during);
                    read
                }
            }
        };
        Ok(Some(table).filter(|table| table.known()))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use pg_model::meter::Counter;
    use pg_model::rules::PathRules;

    use super::*;
    use crate::error::Error;
    use crate::progress::tests::Recorder;

    /// Drives that are read while they are waited for, when `comes`.
    struct Late {
        comes: bool,
        /// The times they were waited for.
        waits: Counter,
    }

    impl DriveSource for Late {
        fn now(&self) -> Arc<MountTable> {
            Arc::new(MountTable::unknown(PathRules::Windows))
        }
        fn wait(&self, _stopped: &dyn Fn() -> bool) -> Arc<MountTable> {
            self.waits.add(1);
            if self.comes { Arc::new(MountTable::empty(PathRules::Windows)) } else { self.now() }
        }
    }

    #[test]
    fn drives_not_read_yet_are_waited_for_and_told() {
        let late = Late { comes: true, waits: Counter::new() };
        let recorder = Recorder::default();
        let table = Drives::Source(&late).known(&recorder, PreparePhase::Carry).unwrap();
        assert!(table.is_some_and(|t| t.known()));
        assert_eq!(*recorder.phases.lock().unwrap(), [PreparePhase::Drives, PreparePhase::Carry]);

        let never = Late { comes: false, waits: Counter::new() };
        assert!(Drives::Source(&never).known(&recorder, PreparePhase::Carry).unwrap().is_none(), "they can't be read");
        assert_eq!((late.waits.get(), never.waits.get()), (1, 1), "the drives are waited for once");
    }

    #[test]
    fn a_table_that_is_known_is_not_waited_for_and_a_stopped_wait_is_a_stop() {
        let recorder = Recorder::default();
        let table = Arc::new(MountTable::empty(PathRules::Windows));
        assert!(Drives::from(Some(table)).known(&recorder, PreparePhase::Check).unwrap().is_some());
        assert!(Drives::Unset.known(&recorder, PreparePhase::Check).unwrap().is_none());
        assert!(recorder.phases.lock().unwrap().is_empty(), "nothing is told without a wait");

        recorder.stop.store(true, Ordering::SeqCst);
        let never = Late { comes: false, waits: Counter::new() };
        let stopped = Drives::Source(&never).known(&recorder, PreparePhase::Check);
        assert!(matches!(stopped, Err(Error::Cancelled)));
    }
}
