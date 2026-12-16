//! The pointers: the dispatch of a pointer event to the capture target, and the events of the borders
//! (`pointerover`, `pointerenter`, `pointerout`, `pointerleave`, and the same events of the mouse).
//!
//! The mouse is the pointer 1. Each finger has a pointer with a number of its own (`touch`). The state of the
//! pointers of a document is in `dom::DocumentData`: a frame sees only the pointers over its own document.

use crate::dom::{DomTree, NodeId, Over, PointerState};
use crate::geom::Point;
use crate::page::{DomEvent, EventField, Page, PointerButton};

/// The pointer of an event.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pointer {
    pub id: u32,
    pub touch: bool,
    pub primary: bool,
}

pub(crate) const MOUSE: Pointer = Pointer { id: 1, touch: false, primary: true };

/// The largest number of elements that get an event when the pointer enters or leaves a chain of elements.
const MAX_ENTERED: usize = 256;

impl Pointer {
    /// A pointer event of this pointer at a point of the viewport.
    pub fn event(self, kind: &str, at: Point, button: PointerButton, pressed: bool) -> DomEvent {
        let mut e = DomEvent::pointer("PointerEvent", kind, at.x, at.y, button, pressed);
        if self.touch {
            for (name, value) in &mut e.fields {
                match *name {
                    "pointerId" => *value = EventField::Number(self.id as f64),
                    "pointerType" => *value = EventField::Text("touch".to_string()),
                    "isPrimary" => *value = EventField::Bool(self.primary),
                    // No button changed in a move (Pointer Events, "chorded button interactions").
                    "button" if kind == "pointermove" => *value = EventField::Number(-1.0),
                    _ => {}
                }
            }
            if pressed {
                e = e.with("pressure", EventField::Number(0.5));
            }
        }
        border_flags(e)
    }
}

/// The events that a script cannot cancel, and the events that go only to their target.
fn border_flags(mut e: DomEvent) -> DomEvent {
    let only_target = e.kind.ends_with("enter") || e.kind.ends_with("leave");
    let fixed = only_target || matches!(e.kind.as_str(), "pointercancel" | "gotpointercapture" | "lostpointercapture");
    for (name, value) in &mut e.fields {
        match *name {
            "bubbles" | "composed" if only_target => *value = EventField::Bool(false),
            "cancelable" if fixed => *value = EventField::Bool(false),
            _ => {}
        }
    }
    e
}

/// The kind of the events of `Page::move_over`.
#[derive(Clone, Copy)]
pub(crate) enum Border {
    Pointer(Pointer),
    Mouse,
}

impl Page {
    pub(crate) fn pointer_state(&mut self, p: Pointer) -> &mut PointerState {
        let list = &mut self.dom.document_data_mut().pointers;
        let at = list.iter().position(|s| s.id == p.id).unwrap_or_else(|| {
            list.push(PointerState { id: p.id, ..Default::default() });
            list.len() - 1
        });
        &mut list[at]
    }

    /// The element that gets all events of a pointer that is down.
    pub(crate) fn captured(&self, p: Pointer) -> Option<NodeId> {
        self.dom.document_data().pointers.iter().find(|s| s.id == p.id)?.pending.filter(|n| self.dom.is_connected(*n))
    }

    /// Makes the capture that a script asked for true, and dispatches `lostpointercapture` and
    /// `gotpointercapture` (Pointer Events, "process pending pointer capture").
    pub(crate) fn process_capture(&mut self, p: Pointer, at: Point, pressed: bool) {
        let pending = self.captured(p);
        let s = self.pointer_state(p);
        s.pending = pending;
        let old = std::mem::replace(&mut s.capture, pending);
        if old == pending {
            return;
        }
        if let Some(n) = old {
            // The document gets the event for an element that left it.
            let n = if self.dom.is_connected(n) { n } else { self.dom.document() };
            self.dispatch_event(n, p.event("lostpointercapture", at, PointerButton::Primary, pressed));
        }
        if let Some(n) = pending {
            self.dispatch_event(n, p.event("gotpointercapture", at, PointerButton::Primary, pressed));
        }
    }

    /// Dispatches a pointer event at the capture target, or at the element `hit`. The events of the capture and
    /// of the borders come first. Returns true if no listener canceled the event.
    pub(crate) fn fire_pointer(&mut self, p: Pointer, kind: &str, hit: Option<NodeId>, at: Point, button: PointerButton, pressed: bool) -> bool {
        self.hold(&hit.into_iter().collect::<Vec<_>>());
        self.process_capture(p, at, pressed);
        let target = self.captured(p).or(hit);
        self.move_over(Border::Pointer(p), target, at, pressed);
        match target {
            Some(t) => self.tell(t, p.event(kind, at, button, pressed)),
            None => true,
        }
    }

    /// The button of the pointer is up, or the finger left the screen: the capture ends.
    pub(crate) fn release_pointer(&mut self, p: Pointer, at: Point) {
        let s = self.pointer_state(p);
        s.down = false;
        s.pending = None;
        self.process_capture(p, at, false);
    }

    /// The pointer is over `to` now: dispatches the events of the borders between the old element and `to`.
    /// The enter events and the leave events go to each element of the flat tree that the pointer entered or left.
    pub(crate) fn move_over(&mut self, what: Border, to: Option<NodeId>, at: Point, pressed: bool) {
        let old = match what {
            Border::Pointer(p) => &self.pointer_state(p).over,
            Border::Mouse => &self.dom.document_data().mouse_over,
        };
        if old.target == to && to.is_none_or(|n| self.dom.is_connected(n)) {
            return;
        }
        let mut entered = Vec::new();
        let mut cur = to;
        while let Some(n) = cur {
            entered.push(n);
            cur = self.dom.flat_parent_element(n);
        }
        entered.reverse();
        let new = Over { target: to, entered: entered.clone() };
        let old = match what {
            Border::Pointer(p) => std::mem::replace(&mut self.pointer_state(p).over, new),
            Border::Mouse => std::mem::replace(&mut self.dom.document_data_mut().mouse_over, new),
        };
        // The elements that the document still has. The state above keeps `to`, and the event keeps its target.
        let from = old.target.filter(|n| self.dom.is_connected(*n));
        let same = old.entered.iter().zip(&entered).take_while(|(a, b)| a == b).count();
        let left: Vec<NodeId> = old.entered[same..].iter().rev().copied().filter(|n| self.dom.is_connected(*n)).take(MAX_ENTERED).collect();
        let came: Vec<NodeId> = entered[same.max(entered.len().saturating_sub(MAX_ENTERED))..].to_vec();
        // The collector keeps the elements of the lists while the scripts run.
        self.hold(&left);
        self.hold(&came);
        self.hold(&from.into_iter().chain(to).collect::<Vec<_>>());
        let event = |kind: &str, related: Option<NodeId>| {
            let e = match what {
                Border::Pointer(p) => p.event(&format!("pointer{kind}"), at, PointerButton::Primary, pressed),
                Border::Mouse => border_flags(DomEvent::pointer("MouseEvent", &format!("mouse{kind}"), at.x, at.y, PointerButton::Primary, pressed)),
            };
            e.with("relatedTarget", EventField::Node(related))
        };
        for (kind, chain, target, related) in [("out", &left, from, to), ("over", &came, to, from)] {
            if let Some(n) = target {
                self.tell(n, event(kind, related));
            }
            let kind = if kind == "out" { "leave" } else { "enter" };
            let name = event(kind, None).kind;
            let innermost = if kind == "leave" { chain.first() } else { chain.last() };
            if innermost.is_some_and(|n| crate::js::events::hears(&self.dom, *n, &name)) {
                for n in chain {
                    if self.dom.is_connected(*n) {
                        self.dispatch_event(*n, event(kind, related));
                    }
                }
            }
        }
    }

    /// Dispatches an event if a listener can get it. Each move of the pointer has some events, and most pages
    /// listen to none of them. Returns true if no listener canceled the event.
    pub(crate) fn tell(&mut self, n: NodeId, event: DomEvent) -> bool {
        if !crate::js::events::hears(&self.dom, n, &event.kind) {
            self.note_unheard(n, &event);
            return true;
        }
        self.dispatch_event(n, event)
    }

    /// Makes nodes roots of the collector until the next input event of the document.
    pub(crate) fn hold(&mut self, nodes: &[NodeId]) {
        self.dom.document_data_mut().held.extend_from_slice(nodes);
    }

    /// Runs `f` with nodes that are roots of the collector until `f` ends, also after the tasks and the actions in `f`.
    pub(crate) fn holding<T>(&mut self, nodes: &[NodeId], f: impl FnOnce(&mut Page) -> T) -> T {
        self.hold(nodes);
        let out = f(self);
        // The page can show another document now: its list does not have the nodes.
        let held = &mut self.dom.document_data_mut().held;
        for n in nodes {
            if let Some(at) = held.iter().rposition(|h| h == n) {
                held.remove(at);
            }
        }
        out
    }
}
