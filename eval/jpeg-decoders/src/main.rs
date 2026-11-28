//! `jpeg-decoders time [--secs S] FILE...`: median wall time per decode, one thread, every decoder and mode.
//! `jpeg-decoders compare FILE...`: each decoder's output against libjpeg-turbo's (as the app decodes).
//! `jpeg-decoders repeat N DECODER MODE FILE`: N decodes, nothing else, for whole-process callgrind runs. The
//! difference between two N is the cost of a decode on every thread, which gungraun's per-thread collection
//! misses for decoders that work in their own threads (libvips, jpeg-decoder).

use std::hint::black_box;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use jpeg_decoders::{Dec, Decoders, Mode, denom, dimensions};

fn main() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        bail!("usage: jpeg-decoders time [--secs S] FILE... | compare FILE... | repeat N DECODER MODE FILE");
    }
    let cmd = args.remove(0);
    if cmd == "repeat" {
        return repeat(&args);
    }
    let mut secs = 1.0;
    if args.first().map(String::as_str) == Some("--secs") {
        secs = args.get(1).context("--secs wants a number")?.parse()?;
        args.drain(..2);
    }
    // try_from keeps a negative, NaN or infinite --secs an error instead of a panic.
    let budget = Duration::try_from_secs_f64(secs).context("--secs wants a finite, non-negative number")?;
    let files: Vec<(String, Vec<u8>)> = args
        .iter()
        .map(|p| {
            let name = Path::new(p).file_stem().unwrap_or_default().to_string_lossy().into_owned();
            Ok((name, std::fs::read(p).with_context(|| p.clone())?))
        })
        .collect::<Result<_>>()?;
    let mut decoders = Decoders::new()?;
    match cmd.as_str() {
        "time" => time(&mut decoders, &files, budget),
        "compare" => compare(&mut decoders, &files),
        _ => bail!("unknown command {cmd}"),
    }
}

fn repeat(args: &[String]) -> Result<()> {
    let [n, dec, mode, file] = args else { bail!("usage: repeat N DECODER MODE FILE") };
    let n: usize = n.parse()?;
    let dec = Dec::ALL.into_iter().find(|d| d.name() == dec.as_str()).with_context(|| format!("no decoder {dec}"))?;
    let mode = [Mode::Full, Mode::Analyze].into_iter().find(|m| m.name() == mode.as_str()).context("mode")?;
    let bytes = std::fs::read(file).with_context(|| file.clone())?;
    let mut decoders = Decoders::new()?;
    for _ in 0..n {
        black_box(decoders.decode(dec, mode, black_box(&bytes))?);
    }
    Ok(())
}

fn header(files: &[(String, Vec<u8>)], name: &str, bytes: &[u8], mode: Mode) -> Result<String> {
    let width = files.iter().map(|f| f.0.len()).max().unwrap_or(0);
    let (w, h) = dimensions(bytes)?;
    let d = denom(mode, w, h);
    Ok(format!("{name:width$}  {:>5.1} MP  {:<13} 1/{d}", (w * h) as f64 / 1e6, mode.name()))
}

fn time(decoders: &mut Decoders, files: &[(String, Vec<u8>)], budget: Duration) -> Result<()> {
    print!("{:>width$}", "", width = files.iter().map(|f| f.0.len()).max().unwrap_or(0) + 30);
    for dec in Dec::ALL {
        print!(" {:>19}", dec.name());
    }
    println!("   (median ms per decode)");
    for mode in [Mode::Full, Mode::Analyze] {
        for (name, bytes) in files {
            print!("{}", header(files, name, bytes, mode)?);
            let mut errors = Vec::new();
            for dec in Dec::ALL {
                if mode != Mode::Full && !dec.scales() {
                    print!(" {:>19}", "—");
                    continue;
                }
                // A decoder that fails on this file shows "error" in its cell; the run goes on, as the C++ harness does.
                match median_ms(decoders, dec, mode, bytes, budget) {
                    Ok(ms) => print!(" {ms:>19.2}"),
                    Err(e) => {
                        print!(" {:>19}", "error");
                        errors.push(format!("{}: {e:#}", dec.name()));
                    }
                }
            }
            println!();
            for error in errors {
                println!("    {error}");
            }
        }
    }
    Ok(())
}

/// The median wall time of one decode of `bytes` in milliseconds, over at least five decodes and `budget` of them.
fn median_ms(decoders: &mut Decoders, dec: Dec, mode: Mode, bytes: &[u8], budget: Duration) -> Result<f64> {
    for _ in 0..2 {
        black_box(decoders.decode(dec, mode, bytes)?);
    }
    let mut samples = Vec::new();
    let start = Instant::now();
    while samples.len() < 5 || start.elapsed() < budget {
        let t = Instant::now();
        black_box(decoders.decode(dec, mode, black_box(bytes))?);
        samples.push(t.elapsed().as_secs_f64() * 1e3);
    }
    samples.sort_by(f64::total_cmp);
    Ok(samples[samples.len() / 2])
}

fn compare(decoders: &mut Decoders, files: &[(String, Vec<u8>)]) -> Result<()> {
    println!("Against libjpeg-turbo (the app's decode): mean |difference| per channel value, the largest, and PSNR.");
    for mode in [Mode::Full, Mode::Analyze] {
        for (name, bytes) in files {
            print!("{}", header(files, name, bytes, mode)?);
            // The reference is libjpeg-turbo as the app decodes it; a file it cannot decode is skipped with its reason.
            let reference = match decoders.decode(Dec::Turbo, mode, bytes) {
                Ok(reference) => reference,
                Err(e) => {
                    println!("  skipped: the reference (libjpeg-turbo) failed: {e:#}");
                    continue;
                }
            };
            for dec in Dec::ALL.into_iter().filter(|&d| d != Dec::Turbo) {
                if mode != Mode::Full && !dec.scales() {
                    print!("  {}: —", dec.name());
                    continue;
                }
                let out = match decoders.decode(dec, mode, bytes) {
                    Ok(out) => out,
                    Err(e) => {
                        print!("  {}: error: {e:#}", dec.name());
                        continue;
                    }
                };
                if (out.width, out.height) != (reference.width, reference.height) {
                    print!(
                        "  {}: {}x{} vs {}x{}",
                        dec.name(),
                        out.width,
                        out.height,
                        reference.width,
                        reference.height
                    );
                    continue;
                }
                let (mut sum, mut max, mut sq) = (0u64, 0u8, 0u64);
                for (a, b) in out.pixels.iter().zip(&reference.pixels) {
                    let d = a.abs_diff(*b);
                    sum += d as u64;
                    sq += (d as u64) * (d as u64);
                    max = max.max(d);
                }
                let n = out.pixels.len() as f64;
                let psnr = if sq == 0 { f64::INFINITY } else { 10.0 * (255.0f64.powi(2) / (sq as f64 / n)).log10() };
                print!("  {}: {:.3} / {max} / {psnr:.1} dB", dec.name(), sum as f64 / n);
            }
            println!();
        }
    }
    Ok(())
}
