//! Measures the speed of the Brotli decompressor on one stream.
//!
//!   cargo run --release -p gloria --example brotli_time -- file.br [the file that the stream must give]
//!
//! The program decodes the stream some times and prints the best time in megabytes of output for each second.

use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next() else {
        eprintln!("usage: brotli_time file.br [expected output]");
        std::process::exit(2);
    };
    let stream = std::fs::read(&path).expect("the stream");
    let out = match gloria::brotli::decompress(&stream, 1 << 30) {
        Ok(out) => out,
        Err(error) => {
            eprintln!("{path}: {error}");
            std::process::exit(1);
        }
    };
    if let Some(expected) = args.next() {
        let expected = std::fs::read(expected).expect("the expected output");
        if out != expected {
            let at = out.iter().zip(&expected).position(|(a, b)| a != b).unwrap_or(out.len().min(expected.len()));
            eprintln!("{path}: the output is not the expected output; the first difference is at byte {at}");
            std::process::exit(1);
        }
    }
    let mut best = f64::MAX;
    for _ in 0..20 {
        let start = Instant::now();
        let again = gloria::brotli::decompress(&stream, 1 << 30).expect("the second run");
        best = best.min(start.elapsed().as_secs_f64());
        assert_eq!(again.len(), out.len());
    }
    let megabytes = out.len() as f64 / 1e6;
    println!("{} bytes in, {} bytes out, {:.2} ms, {:.0} MB/s", stream.len(), out.len(), best * 1e3, megabytes / best);
}
