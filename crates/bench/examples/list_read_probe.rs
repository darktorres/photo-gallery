//! Where the time of the grid's list read goes, and what reading pages instead takes, on a real catalog. The modes are in
//! the docs of `list_read_probe/list.rs`. Windows only: it reads the catalog file's pages past the system's cache.
//!
//! `cargo run --release -p pg-bench --example list_read_probe -- <catalog.sqlite> <mode> [places] [rows] [seed] [scratch]`.

#[cfg(not(windows))]
#[expect(clippy::print_stderr, reason = "off Windows the example only says where to run it")]
fn main() {
    eprintln!("list_read_probe reads past Windows' file cache: run it on Windows");
}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    list::run()
}

#[cfg(windows)]
#[path = "list_read_probe/list.rs"]
mod list;
