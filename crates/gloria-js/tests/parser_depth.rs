//! Deeply nested source: no stack overflow.
//!
//! The count limits of the parser (2000 levels, 10000 links of a chain) are the limits only on a large stack:
//! the tests of these limits run on a thread with a large stack, and they state its size (`guard`).
//! On a small stack, the stack guard is the limit. `tests/stack.rs` has those tests.

use gloria_js::parser::{parse_script, ParseError};

/// Run `f` on a thread with a stack of 256 MB.
fn on_large_stack(f: fn()) {
    const STACK: usize = 256 << 20;
    let run = move || {
        gloria_js::guard::set_stack_budget(STACK - (1 << 20));
        f()
    };
    std::thread::Builder::new().stack_size(STACK).spawn(run).expect("a thread").join().expect("the test");
}

fn nested(open: &str, mid: &str, close: &str, n: usize) -> String {
    format!("{}{}{}", open.repeat(n), mid, close.repeat(n))
}

fn is_syntax(src: &str) -> bool {
    matches!(parse_script(src, false), Err(ParseError::Syntax { .. }))
}

#[test]
fn nesting_of_1900_levels_parses() {
    on_large_stack(|| {
        for (open, mid, close) in [
            ("(", "1", ")"),
            ("[", "1", "]"),
            ("{", "", "}"),
            ("!", "1", ""),
            ("a = ", "1", ""),
            ("x ? 1 : ", "2", ""),
            ("if (x) ", ";", ""),
            ("f(", "1", ")"),
            ("x => ", "1", ""),
            ("new ", "X", ""),
            ("2 ** ", "2", ""),
            ("`${", "1", "}`"),
        ] {
            let src = nested(open, mid, close, 1900);
            assert!(parse_script(&src, false).is_ok(), "{open}{mid}{close}");
        }
        // These forms count as two or three levels for each level.
        for (open, mid, close) in [
            ("function f() { ", "", " }"),
            ("({a: ", "1", "})"),
            ("class C { static { ", "", " } }"),
            ("class C { m() { ", "", " } }"),
            ("for (x of y) { ", "", " }"),
            ("try { ", "", " } catch (e) {}"),
            ("switch (x) { case 1: ", "", " }"),
        ] {
            let src = nested(open, mid, close, 600);
            assert!(parse_script(&src, false).is_ok(), "{open}{mid}{close}");
            let src = nested(open, mid, close, 100_000);
            assert!(is_syntax(&src), "{open}{mid}{close}");
        }
    });
}

#[test]
fn destructuring_nesting_of_1900_levels_parses() {
    on_large_stack(|| {
        let src = format!("var {} = x;", nested("[", "a", "]", 1900));
        assert!(parse_script(&src, false).is_ok());
        let src = format!("{} = x;", nested("[", "a", "]", 1900));
        assert!(parse_script(&src, false).is_ok());
    });
}

#[test]
fn nesting_above_2000_levels_is_a_syntax_error() {
    on_large_stack(|| {
        for (open, mid, close) in [
            ("(", "1", ")"),
            ("[", "1", "]"),
            ("{", "", "}"),
            ("!", "1", ""),
            ("x ? 1 : ", "2", ""),
            ("if (x) ", ";", ""),
            ("x => ", "1", ""),
            ("new ", "X", ""),
            ("2 ** ", "2", ""),
            ("function f() { ", "", " }"),
        ] {
            let src = nested(open, mid, close, 100_000);
            assert!(is_syntax(&src), "{open}{mid}{close}");
        }
        let src = format!("var {} = x;", nested("[", "a", "]", 100_000));
        assert!(is_syntax(&src));
    });
}

#[test]
fn long_source_that_is_not_deep_parses() {
    on_large_stack(|| {
        // Each link of a chain is one more level in the syntax tree. The chain length has a limit: ten thousand.
        for unit in [" + 1", ".b", "()", "[0]", " || b", "`t`"] {
            let src = format!("x = a{};", unit.repeat(9_000));
            assert!(parse_script(&src, false).is_ok(), "{unit}");
            let src = format!("x = a{};", unit.repeat(200_000));
            assert!(is_syntax(&src), "{unit}");
        }
        // Chains that are not on the same path do not add up.
        let src = format!("x = [{}];", "a.b + c.d, ".repeat(50_000));
        assert!(parse_script(&src, false).is_ok());
        let src = format!("x = a{};", " + b.c.d".repeat(3_000));
        assert!(parse_script(&src, false).is_ok());
        let src = format!("x = 1{};", ", 1".repeat(200_000));
        assert!(parse_script(&src, false).is_ok());
        let labels = |n: usize| (0..n).map(|i| format!("l{i}: ")).collect::<String>();
        assert!(parse_script(&format!("{} x;", labels(1_900)), false).is_ok());
        assert!(is_syntax(&format!("{} x;", labels(100_000))));
        let src = "f();".repeat(200_000);
        assert!(parse_script(&src, false).is_ok());
    });
}
