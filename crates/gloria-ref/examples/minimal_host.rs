//! A minimal host program. docs/embedding.md quotes this file.
//!
//! The program loads the login page of a network from a network in memory, types into the form, submits it, and
//! prints the display items. A real host draws the items and reads its sockets.
//!
//! `cargo run -p gloria-ref --example minimal_host`

use gloria::dom::DomTree;
use gloria::geom::Rect;
use gloria::host::{Clock, FixedText, ManualClock, ScriptedNetwork, ScriptedResponse};
use gloria::navigate::PageEvent;
use gloria::net::cookie::CookieJar;
use gloria::page::{Dialogs, Hosts, InputEvent, Key, Modifiers, Page, TouchPhase, Viewport};
use gloria::paint::{DisplayItem, DisplayList};
use gloria_ref::OsEntropy;

const LOGIN: &str = r#"<!DOCTYPE html>
<title>Sign in</title>
<style>body { margin: 8px; font: 16px sans-serif } input, button { display: block; margin-top: 8px }</style>
<h1>Guest network</h1>
<form method="post" action="/login">
  <input name="user" type="email" placeholder="Email" required>
  <input name="code" type="password" placeholder="Access code" required>
  <button>Connect</button>
</form>
<script>console.log("the login page runs scripts");</script>"#;

const WELCOME: &str = "<!DOCTYPE html><title>Connected</title><p>You are connected.</p>";

// [dialogs]
/// The dialogs of `alert`, `confirm`, and `prompt`. Each function returns when the user closed the dialog.
struct PrintDialogs;

impl Dialogs for PrintDialogs {
    fn alert(&mut self, message: &str) {
        println!("alert: {message}");
    }
    fn confirm(&mut self, message: &str) -> bool {
        println!("confirm: {message}");
        true
    }
    fn prompt(&mut self, message: &str, default: &str) -> Option<String> {
        println!("prompt: {message}");
        Some(default.to_string())
    }
}
// [dialogs]

// [paint]
/// Paint: the host walks the display list. This host prints each item. A real host draws it.
/// All coordinates are CSS pixels in the viewport. A real host multiplies them by the device pixel ratio.
fn paint(list: &DisplayList, page: &Page) {
    println!("  background {:?}", list.background);
    for item in &list.items {
        match item {
            DisplayItem::Rect { rect, color, .. } => println!("  rect {} {color:?}", at(rect)),
            DisplayItem::Border { rect, widths, .. } => println!("  border {} top width {}", at(rect), widths.top),
            DisplayItem::Gradient { rect, gradient, .. } => println!("  gradient {} {} stops", at(rect), gradient.stops.len()),
            DisplayItem::Shadow { rect, blur, .. } => println!("  shadow {} blur {blur}", at(rect)),
            DisplayItem::Text { origin, text, size, .. } => println!("  text ({}, {}) {size}px {text:?}", origin.x, origin.y),
            DisplayItem::Line { from, to, .. } => println!("  line ({}, {}) to ({}, {})", from.x, from.y, to.x, to.y),
            DisplayItem::Image { rect, image, .. } => {
                // `Page::image` gives the pixels: 8-bit RGBA, not premultiplied.
                let size = page.image(*image).map(|i| (i.width, i.height));
                println!("  image {} pixels {size:?}", at(rect));
            }
            DisplayItem::PushClip { rect, .. } => println!("  push clip {}", at(rect)),
            DisplayItem::PopClip => println!("  pop clip"),
            DisplayItem::PushTransform { matrix } => println!("  push transform {matrix:?}"),
            DisplayItem::PopTransform => println!("  pop transform"),
            // A host that cannot draw a projection uses its affine map as a transform.
            DisplayItem::PushProjection { affine, .. } => println!("  push transform {affine:?}"),
            DisplayItem::PopProjection => println!("  pop transform"),
            DisplayItem::PushOpacity { opacity, .. } => println!("  push opacity {opacity}"),
            DisplayItem::PopOpacity => println!("  pop opacity"),
            // The enum is `#[non_exhaustive]`: a host ignores an item that it does not know.
            _ => {}
        }
    }
}

fn at(rect: &Rect) -> String {
    format!("({}, {}, {}x{})", rect.x, rect.y, rect.width, rect.height)
}
// [paint]

// [events]
/// Reads the events of the page. Returns true if a document is complete: then a host of a network login
/// runs its connectivity probe again.
fn read_events(page: &mut Page) -> bool {
    let mut finished = false;
    for event in page.take_events() {
        match event {
            PageEvent::LoadFinished { url } => {
                println!("event: the load of {url} is complete");
                finished = true;
            }
            PageEvent::TextInputChanged => match page.text_input_state() {
                Some(state) => println!("event: show the keyboard for {:?}, the Enter key is {:?}", state.kind, state.enter_key_hint),
                None => println!("event: hide the keyboard"),
            },
            other => println!("event: {other:?}"),
        }
    }
    for line in page.take_log() {
        println!("console {:?}: {}", line.level, line.text);
    }
    finished
}
// [events]

// [pump]
/// One turn of the loop of the host: `pump`, then the events, then the picture.
/// A real host calls this function after each input event, after each event of its network, and at the time
/// of `Pump::next_timer`. Between the calls it sleeps.
fn turn(page: &mut Page) -> bool {
    let pump = page.pump();
    read_events(page);
    if pump.needs_paint {
        // The display list changed. This host paints only at the end of `main`.
        page.take_dirty();
    }
    // This network answers in `start`. Thus the host pumps again while a request is open.
    pump.loading || pump.needs_paint
}

fn settle(page: &mut Page) {
    while turn(page) {}
}
// [pump]

/// The middle of the control with this name, in the viewport. A real host has the place of the touch instead.
fn middle_of(page: &Page, name: &str) -> (f32, f32) {
    let dom = page.dom();
    let node = dom.descendants(dom.document()).into_iter().find(|n| dom.attr(*n, "name") == Some(name)).expect("a control with the name");
    let rect = dom.layout_rect(node).expect("the control has a box");
    let scroll = page.scroll_offset();
    (rect.x + rect.width / 2.0 - scroll.x, rect.y + rect.height / 2.0 - scroll.y)
}

// [input]
fn tap(page: &mut Page, (x, y): (f32, f32)) {
    // The number names the finger until it leaves the screen. The page makes the `click`.
    page.handle_event(InputEvent::Touch { id: 0, x, y, phase: TouchPhase::Start });
    page.handle_event(InputEvent::Touch { id: 0, x, y, phase: TouchPhase::End });
    settle(page);
}

fn type_text(page: &mut Page, text: &str) {
    // The on-screen keyboard sends committed text. It does not send `KeyDown` for a character.
    page.handle_event(InputEvent::Text(text.to_string()));
    settle(page);
}

fn press(page: &mut Page, key: Key) {
    page.handle_event(InputEvent::KeyDown { key: key.clone(), modifiers: Modifiers::default() });
    page.handle_event(InputEvent::KeyUp { key, modifiers: Modifiers::default() });
    settle(page);
}
// [input]

fn main() {
    // [create]
    // The host interfaces. `ScriptedNetwork` and `ManualClock` are clones of one shared state: the host keeps one
    // clone and gives the other one to the page.
    let network = ScriptedNetwork::new();
    network.respond("GET", "http://portal.test/login", ScriptedResponse::html(LOGIN));
    network.respond("POST", "http://portal.test/login", ScriptedResponse::redirect(303, "/welcome").header("Set-Cookie", "session=abc; Path=/; Max-Age=3600"));
    network.respond("GET", "http://portal.test/welcome", ScriptedResponse::html(WELCOME));
    let clock = ManualClock::new();
    let entropy = OsEntropy::new().expect("the system gives random bytes");
    let hosts = Hosts::new(Box::new(FixedText::new()), Box::new(network.clone()), Box::new(clock.clone()), Box::new(entropy));
    let mut page = Page::new(hosts, Viewport { width: 320.0, height: 240.0, device_pixel_ratio: 1.0 });
    // The locale data and the time zone data of the engine. Without them `Intl` has only the root locale.
    page.set_engine_setup(gloria_ref::engine_setup());
    // The device has a touch screen that sees five fingers. A host without a touch screen does not call this.
    page.set_touch_points(5);
    page.set_dialogs(Box::new(PrintDialogs));
    // The cookies that the host saved in its last run.
    page.set_cookies(CookieJar::deserialize(""));
    // [create]

    page.navigate("http://portal.test/login");
    settle(&mut page);
    println!("title: {}", page.title());

    let place = middle_of(&page, "user");
    tap(&mut page, place);
    type_text(&mut page, "li@example.com");
    press(&mut page, Key::Tab);
    type_text(&mut page, "secret12");
    // The Enter key of the keyboard submits the form.
    press(&mut page, Key::Enter);

    println!("url: {}", page.url());
    println!("title: {}", page.title());
    for request in network.requests() {
        println!("request: {} {} ({} bytes)", request.method, request.url, request.body.len());
    }
    // [cookies]
    // The host saves this text. `false`: the session cookies are not in the text.
    let saved = page.cookies().serialize(false);
    println!("cookies to save: {} line(s)", saved.lines().count());
    // [cookies]
    println!("unix time of the clock: {}", clock.unix_time());
    println!("display list:");
    paint(page.display_list(), &page);
}
