//! Events: the `Event` object, the listeners of an event target, and the dispatch algorithm of the DOM Standard.
//!
//! `Event` is a host object. The interfaces that extend it (`MouseEvent`, `KeyboardEvent`) are classes of the prelude.

use super::{arg, core, define, dom_err, hook, js, string, R};
use crate::dom::{self, DomTree, ElementState, Listener, NodeId, NodeKind};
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
    time: f64,
}

impl HostObject for EventData {
    fn trace(&self, tracer: &mut Tracer) {
        tracer.mark(self.target);
        tracer.mark(self.current);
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

fn ev_composed_path(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let path = ev(vm, this)?.path.clone();
    Ok(Value::obj(vm.new_array(path)))
}

fn ev_init(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let kind = string(vm, arg(args, 0))?;
    let (bubbles, cancelable) = (vm.to_boolean(arg(args, 1)), vm.to_boolean(arg(args, 2)));
    let e = ev(vm, this)?;
    if !e.dispatching {
        e.kind = Rc::from(kind.as_str());
        e.bubbles = bubbles;
        e.cancelable = cancelable;
        e.stop = false;
        e.stop_now = false;
        e.canceled = false;
        e.target = Value::NULL;
    }
    Ok(Value::UNDEFINED)
}

/// `$.setTrusted(event)`: the page made the event.
fn internal_set_trusted(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    ev(vm, arg(args, 0))?.trusted = true;
    Ok(Value::UNDEFINED)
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
    passive: bool,
    signal: Value,
}

fn options(vm: &mut Vm, v: Value) -> JsResult<Options> {
    let mut o = Options { capture: false, once: false, passive: false, signal: Value::UNDEFINED };
    if v.is_object() {
        o.capture = flag(vm, v, "capture")?;
        o.once = flag(vm, v, "once")?;
        o.passive = flag(vm, v, "passive")?;
        let key = vm.key("signal");
        o.signal = vm.get(v.as_obj().expect("an object"), key, v)?;
    } else {
        o.capture = vm.to_boolean(v);
    }
    Ok(o)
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
    let data = dom::js_data_mut(vm, target).expect("an event target");
    if data.listeners.iter().any(|l| !l.handler && *l.kind == *kind && l.capture == o.capture && l.callback == callback) {
        return Ok(Value::UNDEFINED);
    }
    data.listeners.push(Listener {
        kind: Rc::from(kind.as_str()),
        callback,
        capture: o.capture,
        once: o.once,
        passive: o.passive,
        handler: false,
        removed: Rc::new(Cell::new(false)),
    });
    if !o.signal.is_undefined() {
        let kind = vm.str(&kind);
        hook(vm, "signalFollow", &[o.signal, target, kind, callback, Value::bool(o.capture)])?;
    }
    Ok(Value::UNDEFINED)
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
    &["load", "unload", "beforeunload", "resize", "scroll", "error", "focus", "blur", "hashchange", "popstate", "pageshow", "pagehide", "message", "online", "offline", "storage"];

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
    let source = vm.attr(el, &format!("on{kind}"))?.to_string();
    Some((el, source))
}

/// The event handler of a target (`onclick`). The function compiles the handler attribute at the first use.
fn handler(vm: &mut Vm, target: Value, kind: &str) -> JsResult<Value> {
    if let Some(l) = dom::js_data(vm, target).and_then(|d| d.listeners.iter().find(|l| l.handler && &*l.kind == kind)) {
        return Ok(l.callback);
    }
    let Some((el, source)) = handler_source(vm, target, kind) else { return Ok(Value::NULL) };
    let (name, source) = (vm.str(kind), vm.str(&source));
    // A source text with a syntax error gives `null`. The prelude reports the error.
    let f = hook(vm, "compileHandler", &[el.value(), name, source])?;
    set_handler(vm, target, kind, f, true);
    Ok(f)
}

fn set_handler(vm: &mut Vm, target: Value, kind: &str, f: Value, first: bool) {
    let Some(data) = dom::js_data_mut(vm, target) else { return };
    if let Some(l) = data.listeners.iter_mut().find(|l| l.handler && &*l.kind == kind) {
        l.callback = f;
        return;
    }
    let l = Listener { kind: Rc::from(kind), callback: f, capture: false, once: false, passive: false, handler: true, removed: Rc::new(Cell::new(false)) };
    if first {
        data.listeners.insert(0, l);
    } else {
        data.listeners.push(l);
    }
}

/// `$.handler(target, type)` and `$.setHandler(target, type, f)`: the accessors `onclick` of the prelude use them.
fn internal_handler(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let target = target_of(vm, arg(args, 0))?;
    let kind = string(vm, arg(args, 1))?;
    handler(vm, target, &kind)
}

fn internal_set_handler(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let target = target_of(vm, arg(args, 0))?;
    let kind = string(vm, arg(args, 1))?;
    let f = if arg(args, 2).is_object() { arg(args, 2) } else { Value::NULL };
    set_handler(vm, target, &kind, f, false);
    Ok(Value::UNDEFINED)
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
        return Ok(());
    }
    with_event(vm, event, |e| {
        e.current = current;
        e.phase = phase;
    });
    let is_window = current.as_obj() == Some(vm.realm.global);
    for l in listeners {
        if l.removed.get() {
            continue;
        }
        if l.once {
            l.removed.set(true);
            if let Some(d) = dom::js_data_mut(vm, current) {
                d.listeners.retain(|x| !Rc::ptr_eq(&x.removed, &l.removed));
            }
        }
        with_event(vm, event, |e| e.passive = l.passive);
        let result = if l.handler {
            call_handler(vm, &l, current, event, kind, is_window)
        } else if vm.is_callable(l.callback) {
            vm.call(l.callback, current, &[event]).map(|_| ())
        } else {
            let key = vm.key("handleEvent");
            let o = l.callback.as_obj().expect("a listener is an object");
            vm.get(o, key, l.callback).and_then(|f| {
                if vm.is_callable(f) {
                    vm.call(f, l.callback, &[event]).map(|_| ())
                } else {
                    vm.type_err("The listener has no function handleEvent")
                }
            })
        };
        if let Err(e) = result {
            report(vm, e)?;
        }
        with_event(vm, event, |e| e.passive = false);
        if checkpoint {
            // No script is on the stack: the microtasks run after each callback.
            gloria_js::builtins::promise::run_jobs(vm)?;
        }
        if with_event(vm, event, |e| e.stop_now) {
            break;
        }
    }
    Ok(())
}

fn call_handler(vm: &mut Vm, l: &Listener, current: Value, event: Value, kind: &str, is_window: bool) -> JsResult<()> {
    // The handler can change between the copy of the list and this call.
    let f = dom::js_data(vm, current)
        .and_then(|d| d.listeners.iter().find(|x| Rc::ptr_eq(&x.removed, &l.removed)).map(|x| x.callback))
        .unwrap_or(Value::NULL);
    if !vm.is_callable(f) {
        return Ok(());
    }
    // `window.onerror` gets five arguments, and `true` cancels the event.
    let special = is_window && kind == "error" && {
        let key = vm.key("message");
        vm.has_property(event.as_obj().expect("an event"), key)?
    };
    let result = if special {
        let mut args = Vec::new();
        for name in ["message", "filename", "lineno", "colno", "error"] {
            let key = vm.key(name);
            args.push(vm.get(event.as_obj().expect("an event"), key, event)?);
        }
        vm.call(f, current, &args)?
    } else {
        vm.call(f, current, &[event])?
    };
    let cancel = if special { result == Value::TRUE } else { result == Value::FALSE };
    if cancel {
        with_event(vm, event, |e| {
            if e.cancelable {
                e.canceled = true;
            }
        });
    }
    Ok(())
}

/// True if a click on the element does something by default.
fn has_activation(vm: &Vm, n: NodeId) -> bool {
    vm.is_html(n, "input") || vm.is_html(n, "button") || vm.is_html(n, "label") || vm.is_html(n, "summary")
        || ((vm.is_html(n, "a") || vm.is_html(n, "area")) && vm.has_attr(n, "href"))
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
    let kind = with_event(vm, event, |e| e.kind.clone());
    // The path: the target, its ancestors, and the window for a node of the document.
    let mut path = vec![target];
    if let Some(n) = NodeId::from_value(vm, target) {
        let mut cur = n;
        while let Some(p) = vm.parent(cur) {
            path.push(p.value());
            cur = p;
        }
        if vm.kind(cur) == NodeKind::Document && &*kind != "load" {
            path.push(Value::obj(vm.realm.global));
        }
    }
    let bubbles = with_event(vm, event, |e| {
        e.target = target;
        e.path = path.clone();
        e.dispatching = true;
        e.stop = false;
        e.stop_now = false;
        e.bubbles
    });

    // The activation behavior of a click (HTML Standard, "activation behavior").
    let activation = if &*kind == "click" {
        path.iter().take(if bubbles { path.len() } else { 1 }).filter_map(|v| NodeId::from_value(vm, *v)).find(|n| has_activation(vm, *n))
    } else {
        None
    };
    // The legacy-pre-activation behavior: a checkbox changes before the listeners run.
    let mut undo: Option<(bool, Option<NodeId>)> = None;
    if let Some(a) = activation {
        if let Some(radio) = check_kind(vm, a) {
            let was = vm.checked(a);
            let other = if radio {
                let (name, form) = (vm.attr(a, "name").map(str::to_string), vm.form_owner(a));
                vm.descendants(vm.root_of(a)).into_iter().find(|o| {
                    *o != a && check_kind(vm, *o) == Some(true) && vm.checked(*o) && name.is_some() && vm.attr(*o, "name") == name.as_deref() && vm.form_owner(*o) == form
                })
            } else {
                None
            };
            vm.set_checked(a, if radio { true } else { !was });
            undo = Some((was, other));
        }
    }

    for v in path.iter().skip(1).rev() {
        invoke(vm, *v, event, &kind, Some(true), 1, checkpoint)?;
    }
    invoke(vm, target, event, &kind, None, 2, checkpoint)?;
    if bubbles {
        for v in path.iter().skip(1) {
            invoke(vm, *v, event, &kind, Some(false), 3, checkpoint)?;
        }
    }
    let canceled = with_event(vm, event, |e| {
        e.phase = 0;
        e.current = Value::NULL;
        e.dispatching = false;
        e.stop = false;
        e.stop_now = false;
        e.path.clear();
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
                    fire(vm, a.value(), "Event", "change", true, false, checkpoint)?;
                }
            }
            (false, None) => {
                // The other default actions (a link, a submit button, a label) belong to the page.
                if !vm.state(a).contains(ElementState::DISABLED) {
                    vm.document_data_mut().pinned.push(a);
                    if let Some(c) = core(vm) {
                        c.activations.push(a);
                    }
                }
            }
        }
    }
    Ok(!canceled)
}

/// Makes an event of an interface of the prelude and dispatches it. The event is trusted.
pub(crate) fn fire(vm: &mut Vm, target: Value, interface: &str, kind: &str, bubbles: bool, cancelable: bool, checkpoint: bool) -> JsResult<bool> {
    let init = vm.new_object();
    vm.data(init, "bubbles", Value::bool(bubbles), WEC);
    vm.data(init, "cancelable", Value::bool(cancelable), WEC);
    fire_with(vm, target, interface, kind, init, checkpoint)
}

/// The same, with an init dictionary that the caller made.
pub(crate) fn fire_with(vm: &mut Vm, target: Value, interface: &str, kind: &str, init: ObjId, checkpoint: bool) -> JsResult<bool> {
    let (i, k) = (vm.str(interface), vm.str(kind));
    let event = hook(vm, "makeEvent", &[i, k, Value::obj(init)])?;
    with_event(vm, event, |e| e.trusted = true);
    dispatch(vm, target, event, checkpoint)
}

fn dispatch_event(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let target = target_of(vm, this)?;
    let event = arg(args, 0);
    if vm.host_data::<EventData>(event).is_none() {
        return vm.type_err("The argument is not an Event");
    }
    if with_event(vm, event, |e| e.dispatching) {
        return dom_err(vm, "InvalidStateError", "The event is already being dispatched");
    }
    with_event(vm, event, |e| e.trusted = false);
    Ok(Value::bool(dispatch(vm, target, event, false)?))
}

/// Moves the focus to an element, or away from all elements. The function dispatches the focus events.
pub(crate) fn set_focus(vm: &mut Vm, to: Option<NodeId>, checkpoint: bool) -> JsResult<()> {
    let old = vm.document_data().focus;
    if old == to {
        return Ok(());
    }
    if let Some(o) = old {
        vm.set_state(o, ElementState::FOCUS, false);
    }
    vm.document_data_mut().focus = to;
    if let Some(n) = to {
        vm.set_state(n, ElementState::FOCUS, true);
    }
    let related = |vm: &mut Vm, v: Option<NodeId>| {
        let init = vm.new_object();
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
        let init = related(vm, old);
        fire_with(vm, n.value(), "FocusEvent", "focus", init, checkpoint)?;
        let init = related(vm, old);
        vm.data(init, "bubbles", Value::TRUE, WEC);
        fire_with(vm, n.value(), "FocusEvent", "focusin", init, checkpoint)?;
    }
    Ok(())
}

/// True if the element can have the focus.
pub(crate) fn focusable(vm: &Vm, n: NodeId) -> bool {
    if vm.state(n).contains(ElementState::DISABLED) || !vm.is_connected(n) {
        return false;
    }
    vm.has_attr(n, "tabindex")
        || vm.has_attr(n, "contenteditable")
        || ["button", "select", "textarea"].iter().any(|t| vm.is_html(n, t))
        || (vm.is_html(n, "input") && vm.attr(n, "type") != Some("hidden"))
        || ((vm.is_html(n, "a") || vm.is_html(n, "area")) && vm.has_attr(n, "href"))
}

/// `$.focus(el)` and `$.blur(el)`.
fn internal_focus(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = super::this_el(vm, arg(args, 0))?;
    if focusable(vm, el) {
        set_focus(vm, Some(el), false)?;
    }
    Ok(Value::UNDEFINED)
}

fn internal_blur(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = super::this_el(vm, arg(args, 0))?;
    if vm.document_data().focus == Some(el) {
        set_focus(vm, None, false)?;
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

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    vm.method(internal, "handler", 2, internal_handler);
    vm.method(internal, "setHandler", 3, internal_set_handler);
    vm.method(internal, "setTrusted", 1, internal_set_trusted);
    vm.method(internal, "focus", 1, internal_focus);
    vm.method(internal, "blur", 1, internal_blur);
}
