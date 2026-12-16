//! The math functions of CSS Values 4 (`round()`, `sin()`, `pow()`, and the others), the numeric constants, the types
//! of a calculation, the serialization, and the units `lh`, `rlh`, `cap`, `ic`, `rex`, `rch`, `rcap`, and `ric`.

mod common;

use common::{harness, Harness};

/// A page with the element `e` in the element `p`, which is 200px wide with a font size of 20px and lines of 30px.
fn page() -> Harness {
    harness(
        "<!DOCTYPE html><style>html,body{margin:0} html{font-size:16px;line-height:20px}</style>\
         <div id=p style='width:200px;font-size:20px;line-height:30px'><div id=e></div></div>\
         <script>const e = document.getElementById('e');
         function probe(name, value) { e.style.cssText = ''; e.style.setProperty(name, value);
             const s = e.style.getPropertyValue(name); return s === '' ? 'not valid' : s + ' -> ' + getComputedStyle(e).getPropertyValue(name); }</script>",
    )
}

fn check(list: &[(&str, &str, &str)]) {
    let mut h = page();
    let mut bad = Vec::new();
    for (name, value, expected) in list {
        let got = h.page.eval(&format!("probe({name:?}, {value:?})")).unwrap_or_else(|e| panic!("{value}: {e}"));
        if got != *expected {
            bad.push(format!("{name}: {value}\n    expected {expected}\n    got      {got}"));
        }
        let supports = h.page.eval(&format!("CSS.supports({name:?}, {value:?})")).unwrap();
        assert_eq!(supports, (*expected != "not valid").to_string(), "{value}");
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

#[test]
fn a_sum_and_a_product_simplify() {
    check(&[
        ("width", "calc(1px + 2px)", "calc(3px) -> 3px"),
        ("width", "calc(2px + 1em)", "calc(1em + 2px) -> 22px"),
        ("width", "calc(10% + 2px + 1em)", "calc(10% + 1em + 2px) -> 42px"),
        ("width", "calc(2px - 1em)", "calc(-1em + 2px) -> 0px"),
        ("width", "calc(1em * 2)", "calc(2em) -> 40px"),
        ("width", "calc((1em + 2px) * 2)", "calc(2em + 4px) -> 44px"),
        ("width", "calc(1em + 1px*2 - 3em)", "calc(-2em + 2px) -> 0px"),
        ("width", "calc(1em + (2px + 3em))", "calc(4em + 2px) -> 82px"),
        ("width", "calc(1in + 1px)", "calc(97px) -> 97px"),
        ("width", "calc(min(1em, 2px) + 3px)", "calc(3px + min(1em, 2px)) -> 5px"),
        ("width", "calc(min(10%, 20px) / 2)", "calc(0.5 * min(10%, 20px)) -> 10px"),
        ("width", "calc(min(10%, 50px))", "min(10%, 50px) -> 20px"),
        ("width", "CALC( 1PX + 2EM )", "calc(2em + 1px) -> 41px"),
        ("transition-duration", "calc(1s + 500ms)", "calc(1.5s) -> 1.5s"),
        ("rotate", "calc(10deg + 0.25turn)", "calc(100deg) -> 100deg"),
        ("width", "clamp(none, 5px, 3px)", "calc(3px) -> 3px"),
        ("width", "clamp(1px, 5px, none)", "calc(5px) -> 5px"),
        ("width", "max(20%, 30%)", "max(20%, 30%) -> 60px"),
        ("margin-left", "calc(-1 * min(50%, 20px))", "calc(-1 * min(50%, 20px)) -> -20px"),
    ]);
}

#[test]
fn the_stepped_functions() {
    check(&[
        ("width", "round(10px, 3px)", "calc(9px) -> 9px"),
        ("width", "round(up, 10px, 3px)", "calc(12px) -> 12px"),
        ("width", "round(down, 100%, 7px)", "round(down, 100%, 7px) -> 196px"),
        ("width", "round(down, 100% - 3px, 10px)", "round(down, 100% - 3px, 10px) -> 190px"),
        ("width", "round(nearest, 10px, 4px)", "calc(12px) -> 12px"),
        ("width", "round(2.5em, 3px)", "round(2.5em, 3px) -> 51px"),
        ("margin-left", "round(-10px, 4px)", "calc(-8px) -> -8px"),
        ("margin-left", "round(to-zero, -10px, 3px)", "calc(-9px) -> -9px"),
        ("margin-left", "mod(-10px, 3px)", "calc(2px) -> 2px"),
        ("margin-left", "rem(-10px, 3px)", "calc(-1px) -> -1px"),
        ("width", "mod(100%, 30px)", "mod(100%, 30px) -> 20px"),
        ("width", "calc(2 * round(down, 25%, 7px))", "calc(2 * round(down, 25%, 7px)) -> 98px"),
        ("opacity", "round(0.6)", "calc(1) -> 1"),
        ("line-height", "round(up, 0.6, 0.2)", "calc(0.6) -> 12px"),
        ("width", "round(10px, 0px)", "calc(NaN * 1px) -> 0px"),
        ("width", "round(up, 10px, infinity * 1px)", "calc(infinity * 1px) -> 3.35544e+07px"),
        ("width", "round(10px, infinity * 1px)", "calc(0px) -> 0px"),
        ("margin-left", "mod(-10px, infinity * 1px)", "calc(NaN * 1px) -> 0px"),
        ("margin-left", "rem(-10px, infinity * 1px)", "calc(-10px) -> -10px"),
        // A length needs a step, and the two arguments have one type.
        ("width", "round(1.5px)", "not valid"),
        ("width", "round(nearest, 1.5)", "not valid"),
        ("width", "round(10px, 3)", "not valid"),
        ("width", "round(sideways, 10px, 3px)", "not valid"),
        ("width", "mod(10px)", "not valid"),
    ]);
}

#[test]
fn the_trigonometric_and_the_exponential_functions() {
    check(&[
        ("width", "calc(100px * sin(30deg))", "calc(50px) -> 50px"),
        ("opacity", "sin(30deg)", "calc(0.5) -> 0.5"),
        ("opacity", "cos(pi/3)", "calc(0.5) -> 0.5"),
        ("opacity", "tan(45deg)", "calc(1) -> 1"),
        ("opacity", "sin(pi)", "calc(0) -> 0"),
        ("rotate", "asin(0.5)", "calc(30deg) -> 30deg"),
        ("rotate", "acos(0.5)", "calc(60deg) -> 60deg"),
        ("rotate", "atan(1)", "calc(45deg) -> 45deg"),
        ("rotate", "atan2(1px, -1px)", "calc(135deg) -> 135deg"),
        ("width", "calc(1px * pow(2, 5))", "calc(32px) -> 32px"),
        ("width", "calc(1px * sqrt(16))", "calc(4px) -> 4px"),
        ("width", "hypot(3px, 4px)", "calc(5px) -> 5px"),
        ("width", "hypot(30%, 40%)", "hypot(30%, 40%) -> 100px"),
        ("width", "calc(1px * log(8, 2))", "calc(3px) -> 3px"),
        ("width", "calc(1px * log(e))", "calc(1px) -> 1px"),
        ("opacity", "calc(exp(0) / 4)", "calc(0.25) -> 0.25"),
        ("width", "pow(2px, 2)", "not valid"),
        ("opacity", "sin(1px)", "not valid"),
        ("opacity", "asin(1deg)", "not valid"),
        ("opacity", "log(1, 2, 3)", "not valid"),
    ]);
}

#[test]
fn the_sign_functions_and_the_constants() {
    check(&[
        ("width", "abs(-10px)", "calc(10px) -> 10px"),
        ("width", "abs(-10%)", "abs(-10%) -> 20px"),
        ("margin-left", "calc(1px * sign(-10px))", "calc(-1px) -> -1px"),
        ("width", "calc(100px * pi)", "calc(314.159px) -> 314.159px"),
        ("width", "calc(100px * E)", "calc(271.828px) -> 271.828px"),
        ("width", "calc(infinity * 1px)", "calc(infinity * 1px) -> 3.35544e+07px"),
        ("margin-left", "calc(-infinity * 1px)", "calc(-infinity * 1px) -> -3.35544e+07px"),
        ("width", "calc(NaN * 1px)", "calc(NaN * 1px) -> 0px"),
        ("width", "calc(1px / 0)", "calc(infinity * 1px) -> 3.35544e+07px"),
        ("opacity", "calc(1 / 0)", "calc(infinity) -> 1"),
        ("opacity", "calc(NaN)", "calc(NaN) -> 0"),
        ("width", "calc(size)", "not valid"),
        ("opacity", "pi", "not valid"),
    ]);
}

#[test]
fn a_calculation_has_a_type() {
    check(&[
        ("width", "calc(100px / 10px * 1em)", "calc(100px / 10px * 1em) -> 200px"),
        ("opacity", "calc(10px / 20px)", "calc(0.5) -> 0.5"),
        ("opacity", "calc(1em / 40px)", "calc(1em / 40px) -> 0.4"),
        ("opacity", "calc(50%)", "calc(50%) -> 0.5"),
        ("width", "calc(1px + 1)", "not valid"),
        ("width", "calc(1px * 1px)", "not valid"),
        ("width", "calc(1deg)", "not valid"),
        ("width", "calc(0)", "not valid"),
        ("width", "min(1px, 2)", "not valid"),
        ("width", "calc(1px+2px)", "not valid"),
        ("opacity", "calc(50% + 0.1)", "not valid"),
        // A function of the percentage that a computed length cannot hold is not valid.
        ("width", "abs(10% - 50px)", "abs(10% - 50px) -> 30px"),
        ("width", "calc(round(down, 100%, 7px) + 5px)", "calc(5px + round(down, 100%, 7px)) -> 201px"),
        ("width", "min(50% + 10px, 100% - 1em)", "min(50% + 10px, 100% - 1em) -> 110px"),
        ("width", "atan2(10%, 5px)", "not valid"),
        ("opacity", "calc(sign(10% - 5px) * 1px)", "not valid"),
    ]);
}

#[test]
fn a_result_goes_into_the_range_of_the_property() {
    check(&[
        ("width", "calc(-5px)", "calc(-5px) -> 0px"),
        ("padding-left", "calc(-5px)", "calc(-5px) -> 0px"),
        ("z-index", "calc(1.5)", "calc(1.5) -> 2"),
        ("z-index", "calc(-1.5)", "calc(-1.5) -> -1"),
        ("order", "calc(3 - 1)", "calc(2) -> 2"),
        ("flex-grow", "calc(-1)", "calc(-1) -> 0"),
        ("font-weight", "calc(400 + 100)", "calc(500) -> 500"),
        ("font-weight", "calc(2000)", "calc(2000) -> 1000"),
        ("transition-duration", "calc(-1s)", "calc(-1s) -> 0s"),
        ("animation-delay", "calc(-1 * 500ms)", "calc(-0.5s) -> -0.5s"),
        ("column-count", "calc(0)", "calc(0) -> 1"),
        ("transform", "scale(calc(1 + 1), abs(-3))", "scale(calc(2), calc(3)) -> matrix(2, 0, 0, 3, 0, 0)"),
        ("transform", "translate(calc(10px + 1em), 5%)", "translate(calc(1em + 10px), 5%) -> matrix(1, 0, 0, 1, 30, 0)"),
        ("grid-template-columns", "repeat(calc(1 + 1), 10px)", "repeat(calc(2), 10px) -> 10px 10px"),
    ]);
}

#[test]
fn the_colors_have_the_same_functions() {
    check(&[
        ("color", "rgb(calc(1 + 1) abs(-5) 3)", "rgb(2, 5, 3) -> rgb(2, 5, 3)"),
        ("color", "rgb(round(up, 9.1, 10) hypot(3, 4) calc(pow(2, 3)))", "rgb(10, 5, 8) -> rgb(10, 5, 8)"),
        ("color", "rgb(calc(infinity) calc(NaN) calc(100 * sin(90deg)))", "rgb(255, 0, 100) -> rgb(255, 0, 100)"),
        ("color", "rgb(pi 0 0)", "not valid"),
        ("color", "rgb(sin(1) 0)", "not valid"),
    ]);
}

#[test]
fn the_units_of_the_font() {
    check(&[
        ("width", "2lh", "2lh -> 60px"),
        ("width", "2rlh", "2rlh -> 40px"),
        ("width", "2cap", "2cap -> 32px"),
        ("width", "2ic", "2ic -> 40px"),
        ("width", "2rex", "2rex -> 16px"),
        ("width", "2rch", "2rch -> 16px"),
        ("width", "2ric", "2ric -> 32px"),
        ("width", "2rcap", "2rcap -> 25.6px"),
        ("width", "calc(1lh + 1rlh)", "calc(1lh + 1rlh) -> 50px"),
        // The two properties read the line height of the parent.
        ("line-height", "2lh", "2lh -> 60px"),
        ("font-size", "1lh", "1lh -> 30px"),
    ]);
    let mut h = page();
    // The line height applies before the lengths, in each order of the declarations.
    let read = |css: &str| format!("e.style.cssText = {css:?}; getComputedStyle(e).width");
    assert_eq!(h.page.eval(&read("width:2lh;line-height:7px")).unwrap(), "14px");
    assert_eq!(h.page.eval(&read("width:2lh;line-height:2;font-size:10px")).unwrap(), "40px");
    // The line height of the root element changes each length in `rlh`.
    assert_eq!(h.page.eval("e.style.cssText = 'width:2rlh;line-height:1px'; document.documentElement.style.lineHeight = '50px'; getComputedStyle(e).width").unwrap(), "100px");
}

#[test]
fn a_media_query_calculates() {
    let mut h = page();
    for (query, expected) in [
        ("(min-width: round(up, 99px, 10px))", "true"),
        ("(min-width: calc(1px * pow(10, 6)))", "false"),
        ("(min-aspect-ratio: calc(1 / 100))", "true"),
    ] {
        assert_eq!(h.page.eval(&format!("matchMedia({query:?}).matches")).unwrap(), expected, "{query}");
    }
}

#[test]
fn a_long_calculation_has_a_result() {
    let mut h = page();
    let sum = vec!["1px"; 20000].join(" + ");
    assert_eq!(h.page.eval(&format!("e.style.width = 'calc({sum})'; e.style.width + getComputedStyle(e).width")).unwrap(), "calc(20000px)20000px");
    let product = vec!["1"; 20000].join(" * ");
    assert_eq!(h.page.eval(&format!("e.style.width = 'calc({product} * 3px)'; getComputedStyle(e).width")).unwrap(), "3px");
}

/// The table of the formulas has a limit: a new formula takes the place of the one with the oldest use.
#[test]
fn a_formula_has_a_limit() {
    let mut h = page();
    let sum = |n: usize| format!("abs({})", vec!["1% - 1px"; n].join(" + "));
    for (n, valid) in [(60, true), (300, false)] {
        assert_eq!(h.page.eval(&format!("CSS.supports('width', {:?})", sum(n))).unwrap(), valid.to_string(), "{n}");
    }
    let script = "e.style.width = 'abs(10% - 50px)'; let last = e.getBoundingClientRect().width;
        const o = document.body.appendChild(document.createElement('div'));
        for (let i = 0; i < 20000; i += 1) { o.style.width = 'abs(10% - ' + i + 'px)'; if (i % 500 === 0) last = o.getBoundingClientRect().width - Math.abs(document.body.clientWidth / 10 - i); }
        [last < 0.01, e.getBoundingClientRect().width, o.getBoundingClientRect().width].join()";
    let wanted = h.page.eval("String(19999 - document.body.clientWidth / 10)").unwrap();
    assert_eq!(h.page.eval(script).unwrap(), format!("true,30,{wanted}"));
    assert!(h.page.check_incremental().is_ok());
}
