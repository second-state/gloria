//! The parameters with default values have a scope of their own: a function in a default value does not see the
//! variables of the body (ECMA-262, FunctionDeclarationInstantiation). Node gives the same results.

use gloria_js::Engine;

/// Each case: the body of a function, and the result of its call.
const CASES: &[(&str, &str)] = &[
    // Var init.
    (r#"function f(a,b=()=>a){var a=2;return b()+','+a} return f(1)"#, "1,2"),
    // Keeps value.
    (r#"function f(a,b=()=>a){var a;return a} return f(1)"#, "1"),
    // Fn decl.
    (r#"function f(a,b=()=>a){function a(){return 9} return b()+','+a()} return f(1)"#, "1,9"),
    // Param writes.
    (r#"function f(a,b=()=>{a=5}){var a; b(); return a} return f(1)"#, "1"),
    // No var: shared.
    (r#"function f(a,b=()=>{a=5}){b(); return a} return f(1)"#, "5"),
    // No var: body write.
    (r#"function f(a,b=()=>a){a=7; return b()} return f(1)"#, "7"),
    // Pattern.
    (r#"function f({a},b=()=>a){var a=2;return b()+','+a} return f({a:1})"#, "1,2"),
    // Rest.
    (r#"function f(b=()=>a,...a){var a=2;return b().length+','+a} return f(undefined,1,2)"#, "2,2"),
    // Arrow.
    (r#"const f=(a,b=()=>a)=>{var a=2;return b()+','+a}; return f(1)"#, "1,2"),
    // Strict.
    (r#"'use strict';const f=function(a,b=()=>a){var a=2;return b()+','+a}; return f(1)"#, "1,2"),
    // Default uses outer name.
    (r#"var x='o';function f(b=()=>x){var x='i';return b()+x} return f()"#, "oi"),
    // Typeof outer.
    (r#"function f(b=()=>typeof zz){var zz=1;return b()+zz} return f()"#, "undefined1"),
    // Fn decl outer.
    (r#"var x='o';function f(b=()=>x){function x(){} return b()+typeof x} return f()"#, "ofunction"),
    // Let outer.
    (r#"var x='o';function f(b=()=>x){let x='i';return b()+x} return f()"#, "oi"),
    // Block fn outer.
    (r#"var x='o';function f(b=()=>x){{function x(){}} return b()+typeof x} return f()"#, "ofunction"),
    // Generator.
    (r#"function* f(a,b=()=>a){var a=2;yield b()+','+a} return f(1).next().value"#, "1,2"),
    // Arguments var.
    (r#"function f(b=()=>arguments){var arguments=3;return b().length+','+arguments} return f(undefined,1)"#, "2,3"),
    // Arguments keeps.
    (r#"function f(b=()=>arguments){var arguments;return typeof arguments+(arguments===b())} return f()"#, "objecttrue"),
    // Arguments fn.
    (r#"function f(b=()=>arguments){function arguments(){} return typeof arguments+typeof b()} return f()"#, "functionobject"),
    // Two closures.
    (r#"function f(a,g=()=>a,s=v=>{a=v}){var a=2;s(3);return g()+','+a} return f(1)"#, "3,2"),
    // Body closure.
    (r#"function f(a,g=()=>a){var a=2;const h=()=>a;a=4;return g()+','+h()} return f(1)"#, "1,4"),
    // For var.
    (r#"function f(a,g=()=>a){for(var a=0;a<3;a++);return g()+','+a} return f(1)"#, "1,3"),
    // Class in default.
    (r#"function f(a,C=class{m(){return a}}){var a=2;return new C().m()+','+a} return f(1)"#, "1,2"),
    // Computed name.
    (r#"function f(a,o={g(){return a}}){var a=2;return o.g()+','+a} return f(1)"#, "1,2"),
    // Fn name.
    (r#"const h=function n(b=()=>typeof n){var n=1;return b()+n}; return h()"#, "function1"),
    // Block fn same param.
    (r#"function f(a,b=()=>a){{function a(){}} return typeof a+b()} return f(1)"#, "number1"),
    // Eval in default.
    (r#"function f(a,b=()=>eval('a')){var a=2;return b()+','+a} return f(1)"#, "1,2"),
    // Eval in body.
    (r#"function f(a,b=()=>a){var a=2;return b()+','+eval('a')} return f(1)"#, "1,2"),
    // Method.
    (r#"return ({f(a,b=()=>a){var a=2;return b()+','+a}}).f(1)"#, "1,2"),
    // Nested default.
    (r#"function f(a,b=(c=()=>a)=>c()){var a=2;return b()+','+a} return f(1)"#, "1,2"),
    // Direct default.
    (r#"function f(a,b=a){var a=2;return b+','+a} return f(1)"#, "1,2"),
    // Mutual.
    (r#"function f(a=()=>b,b=1){var b=2;return a()+','+b} return f()"#, "1,2"),
    // Derived this.
    (r#"class A{constructor(a,b=()=>a+typeof this){var a=2;this.r=b()+a}} return new A(1).r"#, "1object2"),
    // Eval var in default.
    (r#"var x='o';function f(b=eval('var x="e"'),g=()=>x){var x='i';return g()+x} return f()"#, "ei"),
    // Eval var in default, no body var.
    (r#"var x='o';function f(b=eval('var x="e"')){return x} return f()"#, "e"),
    // Body eval var.
    (r#"var x='o';function f(g=()=>x){eval('var x="i"');return g()+x} return f()"#, "oi"),
    // Async.
    (r#"let r;async function f(a,b=()=>a){var a=2;r=b()+','+a} f(1);return r"#, "1,2"),
    // A function in a pattern.
    (r#"function f({a, g = () => a}) { var a = 2; return g() + ',' + a } return f({a: 1})"#, "1,2"),
    // A function in the pattern of the rest parameter.
    (r#"function f(...[a, g = () => a]) { var a = 2; return g() + ',' + a } return f(1)"#, "1,2"),
    // A field of a class.
    (r#"function f(a, C = class { x = a; static y = () => a }) { var a = 2; return new C().x + ',' + C.y() + ',' + a } return f(1)"#, "1,1,2"),
    // The count of the arguments.
    (r#"function f(b = () => arguments.length) { function arguments() {} return arguments.length + ',' + b() } return f(undefined, 1)"#, "0,2"),
    // The count of the arguments and a variable.
    (r#"function f(b = () => arguments.length) { var arguments; return arguments.length + ',' + b() } return f(undefined, 1)"#, "2,2"),
    // Eval code in the body makes a variable with the name of a parameter.
    (r#"function f(a, g = () => a) { eval('var a = 2'); return g() + ',' + a } return f(1)"#, "1,2"),
    // Eval code in the body writes a parameter.
    (r#"function f(a, g = () => a) { eval('a = 2'); return g() + ',' + a } return f(1)"#, "2,2"),
    // Eval code in the body writes a variable of the body.
    (r#"function f(a, g = () => a) { var a; eval('a = 2; var a = 3'); return g() + ',' + a } return f(1)"#, "1,3"),
    // Eval code makes a function.
    (r#"function f(a, g = () => a) { eval('function a() {}'); return g() + ',' + typeof a } return f(1)"#, "1,function"),
    // Eval code in the two scopes.
    (r#"var x = 'o'; function f(g = () => x, h = eval('var x = 1')) { var before = x; eval('var x = 2'); return g() + ',' + before + ',' + x + ',' + delete x + ',' + x } return f()"#, "1,1,2,true,1"),
    // Eval code and a lexical declaration.
    (r#"function f(a, g = () => a) { let b = 1; try { eval('var b = 2') } catch (e) { return e.name + g() } } return f(1)"#, "SyntaxError1"),
    // A function in a block, and eval code.
    (r#"function f(a, g = () => a) { eval(''); { function h() { return a } } a = 3; return g() + ',' + h() } return f(1)"#, "3,3"),
    // A function in a block with the name of an outer variable, and eval code.
    (r#"var x = 'o'; function f(g = () => x) { eval(''); { function x() {} } return g() + ',' + typeof x } return f()"#, "o,function"),
    // Eval code in a function of the body.
    (r#"function f(a, g = () => a) { var a = 2; return (() => eval('a'))() + ',' + g() } return f(1)"#, "2,1"),
    // Eval code in an arrow function of a default value makes a variable.
    (r#"function f(a, g = () => { eval('var a = 5'); return a }) { var a = 2; return g() + ',' + a } return f(1)"#, "5,2"),
    // `with` and `finally`.
    (r#"function f(a, g = () => a) { var a = 2; eval(''); with ({ b: 3 }) { try { return a + b } finally { a = g() + a; globalThis.last = a } } } return f(1) + ',' + last"#, "5,3"),
    // The name of the function expression, and eval code.
    (r#"return (function n(g = () => typeof n) { var n = 1; eval(''); return g() + ',' + n })()"#, "function,1"),
    // Two calls have two scopes.
    (r#"function f(a, g = () => a++) { var a = 9; return () => g() + ',' + a++ } const p = f(1), q = f(5); p(); return p() + ',' + q()"#, "2,10,5,9"),
    // A generator with eval code.
    (r#"function* f(a, g = () => a) { var a = 2; eval('var c = 4'); yield g() + ',' + a + ',' + c } return f(1).next().value"#, "1,2,4"),
    // A default value in a pattern reads a parameter that has no value yet.
    (r#"function f({a = a}) {} try { f({}) } catch (e) { return e.name }"#, "ReferenceError"),
    (r#"function f({a = b, b}) {} try { f({}) } catch (e) { return e.name }"#, "ReferenceError"),
    (r#"function f(...[a = b, b]) {} try { f() } catch (e) { return e.name }"#, "ReferenceError"),
    (r#"function f({a, b = a, ...c}, [d = b] = []) { return a + b + c.x + d } return f({a: 1, x: 5})"#, "8"),
    // A function declaration with the name of the function expression is a new variable.
    (r#"return (function n() { n = 2; function n() {} return n })()"#, "2"),
    (r#"return (function n(g = () => n) { 'x'; function n() { return 3 } return (g() === n) + ',' + n() })()"#, "false,3"),
];

fn check(script: impl Fn(&str) -> String) {
    let mut bad = String::new();
    for (body, want) in CASES {
        let mut e = Engine::new();
        let got = match e.eval_script(&script(body)) {
            Ok(got) => got,
            Err(error) => format!("{error:?}"),
        };
        if got != *want {
            bad += &format!("\n{body}: {got}, not {want}");
        }
    }
    assert!(bad.is_empty(), "{bad}");
}

#[test]
fn a_default_value_does_not_see_the_variables_of_the_body() {
    check(|body| format!("(function () {{ {body} }})()"));
}

/// The same when the function is in a function that compiles at its first call.
#[test]
fn a_function_that_compiles_later_has_the_same_scopes() {
    let pad = "/* ".to_string() + &"x".repeat(200) + " */";
    check(|body| format!("function later() {{ {pad} {body} }} later()"));
}
