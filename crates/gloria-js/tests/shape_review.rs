//! Attack tests of an independent review of the collection of shapes (docs/js-engine-design.md, section 3,
//! "The collection of shapes"). Each test frees shapes, makes new shapes that can get the freed ids, and
//! then uses a cache entry, a transition, or a saved state that can still hold an old id.

use gloria_js::{Engine, RunState, Value};

fn run(e: &mut Engine, s: &str) -> String {
    e.eval_script(s).unwrap_or_else(|err| panic!("{s}: {err}"))
}

/// A write through an entry for an own property. The old shape had the slot 1; the new shape with the same
/// id has only the slot 0. A stale entry writes out of bounds or into the wrong property.
#[test]
fn r1_a_write_entry_for_a_freed_shape_misses() {
    let mut e = Engine::new();
    run(&mut e, "function w(o, v) { o.x = v } for (var i = 0; i < 300; i++) { var o = {}; o['p' + i] = 1; o.x = 'old'; w(o, 'a'); w(o, 'b'); } o = null; 0");
    e.gc();
    let out = run(
        &mut e,
        "var bad = 0; for (var i = 0; i < 3000; i++) { var o = {}; o['q' + i] = 'keep'; w(o, 'new'); \
         var k = Object.keys(o); if (k.length !== 2 || k[0] !== 'q' + i || k[1] !== 'x' || o['q' + i] !== 'keep' || o.x !== 'new') bad++; } bad",
    );
    assert_eq!(out, "0");
}

/// A transition entry (a write that adds a property) whose target shape the collection freed.
#[test]
fn r2_an_add_entry_for_a_freed_shape_misses() {
    let mut e = Engine::new();
    run(&mut e, "function add(o) { o.y = 'y' } for (var i = 0; i < 300; i++) { var o = {}; o['p' + i] = 1; add(o); add({ ['p' + i]: 2 }); } o = null; 0");
    e.gc();
    let out = run(
        &mut e,
        "var bad = 0; for (var i = 0; i < 3000; i++) { var o = {}; o['q' + i] = 1; o['r' + i] = 2; add(o); \
         if (JSON.stringify(o) !== JSON.stringify({ ['q' + i]: 1, ['r' + i]: 2, y: 'y' })) bad++; } bad",
    );
    assert_eq!(out, "0");
}

/// An entry for a property on the prototype chain, where the prototype and its shape go away.
#[test]
fn r3_a_prototype_entry_after_the_prototype_went_away() {
    let mut e = Engine::new();
    run(&mut e, "function r(o) { return o.m } for (var i = 0; i < 100; i++) { var p = {}; p['a' + i] = 0; p.m = 'proto' + i; var o = Object.create(p); r(o); r(o); } p = o = null; 0");
    e.gc();
    let out = run(
        &mut e,
        "var bad = 0; for (var i = 0; i < 1000; i++) { var p = { n: 1 }; p['b' + i] = 0; var o = Object.create(p); o.z = 1; \
         if (r(o) !== undefined) bad++; p.m = 'now' + i; if (r(o) !== 'now' + i) bad++; } bad",
    );
    assert_eq!(out, "0");
}

/// Collections run in the middle of a script (no call of `gc` by the host): the script makes shapes that die,
/// and shared functions read and write through their caches. The check reads with a computed key.
#[test]
fn r4_collections_inside_one_script() {
    let mut e = Engine::new();
    let out = run(
        &mut e,
        "function get(o) { return o.v } function set(o, v) { o.v = v } function add(o) { o.w = 'w' }
         var bad = 0, keep = [];
         for (var round = 0; round < 40; round++) {
           for (var i = 0; i < 400; i++) {
             var o = {}; for (var j = 0; j < (i % 7); j++) o['k' + round + '_' + i + '_' + j] = j;
             set(o, round * 1000 + i); add(o);
             if (get(o) !== round * 1000 + i || o['v'] !== round * 1000 + i || o['w'] !== 'w') bad++;
             if (i % 50 === 0) keep.push(o);
           }
           var junk = []; for (var g = 0; g < 20000; g++) junk.push({ g: g });
           for (var k = 0; k < keep.length; k++) { var ko = keep[k]; if (get(ko) !== ko['v']) bad++; set(ko, ko['v']); add(ko); }
         }
         bad",
    );
    assert_eq!(out, "0");
    assert!(e.gc_count() > 0);
}

/// A suspended generator keeps an object with a shape of its own. The collection must not free that shape.
#[test]
fn r5_a_suspended_generator_keeps_its_shapes() {
    let mut e = Engine::new();
    run(
        &mut e,
        "function get(o) { return o.secret }
         function* g() { var o = {}; o['only_here_' + 1] = 1; o.secret = 'mine'; yield 1; yield get(o) + ':' + Object.keys(o).join(); }
         var it = g(); it.next(); 0",
    );
    for i in 0..5 {
        run(&mut e, &format!("for (var i = 0; i < 300; i++) {{ var t = {{}}; t['dead{i}_' + i] = 1; get(t); }} t = null; 0"));
        e.gc();
    }
    assert_eq!(run(&mut e, "it.next().value"), "mine:only_here_1,secret");
}

/// A run that suspends (slices) holds objects in its registers. The host collects between the slices.
#[test]
fn r6_a_sliced_run_keeps_its_shapes() {
    let mut e = Engine::new();
    e.set_slice_budget(37);
    let first = e.eval_script_sliced(
        "function get(o) { return o.x } function set(o, v) { o.x = v }
         var bad = 0;
         for (var i = 0; i < 400; i++) { var o = {}; o['s' + i] = i; set(o, i); var t = {}; t['t' + i] = 0; get(t);
           if (get(o) !== i || o['s' + i] !== i) bad++; }
         bad",
    );
    let mut state = first.unwrap();
    let mut n = 0;
    loop {
        match state {
            RunState::Done(v) => {
                assert_eq!(e.vm().to_rust_string(v).unwrap(), "0");
                break;
            }
            RunState::Suspended => {
                n += 1;
                e.gc();
                state = e.resume().unwrap();
            }
        }
    }
    assert!(n > 10);
}

/// The value of a WeakMap entry whose key lives has a shape of its own. A value whose key died goes away with
/// its shape, and a new shape gets the id.
#[test]
fn r7_ephemeron_values_keep_their_shapes() {
    let mut e = Engine::new();
    run(
        &mut e,
        "function get(o) { return o.val } var wm = new WeakMap(), keys = [];
         for (var i = 0; i < 200; i++) { var k = {}; var v = {}; v['u' + i] = i; v.val = 'v' + i; wm.set(k, v); get(v); if (i % 2) keys.push(k); }
         k = v = null; 0",
    );
    e.gc();
    let out = run(
        &mut e,
        "var bad = 0; for (var i = 0; i < 2000; i++) { var n = {}; n['n' + i] = 'x'; if (get(n) !== undefined) bad++; }
         for (var j = 0; j < keys.length; j++) { var v = wm.get(keys[j]); var i = 2 * j + 1; if (get(v) !== 'v' + i || v['u' + i] !== i) bad++; }
         bad",
    );
    assert_eq!(out, "0");
}

/// WeakRef and FinalizationRegistry: the held value of a registry has a shape of its own and lives until the
/// cleanup job. The target of a WeakRef that lives keeps its shape.
#[test]
fn r8_weak_refs_and_registries_keep_the_shapes_that_they_hold() {
    let mut e = Engine::new();
    run(
        &mut e,
        "function get(o) { return o.h } var got = [], live = [];
         var reg = new FinalizationRegistry(function (held) { got.push(get(held) + ':' + Object.keys(held).join()); });
         (function () { for (var i = 0; i < 20; i++) { var held = {}; held['hk' + i] = 1; held.h = 'held' + i; get(held); reg.register({}, held); } })();
         for (var i = 0; i < 20; i++) { var t = {}; t['wk' + i] = i; t.h = 'target' + i; live.push(t); }
         var refs = live.map(function (t) { return new WeakRef(t); }); 0",
    );
    e.gc();
    run(&mut e, "for (var i = 0; i < 2000; i++) { var n = {}; n['zz' + i] = 1; get(n); } 0");
    e.gc();
    e.run_jobs().unwrap();
    let out = run(
        &mut e,
        "var bad = 0; for (var i = 0; i < refs.length; i++) { var t = refs[i].deref(); if (get(t) !== 'target' + i || t['wk' + i] !== i) bad++; }
         got.sort(); bad + '|' + got.length + '|' + got[0]",
    );
    assert_eq!(out, "0|20|held0:hk0,h");
}

/// A guest realm makes shapes; a collection frees them. The two accounts must not go below their start, and a
/// debug build panics if a count goes below 0.
#[test]
fn r9_the_accounts_get_the_bytes_of_freed_shapes_back_once() {
    let mut e = Engine::new();
    let guest = e.vm().create_realm_in(true).unwrap();
    let global = e.vm().realm_global(guest).unwrap();
    e.vm().root(Value::obj(global));
    // The interned property names stay (no collection frees one): round 0 makes them before the count.
    let mut host0_guest0 = (0, 0);
    for round in 0..6 {
        if round == 1 {
            e.gc();
            host0_guest0 = (e.vm().heap_bytes(), e.vm().guest_heap_bytes());
        }
        let from = e.vm().enter_realm(guest);
        e.eval_script("var g = []; for (var i = 0; i < 500; i++) { var o = {}; o['g_' + i] = 1; o.a = 1; g.push(o); } 0").unwrap();
        e.vm().leave_realm(from);
        // The host makes objects of keys that the guest made, with a null prototype: the root shape is the
        // same for the two realms, so the host can use shapes that the guest made.
        e.eval_script("var h = []; for (var i = 0; i < 500; i++) { var o = Object.create(null); o['g_' + i] = 1; h.push(o); } 0").unwrap();
        let from = e.vm().enter_realm(guest);
        e.eval_script("var n = []; for (var i = 0; i < 500; i++) { var o = Object.create(null); o['g_' + i] = 1; o.b = 2; n.push(o); } 0").unwrap();
        e.eval_script("g = n = null; 0").unwrap();
        e.vm().leave_realm(from);
        e.eval_script("h = null; 0").unwrap();
        e.gc();
    }
    let (host0, guest0) = host0_guest0;
    e.gc();
    let (host1, guest1) = (e.vm().heap_bytes(), e.vm().guest_heap_bytes());
    assert!(guest1 < guest0 + 16 * 1024, "guest {guest0} -> {guest1}");
    assert!(host1 < host0 + 64 * 1024, "host {host0} -> {host1}");
}

/// A dictionary shape is freed in a collection that frees no other shape: the era stays. Its id goes to an
/// ordinary shape. An entry that held the id as a dictionary shape recorded an epoch, and the entry must miss.
#[test]
fn r10_a_dictionary_id_that_becomes_an_ordinary_shape() {
    let mut e = Engine::new();
    run(&mut e, "function get(o) { return o.d } function set(o, v) { o.d = v } var all = [];");
    for round in 0..20 {
        run(
            &mut e,
            &format!(
                "(function () {{ for (var i = 0; i < 50; i++) {{ var o = {{ d: 1, e: 2 }}; delete o.e; o['x{round}' + i] = 1; get(o); set(o, 3); }} }})(); 0"
            ),
        );
        e.gc();
        let out = run(
            &mut e,
            &format!(
                "var bad = 0; for (var i = 0; i < 200; i++) {{ var o = {{}}; o['f{round}_' + i] = 'f'; set(o, 'v'); if (get(o) !== 'v' || o['f{round}_' + i] !== 'f' || Object.keys(o).length !== 2) bad++; all.push(o); }} bad"
            ),
        );
        assert_eq!(out, "0", "round {round}");
    }
    assert_eq!(run(&mut e, "all.filter(function (o) { return o.d !== 'v'; }).length"), "0");
}

/// A realm with its shapes goes away; the next realm gets the ids. The functions of the first realm are gone,
/// but the functions of the outer realm read objects of both.
#[test]
fn r11_shadow_realms_that_go_away() {
    let mut e = Engine::new();
    run(&mut e, "function get(o) { return o.x } var bad = 0;");
    for round in 0..10 {
        run(
            &mut e,
            &format!(
                "var r = new ShadowRealm(); r.evaluate('var o = {{}}; for (var i = 0; i < 300; i++) {{ var t = {{}}; t[\"z\" + i] = i; t.x = i; }} 0');
                 var mine = {{}}; mine['m{round}'] = 1; mine.x = {round}; if (get(mine) !== {round}) bad++; r = null; 0"
            ),
        );
        e.gc();
        run(&mut e, "for (var i = 0; i < 500; i++) { var t = {}; t['y' + i] = 'y'; if (get(t) !== undefined) bad++; t.x = 'x'; if (get(t) !== 'x') bad++; } 0");
    }
    assert_eq!(run(&mut e, "bad"), "0");
}

/// The name of a script is the referrer of `import()` and the file of an error: it stays the same text after
/// the collection and after other scripts with other names.
#[test]
fn r12_script_names_stay_after_collections() {
    let mut e = Engine::new();
    e.set_script_origin("http://a.test/first.js", 0, 0);
    run(&mut e, "function thrower() { throw new Error('x'); } 0");
    for i in 0..50 {
        e.set_script_origin(&format!("http://a.test/other{i}.js"), 0, 0);
        run(&mut e, "1");
        e.gc();
    }
    e.set_script_origin("http://a.test/last.js", 0, 0);
    let out = run(&mut e, "try { thrower(); } catch (err) { err.stack.split('\\n')[1] }");
    assert!(out.contains("http://a.test/first.js:1:"), "{out}");
}
