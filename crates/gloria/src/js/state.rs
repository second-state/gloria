//! The native functions of the state of a page that a script reads and changes: the session history
//! (`history.pushState`), `localStorage` and `sessionStorage`, `document.referrer`, the visibility, `window.open`,
//! and `window.close`. `state.js` has the classes.

use super::{arg, core, string, R};
use crate::net::url::Url;
use crate::page::Action;
use gloria_js::{ObjId, Value, Vm};

fn opt_string(vm: &mut Vm, v: Value) -> gloria_js::JsResult<Option<String>> {
    Ok(if v.is_nullish() { None } else { Some(string(vm, v)?) })
}

/// `$.state(what, ...)`.
/// - `push`, state, url, replace: `history.pushState` and `history.replaceState`. The URL of the document changes
///   at once. The page changes the session history after the task.
/// - `initial`: the state of the history entry of this document (JSON text), or null.
/// - `referrer`, `visible`: `document.referrer` and the visibility of the page.
/// - `open`, url: `window.open`. `close`: `window.close`. The page sends an event to the host after the task.
fn state(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let what = string(vm, arg(args, 0))?;
    match what.as_str() {
        "push" => {
            let state = opt_string(vm, arg(args, 1))?;
            let url = string(vm, arg(args, 2))?;
            let replace = vm.to_boolean(arg(args, 3));
            // The prelude checked the URL. This is one more guard: the new URL must have the origin of the
            // document. The cookies and the requests of a document use its URL, so a URL of another origin
            // would give the document the cookies of that origin.
            if let Some(c) = core(vm).filter(|c| c.url_has_own_origin(&url)) {
                if c.base_url == c.url {
                    c.base_url = url.clone();
                }
                c.url = url.clone();
                if !replace {
                    c.history_length += 1;
                }
                c.actions.push_back(Action::PushState { url, state, replace });
            }
            Ok(Value::UNDEFINED)
        }
        "initial" => match core(vm).and_then(|c| c.nav_state.clone()) {
            Some(text) => Ok(vm.str(&text)),
            None => Ok(Value::NULL),
        },
        "encoding" => {
            let text = core(vm).map_or("UTF-8", |c| c.encoding);
            Ok(vm.str(text))
        }
        "referrer" => {
            let text = core(vm).map(|c| c.referrer.clone()).unwrap_or_default();
            Ok(vm.str(&text))
        }
        "visible" => Ok(Value::bool(core(vm).is_none_or(|c| c.visible))),
        "open" => {
            let url = string(vm, arg(args, 1))?;
            let name = string(vm, arg(args, 2))?;
            // The HTML Standard takes the sandbox flags of the entry document: the document whose script called
            // `open`. The engine has no entry realm, so the page takes the realm of the code that called the
            // function of the bindings (`Vm::cross_realm_caller`). A script of another frame that calls `open` of
            // this window (`parent.open()`) is that code. A call through a function of the bindings of a third
            // realm would hide the first caller; no binding calls `open`.
            let entry = vm.cross_realm_caller().and_then(|r| crate::dom::state(vm).frames.get(&r).map(|e| e.core.sandbox));
            if let Some(c) = core(vm) {
                c.actions.push_back(Action::Open(url, name, entry));
            }
            Ok(Value::UNDEFINED)
        }
        "close" => {
            if let Some(c) = core(vm) {
                c.actions.push_back(Action::Close);
            }
            Ok(Value::UNDEFINED)
        }
        _ => Ok(Value::UNDEFINED),
    }
}

/// The key of the storage of a document: its origin. A document with an opaque origin (`data:`, `about:`) has the
/// key `null`; a `file:` document has the key `file://`.
fn storage_origin(url: &str) -> String {
    match Url::parse(url, None) {
        Ok(u) if u.scheme() == "file" => "file://".to_string(),
        Ok(u) => u.origin().serialize(),
        Err(_) => "null".to_string(),
    }
}

/// `$.storage(session, op, key, value)`: one operation of `localStorage` (`session` is false) or of
/// `sessionStorage`. The operations are `keys` (an array), `get` (a string or null), `set` (false if the quota
/// does not permit the item), `remove`, and `clear`.
fn storage(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let session = vm.to_boolean(arg(args, 0));
    let op = string(vm, arg(args, 1))?;
    let key = if args.len() > 2 { string(vm, arg(args, 2))? } else { String::new() };
    let value = if args.len() > 3 { string(vm, arg(args, 3))? } else { String::new() };
    let Some(c) = core(vm) else { return Ok(Value::NULL) };
    // A document with an opaque origin has a storage area of its own: no other document reads it. The area goes
    // away with the document of the page (`WebStorage::drop_opaque`). The documents of local files share one area.
    let origin = match &c.origin {
        crate::page::DocOrigin::Opaque(id) if c.frame_id != 0 || !c.origin_url().starts_with("file:") => format!("null#{id}"),
        _ => storage_origin(c.origin_url()),
    };
    let own_area = origin.starts_with("null#");
    let area = if session { &mut c.session_storage } else { &mut c.storage };
    let mut changed = false;
    enum Out {
        Keys(Vec<String>),
        Text(Option<String>),
        Bool(bool),
    }
    let out = match op.as_str() {
        "keys" => Out::Keys(area.items(&origin).iter().map(|(k, _)| k.clone()).collect()),
        "get" => Out::Text(area.get(&origin, &key).map(str::to_string)),
        "set" => {
            let old = area.get(&origin, &key).map(str::to_string);
            let ok = area.set(&origin, &key, &value);
            changed = ok && old.as_deref() != Some(value.as_str());
            Out::Bool(ok)
        }
        "remove" => {
            changed = area.get(&origin, &key).is_some();
            area.remove(&origin, &key);
            Out::Bool(true)
        }
        "clear" => {
            changed = !area.items(&origin).is_empty();
            area.clear(&origin);
            Out::Bool(true)
        }
        _ => Out::Bool(false),
    };
    if changed && !session && !own_area {
        c.storage_changed = Some(origin);
    }
    Ok(match out {
        Out::Keys(keys) => {
            let values = keys.iter().map(|k| vm.str(k)).collect();
            Value::obj(vm.new_array(values))
        }
        Out::Text(Some(text)) => vm.str(&text),
        Out::Text(None) => Value::NULL,
        Out::Bool(b) => Value::bool(b),
    })
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] = &[("state", 4, state), ("storage", 4, storage)];
    for (name, length, f) in list {
        vm.method(internal, name, *length, *f);
    }
}
