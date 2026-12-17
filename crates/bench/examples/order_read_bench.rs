//! Step 0b's bench (`docs/plans/DISK_ORDER_READS_PLAN.md`): reads a list of files through the pipeline as the import
//! does (`pg_import::image_read`, the opener that keeps last-access times, a fixed count of readers), in one of three
//! orders, and prints one line of results.
//!
//! `cargo run --release -p pg-bench --example order_read_bench -- <list.tsv> <readers> <order>`
//!
//! - `<list.tsv>`: `record <TAB> file_ref <TAB> size <TAB> path` a line, in record order (made by a read-only query of the
//!   catalog). Videos are left out of it: the import streams them.
//! - `<order>`:
//!   - `record`: the list's order (the arm R).
//!   - `sweep:<positions file>`: by the positions an MFT sweep gave (`pg-volume`'s `measure positions`: 16 bytes a file,
//!     its reference then its first cluster), a file the sweep gave none by its record below every position (the arm S).
//!   - `lookup:<chunk>:<X:>`: in chunks of `<chunk>` files of the list, each chunk's files opened by their file ID in
//!     record order for their first cluster (timed), then read in that order (the arm H).
//!   - `serial-path`, `serial-id:<letter>`: the list's own order, one file at a time, its first 16 KiB read; opened by
//!     path through the app's opener, or by its file ID with its last-access time kept the same way. The two differ only
//!     in the open: the path's folder lookup.
//!   - `check:<letter>:<positions file>`: no read; each listed file's position in the sweep's file against its lookup by
//!     file ID on that volume (the sweep's own check).
//!
//! Prints a tab-separated line: order, readers, files, bytes, failed, lookup s, read s, files/s and MB/s over both. Empty
//! the system's file cache and the drive's own before each run (the plan's Step 0b says how). Windows only.

#![cfg_attr(windows, expect(unsafe_code, reason = "FFI: the lookup arm's open by file ID and its retrieval pointers"))]
#![expect(clippy::print_stdout, reason = "an example prints its results")]

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    windows::main()
}

#[cfg(not(windows))]
fn main() {
    println!("order_read_bench: Windows only");
}

#[cfg(windows)]
mod windows {
    use std::collections::{BTreeMap, BTreeSet};
    use std::error::Error;
    use std::io::{BufRead, BufReader, Read};
    use std::num::NonZeroUsize;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use pg_jobs::control::Control;
    use pg_jobs::pipeline::{self, Options, Pass, Readers};
    use pg_model::bytes::ByteUnits;
    use pg_platform::priority::Priority;
    use windows_sys::Win32::Foundation::{FILETIME, GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_DESCRIPTOR, FILE_ID_DESCRIPTOR_0, FILE_READ_ATTRIBUTES,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES, FileIdType, OPEN_EXISTING,
        OpenFileById, SYNCHRONIZE, SetFileTime,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::FSCTL_GET_RETRIEVAL_POINTERS;

    type Result<T> = std::result::Result<T, Box<dyn Error>>;

    /// A file of the list.
    struct Item {
        record: u64,
        file_ref: i64,
        size: u64,
        path: PathBuf,
    }

    /// The place a file is read at: its first cluster, or, without one, its record below every cluster (the plan's
    /// `place` key).
    fn place(item: &Item, cluster: Option<i64>) -> i64 {
        match cluster {
            Some(c) if c >= 0 => c,
            _ => i64::try_from(item.record).unwrap_or(i64::MAX) - (1i64 << 48),
        }
    }

    pub(super) fn main() -> Result<()> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let (Some(list), Some(readers), Some(order)) = (args.first(), args.get(1), args.get(2)) else {
            return Err("usage: order_read_bench <list.tsv> <readers> <order> (see the module doc)".into());
        };
        let readers = NonZeroUsize::new(readers.parse()?).ok_or("readers must be at least 1")?;
        let mut items = load(Path::new(list))?;
        let mut lookup = Duration::ZERO;
        let mut read = Duration::ZERO;
        let tally = Tally::default();
        if order == "record" {
            read += read_all(&items.iter().collect::<Vec<_>>(), readers, &tally)?;
        } else if let Some(file) = order.strip_prefix("sweep:") {
            let clusters = swept(Path::new(file), &items)?;
            items.sort_by_key(|item| place(item, clusters.get(&item.file_ref).copied()));
            read += read_all(&items.iter().collect::<Vec<_>>(), readers, &tally)?;
        } else if let Some(rest) = order.strip_prefix("lookup:") {
            let (chunk, volume) = rest.split_once(':').ok_or("lookup:<chunk>:<X:>")?;
            let chunk: usize = chunk.parse()?;
            let root = open_root(volume)?;
            for part in items.chunks(chunk.max(1)) {
                // The chunk's files looked up in record order (which warms their records), then sorted by place.
                let looking = Instant::now();
                let mut keyed: Vec<(i64, &Item)> =
                    part.iter().map(|item| (place(item, first_cluster(&root, item.file_ref)), item)).collect();
                keyed.sort_by_key(|(at, _)| *at);
                lookup += looking.elapsed();
                let ranked: Vec<&Item> = keyed.into_iter().map(|(_, item)| item).collect();
                read += read_all(&ranked, readers, &tally)?;
            }
        } else if order == "serial-path" {
            read += serial(&items, |item| pg_platform::file::open_path_keep_times(&item.path, None, None), &tally);
        } else if let Some(letter) = order.strip_prefix("serial-id:") {
            let root = open_root(&format!("{letter}:"))?;
            read += serial(&items, |item| open_by_id(&root, item.file_ref), &tally);
        } else if let Some(rest) = order.strip_prefix("check:") {
            // No read: the sweep's position of each listed file against its lookup by file ID.
            let (letter, file) = rest.split_once(':').ok_or("check:<letter>:<positions file>")?;
            let clusters = swept(Path::new(file), &items)?;
            let root = open_root(&format!("{letter}:"))?;
            let (mut same, mut differ, mut absent) = (0u64, 0u64, 0u64);
            for item in &items {
                let looked = first_cluster(&root, item.file_ref).unwrap_or(-1);
                match clusters.get(&item.file_ref) {
                    None => absent += 1,
                    Some(&c) if c == looked => same += 1,
                    Some(&c) => {
                        differ += 1;
                        if differ <= 10 {
                            println!(
                                "differs: record {} swept {c} looked up {looked} {}",
                                item.record,
                                item.path.display()
                            );
                        }
                    }
                }
            }
            println!("check: {same} the same, {differ} differ, {absent} not in the sweep");
            return Ok(());
        } else {
            return Err(format!("no order {order}").into());
        }
        let total = (lookup + read).as_secs_f64();
        let (files, bytes, failed) = (
            tally.files.load(Ordering::Relaxed),
            tally.bytes.load(Ordering::Relaxed),
            tally.failed.load(Ordering::Relaxed),
        );
        println!(
            "{order}\t{readers}\t{files}\t{bytes}\t{failed}\t{:.2}\t{:.2}\t{:.1}\t{:.2}",
            lookup.as_secs_f64(),
            read.as_secs_f64(),
            pg_model::num::size(files) / total,
            pg_model::num::size(bytes) / 1e6 / total
        );
        Ok(())
    }

    /// The list's files, in its order.
    fn load(list: &Path) -> Result<Vec<Item>> {
        let mut items = Vec::new();
        for line in BufReader::new(std::fs::File::open(list)?).lines() {
            let line = line?;
            let mut cols = line.splitn(4, '\t');
            let (Some(record), Some(file_ref), Some(size), Some(path)) =
                (cols.next(), cols.next(), cols.next(), cols.next())
            else {
                return Err(format!("a short line in {}: {line}", list.display()).into());
            };
            items.push(Item {
                record: record.parse()?,
                file_ref: file_ref.parse()?,
                size: size.parse()?,
                path: PathBuf::from(path),
            });
        }
        Ok(items)
    }

    /// The first clusters the sweep's file gives the list's files (by reference), read in one pass over it.
    fn swept(file: &Path, items: &[Item]) -> Result<BTreeMap<i64, i64>> {
        let wanted: BTreeSet<i64> = items.iter().map(|item| item.file_ref).collect();
        let mut found = BTreeMap::new();
        let mut reader = BufReader::with_capacity(usize::MIB, std::fs::File::open(file)?);
        let mut row = [0u8; 16];
        loop {
            match reader.read_exact(&mut row) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(e.into()),
            }
            let (r, c) = row.split_at(8);
            let file_ref = i64::from_le_bytes(r.try_into()?);
            if wanted.contains(&file_ref) {
                found.insert(file_ref, i64::from_le_bytes(c.try_into()?));
            }
        }
        Ok(found)
    }

    /// What the reads came to, over every chunk.
    #[derive(Default)]
    struct Tally {
        files: AtomicU64,
        bytes: AtomicU64,
        failed: AtomicU64,
    }

    /// Reads `items` in their order through the pipeline, with `readers` readers and the import's read of each.
    fn read_all(items: &[&Item], readers: NonZeroUsize, tally: &Tally) -> Result<Duration> {
        let opts = Options::sized(Readers::Fixed(readers), NonZeroUsize::MIN.saturating_add(1), Priority::Normal)?;
        let ctl = Control::new();
        let start = Instant::now();
        pipeline::run(
            Pass { items, opts: &opts, ctl: &ctl },
            |item, native| {
                pg_platform::native::set_os_str(native, item.path.as_os_str());
                let name = item.path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                pg_import::image_read(name.as_bytes(), item.size)
            },
            || Ok::<(), pg_jobs::failure::Failed>(()),
            |(), _, bytes| Ok::<usize, pg_jobs::failure::Failed>(bytes.len()),
            |_, result, read| {
                match result {
                    Ok(_) => {
                        tally.files.fetch_add(1, Ordering::Relaxed);
                        tally.bytes.fetch_add(u64::try_from(read).unwrap_or(0), Ordering::Relaxed);
                    }
                    Err(_) => {
                        tally.failed.fetch_add(1, Ordering::Relaxed);
                    }
                }
                Ok(true)
            },
        )?;
        Ok(start.elapsed())
    }

    /// Reads `items` one at a time in the list's order, each opened by `open`, its first 16 KiB read, then closed: the
    /// serial orders, which differ from each other only in how a file is opened.
    fn serial(items: &[Item], open: impl Fn(&Item) -> std::io::Result<std::fs::File>, tally: &Tally) -> Duration {
        let start = Instant::now();
        let mut buf = Vec::with_capacity(16 * usize::KIB);
        for item in items {
            buf.clear();
            match open(item).and_then(|file| file.take(16 * u64::KIB).read_to_end(&mut buf)) {
                Ok(n) => {
                    tally.files.fetch_add(1, Ordering::Relaxed);
                    tally.bytes.fetch_add(u64::try_from(n).unwrap_or(0), Ordering::Relaxed);
                }
                Err(_) => {
                    tally.failed.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        start.elapsed()
    }

    /// The file whose reference is `file_ref`, opened by its ID for reading with its last-access time kept, as the
    /// app's opener keeps it on NTFS (`FILE_WRITE_ATTRIBUTES`, then a last-access time of -1: don't update).
    fn open_by_id(root: &OwnedHandle, file_ref: i64) -> std::io::Result<std::fs::File> {
        let id = FILE_ID_DESCRIPTOR {
            dwSize: u32::try_from(std::mem::size_of::<FILE_ID_DESCRIPTOR>()).map_err(std::io::Error::other)?,
            Type: FileIdType,
            Anonymous: FILE_ID_DESCRIPTOR_0 { FileId: file_ref },
        };
        // SAFETY: the hint handle is open, `id` outlives the call, and the null pointer is the optional attributes.
        let h = unsafe {
            OpenFileById(
                root.as_raw_handle(),
                &raw const id,
                GENERIC_READ | FILE_WRITE_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                0,
            )
        };
        if h == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: a handle just opened, owned by nothing else; the file closes it when dropped.
        let file = unsafe { std::fs::File::from_raw_handle(h) };
        let keep = FILETIME { dwLowDateTime: u32::MAX, dwHighDateTime: u32::MAX };
        // SAFETY: the handle is open with FILE_WRITE_ATTRIBUTES; `keep` outlives the call; the nulls leave those times.
        if unsafe { SetFileTime(file.as_raw_handle(), std::ptr::null(), &raw const keep, std::ptr::null()) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(file)
    }

    /// The root folder of the volume `letter` names (`E:`), opened as the hint `OpenFileById` takes.
    fn open_root(letter: &str) -> Result<OwnedHandle> {
        let root: Vec<u16> = format!("{}\\", letter.trim_end_matches('\\')).encode_utf16().chain([0]).collect();
        // SAFETY: `root` is NUL-terminated and outlives the call; the null pointers are optional arguments.
        let h = unsafe {
            CreateFileW(
                root.as_ptr(),
                FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                std::ptr::null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error().into());
        }
        // SAFETY: a handle just opened, owned by nothing else.
        Ok(unsafe { OwnedHandle::from_raw_handle(h) })
    }

    /// The first cluster of the file whose reference is `file_ref`, opened by its ID for its attributes only: `None`
    /// when it can't be opened or has no cluster (resident data), -1 when its first extent is sparse.
    fn first_cluster(root: &OwnedHandle, file_ref: i64) -> Option<i64> {
        let id = FILE_ID_DESCRIPTOR {
            dwSize: u32::try_from(std::mem::size_of::<FILE_ID_DESCRIPTOR>()).ok()?,
            Type: FileIdType,
            Anonymous: FILE_ID_DESCRIPTOR_0 { FileId: file_ref },
        };
        // SAFETY: the hint handle is open, `id` outlives the call, and the null pointer is the optional attributes.
        let h = unsafe {
            OpenFileById(
                root.as_raw_handle(),
                &raw const id,
                FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                0,
            )
        };
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        // SAFETY: a handle just opened, owned by nothing else; it closes when dropped.
        let file = unsafe { OwnedHandle::from_raw_handle(h) };
        let start = 0i64;
        // The answer: the extent count (padded to 8 bytes), the starting VCN, then (next VCN, LCN) pairs.
        let mut out = [0i64; 8];
        let mut got = 0u32;
        let size = u32::try_from(std::mem::size_of_val(&out)).ok()?;
        // SAFETY: the handle is open; the input is 8 bytes and the output `size` bytes, both outliving the call.
        let ok = unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                FSCTL_GET_RETRIEVAL_POINTERS,
                (&raw const start).cast(),
                8,
                out.as_mut_ptr().cast(),
                size,
                &raw mut got,
                std::ptr::null_mut(),
            )
        };
        const ERROR_MORE_DATA: i32 = 234;
        if ok == 0 && std::io::Error::last_os_error().raw_os_error() != Some(ERROR_MORE_DATA) {
            return None;
        }
        let extents = out.first().copied()? & 0xFFFF_FFFF;
        if extents == 0 {
            return None;
        }
        out.get(3).copied()
    }
}
