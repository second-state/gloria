//! The embedding API: a page that a host loads, pumps, and paints.

use crate::css::cascade::{Origin, Stylist};
use crate::css::sheet::{parse_stylesheet, Device, MediaList, Stylesheet};
use crate::css::ua::{QUIRKS_CSS, UA_CSS};
use crate::dom::{Dom, ElementState, NodeId, QuirksMode};
use crate::geom::{Point, Rect, Size};
use crate::host::{Clock, Network, NetworkEvent, Request, RequestId, ResourceKind, TextHost};
use crate::layout::fragment::{self, Fragment};
use crate::layout::tree::{self, ImageInfo, Resources};
use crate::paint::build::{build, PaintInput};
use crate::paint::{DisplayList, Image, ImageId};
use crate::style::{BgImage, Cursor, PointerEvents, Position};
use crate::url;
use std::collections::HashMap;
use std::rc::Rc;

/// The size of the viewport in CSS pixels, and the number of device pixels for one CSS pixel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
    pub device_pixel_ratio: f32,
}

/// The interfaces that the host implements.
pub struct Hosts {
    pub text: Box<dyn TextHost>,
    pub network: Box<dyn Network>,
    pub clock: Box<dyn Clock>,
}

/// The result of `Page::pump`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pump {
    /// True if the display list changed in this call.
    pub needs_paint: bool,
    /// The time of the next timer in milliseconds of the Clock. There are no timers before the engine is connected.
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

/// One style sheet of the document, in document order. The sheets that it imports come before its own rules.
#[derive(Default)]
struct SheetSlot {
    sheet: Option<Rc<Stylesheet>>,
    imports: Vec<usize>,
}

enum Pending {
    Document,
    /// A style sheet for a slot. `media` applies to all its rules. `depth` is the number of `@import` steps.
    Sheet { slot: usize, media: Vec<Rc<MediaList>>, depth: u32 },
    Image,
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

/// The largest number of `@import` steps from a sheet of the document.
const MAX_IMPORT_DEPTH: u32 = 8;

pub struct Page {
    hosts: Hosts,
    viewport: Viewport,
    dom: Dom,
    url: String,
    base_url: String,
    title: String,
    ua_sheet: Rc<Stylesheet>,
    slots: Vec<SheetSlot>,
    top_slots: Vec<usize>,
    loads: HashMap<RequestId, Load>,
    next_request: u32,
    images: Vec<Image>,
    image_urls: HashMap<String, ImageState>,
    fragment: Option<Fragment>,
    list: DisplayList,
    content: Size,
    scroll: Point,
    scroll_offsets: HashMap<NodeId, Point>,
    style_dirty: bool,
    layout_dirty: bool,
    paint_dirty: bool,
    dirty: bool,
    seen_version: u64,
    hover: Option<NodeId>,
    active: Option<NodeId>,
    focus: Option<NodeId>,
}

struct PageResources<'a> {
    base: &'a str,
    urls: &'a HashMap<String, ImageState>,
}

impl Resources for PageResources<'_> {
    fn image(&self, src: &str) -> Option<ImageInfo> {
        match self.urls.get(&url::resolve(self.base, src)) {
            Some(ImageState::Ready(info)) => Some(*info),
            _ => None,
        }
    }
}

impl Page {
    pub fn new(hosts: Hosts, viewport: Viewport) -> Page {
        Page {
            hosts,
            viewport,
            dom: Dom::new(),
            url: String::new(),
            base_url: String::new(),
            title: String::new(),
            ua_sheet: Rc::new(parse_stylesheet(UA_CSS, false)),
            slots: Vec::new(),
            top_slots: Vec::new(),
            loads: HashMap::new(),
            next_request: 1,
            images: Vec::new(),
            image_urls: HashMap::new(),
            fragment: None,
            list: DisplayList::default(),
            content: Size::default(),
            scroll: Point::default(),
            scroll_offsets: HashMap::new(),
            style_dirty: false,
            layout_dirty: false,
            paint_dirty: false,
            dirty: false,
            seen_version: 0,
            hover: None,
            active: None,
            focus: None,
        }
    }

    fn cancel_loads(&mut self) {
        for (id, _) in self.loads.drain() {
            self.hosts.network.cancel(id);
        }
    }

    fn request(&mut self, url: &str, kind: ResourceKind, what: Pending) {
        let id = RequestId(self.next_request);
        self.next_request += 1;
        self.loads.insert(id, Load { what, url: url.to_string(), data: Vec::new() });
        self.hosts.network.start(id, Request::get(url, kind));
    }

    /// Starts the request for a document. The page changes when the response is complete.
    pub fn navigate(&mut self, url: &str) {
        self.cancel_loads();
        self.request(url, ResourceKind::Document, Pending::Document);
    }

    /// Parses a document now. The style sheets and the images load in `pump`.
    pub fn load_html(&mut self, html: &str, base_url: &str) {
        self.cancel_loads();
        self.dom = Dom::new();
        crate::html::parse_document(html, &mut self.dom);
        self.url = base_url.to_string();
        self.base_url = base_url.to_string();
        self.title.clear();
        self.slots.clear();
        self.top_slots.clear();
        self.images.clear();
        self.image_urls.clear();
        self.scroll = Point::default();
        self.scroll_offsets.clear();
        self.hover = None;
        self.active = None;
        self.focus = None;
        self.fragment = None;

        let nodes: Vec<NodeId> = self.dom.descendants(self.dom.document());
        // The first `base` element with an `href` gives the base URL.
        for &n in &nodes {
            if self.dom.is_html(n, "base") {
                if let Some(href) = self.dom.attr(n, "href") {
                    self.base_url = url::resolve(base_url, href);
                    break;
                }
            }
        }
        let quirk = self.dom.quirks_mode() == QuirksMode::Quirks;
        for &n in &nodes {
            if self.dom.is_html(n, "title") && self.title.is_empty() {
                self.title = self.dom.text_content(n).split_whitespace().collect::<Vec<_>>().join(" ");
            } else if self.dom.is_html(n, "style") {
                let media = self.media_of(n);
                let slot = self.new_slot(None);
                let css = self.dom.text_content(n);
                let base = self.base_url.clone();
                self.install_sheet(slot, &css, &base, media, 0, quirk);
            } else if self.dom.is_html(n, "link") {
                let rel = self.dom.attr(n, "rel").unwrap_or("").to_ascii_lowercase();
                let is_sheet = rel.split_ascii_whitespace().any(|t| t == "stylesheet")
                    && !rel.split_ascii_whitespace().any(|t| t == "alternate");
                let Some(href) = self.dom.attr(n, "href").filter(|h| is_sheet && !h.is_empty()) else { continue };
                let target = url::resolve(&self.base_url, href);
                let media = self.media_of(n);
                let slot = self.new_slot(None);
                self.load_sheet(slot, &target, media, 0);
            } else if self.dom.is_html(n, "img") || (self.dom.is_html(n, "input") && self.dom.attr(n, "type") == Some("image")) {
                if let Some(src) = self.dom.attr(n, "src").filter(|s| !s.is_empty()) {
                    let target = url::resolve(&self.base_url, src);
                    self.load_image(&target);
                }
            }
        }
        self.seen_version = self.dom.version();
        self.style_dirty = true;
    }

    fn media_of(&self, n: NodeId) -> Vec<Rc<MediaList>> {
        match self.dom.attr(n, "media") {
            Some(m) if !m.trim().is_empty() => vec![Rc::new(MediaList::parse_str(m))],
            _ => Vec::new(),
        }
    }

    fn new_slot(&mut self, parent: Option<usize>) -> usize {
        let slot = self.slots.len();
        self.slots.push(SheetSlot::default());
        match parent {
            Some(p) => self.slots[p].imports.push(slot),
            None => self.top_slots.push(slot),
        }
        slot
    }

    fn load_sheet(&mut self, slot: usize, target: &str, media: Vec<Rc<MediaList>>, depth: u32) {
        if let Some((_, bytes)) = url::decode_data_url(target) {
            let css = String::from_utf8_lossy(&bytes).into_owned();
            let quirk = self.dom.quirks_mode() == QuirksMode::Quirks;
            self.install_sheet(slot, &css, "", media, depth, quirk);
        } else {
            self.request(target, ResourceKind::StyleSheet, Pending::Sheet { slot, media, depth });
        }
    }

    /// Parses a style sheet into a slot and starts the loads of its imports.
    fn install_sheet(&mut self, slot: usize, css: &str, base: &str, media: Vec<Rc<MediaList>>, depth: u32, quirk: bool) {
        let mut sheet = parse_stylesheet(css, quirk);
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
        if let Some((_, bytes)) = url::decode_data_url(target) {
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

    fn finish(&mut self, load: Load, ok: bool) {
        match load.what {
            Pending::Document => {
                if ok {
                    let html = String::from_utf8_lossy(&load.data).into_owned();
                    self.load_html(&html, &load.url);
                }
            }
            Pending::Sheet { slot, media, depth } => {
                if ok {
                    let css = String::from_utf8_lossy(&load.data).into_owned();
                    let quirk = self.dom.quirks_mode() == QuirksMode::Quirks;
                    self.install_sheet(slot, &css, &load.url, media, depth, quirk);
                }
            }
            Pending::Image => {
                if ok {
                    self.install_image(&load.url, &load.data);
                } else {
                    self.image_urls.insert(load.url, ImageState::Failed);
                }
            }
        }
    }

    /// Handles the network events that are ready, then updates style, layout, and the display list.
    pub fn pump(&mut self) -> Pump {
        while let Some((id, event)) = self.hosts.network.poll() {
            match event {
                NetworkEvent::Response { status, url, .. } => {
                    if let Some(load) = self.loads.get_mut(&id) {
                        // The URL after redirects is the base of the resource. Images keep the URL that the page asked for.
                        if !matches!(load.what, Pending::Image) && !url.is_empty() {
                            load.url = url;
                        }
                        if !(200..300).contains(&status) && status != 0 {
                            self.hosts.network.cancel(id);
                            if let Some(load) = self.loads.remove(&id) {
                                self.finish(load, false);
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
                        self.finish(load, true);
                    }
                }
                NetworkEvent::Error(_) => {
                    if let Some(load) = self.loads.remove(&id) {
                        self.finish(load, false);
                    }
                }
            }
        }
        let needs_paint = self.update();
        Pump { needs_paint, next_timer: None, loading: self.is_loading() }
    }

    pub fn is_loading(&self) -> bool {
        !self.loads.is_empty()
    }

    fn flatten(&self, slot: usize, out: &mut Vec<Rc<Stylesheet>>) {
        for &i in &self.slots[slot].imports {
            self.flatten(i, out);
        }
        if let Some(s) = &self.slots[slot].sheet {
            out.push(s.clone());
        }
    }

    /// Runs the stages that are not current. Returns true if the display list changed.
    fn update(&mut self) -> bool {
        if self.dom.version() != self.seen_version {
            self.seen_version = self.dom.version();
            self.style_dirty = true;
        }
        if self.style_dirty {
            self.style_dirty = false;
            let device = Device {
                width: self.viewport.width,
                height: self.viewport.height,
                device_pixel_ratio: self.viewport.device_pixel_ratio,
            };
            let mut stylist = Stylist::new(device);
            stylist.add(Origin::UserAgent, self.ua_sheet.clone());
            if self.dom.quirks_mode() == QuirksMode::Quirks {
                stylist.add(Origin::UserAgent, Rc::new(parse_stylesheet(QUIRKS_CSS, true)));
            }
            let mut sheets = Vec::new();
            for &slot in &self.top_slots {
                self.flatten(slot, &mut sheets);
            }
            for sheet in sheets {
                stylist.add(Origin::Author, sheet);
            }
            stylist.style_document(&mut self.dom);
            // The background images of the computed styles.
            let mut wanted = Vec::new();
            for n in self.dom.descendants(self.dom.document()) {
                if let Some(BgImage::Url(u)) = self.dom.style(n).map(|s| &s.background_image) {
                    wanted.push(url::resolve(&self.base_url, u));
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
            self.fragment = tree::build(&self.dom, &resources)
                .map(|root| crate::layout::layout_document(&root, self.hosts.text.as_mut(), size));
            if let Some(f) = &self.fragment {
                crate::layout::store_rects(&mut self.dom, f);
                // `store_rects` writes layout slots, not the tree: the version is the same.
                let o = f.overflow();
                self.content = Size::new(o.right().max(size.width), o.bottom().max(size.height));
            } else {
                self.content = size;
            }
            self.scroll_to(self.scroll.x, self.scroll.y);
            self.paint_dirty = true;
        }
        if self.paint_dirty {
            self.paint_dirty = false;
            self.list = match &self.fragment {
                Some(f) => {
                    let base = &self.base_url;
                    let urls = &self.image_urls;
                    let images = &self.images;
                    let background = |u: &str| match urls.get(&url::resolve(base, u)) {
                        Some(ImageState::Ready(info)) => Some(*info),
                        _ => None,
                    };
                    let image_size = |id: ImageId| images.get(id.0 as usize).map(|i| (i.width, i.height));
                    let input = PaintInput {
                        dom: &self.dom,
                        background: &background,
                        image_size: &image_size,
                        scroll: self.scroll,
                        scroll_offsets: &self.scroll_offsets,
                        viewport: Size::new(self.viewport.width, self.viewport.height),
                    };
                    build(f, &input)
                }
                None => DisplayList::default(),
            };
            self.dirty = true;
            return true;
        }
        false
    }

    /// The display list of the last `pump`. Its coordinates are CSS pixels in the viewport.
    pub fn display_list(&self) -> &DisplayList {
        &self.list
    }

    /// The region of the viewport that changed since the last call. It is the full viewport after each change.
    pub fn take_dirty(&mut self) -> Option<Rect> {
        if std::mem::take(&mut self.dirty) {
            Some(Rect::new(0.0, 0.0, self.viewport.width, self.viewport.height))
        } else {
            None
        }
    }

    pub fn image(&self, id: ImageId) -> Option<&Image> {
        self.images.get(id.0 as usize)
    }

    pub fn set_viewport(&mut self, viewport: Viewport) {
        if viewport != self.viewport {
            self.viewport = viewport;
            // Media queries and viewport units read the viewport.
            self.style_dirty = true;
        }
    }

    pub fn viewport(&self) -> Viewport {
        self.viewport
    }

    pub fn scroll_offset(&self) -> Point {
        self.scroll
    }

    pub fn scroll_to(&mut self, x: f32, y: f32) {
        let max_x = (self.content.width - self.viewport.width).max(0.0);
        let max_y = (self.content.height - self.viewport.height).max(0.0);
        let to = Point::new(x.clamp(0.0, max_x), y.clamp(0.0, max_y));
        if to != self.scroll {
            self.scroll = to;
            self.paint_dirty = true;
        }
    }

    pub fn scroll_by(&mut self, dx: f32, dy: f32) {
        self.scroll_to(self.scroll.x + dx, self.scroll.y + dy);
    }

    /// The size of the scrollable area of the page.
    pub fn content_size(&self) -> Size {
        self.content
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn dom(&self) -> &Dom {
        &self.dom
    }

    /// The layout tree as text, for tests.
    pub fn dump_layout(&self) -> String {
        match &self.fragment {
            Some(f) => fragment::dump(f, &self.dom),
            None => String::new(),
        }
    }

    /// The boxes at a point of the viewport, from the viewport box to the deepest box.
    /// The search uses the tree order: a later sibling is above an earlier one. It does not read `z-index`.
    fn hit_path(&self, x: f32, y: f32) -> Vec<Hit> {
        fn walk(page: &Page, f: &Fragment, off: Point, x: f32, y: f32, top: bool, out: &mut Vec<Hit>) -> bool {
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
                Some(_) if viewport => page.scroll,
                Some(b) => b.node.and_then(|n| page.scroll_offsets.get(&n)).copied().unwrap_or_default(),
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
                if walk(page, c, child_off, x, y, false, out) {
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
        if let Some(f) = &self.fragment {
            if !walk(self, f, Point::default(), x, y, true, &mut out) {
                out.clear();
            }
        }
        out
    }

    /// The deepest node at a point of the viewport.
    pub fn hit_test(&self, x: f32, y: f32) -> Option<NodeId> {
        self.hit_path(x, y).iter().rev().find_map(|h| h.node)
    }

    /// The cursor for a point of the viewport. `cursor: auto` gives the cursor of a link, of a text field, or the default.
    pub fn cursor_at(&self, x: f32, y: f32) -> Cursor {
        let Some(mut n) = self.hit_test(x, y) else { return Cursor::Default };
        if !self.dom.is_element(n) {
            match self.dom.parent_element(n) {
                Some(p) => n = p,
                None => return Cursor::Default,
            }
        }
        match self.dom.style(n).map(|s| s.cursor) {
            Some(Cursor::Auto) | None => {}
            Some(c) => return c,
        }
        let mut cur = Some(n);
        while let Some(e) = cur {
            if self.dom.is_html(e, "a") && self.dom.has_attr(e, "href") {
                return Cursor::Pointer;
            }
            cur = self.dom.parent_element(e);
        }
        let text_field = self.dom.is_html(n, "textarea")
            || (self.dom.is_html(n, "input")
                && !matches!(
                    self.dom.attr(n, "type").unwrap_or("text"),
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
        if self.dom.is_element(n) {
            Some(n)
        } else {
            self.dom.parent_element(n)
        }
    }

    fn set_chain(&mut self, from: Option<NodeId>, state: ElementState, on: bool) {
        let mut cur = from;
        while let Some(n) = cur {
            self.dom.set_state(n, state, on);
            cur = self.dom.parent_element(n);
        }
    }

    fn set_hover(&mut self, to: Option<NodeId>) {
        if self.hover != to {
            self.set_chain(self.hover, ElementState::HOVER, false);
            self.set_chain(to, ElementState::HOVER, true);
            self.hover = to;
        }
    }

    fn click(&mut self, target: NodeId) {
        if !self.dom.is_html(target, "input") || self.dom.state(target).contains(ElementState::DISABLED) {
            return;
        }
        match self.dom.attr(target, "type") {
            Some("checkbox") => {
                let on = self.dom.state(target).contains(ElementState::CHECKED);
                self.dom.set_state(target, ElementState::CHECKED, !on);
            }
            Some("radio") => {
                // The other radio buttons with the same name in the document become unchecked.
                if let Some(name) = self.dom.attr(target, "name").map(str::to_string) {
                    let others: Vec<NodeId> = self
                        .dom
                        .descendants(self.dom.document())
                        .into_iter()
                        .filter(|n| {
                            self.dom.is_html(*n, "input")
                                && self.dom.attr(*n, "type") == Some("radio")
                                && self.dom.attr(*n, "name") == Some(name.as_str())
                        })
                        .collect();
                    for n in others {
                        self.dom.set_state(n, ElementState::CHECKED, false);
                    }
                }
                self.dom.set_state(target, ElementState::CHECKED, true);
            }
            _ => {}
        }
    }

    /// Scrolls the deepest scroll container at the point that can move in the direction, or the viewport.
    fn wheel(&mut self, x: f32, y: f32, dx: f32, dy: f32) {
        let path = self.hit_path(x, y);
        for hit in path.iter().rev() {
            let (Some(node), Some(max)) = (hit.node, hit.max_scroll) else { continue };
            let old = self.scroll_offsets.get(&node).copied().unwrap_or_default();
            let new = Point::new((old.x + dx).clamp(0.0, max.x), (old.y + dy).clamp(0.0, max.y));
            if new != old {
                self.scroll_offsets.insert(node, new);
                self.paint_dirty = true;
                return;
            }
        }
        self.scroll_by(dx, dy);
    }

    /// Handles one input event. The changes show after the next `pump`.
    pub fn handle_event(&mut self, event: InputEvent) {
        match event {
            InputEvent::PointerMove { x, y } => {
                let to = self.element_at(x, y);
                self.set_hover(to);
            }
            InputEvent::PointerLeave => self.set_hover(None),
            InputEvent::PointerDown { x, y, button } => {
                let to = self.element_at(x, y);
                self.set_hover(to);
                if button != PointerButton::Primary {
                    return;
                }
                self.set_chain(self.active, ElementState::ACTIVE, false);
                self.set_chain(to, ElementState::ACTIVE, true);
                self.active = to;
                if self.focus != to {
                    if let Some(old) = self.focus {
                        self.dom.set_state(old, ElementState::FOCUS, false);
                    }
                    if let Some(new) = to {
                        self.dom.set_state(new, ElementState::FOCUS, true);
                    }
                    self.focus = to;
                }
            }
            InputEvent::PointerUp { x, y, button } => {
                if button != PointerButton::Primary {
                    return;
                }
                let to = self.element_at(x, y);
                let pressed = self.active.take();
                self.set_chain(pressed, ElementState::ACTIVE, false);
                if let (Some(a), Some(b)) = (pressed, to) {
                    if a == b {
                        self.click(a);
                    }
                }
            }
            InputEvent::Wheel { x, y, dx, dy } => self.wheel(x, y, dx, dy),
            InputEvent::KeyDown { key, .. } => {
                let line = 40.0;
                let page = (self.viewport.height * 0.9).max(line);
                match key {
                    Key::ArrowUp => self.scroll_by(0.0, -line),
                    Key::ArrowDown => self.scroll_by(0.0, line),
                    Key::ArrowLeft => self.scroll_by(-line, 0.0),
                    Key::ArrowRight => self.scroll_by(line, 0.0),
                    Key::PageUp => self.scroll_by(0.0, -page),
                    Key::PageDown | Key::Space => self.scroll_by(0.0, page),
                    Key::Home => self.scroll_to(self.scroll.x, 0.0),
                    Key::End => self.scroll_to(self.scroll.x, f32::MAX),
                    _ => {}
                }
            }
            InputEvent::KeyUp { .. } | InputEvent::Text(_) => {}
        }
    }
}
