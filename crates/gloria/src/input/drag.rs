//! Drag and drop (HTML Standard, section 6.11). The rules are in docs/browser-design.md, section 7, "Drag and drop".
//!
//! One operation runs at a time. It starts in the page, with a press of the mouse on the selection, on a link, on an
//! image, or on an element with `draggable=true`, or it comes from the host (`Page::drag_over`). The state is in Rust,
//! and the data of the operation is text and bytes: no object of a document goes to another document.

use super::{edit, text_control_kind, PickedFile, TextInputKind};
use crate::budget::Charge;
use crate::dom::{DomTree, NodeId, Pos};
use crate::editing as doc;
use crate::forms;
use crate::geom::Point;
use crate::js::drag::{Access, Fire, Fired};
use crate::js::editing::Edit;
use crate::page::{DocOrigin, DomEvent, EventField, InputEvent, Key, Page, PointerButton};

/// The time in milliseconds between two `dragover` events while the pointer does not move.
const STEP_TIME: f64 = 350.0;

/// The operation of a drop (`dropEffect`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DropEffect {
    /// The place takes no drop.
    #[default]
    None,
    Copy,
    Link,
    Move,
}

impl DropEffect {
    pub(crate) fn name(self) -> &'static str {
        match self {
            DropEffect::None => "none",
            DropEffect::Copy => "copy",
            DropEffect::Link => "link",
            DropEffect::Move => "move",
        }
    }

    pub(crate) fn of_name(name: &str) -> DropEffect {
        match name {
            "copy" => DropEffect::Copy,
            "link" => DropEffect::Link,
            "move" => DropEffect::Move,
            _ => DropEffect::None,
        }
    }

    /// True if `effectAllowed` permits the operation.
    fn allowed_by(self, allowed: &str) -> bool {
        match self {
            DropEffect::None => false,
            DropEffect::Copy => matches!(allowed, "copy" | "copyLink" | "copyMove" | "all" | "uninitialized"),
            DropEffect::Link => matches!(allowed, "link" | "copyLink" | "linkMove" | "all" | "uninitialized"),
            DropEffect::Move => matches!(allowed, "move" | "copyMove" | "linkMove" | "all" | "uninitialized"),
        }
    }

    /// The value of `dropEffect` before the listeners of a `dragenter` or a `dragover` event run.
    fn initial(allowed: &str) -> DropEffect {
        match allowed {
            "none" => DropEffect::None,
            "link" | "linkMove" => DropEffect::Link,
            "move" => DropEffect::Move,
            _ => DropEffect::Copy,
        }
    }
}

/// The data of a drag from outside of the page (`Page::drag_over`, `Page::drop_content`).
#[derive(Clone, Debug, Default)]
pub struct DragContent {
    /// The strings with their formats: `text/plain`, `text/html`, `text/uri-list`, or another MIME type. One string
    /// for each format.
    pub data: Vec<(String, String)>,
    pub files: Vec<PickedFile>,
}

impl DragContent {
    fn get(&self, format: &str) -> Option<&str> {
        self.data.iter().find(|(f, _)| f == format).map(|(_, text)| text.as_str())
    }

    /// The formats and the types of the files, without the data.
    fn outline(&self) -> DragContent {
        DragContent {
            data: self.data.iter().map(|(f, _)| (f.clone(), String::new())).collect(),
            files: self.files.iter().map(|f| PickedFile { mime_type: f.mime_type.clone(), ..PickedFile::default() }).collect(),
        }
    }

    /// True if an element that takes text takes the data. `rich`: the element takes HTML too.
    fn has_text(&self, rich: bool) -> bool {
        self.get("text/plain").or(self.get("text/uri-list")).is_some() || (rich && self.get("text/html").is_some())
    }
}

/// What a press can drag.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum What {
    /// An element with `draggable=true`.
    Element,
    Link,
    Image,
    /// The selection of the document, or the selection of a text control.
    Selection,
    Control,
}

/// A press of the primary button that can start a drag.
pub(crate) struct Press {
    at: Point,
    /// The target of the `dragstart` event.
    pub node: NodeId,
    what: What,
}

impl Press {
    /// True if the press changes no selection.
    pub(crate) fn keeps_selection(&self) -> bool {
        matches!(self.what, What::Element | What::Selection | What::Control)
    }

    pub(super) fn is_element(&self) -> bool {
        self.what == What::Element
    }

    /// The distance that starts the drag, as in Chrome: a click on a link can move more.
    fn distance(&self) -> f32 {
        match self.what {
            What::Link => 40.0,
            What::Image => 5.0,
            _ => 3.0,
        }
    }
}

/// An element, or a text node, of the document of a frame.
#[derive(Clone, Copy, PartialEq)]
struct Place {
    frame: u32,
    /// `Core::doc_id` of the document: a new document can have a node with the same id.
    doc: u64,
    node: NodeId,
}

struct Source {
    place: Place,
    origin: DocOrigin,
    /// The text control or the editing host that loses the selection if the drop moves it.
    editable: Option<NodeId>,
    selection: bool,
}

/// The drag and drop operation that runs now.
pub(crate) struct Operation {
    /// `None`: the drag comes from outside of the page.
    source: Option<Source>,
    /// The node of the source was in a heap that went away.
    source_gone: bool,
    content: DragContent,
    /// The part of the Blob budget of the source document that `content` takes.
    _charge: Option<Charge>,
    allowed: &'static str,
    target: Option<Place>,
    /// The operation that a drop does now.
    effect: DropEffect,
    /// The last place of the pointer in the viewport of the page.
    at: Point,
    /// The time of the next step if the pointer does not move.
    pub(crate) next: f64,
    /// The nodes that a step uses after an event: a listener can remove them, and then only this list keeps them.
    held: Vec<NodeId>,
}

impl Operation {
    /// True if the drag started in the page.
    pub(crate) fn is_internal(&self) -> bool {
        self.source.is_some()
    }

    pub(crate) fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        let source = self.source.as_ref().filter(|_| !self.source_gone);
        [source.map(|s| s.place.node), source.and_then(|s| s.editable), self.target.map(|t| t.node)].into_iter().flatten().chain(self.held.iter().copied())
    }

    /// The document of the page goes away, and its heap with it: the operation forgets its nodes. An operation that
    /// started in the page has no data now, and it ends at the next event of the pointer.
    pub(crate) fn forget_nodes(&mut self) {
        (self.target, self.effect) = (None, DropEffect::None);
        self.held.clear();
        if self.is_internal() {
            self.source_gone = true;
            self.content = DragContent::default();
            self._charge = None;
        }
    }
}

/// The place in a document where dropped text goes.
enum Into {
    Control(NodeId, usize),
    Host(NodeId, Pos),
    Files(NodeId),
}

fn drag_event(kind: &str, at: Point, pressed: bool, related: Option<NodeId>) -> DomEvent {
    let mut e = DomEvent::pointer("DragEvent", kind, at.x, at.y, PointerButton::Primary, pressed).with("relatedTarget", EventField::Node(related));
    if matches!(kind, "dragleave" | "dragend") {
        for (name, value) in &mut e.fields {
            if *name == "cancelable" {
                *value = EventField::Bool(false);
            }
        }
    }
    e
}

impl Page {
    // ---- The press ----

    /// What a press of the primary button at a point can drag. `to` is the element at the point.
    pub(crate) fn drag_press(&mut self, to: NodeId, at: Point, count: u32) -> Option<Press> {
        if count == 1 && !self.input.modifiers.shift {
            if let Some((node, what)) = self.selection_hit(to, at) {
                return Some(Press { at, node, what });
            }
        }
        let mut cur = Some(to);
        while let Some(n) = cur {
            let dom = &self.dom;
            // The pointer selects the text of a text control, moves the thumb of a slider, and so on.
            if ["input", "textarea", "select"].iter().any(|name| dom.is_html(n, name)) {
                return None;
            }
            match dom.style(n).map_or(crate::style::UserDrag::Auto, |s| s.user_drag) {
                crate::style::UserDrag::Auto => {}
                crate::style::UserDrag::Element => return Some(Press { at, node: n, what: What::Element }),
                crate::style::UserDrag::None => {
                    cur = dom.flat_parent_element(n);
                    continue;
                }
            }
            match dom.attr(n, "draggable").map(str::to_ascii_lowercase).as_deref() {
                Some("true") if dom.element(n).is_some_and(|e| e.name.ns == html5ever::ns!(html)) => return Some(Press { at, node: n, what: What::Element }),
                Some("false") => {}
                _ if doc::is_editable(dom, n) => {}
                _ if dom.is_html(n, "img") && dom.has_attr(n, "src") => return Some(Press { at, node: n, what: What::Image }),
                _ if !dom.is_html(n, "area") && crate::navigate::link_href(dom, n).is_some() => return Some(Press { at, node: n, what: What::Link }),
                _ => {}
            }
            cur = dom.flat_parent_element(n);
        }
        None
    }

    /// The target of the `dragstart` event if the point is on selected text.
    pub(super) fn selection_hit(&mut self, to: NodeId, at: Point) -> Option<(NodeId, What)> {
        if let Some(kind) = text_control_kind(&self.dom, to) {
            let selected = self.dom.document_data().focus == Some(to) && kind != TextInputKind::Password;
            return (selected && self.in_control_selection(to, at)).then_some((to, What::Control));
        }
        if self.dom.document_data().focus.is_some_and(|n| text_control_kind(&self.dom, n).is_some()) {
            return None;
        }
        let (start, end, _) = doc::range(&self.dom)?;
        if start == end {
            return None;
        }
        self.update_layout();
        let map = self.selection_map()?;
        let host = self.c.hosts.text.get_mut().as_mut();
        for part in map.range_parts(&self.dom, host, start, end) {
            let hit = match part.text {
                Some((a, b)) => map.text_parts(&self.dom, host, part.node, (part.src.0 + a, part.src.0 + b)).iter().any(|r| r.contains(at.x, at.y)),
                None => map.box_rect(part.node).is_some_and(|r| r.contains(at.x, at.y)),
            };
            if hit {
                return Some((part.node, What::Selection));
            }
        }
        None
    }

    /// True if a point is on the selected text of a text control.
    fn in_control_selection(&mut self, n: NodeId, at: Point) -> bool {
        let value = self.dom.control_value(n);
        let (a, b) = self.dom.selection(n);
        let (a, b) = (edit::floor_boundary(&value, a.min(b)), edit::floor_boundary(&value, a.max(b)));
        let Some(here) = self.text_offset_at(n, at.x, at.y).filter(|_| a < b) else { return false };
        let Some((layout, content)) = self.box_of(n).and_then(|g| Some((self.text_layout(n, &g)?.0, g.content()))) else { return false };
        let x = at.x - content.x + self.dom.scroll_offset(n).x;
        let host = self.c.hosts.text.get_mut().as_mut();
        let mut place = |offset: usize| layout.place(host, layout.to_display(offset)).1;
        // The nearest boundary can be an end of the selection: then the side of the end decides.
        (a < here && here < b) || (here == a && place(a) <= x) || (here == b && x <= place(b))
    }

    /// The release of a press on the selection without a drag: the selection goes away, as after a click.
    pub(crate) fn release_drag_press(&mut self) {
        let Some(press) = self.input.press.take() else { return };
        match press.what {
            What::Control => {
                self.begin_selection(press.node, press.at.x, press.at.y, 1);
                self.input.drag = None;
            }
            What::Selection => {
                self.dom.document_data_mut().edits.end_group();
                self.update_layout();
                let to = self.element_at(press.at.x, press.at.y);
                let pos = self.document_position(press.at, to);
                self.set_user_selection(pos.map(|p| (p, p)));
            }
            _ => {}
        }
    }

    fn document_position(&mut self, at: Point, within: Option<NodeId>) -> Option<Pos> {
        let map = self.selection_map()?;
        map.position_at(&self.dom, self.c.hosts.text.get_mut().as_mut(), at.x, at.y, within, false)
    }

    // ---- The start ----

    /// Starts a drag if the pointer moved far enough from a press that can start one. The current frame is the frame
    /// of the press. Returns true if an operation runs now.
    pub(crate) fn start_drag(&mut self, to: Point) -> bool {
        let far = |p: &Press| (to.x - p.at.x).abs() >= p.distance() || (to.y - p.at.y).abs() >= p.distance();
        let Some(press) = self.input.press.take_if(|p| far(p)) else { return false };
        if self.dnd.is_some() || !self.dom.is_connected(press.node) {
            return false;
        }
        let editable = match press.what {
            What::Control => self.editable_focus().filter(|n| *n == press.node),
            What::Selection => self.editing_focus(),
            _ => None,
        };
        // A listener of `dragstart` can remove the two nodes.
        self.hold(&[Some(press.node), editable].into_iter().flatten().collect::<Vec<_>>());
        let content = self.default_content(&press);
        let event = drag_event("dragstart", press.at, true, None);
        let fire = Fire { target: press.node, event, access: Access::Write, effect: DropEffect::None, allowed: "uninitialized", content, files_to: None };
        let Some(fired) = self.fire_drag(fire).filter(|f| f.go) else { return false };
        if !self.dom.is_connected(press.node) {
            return false;
        }
        let editable = editable.filter(|n| self.dom.is_connected(*n));
        let place = Place { frame: self.frame, doc: self.c.doc_id, node: press.node };
        let selection = matches!(press.what, What::Selection | What::Control);
        self.dnd = Some(Operation {
            source: Some(Source { place, origin: self.c.origin.clone(), editable, selection }),
            source_gone: false,
            content: fired.content,
            _charge: fired.charge,
            allowed: fired.allowed,
            target: None,
            effect: DropEffect::None,
            at: to,
            next: self.c.hosts.clock.now() + STEP_TIME,
            held: Vec::new(),
        });
        // The press ends without a click: the operation has the pointer now. The operation keeps its nodes. The
        // events of a finger end in `touch_move`.
        if !self.touch_holds() {
            self.handle_local(InputEvent::PointerCancel);
        }
        true
    }

    /// The data that the page gives to a drag before the `dragstart` event.
    fn default_content(&self, press: &Press) -> DragContent {
        let dom = &self.dom;
        let n = press.node;
        let mut data = Vec::new();
        let mut add = |format: &str, text: String| {
            if !text.is_empty() {
                data.push((format.to_string(), text));
            }
        };
        match press.what {
            What::Control => add("text/plain", self.selected_text_local()),
            What::Selection => {
                add("text/html", self.selected_html_local());
                add("text/plain", self.selected_text_local());
            }
            _ => {
                let url = |value: Option<&str>| {
                    let value = value.map(|v| crate::navigate::resolve(&self.c.base_url, crate::ascii::trim_c0_space(v)))?;
                    let mut quoted = String::new();
                    crate::html::escape(&value, true, &mut quoted);
                    Some((value, quoted))
                };
                if let Some((url, quoted)) = url(crate::navigate::link_href(dom, n)) {
                    let content = doc::html_of(dom, Pos::new(n, 0), Pos::new(n, dom.children(n).count()));
                    add("text/uri-list", url.clone());
                    add("text/plain", url);
                    add("text/html", format!("<a href=\"{quoted}\">{content}</a>"));
                } else if let Some((url, quoted)) = url(dom.attr(n, "src")).filter(|_| dom.is_html(n, "img")) {
                    let mut alt = String::new();
                    crate::html::escape(dom.attr(n, "alt").unwrap_or(""), true, &mut alt);
                    add("text/uri-list", url);
                    add("text/html", format!("<img src=\"{quoted}\" alt=\"{alt}\">"));
                }
            }
        }
        DragContent { data, files: Vec::new() }
    }

    // ---- The steps ----

    /// Dispatches one event of the operation in the current frame.
    fn fire_drag(&mut self, fire: Fire) -> Option<Fired> {
        self.dom.document_data_mut().pinned.push(fire.target);
        let size = fire.content.files.iter().map(|f| f.bytes.len()).sum();
        self.make_blob_room(size);
        let out = self.task(move |vm| crate::js::drag::fire(vm, fire)).flatten();
        self.update_layout();
        out
    }

    /// Runs `f` in the frame of a place, if the document and the node are still there. The point of the operation is in the
    /// viewport of that frame.
    fn at_place<T>(&mut self, place: Place, f: impl FnOnce(&mut Page, Point) -> T) -> Option<T> {
        let at = self.dnd.as_ref()?.at;
        let at = self.point_in_frame(place.frame, at)?;
        self.in_frame(place.frame, |page| (page.c.doc_id == place.doc && page.dom.is_connected(place.node)).then(|| f(page, at))).flatten()
    }

    /// A point of the viewport of the page in the viewport of a frame.
    pub(super) fn point_in_frame(&mut self, id: u32, at: Point) -> Option<Point> {
        let mut at = at;
        let mut id = id;
        while id != 0 {
            let (element, parent) = self.c.frames.iter().find(|f| f.id == id).map(|f| (f.element, f.parent))?;
            let origin = self.in_frame(parent, |page| page.box_of(element).map(|g| g.content()))??;
            at = Point::new(at.x - origin.x, at.y - origin.y);
            id = parent;
        }
        Some(at)
    }

    /// Dispatches an event with the protected data at a place. `None`: no element is there, or nothing listens.
    fn fire_protected(&mut self, place: Place, kind: &'static str, pressed: bool, related: Option<NodeId>, effect: DropEffect, allowed: &'static str) -> Option<Fired> {
        let content = self.dnd.as_ref()?.content.outline();
        self.at_place(place, |page, at| {
            if !crate::js::events::hears(&page.dom, place.node, kind) {
                return None;
            }
            let event = drag_event(kind, at, pressed, related);
            page.fire_drag(Fire { target: place.node, event, access: Access::Protected, effect, allowed, content, files_to: None })
        })
        .flatten()
    }

    /// The element under the pointer that can take the drop, and its frame. A drag that started in the page goes
    /// only to the documents with the origin of its document: a page cannot take data out of a frame of another
    /// origin with a drag of the user, and it cannot put data into such a frame (as in Chrome).
    fn drag_hit(&mut self, at: Point) -> Option<Place> {
        self.update_layout();
        if let Some((id, _, at)) = self.frame_at(at.x, at.y) {
            return self.in_frame(id, |page| page.drag_hit(at)).flatten();
        }
        let node = self.element_at(at.x, at.y)?;
        let ok = self.dnd.as_ref()?.source.as_ref().is_none_or(|s| s.origin.same(&self.c.origin));
        ok.then_some(Place { frame: self.frame, doc: self.c.doc_id, node })
    }

    /// One step of the operation: the events for the place of the pointer. The current frame is the frame of the page.
    pub(crate) fn drag_step(&mut self, at: Point) {
        let next = self.c.hosts.clock.now() + STEP_TIME;
        let Some(d) = self.dnd.as_mut() else { return };
        (d.at, d.next) = (at, next);
        let (source, old, allowed) = (d.source.as_ref().map(|s| s.place), d.target, d.allowed);
        // The document of the source went away.
        if source.is_some_and(|s| self.in_frame(s.frame, |page| page.c.doc_id) != Some(s.doc)) {
            self.end_drag(false);
            return;
        }
        if let Some(source) = source {
            self.fire_protected(source, "drag", true, None, DropEffect::None, allowed);
        }
        let shown = if allowed == "uninitialized" { "all" } else { allowed };
        let target = self.drag_hit(at);
        if target != old {
            // A new document of the same frame can have another origin: it gets no node of the old document.
            let related = |of: Option<Place>, other: Option<Place>| other.filter(|o| of.is_some_and(|t| (t.frame, t.doc) == (o.frame, o.doc))).map(|o| o.node);
            if let Some(d) = &mut self.dnd {
                d.target = target;
                d.held = old.iter().map(|o| o.node).collect();
            }
            if let Some(new) = target {
                self.fire_protected(new, "dragenter", true, related(target, old), DropEffect::initial(allowed), shown);
            }
            if let Some(old) = old {
                self.fire_protected(old, "dragleave", true, related(Some(old), target), DropEffect::None, shown);
            }
        }
        let mut effect = DropEffect::None;
        if let Some(place) = target {
            let fired = self.fire_protected(place, "dragover", true, None, DropEffect::initial(allowed), shown);
            effect = match fired {
                // A listener takes the drop.
                Some(f) if !f.go => f.effect,
                _ => self.at_place(place, |page, at| page.default_effect(place.node, at)).unwrap_or_default(),
            };
        }
        if let Some(d) = &mut self.dnd {
            d.held.clear();
            d.effect = if effect.allowed_by(allowed) { effect } else { DropEffect::None };
        }
    }

    /// The place where the page puts the data of a drop at an element, without a listener.
    fn drop_place(&mut self, node: NodeId, at: Point) -> Option<Into> {
        let d = self.dnd.as_ref()?;
        let (plain, rich, files) = (d.content.has_text(false), d.content.has_text(true), d.content.files.len());
        let locked = forms::is_disabled(&self.dom, node) || self.dom.has_attr(node, "readonly");
        if self.dom.is_html(node, "input") && forms::input_type(&self.dom, node) == "file" {
            let ok = !forms::is_disabled(&self.dom, node) && (files == 1 || (files > 1 && self.dom.has_attr(node, "multiple")));
            return ok.then_some(Into::Files(node));
        }
        if !rich {
            return None;
        }
        if text_control_kind(&self.dom, node).is_some() {
            let at = self.text_offset_at(node, at.x, at.y).filter(|_| plain && !locked)?;
            return Some(Into::Control(node, at));
        }
        let host = doc::editing_host(&self.dom, node)?;
        self.update_layout();
        let pos = self.document_position(at, Some(node))?;
        (doc::editing_host(&self.dom, pos.node) == Some(host)).then_some(Into::Host(host, pos))
    }

    /// The operation of a drop that no listener takes: a text control and an editing host take text, and a file control
    /// takes files. A selection of such an element moves; the Ctrl key or the Alt key copies it.
    fn default_effect(&mut self, node: NodeId, at: Point) -> DropEffect {
        let Some(into) = self.drop_place(node, at) else { return DropEffect::None };
        let Some(d) = &self.dnd else { return DropEffect::None };
        let source = d.source.as_ref().filter(|s| s.selection && s.place.frame == self.frame);
        // A drop of a selection on itself does nothing.
        let inside = source.is_some_and(|s| match into {
            Into::Control(n, at) => {
                let (a, b) = self.dom.selection(n);
                s.place.node == n && a.min(b) <= at && at <= a.max(b)
            }
            Into::Host(_, pos) => {
                let before = |a: Pos, b: Pos| doc::compare(&self.dom, a, b) != std::cmp::Ordering::Greater;
                self.dom.document_data().focus.is_none_or(|n| text_control_kind(&self.dom, n).is_none()) && doc::range(&self.dom).is_some_and(|(a, b, _)| before(a, pos) && before(pos, b))
            }
            Into::Files(_) => false,
        });
        if inside {
            return DropEffect::None;
        }
        let m = self.input.modifiers;
        let moves = d.source.as_ref().is_some_and(|s| s.editable.is_some()) && !m.ctrl && !m.alt && !matches!(into, Into::Files(_));
        let wanted = if moves { [DropEffect::Move, DropEffect::Copy] } else { [DropEffect::Copy, DropEffect::Move] };
        wanted.into_iter().find(|e| e.allowed_by(d.allowed)).unwrap_or_default()
    }

    // ---- The end ----

    /// The release of the button: the target gets the data. Returns the operation that the drop did.
    fn finish_drag(&mut self) -> DropEffect {
        let Some((place, mut effect, allowed)) = self.dnd.as_ref().map(|d| (d.target, d.effect, d.allowed)) else { return DropEffect::None };
        let Some(place) = place.filter(|_| effect != DropEffect::None) else {
            self.end_drag(true);
            return DropEffect::None;
        };
        let shown = if allowed == "uninitialized" { "all" } else { allowed };
        // The files go into the heap of the page. The strings can have two uses: the event and the default action.
        let Some(d) = &mut self.dnd else { return DropEffect::None };
        let files = std::mem::take(&mut d.content.files);
        d.content.files = files.iter().map(|f| PickedFile { mime_type: f.mime_type.clone(), ..PickedFile::default() }).collect();
        let content = DragContent { data: d.content.data.clone(), files };
        effect = self
            .at_place(place, |page, at| {
                let files_to = match page.drop_place(place.node, at) {
                    Some(Into::Files(n)) => Some(n),
                    _ => None,
                };
                let event = drag_event("drop", at, false, None);
                let fire = Fire { target: place.node, event, access: Access::Read, effect, allowed: shown, content, files_to };
                let Some(fired) = page.fire_drag(fire) else { return DropEffect::None };
                if !fired.go {
                    return if fired.effect.allowed_by(allowed) { fired.effect } else { DropEffect::None };
                }
                if fired.took_files {
                    page.fire_input_change(place.node);
                    return effect;
                }
                if page.dom.is_connected(place.node) && page.insert_dropped(place.node, at, effect == DropEffect::Move) {
                    return effect;
                }
                DropEffect::None
            })
            .unwrap_or_default();
        self.end_with(effect);
        effect
    }

    /// The operation ends without a drop. `events` is false if the document of the source went away.
    fn end_drag(&mut self, events: bool) {
        if let Some((target, allowed)) = self.dnd.as_ref().and_then(|d| Some((d.target?, d.allowed))) {
            let shown = if allowed == "uninitialized" { "all" } else { allowed };
            self.fire_protected(target, "dragleave", false, None, DropEffect::None, shown);
        }
        if events {
            self.end_with(DropEffect::None);
        } else {
            self.dnd = None;
        }
    }

    /// Dispatches the `dragend` event at the source. The operation is at its end.
    fn end_with(&mut self, effect: DropEffect) {
        if let Some((source, allowed)) = self.dnd.as_ref().and_then(|d| Some((d.source.as_ref()?.place, d.allowed))) {
            self.fire_protected(source, "dragend", false, None, effect, allowed);
        }
        self.dnd = None;
    }

    /// Puts the dropped text into the text control or the editing host at the point. With `moves`, the selection of
    /// the source goes away first. Returns false if no such element is there.
    fn insert_dropped(&mut self, node: NodeId, at: Point, moves: bool) -> bool {
        let Some(mut into) = self.drop_place(node, at) else { return false };
        let Some(d) = &mut self.dnd else { return false };
        match into {
            Into::Control(n, _) => d.held = vec![n],
            Into::Host(host, pos) => d.held = vec![host, pos.node],
            Into::Files(_) => return false,
        }
        let d = &*d;
        let url = || d.content.get("text/uri-list").and_then(|l| l.lines().find(|l| !l.is_empty() && !l.starts_with('#'))).map(str::to_string);
        let text = d.content.get("text/plain").map(str::to_string).or_else(url);
        let html = d.content.get("text/html").map(str::to_string);
        let source = d.source.as_ref().filter(|_| moves).and_then(|s| Some((s.place, s.editable?)));
        if let Some((place, editable)) = source {
            let here = place.frame == self.frame;
            let old = if here { self.selected_range() } else { None };
            let removed = self.in_frame(place.frame, |page| page.c.doc_id == place.doc && page.remove_dragged(editable)).unwrap_or(false);
            if removed && here {
                // The text before the place is shorter now.
                let (n, offset) = match &mut into {
                    Into::Control(n, offset) => (*n, offset),
                    Into::Host(_, pos) => (pos.node, &mut pos.offset),
                    Into::Files(_) => return false,
                };
                if let Some((_, start, end)) = old.filter(|(node, _, end)| *node == n && *offset >= *end) {
                    *offset -= end - start;
                }
            }
        }
        match into {
            Into::Control(n, offset) => {
                if !self.dom.is_connected(n) {
                    return true;
                }
                self.focus_element(Some(n), true);
                if self.editable_focus() != Some(n) {
                    return true;
                }
                let Some(text) = text else { return true };
                let offset = edit::floor_boundary(&self.dom.control_value(n), offset);
                self.dom.set_selection(n, offset, offset);
                let event = DomEvent::input("beforeinput", Some(&text), "insertFromDrop", true);
                if !self.dispatch_event(n, event) || self.editable_focus() != Some(n) {
                    return true;
                }
                self.insert_dropped_text(n, &text);
                true
            }
            Into::Host(host, pos) => {
                if !self.dom.is_connected(host) {
                    return true;
                }
                let focus = self.focus_target(host);
                self.focus_element(focus, false);
                let limit = match self.dom.text(pos.node) {
                    Some(text) => edit::floor_boundary(text, pos.offset.min(text.len())),
                    None => pos.offset.min(self.dom.children(pos.node).count()),
                };
                let mut pos = Pos::new(pos.node, limit);
                if !self.dom.is_connected(pos.node) {
                    pos = Pos::new(host, self.dom.children(host).count());
                }
                self.set_user_selection(Some((pos, pos)));
                let html = html.filter(|h| !h.is_empty() && !doc::plaintext_only(&self.dom, host));
                let edit = match (html, text) {
                    (Some(html), text) => Edit::Html { html, text: text.unwrap_or_default(), clean: true },
                    (None, Some(text)) => Edit::Text(text),
                    (None, None) => return true,
                };
                self.rich_edit(edit, "insertFromDrop");
                // The dropped content is the selection, if the place before it is still there.
                let end = self.dom.doc_selection().map(|(_, f)| f);
                let there = self.dom.is_connected(pos.node) && self.dom.text(pos.node).is_none_or(|t| pos.offset <= t.len());
                if let Some(end) = end.filter(|end| there && doc::compare(&self.dom, pos, *end) == std::cmp::Ordering::Less) {
                    self.set_user_selection(Some((pos, end)));
                }
                true
            }
            Into::Files(_) => false,
        }
    }

    /// The selection of the text control with the focus, or the selection of the document in one text node.
    fn selected_range(&self) -> Option<(NodeId, usize, usize)> {
        if let Some(n) = self.dom.document_data().focus.filter(|n| text_control_kind(&self.dom, *n).is_some()) {
            let (a, b) = self.dom.selection(n);
            return Some((n, a.min(b), a.max(b)));
        }
        let (start, end, _) = doc::range(&self.dom)?;
        (start.node == end.node).then_some((start.node, start.offset, end.offset))
    }

    /// Removes the selection that a drop moves. `editable` is its text control or its editing host.
    fn remove_dragged(&mut self, editable: NodeId) -> bool {
        if self.editable_focus() == Some(editable) {
            let event = DomEvent::input("beforeinput", None, "deleteByDrag", true);
            if !self.dispatch_event(editable, event) || self.editable_focus() != Some(editable) {
                return false;
            }
            return self.delete_dragged_text(editable);
        }
        let before = self.dom.doc_selection();
        self.editing_focus() == Some(editable) && self.delete_selection_by("deleteByDrag") && self.dom.doc_selection() != before
    }

    // ---- The events of the host ----

    /// The frame with a press that can start a drag. The moves of the pointer go to its document until the drag starts,
    /// also over another frame.
    fn press_frame(&self) -> Option<u32> {
        if self.input.press.is_some() {
            return Some(self.frame);
        }
        self.sides.iter().find(|(_, side)| side.0.press.is_some()).map(|(id, _)| *id)
    }

    /// Gives a move of the pointer to the document with the press. Returns false if there is no such press.
    fn move_press(&mut self, at: Point) -> bool {
        let Some(id) = self.press_frame() else { return false };
        self.update_layout();
        let Some(Point { x, y }) = self.point_in_frame(id, at) else { return false };
        let sent = self.in_frame(id, |page| page.handle_local(InputEvent::PointerMove { x, y })).is_some();
        // The place of the pointer in the page is the one of the next step.
        if sent && self.dnd.as_ref().is_some_and(Operation::is_internal) {
            self.drag_step(at);
        }
        sent
    }

    /// Gives an input event to the operation that runs now. Returns true if the operation used the event.
    pub(crate) fn drag_event(&mut self, event: &InputEvent) -> bool {
        // The host moves and ends a drag from outside of the page.
        if self.dnd.as_ref().is_none_or(|d| !d.is_internal()) {
            return matches!(event, InputEvent::PointerMove { x, y } if self.move_press(Point::new(*x, *y)));
        }
        match event {
            InputEvent::PointerMove { x, y } => self.drag_step(Point::new(*x, *y)),
            InputEvent::PointerUp { x, y, button: PointerButton::Primary } => {
                if self.dnd.as_ref().is_some_and(|d| d.at != Point::new(*x, *y)) {
                    self.drag_step(Point::new(*x, *y));
                }
                self.finish_drag();
            }
            InputEvent::PointerCancel | InputEvent::KeyDown { key: Key::Escape, .. } => self.end_drag(true),
            InputEvent::PointerDown { .. } | InputEvent::PointerUp { .. } | InputEvent::PointerLeave | InputEvent::KeyDown { .. } | InputEvent::KeyUp { .. } => {}
            _ => return false,
        }
        true
    }

    /// The step of the operation while the pointer does not move: a page can scroll its content in a `dragover` event.
    pub(crate) fn drag_tick(&mut self) {
        if let Some(at) = self.dnd.as_ref().filter(|d| d.next <= self.c.hosts.clock.now()).map(|d| d.at) {
            self.busy += 1;
            self.drag_step(at);
            self.busy -= 1;
            self.run_later();
        }
    }

    /// A drag from outside of the page (a file of the desktop, for example) is at a point of the viewport. The page
    /// dispatches the events `dragenter`, `dragleave`, and `dragover`, and the result is the operation that a drop does
    /// now: the host shows it with the pointer. The scripts see the formats and the types of the files, not the data:
    /// the strings and the bytes of `content` can be empty. Call the function for each move of the pointer.
    pub fn drag_over(&mut self, x: f32, y: f32, content: &DragContent) -> DropEffect {
        if self.dnd.as_ref().is_some_and(Operation::is_internal) {
            return DropEffect::None;
        }
        self.run_later();
        let (target, next) = (self.dnd.take().and_then(|d| d.target), self.c.hosts.clock.now() + STEP_TIME);
        let at = self.c.view().point_in_page(Point::new(x, y));
        self.dnd = Some(Operation { source: None, source_gone: false, content: content.outline(), _charge: None, allowed: "all", target, effect: DropEffect::None, at, next, held: Vec::new() });
        self.busy += 1;
        self.drag_step(at);
        self.busy -= 1;
        self.run_later();
        self.dnd.as_ref().map_or(DropEffect::None, |d| d.effect)
    }

    /// The drag from outside of the page left the page, or the user canceled it.
    pub fn drag_leave(&mut self) {
        if self.dnd.as_ref().is_some_and(|d| d.source.is_none()) {
            self.busy += 1;
            self.end_drag(true);
            self.busy -= 1;
            self.run_later();
        }
    }

    /// The user dropped data from outside of the page at a point of the viewport. The element at the point gets a `drop`
    /// event with the strings and the files if it takes the drop (`drag_over`). Without a listener, a text control
    /// and an editing host take text, and a file control takes files. The page owns the bytes after the call; they count
    /// in the budget of `Page::set_blob_limit`. The result is the operation that the drop did: with
    /// `DropEffect::None`, the page did not take the data.
    pub fn drop_content(&mut self, x: f32, y: f32, content: DragContent) -> DropEffect {
        self.drag_over(x, y, &content);
        let Some(d) = self.dnd.as_mut().filter(|d| d.source.is_none()) else { return DropEffect::None };
        d.content = content;
        self.busy += 1;
        let effect = self.finish_drag();
        self.busy -= 1;
        self.run_later();
        effect
    }
}
