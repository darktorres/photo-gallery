//! One scratch claim's share of a root's ledger: the bytes each owner holds in this process, released when the claim's folder
//! is dropped. The ledger is shared by the root and by every claim it made, so the claim and the root meet only here.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use pg_model::containers::MapExt as _;

use crate::owner::Owner;

/// The bytes each owner holds in this process's claims. Its size is the number of owners, which is fixed.
pub(crate) type Ledger = BTreeMap<Owner, u64>;

/// One claim's share of the ledger, released when the claim's folder is dropped.
#[derive(Debug)]
pub(crate) struct Claim {
    pub(crate) ledger: Arc<Mutex<Ledger>>,
    pub(crate) owner: Owner,
    pub(crate) bytes: u64,
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut ledger = lock(&self.ledger);
        if let Some(held) = ledger.get_mut(&self.owner) {
            *held = held.saturating_sub(self.bytes);
            if *held == 0 {
                ledger.forget(&self.owner);
            }
        }
    }
}

/// The ledger, locked. A poisoned lock is taken as it is: the ledger's counts are plain numbers.
pub(crate) fn lock(ledger: &Mutex<Ledger>) -> MutexGuard<'_, Ledger> {
    ledger.lock().unwrap_or_else(PoisonError::into_inner)
}
