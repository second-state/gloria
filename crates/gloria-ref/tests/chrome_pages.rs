//! Pages whose scripts write lines about the layout and the styles. `tests/chrome/NAME.txt` has the lines of Chrome 159,
//! and `tests/chrome/chrome.py` writes them. A page that waits for frames needs real time in Chrome and the steps of the
//! clock here: `anchor-2.txt` and `metrics.txt` come from Chrome without a virtual time. Headless Chrome does not load lazily:
//! `lazy.txt` comes from a window of Chromium 156 (a viewport of 610 by 967 pixels; the page does not depend on it).
//!
//! The text has the font "Gloria Blocks": `A` and `B` are 1 em wide, a space is 0.5 em wide, and a line is 1 em high.

use gloria::host::{Clock, ManualClock, Network, NetworkEvent, Request, RequestId, TestEntropy};
use gloria::page::{Hosts, Page, Viewport};
use gloria_ref::{load_page, CosmicText, FileNetwork, SharedText};
use std::path::{Path, PathBuf};

/// The pages that need an HTTP URL: they change the URL of the document, or they use a feature of a secure context.
/// `HTTP` of `chrome.py` has the same names.
const HTTP: &[&str] = &["cookie-store", "lazy", "navigation", "reporting", "trusted-types"];

/// The files of this crate under `http://localhost/`.
struct Files {
    files: FileNetwork,
    dir: String,
}

impl Network for Files {
    fn start(&mut self, id: RequestId, mut request: Request) {
        request.url = request.url.replace("http://localhost/", &self.dir);
        self.files.start(id, request);
    }

    fn cancel(&mut self, id: RequestId) {
        self.files.cancel(id);
    }

    fn poll(&mut self) -> Option<(RequestId, NetworkEvent)> {
        let (id, mut event) = self.files.poll()?;
        if let NetworkEvent::Response { url, .. } = &mut event {
            *url = url.replace(&self.dir, "http://localhost/");
        }
        Some((id, event))
    }
}

/// The steps of a manual clock, with the time of day of the system: `Date` reads that one too.
struct Steps(ManualClock);

impl Clock for Steps {
    fn now(&self) -> f64 {
        self.0.now()
    }
}

fn lines_of(path: &Path) -> String {
    let text = SharedText::new(CosmicText::new());
    let clock = ManualClock::new();
    let dir = format!("file://{}/", env!("CARGO_MANIFEST_DIR"));
    let name = path.file_name().unwrap().to_string_lossy();
    let http = HTTP.contains(&name.trim_end_matches(".html"));
    let url = if http { format!("http://localhost/tests/chrome/{name}") } else { format!("file://{}", path.display()) };
    let network: Box<dyn Network> = if http { Box::new(Files { files: FileNetwork::new(), dir }) } else { Box::new(FileNetwork::new()) };
    let hosts = Hosts::new(Box::new(text.clone()), network, Box::new(Steps(clock.clone())), Box::new(TestEntropy::new()));
    let mut page = Page::new(hosts, Viewport { width: 800.0, height: 600.0, device_pixel_ratio: 1.0 });
    load_page(&mut page, &std::fs::read_to_string(path).unwrap(), &url);
    // The frames of a page that waits for them, or the tasks of its promises.
    for _ in 0..2000 {
        if page.eval("document.getElementById('out') ? 'yes' : ''").is_ok_and(|v| v == "yes") {
            break;
        }
        clock.advance(20.0);
        page.pump();
        page.display_list();
    }
    page.check_incremental().unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    page.eval("document.getElementById('out').textContent").unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// True if the words are equal. The engines round the used sizes in different ways.
fn same(a: &str, b: &str) -> bool {
    let words = |s: &str| -> Vec<String> { s.split([',', ' ']).map(str::to_string).collect() };
    let (a, b) = (words(a), words(b));
    let near = |a: &f64, b: &f64| (a - b).abs() <= 0.15;
    a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| a == b || a.parse().ok().zip(b.parse().ok()).is_some_and(|(a, b)| near(&a, &b)))
}

#[test]
fn the_pages_write_the_lines_of_chrome() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/chrome");
    let mut pages: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "html")).collect();
    pages.sort();
    let mut bad = Vec::new();
    for path in pages {
        let expected = std::fs::read_to_string(path.with_extension("txt")).unwrap();
        let got = lines_of(&path);
        let (expected, got): (Vec<&str>, Vec<&str>) = (expected.trim_ascii_end().split('\n').collect(), got.trim_ascii_end().split('\n').collect());
        let name = path.file_name().unwrap().to_string_lossy();
        if expected.len() != got.len() {
            bad.push(format!("{name}: {} lines, not {}", got.len(), expected.len()));
        }
        bad.extend(expected.iter().zip(&got).filter(|(a, b)| !same(a, b)).map(|(a, b)| format!("{name}\n  Chrome {a}\n  Gloria {b}")));
    }
    assert!(bad.is_empty(), "{} lines differ:\n{}", bad.len(), bad.join("\n"));
}
