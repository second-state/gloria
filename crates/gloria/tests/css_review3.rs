//! The attack tests of a second independent review of the survey of the CSS of Chrome: the work of the functions in values,
//! the data of an attribute, the incremental update, and hostile numbers.

mod common;

use common::{harness, limit, Harness};
use std::time::Instant;

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The widths of `#a` with these rules, and the time of the page.
fn quick(css: &str) -> String {
    let t = Instant::now();
    let mut h = harness(&format!("<!DOCTYPE html><style>{css}</style><body><div id=a></div>"));
    let out = js(&mut h, "getComputedStyle(a).width");
    assert!(t.elapsed() < limit(8), "{:?}: {}", t.elapsed(), &css[..css.len().min(200)]);
    out
}

fn list(n: usize, join: &str, f: impl Fn(usize) -> String) -> String {
    (0..n).map(f).collect::<Vec<_>>().join(join)
}

// ---- The work of the functions in values ----

/// Each local property of a function waits on the stack for the property that it reads.
#[test]
fn a_chain_of_local_properties_does_not_overflow_the_stack() {
    for n in [100, 20_000] {
        let chain = list(n, ";", |i| format!("--a{i}:var(--a{})", i + 1));
        let width = quick(&format!("#a{{width:9px}}@function --f(){{{chain};--a{n}:5px;result:var(--a0)}} #a{{width:--f()}}"));
        assert_eq!(width, if n == 100 { "5px" } else { "384px" });
        let chain = list(n, ",", |i| format!("--a{i}:var(--a{})", i + 1));
        let width = quick(&format!("@function --f({chain},--a{n}:5px){{result:var(--a0)}} #a{{width:--f()}}"));
        assert_eq!(width, if n == 100 { "5px" } else { "384px" });
    }
}

/// A function that reads a property without a value stops, and it starts again when the property has its value.
#[test]
fn a_function_that_reads_many_properties_takes_little_time() {
    let set = list(20_000, "", |i| format!("--p{i}:1px;"));
    let reads = list(20_000, "", |i| format!(" + 0*var(--p{i})"));
    quick(&format!("@function --f(){{result:calc(1px{reads})}} #a{{--w:--f();width:var(--w);{set}}}"));
    let names = list(20_000, " or ", |i| format!("(--p{i}:2)"));
    quick(&format!("#a{{--w:if(style({names}):3px;else:7px);width:var(--w);{set}}}"));
    // A usual number of names has a value.
    let set = list(300, "", |i| format!("--p{i}:1px;"));
    let reads = list(300, "", |i| format!(" + 2*var(--p{i})"));
    assert_eq!(quick(&format!("@function --f(){{result:calc(1px{reads})}} #a{{--w:--f();width:var(--w);{set}}}")), "601px");
}

#[test]
fn many_calls_of_a_function_with_many_parameters_take_little_time() {
    let params = list(20_000, ",", |i| format!("--p{i}"));
    quick(&format!("@function --f({params}){{result:1px}} #a{{--w:{};width:var(--w)}}", "--f() ".repeat(100_000)));
}

#[test]
fn many_random_numbers_in_one_declaration_take_little_time() {
    let many = list(100_000, ",", |_| "random(0px,9px) 0px".into());
    quick(&format!("#a{{background-position:{many}}}"));
    let name = "x".repeat(100_000);
    quick(&format!("@property --{name}{{syntax:'<length>+';inherits:false;initial-value:1px}}#a{{--{name}:{}}}", "random(0px,9px) ".repeat(100_000)));
}

/// Each call of the function makes two more calls, also in the text of a query.
#[test]
fn calls_that_double_take_little_time() {
    quick("@function --f(){result:if(style(--x: --f()):1px;else:--f())} #a{width:--f()}");
    quick(&format!("{} #a{{width:--f60()}}", list(60, "", |i| format!("@function --f{}(){{result:if(style(--x:--f{i}()):1px;else:--f{i}())}}", i + 1))));
}

/// A reference to an empty value adds no byte, and the work of the references has a limit too.
#[test]
fn many_references_to_an_empty_value_take_little_time() {
    let css = format!("#a{{--e:;}}b{{--q:{}}}", "var(--e)".repeat(230_000));
    let t = Instant::now();
    let mut h = harness(&format!("<!DOCTYPE html><style>{css}</style><body><div id=a>{}", "<b></b>".repeat(1000)));
    js(&mut h, "getComputedStyle(a).width");
    assert!(t.elapsed() < limit(10), "{:?}", t.elapsed());
}

// ---- The meaning of the functions ----

/// A function in a query reads the properties of the element, as a function outside of a query does.
#[test]
fn a_function_in_a_query_reads_the_properties_of_the_element() {
    let css = "@function --f(){result:var(--y)} @function --g(--p){result:if(style(--x:--f()):3px;else:4px)} #a{--x:5;--y:5;width:if(style(--x:--f()):1px;else:2px)";
    assert_eq!(quick(&format!("{css}}}")), "1px");
    assert_eq!(quick(&format!("{css};--w:if(style(--x:--f()):7px;else:8px);width:var(--w)}}")), "7px");
    assert_eq!(quick(&format!("{css};width:--g(1)}}")), "3px");
}

/// The text of an argument has the content of its functions and its blocks. The results are from Chrome.
#[test]
fn an_argument_can_have_a_function_before_the_comma() {
    let css = "@function --f(--a,--b:5px){result:var(--b)} @function --two(--a:max(1px,2px),--b:calc(1px + 1px)){result:calc(var(--a) + var(--b))}\
               @function --later(--a:var(--b),--b:5px){result:var(--a)}\
               @function --t(--a <length>:max(1px,2px),--b type(<length> | auto):calc(1px + 1px)) returns <length>{result:calc(var(--a) + var(--b))}";
    for (call, width) in [
        ("--f(var(--z),2px)", "2px"),
        ("--f(calc(1px + 1px),3px)", "3px"),
        ("--f((1),var(--z))", "6px"),
        ("--f({1,2},7px)", "7px"),
        ("--f([a,b],2px)", "2px"),
        ("--two()", "4px"),
        ("--two(min(8px,9px),var(--z))", "14px"),
        ("--later()", "5px"),
        ("--t()", "4px"),
        ("--t(auto,1px)", "3px"),
        ("--t(1em,1em)", "32px"),
        ("--t(1px,auto)", "384px"),
        // These are not valid: the declaration before them stays.
        ("--f({a;b},2px)", "1px"),
        ("--f(a{b},2px)", "1px"),
        ("--f(1,)", "1px"),
    ] {
        assert_eq!(quick(&format!("{css} #a{{--z:6px;width:1px;width:{call}}}")), width, "{call}");
    }
}

// ---- The data of an attribute ----

/// The answer of a condition that reads an attribute is data of the attribute. A function and an `if()` can hide it.
#[test]
fn a_condition_cannot_hide_an_attribute_from_the_rule_for_urls() {
    for value in ["--at()", "if(style(--k:attr(data-k)):1;else:2)", "if(else:--at())", "--two()", "var(--no,--at())"] {
        for condition in [format!("--k:{value}"), format!("{value} = 1"), format!("0 < {value}"), format!("not (--k:{value})")] {
            let css = format!("@function --at(){{result:attr(data-k type(*))}} @function --two(){{--l:--at();result:if(style(--l:1):1;else:2)}} #a{{--k:1;background-image:image-set(if(style({condition}):'a';else:'b') 1x)}}");
            let mut h = harness(&format!("<!DOCTYPE html><style>{css}</style><body><div id=a data-k=1></div>"));
            assert_eq!(js(&mut h, "getComputedStyle(a).backgroundImage"), "none", "{condition}");
        }
    }
    // Without an attribute the URL stays.
    let mut h = harness("<!DOCTYPE html><style>@function --one(){result:1} #a{--k:1;background-image:image-set(if(style(--k:--one()):'a';else:'b') 1x)}</style><body><div id=a>");
    assert!(js(&mut h, "getComputedStyle(a).backgroundImage").contains("/a"));
}
