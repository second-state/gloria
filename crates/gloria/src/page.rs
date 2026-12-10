//! The embedding API: a page that a host loads, pumps, and paints.
//!
//! The page owns the engine. The engine owns the heap with the DOM tree. The state that the native functions of the
//! bindings need (`Core`: the host interfaces, the style sheets, the layout, the timers) is in the host state of the
//! VM, so that a native function can reach it. Each document gets a new engine.

use crate::css::cascade::{Origin, Stylist};
use crate::css::sheet::{parse_stylesheet, Device, MediaList, Stylesheet};
use crate::css::ua::{QUIRKS_CSS, UA_CSS};
use crate::dom::{self, Dom, DomTree, ElementState, NodeId, QuirksMode, ReadyState};
use crate::geom::{Point, Rect, Size};
use crate::host::{Clock, Network, NetworkEvent, Request, RequestId, ResourceKind, TextHost};
use crate::html::{DocumentParser, ParseStep};
use crate::js;
use crate::layout::fragment::{self, Fragment};
use crate::layout::tree::{self, ImageInfo, Resources};
use crate::net::url::Url;
use crate::paint::build::{build, PaintInput};
use crate::paint::{DisplayList, Image, ImageId};
use crate::style::{BgImage, Cursor, PointerEvents, Position};
use gloria_js::heap::WEC;
use gloria_js::{Engine, EngineError, Handle, JsResult, Value, Vm};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

/// The size of the viewport in CSS pixels, and the number of device pixels for one CSS pixel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
    pub device_pixel_ratio: f32,
}

/// A function that gives a new engine its host data (see `Hosts::engine`).
pub type EngineSetup = Box<dyn FnMut(&mut Engine)>;

/// The interfaces that the host implements.
pub struct Hosts {
    pub text: Box<dyn TextHost>,
    pub network: Box<dyn Network>,
    pub clock: Box<dyn Clock>,
    /// The page calls this function for each new engine (one for each document). The host gives the engine its locale
    /// data, its wall clock, and its time zone data here (`Engine::set_locale_data`, `set_clock`, `set_time_zone_data`).
    pub engine: Option<EngineSetup>,
}

impl Hosts {
    /// The interfaces without a setup function for the engine: `Intl` has only the root locale, and the time zone is UTC.
    pub fn new(text: Box<dyn TextHost>, network: Box<dyn Network>, clock: Box<dyn Clock>) -> Hosts {
        Hosts { text, network, clock, engine: None }
    }
}

/// The dialogs of `alert`, `confirm`, and `prompt`. The host shows them. Without a host, `confirm` gives false and
/// `prompt` gives null.
pub trait Dialogs {
    fn alert(&mut self, message: &str);
    fn confirm(&mut self, message: &str) -> bool;
    fn prompt(&mut self, message: &str, default: &str) -> Option<String>;
}

/// The result of `Page::pump`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pump {
    /// True if the display list changed in this call.
    pub needs_paint: bool,
    /// The time of the next timer in milliseconds of the Clock. The host calls `pump` again at this time.
    /// A page that asked for an animation frame gives the current time.
    pub next_timer: Option<f64>,
    /// True if a request is not complete.
    pub loading: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerButton {
    Primary,
    Secondary,
    Middle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Key {
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    PageUp,
    PageDown,
    Home,
    End,
    Tab,
    Enter,
    Escape,
    Backspace,
    Delete,
    Space,
    Character(char),
    Other(String),
}

impl Key {
    /// The value of `KeyboardEvent.key`.
    pub fn name(&self) -> String {
        match self {
            Key::Space => " ".to_string(),
            Key::Character(c) => c.to_string(),
            Key::Other(s) => s.clone(),
            other => format!("{other:?}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum InputEvent {
    PointerMove { x: f32, y: f32 },
    PointerDown { x: f32, y: f32, button: PointerButton },
    PointerUp { x: f32, y: f32, button: PointerButton },
    PointerLeave,
    Wheel { x: f32, y: f32, dx: f32, dy: f32 },
    KeyDown { key: Key, modifiers: Modifiers },
    KeyUp { key: Key, modifiers: Modifiers },
    /// Committed text from the keyboard or the input method.
    Text(String),
}

/// One field of the init dictionary of a DOM event.
#[derive(Clone, Debug, PartialEq)]
pub enum EventField {
    Bool(bool),
    Number(f64),
    Text(String),
    Node(Option<NodeId>),
}

/// A DOM event that the page dispatches: the interface, the type, and the init dictionary.
#[derive(Clone, Debug, PartialEq)]
pub struct DomEvent {
    /// The name of the interface: `Event`, `MouseEvent`, `KeyboardEvent`, `InputEvent`, `FocusEvent`, `SubmitEvent`.
    pub interface: &'static str,
    pub kind: String,
    pub fields: Vec<(&'static str, EventField)>,
}

impl DomEvent {
    pub fn new(kind: &str, bubbles: bool, cancelable: bool) -> DomEvent {
        DomEvent { interface: "Event", kind: kind.to_string(), fields: Vec::new() }.with("bubbles", EventField::Bool(bubbles)).with("cancelable", EventField::Bool(cancelable))
    }

    pub fn with(mut self, name: &'static str, value: EventField) -> DomEvent {
        self.fields.push((name, value));
        self
    }

    pub fn interface(mut self, name: &'static str) -> DomEvent {
        self.interface = name;
        self
    }

    /// A mouse event or a pointer event at a point of the viewport. It bubbles and it is cancelable.
    pub fn pointer(interface: &'static str, kind: &str, x: f32, y: f32, button: PointerButton, pressed: bool) -> DomEvent {
        let number = match button {
            PointerButton::Primary => 0.0,
            PointerButton::Middle => 1.0,
            PointerButton::Secondary => 2.0,
        };
        let e = DomEvent::new(kind, true, true)
            .interface(interface)
            .with("composed", EventField::Bool(true))
            .with("clientX", EventField::Number(x as f64))
            .with("clientY", EventField::Number(y as f64))
            .with("screenX", EventField::Number(x as f64))
            .with("screenY", EventField::Number(y as f64))
            .with("button", EventField::Number(number))
            .with("buttons", EventField::Number(if pressed { 1.0 } else { 0.0 }))
            .with("detail", EventField::Number(if kind == "click" || kind == "mousedown" || kind == "mouseup" { 1.0 } else { 0.0 }));
        if interface == "PointerEvent" {
            e.with("pointerId", EventField::Number(1.0)).with("pointerType", EventField::Text("mouse".to_string())).with("isPrimary", EventField::Bool(true))
        } else {
            e
        }
    }

    pub fn keyboard(kind: &str, key: &Key, modifiers: Modifiers) -> DomEvent {
        let code = match key {
            Key::Character(c) if c.is_ascii_alphabetic() => format!("Key{}", c.to_ascii_uppercase()),
            Key::Character(c) if c.is_ascii_digit() => format!("Digit{c}"),
            Key::Character(_) | Key::Other(_) => String::new(),
            other => format!("{other:?}"),
        };
        DomEvent::new(kind, true, true)
            .interface("KeyboardEvent")
            .with("composed", EventField::Bool(true))
            .with("key", EventField::Text(key.name()))
            .with("code", EventField::Text(code))
            .with("shiftKey", EventField::Bool(modifiers.shift))
            .with("ctrlKey", EventField::Bool(modifiers.ctrl))
            .with("altKey", EventField::Bool(modifiers.alt))
            .with("metaKey", EventField::Bool(modifiers.meta))
    }
}

/// The level of a line of the console log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Debug,
    Log,
    Info,
    Warn,
    Error,
}

/// One line of the console log: an output of `console`, an error that no script caught, or an error of the page
/// (a script that did not load, a script that used more steps than the budget).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    pub level: LogLevel,
    pub text: String,
}

/// One style sheet of the document, in document order. The sheets that it imports come before its own rules.
#[derive(Default)]
struct SheetSlot {
    sheet: Option<Rc<Stylesheet>>,
    imports: Vec<usize>,
}

/// A `style` element or a `link` element with its sheet. The key says if the source changed.
struct DocSheet {
    node: NodeId,
    key: String,
    slot: usize,
}

enum Pending {
    Document,
    /// A style sheet for a slot. `media` applies to all its rules. `depth` is the number of `@import` steps.
    Sheet { slot: usize, media: Vec<Rc<MediaList>>, depth: u32 },
    Image,
    /// The index of the script in `Page::scripts`.
    Script(usize),
}

struct Load {
    what: Pending,
    url: String,
    data: Vec<u8>,
}

/// The state of the image of one URL.
enum ImageState {
    Loading,
    Failed,
    Ready(ImageInfo),
}

/// A box on the path from the viewport to a point.
struct Hit {
    node: Option<NodeId>,
    /// The largest scroll offset of a scroll container.
    max_scroll: Option<Point>,
}

pub(crate) struct Timer {
    pub id: u32,
    pub due: f64,
    /// The interval of `setInterval`.
    pub repeat: Option<f64>,
    pub nesting: u32,
}

/// The largest number of `@import` steps from a sheet of the document.
const MAX_IMPORT_DEPTH: u32 = 8;

/// The default number of interpreter steps for one task (one script, one callback of a timer, one event).
pub const DEFAULT_STEP_BUDGET: u64 = 200_000_000;

type Task = Box<dyn FnOnce(&mut Vm) -> JsResult<Value>>;

/// The state of the page without the engine. It is in the host state of the VM (`DomState::page`).
pub(crate) struct Core {
    text: Box<dyn TextHost>,
    network: Rc<RefCell<Box<dyn Network>>>,
    /// The network events that a synchronous load of a module read for other requests.
    backlog: Rc<RefCell<VecDeque<(RequestId, NetworkEvent)>>>,
    clock: Box<dyn Clock>,
    engine_setup: Option<EngineSetup>,
    pub(crate) dialogs: Option<Box<dyn Dialogs>>,
    pub(crate) viewport: Viewport,
    pub(crate) url: String,
    pub(crate) base_url: String,
    title: String,
    ua_sheet: Rc<Stylesheet>,
    quirks: bool,
    slots: Vec<SheetSlot>,
    top_slots: Vec<usize>,
    doc_sheets: Vec<DocSheet>,
    loads: HashMap<RequestId, Load>,
    next_request: Rc<Cell<u32>>,
    images: Vec<Image>,
    image_urls: HashMap<String, ImageState>,
    fragment: Option<Fragment>,
    list: DisplayList,
    content: Size,
    pub(crate) scroll: Point,
    style_dirty: bool,
    layout_dirty: bool,
    paint_dirty: bool,
    dirty: bool,
    /// The version of the tree that the style, the layout, and the fragment tree come from.
    seen_version: Option<u64>,
    // Scripts.
    pub(crate) log: Vec<LogEntry>,
    pub(crate) timers: Vec<Timer>,
    pub(crate) next_timer_id: u32,
    /// The nesting level of the timer whose callback runs now.
    pub(crate) timer_nesting: u32,
    pub(crate) frame_requested: bool,
    /// The time of the Clock when the document started. `performance.now()` counts from it.
    time_origin: f64,
    /// A script of the parser runs now: `document.write` adds text for the parser.
    pub(crate) parsing: bool,
    pub(crate) written: Vec<String>,
    /// The elements whose default action of a click waits for the page.
    pub(crate) activations: Vec<NodeId>,
    /// The `script` elements that a script put into the document and that the page must load or run.
    pub(crate) dynamic_scripts: Vec<NodeId>,
    pub(crate) task: Option<Task>,
}

struct PageResources<'a> {
    base: &'a str,
    urls: &'a HashMap<String, ImageState>,
}

impl Resources for PageResources<'_> {
    fn image(&self, src: &str) -> Option<ImageInfo> {
        match self.urls.get(&resolve(self.base, src)) {
            Some(ImageState::Ready(info)) => Some(*info),
            _ => None,
        }
    }
}

/// Resolves a reference against a base URL (URL Standard). A reference that does not parse stays as it is.
pub(crate) fn resolve(base: &str, reference: &str) -> String {
    if let Ok(u) = Url::parse(reference, None) {
        return u.href();
    }
    if let Ok(b) = Url::parse(base, None) {
        return Url::parse(reference, Some(&b)).map_or_else(|_| reference.to_string(), |u| u.href());
    }
    // The base is a path of the file system (a host that reads files gives one). Resolve the path of the reference.
    let end = reference.find(['?', '#']).unwrap_or(reference.len());
    let (path, rest) = reference.split_at(end);
    if path.is_empty() {
        return format!("{}{rest}", &base[..base.find(if rest.starts_with('?') { ['?', '#'] } else { ['#', '#'] }).unwrap_or(base.len())]);
    }
    let base_path = &base[..base.find(['?', '#']).unwrap_or(base.len())];
    let joined = if path.starts_with('/') { path.to_string() } else { format!("{}{path}", &base_path[..base_path.rfind('/').map_or(0, |i| i + 1)]) };
    let mut out: Vec<&str> = Vec::new();
    for segment in joined.split('/') {
        match segment {
            "." => {}
            ".." if out.last().is_some_and(|s| !s.is_empty() && *s != "..") => {
                out.pop();
            }
            s => out.push(s),
        }
    }
    format!("{}{rest}", out.join("/"))
}

/// The bytes of a `data:` URL.
fn data_url(url: &str) -> Option<Vec<u8>> {
    if !url.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
        return None;
    }
    let url = Url::parse(url, None).ok()?;
    crate::net::http::process_data_url(&url).map(|d| d.body)
}

impl Core {
    pub(crate) fn now(&self) -> f64 {
        self.clock.now() - self.time_origin
    }

    pub(crate) fn clock_now(&self) -> f64 {
        self.clock.now()
    }

    fn request(&mut self, url: &str, kind: ResourceKind, what: Pending) {
        let id = RequestId(self.next_request.get());
        self.next_request.set(id.0 + 1);
        self.loads.insert(id, Load { what, url: url.to_string(), data: Vec::new() });
        self.network.borrow_mut().start(id, Request::get(url, kind));
    }

    fn cancel_loads(&mut self) {
        for (id, _) in self.loads.drain() {
            self.network.borrow_mut().cancel(id);
        }
    }

    /// The next load that is complete, and true if it has a body.
    fn poll(&mut self) -> Option<(Load, bool)> {
        loop {
            let next = self.backlog.borrow_mut().pop_front();
            let (id, event) = match next {
                Some(e) => e,
                None => self.network.borrow_mut().poll()?,
            };
            match event {
                NetworkEvent::Response { status, url, .. } => {
                    if let Some(load) = self.loads.get_mut(&id) {
                        // The URL after redirects is the base of the resource. Images keep the URL that the page asked for.
                        if !matches!(load.what, Pending::Image) && !url.is_empty() {
                            load.url = url;
                        }
                        if !(200..300).contains(&status) && status != 0 {
                            self.network.borrow_mut().cancel(id);
                            if let Some(load) = self.loads.remove(&id) {
                                return Some((load, false));
                            }
                        }
                    }
                }
                NetworkEvent::Data(bytes) => {
                    if let Some(load) = self.loads.get_mut(&id) {
                        load.data.extend_from_slice(&bytes);
                    }
                }
                NetworkEvent::Done => {
                    if let Some(load) = self.loads.remove(&id) {
                        return Some((load, true));
                    }
                }
                NetworkEvent::Error(_) => {
                    if let Some(load) = self.loads.remove(&id) {
                        return Some((load, false));
                    }
                }
            }
        }
    }

    fn new_slot(&mut self, parent: Option<usize>) -> usize {
        let slot = self.slots.len();
        self.slots.push(SheetSlot::default());
        if let Some(p) = parent {
            self.slots[p].imports.push(slot);
        }
        slot
    }

    fn load_sheet(&mut self, slot: usize, target: &str, media: Vec<Rc<MediaList>>, depth: u32) {
        if let Some(bytes) = data_url(target) {
            let css = String::from_utf8_lossy(&bytes).into_owned();
            self.install_sheet(slot, &css, "", media, depth);
        } else {
            self.request(target, ResourceKind::StyleSheet, Pending::Sheet { slot, media, depth });
        }
    }

    /// Parses a style sheet into a slot and starts the loads of its imports.
    fn install_sheet(&mut self, slot: usize, css: &str, base: &str, media: Vec<Rc<MediaList>>, depth: u32) {
        let mut sheet = parse_stylesheet(css, self.quirks);
        sheet.resolve_urls(base);
        for rule in &mut sheet.rules {
            rule.media.extend(media.iter().cloned());
        }
        if depth < MAX_IMPORT_DEPTH {
            let imports: Vec<(String, Rc<MediaList>)> = sheet.imports.iter().map(|i| (i.url.clone(), i.media.clone())).collect();
            for (target, import_media) in imports {
                let mut all = media.clone();
                all.push(import_media);
                let child = self.new_slot(Some(slot));
                self.load_sheet(child, &target, all, depth + 1);
            }
        }
        self.slots[slot].sheet = Some(Rc::new(sheet));
        self.style_dirty = true;
    }

    fn load_image(&mut self, target: &str) {
        if self.image_urls.contains_key(target) {
            return;
        }
        if let Some(bytes) = data_url(target) {
            self.install_image(target, &bytes);
        } else {
            self.image_urls.insert(target.to_string(), ImageState::Loading);
            self.request(target, ResourceKind::Image, Pending::Image);
        }
    }

    fn install_image(&mut self, target: &str, bytes: &[u8]) {
        let state = match crate::image::decode(bytes) {
            Some(image) => {
                let info = ImageInfo { id: ImageId(self.images.len() as u32), width: image.width, height: image.height };
                self.images.push(image);
                ImageState::Ready(info)
            }
            None => ImageState::Failed,
        };
        self.image_urls.insert(target.to_string(), state);
        self.layout_dirty = true;
    }

    /// Finishes the load of a style sheet or of an image.
    fn finish(&mut self, load: Load, ok: bool) {
        match load.what {
            Pending::Sheet { slot, media, depth } => {
                if ok {
                    let css = String::from_utf8_lossy(&load.data).into_owned();
                    self.install_sheet(slot, &css, &load.url, media, depth);
                }
            }
            Pending::Image => {
                if ok {
                    self.install_image(&load.url, &load.data);
                } else {
                    self.image_urls.insert(load.url, ImageState::Failed);
                }
            }
            Pending::Document | Pending::Script(_) => {}
        }
    }

    fn flatten(&self, slot: usize, out: &mut Vec<Rc<Stylesheet>>) {
        for &i in &self.slots[slot].imports {
            self.flatten(i, out);
        }
        if let Some(s) = &self.slots[slot].sheet {
            out.push(s.clone());
        }
    }

    /// Reads the document for the things that the page keeps outside of the tree: the base URL, the title,
    /// the style sheets, and the images. The page calls it after each change of the tree.
    fn collect(&mut self, dom: &Dom) {
        let nodes: Vec<NodeId> = dom.descendants(dom.document());
        self.quirks = dom.quirks_mode() == QuirksMode::Quirks;
        self.base_url = self.url.clone();
        // The first `base` element with an `href` gives the base URL.
        if let Some(href) = nodes.iter().find(|n| dom.is_html(**n, "base") && dom.has_attr(**n, "href")).and_then(|n| dom.attr(*n, "href")) {
            self.base_url = resolve(&self.url, href);
        }
        self.title.clear();
        let old = std::mem::take(&mut self.doc_sheets);
        self.top_slots.clear();
        let media_of = |n: NodeId| dom.attr(n, "media").map(str::trim).unwrap_or("").to_string();
        for &n in &nodes {
            if dom.is_html(n, "title") && self.title.is_empty() {
                self.title = dom.text_content(n).split_whitespace().collect::<Vec<_>>().join(" ");
            } else if dom.is_html(n, "style") || dom.is_html(n, "link") {
                let media = media_of(n);
                let (key, link) = if dom.is_html(n, "style") {
                    (format!("s{media}\0{}", dom.text_content(n)), None)
                } else {
                    let rel = dom.attr(n, "rel").unwrap_or("").to_ascii_lowercase();
                    let is_sheet = rel.split_ascii_whitespace().any(|t| t == "stylesheet") && !rel.split_ascii_whitespace().any(|t| t == "alternate");
                    let Some(href) = dom.attr(n, "href").filter(|h| is_sheet && !h.is_empty()) else { continue };
                    let target = resolve(&self.base_url, href);
                    (format!("l{media}\0{target}"), Some(target))
                };
                let slot = match old.iter().find(|s| s.node == n && s.key == key) {
                    Some(s) => s.slot,
                    None => {
                        let media = if media.is_empty() { Vec::new() } else { vec![Rc::new(MediaList::parse_str(&media))] };
                        let slot = self.new_slot(None);
                        match link {
                            Some(target) => self.load_sheet(slot, &target, media, 0),
                            None => {
                                let base = self.base_url.clone();
                                self.install_sheet(slot, &dom.text_content(n), &base, media, 0);
                            }
                        }
                        slot
                    }
                };
                self.top_slots.push(slot);
                self.doc_sheets.push(DocSheet { node: n, key, slot });
            } else if dom.is_html(n, "img") || (dom.is_html(n, "input") && dom.attr(n, "type") == Some("image")) {
                if let Some(src) = dom.attr(n, "src").filter(|s| !s.is_empty()) {
                    let target = resolve(&self.base_url, src);
                    self.load_image(&target);
                }
            }
        }
        if old.len() != self.doc_sheets.len() || old.iter().zip(&self.doc_sheets).any(|(a, b)| a.slot != b.slot) {
            self.style_dirty = true;
        }
    }

    /// Makes the style and the layout current. A native function calls it before it reads a value of the layout.
    pub(crate) fn update_layout(&mut self, dom: &mut Dom) {
        if self.seen_version != Some(dom.version()) {
            self.seen_version = Some(dom.version());
            self.collect(dom);
            self.style_dirty = true;
        }
        if self.style_dirty {
            self.style_dirty = false;
            let device = Device { width: self.viewport.width, height: self.viewport.height, device_pixel_ratio: self.viewport.device_pixel_ratio };
            let mut stylist = Stylist::new(device);
            stylist.add(Origin::UserAgent, self.ua_sheet.clone());
            if self.quirks {
                stylist.add(Origin::UserAgent, Rc::new(parse_stylesheet(QUIRKS_CSS, true)));
            }
            let mut sheets = Vec::new();
            for &slot in &self.top_slots {
                self.flatten(slot, &mut sheets);
            }
            for sheet in sheets {
                stylist.add(Origin::Author, sheet);
            }
            stylist.style_document(dom);
            // The background images of the computed styles.
            let mut wanted = Vec::new();
            for n in dom.descendants(dom.document()) {
                if let Some(BgImage::Url(u)) = dom.style(n).map(|s| &s.background_image) {
                    wanted.push(resolve(&self.base_url, u));
                }
            }
            for target in wanted {
                self.load_image(&target);
            }
            self.layout_dirty = true;
        }
        if self.layout_dirty {
            self.layout_dirty = false;
            let resources = PageResources { base: &self.base_url, urls: &self.image_urls };
            let size = Size::new(self.viewport.width, self.viewport.height);
            self.fragment = tree::build(dom, &resources).map(|root| crate::layout::layout_document(&root, self.text.as_mut(), size));
            if let Some(f) = &self.fragment {
                // `store_rects` writes layout slots, not the tree: the version is the same.
                crate::layout::store_rects(dom, f);
                let o = f.overflow();
                self.content = Size::new(o.right().max(size.width), o.bottom().max(size.height));
            } else {
                self.content = size;
            }
            self.scroll_to(self.scroll.x, self.scroll.y);
            self.paint_dirty = true;
        }
    }

    /// Runs the stages that are not current. Returns true if the display list changed.
    fn update(&mut self, dom: &mut Dom) -> bool {
        self.update_layout(dom);
        if !self.paint_dirty {
            return false;
        }
        self.paint_dirty = false;
        self.list = match &self.fragment {
            Some(f) => {
                let base = &self.base_url;
                let urls = &self.image_urls;
                let images = &self.images;
                let background = |u: &str| match urls.get(&resolve(base, u)) {
                    Some(ImageState::Ready(info)) => Some(*info),
                    _ => None,
                };
                let image_size = |id: ImageId| images.get(id.0 as usize).map(|i| (i.width, i.height));
                let input = PaintInput {
                    dom,
                    background: &background,
                    image_size: &image_size,
                    scroll: self.scroll,
                    viewport: Size::new(self.viewport.width, self.viewport.height),
                };
                build(f, &input)
            }
            None => DisplayList::default(),
        };
        self.dirty = true;
        true
    }

    pub(crate) fn scroll_to(&mut self, x: f32, y: f32) {
        let max_x = (self.content.width - self.viewport.width).max(0.0);
        let max_y = (self.content.height - self.viewport.height).max(0.0);
        let to = Point::new(x.clamp(0.0, max_x), y.clamp(0.0, max_y));
        if to != self.scroll {
            self.scroll = to;
            self.paint_dirty = true;
        }
    }

    pub(crate) fn mark_paint(&mut self) {
        self.paint_dirty = true;
    }

    pub(crate) fn content_size(&self) -> Size {
        self.content
    }

    /// True if the fragment tree comes from the current tree. If not, its node handles can be out of date.
    fn layout_is_current(&self, dom: &Dom) -> bool {
        self.seen_version == Some(dom.version())
    }

    /// The boxes at a point of the viewport, from the viewport box to the deepest box.
    /// The search uses the tree order: a later sibling is above an earlier one. It does not read `z-index`.
    fn hit_path(&self, dom: &Dom, x: f32, y: f32) -> Vec<Hit> {
        #[allow(clippy::too_many_arguments)]
        fn walk(core: &Core, dom: &Dom, f: &Fragment, off: Point, x: f32, y: f32, top: bool, out: &mut Vec<Hit>) -> bool {
            let pos = Point::new(off.x + f.rect.x, off.y + f.rect.y);
            let rect = Rect::new(pos.x, pos.y, f.rect.width, f.rect.height);
            let inside = rect.contains(x, y);
            let b = f.as_box();
            let clips = b.is_some_and(|b| b.style.clips_overflow() && !b.inline);
            if clips && !inside {
                return false;
            }
            let viewport = b.is_some_and(|b| b.role == "viewport");
            let scroll = match b {
                Some(_) if viewport => core.scroll,
                Some(b) => b.node.map(|n| dom.scroll_offset(n)).unwrap_or_default(),
                None => Point::default(),
            };
            let mark = out.len();
            let visible = b.is_none_or(|b| b.style.pointer_events == PointerEvents::Auto);
            let max_scroll = b.filter(|b| clips || b.role == "viewport").map(|b| {
                let p = f.padding_box();
                // Content that stays inside the border box does not scroll.
                let over = |end: f32, own: f32, pad: f32| if end > own { end - pad } else { 0.0 };
                Point::new(over(b.overflow.right(), f.rect.width, p.right()), over(b.overflow.bottom(), f.rect.height, p.bottom()))
            });
            out.push(Hit { node: b.and_then(|b| b.node), max_scroll });
            for c in f.children.iter().rev() {
                // A fixed box does not scroll with the viewport.
                let fixed = top && c.as_box().is_some_and(|cb| cb.style.position == Position::Fixed);
                let child_off = if fixed { pos } else { Point::new(pos.x - scroll.x, pos.y - scroll.y) };
                if walk(core, dom, c, child_off, x, y, false, out) {
                    return true;
                }
            }
            if inside && visible && (b.is_some() || matches!(f.kind, fragment::FragKind::Text(_))) {
                return true;
            }
            out.truncate(mark);
            false
        }
        let mut out = Vec::new();
        if let Some(f) = self.fragment.as_ref().filter(|_| self.layout_is_current(dom)) {
            if !walk(self, dom, f, Point::default(), x, y, true, &mut out) {
                out.clear();
            }
        }
        out
    }

    pub(crate) fn hit_test(&self, dom: &Dom, x: f32, y: f32) -> Option<NodeId> {
        self.hit_path(dom, x, y).iter().rev().find_map(|h| h.node)
    }

    /// Calls a dialog of the host.
    pub(crate) fn log(&mut self, level: LogLevel, text: String) {
        self.log.push(LogEntry { level, text });
    }
}

/// How a script runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ScriptMode {
    /// The parser waits for the script.
    Blocking,
    /// The script runs after the parse, in document order.
    Defer,
    /// The script runs when its load is complete.
    Async,
}

enum ScriptState {
    Loading,
    Ready(String),
    Failed,
    Done,
}

struct Script {
    node: NodeId,
    module: bool,
    mode: ScriptMode,
    url: String,
    state: ScriptState,
}

/// The steps of the load of a document.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd)]
enum Phase {
    Parsing,
    /// The parse is complete. The deferred scripts run.
    Deferred,
    /// `DOMContentLoaded` was dispatched. The page waits for the sub-resources.
    Settling,
    /// `load` was dispatched.
    Complete,
}

pub struct Page {
    /// The engine. It is `None` only while the HTML parser holds it during a step.
    engine: Option<Box<Engine>>,
    /// The function that runs a closure of Rust as a native function (see `task`).
    trampoline: Handle,
    step_budget: u64,
    parser: Option<DocumentParser>,
    phase: Phase,
    scripts: Vec<Script>,
    /// The script that the parser waits for.
    waiting: Option<usize>,
    deferred: VecDeque<usize>,
    /// The element that was under the pointer when the primary button went down.
    pressed: bool,
}

impl Page {
    pub fn new(hosts: Hosts, viewport: Viewport) -> Page {
        let time_origin = hosts.clock.now();
        let core = Core {
            text: hosts.text,
            network: Rc::new(RefCell::new(hosts.network)),
            backlog: Rc::new(RefCell::new(VecDeque::new())),
            clock: hosts.clock,
            engine_setup: hosts.engine,
            dialogs: None,
            viewport,
            url: String::new(),
            base_url: String::new(),
            title: String::new(),
            ua_sheet: Rc::new(parse_stylesheet(UA_CSS, false)),
            quirks: false,
            slots: Vec::new(),
            top_slots: Vec::new(),
            doc_sheets: Vec::new(),
            loads: HashMap::new(),
            next_request: Rc::new(Cell::new(1)),
            images: Vec::new(),
            image_urls: HashMap::new(),
            fragment: None,
            list: DisplayList::default(),
            content: Size::default(),
            scroll: Point::default(),
            style_dirty: false,
            layout_dirty: false,
            paint_dirty: false,
            dirty: false,
            seen_version: None,
            log: Vec::new(),
            timers: Vec::new(),
            next_timer_id: 1,
            timer_nesting: 0,
            frame_requested: false,
            time_origin,
            parsing: false,
            written: Vec::new(),
            activations: Vec::new(),
            dynamic_scripts: Vec::new(),
            task: None,
        };
        let step_budget = DEFAULT_STEP_BUDGET;
        let (engine, trampoline) = new_engine(Box::new(core), step_budget);
        Page {
            engine: Some(engine),
            trampoline,
            step_budget,
            parser: None,
            phase: Phase::Complete,
            scripts: Vec::new(),
            waiting: None,
            deferred: VecDeque::new(),
            pressed: false,
        }
    }

    fn engine(&self) -> &Engine {
        self.engine.as_deref().expect("the page has the engine")
    }

    fn engine_mut(&mut self) -> &mut Engine {
        self.engine.as_deref_mut().expect("the page has the engine")
    }

    fn core(&self) -> &Core {
        dom::state(self.engine().vm_ref()).page.as_deref().expect("the VM has the state of the page")
    }

    fn core_mut(&mut self) -> &mut Core {
        dom::state_mut(self.engine_mut().vm()).page.as_deref_mut().expect("the VM has the state of the page")
    }

    /// Runs a function with the VM and the state of the page. The function must not run a script.
    fn with_core<T>(&mut self, f: impl FnOnce(&mut Vm, &mut Core) -> T) -> T {
        js::with_core(self.engine_mut().vm(), f).expect("the VM has the state of the page")
    }

    /// Sets the dialogs of `alert`, `confirm`, and `prompt`.
    pub fn set_dialogs(&mut self, dialogs: Box<dyn Dialogs>) {
        self.core_mut().dialogs = Some(dialogs);
    }

    /// Sets the number of interpreter steps that one task can use (one script, one callback of a timer, one event).
    /// A task that uses more steps stops, and the console log gets an error. 0 means no limit.
    pub fn set_step_budget(&mut self, steps: u64) {
        self.step_budget = steps;
        self.engine_mut().set_step_limit(steps);
    }

    /// Takes the lines of the console log.
    pub fn take_log(&mut self) -> Vec<LogEntry> {
        std::mem::take(&mut self.core_mut().log)
    }

    // ---- Tasks ----

    /// Runs Rust code that uses JavaScript values as one task: the code runs as a native function, so the GC keeps
    /// the values that it holds. After the task, the microtasks run.
    /// Returns the result of the function, or `None` if the task stopped with an error.
    fn task<T: 'static>(&mut self, f: impl FnOnce(&mut Vm) -> JsResult<T> + 'static) -> Option<T> {
        let out: Rc<RefCell<Option<T>>> = Rc::new(RefCell::new(None));
        let slot = out.clone();
        self.core_mut().task = Some(Box::new(move |vm| {
            *slot.borrow_mut() = Some(f(vm)?);
            Ok(Value::UNDEFINED)
        }));
        let handle = self.trampoline;
        let engine = self.engine_mut();
        let trampoline = engine.value(handle);
        let result = engine.call(trampoline, Value::UNDEFINED, &[]);
        self.task_error(result.err());
        let jobs = self.engine_mut().run_jobs();
        self.task_error(jobs.err());
        self.after_task();
        let r = out.borrow_mut().take();
        r
    }

    fn task_error(&mut self, error: Option<EngineError>) {
        let text = match error {
            None => return,
            Some(EngineError::StepLimit) => "A script used more steps than the budget of a task. The page stopped it.".to_string(),
            Some(e) => e.to_string(),
        };
        self.core_mut().log(LogLevel::Error, text);
    }

    /// The work after each task: the scripts that a script put into the document, and the default actions.
    fn after_task(&mut self) {
        let dynamic = std::mem::take(&mut self.core_mut().dynamic_scripts);
        for node in dynamic {
            self.start_script(node, false);
        }
        let activations = std::mem::take(&mut self.core_mut().activations);
        for node in activations {
            // ==== default action ====
            // The element got a click that no listener canceled. The default actions of a click (the navigation of a
            // link, the submission of a form, the click of a label) start here. The node is pinned: it is valid.
            self.default_action(node);
        }
        let dom = self.engine_mut().vm();
        dom.document_data_mut().pinned.clear();
    }

    /// The default action of a click on an element. Check boxes and radio buttons change in the dispatch itself.
    fn default_action(&mut self, _node: NodeId) {}

    /// Runs a script of the host as one task. The result is the completion value as text, or the error.
    pub fn eval(&mut self, source: &str) -> Result<String, String> {
        let source = source.to_string();
        let r = self.task(move |vm| {
            Ok(match vm.eval_source(&source, false) {
                Ok(v) => Ok(vm.to_rust_string(v).unwrap_or_else(|_| "<value>".to_string())),
                Err(e) if vm.fatal.is_some() => return Err(e),
                Err(e) => {
                    let (name, message) = vm.error_info(e);
                    Err(format!("{}: {message}", name.unwrap_or_else(|| "uncaught".to_string())))
                }
            })
        });
        r.unwrap_or_else(|| Err("the task stopped".to_string()))
    }

    /// Collects the heap now. A host does not need this function. The tests of the GC use it.
    pub fn gc(&mut self) -> usize {
        self.engine_mut().gc()
    }

    /// Dispatches a DOM event at a node of the document. Returns true if no listener canceled the event.
    ///
    /// All events of the page go through this function. The default action of the event belongs to the caller:
    /// it runs the default action when the result is true.
    pub fn dispatch_event(&mut self, target: NodeId, event: DomEvent) -> bool {
        self.dispatch_at(Some(target), event)
    }

    /// Dispatches a DOM event at the window.
    pub fn dispatch_window_event(&mut self, event: DomEvent) -> bool {
        self.dispatch_at(None, event)
    }

    fn dispatch_at(&mut self, target: Option<NodeId>, event: DomEvent) -> bool {
        if let Some(n) = target {
            self.engine_mut().vm().document_data_mut().pinned.push(n);
        }
        self.task(move |vm| {
            let target = target.map_or(Value::obj(vm.realm.global), NodeId::value);
            let init = vm.new_object();
            for (name, field) in &event.fields {
                let v = match field {
                    EventField::Bool(b) => Value::bool(*b),
                    EventField::Number(n) => Value::num(*n),
                    EventField::Text(s) => vm.str(s),
                    EventField::Node(n) => js::nv(*n),
                };
                vm.data(init, name, v, WEC);
            }
            js::events::fire_with(vm, target, event.interface, &event.kind, init, true)
        })
        .unwrap_or(true)
    }

    // ---- Loading ----

    /// Starts the request for a document. The page changes when the response is complete.
    pub fn navigate(&mut self, url: &str) {
        self.core_mut().cancel_loads();
        self.core_mut().request(url, ResourceKind::Document, Pending::Document);
    }

    /// Parses a document now. The parser stops at a script that must load. The style sheets, the images, and the
    /// scripts load in `pump`.
    pub fn load_html(&mut self, html: &str, base_url: &str) {
        // The new document gets a new engine. The state of the page moves to it.
        let mut core = dom::state_mut(self.engine_mut().vm()).page.take().expect("the VM has the state of the page");
        core.cancel_loads();
        core.backlog.borrow_mut().clear();
        core.url = base_url.to_string();
        core.base_url = base_url.to_string();
        core.title.clear();
        core.slots.clear();
        core.top_slots.clear();
        core.doc_sheets.clear();
        core.images.clear();
        core.image_urls.clear();
        core.scroll = Point::default();
        core.fragment = None;
        core.seen_version = None;
        core.timers.clear();
        core.frame_requested = false;
        core.written.clear();
        core.activations.clear();
        core.dynamic_scripts.clear();
        core.time_origin = core.clock.now();
        let (engine, trampoline) = new_engine(core, self.step_budget);
        self.engine = Some(engine);
        self.trampoline = trampoline;
        self.scripts.clear();
        self.deferred.clear();
        self.waiting = None;
        self.pressed = false;

        let mut parser = DocumentParser::new(self.engine());
        parser.push(html);
        self.parser = Some(parser);
        self.phase = Phase::Parsing;
        self.advance();
    }

    /// True if the element is a script that the page runs: a classic script or a module. The result is `Some(true)` for a module.
    fn script_kind(&self, node: NodeId) -> Option<bool> {
        let dom = self.engine().vm_ref();
        let ty = dom.attr(node, "type").map(|t| t.trim().to_ascii_lowercase());
        match ty.as_deref() {
            Some("module") => Some(true),
            None | Some("") => (!dom.has_attr(node, "nomodule")).then_some(false),
            Some(t) if crate::net::mime::is_javascript_mime_type_essence_match(t) => (!dom.has_attr(node, "nomodule")).then_some(false),
            Some(_) => None,
        }
    }

    /// Starts a script element: it runs now, or the page asks for its file. `parser` says that the HTML parser made
    /// the element. Returns the index of a script that the parser must wait for.
    fn start_script(&mut self, node: NodeId, parser: bool) -> Option<usize> {
        let dom = self.engine_mut().vm();
        if dom.kind(node) != dom::NodeKind::Element || (parser && js::node::slot(dom, node.value(), js::node::SLOT_STARTED) == Value::TRUE) {
            return None;
        }
        let module = self.script_kind(node)?;
        let dom = self.engine_mut().vm();
        js::node::set_slot(dom, node.value(), js::node::SLOT_STARTED, Value::TRUE);
        dom.document_data_mut().parser_nodes.push(node);
        let src = dom.attr(node, "src").map(str::to_string);
        let (defer, is_async) = (dom.has_attr(node, "defer"), dom.has_attr(node, "async"));
        let mode = match (&src, parser) {
            (Some(_), true) if is_async => ScriptMode::Async,
            (Some(_), true) if defer || module => ScriptMode::Defer,
            (Some(_), true) => ScriptMode::Blocking,
            (Some(_), false) => ScriptMode::Async,
            (None, true) if module => ScriptMode::Defer,
            (None, _) => ScriptMode::Blocking,
        };
        let index = self.scripts.len();
        match src {
            None => {
                let text = self.engine().vm_ref().text_content(node);
                let url = self.core().url.clone();
                self.scripts.push(Script { node, module, mode, url, state: ScriptState::Ready(text) });
            }
            Some(src) => {
                let url = resolve(&self.core().base_url, &src);
                let state = match data_url(&url) {
                    Some(bytes) => ScriptState::Ready(String::from_utf8_lossy(&bytes).into_owned()),
                    None if src.is_empty() => ScriptState::Failed,
                    None => {
                        self.core_mut().request(&url, ResourceKind::Script, Pending::Script(index));
                        ScriptState::Loading
                    }
                };
                self.scripts.push(Script { node, module, mode, url, state });
            }
        }
        match mode {
            ScriptMode::Blocking if parser => Some(index),
            ScriptMode::Blocking => {
                self.run_script(index, false);
                None
            }
            ScriptMode::Defer => {
                self.deferred.push_back(index);
                None
            }
            ScriptMode::Async => {
                self.run_script_if_ready(index);
                None
            }
        }
    }

    fn run_script_if_ready(&mut self, index: usize) {
        if !matches!(self.scripts[index].state, ScriptState::Loading) {
            self.run_script(index, false);
        }
    }

    /// Runs a script whose text is ready. A script that did not load gets an `error` event.
    fn run_script(&mut self, index: usize, parser: bool) {
        let script = &mut self.scripts[index];
        let (node, module, url) = (script.node, script.module, script.url.clone());
        let state = std::mem::replace(&mut script.state, ScriptState::Done);
        let external = self.engine().vm_ref().has_attr(node, "src");
        let text = match state {
            ScriptState::Ready(text) => text,
            ScriptState::Failed => {
                self.core_mut().log(LogLevel::Error, format!("The script {url} did not load."));
                self.dispatch_event(node, DomEvent::new("error", false, false));
                return;
            }
            ScriptState::Loading | ScriptState::Done => return,
        };
        self.engine_mut().set_script_name(&url);
        self.engine_mut().vm().document_data_mut().current_script = if module { None } else { Some(node) };
        self.core_mut().parsing = parser;
        if module {
            // A module runs at the top level of the engine. The engine runs the jobs of the module.
            let result = self.engine_mut().eval_module(&text, &url);
            self.task_error(result.err());
            self.after_task();
        } else {
            self.task(move |vm| {
                if let Err(e) = vm.eval_source(&text, false) {
                    js::events::report(vm, e)?;
                }
                Ok(())
            });
        }
        self.core_mut().parsing = false;
        self.engine_mut().vm().document_data_mut().current_script = None;
        // The text of `document.write` goes to the place where the parser reads next.
        let written = std::mem::take(&mut self.core_mut().written).concat();
        if let Some(p) = &mut self.parser {
            p.push_front(&written);
        }
        if external {
            self.dispatch_event(node, DomEvent::new("load", false, false));
        }
    }

    /// Continues the load of the document as far as it can go without a network event.
    fn advance(&mut self) {
        loop {
            if let Some(i) = self.waiting {
                if matches!(self.scripts[i].state, ScriptState::Loading) {
                    return;
                }
                self.waiting = None;
                self.run_script(i, true);
            }
            match self.phase {
                Phase::Parsing => {
                    let mut parser = self.parser.take().expect("the document has a parser");
                    let engine = self.engine.take().expect("the page has the engine");
                    let (engine, step) = parser.step(engine);
                    self.engine = Some(engine);
                    match step {
                        ParseStep::Script(node) => {
                            self.parser = Some(parser);
                            self.waiting = self.start_script(node, true);
                        }
                        ParseStep::Input => {
                            let engine = self.engine.take().expect("the page has the engine");
                            self.engine = Some(parser.end(engine));
                            let dom = self.engine_mut().vm();
                            dom.document_data_mut().ready_state = ReadyState::Interactive;
                            self.phase = Phase::Deferred;
                            self.dispatch_event(self.engine().vm_ref().document(), DomEvent::new("readystatechange", false, false));
                        }
                    }
                }
                Phase::Deferred => match self.deferred.front().copied() {
                    Some(i) if matches!(self.scripts[i].state, ScriptState::Loading) => return,
                    Some(i) => {
                        self.deferred.pop_front();
                        self.run_script(i, false);
                    }
                    None => {
                        self.phase = Phase::Settling;
                        // The parser holds no nodes any more.
                        self.engine_mut().vm().document_data_mut().parser_nodes.clear();
                        let document = self.engine().vm_ref().document();
                        self.dispatch_event(document, DomEvent::new("DOMContentLoaded", true, false));
                    }
                },
                Phase::Settling => {
                    // The style can name more resources (a background image): compute it before the test.
                    self.with_core(|vm, core| core.update_layout(vm));
                    if self.is_loading() {
                        return;
                    }
                    self.phase = Phase::Complete;
                    let dom = self.engine_mut().vm();
                    dom.document_data_mut().ready_state = ReadyState::Complete;
                    let document = dom.document();
                    self.dispatch_event(document, DomEvent::new("readystatechange", false, false));
                    self.dispatch_window_event(DomEvent::new("load", false, false));
                    self.dispatch_window_event(DomEvent::new("pageshow", false, false));
                }
                Phase::Complete => return,
            }
        }
    }

    fn finish(&mut self, load: Load, ok: bool) {
        match load.what {
            Pending::Document => {
                if ok {
                    let html = String::from_utf8_lossy(&load.data).into_owned();
                    self.load_html(&html, &load.url);
                }
            }
            Pending::Script(index) => {
                let Some(script) = self.scripts.get_mut(index) else { return };
                script.url = load.url;
                script.state = if ok { ScriptState::Ready(String::from_utf8_lossy(&load.data).into_owned()) } else { ScriptState::Failed };
                if script.mode == ScriptMode::Async {
                    self.run_script(index, false);
                }
            }
            Pending::Sheet { .. } | Pending::Image => self.core_mut().finish(load, ok),
        }
    }

    /// Handles the network events that are ready, runs the timers that are due and the animation frame callbacks,
    /// then updates style, layout, and the display list one time.
    pub fn pump(&mut self) -> Pump {
        while let Some((load, ok)) = self.core_mut().poll() {
            self.finish(load, ok);
        }
        self.advance();
        self.run_timers();
        if std::mem::take(&mut self.core_mut().frame_requested) {
            self.task(|vm| {
                let now = Value::num(js::core(vm).map_or(0.0, |c| c.now()));
                js::hook(vm, "runFrame", &[now])?;
                Ok(())
            });
        }
        let needs_paint = self.with_core(|vm, core| core.update(vm));
        // A load can end in the update (an image of a `data:` URL): the load event can be due now.
        self.advance();
        let core = self.core();
        let next_timer = if core.frame_requested { Some(core.clock_now()) } else { core.timers.iter().map(|t| t.due).reduce(f64::min) };
        Pump { needs_paint, next_timer, loading: self.is_loading() }
    }

    /// Runs the timers that are due at the start of the call, in the order of their times.
    fn run_timers(&mut self) {
        let now = self.core().clock_now();
        let mut due: Vec<(f64, u32)> = self.core().timers.iter().filter(|t| t.due <= now).map(|t| (t.due, t.id)).collect();
        due.sort_by(|a, b| a.partial_cmp(b).expect("a time is a number"));
        for (_, id) in due {
            // An earlier callback can clear this timer.
            let core = self.core_mut();
            let Some(at) = core.timers.iter().position(|t| t.id == id) else { continue };
            let nesting = core.timers[at].nesting;
            match core.timers[at].repeat {
                Some(interval) => {
                    let t = &mut core.timers[at];
                    t.due = now + interval;
                    t.nesting += 1;
                    if t.nesting > 5 {
                        t.due = t.due.max(now + 4.0);
                    }
                }
                None => {
                    core.timers.remove(at);
                }
            }
            core.timer_nesting = nesting;
            self.task(move |vm| {
                js::hook(vm, "runTimer", &[Value::num(id as f64)])?;
                Ok(())
            });
            self.core_mut().timer_nesting = 0;
        }
    }

    /// True if a request is not complete or the parser waits for a script.
    pub fn is_loading(&self) -> bool {
        !self.core().loads.is_empty() || self.waiting.is_some()
    }

    /// The display list of the last `pump`. Its coordinates are CSS pixels in the viewport.
    pub fn display_list(&self) -> &DisplayList {
        &self.core().list
    }

    /// The region of the viewport that changed since the last call. It is the full viewport after each change.
    pub fn take_dirty(&mut self) -> Option<Rect> {
        let core = self.core_mut();
        if std::mem::take(&mut core.dirty) {
            Some(Rect::new(0.0, 0.0, core.viewport.width, core.viewport.height))
        } else {
            None
        }
    }

    pub fn image(&self, id: ImageId) -> Option<&Image> {
        self.core().images.get(id.0 as usize)
    }

    pub fn set_viewport(&mut self, viewport: Viewport) {
        let core = self.core_mut();
        if viewport != core.viewport {
            core.viewport = viewport;
            // Media queries and viewport units read the viewport.
            core.style_dirty = true;
            if self.phase == Phase::Complete {
                self.dispatch_window_event(DomEvent::new("resize", false, false));
            }
        }
    }

    pub fn viewport(&self) -> Viewport {
        self.core().viewport
    }

    pub fn scroll_offset(&self) -> Point {
        self.core().scroll
    }

    pub fn scroll_to(&mut self, x: f32, y: f32) {
        let before = self.core().scroll;
        self.core_mut().scroll_to(x, y);
        if self.core().scroll != before {
            let document = self.engine().vm_ref().document();
            self.dispatch_event(document, DomEvent::new("scroll", true, false));
        }
    }

    pub fn scroll_by(&mut self, dx: f32, dy: f32) {
        let s = self.core().scroll;
        self.scroll_to(s.x + dx, s.y + dy);
    }

    /// The size of the scrollable area of the page.
    pub fn content_size(&self) -> Size {
        self.core().content
    }

    pub fn title(&self) -> &str {
        &self.core().title
    }

    pub fn url(&self) -> &str {
        &self.core().url
    }

    pub fn dom(&self) -> &Dom {
        self.engine().vm_ref()
    }

    /// The layout tree as text, for tests.
    pub fn dump_layout(&self) -> String {
        match &self.core().fragment {
            Some(f) if self.core().layout_is_current(self.dom()) => fragment::dump(f, self.dom()),
            _ => String::new(),
        }
    }

    /// The deepest node at a point of the viewport. The result is `None` when the tree changed after the last `pump`.
    pub fn hit_test(&self, x: f32, y: f32) -> Option<NodeId> {
        self.core().hit_test(self.dom(), x, y)
    }

    /// The cursor for a point of the viewport. `cursor: auto` gives the cursor of a link, of a text field, or the default.
    pub fn cursor_at(&self, x: f32, y: f32) -> Cursor {
        let dom = self.dom();
        let Some(mut n) = self.hit_test(x, y) else { return Cursor::Default };
        if !dom.is_element(n) {
            match dom.parent_element(n) {
                Some(p) => n = p,
                None => return Cursor::Default,
            }
        }
        match dom.style(n).map(|s| s.cursor) {
            Some(Cursor::Auto) | None => {}
            Some(c) => return c,
        }
        let mut cur = Some(n);
        while let Some(e) = cur {
            if dom.is_html(e, "a") && dom.has_attr(e, "href") {
                return Cursor::Pointer;
            }
            cur = dom.parent_element(e);
        }
        let text_field = dom.is_html(n, "textarea")
            || (dom.is_html(n, "input")
                && !matches!(
                    dom.attr(n, "type").unwrap_or("text"),
                    "checkbox" | "radio" | "button" | "submit" | "reset" | "image" | "file" | "range" | "color" | "hidden"
                ));
        if text_field {
            Cursor::Text
        } else {
            Cursor::Default
        }
    }

    /// The element at a point, or the parent element of the text at the point.
    fn element_at(&self, x: f32, y: f32) -> Option<NodeId> {
        let n = self.hit_test(x, y)?;
        if self.dom().is_element(n) {
            Some(n)
        } else {
            self.dom().parent_element(n)
        }
    }

    fn set_chain(&mut self, from: Option<NodeId>, state: ElementState, on: bool) {
        let dom = self.engine_mut().vm();
        let mut cur = from.filter(|n| dom.is_connected(*n));
        while let Some(n) = cur {
            dom.set_state(n, state, on);
            cur = dom.parent_element(n);
        }
    }

    fn set_hover(&mut self, to: Option<NodeId>) {
        let old = self.dom().document_data().hover;
        if old != to {
            self.set_chain(old, ElementState::HOVER, false);
            self.set_chain(to, ElementState::HOVER, true);
            self.engine_mut().vm().document_data_mut().hover = to;
        }
    }

    /// Scrolls the deepest scroll container at the point that can move in the direction, or the viewport.
    fn wheel(&mut self, x: f32, y: f32, dx: f32, dy: f32) {
        let path = self.core().hit_path(self.dom(), x, y);
        for hit in path.iter().rev() {
            let (Some(node), Some(max)) = (hit.node, hit.max_scroll) else { continue };
            let old = self.dom().scroll_offset(node);
            let new = Point::new((old.x + dx).clamp(0.0, max.x), (old.y + dy).clamp(0.0, max.y));
            if new != old {
                self.engine_mut().vm().set_scroll_offset(node, new);
                self.core_mut().mark_paint();
                self.dispatch_event(node, DomEvent::new("scroll", false, false));
                return;
            }
        }
        self.scroll_by(dx, dy);
    }

    /// The element that gets the events of the keyboard: the element with the focus, or the body.
    fn key_target(&self) -> Option<NodeId> {
        let dom = self.dom();
        dom.document_data().focus.filter(|f| dom.is_connected(*f)).or_else(|| {
            let root = dom.root_element()?;
            dom.children(root).find(|c| dom.is_html(*c, "body")).or(Some(root))
        })
    }

    /// Handles one input event: it dispatches the DOM events, then it does the default action.
    /// The changes show after the next `pump`.
    pub fn handle_event(&mut self, event: InputEvent) {
        // The hit test needs the layout of the current tree.
        self.with_core(|vm, core| core.update_layout(vm));
        match event {
            InputEvent::PointerMove { x, y } => {
                let to = self.element_at(x, y);
                self.set_hover(to);
                if let Some(t) = to {
                    let pressed = self.pressed;
                    self.dispatch_event(t, DomEvent::pointer("PointerEvent", "pointermove", x, y, PointerButton::Primary, pressed));
                    if self.dom().is_connected(t) {
                        self.dispatch_event(t, DomEvent::pointer("MouseEvent", "mousemove", x, y, PointerButton::Primary, pressed));
                    }
                }
            }
            InputEvent::PointerLeave => self.set_hover(None),
            InputEvent::PointerDown { x, y, button } => {
                let to = self.element_at(x, y);
                self.set_hover(to);
                let Some(t) = to else { return };
                if button == PointerButton::Primary {
                    let old = self.dom().document_data().active;
                    self.set_chain(old, ElementState::ACTIVE, false);
                    self.set_chain(to, ElementState::ACTIVE, true);
                    self.engine_mut().vm().document_data_mut().active = to;
                    self.pressed = true;
                }
                self.dispatch_event(t, DomEvent::pointer("PointerEvent", "pointerdown", x, y, button, true));
                let go = !self.dom().is_connected(t) || self.dispatch_event(t, DomEvent::pointer("MouseEvent", "mousedown", x, y, button, true));
                // ==== default action ==== (pointer down: the focus moves; the caret and the selection start here)
                if go && button == PointerButton::Primary {
                    let dom = self.dom();
                    let mut focus = Some(t).filter(|n| dom.is_connected(*n));
                    while let Some(f) = focus.filter(|f| !js::events::focusable(dom, *f)) {
                        focus = dom.parent_element(f);
                    }
                    self.task(move |vm| js::events::set_focus(vm, focus, true));
                }
            }
            InputEvent::PointerUp { x, y, button } => {
                let to = self.element_at(x, y);
                let pressed = if button == PointerButton::Primary {
                    self.pressed = false;
                    let p = self.dom().document_data().active;
                    self.set_chain(p, ElementState::ACTIVE, false);
                    self.engine_mut().vm().document_data_mut().active = None;
                    p
                } else {
                    None
                };
                let Some(t) = to else { return };
                self.dispatch_event(t, DomEvent::pointer("PointerEvent", "pointerup", x, y, button, false));
                if self.dom().is_connected(t) {
                    self.dispatch_event(t, DomEvent::pointer("MouseEvent", "mouseup", x, y, button, false));
                }
                if pressed == Some(t) && self.dom().is_connected(t) {
                    // The default action of the click is in `after_task` ("default action").
                    self.dispatch_event(t, DomEvent::pointer("PointerEvent", "click", x, y, button, false));
                }
            }
            InputEvent::Wheel { x, y, dx, dy } => {
                let go = match self.element_at(x, y) {
                    Some(t) => self.dispatch_event(
                        t,
                        DomEvent::pointer("WheelEvent", "wheel", x, y, PointerButton::Primary, false)
                            .with("deltaX", EventField::Number(dx as f64))
                            .with("deltaY", EventField::Number(dy as f64)),
                    ),
                    None => true,
                };
                // ==== default action ==== (wheel: scroll)
                if go {
                    self.wheel(x, y, dx, dy);
                }
            }
            InputEvent::KeyDown { key, modifiers } => {
                let go = match self.key_target() {
                    Some(t) => self.dispatch_event(t, DomEvent::keyboard("keydown", &key, modifiers)),
                    None => true,
                };
                // ==== default action ==== (key down: scroll; text editing and the move of the focus start here)
                if !go {
                    return;
                }
                let line = 40.0;
                let page = (self.core().viewport.height * 0.9).max(line);
                let x = self.core().scroll.x;
                match key {
                    Key::ArrowUp => self.scroll_by(0.0, -line),
                    Key::ArrowDown => self.scroll_by(0.0, line),
                    Key::ArrowLeft => self.scroll_by(-line, 0.0),
                    Key::ArrowRight => self.scroll_by(line, 0.0),
                    Key::PageUp => self.scroll_by(0.0, -page),
                    Key::PageDown | Key::Space => self.scroll_by(0.0, page),
                    Key::Home => self.scroll_to(x, 0.0),
                    Key::End => self.scroll_to(x, f32::MAX),
                    _ => {}
                }
            }
            InputEvent::KeyUp { key, modifiers } => {
                if let Some(t) = self.key_target() {
                    self.dispatch_event(t, DomEvent::keyboard("keyup", &key, modifiers));
                }
            }
            InputEvent::Text(text) => {
                // ==== default action ==== (text: the text goes into the control with the focus)
                // This is the smallest form of text input: the text goes to the end of the value. The caret, the
                // selection, and the keys that delete belong to the text editing code.
                let dom = self.dom();
                let Some(t) = dom.document_data().focus.filter(|f| dom.is_connected(*f)) else { return };
                let editable = dom.is_html(t, "textarea")
                    || (dom.is_html(t, "input")
                        && matches!(dom.attr(t, "type").unwrap_or("text"), "text" | "password" | "email" | "search" | "tel" | "url" | "number"));
                if !editable || dom.state(t).contains(ElementState::DISABLED) || dom.has_attr(t, "readonly") {
                    return;
                }
                let input = |kind: &str, cancelable: bool| {
                    DomEvent::new(kind, true, cancelable)
                        .interface("InputEvent")
                        .with("data", EventField::Text(text.clone()))
                        .with("inputType", EventField::Text("insertText".to_string()))
                };
                if !self.dispatch_event(t, input("beforeinput", true)) || !self.dom().is_connected(t) {
                    return;
                }
                let dom = self.engine_mut().vm();
                let value = dom.control_value(t) + &text;
                dom.set_control_value(t, &value);
                self.dispatch_event(t, input("input", false));
            }
        }
    }
}

/// Reads one file through the Network interface and waits for it. The module loader of the engine is synchronous.
/// A network that does not answer in its `poll` gives an error.
fn fetch_now(network: &RefCell<Box<dyn Network>>, backlog: &RefCell<VecDeque<(RequestId, NetworkEvent)>>, next: &Cell<u32>, url: &str) -> Result<Vec<u8>, String> {
    if let Some(bytes) = data_url(url) {
        return Ok(bytes);
    }
    let id = RequestId(next.get());
    next.set(id.0 + 1);
    let mut network = network.borrow_mut();
    network.start(id, Request::get(url, ResourceKind::Script));
    let mut data = Vec::new();
    while let Some((got, event)) = network.poll() {
        if got != id {
            backlog.borrow_mut().push_back((got, event));
            continue;
        }
        match event {
            NetworkEvent::Response { status, .. } if !(200..300).contains(&status) && status != 0 => {
                network.cancel(id);
                return Err(format!("the status of {url} is {status}"));
            }
            NetworkEvent::Response { .. } => {}
            NetworkEvent::Data(bytes) => data.extend_from_slice(&bytes),
            NetworkEvent::Done => return Ok(data),
            NetworkEvent::Error(e) => return Err(e),
        }
    }
    network.cancel(id);
    Err(format!("the module {url} is not ready: the network did not answer at once"))
}

/// Makes the engine of a document: the DOM tree, the bindings, and the state of the page.
fn new_engine(mut core: Box<Core>, step_budget: u64) -> (Box<Engine>, Handle) {
    let mut engine = Box::new(Engine::new());
    if let Some(setup) = &mut core.engine_setup {
        setup(&mut engine);
    }
    let (network, backlog, next) = (core.network.clone(), core.backlog.clone(), core.next_request.clone());
    engine.set_module_loader(Box::new(move |specifier, referrer| {
        let url = resolve(referrer, specifier);
        let bytes = fetch_now(&network, &backlog, &next, &url)?;
        Ok((url, gloria_js::ModuleData::Bytes(bytes)))
    }));
    let vm = engine.vm();
    dom::install(vm);
    dom::state_mut(vm).page = Some(core);
    js::install(vm);
    let trampoline = js::window::trampoline(vm);
    let trampoline = vm.root(trampoline);
    engine.set_step_limit(step_budget);
    (engine, trampoline)
}
