//! Attack tests of an independent review of the getters of the start: the bindings read the state of a node and
//! of a binding object without a public member that a script can give the object as an own property
//! (docs/browser-design.md, section 9, "The bindings are trusted code").

mod common;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;

const A: &str = "http://a.test";

fn settle(h: &mut Harness) {
    for _ in 0..12 {
        h.clock.advance(20.0);
        h.settle();
    }
}

fn page() -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><head></head><body><p id=x>t</p></body>"));
    h.net.respond("POST", &format!("{A}/post"), ScriptedResponse::new(200, "text/plain", b"posted"));
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    h
}

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    settle(h);
    out
}

/// A definition of an item of a collection or of a name of `dataset` goes to the setter of the host. Before the
/// fix, the engine changed a property that is not in the shape, and the host process stopped with a panic.
#[test]
fn a_definition_of_an_item_of_a_collection_does_not_stop_the_host() {
    let mut h = page();
    let code = "const p = document.createElement('p'); p.append('a', 'b'); const e = document.createElement('div'); e.dataset.a = '1';
        const out = [Reflect.defineProperty(p.childNodes, '0', { value: 1 }), Reflect.defineProperty(p.childNodes, '1', { get() { return 1; } }),
            Reflect.defineProperty(e.dataset, 'a', { value: '2' }), e.getAttribute('data-a'), Reflect.defineProperty(e.dataset, 'a', { get() { return 1; } })];
        e.classList.add('c');
        out.push(Reflect.defineProperty(e.classList, '0', { value: 'x' }));
        try { Object.freeze(p.childNodes); out.push('frozen'); } catch (err) { out.push(err.name); }
        out.push(p.childNodes[0].data, e.dataset.a, e.className); out.join()";
    assert_eq!(eval(&mut h, code), "false,false,true,2,false,false,TypeError,a,2,c");
}
