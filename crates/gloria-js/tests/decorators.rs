//! Decorators (TC39 proposal-decorators, stage 3) and decorator metadata: replacement values, `context.access`,
//! `context.addInitializer`, `context.metadata`, and the order of the steps.
//!
//! The expected order comes from the spec text of the proposal (ecma262 pull request 2417), ClassDefinitionEvaluation:
//! the decorators of the static methods, getters, setters, and accessors, then those of the instance, then the
//! static fields, then the instance fields, then the class. Each element in source order, and its decorators from
//! the last to the first. The initializers of a field run from the first decorator to the last, as the helpers of
//! TypeScript (`__esDecorate`, `__runInitializers`) and Babel (`applyDecs2311`) do.

use gloria_js::Engine;

fn eval(src: &str) -> String {
    Engine::new().eval_script(src).unwrap_or_else(|e| panic!("{src}: {e:?}"))
}

#[test]
fn method_getter_and_setter_replacements() {
    let wrap = "function wrap(v, c) { return function (...a) { return c.name + ':' + v.apply(this, a); }; }";
    assert_eq!(eval(&format!("{wrap} class C {{ @wrap m() {{ return 1; }} @wrap static s() {{ return 2; }} }} new C().m() + ' ' + C.s()")), "m:1 s:2");
    // The replacement is the value of the property. The attributes stay.
    assert_eq!(
        eval(&format!("{wrap} class C {{ @wrap m() {{}} }} var d = Object.getOwnPropertyDescriptor(C.prototype, 'm'); [d.writable, d.enumerable, d.configurable, d.value.name === ''].join()")),
        "true,false,true,true"
    );
    // Private methods.
    assert_eq!(
        eval(&format!("{wrap} class C {{ @wrap #m() {{ return 1; }} @wrap static #s() {{ return 2; }} t() {{ return this.#m() + ' ' + C.#s(); }} }} new C().t()")),
        "#m:1 #s:2"
    );
    // Getters and setters, public and private.
    let src = "var log = []; \
        function g(v, c) { return function () { return 'g' + v.call(this); }; } \
        function s(v, c) { return function (x) { log.push('s' + x); v.call(this, x); }; } \
        class C { @g get a() { return 1; } @s set a(x) { log.push('a' + x); } \
                  @g get #b() { return 2; } @s set #b(x) { log.push('b' + x); } \
                  @g static get c() { return 3; } \
                  t() { this.#b = 5; return this.#b; } } \
        var o = new C(); o.a = 4; [o.a, o.t(), C.c, log.join()].join(' ')";
    assert_eq!(eval(src), "g1 g2 g3 s4,a4,s5,b5");
    // `undefined` keeps the value. Each decorator gets the value of the decorator after it.
    assert_eq!(
        eval("var r = []; function k(v) { r.push(v.name); } function w(v) { r.push(v.name); return function w2() { return 'w' + v(); }; } class C { @k @w m() { return 1; } } [r.join(), new C().m()].join(' ')"),
        "m,w2 w1"
    );
    // An element with the same key later in the class wins, as without decorators.
    assert_eq!(eval("function w(v) { return () => 'w'; } class C { @w m() { return 1; } m() { return 2; } } new C().m()"), "2");
    assert_eq!(eval("function w(v) { return () => 'w'; } class C { m() { return 2; } @w m() { return 1; } } new C().m()"), "w");
    assert_eq!(eval("function w(v) { return () => 'w'; } class C { @w get x() { return 1; } set x(v) {} } var d = Object.getOwnPropertyDescriptor(C.prototype, 'x'); d.get() + typeof d.set"), "wfunction");
    // The order of the properties is the order of the source.
    assert_eq!(eval("function w(v) { return () => 'w'; } class C { @w a() {} b() {} @w static c() {} static d() {} } Object.getOwnPropertyNames(C.prototype).join() + ' ' + Object.getOwnPropertyNames(C).join()"), "constructor,a,b length,name,prototype,c,d");
    for bad in ["1", "{}", "null", "'s'"] {
        for element in ["m() {}", "get m() {}", "set m(v) {}", "#m() {}", "static m() {}"] {
            let src = format!("try {{ class C {{ @(() => ({bad})) {element} }} 'no error' }} catch (e) {{ e.constructor.name }}");
            assert_eq!(eval(&src), "TypeError", "{src}");
        }
    }
}

#[test]
fn field_initializers() {
    // The original initial value goes to the initializer of the first decorator, then to the next one.
    let src = "function a(v, c) { return function (x) { return x + '|a' + typeof this; }; } \
               function b(v, c) { return x => x + '|b'; } \
               class C { @a @b x = 1; @a @b static y = 2; @a @b #z = 3; @b w; z() { return this.#z; } } \
               var o = new C(); [o.x, C.y, o.z(), o.w].join(' ')";
    assert_eq!(eval(src), "1|aobject|b 2|afunction|b 3|aobject|b undefined|b");
    // The value of the decorator is undefined. A function that a field initializer returns keeps its name.
    assert_eq!(eval("var r; class C { @((v, c) => { r = v; }) x = function () {}; } [r, new C().x.name].join()"), ",x");
    // Each instance runs the initializers again.
    assert_eq!(eval("var n = 0; class C { @(() => x => x + ++n) x = 0; } new C().x + new C().x"), "3");
    for bad in ["1", "{}", "null"] {
        let src = format!("try {{ class C {{ @(() => ({bad})) x }} 'no error' }} catch (e) {{ e.constructor.name }}");
        assert_eq!(eval(&src), "TypeError", "{src}");
    }
}

#[test]
fn accessor_replacements() {
    let src = "var log = []; \
        function d(v, c) { return { get() { return 'g' + v.get.call(this); }, set(x) { log.push(x); v.set.call(this, x * 10); }, init(x) { return x + 1; } }; } \
        class C { @d accessor a = 1; @d static accessor b = 2; @d accessor #c = 3; t() { this.#c = 4; return this.#c; } } \
        var o = new C(); var r = [o.a, C.b]; o.a = 5; r.push(o.a, o.t(), log.join()); r.join(' ')";
    assert_eq!(eval(src), "g2 g3 g50 g40 5,4");
    assert_eq!(
        eval("function d(v) { return { get() { return 'g' + v.get.call(this); }, init: x => x + 1 }; } class C { @d static accessor #e = 4; static e() { return C.#e; } } C.e()"),
        "g5"
    );
    // The init functions of the decorators run from the first decorator to the last.
    assert_eq!(eval("function d(n) { return () => ({ init: x => x + n }); } class C { @d('a') @d('b') accessor x = 0; } new C().x"), "0ab");
    // A part that is missing stays.
    assert_eq!(eval("class C { @(() => ({})) accessor x = 1; @(v => ({ get: v.get })) accessor y = 2; } var o = new C(); o.y = 3; o.x + ' ' + o.y"), "1 3");
    for bad in ["1", "'s'", "{ get: 1 }", "{ set: {} }", "{ init: null }"] {
        let src = format!("try {{ class C {{ @(() => ({bad})) accessor x }} 'no error' }} catch (e) {{ e.constructor.name }}");
        assert_eq!(eval(&src), "TypeError", "{src}");
    }
}

#[test]
fn class_replacements() {
    // The binding in the class and outside of the class is the new class. Static fields and static blocks run with
    // the new class as `this`.
    // The static fields are on the new class: the spec reassigns F before it initializes them (TypeScript puts them
    // on the old class).
    let src = "var self; function d(C, c) { return class extends C { static tag = 'new'; }; } \
        @d class C { static f = 'field'; static s = this; static { self = this; } static get() { return C; } } \
        var Old = Object.getPrototypeOf(C); \
        [C.f, Object.hasOwn(Old, 'f'), C.tag, C.get() === C, C.s === C, self === C].join()";
    assert_eq!(eval(src), "field,false,new,true,true,true");
    assert_eq!(eval("var E = @(() => function f() {}) class {}; E.name"), "f");
    // The decorators of the class run last first. Each gets the result of the one after it.
    assert_eq!(eval("var r = []; function d(n) { return (C) => { r.push(n + C.name); return function X() {}; }; } @d('a') @d('b') class C {} r.join()"), "bC,aX");
    for bad in ["1", "{}", "null", "'s'"] {
        let src = format!("try {{ @(() => ({bad})) class C {{}} 'no error' }} catch (e) {{ e.constructor.name }}");
        assert_eq!(eval(&src), "TypeError", "{src}");
    }
}

#[test]
fn initializer_order() {
    let src = "var log = []; \
        function d(name) { return (v, c) => { \
            log.push('dec ' + name); \
            c.addInitializer(function () { log.push('init ' + name + ' ' + (typeof this === 'function' ? 'C' : 'inst')); }); \
            if (c.kind === 'field') return x => { log.push('field-init ' + name); return x; }; \
            if (c.kind === 'accessor') return { init(x) { log.push('acc-init ' + name); return x; } }; \
        }; } \
        @d('class') class C { \
            @d('m') m() {} \
            @d('sm') static sm() {} \
            @d('f') f = log.push('f value'); \
            @d('sf') static sf = log.push('sf value'); \
            @d('a') accessor a = log.push('a value'); \
            @d('sa') static accessor sa = log.push('sa value'); \
            @d('g') get #g() { return 1; } \
            static { log.push('block'); } \
            constructor() { log.push('ctor body'); } \
        } \
        log.push('new'); new C(); log.join('\\n')";
    let expected = [
        "dec sm",
        "dec sa",
        "dec m",
        "dec a",
        "dec g",
        "dec sf",
        "dec f",
        "dec class",
        "init sm C",
        "sf value",
        "field-init sf",
        "init sf C",
        "sa value",
        "acc-init sa",
        "init sa C",
        "block",
        "init class C",
        "new",
        "init m inst",
        "init g inst",
        "f value",
        "field-init f",
        "init f inst",
        "a value",
        "acc-init a",
        "init a inst",
        "ctor body",
    ];
    assert_eq!(eval(src), expected.join("\n"));
    // The initializers of one element run in the order of the calls of addInitializer: the last decorator first.
    assert_eq!(
        eval("var log = []; function d(n) { return (v, c) => { c.addInitializer(() => log.push(n + 1)); c.addInitializer(() => log.push(n + 2)); }; } class C { @d('a') @d('b') m() {} } new C(); log.join()"),
        "b1,b2,a1,a2"
    );
    // A derived class runs its method initializers after super().
    assert_eq!(
        eval("var log = []; class A { constructor() { log.push('A'); } } class B extends A { @((v, c) => c.addInitializer(() => log.push('init'))) m() {} x = log.push('x'); constructor() { log.push('before'); super(); log.push('after'); } } new B(); log.join()"),
        "before,A,init,x,after"
    );
    // A class with only a decorated method runs the initializer for each instance.
    assert_eq!(eval("var n = 0; class C { @((v, c) => c.addInitializer(function () { n++; })) m() {} } new C(); new C(); n"), "2");
    // The initializers of the instance see the private methods.
    assert_eq!(eval("var r; class C { #p() { return 7; } @((v, c) => c.addInitializer(function () { r = this.#p(); })) m() {} } new C(); r"), "7");
}

#[test]
fn add_initializer_errors() {
    // After the decorator returns, addInitializer throws.
    assert_eq!(
        eval("var ctx; class C { @((v, c) => { ctx = c; }) m() {} } try { ctx.addInitializer(() => {}); 'no error' } catch (e) { e.constructor.name }"),
        "TypeError"
    );
    assert_eq!(eval("var ctx; @((v, c) => { ctx = c; }) class C {} try { ctx.addInitializer(() => {}); 'no error' } catch (e) { e.constructor.name }"), "TypeError");
    // The context of an earlier decorator of the same element is finished too.
    assert_eq!(
        eval("var ctx, r; class C { @((v, c) => { try { ctx.addInitializer(() => {}); } catch (e) { r = e.constructor.name; } }) @((v, c) => { ctx = c; }) m() {} } r"),
        "TypeError"
    );
    for bad in ["1", "{}", "null", "undefined"] {
        let src = format!("try {{ class C {{ @((v, c) => c.addInitializer({bad})) m() {{}} }} 'no error' }} catch (e) {{ e.constructor.name }}");
        assert_eq!(eval(&src), "TypeError", "{src}");
    }
    assert_eq!(eval("var f; class C { @((v, c) => { f = c.addInitializer; }) m() {} } [f.name, f.length].join()"), "addInitializer,1");
    // An initializer that throws stops the class definition or the construction.
    assert_eq!(eval("try { @((v, c) => c.addInitializer(() => { throw 'e'; })) class C {} } catch (e) { e }"), "e");
    assert_eq!(eval("class C { @((v, c) => c.addInitializer(() => { throw 'e'; })) m() {} } try { new C(); } catch (e) { e }"), "e");
}

#[test]
fn context_objects() {
    let src = "var r = []; function d(v, c) { r.push(Object.keys(c).join() + ':' + (c.access ? Object.keys(c.access).join() : '')); } \
        @d class C { @d m() {} @d get g() {} @d set s(v) {} @d f; @d accessor a; }";
    assert_eq!(
        eval(&format!("{src} r.join(' ')")),
        "kind,access,static,private,name,addInitializer,metadata:get,has \
         kind,access,static,private,name,addInitializer,metadata:get,has \
         kind,access,static,private,name,addInitializer,metadata:set,has \
         kind,access,static,private,name,addInitializer,metadata:get,set,has \
         kind,access,static,private,name,addInitializer,metadata:get,set,has \
         kind,name,addInitializer,metadata:"
    );
    // Each decorator gets a new context object. The name of a symbol key is the symbol.
    assert_eq!(eval("var s = Symbol('k'), r = []; class C { @((v, c) => { r.push(c); }) @((v, c) => { r.push(c); }) [s]() {} } (r[0] !== r[1]) + ' ' + (r[0].name === s)"), "true true");
    assert_eq!(eval("var a; class C { @((v, c) => { a = c.access; }) m() {} } [a.get.name, a.get.length, a.has.name, a.has.length].join()"), ",1,has,1");
    assert_eq!(eval("var a; class C { @((v, c) => { a = c.access; }) x; } [a.set.name, a.set.length].join()"), ",2");
}

#[test]
fn access_public() {
    let src = "var a = {}; function d(v, c) { a[c.name] = c.access; } \
        class C { @d x = 1; @d m() { return 'm'; } @d get g() { return this.x; } @d set s(v) { this.x = v; } @d accessor y = 2; @d static z = 3; } \
        var o = new C(), p = { x: 9 }; \
        a.x.set(o, 4); a.s.set(o, 5); a.y.set(o, 6); \
        [a.x.get(o), a.x.get(p), a.x.has(o), a.x.has({}), a.m.get(o)(), a.g.get(o), a.y.get(o), a.z.get(C), a.z.has(C), a.m.has(Object.create(o))].join()";
    assert_eq!(eval(src), "5,9,true,false,m,5,6,3,true,true");
    // The object must be an object.
    for call in ["a.get(1)", "a.set(1, 2)", "a.has(1)", "a.get(undefined)"] {
        let src = format!("var a; class C {{ @((v, c) => {{ a = c.access; }}) x; }} try {{ {call}; 'no error' }} catch (e) {{ e.constructor.name }}");
        assert_eq!(eval(&src), "TypeError", "{src}");
    }
    // Set throws in strict mode when the write fails.
    assert_eq!(eval("var a; class C { @((v, c) => { a = c.access; }) x; } var o = Object.freeze({ x: 1 }); try { a.set(o, 2); 'no error' } catch (e) { e.constructor.name }"), "TypeError");
}

#[test]
fn access_private() {
    let src = "var a = {}; function d(v, c) { a[c.name] = c.access; } \
        class C { @d #x = 1; @d #m() { return 'm' + this.#x; } @d get #g() { return this.#x; } @d set #s(v) { this.#x = v; } @d accessor #y = 2; @d static #z = 3; @d static #sm() { return 'sm'; } } \
        var o = new C(); \
        a['#x'].set(o, 4); var r = [a['#x'].get(o), a['#m'].get(o).call(o), a['#g'].get(o)]; a['#s'].set(o, 5); a['#y'].set(o, 6); \
        r.push(a['#x'].get(o), a['#y'].get(o), a['#z'].get(C), a['#sm'].get(C)(), a['#x'].has(o), a['#x'].has({}), a['#m'].has(o), a['#m'].has(C), a['#z'].has(C), a['#z'].has(o)); \
        r.join()";
    assert_eq!(eval(src), "4,m4,4,5,6,3,sm,true,false,true,false,true,false");
    // A wrong object fails the brand check.
    for (name, call) in [("#x", "get({})"), ("#x", "set({}, 1)"), ("#m", "get({})"), ("#g", "get({})"), ("#s", "set({}, 1)"), ("#y", "get(C)"), ("#z", "get(new C())")] {
        let src = format!(
            "var a = {{}}; function d(v, c) {{ a[c.name] = c.access; }} \
             class C {{ @d #x; @d #m() {{}} @d get #g() {{}} @d set #s(v) {{}} @d accessor #y; @d static #z; }} \
             try {{ a['{name}'].{call}; 'no error' }} catch (e) {{ e.constructor.name }}"
        );
        assert_eq!(eval(&src), "TypeError", "{src}");
    }
    // A private method cannot be written; a getter without a setter neither.
    assert_eq!(eval("var a; class C { @((v, c) => { a = c.access; }) #m() {} } Object.keys(a).join()"), "get,has");
    // The access object of a replaced method gives the replacement.
    assert_eq!(eval("var a; class C { @((v, c) => { a = c.access; return () => 'new'; }) #m() { return 'old'; } } a.get(new C())()"), "new");
}

#[test]
fn metadata() {
    let src = "function meta(k, v) { return (_, c) => { c.metadata[k] = v; }; } \
        var all = []; function keep(_, c) { all.push(c.metadata); } \
        @meta('a', 'x') @keep class C { @meta('b', 'y') @keep m() {} @keep static f; } \
        class D extends C { @meta('b', 'z') m() {} } \
        class E extends D {} \
        var m = C[Symbol.metadata], d = Object.getOwnPropertyDescriptor(C, Symbol.metadata); \
        [m.a, m.b, all.length, all.every(x => x === m), Object.getPrototypeOf(m) === null, \
         D[Symbol.metadata].a, D[Symbol.metadata].b, Object.getPrototypeOf(D[Symbol.metadata]) === m, \
         E[Symbol.metadata] === D[Symbol.metadata], Object.hasOwn(E, Symbol.metadata), \
         d.writable, d.enumerable, d.configurable].join()";
    assert_eq!(eval(src), "x,y,3,true,true,x,z,true,true,false,true,false,true");
    // A class without decorators has no metadata of its own.
    assert_eq!(eval("class C {} C[Symbol.metadata]"), "undefined");
    // The metadata is on the class that the class decorators return.
    assert_eq!(eval("var old; @((C) => { old = C; return class {}; }) class C { @(() => {}) m() {} } [typeof C[Symbol.metadata], Object.hasOwn(old, Symbol.metadata)].join()"), "object,false");
    // The parent of the metadata object is the metadata of the parent class. `extends null` has none.
    assert_eq!(eval("var m; class C extends null { @((v, c) => { m = c.metadata; }) static f; } Object.getPrototypeOf(m)"), "null");
    assert_eq!(eval("function P() {} P[Symbol.metadata] = 1; try { class C extends P { @(() => {}) m() {} } 'no error' } catch (e) { e.constructor.name }"), "TypeError");
    assert_eq!(eval("var got = 0; class P {} Object.defineProperty(P, Symbol.metadata, { get() { got++; return null; } }); class C extends P { @(() => {}) m() {} } got"), "1");
    assert_eq!(eval("[typeof Symbol.metadata, Symbol.metadata.description, Object.getOwnPropertyDescriptor(Symbol, 'metadata').writable].join()"), "symbol,Symbol.metadata,false");
}

#[test]
fn receiver_of_decorators() {
    // A decorator that is a member expression gets the object as `this`.
    assert_eq!(eval("var r = []; var o = { d() { r.push(this === o); }, n: { e() { r.push(this === o.n); } } }; class C { @o.d @o.n.e m() {} @(o.d) x; } r.join()"), "true,true,true");
    assert_eq!(eval("var r; var o = { f() { return function () { 'use strict'; r = this; }; } }; class C { @o.f() m() {} } r"), "undefined");
    assert_eq!(eval("var r; class A { static #d() { r = this; } static t() { class C { @A.#d m() {} } } } A.t(); r === A"), "true");
    assert_eq!(eval("var r; var o = { d() { r = this; } }; @o.d class C {} r === o"), "true");
}
