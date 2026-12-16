//! Measures the time of an update of a page after a small change.
//!
//! `cargo run --release -p gloria-ref --example update_time`
//!
//! The program loads each page of `crates/gloria-ref/pages` that the list below names, and one generated page with
//! 5000 elements and 500 style rules. For each page it prints three mean times in microseconds:
//!
//! - `full`: style, layout, and the display list of the full document. Each round changes the width of the viewport
//!   by one pixel.
//! - `hover`: the pointer moves from one element to another element, and the page updates.
//! - `class`: a script sets the `class` attribute of one element, and the page updates.
//!
//! The generated page has two class changes: one changes only a color, and one changes a padding.
//! The Text interface is `FixedText` and the clock does not move, so that the work is the same in each round.

use gloria::dom::DomTree;
use gloria::host::{FixedText, ManualClock};
use gloria::page::{Hosts, InputEvent, Page, Viewport};
use gloria_ref::{load_page, FileNetwork};
use std::fmt::Write;
use std::time::Instant;

const PAGES: &[&str] = &["article.html", "chinese.html", "login.html", "grid.html", "features.html", "paint.html", "spinner.html"];
const WIDTH: f32 = 480.0;
const HEIGHT: f32 = 800.0;

/// The mean time of one round in microseconds. The rounds stop after `max` rounds or after half a second.
fn mean(max: u32, mut round: impl FnMut(u32)) -> f64 {
    // Two rounds before the measurement: the page reaches the state that the rounds repeat.
    round(0);
    round(1);
    let start = Instant::now();
    let mut rounds = 0;
    while rounds < max && (rounds < 10 || start.elapsed().as_millis() < 500) {
        round(rounds);
        rounds += 1;
    }
    start.elapsed().as_secs_f64() * 1e6 / rounds as f64
}

fn viewport(width: f32) -> Viewport {
    Viewport { width, height: HEIGHT, device_pixel_ratio: 1.0 }
}

fn new_page(html: &str, base: &str) -> Page {
    let hosts = Hosts::new(Box::new(FixedText::new()), Box::new(FileNetwork::new()), Box::new(ManualClock::new()), Box::new(gloria::host::TestEntropy::new()));
    let mut page = Page::new(hosts, viewport(WIDTH));
    load_page(&mut page, html, base);
    page
}

/// The middle of the box of the element with an id, in the viewport.
fn middle(page: &Page, id: &str) -> (f32, f32) {
    let dom = page.dom();
    let node = dom.descendants(dom.document()).into_iter().find(|n| dom.attr(*n, "id") == Some(id)).expect("the id");
    let r = dom.layout_rect(node).expect("the box");
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

/// Two points of the viewport that are in different elements.
fn two_points(page: &Page) -> ((f32, f32), (f32, f32)) {
    let mut points = Vec::new();
    for y in (40..HEIGHT as u32).step_by(60) {
        for x in (40..WIDTH as u32).step_by(80) {
            points.push((x as f32, y as f32));
        }
    }
    let first = points[0];
    let hit = |p: (f32, f32)| page.hit_test(p.0, p.1);
    let second = points.iter().rev().copied().find(|p| hit(*p) != hit(first)).unwrap_or(first);
    (first, second)
}

fn full(page: &mut Page) -> f64 {
    let t = mean(200, |round| {
        page.set_viewport(viewport(WIDTH + 1.0 - (round % 2) as f32));
        page.pump();
        page.display_list();
    });
    page.set_viewport(viewport(WIDTH));
    page.pump();
    page.display_list();
    t
}

fn hover(page: &mut Page, a: (f32, f32), b: (f32, f32)) -> f64 {
    mean(2000, |round| {
        let (x, y) = if round % 2 == 0 { a } else { b };
        page.handle_event(InputEvent::PointerMove { x, y });
        page.pump();
        page.display_list();
    })
}

/// `setup` is a script that puts the element into `window.t`. Each round sets its class to `on` or to `off`.
fn class(page: &mut Page, setup: &str, on: &str, off: &str) -> f64 {
    page.eval(setup).expect("the setup script");
    let scripts = [format!("t.setAttribute('class', {on})"), format!("t.setAttribute('class', {off})")];
    mean(2000, |round| {
        page.eval(&scripts[(round % 2) as usize]).expect("the class script");
        page.pump();
        page.display_list();
    })
}

/// A page with 50 sections. Each section has a list of 10 items, and each item has 9 elements.
/// The 500 rules use ids, classes, element names, descendant and child combinators, `:hover`, and `:nth-child`.
fn generated() -> String {
    let mut css = String::new();
    let _ = writeln!(css, "body {{ margin: 0; font: 12px/16px sans-serif; }}");
    let _ = writeln!(css, ".sec {{ margin: 4px; padding: 2px; border: 1px solid #ccc; }}");
    let _ = writeln!(css, "ul.list {{ margin: 0; padding: 0; list-style: none; }}");
    let _ = writeln!(css, "li.item {{ padding: 1px 4px; }}");
    let _ = writeln!(css, "li.item:hover {{ background: #eef; }}");
    let _ = writeln!(css, "li.item:hover a.link {{ color: #c00; }}");
    let _ = writeln!(css, "a.link:hover {{ text-decoration: underline; }}");
    let _ = writeln!(css, ".sec > h2:hover {{ color: #06c; }}");
    let _ = writeln!(css, "li.item:nth-child(odd) {{ background: #f8f8f8; }}");
    let _ = writeln!(css, "li.item:nth-child(5n) span.tag {{ font-weight: bold; }}");
    let _ = writeln!(css, ".sec:nth-child(3n+1) > h2 {{ color: #333; }}");
    let _ = writeln!(css, ".hl {{ background: #ff0; color: #00f; }}");
    let _ = writeln!(css, "li.wide {{ padding: 6px; }}");
    let mut rules = 13;
    let mut k = 0;
    while rules < 500 {
        let color = format!("#{:03x}", (k * 37) % 4096);
        match k % 8 {
            0 => { let _ = writeln!(css, ".c{} {{ color: {color}; }}", k % 300); }
            1 => { let _ = writeln!(css, "#sec{} > h2 {{ border-bottom: 1px solid {color}; }}", k % 50); }
            2 => { let _ = writeln!(css, ".s{} .item .tag {{ background: {color}; }}", k % 10); }
            3 => { let _ = writeln!(css, "div.sec ul > li.c{} span {{ padding-left: {}px; }}", k % 300, k % 3); }
            4 => { let _ = writeln!(css, "span.t{} {{ margin-right: {}px; }}", k % 40, k % 4); }
            5 => { let _ = writeln!(css, "#sec{} li em {{ font-style: normal; color: {color}; }}", k % 50); }
            6 => { let _ = writeln!(css, "ul.list > li > a.c{} {{ color: {color}; }}", k % 300); }
            _ => { let _ = writeln!(css, "section b, .s{} i.n{} {{ letter-spacing: 0; }}", k % 10, k % 7); }
        }
        rules += 1;
        k += 1;
    }
    let mut html = format!("<!DOCTYPE html><html><head><title>Generated</title><style>{css}</style></head><body><div class=\"page\">");
    let mut n = 0;
    for s in 0..50 {
        let _ = write!(html, "<div class=\"sec s{}\" id=\"sec{s}\"><h2 class=\"c{}\">Section {s}</h2><ul class=\"list\">", s % 10, s % 300);
        for i in 0..10 {
            n += 1;
            let id = match (s, i) {
                (0, 1) => " id=\"h1\"",
                (0, 6) => " id=\"h2\"",
                (25, 4) => " id=\"mid\"",
                _ => "",
            };
            let _ = write!(html, "<li class=\"item c{}\"{id}><a class=\"link c{}\" href=\"#\">Item {n}</a> ", n % 300, (n * 7) % 300);
            let _ = write!(html, "<span class=\"tag t{}\">tag</span> <span class=\"t{}\"><em>em</em> <b>b</b> <i class=\"n{}\">i</i></span> ", n % 40, (n + 3) % 40, n % 7);
            let _ = write!(html, "<span class=\"c{}\">text <em>more</em></span> <small>end</small></li>", (n * 11) % 300);
        }
        html.push_str("</ul></div>");
    }
    html.push_str("</div></body></html>");
    html
}

fn main() {
    println!("{:<16} {:>10} {:>10} {:>10} {:>12}", "page", "full", "hover", "class", "class (pad)");
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/pages/");
    for name in PAGES {
        let path = format!("{dir}{name}");
        let html = std::fs::read_to_string(&path).expect("the page");
        let mut page = new_page(&html, &path);
        let t_full = full(&mut page);
        let (a, b) = two_points(&page);
        let t_hover = hover(&mut page, a, b);
        // The first element of the body that has a class loses the class and gets it back.
        let setup = "var t = document.querySelector('body [class]') || document.body; var c = t.getAttribute('class') || 'x'";
        let t_class = class(&mut page, setup, "''", "c");
        println!("{name:<16} {t_full:>10.0} {t_hover:>10.0} {t_class:>10.0} {:>12}", "");
    }
    let mut page = new_page(&generated(), "generated.html");
    let elements = page.dom().descendants(page.dom().document()).into_iter().filter(|n| page.dom().is_element(*n)).count();
    let t_full = full(&mut page);
    let (a, b) = (middle(&page, "h1"), middle(&page, "h2"));
    let t_hover = hover(&mut page, a, b);
    let setup = "var t = document.getElementById('mid'); var c = t.getAttribute('class')";
    let t_color = class(&mut page, setup, "c + ' hl'", "c");
    let t_pad = class(&mut page, setup, "c + ' wide'", "c");
    println!("{:<16} {t_full:>10.0} {t_hover:>10.0} {t_color:>10.0} {t_pad:>12.0}", "generated");
    println!("The generated page has {elements} elements. The times are in microseconds.");
}
