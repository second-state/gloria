//! Flex and grid layout compared with Chrome. `flex_grid_cases.txt` has the HTML of each case and the rectangles that
//! Chrome 159 gives to its elements. `flex_grid.py` writes the rectangles.
//!
//! The text has the font "Gloria Blocks": `A` is 10 pixels wide, a space is 5 pixels wide, and a line is 10 pixels
//! high. Thus the sizes of the text are the same in the two engines.

use gloria::host::{StdClock, TestEntropy};
use gloria::page::{Hosts, Page, Viewport};
use gloria_ref::{load_page, CosmicText, FileNetwork, SharedText};

const STYLE: &str = "@font-face{font-family:blocks;src:url(blocks.ttf)}\
body{margin:0;font:10px/10px blocks;width:800px}\
.case{width:400px;height:300px;position:relative;overflow:hidden}\
.case,.case *{scrollbar-width:none}";
const IMAGE: &str = "data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20width='WW'%20height='HH'%3E%3C/svg%3E";
const MEASURE: &str = "[...document.querySelectorAll('.case')].map((c) => {
    const b = c.getBoundingClientRect(), r = (v) => Math.round(v * 10) / 10;
    return [...c.querySelectorAll('*')].map((e) => {
        const q = e.getBoundingClientRect();
        return [r(q.x - b.x), r(q.y - b.y), r(q.width), r(q.height)].join(',');
    }).join(' ');
}).join('|')";

/// Puts the URL of an image in the place of each `IMGwxh`.
fn expand(case: &str) -> String {
    let mut parts = case.split("IMG");
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let end = part.find('"').unwrap();
        let (w, h) = part[..end].split_once('x').unwrap();
        out.push_str(&IMAGE.replace("WW", w).replace("HH", h));
        out.push_str(&part[end..]);
    }
    out
}

#[test]
fn the_boxes_have_the_rectangles_of_chrome() {
    let lines: Vec<&str> = include_str!("flex_grid_cases.txt").lines().collect();
    let cases: Vec<(&str, &str)> = lines.chunks(2).map(|c| (c[0], c[1].strip_prefix("= ").unwrap_or_default())).collect();
    assert!(cases.len() > 250, "{}", cases.len());
    let body: String = cases.iter().map(|(case, _)| format!("<div class=case>{}</div>", expand(case))).collect();
    let text = SharedText::new(CosmicText::new());
    let hosts = Hosts::new(Box::new(text.clone()), Box::new(FileNetwork::new()), Box::new(StdClock::new()), Box::new(TestEntropy::new()));
    let mut page = Page::new(hosts, Viewport { width: 800.0, height: 600.0, device_pixel_ratio: 1.0 });
    let base = format!("file://{}/pages/flex_grid.html", env!("CARGO_MANIFEST_DIR"));
    load_page(&mut page, &format!("<!doctype html><style>{STYLE}</style>{body}"), &base);
    let result = page.eval(MEASURE).unwrap();
    let numbers = |s: &str| -> Vec<f64> { s.split([',', ' ']).filter_map(|v| v.parse().ok()).collect() };
    let mut bad = Vec::new();
    for ((case, expected), got) in cases.iter().zip(result.split('|')) {
        let (a, b) = (numbers(expected), numbers(got));
        // The engines round the used sizes in different ways.
        if a.len() != b.len() || a.iter().zip(&b).any(|(a, b)| (a - b).abs() > 0.6) {
            bad.push(format!("{case}\n  Chrome {expected}\n  Gloria {got}"));
        }
    }
    assert!(bad.is_empty(), "{} of {} cases differ:\n{}", bad.len(), cases.len(), bad.join("\n"));
}
