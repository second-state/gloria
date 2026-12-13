//! Review tests of `Vm::in_script_view` (`view_floor`) and of the object literal with `__proto__`
//! (`Heap::set_literal_proto`). The tests try to leave the engine in the wrong mode after each kind of exit
//! of a conversion.

use gloria_js::{Engine, EngineError, RunState, Value, Vm};

/// `convert(a, b)`: ToString of `a`, then the member `m` of `b`, in the view of the scripts.
fn convert(vm: &mut Vm, _: Value, args: &[Value]) -> Result<Value, Value> {
    let (a, b) = (args.first().copied().unwrap_or(Value::UNDEFINED), args.get(1).copied().unwrap_or(Value::UNDEFINED));
    vm.in_script_view(|vm| {
        let text = vm.to_rust_string(a)?;
        let key = vm.key("m");
        let m = match b.as_obj() {
            Some(o) => vm.get(o, key, b)?,
            None => Value::UNDEFINED,
        };
        let m = vm.to_rust_string(m)?;
        Ok(vm.str(&format!("{text} {m}")))
    })
}

/// `both(a, b)`: the conversion, then what trusted code sees. `peek()`: what trusted code sees.
/// `stack()`: the trusted code sees `Array.prototype.push` of the start, also in a deep chain of calls.
const HOST: &str = "globalThis.peek = () => String(({}).m) + ' ' + String({});
    globalThis.both = (a, b) => { const c = convert(a, b); return c + ' | ' + peek(); };
    globalThis.pushes = () => { const l = []; l.push(1); return String(l.length); };";

fn engine() -> Engine {
    let mut e = Engine::new();
    let f = e.vm().make_native("convert", 2, convert, false);
    let vm = e.vm();
    let (key, global) = (vm.key("convert"), vm.realm.global);
    vm.set(global, key, Value::obj(f), Value::obj(global)).map_err(|_| "failed").unwrap();
    e.vm().eval_trusted_script(HOST, "").map_err(|_| "failed").unwrap();
    e.vm().guard_realm();
    e.eval_script("Object.prototype.toString = function () { return 'mine'; }; Object.prototype.m = 'added'; Array.prototype.push = function () { return 'spy'; }; 0").unwrap();
    e
}

fn run(e: &mut Engine, script: &str) -> String {
    e.eval_script(script).unwrap_or_else(|error| panic!("{script}: {error:?}"))
}

/// The trusted code sees the objects of the start after each call.
fn trusted_view_is_back(e: &mut Engine, what: &str) {
    assert_eq!(run(e, "peek() + ' ' + pushes()"), "undefined [object Object] 1", "{what}");
    assert_eq!(run(e, "both({}, {})"), "mine added | undefined [object Object]", "{what}");
    // The script sees its own changes.
    assert_eq!(run(e, "String({}) + ' ' + ({}).m + ' ' + [].push(1)"), "mine added spy", "{what}");
}

#[test]
fn the_view_ends_when_the_conversion_throws() {
    let mut e = engine();
    trusted_view_is_back(&mut e, "start");
    assert_eq!(run(&mut e, "try { both({ toString() { throw new Error('x'); } }, {}); } catch (err) { err.message }"), "x");
    trusted_view_is_back(&mut e, "a throw in toString");
    assert_eq!(run(&mut e, "try { both({}, { get m() { throw new Error('y'); } }); } catch (err) { err.message }"), "y");
    trusted_view_is_back(&mut e, "a throw in a getter");
    // A throw in a nested conversion, caught by the outer callback.
    assert_eq!(
        run(&mut e, "both({ toString() { try { both({ toString() { throw 1; } }, {}); } catch (x) {} return peek() + ' ' + pushes(); } }, {})"),
        "undefined [object Object] 1 added | undefined [object Object]"
    );
    trusted_view_is_back(&mut e, "a nested throw");
}

#[test]
fn a_callback_of_the_conversion_calls_trusted_code_in_the_trusted_mode() {
    let mut e = engine();
    // A Proxy as the dictionary: the trap is code of the script, and it calls trusted code twice.
    assert_eq!(
        run(&mut e, "both({}, new Proxy({}, { get(t, k) { return peek() + '/' + ({}).m + '/' + pushes(); } }))"),
        "mine undefined [object Object]/added/1 | undefined [object Object]"
    );
    // `Symbol.toPrimitive` and `valueOf` that call the trusted code, and that the conversion calls after it.
    assert_eq!(run(&mut e, "both({ [Symbol.toPrimitive]() { return peek(); } }, {})"), "undefined [object Object] added | undefined [object Object]");
    // A bound trusted function as `toString`: it has a frame of its own, thus it is trusted.
    assert_eq!(run(&mut e, "both({ toString: peek.bind(null) }, {})"), "undefined [object Object] added | undefined [object Object]");
    // A trusted function that the conversion calls itself: as `toString`, and as the getter of the member.
    assert_eq!(run(&mut e, "both({ toString: peek }, {})"), "undefined [object Object] added | undefined [object Object]");
    assert_eq!(run(&mut e, "both({}, Object.defineProperty({}, 'm', { get: peek }))"), "mine undefined [object Object] | undefined [object Object]");
    trusted_view_is_back(&mut e, "callbacks");
}

#[test]
fn the_view_ends_at_the_step_limit_and_at_the_heap_limit() {
    let mut e = engine();
    e.set_step_limit(200_000);
    let r = e.eval_script("both({ toString() { for (;;) {} } }, {})");
    assert!(matches!(r, Err(EngineError::StepLimit)), "{r:?}");
    e.set_step_limit(0);
    trusted_view_is_back(&mut e, "the step limit");
    e.set_heap_limit(64 << 20);
    let r = e.eval_script("both({}, { get m() { const a = []; for (;;) a[a.length] = new Array(4096).fill(1.5); } })");
    assert!(matches!(r, Err(EngineError::OutOfMemory)), "{r:?}");
    e.vm().gc();
    trusted_view_is_back(&mut e, "the heap limit");
}

#[test]
fn a_run_in_slices_does_not_suspend_in_the_view_and_ends_in_the_right_mode() {
    let mut e = engine();
    e.set_slice_budget(50);
    let src = "var out = []; for (let i = 0; i < 20; i++) out[out.length] = both({ toString() { let s = 0; for (let j = 0; j < 500; j++) s += j; return String(s) + peek(); } }, {}); out[0] + ' ' + out.length";
    let mut state = e.eval_script_sliced(src).unwrap();
    let mut count = 0;
    let v = loop {
        match state {
            RunState::Done(v) => break v,
            RunState::Suspended => {
                count += 1;
                state = e.resume().unwrap();
            }
        }
    };
    let text = e.vm().to_rust_string(v).unwrap();
    assert_eq!(text, "124750undefined [object Object] added | undefined [object Object] 20");
    assert!(count > 0);
    e.set_slice_budget(0);
    trusted_view_is_back(&mut e, "slices");
}

/// The object literal with `__proto__`: each form keeps its properties and its prototype, and the inline caches
/// see later changes of the prototype.
#[test]
fn an_object_literal_with_proto_is_correct_in_each_form() {
    let mut e = Engine::new();
    let checks = [
        ("var p = { x: 1 }; var o = { 0: 'a', __proto__: p }; [o[0], o.x, Object.getPrototypeOf(o) === p, Object.keys(o).join()].join()", "a,1,true,0"),
        ("var o = { __proto__: p, 0: 'a', 1: 'b' }; [o[0], o[1], o.x, Object.keys(o).join()].join()", "a,b,1,0,1"),
        ("var k = 'c'; var o = { __proto__: p, [k]: 2 }; [o.c, o.x, Object.keys(o).join()].join()", "2,1,c"),
        ("var o = { __proto__: p, ...{ a: 1, x: 5 } }; [o.a, o.x, Object.getPrototypeOf(o) === p].join()", "1,5,true"),
        ("var o = { ...{}, __proto__: p }; [o.x, Object.getPrototypeOf(o) === p].join()", "1,true"),
        ("var o = { __proto__: p, get g() { return 3; }, set s(v) { this.t = v; } }; o.s = 4; [o.g, o.t, o.x].join()", "3,4,1"),
        ("[5, 'str', undefined, true, Symbol.iterator].map((v) => Object.getPrototypeOf({ __proto__: v }) === Object.prototype).join()", "true,true,true,true,true"),
        ("var n = { __proto__: null, a: 1 }; [Object.getPrototypeOf(n), 'toString' in n, n.a].join()", ",false,1"),
        ("var o = { ['__proto__']: p }; [Object.getPrototypeOf(o) === Object.prototype, o.__proto__ === p, Object.hasOwn(o, '__proto__')].join()", "true,true,true"),
        ("var __proto__ = p; var o = { __proto__ }; [Object.getPrototypeOf(o) === Object.prototype, Object.hasOwn(o, '__proto__')].join()", "true,true"),
        ("var px = new Proxy({}, { get(t, k, r) { return k === 'x' ? 'px' : undefined; } }); var o = { __proto__: px }; o.x", "px"),
        ("var f = Object.freeze({ __proto__: p, a: 1 }); [Object.isFrozen(f), f.x].join()", "true,1"),
        ("var a1 = { __proto__: p, a: 1 }, a2 = { __proto__: p, a: 2 }; a2.b = 3; [a1.a, a2.a, a2.b, 'b' in a1].join()", "1,2,3,false"),
    ];
    for (src, want) in checks {
        assert_eq!(e.eval_script(src).unwrap_or_else(|error| panic!("{src}: {error:?}")), want, "{src}");
    }
    // The caches see the later changes of the prototype at one access site.
    let src = "var q = { y: 1 }; var r = []; function read() { return { __proto__: q }.y; }
        for (let i = 0; i < 50; i++) read();
        r.push(read()); q.y = 2; r.push(read()); delete q.y; r.push(read()); Object.prototype.y = 'op'; r.push(read());
        Object.setPrototypeOf(q, { y: 'pp' }); delete Object.prototype.y; r.push(read());
        var q2 = { y: 'two' }; function read2(z) { return { __proto__: z }.y; } for (let i = 0; i < 50; i++) read2(i % 2 ? q : q2);
        r.push(read2(q), read2(q2)); r.join()";
    assert_eq!(e.eval_script(src).unwrap(), "1,2,,op,pp,pp,two");
    // A duplicate `__proto__` is an early error.
    for src in ["({ __proto__: 1, __proto__: 2 })", "({ __proto__: 1, '__proto__': 2 })", "({ '__proto__': 1, \"__proto__\": 2 })"] {
        assert!(matches!(e.eval_script(src), Err(EngineError::Parse { ref name, .. }) if name == "SyntaxError"), "{src}");
    }
    assert!(e.eval_script("({ __proto__: 1, ['__proto__']: 2, __proto__() {} }); 0").is_ok());
}
