//! Checks the import's gathered reads against the whole file: for each JPEG and PNG under a folder, the analysis the
//! import makes of the bytes it reads (`pg_container::jpeg_import_bytes`, `png_import_bytes`) is the analysis it makes
//! of the whole file. Run it with `cargo run --release -p pg-import --example gather_check -- <folder> [every] [jpeg|png]`
//! (every nth file of the folder, of one format or both); it exits with an error when any analysis differs.

#![expect(clippy::print_stdout, clippy::print_stderr, reason = "an example prints its results")]

use std::path::{Path, PathBuf};

use pg_analysis::analyze::Analyzer;
use pg_model::analysis::{Analysis, Media};
use pg_model::format::Format;
use pg_model::media::Ext;
use pg_model::turns::Turns;

/// The probe's result: any error, its words kept as text (a probe has no caller that matches on its errors).
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

macro_rules! ensure {
    ($cond:expr, $($arg:tt)*) => {
        if !($cond) {
            return Err(format!($($arg)*).into());
        }
    };
}

/// The facts an analysis stores, as text (an analysis has no `Debug`): what the catalog would keep of it, or the error.
fn facts(result: &pg_analysis::Result<Analysis>) -> String {
    match result {
        Err(e) => format!("error: {e:#}"),
        Ok(a) => {
            let media = match &a.media {
                Media::Image(image) => format!("image {:?} rating {:?}", image.format, image.file_rating),
                _ => "not an image".to_string(),
            };
            format!(
                "version {} orientation {:?} {}x{} frames {} taken {:?} {media}",
                a.version, a.orientation, a.width, a.height, a.frames, a.taken
            )
        }
    }
}

/// The format a file's name says it is, by its last extension (`Ext`: JPEG's three names, PNG's one, in any case).
fn format_of(path: &Path) -> Option<Format> {
    path.file_name().and_then(|name| name.to_str()).and_then(Ext::of_name).and_then(Ext::format)
}

fn collect(dir: &Path, formats: &[Format], out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect(&path, formats, out)?;
        } else if format_of(&path).is_some_and(|format| formats.contains(&format)) {
            out.push(path);
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let root = std::env::args().nth(1).ok_or("the folder to check")?;
    let every: usize = pg_testkit::inputs::argument("every", std::env::args().nth(2).as_deref())?.unwrap_or(1).max(1);
    let formats: &[Format] = match std::env::args().nth(3).as_deref() {
        Some("jpeg") => &[Format::Jpeg],
        Some("png") => &[Format::Png],
        None => &[Format::Jpeg, Format::Png],
        Some(other) => return Err(format!("{other}: the format is jpeg or png, or none for both").into()),
    };
    let mut files = Vec::new();
    collect(Path::new(&root), formats, &mut files)?;
    files.sort();
    let files: Vec<PathBuf> = files.into_iter().step_by(every).collect();
    let mut analyzer = Analyzer::new()?;
    let (mut gathered, mut whole, mut mismatched, mut failing) = (0usize, 0usize, 0usize, 0usize);
    let started = std::time::Instant::now();
    for path in &files {
        let all = std::fs::read(path)?;
        let from_whole = analyzer.analyze(&all, Turns::NONE);
        // Every file counts here, whether it is read whole below or gathered.
        if from_whole.is_err() {
            failing += 1;
        }
        let mut file = std::fs::File::open(path)?;
        let read = if format_of(path) == Some(Format::Png) {
            pg_container::png_import_bytes(&mut file)?
        } else {
            pg_container::jpeg_import_bytes(&mut file)?
        };
        let Some(bytes) = read else {
            whole += 1;
            continue;
        };
        gathered += 1;
        let from_gathered = analyzer.analyze(&bytes, Turns::NONE);
        let (a, b) = (facts(&from_whole), facts(&from_gathered));
        if a != b {
            mismatched += 1;
            if mismatched <= 5 {
                eprintln!("MISMATCH {}\n  whole:    {a}\n  gathered: {b}", path.display());
            }
        }
    }
    println!(
        "{} files in {:.1} s: {gathered} gathered, {whole} read whole, {mismatched} with a different analysis, {failing} that fail whole",
        files.len(),
        started.elapsed().as_secs_f64()
    );
    ensure!(mismatched == 0, "{mismatched} files differ between the whole file and the gathered bytes");
    Ok(())
}
