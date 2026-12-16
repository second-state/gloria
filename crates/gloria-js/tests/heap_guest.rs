//! The guest part of the heap (docs/js-engine-design.md, section 2b, "The guest part"): the guest realms of
//! an engine hold at most a part of the heap limit together, so the other realms keep the rest.

use gloria_js::interp::JsResult;
use gloria_js::{Engine, EngineError, Value, Vm};

const MIB: usize = 1 << 20;
const LIMIT: usize = 32 * MIB;
const PART: usize = 16 * MIB;
/// See `SLACK` in `heap_limit.rs`.
const SLACK: usize = 3 * MIB;

/// `GLORIA_GC_STRESS` is set: each safepoint collects, and a script that fills 16 MiB needs too much time.
/// `the_part_holds_in_the_stress_mode_of_the_collector` is the test for this mode.
fn stress() -> bool {
    std::env::var_os("GLORIA_GC_STRESS").is_some()
}

/// An engine with a limit, a guest part, and one guest realm.
fn engine(limit: usize, part: usize) -> (Engine, u16) {
    let mut e = Engine::new();
    e.set_heap_limit(limit);
    e.vm().set_guest_heap_limit(part);
    e.set_step_limit(3_000_000_000);
    let guest = e.vm().create_realm_in(true).unwrap();
    // The collector frees a realm that has no live object: the global object is a root, as in a host.
    let global = e.vm().realm_global(guest).unwrap();
    e.vm().root(Value::obj(global));
    (e, guest)
}

/// Run a script in a realm.
fn run_in(e: &mut Engine, realm: u16, script: &str) -> Result<String, EngineError> {
    let from = e.vm().enter_realm(realm);
    let r = e.eval_script(script);
    e.vm().leave_realm(from);
    r
}

/// The host realm has its memory: a buffer of 8 MiB, and 2 MiB of small objects.
fn host_works(e: &mut Engine, what: &str) {
    assert_eq!(e.eval_script("var hostBuffer = new Uint8Array(8 << 20); hostBuffer.length").as_deref().map_err(|e| e.to_string()), Ok("8388608"), "{what}");
    assert_eq!(e.eval_script("var hostList = []; for (var i = 0; i < 20000; i++) hostList.push({ i: i }); hostList.length").as_deref().map_err(|e| e.to_string()), Ok("20000"), "{what}");
    e.eval_script("hostBuffer = hostList = undefined").unwrap();
}

#[test]
fn a_guest_realm_that_fills_its_part_ends_and_the_host_realm_allocates() {
    if stress() {
        return;
    }
    for script in [
        "var keep = []; for (;;) keep.push(new Array(4096).fill(1.5));",
        "var keep = []; for (;;) keep.push({ a: 1, b: 2 });",
        "var keep = []; for (var i = 0; ; i++) keep.push('text ' + i);",
        "let held = []; for (var i = 0; ; i++) held.push('some more text ' + i);",
        "var keep = new Map(); for (var i = 0; ; i++) keep.set(i, [i]);",
        "var keep = []; for (var i = 0; ; i++) keep.push(function () { return i; });",
        "var keep = []; for (var i = 0; ; i++) keep.push(BigInt(i) << 4096n);",
        "var keep = []; for (var i = 0; ; i++) keep.push(Symbol('a description of some length ' + i));",
        "var keep = new WeakMap(), keys = []; for (var i = 0; ; i++) { keys.push({}); keep.set(keys[i], 'a value of the map ' + i); }",
        "var keep = []; for (var i = 0; ; i++) keep.push(new Function('return ' + i + ' + ' + 'x'.repeat(200).length));",
    ] {
        let (mut e, guest) = engine(LIMIT, PART);
        let r = run_in(&mut e, guest, script);
        assert!(matches!(r, Err(EngineError::OutOfMemory)), "{script}: {r:?}");
        assert!(e.vm().guest_heap_bytes_peak() <= PART + SLACK, "{script}: the peak of the guest is {}", e.vm().guest_heap_bytes_peak());
        assert!(e.heap_bytes_peak() <= PART + 6 * MIB, "{script}: the peak is {}", e.heap_bytes_peak());
        host_works(&mut e, script);
        // A full collection gives the same answer: the values are values of the guest.
        e.gc();
        assert!(e.vm().guest_heap_bytes() > PART - 3 * MIB, "{script}: the guest holds {} after a collection", e.vm().guest_heap_bytes());
        host_works(&mut e, script);
        // The guest realm ends again, and it does not get more.
        let r = run_in(&mut e, guest, "var more = []; for (;;) more.push([1, 2, 3]);");
        assert!(matches!(r, Err(EngineError::OutOfMemory)), "{script}: {r:?}");
        assert!(e.vm().guest_heap_bytes_peak() <= PART + PART / 4 + SLACK, "{script}: the peak of the guest is {}", e.vm().guest_heap_bytes_peak());
        host_works(&mut e, script);
        // The guest drops its values: its part is free again.
        run_in(&mut e, guest, "keep = keys = more = undefined; if (typeof held === 'object') held = undefined;").unwrap();
        e.gc();
        assert!(e.vm().guest_heap_bytes() < 3 * MIB, "{script}: the guest holds {} after it dropped its values", e.vm().guest_heap_bytes());
        assert_eq!(run_in(&mut e, guest, "new Uint8Array(8 << 20).length").unwrap(), "8388608", "{script}");
    }
}

#[test]
fn names_and_registered_symbols_of_a_guest_stay_in_its_count() {
    if stress() {
        return;
    }
    for script in ["var o = {}; for (var i = 0; ; i++) o['a property name of some length ' + i] = 1;", "for (var i = 0; ; i++) Symbol.for('a registered symbol of some length ' + i);", "var keep = []; for (var i = 0; ; i++) { var o = {}; o['p' + i] = 1; o['q' + i] = 2; keep = o; }"] {
        let (mut e, guest) = engine(LIMIT, PART);
        let r = run_in(&mut e, guest, script);
        assert!(matches!(r, Err(EngineError::OutOfMemory)), "{script}: {r:?}");
        run_in(&mut e, guest, "o = keep = undefined").unwrap();
        e.gc();
        // No collection frees these bytes, and they are bytes of the guest.
        assert!(e.vm().guest_heap_bytes() > PART / 2, "{script}: the guest holds {}", e.vm().guest_heap_bytes());
        assert!(e.heap_bytes() <= PART + SLACK, "{script}: the heap holds {}", e.heap_bytes());
        host_works(&mut e, script);
    }
}

#[test]
fn a_block_that_does_not_fit_in_the_part_is_a_range_error() {
    let (mut e, guest) = engine(LIMIT, PART);
    let caught = "var caught = 'no error'; try { new Uint8Array(20 << 20) } catch (err) { caught = err.name + ': ' + err.message; } caught";
    assert_eq!(run_in(&mut e, guest, caught).unwrap(), "RangeError: Array buffer allocation failed");
    assert_eq!(run_in(&mut e, guest, "var s = 'x'; try { for (;;) s += s; } catch (err) { caught = err.name; } caught").unwrap(), "RangeError");
    assert_eq!(e.eval_script("new Uint8Array(20 << 20).length").unwrap(), "20971520");
    assert_eq!(run_in(&mut e, guest, "s = undefined; new Uint8Array(12 << 20).length").unwrap(), "12582912");
}

#[test]
fn the_values_of_the_host_realm_do_not_count_for_the_guest() {
    let (mut e, guest) = engine(LIMIT, PART);
    e.gc();
    let empty = e.vm().guest_heap_bytes();
    assert!(empty > 100_000 && empty < 3 * MIB, "the built-in objects of the guest realm: {empty}");
    e.eval_script("var held = [new Uint8Array(10 << 20)]; for (var i = 0; i < 10000; i++) held.push('host text ' + i, { i: i }); let text = 'x'.repeat(1 << 20) + '!'; 0").unwrap();
    assert_eq!(e.vm().guest_heap_bytes(), empty);
    e.gc();
    assert_eq!(e.vm().guest_heap_bytes(), empty);
    // The guest has its part while the host realm holds 18 MiB.
    assert_eq!(run_in(&mut e, guest, "var mine = new Uint8Array(8 << 20); mine.length").unwrap(), "8388608");
    e.gc();
    let with = e.vm().guest_heap_bytes();
    assert!(with >= empty + 8 * MIB && with < empty + 8 * MIB + 65536, "{with}");
    // The host realm fills the heap: the guest gets what is free, and not more.
    e.eval_script("held.push(new Uint8Array(6 << 20)); 0").unwrap();
    assert_eq!(run_in(&mut e, guest, "try { new Uint8Array(4 << 20); 'made' } catch (err) { err.name }").unwrap(), "RangeError");
}

/// Each kind of value that a guest realm holds is in its count after a full collection, and it goes out of the
/// count when the realm drops it.
#[test]
fn a_full_collection_counts_each_kind_for_its_realm() {
    let cases: [(&str, usize); 10] = [
        ("var v = new Uint8Array(1 << 20);", MIB),
        ("var v = new Array(100000).fill(1.5);", 800_000),
        ("var v = 'x'.repeat(500000) + '!';", 1_000_000),
        ("let w = 'x'.repeat(500000) + '!';", 1_000_000),
        ("var v = (function () { var hidden = 'x'.repeat(500000) + '!'; return function () { return hidden; }; })();", 1_000_000),
        ("var v = []; for (var i = 0; i < 20000; i++) v.push('a string of the guest realm ' + i);", 20000 * 60),
        ("var v = new WeakMap(), k = []; for (var i = 0; i < 200; i++) { k.push({}); v.set(k[i], 'y'.repeat(5000) + i); }", 2_000_000),
        ("var v = new Map(); for (var i = 0; i < 20000; i++) v.set('key ' + i, i);", 20000 * 40),
        ("var v = []; for (var i = 0; i < 20000; i++) v.push({ a: i });", 20000 * 100),
        ("var v = (function* () { var hidden = 'z'.repeat(500000) + '!'; yield 1; yield hidden; })(); v.next();", 1_000_000),
    ];
    for (script, least) in cases {
        let (mut e, guest) = engine(0, 0);
        run_in(&mut e, guest, "var v, k; 0").unwrap();
        e.gc();
        let (empty, all) = (e.vm().guest_heap_bytes(), e.heap_bytes());
        run_in(&mut e, guest, &format!("{script} 0")).unwrap();
        e.gc();
        let (with, all_with) = (e.vm().guest_heap_bytes(), e.heap_bytes());
        assert!(with >= empty + least, "{script}: the count of the guest grew by {}", with - empty);
        // The count of the guest did not grow by more than the heap. The heap counts the slots of its areas
        // in blocks of 1024, and a block with one live item stays, so the heap can grow by more.
        let (grew, heap_grew) = (with - empty, all_with - all);
        assert!(grew <= heap_grew + 65536, "{script}: the guest grew by {grew}, and the heap by {heap_grew}");
        run_in(&mut e, guest, "v = k = undefined; if (typeof w === 'string') w = undefined;").unwrap();
        e.gc();
        let after = e.vm().guest_heap_bytes();
        assert!(after < empty + 8192, "{script}: the guest holds {} more bytes after it dropped the value", after - empty);
    }
}

#[test]
fn a_realm_that_a_guest_realm_makes_is_a_guest_realm() {
    let (mut e, guest) = engine(LIMIT, PART);
    assert!(e.vm().realm_is_guest(guest));
    assert!(!e.vm().realm_is_guest(0));
    let host = e.vm().create_realm().unwrap();
    assert!(!e.vm().realm_is_guest(host));
    let from = e.vm().enter_realm(guest);
    let inner = e.vm().create_realm().unwrap();
    e.vm().leave_realm(from);
    assert!(e.vm().realm_is_guest(inner));
    // A ShadowRealm of a guest is a guest: its values are in the part.
    if !stress() {
        let r = run_in(&mut e, guest, "var realm = new ShadowRealm(); realm.evaluate('var keep = []; for (;;) keep.push([1, 2, 3, 4]);')");
        assert!(matches!(r, Err(EngineError::OutOfMemory)), "{r:?}");
        assert!(e.vm().guest_heap_bytes_peak() <= PART + SLACK, "{}", e.vm().guest_heap_bytes_peak());
        host_works(&mut e, "ShadowRealm");
    }
    // The collector frees a realm without objects, and the id is the id of a host realm again.
    e.gc();
    let count = e.vm().realm_count();
    let again = (0..4).map(|_| e.vm().create_realm().unwrap()).collect::<Vec<u16>>();
    assert!(again.iter().all(|id| !e.vm().realm_is_guest(*id)), "{again:?}");
    assert_eq!(e.vm().realm_count(), count + 4);
}

#[test]
fn the_part_holds_in_the_stress_mode_of_the_collector() {
    let (limit, part) = (6 * MIB, 3 * MIB);
    let (mut e, guest) = engine(limit, part);
    let r = run_in(&mut e, guest, "var keep = []; for (;;) keep.push(new Array(1024).fill(1.5), 'text ' + keep.length);");
    assert!(matches!(r, Err(EngineError::OutOfMemory)), "{r:?}");
    assert!(e.vm().guest_heap_bytes_peak() <= part + MIB, "the peak of the guest is {}", e.vm().guest_heap_bytes_peak());
    assert_eq!(e.eval_script("new Uint8Array(1 << 20).length + [1, 2, 3].map(function (x) { return x * 2; }).join('')").unwrap(), "1048576246");
    run_in(&mut e, guest, "keep = undefined").unwrap();
    e.gc();
    assert!(e.vm().guest_heap_bytes() < 2 * MIB, "{}", e.vm().guest_heap_bytes());
}

#[test]
fn without_a_guest_part_a_guest_realm_has_the_heap_limit() {
    if stress() {
        return;
    }
    let (mut e, guest) = engine(LIMIT, 0);
    assert_eq!(run_in(&mut e, guest, "var mine = new Uint8Array(24 << 20); mine.length").unwrap(), "25165824");
    let r = run_in(&mut e, guest, "var keep = []; for (;;) keep.push([1, 2, 3]);");
    assert!(matches!(r, Err(EngineError::OutOfMemory)), "{r:?}");
    assert!(e.heap_bytes_peak() <= LIMIT + SLACK, "{}", e.heap_bytes_peak());
}

/// A native function that calls the function `args[0]` in the realm `args[1]`, as the tasks of a page do. A native
/// function is active for the full time of the call, so each collection in it frees only the young items.
fn in_realm(vm: &mut Vm, _: Value, args: &[Value]) -> JsResult<Value> {
    let from = vm.enter_realm(args[1].as_int().expect("a realm") as u16);
    let r = vm.call(args[0], Value::UNDEFINED, &[]);
    vm.leave_realm(from);
    r
}

/// Calls the function `name` of the realm `realm` as a task.
fn task(e: &mut Engine, realm: u16, name: &str) -> Result<Value, EngineError> {
    let native = e.vm().make_native("inRealm", 0, in_realm, false);
    let global = e.vm().realm_global(realm).unwrap();
    let key = e.vm().key(name);
    let f = e.vm().get(global, key, Value::obj(global)).ok().expect("the function");
    e.call(Value::obj(native), Value::UNDEFINED, &[f, Value::int(i32::from(realm))])
}

/// A task of the host realm calls a guest function, and then the code of the host realm makes a collection due. That
/// collection frees the garbage of the guest, but it cannot take the bytes from the count of the guest account. The
/// count grew with the tasks, until a task of the guest ended at the limit with almost no live value. Thus the next task
/// starts with a full collection.
#[test]
fn the_count_is_exact_again_before_garbage_fills_the_part() {
    let (mut e, guest) = engine(LIMIT, PART);
    run_in(&mut e, guest, "var n = 0; function one() { n++; } function work() { for (let i = 0; i < 22; i++) n += 'x'.repeat(100000 + i).length; }").unwrap();
    let native = e.vm().make_native("inRealm", 2, in_realm, false);
    let (global, key) = (e.vm().realm_global(guest).unwrap(), e.vm().key("work"));
    let work = e.vm().get(global, key, Value::obj(global)).ok().expect("the function");
    let host = e.vm().realm_global(0).unwrap();
    for (name, v) in [("inRealm", Value::obj(native)), ("work", work), ("guest", Value::int(i32::from(guest)))] {
        let key = e.vm().key(name);
        assert!(e.vm().set(host, key, v, Value::obj(host)).is_ok());
    }
    e.eval_script("var m = 0; function both() { inRealm(work, guest); for (let i = 0; i < 70; i++) m += 'y'.repeat(100000 + i).length; }").unwrap();
    for _ in 0..2 {
        for _ in 0..2 {
            task(&mut e, 0, "both").unwrap();
        }
        let count = e.vm().guest_heap_bytes();
        assert!(stress() || count > 8 * MIB, "{count}");
        task(&mut e, guest, "one").unwrap();
        let count = e.vm().guest_heap_bytes();
        assert!(count < MIB, "{count}");
    }
    // Tasks that make almost no garbage need no full collection.
    e.vm().gc();
    let before = e.vm().heap.gc_count;
    for _ in 0..1000 {
        task(&mut e, guest, "one").unwrap();
    }
    if !stress() {
        assert_eq!(e.vm().heap.gc_count, before);
    }
}

/// A task that drops the memory follows the task that ended at the limit. The task after it has the full part.
#[test]
fn the_tasks_work_again_when_the_memory_is_dropped() {
    if stress() {
        return;
    }
    let (mut e, guest) = engine(LIMIT, PART);
    for realm in [0, guest] {
        run_in(&mut e, realm, "var keep = []; function fill() { for (;;) keep.push(new Array(4096).fill(1.5)); } function drop() { keep = []; } function some() { for (let i = 0; i < 100; i++) keep.push(new Array(4096).fill(1.5)); }").unwrap();
        for _ in 0..2 {
            assert!(matches!(task(&mut e, realm, "fill"), Err(EngineError::OutOfMemory)));
            assert!(task(&mut e, realm, "drop").is_ok());
            assert!(task(&mut e, realm, "some").is_ok());
            assert!(task(&mut e, realm, "drop").is_ok());
        }
    }
}
