//! A sample's stack and the module table its frames index: what the two backends of `sampler` (`windows` and `linux`)
//! fill in. A leaf of `sampler`: the backends import these from here, and `sampler` re-exports the public ones, so their
//! paths do not change.

use std::path::PathBuf;

/// The deepest walk: a sample keeps at most this many frames, the innermost ones.
pub const MAX_FRAMES: usize = 128;

/// One sample of a thread's stack, innermost frame first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stack {
    /// The frames, innermost first; at most [`MAX_FRAMES`].
    pub frames: Vec<Frame>,
}

/// One frame of a stack: an address as a module and an offset into it, which is what stays true across runs (a module
/// loads at another address each time).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Frame {
    /// The index of the frame's module in the sampler's module table ([`Sampler::modules`](super::Sampler::modules)), or
    /// [`Frame::NO_MODULE`] for an address no loaded module holds (generated code, or a frame read wrong).
    pub module: u32,
    /// The address's offset from its module's `base`: on Windows the image's relative virtual address (RVA), which a PDB
    /// is indexed by; on Linux the address in the ELF file's own numbering, which `addr2line` takes. For a frame with no
    /// module, the address itself.
    pub offset: u64,
}

impl Frame {
    /// The module index of a frame whose address no loaded module holds.
    pub const NO_MODULE: u32 = u32::MAX;
}

/// A module loaded in the sampled process: an executable or a library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Module {
    /// The module's file, as the loader names it (the executable's own path for the main program on Linux).
    pub path: PathBuf,
    /// The module's base: on Windows where its image starts; on Linux its load bias (where the ELF file's address 0 lands),
    /// which for a position-independent executable or a shared library (all of Rust's, by default) is where it starts.
    pub base: u64,
    /// The module's size from `base`: on Windows the image's size; on Linux the end of its last loaded segment, in the ELF
    /// file's numbering (so its segments lie between `base` and `base + size`).
    pub size: u64,
    /// What identifies the build, for finding its symbols: on Windows the PDB's signature and age as a symbol server
    /// indexes them (the GUID's 32 hex digits, then the age in hex, upper case); on Linux the GNU build id in lower-case
    /// hex. `None` for a module built without one.
    pub debug_id: Option<String>,
}

/// A module with the addresses a frame lookup takes it to hold (on Linux these start at its first segment, which may be
/// above its `base`).
pub(crate) struct Located {
    /// The module.
    pub(crate) module: Module,
    /// Its first address.
    pub(crate) start: u64,
    /// One past its last address.
    pub(crate) end: u64,
}

/// A sampler's modules, and the address ranges that resolve to them. Modules are only ever added, so an index into
/// `modules` stays valid; a range is dropped when a newer module's range overlaps it (the old module was unloaded and
/// another loaded in its place).
#[derive(Default)]
pub(crate) struct ModuleTable {
    /// Every module seen, in the order first seen.
    modules: Vec<Module>,
    /// The ranges that resolve now, sorted by start, not overlapping: (start, end, index into `modules`).
    ranges: Vec<(u64, u64, u32)>,
}

impl ModuleTable {
    /// The modules seen, in the order first seen.
    pub(crate) fn modules(&self) -> &[Module] {
        &self.modules
    }

    /// Adds the modules of `found` not yet known (a module is known by its range and path).
    pub(crate) fn merge(&mut self, found: Vec<Located>) {
        for located in found {
            if located.end <= located.start {
                continue;
            }
            let known = self.ranges.iter().any(|&(start, end, index)| {
                start == located.start
                    && end == located.end
                    && self.modules.get(pg_model::num::index(index)).is_some_and(|m| m.path == located.module.path)
            });
            if known {
                continue;
            }
            // The index must stay below NO_MODULE; a process with four billion modules has no more added.
            let Ok(index) = u32::try_from(self.modules.len()) else {
                continue;
            };
            if index == Frame::NO_MODULE {
                continue;
            }
            self.ranges.retain(|&(start, end, _)| end <= located.start || start >= located.end);
            self.ranges.push((located.start, located.end, index));
            self.modules.push(located.module);
        }
        self.ranges.sort_unstable_by_key(|&(start, _, _)| start);
    }

    /// The frame of `address`, when a known module holds it.
    pub(crate) fn find(&self, address: u64) -> Option<Frame> {
        let after = self.ranges.partition_point(|&(start, _, _)| start <= address);
        let &(_, end, index) = self.ranges.get(after.checked_sub(1)?)?;
        if address >= end {
            return None;
        }
        let module = self.modules.get(pg_model::num::index(index))?;
        Some(Frame { module: index, offset: address.saturating_sub(module.base) })
    }

    /// The frames of `addresses`. When one is in no known module, the modules are listed again (`list`) once, since a
    /// module may have loaded since the last listing; an address still in none is a frame with no module.
    pub(crate) fn resolve(&mut self, addresses: &[u64], list: impl FnOnce() -> Vec<Located>) -> Vec<Frame> {
        if addresses.iter().any(|&address| self.find(address).is_none()) {
            self.merge(list());
        }
        addresses
            .iter()
            .map(|&address| self.find(address).unwrap_or(Frame { module: Frame::NO_MODULE, offset: address }))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn located(path: &str, start: u64, end: u64) -> Located {
        let module = Module { path: PathBuf::from(path), base: start, size: end - start, debug_id: None };
        Located { module, start, end }
    }

    #[test]
    fn the_table_resolves_an_address_to_its_module_and_offset() {
        let mut table = ModuleTable::default();
        table.merge(vec![located("b.dll", 0x2000, 0x3000), located("a.exe", 0x1000, 0x1800)]);
        assert_eq!(table.find(0x1004), Some(Frame { module: 1, offset: 4 }));
        assert_eq!(table.find(0x2fff), Some(Frame { module: 0, offset: 0xfff }));
        assert_eq!(table.find(0x1800), None);
        assert_eq!(table.find(0x0fff), None);
        assert_eq!(table.find(0x3000), None);
    }

    #[test]
    fn a_module_seen_again_is_not_added_and_a_replacement_keeps_the_old_index() {
        let mut table = ModuleTable::default();
        table.merge(vec![located("a.dll", 0x1000, 0x2000)]);
        table.merge(vec![located("a.dll", 0x1000, 0x2000)]);
        assert_eq!(table.modules().len(), 1);
        // Another module loaded where a.dll was: a.dll keeps index 0, its addresses now resolve to the new one.
        table.merge(vec![located("c.dll", 0x1800, 0x2800)]);
        assert_eq!(table.modules().len(), 2);
        assert_eq!(table.modules()[0].path, PathBuf::from("a.dll"));
        assert_eq!(table.find(0x1000), None);
        assert_eq!(table.find(0x1900), Some(Frame { module: 1, offset: 0x100 }));
    }

    #[test]
    fn resolving_lists_the_modules_again_only_for_an_unknown_address() {
        let mut table = ModuleTable::default();
        table.merge(vec![located("a.exe", 0x1000, 0x2000)]);
        let frames = table.resolve(&[0x1010], || panic!("every address was known"));
        assert_eq!(frames, vec![Frame { module: 0, offset: 0x10 }]);
        let frames = table.resolve(&[0x1010, 0x5004, 0x9000], || vec![located("late.dll", 0x5000, 0x6000)]);
        assert_eq!(
            frames,
            vec![
                Frame { module: 0, offset: 0x10 },
                Frame { module: 1, offset: 4 },
                Frame { module: Frame::NO_MODULE, offset: 0x9000 },
            ]
        );
    }
}
