//! The bindings of the frames: `parent`, `top`, `frameElement`, and `length` of a window, `contentWindow` and
//! `contentDocument` of an `iframe` element, and the native functions of the cross-origin window (`cross.js`).
//!
//! The documents of a page can have different origins. A script must get an object of another document only if
//! the two documents have the same origin. `crate::frames::frame_window` gives each window, and
//! `crate::frames::can_read` is the check for an element and a document. The functions of a cross-origin window
//! take the id of a frame. Each of them is safe for each caller and each id: it gives no object of another
//! origin, and it does only what the HTML Standard permits across origins.

use super::{arg, core, define, string, this_el, with_core, R};
use crate::dom;
use crate::frames::{can_read, ensure_initial_realm, ensure_record, frame_window, target_frame};
use crate::net::url::Url;
use crate::budget::Charge;
use crate::page::{Action, CrossMessage, DocOrigin};
use gloria_js::{ObjId, Value, Vm};
use std::collections::HashMap;

/// The largest number of messages to windows of another origin that wait, and the largest size of one message.
const MAX_MESSAGES: usize = 1024;
const MAX_MESSAGE_BYTES: usize = 16 << 20;

fn own_window(vm: &Vm) -> Value {
    Value::obj(vm.realm.global)
}

/// The id of the frame around a frame. The top frame gives itself.
fn parent_id(vm: &mut Vm, id: u32) -> Option<u32> {
    let c = core(vm)?;
    if id == 0 {
        return Some(0);
    }
    c.frames.iter().find(|f| f.id == id).map(|f| f.parent)
}

/// `window.parent`: the window of the frame around this frame, or this window.
fn parent(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    let me = core(vm).map(|c| c.frame_id);
    match me.and_then(|me| parent_id(vm, me)) {
        Some(id) => frame_window(vm, id),
        None => Ok(own_window(vm)),
    }
}

/// `window.top`: the window of the document of the page. The window of a document that the page unloaded gives itself.
fn top(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    match core(vm) {
        Some(_) => frame_window(vm, 0),
        None => Ok(own_window(vm)),
    }
}

/// `window.frameElement`: the `iframe` element of this frame. `null` if the document around the frame has
/// another origin.
fn frame_element(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    let found = core(vm).and_then(|c| {
        let me = c.frame_id;
        c.frames.iter().find(|f| f.id == me).map(|f| (f.parent, f.element.value()))
    });
    Ok(match found {
        Some((parent, element)) if can_read(vm, parent) => element,
        _ => Value::NULL,
    })
}

/// `window.length`: the number of `iframe` elements of the document that have a frame.
fn length(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    let count = core(vm).map_or(0, |c| {
        let me = c.frame_id;
        c.frames.iter().filter(|f| f.parent == me).count()
    });
    Ok(Value::num(count as f64))
}

/// The frame of an `iframe` element, if it shows a document. An element that came into a document in this task
/// gets its frame and its first document (`about:blank`) here.
fn frame_of_element(vm: &mut Vm, this: Value) -> gloria_js::JsResult<Option<u32>> {
    let element = this_el(vm, this)?;
    Ok(with_core(vm, |vm, c| {
        let at = ensure_record(vm, c, element)?;
        ensure_initial_realm(vm, c, at, false)?;
        Some(c.frames[at].id)
    })
    .flatten())
}

/// `iframe.contentWindow`: `null` if the element is not in a document that the page shows, or if the page did
/// not load the document of the frame.
fn content_window(vm: &mut Vm, this: Value, _args: &[Value]) -> R {
    match frame_of_element(vm, this)? {
        Some(id) => frame_window(vm, id),
        None => Ok(Value::NULL),
    }
}

/// `iframe.contentDocument`: `null` also if the document has another origin.
fn content_document(vm: &mut Vm, this: Value, _args: &[Value]) -> R {
    let Some(id) = frame_of_element(vm, this)?.filter(|id| can_read(vm, *id)) else { return Ok(Value::NULL) };
    let realm = core(vm).and_then(|c| c.realm_of(id));
    Ok(realm.and_then(|r| dom::frame_document(vm, r)).map_or(Value::NULL, |d| d.value()))
}

/// The window whose script called the function that runs now, if it is the window of another frame. If not,
/// the window of this realm. `postMessage` of a window uses it for `MessageEvent.source`. Only a script of the
/// same origin has the function of this window, and `frame_window` checks the origin one more time.
fn frame_caller(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    let Some(realm) = vm.cross_realm_caller().filter(|r| dom::state(vm).frames.contains_key(r)) else { return Ok(own_window(vm)) };
    let id = core(vm).and_then(|c| if realm == crate::frames::TOP_REALM { Some(0) } else { c.frames.iter().find(|f| f.realm == Some(realm)).map(|f| f.id) });
    match id {
        Some(id) => frame_window(vm, id),
        // The caller is a document that the page unloaded.
        None => Ok(Value::NULL),
    }
}

/// `$.caller()`: the number of the realm whose script called the function that runs now, or `undefined` for a script of this
/// realm. It is only for `policy::caller_permits_url`.
fn caller(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    Ok(vm.cross_realm_caller().map_or(Value::UNDEFINED, |r| Value::num(r as f64)))
}

/// `$.ownOrigin()`: the serialization of the origin of the document (`window.origin`, and `MessageEvent.origin`
/// of a message that this document sends).
fn own_origin(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    let text = core(vm).map_or("null".to_string(), |c| c.origin.serialize());
    Ok(vm.str(&text))
}

/// The window of the frame that a name of `window.open` names, or `null`.
fn frame_target(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let name = string(vm, arg(args, 0))?;
    let frame = with_core(vm, |vm, c| {
        let id = target_frame(vm, c, &name)?;
        if let Some(at) = c.frames.iter().position(|f| f.id == id) {
            ensure_initial_realm(vm, c, at, false);
        }
        Some(id)
    });
    match frame.flatten() {
        Some(id) => frame_window(vm, id),
        None => Ok(Value::NULL),
    }
}

// ---- The cross-origin window ----

/// The id of a frame from an argument. `None`: the value is not the id of a frame of the page that shows a
/// document, or the page unloaded the document of the caller.
fn frame_arg(vm: &mut Vm, v: Value) -> Option<u32> {
    let n = v.as_num().filter(|n| *n >= 0.0 && n.fract() == 0.0 && *n < u32::MAX as f64)? as u32;
    let c = core(vm)?;
    c.realm_of(n).map(|_| n)
}

/// `$.xInfo(id)`: `[closed, length]` of the window of a frame. A script of each origin can read the two.
fn x_info(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let id = frame_arg(vm, arg(args, 0));
    let count = match id {
        Some(id) => core(vm).map_or(0, |c| c.frames.iter().filter(|f| f.parent == id).count()),
        None => 0,
    };
    Ok(Value::obj(vm.new_array(vec![Value::bool(id.is_none()), Value::num(count as f64)])))
}

/// `$.xWindow(id, what, index)`: a window that a script of each origin can read from the window of a frame:
/// `parent`, `top`, or the child frame with an index (`child`). The result is a window for the caller
/// (`frame_window`), or `undefined`.
fn x_window(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let Some(id) = frame_arg(vm, arg(args, 0)) else { return Ok(Value::UNDEFINED) };
    let what = string(vm, arg(args, 1))?;
    let target = match what.as_str() {
        "top" => Some(0),
        "parent" => parent_id(vm, id),
        "child" => {
            let index = arg(args, 2).as_num().filter(|n| *n >= 0.0 && n.fract() == 0.0).map(|n| n as usize);
            core(vm).and_then(|c| index.and_then(|i| c.frames.iter().filter(|f| f.parent == id).nth(i)).filter(|f| f.realm.is_some()).map(|f| f.id))
        }
        _ => None,
    };
    let Some(target) = target else { return Ok(Value::UNDEFINED) };
    let window = frame_window(vm, target)?;
    Ok(if window.is_null() { Value::UNDEFINED } else { window })
}

/// `$.xPost(id, data, targetOrigin)`: `postMessage` to the window of a frame. `data` is the text of the
/// structured clone of the message, so the receiver gets no object of the sender. The page gives the message to
/// the receiver in a task (`Page::deliver_messages`), and it compares the target origin with the origin of the
/// document that the frame shows then. Returns false if `targetOrigin` is not an origin.
fn x_post(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let data = string(vm, arg(args, 1))?;
    let target = string(vm, arg(args, 2))?;
    let Some(to) = frame_arg(vm, arg(args, 0)) else { return Ok(Value::TRUE) };
    let foreign = crate::frames::foreign_document(vm);
    let Some(c) = core(vm) else { return Ok(Value::TRUE) };
    let target_origin = match target.as_str() {
        "*" => None,
        "/" => Some(c.origin.clone()),
        text => match Url::parse(text, None) {
            // An opaque origin has no text: no document has the origin of such a URL.
            Ok(u) => Some(DocOrigin::of_url(&u.serialize(false), 0)),
            Err(_) => return Ok(Value::FALSE),
        },
    };
    let (from, origin) = (c.frame_id, c.origin.serialize());
    // The message is in the budget of the page for the messages that wait.
    let room = c.messages.len() < MAX_MESSAGES && data.len() <= MAX_MESSAGE_BYTES;
    match room.then(|| Charge::take(&c.workers.memory, data.len() + origin.len(), foreign)).flatten() {
        Some(charge) => c.messages.push(CrossMessage { to, from, origin, target_origin, data, _charge: charge }),
        None => c.log(crate::page::LogLevel::Warn, "The page dropped a message to a window of another origin: too many messages wait, or the message is too large.".to_string()),
    }
    Ok(Value::TRUE)
}

/// `$.xNavigate(id, url, replace)`: `location.href = url` and `location.replace(url)` of the window of a frame.
/// The page resolves the URL with the base URL of the caller and checks the navigation after the task
/// (`Page::may_navigate`).
fn x_navigate(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let url = string(vm, arg(args, 1))?;
    let replace = vm.to_boolean(arg(args, 2));
    let Some(frame) = frame_arg(vm, arg(args, 0)) else { return Ok(Value::UNDEFINED) };
    if let Some(c) = core(vm) {
        c.actions.push_back(Action::NavigateFrame { frame, url, replace });
    }
    Ok(Value::UNDEFINED)
}

/// `$.xSame(id)`: true if the caller can read the document of a frame. The prelude uses it only to select a text
/// for a message; no check depends on it.
fn x_same(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let id = frame_arg(vm, arg(args, 0));
    Ok(Value::bool(id.is_some_and(|id| can_read(vm, id))))
}

/// `$.windowName(name)`: the name of the window of the caller, after a change if there is an argument. A frame
/// starts with the `name` attribute of its element, and a link finds a frame by this name.
fn window_name(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let new = if args.is_empty() { None } else { Some(string(vm, arg(args, 0))?) };
    let foreign = crate::frames::foreign_document(vm);
    let Some(c) = core(vm) else { return Ok(vm.str("")) };
    if let Some(name) = new {
        // The name stays when the document goes away, so it is in a budget of the page.
        match Charge::take(&c.workers.memory, name.len(), foreign) {
            Some(charge) => {
                let me = c.frame_id;
                match c.frames.iter_mut().find(|f| f.id == me) {
                    Some(f) => (f.name, f.name_charge) = (name, Some(charge)),
                    None => c.window_name = (name, Some(charge)),
                }
            }
            None => c.log(crate::page::LogLevel::Warn, "The page has no memory for the name of the window.".to_string()),
        }
    }
    let me = c.frame_id;
    let name = c.frames.iter().find(|f| f.id == me).map_or(&c.window_name.0, |f| &f.name).clone();
    Ok(vm.str(&name))
}

/// `$.ancestorOrigins()`: the origins of the documents around the document of the caller, the nearest one first.
fn ancestor_origins(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    let mut out = Vec::new();
    if let Some(c) = core(vm) {
        let mut id = c.frame_id;
        while let Some(f) = c.frames.iter().find(|f| f.id == id) {
            out.push(f.parent_origin.serialize());
            id = f.parent;
        }
    }
    let values: Vec<Value> = out.iter().map(|o| vm.str(o)).collect();
    Ok(Value::obj(vm.new_array(values)))
}

/// `$.scriptsOff()`: true if the `sandbox` attribute of the frame forbids the scripts of the document.
fn scripts_off(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    Ok(Value::bool(core(vm).is_some_and(|c| c.sandbox.scripts)))
}

pub(crate) fn install(vm: &mut Vm, protos: &HashMap<&'static str, ObjId>) {
    let global = vm.realm.global;
    define(vm, global, &[], &[("parent", parent, None), ("frameElement", frame_element, None)]);
    super::members::make_replaceable(vm, &["parent"]);
    let key = vm.key("top");
    vm.accessor_key(global, key, top, None, gloria_js::heap::ENUMERABLE);
    define(vm, protos["HTMLIFrameElement"], &[], &[("contentWindow", content_window, None), ("contentDocument", content_document, None)]);
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    vm.method(internal, "frameCount", 0, length);
    vm.method(internal, "frameCaller", 0, frame_caller);
    vm.method(internal, "caller", 0, caller);
    vm.method(internal, "ownOrigin", 0, own_origin);
    vm.method(internal, "frameTarget", 1, frame_target);
    vm.method(internal, "windowName", 0, window_name);
    vm.method(internal, "ancestorOrigins", 0, ancestor_origins);
    vm.method(internal, "xInfo", 1, x_info);
    vm.method(internal, "xWindow", 3, x_window);
    vm.method(internal, "xPost", 3, x_post);
    vm.method(internal, "xNavigate", 3, x_navigate);
    vm.method(internal, "xSame", 1, x_same);
    vm.method(internal, "scriptsOff", 0, scripts_off);
}
