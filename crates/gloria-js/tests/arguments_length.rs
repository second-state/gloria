//! A function that uses `arguments` only to read `arguments.length` has no arguments object: the call gives the
//! count of the actual arguments (`scope::arguments_only_length`). Each other use of `arguments` makes the object.

use gloria_js::Engine;

fn eval(src: &str) -> String {
    Engine::new().eval_script(src).unwrap_or_else(|e| panic!("{src}: {e:?}"))
}

/// Run the script and its jobs, then return the value of the global `out`.
fn eval_jobs(src: &str) -> String {
    let mut e = Engine::new();
    e.eval_script(src).unwrap_or_else(|e| panic!("{src}: {e:?}"));
    e.run_jobs().unwrap();
    e.eval_script("out").unwrap()
}

#[test]
fn the_count_of_the_actual_arguments() {
    assert_eq!(eval("function f() { return arguments.length; } [f(), f(1), f(1, 2, 3, 4, 5)].join()"), "0,1,5");
    assert_eq!(eval("'use strict'; function f(a, b) { return arguments.length; } [f(), f(1), f(1, 2, 3)].join()"), "0,1,3");
    // A parameter does not change the count.
    assert_eq!(eval("function f(a, b, c) { a = 9; return arguments.length; } [f(), f(1)].join()"), "0,1");
    assert_eq!(eval("function f() { return arguments.length; } f(...[1, 2, 3, 4])"), "4");
    assert_eq!(eval("function f() { return arguments.length; } f.apply(null, [1, 2]) + f.call(null)"), "2");
    assert_eq!(eval("function f() { return arguments.length; } new f(1, 2) instanceof f"), "true");
    assert_eq!(eval("function f() { return typeof arguments.length + arguments.length; } f(1)"), "number1");
    assert_eq!(eval("class A { constructor() { this.n = arguments.length; } } new A(1, 2).n"), "2");
    assert_eq!(eval("class A { constructor() { this.n = arguments.length; } } class B extends A { constructor() { super(1, 2, 3); this.m = arguments.length; } } var b = new B(1); b.n + ',' + b.m"), "3,1");
}

#[test]
fn a_parameter_default_reads_the_count() {
    assert_eq!(eval("function f(a, b = arguments.length) { return b; } [f(), f(1), f(1, undefined, 3)].join()"), "0,1,3");
    assert_eq!(eval("function f({ x } = {}, n = arguments.length) { return n; } [f(), f({}), f({}, undefined, 0)].join()"), "0,1,3");
    assert_eq!(eval("function f(a, ...r) { return arguments.length + ':' + r.length; } f(1, 2, 3)"), "3:2");
}

#[test]
fn an_arrow_function_reads_the_count_of_the_function_around_it() {
    assert_eq!(eval("function f() { return (() => arguments.length)(1, 2, 3, 4); } f(1)"), "1");
    assert_eq!(eval("function f() { var g = () => () => arguments.length; return g; } f(1, 2)()()"), "2");
    assert_eq!(eval("function f(a = () => arguments.length) { return a(); } f(undefined, 2, 3)"), "3");
    // An inner function that is not an arrow function has its own count.
    assert_eq!(eval("function f() { function g() { return arguments.length; } return g() + ',' + arguments.length; } f(1, 2)"), "0,2");
    // Outside of a function, `arguments` is a global name.
    assert_eq!(eval("var arguments = { length: 7 }; (() => arguments.length)()"), "7");
}

#[test]
fn a_generator_and_an_async_function_keep_the_count() {
    assert_eq!(eval("function* g() { yield 0; yield arguments.length; } var it = g(1, 2); it.next(); it.next().value"), "2");
    assert_eq!(eval("function* g(a = arguments.length) { yield a; yield arguments.length; } var it = g(undefined, 5); it.next().value + ',' + it.next().value"), "2,2");
    assert_eq!(eval_jobs("var out; async function f() { await 0; await 1; return arguments.length; } f(1, 2, 3).then(v => out = v)"), "3");
    assert_eq!(eval_jobs("var out; async function f(a = arguments.length) { await 0; return a + ',' + (() => arguments.length)(); } f(undefined, 1).then(v => out = v)"), "2,2");
    assert_eq!(eval_jobs("var out = []; async function* g() { await 0; yield arguments.length; } g(1, 2, 3, 4).next().then(r => out = r.value)"), "4");
}

#[test]
fn other_uses_make_the_arguments_object() {
    // A write of the length changes the object, and a later read sees the new value.
    assert_eq!(eval("function f() { arguments.length = 5; return arguments.length; } f(1)"), "5");
    assert_eq!(eval("function f() { arguments.length += 2; return arguments.length; } f(1)"), "3");
    assert_eq!(eval("function f() { arguments.length++; return arguments.length; } f(1)"), "2");
    assert_eq!(eval("function f() { [arguments.length] = [8]; return arguments.length; } f(1)"), "8");
    assert_eq!(eval("function f() { for (arguments.length of [6]); return arguments.length; } f(1)"), "6");
    assert_eq!(eval("function f() { var d = delete arguments.length; return d + ',' + arguments.length; } f(1)"), "true,undefined");
    assert_eq!(eval("'use strict'; function f() { delete arguments.length; return arguments.length; } f(1)"), "undefined");
    assert_eq!(eval("function f() { Object.defineProperty(arguments, 'length', { value: 'x' }); return arguments.length; } f(1)"), "x");
    assert_eq!(eval("function f() { return arguments[0] + arguments.length; } f(10, 2)"), "12");
    assert_eq!(eval("function f() { return (() => arguments)().length; } f(1, 2)"), "2");
    // An arrow function that changes the length.
    assert_eq!(eval("function f() { (() => { arguments.length = 4; })(); return arguments.length; } f(1)"), "4");
    // A call of `arguments.length` gets the arguments object as `this`.
    assert_eq!(eval("function f() { try { arguments.length(); } catch (e) { return e instanceof TypeError; } } f()"), "true");
    assert_eq!(eval("function f() { try { new arguments.length(); } catch (e) { return e instanceof TypeError; } } f()"), "true");
    // A call of a method of the count is a read of the count.
    assert_eq!(eval("Number.prototype.t = function () { return typeof this + this; }; function f() { return arguments.length.t(); } f(1)"), "object1");
}

#[test]
fn a_direct_eval_and_with_make_the_arguments_object() {
    assert_eq!(eval("function f() { return eval('arguments').length + arguments.length; } f(1, 2)"), "4");
    assert_eq!(eval("function f() { eval('arguments.length = 9'); return arguments.length; } f(1)"), "9");
    assert_eq!(eval("function f() { return (() => eval('arguments.length'))() + arguments.length; } f(1)"), "2");
    // An eval in an inner function sees its own `arguments`.
    assert_eq!(eval("function f() { function g() { return eval('arguments.length'); } return g(1, 2, 3) + ',' + arguments.length; } f(1)"), "3,1");
    assert_eq!(eval("function f() { with ({ arguments: { length: 'w' } }) { return arguments.length; } } f(1)"), "w");
    assert_eq!(eval("function f() { with ({}) { return arguments.length; } } f(1, 2)"), "2");
    // A `with` around the function does not hide the `arguments` of the function.
    assert_eq!(eval("with ({ arguments: 0 }) { (function () { return arguments.length + (() => arguments.length)(); })(1, 2); }"), "4");
}

#[test]
fn a_binding_with_the_name_arguments() {
    assert_eq!(eval("function f(arguments) { return arguments.length; } f('abc')"), "3");
    assert_eq!(eval("function f() { var arguments; return arguments.length; } f(1, 2)"), "2");
    assert_eq!(eval("function f() { var arguments = 'abcd'; return arguments.length; } f(1)"), "4");
    assert_eq!(eval("function f() { let arguments = 'ab'; return arguments.length; } f(1, 2, 3)"), "2");
    assert_eq!(eval("function f() { function arguments() {} return arguments.length; } f(1, 2, 3)"), "0");
    assert_eq!(eval("function f() { { let arguments = []; } return arguments.length; } f(1, 2, 3)"), "3");
    assert_eq!(eval("function f() { return ((arguments) => arguments.length)('abcde'); } f(1)"), "5");
    assert_eq!(eval("function f() { try { throw 'xy'; } catch (arguments) { return arguments.length; } } f(1)"), "2");
}

#[test]
fn mapped_arguments_in_sloppy_mode() {
    assert_eq!(eval("function f(a) { arguments[0] = 5; return a + ',' + arguments.length; } f(1, 2)"), "5,2");
    assert_eq!(eval("function f(a) { a = 7; return arguments[0] + ',' + arguments.length; } f(1)"), "7,1");
}

/// A read of `arguments.length` makes no heap item. A read of `arguments[0]` makes the arguments object.
#[test]
fn the_count_makes_no_object() {
    let mut e = Engine::new();
    e.eval_script(
        "function count() { return arguments.length; }
         function first() { return arguments[0]; }
         function arrowCount() { return (() => arguments.length)(); }
         function arrowFirst() { return (() => arguments[0])(); }
         function run(f) { for (let i = 0; i < 1000; i++) f(1, 2, 3); }
         0",
    )
    .unwrap();
    let mut grew = |f: &str| {
        // The first run compiles the script and makes its names.
        e.eval_script(&format!("run({f})")).unwrap();
        e.gc();
        let (before, collections) = (e.heap_size(), e.gc_count());
        e.eval_script(&format!("run({f})")).unwrap();
        // A collection in the loop (`GLORIA_GC_STRESS`) frees the objects.
        (e.heap_size().saturating_sub(before), e.gc_count() == collections)
    };
    let (count, _) = grew("count");
    let (first, first_all) = grew("first");
    let (arrow_count, _) = grew("arrowCount");
    let (arrow_first, arrow_all) = grew("arrowFirst");
    assert!(count < 50, "count: {count}");
    if first_all {
        assert!(first >= 1000, "first: {first}");
    }
    // Each call of the two arrow functions makes the closure and the box of the variable.
    if arrow_all {
        assert!(arrow_first >= arrow_count + 1000, "arrow: {arrow_count}, {arrow_first}");
    }
}
