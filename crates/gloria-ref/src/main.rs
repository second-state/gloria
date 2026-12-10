//! The development command of the reference backend: it paints one page to a PNG file.
//!
//! `cargo run -p gloria-ref -- page.html --width 480 --height 800 --scale 2 --out page.png`
//!
//! `--do` runs input steps before the picture (see `script.rs`):
//!
//! `cargo run -p gloria-ref -- page.html --do "click 120,300; type hello; key Tab; shot a.png; wait 600; shot b.png"`

use gloria::host::ManualClock;
use gloria::page::{Hosts, Page, Viewport};
use gloria_ref::{render_page, run_script, save_png, settle, CosmicText, FileNetwork, SharedText};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: gloria-ref PAGE.html [--width N] [--height N] [--scale N] [--out FILE.png] [--dump] [--full] [--log] [--do STEPS] [--font FILE]...";

fn main() -> ExitCode {
    let mut input = None;
    let mut out = None;
    let mut steps = None;
    let (mut width, mut height, mut scale) = (480.0f32, 800.0f32, 1.0f32);
    // `--log` prints the console log of the page after the steps.
    let (mut dump, mut full, mut log) = (false, false, false);
    let mut fonts: Vec<String> = Vec::new();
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
            "--do" => steps = args.next(),
            "--log" => log = true,
            // With `--font`, the command loads only these font files and not the fonts of the system.
            "--font" => fonts.extend(args.next()),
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
    // The page loads the file through the network, so that links and forms of the page have a URL to start from.
    let url = match std::fs::canonicalize(&input) {
        Ok(path) => file_url(&path.to_string_lossy()),
        Err(error) => {
            eprintln!("{input}: {error}");
            return ExitCode::FAILURE;
        }
    };

    // The clock moves only with the `wait` step, so that two runs give the same pictures.
    let clock = ManualClock::new();
    let text = SharedText::new(if fonts.is_empty() { CosmicText::new() } else { CosmicText::from_files(&fonts) });
    let hosts = Hosts::new(Box::new(text.clone()), Box::new(FileNetwork::new()), Box::new(clock.clone()), Box::new(gloria_ref::OsEntropy::new().expect("the system gives random bytes")));
    let mut page = Page::new(hosts, Viewport { width, height, device_pixel_ratio: scale });
    page.set_engine_setup(gloria_ref::engine_setup());
    page.navigate(&url);
    settle(&mut page);
    if full {
        let content = page.content_size();
        page.set_viewport(Viewport { width, height: content.height.max(height), device_pixel_ratio: scale });
        page.pump();
    }
    if let Some(steps) = steps {
        if let Err(error) = run_script(&mut page, &text, &clock, &steps) {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    }
    if log {
        for line in gloria_ref::log_lines(&mut page) {
            println!("{line}");
        }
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

/// The `file:` URL of an absolute path.
fn file_url(path: &str) -> String {
    let mut url = String::from("file://");
    for c in path.chars() {
        match c {
            '%' | '#' | '?' | ' ' => url.push_str(&format!("%{:02X}", c as u32)),
            '\\' => url.push('/'),
            _ => url.push(c),
        }
    }
    url
}
