//! The bytes of a new document, so that a change that makes the bindings larger is visible
//! (docs/performance.md, "The size of a new document"). If a limit fails because of new bindings, measure the
//! parts with `cargo run --release -p gloria-ref --example realm_size`, and then set the new limit.

mod common;

use common::{empty, harness, Harness};

const KIB: usize = 1 << 10;

fn bytes(h: &mut Harness) -> usize {
    h.page.gc();
    h.page.gc();
    h.page.heap_memory().bytes
}

#[test]
fn a_new_document_has_a_limit_of_bytes() {
    let mut h = harness("<!doctype html><title>t</title><body></body>");
    let page = bytes(&mut h);
    assert!(page < 3400 * KIB, "a page with an empty document: {} KiB", page / KIB);

    // A document of a frame has the same bindings. It shares their code with the page.
    const FRAMES: usize = 4;
    let add = "document.body.appendChild(document.createElement('iframe')).contentDocument ? 1 : 0";
    let mut sizes = vec![page];
    for _ in 0..FRAMES {
        assert_eq!(h.page.eval(add).as_deref(), Ok("1"));
        sizes.push(bytes(&mut h));
    }
    for (i, w) in sizes.windows(2).enumerate() {
        assert!(w[1] - w[0] < 1150 * KIB, "the frame {i}: {} KiB", (w[1] - w[0]) / KIB);
    }

    // Most functions of the bindings wait for their first call.
    let parts = h.page.heap_parts();
    assert!(parts.waiting_count > 1500, "{}", parts.waiting_count);
}

#[test]
fn a_new_worker_has_a_limit_of_bytes() {
    let mut h = empty();
    h.page.load_html("<!doctype html><script>const w = new Worker('data:text/javascript,postMessage(1)'); w.onmessage = () => { globalThis.ready = 1; };</script>", "http://a.test/");
    for _ in 0..20 {
        h.clock.advance(20.0);
        h.page.pump();
    }
    assert_eq!(h.page.eval("ready").as_deref(), Ok("1"));
    let worker = h.page.heap_memory().worker_bytes;
    assert!(worker > 500 * KIB && worker < 1650 * KIB, "a worker: {} KiB", worker / KIB);
}
