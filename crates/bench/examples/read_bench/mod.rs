//! The read benches' shared parts (`jpeg_read_bench`, `png_read_bench`): a file whose reads are counted, its open (with the
//! read hint `FLAGS` names), the folder walk, the threaded run over the files, and the result line. Each bench keeps its
//! own strategies.

#![expect(clippy::print_stdout, clippy::print_stderr, reason = "a benchmark prints its results")]

pub(crate) mod counted;
pub(crate) mod report;
pub(crate) mod run;
pub(crate) mod walk;
