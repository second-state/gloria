//! The development command of the reference backend: it paints one page to a PNG file.
//!
//! `cargo run -p gloria-ref -- page.html --width 480 --height 800 --scale 2 --out page.png`

use gloria::host::StdClock;
use gloria::page::{Hosts, Page, Viewport};
use gloria_ref::{load_page, render_page, save_png, CosmicText, FileNetwork, SharedText};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: gloria-ref PAGE.html [--width N] [--height N] [--scale N] [--out FILE.png] [--dump] [--full]";

fn main() -> ExitCode {
    let mut input = None;
    let mut out = None;
    let (mut width, mut height, mut scale) = (480.0f32, 800.0f32, 1.0f32);
    let (mut dump, mut full) = (false, false);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut number = |name: &str| -> Option<f32> {
            let v = args.next().and_then(|v| v.parse::<f32>().ok()).filter(|v| *v > 0.0);
            if v.is_none() {
                eprintln!("{name} needs a number that is more than 0");
            }
            v
        };
        match arg.as_str() {
            "--width" => match number("--width") {
                Some(v) => width = v,
                None => return ExitCode::FAILURE,
            },
            "--height" => match number("--height") {
                Some(v) => height = v,
                None => return ExitCode::FAILURE,
            },
            "--scale" => match number("--scale") {
                Some(v) => scale = v,
                None => return ExitCode::FAILURE,
            },
            "--out" => out = args.next(),
            "--dump" => dump = true,
            "--full" => full = true,
            _ if arg.starts_with("--") => {
                eprintln!("{USAGE}");
                return ExitCode::FAILURE;
            }
            _ => input = Some(arg),
        }
    }
    let Some(input) = input else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    let html = match std::fs::read(&input) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) => {
            eprintln!("{input}: {error}");
            return ExitCode::FAILURE;
        }
    };

    let text = SharedText::new(CosmicText::new());
    let hosts = Hosts { text: Box::new(text.clone()), network: Box::new(FileNetwork::new()), clock: Box::new(StdClock::new()) };
    let mut page = Page::new(hosts, Viewport { width, height, device_pixel_ratio: scale });
    load_page(&mut page, &html, &input);
    if full {
        let content = page.content_size();
        page.set_viewport(Viewport { width, height: content.height.max(height), device_pixel_ratio: scale });
        page.pump();
    }
    if dump {
        print!("{}", page.dump_layout());
    }
    if let Some(out) = out {
        let pixmap = render_page(&page, &text);
        if let Err(error) = save_png(&pixmap, Path::new(&out)) {
            eprintln!("{out}: {error}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}
