//! The harness of the interaction tests: a page with `FixedText`, a `ScriptedNetwork`, and a `ManualClock`.
//!
//! With `FixedText` a character is 0.5 em wide. The tests use a font size of 20px, so a character is 10px wide.

#![allow(dead_code)]

use gloria::dom::DomTree;
use gloria::dom::NodeId;
use gloria::geom::Rect;
use gloria::host::{FixedText, ManualClock, ScriptedNetwork, TestEntropy};
use gloria::input::parse_key;
use gloria::page::{Hosts, InputEvent, Page, PointerButton, Pump, Viewport};
use gloria::paint::DisplayItem;
use std::time::Duration;

/// A style that makes the numbers of the tests simple: no margins, and text controls without border and padding.
pub const PLAIN: &str = "<style>html,body{margin:0;font-size:20px;line-height:20px}
input,textarea,select,button{font:20px/20px monospace;border:0;padding:0;margin:0;vertical-align:top;border-radius:0}</style>";

pub const ORIGIN: &str = "http://portal.test";

pub struct Harness {
    pub page: Page,
    pub net: ScriptedNetwork,
    pub clock: ManualClock,
}

/// Makes a page with a document at `http://portal.test/`.
pub fn harness(html: &str) -> Harness {
    let mut h = empty();
    h.page.load_html(html, &format!("{ORIGIN}/"));
    h.settle();
    h
}

/// Makes a page without a document.
pub fn empty() -> Harness {
    let net = ScriptedNetwork::new();
    let clock = ManualClock::new();
    let hosts = Hosts { text: Box::new(FixedText::new()), network: Box::new(net.clone()), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    Harness { page, net, clock }
}

impl Harness {
    /// Pumps the page until no request is open and the display list is current. Returns the last result.
    pub fn settle(&mut self) -> Pump {
        let mut last = self.page.pump();
        for _ in 0..64 {
            if !last.loading && !last.needs_paint {
                break;
            }
            last = self.page.pump();
        }
        last
    }

    pub fn id(&self, id: &str) -> NodeId {
        let dom = self.page.dom();
        dom.descendants(dom.document())
            .into_iter()
            .find(|n| dom.attr(*n, "id") == Some(id))
            .unwrap_or_else(|| panic!("no element has the id {id}"))
    }

    /// The border box of an element in the viewport. The tests have no scroll containers.
    pub fn rect(&self, id: &str) -> Rect {
        let rect = self.page.dom().layout_rect(self.id(id)).unwrap_or_else(|| panic!("{id} has no box"));
        let scroll = self.page.scroll_offset();
        rect.translate(-scroll.x, -scroll.y)
    }

    pub fn value(&self, id: &str) -> String {
        self.page.dom().control_value(self.id(id))
    }

    pub fn checked(&self, id: &str) -> bool {
        self.page.dom().checked(self.id(id))
    }

    /// Sends a key with modifiers, for example `Shift+Tab`.
    pub fn key(&mut self, name: &str) {
        let (key, modifiers) = parse_key(name).unwrap_or_else(|| panic!("{name} is not a key"));
        self.page.handle_event(InputEvent::KeyDown { key: key.clone(), modifiers });
        self.page.handle_event(InputEvent::KeyUp { key, modifiers });
        self.settle();
    }

    pub fn text(&mut self, text: &str) {
        self.page.handle_event(InputEvent::Text(text.to_string()));
        self.settle();
    }

    pub fn down(&mut self, x: f32, y: f32) {
        self.page.handle_event(InputEvent::PointerDown { x, y, button: PointerButton::Primary });
        self.settle();
    }

    pub fn up(&mut self, x: f32, y: f32) {
        self.page.handle_event(InputEvent::PointerUp { x, y, button: PointerButton::Primary });
        self.settle();
    }

    pub fn moved(&mut self, x: f32, y: f32) {
        self.page.handle_event(InputEvent::PointerMove { x, y });
        self.settle();
    }

    pub fn click(&mut self, x: f32, y: f32) {
        self.down(x, y);
        self.up(x, y);
    }

    /// Clicks the middle of an element. The clock moves first, so that two clicks are not a double click.
    pub fn click_id(&mut self, id: &str) {
        self.clock.advance(1000.0);
        let r = self.rect(id);
        self.click(r.x + r.width / 2.0, r.y + r.height / 2.0);
    }

    /// Runs a list of steps with spaces between them: the name of a key, or `type:TEXT`.
    pub fn steps(&mut self, steps: &str) {
        for step in steps.split_ascii_whitespace() {
            match step.strip_prefix("type:") {
                Some(text) => self.text(text),
                None => self.key(step),
            }
        }
    }

    /// The value of a text control with marks for its selection: `|` is the caret, `[` is the anchor, and `]` is
    /// the focus of a selection.
    pub fn marked(&self, id: &str) -> String {
        let n = self.id(id);
        let mut value = self.page.dom().control_value(n);
        let (anchor, focus) = self.page.dom().selection(n);
        if anchor == focus {
            value.insert(focus, '|');
        } else if anchor < focus {
            value.insert(focus, ']');
            value.insert(anchor, '[');
        } else {
            value.insert(anchor, '[');
            value.insert(focus, ']');
        }
        value
    }

    /// Gives a text control the focus, the value, and the selection of a marked text (see `marked`).
    pub fn set_marked(&mut self, id: &str, marked: &str) {
        let n = self.id(id);
        let value: String = marked.chars().filter(|c| !matches!(c, '|' | '[' | ']')).collect();
        let place = |mark: char| {
            marked.find(mark).map(|at| at - marked[..at].chars().filter(|c| matches!(c, '|' | '[' | ']')).count())
        };
        let (anchor, focus) = match place('|') {
            Some(at) => (at, at),
            None => (place('[').expect("an anchor"), place(']').expect("a focus")),
        };
        self.page.focus_element(Some(n), true);
        self.page.select_all();
        self.page.insert_text(&value);
        if self.page.dom().control_value(n) != value {
            // An empty text does not replace an empty selection.
            assert!(value.is_empty());
        }
        self.page.set_text_selection(n, anchor, focus);
        self.settle();
    }

    /// The texts of the text items of the display list, in order.
    pub fn texts(&self) -> Vec<String> {
        self.page
            .display_list()
            .items
            .iter()
            .filter_map(|i| match i {
                DisplayItem::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    /// The caret: the rectangle with a width of 1 pixel in the display list.
    pub fn caret(&self) -> Option<Rect> {
        self.page.display_list().items.iter().find_map(|i| match i {
            DisplayItem::Rect { rect, .. } if rect.width == 1.0 => Some(*rect),
            _ => None,
        })
    }
}

/// The limit of a time. The code of a debug build is many times slower, and other programs can use the processor. With
/// `GLORIA_GC_STRESS`, there is no limit.
pub fn limit(seconds: u64) -> Duration {
    if std::env::var_os("GLORIA_GC_STRESS").is_some() {
        return Duration::MAX;
    }
    Duration::from_secs(seconds * if cfg!(debug_assertions) { 20 } else { 1 })
}

/// Fails if the time of `run` with a large input is more than `limit` times its time with a small input. Use a
/// count of `gloria::work` and not this function when the code has a loop that can count: this function is for a
/// search in a collection of the standard library, which counts nothing.
///
/// A loaded machine must not fail the test. The other processes of the machine make a run slower, never faster:
/// each time is the smallest time of all rounds, and a round comes after a round until the times are in the
/// limit. The test fails only if no round of 30 is in the limit. With `GLORIA_GC_STRESS`, each input runs one
/// time and the times tell nothing: the time of a collection grows with the heap.
pub fn assert_times<T>(what: &str, small: T, large: T, limit: u32, mut run: impl FnMut(&T) -> Duration) {
    let mut times = (Duration::MAX, Duration::MAX);
    for _ in 0..30 {
        times.0 = times.0.min(run(&small));
        times.1 = times.1.min(run(&large));
        if std::env::var_os("GLORIA_GC_STRESS").is_some() || times.1 < times.0 * limit + Duration::from_millis(1) {
            return;
        }
    }
    panic!("{what}: the small input needs {:?}, the large input needs {:?}", times.0, times.1);
}
