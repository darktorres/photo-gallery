//! A file of fixed-size pages, read and written by page number with positional I/O. A page never written reads as zeros, so an
//! index that is not yet set needs no setup. The file has no cursor, so reads and writes need no `&mut`.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

use pg_platform::file::{read_at, write_at};

use crate::error::{Error, Result};
use crate::record::widen;

/// A file of `page_size`-byte pages. The file is the caller's (inside its spill folder), and it stays until that folder goes.
#[derive(Debug)]
pub struct PagedFile {
    file: File,
    page_size: usize,
    pages: u64,
}

impl PagedFile {
    /// A new paged file at `path` (which must not exist) with `page_size`-byte pages. A page size of zero is refused.
    pub fn create(path: &Path, page_size: usize) -> Result<PagedFile> {
        if page_size == 0 {
            return Err(Error::Io(io::Error::new(io::ErrorKind::InvalidInput, "a page size of zero")));
        }
        let file = OpenOptions::new().read(true).write(true).create_new(true).open(path)?;
        Ok(PagedFile { file, page_size, pages: 0 })
    }

    /// The size of each page, in bytes.
    pub fn page_size(&self) -> usize {
        self.page_size
    }

    /// One past the last page written: a page at or past it has never been written.
    pub fn pages(&self) -> u64 {
        self.pages
    }

    /// Reads page `page` into `buf`, which is exactly one page long. A page never written reads as zeros.
    pub fn read_page(&self, page: u64, buf: &mut [u8]) -> Result<()> {
        self.check_len(buf.len())?;
        if page >= self.pages {
            buf.fill(0);
            return Ok(());
        }
        read_at(&self.file, buf, self.offset(page)?)?;
        Ok(())
    }

    /// Writes page `page` from `bytes`, which is exactly one page long.
    pub fn write_page(&mut self, page: u64, bytes: &[u8]) -> Result<()> {
        self.check_len(bytes.len())?;
        write_at(&self.file, bytes, self.offset(page)?)?;
        self.pages = self.pages.max(page.saturating_add(1));
        Ok(())
    }

    /// The byte offset of page `page`.
    fn offset(&self, page: u64) -> Result<u64> {
        page.checked_mul(widen(self.page_size)).ok_or(Error::Corrupt { what: "a page past the file's range" })
    }

    /// `len` must be one page: a shorter or longer buffer is the caller's mistake, refused as an invalid input.
    fn check_len(&self, len: usize) -> Result<()> {
        if len == self.page_size {
            Ok(())
        } else {
            Err(Error::Io(io::Error::new(io::ErrorKind::InvalidInput, "the buffer is not one page long")))
        }
    }
}
