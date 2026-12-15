//! The copies of buffers: `slice` and `copyWithin` count their bytes as steps, and a slice obeys the heap limit.

use gloria_js::{Engine, EngineError};

/// The steps limit the work of a script that copies a large buffer in a loop.
#[test]
fn a_copy_of_a_buffer_counts_steps() {
    for copy in ["a.slice()", "a.buffer.slice(0)", "a.copyWithin(0, 1)", "a.buffer.sliceToImmutable()", "s.slice(0)"] {
        let mut e = Engine::new();
        e.eval_script("var a = new Uint8Array(1 << 20), s = new SharedArrayBuffer(1 << 20);").unwrap();
        e.set_step_limit(1_000_000);
        // 100 copies have 100 MiB. Each one is one call, so without a count for the bytes the script ends.
        let r = e.eval_script(&format!("for (let i = 0; i < 100; i++) {copy};"));
        assert!(matches!(r, Err(EngineError::StepLimit)), "{copy}: {r:?}");
    }
}

#[test]
fn a_slice_to_an_immutable_buffer_obeys_the_heap_limit() {
    let mut e = Engine::new();
    e.set_heap_limit(32 << 20);
    e.eval_script("var a = new ArrayBuffer(20 << 20);").unwrap();
    e.eval_script("var r; try { a.sliceToImmutable(); r = 'no error'; } catch (x) { r = x.name; }").unwrap();
    assert_eq!(e.eval_script("r").unwrap(), "RangeError");
}

/// The specification copies one byte at a time from the start, also when the two views overlap.
#[test]
fn a_slice_into_the_same_buffer_copies_from_the_start() {
    let mut e = Engine::new();
    let script = "const b = new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8]);
        b.constructor = { [Symbol.species]: function () { return new Uint8Array(b.buffer, 2); } };
        b.slice(0, 6); const same = b.join();
        const c = new Uint16Array(5000).map((v, i) => i * 7);
        const d = c.slice(1, -1); let ok = d.length === 4998;
        for (let i = 0; i < d.length; i++) ok = ok && d[i] === c[i + 1];
        const e = c.slice(3, 1);
        [same, ok, e.length].join(' ')";
    assert_eq!(e.eval_script(script).unwrap(), "1,2,1,2,1,2,1,2 true 0");
}
