//! Per-stage timing of the import analysis on one thread: `cargo run --release --example stage_times -- <folder> [n]`.

#![expect(clippy::print_stdout, reason = "an example prints its timings")]

use pg_model::turns::Turns;
use std::time::{Duration, Instant};

use pg_analysis::analyze::{self, Analyzer};
use pg_analysis::pdq;
use pg_codec::decode::{Decoder, MinSize, Request};
use pg_codec::pixels::Rgb;
use pg_codec::resize::Resizer;
use pg_metadata::{Meta, MetaScratch};
use pg_model::analysis::{DECODE_MIN_LONG, DECODE_MIN_SHORT, PDQ_SIDE};
use pg_model::format::Format;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let n: usize = args.get(2).map_or(Ok(300), |s| s.parse())?;
    let mut files: Vec<_> = std::fs::read_dir(args.get(1).ok_or("usage: stage_times <folder> [n]")?)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    files.truncate(n);
    let bytes: Vec<Vec<u8>> = files.iter().map(std::fs::read).collect::<Result<_, _>>()?;
    // Each stage with its own kept buffers, as a worker's: the metadata read, the decode, the fitted copy, the hasher,
    // and the whole analysis's.
    let mut dec = Decoder::new()?;
    let (mut image, mut spare, mut fitted) = (Rgb::default(), Vec::new(), Rgb::default());
    let mut resizer = Resizer::new();
    let mut hasher = pdq::Hasher::default();
    let mut analyzer = Analyzer::new()?;
    let mut meta_scratch = MetaScratch::default();
    let mut t = [Duration::ZERO; 7];
    // What the timed stages produce, printed at the end: the decodes that took the full-size path, and the XOR of
    // every stage's output (so no stage is optimised away).
    let mut fallbacks = 0usize;
    let mut hash_sum = 0u8;
    for b in &bytes {
        let s = Instant::now();
        let file_hash = pg_model::analysis::FileHash::of(b);
        t[0] += s.elapsed();
        hash_sum ^= file_hash.0.iter().fold(0u8, |acc, &x| acc ^ x);
        let format = Format::sniff(b).ok_or("a file is not an image")?;
        let s = Instant::now();
        let meta = Meta::read(b, format, &mut meta_scratch);
        t[1] += s.elapsed();
        let s = Instant::now();
        let min = MinSize::Sides(DECODE_MIN_LONG, DECODE_MIN_SHORT);
        let request = Request { format, exif: meta.orientation, min, turns: Turns::NONE };
        let info = dec.decode_into(b, request, &mut image, &mut spare)?;
        fallbacks += usize::from(info.jpeg_fallback);
        t[2] += s.elapsed();
        let s = Instant::now();
        hash_sum ^= analyze::pixel_hash(&image)?.iter().fold(0u8, |acc, &x| acc ^ x);
        t[3] += s.elapsed();
        let s = Instant::now();
        let img = if resizer.fit_within(&image, PDQ_SIDE, &mut fitted)? { &fitted } else { &image };
        t[4] += s.elapsed();
        let s = Instant::now();
        let dihedral = hasher.hash_rgb_dihedral(&img.pixels, img.width, img.height);
        t[5] += s.elapsed();
        hash_sum ^= dihedral.quality;
        let s = Instant::now();
        let analysis = analyzer.analyze(b, Turns::NONE)?;
        t[6] += s.elapsed();
        hash_sum ^= analysis.width.to_le_bytes().iter().fold(0u8, |acc, &x| acc ^ x);
    }
    for (name, d) in ["blake3", "metadata", "decode", "pixel hash", "pdq resize", "pdq", "analyze total"].iter().zip(t)
    {
        println!("{name:>14}: {:.2} ms", d.as_secs_f64() * 1e3 / pg_model::num::count(bytes.len()));
    }
    println!("fallback decodes: {fallbacks} of {}", bytes.len());
    println!("checksum of the stages' outputs: {hash_sum:02x}");
    Ok(())
}
