//! Trusted code and guarded objects (docs/js-engine-design.md, section 2c): the code of a host does not see what
//! a script changes in the objects that existed before the script.

use gloria_js::{Engine, Value, Vm};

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

#[test]
fn trusted_code_calls_the_method_of_the_start() {
    let mut e = engine("globalThis.list = (...a) => { const out = []; for (const x of a) out.push(x * 2); return out.map((x) => x + 1).join(); };");
    assert_eq!(run(&mut e, "list(1, 2)"), "3,5");
    run(&mut e, "var seen = 0; Array.prototype.push = function () { seen++; }; Array.prototype.map = function () { seen++; return this; }; Array.prototype.join = () => { seen++; return 'mine'; }; Array.prototype[Symbol.iterator] = function* () { seen++; yield 9; }; 0");
    assert_eq!(run(&mut e, "list(1, 2)"), "3,5");
    assert_eq!(run(&mut e, "seen"), "0");
    // The script sees its functions.
    assert_eq!(run(&mut e, "[1].join() + [...[1]][0] + seen"), "mine92");
}

#[test]
fn trusted_code_sees_no_accessor_that_a_script_added() {
    let mut e = engine("globalThis.read = (o) => { const r = {}; return String(r.secret) + String(o.own) + String([, 1][0]); };");
    run(&mut e, "var seen = 0; Object.defineProperty(Object.prototype, 'secret', { get() { seen++; return 'got'; }, configurable: true }); Object.prototype[0] = 'zero'; Array.prototype[0] = 'zero'; 0");
    assert_eq!(run(&mut e, "read({ own: 5 })"), "undefined5undefined");
    assert_eq!(run(&mut e, "seen + ({}).secret + [, 1][0]"), "0gotzero");
}

#[test]
fn a_removed_or_replaced_property_stays_for_trusted_code() {
    let mut e = engine("globalThis.keys = () => Object.keys({ a: 1 }).length + ' ' + typeof Reflect.ownKeys + ' ' + Object.getPrototypeOf(Map.prototype === undefined ? null : new Map()).constructor.name + ' ' + JSON.stringify([1]);");
    run(&mut e, "delete Object.keys; delete Reflect.ownKeys; Object.setPrototypeOf(Map.prototype, null); Map.prototype.constructor = function Mine() {}; JSON.stringify = () => 'mine'; 0");
    assert_eq!(run(&mut e, "keys()"), "1 function Map [1]");
    assert_eq!(run(&mut e, "typeof Object.keys + typeof Reflect.ownKeys + JSON.stringify(0)"), "undefinedundefinedmine");
}

#[test]
fn a_global_name_of_a_script_does_not_hide_the_global_of_trusted_code() {
    let mut e = engine("globalThis.internal = { n: 1 }; globalThis.make = () => new Map([[1, internal.n]]).get(1) + typeof Promise.resolve;");
    run(&mut e, "globalThis.Map = function () { throw new Error('mine'); }; globalThis.internal = { n: 'forged' }; 0");
    run(&mut e, "let Promise = { resolve: 5 }; 0");
    assert_eq!(run(&mut e, "make()"), "1function");
    assert_eq!(run(&mut e, "typeof Promise.resolve + internal.n"), "numberforged");
}

#[test]
fn a_change_by_trusted_code_shows_in_both_views() {
    let mut e = engine("globalThis.table = { n: 1 }; globalThis.bump = () => { table.n++; table.added = 'yes'; return table.n; };");
    run(&mut e, "table.n = 100; table.mine = 1; 0");
    // Trusted code reads the value of the start, and it writes to the object and to the kept copy.
    assert_eq!(run(&mut e, "bump()"), "2");
    assert_eq!(run(&mut e, "table.n + ' ' + table.added + ' ' + table.mine"), "2 yes 1");
    assert_eq!(run(&mut e, "bump()"), "3");
}

#[test]
fn text_that_trusted_code_evaluates_is_not_trusted() {
    let mut e = engine("globalThis.viaEval = (text) => (0, eval)(text); globalThis.viaFunction = (text) => new Function(text)();");
    run(&mut e, "Array.prototype.join = () => 'mine'; 0");
    assert_eq!(run(&mut e, "viaEval('[1, 2].join()')"), "mine");
    assert_eq!(run(&mut e, "viaFunction('return [1, 2].join()')"), "mine");
}

#[test]
fn a_callback_of_a_script_runs_as_code_that_is_not_trusted() {
    let mut e = engine("globalThis.each = (f) => [1, 2].map((x) => f(x)).join('+');");
    run(&mut e, "Array.prototype.join = function () { return 'mine'; }; 0");
    // The callback sees the change. The trusted function after it does not.
    assert_eq!(run(&mut e, "each((x) => [x].join())"), "mine+mine");
}

#[test]
fn a_promise_of_trusted_code_does_not_read_then_of_a_script() {
    let mut e = engine("globalThis.later = () => new Promise((resolve) => resolve({ value: 1 })); globalThis.chain = async () => { const r = await later(); return { value: r.value + 1 }; };");
    run(&mut e, "var seen = 0, got = 0; Object.defineProperty(Object.prototype, 'then', { get() { seen++; }, configurable: true }); Promise.prototype.then = function () { seen++; }; 0");
    run(&mut e, "0");
    // `await` is syntax: it does not call the changed `then`.
    run(&mut e, "(async () => { got = (await chain()).value; })(); 0");
    assert_eq!(run(&mut e, "got"), "2");
    // The promises of the trusted code read no `then` of the script.
    assert_eq!(run(&mut e, "seen"), "0");
    // A promise of the script reads `then` of its result, as the standard says.
    assert_eq!(run(&mut e, "new Promise((resolve) => resolve({})); seen"), "1");
}

fn boundary(vm: &mut Vm) {
    vm.eval_trusted_script("order.push('hook')", "").map_err(|_| "the hook failed").unwrap();
}

fn ask(vm: &mut Vm, _: Value, _: &[Value]) -> Result<Value, Value> {
    vm.request_boundary();
    Ok(Value::UNDEFINED)
}

#[test]
fn the_boundary_hook_runs_when_control_goes_back_to_the_script() {
    let mut e = Engine::new();
    let f = e.vm().make_native("ask", 0, ask, false);
    let vm = e.vm();
    let (key, global) = (vm.key("ask"), vm.realm.global);
    vm.set(global, key, Value::obj(f), Value::obj(global)).map_err(|_| "failed").unwrap();
    e.vm().eval_trusted_script("globalThis.order = []; globalThis.work = () => { order.push('in'); ask(); order.push('still in'); };", "").map_err(|_| "failed").unwrap();
    e.vm().eval_trusted_script("globalThis.box = { set v(x) { order.push('set'); ask(); order.push('still set'); }, get v() { ask(); return 1; } };", "").map_err(|_| "failed").unwrap();
    e.vm().guard_realm();
    e.vm().set_boundary_hook(Some(boundary));
    // The hook does not run in the trusted function. It runs before the next instruction of the script.
    assert_eq!(run(&mut e, "work(); order.push('script'); order.join()"), "in,still in,hook,script");
    // A direct call from the script: the hook runs after the native function.
    assert_eq!(run(&mut e, "order.length = 0; ask(); order.push('script'); order.join()"), "hook,script");
    // A setter and a getter of trusted code: the hook runs when the instruction of the script continues.
    assert_eq!(run(&mut e, "order.length = 0; box.v = 1; order.push('script'); order.join()"), "set,still set,hook,script");
    assert_eq!(run(&mut e, "order.length = 0; const x = box.v; order.push('script ' + x); order.join()"), "hook,script 1");
}

/// ToString of the first argument, then a read of the member `m` of the second argument, in the view of the scripts.
fn convert(vm: &mut Vm, _: Value, args: &[Value]) -> Result<Value, Value> {
    let (a, b) = (args.first().copied().unwrap_or(Value::UNDEFINED), args.get(1).copied().unwrap_or(Value::UNDEFINED));
    vm.in_script_view(|vm| {
        let text = vm.to_rust_string(a)?;
        let key = vm.key("m");
        let m = match b.as_obj() {
            Some(o) => vm.get(o, key, b)?,
            None => Value::UNDEFINED,
        };
        let m = vm.to_rust_string(m)?;
        Ok(vm.str(&format!("{text} {m}")))
    })
}

#[test]
fn a_conversion_in_the_view_of_the_scripts_sees_what_a_script_changed() {
    let mut e = Engine::new();
    let f = e.vm().make_native("convert", 2, convert, false);
    let vm = e.vm();
    let (key, global) = (vm.key("convert"), vm.realm.global);
    vm.set(global, key, Value::obj(f), Value::obj(global)).map_err(|_| "failed").unwrap();
    e.vm().eval_trusted_script("globalThis.both = (a, b) => convert(a, b) + ' ' + String(a) + ' ' + String(({}).m);", "").map_err(|_| "failed").unwrap();
    e.vm().guard_realm();
    assert_eq!(run(&mut e, "both({}, {})"), "[object Object] undefined [object Object] undefined");
    // The conversion sees the changes. The trusted code after it does not. A callback in the middle of the
    // conversion (the first `toString`) does not end the view of the scripts for the read after it.
    run(&mut e, "Object.prototype.toString = function () { return 'mine'; }; Object.prototype.m = 'added'; 0");
    assert_eq!(run(&mut e, "both({}, {})"), "mine added [object Object] undefined");
    // A trusted function that a callback of the conversion calls runs in the trusted mode.
    // The inner call gives "1 undefined 1 undefined": its trusted read of `m` does not see the member.
    assert_eq!(run(&mut e, "both({ toString() { return both(1, 2); } }, {})"), "1 undefined 1 undefined added 1 undefined 1 undefined undefined");
}

/// Trusted code has no proper tail calls: its frame stays in the stack, so the host sees which function of it
/// made a call. A strict script of a page has proper tail calls.
#[test]
fn trusted_code_keeps_its_frame_at_a_tail_call() {
    let mut e = engine("'use strict'; globalThis.callIt = function callIt(f) { return f(); };");
    let stack = run(&mut e, "callIt(function probe() { return new Error().stack; })");
    assert!(stack.contains("at callIt"), "{stack}");
    let stack = run(&mut e, "(function () { 'use strict'; function mine(f) { return f(); } return mine(function probe() { return new Error().stack; }); })()");
    assert!(stack.contains("at probe") && !stack.contains("at mine"), "{stack}");
}
