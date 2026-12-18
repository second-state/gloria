//! Events: the `Event` object, the listeners of an event target, and the dispatch algorithm of the DOM Standard.
//!
//! `Event` is a host object. The interfaces that extend it (`MouseEvent`, `KeyboardEvent`) are classes of the prelude.

use super::{arg, core, define, dom_err, hook, js, string, with_core, R};
use crate::dom::{self, DomTree, ElementState, Listener, NodeId, NodeKind};
use crate::scroll::{Around, Behavior, Intent};
use gloria_js::heap::WEC;
use gloria_js::{HostObject, JsResult, ObjId, ObjectKind, Tracer, Value, Vm};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

/// The host data of an event.
pub(crate) struct EventData {
    kind: Rc<str>,
    target: Value,
    current: Value,
    path: Vec<Value>,
    /// One item for each item of `path`: `ROOT_OF_CLOSED_TREE` and `SLOT_IN_CLOSED_TREE` (`composedPath`).
    path_flags: Vec<u8>,
    /// `relatedTarget` as the script gave it, and as the listener that runs now sees it.
    related: Value,
    related_now: Value,
    phase: u8,
    bubbles: bool,
    cancelable: bool,
    composed: bool,
    trusted: bool,
    stop: bool,
    stop_now: bool,
    canceled: bool,
    /// The listener that runs now is passive: `preventDefault` does nothing.
    passive: bool,
    dispatching: bool,
    /// `createEvent` made the event, and no function gave it a type (DOM Standard, the negation of the "initialized flag").
    blank: bool,
    /// A listener threw an exception in the last dispatch (DOM Standard, "legacyOutputDidListenersThrowFlag").
    threw: bool,
    time: f64,
}

impl HostObject for EventData {
    fn trace(&self, tracer: &mut Tracer) {
        tracer.mark(self.target);
        tracer.mark(self.current);
        tracer.mark(self.related);
        tracer.mark(self.related_now);
        for v in &self.path {
            tracer.mark(*v);
        }
    }
}

fn now(vm: &mut Vm) -> f64 {
    core(vm).map_or(0.0, |c| c.now())
}

fn flag(vm: &mut Vm, init: Value, name: &str) -> JsResult<bool> {
    match init.as_obj() {
        Some(o) => {
            let key = vm.key(name);
            let v = vm.get(o, key, init)?;
            Ok(vm.to_boolean(v))
        }
        None => Ok(false),
    }
}

/// `new Event(type, init)`. A class of the prelude that extends `Event` gets its host data here.
pub(crate) fn event_constructor(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    if vm.new_target.is_undefined() {
        return vm.type_err("The constructor Event needs 'new'");
    }
    let nt = vm.new_target;
    if args.is_empty() {
        return vm.type_err("The constructor Event needs 1 argument");
    }
    let kind = string(vm, arg(args, 0))?;
    let init = arg(args, 1);
    if !init.is_nullish() && !init.is_object() {
        return vm.type_err("The second argument of the Event constructor is not an object");
    }
    let data = EventData {
        kind: Rc::from(kind.as_str()),
        target: Value::NULL,
        current: Value::NULL,
        path: Vec::new(),
        path_flags: Vec::new(),
        related: Value::NULL,
        related_now: Value::NULL,
        phase: 0,
        bubbles: flag(vm, init, "bubbles")?,
        cancelable: flag(vm, init, "cancelable")?,
        composed: flag(vm, init, "composed")?,
        trusted: false,
        stop: false,
        stop_now: false,
        canceled: false,
        passive: false,
        dispatching: false,
        blank: false,
        threw: false,
        time: now(vm),
    };
    let proto = js(vm).proto("Event");
    let o = vm.create_from_ctor(nt, proto, ObjectKind::Host(Box::new(data)))?;
    Ok(Value::obj(o))
}

fn ev(vm: &mut Vm, this: Value) -> JsResult<&mut EventData> {
    vm.check_host_this::<EventData>(this)?;
    Ok(vm.host_data_mut::<EventData>(this).expect("an event"))
}

macro_rules! event_get {
    ($name:ident, |$vm:ident, $e:ident| $body:expr) => {
        fn $name($vm: &mut Vm, this: Value, _: &[Value]) -> R {
            let $e = ev($vm, this)?;
            let v = $body;
            Ok(v)
        }
    };
}
event_get!(ev_target, |vm, e| e.target);
event_get!(ev_current, |vm, e| e.current);
event_get!(ev_phase, |vm, e| Value::int(e.phase as i32));
event_get!(ev_bubbles, |vm, e| Value::bool(e.bubbles));
event_get!(ev_cancelable, |vm, e| Value::bool(e.cancelable));
event_get!(ev_composed, |vm, e| Value::bool(e.composed));
event_get!(ev_trusted, |vm, e| Value::bool(e.trusted));
event_get!(ev_prevented, |vm, e| Value::bool(e.canceled));
event_get!(ev_return_value, |vm, e| Value::bool(!e.canceled));
event_get!(ev_cancel_bubble, |vm, e| Value::bool(e.stop));
event_get!(ev_time, |vm, e| Value::num(e.time));

fn ev_type(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let kind = ev(vm, this)?.kind.clone();
    Ok(vm.str(&kind))
}

fn ev_stop(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    ev(vm, this)?.stop = true;
    Ok(Value::UNDEFINED)
}

fn ev_stop_now(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let e = ev(vm, this)?;
    e.stop = true;
    e.stop_now = true;
    Ok(Value::UNDEFINED)
}

fn ev_prevent(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let e = ev(vm, this)?;
    if e.cancelable && !e.passive {
        e.canceled = true;
    }
    Ok(Value::UNDEFINED)
}

fn ev_set_cancel_bubble(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let on = vm.to_boolean(arg(args, 0));
    let e = ev(vm, this)?;
    if on {
        e.stop = true;
    }
    Ok(Value::UNDEFINED)
}

fn ev_set_return_value(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let on = vm.to_boolean(arg(args, 0));
    let e = ev(vm, this)?;
    if !on && e.cancelable && !e.passive {
        e.canceled = true;
    }
    Ok(Value::UNDEFINED)
}

/// True if the two values are the same object.
fn same(a: Value, b: Value) -> bool {
    a.as_obj().is_some() && a.as_obj() == b.as_obj()
}

/// The item is a shadow root with the mode `closed`.
const ROOT_OF_CLOSED_TREE: u8 = 1;
/// The item is the slot of the item before it, and the slot is in a shadow tree with the mode `closed`.
const SLOT_IN_CLOSED_TREE: u8 = 2;

/// `composedPath()`: the path without the items in the closed shadow trees that the current target is not in
/// (DOM Standard, "composedPath").
fn ev_composed_path(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let e = ev(vm, this)?;
    let (path, flags, current) = (e.path.clone(), e.path_flags.clone(), e.current);
    if path.is_empty() || flags.iter().all(|f| *f == 0) {
        return Ok(Value::obj(vm.new_array(path)));
    }
    let flag = |i: usize, f: u8| flags.get(i).is_some_and(|x| x & f != 0);
    let mut at = 0;
    let mut level = 0i32;
    for i in (0..path.len()).rev() {
        if flag(i, ROOT_OF_CLOSED_TREE) {
            level += 1;
        }
        if same(path[i], current) {
            at = i;
            break;
        }
        if flag(i, SLOT_IN_CLOSED_TREE) {
            level -= 1;
        }
    }
    let mut before = Vec::new();
    let (mut hidden, mut max) = (level, level);
    for i in (0..at).rev() {
        if flag(i, ROOT_OF_CLOSED_TREE) {
            hidden += 1;
        }
        if hidden <= max {
            before.push(path[i]);
        }
        if flag(i, SLOT_IN_CLOSED_TREE) {
            hidden -= 1;
            max = max.min(hidden);
        }
    }
    before.reverse();
    before.push(path[at]);
    let (mut hidden, mut max) = (level, level);
    for (i, item) in path.iter().enumerate().skip(at + 1) {
        if flag(i, SLOT_IN_CLOSED_TREE) {
            hidden += 1;
        }
        if hidden <= max {
            before.push(*item);
        }
        if flag(i, ROOT_OF_CLOSED_TREE) {
            hidden -= 1;
            max = max.min(hidden);
        }
    }
    Ok(Value::obj(vm.new_array(before)))
}

/// `$.related(event)` and `$.setRelated(event, target)`: `relatedTarget`. The dispatch gives each listener the
/// value for the tree of its target.
fn internal_related(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    Ok(ev(vm, arg(args, 0))?.related_now)
}

fn internal_set_related(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let v = if arg(args, 1).is_undefined() { Value::NULL } else { arg(args, 1) };
    let e = ev(vm, arg(args, 0))?;
    e.related = v;
    e.related_now = v;
    Ok(Value::UNDEFINED)
}

/// A node as the trees around its shadow tree see it: the node, the host of its shadow tree, the host of the
/// shadow tree of that host, and so on. Each item has the shadow root that contains it.
///
/// The dispatch moves along the path with a stack of the shadow roots that contain the item of the path, the
/// outermost one first. `common` is the number of the roots at the start of that stack that also contain the
/// node. `enter` and `leave` keep the number current, so each step of the path costs constant time.
struct Retarget {
    chain: Vec<(NodeId, Option<NodeId>)>,
    common: usize,
}

impl Retarget {
    /// The chain of a node. `inside` is the stack of the item at which the dispatch starts.
    fn new(vm: &Vm, n: NodeId, inside: &[NodeId]) -> Retarget {
        let mut chain = Vec::new();
        let mut cur = n;
        loop {
            let root = vm.containing_shadow_root(cur);
            chain.push((cur, root));
            match root.and_then(|r| vm.shadow_host(r)) {
                Some(host) => cur = host,
                None => break,
            }
        }
        let mut out = Retarget { chain, common: 0 };
        while out.common < inside.len() && out.root(out.common) == Some(inside[out.common]) {
            out.common += 1;
        }
        out
    }

    /// The shadow root number `k` that contains the node, where the outermost one has the number 0.
    fn root(&self, k: usize) -> Option<NodeId> {
        self.chain.len().checked_sub(2 + k).and_then(|i| self.chain[i].1)
    }

    /// The path goes into the shadow tree of `root`. `depth` is the length of the stack before the step.
    fn enter(&mut self, depth: usize, root: NodeId) {
        if self.common == depth && self.root(depth) == Some(root) {
            self.common += 1;
        }
    }

    /// The path goes out of the innermost shadow tree. `depth` is the length of the stack before the step.
    fn leave(&mut self, depth: usize) {
        if self.common == depth {
            self.common -= 1;
        }
    }

    /// The node for the item of the path: the item is in the shadow trees of the stack and in no other one
    /// (DOM Standard, "retarget").
    fn at(&self) -> NodeId {
        self.chain[self.chain.len() - 1 - self.common].0
    }
}

/// A node as a node of the tree of `against` sees it (DOM Standard, "retarget").
pub(crate) fn retarget(vm: &Vm, n: NodeId, against: NodeId) -> NodeId {
    let mut cur = n;
    while let Some(root) = vm.containing_shadow_root(cur) {
        if root == against || vm.composed_contains(root, against) {
            break;
        }
        cur = vm.shadow_host(root).expect("a shadow root has a host");
    }
    cur
}

/// The shadow roots that contain a node, from the innermost one.
fn shadow_roots_around(vm: &Vm, n: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut cur = n;
    while let Some(root) = vm.containing_shadow_root(cur) {
        out.push(root);
        cur = vm.shadow_host(root).expect("a shadow root has a host");
    }
    out
}

fn ev_init(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let kind = string(vm, arg(args, 0))?;
    let (bubbles, cancelable) = (vm.to_boolean(arg(args, 1)), vm.to_boolean(arg(args, 2)));
    let e = ev(vm, this)?;
    if !e.dispatching {
        e.kind = Rc::from(kind.as_str());
        e.bubbles = bubbles;
        e.cancelable = cancelable;
        e.blank = false;
        e.stop = false;
        e.stop_now = false;
        e.canceled = false;
        // The event is an event of the script now (DOM Standard, "initialize").
        e.trusted = false;
        e.target = Value::NULL;
    }
    Ok(Value::UNDEFINED)
}

/// `$.setEvent(event, type, bubbles, cancelable)`: `initEvent` for the other functions with such a name. The result is
/// false while the event is dispatched: the function does nothing then.
fn set_event(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let e = ev(vm, arg(args, 0))?;
    if e.dispatching {
        return Ok(Value::FALSE);
    }
    ev_init(vm, arg(args, 0), &args[1..])?;
    Ok(Value::TRUE)
}

/// `$.blankEvent(event)`: the event has no type until a function initializes it.
fn blank_event(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    ev(vm, arg(args, 0))?.blank = true;
    Ok(arg(args, 0))
}

/// `$.dispatch.call(target, event)`: `dispatchEvent` for an event that the bindings made. The event is trusted
/// (DOM Standard, "fire an event").
fn internal_dispatch(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    dispatch_as(vm, this, args, true)
}

// ---- Listeners ----

/// The event target of `this`. A function that a script calls without an object (`addEventListener(...)`) gets the window.
fn target_of(vm: &mut Vm, this: Value) -> JsResult<Value> {
    let this = if this.is_nullish() { Value::obj(vm.realm.global) } else { this };
    if dom::js_data_mut(vm, this).is_none() {
        return vm.type_err("Illegal invocation");
    }
    Ok(this)
}

struct Options {
    capture: bool,
    once: bool,
    /// `None`: the options do not say it (`default_passive`).
    passive: Option<bool>,
    signal: Value,
}

fn options(vm: &mut Vm, v: Value) -> JsResult<Options> {
    let mut o = Options { capture: false, once: false, passive: None, signal: Value::UNDEFINED };
    if v.is_object() {
        o.capture = flag(vm, v, "capture")?;
        o.once = flag(vm, v, "once")?;
        let options = v.as_obj().expect("an object");
        let key = vm.key("passive");
        let passive = vm.get(options, key, v)?;
        o.passive = (!passive.is_undefined()).then(|| vm.to_boolean(passive));
        let key = vm.key("signal");
        o.signal = vm.get(options, key, v)?;
    } else {
        o.capture = vm.to_boolean(v);
    }
    Ok(o)
}

/// The default of `passive` (DOM Standard, "default passive value"): a listener of the window, of the document,
/// of the root element, or of the body for an event that can scroll does not stop the scroll.
fn default_passive(vm: &Vm, target: Value, kind: &str) -> bool {
    if !matches!(kind, "touchstart" | "touchmove" | "wheel" | "mousewheel") {
        return false;
    }
    match NodeId::from_value(vm, target) {
        Some(n) => n == vm.document() || vm.root_element().is_some_and(|root| n == root || vm.children(root).find(|c| vm.is_html(*c, "body")) == Some(n)),
        None => target.as_obj() == Some(vm.realm.global),
    }
}

fn add_event_listener(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let target = target_of(vm, this)?;
    let kind = string(vm, arg(args, 0))?;
    let callback = arg(args, 1);
    let o = options(vm, arg(args, 2))?;
    if callback.is_nullish() {
        return Ok(Value::UNDEFINED);
    }
    if !callback.is_object() {
        return vm.type_err("The listener is not an object");
    }
    if !o.signal.is_undefined() {
        // The prelude says if the signal is aborted. It removes the listener when the signal aborts.
        let aborted = hook(vm, "signalAborted", &[o.signal])?;
        if vm.to_boolean(aborted) {
            return Ok(Value::UNDEFINED);
        }
    }
    let passive = o.passive.unwrap_or_else(|| default_passive(vm, target, &kind));
    let data = dom::js_data_mut(vm, target).expect("an event target");
    if data.listeners.iter().any(|l| !l.handler && *l.kind == *kind && l.capture == o.capture && l.callback == callback) {
        return Ok(Value::UNDEFINED);
    }
    data.listeners.push(Listener {
        kind: Rc::from(kind.as_str()),
        callback,
        capture: o.capture,
        once: o.once,
        passive,
        handler: false,
        removed: Rc::new(Cell::new(false)),
    });
    if !o.signal.is_undefined() {
        let kind = vm.str(&kind);
        hook(vm, "signalFollow", &[o.signal, target, kind, callback, Value::bool(o.capture)])?;
    }
    keep_media_list(vm, target, &kind)?;
    Ok(Value::UNDEFINED)
}

/// A `MediaQueryList` with a `change` listener stays alive without a reference of the script (`js/dom.js`).
fn keep_media_list(vm: &mut Vm, target: Value, kind: &str) -> JsResult<()> {
    if kind == "change" && NodeId::from_value(vm, target).is_none() {
        super::optional_hook(vm, "mediaListened", &[target])?;
    }
    Ok(())
}

/// `$.listens(target, type)`: true if the target has a listener or a handler for the type.
fn internal_listens(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let kind = string(vm, arg(args, 1))?;
    Ok(Value::bool(dom::js_data(vm, arg(args, 0)).is_some_and(|d| d.listeners.iter().any(|l| *l.kind == *kind && l.callback.is_object()))))
}

fn remove_event_listener(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let target = target_of(vm, this)?;
    let kind = string(vm, arg(args, 0))?;
    let callback = arg(args, 1);
    let capture = options(vm, arg(args, 2))?.capture;
    let data = dom::js_data_mut(vm, target).expect("an event target");
    data.listeners.retain(|l| {
        let hit = !l.handler && *l.kind == *kind && l.capture == capture && l.callback == callback;
        if hit {
            l.removed.set(true);
        }
        !hit
    });
    Ok(Value::UNDEFINED)
}

/// The event types whose handler attribute on `body` belongs to the window.
const WINDOW_HANDLERS: &[&str] =
    &["load", "unload", "beforeunload", "resize", "scroll", "error", "focus", "blur", "hashchange", "popstate", "pageshow", "pagehide", "message", "messageerror", "online", "offline", "storage",
      "afterprint", "beforeprint", "languagechange", "rejectionhandled", "unhandledrejection"];

/// The event types with an older name (DOM, "inner invoke"): a trusted event that finds no listener for its type
/// looks for a listener of the older one.
const LEGACY_TYPES: &[(&str, &str)] = &[
    ("animationend", "webkitAnimationEnd"),
    ("animationiteration", "webkitAnimationIteration"),
    ("animationstart", "webkitAnimationStart"),
    ("transitionend", "webkitTransitionEnd"),
];

/// The source text of the handler attribute `on<kind>` of a target, and the element that has the attribute.
fn handler_source(vm: &Vm, target: Value, kind: &str) -> Option<(NodeId, String)> {
    let el = match NodeId::from_value(vm, target) {
        Some(n) if vm.is_element(n) && !(vm.is_html(n, "body") && WINDOW_HANDLERS.contains(&kind)) => n,
        Some(_) => return None,
        None if target.as_obj() == Some(vm.realm.global) && WINDOW_HANDLERS.contains(&kind) => {
            let root = vm.root_element()?;
            vm.children(root).find(|c| vm.is_html(*c, "body"))?
        }
        None => return None,
    };
    let name = format!("on{}", kind.to_ascii_lowercase());
    let source = vm.attr(el, &name)?;
    super::trusted::is_handler(&name).then(|| (el, source.to_string()))
}

/// The event handler of a target (`onclick`). The function compiles the handler attribute at the first use.
fn handler(vm: &mut Vm, target: Value, kind: &str) -> JsResult<Value> {
    if let Some(l) = dom::js_data(vm, target).and_then(|d| d.listeners.iter().find(|l| l.handler && &*l.kind == kind)) {
        return Ok(l.callback);
    }
    let Some((el, source)) = handler_source(vm, target, kind) else { return Ok(Value::NULL) };
    // The attribute of an element that was there before the first policy stays permitted.
    let before = vm.element(el).is_some_and(|e| e.policy.handlers.get());
    if !before && !crate::policy::inline_ok(vm, crate::csp::Inline::ScriptAttribute, &source, Some(el)) {
        set_handler(vm, target, kind, Value::NULL, true);
        return Ok(Value::NULL);
    }
    let (name, source) = (vm.str(kind), vm.str(&source));
    // A source text with a syntax error gives `null`. The prelude reports the error.
    let f = hook(vm, "compileHandler", &[el.value(), name, source])?;
    set_handler(vm, target, kind, f, true);
    Ok(f)
}

/// The event handler attributes of an element give no handler any more, until a script sets one (`document.open`).
pub(crate) fn drop_handler_attributes(vm: &mut Vm, el: NodeId) {
    let kinds: Vec<String> = vm.element(el).map_or(Vec::new(), |e| {
        e.attrs.iter().filter(|a| a.name.ns.is_empty()).filter_map(|a| a.name.local.strip_prefix("on")).map(str::to_string).collect()
    });
    for kind in kinds {
        if handler_source(vm, el.value(), &kind).is_some() {
            set_handler(vm, el.value(), &kind, Value::NULL, true);
        }
    }
}

fn set_handler(vm: &mut Vm, target: Value, kind: &str, f: Value, first: bool) {
    let passive = default_passive(vm, target, kind);
    let Some(data) = dom::js_data_mut(vm, target) else { return };
    if let Some(l) = data.listeners.iter_mut().find(|l| l.handler && &*l.kind == kind) {
        l.callback = f;
        return;
    }
    let l = Listener { kind: Rc::from(kind), callback: f, capture: false, once: false, passive, handler: true, removed: Rc::new(Cell::new(false)) };
    if first {
        data.listeners.insert(0, l);
    } else {
        data.listeners.push(l);
    }
}

/// The value of an event handler IDL attribute (HTML, 8.1.8.1).
pub(crate) fn handler_of(vm: &mut Vm, target: Value, kind: &str) -> R {
    let target = target_of(vm, target)?;
    handler(vm, target, kind)
}

/// The event type of the event handler IDL attribute `name` (`onclick`).
pub(crate) fn handler_type(name: &str) -> String {
    let kind = &name["on".len()..];
    let old = LEGACY_TYPES.iter().find(|t| t.1.eq_ignore_ascii_case(kind));
    old.map_or(kind, |t| t.1).to_string()
}

/// An assignment to an event handler IDL attribute.
pub(crate) fn set_handler_of(vm: &mut Vm, target: Value, kind: &str, f: Value) -> R {
    let target = target_of(vm, target)?;
    let f = if f.is_object() { f } else { Value::NULL };
    set_handler(vm, target, kind, f, false);
    keep_media_list(vm, target, kind)?;
    Ok(Value::UNDEFINED)
}

/// True if a listener can get an event of this type that goes to `n`: a listener of the node, of one of the
/// nodes around it in the flat tree, of the document, or of the window.
pub(crate) fn hears(vm: &Vm, n: NodeId, kind: &str) -> bool {
    let has = |target: Value| dom::js_data(vm, target).is_some_and(|d| d.listeners.iter().any(|l| &*l.kind == kind)) || handler_source(vm, target, kind).is_some();
    let mut cur = Some(n);
    while let Some(n) = cur {
        // An event in a shadow tree goes through the root of the tree.
        if has(n.value()) || vm.parent(n).is_some_and(|r| vm.is_shadow_root_node(r) && has(r.value())) {
            return true;
        }
        cur = vm.flat_parent_element(n);
    }
    has(vm.document().value()) || has(Value::obj(vm.realm.global))
}

// ---- Dispatch ----

/// Reports an error that a listener or a callback threw. The error does not go to the caller.
/// An error that a script cannot catch (the step limit) stays an error.
pub(crate) fn report(vm: &mut Vm, error: Value) -> JsResult<()> {
    if vm.fatal.is_some() {
        return Err(error);
    }
    match hook(vm, "reportError", &[error]) {
        Err(e) if vm.fatal.is_some() => Err(e),
        _ => Ok(()),
    }
}

fn with_event<T>(vm: &mut Vm, event: Value, f: impl FnOnce(&mut EventData) -> T) -> T {
    f(vm.host_data_mut::<EventData>(event).expect("an event"))
}

/// `$.currentEvent()`: the event whose listener runs now (`window.event`).
fn current_event(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    Ok(vm.document_data().current_event)
}

/// Calls the listeners of one target for one phase.
fn invoke(vm: &mut Vm, current: Value, event: Value, kind: &str, capture: Option<bool>, phase: u8, checkpoint: bool) -> JsResult<()> {
    if with_event(vm, event, |e| e.stop) {
        return Ok(());
    }
    // The handler attribute becomes a listener before the list is copied.
    if handler_source(vm, current, kind).is_some() {
        if let Err(e) = handler(vm, current, kind) {
            report(vm, e)?;
        }
    }
    let listeners: Vec<Listener> = match dom::js_data(vm, current) {
        Some(d) => d.listeners.iter().filter(|l| &*l.kind == kind && capture.is_none_or(|c| c == l.capture)).cloned().collect(),
        None => return Ok(()),
    };
    if listeners.is_empty() {
        let Some((_, old)) = LEGACY_TYPES.iter().find(|t| t.0 == kind) else { return Ok(()) };
        if with_event(vm, event, |e| !e.trusted) {
            return Ok(());
        }
        let usual = with_event(vm, event, |e| std::mem::replace(&mut e.kind, Rc::from(*old)));
        let r = invoke(vm, current, event, old, capture, phase, checkpoint);
        with_event(vm, event, |e| e.kind = usual);
        return r;
    }
    with_event(vm, event, |e| {
        e.current = current;
        e.phase = phase;
    });
    let is_window = current.as_obj() == Some(vm.realm.global);
    let in_shadow = vm.has_shadow_trees() && NodeId::from_value(vm, current).is_some_and(|n| vm.containing_shadow_root(n).is_some() || vm.is_shadow_root_node(n));
    for l in listeners {
        if !listener_starts(vm, &l, current, event) {
            continue;
        }
        let result = match listener_call(vm, &l, current, event, kind, is_window) {
            Ok(Some(call)) => {
                // `window.event` does not show an event of a listener in a shadow tree (DOM, 2.10).
                let shown = if in_shadow { Value::UNDEFINED } else { event };
                let before = std::mem::replace(&mut vm.document_data_mut().current_event, shown);
                let result = vm.call(call.f, call.this, &call.args);
                vm.document_data_mut().current_event = before;
                result.map(|v| call.result(vm, event, v))
            }
            Ok(None) => Ok(()),
            Err(e) => Err(e),
        };
        if let Err(e) = result {
            with_event(vm, event, |e| e.threw = true);
            report(vm, e)?;
        }
        with_event(vm, event, |e| e.passive = false);
        if checkpoint {
            // No script is on the stack: the microtasks run after each callback.
            super::run_jobs(vm)?;
        }
        if with_event(vm, event, |e| e.stop_now) {
            break;
        }
    }
    Ok(())
}

/// The work before the call of a listener of the copied list. False: the listener was removed.
fn listener_starts(vm: &mut Vm, l: &Listener, current: Value, event: Value) -> bool {
    if l.removed.get() {
        return false;
    }
    if l.once {
        l.removed.set(true);
        if let Some(d) = dom::js_data_mut(vm, current) {
            d.listeners.retain(|x| !Rc::ptr_eq(&x.removed, &l.removed));
        }
    }
    with_event(vm, event, |e| e.passive = l.passive);
    true
}

/// The call of one listener: the function, its `this`, and its arguments.
pub(crate) struct ListenerCall {
    pub f: Value,
    pub this: Value,
    pub args: Vec<Value>,
    /// The result of an event handler that cancels the event.
    cancel: Option<Value>,
}

impl ListenerCall {
    /// The work after the call returned `result`.
    fn result(&self, vm: &mut Vm, event: Value, result: Value) {
        if self.cancel == Some(result) {
            with_event(vm, event, |e| {
                if e.cancelable && !e.passive {
                    e.canceled = true;
                }
            });
        }
    }
}

/// Finds what the page calls for a listener. `None`: an event handler that has no function now.
fn listener_call(vm: &mut Vm, l: &Listener, current: Value, event: Value, kind: &str, is_window: bool) -> JsResult<Option<ListenerCall>> {
    if l.handler {
        // The handler can change between the copy of the list and this call.
        let f = dom::js_data(vm, current)
            .and_then(|d| d.listeners.iter().find(|x| Rc::ptr_eq(&x.removed, &l.removed)).map(|x| x.callback))
            .unwrap_or(Value::NULL);
        if !vm.is_callable(f) {
            return Ok(None);
        }
        // `window.onerror` gets five arguments, and `true` cancels the event.
        let special = is_window && kind == "error" && {
            let key = vm.key("message");
            vm.has_property(event.as_obj().expect("an event"), key)?
        };
        let mut args = Vec::new();
        if special {
            for name in ["message", "filename", "lineno", "colno", "error"] {
                let key = vm.key(name);
                args.push(vm.get(event.as_obj().expect("an event"), key, event)?);
            }
        } else {
            args.push(event);
        }
        return Ok(Some(ListenerCall { f, this: current, args, cancel: Some(Value::bool(special)) }));
    }
    if vm.is_callable(l.callback) {
        return Ok(Some(ListenerCall { f: l.callback, this: current, args: vec![event], cancel: None }));
    }
    let key = vm.key("handleEvent");
    let o = l.callback.as_obj().expect("a listener is an object");
    // The listener is an object of a script: the read sees it as the script sees it, also when the bindings
    // dispatch the event (js/convert.rs).
    let f = vm.in_script_view(|vm| vm.get(o, key, l.callback))?;
    if !vm.is_callable(f) {
        return vm.type_err("The listener has no function handleEvent");
    }
    Ok(Some(ListenerCall { f, this: l.callback, args: vec![event], cancel: None }))
}

// ---- A dispatch in steps ----

/// The dispatch of an event at one target that is not a node, in steps: the page calls each listener itself.
/// A task of a worker that can suspend uses it (`worker_task.rs`): the call of a listener is then a run of the
/// engine that no native function is around. The listeners see the same event as with `dispatch`.
pub(crate) struct Steps {
    event: Value,
    target: Value,
    kind: Rc<str>,
    listeners: Vec<Listener>,
    next: usize,
    /// The call that runs now.
    call: Option<ListenerCall>,
    /// The handle of an array with the event and the callbacks: they are roots between two steps. The caller
    /// of `steps_begin` releases it after the dispatch.
    pub held: gloria_js::Handle,
}

/// Starts the dispatch of `event` at `target`.
pub(crate) fn steps_begin(vm: &mut Vm, target: Value, event: Value) -> JsResult<Steps> {
    let kind = with_event(vm, event, |e| {
        e.target = target;
        e.related_now = e.related;
        e.path = vec![target];
        e.path_flags = vec![0];
        e.dispatching = true;
        e.stop = false;
        e.stop_now = false;
        e.kind.clone()
    });
    // The handler attribute becomes a listener before the list is copied.
    if handler_source(vm, target, &kind).is_some() {
        if let Err(e) = handler(vm, target, &kind) {
            report(vm, e)?;
        }
    }
    let listeners: Vec<Listener> = dom::js_data(vm, target).map(|d| d.listeners.iter().filter(|l| l.kind == kind).cloned().collect()).unwrap_or_default();
    with_event(vm, event, |e| {
        e.current = target;
        e.phase = 2;
    });
    let mut values = vec![event, target];
    values.extend(listeners.iter().map(|l| l.callback));
    let held = Value::obj(vm.new_array(values));
    let held = vm.root(held);
    Ok(Steps { event, target, kind, listeners, next: 0, call: None, held })
}

/// The next call of the dispatch. `None`: the dispatch is at its end, and the event is not in a dispatch any more.
pub(crate) fn steps_next(vm: &mut Vm, steps: &mut Steps) -> JsResult<Option<(Value, Value, Vec<Value>)>> {
    let is_window = steps.target.as_obj() == Some(vm.realm.global);
    while steps.next < steps.listeners.len() {
        let l = steps.listeners[steps.next].clone();
        steps.next += 1;
        if !listener_starts(vm, &l, steps.target, steps.event) {
            continue;
        }
        match listener_call(vm, &l, steps.target, steps.event, &steps.kind, is_window) {
            Ok(Some(call)) => {
                let out = (call.f, call.this, call.args.clone());
                steps.call = Some(call);
                return Ok(Some(out));
            }
            Ok(None) => steps_after(vm, steps, None)?,
            Err(e) => steps_after(vm, steps, Some(e))?,
        }
    }
    with_event(vm, steps.event, |e| {
        e.phase = 0;
        e.current = Value::NULL;
        e.dispatching = false;
        e.stop = false;
        e.stop_now = false;
        e.path.clear();
        e.path_flags.clear();
    });
    Ok(None)
}

/// The call that `steps_next` gave ended with `result`.
pub(crate) fn steps_done(vm: &mut Vm, steps: &mut Steps, result: JsResult<Value>) -> JsResult<()> {
    let call = steps.call.take();
    match result {
        Ok(v) => {
            if let Some(call) = call {
                call.result(vm, steps.event, v);
            }
            steps_after(vm, steps, None)
        }
        Err(e) => steps_after(vm, steps, Some(e)),
    }
}

fn steps_after(vm: &mut Vm, steps: &mut Steps, error: Option<Value>) -> JsResult<()> {
    if let Some(e) = error {
        report(vm, e)?;
    }
    if with_event(vm, steps.event, |e| {
        e.passive = false;
        e.stop_now
    }) {
        steps.next = steps.listeners.len();
    }
    Ok(())
}

/// True if a click on the element does something by default.
fn has_activation(vm: &Vm, n: NodeId) -> bool {
    ["input", "button", "select", "textarea", "option", "label"].iter().any(|t| vm.is_html(n, t))
        || crate::navigate::link_href(vm, n).is_some()
        || crate::input::focus::is_details_summary(vm, n)
        || crate::input::media::has_bar(vm, n)
}

/// The `details` element that a click on the element opens or closes: the parent of its first `summary`, or the
/// element itself if it shows the summary of the user agent.
fn details_of_summary(vm: &Vm, n: NodeId) -> Option<NodeId> {
    if crate::input::focus::has_default_summary(vm, n) {
        Some(n)
    } else if crate::input::focus::is_details_summary(vm, n) {
        vm.parent_element(n)
    } else {
        None
    }
}

fn check_kind(vm: &Vm, n: NodeId) -> Option<bool> {
    if !vm.is_html(n, "input") || vm.state(n).contains(ElementState::DISABLED) {
        return None;
    }
    match vm.attr(n, "type").map(str::to_ascii_lowercase).as_deref() {
        Some("checkbox") => Some(false),
        Some("radio") => Some(true),
        _ => None,
    }
}

/// Dispatches an event at a target. Returns true if no listener canceled the event.
/// With `checkpoint`, the microtasks run after each listener (the page called, and no script is on the stack).
pub(crate) fn dispatch(vm: &mut Vm, target: Value, event: Value, checkpoint: bool) -> JsResult<bool> {
    let (kind, composed, related) = with_event(vm, event, |e| (e.kind.clone(), e.composed, e.related));
    // The path: the target, its ancestors, and the window for a node of the document. The parent of a node in a
    // slot is the slot, and the parent of a shadow root is its host. An event that is not composed stops at the
    // shadow root of the tree of its target.
    let mut path = vec![target];
    let mut flags = vec![0u8];
    // For each item of the path: the target and the related target as the tree of the item sees them.
    let mut seen: Vec<(Value, Value)> = vec![(target, related)];
    if let Some(n) = NodeId::from_value(vm, target) {
        let shadow = vm.has_shadow_trees();
        // The shadow roots that contain the item, with the innermost one last.
        let mut inside = if shadow { shadow_roots_around(vm, n) } else { Vec::new() };
        inside.reverse();
        let mut target_chain = if shadow { Some(Retarget::new(vm, n, &inside)) } else { None };
        let mut related_chain = match NodeId::from_value(vm, related) {
            Some(r) if shadow => Some(Retarget::new(vm, r, &inside)),
            _ => None,
        };
        if let Some(chain) = &related_chain {
            let r = chain.at();
            // An event between two nodes of one shadow tree does not leave the tree; an event from a host to a
            // node of its own shadow tree does not start.
            if r == n && !same(related, target) {
                return Ok(true);
            }
            seen[0].1 = r.value();
        }
        if vm.shadow_data(n).is_some_and(|d| !d.open) {
            flags[0] |= ROOT_OF_CLOSED_TREE;
        }
        let tree_root = if shadow { Some(vm.root_of(n)) } else { None };
        let mut cur = n;
        loop {
            let mut flag = 0;
            let parent = if let Some(slot) = if shadow { vm.assigned_slot(cur) } else { None } {
                let root = vm.root_of(slot);
                if vm.shadow_data(root).is_some_and(|d| !d.open) {
                    flag |= SLOT_IN_CLOSED_TREE;
                }
                for chain in target_chain.iter_mut().chain(related_chain.iter_mut()) {
                    chain.enter(inside.len(), root);
                }
                inside.push(root);
                slot
            } else if let Some(p) = vm.parent(cur) {
                p
            } else if let Some(host) = if shadow { vm.shadow_host(cur) } else { None } {
                if !composed && tree_root == Some(cur) {
                    break;
                }
                for chain in target_chain.iter_mut().chain(related_chain.iter_mut()) {
                    chain.leave(inside.len());
                }
                inside.pop();
                host
            } else {
                break;
            };
            if vm.shadow_data(parent).is_some_and(|d| !d.open) {
                flag |= ROOT_OF_CLOSED_TREE;
            }
            let t = target_chain.as_ref().map_or(target, |c| c.at().value());
            let r = related_chain.as_ref().map_or(related, |c| c.at().value());
            // The event came to the related target: the trees outside do not see it.
            if same(t, parent.value()) && same(r, parent.value()) {
                break;
            }
            path.push(parent.value());
            flags.push(flag);
            seen.push((t, r));
            cur = parent;
        }
        if vm.kind(cur) == NodeKind::Document && &*kind != "load" {
            path.push(Value::obj(vm.realm.global));
            flags.push(0);
            seen.push(*seen.last().expect("the path has the target"));
        }
    } else {
        // A request of a database, its transaction, and its connection (`$.setParent`).
        while let Some(parent) = vm.host_data::<dom::Target>(*path.last().expect("the path has the target")).map(|t| t.parent).filter(|p| p.is_object()) {
            path.push(parent);
            flags.push(0);
            seen.push((target, related));
        }
    }
    let bubbles = with_event(vm, event, |e| {
        e.target = target;
        e.path = path.clone();
        e.path_flags = flags;
        e.dispatching = true;
        e.threw = false;
        e.stop = false;
        e.stop_now = false;
        e.bubbles
    });

    // The activation behavior of a click (HTML Standard, "activation behavior").
    let activation = if &*kind == "click" {
        let target = path.first().and_then(|v| NodeId::from_value(vm, *v)).filter(|n| crate::input::focus::has_default_summary(vm, *n));
        // The copy of a `use` element has no nodes: its link comes from the page.
        let link = vm.document_data_mut().copied_link.take().filter(|l| same(path[0], l.0.value())).map(|l| l.1);
        // A listener can remove the link from the document.
        vm.document_data_mut().pinned.extend(link);
        target.or(link).or_else(|| path.iter().take(if bubbles { path.len() } else { 1 }).filter_map(|v| NodeId::from_value(vm, *v)).find(|n| has_activation(vm, *n)))
    } else {
        None
    };
    // The legacy-pre-activation behavior: a checkbox changes before the listeners run.
    let mut undo: Option<(bool, Option<NodeId>)> = None;
    if let Some(a) = activation {
        if let Some(radio) = check_kind(vm, a) {
            let was = vm.checked(a);
            let other = if radio { crate::forms::radio_group(vm, a).into_iter().find(|o| *o != a && vm.checked(*o)) } else { None };
            if let Some(o) = other {
                vm.set_checked(o, false);
            }
            vm.set_checked(a, if radio { true } else { !was });
            super::node::set_indeterminate(vm, a, false);
            undo = Some((was, other));
        }
    }

    // A shadow host is a target for the listeners of its tree: they run at the target phase, and they run for an
    // event that does not bubble.
    let at_target = |i: usize| same(seen[i].0, path[i]);
    let see = |vm: &mut Vm, i: usize| {
        with_event(vm, event, |e| {
            e.target = seen[i].0;
            e.related_now = seen[i].1;
        })
    };
    for i in (1..path.len()).rev() {
        see(vm, i);
        invoke(vm, path[i], event, &kind, Some(true), if at_target(i) { 2 } else { 1 }, checkpoint)?;
    }
    for (i, item) in path.iter().enumerate() {
        if i == 0 {
            // The first target: its listeners run in the order in which the script added them.
            see(vm, i);
            invoke(vm, *item, event, &kind, None, 2, checkpoint)?;
        } else if at_target(i) {
            see(vm, i);
            invoke(vm, *item, event, &kind, Some(false), 2, checkpoint)?;
        } else if bubbles {
            see(vm, i);
            invoke(vm, *item, event, &kind, Some(false), 3, checkpoint)?;
        }
    }
    // After the dispatch, the event has the target that the outermost tree saw. A target in a shadow tree is
    // not shown.
    let last = *seen.last().expect("the path has the target");
    let hide = NodeId::from_value(vm, last.0).is_some_and(|n| vm.containing_shadow_root(n).is_some());
    let canceled = with_event(vm, event, |e| {
        e.phase = 0;
        e.current = Value::NULL;
        e.dispatching = false;
        e.stop = false;
        e.stop_now = false;
        e.path.clear();
        e.path_flags.clear();
        (e.target, e.related_now) = if hide { (Value::NULL, Value::NULL) } else { last };
        e.canceled
    });

    if let Some(a) = activation {
        match (canceled, undo) {
            (true, Some((was, other))) => {
                vm.set_checked(a, was);
                if let Some(o) = other {
                    vm.set_checked(o, true);
                }
            }
            (true, None) => {}
            (false, Some((was, _))) => {
                if vm.checked(a) != was && vm.is_connected(a) {
                    fire(vm, a.value(), "Event", "input", true, false, checkpoint)?;
                    // A click of a script is not a change by the user.
                    if with_event(vm, event, |e| e.trusted) {
                        vm.set_state(a, ElementState::USER_VALIDITY, true);
                    }
                    fire(vm, a.value(), "Event", "change", true, false, checkpoint)?;
                }
            }
            // A summary opens or closes its `details` element now: a script that calls `click()` reads the new
            // state after the call. `Page::activate` does the same for a host that calls it.
            (false, None) if details_of_summary(vm, a).is_some() => {
                let details = details_of_summary(vm, a).expect("the summary has a `details` element");
                if vm.has_attr(details, "open") {
                    vm.remove_attr(details, "open");
                } else {
                    vm.set_attr(details, "open", "");
                }
            }
            (false, None) => {
                // A submit button of a form whose `formdata` event runs now submits nothing.
                let form = crate::forms::is_submit_button(vm, a).then(|| crate::forms::form_owner(vm, a)).flatten();
                let constructing = form.is_some_and(|f| super::net::constructing(vm, f));
                if !constructing && !vm.state(a).contains(ElementState::DISABLED) {
                    // A script that calls `click()` reads the state of the popover after the call.
                    super::toplayer::invoke_button(vm, a, path[0])?;
                    // The same is true for the state of a form. A click of the user has its action in the page, after the event.
                    if !with_event(vm, event, |e| e.trusted) && activate_form_part(vm, a, form, checkpoint)? {
                        return Ok(true);
                    }
                    // A link to a fragment of the document navigates in the call, as `location.hash` does.
                    if !with_event(vm, event, |e| e.trusted) {
                        if let Some(url) = fragment_link(vm, a) {
                            let url = vm.str(&url);
                            hook(vm, "fragmentNavigation", &[url, Value::FALSE, Value::FALSE, a.value(), Value::TRUE])?;
                            return Ok(true);
                        }
                    }
                    // The other default actions (a link, a picker) belong to the page.
                    vm.document_data_mut().pinned.push(a);
                    // A script often revokes a `blob:` URL after `click()`: the page reads the file now.
                    // A longer URL is not a `blob:` URL of the page, or it has a long fragment.
                    let user = with_event(vm, event, |e| e.trusted);
                    let file = crate::navigate::link_download(vm, a).filter(|l| l.0.len() <= 4096).map(|(href, name)| (href.to_string(), crate::download::short_name(name)));
                    if let Some(c) = core(vm) {
                        let file = file.filter(|_| c.actions.len() < crate::download::MAX_WAITING).and_then(|(href, name)| c.blob_file(&href, &name));
                        c.actions.push_back(file.map_or(crate::page::Action::Activate(a, user), |f| crate::page::Action::SaveBlob(Box::new(f))));
                    }
                }
            }
        }
    }
    Ok(!canceled)
}

/// The URL of a link that navigates the frame of its document to a fragment of the document (`Page::follow_link` does the
/// other links).
fn fragment_link(vm: &mut Vm, a: NodeId) -> Option<String> {
    let href = crate::navigate::link_href(vm, a)?.to_string();
    if vm.has_attr(a, "download") || crate::editing::is_editable(vm, a) || !vm.is_connected(a) || vm.document_of(a) != vm.document() {
        return None;
    }
    let target = vm.attr(a, "target").unwrap_or("").to_string();
    with_core(vm, |vm, c| {
        let frame = crate::frames::target_frame(vm, c, &target);
        let url = crate::navigate::resolve(&c.base_url, crate::ascii::trim_c0_space(&href));
        (frame.is_none_or(|f| f == c.frame_id) && c.fragment_navigation_ok(&url)).then_some(url)
    })
    .flatten()
}

/// The activation behavior of a submit button, of a reset button, and of a label for a click of a script. The result is
/// false for an element of another kind. `form` is the form of a submit button.
fn activate_form_part(vm: &mut Vm, a: NodeId, form: Option<NodeId>, checkpoint: bool) -> JsResult<bool> {
    use crate::forms;
    if let Some(form) = form {
        forms::submit(vm, form, Some(a), (0, 0), true, checkpoint)?;
        return Ok(true);
    }
    if forms::is_reset_button(vm, a) {
        if let Some(form) = forms::form_owner(vm, a) {
            if fire(vm, form.value(), "Event", "reset", true, true, checkpoint)? && vm.is_connected(form) {
                forms::reset(vm, form);
                super::queue_form_resets(vm, form)?;
            }
        }
        return Ok(true);
    }
    if vm.is_html(a, "label") {
        let Some(control) = crate::input::labeled_control(vm, a).filter(|c| !forms::is_disabled(vm, *c)) else { return Ok(true) };
        script_focus(vm, control, false)?;
        if crate::input::text_control_kind(vm, control).is_none() {
            let click = crate::page::DomEvent::pointer("PointerEvent", "click", 0.0, 0.0, crate::page::PointerButton::Primary, false);
            let init = click.init(vm);
            fire_with(vm, control.value(), click.interface, &click.kind, init, checkpoint)?;
        }
        return Ok(true);
    }
    Ok(false)
}

/// Makes an event of an interface of the prelude and dispatches it. The event is trusted.
pub(crate) fn fire(vm: &mut Vm, target: Value, interface: &str, kind: &str, bubbles: bool, cancelable: bool, checkpoint: bool) -> JsResult<bool> {
    let init = event_init(vm);
    vm.data(init, "bubbles", Value::bool(bubbles), WEC);
    vm.data(init, "cancelable", Value::bool(cancelable), WEC);
    fire_with(vm, target, interface, kind, init, checkpoint)
}

/// A new init dictionary for `fire_with`: an object without a prototype. A change of the prototype later would
/// start a new epoch of the inline caches for each event.
/// Each value must have the type of its member in the prelude (a number, a boolean, a string, a node, or
/// null): the constructors of the prelude take the values without a conversion (`fill` in `prelude.js`).
pub(crate) fn event_init(vm: &mut Vm) -> ObjId {
    vm.heap.alloc_object(Value::NULL, ObjectKind::Ordinary)
}

/// The same, with an init dictionary that the caller made (`event_init`).
pub(crate) fn fire_with(vm: &mut Vm, target: Value, interface: &str, kind: &str, init: ObjId, checkpoint: bool) -> JsResult<bool> {
    let (i, k) = (vm.str(interface), vm.str(kind));
    // The constructor of the prelude reads the dictionary in the view of the scripts (`convert.rs`). Without a
    // prototype, it reads only the members of Rust, and a script does not get the dictionary.
    // `event_init` makes it so; this call then does nothing.
    vm.heap.set_proto(init, Value::NULL);
    let event = hook(vm, "makeEvent", &[i, k, Value::obj(init)])?;
    // The events of the user interface go out of a shadow tree (UI Events, `composed`).
    let composed = matches!(interface, "UIEvent" | "MouseEvent" | "WheelEvent" | "PointerEvent" | "KeyboardEvent" | "InputEvent" | "FocusEvent" | "CompositionEvent" | "TouchEvent" | "DragEvent")
        || (interface == "Event" && kind == "input");
    // An enter event and a leave event go to one element each.
    let composed = composed && !matches!(kind, "pointerenter" | "pointerleave" | "mouseenter" | "mouseleave");
    with_event(vm, event, |e| {
        e.trusted = true;
        e.composed |= composed;
    });
    dispatch_timed(vm, target, event, checkpoint)
}

/// Dispatches an event of the user agent, and records its times for the performance timeline (`crate::metrics`).
fn dispatch_timed(vm: &mut Vm, target: Value, event: Value, checkpoint: bool) -> JsResult<bool> {
    let (kind, start, cancelable) = with_event(vm, event, |e| (e.kind.clone(), e.time, e.cancelable));
    let Some(index) = crate::metrics::event_index(&kind) else {
        return dispatch(vm, target, event, checkpoint);
    };
    let begin = now(vm);
    let out = dispatch(vm, target, event, checkpoint);
    let node = NodeId::from_value(vm, target);
    crate::metrics::note_event(vm, index, start, begin, cancelable, node);
    out
}

/// Dispatches an event that a hook of the bindings made, as an event of the user agent.
pub(crate) fn fire_made(vm: &mut Vm, target: Value, event: Value, checkpoint: bool) -> JsResult<bool> {
    with_event(vm, event, |e| {
        e.trusted = true;
        e.composed = true;
    });
    dispatch_timed(vm, target, event, checkpoint)
}

/// Dispatches an event that the bindings made, with the microtasks after each listener. The event is trusted. The
/// result is: no listener canceled the event, and a listener threw an exception.
pub(crate) fn dispatch_watched(vm: &mut Vm, target: Value, event: Value) -> JsResult<(bool, bool)> {
    with_event(vm, event, |e| e.trusted = true);
    let kept = dispatch(vm, target, event, true)?;
    Ok((kept, with_event(vm, event, |e| e.threw)))
}

fn dispatch_event(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    dispatch_as(vm, this, args, false)
}

fn dispatch_as(vm: &mut Vm, this: Value, args: &[Value], trusted: bool) -> R {
    let target = target_of(vm, this)?;
    let event = arg(args, 0);
    if vm.host_data::<EventData>(event).is_none() {
        return vm.type_err("The argument is not an Event");
    }
    if with_event(vm, event, |e| e.dispatching) {
        return dom_err(vm, "InvalidStateError", "The event is already being dispatched");
    }
    if with_event(vm, event, |e| e.blank) {
        return dom_err(vm, "InvalidStateError", "The event has no type: initialize it first");
    }
    with_event(vm, event, |e| e.trusted = trusted);
    Ok(Value::bool(dispatch(vm, target, event, false)?))
}

/// Moves the focus to an element, or away from all elements. The function dispatches the focus events.
pub(crate) fn set_focus(vm: &mut Vm, to: Option<NodeId>, checkpoint: bool, show: bool) -> JsResult<()> {
    let old = vm.document_data().focus;
    // A script can call `focus` of its document for an element of another document, or the element moved to it.
    let other = to.is_some_and(|n| vm.document_of(n) != vm.document());
    if old == to || other {
        return Ok(());
    }
    // A shadow host matches `:focus` while an element of its shadow tree has the focus.
    for (node, on) in [(old, false), (to, true)] {
        let mut cur = node;
        while let Some(n) = cur {
            vm.set_state(n, ElementState::FOCUS, on);
            cur = vm.containing_shadow_root(n).and_then(|r| vm.shadow_host(r));
        }
        if !on {
            vm.document_data_mut().focus = to;
        }
    }
    let related = |vm: &mut Vm, v: Option<NodeId>| {
        let init = event_init(vm);
        vm.data(init, "relatedTarget", super::nv(v), WEC);
        init
    };
    if let Some(o) = old.filter(|o| vm.is_connected(*o)) {
        let init = related(vm, to);
        fire_with(vm, o.value(), "FocusEvent", "blur", init, checkpoint)?;
        let init = related(vm, to);
        vm.data(init, "bubbles", Value::TRUE, WEC);
        fire_with(vm, o.value(), "FocusEvent", "focusout", init, checkpoint)?;
    }
    if let Some(n) = to.filter(|n| vm.document_data().focus == Some(*n)) {
        if show {
            super::node::count_ancestors(vm, n)?;
            let steps = super::with_core(vm, |vm, c| {
                c.update_layout(vm);
                c.show_element(vm, n, crate::scroll::IF_NEEDED, Behavior::Auto, Intent::End, Around::SameOrigin)
            });
            vm.tick(steps.unwrap_or(0))?;
        }
        let init = related(vm, old);
        fire_with(vm, n.value(), "FocusEvent", "focus", init, checkpoint)?;
        let init = related(vm, old);
        vm.data(init, "bubbles", Value::TRUE, WEC);
        fire_with(vm, n.value(), "FocusEvent", "focusin", init, checkpoint)?;
    }
    Ok(())
}

/// True if the element has a box (HTML Standard, "being rendered"). The descendants of an element with `display: none`
/// have no style. An `area` element has no box, and it can have the focus.
fn rendered(vm: &Vm, n: NodeId) -> bool {
    vm.is_html(n, "area") || vm.style(n).is_some_and(|s| s.display != crate::style::Display::None)
}

/// True if the element can have the focus.
pub(crate) fn focusable(vm: &Vm, n: NodeId) -> bool {
    if vm.state(n).contains(ElementState::DISABLED) || !vm.is_connected(n) || crate::toplayer::is_inert(vm, n) || !rendered(vm, n) {
        return false;
    }
    vm.has_attr(n, "tabindex")
        || crate::editing::editing_host(vm, n) == Some(n)
        || ["button", "select", "textarea"].iter().any(|t| vm.is_html(n, t))
        || (vm.is_html(n, "input") && vm.attr(n, "type") != Some("hidden"))
        || (crate::navigate::link_href(vm, n).is_some() && !crate::editing::is_editable(vm, n))
        || crate::input::media::has_bar(vm, n)
}

/// `$.focus(el, preventScroll)`.
fn internal_focus(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = super::this_el(vm, arg(args, 0))?;
    // The content that `content-visibility: hidden` skips does not get the focus. The styles can be old: a script
    // shows the content and gives it the focus in one task.
    super::node::count_ancestors(vm, el)?;
    if vm.is_skipped(el) {
        super::with_core(vm, |vm, c| c.update_layout(vm));
        if vm.is_skipped(el) {
            return Ok(Value::UNDEFINED);
        }
    }
    // An element that is not rendered does not get the focus. The style of an element in an element with
    // `display: none` is not in its slot, and the styles can be old.
    if !rendered(vm, el) {
        super::with_core(vm, |vm, c| c.update_layout(vm));
    }
    if let Some(el) = focus_target(vm, el) {
        let still = vm.to_boolean(arg(args, 1));
        script_focus(vm, el, still)?;
    }
    Ok(Value::UNDEFINED)
}

/// Moves the focus for a script (HTML Standard, `focus()`). `still` is `preventScroll`.
pub(crate) fn script_focus(vm: &mut Vm, el: NodeId, still: bool) -> JsResult<()> {
    super::with_core(vm, |_, c| c.script_focus = true);
    set_focus(vm, Some(el), false, !still)
}

/// The element that gets the focus when a script or the user gives the focus to `el`: the element, or the first
/// element in the shadow tree of a host with `delegatesFocus` that can have the focus.
pub(crate) fn focus_target(vm: &Vm, el: NodeId) -> Option<NodeId> {
    let delegate = vm.shadow_root(el).filter(|r| vm.shadow_data(*r).is_some_and(|d| d.delegates_focus));
    match delegate {
        // The host keeps the focus that an element of its shadow tree has.
        Some(root) => match vm.document_data().focus.filter(|f| vm.composed_contains(root, *f)) {
            Some(f) => Some(f),
            None => {
                let all = vm.flat_descendants(el);
                let first = all.iter().find(|n| vm.has_attr(**n, "autofocus") && focusable(vm, **n)).or_else(|| all.iter().find(|n| focusable(vm, **n))).copied();
                // A host in the shadow tree can delegate again. The stack is not a risk: the tree gets smaller.
                first.map(|n| if vm.shadow_root(n).is_some() && !crate::guard::stack_low() { focus_target(vm, n).unwrap_or(n) } else { n })
            }
        },
        None => focusable(vm, el).then_some(el),
    }
}

fn internal_blur(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = super::this_el(vm, arg(args, 0))?;
    if vm.document_data().focus == Some(el) {
        set_focus(vm, None, false, false)?;
    }
    Ok(Value::UNDEFINED)
}

pub(crate) fn install(vm: &mut Vm, protos: &HashMap<&'static str, ObjId>) {
    define(
        vm,
        protos["EventTarget"],
        &[("addEventListener", 2, add_event_listener), ("removeEventListener", 2, remove_event_listener), ("dispatchEvent", 1, dispatch_event)],
        &[],
    );
    define(
        vm,
        protos["Event"],
        &[
            ("stopPropagation", 0, ev_stop),
            ("stopImmediatePropagation", 0, ev_stop_now),
            ("preventDefault", 0, ev_prevent),
            ("composedPath", 0, ev_composed_path),
            ("initEvent", 1, ev_init),
        ],
        &[
            ("type", ev_type, None),
            ("target", ev_target, None),
            ("srcElement", ev_target, None),
            ("currentTarget", ev_current, None),
            ("eventPhase", ev_phase, None),
            ("bubbles", ev_bubbles, None),
            ("cancelable", ev_cancelable, None),
            ("composed", ev_composed, None),
            ("isTrusted", ev_trusted, None),
            ("defaultPrevented", ev_prevented, None),
            ("returnValue", ev_return_value, Some(ev_set_return_value)),
            ("cancelBubble", ev_cancel_bubble, Some(ev_set_cancel_bubble)),
            ("timeStamp", ev_time, None),
        ],
    );
}

/// `$.clicking(node, start)`: the start and the end of `click()`. The start is false if the `click()` of the element runs
/// already. The state ends with its task, because the page can stop a listener.
fn internal_clicking(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let node = super::node_arg(vm, arg(args, 0))?;
    let start = vm.to_boolean(arg(args, 1));
    let Some(c) = core(vm) else { return Ok(Value::FALSE) };
    let now = (node, c.task_number);
    let first = !c.clicking.contains(&now);
    c.clicking.retain(|e| e.1 == now.1 && (start || *e != now));
    if start && first {
        c.clicking.push(now);
    }
    Ok(Value::bool(first))
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    vm.method(internal, "dispatch", 1, internal_dispatch);
    vm.method(internal, "clicking", 2, internal_clicking);
    vm.method(internal, "setEvent", 4, set_event);
    vm.method(internal, "blankEvent", 1, blank_event);
    vm.method(internal, "listens", 2, internal_listens);
    vm.method(internal, "currentEvent", 0, current_event);
    vm.method(internal, "related", 1, internal_related);
    vm.method(internal, "setRelated", 2, internal_set_related);
    vm.method(internal, "focus", 1, internal_focus);
    vm.method(internal, "blur", 1, internal_blur);
}
