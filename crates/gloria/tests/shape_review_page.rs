//! Attack tests of an independent review: the name of a script is now a string of the code (`Rc<str>`), not an
//! interned property name. A script controls the URL of its document (`history.pushState`), and the page
//! names each script that it compiles with that URL.

mod common;

use common::harness;

const MIB: usize = 1 << 20;

// Each script element that a script adds is compiled with `Vm::eval_script_at(text, url)`, and each call
// makes a new `Rc<str>` copy of the URL that the functions of the script keep. The heap does not count it.
// A count of the live bytes of the Rust allocator (a scratch test of the review) gave, for these 100 scripts:
// the heap count grew by 427 KiB, and the live allocations grew by 205 220 KiB. Before the change (b9ad101)
// the name was one interned name of 4.5 MB in the count.
#[test]
fn r13_a_long_url_that_100_scripts_keep_is_in_the_heap_count() {
    let mut h = harness("<!doctype html><body></body>");
    // A URL just below the limit of 2 MiB.
    let r = h.page.eval("history.pushState(null, '', '/' + 'a'.repeat((2 << 20) - 100)); location.href.length");
    assert!(r.as_deref().unwrap().parse::<usize>().unwrap() > 2_000_000, "{r:?}");
    h.page.gc();
    let bytes0 = h.page.heap_memory().bytes;
    h.page
        .eval("for (var i = 0; i < 100; i++) { var s = document.createElement('script'); s.text = 'window.f' + i + ' = function () { return ' + i + '; };'; document.body.appendChild(s); } typeof f99")
        .unwrap();
    h.settle();
    h.page.gc();
    let counted = h.page.heap_memory().bytes.saturating_sub(bytes0);
    // The scripts keep at least one copy of the URL (2 MiB). The count must have it.
    assert!(counted >= 2 * MIB, "the heap count grew by {counted} bytes only");
}
