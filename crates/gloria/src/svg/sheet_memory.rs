//! Tests: the memory of the style sheets of an SVG file against the memory of the process.
use super::sheet::{sheet_bytes, styler_bytes};
use super::Document;
use crate::sheet_memory::{answer, child_case, measure, measure_cases, repeat};

fn parse(text: &str) -> (Document, usize) {
    let mut bytes = usize::MAX;
    let d = Document::parse_with(text.as_bytes(), &mut 1_000_000_000_000, &mut bytes).expect("a file");
    (d, bytes)
}

/// A file with an animation keeps its rule set (`Styler::rules`). The page must count these bytes for the drawing.
#[test]
fn the_rule_set_of_a_file_with_an_animation_is_in_the_memory_of_the_drawing() {
    if child_case().is_some() {
        let css = format!("@keyframes k{{from{{opacity:0}}to{{opacity:1}}}}rect{{animation:k 9s infinite}}{}", repeat(40_000, |i| format!("#a{i}{{x:0}}")));
        let (base, _) = parse(&format!("<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'><style>{css}</style><rect width='9' height='9'/></svg>"));
        let css = base.css.0.clone().expect("a sheet");
        let mut document = base.clone();
        let ((styler, lists), held, _) = measure(|| css.style(&mut document, css.device, Some((0.0, 1.0)), &mut 1_000_000_000_000));
        assert!(styler.is_some());
        return answer(&[held, (lists + styler_bytes(base.tree.nodes.len())) as i64]);
    }
    let found = measure_cases("svg::sheet_memory::the_rule_set_of_a_file_with_an_animation_is_in_the_memory_of_the_drawing", &["one"]);
    let (held, counted) = (found[0][0], found[0][1]);
    assert!(held <= 2 * counted && counted <= 2 * held, "the drawing holds {held}, and the page counts {counted}");
}

/// A sheet that fits in the limit of a file has a rule set that does not fit. The file shows the first rules without the last one.
#[test]
fn a_file_has_all_rules_or_no_rule() {
    for n in [1_000, 60_000, 80_000, 100_000] {
        let css = format!("rect{{fill:#010203}}{}rect{{fill:#040506}}", repeat(n, |i| format!("#a{i:x}{{x:0}}")));
        let text = format!("<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'><style>{css}</style><rect width='9' height='9'/></svg>");
        let (d, _) = parse(&text);
        let spec = format!("{:?}", d.tree.nodes.iter().find(|n| &*n.name == "rect").expect("a rect").spec);
        let first = spec.contains("r: 1") || spec.contains("1, 2, 3");
        let last = spec.contains("r: 4") || spec.contains("4, 5, 6");
        eprintln!("{n} rules, {} bytes, sheets {}: first {first} last {last} {}", css.len(), sheet_bytes(&d), &spec[..spec.len().min(if n == 1000 { 300 } else { 0 })]);
        assert!(!first, "{n} rules: the file shows the first rule, and the last rule wins");
    }
}

/// The value of a `style` attribute of a file needs little more than the limit of the styles of a file (96 MiB). Without
/// the limit this one needs 470 MB.
#[test]
fn a_style_attribute_of_a_file_has_the_limit_of_the_styles() {
    if child_case().is_some() {
        let text = format!("<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'><rect width='9' height='9' style='--x:--f({})'/></svg>", vec!["a"; 3_000_000].join(","));
        let ((), _, most) = measure(|| drop(parse(&text)));
        return answer(&[most]);
    }
    let most = measure_cases("svg::sheet_memory::a_style_attribute_of_a_file_has_the_limit_of_the_styles", &["one"])[0][0];
    assert!(most < 96 << 20, "the file needs {most} bytes");
}
