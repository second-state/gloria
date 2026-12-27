//! Tests: the count of a parsed style sheet and of a rule set against the bytes that the allocator gave
//! (docs/browser-design.md, section 9, "The layout limit").

use crate::budget::Budget;
use crate::count::{self, Counter};
use crate::css::cascade::{Origin, RuleSet, Sheets};
use crate::css::sheet::{parse_stylesheet, Device, Stylesheet};
use crate::layout::meter::BLOCK;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::rc::Rc;

/// The system allocator with a count of the bytes of the thread. Each block counts `BLOCK` bytes more, as in `count`.
struct Measured;

thread_local! {
    static LIVE: Cell<isize> = const { Cell::new(0) };
    static PEAK: Cell<isize> = const { Cell::new(0) };
}

fn note(change: isize) {
    // A thread that ends has no counters.
    let _ = LIVE.try_with(|live| {
        live.set(live.get() + change);
        let _ = PEAK.try_with(|peak| peak.set(peak.get().max(live.get())));
    });
}

// SAFETY: each function gives its arguments to the system allocator.
unsafe impl GlobalAlloc for Measured {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note((layout.size() + BLOCK) as isize);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        note(-((layout.size() + BLOCK) as isize));
        unsafe { System.dealloc(at, layout) }
    }
    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        note(size as isize - layout.size() as isize);
        unsafe { System.realloc(at, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: Measured = Measured;

pub(crate) fn live() -> isize {
    LIVE.get()
}

/// Runs `f`. The second value is the largest number of bytes that the thread held in the run above the bytes before it.
pub(crate) fn peak<T>(f: impl FnOnce() -> T) -> (T, isize) {
    let before = live();
    PEAK.set(before);
    let out = f();
    (out, PEAK.get() - before)
}

pub(crate) fn repeat(n: usize, one: impl Fn(usize) -> String) -> String {
    (0..n).map(one).collect()
}

/// A style rule with a list of 60 classes as its selectors. Its block has `n` copies of the rule `inner`, with a number
/// in the place of each `$`.
fn wide_parent(inner: &str, n: usize) -> String {
    format!("{} {{ {} }}", (0..60).map(|i| format!(".p{i}")).collect::<Vec<_>>().join(","), repeat(n, |i| inner.replace('$', &i.to_string())))
}

/// Sheets with much memory for few bytes of text. `n` is a scale: the text has about `n` times 10 bytes or less.
fn sheets(n: usize) -> Vec<(&'static str, String)> {
    let list = |one: &str, n: usize| vec![one; n].join(",");
    let long = "n".repeat(n);
    vec![
        ("small rules", repeat(n, |i| format!(".a{i}{{color:red}}"))),
        ("one rule with many selectors", format!("{}{{color:red}}", list("*", n))),
        ("one rule with many class selectors", format!("{}{{color:red}}", (0..n).map(|i| format!(".long-class{i}")).collect::<Vec<_>>().join(","))),
        ("many selectors in :is()", format!(":is({}){{color:red}}", list("*", n))),
        ("many selectors in :not()", format!(":not({}){{color:red}}", list("a", n))),
        ("many selectors in :where() in :has()", format!("p:has(:where({})){{color:red}}", list("a", n))),
        ("many selectors in :nth-child()", format!(":nth-child(1 of {}){{color:red}}", list("a", n))),
        ("invalid selectors in :is()", format!(":is({}){{color:red}}", list("!", n))),
        ("one compound selector", format!("a{}{{color:red}}", ".b".repeat(n))),
        ("one selector with many combinators", format!("a{}{{color:red}}", " a".repeat(n))),
        ("attribute selectors", repeat(n / 2, |i| format!("[data-x{i}=\"some value {i}\" i],[*|b=c]{{color:red}}"))),
        ("parts and languages", repeat(n / 2, |i| format!("a::part(x{i} y z){{top:0}} :lang(en{i}, \"de\"){{top:0}}"))),
        ("the selectors of nested rules", wide_parent("& .a$:hover b{top:0}", n / 2)),
        ("a wide parent with structural classes", wide_parent("&:first-child .a${top:0} & + .b$ i{top:0}", n / 4)),
        ("nested rules without a rule between them", format!("{}{}{}", repeat(40, |i| format!(".a{i},{}{{", list("*", n / 40))), "top:0", "}".repeat(40))),
        ("empty rules", repeat(n, |i| format!(".a{i}{{}}"))),
        ("rules in many @media rules", format!("{}{}{}", "@media (width>1px){".repeat(50), repeat(n, |_| "a{top:0}".into()), "}".repeat(50))),
        ("many @media rules", repeat(n / 2, |_| "@media (min-width:1px) and (max-width:9999px){a{top:0}}".into())),
        ("one long media list", format!("@media {}{{a{{top:0}}}}", list("(width>1px)", n))),
        ("scopes", repeat(n / 2, |i| format!("@scope (.a{i}) to (.b, .c){{a{{top:0}}}}"))),
        ("containers", repeat(n / 2, |i| format!("@container c{i} (width > 1px) and (height > 2px){{a{{top:0}}}}"))),
        ("one long container query", format!("@container {}(width>1px){{a{{top:0}}}}", "(width>1px) and ".repeat(n / 2))),
        ("layers", repeat(n, |i| format!("@layer a{i}{{a{{top:0}}}}"))),
        ("layers in one statement", format!("@layer {};", (0..n).map(|i| format!("l{i}")).collect::<Vec<_>>().join(","))),
        ("layers in a layer with a long name", format!("@layer {}{{{}}}", vec!["a"; n / 50].join("."), repeat(n / 50, |i| format!("@layer b{i}{{a{{top:0}}}}")))),
        ("a layer in many @media rules", repeat(n / 2, |_| "@media (width>1px){@layer a;}".into())),
        ("imports", repeat(n / 4, |i| format!("@import url(http://a.test/{i}.css) layer(a.b) screen;"))),
        ("declarations", format!("a{{{}}}", "top:0;".repeat(n))),
        ("shorthands", repeat(n / 8, |_| "a{border:1px solid red;margin:0}".into())),
        ("shadows", format!("a{{box-shadow:{}}}", list("0 0", n))),
        ("transforms", format!("a{{transform:{}}}", "scale(1) ".repeat(n))),
        ("filters", format!("a{{filter:{}}}", "blur(1px) ".repeat(n / 2))),
        ("calculations", repeat(n / 4, |_| "a{width:calc(1em + 2px*3 + 10%)}".into())),
        ("one long calculation", format!("a{{width:calc(1em{})}}", "+ 1em".replace('+', " +").repeat(n))),
        ("math functions with many arguments", format!("a{{width:min({})}}", list("1em", n))),
        ("gradients", format!("a{{background-image:linear-gradient({})}}", list("red", n))),
        ("background layers", format!("a{{background-image:{}}}", list("url(a)", n / 2))),
        ("font families", format!("a{{font-family:{}}}", list("x", n))),
        ("grid tracks", repeat(n / 100, |_| "a{grid-template-columns:repeat(50,[a b] 1px [c] minmax(1px,2fr))}".into())),
        ("grid areas", format!("a{{grid-template-areas:\"{}\"}}", (0..n / 10).map(|i| format!("a{i}")).collect::<Vec<_>>().join(" "))),
        ("a repeated long name of a line", format!("a{{grid-template-columns:repeat(1000,[{}] 1px)}}", "n".repeat(n / 10))),
        ("quotes and counters", repeat(n / 8, |i| format!("a{{quotes:\"a\" \"b\" \"c\" \"d\";counter-reset:x{i} 1 y 2;content:\"abc\" counter(x) counters(y,\".\")}}"))),
        ("polygons with calculations", format!("a{{clip-path:polygon({})}}", list("calc(1px + 1%) 2em", n / 8))),
        ("paths", format!("a{{clip-path:path(\"M0 0{}\")}}", "h1".repeat(n))),
        ("motion paths", format!("a{{offset-path:polygon({})}}", list("1px 2em", n / 2))),
        ("rays", repeat(n / 8, |_| "a{offset-path:ray(45deg closest-side at calc(1em + 1px) 2px)}".into())),
        ("image sets", format!("a{{background-image:image-set({})}}", list("url(a) 1x", 60))),
        ("references", format!("a{{color:{}}}", "var(--a) ".repeat(n / 2))),
        ("custom properties with references", repeat(n / 8, |i| format!("a{{--v{i}:var(--a,var(--b)) if(style(--x:1):2;else:3) attr(data-x type(<length>),1px)}}"))),
        ("long custom properties", repeat(n / 100, |i| format!(".a{i}{{--v{i}:{}}}", "x".repeat(1000)))),
        ("keyframes", repeat(n / 4, |i| format!("@keyframes k{i}{{from{{top:0;left:1px}}to{{top:1px}}}}"))),
        ("one keyframe with many offsets", format!("@keyframes k{{{}{{{}}}}}", list("0%", n / 20), "top:0;".repeat(n / 20))),
        ("one @keyframes rule with many keyframes", format!("@keyframes k{{{}}}", "0%{top:0}".repeat(n / 2))),
        ("font faces", repeat(n.min(4000) / 4, |i| format!("@font-face{{font-family:f{i};src:url(a.woff) format(\"woff\"),url(b.ttf);unicode-range:U+1-2,U+5}}"))),
        ("a font face with many ranges", format!("@font-face{{font-family:f;src:url(a);unicode-range:{}}}", list("U+1", n))),
        ("a font face with many files", format!("@font-face{{font-family:f;src:{}}}", list("url(a)", n / 2))),
        ("counter styles", repeat(n / 8, |i| format!("@counter-style c{i}{{system:cyclic;symbols:a b c;suffix:\" \"}}"))),
        ("a counter style with many symbols", format!("@counter-style c{{system:cyclic;symbols:{}}}", "a ".repeat(n))),
        ("feature values", format!("@font-feature-values a{{@styleset{{{}}}}}", repeat(n / 4, |i| format!("n{i}:1 2;")))),
        ("many @font-feature-values rules", repeat(n / 4, |i| format!("@font-feature-values f{i}{{@swash{{a:1}}}}"))),
        ("functions", repeat(n / 8, |i| format!("@function --f{i}(--a <length>:1px,--b){{--c:2px;result:var(--a)}}"))),
        ("the body of a function", format!("@function --f(){{{}}}", "--a:1;".repeat(n / 2))),
        ("registered properties", repeat(n.min(16000) / 8, |i| format!("@property --p{i}{{syntax:\"<length>|auto\";inherits:true;initial-value:1px}}"))),
        ("position-try rules", repeat(n / 4, |i| format!("@position-try --t{i}{{top:0;left:1px}}"))),
        ("a long class name in many rules", repeat(n / 4, |_| format!(".{}{{top:0}}", &long[..40.min(n)]))),
        ("colors", repeat(n / 4, |_| "a{color:color-mix(in srgb,currentColor,light-dark(red,blue) 20%)}".into())),
    ]
}

fn device() -> Device {
    Device { width: 800.0, height: 600.0, device_pixel_ratio: 1.0, ..Device::default() }
}

fn rule_set(sheet: &Rc<Stylesheet>) -> RuleSet {
    let sheets: Sheets = vec![(Origin::Author, sheet.clone(), None)];
    RuleSet::new(&sheets, device(), &[])
}

/// Gives the thread the tables that the first use of the parser makes.
fn warm() {
    for (_, css) in sheets(100) {
        rule_set(&Rc::new(parse_stylesheet(&css, false)));
    }
}

fn selected(name: &str) -> bool {
    std::env::var("SHEET").map_or(true, |s| name.contains(&s))
}

/// The count of each sheet and of its rule set is the memory that they hold.
#[test]
fn the_count_of_a_sheet_is_its_memory() {
    warm();
    let mut failed = Vec::new();
    for (name, css) in sheets(4000).into_iter().filter(|s| selected(s.0)) {
        let budget = Rc::new(Budget::new(usize::MAX, usize::MAX));
        let counter = Counter::new(&budget, false);
        let _scope = count::enter(&counter);
        let before = live();
        let sheet = Rc::new(parse_stylesheet(&css, false));
        let (real, counted) = (live() - before, budget.get());
        let rules = rule_set(&sheet);
        let (real_set, counted_set) = (live() - before - real, budget.get() - counted);
        eprintln!("{name}: {} bytes of text; the sheet has {real}, count {counted}; the rule set has {real_set}, count {counted_set}", css.len());
        for (what, real, counted) in [("sheet", real as f64, counted as f64), ("rule set", real_set as f64, counted_set as f64)] {
            // A small value has no weight in the count.
            if (real - counted).abs() > 16384.0 && !(0.8..=1.25).contains(&(counted / real)) {
                failed.push(format!("{name}: the {what} has {real} bytes, and it counts {counted}"));
            }
        }
        drop((rules, sheet));
        assert_eq!(budget.get(), 0, "{name}");
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// With a small limit, the parser and the maker of the rule set stop near the limit.
#[test]
fn a_sheet_above_the_limit_needs_little_more_memory_than_the_limit() {
    const LIMIT: usize = 4 << 20;
    warm();
    let mut failed = Vec::new();
    for (name, css) in sheets(400_000).into_iter().filter(|s| selected(s.0)) {
        let budget = Rc::new(Budget::new(LIMIT, LIMIT));
        let counter = Counter::new(&budget, false);
        let _scope = count::enter(&counter);
        let ((), most) = peak(|| {
            let sheet = Rc::new(parse_stylesheet(&css, false));
            if !count::full() && !count::take_cut() {
                rule_set(&sheet);
            }
        });
        count::take_cut();
        eprintln!("{name}: {} bytes of text, at most {most} bytes", css.len());
        if most > 4 * LIMIT as isize {
            failed.push(format!("{name}: {} bytes of text need {most} bytes", css.len()));
        }
        assert_eq!(budget.get(), 0, "{name}");
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The memory of an SVG file has its parsed sheets, and a sheet above the limit of a file has no effect. Before this rule
/// a file with 0.8 MB of text held 39 MB that no budget had.
#[test]
fn the_sheets_of_an_svg_file_are_in_the_memory_of_the_file() {
    const LIMIT: isize = 32 << 20;
    let file = |css: &str| format!("<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'><style>{css}</style><rect width='9' height='9'/></svg>");
    let mut wrong = Vec::new();
    for (name, css) in [
        ("many small selectors", format!("{}{{fill:red}}", vec!["*"; 400_000].join(","))),
        ("many selectors in :is()", format!(":is({}){{fill:red}}", vec!["*"; 400_000].join(","))),
        ("rules", repeat(20_000, |i| format!(".a{i}{{fill:red}}"))),
        ("few rules", repeat(500, |i| format!(".a{i}{{fill:red}}"))),
    ] {
        let text = file(&css);
        crate::svg::Document::parse(file("a{fill:red}").as_bytes());
        let before = live();
        let mut bytes = usize::MAX;
        let (document, most) = peak(|| crate::svg::Document::parse_with(text.as_bytes(), &mut 1_000_000_000, &mut bytes));
        let held = live() - before;
        // The text of the file is in the nodes. The rest of a file is small.
        if most > LIMIT * 3 / 2 || held > bytes as isize * 5 / 4 + 100_000 {
            wrong.push(format!("{name}: {} bytes of text: at most {most}, held {held}, stated {bytes}", text.len()));
        }
        drop(document);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
/// The estimate that the parser makes before it parses a value is not above the memory of the value, so it refuses no
/// document that has room. It is not far below that memory.
#[test]
fn the_estimate_of_a_value_is_below_its_memory() {
    let list = |one: &str| vec![one; 4000].join(",");
    let mut wrong = Vec::new();
    for (property, value) in [
        ("text-shadow", list("3px 0 red")),
        ("box-shadow", list("0 0")),
        ("transform", "scale(1) ".repeat(4000)),
        ("filter", "blur(1px) ".repeat(4000)),
        ("width", format!("calc(1em{})", " + 1em".repeat(4000))),
        ("width", format!("min({})", list("1em"))),
        ("background-image", format!("linear-gradient({})", list("red"))),
        ("background-image", list("url(a)")),
        ("background", list("url(a)")),
        ("mask", list("url(a)")),
        ("animation", list("a 1s")),
        ("transition", list("top 1s")),
        ("font-family", list("x")),
        ("grid-template-columns", "1px ".repeat(4000)),
        ("grid-template-areas", format!("\"{}\"", "a ".repeat(4000))),
        ("clip-path", format!("polygon({})", list("1px 2em"))),
        ("clip-path", format!("polygon({})", list("calc(1px + 1%) 2em"))),
        ("clip-path", format!("path(\"M0 0{}\")", "h1".repeat(4000))),
        ("offset-path", format!("polygon({})", list("1px 2em"))),
        ("counter-reset", "a 1 ".repeat(4000)),
        ("content", "\"a\" ".repeat(4000)),
        ("color", "var(--a) ".repeat(4000)),
        ("--x", "var(--a) ".repeat(4000)),
        ("--x", "a b ".repeat(4000)),
        ("will-change", list("top")),
    ] {
        parse_stylesheet("a{color:red}", false);
        let (declarations, most) = peak(|| crate::css::sheet::parse_declaration(property, &value, false));
        assert!(declarations.is_some_and(|d| !d.is_empty()), "{property}");
        let estimate = crate::css::bytes::value_bytes(property, &value) as isize;
        let text = &value[..30.min(value.len())];
        eprintln!("{property}: {text}: the value needs {most} bytes, and the estimate is {estimate}");
        if estimate > most || (estimate * 4 < most && !property.starts_with("--")) || most > 256 * value.len() as isize {
            wrong.push(format!("{property}: {text}: the value needs {most} bytes, and the estimate is {estimate}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn one_list(one: &str, n: usize) -> String {
    vec![one; n].join(",")
}

/// The largest memory of the parse of one long value stays near the limit.
#[test]
fn one_long_value_needs_little_more_memory_than_the_limit() {
    const LIMIT: usize = 32 << 20;
    warm();
    let m = 1_000_000;
    let mut wrong = Vec::new();
    for (name, css) in [
        ("--x: --f(a,a,...)", format!("a{{--x:--f({})}}", one_list("a", m))),
        ("@property syntax a|a|...", format!("@property --p{{syntax:\"{}\";inherits:true;initial-value:a}}", vec!["a"; 2 * m].join("|"))),
        ("anchor-name", format!("a{{anchor-name:{}}}", one_list("--a", m))),
        ("position-try-fallbacks", format!("a{{position-try-fallbacks:{}}}", one_list("--a", m))),
        ("mask-image", format!("a{{mask-image:{}}}", one_list("none", 2 * m))),
        ("grid-template", format!("a{{grid-template:{}/1px}}", "\"a\" 1px ".repeat(m * 2 / 5))),
        ("clip-path: shape()", format!("a{{clip-path:shape(from 0 0,{})}}", one_list("close", m))),
    ] {
        let budget = Rc::new(Budget::new(LIMIT, LIMIT));
        let counter = Counter::new(&budget, false);
        let _scope = count::enter(&counter);
        let ((), most) = peak(|| drop(parse_stylesheet(&css, false)));
        eprintln!("{name}: {} bytes of text need {most} bytes, cut {}", css.len(), count::take_cut());
        if most > 3 * LIMIT as isize {
            wrong.push(format!("{name}: {} bytes of text need {most} bytes", css.len()));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A nested rule that starts with the name of an element and a colon is first read as a declaration, up to the end of the
/// block around it. (Older than the count of the rules, which adds one more scan near the limit.)
#[test]
fn nested_rules_with_an_element_and_a_pseudo_class_need_linear_time() {
    warm();
    let time = |start: &str| {
        let css = format!(".p{{{}}}", repeat(800, |i| format!("{start}:hover .c{i}{{top:0;color:red}}")));
        let begin = std::time::Instant::now();
        assert_eq!(parse_stylesheet(&css, false).rules.len(), 800);
        begin.elapsed().as_secs_f64()
    };
    let (slow, fast) = (time("a"), time("& a"));
    eprintln!("a:hover {slow} s, & a:hover {fast} s");
    assert!(slow < 10.0 * fast, "a:hover {slow} s, & a:hover {fast} s");
}
