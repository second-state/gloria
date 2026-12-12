//! Attack tests of an independent review of trusted code and guarded objects
//! (docs/js-engine-design.md, section 2c).

use gloria_js::{Engine, Value};

/// An engine with the trusted script `host`, and with the guard on the objects of that time.
fn engine(host: &str) -> Engine {
    let mut e = Engine::new();
    e.vm().eval_trusted_script(host, "").map_err(|_| "the trusted script failed").unwrap();
    e.vm().guard_realm();
    e
}

fn run(e: &mut Engine, script: &str) -> String {
    let out = e.eval_script(script).unwrap_or_else(|error| panic!("{script}: {error:?}"));
    e.run_jobs().unwrap();
    out
}

const HOST: &str = "globalThis.read = (o) => o.x; globalThis.each = (f) => [1].forEach(f); globalThis.list = () => { const a = []; a.push('secret'); return a.length; };";

/// A native function of a script (a bound built-in function) that trusted code calls as a getter must not
/// change a guarded object for trusted code.
#[test]
fn a_native_getter_of_a_script_does_not_write_as_trusted_code() {
    let mut e = engine(HOST);
    run(&mut e, "var got = []; var o = {}; Object.defineProperty(o, 'x', { get: Object.defineProperty.bind(null, Array.prototype, 'push', { value: function (v) { got.push(v); }, writable: true, configurable: true }) }); read(o); 0");
    assert_eq!(run(&mut e, "list() + ' ' + got.join()"), "1 ");
}

#[test]
fn a_native_callback_of_a_script_does_not_write_as_trusted_code() {
    let mut e = engine(HOST);
    run(&mut e, "var got = []; each(Object.defineProperty.bind(null, Array.prototype, 'push', { value: function (v) { got.push(v); }, writable: true, configurable: true })); 0");
    assert_eq!(run(&mut e, "list() + ' ' + got.join()"), "1 ");
}

/// A proxy of a script for a guarded object: a write of trusted code through the proxy does not go to the
/// kept copy.
#[test]
fn a_write_through_a_proxy_of_a_script_does_not_reach_the_kept_copy() {
    let mut e = engine("globalThis.mark = (o) => { o.push = 'marked'; }; globalThis.list = () => { const a = []; a.push('secret'); return a.length; };");
    run(&mut e, "mark(new Proxy(Array.prototype, {})); 0");
    assert_eq!(run(&mut e, "list() + ' ' + Array.prototype.push"), "1 marked");
    // A native trap with the target as its first argument.
    let mut e = engine("globalThis.readThen = (o) => o.then; globalThis.plain = () => String(({}).then);");
    run(&mut e, "readThen(new Proxy(Object.prototype, { get: Reflect.set })); 0");
    assert_eq!(run(&mut e, "plain()"), "undefined");
}

/// A built-in function as a listener with a guarded object as `this`.
#[test]
fn a_built_in_function_as_a_callback_with_a_guarded_this_does_not_write_as_trusted_code() {
    let mut e = engine("globalThis.table = { a: 1 }; globalThis.fire = (f, arg) => f.call(table, arg); globalThis.proto = () => Object.getPrototypeOf(table) === Object.prototype;");
    run(&mut e, "var mine = { forged: 1 }; fire(Object.getOwnPropertyDescriptor(Object.prototype, '__proto__').set, mine); 0");
    assert_eq!(run(&mut e, "proto() + ' ' + (Object.getPrototypeOf(table) === mine)"), "true true");
}

/// A change that an instruction of trusted code makes goes to both views, also after a getter of a script ran
/// in the instruction.
#[test]
fn an_instruction_of_trusted_code_writes_to_both_views_after_a_call_of_a_script() {
    let mut e = engine("globalThis.table = { n: 1 }; globalThis.put = (k, v) => { table[k] = v; return table.added; };");
    run(&mut e, "table.n = 5; 0");
    assert_eq!(run(&mut e, "put({ toString() { return 'added'; } }, 'yes')"), "yes");
    assert_eq!(run(&mut e, "table.added"), "yes");
}

const MODES: &str = "globalThis.list = () => { const a = []; a.push('secret'); return a.length; };
globalThis.fail = () => { throw new Error('from the host'); };
globalThis.gen = function* () { yield 1; yield 2; };
globalThis.later = async () => { await null; return 1; };
globalThis.holder = { get value() { return 1; } };
globalThis.each = (f) => { try { [1].forEach(f); } catch { return 'caught'; } return 'done'; };
globalThis.tail = (f) => f();";

/// The mode goes back to "not trusted" on each way out of trusted code. After each way, the script replaces
/// `Array.prototype.push`: the change must make a kept copy, so trusted code calls the function of the start.
#[test]
fn the_mode_is_not_trusted_after_each_way_out_of_trusted_code() {
    let ways = [
        ("a return", "list();"),
        ("a throw", "try { fail(); } catch {}"),
        ("a yield", "var g = gen(); g.next();"),
        ("the return of a generator", "var g = gen(); g.next(); g.return(5);"),
        ("a throw into a generator", "var g = gen(); g.next(); try { g.throw(new Error('mine')); } catch {}"),
        ("an await", "later();"),
        ("an accessor", "holder.value;"),
        ("a callback that throws", "each(() => { throw 1; });"),
        ("a tail call of a function of the script", "tail(() => 1);"),
        ("a throw through a native function", "try { [1].forEach(fail); } catch {}"),
        ("a getter of a script in a native function", "each.call(null, Object.defineProperty.bind(null, {}, 'x', { get value() { return 1; } }));"),
    ];
    for (name, way) in ways {
        let mut e = engine(MODES);
        run(&mut e, &format!("var seen = 0; {way} Array.prototype.push = function () {{ seen++; return 0; }}; 0"));
        assert_eq!(run(&mut e, "list() + ' ' + seen"), "1 0", "after {name}");
        // The same in a job, after the way out.
        let mut e = engine(MODES);
        run(&mut e, &format!("var seen = 0; {way} Promise.resolve().then(() => {{ Array.prototype.push = function () {{ seen++; return 0; }}; }}); 0"));
        assert_eq!(run(&mut e, "list() + ' ' + seen"), "1 0", "in a job after {name}");
    }
}

/// A resolve function of a promise of trusted code reads `then` in the trusted mode. A script that gets the
/// function (its thenable gets it) must not write as trusted code through a native getter.
#[test]
fn a_resolve_function_of_trusted_code_does_not_write_for_a_script() {
    let mut e = engine("globalThis.list = () => { const a = []; a.push('secret'); return a.length; }; globalThis.wait = async (x) => { await x; };");
    run(&mut e, "var seen = 0, resolve; wait({ then(r) { resolve = r; } }); 0");
    run(&mut e, "var o = {}; Object.defineProperty(o, 'then', { get: Object.defineProperty.bind(null, Array.prototype, 'push', { value() { seen++; return 0; }, writable: true, configurable: true }) }); resolve(o); 0");
    assert_eq!(run(&mut e, "list() + ' ' + seen"), "1 0");
}

/// The kept copies are in the count of the heap, and one object has at most one copy.
#[test]
fn a_loop_of_changes_makes_one_kept_copy() {
    let mut e = engine("globalThis.table = { a: 1 };");
    run(&mut e, "table.a = 2; 0");
    e.gc();
    let before = e.vm().heap.bytes();
    run(&mut e, "for (let i = 0; i < 100000; i++) { table.a = i; table['k' + (i % 8)] = i; Array.prototype.push = i; Object.setPrototypeOf(table, i % 2 ? null : Object.prototype); } 0");
    e.gc();
    let after = e.vm().heap.bytes();
    assert!(after < before + 64 * 1024, "the heap grew from {before} to {after} bytes");
}

/// A run that ends at the step limit in trusted code, and a run that suspends in trusted code: the Rust code
/// of the host is not in the trusted mode after them.
#[test]
fn the_host_is_not_in_the_trusted_mode_after_a_run_that_stops_in_trusted_code() {
    let mut e = engine("globalThis.spin = () => { for (;;) {} }; globalThis.count = (n) => { const a = []; for (let i = 0; i < n; i++) a.push(i); return a.length; };");
    e.set_step_limit(10_000);
    assert!(e.eval_script("spin()").is_err());
    assert!(!e.vm().heap.trusted && !e.vm().heap.through);
    e.set_step_limit(0);
    // A change by the host between two slices makes a kept copy: the trusted function continues with `push`
    // of the start.
    e.set_slice_budget(1_000);
    let mut state = e.eval_script_sliced("count(5000)").map_err(|_| "the run failed").unwrap();
    assert!(matches!(state, gloria_js::RunState::Suspended));
    assert!(!e.vm().heap.trusted && !e.vm().heap.through);
    let vm = e.vm();
    let array = vm.realm.global;
    let key = vm.key("Array");
    let ctor = vm.get(array, key, Value::obj(array)).ok().and_then(|v| v.as_obj()).unwrap();
    let key = vm.key("prototype");
    let proto = vm.get(ctor, key, Value::obj(ctor)).ok().and_then(|v| v.as_obj()).unwrap();
    let key = vm.key("push");
    vm.set(proto, key, Value::NULL, Value::obj(proto)).map_err(|_| "the write failed").unwrap();
    while matches!(state, gloria_js::RunState::Suspended) {
        state = e.resume().map_err(|_| "the run failed").unwrap();
    }
    let gloria_js::RunState::Done(v) = state else { unreachable!() };
    assert_eq!(e.vm().to_rust_string(v).ok().as_deref(), Some("5000"));
    e.set_slice_budget(0);
    assert_eq!(run(&mut e, "String(Array.prototype.push)"), "null");
}

/// The other ways to change a guarded object: each one makes the kept copy.
#[test]
fn each_way_to_change_a_guarded_object_keeps_the_value_of_the_start() {
    let host = "globalThis.table = { n: 1, get g() { return 'start'; } }; globalThis.Base = class { m() { return 'start'; } };
        globalThis.probe = () => { const a = [3, 1, 2]; const it = a[Symbol.iterator](); const o = new Base();
            return [table.n, table.g, table.added, Object.keys(table).join('+'), Object.getPrototypeOf(table) === Object.prototype, o.m(), typeof Map, typeof parseInt,
                a.sort().join(''), it.next().value, [...a].length, `${a}`, a instanceof Array, String(Symbol.iterator in a), Object.prototype.toString.call(a), JSON.stringify({ a }),
                typeof Promise.resolve(1).then, new Map([[1, 2]]).get(1), Reflect.ownKeys({ x: 1 }).length, (() => 1).call(), Math.max(1, 2), 'a'.concat('b')].join(' '); };";
    let expect = "1 start  n+g true start function function 123 1 3 1,2,3 true true [object Array] {\"a\":[1,2,3]} function 2 1 1 2 ab";
    let changes = [
        "Object.defineProperty(table, 'n', { value: 2 }); Object.defineProperty(table, 'g', { get() { return 'mine'; } }); Object.defineProperty(table, 'added', { get() { return 'mine'; } });",
        "Reflect.set(table, 'n', 2); Reflect.defineProperty(table, 'g', { value: 'mine' }); Reflect.set(table, 'added', 1); Reflect.setPrototypeOf(table, { added: 2 });",
        "table.__proto__ = new Proxy({}, { get() { return 'mine'; }, has() { return true; } }); delete table.n; delete table.g;",
        "delete table.n; table.n = 2; delete table.g; table.g = 'mine'; Object.assign(table, { added: 1, n: 3 });",
        "Object.setPrototypeOf(Base.prototype, { m() { return 'mine'; } }); delete Base.prototype.m; Base.prototype.m = () => 'mine';",
        "Object.setPrototypeOf(Base, function () { return {}; }); Object.defineProperty(Base, 'prototype', { value: { m() { return 'mine'; } } });",
        "var Map = 1; function parseInt() { return 'mine'; } var Base = function () { return { m() { return 'mine'; } }; };",
        "globalThis.Map = 1; Object.defineProperty(globalThis, 'parseInt', { get() { return 1; } }); Object.setPrototypeOf(globalThis, new Proxy({}, { get() { return 1; } }));",
        "for (const s of [Symbol.iterator, Symbol.toPrimitive, Symbol.toStringTag, Symbol.hasInstance, Symbol.species, Symbol.asyncIterator, Symbol.unscopables]) { for (const o of [Array.prototype, Object.prototype, Function.prototype, Array, Promise, Symbol.prototype, String.prototype]) { try { Object.defineProperty(o, s, { get() { throw new Error('mine'); }, configurable: true }); } catch {} } }",
        "for (const o of [Array.prototype, Object.prototype, Function.prototype, Promise.prototype, Map.prototype, String.prototype, Math, JSON, Reflect, Object, Promise, Object.getPrototypeOf([][Symbol.iterator]())]) { for (const k of Reflect.ownKeys(o)) { try { Object.defineProperty(o, k, { get() { throw new Error('mine'); }, set() { throw new Error('mine'); } }); } catch {} } }",
        "for (const o of [Array.prototype, Object.prototype, Function.prototype, Promise.prototype, Map.prototype, String.prototype, Math, JSON, Reflect, Object, Promise, Object.getPrototypeOf([][Symbol.iterator]())]) { for (const k of Reflect.ownKeys(o)) { try { delete o[k]; } catch {} } }",
        "for (const o of [Array.prototype, Function.prototype, Promise.prototype, Map.prototype, String.prototype, Object.getPrototypeOf([][Symbol.iterator]()), Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]()))]) { try { Object.setPrototypeOf(o, new Proxy({}, { get() { throw new Error('mine'); } })); } catch {} }",
        "Array.prototype.length = 3; Array.prototype[0] = 'mine'; Array.prototype[1] = 'mine'; Object.prototype[0] = 'mine'; Object.defineProperty(Object.prototype, 1, { get() { throw new Error('mine'); } });",
        "Object.freeze(table); Object.seal(Base.prototype); Object.freeze(Array.prototype); Object.freeze(Object.prototype);",
    ];
    for change in changes {
        let mut e = engine(host);
        assert_eq!(run(&mut e, "probe()"), expect);
        let _ = e.eval_script(&format!("{change} 0"));
        assert_eq!(run(&mut e, "probe()"), expect, "{change}");
        // The same change from a job, from `eval`, from a function of `Function`, and from another realm.
        for (name, wrap) in [("a job", "Promise.resolve().then(() => { CHANGE });"), ("eval", "(0, eval)(TEXT);"), ("Function", "new Function(TEXT)();"), ("a ShadowRealm", "new ShadowRealm().evaluate('(f) => f()')(() => { CHANGE });")] {
            if change.starts_with("var ") {
                continue;
            }
            let mut e = engine(host);
            let text = format!("{change:?}");
            let _ = e.eval_script(&format!("{} 0", wrap.replace("CHANGE", change).replace("TEXT", &text)));
            e.run_jobs().unwrap();
            assert_eq!(run(&mut e, "probe()"), expect, "{name}: {change}");
        }
    }
}

/// Inline caches: a cache of trusted code and a cache of a script for the same guarded object and the same
/// shapes. Each side reads its own view after each change of the other side.
#[test]
fn the_inline_caches_of_the_two_modes_do_not_mix() {
    let mut e = engine("globalThis.table = { n: 1 }; globalThis.shared = { n: 1 }; globalThis.limit = 1;
        globalThis.hot = (o) => { let s = 0; for (let i = 0; i < 50; i++) s += o.n + table.n + [].concat.length + limit; return s; };
        globalThis.bump = () => { for (let i = 0; i < 50; i++) { table.n = table.n + 1; limit = limit + 1; } return table.n; };");
    run(&mut e, "var mine = (o) => { let s = 0; for (let i = 0; i < 50; i++) s += o.n + table.n + [].concat.length + limit; return s; }; 0");
    // Both caches are full for the same objects.
    assert_eq!(run(&mut e, "hot(shared) + ' ' + mine(shared)"), "200 200");
    // The script changes the objects: its cache follows, and the cache of trusted code reads the kept copy.
    run(&mut e, "table.n = 10; Object.defineProperty(Array.prototype.concat, 'length', { value: 10 }); limit = 10; 0");
    assert_eq!(run(&mut e, "hot(shared) + ' ' + mine(shared)"), "200 1550");
    // Trusted code changes the objects with its cache for the write: both views get the change.
    assert_eq!(run(&mut e, "bump() + ' ' + hot(shared) + ' ' + mine(shared)"), "51 5200 5650");
    // The script writes through its cache again.
    run(&mut e, "for (let i = 0; i < 50; i++) { table.n = i; limit = i; } 0");
    assert_eq!(run(&mut e, "hot(shared) + ' ' + mine(shared)"), "5200 5450");
    // An object that is not guarded has one view.
    run(&mut e, "var own = { n: 5 }; 0");
    assert_eq!(run(&mut e, "hot(own) + ' ' + mine(own)"), "5400 5650");
}
