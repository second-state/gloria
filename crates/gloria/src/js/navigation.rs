//! The native functions of the Navigation API (`window.navigation`). `navigation.js` has the classes and the algorithm.
//!
//! The session history is in Rust (`Page::nav`). The scripts read the copy in `Core::history`, and a script sees only
//! the entries next to the entry of its document that have the origin of the document.

use super::{arg, core, string, R};
use crate::frames::foreign_document;
use crate::navigate::{EntryFacts, HistoryEntry, NavStart};
use crate::page::{Action, Core, DocOrigin};
use gloria_js::{ObjId, Value, Vm};
use std::ops::Range;
use std::rc::Rc;

/// The text of a UUID: the names of an entry.
pub(crate) fn uuid_text(n: u128) -> String {
    let t = format!("{n:032x}");
    format!("{}-{}-{}-{}-{}", &t[..8], &t[8..12], &t[12..16], &t[16..20], &t[20..])
}

fn uuid_of(text: &str) -> Option<u128> {
    let hex: String = text.chars().filter(|c| *c != '-').collect();
    u128::from_str_radix(&hex, 16).ok().filter(|n| uuid_text(*n) == text)
}

/// A random UUID (version 4).
fn new_uuid(c: &mut Core) -> u128 {
    let mut bytes = [0u8; 16];
    c.hosts.entropy.fill(&mut bytes);
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    u128::from_be_bytes(bytes)
}

/// The name of the place of an entry in the session history. The first read makes it.
pub(crate) fn key_of(c: &mut Core, facts: &EntryFacts) -> u128 {
    if facts.key.get() == 0 {
        facts.key.set(new_uuid(c));
    }
    facts.key.get()
}

fn id_of(c: &mut Core, facts: &EntryFacts) -> u128 {
    if facts.id.get() == 0 {
        facts.id.set(new_uuid(c));
    }
    facts.id.get()
}

/// True if the document of an entry has the origin of the document that the frame shows.
fn same_origin(c: &Core, entry: &HistoryEntry) -> bool {
    if entry.document == c.history.document {
        return true;
    }
    match (&entry.about_origin, &c.origin) {
        (Some(creator), origin) => creator.origin.same(origin),
        (None, DocOrigin::Tuple(_)) => DocOrigin::of_url(&entry.url, 0).same(&c.origin),
        // Two local files are not one origin.
        (None, DocOrigin::Opaque(_)) => false,
    }
}

/// The entries that the scripts of the document see. `None`: the document has an opaque origin, or it is the first
/// `about:blank` document of a frame (HTML Standard, "has entries and events disabled").
pub(crate) fn visible(c: &Core) -> Option<Range<usize>> {
    let view = &c.history;
    let opaque = matches!(c.origin, DocOrigin::Opaque(_)) && (c.sandbox.origin || !c.url.starts_with("file:"));
    if opaque || view.index >= view.entries.len() {
        return None;
    }
    let start = view.entries[..view.index].iter().rposition(|e| !same_origin(c, e)).map_or(0, |i| i + 1);
    let end = view.entries[view.index..].iter().position(|e| !same_origin(c, e)).map_or(view.entries.len(), |i| view.index + i);
    Some(start..end)
}

/// The key, the id, the URL of an entry, and true if its document is the document of the script.
fn entry_facts(vm: &mut Vm, entry: &HistoryEntry) -> Vec<Value> {
    let Some(c) = core(vm) else { return Vec::new() };
    let (key, id) = (key_of(c, &entry.facts), id_of(c, &entry.facts));
    let here = entry.document == c.history.document;
    vec![vm.str(&uuid_text(key)), vm.str(&uuid_text(id)), vm.str(&entry.url), Value::bool(here)]
}

/// `$.nav(what, ...)`.
/// - `list`, version: the entries that the script sees. The result is `true` if the number of the version did not
///   change, null if the document has no entries, `undefined` if the document went away, or an array: the version, the
///   index of the current entry, and for each entry the four values of `entry_facts`.
/// - `state`, id: the JSON text of the state of an entry, or null.
/// - `set`, text: the state of the current entry. The result is `undefined` or the reason of an error, as for
///   `$.state('push')`.
/// - `from`: how the document came here (`push`, `replace`, `reload`, `traverse`) and the facts of the entry before it, if
///   that entry has the origin of the document.
/// - `go`, url, replace, text: a navigation to another document, after its event. `reload`: the same for a reload.
/// - `traverse`, key, announced: a traversal. `announced`: the event ran already.
/// - `settled`, scroll, focus: the end of a navigation that a listener took (`Page::nav_settled`).
/// - `stop`: `window.stop()`.
fn nav(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let what = string(vm, arg(args, 0))?;
    let Some(c) = core(vm) else { return Ok(Value::UNDEFINED) };
    let action = match what.as_str() {
        "list" => {
            c.navigation.api = true;
            if arg(args, 1) == Value::num(c.history.version as f64) {
                return Ok(Value::TRUE);
            }
            let Some(range) = visible(c) else { return Ok(Value::NULL) };
            let entries: Vec<Rc<HistoryEntry>> = c.history.entries[range.clone()].to_vec();
            let mut out = vec![Value::num(c.history.version as f64), Value::num((c.history.index - range.start) as f64)];
            for entry in &entries {
                out.extend(entry_facts(vm, entry));
            }
            return Ok(Value::obj(vm.new_array(out)));
        }
        "state" => {
            let id = string(vm, arg(args, 1))?;
            let Some(c) = core(vm) else { return Ok(Value::NULL) };
            let entries = visible(c).map_or(&[][..], |range| &c.history.entries[range]);
            let state = uuid_of(&id).and_then(|id| entries.iter().find(|e| e.facts.id.get() == id)).and_then(|e| e.facts.nav_state.borrow().clone());
            return Ok(super::opt_str(vm, state.as_ref().map(|s| s.text()).as_deref()));
        }
        "set" => {
            let text = super::state::opt_string(vm, arg(args, 1))?;
            let foreign = foreign_document(vm);
            let Some(c) = core(vm) else { return Ok(Value::UNDEFINED) };
            let Some(facts) = visible(c).map(|_| c.history.entries[c.history.index].facts.clone()) else { return Ok(Value::UNDEFINED) };
            // The new state takes the place of the old one.
            let old = facts.nav_state.borrow().as_ref().and_then(|s| s.charge());
            match super::state::hold_state(c, text, foreign, old, || drop(facts.nav_state.take())) {
                Ok(state) => facts.nav_state.replace(state),
                Err(reason) => return Ok(vm.str(reason)),
            };
            return Ok(Value::UNDEFINED);
        }
        "from" => {
            let how = c.navigation.how;
            let from = c.navigation.from.clone().filter(|e| visible(c).is_some() && same_origin(c, e));
            let mut out = vec![vm.str(how)];
            if let Some(entry) = from {
                out.extend(entry_facts(vm, &entry));
            }
            return Ok(Value::obj(vm.new_array(out)));
        }
        "go" => {
            let url = string(vm, arg(args, 1))?;
            let replace = vm.to_boolean(arg(args, 2));
            let text = super::state::opt_string(vm, arg(args, 3))?;
            let foreign = foreign_document(vm);
            let Some(c) = core(vm) else { return Ok(Value::UNDEFINED) };
            match super::state::hold_state(c, text, foreign, None, || ()) {
                Ok(state) => Action::Navigate { url, replace, hash: false, start: NavStart { announced: true, state, ..NavStart::default() } },
                Err(reason) => return Ok(vm.str(reason)),
            }
        }
        "reload" => Action::Reload(true),
        "traverse" => {
            let key = string(vm, arg(args, 1))?;
            let announced = vm.to_boolean(arg(args, 2));
            Action::TraverseTo(uuid_of(&key).unwrap_or(0), announced)
        }
        "settled" => {
            let scroll = arg(args, 1);
            Action::NavSettled { scroll: if scroll.is_nullish() { None } else { Some(vm.to_boolean(scroll)) }, focus: vm.to_boolean(arg(args, 2)) }
        }
        "stop" => Action::Stop,
        _ => return Ok(Value::UNDEFINED),
    };
    if let Some(c) = core(vm) {
        c.actions.push_back(action);
    }
    Ok(Value::UNDEFINED)
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    vm.method(internal, "nav", 1, nav);
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_name_goes_to_text_and_back() {
        let n = 0x00112233_4455_4677_8899_aabbccddeeff;
        assert_eq!(super::uuid_text(n), "00112233-4455-4677-8899-aabbccddeeff");
        assert_eq!(super::uuid_of(&super::uuid_text(n)), Some(n));
        for text in ["", "x", "00112233445546778899aabbccddeeff", "+0112233-4455-4677-8899-aabbccddeeff", "é"] {
            assert_eq!(super::uuid_of(text), None);
        }
    }
}
