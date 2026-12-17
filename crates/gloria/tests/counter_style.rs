//! Tests of counter styles (CSS Counter Styles Level 3): the `@counter-style` rule, `symbols()`, the predefined
//! styles, `CSSCounterStyleRule`, and the limits for input that is not trusted. The values come from the examples
//! of the standard.

mod common;

use common::*;

const BASE: &str = "<!doctype html><style>html,body{margin:0} ol{margin:0;padding-left:200px}</style>";

fn eval(h: &mut Harness, js: &str) -> String {
    h.page.eval(js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

/// The texts of the layout dump, in the order of the document.
fn texts(h: &Harness) -> Vec<String> {
    h.page
        .dump_layout()
        .lines()
        .filter_map(|l| l.trim_start().strip_prefix("text \""))
        .map(|l| l[..l.rfind('"').expect("the end of the text")].to_string())
        .collect()
}

/// The markers of a list with the style sheet `css`, the value of `list-style-type`, and one item for each
/// number. Each marker has its prefix and its suffix, without the space at its end.
fn markers(css: &str, style: &str, numbers: &[i32]) -> Vec<String> {
    let items: String = numbers.iter().map(|n| format!("<li value={n}></li>")).collect();
    let h = harness(&format!("{BASE}<style>{css}</style><ol style=\"list-style-type: {style}\">{items}</ol>"));
    let out = texts(&h);
    assert_eq!(out.len(), numbers.len(), "{style}: {out:?}");
    out.into_iter().map(|t| t.trim_end_matches(' ').to_string()).collect()
}

/// The text of `counter(c, style)` for each number.
fn counters(css: &str, style: &str, numbers: &[i32]) -> Vec<String> {
    let items: String = numbers.iter().map(|n| format!("<p style='counter-reset: c {n}'></p>")).collect();
    let h = harness(&format!("{BASE}<style>{css} p::before {{ content: counter(c, {style}) }}</style>{items}"));
    let out = texts(&h);
    assert_eq!(out.len(), numbers.len(), "{style}: {out:?}");
    out
}

fn one(css: &str, style: &str, n: i32) -> String {
    counters(css, style, &[n]).remove(0)
}

#[test]
fn the_cyclic_system() {
    let css = "@counter-style tri { system: cyclic; symbols: ‣ '+' x; suffix: ' ' }";
    assert_eq!(counters(css, "tri", &[1, 2, 3, 4, 5, 0, -1, -2, -3]), ["‣", "+", "x", "‣", "+", "x", "+", "‣", "x"]);
    assert_eq!(markers(css, "tri", &[1, 2]), ["‣", "+"]);
}

#[test]
fn the_fixed_system() {
    let css = "@counter-style box-corner { system: fixed; symbols: ◰ ◳ ◲ ◱; suffix: ': ' }
               @counter-style from-five { system: fixed 5; symbols: a b c }";
    // The fallback style gives the text of a value without a symbol. The suffix is the suffix of the style.
    assert_eq!(markers(css, "box-corner", &[1, 2, 3, 4, 5, 6, 0]), ["◰:", "◳:", "◲:", "◱:", "5:", "6:", "0:"]);
    assert_eq!(counters(css, "from-five", &[4, 5, 6, 7, 8, -1]), ["4", "a", "b", "c", "8", "-1"]);
}

#[test]
fn the_symbolic_system() {
    let css = "@counter-style footnote { system: symbolic; symbols: '*' ⁑ † ‡; suffix: ' ' }";
    assert_eq!(counters(css, "footnote", &[1, 2, 3, 4, 5, 6, 7, 9]), ["*", "⁑", "†", "‡", "**", "⁑⁑", "††", "***"]);
    // The range of the system starts at 1.
    assert_eq!(counters(css, "footnote", &[0, -1]), ["0", "-1"]);
}

#[test]
fn the_alphabetic_system() {
    let css = "@counter-style go { system: alphabetic; symbols: '⚪' '⚫'; suffix: ' ' }";
    assert_eq!(counters(css, "go", &[1, 2, 3, 4, 5, 6, 7]), ["⚪", "⚫", "⚪⚪", "⚪⚫", "⚫⚪", "⚫⚫", "⚪⚪⚪"]);
    assert_eq!(counters(css, "go", &[0, -3]), ["0", "-3"]);
    // An alphabetic system needs two symbols: the rule defines no style, and the name is `decimal`.
    assert_eq!(one("@counter-style solo { system: alphabetic; symbols: a }", "solo", 3), "3");
}

#[test]
fn the_numeric_system() {
    let css = "@counter-style trinary { system: numeric; symbols: '0' '1' '2' }";
    assert_eq!(counters(css, "trinary", &[0, 1, 2, 3, 4, 5, 6, 9, -4]), ["0", "1", "2", "10", "11", "12", "20", "100", "-11"]);
    assert_eq!(markers(css, "trinary", &[5]), ["12."]);
    assert_eq!(one("@counter-style solo { system: numeric; symbols: a }", "solo", 3), "3");
}

#[test]
fn the_additive_system() {
    let css = "@counter-style dice { system: additive; additive-symbols: 6 ⚅, 5 ⚄, 4 ⚃, 3 ⚂, 2 ⚁, 1 ⚀; suffix: ' ' }
               @counter-style zero { system: additive; additive-symbols: 5 V, 0 none-here }
               @counter-style gaps { system: additive; additive-symbols: 'x' 4, 3 'y' }";
    assert_eq!(counters(css, "dice", &[1, 6, 7, 11, 12, 13]), ["⚀", "⚅", "⚅⚀", "⚅⚄", "⚅⚅", "⚅⚅⚀"]);
    // A value of 0 needs a symbol with the weight 0. A negative value has the sign.
    assert_eq!(counters(css, "dice", &[0]), ["0"]);
    // The range of the system has no negative value.
    assert_eq!(counters(css, "zero", &[0, 10, -5]), ["none-here", "VV", "-5"]);
    // A value that the weights cannot make uses the fallback style.
    assert_eq!(counters(css, "zero", &[7]), ["7"]);
    assert_eq!(counters(css, "gaps", &[3, 4, 5, 7, 8]), ["y", "x", "5", "xy", "xx"]);
    // The weights must go down.
    assert_eq!(one("@counter-style up { system: additive; additive-symbols: 1 a, 2 b }", "up", 2), "2");
    assert_eq!(one("@counter-style same { system: additive; additive-symbols: 2 a, 2 b }", "same", 2), "2");
}

#[test]
fn the_extends_system() {
    let css = "@counter-style paren { system: extends decimal; suffix: ') ' }
               @counter-style roman-box { system: extends upper-roman; prefix: '['; suffix: '] '; fallback: lower-alpha }
               @counter-style deep { system: extends roman-box; negative: '~' }
               @counter-style bad { system: extends decimal; symbols: a b }
               @counter-style ghost { system: extends no-such-style; suffix: '!' }";
    assert_eq!(markers(css, "paren", &[1, 12]), ["1)", "12)"]);
    assert_eq!(markers(css, "roman-box", &[4, 9]), ["[IV]", "[IX]"]);
    // The range of the style that it extends, and its own fallback.
    assert_eq!(markers(css, "roman-box", &[4000]), ["[ewv]"]);
    // A descriptor that a style does not have comes from the style that it extends.
    assert_eq!(markers(css, "deep", &[14]), ["[XIV]"]);
    // `extends` with symbols defines no style.
    assert_eq!(markers(css, "bad", &[3]), ["3."]);
    // A name without a rule is `decimal`.
    assert_eq!(markers(css, "ghost", &[3]), ["3!"]);
}

#[test]
fn the_negative_the_pad_and_the_range_descriptors() {
    let css = "@counter-style acct { system: extends decimal; negative: '(' ')' }
               @counter-style three { system: extends decimal; pad: 3 '0' }
               @counter-style wide-pad { system: extends decimal; pad: 4 'ab' }
               @counter-style some { system: cyclic; symbols: x; range: 2 4, 7 infinite, infinite -5; fallback: upper-roman }
               @counter-style auto-range { system: alphabetic; symbols: a b; range: auto }
               @counter-style bad-range { system: cyclic; symbols: x; range: 4 2 }";
    assert_eq!(counters(css, "acct", &[-2, -1, 0, 1]), ["(2)", "(1)", "0", "1"]);
    assert_eq!(counters(css, "three", &[1, 20, 300, 4000, -5]), ["001", "020", "300", "4000", "-05"]);
    assert_eq!(counters(css, "wide-pad", &[7, -7]), ["ababab7", "-abab7"]);
    assert_eq!(counters(css, "decimal-leading-zero", &[1, -1, 10, -10]), ["01", "-1", "10", "-10"]);
    assert_eq!(counters(css, "some", &[1, 2, 4, 5, 6, 7, 99, -5, -6, -4]), ["I", "x", "x", "V", "VI", "x", "x", "x", "x", "-4"]);
    assert_eq!(counters(css, "auto-range", &[0, 1]), ["0", "a"]);
    // A range that is not valid is dropped: the style has the range of its system.
    assert_eq!(counters(css, "bad-range", &[3, 9]), ["x", "x"]);
}

#[test]
fn the_prefix_the_suffix_and_the_fallback_descriptors() {
    let css = "@counter-style chapter { system: extends decimal; prefix: 'Chapter '; suffix: ': ' }
               @counter-style ident-affix { system: cyclic; symbols: x; prefix: lead; suffix: tail }
               @counter-style one-two { system: fixed; symbols: A B; fallback: three-four; suffix: ')' }
               @counter-style three-four { system: fixed 3; symbols: C D; fallback: lower-roman; suffix: '?' }";
    assert_eq!(markers(css, "chapter", &[3]), ["Chapter 3:"]);
    assert_eq!(markers(css, "ident-affix", &[3]), ["leadxtail"]);
    // `counter()` has no prefix and no suffix.
    assert_eq!(counters(css, "chapter", &[3]), ["3"]);
    // The fallback gives the representation only; the prefix and the suffix are those of the first style.
    assert_eq!(markers(css, "one-two", &[1, 2, 3, 4, 5]), ["A)", "B)", "C)", "D)", "v)"]);
}

#[test]
fn the_symbols_function() {
    let none = "";
    assert_eq!(markers(none, "symbols('*' '†' '‡')", &[1, 2, 3, 4]), ["*", "†", "‡", "**"]);
    assert_eq!(markers(none, "symbols(cyclic '*' '†')", &[1, 2, 3]), ["*", "†", "*"]);
    assert_eq!(markers(none, "symbols(numeric '0' '1')", &[5]), ["101"]);
    assert_eq!(markers(none, "symbols(alphabetic 'x' 'y')", &[3]), ["xx"]);
    // The fallback of `symbols()` is `decimal`. Its suffix is a space, also for the fallback.
    assert_eq!(markers(none, "symbols(fixed 'a' 'b')", &[1, 2, 3]), ["a", "b", "3"]);
    assert_eq!(counters(none, "symbols(cyclic 'o')", &[9]), ["o"]);
    let mut h = harness(&format!("{BASE}<ol id=a style=\"list-style-type: symbols(cyclic 'a' 'b')\"><li></li></ol>"));
    assert_eq!(eval(&mut h, "getComputedStyle(document.getElementById('a')).listStyleType"), "symbols(cyclic \"a\" \"b\")");
    let supports = |h: &mut Harness, value: &str| eval(h, &format!("CSS.supports('list-style-type', {value:?})"));
    assert_eq!(supports(&mut h, "symbols('a')"), "true");
    assert_eq!(supports(&mut h, "symbols(symbolic 'a' 'b')"), "true");
    // Not valid: no symbol, one symbol for a system that needs two, a system of the rule only, an identifier.
    assert_eq!(supports(&mut h, "symbols()"), "false");
    assert_eq!(supports(&mut h, "symbols(cyclic)"), "false");
    assert_eq!(supports(&mut h, "symbols(numeric 'a')"), "false");
    assert_eq!(supports(&mut h, "symbols(alphabetic 'a')"), "false");
    assert_eq!(supports(&mut h, "symbols(additive 'a' 'b')"), "false");
    assert_eq!(supports(&mut h, "symbols(cyclic a b)"), "false");
    assert_eq!(supports(&mut h, "symbols(cyclic url(a.png))"), "false");
}

#[test]
fn the_predefined_numeric_styles() {
    let c = |style: &str, n: i32| one("", style, n);
    for (style, want) in [
        ("decimal", "1234567890"),
        ("arabic-indic", "١٢٣٤٥٦٧٨٩٠"),
        ("bengali", "১২৩৪৫৬৭৮৯০"),
        ("cambodian", "១២៣៤៥៦៧៨៩០"),
        ("khmer", "១២៣៤៥៦៧៨៩០"),
        ("cjk-decimal", "一二三四五六七八九〇"),
        ("devanagari", "१२३४५६७८९०"),
        ("gujarati", "૧૨૩૪૫૬૭૮૯૦"),
        ("gurmukhi", "੧੨੩੪੫੬੭੮੯੦"),
        ("kannada", "೧೨೩೪೫೬೭೮೯೦"),
        ("lao", "໑໒໓໔໕໖໗໘໙໐"),
        ("malayalam", "൧൨൩൪൫൬൭൮൯൦"),
        ("mongolian", "᠑᠒᠓᠔᠕᠖᠗᠘᠙᠐"),
        ("myanmar", "၁၂၃၄၅၆၇၈၉၀"),
        ("oriya", "୧୨୩୪୫୬୭୮୯୦"),
        ("persian", "۱۲۳۴۵۶۷۸۹۰"),
        ("tamil", "௧௨௩௪௫௬௭௮௯௦"),
        ("telugu", "౧౨౩౪౫౬౭౮౯౦"),
        ("thai", "๑๒๓๔๕๖๗๘๙๐"),
        ("tibetan", "༡༢༣༤༥༦༧༨༩༠"),
    ] {
        assert_eq!(c(style, 1234567890), want, "{style}");
    }
    assert_eq!(c("decimal-leading-zero", 5), "05");
    // `cjk-decimal` has no negative numbers.
    assert_eq!(c("cjk-decimal", -3), "-3");
    assert_eq!(markers("", "cjk-decimal", &[10]), ["一〇、"]);
    assert_eq!(markers("", "persian", &[10]), ["۱۰."]);
}

#[test]
fn the_predefined_alphabetic_and_additive_styles() {
    let c = |style: &str, n: i32| one("", style, n);
    for (style, n, want) in [
        ("lower-alpha", 28, "ab"),
        ("lower-latin", 3, "c"),
        ("upper-alpha", 27, "AA"),
        ("upper-latin", 26, "Z"),
        ("lower-greek", 24, "ω"),
        ("lower-greek", 25, "αα"),
        ("hiragana", 1, "あ"),
        ("hiragana", 48, "ん"),
        ("hiragana-iroha", 1, "い"),
        ("hiragana-iroha", 47, "す"),
        ("katakana", 5, "オ"),
        ("katakana", 49, "アア"),
        ("katakana-iroha", 2, "ロ"),
        ("katakana-iroha", 48, "イイ"),
        ("lower-roman", 3999, "mmmcmxcix"),
        ("lower-roman", 4000, "4000"),
        ("lower-roman", 0, "0"),
        ("upper-roman", 1888, "MDCCCLXXXVIII"),
        ("upper-roman", -4, "-4"),
        ("armenian", 1, "Ա"),
        ("armenian", 9999, "ՔՋՂԹ"),
        ("armenian", 10000, "10000"),
        ("upper-armenian", 25, "ԻԵ"),
        ("lower-armenian", 25, "իե"),
        ("georgian", 1, "ა"),
        ("georgian", 19999, "ჵჰშჟთ"),
        ("georgian", 20000, "20000"),
        ("hebrew", 1, "א"),
        ("hebrew", 15, "טו"),
        ("hebrew", 16, "טז"),
        ("hebrew", 24, "כד"),
        ("hebrew", 499, "תצט"),
        ("hebrew", 10999, "י׳תתקצט"),
        ("hebrew", 11000, "11000"),
        ("cjk-earthly-branch", 1, "子"),
        ("cjk-earthly-branch", 12, "亥"),
        ("cjk-earthly-branch", 13, "一三"),
        ("cjk-heavenly-stem", 10, "癸"),
        ("cjk-heavenly-stem", 11, "一一"),
        ("disc", 7, "•"),
        ("circle", 7, "◦"),
        ("square", 7, "▪"),
        ("disclosure-open", 7, "▾"),
        ("disclosure-closed", 7, "▸"),
    ] {
        assert_eq!(c(style, n), want, "{style} {n}");
    }
    assert_eq!(markers("", "hiragana", &[2]), ["い、"]);
    assert_eq!(markers("", "cjk-heavenly-stem", &[2, 11]), ["乙、", "一一、"]);
    assert_eq!(markers("", "upper-roman", &[2]), ["II."]);
    // The name of a predefined style has no case.
    assert_eq!(markers("", "UPPER-Roman", &[2]), ["II."]);
}

#[test]
fn the_long_east_asian_styles() {
    let c = |style: &str, n: i32| one("", style, n);
    for (style, n, want) in [
        ("japanese-informal", 0, "〇"),
        ("japanese-informal", 10, "十"),
        ("japanese-informal", 11, "十一"),
        ("japanese-informal", 1111, "千百十一"),
        ("japanese-informal", 2305, "二千三百五"),
        ("japanese-informal", -45, "マイナス四十五"),
        ("japanese-informal", 10000, "一〇〇〇〇"),
        ("japanese-formal", 0, "零"),
        ("japanese-formal", 1111, "壱阡壱百壱拾壱"),
        ("japanese-formal", 2305, "弐阡参百伍"),
        ("korean-hangul-formal", 0, "영"),
        ("korean-hangul-formal", 1111, "일천일백일십일"),
        ("korean-hangul-formal", 9080, "구천팔십"),
        ("korean-hangul-formal", -3, "마이너스 삼"),
        ("korean-hanja-informal", 1111, "千百十一"),
        ("korean-hanja-informal", 5020, "五千二十"),
        ("korean-hanja-formal", 1111, "壹仟壹百壹拾壹"),
        ("korean-hanja-formal", 23, "貳拾參"),
        ("simp-chinese-informal", 0, "零"),
        ("simp-chinese-informal", 10, "十"),
        ("simp-chinese-informal", 15, "十五"),
        ("simp-chinese-informal", 110, "一百一十"),
        ("simp-chinese-informal", 1001, "一千零一"),
        ("simp-chinese-informal", 2010, "二千零一十"),
        ("simp-chinese-informal", -15, "负十五"),
        ("simp-chinese-formal", 10, "壹拾"),
        ("simp-chinese-formal", 9999, "玖仟玖佰玖拾玖"),
        ("trad-chinese-informal", 21, "二十一"),
        ("trad-chinese-informal", -21, "負二十一"),
        ("trad-chinese-formal", 2036, "貳仟零參拾陸"),
        ("cjk-ideographic", 18, "十八"),
        ("simp-chinese-informal", 10000, "一〇〇〇〇"),
        ("ethiopic-numeric", 1, "፩"),
        ("ethiopic-numeric", 10, "፲"),
        ("ethiopic-numeric", 99, "፺፱"),
        ("ethiopic-numeric", 100, "፻"),
        ("ethiopic-numeric", 101, "፻፩"),
        ("ethiopic-numeric", 222, "፪፻፳፪"),
        ("ethiopic-numeric", 10000, "፼"),
        ("ethiopic-numeric", 1000000, "፻፼"),
        ("ethiopic-numeric", 78010092, "፸፰፻፩፼፺፪"),
        ("ethiopic-numeric", 0, "0"),
        ("ethiopic-numeric", -5, "-5"),
    ] {
        assert_eq!(c(style, n), want, "{style} {n}");
    }
    assert_eq!(markers("", "japanese-formal", &[3]), ["参、"]);
    assert_eq!(markers("", "korean-hanja-formal", &[3]), ["參,"]);
    assert_eq!(markers("", "simp-chinese-formal", &[3]), ["叁、"]);
    assert_eq!(markers("", "ethiopic-numeric", &[3]), ["፫/"]);
}

#[test]
fn a_rule_of_a_page_replaces_a_predefined_style() {
    // The page can define each name again, but not `decimal`, `disc`, `square`, `circle`, and the two
    // disclosure styles.
    let css = "@counter-style upper-roman { system: cyclic; symbols: R }
               @counter-style decimal { system: cyclic; symbols: D }
               @counter-style disc { system: cyclic; symbols: D }
               @counter-style none { system: cyclic; symbols: N }
               @counter-style initial { system: cyclic; symbols: N }";
    assert_eq!(markers(css, "upper-roman", &[4]), ["R."]);
    assert_eq!(markers(css, "decimal", &[4]), ["4."]);
    assert_eq!(markers(css, "decimal-leading-zero", &[4]), ["04."]);
    assert_eq!(counters(css, "disc", &[4]), ["•"]);
    // A style that names the changed style gets the new one.
    assert_eq!(one(&format!("{css} @counter-style x {{ system: fixed; symbols: a; fallback: upper-roman }}"), "x", 2), "R");
    // The name of a rule of a page has case; only the predefined names do not.
    let css = "@counter-style Mine { system: cyclic; symbols: M } @counter-style mine { system: cyclic; symbols: m }";
    assert_eq!(counters(css, "Mine", &[1]), ["M"]);
    assert_eq!(counters(css, "mine", &[1]), ["m"]);
    assert_eq!(counters(css, "MINE", &[1]), ["1"]);
}

#[test]
fn the_last_rule_and_the_last_layer_win() {
    let css = "@counter-style a { system: cyclic; symbols: one } @counter-style a { system: cyclic; symbols: two }";
    assert_eq!(one(css, "a", 1), "two");
    let css = "@layer first, second;
               @layer second { @counter-style a { system: cyclic; symbols: second } }
               @layer first { @counter-style a { system: cyclic; symbols: first } }";
    assert_eq!(one(css, "a", 1), "second");
    let css = "@layer l { @counter-style a { system: cyclic; symbols: layered } } @counter-style a { system: cyclic; symbols: plain }
               @layer l { @counter-style a { system: cyclic; symbols: again } }";
    assert_eq!(one(css, "a", 1), "plain");
    // A rule in `@media` that does not match is not there. A rule that defines no style does not replace one.
    let css = "@counter-style a { system: cyclic; symbols: all } @media (max-width: 10px) { @counter-style a { system: cyclic; symbols: narrow } }
               @media (min-width: 10px) { @counter-style b { system: cyclic; symbols: wide } } @counter-style a { system: cyclic }";
    assert_eq!(one(css, "a", 1), "all");
    assert_eq!(one(css, "b", 1), "wide");
}

#[test]
fn a_descriptor_that_is_not_valid_is_dropped() {
    let css = "@counter-style a { system: cyclic; symbols: ok; symbols: ; suffix: 1; prefix: url(x.png); pad: -1 '0'; negative: 'a' 'b' 'c';
                 range: 1; fallback: none; system: nonsense; unknown: 1; additive-symbols: -1 x; pad: 2 }";
    assert_eq!(markers(css, "a", &[1]), ["ok."]);
    // An image is not a symbol in this engine: the descriptor is dropped, and the rule defines no style.
    assert_eq!(markers("@counter-style img { system: cyclic; symbols: url(a.png) }", "img", &[1]), ["1."]);
    // The later valid declaration wins.
    assert_eq!(markers("@counter-style b { system: cyclic; symbols: x; symbols: y; suffix: '>'; suffix: 3 }", "b", &[1]), ["y>"]);
    // `fixed` with a number that is not an integer is not valid, so the system is `symbolic`.
    assert_eq!(counters("@counter-style c { system: fixed 1.5; symbols: s }", "c", &[2]), ["ss"]);
}

#[test]
fn counter_and_counters_use_the_styles() {
    let h = harness(&format!(
        "{BASE}<style>@counter-style stars {{ system: symbolic; symbols: '*'; suffix: ' ' }}
         ol {{ counter-reset: item; list-style: none }} li {{ counter-increment: item }}
         li::before {{ content: counters(item, '/', stars) ' ' counter(item, upper-roman) ' ' counter(item, symbols(cyclic 'p' 'q')) }}</style>
         <ol><li>a<ol><li>b</li><li>c</li></ol></li><li>d</li></ol>"
    ));
    let out = texts(&h);
    // UAX 14 has a break opportunity after the solidus, so `*/*` is two text fragments.
    assert_eq!(out.join(" "), "* I p a */ * I p b */ ** II q c ** II q d");
}

#[test]
fn a_marker_in_the_line_has_the_suffix() {
    let h = harness(&format!(
        "{BASE}<style>@counter-style tight {{ system: extends decimal; suffix: ')' }} ol {{ list-style-position: inside }}</style>
         <ol style='list-style-type: tight'><li>a</li></ol><ol style='list-style-type: lower-alpha'><li>b</li></ol>"
    ));
    let out = texts(&h);
    assert_eq!(out, ["1)", "a", "a. ", "b"], "{out:?}");
}

#[test]
fn a_change_of_a_rule_updates_the_markers() {
    let mut h = harness(&format!(
        "{BASE}<style id=s>@counter-style a {{ system: cyclic; symbols: x }}</style><ol style='list-style-type: a'><li></li></ol><p id=p></p>"
    ));
    assert_eq!(texts(&h), ["x. "]);
    eval(&mut h, "document.getElementById('s').sheet.insertRule('@counter-style a { system: cyclic; symbols: y; suffix: \"\" }', 1)");
    h.page.pump();
    assert_eq!(texts(&h), ["y"]);
    eval(&mut h, "document.getElementById('s').sheet.deleteRule(1); document.getElementById('s').sheet.deleteRule(0)");
    h.page.pump();
    assert_eq!(texts(&h), ["1. "]);
    eval(&mut h, "document.getElementById('s').textContent = '@counter-style a { system: numeric; symbols: o i }'");
    h.page.pump();
    assert_eq!(texts(&h), ["i. "]);
    eval(&mut h, "document.querySelector('ol').style.listStyleType = 'lower-roman'");
    h.page.pump();
    assert_eq!(texts(&h), ["i. "]);
    eval(&mut h, "document.querySelector('ol').start = 4");
    h.page.pump();
    assert_eq!(texts(&h), ["iv. "]);
    h.page.check_incremental().unwrap();
}

#[test]
fn the_computed_value_and_supports() {
    let mut h = harness(&format!(
        "{BASE}<ol id=a style='list-style-type: no-such-style'><li></li></ol><ol id=b style='list-style-type: UPPER-ROMAN'></ol>
         <ol id=c style='list-style-type: \"x\"'></ol><ol id=d style='list-style: none'></ol><ol id=e style='list-style: inside Mine'></ol>"
    ));
    let computed = |h: &mut Harness, id: &str| eval(h, &format!("getComputedStyle(document.getElementById('{id}')).listStyleType"));
    assert_eq!(computed(&mut h, "a"), "no-such-style");
    assert_eq!(computed(&mut h, "b"), "upper-roman");
    assert_eq!(computed(&mut h, "c"), "\"x\"");
    assert_eq!(computed(&mut h, "d"), "none");
    assert_eq!(computed(&mut h, "e"), "Mine");
    assert_eq!(texts(&h), ["1. "]);
    let supports = |h: &mut Harness, value: &str| eval(h, &format!("CSS.supports('list-style-type', {value:?})"));
    assert_eq!(supports(&mut h, "ethiopic-numeric"), "true");
    assert_eq!(supports(&mut h, "my-style"), "true");
    assert_eq!(supports(&mut h, "a b"), "false");
    assert_eq!(supports(&mut h, "12"), "false");
    assert_eq!(eval(&mut h, "CSS.supports('content', 'counter(c, my-style)')"), "true");
    assert_eq!(eval(&mut h, "CSS.supports('content', 'counter(c, symbols(cyclic \"a\"))')"), "true");
    assert_eq!(eval(&mut h, "CSS.supports('content', 'counter(c, none)')"), "false");
    assert_eq!(eval(&mut h, "CSS.supports('content', 'counter(c, symbols())')"), "false");
}

#[test]
fn the_rule_of_the_cssom() {
    let mut h = harness(&format!(
        "{BASE}<style id=s>@counter-style a {{ system: fixed 3; symbols: x 'y'; suffix: ') '; bogus: 1; pad: 2 '0'; range: 1 5, 9 infinite; speak-as: numbers }}
         @counter-style b {{ system: additive; additive-symbols: 5 V, 1 I; negative: '(' ')'; prefix: '<'; fallback: a }}
         @counter-style broken {{ system: numeric; symbols: a }}
         @layer l {{ @counter-style c {{ system: extends a; suffix: '?' }} }}</style><ol style='list-style-type: c' start=3><li></li></ol><ol style='list-style-type: a' start=3><li></li></ol>"
    ));
    // Each script is a block: a later script can declare the same name.
    let e = |h: &mut Harness, js: &str| eval(h, &format!("{{ {js} }}"));
    assert_eq!(e(&mut h, "document.getElementById('s').sheet.cssRules.length"), "4");
    assert_eq!(e(&mut h, "const r = document.getElementById('s').sheet.cssRules[0]; [r instanceof CSSCounterStyleRule, r instanceof CSSRule, r.type, String(r), r.parentStyleSheet === document.getElementById('s').sheet].join()"), "true,true,11,[object CSSCounterStyleRule],true");
    assert_eq!(
        e(&mut h, "const r = document.getElementById('s').sheet.cssRules[0]; [r.name, r.system, r.symbols, r.additiveSymbols, r.negative, r.prefix, r.suffix, r.range, r.pad, r.speakAs, r.fallback].join('|')"),
        "a|fixed 3|x \"y\"||||\") \"|1 5, 9 infinite|2 \"0\"|numbers|"
    );
    assert_eq!(
        e(&mut h, "const r = document.getElementById('s').sheet.cssRules[1]; [r.name, r.system, r.symbols, r.additiveSymbols, r.negative, r.prefix, r.suffix, r.range, r.pad, r.speakAs, r.fallback].join('|')"),
        "b|additive||5 V, 1 I|\"(\" \")\"|\"<\"|||||a"
    );
    assert_eq!(e(&mut h, "document.getElementById('s').sheet.cssRules[0].cssText"), "@counter-style a { system: fixed 3; symbols: x \"y\"; suffix: \") \"; pad: 2 \"0\"; range: 1 5, 9 infinite; speak-as: numbers; }");
    // A rule that defines no style is in the list.
    assert_eq!(e(&mut h, "const r = document.getElementById('s').sheet.cssRules[2]; [r instanceof CSSCounterStyleRule, r.name, r.system, r.symbols].join('|')"), "true|broken|numeric|a");
    assert_eq!(e(&mut h, "const r = document.getElementById('s').sheet.cssRules[3].cssRules[0]; [r.name, r.system, r.parentRule === document.getElementById('s').sheet.cssRules[3]].join('|')"), "c|extends a|true");
    assert_eq!(texts(&h), ["0x?", "0x) "]);
    // A setter of a rule in a block changes the page too.
    e(&mut h, "document.getElementById('s').sheet.cssRules[3].cssRules[0].suffix = '\"#\"'");
    h.page.pump();
    assert_eq!(texts(&h), ["0x#", "0x) "]);
    assert_eq!(e(&mut h, "document.getElementById('s').sheet.cssRules[3].cssText"), "@layer l {\n  @counter-style c { system: extends a; suffix: \"#\"; }\n}");
    e(&mut h, "document.querySelectorAll('ol')[0].remove()");
    // A setter changes the rule and the page.
    e(&mut h, "const r = document.getElementById('s').sheet.cssRules[0]; r.suffix = '\"!\"'; r.symbols = 'p q'; r.pad = '0 \"\"'; r.system = 'fixed 2'");
    h.page.pump();
    assert_eq!(texts(&h), ["q!"]);
    assert_eq!(e(&mut h, "const r = document.getElementById('s').sheet.cssRules[0]; [r.suffix, r.symbols, r.pad, r.system].join('|')"), "\"!\"|p q|0 \"\"|fixed 2");
    // A value that is not valid, a system with another algorithm, and a value that breaks the rule change nothing.
    e(&mut h, "const r = document.getElementById('s').sheet.cssRules[0]; r.suffix = '1 2'; r.system = 'cyclic'; r.system = 'extends decimal'; r.pad = 'x'; r.range = '5 1'; r.fallback = 'none'; r.prefix = ''");
    e(&mut h, "const r = document.getElementById('s').sheet.cssRules[1]; r.additiveSymbols = '1 I, 5 V'; r.symbols = '';");
    h.page.pump();
    assert_eq!(e(&mut h, "const r = document.getElementById('s').sheet.cssRules[0]; [r.suffix, r.system, r.pad, r.range, r.fallback, r.prefix].join('|')"), "\"!\"|fixed 2|0 \"\"|1 5, 9 infinite||");
    assert_eq!(e(&mut h, "document.getElementById('s').sheet.cssRules[1].additiveSymbols"), "5 V, 1 I");
    assert_eq!(texts(&h), ["q!"]);
    // The name: a valid name changes it, a name that is not valid does not.
    e(&mut h, "const r = document.getElementById('s').sheet.cssRules[0]; r.name = 'decimal'; r.name = 'none'; r.name = '1x'; r.name = 'two words'");
    assert_eq!(e(&mut h, "document.getElementById('s').sheet.cssRules[0].name"), "a");
    e(&mut h, "document.getElementById('s').sheet.cssRules[0].name = 'renamed'");
    h.page.pump();
    assert_eq!(e(&mut h, "document.getElementById('s').sheet.cssRules[0].name"), "renamed");
    assert_eq!(texts(&h), ["3. "]);
    assert_eq!(e(&mut h, "(() => { try { new CSSCounterStyleRule(); } catch (e) { return e.name; } })()"), "TypeError");
    h.page.check_incremental().unwrap();
}

#[test]
fn a_name_is_in_the_scope_of_its_tree() {
    let mut h = harness(&format!(
        "{BASE}<style>@counter-style doc {{ system: cyclic; symbols: D }} @counter-style both {{ system: cyclic; symbols: outer }}</style>
         <div id=host></div><ol style='list-style-type: inner'><li></li></ol><ol style='list-style-type: both'><li></li></ol>
         <script>const root = document.getElementById('host').attachShadow({{ mode: 'open' }});
         root.innerHTML = `<style>@counter-style inner {{ system: cyclic; symbols: I }} @counter-style both {{ system: cyclic; symbols: shadow }}
           ol {{ margin: 0 }} :host {{ display: list-item; list-style-type: both; margin-left: 100px }}</style>
           <ol style='list-style-type: inner'><li></li></ol><ol style='list-style-type: doc'><li></li></ol><ol style='list-style-type: both'><li></li></ol>`;</script>"
    ));
    h.page.pump();
    // The host (its style comes from a `:host` rule) and the shadow tree see the rules of the shadow tree first,
    // then the rules of the document. The document does not see the rules of the shadow tree.
    assert_eq!(texts(&h), ["shadow. ", "I. ", "D. ", "shadow. ", "1. ", "outer. "]);
    h.page.check_incremental().unwrap();
}

#[test]
fn the_cycles_end() {
    let css = "@counter-style a { system: extends b; suffix: 'A' } @counter-style b { system: extends c; prefix: 'B' } @counter-style c { system: extends a }
               @counter-style self { system: extends self }
               @counter-style f1 { system: fixed; symbols: x; fallback: f2 } @counter-style f2 { system: fixed; symbols: x; fallback: f1 }
               @counter-style f3 { system: fixed; symbols: x; fallback: f3 }";
    // A style in a cycle of `extends` is `decimal` with the descriptors of the chain.
    assert_eq!(markers(css, "a", &[7]), ["B7A"]);
    assert_eq!(markers(css, "self", &[7]), ["7."]);
    // A cycle of fallbacks ends at `decimal`.
    assert_eq!(markers(css, "f1", &[1, 7]), ["x.", "7."]);
    assert_eq!(markers(css, "f3", &[7]), ["7."]);
    // A long chain of `extends` and of fallbacks ends.
    let mut chain = String::from("@counter-style e0 { system: cyclic; symbols: end } @counter-style g0 { system: cyclic; symbols: end }");
    for i in 1..200 {
        chain.push_str(&format!("@counter-style e{i} {{ system: extends e{} }} @counter-style g{i} {{ system: fixed; symbols: x; fallback: g{} }}", i - 1, i - 1));
    }
    assert_eq!(counters(&chain, "e20", &[2]), ["end"]);
    assert_eq!(counters(&chain, "e199", &[2]), ["2"]);
    assert_eq!(counters(&chain, "g20", &[2]), ["end"]);
    assert_eq!(counters(&chain, "g199", &[2]), ["2"]);
}

#[test]
fn the_limits_for_input_that_is_not_trusted() {
    // A representation with more than 120 characters uses the fallback.
    let css = "@counter-style tally { system: symbolic; symbols: '|' } @counter-style unary { system: additive; additive-symbols: 1 '|' }
               @counter-style padded { system: extends decimal; pad: 2000000000 'x' } @counter-style pad-ok { system: extends decimal; pad: 120 'x' }
               @counter-style bin { system: numeric; symbols: 'ab' 'cd' } @counter-style long-neg { system: extends decimal; negative: 'nnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnn' 'mmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmm' }";
    assert_eq!(one(css, "tally", 120).len(), 120);
    assert_eq!(one(css, "tally", 121), "121");
    assert_eq!(one(css, "tally", i32::MAX), "2147483647");
    assert_eq!(one(css, "unary", 120).len(), 120);
    assert_eq!(one(css, "unary", 121), "121");
    assert_eq!(one(css, "unary", i32::MAX), "2147483647");
    assert_eq!(one(css, "padded", 5), "5");
    assert_eq!(one(css, "pad-ok", 5).len(), 120);
    assert_eq!(one(css, "bin", 3), "cdcd");
    assert_eq!(one(css, "long-neg", -1), "-1");
    assert_eq!(one(css, "long-neg", 1), "1");
    // The limits of the type.
    assert_eq!(one("", "decimal", i32::MIN), "-2147483648");
    assert_eq!(one("", "lower-alpha", i32::MAX), "fxshrxw");
    assert_eq!(one("", "lower-alpha", i32::MIN), "-2147483648");
    assert_eq!(one("@counter-style n { system: alphabetic; symbols: a b c d e f g h i j k l m n o p q r s t u v w x y z; range: infinite infinite }", "n", i32::MIN), "-fxshrxx");
    assert_eq!(one("@counter-style c { system: cyclic; symbols: a b c }", "c", i32::MIN), "a");
    assert_eq!(one("@counter-style f { system: fixed -2147483648; symbols: a b c }", "f", i32::MAX), "2147483647");
    assert_eq!(one("@counter-style f { system: fixed 2147483647; symbols: a b c }", "f", i32::MIN), "-2147483648");
    assert_eq!(one("@counter-style w { system: additive; range: infinite infinite; additive-symbols: 2147483647 big, 1 one }", "w", i32::MIN), "-bigone");
    // A symbol with more than 120 characters is not valid.
    let long = "s".repeat(121);
    assert_eq!(one(&format!("@counter-style l {{ system: cyclic; symbols: '{long}' }}"), "l", 1), "1");
    assert_eq!(markers(&format!("@counter-style l {{ system: cyclic; symbols: ok; prefix: '{long}'; suffix: '>' }}"), "l", &[1]), ["ok>"]);
    // A list with more than 4096 symbols is not valid.
    let many = "a ".repeat(4097);
    assert_eq!(one(&format!("@counter-style m {{ system: cyclic; symbols: {many} }}"), "m", 1), "1");
    let most = "a ".repeat(4096);
    assert_eq!(one(&format!("@counter-style m {{ system: cyclic; symbols: {most} }}"), "m", 1), "a");
    let many: String = (0..4097).rev().map(|i| format!("{i} a,")).collect();
    assert_eq!(one(&format!("@counter-style m {{ system: additive; additive-symbols: {} }}", many.trim_end_matches(',')), "m", 1), "1");
    // A sheet keeps its first 1024 rules.
    let rules: String = (0..1100).map(|i| format!("@counter-style r{i} {{ system: cyclic; symbols: s{i} }}")).collect();
    assert_eq!(one(&rules, "r1023", 1), "s1023");
    assert_eq!(one(&rules, "r1024", 1), "1");
    // Nested blocks in a descriptor do not overflow the stack.
    let deep = format!("@counter-style d {{ system: cyclic; symbols: {}x{} }} @counter-style ok {{ system: cyclic; symbols: fine }}", "(".repeat(100000), ")".repeat(100000));
    assert_eq!(one(&deep, "ok", 1), "fine");
    assert_eq!(one(&deep, "d", 1), "1");
}

#[test]
fn many_markers_stay_in_the_layout_limit() {
    // Each marker has at most the prefix, 120 characters of the representation, and the suffix.
    let pre = "p".repeat(120);
    let css = format!("@counter-style big {{ system: symbolic; symbols: 'w'; prefix: '{pre}'; suffix: '{pre}' }}");
    let out = markers(&css, "big", &[120, 121]);
    assert_eq!(out[0].chars().count(), 360);
    assert_eq!(out[1].chars().count(), 243);
}
