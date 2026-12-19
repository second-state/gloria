//! The realms of an engine share the compiled code of the bindings of the host
//! (docs/js-engine-design.md, section 2c, "One compilation for all realms").

use gloria_js::{Engine, Value};

const HOST: &str = "globalThis.tag = (s) => s;
globalThis.site = () => tag`a${1}b`;
globalThis.make = (n) => { let k = n; return { next: () => ++k, word: /a+/g, proto: Object.getPrototypeOf([]) === Array.prototype }; };
globalThis.fail = () => { null.x; };
globalThis.Box = class { #v = 1; get v() { return this.#v; } static is(o) { return #v in o; } };
globalThis.mine = globalThis;";

fn bindings(e: &mut Engine) {
    e.vm().eval_shared_trusted_script(HOST).map_err(|_| "the script failed").unwrap();
    e.vm().guard_realm();
}

/// A new realm with the bindings. The engine keeps it.
fn realm(e: &mut Engine, guest: bool) -> u16 {
    let id = e.vm().create_realm_in(guest).map_err(|_| "no realm").unwrap();
    let global = e.vm().realm_global(id).unwrap();
    e.vm().root(Value::obj(global));
    let from = e.vm().enter_realm(id);
    bindings(e);
    e.vm().leave_realm(from);
    id
}

fn run_in(e: &mut Engine, id: u16, script: &str) -> String {
    let from = e.vm().enter_realm(id);
    let r = e.eval_script(script).unwrap_or_else(|error| panic!("{script}: {error:?}"));
    e.vm().leave_realm(from);
    r
}

#[test]
fn each_realm_has_its_own_objects() {
    let mut e = Engine::new();
    bindings(&mut e);
    let other = realm(&mut e, false);
    // The two realms run the same code by turns: the inline caches have entries of both.
    for _ in 0..3 {
        for id in [0, other] {
            assert_eq!(run_in(&mut e, id, "const o = make(4); [o.next(), o.next(), o.proto, o.word instanceof RegExp, mine === globalThis, make(1).word === o.word].join()".replace("const", "var").as_str()), "5,6,true,true,true,false");
            assert_eq!(run_in(&mut e, id, "[new Box().v, Box.is(new Box()), make instanceof Function, site() === site(), site() instanceof Array, Object.isFrozen(site()), site().raw.join()].join()"), "1,true,true,true,true,true,a,b");
        }
    }
    // A template object and a class belong to one realm.
    let here = e.vm().realm_global(0).unwrap();
    let from = e.vm().enter_realm(other);
    let global = e.vm().realm_global(other).unwrap();
    let key = e.vm().key("first");
    e.vm().heap.add_prop(global, key, gloria_js::heap::WEC, Value::obj(here), Value::UNDEFINED);
    e.vm().leave_realm(from);
    assert_eq!(run_in(&mut e, other, "[first.site() === site(), first.site() instanceof Array, first.make === make, first.Box.is(new Box())].join()"), "false,false,false,false");
    // A script of one realm does not change the code of the other one.
    run_in(&mut e, 0, "make = null; Array.prototype.mark = 1; 0");
    assert_eq!(run_in(&mut e, other, "typeof make + [].mark"), "functionundefined");
}

#[test]
fn a_second_realm_compiles_nothing() {
    let mut e = Engine::new();
    bindings(&mut e);
    e.gc();
    let one = e.vm().heap_parts();
    assert_eq!(one.source, 0, "the text of the host is not in the heap");
    let other = realm(&mut e, false);
    e.gc();
    let two = e.vm().heap_parts();
    let code_of = |p: &gloria_js::heap::HeapParts| [p.source, p.code, p.caches, p.constants, p.positions, p.functions, p.function_count];
    assert_eq!(code_of(&one), code_of(&two));
    // The realms have one position table, and a script sees no position of the host.
    for id in [0, other] {
        assert_eq!(run_in(&mut e, id, "try { fail() } catch (e) { e.stack.split('\\n')[1].trim() }"), "at <anonymous>");
        let global = e.vm().realm_global(id).unwrap();
        let key = e.vm().key("fail");
        let f = e.vm().get(global, key, Value::UNDEFINED).map_err(|_| "no function").unwrap().as_obj().unwrap();
        let gloria_js::ObjectKind::Closure(c) = &e.vm().heap.obj(f).kind else { panic!("fail is a closure") };
        assert_eq!(c.proto.line_col(0).0, 4);
    }
}

#[test]
fn the_shared_code_counts_for_the_host_account() {
    let mut e = Engine::new();
    e.set_heap_limit(64 << 20);
    e.vm().set_guest_heap_limit(16 << 20);
    // The first realm that asks for the code is a guest realm: also then the code is not its code.
    let first = realm(&mut e, true);
    e.gc();
    let one = e.vm().guest_heap_bytes();
    let names = run_in(&mut e, first, "Object.keys(globalThis).length");
    assert_ne!(names, "0");
    // The realms have the same objects, so each one adds what the first one has. The names of the built-in objects exist
    // before them. A table of the heap that is full grows, and the realm that is current then gets its bytes: this
    // occurs for one of two realms at most.
    let mut add = || {
        let before = e.vm().guest_heap_bytes();
        let id = realm(&mut e, true);
        e.gc();
        (e.vm().guest_heap_bytes() - before, id)
    };
    let (more, second) = add().min(add());
    assert!(one.abs_diff(more) < 4096, "{one} {more}");
    assert_eq!(run_in(&mut e, second, "make(1).next()"), "2");
}

#[test]
fn the_code_stays_when_a_realm_goes_away() {
    let mut e = Engine::new();
    bindings(&mut e);
    e.gc();
    let mut bytes = Vec::new();
    for _ in 0..4 {
        let id = e.vm().create_realm().map_err(|_| "no realm").unwrap();
        let from = e.vm().enter_realm(id);
        bindings(&mut e);
        assert_eq!(e.eval_script("site().join() + make(1).next()").unwrap(), "a,b2");
        e.vm().leave_realm(from);
        e.gc();
        e.gc();
        assert_eq!(e.vm().realm_count(), 1);
        bytes.push(e.heap_bytes());
    }
    assert_eq!(bytes[1], bytes[3], "{bytes:?}");
}

/// A file of bindings as a host writes it: one function, and the functions in it compile at their first call.
/// Each entry of `list` gives a text.
const LATER: &str = r#"(function () {
'use strict';
const list = {};
let count = 0;
const bump = (by = 1) => { count += by; return `the count is ${count}`; };
function declared(a, b = a + 1, ...rest) { return [a, b, rest.length, declared.name, declared.length].join(); }
list.calls = () => [bump(), bump(2), declared(1), declared(1, 2, 3, 4)].join(';');
list.named = () => { const f = function inner(n) { return n === 0 ? inner.name : inner(n - 1); }; const g = () => { return 'a long enough text for a function that waits'; }; return [f(3), g.name, g()].join(); };
list.hidden = () => { const count = 'another variable with the same name'; const f = () => { { let bump = count; return bump + typeof list; } }; return f(); };
list.tdz = () => { const f = () => { return 'the value of the variable is ' + late; }; let r; try { r = f(); } catch (e) { r = e.name; } const late = 5; return r + f(); };
list.fixed = () => { const f = () => { list2 = 'an assignment to a constant variable'; }; const list2 = 1; try { f(); return 'no error'; } catch (e) { return e.name; } };
list.args = function () { const f = () => 'the number of the arguments is ' + arguments.length; return f() + [].slice.call(arguments).length; };
list.counted = function (a) { const f = () => { return 'only the count of the arguments: ' + arguments.length; }; return f(); };
class Base {
  #secret = 'the private value of the base';
  static #made = 0;
  constructor(x) { this.x = x; Base.#made++; this.target = new.target.name + ' is the class of the object'; }
  get secret() { return [this.#secret, Base.#made > 0, this.#read('with an argument')].join(); }
  set secret(v) { this.#secret = v + ' is the new text of the private field'; }
  #read(text) { const f = () => { return this.#secret.length + text + (#secret in this); }; return f(); }
  static make(x) { return new this(x, 'an argument that nothing reads').describe(); }
  describe() { return `${this.x} ${this.target} ${this.constructor.name} in the base`; }
}
class Derived extends Base {
  constructor(x) { const start = () => { super(x + 1, 'a call of super in an arrow function'); return this.x; }; const r = start(); this.r = r; }
  describe() { const up = () => { return super.describe() + ' and in the derived class'; }; return up() + this.r; }
  ['computed' + 1]() { return 'a method with a name that the class calculates'; }
}
list.classes = () => { const o = new Derived(1); o.secret = 'x'; return [Base.make(7), Derived.make(8), o.secret, o.computed1(), Derived.length, Base.prototype.describe.name].join(';'); };
list.refused = () => { try { Base.call({}, 'a call of a class constructor without new'); } catch (e) { return e.name + e.message; } };
list.notMade = () => { try { new (() => { return 'an arrow function is not a constructor'; })(); } catch (e) { return e.name; } };
list.object = () => { const o = { __proto__: { greet() { return 'the text of the prototype of the object'; } }, greet() { return super.greet() + ' and of the object'; }, get [`k${1}`]() { return 'the value of the getter of the object'; } }; return o.greet() + o.k1; };
function* numbers(to) { for (let i = 0; i < to; i++) { const back = yield i; if (back) return back; } }
list.generators = () => { const g = numbers(5); return [...numbers(3), g.next().value, g.next('the value that goes back').value, Object.getPrototypeOf(numbers) === Object.getPrototypeOf(function* () {})].join(); };
const done = [];
list.waits = async (text) => { const one = await (async () => { await null; return 'the result of an async function'; })(); done.push(one + text); for await (const n of more(2)) done.push(n); };
async function* more(to) { for (const n of numbers(to)) yield (await n) + 10; }
list.done = () => { return 'what the async functions made: ' + done.join(); };
list.patterns = ({ a, b: [c, d = () => { return a + ' is the default of the pattern'; }] }, e = () => { return a + c + ' is the default of the parameter'; }) => [a, c, d(), e()].join();
list.many = () => { const fs = []; for (let i = 0; i < 3; i++) fs.push(() => { i += 10; return 'the variable of the loop is ' + i; }); return fs.map((f) => f() + f()).join(); };
list.words = (s) => { const r = /(\d+)-(\w+)/gu; return s.replace(r, (all, a, b) => { return b + ' and the number ' + a; }) + 12345678901234567890n; };
list.lexical = () => {
  const re = /[}{'"`]\/+(?:a|b)/g; const t = `a${ { x: '}' }.x }b${`c${1 + 2}d`}e`; const d = (4) / 2 / 1; const q = [8][0] / 4; /* } { */ // } {
  const s = '}{' + "{" + `}`; const r2 = 'x}'.replace(/}/, '{'); const o = { if: 1, eval: () => 'a property with the name eval' };
  return [re.source, t, d, q, s, r2, o.if, o.eval(), typeof new.target].join('|');
};
list.\u0065scaped = () => { const \u0076alue = 'a name with an escape'; return value + count; };
list.line = () => {
  const inner = () => {
    return 'a property of null: ' + null.x;
  };
  return inner();
};
globalThis.list = list;
})"#;

const CALLS: &[&str] = &[
    "list.calls()", "list.calls()", "list.named()", "list.hidden()", "list.tdz()", "list.fixed()", "list.args(1, 2, 3)", "list.counted(1, 2)", "list.classes()", "list.refused()",
    "list.notMade()", "list.object()", "list.generators()", "list.waits(' and a text') instanceof Promise", "list.done()", "list.patterns({ a: 1, b: [2] })", "list.many()",
    "list.words('12-ab 34-cd')", "list.lexical()", "list.escaped()", "Object.keys(list).map((k) => [k, list[k].name, list[k].length, 'prototype' in list[k]].join(':')).join()",
];

/// The results of `CALLS`. `shared` selects the function of the host that compiles the text.
fn results(shared: bool, all: bool) -> Vec<String> {
    let mut e = Engine::new();
    let f = if shared { e.vm().eval_shared_trusted_script(LATER) } else { e.vm().eval_trusted_script(LATER, "") };
    let f = f.map_err(|_| "the script failed").unwrap();
    e.vm().call(f, Value::UNDEFINED, &[]).map_err(|_| "the call failed").unwrap();
    if all {
        e.vm().compile_shared_code().unwrap();
        assert_eq!(e.vm().heap_parts().waiting_count, 0);
    }
    CALLS.iter().map(|c| e.eval_script(c).unwrap_or_else(|error| panic!("{c}: {error:?}"))).collect()
}

#[test]
fn a_function_that_compiles_at_its_first_call_gives_the_same_results() {
    let at_once = results(false, false);
    assert_eq!(at_once[0], "the count is 1;the count is 3;1,2,0,declared,1;1,2,2,declared,1");
    assert_eq!(at_once[4], "ReferenceErrorthe value of the variable is 5");
    for (i, c) in CALLS.iter().enumerate() {
        assert_eq!(results(true, false)[i], at_once[i], "{c}");
        assert_eq!(results(true, true)[i], at_once[i], "{c}");
    }
}

#[test]
fn the_first_call_compiles_a_function_one_time_for_all_realms() {
    let mut e = Engine::new();
    e.set_heap_limit(64 << 20);
    e.vm().set_guest_heap_limit(16 << 20);
    let load = |e: &mut Engine| {
        let f = e.vm().eval_shared_trusted_script(LATER).map_err(|_| "the script failed").unwrap();
        e.vm().call(f, Value::UNDEFINED, &[]).map_err(|_| "the call failed").unwrap();
    };
    load(&mut e);
    let guest = e.vm().create_realm_in(true).map_err(|_| "no realm").unwrap();
    let global = e.vm().realm_global(guest).unwrap();
    e.vm().root(Value::obj(global));
    let from = e.vm().enter_realm(guest);
    load(&mut e);
    e.vm().leave_realm(from);
    e.gc();
    let (start, guest_start) = (e.vm().heap_parts(), e.vm().guest_heap_bytes());
    assert!(start.waiting_count > 20, "{}", start.waiting_count);
    // The guest calls the functions first. The code is not its memory.
    assert_eq!(run_in(&mut e, guest, "var t = list.classes() + list.many(); t = 0; t"), "0");
    e.gc();
    let after = e.vm().heap_parts();
    assert!(after.code > start.code && after.waiting_count < start.waiting_count);
    let grown = e.vm().guest_heap_bytes() as i64 - guest_start as i64;
    assert!(grown < 4096 && after.code - start.code > 2048, "{grown}");
    // The other realm uses that code.
    assert_eq!(run_in(&mut e, 0, "list.classes(); list.many(); 0"), "0");
    e.gc();
    let last = e.vm().heap_parts();
    assert_eq!((last.code, last.function_count, last.waiting_count), (after.code, after.function_count, after.waiting_count));
    // The code has an upper limit: the code of all functions of the text.
    e.vm().compile_shared_code().unwrap();
    let full = e.vm().heap_parts();
    e.vm().compile_shared_code().unwrap();
    assert_eq!(full.code, e.vm().heap_parts().code);
}

#[test]
fn the_position_of_an_error_is_the_position_in_the_full_text() {
    let mut lines = Vec::new();
    for shared in [false, true] {
        let mut e = Engine::new();
        let f = if shared { e.vm().eval_shared_trusted_script(LATER) } else { e.vm().eval_trusted_script(LATER, "") };
        e.vm().call(f.map_err(|_| "").unwrap(), Value::UNDEFINED, &[]).map_err(|_| "").unwrap();
        assert_eq!(e.eval_script("try { list.line() } catch (e) { e.name }").unwrap(), "TypeError");
        if shared {
            e.vm().compile_shared_code().unwrap();
        }
        let global = e.vm().realm_global(0).unwrap();
        let mut f = Value::obj(global);
        for name in ["list", "line"] {
            let (key, o) = (e.vm().key(name), f.as_obj().unwrap());
            f = e.vm().get(o, key, Value::UNDEFINED).map_err(|_| "").unwrap();
        }
        let gloria_js::ObjectKind::Closure(c) = &e.vm().heap.obj(f.as_obj().unwrap()).kind else { panic!("a closure") };
        let inner = c.proto.protos[0].clone();
        let inner = inner.later.as_ref().and_then(|l| l.code()).cloned().unwrap_or(inner);
        lines.push((0..inner.code.len()).map(|i| inner.line_col(i as u32)).collect::<Vec<_>>());
    }
    assert_eq!(lines[0], lines[1]);
    assert!(lines[0].iter().any(|l| l.0 > 40), "{:?}", lines[0]);
}

/// The first call at the limit of the stack gives the error that each call gives there, and a later call works.
#[test]
fn the_first_call_with_a_low_stack_is_a_range_error() {
    let mut e = Engine::new();
    let f = e.vm().eval_shared_trusted_script(LATER).map_err(|_| "the script failed").unwrap();
    e.vm().call(f, Value::UNDEFINED, &[]).map_err(|_| "the call failed").unwrap();
    // `sort` calls the function through native code, so each level uses the stack of the thread.
    let script = "var names = new Set(); function deep() { try { [1, 2].sort(() => { deep(); return 0; }); } catch (e) { names.add(e.name); } try { list.classes(); } catch (e) { names.add(e.name); } } deep(); [...names].join()";
    assert_eq!(e.eval_script(script).unwrap(), "RangeError");
    let same = results(false, false);
    assert!(e.eval_script("list.classes()").unwrap().starts_with(&same[8][..30]));
}

/// The parser does not read the bodies of the inner functions of a shared text at its load
/// (docs/js-engine-design.md, section 2c, "The bodies of inner functions").
#[test]
fn the_parser_skips_the_inner_bodies_of_a_shared_text() {
    assert!(gloria_js::parser::check_skipped_bodies(LATER).unwrap() > 30);
    // A syntax error in a skipped body: the full parse of the check finds it.
    let bad = "(function () { 'use strict'; globalThis.bad = () => { return 'a long text before the error' +; }; })";
    assert!(gloria_js::parser::check_skipped_bodies(bad).is_err());
    let mut e = Engine::new();
    let f = e.vm().eval_shared_trusted_script(bad).map_err(|_| "the load failed").unwrap();
    e.vm().call(f, Value::UNDEFINED, &[]).map_err(|_| "the call failed").unwrap();
    assert!(e.eval_script("bad()").is_err());
}

/// A skipped body with a direct `eval`: the function compiles at once, from a second parse.
#[test]
fn a_skipped_body_with_a_direct_eval_compiles_at_once() {
    let text = "(function () { 'use strict'; const outer = 'the variable of the outer function';
        globalThis.read = () => { const inner = 'the variable of the inner function'; return eval('inner + outer'); };
        globalThis.other = () => { return 'a function after the function with the eval'; }; })";
    assert!(gloria_js::parser::check_skipped_bodies(text).unwrap() >= 2);
    let mut e = Engine::new();
    let f = e.vm().eval_shared_trusted_script(text).map_err(|_| "the load failed").unwrap();
    e.vm().call(f, Value::UNDEFINED, &[]).map_err(|_| "the call failed").unwrap();
    assert_eq!(e.eval_script("read() + other()").unwrap(), "the variable of the inner functionthe variable of the outer functiona function after the function with the eval");
}

/// The engines of a thread compile a static text of the host one time (docs/js-engine-design.md, section 2c, "One
/// compilation for each thread"). The next engine copies the code into its heap.
#[test]
fn the_next_engine_of_the_thread_copies_the_code() {
    let first = results(true, false);
    // The other engine has other numbers for the names: it interns names in another order.
    let mut e = Engine::new();
    assert_eq!(e.eval_script("var aNameThatOnlyThisEngineHas = 1; [].concat.name").unwrap(), "concat");
    assert!(e.vm().compare_thread_code(LATER).unwrap() > 30);
    // The copy gives the results of the first engine, also when the functions compile at their first call.
    assert_eq!(results(true, false), first);
    assert_eq!(results(true, true), first);
    // A text that no engine of the thread compiled has no copy.
    let other = std::thread::spawn(|| Engine::new().vm().compare_thread_code(LATER)).join().unwrap();
    assert!(other.is_err());
}
