//! `URLPattern`: the limits and the attacks. The page `url-pattern.html` of `crates/gloria-ref/tests/chrome` compares the
//! parser and the matches with Chrome.

mod common;
mod policies;

use policies::*;

#[test]
fn a_pattern_that_needs_too_much_time_ends_the_task() {
    let mut h = page("", "", &[]);
    h.page.set_step_budget(2_000_000);
    let code = "globalThis.before = 1; new URLPattern({ pathname: '/((?:a*)*b)' }).test('https://a.test/' + 'a'.repeat(60)); globalThis.after = 1;";
    assert!(h.page.eval(code).is_err());
    assert_eq!(eval(&mut h, "return [before, globalThis.after ?? null]"), "[1,null]");
    // A loop over long patterns ends too, and no `catch` sees the end.
    assert!(h.page.eval("const p = '/:a'.repeat(1) + '/b'.repeat(20000); for (;;) { try { new URLPattern({ pathname: p }); } catch {} }").is_err());
}

#[test]
fn a_large_pattern_stays_below_the_heap_limit() {
    let mut h = page("", "", &[]);
    h.page.set_heap_limit(32 << 20);
    let code = "const keep = []; for (let i = 0; i < 400; i++) keep.push(new URLPattern({ pathname: '/a{b}?'.repeat(5000) })); return keep.length";
    let found = h.page.eval(&format!("(() => {{ {code} }})()"));
    assert!(found.is_err(), "the patterns count in the heap");
}

#[test]
fn the_objects_of_a_script_have_no_effect_after_the_conversion() {
    let mut h = page("", "", &[]);
    let code = "const fails = (f) => { try { return f(); } catch (e) { return e.name ?? e; } };
        const p = new URLPattern({ pathname: '/:a' });
        const out = [fails(() => new URLPattern({ get hash() { throw 'h'; } })), fails(() => p.exec({ get pathname() { throw 'p'; } })), fails(() => p.test({ pathname: { toString() { throw 's'; } } })),
            fails(() => URLPattern.prototype.exec.call({}, 'x')), fails(() => Object.getOwnPropertyDescriptor(URLPattern.prototype, 'hash').get.call(Object.create(p)))];
        RegExp.prototype.exec = () => { throw 'exec'; }; String.prototype.split = () => { throw 'split'; }; Array.prototype[Symbol.iterator] = () => { throw 'iterator'; };
        Object.prototype.baseURL = 'https://b.test'; Object.prototype.ignoreCase = true;
        const r = p.exec('/X'); out.push(r === null, new URLPattern({ pathname: 'q' }).hostname, new URLPattern({ pathname: '/Q' }, {}).test('https://b.test/q'));
        delete Object.prototype.baseURL; out.push(p.exec('https://a.test/%zz').pathname.groups.a);
        Object.defineProperty(Object.prototype, 'a', { set() { throw 'a'; }, configurable: true }); Object.defineProperty(Object.prototype, 'input', { set() { throw 'input'; }, configurable: true });
        out.push(p.exec('https://a.test/y').pathname.groups.a); delete Object.prototype.a; delete Object.prototype.input; return out";
    assert_eq!(eval(&mut h, code), r#"["h","p","s","TypeError","TypeError",true,"b.test",true,"%zz","y"]"#);
}
