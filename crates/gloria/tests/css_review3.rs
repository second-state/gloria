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

// ---- Random changes ----

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }

    fn of<'a>(&mut self, list: &[&'a str]) -> &'a str {
        list[self.below(list.len())]
    }
}

thread_local! {
    /// The seed and the operations of the random test, for a panic in the page.
    static LAST: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

struct Note;

impl Drop for Note {
    fn drop(&mut self) {
        if std::thread::panicking() {
            LAST.with(|l| eprintln!("{}", l.borrow()));
        }
    }
}

/// The new properties, with usual values and with the values at the limits of their ranges.
const DECLARATIONS: &[&str] = &[
    "width: --f(4px)", "width: --g(attr(data-x px), 3px)", "height: attr(data-y type(<length>), 20px)", "--a: attr(data-x type(*))", "--a: --f(var(--b))", "--b: if(style(--a: 4): 9px; style(--a > 2): 7px; else: attr(data-y type(*)))", "margin-left: var(--a)",
    "color: if(media(width > 400px): red; supports(color: red) and style(--b): blue; else: green)", "padding: if(style(--c: --f(2px)): 4px; else: 1px)", "--c: 8px", "--c: attr(class)", "margin-top: calc(sibling-index() * 1px)", "height: calc(sibling-count() * 9px)", "width: random(element-scoped, 10px, 90px)",
    "width: calc(progress(var(--b), 0px, 20px) * 100px)", "font-size: --f(attr(data-x px, 8px))", "line-height: attr(data-x number, 1)", "content: attr(data-x) counter(list-item)", "content: if(style(--a): 'a'; else: attr(class))",
    "overflow: auto; height: 40px; width: 90px", "overflow: scroll; height: 30px", "overflow: hidden auto; max-height: 50px", "overflow: auto; scrollbar-gutter: stable both-edges; height: 50px", "overflow: auto; resize: both", "overflow: clip", "scrollbar-width: thin", "scrollbar-color: red blue", "direction: rtl",
    "min-height: min-content", "max-height: max-content; height: 300px", "min-height: fit-content; height: 1px", "max-height: fit-content", "min-height: calc-size(min-content, size * 2)", "max-height: calc-size(fit-content, size / 2)", "min-height: stretch", "max-height: stretch; height: 900px", "height: min-content; min-height: max-content",
    "display: inline-block; baseline-source: last", "display: inline-block; baseline-source: first; vertical-align: middle", "display: inline-flex; baseline-source: last; vertical-align: 10%", "vertical-align: text-top", "vertical-align: calc(infinity * 1px)", "vertical-align: super; baseline-source: first", "display: inline-grid; vertical-align: bottom",
    "border: 9px solid; border-image: linear-gradient(red, blue) 3 fill / 4px 2 / 5px round space", "border-image: radial-gradient(red, blue) 33% / auto / 2 stretch", "border: 3px dashed red; corner-shape: bevel notch squircle; border-radius: 12px 4px", "border-radius: 50%; corner-shape: superellipse(infinity) superellipse(-infinity)", "border-shape: polygon(0 0, 100% 0, 50% 100%) circle()", "border-shape: inset(calc(infinity * 1px))", "corner-shape: scoop; overflow: hidden; border-radius: calc(infinity * 1px)",
    "display: flex; reading-flow: flex-visual; flex-flow: row-reverse wrap", "display: grid; reading-flow: grid-rows", "reading-order: -3", "reading-order: 2147483647", "display: flex; reading-flow: source-order", "overlay: auto", "overlay: none", "transition: overlay 1s allow-discrete, display 1s allow-discrete, opacity 1s", "transition: none", "opacity: 0.4",
    "columns: 2 auto / 30px; column-wrap: wrap", "columns: 3; column-height: 0px; column-wrap: wrap", "columns: 2; rule: 2px solid red, 1px dotted; column-fill: auto; height: 60px", "display: grid; grid-template-columns: repeat(3, 1fr); gap: 5px; rule: repeat(auto, 1px solid) , 3px double blue; rule-break: none", "display: flex; flex-wrap: wrap; gap: 7px 3px; rule: 1px solid; rule-inset: -3px calc(infinity * 1px)", "rule-visibility-items: between; rule-overlap: column-over-row", "display: grid; gap: calc(infinity * 1px); rule: calc(infinity * 1px) solid red",
    "offset-path: ray(40deg closest-side contain); offset-distance: 50%", "offset-path: inset(3px round 9px); offset-distance: calc(infinity * 1px)", "offset-path: border-box; offset-position: 10% auto", "offset: polygon(0 0, 100% 0, 50% 100%) 30% reverse", "offset-path: circle(calc(infinity * 1px) at 0 0)", "position: relative; offset-path: ellipse(); offset-position: left top",
    "float: left; shape-outside: linear-gradient(red, transparent); width: 60px; height: 60px; shape-image-threshold: 0.4", "float: right; shape-outside: half-border-box", "object-view-box: inset(10% 20px)", "object-view-box: xywh(0 0 0 0)", "-webkit-box-reflect: right 3px linear-gradient(red, transparent)", "-webkit-box-reflect: above calc(infinity * 1px)",
    "margin-trim: block", "margin-trim: block-end; margin: 9px", "margin: 12px 3px", "text-autospace: normal", "text-decoration: underline; text-decoration-inset: auto", "text-decoration: line-through; text-decoration-inset: calc(infinity * 1px) -9px", "ruby-overhang: none", "initial-letter: 3", "initial-letter: 2.5 raise", "initial-letter: 1e9 4", "initial-letter: 0.1 drop",
    "caret-shape: underscore; caret-animation: manual", "-webkit-user-modify: read-write-plaintext-only", "-webkit-user-modify: read-write", "font-variant-alternates: styleset(a) swash(b)", "font-family: serif2", "text-overflow: '...' ellipsis; white-space: nowrap; overflow: hidden; width: 30px", "text-overflow: clip 'x'; overflow: hidden", "contain-intrinsic-size: auto 30px auto none; contain: size", "-webkit-mask-box-image: linear-gradient(red, transparent) 2 / 3px",
    "position: absolute; top: anchor(--n bottom, 3px); left: anchor-size(--n width, 2px)", "position: fixed; inset: auto 1px 2px auto", "anchor-name: --n", "position: static", "display: block", "display: none", "display: contents", "display: inline", "zoom: 1.5", "zoom: 1", "writing-mode: vertical-rl", "all: unset", "container-type: inline-size", "width: 50%", "height: auto", "border: 2px solid", "float: none",
];

const SELECTORS: &[&str] = &[
    ".a", ".b", ".c", ".d", "p", "*", ".a::before", ".b::after", ".c::first-letter", ".d::first-line", ".a::marker", ":focus", ":hover", "dialog", "dialog::backdrop", "[popover]", "[popover]:popover-open", "dialog:modal", "details::details-content", "[open]::details-content", "::selection", "input", "textarea", "input::placeholder",
    "::-webkit-scrollbar", "::-webkit-scrollbar:horizontal", ".a::-webkit-scrollbar", ".b::-webkit-scrollbar-thumb", "::-webkit-scrollbar-thumb:hover", "::-webkit-scrollbar-button:vertical:start", "::-webkit-scrollbar-track-piece:end", "::-webkit-resizer", "::-webkit-scrollbar-corner", "[data-x]", "::slotted(*)", ":host", "rt", "li",
];

const PAGE: &str = "<!DOCTYPE html><style id=st>@function --f(--p <length>: 2px) returns <length> { --l: calc(var(--p) + 1px); @media (width > 400px) { --l: calc(var(--p) * 2) } result: var(--l) } @function --g(--p, --q: --f()) { result: if(style(--c: 8px): var(--p); else: calc(var(--q) + attr(data-y px, 1px))) }
    @font-feature-values serif2 { @styleset { a: 1 2 } @swash { b: 3 } }</style>
    <body><div class='n a' data-x=4>one <span class='n b' data-y=7 tabindex=0>two words \u{4e2d}a <b class='n c'>bold</b> text</span> end <span class='n d'>x</span></div><div class='n c'><p class='n d' data-x=9>a paragraph</p><div class='n a'>nested <div class='n b'>deep text in a box <p class='n c'>and more text</p></div></div><img class='n b' width=20 height=10></div>
    <details class='n b' open><summary class='n a'>s</summary>content <p class='n c'>in it</p></details><dialog class='n c' id=dlg>a dialog <button class='n a'>ok</button></dialog><div class='n d' popover id=pop>a popover</div>
    <ul class='n a'><li class='n b'>item</li><li class='n c'>item two</li><li class='n d'>three</li></ul><ruby class='n c'>a<rt class='n a'>bbbb</rt></ruby><input class='n b' value='a value'><textarea class='n c'>t\nt\nt\nt\nt</textarea><div class='n d' id=host></div></body>";

/// Random changes with the new properties and functions, with the focus, the pointer, the scroll offsets, the time, dialogs,
/// popovers, attributes, and the viewport: the incremental update gives the result of a full one, and no value stops the page.
#[test]
fn random_changes_give_the_result_of_a_full_update() {
    let seeds = std::env::var("CSS_REVIEW_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(40u64);
    let only = std::env::var("CSS_REVIEW_SEED").ok().and_then(|s| s.parse::<u64>().ok());
    for seed in only.map_or(1..seeds + 1, |s| s..s + 1) {
        let _note = Note;
        let mut r = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut h = harness(PAGE);
        js(&mut h, "var s = host.attachShadow({ mode: 'open' }); s.innerHTML = '<style></style><p class=\"n a\" data-x=3>in the shadow <slot></slot></p>'; host.append('slotted'); var all = () => [...document.querySelectorAll('.n'), ...s.querySelectorAll('.n')], node = (i) => { const l = all(); return l[i % l.length] || document.body; }, sheet = (i) => i % 5 ? st.sheet : s.firstChild.sheet; 0");
        let mut log: Vec<String> = Vec::new();
        for _ in 0..40 {
            let (a, b) = (r.below(64), r.below(64));
            let class = r.of(&["a", "b", "c", "d"]);
            // The full update of `check_incremental` forgets the sizes of the containers, and that can end a transition.
            let containers = seed % 2 == 1;
            let mut declarations: Vec<&str> = (0..1 + r.below(4)).map(|_| r.of(DECLARATIONS)).collect();
            declarations.retain(|d| if containers { !d.starts_with("transition") } else { !d.starts_with("container") });
            let rule = format!("{} {{ {} }}", r.of(SELECTORS), declarations.join("; "));
            let op = match r.below(16) {
                0..=3 => format!("{{ const s = sheet({a}); s.insertRule({rule:?}, s.cssRules.length) }}"),
                4 => format!("{{ const s = st.sheet; if (s.cssRules.length > 3) s.deleteRule(3 + {a} % (s.cssRules.length - 3)) }}"),
                5 => format!("node({a}).classList.toggle('{class}')"),
                6 => format!("node({a}).style.cssText = {:?}", declarations.join(";")),
                7 | 8 => format!("{{ const e = node({a}); {b} % 4 ? e.setAttribute(['data-x', 'data-y'][{a} % 2], ['3', '12px', 'var(--b)', 'attr(data-y px)'][{b} % 4]) : e.removeAttribute('data-x'); }}"),
                9 => format!("{{ const e = node({a}), t = node({b}); if (!e.contains(t) && !t.contains(e) && e.getRootNode() === t.getRootNode() && t.localName !== 'summary') t.after(e); }}"),
                10 => format!("{{ const e = node({a}); e.scrollTop = {b}; e.scrollLeft = -{b}; scrollTo(0, {b}); }}"),
                11 => format!("node({a}).focus()"),
                12 => format!("{{ const k = {a} % 6; try {{ k === 0 ? dlg.showModal() : k === 1 ? dlg.close() : k === 2 ? dlg.show() : k === 3 ? pop.showPopover() : k === 4 ? pop.hidePopover() : document.querySelector('details').toggleAttribute('open'); }} catch {{}} }}"),
                13 => {
                    h.page.set_viewport(gloria::page::Viewport { width: [500.0, 300.0, 800.0][a % 3], height: [400.0, 100.0][b % 2], device_pixel_ratio: 1.0 });
                    "'viewport'".to_string()
                }
                14 => {
                    h.page.handle_event(gloria::page::InputEvent::PointerMove { x: a as f32 * 6.0, y: b as f32 * 5.0 });
                    "'pointer'".to_string()
                }
                _ => format!("node({a}).getBoundingClientRect(); getSelection().selectAllChildren(node({b})); node({a}).innerText; document.elementsFromPoint({a}, {b})"),
            };
            log.push(op.clone());
            LAST.with(|l| *l.borrow_mut() = format!("seed {seed}\n{}", log.join("\n")));
            js(&mut h, &format!("{op}; 0"));
            // The page reads a new selection of a script at the next `pump`.
            if r.below(3) > 0 || op.contains("getSelection") || op.contains("pointer") {
                h.clock.advance(r.below(400) as f64);
                h.page.pump();
            }
            if let Err(e) = h.page.check_incremental() {
                panic!("seed {seed}, operation {}: {e}\n{}", log.len(), log.join("\n"));
            }
        }
    }
}

// ---- The polygons of a box ----

/// A border that is wider than its box has no line in its middle, and a dash of no line stopped the page.
#[test]
fn a_dashed_border_that_fills_a_shaped_box_shows() {
    let mut boxes = String::new();
    for style in ["dashed", "dotted", "double", "solid"] {
        for size in ["0;height:0", "2px;height:0", "9px;height:1px", "40px;height:30px"] {
            for border in ["9px", "3px 30px", "0 9px", "1px"] {
                for shape in ["bevel", "notch", "scoop", "squircle", "superellipse(-infinity)"] {
                    boxes += &format!("<p style='margin:0;width:{size};border:solid red;border-width:{border};border-style:{style};border-radius:9px;corner-shape:{shape}'></p>");
                }
            }
        }
    }
    let mut h = harness(&format!("<body>{boxes}<span style='border:9px dashed;border-radius:5px;corner-shape:bevel'></span>"));
    h.settle();
    assert!(!h.page.display_list().items.is_empty());
    js(&mut h, "for (let i = 0; i < 300; i += 3) document.elementsFromPoint(5, i); 0");
}

fn tangle(contours: usize) -> String {
    let mut r = Random(77);
    (0..contours).map(|_| (0..250).map(|i| format!("{}{} {}", if i == 0 { "M" } else { "L" }, r.below(200), r.below(100))).collect::<String>() + "z").collect()
}

/// The polygon of a box is work of the hit test too.
#[test]
fn many_hit_tests_of_shaped_boxes_take_little_time() {
    for border in ["0", "9px solid"] {
        let css = format!("body{{margin:0}}b{{display:block;width:200px;height:100px;border:{border};border-shape:path('{}');overflow:hidden;position:relative;margin-top:-100px}}", tangle(32));
        let mut h = harness(&format!("<!DOCTYPE html><style>{css}</style><body><div style='padding-top:100px'>{}", "<b></b>".repeat(60)));
        h.settle();
        let t = Instant::now();
        let _ = h.page.eval("for (let i = 0; i < 3000; i++) document.elementsFromPoint(40 + i % 100, 50); 0");
        assert!(t.elapsed() < limit(40), "{border}: {:?}", t.elapsed());
    }
}

/// Each positioned child has the clips of the boxes around it, and each element can have a polygon of its own.
#[test]
fn a_hit_test_of_many_children_in_a_shaped_clip_takes_little_time() {
    let points = list(10_000, ",", |i| format!("{}% {}%", i % 100, i * 7 % 97));
    for (outer, inner) in [(format!("border-shape: polygon({points})"), String::new()), (String::new(), format!("clip-path: polygon({points})"))] {
        let mut h = harness(&format!(
            "<!DOCTYPE html><style>div {{ {outer}; overflow: hidden; position: relative; width: 300px; height: 300px }}
            i {{ {inner}; position: absolute; z-index: 1; top: 0; left: 0; width: 200px; height: 200px }}</style><div><div>{}",
            "<i></i>".repeat(3000)
        ));
        h.settle();
        let t = Instant::now();
        let _ = h.page.eval("for (let i = 0; i < 3000; i++) document.elementFromPoint(150 + i % 9, 150); 0");
        assert!(t.elapsed() < limit(20), "{:?}", t.elapsed());
    }
}

/// Each shadow and each image of a shaped box has a copy of the polygon.
#[test]
fn many_shadows_of_a_shaped_box_stay_in_the_limit() {
    let points = list(8000, ",", |i| format!("{}% {}%", 50.0 + 50.0 * (i as f32 / 1273.0).cos(), 50.0 + 50.0 * (i as f32 / 1273.0).sin()));
    for many in [format!("box-shadow:{}", list(20_000, ",", |_| "0 0 1px red".into())), format!("background:{}", list(20_000, ",", |_| "linear-gradient(red,blue)".into()))] {
        let mut h = harness(&format!("<!DOCTYPE html><style>#a{{width:200px;height:100px;border:1px solid;border-shape:polygon({points});{many}}}</style><body><div id=a>"));
        h.page.set_layout_limit(32 << 20);
        h.settle();
        let bytes: usize = h.page.display_list().items.iter().map(|i| if let gloria::paint::DisplayItem::PushClipPolygon { points, .. } = i { points.capacity() * 8 } else { 0 }).sum();
        assert!(bytes <= 32 << 20, "{bytes}");
    }
}

/// A line that does not fit beside a float goes below it. The sum of the place of the block and the place of the line has a
/// rounding error: the line must not stay above the bottom of the float for ever.
#[test]
fn a_line_below_a_float_ends_for_each_place() {
    let mut boxes = String::new();
    for i in 0..400 {
        let (a, b) = (i as f32 * 0.377 + 0.1, i as f32 * 1.913 + 7.3);
        let shape = if i % 2 == 0 { "" } else { ";shape-outside:circle(50%)" };
        boxes.push_str(&format!("<p style='padding-top:{a}px'><i style='height:{b}px{shape}'></i><b></b></p>"));
    }
    boxes.push_str("<p style='padding-top:33554400px'><i style='height:90px;shape-outside:inset(0)'></i><b></b></p>");
    let css = "body{margin:0;width:100px}p{margin:0;clear:both}i{float:left;width:60px}b{display:inline-block;width:80px;height:5px}";
    let mut h = harness(&format!("<!DOCTYPE html><style>{css}</style><body>{boxes}"));
    h.settle();
    assert_eq!(js(&mut h, "Math.round(document.querySelector('b').getBoundingClientRect().left)"), "0");
}

/// A limit with a content keyword needs one more layout of a container. The time does not double with each level.
#[test]
fn nested_limits_with_the_height_of_the_content_take_little_time() {
    for css in ["display:flex", "display:grid", "display:flex;flex-direction:column", "display:flex;align-items:center", "columns:2", "display:flow-root", "aspect-ratio:1;display:flex", "position:absolute;inset:0"] {
        for limits in ["max-height:min-content", "height:100px;max-height:min-content;min-height:calc-size(max-content, size / 2)", "height:100%;min-height:max-content"] {
            let levels = 30;
            let mut h = harness(&format!("<!DOCTYPE html><style>div{{{css};{limits}}}</style><body>{}a{}", "<div>".repeat(levels), "</div>".repeat(levels)));
            let start = Instant::now();
            h.settle();
            assert!(start.elapsed() < limit(5), "{css}; {limits}: {:?}", start.elapsed());
        }
    }
}

#[test]
fn the_rules_between_many_rows_of_columns_stay_in_the_limit() {
    // Each box with `column-span: all` starts a row, and each row had a piece of each of the 1000 gaps before the limit
    // of the page counted them.
    let rows = "<b></b><p></p>".repeat(20_000);
    let mut h = harness(&format!(
        "<style>#a {{ columns: 1px; column-gap: 0.1px; width: 1100px; column-rule: 1px solid; column-rule-visibility-items: all }}
        b {{ display: block; column-span: all; height: 1px }} p {{ margin: 0; height: 1px }}</style><div id=a>{rows}</div>"
    ));
    h.settle();
    assert_eq!(js(&mut h, "String(a.offsetHeight)"), "40000");
    assert!(h.page.layout_memory().0 > 0);
}

#[test]
fn nested_reflections_of_a_large_shape_stop_at_the_limit() {
    // Each level makes a copy of the items in it. The number of the items is small, and their bytes are not: the copies
    // went on after the builder had more than its limit. The process had 4.2 GB for this page, and it has 0.6 GB now. A test
    // cannot read this number, so it examines only the result and the time.
    let points = list(250_000, ",", |i| format!("{}px 0", i % 10));
    let (open, close) = ("<div class=r>".repeat(13), "</div>".repeat(13));
    let mut h = harness(&format!(
        "<style>.r {{ -webkit-box-reflect: below }} .p {{ clip-path: polygon({points}); background: red; width: 9px; height: 9px }}</style>
        {open}<div class=p>x</div>{close}"
    ));
    let start = Instant::now();
    h.settle();
    assert_eq!(h.page.display_list().items.len(), 0);
    assert!(start.elapsed() < limit(1), "{:?}", start.elapsed());
}
