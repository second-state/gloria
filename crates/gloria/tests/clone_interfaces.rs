//! The structured clone of the geometry interfaces, of `ImageData`, and of `QuotaExceededError`: in one heap, in a
//! message to a worker, and in a state of the session history. The expected values are those of Chrome.

mod common;
mod workers;

use common::{empty, harness};
use workers::{json, run, script};

#[test]
fn the_small_interfaces_have_a_structured_clone() {
    let mut h = harness("");
    h.page
        .eval(
            "var show = (v) => Object.prototype.toString.call(v).slice(8, -1) + (v instanceof DOMException ? [v.quota, v.requested, v.message] : v instanceof ImageData ? [v.width, v.height, [...v.data]] : JSON.stringify(v));
             var all = [new DOMRect(1, 2, 3, 4), new DOMRectReadOnly(0, -0, NaN, 1), DOMQuad.fromRect({ width: 3 }), new DOMPoint(1, 2), new DOMPointReadOnly(1, 2, 3, 4), new DOMMatrix([1, 2, 3, 4, 5, 6]),
               new DOMMatrixReadOnly().rotate(0, 90, 0), new ImageData(new Uint8ClampedArray([1, 2, 3, 4, 5, 6, 7, 8]), 2, 1), new QuotaExceededError('m', { quota: 1, requested: 2 }), new QuotaExceededError()];
             var same = all.map((v) => { const c = structuredClone(v); return c !== v && c.constructor === v.constructor && show(c) === show(v); });
             history.replaceState(all.slice(0, 8), '');
             var kept = history.state.map((v, i) => show(v) === show(all[i]));
             var zero = Object.is(structuredClone(all[1]).y, -0), shared = structuredClone([all[0], all[0]]); var one = shared[0] === shared[1];",
        )
        .unwrap();
    assert_eq!(json(&mut h, "same.join()"), format!("\"{}\"", ["true"; 10].join(",")));
    assert_eq!(json(&mut h, "kept.join()"), format!("\"{}\"", ["true"; 8].join(",")));
    assert_eq!(json(&mut h, "[zero, one]"), "[true,true]");
}

#[test]
fn the_pixels_of_an_image_data_move_to_a_worker() {
    let mut h = empty();
    h.net.respond("GET", "http://portal.test/w.js", script("onmessage = (e) => { const { image, rect } = e.data; image.data[0] = 9; postMessage({ image, right: rect.right, kinds: [image instanceof ImageData, rect instanceof DOMRect] }, [image.data.buffer]); };"));
    h.page.load_html(
        "<script>var got = null; const w = new Worker('/w.js'); w.onmessage = (e) => { got = e.data; }; const image = new ImageData(2, 2); w.postMessage({ image, rect: new DOMRect(1, 1, 5, 5) }, [image.data.buffer]);
         var left = [image.data.length, image.width]; var gone; try { structuredClone(image); } catch (e) { gone = e.name; }</script>",
        "http://portal.test/",
    );
    run(&mut h);
    assert_eq!(json(&mut h, "[left, gone]"), r#"[[0,2],"DataCloneError"]"#);
    assert_eq!(json(&mut h, "[got.image instanceof ImageData, got.image.width, got.image.data[0], got.image.data.length, got.right, got.kinds]"), "[true,2,9,16,6,[true,true]]");
}

/// An object that has the tag or the prototype of an interface is not an object of the interface. A changed class of the
/// worker does not see the values of a message.
#[test]
fn an_object_that_looks_like_an_interface_has_no_clone() {
    let mut h = empty();
    h.net.respond(
        "GET",
        "http://portal.test/w.js",
        script(
            "globalThis.seen = []; for (const C of [DOMRect, DOMRectReadOnly, DOMPoint, ImageData]) { for (const k of Reflect.ownKeys(C.prototype)) { if (k !== 'constructor') try { Object.defineProperty(C.prototype, k, { get() { seen.push(String(k)); return undefined; } }); } catch {} } }
             globalThis.DOMRect = globalThis.ImageData = function () { seen.push('constructor'); };
             onmessage = (e) => { const out = []; for (const v of [Object.create(Object.getPrototypeOf(e.data[0])), { [Symbol.toStringTag]: 'DOMRect' }, { [Symbol.toStringTag]: 'ImageData', data: 1 }]) { try { postMessage(v); out.push('sent'); } catch (x) { out.push(x.name); } } const before = seen.length; postMessage({ out, seen: before, back: e.data }); };",
        ),
    );
    h.page.load_html("<script>var got = []; const w = new Worker('/w.js'); w.onmessage = (e) => { got.push(e.data); }; w.postMessage([new DOMRect(1, 2, 3, 4), new ImageData(1, 1)]);</script>", "http://portal.test/");
    run(&mut h);
    assert_eq!(json(&mut h, "[got.length, got[0].out, got[0].seen, got[0].back[0].right, got[0].back[1].width]"), r#"[1,["DataCloneError","DataCloneError","DataCloneError"],0,4,1]"#);
}
