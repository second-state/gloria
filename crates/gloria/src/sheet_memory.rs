//! Tests: the count of a parsed style sheet and of a rule set against the memory of the process
//! (docs/browser-design.md, section 9, "The layout limit").

use crate::budget::Budget;
use crate::count::{self, Counter};
use crate::css::cascade::{Origin, RuleSet, Sheets};
use crate::css::sheet::{parse_stylesheet, Device, Stylesheet};
use std::process::Stdio;
use std::rc::Rc;

/// The environment variable that names the case for a child process.
const CASE: &str = "MEMORY_CASE";

/// The memory of the process in bytes, and its largest memory: the status of the process (Linux), or `vmmap` (macOS).
fn memory() -> (i64, i64) {
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        let field = |name: &str| status.lines().find_map(|l| l.strip_prefix(name)).and_then(|l| l.split_ascii_whitespace().next()?.parse::<i64>().ok()).expect("a field") * 1024;
        return (field("VmRSS:"), field("VmHWM:"));
    }
    let out = std::process::Command::new("vmmap").args(["-summary", &std::process::id().to_string()]).output().expect("vmmap");
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let field = |name: &str| {
        let value = text.lines().find_map(|l| l.strip_prefix(name)).expect("a field").trim_ascii();
        let (number, unit) = value.split_at(value.len() - 1);
        let scale = match unit { "K" => 1024.0, "M" => 1048576.0, "G" => 1073741824.0, _ => 1.0 };
        (number.parse::<f64>().expect("a number") * scale) as i64
    };
    (field("Physical footprint:"), field("Physical footprint (peak):"))
}

/// Runs `f`. The second value is the growth of the memory, and the third value is the largest growth in the run.
pub(crate) fn measure<T>(f: impl FnOnce() -> T) -> (T, i64, i64) {
    // The largest memory starts again from the memory of now (Linux).
    let _ = std::fs::write("/proc/self/clear_refs", "5");
    let before = memory().0;
    let out = f();
    let (now, most) = memory();
    (out, now - before, most - before)
}

/// The case of this process, if it is a child of `measure_cases`.
pub(crate) fn child_case() -> Option<String> {
    std::env::var(CASE).ok()
}

/// The text of the case of this process. The parent makes it: the free blocks of that work would hide a part of the growth.
fn child_text() -> String {
    std::io::read_to_string(std::io::stdin()).expect("the text of the case")
}

/// The numbers that a child gives to `measure_cases`.
pub(crate) fn answer(numbers: &[i64]) {
    println!("MEMORY {}", numbers.iter().map(i64::to_string).collect::<Vec<_>>().join(" "));
}

/// Runs the test `test` in a new process for each case, because the memory of a process is not exact after other work. The
/// test finds its case with `child_case`, and it gives its numbers with `answer`.
pub(crate) fn measure_cases(test: &str, cases: &[&str]) -> Vec<Vec<i64>> {
    measure_texts(test, cases, &|_| "")
}

/// `measure_cases` with a text for each case (`child_text`).
fn measure_texts<'a>(test: &str, cases: &[&str], text: &(dyn Fn(usize) -> &'a str + Sync)) -> Vec<Vec<i64>> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let found = std::sync::Mutex::new(vec![Vec::new(); cases.len()]);
    let run = || loop {
        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let Some(case) = cases.get(i) else { return };
        let mut child = std::process::Command::new(std::env::current_exe().expect("the path of the test"));
        // The allocator of glibc gives a large block back to the system at once.
        child.args(["--exact", test, "--nocapture", "--test-threads=1"]).env(CASE, case).env("MALLOC_MMAP_THRESHOLD_", "65536").env("MALLOC_TRIM_THRESHOLD_", "65536");
        let mut child = child.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("a run");
        // A child that needs no text can end before the write.
        let _ = std::io::Write::write_all(&mut child.stdin.take().expect("a pipe"), text(i).as_bytes());
        let out = child.wait_with_output().expect("a run");
        let printed = String::from_utf8_lossy(&out.stdout).to_string();
        let line = printed.lines().find_map(|l| l.split("MEMORY ").nth(1)).unwrap_or_else(|| panic!("{case}: {printed} {}", String::from_utf8_lossy(&out.stderr)));
        found.lock().expect("a lock")[i] = line.split(' ').map(|n| n.parse().expect("a number")).collect();
    };
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(2, |n| n.get()) {
            scope.spawn(run);
        }
    });
    found.into_inner().expect("a lock")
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

/// The count of each sheet with its rule set is the memory that they hold.
#[test]
fn the_count_of_a_sheet_is_its_memory() {
    if let Some(case) = child_case() {
        warm();
        let css = child_text();
        let budget = Rc::new(Budget::new(usize::MAX, usize::MAX));
        let counter = Counter::new(&budget, false);
        let _scope = count::enter(&counter);
        let (held, real, _) = measure(|| {
            let sheet = Rc::new(parse_stylesheet(&css, false));
            let rules = rule_set(&sheet);
            (sheet, rules)
        });
        let counted = budget.get();
        drop(held);
        assert_eq!(budget.get(), 0, "{case}");
        return answer(&[css.len() as i64, real, counted as i64]);
    }
    let all = sheets(100_000);
    let names: Vec<&str> = all.iter().map(|s| s.0).collect();
    let mut failed = Vec::new();
    for (name, found) in names.iter().zip(measure_texts("sheet_memory::the_count_of_a_sheet_is_its_memory", &names, &|i| &all[i].1)) {
        let (real, counted) = (found[1] as f64, found[2] as f64);
        eprintln!("{name}: {} bytes of text; the process grew by {real}, and the count is {counted}", found[0]);
        // The process keeps pages with free blocks, so its growth can be larger than the memory in use. The end of a list with
        // room for more items has no pages, so it can be smaller too. A small value has no weight in the count.
        if (real - counted).abs() > 1e6 && !(0.7..=1.5).contains(&(counted / real)) {
            failed.push(format!("{name}: the process grew by {real} bytes, and the count is {counted}"));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// With a small limit, the parser and the maker of the rule set stop near the limit.
#[test]
fn a_sheet_above_the_limit_needs_little_more_memory_than_the_limit() {
    const LIMIT: usize = 4 << 20;
    if let Some(case) = child_case() {
        warm();
        let css = child_text();
        let budget = Rc::new(Budget::new(LIMIT, LIMIT));
        let counter = Counter::new(&budget, false);
        let _scope = count::enter(&counter);
        let ((), _, most) = measure(|| {
            let sheet = Rc::new(parse_stylesheet(&css, false));
            if !count::full() && !count::take_cut() {
                rule_set(&sheet);
            }
        });
        assert_eq!(budget.get(), 0, "{case}");
        return answer(&[css.len() as i64, most]);
    }
    let all = sheets(400_000);
    let names: Vec<&str> = all.iter().map(|s| s.0).collect();
    let mut failed = Vec::new();
    for (name, found) in names.iter().zip(measure_texts("sheet_memory::a_sheet_above_the_limit_needs_little_more_memory_than_the_limit", &names, &|i| &all[i].1)) {
        eprintln!("{name}: {} bytes of text, at most {} bytes", found[0], found[1]);
        if found[1] > 4 * LIMIT as i64 {
            failed.push(format!("{name}: {} bytes of text need {} bytes", found[0], found[1]));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// Values with many parts: a name, the property, and the value with `n` parts.
fn values(n: usize) -> Vec<(&'static str, &'static str, String)> {
    let list = |one: &str| vec![one; n].join(",");
    vec![
        ("text shadows", "text-shadow", list("3px 0 red")),
        ("box shadows", "box-shadow", list("0 0")),
        ("transforms", "transform", "scale(1) ".repeat(n)),
        ("filters", "filter", "blur(1px) ".repeat(n)),
        ("a calculation", "width", format!("calc(1em{})", " + 1em".repeat(n))),
        ("min()", "width", format!("min({})", list("1em"))),
        ("a gradient", "background-image", format!("linear-gradient({})", list("red"))),
        ("images", "background-image", list("url(a)")),
        ("backgrounds", "background", list("url(a)")),
        ("masks", "mask", list("url(a)")),
        ("animations", "animation", list("a 1s")),
        ("transitions", "transition", list("top 1s")),
        ("families", "font-family", list("x")),
        ("families in a shorthand", "font", format!("12px {}", list("x"))),
        ("tracks", "grid-template-columns", "1px ".repeat(n)),
        ("areas", "grid-template-areas", format!("\"{}\"", "a ".repeat(n))),
        ("rows of areas", "grid-template", format!("{}/1px", "\"a\" 1px ".repeat(n))),
        ("a polygon", "clip-path", format!("polygon({})", list("1px 2em"))),
        ("a polygon with calculations", "clip-path", format!("polygon({})", list("calc(1px + 1%) 2em"))),
        ("a path with small commands", "clip-path", format!("path(\"M0 0{}\")", "h1".repeat(n))),
        ("a path with curves", "clip-path", format!("path(\"M0 0{}\")", "C1.5-2.25.5 3 4 5".repeat(n))),
        ("a path without letters", "clip-path", format!("path(\"M0 0h{}\")", "1 ".repeat(n))),
        ("a motion path", "offset-path", format!("polygon({})", list("1px 2em"))),
        ("a shape", "clip-path", format!("shape(from 0 0,{})", list("close"))),
        ("counters", "counter-reset", "a 1 ".repeat(n)),
        ("content", "content", "\"a\" ".repeat(n)),
        ("references", "color", "var(--a) ".repeat(n)),
        ("references in a custom property", "--x", "var(--a) ".repeat(n)),
        ("arguments of a function", "--x", format!("--f({})", list("a"))),
        ("a plain custom property", "--x", "a b ".repeat(n)),
        ("will-change", "will-change", list("top")),
        ("anchor names", "anchor-name", list("--a")),
    ]
}

/// The estimate that the parser makes before it parses a value is not above the memory of the value, so it refuses no
/// document that has room. It is not far below that memory.
#[test]
fn the_estimate_of_a_value_is_below_its_memory() {
    const PARTS: usize = 60_000;
    if let Some(case) = child_case() {
        let (_, property, _) = values(1).into_iter().find(|v| v.0 == case).expect("a value");
        let value = child_text();
        parse_stylesheet("a{color:red}", false);
        let (declarations, _, most) = measure(|| crate::css::sheet::parse_declaration(property, &value, false));
        assert!(declarations.is_some_and(|d| !d.is_empty()), "{case}");
        return answer(&[value.len() as i64, most, crate::css::bytes::value_bytes(property, &value) as i64]);
    }
    let all = values(PARTS);
    let names: Vec<&str> = all.iter().map(|v| v.0).collect();
    let mut wrong = Vec::new();
    for ((name, property, _), found) in all.iter().zip(measure_texts("sheet_memory::the_estimate_of_a_value_is_below_its_memory", &names, &|i| &all[i].2)) {
        let [text, most, estimate] = found[..] else { panic!("three numbers") };
        eprintln!("{name}: {text} bytes of text need {most} bytes, and the estimate is {estimate}");
        // The memory of a process comes in pages.
        let small = most < 2 << 20;
        if estimate > most + 200_000 || (estimate * 4 < most && !small) || most > 256 * text {
            wrong.push(format!("{name} ({property}): {text} bytes of text need {most} bytes, and the estimate is {estimate}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The memory of an SVG file has its parsed sheets, and a sheet above the limit of a file has no effect. Before this rule
/// a file with 0.8 MB of text held 39 MB that no budget had.
#[test]
fn the_sheets_of_an_svg_file_are_in_the_memory_of_the_file() {
    const LIMIT: i64 = 32 << 20;
    const CASES: [&str; 4] = ["many small selectors", "many selectors in :is()", "rules", "few rules"];
    if let Some(case) = child_case() {
        let file = |css: &str| format!("<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'><style>{css}</style><rect width='9' height='9'/></svg>");
        let text = file(&match &*case {
            "many small selectors" => format!("{}{{fill:red}}", one_list("*", 400_000)),
            "many selectors in :is()" => format!(":is({}){{fill:red}}", one_list("*", 400_000)),
            "rules" => repeat(20_000, |i| format!(".a{i}{{fill:red}}")),
            _ => repeat(500, |i| format!(".a{i}{{fill:red}}")),
        });
        crate::svg::Document::parse(file("a{fill:red}").as_bytes());
        let mut bytes = usize::MAX;
        let (document, held, most) = measure(|| crate::svg::Document::parse_with(text.as_bytes(), &mut 1_000_000_000, &mut bytes));
        assert!(document.is_some());
        return answer(&[text.len() as i64, held, most, bytes as i64]);
    }
    let mut wrong = Vec::new();
    for (name, found) in CASES.iter().zip(measure_cases("sheet_memory::the_sheets_of_an_svg_file_are_in_the_memory_of_the_file", &CASES)) {
        let [text, held, most, stated] = found[..] else { panic!("four numbers") };
        // The text of the file is in the nodes. The rest of a file is small.
        let line = format!("{name}: {text} bytes of text: at most {most}, held {held}, stated {stated}");
        eprintln!("{line}");
        if most > LIMIT * 3 / 2 || held > stated * 5 / 4 + 1_500_000 {
            wrong.push(line);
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
    const CASES: [&str; 7] = ["--f()", "@property", "anchor-name", "position-try-fallbacks", "mask-image", "grid-template", "shape()"];
    if let Some(case) = child_case() {
        let m = 1_000_000;
        let css = match &*case {
            "--f()" => format!("a{{--x:--f({})}}", one_list("a", m)),
            "@property" => format!("@property --p{{syntax:\"{}\";inherits:true;initial-value:a}}", vec!["a"; 2 * m].join("|")),
            "anchor-name" => format!("a{{anchor-name:{}}}", one_list("--a", m)),
            "position-try-fallbacks" => format!("a{{position-try-fallbacks:{}}}", one_list("--a", m)),
            "mask-image" => format!("a{{mask-image:{}}}", one_list("none", 2 * m)),
            "grid-template" => format!("a{{grid-template:{}/1px}}", "\"a\" 1px ".repeat(m * 2 / 5)),
            _ => format!("a{{clip-path:shape(from 0 0,{})}}", one_list("close", m)),
        };
        warm();
        let counter = Counter::new(&Rc::new(Budget::new(LIMIT, LIMIT)), false);
        let _scope = count::enter(&counter);
        let ((), _, most) = measure(|| drop(parse_stylesheet(&css, false)));
        return answer(&[css.len() as i64, most]);
    }
    let mut wrong = Vec::new();
    for (name, found) in CASES.iter().zip(measure_cases("sheet_memory::one_long_value_needs_little_more_memory_than_the_limit", &CASES)) {
        eprintln!("{name}: {} bytes of text need {} bytes", found[0], found[1]);
        if found[1] > 3 * LIMIT as i64 {
            wrong.push(format!("{name}: {} bytes of text need {} bytes", found[0], found[1]));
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
