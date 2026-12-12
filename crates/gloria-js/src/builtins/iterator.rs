//! Iterator: the constructor, `Iterator.from`, the helper methods, `Iterator.concat`, `Iterator.zip`, and `Iterator.zipKeyed`.
//!
//! The specification writes an iterator helper as a generator. This engine uses a state object (`IterHelperData`).
//! `helper_step` does the work between two yields. `helper_close` does the work of a `return` at a yield.
//!
//! `chunks`, `windows`, `includes`, and `join` are proposals. Test262 has tests for them, thus they are installed.
//!
//! Known debts:
//! - A constructor does not get its fallback prototype from the realm of `new.target`.

use super::arg;
use crate::heap::*;
use crate::interp::{ErrorType, JsResult, Vm};
use crate::value::*;

/// An iterator record: the iterator and its `next` method.
type Rec = (Value, Value);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HelperState {
    /// `next` was not called yet.
    Start,
    /// Stopped after it gave a value.
    Yielded,
    Running,
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HelperKind {
    /// The object that `Iterator.from` makes (%WrapForValidIteratorPrototype%). It is not an iterator helper.
    Wrap,
    Map,
    Filter,
    Take,
    Drop,
    FlatMap,
    Concat,
    Zip,
    Chunks,
    Windows,
}

const SHORTEST: u8 = 0;
const LONGEST: u8 = 1;
const STRICT: u8 = 2;

/// The state of an iterator helper.
pub struct IterHelperData {
    kind: HelperKind,
    state: HelperState,
    /// The underlying iterator. For `Concat`: the iterator of the current item, or `undefined` between two items.
    iter: Value,
    next: Value,
    /// The callback of `map`, `filter`, and `flatMap`.
    func: Value,
    /// The number of values that the callback got.
    counter: f64,
    /// `take` and `drop`: the number of values that remain. `chunks` and `windows`: the size.
    remaining: f64,
    /// `flatMap`: the inner iterator.
    inner: Option<Rec>,
    /// `Concat`: each item and its `Symbol.iterator` method. `Zip`: the iterator records.
    list: Vec<Rec>,
    /// `Concat`: the index of the next item in `list`.
    index: usize,
    /// `Zip`: one flag for each record in `list`. `false` after the iterator finished or failed.
    open: Vec<bool>,
    /// `Zip`: the value for a finished iterator in the "longest" mode. `Chunks` and `Windows`: the buffer.
    padding: Vec<Value>,
    /// `Zip`: the mode. `Windows`: 1 when the "allow-partial" option is set.
    mode: u8,
    /// `zipKeyed`: the key of each record in `list`. Property keys are not collected, thus the GC does not trace them.
    keys: Option<Vec<PropKey>>,
}

impl IterHelperData {
    fn new(kind: HelperKind, iter: Value, next: Value) -> IterHelperData {
        IterHelperData {
            kind,
            state: HelperState::Start,
            iter,
            next,
            func: Value::UNDEFINED,
            counter: 0.0,
            remaining: 0.0,
            inner: None,
            list: Vec::new(),
            index: 0,
            open: Vec::new(),
            padding: Vec::new(),
            mode: SHORTEST,
            keys: None,
        }
    }

    /// The bytes of the lists.
    pub fn bytes(&self) -> usize {
        self.list.capacity() * std::mem::size_of::<Rec>() + self.open.capacity() + self.padding.capacity() * 8 + self.keys.as_ref().map_or(0, |k| k.capacity() * 8)
    }

    pub fn trace(&self, out: &mut Vec<Value>) {
        out.extend([self.iter, self.next, self.func]);
        if let Some((i, n)) = self.inner {
            out.extend([i, n]);
        }
        for (a, b) in &self.list {
            out.extend([*a, *b]);
        }
        out.extend_from_slice(&self.padding);
    }
}

fn hd(vm: &mut Vm, o: ObjId) -> &mut IterHelperData {
    match &mut vm.heap.obj_mut(o).kind {
        ObjectKind::IterHelper(d) => d,
        _ => unreachable!("not an iterator helper"),
    }
}

fn alloc_helper(vm: &mut Vm, d: IterHelperData) -> Value {
    let name = if d.kind == HelperKind::Wrap { "WrapForValidIteratorPrototype" } else { "IteratorHelperPrototype" };
    let proto = vm.realm.intrinsics[name];
    Value::obj(vm.heap.alloc_object(Value::obj(proto), ObjectKind::IterHelper(Box::new(d))))
}

// ---- Abstract operations ----

/// When `r` is an error, close `it` and ignore the result of the close.
fn close_on_err<T>(vm: &mut Vm, it: Value, r: JsResult<T>) -> JsResult<T> {
    if r.is_err() && vm.fatal.is_none() {
        let _ = vm.iter_close(it);
    }
    r
}

/// IteratorCloseAll. Close the iterators from the last to the first. The first error wins.
fn close_all(vm: &mut Vm, iters: &[Value], mut completion: JsResult<()>) -> JsResult<()> {
    for it in iters.iter().rev() {
        if vm.fatal.is_some() {
            break;
        }
        let r = vm.iter_close(*it);
        if completion.is_ok() {
            completion = r;
        }
    }
    completion
}

/// Make an error, close `it`, and return the error. An argument of a helper method was incorrect.
fn bad_arg<T>(vm: &mut Vm, it: Value, ty: ErrorType, msg: &str) -> JsResult<T> {
    let e = vm.make_error(ty, msg);
    let _ = vm.iter_close(it);
    Err(e)
}

/// GetIteratorFlattenable. `strings` permits a string primitive.
fn get_iterator_flattenable(vm: &mut Vm, v: Value, strings: bool) -> JsResult<Rec> {
    if !v.is_object() && !(strings && v.is_string()) {
        let what = vm.describe(v);
        return vm.type_err(&format!("{what} is not an object"));
    }
    let m = vm.get_v(v, PropKey::Symbol(vm.realm.sym_iterator))?;
    let it = if m.is_nullish() { v } else { vm.call(m, v, &[])? };
    if !it.is_object() {
        return vm.type_err("The iterator is not an object");
    }
    let next = vm.get_v(it, PropKey::Atom(vm.names.next))?;
    Ok((it, next))
}

/// IteratorStep without the read of `value`. Return `true` when the iterator finished.
fn iter_done(vm: &mut Vm, it: Value, next: Value) -> JsResult<bool> {
    let res = vm.call(next, it, &[])?;
    let Some(r) = res.as_obj() else { return vm.type_err("Iterator result is not an object") };
    let done = vm.get(r, PropKey::Atom(vm.names.done), res)?;
    Ok(vm.to_boolean(done))
}

// ---- %IteratorHelperPrototype% ----

fn helper_this(vm: &mut Vm, this: Value, wrap: bool) -> JsResult<ObjId> {
    if let Some(o) = this.as_obj() {
        if let ObjectKind::IterHelper(d) = &vm.heap.obj(o).kind {
            if (d.kind == HelperKind::Wrap) == wrap {
                return Ok(o);
            }
        }
    }
    vm.type_err(if wrap { "The receiver is not a wrapped iterator" } else { "The receiver is not an iterator helper" })
}

fn helper_next(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = helper_this(vm, this, false)?;
    match hd(vm, o).state {
        HelperState::Running => return vm.type_err("The iterator helper runs already"),
        HelperState::Done => return Ok(vm.iter_result(Value::UNDEFINED, true)),
        _ => {}
    }
    hd(vm, o).state = HelperState::Running;
    match helper_step(vm, o) {
        Ok(Some(v)) => {
            hd(vm, o).state = HelperState::Yielded;
            Ok(vm.iter_result(v, false))
        }
        Ok(None) => {
            hd(vm, o).state = HelperState::Done;
            Ok(vm.iter_result(Value::UNDEFINED, true))
        }
        Err(e) => {
            hd(vm, o).state = HelperState::Done;
            Err(e)
        }
    }
}

fn helper_return(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = helper_this(vm, this, false)?;
    match hd(vm, o).state {
        HelperState::Running => return vm.type_err("The iterator helper runs already"),
        HelperState::Done => {}
        HelperState::Start => {
            hd(vm, o).state = HelperState::Done;
            helper_close(vm, o, true)?;
        }
        HelperState::Yielded => {
            hd(vm, o).state = HelperState::Running;
            let r = helper_close(vm, o, false);
            hd(vm, o).state = HelperState::Done;
            r?;
        }
    }
    Ok(vm.iter_result(Value::UNDEFINED, true))
}

/// Close the underlying iterators for `return`. `at_start` is true when `next` was not called yet.
fn helper_close(vm: &mut Vm, o: ObjId, at_start: bool) -> JsResult<()> {
    let d = hd(vm, o);
    let (kind, it, inner) = (d.kind, d.iter, d.inner);
    match kind {
        HelperKind::Zip => close_open(vm, o, Ok(())),
        HelperKind::Concat => {
            // Before the first step, `Concat` has no underlying iterator.
            if at_start || it.is_undefined() {
                return Ok(());
            }
            vm.iter_close(it)
        }
        HelperKind::FlatMap => {
            if let Some((ii, _)) = inner {
                let r = vm.iter_close(ii);
                close_on_err(vm, it, r)?;
            }
            vm.iter_close(it)
        }
        _ => vm.iter_close(it),
    }
}

/// Add one to the counter. Return the value before the addition.
fn bump(vm: &mut Vm, o: ObjId) -> Value {
    let d = hd(vm, o);
    let c = d.counter;
    d.counter += 1.0;
    Value::num(c)
}

/// Run a helper to its next yield. `Ok(None)` means it finished.
fn helper_step(vm: &mut Vm, o: ObjId) -> JsResult<Option<Value>> {
    let d = hd(vm, o);
    let (kind, it, next, func) = (d.kind, d.iter, d.next, d.func);
    match kind {
        HelperKind::Map => {
            let Some(v) = vm.iter_step(it, next)? else { return Ok(None) };
            let c = bump(vm, o);
            let r = vm.call(func, Value::UNDEFINED, &[v, c]);
            Ok(Some(close_on_err(vm, it, r)?))
        }
        HelperKind::Filter => loop {
            vm.tick(4)?;
            let Some(v) = vm.iter_step(it, next)? else { return Ok(None) };
            let c = bump(vm, o);
            let r = vm.call(func, Value::UNDEFINED, &[v, c]);
            let selected = close_on_err(vm, it, r)?;
            if vm.to_boolean(selected) {
                return Ok(Some(v));
            }
        },
        HelperKind::Take => {
            let rem = d.remaining;
            if rem == 0.0 {
                vm.iter_close(it)?;
                return Ok(None);
            }
            if rem != f64::INFINITY {
                d.remaining = rem - 1.0;
            }
            vm.iter_step(it, next)
        }
        HelperKind::Drop => {
            loop {
                let d = hd(vm, o);
                let rem = d.remaining;
                if rem <= 0.0 {
                    break;
                }
                if rem != f64::INFINITY {
                    d.remaining = rem - 1.0;
                }
                vm.tick(4)?;
                if vm.iter_step(it, next)?.is_none() {
                    return Ok(None);
                }
            }
            vm.iter_step(it, next)
        }
        HelperKind::FlatMap => loop {
            vm.tick(4)?;
            if let Some((ii, inext)) = hd(vm, o).inner {
                let r = vm.iter_step(ii, inext);
                match close_on_err(vm, it, r)? {
                    Some(v) => return Ok(Some(v)),
                    None => hd(vm, o).inner = None,
                }
            }
            let Some(v) = vm.iter_step(it, next)? else { return Ok(None) };
            let c = bump(vm, o);
            let r = vm.call(func, Value::UNDEFINED, &[v, c]);
            let mapped = close_on_err(vm, it, r)?;
            let r = get_iterator_flattenable(vm, mapped, false);
            let rec = close_on_err(vm, it, r)?;
            hd(vm, o).inner = Some(rec);
        },
        HelperKind::Concat => loop {
            vm.tick(4)?;
            let d = hd(vm, o);
            if d.iter.is_undefined() {
                let Some(&(iterable, method)) = d.list.get(d.index) else { return Ok(None) };
                d.index += 1;
                let iter = vm.call(method, iterable, &[])?;
                if !iter.is_object() {
                    return vm.type_err("The iterator is not an object");
                }
                let next = vm.get_v(iter, PropKey::Atom(vm.names.next))?;
                let d = hd(vm, o);
                d.iter = iter;
                d.next = next;
            }
            let d = hd(vm, o);
            let (cur, cur_next) = (d.iter, d.next);
            match vm.iter_step(cur, cur_next)? {
                Some(v) => return Ok(Some(v)),
                None => hd(vm, o).iter = Value::UNDEFINED,
            }
        },
        HelperKind::Zip => zip_step(vm, o),
        HelperKind::Chunks => loop {
            vm.tick(4)?;
            let Some(v) = vm.iter_step(it, next)? else {
                let buf = std::mem::take(&mut hd(vm, o).padding);
                if buf.is_empty() {
                    return Ok(None);
                }
                return Ok(Some(Value::obj(vm.new_array(buf))));
            };
            let d = hd(vm, o);
            d.padding.push(v);
            if d.padding.len() as f64 == d.remaining {
                let buf = std::mem::take(&mut d.padding);
                return Ok(Some(Value::obj(vm.new_array(buf))));
            }
        },
        HelperKind::Windows => loop {
            vm.tick(4)?;
            let Some(v) = vm.iter_step(it, next)? else {
                let d = hd(vm, o);
                let partial = d.mode == 1 && !d.padding.is_empty() && (d.padding.len() as f64) < d.remaining;
                let buf = std::mem::take(&mut d.padding);
                if partial {
                    return Ok(Some(Value::obj(vm.new_array(buf))));
                }
                return Ok(None);
            };
            let d = hd(vm, o);
            if d.padding.len() as f64 == d.remaining {
                d.padding.remove(0);
            }
            d.padding.push(v);
            if d.padding.len() as f64 == d.remaining {
                let buf = d.padding.clone();
                return Ok(Some(Value::obj(vm.new_array(buf))));
            }
        },
        HelperKind::Wrap => unreachable!("a wrapped iterator is not a helper"),
    }
}

// ---- Iterator.prototype methods that make a helper ----

/// Check the receiver and the callback. Return the `next` method of the receiver.
fn direct(vm: &mut Vm, this: Value, func: Option<Value>, name: &str) -> JsResult<Value> {
    if !this.is_object() {
        return vm.type_err(&format!("Iterator.prototype.{name} called on non-object"));
    }
    if let Some(f) = func {
        if !vm.is_callable(f) {
            return bad_arg(vm, this, ErrorType::Type, &format!("The argument of Iterator.prototype.{name} is not a function"));
        }
    }
    vm.get_v(this, PropKey::Atom(vm.names.next))
}

fn with_callback(vm: &mut Vm, this: Value, args: &[Value], kind: HelperKind, name: &str) -> JsResult<Value> {
    let f = arg(args, 0);
    let next = direct(vm, this, Some(f), name)?;
    let mut d = IterHelperData::new(kind, this, next);
    d.func = f;
    Ok(alloc_helper(vm, d))
}

fn iter_map(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    with_callback(vm, this, args, HelperKind::Map, "map")
}
fn iter_filter(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    with_callback(vm, this, args, HelperKind::Filter, "filter")
}
fn iter_flat_map(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    with_callback(vm, this, args, HelperKind::FlatMap, "flatMap")
}

fn with_limit(vm: &mut Vm, this: Value, args: &[Value], kind: HelperKind, name: &str) -> JsResult<Value> {
    if !this.is_object() {
        return vm.type_err(&format!("Iterator.prototype.{name} called on non-object"));
    }
    let r = vm.to_number(arg(args, 0));
    let n = close_on_err(vm, this, r)?;
    if n.is_nan() {
        return bad_arg(vm, this, ErrorType::Range, "The limit is not a number");
    }
    if n.is_finite() && n > 9007199254740991.0 {
        return bad_arg(vm, this, ErrorType::Range, "The limit is too large");
    }
    let n = n.trunc();
    if n < 0.0 {
        return bad_arg(vm, this, ErrorType::Range, "The limit is negative");
    }
    let next = vm.get_v(this, PropKey::Atom(vm.names.next))?;
    let mut d = IterHelperData::new(kind, this, next);
    d.remaining = n;
    Ok(alloc_helper(vm, d))
}

fn iter_take(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    with_limit(vm, this, args, HelperKind::Take, "take")
}
fn iter_drop(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    with_limit(vm, this, args, HelperKind::Drop, "drop")
}

/// Check the size argument of `chunks` and `windows`. On an error, close the receiver.
fn chunk_size(vm: &mut Vm, this: Value, v: Value, name: &str) -> JsResult<f64> {
    if !this.is_object() {
        return vm.type_err(&format!("Iterator.prototype.{name} called on non-object"));
    }
    let Some(n) = v.as_num().filter(|n| n.is_finite() && n.fract() == 0.0) else {
        return bad_arg(vm, this, ErrorType::Type, "The size is not an integer");
    };
    if !(1.0..=4294967295.0).contains(&n) {
        return bad_arg(vm, this, ErrorType::Range, "The size is not in the range from 1 to 4294967295");
    }
    Ok(n)
}

fn iter_chunks(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let n = chunk_size(vm, this, arg(args, 0), "chunks")?;
    let next = vm.get_v(this, PropKey::Atom(vm.names.next))?;
    let mut d = IterHelperData::new(HelperKind::Chunks, this, next);
    d.remaining = n;
    Ok(alloc_helper(vm, d))
}

fn iter_windows(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let n = chunk_size(vm, this, arg(args, 0), "windows")?;
    let undersized = arg(args, 1);
    let partial = match undersized.as_str().map(|s| vm.heap.str_to_rust(s)).as_deref() {
        _ if undersized.is_undefined() => false,
        Some("only-full") => false,
        Some("allow-partial") => true,
        _ => return bad_arg(vm, this, ErrorType::Type, "The second argument must be \"only-full\" or \"allow-partial\""),
    };
    let next = vm.get_v(this, PropKey::Atom(vm.names.next))?;
    let mut d = IterHelperData::new(HelperKind::Windows, this, next);
    d.remaining = n;
    d.mode = partial as u8;
    Ok(alloc_helper(vm, d))
}

// ---- Iterator.prototype methods that use all values ----

fn iter_includes(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    if !this.is_object() {
        return vm.type_err("Iterator.prototype.includes called on non-object");
    }
    let (target, skip) = (arg(args, 0), arg(args, 1));
    let mut skipped = 0.0;
    if !skip.is_undefined() {
        let Some(n) = skip.as_num().filter(|n| !n.is_nan() && (n.is_infinite() || n.fract() == 0.0)) else {
            return bad_arg(vm, this, ErrorType::Type, "The number of skipped values is not an integer");
        };
        if n < 0.0 || (n.is_finite() && n > 9007199254740991.0) {
            return bad_arg(vm, this, ErrorType::Range, "The number of skipped values is out of range");
        }
        skipped = n;
    }
    let next = vm.get_v(this, PropKey::Atom(vm.names.next))?;
    while let Some(v) = vm.iter_step(this, next)? {
        vm.tick(4)?;
        if skipped > 0.0 {
            if skipped.is_finite() {
                skipped -= 1.0;
            }
        } else if vm.same_value_zero(v, target) {
            vm.iter_close(this)?;
            return Ok(Value::TRUE);
        }
    }
    Ok(Value::FALSE)
}

fn iter_join(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    if !this.is_object() {
        return vm.type_err("Iterator.prototype.join called on non-object");
    }
    let sep: std::rc::Rc<[u16]> = if arg(args, 0).is_undefined() {
        std::rc::Rc::from([b',' as u16])
    } else {
        let r = vm.to_u16(arg(args, 0));
        close_on_err(vm, this, r)?
    };
    let next = vm.get_v(this, PropKey::Atom(vm.names.next))?;
    let mut out: Vec<u16> = Vec::new();
    let mut first = true;
    while let Some(v) = vm.iter_step(this, next)? {
        vm.tick(4)?;
        if !first {
            out.extend_from_slice(&sep);
        }
        first = false;
        if !v.is_nullish() {
            let r = vm.to_u16(v);
            out.extend_from_slice(&close_on_err(vm, this, r)?);
        }
    }
    Ok(vm.heap.str_from_u16(&out))
}

fn iter_to_array(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let next = direct(vm, this, None, "toArray")?;
    let mut out = Vec::new();
    while let Some(v) = vm.iter_step(this, next)? {
        vm.tick(4)?;
        out.push(v);
    }
    Ok(Value::obj(vm.new_array(out)))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Search {
    ForEach,
    Some,
    Every,
    Find,
}

/// The common loop of `forEach`, `some`, `every`, and `find`.
fn search(vm: &mut Vm, this: Value, args: &[Value], mode: Search, name: &str) -> JsResult<Value> {
    let f = arg(args, 0);
    let next = direct(vm, this, Some(f), name)?;
    let mut counter = 0.0;
    loop {
        vm.tick(4)?;
        let Some(v) = vm.iter_step(this, next)? else {
            return Ok(match mode {
                Search::ForEach | Search::Find => Value::UNDEFINED,
                Search::Some => Value::FALSE,
                Search::Every => Value::TRUE,
            });
        };
        let r = vm.call(f, Value::UNDEFINED, &[v, Value::num(counter)]);
        let r = close_on_err(vm, this, r)?;
        counter += 1.0;
        let hit = vm.to_boolean(r);
        let found = match mode {
            Search::ForEach => continue,
            Search::Some if hit => Value::TRUE,
            Search::Every if !hit => Value::FALSE,
            Search::Find if hit => v,
            _ => continue,
        };
        vm.iter_close(this)?;
        return Ok(found);
    }
}

fn iter_for_each(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    search(vm, this, args, Search::ForEach, "forEach")
}
fn iter_some(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    search(vm, this, args, Search::Some, "some")
}
fn iter_every(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    search(vm, this, args, Search::Every, "every")
}
fn iter_find(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    search(vm, this, args, Search::Find, "find")
}

fn iter_reduce(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let f = arg(args, 0);
    let next = direct(vm, this, Some(f), "reduce")?;
    let (mut acc, mut counter) = if args.len() >= 2 {
        (args[1], 0.0)
    } else {
        match vm.iter_step(this, next)? {
            Some(v) => (v, 1.0),
            None => return vm.type_err("Reduce of an empty iterator with no initial value"),
        }
    };
    while let Some(v) = vm.iter_step(this, next)? {
        vm.tick(4)?;
        let r = vm.call(f, Value::UNDEFINED, &[acc, v, Value::num(counter)]);
        acc = close_on_err(vm, this, r)?;
        counter += 1.0;
    }
    Ok(acc)
}

// ---- The Iterator constructor and its accessors ----

fn iterator_ctor(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    let proto = vm.realm.iterator_proto;
    if nt.is_undefined() || nt == Value::obj(vm.realm.intrinsics["Iterator"]) {
        return vm.type_err("Iterator is an abstract class. Use a subclass");
    }
    Ok(Value::obj(vm.create_from_ctor(nt, proto, ObjectKind::Ordinary)?))
}

/// SetterThatIgnoresPrototypeProperties, with %Iterator.prototype% as the home object.
fn weird_set(vm: &mut Vm, this: Value, key: PropKey, v: Value) -> JsResult<Value> {
    let Some(o) = this.as_obj() else { return vm.type_err("The receiver of the setter is not an object") };
    if o == vm.realm.iterator_proto {
        return vm.type_err("Cannot assign to this property of Iterator.prototype");
    }
    if vm.get_own_prop(o, key).is_none() {
        vm.define_data(o, key, v, WEC)?;
    } else {
        vm.put(this, key, v, true)?;
    }
    Ok(Value::UNDEFINED)
}

fn tag_get(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(vm.str("Iterator"))
}
fn tag_set(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let key = PropKey::Symbol(vm.realm.sym_to_string_tag);
    weird_set(vm, this, key, arg(args, 0))
}
fn ctor_get(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::obj(vm.realm.intrinsics["Iterator"]))
}
fn ctor_set(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let key = PropKey::Atom(vm.names.constructor);
    weird_set(vm, this, key, arg(args, 0))
}

// ---- Iterator.from and %WrapForValidIteratorPrototype% ----

fn iterator_from(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (it, next) = get_iterator_flattenable(vm, arg(args, 0), true)?;
    let ctor = Value::obj(vm.realm.intrinsics["Iterator"]);
    if vm.ordinary_has_instance(ctor, it)? {
        return Ok(it);
    }
    Ok(alloc_helper(vm, IterHelperData::new(HelperKind::Wrap, it, next)))
}

fn wrap_next(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = helper_this(vm, this, true)?;
    let d = hd(vm, o);
    let (it, next) = (d.iter, d.next);
    vm.call(next, it, &[])
}

fn wrap_return(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let o = helper_this(vm, this, true)?;
    let it = hd(vm, o).iter;
    let ret = vm.get_v(it, PropKey::Atom(vm.names.return_))?;
    if ret.is_nullish() {
        return Ok(vm.iter_result(Value::UNDEFINED, true));
    }
    vm.call(ret, it, &[])
}

// ---- Iterator.concat ----

fn iterator_concat(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let mut list = Vec::with_capacity(args.len());
    for item in args {
        if !item.is_object() {
            return vm.type_err("An argument of Iterator.concat is not an object");
        }
        let m = vm.get_v(*item, PropKey::Symbol(vm.realm.sym_iterator))?;
        if m.is_nullish() {
            return vm.type_err("An argument of Iterator.concat is not iterable");
        }
        if !vm.is_callable(m) {
            return vm.type_err("The Symbol.iterator property is not a function");
        }
        list.push((*item, m));
    }
    let mut d = IterHelperData::new(HelperKind::Concat, Value::UNDEFINED, Value::UNDEFINED);
    d.list = list;
    Ok(alloc_helper(vm, d))
}

// ---- Iterator.zip and Iterator.zipKeyed ----

/// Read the options. Return the mode and the `padding` option.
fn zip_options(vm: &mut Vm, options: Value) -> JsResult<(u8, Value)> {
    if options.is_undefined() {
        return Ok((SHORTEST, Value::UNDEFINED));
    }
    let Some(o) = options.as_obj() else { return vm.type_err("The options are not an object") };
    let k = vm.key("mode");
    let m = vm.get(o, k, options)?;
    let mode = match m.as_str().map(|s| vm.heap.str_to_rust(s)).as_deref() {
        _ if m.is_undefined() => SHORTEST,
        Some("shortest") => SHORTEST,
        Some("longest") => LONGEST,
        Some("strict") => STRICT,
        _ => return vm.type_err("The mode must be \"shortest\", \"longest\", or \"strict\""),
    };
    let mut padding = Value::UNDEFINED;
    if mode == LONGEST {
        let k = vm.key("padding");
        padding = vm.get(o, k, options)?;
        if !padding.is_undefined() && !padding.is_object() {
            return vm.type_err("The padding is not an object");
        }
    }
    Ok((mode, padding))
}

/// Close the iterators in `iters` after the error `e`, then return `e`.
fn zip_abort<T>(vm: &mut Vm, first: Option<Value>, iters: &[Rec], e: Value) -> JsResult<T> {
    let mut all: Vec<Value> = first.into_iter().collect();
    all.extend(iters.iter().map(|r| r.0));
    let _ = close_all(vm, &all, Err(e));
    Err(e)
}

fn make_zip(vm: &mut Vm, iters: Vec<Rec>, mode: u8, padding: Vec<Value>, keys: Option<Vec<PropKey>>) -> Value {
    let mut d = IterHelperData::new(HelperKind::Zip, Value::UNDEFINED, Value::UNDEFINED);
    d.open = vec![true; iters.len()];
    d.list = iters;
    d.mode = mode;
    d.padding = padding;
    d.keys = keys;
    alloc_helper(vm, d)
}

fn iterator_zip(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let iterables = arg(args, 0);
    if !iterables.is_object() {
        return vm.type_err("The first argument of Iterator.zip is not an object");
    }
    let (mode, pad_opt) = zip_options(vm, arg(args, 1))?;
    let mut iters: Vec<Rec> = Vec::new();
    let (input, input_next) = vm.get_iterator(iterables)?;
    loop {
        vm.tick(4)?;
        match vm.iter_step(input, input_next) {
            Err(e) => return zip_abort(vm, None, &iters, e),
            Ok(None) => break,
            Ok(Some(v)) => match get_iterator_flattenable(vm, v, false) {
                Err(e) => return zip_abort(vm, Some(input), &iters, e),
                Ok(rec) => iters.push(rec),
            },
        }
    }
    let mut padding = vec![Value::UNDEFINED; iters.len()];
    if mode == LONGEST && !pad_opt.is_undefined() {
        let (pi, pn) = match vm.get_iterator(pad_opt) {
            Ok(r) => r,
            Err(e) => return zip_abort(vm, None, &iters, e),
        };
        let mut using = true;
        for p in padding.iter_mut() {
            if using {
                match vm.iter_step(pi, pn) {
                    Err(e) => return zip_abort(vm, None, &iters, e),
                    Ok(None) => using = false,
                    Ok(Some(v)) => *p = v,
                }
            }
        }
        if using {
            if let Err(e) = vm.iter_close(pi) {
                return zip_abort(vm, None, &iters, e);
            }
        }
    }
    Ok(make_zip(vm, iters, mode, padding, None))
}

fn iterator_zip_keyed(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let iterables = arg(args, 0);
    let Some(o) = iterables.as_obj() else { return vm.type_err("The first argument of Iterator.zipKeyed is not an object") };
    let (mode, pad_opt) = zip_options(vm, arg(args, 1))?;
    let mut iters: Vec<Rec> = Vec::new();
    let mut keys = Vec::new();
    for k in vm.own_property_keys(o)? {
        vm.tick(4)?;
        let p = match vm.get_own_property(o, k) {
            Ok(Some(p)) => p,
            Ok(None) => continue,
            Err(e) => return zip_abort(vm, None, &iters, e),
        };
        if p.flags() & ENUMERABLE == 0 {
            continue;
        }
        let v = match vm.get(o, k, iterables) {
            Ok(v) => v,
            Err(e) => return zip_abort(vm, None, &iters, e),
        };
        if v.is_undefined() {
            continue;
        }
        keys.push(k);
        match get_iterator_flattenable(vm, v, false) {
            Err(e) => return zip_abort(vm, None, &iters, e),
            Ok(rec) => iters.push(rec),
        }
    }
    let mut padding = vec![Value::UNDEFINED; iters.len()];
    if mode == LONGEST {
        if let Some(po) = pad_opt.as_obj() {
            for (i, k) in keys.iter().enumerate() {
                match vm.get(po, *k, pad_opt) {
                    Ok(v) => padding[i] = v,
                    Err(e) => return zip_abort(vm, None, &iters, e),
                }
            }
        }
    }
    Ok(make_zip(vm, iters, mode, padding, Some(keys)))
}

/// Close the iterators that are open. `completion` is the result before the close.
fn close_open(vm: &mut Vm, o: ObjId, completion: JsResult<()>) -> JsResult<()> {
    let d = hd(vm, o);
    let open: Vec<Value> = d.list.iter().zip(&d.open).filter(|(_, open)| **open).map(|(r, _)| r.0).collect();
    d.open.fill(false);
    close_all(vm, &open, completion)
}

/// Close the open iterators after the error `e`, then return `e`.
fn zip_fail(vm: &mut Vm, o: ObjId, e: Value) -> JsResult<Option<Value>> {
    let _ = close_open(vm, o, Err(e));
    Err(e)
}

fn zip_step(vm: &mut Vm, o: ObjId) -> JsResult<Option<Value>> {
    let d = hd(vm, o);
    let (n, mode) = (d.list.len(), d.mode);
    if n == 0 {
        return Ok(None);
    }
    let mut results = Vec::with_capacity(n);
    for i in 0..n {
        vm.tick(4)?;
        let d = hd(vm, o);
        if !d.open[i] {
            results.push(d.padding[i]);
            continue;
        }
        let (it, next) = d.list[i];
        match vm.iter_step(it, next) {
            Err(e) => {
                hd(vm, o).open[i] = false;
                return zip_fail(vm, o, e);
            }
            Ok(Some(v)) => results.push(v),
            Ok(None) => {
                hd(vm, o).open[i] = false;
                match mode {
                    SHORTEST => {
                        close_open(vm, o, Ok(()))?;
                        return Ok(None);
                    }
                    STRICT => {
                        if i != 0 {
                            let e = vm.make_error(ErrorType::Type, "The iterators do not have the same length");
                            return zip_fail(vm, o, e);
                        }
                        for k in 1..n {
                            let (it, next) = hd(vm, o).list[k];
                            match iter_done(vm, it, next) {
                                Err(e) => {
                                    hd(vm, o).open[k] = false;
                                    return zip_fail(vm, o, e);
                                }
                                Ok(true) => hd(vm, o).open[k] = false,
                                Ok(false) => {
                                    let e = vm.make_error(ErrorType::Type, "The iterators do not have the same length");
                                    return zip_fail(vm, o, e);
                                }
                            }
                        }
                        return Ok(None);
                    }
                    _ => {
                        let d = hd(vm, o);
                        if d.open.iter().all(|open| !open) {
                            return Ok(None);
                        }
                        results.push(d.padding[i]);
                    }
                }
            }
        }
    }
    let Some(keys) = hd(vm, o).keys.clone() else { return Ok(Some(Value::obj(vm.new_array(results)))) };
    let obj = vm.heap.alloc_object(Value::NULL, ObjectKind::Ordinary);
    for (k, v) in keys.into_iter().zip(results) {
        vm.define_data(obj, k, v, WEC)?;
    }
    Ok(Some(Value::obj(obj)))
}

// ---- Install ----

pub fn install(vm: &mut Vm) {
    let proto = vm.realm.iterator_proto;
    let tag_sym = vm.realm.sym_to_string_tag;
    let g = vm.realm.global;

    // The constructor. `make_ctor` is not used: `constructor` is an accessor here.
    let ctor = vm.make_native("Iterator", 0, iterator_ctor, true);
    vm.heap.add_prop(ctor, PropKey::Atom(vm.names.prototype), 0, Value::obj(proto), Value::UNDEFINED);
    vm.data(g, "Iterator", Value::obj(ctor), WC);
    vm.realm.intrinsics.insert("Iterator", ctor);
    let get = Value::obj(vm.make_native("get constructor", 0, ctor_get, false));
    let set = Value::obj(vm.make_native("set constructor", 1, ctor_set, false));
    vm.heap.add_prop(proto, PropKey::Atom(vm.names.constructor), CONFIGURABLE | ACCESSOR, get, set);
    let get = Value::obj(vm.make_native("get [Symbol.toStringTag]", 0, tag_get, false));
    let set = Value::obj(vm.make_native("set [Symbol.toStringTag]", 1, tag_set, false));
    vm.heap.add_prop(proto, PropKey::Symbol(tag_sym), CONFIGURABLE | ACCESSOR, get, set);

    vm.method(ctor, "from", 1, iterator_from);
    vm.method(ctor, "concat", 0, iterator_concat);
    vm.method(ctor, "zip", 1, iterator_zip);
    vm.method(ctor, "zipKeyed", 1, iterator_zip_keyed);

    let methods: [(&str, u32, NativeFn); 15] = [
        ("chunks", 1, iter_chunks),
        ("windows", 1, iter_windows),
        ("includes", 1, iter_includes),
        ("join", 1, iter_join),
        ("map", 1, iter_map),
        ("filter", 1, iter_filter),
        ("take", 1, iter_take),
        ("drop", 1, iter_drop),
        ("flatMap", 1, iter_flat_map),
        ("reduce", 1, iter_reduce),
        ("toArray", 0, iter_to_array),
        ("forEach", 1, iter_for_each),
        ("some", 1, iter_some),
        ("every", 1, iter_every),
        ("find", 1, iter_find),
    ];
    for (name, len, f) in methods {
        vm.method(proto, name, len, f);
    }

    let helper_proto = vm.heap.alloc_object(Value::obj(proto), ObjectKind::Ordinary);
    vm.realm.intrinsics.insert("IteratorHelperPrototype", helper_proto);
    vm.method(helper_proto, "next", 0, helper_next);
    vm.method(helper_proto, "return", 0, helper_return);
    let tag = vm.str("Iterator Helper");
    vm.heap.add_prop(helper_proto, PropKey::Symbol(tag_sym), CONFIGURABLE, tag, Value::UNDEFINED);

    let wrap_proto = vm.heap.alloc_object(Value::obj(proto), ObjectKind::Ordinary);
    vm.realm.intrinsics.insert("WrapForValidIteratorPrototype", wrap_proto);
    vm.method(wrap_proto, "next", 0, wrap_next);
    vm.method(wrap_proto, "return", 0, wrap_return);
}
