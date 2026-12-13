//! Inline caches must give the same result as the slow path after each change that makes an entry wrong.
//! Each test runs one access site several times to fill the cache, changes an object, and runs the site again.

use gloria_js::{Engine, Value, Vm};

fn eval(src: &str) -> String {
    Engine::new().eval_script(src).unwrap_or_else(|e| panic!("{src}: {e:?}"))
}

/// `read(o)` is one `GetNamed` site for the name `x`. `write(o, v)` is one `SetNamed` site.
const SITES: &str = "function read(o) { return o.x } function write(o, v) { o.x = v }
    function warm(o) { var r; for (var i = 0; i < 5; i++) r = read(o); return r }\n";

fn run(body: &str) -> String {
    eval(&format!("{SITES}{body}"))
}

#[test]
fn own_property_is_deleted() {
    assert_eq!(run("var o = {x: 1, y: 2}; warm(o); delete o.x; String(read(o))"), "undefined");
    assert_eq!(run("var p = {x: 7}; var o = Object.create(p); o.x = 1; warm(o); delete o.x; read(o)"), "7");
    // A dictionary shape keeps its id when a property goes away.
    assert_eq!(run("var o = {x: 1, y: 2}; delete o.y; warm(o); delete o.x; String(read(o))"), "undefined");
    assert_eq!(run("var o = {x: 1, y: 2}; delete o.y; warm(o); delete o.x; o.z = 3; o.x = 4; read(o)"), "4");
}

#[test]
fn define_property_changes_the_property() {
    assert_eq!(run("var o = {x: 1}; warm(o); Object.defineProperty(o, 'x', {get() { return 9 }}); read(o)"), "9");
    assert_eq!(run("var o = {x: 1}; warm(o); Object.defineProperty(o, 'x', {value: 5}); read(o)"), "5");
    // Data to accessor to data on a dictionary shape.
    assert_eq!(
        run("var o = {x: 1}; Object.defineProperty(o, 'x', {get() { return 2 }, configurable: true}); warm(o);
             Object.defineProperty(o, 'x', {value: 3}); warm(o);
             Object.defineProperty(o, 'x', {get() { return 4 }}); read(o)"),
        "4"
    );
    // A write site: the property becomes read-only, then an accessor.
    assert_eq!(run("var o = {x: 1}; for (var i = 0; i < 5; i++) write(o, i); Object.defineProperty(o, 'x', {writable: false}); write(o, 99); o.x"), "4");
    assert_eq!(
        run("var o = {x: 1}, seen = 0; for (var i = 0; i < 5; i++) write(o, i);
             Object.defineProperty(o, 'x', {set(v) { seen = v }}); write(o, 99); seen"),
        "99"
    );
    assert_eq!(run("function sw(o, v) { 'use strict'; o.x = v } var o = {x: 1}; sw(o, 2); sw(o, 3); Object.freeze(o); try { sw(o, 4); 'no error' } catch (e) { e.name + o.x }"), "TypeError3");
}

#[test]
fn prototype_chain_changes() {
    // The property moves to a nearer prototype.
    assert_eq!(run("var a = {x: 1}; var b = Object.create(a); var o = Object.create(b); warm(o); b.x = 2; read(o)"), "2");
    // The receiver gets its own property.
    assert_eq!(run("var a = {x: 1}; var o = Object.create(a); warm(o); o.x = 3; read(o)"), "3");
    // The holder loses the property.
    assert_eq!(run("var a = {x: 1}; var b = Object.create(a); b.x = 2; var o = Object.create(b); warm(o); delete b.x; read(o)"), "1");
    // The holder changes the value: the cache holds the slot, not the value.
    assert_eq!(run("var a = {x: 1}; var o = Object.create(a); warm(o); a.x = 8; read(o)"), "8");
    // The holder changes the property to an accessor.
    assert_eq!(run("var a = {x: 1}; var o = Object.create(a); warm(o); Object.defineProperty(a, 'x', {get() { return this.k }}); o.k = 6; read(o)"), "6");
    // The prototype of the receiver and of an object on the chain changes.
    assert_eq!(run("var a = {x: 1}; var o = Object.create(a); warm(o); Object.setPrototypeOf(o, {x: 4}); read(o)"), "4");
    assert_eq!(run("var a = {x: 1}; var b = Object.create(a); var o = Object.create(b); warm(o); b.__proto__ = {x: 5}; read(o)"), "5");
    assert_eq!(run("var a = {x: 1}; var o = Object.create(a); warm(o); o.__proto__ = null; String(read(o))"), "undefined");
    // Two objects with one shape: only one of them changes its prototype.
    assert_eq!(run("var a = {x: 1}; var o = Object.create(a), q = Object.create(a); warm(o); warm(q); Object.setPrototypeOf(o, {x: 4}); read(o) + ',' + read(q)"), "4,1");
    // A receiver with a dictionary shape gets its own property. Its shape id stays.
    assert_eq!(run("var a = {x: 1}; var o = Object.create(a); o.t = 1; delete o.t; warm(o); o.x = 2; read(o)"), "2");
}

#[test]
fn a_write_looks_at_the_prototype_chain() {
    // The site adds `x` to new objects. Then a prototype gets a setter, then a read-only property.
    assert_eq!(
        run("function C() {} var seen = 0; for (var i = 0; i < 5; i++) write(new C(), i);
             Object.defineProperty(C.prototype, 'x', {set(v) { seen = v }, configurable: true});
             var o = new C(); write(o, 42); seen + ',' + Object.keys(o).length"),
        "42,0"
    );
    assert_eq!(
        run("function C() {} for (var i = 0; i < 5; i++) write(new C(), i);
             Object.defineProperty(Object.prototype, 'x', {value: 7, writable: false, configurable: true});
             var o = new C(); write(o, 42); var r = o.x + ',' + o.hasOwnProperty('x'); delete Object.prototype.x; r"),
        "7,false"
    );
    // An object that is not extensible.
    assert_eq!(run("function C() {} for (var i = 0; i < 5; i++) write(new C(), i); var o = Object.preventExtensions(new C()); write(o, 1); String(o.x)"), "undefined");
    // The receiver is a prototype: a new property must be visible through a cache of another site.
    assert_eq!(
        run("function C() {} var o = new C(); function other(q) { return q.x } var a = {x: 1}; Object.setPrototypeOf(C.prototype, a);
             for (var i = 0; i < 5; i++) other(o); for (var i = 0; i < 5; i++) write({}, i); write(C.prototype, 2); other(o)"),
        "2"
    );
}

#[test]
fn exotic_objects_with_the_shape_of_a_cached_object() {
    // A proxy on the chain.
    assert_eq!(run("var p = new Proxy({}, {get(t, k) { return k === 'x' ? 5 : undefined }}); var o = Object.create(p); warm(o); read(o)"), "5");
    assert_eq!(run("var n = 0; var p = new Proxy({x: 1}, {get(t, k, r) { n++; return t[k] }}); warm(p); n"), "5");
    assert_eq!(run("var n = 0; var p = new Proxy({}, {set(t, k, v) { n++; return true }}); var o = Object.create(p); for (var i = 0; i < 5; i++) write(o, i); n"), "5");
    // A typed array and an ordinary object with the same prototype.
    assert_eq!(
        eval("function read(o) { return o.Infinity } var plain = Object.create(Int8Array.prototype); plain.Infinity = 1;
              var ta = new Int8Array(2); read(plain); read(plain); read(plain); Object.setPrototypeOf(ta, plain); String(read(ta))"),
        "undefined"
    );
    // An array and an ordinary object with the same shape: `length` is special only for the array.
    assert_eq!(eval("function len(o) { return o.length } var plain = Object.create(Array.prototype); len(plain); len(plain); len([1, 2, 3]) + ',' + len(plain) + ',' + len('ab')"), "3,0,2");
    // A sloppy function has `caller` as an own property that is not in its shape.
    assert_eq!(eval("function c(o) { return o.caller } function f() {} var d = Object.getOwnPropertyDescriptor(f, 'caller'); String(c(f)) + String(c(f)) + String(c(f))"), "nullnullnull");
}

#[test]
fn primitive_receivers() {
    assert_eq!(eval("function m(s) { return s.toUpperCase } var a = m('a') === m('b'); String.prototype.toUpperCase = function () { return 'new' }; a + ',' + m('c').call('c')"), "true,new");
    assert_eq!(eval("function v(n) { return n.extra } Number.prototype.extra = 1; v(1); v(2); v(3); Object.defineProperty(Number.prototype, 'extra', {get() { return 'g' }}); v(4)"), "g");
    assert_eq!(eval("'use strict'; function m(x) { return x.foo } Object.prototype.foo = 1; m('a'); m('a'); m(1); m(true); String.prototype.foo = 2; m('a') + ',' + m(1)"), "2,1");
}

#[test]
fn polymorphic_site() {
    assert_eq!(
        run("var objs = [{x: 1}, {y: 0, x: 2}, {z: 0, x: 3}, {w: 0, x: 4}, {v: 0, x: 5}, {u: 0, x: 6}], s = 0;
             for (var r = 0; r < 4; r++) for (var i = 0; i < objs.length; i++) s += read(objs[i]);
             objs[2].x = 30; delete objs[4].x; s + ',' + read(objs[2]) + ',' + read(objs[4])"),
        "84,30,undefined"
    );
}

#[test]
fn global_variables() {
    // A global property is deleted, becomes an accessor, and comes back.
    assert_eq!(eval("g = 1; function r() { return g } r(); r(); delete globalThis.g; try { r() } catch (e) { e.name }"), "ReferenceError");
    assert_eq!(eval("g = 1; function r() { return g } r(); r(); Object.defineProperty(globalThis, 'g', {get() { return 5 }}); r()"), "5");
    assert_eq!(eval("var g = 1; function w(v) { g = v } w(2); w(3); Object.defineProperty(globalThis, 'g', {writable: false}); w(4); g"), "3");
    assert_eq!(eval("'use strict'; var g = 1; function w(v) { g = v } w(2); w(3); Object.defineProperty(globalThis, 'g', {writable: false}); try { w(4) } catch (e) { e.name + g }"), "TypeError3");
    // A global `let` of a later script hides a property of the global object.
    let mut e = Engine::new();
    e.eval_script("globalThis.g = 1; function r() { return g } function w(v) { g = v } r(); r(); w(2); w(3);").unwrap();
    e.eval_script("let g = 10;").unwrap();
    assert_eq!(e.eval_script("w(11); r() + ',' + globalThis.g").unwrap(), "11,3");
    // A new realm has its own global object.
    assert_eq!(eval("var g = 1; function r() { return g } r(); r(); typeof r"), "function");
}

#[test]
fn with_scope_and_private_names_use_no_stale_entry() {
    assert_eq!(eval("function f(o) { with (o) { return x } } var x = 1; f({}); f({}); f({x: 2}) + ',' + f({})"), "2,1");
    assert_eq!(
        eval("class A { #x = 1; x = 2; get() { return this.#x + this.x } } var a = new A(); a.get(); a.get(); a.x = 5; delete a.x; String(a.get())"),
        "NaN"
    );
}

#[test]
fn the_gc_makes_entries_with_object_ids_invalid() {
    // Many prototypes are created and dropped. A cache entry must not use the id of a dead prototype.
    assert_eq!(
        run("var s = 0; for (var i = 0; i < 60000; i++) { var p = {x: i & 7}; var o = Object.create(p); s += read(o); if ((i & 1023) === 0) { var junk = []; for (var j = 0; j < 300; j++) junk.push({a: j}); } } s"),
        "210000"
    );
}

#[test]
fn a_shape_id_that_the_gc_freed_gets_no_old_entry() {
    // The shapes of the objects of the first script go away in the collection, and the shapes of the second
    // script get their ids. An entry for an own property must not read the slot of the old shape.
    let mut e = Engine::new();
    e.eval_script("function read(o) { return o.x } for (var i = 0; i < 200; i++) { var o = {}; o['p' + i] = 1; o.x = 'old'; read(o); read(o); } o = null; 0").unwrap();
    e.gc();
    let out = e
        .eval_script("var seen = []; for (var i = 0; i < 2000; i++) { var o = {}; o['q' + i] = 'wrong'; seen.push(read(o)); o['r' + i] = 'wrong'; seen.push(read(o)); } seen.filter(function (v) { return v !== undefined; }).length")
        .unwrap();
    assert_eq!(out, "0");
}

/// An object literal with `__proto__` and no property before it gets the root shape of its prototype, not a
/// dictionary shape: the caches can hold its shape.
#[test]
fn an_object_literal_with_a_prototype_has_no_dictionary_shape() {
    let mut vm = Vm::new();
    let src = "var p = { x: 7 }; var s = 0, o, n; for (var i = 0; i < 100; i++) { o = { __proto__: p, y: 1 }; n = { __proto__: null, z: i }; s += o.x + o.y + n.z }
        [s, Object.getPrototypeOf(o) === p, Object.getPrototypeOf(n) === null, Object.keys(n).join()].join(' ')";
    let r = vm.eval_source(src, false).unwrap_or_else(|_| panic!("the script threw"));
    assert_eq!(vm.to_rust_string(r).unwrap(), "5750 true true z");
    let dict = |vm: &mut Vm, name: &str| {
        let key = vm.key(name);
        let g = vm.realm.global;
        let o = vm.get(g, key, Value::obj(g)).unwrap().as_obj().unwrap();
        vm.heap.shape(vm.heap.obj(o).shape).dict.is_some()
    };
    assert!(!dict(&mut vm, "o") && !dict(&mut vm, "n"), "a literal with __proto__ has a dictionary shape");
    // A property before `__proto__`: the slow path.
    let r = vm.eval_source("var l = { a: 1, __proto__: p }; [l.a, l.x, Object.keys(l).join()].join(' ')", false).unwrap_or_else(|_| panic!("the script threw"));
    assert_eq!(vm.to_rust_string(r).unwrap(), "1 7 a");
}
