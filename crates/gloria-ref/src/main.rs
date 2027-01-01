//! The development command of the reference backend: it paints one page to a PNG file.
//!
//! `cargo run -p gloria-ref -- page.html --width 480 --height 800 --scale 2 --out page.png`
//!
//! `--do` runs input steps before the picture (see `script.rs`):
//!
//! `cargo run -p gloria-ref -- page.html --do "click 120,300; type hello; key Tab; shot a.png; wait 600; shot b.png"`
//!
//! `--replay DIR` loads a page that `scripts/save-page.py` saved. The page has its original URL, and the command
//! does not use the network. `--settle MS` moves the clock from timer to timer for MS milliseconds after the load.
//! `--time-limit S` stops the load and the timers after S seconds of real time. `--events` prints a record of the
//! load for `scripts/acceptance.py`: one line for each fact, with a tab between the fields.
//! `--heap-limit MIB` sets the heap limit of the page and of each worker, in MiB (`Page::set_heap_limit`).
//! `--layout-limit MIB` sets the layout limit of the page, in MiB (`Page::set_layout_limit`).
//! `--image-limit MIB` sets the limit of the images of the page, in MiB (`Page::set_image_limit`).
//! `--dark` states that the user prefers a dark color scheme (`Page::set_color_scheme`).
//! `--touch` states a touch screen with 5 fingers (`Page::set_touch_points`): the page has `ontouchstart`, and the
//! media feature `pointer` is `coarse`. The page reads `<meta name=viewport>` only with it. The steps `tap`, `swipe`, and
//! `longpress` work with it and without it. The zoom of `pinch` and `doubletap` needs it.
//! `--wide` gives a page without a viewport tag a layout width of 980 pixels (`Page::set_wide_fallback`). It needs `--touch`.
//! `--downloads DIR` writes the files that the page gives to the host (`PageEvent::Download`) into a directory. A file
//! that needs a request is not written: the command prints its name and its URL.
//! `--cache` gives the page an HTTP cache in memory (`Page::set_http_cache`). Without it, each load is a request.
//!
//! `cargo run -p gloria-ref -- --replay acceptance-pages/NAME --settle 3000 --events --out page.png`

use gloria::download::Download;
use gloria::host::{Clock, Entropy, ManualClock, Network};
use gloria::navigate::PageEvent;
use gloria::page::{ColorScheme, Hosts, LogLevel, Page, Viewport};
use gloria_ref::{render_page, run_script, save_png, CosmicText, FileNetwork, ReplayClock, ReplayLog, ReplayNetwork, SharedText};
use std::time::Instant;
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: gloria-ref (PAGE.html | --replay DIR) [--settle MS] [--time-limit S] [--heap-limit MIB] [--layout-limit MIB] [--image-limit MIB] [--downloads DIR] [--cache] [--touch] [--wide] [--dark] [--events] [--width N] [--height N] [--scale N] [--out FILE.png] [--dump] [--shown] [--full] [--log] [--do STEPS] [--eval SCRIPT] [--font FILE]...";

fn main() -> ExitCode {
    let mut input = None;
    let mut out = None;
    let mut steps = None;
    let mut eval = None;
    let (mut width, mut height, mut scale) = (480.0f32, 800.0f32, 1.0f32);
    // `--log` prints the console log of the page after the steps.
    let (mut dump, mut shown, mut full, mut log) = (false, false, false, false);
    let mut fonts: Vec<String> = Vec::new();
    let mut replay = None;
    let mut cache = false;
    let mut downloads = None;
    let (mut touch, mut wide, mut dark) = (false, false, false);
    let (mut settle_ms, mut time_limit, mut events) = (0.0f32, 0.0f32, false);
    let mut heap_limit = None;
    let mut layout_limit = None;
    let mut image_limit = None;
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
            "--settle" => match number("--settle") {
                Some(v) => settle_ms = v,
                None => return ExitCode::FAILURE,
            },
            "--time-limit" => match number("--time-limit") {
                Some(v) => time_limit = v,
                None => return ExitCode::FAILURE,
            },
            "--heap-limit" => match number("--heap-limit") {
                Some(v) => heap_limit = Some((v as usize) << 20),
                None => return ExitCode::FAILURE,
            },
            "--layout-limit" => match number("--layout-limit") {
                Some(v) => layout_limit = Some((v as usize) << 20),
                None => return ExitCode::FAILURE,
            },
            "--image-limit" => match number("--image-limit") {
                Some(v) => image_limit = Some((v as usize) << 20),
                None => return ExitCode::FAILURE,
            },
            "--replay" => replay = args.next(),
            "--events" => events = true,
            "--downloads" => downloads = args.next(),
            "--cache" => cache = true,
            "--touch" => touch = true,
            "--wide" => wide = true,
            "--dark" => dark = true,
            "--out" => out = args.next(),
            "--do" => steps = args.next(),
            "--log" => log = true,
            // `--eval` runs a script after the load and the steps, and it prints the result.
            "--eval" => eval = args.next(),
            // With `--font`, the command loads only these font files and not the fonts of the system.
            "--font" => fonts.extend(args.next()),
            "--dump" => dump = true,
            "--shown" => shown = true,
            "--full" => full = true,
            _ if arg.starts_with("--") => {
                eprintln!("{USAGE}");
                return ExitCode::FAILURE;
            }
            _ => input = Some(arg),
        }
    }
    let mut replay_log = None;
    let mut replay_time = None;
    let (url, network): (String, Box<dyn Network>) = match (replay, input) {
        (Some(dir), None) => match ReplayNetwork::open(Path::new(&dir)) {
            Ok(network) => {
                replay_log = Some(network.log());
                replay_time = Some(network.time());
                (network.page_url().to_string(), Box::new(network))
            }
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::FAILURE;
            }
        },
        // The page loads the file through the network, so that links and forms of the page have a URL to start from.
        (None, Some(input)) => match std::fs::canonicalize(&input) {
            Ok(path) => (file_url(&path.to_string_lossy()), Box::new(FileNetwork::new())),
            Err(error) => {
                eprintln!("{input}: {error}");
                return ExitCode::FAILURE;
            }
        },
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::FAILURE;
        }
    };

    // The clock moves only with the `wait` step and with `--settle`, so that two runs give the same pictures.
    let clock = ManualClock::new();
    let text = SharedText::new(if fonts.is_empty() { CosmicText::new() } else { CosmicText::from_files(&fonts) });
    // A replay gives the same random bytes and the same time in each run, so that a script makes the same URLs.
    let entropy: Box<dyn Entropy> = match replay_time {
        Some(_) => Box::new(gloria_ref::TestEntropy::new()),
        None => Box::new(gloria_ref::OsEntropy::new().expect("the system gives random bytes")),
    };
    let hosts = Hosts::new(Box::new(text.clone()), network, Box::new(clock.clone()), entropy);
    let mut page = Page::new(hosts, Viewport { width, height, device_pixel_ratio: scale });
    if let Some(bytes) = heap_limit {
        page.set_heap_limit(bytes);
        page.set_worker_heap_limit(bytes);
    }
    if let Some(bytes) = layout_limit {
        page.set_layout_limit(bytes);
    }
    if let Some(bytes) = image_limit {
        page.set_image_limit(bytes);
    }
    if dark {
        page.set_color_scheme(ColorScheme::Dark);
    }
    page.set_wide_fallback(wide);
    page.set_media_host(Box::new(gloria_ref::media::RawMedia::new(Box::new(clock.clone()))));
    if touch {
        page.set_touch_points(5);
    }
    if cache {
        page.set_http_cache(Some(gloria::net::cache::HttpCache::new()));
    }
    let mut setup = gloria_ref::engine_setup();
    let engine_clock = clock.clone();
    page.set_engine_setup(Box::new(move |engine| {
        setup(engine);
        if let Some(time) = replay_time {
            engine.set_clock(Box::new(ReplayClock::new(time, engine_clock.clone())));
        }
    }));
    let mut record = Record { events, start: Instant::now(), limit: time_limit, log: replay_log, loaded: false, stopped: false, pumps: 0, clock_end: 0.0, downloads };
    page.navigate(&url);
    record.load(&mut page, &clock, f64::from(settle_ms));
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
    if let Some(code) = eval {
        match page.eval(&code) {
            Ok(v) => println!("{v}"),
            Err(e) => println!("error: {e}"),
        }
        page.pump();
    }
    record.drain(&mut page);
    record.end(&mut page);
    if log {
        for line in gloria_ref::log_lines(&mut page) {
            println!("{line}");
        }
    }
    if dump {
        print!("{}", page.dump_layout());
    }
    if shown {
        println!("{}", page.shown_html(1 << 20).html);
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

/// The record of a load that `--events` prints.
struct Record {
    events: bool,
    start: Instant,
    /// The limit of real time in seconds. 0 means no limit.
    limit: f32,
    log: Option<ReplayLog>,
    loaded: bool,
    stopped: bool,
    /// The number of calls of `Page::pump` in the load, and the time of the clock of the page at its end.
    pumps: u32,
    clock_end: f64,
    /// The directory of `--downloads`.
    downloads: Option<String>,
}

impl Record {
    fn over_limit(&self) -> bool {
        self.limit > 0.0 && self.start.elapsed().as_secs_f32() > self.limit
    }

    /// Pumps the page until no request is open, then moves the clock from timer to timer for `settle_ms`.
    fn load(&mut self, page: &mut Page, clock: &ManualClock, settle_ms: f64) {
        let end = settle_ms;
        let mut quiet = 0;
        // A page can start a request or a timer in each pump. The number of pumps has a limit, so that the
        // command ends without `--time-limit` also.
        for _ in 0..100_000 {
            if self.over_limit() {
                self.stopped = true;
                break;
            }
            let pump = page.pump();
            self.pumps += 1;
            self.clock_end = clock.now();
            self.drain(page);
            if pump.loading || pump.needs_paint {
                quiet = 0;
                // A saved page answers a request at once. A page that asks again after each answer (a long
                // poll) thus loads without an end, and a page can change its content in each pump. After the
                // load event, each pump with an open request is 1 ms of the settle time, and each other pump
                // with a change is one frame of 16 ms.
                if self.loaded {
                    if clock.now() >= end {
                        break;
                    }
                    clock.advance(if pump.loading { 1.0 } else { 16.0 });
                }
                continue;
            }
            let now = clock.now();
            match pump.next_timer {
                Some(due) if due <= end => clock.advance((due - now).max(1.0)),
                _ => {
                    // Two pumps without work: the page is stable.
                    quiet += 1;
                    if quiet == 2 {
                        break;
                    }
                }
            }
        }
    }

    /// Prints the events and the console log that the page has now.
    fn drain(&mut self, page: &mut Page) {
        for event in page.take_events() {
            if let PageEvent::LoadFinished { .. } = event {
                if !self.loaded {
                    self.loaded = true;
                    self.line(&["loaded", &self.start.elapsed().as_millis().to_string()]);
                }
            }
            match event {
                PageEvent::ScriptError { message, url, line, column, .. } => {
                    let number = |n: Option<u32>| n.map_or(String::new(), |n| n.to_string());
                    self.line(&["script-error", &message, &url, &number(line), &number(column)]);
                }
                PageEvent::UnsupportedEncoding { url, encoding } => self.line(&["unsupported-encoding", &url, &encoding]),
                PageEvent::UnsupportedContent { url, content_type } => self.line(&["unsupported-content", &url, &content_type]),
                PageEvent::Download(file) => {
                    self.line(&["download", &file.url, &file.file_name, &file.mime_type, &file.length.map_or(String::new(), |n| n.to_string())]);
                    self.save(&file);
                }
                PageEvent::DownloadBlocked { url, reason } => self.line(&["download-blocked", &url, &reason]),
                PageEvent::PrintRequested { origin } => self.line(&["print", &origin]),
                PageEvent::LoadFailed { url, error } => self.line(&["load-failed", &url, &error]),
                PageEvent::ContextMenu(m) => {
                    let place = format!("{},{}", m.x, m.y);
                    self.line(&["context-menu", &place, &m.link_url.unwrap_or_default(), &m.image_url.unwrap_or_default(), &m.selected_text]);
                }
                PageEvent::NavigationStarted { url } => self.line(&["navigation", &url]),
                PageEvent::OpenUrlRequest { url } => self.line(&["open-url", &url]),
                PageEvent::FrameBlocked { url, reason } => self.line(&["frame-blocked", &url, &reason]),
                PageEvent::OutOfMemory { url } => self.line(&["out-of-memory", &url]),
                PageEvent::ImageOutOfMemory { url } => self.line(&["image-out-of-memory", &url]),
                PageEvent::FromCache { url, validated } => self.line(&["from-cache", &url, if validated { "validated" } else { "stored" }]),
                _ => {}
            }
        }
        if !self.events {
            return;
        }
        for entry in page.take_log() {
            if matches!(entry.level, LogLevel::Warn | LogLevel::Error) {
                let pos = entry.pos.map_or(String::new(), |p| format!("{}:{}:{}", p.file, p.line, p.column));
                self.line(&["console", &format!("{:?}", entry.level), &entry.text, &pos]);
            }
        }
        if let Some(log) = &self.log {
            for (method, url) in log.take_missing() {
                self.line(&["missing", &method, &url]);
            }
        }
    }

    /// Writes a file into the directory of `--downloads`. A file with the name stays as it is.
    fn save(&self, file: &Download) {
        let Some(dir) = &self.downloads else { return };
        let path = Path::new(dir).join(&file.file_name);
        let Some(data) = &file.data else { return println!("download: {} needs the request {}", file.file_name, file.url) };
        let written = std::fs::File::create_new(&path).and_then(|mut f| std::io::Write::write_all(&mut f, data.bytes()));
        match written {
            Ok(()) => println!("download: {} ({} bytes)", path.display(), data.bytes().len()),
            Err(error) => eprintln!("{}: {error}", path.display()),
        }
    }

    fn end(&self, page: &mut Page) {
        // The bytes of the heap of the documents: now, and the largest value. Then the same for the workers.
        let heap = page.heap_memory();
        self.line(&["heap", &heap.bytes.to_string(), &heap.peak.to_string(), &heap.worker_bytes.to_string(), &heap.worker_peak.to_string()]);
        // The bytes of the results of the layout of the documents: now, and the largest value.
        let (layout, layout_peak) = page.layout_memory();
        self.line(&["layout", &layout.to_string(), &layout_peak.to_string()]);
        // The same for the images.
        let (images, images_peak) = page.image_memory();
        self.line(&["images", &images.to_string(), &images_peak.to_string()]);
        let size = page.content_size();
        self.line(&["content-size", &size.width.to_string(), &size.height.to_string()]);
        self.line(&["title", page.title()]);
        self.line(&["url", page.url()]);
        if self.stopped {
            self.line(&["time-limit"]);
        }
        self.line(&["pumps", &self.pumps.to_string(), &self.clock_end.to_string()]);
        // The largest numbers of bytes of the messages that waited, and of the Blob objects with the `blob:` URLs.
        let (messages, blobs) = page.memory_peaks();
        self.line(&["memory", &messages.to_string(), &blobs.to_string()]);
        if page.is_loading() {
            self.line(&["still-loading"]);
        }
        self.line(&["end", &self.start.elapsed().as_millis().to_string()]);
    }

    /// Prints one line of the record. A tab, a line break, and a backslash in a field get a backslash before them.
    fn line(&self, fields: &[&str]) {
        if !self.events {
            return;
        }
        let escaped: Vec<String> = fields.iter().map(|f| f.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r")).collect();
        println!("@{}", escaped.join("\t"));
    }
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
