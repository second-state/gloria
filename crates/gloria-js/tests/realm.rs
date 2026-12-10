//! Tests for more than one realm in one engine. The test host makes a realm with `$262.createRealm()`.

use gloria_js::Engine;

fn eval(src: &str) -> String {
    let mut e = Engine::new();
    e.install_test_host();
    e.eval_script(src).unwrap_or_else(|e| panic!("{src}: {e:?}"))
}

#[test]
fn a_realm_has_its_own_built_in_objects() {
    assert_eq!(eval("var o = $262.createRealm().global; o.Array !== Array && o.Object.prototype !== Object.prototype"), "true");
    assert_eq!(eval("var o = $262.createRealm().global; new o.Array() instanceof Array"), "false");
    assert_eq!(eval("var o = $262.createRealm().global; Array.isArray(new o.Array())"), "true");
    assert_eq!(eval("var o = $262.createRealm().global; o.Symbol.iterator === Symbol.iterator && o.Symbol.for('a') === Symbol.for('a')"), "true");
}

#[test]
fn a_function_runs_in_its_realm() {
    // Code of the other realm sees the global object and the global declarations of that realm.
    assert_eq!(eval("var x = 1; var r = $262.createRealm(); r.evalScript('var x = 2; let y = 3'); var f = r.evalScript('(function(){ return x + y })'); f() + x"), "6");
    assert_eq!(eval("var r = $262.createRealm(); var f = r.evalScript('(function(){ return this })'); f() === r.global"), "true");
    assert_eq!(eval("var o = $262.createRealm().global; var f = new o.Function('return this'); f() === o"), "true");
    assert_eq!(eval("var o = $262.createRealm().global; o.eval('var z = 5'); typeof z + o.z"), "undefined5");
}

#[test]
fn an_error_comes_from_the_realm_of_the_function() {
    assert_eq!(eval("var o = $262.createRealm().global; try { o.Object.defineProperty(1) } catch (e) { [e instanceof TypeError, e instanceof o.TypeError] }"), "false,true");
    assert_eq!(eval("var r = $262.createRealm(); var f = r.evalScript('(function(){ null.x })'); try { f() } catch (e) { e instanceof r.global.TypeError }"), "true");
    // The realm is the first realm again after the error.
    assert_eq!(eval("var o = $262.createRealm().global; try { o.eval('throw 1') } catch (e) {} [] instanceof Array"), "true");
}

#[test]
fn the_fallback_prototype_comes_from_the_realm_of_new_target() {
    let src = "var o = $262.createRealm().global; var C = new o.Function(); C.prototype = null; \
               [Object.getPrototypeOf(Reflect.construct(Array, [], C)) === o.Array.prototype, \
                Object.getPrototypeOf(Reflect.construct(Map, [], C)) === o.Map.prototype, \
                Object.getPrototypeOf(Reflect.construct(TypeError, [], C)) === o.TypeError.prototype, \
                Object.getPrototypeOf(Reflect.construct(function(){}, [], C)) === o.Object.prototype]";
    assert_eq!(eval(src), "true,true,true,true");
}

#[test]
fn generators_and_jobs_change_the_realm() {
    assert_eq!(eval("var r = $262.createRealm(); var g = r.evalScript('var v = 7; (function*(){ yield v; yield this })')(); [g.next().value, g.next().value === r.global]"), "7,true");
    let mut e = Engine::new();
    e.install_test_host();
    e.eval_script("var out; var r = $262.createRealm(); r.evalScript('var v = 8'); Promise.resolve().then(r.evalScript('(function(){ return v })')).then(function(x){ out = x })").unwrap();
    e.run_jobs().unwrap();
    assert_eq!(e.eval_script("out").unwrap(), "8");
    e.eval_script("var a = r.evalScript('(async function(){ await 1; return v + 1 })'); a().then(function(x){ out = [x, [] instanceof Array] })").unwrap();
    e.run_jobs().unwrap();
    assert_eq!(e.eval_script("out").unwrap(), "9,true");
}

#[test]
fn realm_rules_of_the_built_in_functions() {
    // ArraySpeciesCreate does not use the %Array% of a different realm.
    assert_eq!(eval("var o = $262.createRealm().global; var a = new o.Array(1, 2); Object.getPrototypeOf(Array.prototype.map.call(a, function(x){ return x })) === Array.prototype"), "true");
    // The constructors of functions: the prototype comes from new.target.
    assert_eq!(eval("var o = $262.createRealm().global; var C = new o.Function(); C.prototype = null; Object.getPrototypeOf(Reflect.construct(Function, [], C)) === o.Function.prototype"), "true");
    assert_eq!(eval("var G = Object.getPrototypeOf(function*(){}).constructor; var g = new G('yield 1; yield 2'); var it = g(); it.next().value + it.next().value"), "3");
    assert_eq!(eval("var o = $262.createRealm().global; try { RegExp.prototype.compile.call(new o.RegExp('a')) } catch (e) { e instanceof TypeError }"), "true");
    // The error for the result of a derived constructor comes from the realm of the caller.
    assert_eq!(eval("var C = $262.createRealm().global.eval('0, class extends Object { constructor(){ return null } }'); try { new C() } catch (e) { e instanceof TypeError }"), "true");
    assert_eq!(eval("var h = Proxy.revocable(function(){}, { get: function(){ h.revoke() } }); try { new h.proxy() } catch (e) { e instanceof TypeError }"), "true");
}

#[test]
fn a_script_that_fails_its_declaration_checks_makes_no_binding() {
    assert_eq!(eval("let a; try { $262.evalScript('var b; let a;') } catch (e) { [e instanceof SyntaxError, typeof b] }"), "true,undefined");
}

#[test]
fn shadow_realm_evaluate() {
    assert_eq!(eval("var r = new ShadowRealm(); r.evaluate('var x = 2; x * 21') + typeof x"), "42undefined");
    assert_eq!(eval("var r = new ShadowRealm(); r.evaluate('globalThis.y = 1'); r.evaluate('y') + typeof y"), "1undefined");
    // An object cannot go across the boundary. A function goes across as a wrapped function.
    assert_eq!(eval("var r = new ShadowRealm(); try { r.evaluate('({})') } catch (e) { e instanceof TypeError }"), "true");
    assert_eq!(eval("var r = new ShadowRealm(); var f = r.evaluate('(function add(a, b){ return a + b })'); [typeof f, f(1, 2), f.name, f.length, Object.getPrototypeOf(f) === Function.prototype]"), "function,3,add,2,true");
    assert_eq!(eval("var r = new ShadowRealm(); var f = r.evaluate('(function(g){ return g(20) + 1 })'); f(function(x){ return x * 2 })"), "41");
    assert_eq!(eval("var r = new ShadowRealm(); var f = r.evaluate('(function(o){})'); try { f({}) } catch (e) { e instanceof TypeError }"), "true");
    // An error of the ShadowRealm becomes a TypeError of the caller. A parse error is a SyntaxError of the caller.
    assert_eq!(eval("var r = new ShadowRealm(); try { r.evaluate('throw new RangeError()') } catch (e) { e.constructor === TypeError }"), "true");
    assert_eq!(eval("var r = new ShadowRealm(); try { r.evaluate('var 1') } catch (e) { e.constructor === SyntaxError }"), "true");
    assert_eq!(eval("try { ShadowRealm.prototype.evaluate.call({}, '1') } catch (e) { e instanceof TypeError }"), "true");
}

#[test]
fn shadow_realm_import_value() {
    let mut e = Engine::new();
    e.set_module_loader(Box::new(|spec, _| match spec {
        "m" => Ok(("m".into(), "export var x = 5; export function f(a){ return a + x } export var o = {};".to_string().into())),
        _ => Err("no such module".into()),
    }));
    e.eval_script("var out = []; var r = new ShadowRealm(); r.importValue('m', 'x').then(function(v){ out.push(v) }); \
                   r.importValue('m', 'f').then(function(f){ out.push(f(1)) }); \
                   r.importValue('m', 'o').catch(function(e){ out.push(e.constructor === TypeError) }); \
                   r.importValue('m', 'none').catch(function(e){ out.push(e.constructor === TypeError) }); \
                   r.importValue('z', 'x').catch(function(e){ out.push(e.constructor === TypeError) });")
        .unwrap();
    e.run_jobs().unwrap();
    assert_eq!(e.eval_script("out.sort().join()").unwrap(), "5,6,true,true,true");
}

#[test]
fn is_html_dda() {
    assert_eq!(eval("var d = $262.IsHTMLDDA; [typeof d, !d, d == null, d == undefined, d === undefined, d(), (d ?? 1) === d]"), "undefined,true,true,true,false,,true");
}

#[test]
fn the_gc_frees_a_realm_that_no_object_refers_to() {
    let mut e = Engine::new();
    e.install_test_host();
    // One realm stays: the script holds a function of it. The function needs the declarations of its realm.
    e.eval_script("var keep = $262.createRealm(); keep.evalScript('let secret = 41; var add = 1'); var f = keep.evalScript('(function(){ return secret + add })'); keep = null; 0").unwrap();
    e.eval_script("var s = new ShadowRealm(); s.evaluate('globalThis.n = 5'); 0").unwrap();
    e.gc();
    let base = e.heap_size();
    let mut largest = 0;
    for round in 0..10 {
        for _ in 0..100 {
            e.eval_script("var r = $262.createRealm(); r.evalScript('var x = [1, 2, 3]; function g() { return x }; function tag(s) { return s }; tag`a${x}b`'); r.evalScript('g')(); new ShadowRealm().evaluate('1 + 1'); r = null; 0").unwrap();
            e.gc();
        }
        largest = largest.max(e.heap_size());
        assert!(e.heap_size() < base + base / 4, "round {round}: {} items at the start, {} items now", base, e.heap_size());
    }
    assert!(e.heap_peak() < 4 * largest, "the heap areas grew to {} items for {} live items", e.heap_peak(), largest);
    // The realms that are in use did not go away.
    assert_eq!(e.eval_script("f() + s.evaluate('n')").unwrap(), "47");
    // The template object of a site stays the same object while its realm lives.
    assert_eq!(e.eval_script("function site() { return (function(s) { return s })`a` } var t = site(); $262.gc && $262.gc(); t === site() && Object.isFrozen(t)").unwrap(), "true");
    // An object of a realm keeps the realm, also when the object is not a function.
    e.eval_script("var o = $262.createRealm().global.eval('({ get v() { return typeof Array } })'); 0").unwrap();
    e.gc();
    e.eval_script("for (var i = 0; i < 3; i++) $262.createRealm(); 0").unwrap();
    assert_eq!(e.eval_script("o.v + (Object.getPrototypeOf(o) !== Object.prototype)").unwrap(), "functiontrue");
}

#[test]
fn the_gc_keeps_a_realm_that_runs() {
    let mut e = Engine::new();
    e.install_test_host();
    e.set_gc_stress(1);
    // The function of the other realm is the only reference to that realm, and the first realm waits in the call.
    let src = "var out = $262.createRealm().evalScript('(function(cb){ var a = []; for (var i = 0; i < 50; i++) a.push({ i: i }); return cb(a.length) + [].concat(a).length })')(function(n){ var b = []; for (var i = 0; i < 50; i++) b.push([i]); return n + b.length }); out";
    assert_eq!(e.eval_script(src).unwrap(), "150");
    assert_eq!(e.eval_script("[] instanceof Array").unwrap(), "true");
}
