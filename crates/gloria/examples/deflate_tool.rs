//! Runs the DEFLATE compressor and decompressor of the page on files.
//!
//! `deflate_tool compress FORMAT < data > stream` and `deflate_tool decompress FORMAT < stream > data` are for a
//! comparison with a reference tool. `FORMAT` is `raw`, `zlib`, or `gzip`.
//! `deflate_tool time FILE` prints the size of the gzip stream of a file and the speed in the two directions
//! (docs/performance.md has the numbers).

use gloria::deflate::{compress, decompress, Compressor, Decompressor, Format, Pull};
use std::io::{Read, Write};
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let format = |name: &str| match name {
        "raw" => Format::Raw,
        "zlib" => Format::Zlib,
        "gzip" => Format::Gzip,
        _ => panic!("the format is raw, zlib, or gzip"),
    };
    let stdin = || {
        let mut data = Vec::new();
        std::io::stdin().read_to_end(&mut data).expect("the input");
        data
    };
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["compress", f] => std::io::stdout().write_all(&compress(format(f), &stdin())).expect("the output"),
        ["decompress", f] => match decompress(format(f), &stdin(), usize::MAX) {
            Ok(data) => std::io::stdout().write_all(&data).expect("the output"),
            Err(e) => {
                eprintln!("error: {e}");
                std::process::exit(1);
            }
        },
        ["time", file] => {
            let data = std::fs::read(file).expect("the file");
            let mega = data.len() as f64 / (1 << 20) as f64;
            let runs = 20;
            let mut packed = Vec::new();
            let start = Instant::now();
            for _ in 0..runs {
                packed.clear();
                // Parts of 64 KiB, as a stream of a page gives them.
                let mut c = Compressor::new(Format::Gzip);
                for part in data.chunks(65536) {
                    c.write(part, &mut packed);
                }
                c.finish(&mut packed);
            }
            let compress_time = start.elapsed().as_secs_f64() / runs as f64;
            let mut out = Vec::new();
            let start = Instant::now();
            for _ in 0..runs {
                out.clear();
                let mut d = Decompressor::new(Format::Gzip);
                for part in packed.chunks(65536) {
                    d.push(part);
                    while d.pull(&mut out, 65536, 65536).expect("a valid stream") == Pull::More {}
                }
                d.finish().expect("a complete stream");
            }
            let decompress_time = start.elapsed().as_secs_f64() / runs as f64;
            assert_eq!(out, data);
            println!("{} bytes, gzip {} bytes ({:.2} %)", data.len(), packed.len(), packed.len() as f64 * 100.0 / data.len() as f64);
            println!("compress {:.1} MiB/s, decompress {:.1} MiB/s", mega / compress_time, mega / decompress_time);
        }
        _ => eprintln!("usage: deflate_tool compress|decompress raw|zlib|gzip < input > output, or deflate_tool time FILE"),
    }
}
