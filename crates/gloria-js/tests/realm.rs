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
