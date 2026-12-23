//! The points of the protocol where a test can run something, and the hook that runs there (see the parent module). The
//! slot for it is in every build of this module, which is test support itself; only this crate's own tests can fill it.

/// A point in the protocol where a test can run something: the races the tests cover happen there.
#[derive(Clone, Copy)]
pub(crate) enum Step {
    /// A claim has made its hidden name (Unix), before it is locked.
    #[cfg(unix)]
    ClaimHidden,
    /// A claim holds its lock, before it makes its folder.
    ClaimLocked,
    /// A claim has made its folder.
    ClaimMade,
    /// A cleanup has found a folder, before it takes the folder's lock.
    SweepBeforeAcquire,
    /// A cleanup has taken an earlier build's folder's owner file, and not yet removed the folder.
    OldBeforeRemove,
    /// A lock is taken (Unix), before its path is checked to name the file that was locked.
    #[cfg(unix)]
    TakeLocked,
    /// A lock's name is gone (Unix), before its file is closed.
    #[cfg(unix)]
    BeforeClose,
}

pub(crate) type Hook = Box<dyn FnMut(Step)>;

thread_local! {
    static HOOK: std::cell::RefCell<Option<Hook>> = const { std::cell::RefCell::new(None) };
}

/// Runs the test hook at `step`, when one is installed. The hook is taken out while it runs, so what it does (a cleanup,
/// a claim) passes through the same points without calling itself.
pub(crate) fn seam(step: Step) {
    let hook = HOOK.with(|slot| slot.borrow_mut().take());
    if let Some(mut hook) = hook {
        hook(step);
        HOOK.with(|slot| *slot.borrow_mut() = Some(hook));
    }
}

/// A test's hook, installed for the test on this thread until the guard drops.
#[cfg(test)]
pub(crate) struct Hooked;

#[cfg(test)]
impl Drop for Hooked {
    fn drop(&mut self) {
        // The hook is dropped here: removing it is the effect.
        drop(HOOK.with(|slot| slot.borrow_mut().take()));
    }
}

/// Installs `hook` on this thread until the guard drops.
#[cfg(test)]
pub(crate) fn set(hook: Hook) -> Hooked {
    HOOK.with(|slot| *slot.borrow_mut() = Some(hook));
    Hooked
}
