//! Measures the image decoder: `cargo run --release -p gloria --example image_time -- FILE [RUNS]`.
//!
//! The example decodes the file RUNS times (default: 20) and prints the time of the fastest run.
//! With RUNS = 0 it reads the file and decodes nothing: the peak memory of that run (`/usr/bin/time -l`) is the
//! base for the peak memory of a run that decodes one time.

use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("the path of an image file");
    let runs: u32 = args.next().map_or(20, |n| n.parse().expect("a number of runs"));
    let data = std::fs::read(&path).expect("the file");
    let mut best = f64::MAX;
    let mut size = (0, 0);
    for _ in 0..runs {
        let start = Instant::now();
        let image = gloria::image::decode(&data).expect("an image that the engine decodes");
        best = best.min(start.elapsed().as_secs_f64() * 1000.0);
        size = (image.width, image.height);
    }
    println!("{path}: {} bytes, {} by {} pixels, {best:.2} ms", data.len(), size.0, size.1);
}
