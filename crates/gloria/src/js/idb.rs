//! The native functions of IndexedDB (`indexeddb.js`), and the events that the page gives to a global scope.
//!
//! The bindings hold numbers (a connection, a transaction, an object store, an index, a request) and keys as
//! strings with one character for each byte. Rust takes the global scope and the origin of the caller from
//! `page::Core`, and it checks each number and each key. A number of another global scope does nothing.

use super::{arg, core, dom_err, events, hook, string, R};
use crate::idb::fuel::Fuel;
use crate::idb::key::{Key, KeyBuilder, Range, Token, Tokens, MAX_KEY_DEPTH};
use crate::idb::record::{Clone as Text, KeyPath};
use crate::idb::store::{Answer, Data, Direction, Name, Op, Position, Row, Source, What};
use crate::idb::{self, CallError, Databases, Event, Place, TxState, MAX_NAME};
use crate::js::net;
use gloria_js::{JsResult, ObjId, ObjectKind, PropKey, Value, Vm};
use std::collections::HashSet;
use std::rc::Rc;

fn id(vm: &mut Vm, v: Value) -> JsResult<u64> {
    Ok(vm.to_number(v)? as u64)
}

fn num(n: u64) -> Value {
    Value::num(n as f64)
}

/// The databases of the page, the global scope of the caller, and its origin. A document that the page unloaded
/// has no databases.
fn here(vm: &mut Vm) -> JsResult<(Databases, Place, Option<String>)> {
    let foreign = super::worker::foreign(vm);
    match core(vm).map(|c| (c.idb.databases.clone(), idb::place(c, foreign))) {
        Some((databases, (place, origin))) => Ok((databases, place, origin)),
        None => dom_err(vm, "InvalidStateError", "The document is not active"),
    }
}

fn result<T>(vm: &mut Vm, r: Result<T, CallError>) -> JsResult<T> {
    match r {
        Ok(v) => Ok(v),
        Err((name, message)) => dom_err(vm, name, message),
    }
}

fn name(vm: &mut Vm, v: Value) -> JsResult<Name> {
    let text = vm.to_str(v)?.as_str().map(|s| vm.heap.str_data(s).clone()).unwrap_or_default();
    if text.len() > MAX_NAME {
        return dom_err(vm, "QuotaExceededError", "The name is too long");
    }
    Ok(text)
}

/// The origin of the caller. A document with an opaque origin has no databases.
fn origin(vm: &mut Vm, origin: Option<String>) -> JsResult<String> {
    match origin {
        Some(o) => Ok(o),
        None => dom_err(vm, "SecurityError", "A document with an opaque origin has no databases"),
    }
}

/// Does work of the databases with the steps that the task has left, and counts the steps that it used. A task with
/// too few steps ends, and then the transaction aborts.
fn with_fuel<T>(vm: &mut Vm, f: impl FnOnce(&Fuel) -> T) -> JsResult<T> {
    let fuel = Fuel::new(if vm.step_limit() == 0 { u64::MAX } else { vm.step_limit().saturating_sub(vm.steps) });
    let out = f(&fuel);
    // One more step than the task has ends it.
    vm.tick(fuel.used() + fuel.is_empty() as u64)?;
    Ok(out)
}

// ---- Keys ----

/// The text of a key for the bindings.
fn key_text(vm: &mut Vm, key: &Key) -> Value {
    let units: Vec<u16> = key.bytes().iter().map(|b| *b as u16).collect();
    vm.heap.str_from_u16(&units)
}

/// The key of a text of `key_text`. `null` and `undefined` give `None`.
fn key_arg(vm: &mut Vm, v: Value) -> JsResult<Option<Key>> {
    let Some(text) = v.as_str() else { return Ok(None) };
    let bytes: Vec<u8> = vm.heap.str_data(text).iter().map(|u| *u as u8).collect();
    vm.tick(bytes.len() as u64 / super::BYTES_PER_STEP)?;
    match Key::parse(&bytes) {
        Some(key) => Ok(Some(key)),
        None => dom_err(vm, "DataError", "The key is not valid"),
    }
}

/// The bytes of a buffer source. `None`: the value is another object, or the buffer is detached or shared.
fn source_bytes(vm: &mut Vm, o: ObjId) -> JsResult<Option<Vec<u8>>> {
    let (buffer, offset, length) = match &vm.heap.obj(o).kind {
        ObjectKind::ArrayBuffer(_) => (o, 0, None),
        ObjectKind::TypedArray(d) | ObjectKind::DataView(d) => (d.buffer, d.offset, d.length.map(|l| l * d.ty.size())),
        _ => return Ok(None),
    };
    let ObjectKind::ArrayBuffer(b) = &vm.heap.obj(buffer).kind else { return Ok(None) };
    if b.detached || b.shared {
        return Ok(None);
    }
    let end = length.map_or(b.data.len(), |l| offset.saturating_add(l));
    let bytes = b.data.get(offset..end).map(<[u8]>::to_vec);
    vm.tick(bytes.as_ref().map_or(0, Vec::len) as u64 / super::BYTES_PER_STEP)?;
    Ok(bytes)
}

/// "Convert a value to a key", for a value of a script. `None`: the value is not a valid key. A getter of an array
/// can run, and its exception goes to the caller. The stack of the arrays is in the heap: a key that nests deep
/// needs no stack of the thread.
fn script_key(vm: &mut Vm, v: Value) -> JsResult<Option<Key>> {
    let mut out = KeyBuilder::default();
    let mut open: Vec<(ObjId, u32, u32)> = Vec::new();
    let mut around = HashSet::new();
    let mut next = Some(v);
    loop {
        if let Some(v) = next.take() {
            vm.tick(1)?;
            if let Some(n) = v.as_num() {
                if n.is_nan() {
                    return Ok(None);
                }
                out.number(n);
            } else if let Some(s) = v.as_str() {
                let units = vm.heap.str_data(s).clone();
                if !out.has_room(units.len()) {
                    return Ok(None);
                }
                vm.tick(units.len() as u64 / super::BYTES_PER_STEP)?;
                out.string(&units);
            } else if let Some(o) = v.as_obj() {
                match &vm.heap.obj(o).kind {
                    ObjectKind::Date(t) => {
                        if t.is_nan() {
                            return Ok(None);
                        }
                        out.date(*t);
                    }
                    ObjectKind::Array(a) => {
                        let length = a.length;
                        if open.len() >= MAX_KEY_DEPTH || !around.insert(o) {
                            return Ok(None);
                        }
                        out.open();
                        open.push((o, 0, length));
                    }
                    _ => {
                        let Some(bytes) = source_bytes(vm, o)? else { return Ok(None) };
                        if !out.has_room(bytes.len()) {
                            return Ok(None);
                        }
                        out.binary(&bytes);
                    }
                }
            } else {
                return Ok(None);
            }
        }
        if !out.has_room(0) {
            return Ok(None);
        }
        let Some((o, index, length)) = open.last_mut() else { return Ok(out.finish()) };
        if index == length {
            out.close();
            around.remove(o);
            open.pop();
            continue;
        }
        let (o, key) = (*o, PropKey::Index(*index));
        *index += 1;
        if vm.get_own_property(o, key)?.is_none() {
            return Ok(None);
        }
        next = Some(vm.get(o, key, Value::obj(o))?);
    }
}

/// `$.idbKey(value)`: the key of a value of a script, or null if the value is not a valid key.
fn idb_key(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let v = arg(args, 0);
    Ok(match vm.in_script_view(|vm| script_key(vm, v))? {
        Some(key) => key_text(vm, &key),
        None => Value::NULL,
    })
}

/// `$.idbKeyLike(value)`: true if the value has a type of a key, also if it is not a valid key.
fn idb_key_like(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let Some(o) = arg(args, 0).as_obj() else { return Ok(Value::TRUE) };
    Ok(Value::bool(matches!(vm.heap.obj(o).kind, ObjectKind::Date(_) | ObjectKind::Array(_) | ObjectKind::ArrayBuffer(_) | ObjectKind::TypedArray(_) | ObjectKind::DataView(_))))
}

/// "Convert a key to a value".
fn key_value(vm: &mut Vm, key: &Key) -> R {
    let mut open: Vec<Vec<Value>> = Vec::new();
    vm.tick(key.bytes().len() as u64 / super::BYTES_PER_STEP)?;
    for token in Tokens::new(key.bytes()) {
        let value = match token {
            Ok(Token::Number(n)) => Value::num(n),
            Ok(Token::Date(t)) => {
                let proto = vm.realm.intrinsics.get("DatePrototype").copied().expect("the realm has Date");
                Value::obj(vm.heap.alloc_object(Value::obj(proto), ObjectKind::Date(t)))
            }
            Ok(Token::String(s)) => vm.heap.str_from_u16(&s),
            Ok(Token::Binary(b)) => Value::obj(vm.new_array_buffer(&b)?),
            Ok(Token::Open) => {
                open.push(Vec::new());
                continue;
            }
            Ok(Token::Close) => Value::obj(vm.new_array(open.pop().unwrap_or_default())),
            Err(()) => break,
        };
        match open.last_mut() {
            Some(list) => list.push(value),
            None => return Ok(value),
        }
    }
    Ok(Value::UNDEFINED)
}

/// `$.idbKeyValue(key)`: the value of a key, with new objects.
fn idb_key_value(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    match key_arg(vm, arg(args, 0))? {
        Some(key) => key_value(vm, &key),
        None => Ok(Value::UNDEFINED),
    }
}

/// `$.idbPathOk(path)`: true if a string, or a list of strings of the bindings, is a valid key path.
fn idb_path_ok(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let path = path_arg(vm, arg(args, 0))?;
    Ok(Value::bool(path.is_some_and(|p| p.is_valid())))
}

fn path_arg(vm: &mut Vm, v: Value) -> JsResult<Option<KeyPath>> {
    if v.is_nullish() {
        return Ok(None);
    }
    // A lone surrogate is in no identifier, and the conversion gives U+FFFD, which is in none either.
    if v.is_object() {
        let list = net::list(vm, v)?.into_iter().map(|p| string(vm, p)).collect::<JsResult<_>>()?;
        return Ok(Some(KeyPath::Many(list)));
    }
    Ok(Some(KeyPath::One(string(vm, v)?)))
}

fn path_value(vm: &mut Vm, path: Option<&KeyPath>) -> Value {
    match path {
        None => Value::NULL,
        Some(KeyPath::One(p)) => vm.str(p),
        Some(KeyPath::Many(list)) => {
            let list = list.iter().map(|p| vm.str(p)).collect();
            Value::obj(vm.new_array(list))
        }
    }
}

// ---- The factory and the connections ----

/// `$.idbOpen(name, version, remove)`: `open` (`version` is a number or undefined) or `deleteDatabase`. The result is
/// the number of the request.
fn idb_open(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let (databases, place, from) = here(vm)?;
    let from = origin(vm, from)?;
    let name = name(vm, arg(args, 0))?;
    let version = if arg(args, 1).is_undefined() { None } else { Some(id(vm, arg(args, 1))?.max(1)) };
    let remove = vm.to_boolean(arg(args, 2));
    vm.tick(4)?;
    let r = if remove { databases.state().delete(place, &from, name) } else { databases.state().open(place, &from, name, version) };
    result(vm, r).map(num)
}

/// `$.idbList()`: the databases of the origin of the caller: an array of `[name, version]`.
fn idb_list(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    let (databases, _, from) = here(vm)?;
    let from = origin(vm, from)?;
    let list = databases.state().list(&from);
    let mut out = Vec::new();
    for (name, version) in list {
        let name = vm.heap.str_from_u16(&name);
        out.push(Value::obj(vm.new_array(vec![name, num(version)])));
    }
    Ok(Value::obj(vm.new_array(out)))
}

/// `$.idbClose(connection)`.
fn idb_close(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let conn = id(vm, arg(args, 0))?;
    let Ok((databases, place, _)) = here(vm) else { return Ok(Value::UNDEFINED) };
    databases.state().close(&place, conn);
    Ok(Value::UNDEFINED)
}

/// `$.idbEstimate()`: the bytes of the databases of the origin of the caller, and their quota.
fn idb_estimate(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    let (databases, _, from) = here(vm)?;
    let Some(from) = from else { return Ok(Value::NULL) };
    let (used, quota) = databases.state().estimate(&from);
    Ok(Value::obj(vm.new_array(vec![num(used as u64), num(quota as u64)])))
}

// ---- Transactions ----

/// `$.idbTx(connection, stores, write)`: a new transaction. It is active until the microtask checkpoint.
fn idb_tx(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let conn = id(vm, arg(args, 0))?;
    let mut scope = Vec::new();
    for v in net::list(vm, arg(args, 1))? {
        scope.push(id(vm, v)?);
    }
    let write = vm.to_boolean(arg(args, 2));
    vm.tick(4)?;
    let (databases, place, _) = here(vm)?;
    let r = databases.state().transaction(&place, conn, &scope, write);
    let tx = result(vm, r)?;
    if let Some(c) = core(vm) {
        let worker = c.worker_id;
        c.idb.fresh.push((worker, tx));
    }
    Ok(num(tx))
}

/// `$.idbState(tx)`: 0 for a transaction that is not active, 1 for an active one, 2 for one that commits, and 3 for
/// one at its end.
fn idb_state(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let tx = id(vm, arg(args, 0))?;
    let Ok((databases, place, _)) = here(vm) else { return Ok(Value::int(3)) };
    let state = databases.state().tx_state(&place, tx);
    Ok(Value::int(match state {
        Some(TxState::Inactive) => 0,
        Some(TxState::Active) => 1,
        Some(TxState::Committing) => 2,
        None => 3,
    }))
}

/// `$.idbPause(tx, on)`: the transaction is not active while the bindings make the clone of a value.
fn idb_pause(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let tx = id(vm, arg(args, 0))?;
    let on = vm.to_boolean(arg(args, 1));
    let Ok((databases, place, _)) = here(vm) else { return Ok(Value::UNDEFINED) };
    let mut s = databases.state();
    if s.tx_state(&place, tx).is_some() {
        s.set_active(tx, !on);
    }
    Ok(Value::UNDEFINED)
}

fn idb_commit(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let tx = id(vm, arg(args, 0))?;
    let (databases, place, _) = here(vm)?;
    let r = databases.state().commit(&place, tx);
    result(vm, r)?;
    Ok(Value::UNDEFINED)
}

fn idb_abort(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let tx = id(vm, arg(args, 0))?;
    let (databases, place, _) = here(vm)?;
    let r = databases.state().abort_call(&place, tx);
    result(vm, r)?;
    Ok(Value::UNDEFINED)
}

/// Ends the time in which the new transactions are active ("cleanup Indexed Database transactions"). The page calls
/// it after the microtasks of each checkpoint.
pub(crate) fn checkpoint(vm: &mut Vm) {
    let Some(c) = core(vm) else { return };
    if c.idb.fresh.is_empty() {
        return;
    }
    // A worker in a task that runs in slices has its own checkpoint.
    let worker = c.worker_id;
    let (now, later) = std::mem::take(&mut c.idb.fresh).into_iter().partition(|(w, _)| *w == worker);
    c.idb.fresh = later;
    let now: Vec<(u32, u64)> = now;
    let mut s = c.idb.databases.state();
    for (_, tx) in now {
        s.set_active(tx, false);
        s.settle(tx);
    }
}

// ---- The changes of an upgrade transaction ----

/// `$.idbSchema(what, tx, store, index, name, path, unique or auto, multi)`: one change of the object stores and the
/// indexes. A new object store and a new index give their number.
fn idb_schema(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let what = string(vm, arg(args, 0))?;
    let tx = id(vm, arg(args, 1))?;
    let (store, index) = (id(vm, arg(args, 2))?, id(vm, arg(args, 3))?);
    let new_name = if arg(args, 4).is_nullish() { Name::default() } else { name(vm, arg(args, 4))? };
    let path = path_arg(vm, arg(args, 5))?;
    let (first, second) = (vm.to_boolean(arg(args, 6)), vm.to_boolean(arg(args, 7)));
    let (databases, place, _) = here(vm)?;
    let r = with_fuel(vm, |fuel| {
        let mut s = databases.state();
        match (what.as_str(), path) {
            ("makeStore", path) => s.make_store(&place, tx, new_name, path, first),
            ("makeIndex", Some(path)) => s.make_index(&place, tx, store, new_name, path, first, second, fuel),
            ("deleteStore", _) => s.delete_store(&place, tx, store).map(|()| 0),
            ("nameStore", _) => s.rename_store(&place, tx, store, new_name).map(|()| 0),
            ("deleteIndex", _) => s.delete_index(&place, tx, store, index).map(|()| 0),
            ("nameIndex", _) => s.rename_index(&place, tx, store, index, new_name).map(|()| 0),
            _ => Ok(0),
        }
    })?;
    result(vm, r).map(num)
}

// ---- Requests ----

/// `$.idbCheck(tx, store, index, write)`: throws the exception of a method of an object store or of an index that
/// cannot make a request now.
fn idb_check(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let tx = id(vm, arg(args, 0))?;
    let at = Source { store: id(vm, arg(args, 1))?, index: id(vm, arg(args, 2))? };
    let write = vm.to_boolean(arg(args, 3));
    let (databases, place, _) = here(vm)?;
    let r = databases.state().check(&place, tx, at, write);
    result(vm, r)?;
    Ok(Value::UNDEFINED)
}

/// `$.idbPut(tx, store, text, buffers, key, mode)`: `add` (0), `put` (1), and `update` of a cursor (2). `text` and
/// `buffers` are the clone of the value, and `key` is the key that the script gave, or null. With `update`, `key` is
/// the key of the record: the key in the value must be the same.
fn idb_put(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let tx = id(vm, arg(args, 0))?;
    let store = id(vm, arg(args, 1))?;
    let text = string(vm, arg(args, 2))?;
    let buffers: Vec<Rc<[u8]>> = net::list(vm, arg(args, 3))?.into_iter().map(|b| net::buffer_bytes(vm, b).into()).collect();
    let given = key_arg(vm, arg(args, 4))?;
    let mode = id(vm, arg(args, 5))?;
    let size = text.len() + buffers.iter().map(|b| b.len()).sum::<usize>();
    vm.tick(size as u64 / super::BYTES_PER_STEP + 1)?;
    let (databases, place, _) = here(vm)?;
    let r = databases.state().check(&place, tx, Source { store, index: 0 }, true);
    result(vm, r)?;
    let source = databases.state().key_source(tx, store);
    let Some((path, auto)) = source else { return dom_err(vm, "InvalidStateError", "The object store was deleted") };
    let key = match &path {
        None => given,
        Some(path) => {
            let (key, takes) = with_fuel(vm, |fuel| {
                let clone = Text::new(&text, &buffers, fuel);
                let key = clone.as_ref().and_then(|c| c.key(path));
                let takes = key.is_none() && matches!(path, KeyPath::One(text) if clone.is_some_and(|c| c.takes_key(text)));
                (key, takes)
            })?;
            match key {
                Some(Some(key)) => {
                    if mode == 2 && given.as_ref() != Some(&key) {
                        return dom_err(vm, "DataError", "The key of the value is not the key of the record of the cursor");
                    }
                    Some(key)
                }
                None if auto && mode != 2 && takes => None,
                None => return dom_err(vm, "DataError", "The value has no key at the key path, and it cannot get one"),
                Some(None) => return dom_err(vm, "DataError", "The value at the key path is not a valid key"),
            }
        }
    };
    let foreign = super::worker::foreign(vm);
    let memory = databases.state().memory(tx);
    let data = memory.and_then(|m| Data::new(text, buffers, &m, foreign));
    let op = match data {
        Some(data) => Op::Put { store, data, key, overwrite: mode != 0 },
        None => Op::Fail("QuotaExceededError"),
    };
    request(vm, &databases, tx, op)
}

fn request(vm: &mut Vm, databases: &Databases, tx: u64, op: Op) -> R {
    let r = with_fuel(vm, |fuel| databases.state().request(tx, op, fuel))?;
    result(vm, r).map(num)
}

/// `$.idbRun(what, tx, store, index, lower, lowerOpen, upper, upperOpen, count, direction, key, primaryKey, toKey,
/// toPrimaryKey)`: each other request. The bounds are keys or null. `key` and `primaryKey` are the place of a cursor
/// now, and `toKey` and `toPrimaryKey` are the arguments of `continue` and `continuePrimaryKey`.
fn idb_run(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let what = string(vm, arg(args, 0))?;
    let tx = id(vm, arg(args, 1))?;
    let at = Source { store: id(vm, arg(args, 2))?, index: id(vm, arg(args, 3))? };
    let mut bound = |i: usize| -> JsResult<Option<(Key, bool)>> {
        let open = vm.to_boolean(arg(args, i + 1));
        Ok(key_arg(vm, arg(args, i))?.map(|k| (k, open)))
    };
    let range = Range { lower: bound(4)?, upper: bound(6)? };
    let count = vm.to_number(arg(args, 8))?;
    // 0 is no limit for `getAll`.
    let count = if count >= 1.0 { count as usize } else { usize::MAX };
    let direction = match string(vm, arg(args, 9))?.as_str() {
        "nextunique" => Direction::NextUnique,
        "prev" => Direction::Prev,
        "prevunique" => Direction::PrevUnique,
        _ => Direction::Next,
    };
    let (key, primary) = (key_arg(vm, arg(args, 10))?, key_arg(vm, arg(args, 11))?);
    let from = Position { now: key.zip(primary), key: key_arg(vm, arg(args, 12))?, primary: key_arg(vm, arg(args, 13))? };
    let (databases, place, _) = here(vm)?;
    let r = databases.state().check(&place, tx, at, matches!(what.as_str(), "delete" | "clear"));
    result(vm, r)?;
    let op = match what.as_str() {
        "delete" => Op::Delete { store: at.store, range },
        "clear" => Op::Clear { store: at.store },
        "get" => Op::Get { at, range, what: What::Value },
        "getKey" => Op::Get { at, range, what: What::Key },
        "getAll" => Op::GetAll { at, range, what: What::Value, direction, count },
        "getAllKeys" => Op::GetAll { at, range, what: What::Key, direction, count },
        "getAllRecords" => Op::GetAll { at, range, what: What::Record, direction, count },
        "count" => Op::Count { at, range },
        "keyCursor" => Op::Cursor { at, range, direction, from, count, what: What::Key },
        _ => Op::Cursor { at, range, direction, from, count, what: What::Value },
    };
    request(vm, &databases, tx, op)
}

// ---- Events ----

/// The clone of a value for the bindings: `[text, buffers]`.
fn data_value(vm: &mut Vm, data: &Data) -> R {
    let size = data.text.len() * 2 + data.buffers.iter().map(|b| b.len()).sum::<usize>();
    vm.heap_room(size, "The value of the database is too large for the memory of the page")?;
    vm.tick(size as u64 / super::BYTES_PER_STEP)?;
    let text = vm.str(&data.text);
    let mut buffers = Vec::new();
    for b in &data.buffers {
        buffers.push(Value::obj(vm.new_array_buffer(b)?));
    }
    let buffers = Value::obj(vm.new_array(buffers));
    Ok(Value::obj(vm.new_array(vec![text, buffers])))
}

/// `[key, primaryKey, value or null]`, and for a cursor also the two keys as texts.
fn row_value(vm: &mut Vm, (key, primary, data): Row, cursor: bool) -> R {
    let mut out = vec![key_value(vm, &key)?];
    // The two keys of a record of an object store are one object.
    out.push(if key == primary { out[0] } else { key_value(vm, &primary)? });
    out.push(match &data {
        Some(d) => data_value(vm, d)?,
        None => Value::NULL,
    });
    if cursor {
        out.push(key_text(vm, &key));
        out.push(key_text(vm, &primary));
    }
    Ok(Value::obj(vm.new_array(out)))
}

/// The result of a request for the bindings: the kind of the result, and its data.
fn answer(vm: &mut Vm, a: Answer) -> JsResult<(&'static str, Value)> {
    Ok(match a {
        Answer::Nothing => ("plain", Value::UNDEFINED),
        Answer::Number(n) => ("plain", Value::num(n)),
        Answer::Key(k) => ("plain", key_value(vm, &k)?),
        Answer::Value(d) => ("value", data_value(vm, &d)?),
        Answer::Keys(list) => {
            let mut out = Vec::with_capacity(list.len());
            for k in &list {
                vm.tick(1)?;
                out.push(key_value(vm, k)?);
            }
            ("plain", Value::obj(vm.new_array(out)))
        }
        Answer::Values(list) => {
            let mut out = Vec::with_capacity(list.len());
            for d in &list {
                out.push(data_value(vm, d)?);
            }
            ("values", Value::obj(vm.new_array(out)))
        }
        Answer::Records(list) => {
            let mut out = Vec::with_capacity(list.len());
            for row in list {
                out.push(row_value(vm, row, false)?);
            }
            ("records", Value::obj(vm.new_array(out)))
        }
        Answer::Cursor(None) => ("cursor", Value::NULL),
        Answer::Cursor(Some(row)) => ("cursor", row_value(vm, row, true)?),
    })
}

/// The database of a connection for the bindings: `[version, stores, name]`. An object store is `[number, name, key
/// path, generator, indexes]`, and an index is `[number, name, key path, unique, multiEntry]`.
fn schema(vm: &mut Vm, databases: &Databases, conn: u64) -> Value {
    let s = databases.state();
    let Some((db, version)) = s.schema(conn) else { return Value::NULL };
    let mut stores = Vec::new();
    for (id, store) in &db.stores {
        let mut indexes = Vec::new();
        for (id, i) in &store.indexes {
            let item = vec![num(*id), vm.heap.str_from_u16(&i.name), path_value(vm, Some(&i.path)), Value::bool(i.unique), Value::bool(i.multi)];
            indexes.push(Value::obj(vm.new_array(item)));
        }
        let item = vec![num(*id), vm.heap.str_from_u16(&store.name), path_value(vm, store.path.as_ref()), Value::bool(store.auto), Value::obj(vm.new_array(indexes))];
        stores.push(Value::obj(vm.new_array(item)));
    }
    let stores = Value::obj(vm.new_array(stores));
    let name = vm.heap.str_from_u16(&db.name);
    Value::obj(vm.new_array(vec![num(version), stores, name]))
}

/// Gives an event to the bindings (`hooks.idbEvent`) and dispatches the event that they make. `None`: the target is
/// gone. The result is: no listener canceled the event, a listener threw an exception, and the name of the error if
/// the bindings could not make the value.
fn send(vm: &mut Vm, args: &[Value]) -> JsResult<Option<(bool, bool, Value)>> {
    let out = hook(vm, "idbEvent", args)?;
    if !out.is_object() {
        return Ok(None);
    }
    let out = net::list(vm, out)?;
    let (kept, threw) = events::dispatch_watched(vm, arg(&out, 0), arg(&out, 1))?;
    Ok(Some((kept, threw, arg(&out, 2))))
}

/// Dispatches one event of the databases in a task of its global scope, and does the steps of the standard after it.
pub(crate) fn deliver(vm: &mut Vm, event: Event) -> JsResult<()> {
    let Some(databases) = core(vm).map(|c| c.idb.databases.clone()) else { return Ok(()) };
    let new_value = |new: Option<u64>| new.map_or(Value::NULL, num);
    match event {
        Event::Done { request, tx, result } => {
            let result = if !databases.state().begin_done(tx, request) {
                Err("AbortError")
            } else if let Some(o) = result {
                o.result
            } else {
                with_fuel(vm, |fuel| databases.state().perform(tx, fuel))?
            };
            let (kind, data) = match result {
                Err(name) => ("fail", vm.str(name)),
                Ok(a) => match answer(vm, a) {
                    Ok(v) => v,
                    Err(e) if vm.fatal.is_some() => return Err(e),
                    Err(_) => ("fail", vm.str("UnknownError")),
                },
            };
            let args = [vm.str("done"), num(request), vm.str(kind), data];
            let out = send(vm, &args)?;
            let error = if kind == "fail" { Some(string(vm, data)?) } else { None };
            after(vm, &databases, tx, out, error)?;
        }
        Event::Fail { tx, name } => {
            databases.state().abort(tx, Some(name));
            reverted(vm, tx, name)?;
        }
        Event::Finish { tx, abort } => {
            let name = match abort {
                Some(Some(name)) => vm.str(name),
                _ => Value::NULL,
            };
            let args = [vm.str(if abort.is_some() { "abort" } else { "complete" }), num(tx), name];
            send(vm, &args)?;
        }
        Event::VersionChange { conn, old, new, .. } => {
            if databases.state().is_open(conn) {
                let args = [vm.str("versionchange"), num(conn), num(old), new_value(new)];
                send(vm, &args)?;
            }
        }
        Event::Blocked { opening, old, new } => {
            let args = [vm.str("blocked"), num(opening), num(old), new_value(new)];
            send(vm, &args)?;
        }
        Event::Upgrade { opening, conn, tx, old, new } => {
            databases.state().set_active(tx, true);
            let schema = schema(vm, &databases, conn);
            let args = [vm.str("upgrade"), num(opening), num(old), num(new), num(conn), num(tx), schema];
            let out = send(vm, &args)?;
            after(vm, &databases, tx, out, None)?;
        }
        Event::Opened { opening, conn } => {
            let open = databases.state().is_open(conn);
            let args = if open { [vm.str("opened"), num(opening), num(conn), schema(vm, &databases, conn)] } else { [vm.str("openFailed"), num(opening), vm.str("AbortError"), Value::NULL] };
            send(vm, &args)?;
        }
        Event::Deleted { opening, old } => {
            let args = [vm.str("deleted"), num(opening), num(old)];
            send(vm, &args)?;
        }
        Event::OpenFailed { opening, name } => {
            let args = [vm.str("openFailed"), num(opening), vm.str(name)];
            send(vm, &args)?;
        }
        Event::Closed { conn } => {
            let args = [vm.str("close"), num(conn)];
            send(vm, &args)?;
        }
    }
    Ok(())
}

/// The steps after the event of a request, or after `upgradeneeded`: an exception of a listener and an error that no
/// listener canceled abort the transaction. Else the transaction commits if it has no more requests.
fn after(vm: &mut Vm, databases: &Databases, tx: u64, out: Option<(bool, bool, Value)>, error: Option<String>) -> JsResult<()> {
    let (kept, threw, failure) = out.unwrap_or((true, false, Value::UNDEFINED));
    let error = if failure.is_string() { Some(string(vm, failure)?) } else { error };
    let mut s = databases.state();
    s.set_active(tx, false);
    let abort = if threw {
        Some("AbortError")
    } else {
        // The names are the names that `store.rs` and this file give.
        error.filter(|_| kept).map(|name| ["ConstraintError", "QuotaExceededError", "DataError", "InvalidStateError", "UnknownError"].into_iter().find(|n| *n == name).unwrap_or("AbortError"))
    };
    match abort {
        Some(name) => {
            s.abort(tx, Some(name));
            drop(s);
            reverted(vm, tx, name)
        }
        None => {
            s.settle(tx);
            Ok(())
        }
    }
}

/// The transaction aborted with an error: the bindings take the names of an upgrade transaction back.
fn reverted(vm: &mut Vm, tx: u64, name: &str) -> JsResult<()> {
    let name = vm.str(name);
    hook(vm, "idbReverted", &[num(tx), name]).map(|_| ())
}

/// `$.setParent(target, parent)`: an event of the target goes to the parent after it.
fn set_parent(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let parent = arg(args, 1);
    if let Some(target) = vm.host_data_mut::<crate::dom::Target>(arg(args, 0)) {
        target.parent = parent;
    }
    Ok(Value::UNDEFINED)
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] = &[
        ("idbKey", 1, idb_key),
        ("idbKeyLike", 1, idb_key_like),
        ("idbKeyValue", 1, idb_key_value),
        ("idbPathOk", 1, idb_path_ok),
        ("idbOpen", 3, idb_open),
        ("idbList", 0, idb_list),
        ("idbClose", 1, idb_close),
        ("idbEstimate", 0, idb_estimate),
        ("idbTx", 3, idb_tx),
        ("idbState", 1, idb_state),
        ("idbPause", 2, idb_pause),
        ("idbCommit", 1, idb_commit),
        ("idbAbort", 1, idb_abort),
        ("idbSchema", 8, idb_schema),
        ("idbCheck", 4, idb_check),
        ("idbPut", 6, idb_put),
        ("idbRun", 14, idb_run),
        ("setParent", 2, set_parent),
    ];
    for (name, length, f) in list {
        vm.method(internal, name, *length, *f);
    }
}
