//! The native functions of the state of a page that a script reads and changes: the session history
//! (`history.pushState`), `localStorage` and `sessionStorage`, `document.referrer`, the visibility, `window.open`,
//! and `window.close`. `state.js` has the classes.

use super::{arg, core, string, with_core, R};
use crate::budget::Charge;
use crate::navigate::{EntryFacts, HistoryEntry, HistoryState, MAX_HISTORY_ENTRIES, MAX_HISTORY_TEXT_BYTES, MAX_STATE_BYTES};
use crate::net::url::Url;
use crate::page::Action;
use gloria_js::{ObjId, Value, Vm};
use std::collections::VecDeque;
use std::rc::Rc;

pub(crate) fn opt_string(vm: &mut Vm, v: Value) -> gloria_js::JsResult<Option<String>> {
    Ok(if v.is_nullish() { None } else { Some(string(vm, v)?) })
}

/// Puts a `PushState` action into the queue of the actions that the page does after the task. A script can call
/// `history.pushState` in a loop, and each action holds a state. The page keeps at most `MAX_HISTORY_ENTRIES`
/// entries, so the queue keeps only the actions that have an effect:
/// - A replacement directly after a replacement takes the place of that action. A replacement directly after a push drops
///   the state of the push: the replacement writes the state of the same entry. The host gets one `UrlChanged`
///   event for a run of replacements.
/// - Of a run of `PushState` actions at the end of the queue, only the last `MAX_HISTORY_ENTRIES` pushes and the
///   actions after them have an effect: all entries before them go away when the page adds them. The same is
///   true for the last pushes whose URLs have `MAX_HISTORY_TEXT_BYTES` (`Page::limit_history_text`). An action
///   of another kind between two runs stays, and so do the runs before it.
///
/// The document has its new entry at once, so the action goes before the traversals that the task started (HTML Standard,
/// "session history synchronous navigation steps queue jumping"). Otherwise a replacement would change the entry that the
/// traversal goes to. The first `older` actions are not actions of this task.
fn queue_state(actions: &mut VecDeque<Action>, older: usize, entry: Rc<HistoryEntry>, replace: bool, fragment: bool, reveal: bool) {
    let own = actions.split_off(older.min(actions.len()));
    let (mut later, mut kept): (VecDeque<Action>, VecDeque<Action>) = own.into_iter().partition(is_traversal);
    actions.append(&mut kept);
    put_state(actions, entry, replace, fragment, reveal);
    if !replace {
        // A step counts from the entry that was the current one. The entries after it went away.
        if let Some(Action::Traverse(delta)) = later.front_mut() {
            *delta -= 1;
            if *delta >= 0 {
                later.pop_front();
            }
        }
    }
    actions.append(&mut later);
}

/// True if the action goes to another entry. `history.go(0)` is a reload.
fn is_traversal(a: &Action) -> bool {
    matches!(a, Action::TraverseTo(..)) || matches!(a, Action::Traverse(delta) if *delta != 0)
}

fn put_state(actions: &mut VecDeque<Action>, entry: Rc<HistoryEntry>, replace: bool, fragment: bool, reveal: bool) {
    if replace && !fragment {
        match actions.back_mut() {
            Some(Action::PushState { entry: last, replace: true, fragment: false, .. }) => {
                *last = entry;
                return;
            }
            // The replacement writes the state of the entry of the push. The push stays for its URL.
            Some(Action::PushState { entry: last, .. }) => drop_states(last),
            _ => {}
        }
    }
    actions.push_back(Action::PushState { entry, replace, fragment, reveal });
    let run = actions.iter().rev().take_while(|a| matches!(a, Action::PushState { .. })).count();
    let start = actions.len() - run;
    let mut pushes = actions.range(start..).filter(|a| matches!(a, Action::PushState { replace: false, .. })).count();
    let text = |a: &Action| if let Action::PushState { entry, .. } = a { entry.url.len() } else { 0 };
    let mut bytes: usize = actions.range(start..).map(text).sum();
    while pushes > MAX_HISTORY_ENTRIES || (pushes > 1 && bytes > MAX_HISTORY_TEXT_BYTES) {
        let Some(action) = actions.remove(start) else { break };
        bytes -= text(&action);
        if let Action::PushState { replace: false, .. } = action {
            pushes -= 1;
        }
    }
}

fn drop_states(entry: &HistoryEntry) {
    entry.facts.state.take();
    entry.facts.nav_state.take();
}

/// Makes room for a state of `bytes` bytes in the budget of the session history. If the budget has no room, the
/// function discards the states of the oldest entries of the other documents of the frame (`Core::history_old`)
/// until the state fits; the page removes these entries after the task. The states of the current document stay.
/// The function discards nothing if the state does not fit after all of them. Returns true if the state fits.
/// `waiting` is the charge of the state of the last action of the queue if the new state replaces it
/// (`queue_state`): the caller drops that state before it takes the charge, so its bytes count as free.
fn make_room(c: &mut crate::page::Core, bytes: usize, foreign: bool, waiting: Option<(usize, bool)>) -> bool {
    let held = &c.history_held;
    let fits = |freed: usize, foreign_freed: usize| {
        held.get().saturating_sub(freed).saturating_add(bytes) <= held.limit()
            && (!foreign || held.foreign().saturating_sub(foreign_freed).saturating_add(bytes) <= held.foreign_limit())
    };
    let (mut freed, mut foreign_freed) = match waiting {
        Some((size, true)) => (size, size),
        Some((size, false)) => (size, 0),
        None => (0, 0),
    };
    if fits(freed, foreign_freed) {
        return true;
    }
    let mut old = Vec::new();
    for state in c.history_old.iter().filter_map(|w| w.upgrade()) {
        let Some((size, is_foreign)) = state.charge() else { continue };
        // If only the part of the foreign documents has no room, a state of another document does not help.
        if !is_foreign && fits(freed, usize::MAX) {
            continue;
        }
        freed += size;
        if is_foreign {
            foreign_freed += size;
        }
        old.push(state);
        if fits(freed, foreign_freed) {
            old.iter().for_each(|s| s.discard());
            return true;
        }
    }
    false
}

/// Puts the text of a state into the budget of the session history. The error is the reason: `size` (the state is larger
/// than `MAX_STATE_BYTES`), or `memory` (the budget has no room for the states of the current document and this state).
/// `waiting` and `release`: the charge of an old state that the new one replaces, and the function that drops it. The page
/// does not hold the two states together.
pub(crate) fn hold_state(c: &mut crate::page::Core, text: Option<String>, foreign: bool, waiting: Option<(usize, bool)>, release: impl FnOnce()) -> Result<Option<Rc<HistoryState>>, &'static str> {
    let Some(text) = text else { return Ok(None) };
    if text.len() > MAX_STATE_BYTES {
        return Err("size");
    }
    if !make_room(c, text.len(), foreign, waiting) {
        return Err("memory");
    }
    release();
    match Charge::take(&c.history_held, text.len(), foreign) {
        Some(charge) => Ok(Some(HistoryState::new(text, charge, foreign))),
        None => Err("memory"),
    }
}

/// Sets the target of the fragment of the URL of the document and scrolls to it. The result is true if the target is in
/// content that an element hides, and the work in steps.
fn fragment_target(vm: &mut Vm, c: &mut crate::page::Core) -> (bool, u64) {
    let url = c.url.clone();
    c.set_target(vm, crate::navigate::fragment_of(&url));
    if c.target.is_some_and(|n| !crate::find::hidden_around(vm, n).is_empty()) {
        return (true, 0);
    }
    c.update_layout(vm);
    (false, c.scroll_to_fragment(vm))
}

/// `$.state(what, ...)`.
/// - `push`, state, url, replace, same, nav state, fragment: `history.pushState`, `history.replaceState`, and the
///   navigations in the document (`nav state` is the state for `getState()`; `fragment`: a navigation to a fragment,
///   which changes `:target` and scrolls in the call). `same` is false if the
///   prelude found that the document cannot have the URL. The URL of the document changes at once. The page
///   changes the session history after the task. The result is `undefined`, or the reason of an error: `size`
///   (the state is larger than `MAX_STATE_BYTES`), `memory` (the budget of the session history has no room for
///   the states of the current document and this state), or `url` (`same` is false). The size comes first: the
///   HTML Standard serializes the state before it parses the URL.
/// - `fragment`, url: true if a navigation to the URL is a navigation to a fragment of the document (`navigation.js`).
/// - `initial`: the state of the history entry of this document (JSON text), or null.
/// - `referrer`, `visible`: `document.referrer` and the visibility of the page.
/// - `open`, url: `window.open`. `close`: `window.close`. `print`: `window.print`. The page sends an event to the host after the task.
fn state(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let what = string(vm, arg(args, 0))?;
    match what.as_str() {
        "push" => {
            // `queue_state` reads the queue.
            let queue = core(vm).map_or(0, |c| c.actions.len());
            vm.tick(queue as u64 / 8)?;
            let text = opt_string(vm, arg(args, 1))?;
            let url = string(vm, arg(args, 2))?;
            // The first `about:blank` document of a frame has no entry: each change of its URL is a replacement (HTML
            // Standard, "URL and history update steps").
            let replace = vm.to_boolean(arg(args, 3)) || core(vm).is_some_and(|c| c.history.entries.is_empty());
            let nav_text = opt_string(vm, arg(args, 5))?;
            let fragment = vm.to_boolean(arg(args, 6));
            if text.iter().chain(&nav_text).any(|t| t.len() > MAX_STATE_BYTES) {
                return Ok(vm.str("size"));
            }
            if !vm.to_boolean(arg(args, 4)) {
                return Ok(vm.str("url"));
            }
            let foreign = crate::frames::foreign_document(vm);
            // The prelude checked the URL. This is one more guard: the new URL must have the origin of the
            // document. The cookies and the requests of a document use its URL, so a URL of another origin
            // would give the document the cookies of that origin.
            let Some(c) = core(vm).filter(|c| c.url_has_own_origin(&url)) else { return Ok(Value::UNDEFINED) };
            // A replacement drops the states of the last action of the queue (`queue_state`). The page does not hold
            // these states and the new ones together: a second `replaceState` in one task has the room of the first.
            let last = match c.actions.iter().skip(c.older_actions).rfind(|a| !is_traversal(a)) {
                Some(Action::PushState { entry, .. }) if replace && !fragment => Some(entry.clone()),
                _ => None,
            };
            let waiting = last.as_ref().and_then(|e| e.facts.states().filter_map(|s| s.charge()).reduce(|a, b| (a.0 + b.0, a.1)));
            let held = hold_state(c, text, foreign, waiting, || last.iter().for_each(|e| drop_states(e)));
            let nav_held = if held.is_ok() { hold_state(c, nav_text, foreign, None, || ()) } else { Ok(None) };
            let (state, nav_state) = match (held, nav_held) {
                (Ok(a), Ok(b)) => (a, b),
                (Err(reason), _) | (_, Err(reason)) => return Ok(vm.str(reason)),
            };
            if c.base_url == c.url {
                c.base_url = url.clone();
            }
            c.url = url.clone();
            let mut facts = EntryFacts::new(state, nav_state);
            let current = c.history.entries.get(c.history.index);
            if let Some(current) = current.filter(|_| replace) {
                facts.key = current.facts.key.clone();
            }
            // `Page::push_state` writes the other fields.
            let entry = Rc::new(HistoryEntry {
                facts: Rc::new(facts),
                url,
                scroll: c.scroll,
                manual_scroll: c.manual_scroll,
                document: c.history.document,
                referrer: String::new(),
                about_origin: current.and_then(|e| e.about_origin.clone()),
                step: 0,
                saved: 0,
            });
            if !c.history.entries.is_empty() {
                c.history.push(entry.clone(), replace);
            }
            // A new entry removes the steps after the current step of the joint session history (`crate::joint`).
            if !replace {
                c.history_place = (c.history_place + 1).min(MAX_HISTORY_ENTRIES - 1);
                c.history_length = c.history_place + 1;
            }
            // A navigation to a fragment changes `:target` and scrolls in the call (HTML Standard, "navigate to a
            // fragment"). A target in content that an element hides waits for the page: `beforematch` is an event.
            let reveal = fragment && with_core(vm, fragment_target).is_some_and(|(reveal, steps)| {
                let _ = vm.tick(steps);
                reveal
            });
            if let Some(c) = core(vm) {
                queue_state(&mut c.actions, c.older_actions, entry, replace, fragment, reveal);
            }
            Ok(Value::UNDEFINED)
        }
        "fragment" => {
            // True if a navigation to this URL is a navigation to a fragment of the document, which the bindings do.
            let url = string(vm, arg(args, 1))?;
            Ok(Value::bool(core(vm).is_some_and(|c| c.fragment_navigation_ok(&url))))
        }
        "initial" => match core(vm).and_then(|c| c.nav_state.clone()) {
            Some(state) => Ok(vm.str(&state.text())),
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
        "manualScroll" => {
            let value = arg(args, 1);
            let Some(c) = core(vm) else { return Ok(Value::FALSE) };
            if !value.is_undefined() {
                c.manual_scroll = value == Value::TRUE;
            }
            Ok(Value::bool(c.manual_scroll))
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
            let caller = vm.cross_realm_caller();
            if !crate::policy::caller_permits_url(vm, caller.map_or(Value::UNDEFINED, |r| Value::num(r as f64)), &url) {
                return Ok(Value::UNDEFINED);
            }
            let entry = caller.and_then(|r| crate::dom::state(vm).frames.get(&r).map(|e| e.core.sandbox));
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
        "print" => {
            // One request waits: a script can call the function in a loop.
            if let Some(c) = core(vm).filter(|c| !c.print_asked) {
                c.print_asked = true;
                c.actions.push_back(Action::Print);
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
