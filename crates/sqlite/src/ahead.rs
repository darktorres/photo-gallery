//! A read-ahead for long reads of a database (`docs/reference/IO.md`): a file layer over SQLite's own that, before SQLite
//! reads a page of the main database, reads the block around it, unless that block is one of the last the thread read. The
//! pages that follow are then in the system's file cache when SQLite asks for them, so a cold read of many single pages takes
//! far fewer trips to the drive. What the block holds is not used: SQLite still reads each page itself, so no page can be
//! taken from an older read, and an error of the drive is the error of SQLite's own read.
//!
//! A connection takes the layer by its name ([`read_ahead`]) when it opens. The layer is a copy of SQLite's default one with
//! its open replaced, and the main database's file methods are a copy of that file's with its read replaced: every other call
//! is SQLite's own.

use core::cell::RefCell;
use core::ffi::{CStr, c_char, c_int, c_void};
use core::ptr;
use std::sync::{Mutex, OnceLock, PoisonError};

use pg_model::bytes::ByteUnits;
use rusqlite::ffi;

/// How much is read around a page: by the kind of drive the database is on (LD24 of `docs/reference/IO.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadAhead {
    /// 64 KiB: a solid drive, or one whose kind is not known. More is slower there.
    Small,
    /// 1 MiB: a hard disk, where each trip to the drive costs a seek.
    Large,
}

impl ReadAhead {
    /// The bytes read around a page.
    pub const fn block(self) -> i64 {
        match self {
            ReadAhead::Small => 64 * i64::KIB,
            ReadAhead::Large => i64::MIB,
        }
    }

    /// The layer's name, as a connection names it to open with it.
    const fn name(self) -> &'static CStr {
        match self {
            ReadAhead::Small => c"pg-read-ahead-64k",
            ReadAhead::Large => c"pg-read-ahead-1m",
        }
    }
}

/// The smallest page SQLite reads: a read of fewer bytes is of the file's header, and nothing is read around it.
const SMALLEST_PAGE: c_int = 512;

/// The blocks a thread remembers having read, so the pages of one block do not each read it again.
const REMEMBERED: usize = 64;

type OpenFn =
    unsafe extern "C" fn(*mut ffi::sqlite3_vfs, *const c_char, *mut ffi::sqlite3_file, c_int, *mut c_int) -> c_int;
type ReadFn = unsafe extern "C" fn(*mut ffi::sqlite3_file, *mut c_void, c_int, ffi::sqlite3_int64) -> c_int;

/// A registered layer: SQLite's default layer with its open replaced. SQLite is given the address of `vfs`, the first field,
/// so the open finds the rest from the pointer it is called with.
#[repr(C)]
struct Layer {
    vfs: ffi::sqlite3_vfs,
    /// The default layer's open.
    open: OpenFn,
    block: i64,
}

/// A main database's file methods: those its file was opened with, with the read replaced. A file's methods pointer points at
/// `methods`, the first field, so the read finds the rest from the file.
#[repr(C)]
struct Methods {
    methods: ffi::sqlite3_io_methods,
    /// The file's own read.
    read: ReadFn,
    block: i64,
}

/// The methods made so far, by the address of the methods they copy and the block: one for each, made once and kept for the
/// process's life, since a file of SQLite's may point at them as long as it is open.
static MADE: Mutex<Vec<(usize, i64, &'static Methods)>> = Mutex::new(Vec::new());

/// A block read ahead: the address of the file it was read from, the block's size and its place in the file. A file closed and
/// another opened at its address can be taken for it, which costs a block not read ahead and nothing else.
type Block = (usize, i64, i64);

/// The blocks this thread read last, in a ring, and the buffer they are read into.
struct Recent {
    blocks: [Block; REMEMBERED],
    next: usize,
    scratch: Vec<u8>,
}

thread_local! {
    static RECENT: RefCell<Recent> =
        const { RefCell::new(Recent { blocks: [(0, 0, -1); REMEMBERED], next: 0, scratch: Vec::new() }) };
}

/// The name of the file layer that reads ahead by `ahead`, made and registered on the first call (not as the default layer).
/// Call it after the process's SQLite is configured: finding the default layer starts SQLite, and a configuration after that
/// is refused.
pub fn read_ahead(ahead: ReadAhead) -> rusqlite::Result<&'static CStr> {
    static SMALL: OnceLock<c_int> = OnceLock::new();
    static LARGE: OnceLock<c_int> = OnceLock::new();
    let once = match ahead {
        ReadAhead::Small => &SMALL,
        ReadAhead::Large => &LARGE,
    };
    crate::rc::result(*once.get_or_init(|| register(ahead)))?;
    Ok(ahead.name())
}

/// Registers the layer of `ahead`: SQLite's result code.
fn register(ahead: ReadAhead) -> c_int {
    // SAFETY: a null name asks for the default layer, which SQLite keeps for the process's life; null when there is none.
    let default = unsafe { ffi::sqlite3_vfs_find(ptr::null()) };
    if default.is_null() {
        return ffi::SQLITE_ERROR;
    }
    // SAFETY: `default` points at the registered default layer, a valid `sqlite3_vfs`, read here into a copy that SQLite's own
    // layer does not see. Its functions and its `pAppData` stay SQLite's, so the copy acts as the default layer does.
    let mut vfs = unsafe { ptr::read(default) };
    let Some(open) = vfs.xOpen else { return ffi::SQLITE_ERROR };
    vfs.xOpen = Some(open_ahead);
    vfs.zName = ahead.name().as_ptr();
    vfs.pNext = ptr::null_mut();
    let layer: &'static mut Layer = Box::leak(Box::new(Layer { vfs, open, block: ahead.block() }));
    // SAFETY: the layer is leaked, so it lives as long as the process, as SQLite needs of a registered layer; its name is a
    // static NUL-terminated string. 0: not the default layer.
    unsafe { ffi::sqlite3_vfs_register(ptr::from_mut(&mut layer.vfs), 0) }
}

/// The layer's open: SQLite's own, then the main database's methods are swapped for those that read ahead.
unsafe extern "C" fn open_ahead(
    vfs: *mut ffi::sqlite3_vfs,
    name: *const c_char,
    file: *mut ffi::sqlite3_file,
    flags: c_int,
    out: *mut c_int,
) -> c_int {
    // SAFETY: SQLite calls this through a layer `register` made, so `vfs` points at the `vfs` field of a leaked `Layer`, its first
    // field.
    let layer = unsafe { &*vfs.cast::<Layer>() };
    // SAFETY: the arguments are SQLite's own for this open, passed on unchanged to the open they were meant for.
    let rc = unsafe { (layer.open)(vfs, name, file, flags, out) };
    if rc != ffi::SQLITE_OK || flags & ffi::SQLITE_OPEN_MAIN_DB == 0 {
        return rc;
    }
    // SAFETY: the open succeeded, so `file` is SQLite's open file, whose methods pointer its open set (null for none).
    let own = unsafe { (*file).pMethods };
    if let Some(ours) = methods_for(own, layer.block) {
        // SAFETY: as above; only this thread has the file while SQLite opens it.
        unsafe { (*file).pMethods = ptr::from_ref(&ours.methods) };
    }
    rc
}

/// The methods that read ahead by `block` over `own`, made on the first call for them. `None` when `own` is null or has no read.
fn methods_for(own: *const ffi::sqlite3_io_methods, block: i64) -> Option<&'static Methods> {
    if own.is_null() {
        return None;
    }
    let mut made = MADE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, _, ours)) = made.iter().find(|(at, size, _)| *at == own.addr() && *size == block) {
        return Some(*ours);
    }
    // SAFETY: `own` is the methods SQLite's open gave the file, which SQLite keeps for the process's life; read into a copy.
    let mut methods = unsafe { ptr::read(own) };
    let read = methods.xRead?;
    methods.xRead = Some(read_ahead_then_page);
    let ours: &'static Methods = Box::leak(Box::new(Methods { methods, read, block }));
    made.push((own.addr(), block, ours));
    Some(ours)
}

/// The file's read, after the block around it is read, unless this thread read that block lately.
unsafe extern "C" fn read_ahead_then_page(
    file: *mut ffi::sqlite3_file,
    to: *mut c_void,
    amount: c_int,
    at: ffi::sqlite3_int64,
) -> c_int {
    // SAFETY: only files whose methods `open_ahead` swapped call this, and their methods pointer points at the `methods` field of
    // a leaked `Methods`, its first field.
    let ours = unsafe { &*(*file).pMethods.cast::<Methods>() };
    if amount >= SMALLEST_PAGE {
        read_around(file, ours, at);
    }
    // SAFETY: the arguments are SQLite's own for this read, passed on unchanged to the file's own read.
    unsafe { (ours.read)(file, to, amount, at) }
}

/// Reads the block of `file` around byte `at` into the thread's buffer, unless the thread read it lately. Its result is not
/// looked at: a block past the end reads short, and a failure is met again by the read of the page itself.
fn read_around(file: *mut ffi::sqlite3_file, ours: &Methods, at: i64) {
    let Ok(size) = c_int::try_from(ours.block) else { return };
    let Ok(length) = usize::try_from(ours.block) else { return };
    let block = at.div_euclid(ours.block);
    let key: Block = (file.addr(), ours.block, block);
    // A thread whose thread-local is being torn down reads no block ahead: only the read-ahead is lost.
    if RECENT
        .try_with(|recent| {
            let Ok(mut recent) = recent.try_borrow_mut() else { return };
            let Recent { blocks, next, scratch } = &mut *recent;
            if blocks.contains(&key) {
                return;
            }
            if let Some(slot) = blocks.get_mut(*next % REMEMBERED) {
                *slot = key;
            }
            *next = next.wrapping_add(1);
            if scratch.len() < length {
                scratch.resize(length, 0);
            }
            // SAFETY: `file` is the open file SQLite is reading, used by this thread alone during the read; the buffer holds `size`
            // bytes, and the offset is the start of a block within the range of a file offset.
            let code =
                unsafe { (ours.read)(file, scratch.as_mut_ptr().cast(), size, block.saturating_mul(ours.block)) };
            // A block past the end reads short, which is normal; any other failure is met again by the page's own read.
            if code != ffi::SQLITE_OK && code != ffi::SQLITE_IOERR_SHORT_READ {
                tracing::debug!(code, "a read-ahead block failed; the page's own read will meet it");
            }
        })
        .is_err()
    {
        tracing::debug!("the read-ahead state is gone (the thread is ending); no block is read ahead");
    }
}

/// How many blocks this thread has read ahead, for the tests.
#[cfg(test)]
fn blocks_read() -> usize {
    RECENT.with_borrow(|recent| recent.next)
}

#[cfg(test)]
mod tests {
    use rusqlite::{Connection, OpenFlags};

    use super::*;

    /// A database read through the layer gives what it gives without it, and the read reads blocks ahead: one for many pages.
    #[test]
    fn a_read_through_the_layer_is_the_same_read_and_reads_blocks_ahead() {
        let dir = pg_testkit::run_folder("scratch_sqlite", "read-ahead").unwrap();
        let path = dir.join("ahead.db");
        let page = 4 * i64::KIB;
        {
            let made = Connection::open(&path).unwrap();
            made.execute_batch(&format!(
                "PRAGMA journal_mode = WAL; PRAGMA page_size = {page}; CREATE TABLE t(x INTEGER, y BLOB);
                 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 4000)
                 INSERT INTO t SELECT i, randomblob(200) FROM n;"
            ))
            .unwrap();
        }
        let plain = Connection::open(&path).unwrap();
        let sum = |c: &Connection| -> (i64, i64) {
            c.query_row("SELECT sum(x), sum(length(y)) FROM t", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
        };
        let expected = sum(&plain);
        for ahead in [ReadAhead::Small, ReadAhead::Large] {
            let name = read_ahead(ahead).unwrap();
            let before = blocks_read();
            // A new connection's cache is empty, and the sum reads each page once: every page comes through the layer.
            let c = Connection::open_with_flags_and_vfs(&path, OpenFlags::SQLITE_OPEN_READ_ONLY, name).unwrap();
            assert_eq!(sum(&c), expected, "{ahead:?}");
            let pages: i64 = c.query_row("PRAGMA page_count", [], |r| r.get(0)).unwrap();
            let read = blocks_read() - before;
            let per_block = ahead.block() / page;
            assert!(read > 0, "{ahead:?}: blocks were read ahead");
            assert!(
                i64::try_from(read).unwrap() <= pages / per_block + 2,
                "{ahead:?}: {read} blocks for {pages} pages"
            );
        }
        drop(plain);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
