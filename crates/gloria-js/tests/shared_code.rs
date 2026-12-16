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
    let second = realm(&mut e, true);
    e.gc();
    let two = e.vm().guest_heap_bytes();
    // The realms have the same objects, so the second one adds what the first one has. The names of the
    // built-in objects exist before the two.
    let more = two - one;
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
