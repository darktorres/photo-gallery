//! Instruction counts (callgrind, through gungraun) of each decoder on each input, full size and at the scale
//! `analyze` asks for. Linux only, like the app's benches; the inputs are in `PG_JPEG_INPUTS` (default
//! /root/jpeg-inputs), named as below. Setup (reading the file, creating the decoders) isn't measured.

#[cfg(target_os = "linux")]
mod linux {
    use std::hint::black_box;

    use gungraun::prelude::*;
    use jpeg_decoders::{Dec, Decoders, Mode, Rgb};

    // PG_JPEG_INPUTS, set by linux.py; the container's default if it isn't.
    const DIR: &str = match option_env!("PG_JPEG_INPUTS") {
        Some(d) => d,
        None => "/root/jpeg-inputs",
    };
    // The inputs' names, in order: the one list (eval/jpeg-decoders/inputs.txt), which linux.py and table.py read too.
    const INPUTS: &str = include_str!("../inputs.txt");
    /// The names in `text`: one per line.
    const fn count_names(text: &str) -> usize {
        let bytes = text.as_bytes();
        let mut count = 0;
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] != b'\n' && (i == 0 || bytes[i - 1] == b'\n') {
                count += 1;
            }
            i += 1;
        }
        count
    }
    /// The bench's index list (`args` below) names every input: this fails to compile when inputs.txt's count changes.
    const _: () = assert!(count_names(INPUTS) == 7, "inputs.txt names seven inputs; the bench's index list must match");

    pub fn load(i: usize) -> (Vec<u8>, Decoders) {
        let name = INPUTS.lines().nth(i).expect("an index from the bench's list names an input");
        let path = format!("{DIR}/{name}.jpg");
        (std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}")), Decoders::new().unwrap())
    }

    /// The output, and the input and decoders handed back: returning them moves their drop out of the measured call.
    pub type Out = (Rgb, Vec<u8>, Decoders);

    fn run(dec: Dec, mode: Mode, (bytes, mut decoders): (Vec<u8>, Decoders)) -> Out {
        let rgb = black_box(decoders.decode(dec, mode, black_box(&bytes)).unwrap());
        (rgb, bytes, decoders)
    }

    macro_rules! bench {
        ($name:ident, $dec:expr, $mode:expr) => {
            #[library_benchmark]
            #[benches::file(args = [0, 1, 2, 3, 4, 5, 6], setup = load)]
            pub fn $name(input: (Vec<u8>, Decoders)) -> Out {
                run($dec, $mode, input)
            }
        };
    }

    bench!(full_turbo, Dec::Turbo, Mode::Full);
    bench!(full_turbo_fast, Dec::TurboFast, Mode::Full);
    bench!(full_zune, Dec::Zune, Mode::Full);
    bench!(full_jpeg_decoder, Dec::JpegDecoder, Mode::Full);
    bench!(full_ffmpeg, Dec::Ffmpeg, Mode::Full);
    bench!(full_vips, Dec::Vips, Mode::Full);
    bench!(analyze_turbo, Dec::Turbo, Mode::Analyze);
    bench!(analyze_turbo_fast, Dec::TurboFast, Mode::Analyze);
    bench!(analyze_jpeg_decoder, Dec::JpegDecoder, Mode::Analyze);
    bench!(analyze_ffmpeg, Dec::Ffmpeg, Mode::Analyze);
    bench!(analyze_vips, Dec::Vips, Mode::Analyze);

    library_benchmark_group!(
        name = decoders,
        benchmarks = [
            full_turbo,
            full_turbo_fast,
            full_zune,
            full_jpeg_decoder,
            full_ffmpeg,
            full_vips,
            analyze_turbo,
            analyze_turbo_fast,
            analyze_jpeg_decoder,
            analyze_ffmpeg,
            analyze_vips
        ]
    );
}

#[cfg(target_os = "linux")]
use linux::decoders;

#[cfg(target_os = "linux")]
gungraun::main!(library_benchmark_groups = decoders);

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("the callgrind benches run on Linux only (`just perf` runs them in the container)");
}
