//! The bindings of the frames: `parent`, `top`, `frameElement`, and `length` of a window, and `contentWindow` and
//! `contentDocument` of an `iframe` element. The window of a frame is the global object of its realm.
//!
//! Each document of a page has the origin of the document of the page (`crate::frames`). Thus a script of one
//! frame can read each other frame, and these functions have no origin check.

use super::{arg, core, define, string, this_el, with_core, R};
use crate::dom;
use crate::frames::{ensure_initial_realm, ensure_record, TOP_REALM};
use crate::net::url::Url;
use gloria_js::{ObjId, Value, Vm};
use std::collections::HashMap;

fn own_window(vm: &Vm) -> Value {
    Value::obj(vm.realm.global)
}

fn window_of(vm: &Vm, realm: Option<u16>) -> Value {
    realm.and_then(|r| vm.realm_global(r)).map_or(Value::NULL, Value::obj)
}

/// `window.parent`: the window of the frame around this frame, or this window.
fn parent(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    let realm = core(vm).and_then(|c| {
        let me = c.frame_id;
        c.frames.iter().find(|f| f.id == me).and_then(|f| c.realm_of(f.parent))
    });
    Ok(realm.and_then(|r| vm.realm_global(r)).map_or(own_window(vm), Value::obj))
}

/// `window.top`: the window of the document of the page. The window of a document that the page unloaded gives itself.
fn top(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    Ok(match core(vm) {
        Some(_) => window_of(vm, Some(TOP_REALM)),
        None => own_window(vm),
    })
}

/// `window.frameElement`: the `iframe` element of this frame.
fn frame_element(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    Ok(core(vm)
        .and_then(|c| {
            let me = c.frame_id;
            c.frames.iter().find(|f| f.id == me).map(|f| f.element.value())
        })
        .unwrap_or(Value::NULL))
}

/// `window.length`: the number of `iframe` elements of the document that have a frame.
fn length(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    let count = core(vm).map_or(0, |c| {
        let me = c.frame_id;
        c.frames.iter().filter(|f| f.parent == me).count()
    });
    Ok(Value::num(count as f64))
}

/// The realm of the frame of an `iframe` element. An element that came into a document in this task gets its
/// frame and its first document (`about:blank`) here.
fn realm_of_element(vm: &mut Vm, this: Value) -> gloria_js::JsResult<Option<u16>> {
    let element = this_el(vm, this)?;
    Ok(with_core(vm, |vm, c| {
        let at = ensure_record(vm, c, element)?;
        ensure_initial_realm(vm, c, at, false)
    })
    .flatten())
}

/// `iframe.contentWindow`: `null` if the element is not in a document that the page shows, or if the page did
/// not load the document of the frame.
fn content_window(vm: &mut Vm, this: Value, _args: &[Value]) -> R {
    let realm = realm_of_element(vm, this)?;
    Ok(window_of(vm, realm))
}

fn content_document(vm: &mut Vm, this: Value, _args: &[Value]) -> R {
    let realm = realm_of_element(vm, this)?;
    Ok(realm.and_then(|r| dom::frame_document(vm, r)).map_or(Value::NULL, |d| d.value()))
}

/// The window whose script called the function that runs now, if it is the window of another frame. If not,
/// the window of this realm. `postMessage` uses it for `MessageEvent.source`.
fn frame_caller(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    let caller = vm.cross_realm_caller().filter(|r| dom::state(vm).frames.contains_key(r));
    Ok(caller.and_then(|r| vm.realm_global(r)).map_or(own_window(vm), Value::obj))
}

/// The origin of the document of a frame: the origin of the document of the page. `null` for the document of
/// the page, which reads its own URL.
fn page_origin(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    let origin = core(vm).filter(|c| c.frame_id != 0).map(|c| Url::parse(&c.top_url, None).map(|u| u.origin().serialize()).unwrap_or_else(|_| "null".to_string()));
    Ok(match origin {
        Some(text) => vm.str(&text),
        None => Value::NULL,
    })
}

/// The window of the frame that a name of `window.open` names, or `null`.
fn frame_target(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let name = string(vm, arg(args, 0))?;
    let realm = core(vm).and_then(|c| {
        let id = c.target_frame(&name)?;
        c.realm_of(id)
    });
    Ok(window_of(vm, realm))
}

pub(crate) fn install(vm: &mut Vm, protos: &HashMap<&'static str, ObjId>) {
    let global = vm.realm.global;
    define(vm, global, &[], &[("parent", parent, None), ("top", top, None), ("frameElement", frame_element, None)]);
    define(vm, protos["HTMLIFrameElement"], &[], &[("contentWindow", content_window, None), ("contentDocument", content_document, None)]);
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    vm.method(internal, "frameCount", 0, length);
    vm.method(internal, "frameCaller", 0, frame_caller);
    vm.method(internal, "pageOrigin", 0, page_origin);
    vm.method(internal, "frameTarget", 1, frame_target);
}
