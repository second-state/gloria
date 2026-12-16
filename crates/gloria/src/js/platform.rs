//! The native functions of `platform.js`: `navigator.storage`, `navigator.locks`, and `navigator.permissions`.

use super::{arg, core, dom_err, R};
use crate::locks::Ask;
use crate::worker::Home;
use gloria_js::{JsResult, ObjId, Value, Vm};

/// `$.platformSecure()`: true if the global scope is a secure context. The bindings call it at their start.
fn platform_secure(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    Ok(Value::bool(crate::dom::state(vm).secure))
}

/// `$.clipboardPossible()`: true if an action of the user can give this global scope the clipboard
/// (`js::editing`).
fn clipboard_possible(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    let document = core(vm).is_some_and(|c| c.worker_id == 0);
    Ok(Value::bool(document && crate::frames::secure_context(vm) && !crate::frames::foreign_document(vm)))
}

const TOO_MANY: &str = "The page has too many locks and requests of locks";

/// The global scope of the caller and the origin of its locks.
fn here(vm: &mut Vm) -> JsResult<(Home, bool, String)> {
    let foreign = super::worker::foreign(vm);
    let Some(c) = core(vm) else { return dom_err(vm, "InvalidStateError", "The document is not active") };
    let home = Home { doc: c.doc_id, frame: c.frame_id, worker: c.worker_id };
    // The key of the databases is the key of the locks too.
    match crate::idb::place(c, foreign).1 {
        Some(origin) => Ok((home, foreign, origin)),
        None => dom_err(vm, "SecurityError", "A document with an opaque origin has no locks"),
    }
}

/// `$.lockRequest(name, exclusive, ifAvailable, steal)`: the number of a new request.
fn lock_request(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let (home, foreign, origin) = here(vm)?;
    let name = vm.to_str(arg(args, 0))?.as_str().map(|s| vm.heap.str_data(s).clone()).unwrap_or_default();
    let [exclusive, if_available, steal] = [1, 2, 3].map(|i| vm.to_boolean(arg(args, i)));
    // The request reads the list of the requests and its own name.
    let steps = core(vm).map_or(0, |c| c.locks.steps()) + name.len() as u64 / super::BYTES_PER_STEP;
    vm.tick(steps)?;
    let id = core(vm).and_then(|c| {
        let mut bytes = [0; 16];
        c.hosts.entropy.fill(&mut bytes);
        let client = || bytes.iter().map(|b| format!("{b:02x}")).collect();
        let memory = c.workers.memory.clone();
        c.locks.request(home, foreign, Ask { origin, name, exclusive, if_available, steal }, &memory, client)
    });
    match id {
        Some(id) => Ok(Value::num(id as f64)),
        None => dom_err(vm, "QuotaExceededError", TOO_MANY),
    }
}

/// `$.lockRelease(id)`: ends a lock or a request of the caller.
fn lock_release(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let id = vm.to_number(arg(args, 0))? as u64;
    let steps = core(vm).map_or(0, |c| c.locks.steps());
    vm.tick(steps)?;
    if let Some(c) = core(vm) {
        c.locks.release(c.doc_id, id);
    }
    Ok(Value::UNDEFINED)
}

/// `$.lockQuery()`: the locks and the requests of the origin of the caller: the number of the answer that permits to
/// show them, and two arrays of `[name, exclusive, client]`.
fn lock_query(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    let (home, _, origin) = here(vm)?;
    // The script gets a copy of each name.
    let (steps, units) = core(vm).map_or((0, 0), |c| (c.locks.steps(), c.locks.name_units(&origin)));
    vm.tick(steps + units as u64 / super::BYTES_PER_STEP)?;
    vm.heap_room(2 * units, "The names of the locks are too large for the memory of the page")?;
    let Some((id, lists)) = core(vm).and_then(|c| c.locks.query(home, &origin)) else { return dom_err(vm, "QuotaExceededError", TOO_MANY) };
    let [held, pending] = lists.map(|list| {
        let list = list
            .into_iter()
            .map(|i| {
                let item = vec![vm.heap.str_from_u16(&i.name), Value::bool(i.exclusive), vm.str(&i.client)];
                Value::obj(vm.new_array(item))
            })
            .collect();
        Value::obj(vm.new_array(list))
    });
    Ok(Value::obj(vm.new_array(vec![Value::num(id as f64), held, pending])))
}

/// `$.navigationFacts()`: the type, the status, and the URL of the navigation that made the document.
fn navigation_facts(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    let (kind, status, url) = core(vm).map_or(("navigate", 0, String::new()), |c| (c.navigation.kind, c.navigation.status, c.navigation.url.clone()));
    let list = vec![vm.str(kind), Value::int(status as i32), vm.str(&url)];
    Ok(Value::obj(vm.new_array(list)))
}

/// `$.taskNumber()`: the number of the task of the global scope that runs now.
fn task_number(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    Ok(Value::num(core(vm).map_or(0.0, |c| c.task_number as f64)))
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] = &[
        ("platformSecure", 0, platform_secure),
        ("clipboardPossible", 0, clipboard_possible),
        ("lockRequest", 4, lock_request),
        ("lockRelease", 1, lock_release),
        ("lockQuery", 0, lock_query),
        ("taskNumber", 0, task_number),
        ("navigationFacts", 0, navigation_facts),
    ];
    for (name, length, f) in list {
        vm.method(internal, name, *length, *f);
    }
}
