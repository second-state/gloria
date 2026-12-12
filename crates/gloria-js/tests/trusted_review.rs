//! Attack tests of an independent review of trusted code and guarded objects
//! (docs/js-engine-design.md, section 2c).

use gloria_js::Engine;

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
