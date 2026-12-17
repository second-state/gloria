//! The Fullscreen API (Fullscreen API Standard): the requests of the scripts, the answer of the host, and the elements
//! of each document that show on the full screen.
//!
//! An element on the full screen is in the top layer of its document (`crate::toplayer`). If the document is in a
//! frame, the `iframe` elements around it are too. Only the page of the top frame has a screen: the host gives it.
//! `docs/browser-design.md`, section 12, "The Fullscreen API", has the rules.

use crate::dom::{self, Dom, DomTree, ElementState, NodeId};
use crate::geom::Point;
use crate::js;
use crate::navigate::PageEvent;
use crate::page::{Core, DocOrigin, DomEvent, EventField, Page, ACTIVATION_MS};
use crate::toplayer;
use gloria_js::Value;

/// The largest number of calls that wait. A script controls it.
const MAX_ASKS: usize = 256;

/// A call of `requestFullscreen` or of `exitFullscreen`.
#[derive(Clone, Copy)]
struct Ask {
    /// The number of the promise in the bindings.
    id: u32,
    frame: u32,
    doc: u64,
    /// The element. `None`: the call is `exitFullscreen`.
    node: Option<NodeId>,
    /// The conditions at the time of the call.
    ok: bool,
    /// The call waits for the answer of the host.
    waits: bool,
}

/// An event that the page dispatches next: the frame, its document, the target, and true for `fullscreenchange`.
type Event = (u32, u64, NodeId, bool);

#[derive(Default)]
pub(crate) struct Fullscreen {
    supported: bool,
    /// The host shows the page on the full screen, and the document of the page has an element there.
    pub on: bool,
    /// The host has a request without an answer.
    asked: bool,
    answer: Option<bool>,
    /// Each document must leave: the user, or a document that goes away.
    pub(crate) leave: bool,
    /// The scale and the offset of the visual viewport before the full screen.
    view: Option<(f32, Point)>,
    next: u32,
    asks: Vec<Ask>,
    events: Vec<Event>,
}

impl Fullscreen {
    pub(crate) fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.asks.iter().filter_map(|a| a.node).chain(self.events.iter().map(|e| e.2))
    }

    /// The next call of `pump` has work.
    pub(crate) fn waits(&self) -> bool {
        (self.leave && self.on) || self.answer.is_some() || self.asks.iter().any(|a| !a.waits)
    }
}

/// True if the document of the current realm can use the API: the host has the feature, and each `iframe` element
/// around the document permits it.
pub(crate) fn enabled(dom: &Dom, c: &Core) -> bool {
    if !c.fullscreen.supported || c.dead {
        return false;
    }
    let mut id = c.frame_id;
    while id != 0 {
        let Some(rec) = c.frames.iter().find(|f| f.id == id) else { return false };
        let (origin, url) = if id == c.frame_id {
            (c.origin.clone(), c.url.clone())
        } else {
            let Some(entry) = c.realm_of(id).and_then(|r| dom::state(dom).frames.get(&r)) else { return false };
            (entry.core.origin.clone(), entry.core.url.clone())
        };
        if !frame_permits(dom, rec.element, &rec.parent_origin, &origin, &url) {
            return false;
        }
        id = rec.parent;
    }
    true
}

/// The feature `fullscreen` of the `allow` attribute of an `iframe` element (Permissions Policy, section 9.5), or the
/// `allowfullscreen` attribute. Without them, only a document of the same origin has the feature.
fn frame_permits(dom: &Dom, iframe: NodeId, around: &DocOrigin, origin: &DocOrigin, url: &str) -> bool {
    // A sandboxed document has an opaque origin: the URL says if it is the document that the element names.
    let from = |text: &str| DocOrigin::of_url(text, 0).same(&DocOrigin::of_url(url, 0));
    let own = || match dom.attr(iframe, "src") {
        Some(src) if !url.starts_with("about:") => from(&crate::navigate::resolve(around_url(around), src)),
        _ => true,
    };
    let allow = dom.attr(iframe, "allow").unwrap_or("");
    let directive = allow.split(';').find_map(|d| {
        let mut words = d.split_ascii_whitespace();
        words.next().filter(|name| name.eq_ignore_ascii_case("fullscreen")).map(|_| words)
    });
    match directive {
        Some(mut words) => {
            if words.clone().next().is_none() {
                return own();
            }
            words.any(|w| match w {
                "*" => true,
                "'none'" => false,
                "'self'" => origin.same(around),
                "'src'" => own(),
                w => from(w),
            })
        }
        None => dom.has_attr(iframe, "allowfullscreen") || origin.same(around),
    }
}

/// The base for a relative `src`: only its origin counts.
fn around_url(around: &DocOrigin) -> &str {
    match around {
        DocOrigin::Tuple(text) => text,
        DocOrigin::Opaque(_) => "about:blank",
    }
}

/// The element can show on the full screen ("fullscreen element ready check", and the types of the elements).
fn ready(dom: &Dom, c: &Core, n: NodeId) -> bool {
    let Some(e) = dom.element(n) else { return false };
    let name = &*e.name.local;
    let kind = e.name.ns == html5ever::ns!(html) && name != "dialog" || e.name.ns == html5ever::ns!(svg) && name == "svg" || e.name.ns == html5ever::ns!(mathml) && name == "math";
    kind && dom.is_connected(n) && dom.document_of(n) == dom.document() && (!dom.state(n).contains(ElementState::POPOVER_OPEN) || dom.state(n).contains(ElementState::LEAVING)) && enabled(dom, c)
}

/// The topmost element of the document `document` on the full screen.
pub(crate) fn element_of(dom: &Dom, document: NodeId) -> Option<NodeId> {
    dom.doc_data(document).top.fullscreen()
}

/// `requestFullscreen` of an element, or `exitFullscreen` of a document. The result is the number of the call, or 0
/// if too many calls wait.
pub(crate) fn ask(dom: &mut Dom, c: &mut Core, n: NodeId) -> u32 {
    if c.fullscreen.asks.len() >= MAX_ASKS || c.dead {
        return 0;
    }
    let exit = !dom.is_element(n);
    let ok = if exit {
        n == dom.document() && element_of(dom, n).is_some()
    } else {
        let active = !c.picker_spent && c.hosts.clock.now() - c.activated <= ACTIVATION_MS;
        let ok = active && ready(dom, c, n);
        // One action of the user permits one request.
        c.picker_spent |= ok;
        ok
    };
    dom.document_data_mut().pinned.push(n);
    let (frame, doc) = (c.frame_id, c.doc_id);
    let f = &mut c.fullscreen;
    f.next = f.next.wrapping_add(1).max(1);
    f.asks.push(Ask { id: f.next, frame, doc, node: (!exit).then_some(n), ok, waits: false });
    f.next
}

impl Page {
    /// States that the host can show the page on the full screen. The default is false: `document.fullscreenEnabled`
    /// is false, and each request fails.
    pub fn set_fullscreen_supported(&mut self, supported: bool) {
        self.c.fullscreen.supported = supported;
        if !supported {
            self.set_fullscreen(false);
        }
    }

    /// The answer to `PageEvent::FullscreenRequested`. True: the host shows the page on the full screen. False: it
    /// does not, or it showed the page there and stops it. The next `pump` tells the scripts. Set the new viewport
    /// before that call (`Page::set_viewport`).
    pub fn set_fullscreen(&mut self, on: bool) {
        let f = &mut self.c.fullscreen;
        if f.on || f.asked {
            f.answer = Some(on);
        }
    }

    /// True if an element of the page is on the full screen.
    pub fn is_fullscreen(&self) -> bool {
        self.c.fullscreen.on
    }

    /// The Escape key ends the full screen. The page gets no event for the key, so it cannot stop the user.
    pub(crate) fn leave_by_key(&mut self) -> bool {
        self.c.fullscreen.leave |= self.c.fullscreen.on;
        self.c.fullscreen.on
    }

    /// The document of the page goes away.
    pub(crate) fn forget_fullscreen(&mut self) {
        let f = &mut self.c.fullscreen;
        if f.on || f.asked {
            self.events.push(PageEvent::FullscreenEnded);
        }
        self.c.fullscreen = Fullscreen { supported: f.supported, next: f.next, ..Default::default() };
    }

    /// Does the calls of the scripts, the answer of the host, and the end.
    pub(crate) fn fullscreen_steps(&mut self) {
        if self.c.fullscreen.on {
            for id in self.frame_ids() {
                if self.in_frame(id, |page| page.dom.document_data_mut().top.take_left()) == Some(true) {
                    self.exit_fullscreen(id, true);
                }
            }
        }
        if !self.c.fullscreen.waits() && self.c.fullscreen.events.is_empty() {
            return;
        }
        let answer = self.c.fullscreen.answer.take();
        // A listener can ask again: that call waits for the next `pump`.
        let (mut at, count) = (0, self.c.fullscreen.asks.len());
        for _ in 0..count {
            let Some(&ask) = self.c.fullscreen.asks.get(at) else { break };
            let shown = self.shown_document(ask.frame).is_some_and(|d| d.0 == ask.doc);
            let done = match ask.node {
                _ if !shown => None,
                None => Some(ask.ok && self.exit_fullscreen(ask.frame, false)),
                Some(_) if !ask.ok || answer == Some(false) || !self.c.fullscreen.supported => Some(false),
                Some(n) if self.c.fullscreen.on || answer == Some(true) => Some(self.show_fullscreen(ask.frame, n)),
                Some(_) => {
                    self.c.fullscreen.asks[at].waits = true;
                    if !std::mem::replace(&mut self.c.fullscreen.asked, true) {
                        let origin = self.in_frame(ask.frame, |page| page.c.origin_text()).unwrap_or_default();
                        self.events.push(PageEvent::FullscreenRequested { origin });
                    }
                    at += 1;
                    continue;
                }
            };
            if let Some(ok) = done {
                if let (false, Some(n)) = (ok, ask.node) {
                    self.c.fullscreen.events.push((ask.frame, ask.doc, n, false));
                }
                self.in_frame(ask.frame, |page| page.task(move |vm| js::hook(vm, "fullscreenDone", &[Value::num(ask.id.into()), Value::bool(ok)])));
            }
            self.c.fullscreen.asks.remove(at);
            self.tell_fullscreen();
        }
        if answer.is_some() {
            self.c.fullscreen.asked = false;
        }
        if answer == Some(false) || std::mem::take(&mut self.c.fullscreen.leave) {
            self.leave_fullscreen();
        } else if answer == Some(true) && !self.c.fullscreen.on {
            // The element went away before the answer.
            self.events.push(PageEvent::FullscreenEnded);
        }
        self.tell_fullscreen();
    }

    /// Dispatches the events. An element that left its document gives its event to the document.
    fn tell_fullscreen(&mut self) {
        for _ in 0..self.c.fullscreen.events.len() {
            let Some(&(frame, doc, n, change)) = self.c.fullscreen.events.first() else { break };
            self.in_frame(frame, |page| {
                if page.c.doc_id == doc {
                    let document = page.dom.document();
                    let target = if page.dom.is_connected(n) && page.dom.document_of(n) == document { n } else { document };
                    let kind = if change { "fullscreenchange" } else { "fullscreenerror" };
                    page.dispatch_event(target, DomEvent::new(kind, true, false).with("composed", EventField::Bool(true)));
                }
            });
            // The event stays in the list until here, so the collector keeps its node.
            self.c.fullscreen.events.drain(..1);
        }
    }

    /// Puts an element on the full screen, and the `iframe` elements around its document.
    fn show_fullscreen(&mut self, frame: u32, n: NodeId) -> bool {
        if self.in_frame(frame, |page| ready(&page.dom, &page.c, n)) != Some(true) {
            return false;
        }
        let mut chain = vec![(frame, n)];
        let mut id = frame;
        while let Some(rec) = self.c.frames.iter().find(|f| f.id == id) {
            chain.push((rec.parent, rec.element));
            id = rec.parent;
        }
        let before = self.c.view();
        let was_on = self.c.fullscreen.on;
        // The document of the page gets its event first.
        for (id, n) in chain.into_iter().rev() {
            let own = id == frame;
            self.in_frame(id, |page| {
                if element_of(&page.dom, page.dom.document()) != Some(n) {
                    // The popovers that do not contain the element hide. Their listeners can remove it.
                    page.dom.document_data_mut().pinned.push(n);
                    page.task(move |vm| js::hook(vm, "fullscreenPopovers", &[n.value()]));
                    if !page.dom.is_connected(n) {
                        return;
                    }
                    let doc = page.c.doc_id;
                    page.c.fullscreen.events.push((id, doc, n, true));
                    toplayer::add_fullscreen(&mut page.dom, n, own);
                } else if own {
                    toplayer::add_fullscreen(&mut page.dom, n, true);
                }
                page.c.fullscreen.on |= id == 0;
            });
        }
        if self.c.fullscreen.on && !was_on {
            // The element fills the layout viewport: the screen shows all of it.
            self.c.fullscreen.view = Some((before.scale, before.offset()));
            self.c.set_view(0.0, Point::default());
        }
        self.in_frame(frame, |page| element_of(&page.dom, page.dom.document())) == Some(Some(n)) && self.c.fullscreen.on
    }

    /// The document of a frame leaves the full screen with its topmost element ("exit fullscreen"). `gone`: that
    /// element left the document already.
    fn exit_fullscreen(&mut self, frame: u32, gone: bool) -> bool {
        let mut documents = Vec::new();
        let (mut id, mut gone_here) = (frame, gone);
        loop {
            let count = self.in_frame(id, |page| page.dom.document_data().top.fullscreen_count()).unwrap_or(0) + usize::from(gone_here);
            if count == 0 {
                break;
            }
            documents.push(id);
            if count > 1 {
                break;
            }
            let Some(rec) = self.c.frames.iter().find(|f| f.id == id) else {
                // The document of the page has no other element.
                if gone_here {
                    self.gone_event(id);
                }
                self.leave_fullscreen();
                return true;
            };
            let (parent, element) = (rec.parent, rec.element);
            gone_here = false;
            id = parent;
            if self.in_frame(id, |page| page.dom.document_data().top.is_own_fullscreen(element)) == Some(true) {
                break;
            }
        }
        if documents.is_empty() {
            return false;
        }
        // The documents in the frames of the document leave completely.
        for id in self.frame_ids() {
            if self.is_around(frame, id) {
                self.take_fullscreen(id, true);
            }
        }
        for id in documents.into_iter().rev() {
            if id == frame && gone {
                self.gone_event(id);
            } else {
                self.take_fullscreen(id, false);
            }
        }
        true
    }

    /// True if the frame `id` is in the document of the frame `outer`.
    fn is_around(&self, outer: u32, id: u32) -> bool {
        let parent = |id: u32| self.c.frames.iter().find(|f| f.id == id).map(|f| f.parent);
        std::iter::successors(parent(id), |id| parent(*id)).any(|id| id == outer)
    }

    /// The event for an element that left its document.
    fn gone_event(&mut self, id: u32) {
        self.in_frame(id, |page| {
            let (document, doc) = (page.dom.document(), page.c.doc_id);
            page.c.fullscreen.events.push((id, doc, document, true));
        });
    }

    /// Takes the topmost element of a document, or all elements, out of the full screen.
    fn take_fullscreen(&mut self, id: u32, all: bool) {
        self.in_frame(id, |page| {
            let document = page.dom.document();
            let Some(n) = element_of(&page.dom, document) else { return };
            let doc = page.c.doc_id;
            page.c.fullscreen.events.push((id, doc, n, true));
            toplayer::take_out(&mut page.dom, n);
            while let Some(n) = element_of(&page.dom, document).filter(|_| all) {
                toplayer::take_out(&mut page.dom, n);
            }
        });
    }

    /// Each document leaves the full screen ("fully exit fullscreen").
    fn leave_fullscreen(&mut self) {
        for id in self.frame_ids() {
            self.take_fullscreen(id, true);
        }
        if std::mem::take(&mut self.c.fullscreen.on) {
            if let Some((scale, offset)) = self.c.fullscreen.view.take() {
                self.c.set_view(scale, offset);
            }
            self.events.push(PageEvent::FullscreenEnded);
        }
    }
}
