//! The microsyntaxes of HTML for numbers, dates, and times (HTML Standard, sections 2.3.4 and 2.3.5), the
//! attributes that use them, and the value sanitization algorithms of the `input` types (section 4.10.5).

mod common;

use common::{harness, Harness, PLAIN};
use gloria::forms;
use gloria::microsyntax::*;
use gloria::net::form::name_value_pairs;

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

#[test]
fn integers() {
    let cases: &[(&str, Option<i64>)] = &[
        ("5abc", Some(5)),
        (" 7", Some(7)),
        ("\t\n\x0c\r 7", Some(7)),
        ("+3", Some(3)),
        ("-3", Some(-3)),
        ("007", Some(7)),
        ("1.9", Some(1)),
        ("0x10", Some(0)),
        ("7 ", Some(7)),
        ("abc", None),
        ("", None),
        (" ", None),
        ("+", None),
        ("-", None),
        ("- 3", None),
        ("+-3", None),
        // U+00A0 and U+3000 are not ASCII white space.
        ("\u{A0}7", None),
        ("\u{3000}7", None),
        ("\x0b7", None),
        ("99999999999999999999999", Some(i64::MAX)),
        ("-99999999999999999999999", Some(i64::MIN)),
    ];
    for (text, expected) in cases {
        assert_eq!(parse_integer(text), *expected, "{text:?}");
    }
    assert_eq!(parse_non_negative_integer("-0"), Some(0));
    assert_eq!(parse_non_negative_integer("-1"), None);
    assert_eq!(parse_non_negative_integer("+5x"), Some(5));
    assert_eq!(parse_non_negative_integer(" 12 "), Some(12));
    assert!(is_valid_integer("-12") && !is_valid_integer("+12") && !is_valid_integer(" 1") && !is_valid_integer("-"));
    assert!(is_valid_non_negative_integer("0") && !is_valid_non_negative_integer("-0") && !is_valid_non_negative_integer(""));
}

#[test]
fn floating_point_numbers() {
    let cases: &[(&str, Option<f64>)] = &[
        ("5abc", Some(5.0)),
        (" 1.5", Some(1.5)),
        ("+2", Some(2.0)),
        (".5", Some(0.5)),
        ("-.5", Some(-0.5)),
        ("1.", Some(1.0)),
        ("1.e3", Some(1000.0)),
        ("1e", Some(1.0)),
        ("1e+", Some(1.0)),
        ("1ex", Some(1.0)),
        ("1e+2", Some(100.0)),
        ("1E-2", Some(0.01)),
        ("0.1", Some(0.1)),
        ("1e-400", Some(0.0)),
        (".", None),
        ("-", None),
        ("+", None),
        ("-.", None),
        ("e5", None),
        ("abc", None),
        ("", None),
        ("Infinity", None),
        ("\u{A0}1", None),
        ("1e400", None),
        ("-1e400", None),
        ("1e99999999999999999999", None),
    ];
    for (text, expected) in cases {
        assert_eq!(parse_float(text), *expected, "{text:?}");
    }
    // The result is never -0.
    assert!(parse_float("-0").is_some_and(|v| v.is_sign_positive()));
    assert!(parse_float("-1e-400").is_some_and(|v| v.is_sign_positive()));
    for valid in ["1", "-1.5", ".5", "-.5", "0.0", "1e5", "1E+5", "1e-5", "007"] {
        assert!(is_valid_float(valid), "{valid:?}");
    }
    for invalid in ["", " 1", "1 ", "+1", "1.", ".", "-", "1e", "1e+", "--1", "1.5.5", "Infinity", "NaN", "0x1", "1,5", "1.e5"] {
        assert!(!is_valid_float(invalid), "{invalid:?}");
    }
    assert_eq!(valid_float("1e3"), Some(1000.0));
    assert_eq!(valid_float("1e400"), None);
}

#[test]
fn dimensions() {
    use Dimension::{Length, Percentage};
    let cases: &[(&str, Option<Dimension>)] = &[
        ("100", Some(Length(100.0))),
        ("100px", Some(Length(100.0))),
        ("100abc", Some(Length(100.0))),
        (" 50%", Some(Percentage(50.0))),
        ("50.5%", Some(Percentage(50.5))),
        ("5.%", Some(Length(5.0))),
        ("1.25em", Some(Length(1.25))),
        ("0", Some(Length(0.0))),
        ("-5", None),
        ("+5", None),
        (".5", None),
        ("abc", None),
        ("", None),
    ];
    for (text, expected) in cases {
        assert_eq!(parse_dimension(text), *expected, "{text:?}");
    }
    assert_eq!(parse_nonzero_dimension("0"), None);
    assert_eq!(parse_nonzero_dimension("0%"), None);
    assert_eq!(parse_nonzero_dimension("0.0px"), None);
    assert_eq!(parse_nonzero_dimension("0.5"), Some(Length(0.5)));
}

#[test]
fn legacy_font_sizes() {
    let cases: &[(&str, Option<u8>)] = &[
        ("5", Some(5)),
        ("+1", Some(4)),
        ("-1", Some(2)),
        ("-5", Some(1)),
        ("+9", Some(7)),
        ("10", Some(7)),
        ("0", Some(1)),
        (" 2x", Some(2)),
        ("+ 2", None),
        ("abc", None),
        ("+", None),
        ("", None),
    ];
    for (text, expected) in cases {
        assert_eq!(parse_legacy_font_size(text), *expected, "{text:?}");
    }
}

#[test]
fn dates_and_times() {
    for valid in ["2024-02-29", "2000-02-29", "0001-01-01", "12024-12-31"] {
        assert!(is_valid_date(valid), "{valid:?}");
    }
    for invalid in ["2023-02-29", "1900-02-29", "2024-2-29", "0000-01-01", "024-01-01", " 2024-01-01", "2024-01-01 ", "2024-13-01", "2024-04-31"] {
        assert!(!is_valid_date(invalid), "{invalid:?}");
    }
    assert!(is_valid_month("2024-12") && !is_valid_month("2024-00") && !is_valid_month("2024-1"));
    for valid in ["2020-W53", "2015-W53", "2024-W01", "2024-W52"] {
        assert!(is_valid_week(valid), "{valid:?}");
    }
    for invalid in ["2021-W53", "2024-W00", "2024-w01", "2024-W1", "2024W01"] {
        assert!(!is_valid_week(invalid), "{invalid:?}");
    }
    for valid in ["00:00", "23:59", "23:59:59", "23:59:59.9", "23:59:59.999"] {
        assert!(is_valid_time(valid), "{valid:?}");
    }
    for invalid in ["24:00", "12:60", "12:00:60", "12:00:00.1234", "12:00:00.", "12:00:", "1:00", "12:00 "] {
        assert!(!is_valid_time(invalid), "{invalid:?}");
    }
    let cases: &[(&str, Option<&str>)] = &[
        ("2024-01-01 10:00", Some("2024-01-01T10:00")),
        ("2024-01-01T10:00:00", Some("2024-01-01T10:00")),
        ("2024-01-01T10:00:00.000", Some("2024-01-01T10:00")),
        ("2024-01-01T10:00:30", Some("2024-01-01T10:00:30")),
        ("2024-01-01T10:00:30.500", Some("2024-01-01T10:00:30.5")),
        ("2024-01-01T10:00:00.010", Some("2024-01-01T10:00:00.01")),
        ("2024-01-01t10:00", None),
        ("2024-01-01T25:00", None),
        ("2024-01-01", None),
    ];
    for (text, expected) in cases {
        assert_eq!(normalize_local_date_time(text).as_deref(), *expected, "{text:?}");
    }
    assert!(is_valid_simple_color("#a0B1c2") && !is_valid_simple_color("#abc") && !is_valid_simple_color("a0b1c2a"));
}

#[test]
fn text_types_strip_newlines_and_the_white_space_of_urls_and_emails() {
    let mut h = harness("<input id=t value='a&#10;b&#13;c'><input id=e type=email><input id=m type=email multiple><input id=u type=url>");
    let out = eval(
        &mut h,
        "const [t, e, m, u] = ['t', 'e', 'm', 'u'].map((id) => document.getElementById(id));
         const out = [t.value, t.defaultValue];
         t.value = 'x\\ny\\rz'; out.push(t.value);
         for (const type of ['search', 'tel', 'password']) { t.type = type; t.value = ' p\\nq '; out.push(t.value); }
         e.value = ' \\na@b.c \\t'; out.push(e.value);
         e.value = ' a@\\nb.c '; out.push(e.value);
         m.value = ' a@b.c ,\\nd@e.f , '; out.push(m.value);
         u.value = '\\t http://x.test/\\n '; out.push(u.value);
         return out;",
    );
    assert_eq!(out, r#"["abc","a\nb\rc","xyz"," pq "," pq "," pq ","a@b.c","a@b.c","a@b.c,d@e.f,","http://x.test/"]"#);
}

#[test]
fn a_number_input_keeps_only_a_valid_floating_point_number() {
    let mut h = harness("<form id=f><input id=a type=number name=a value=' 5'><input id=b type=number name=b value='1e3'></form>");
    let out = eval(
        &mut h,
        "const a = document.getElementById('a'), b = document.getElementById('b');
         const out = [a.value, a.defaultValue, b.value, b.valueAsNumber];
         for (const v of [' 5', '5', '+1', '1.', '.5', '-0.5', 'abc', '1e', '1\\n', '1,5']) { a.value = v; out.push(a.value); }
         a.value = '7'; a.type = 'text'; out.push(a.value);
         a.value = 'abc'; a.type = 'number'; out.push(a.value); a.type = 'text'; out.push(a.value);
         out.push([...new FormData(document.getElementById('f'))]);
         return out;",
    );
    assert_eq!(out, r#"[""," 5","1e3",1000,"","5","","",".5","-0.5","","","","","7","","",[["a",""],["b","1e3"]]]"#);
}

#[test]
fn a_color_input_has_a_lowercase_color() {
    let mut h = harness("<input id=c type=color><input id=d type=color value='#ABCDEF'><input id=e type=color value=' #abcdef'>");
    let out = eval(
        &mut h,
        "const c = document.getElementById('c');
         const out = [c.value, document.getElementById('d').value, document.getElementById('e').value];
         for (const v of ['#A0B1C2', 'nonsense', '', '#abc', 'red', 'rgb(0, 128, 255)', 'transparent', 'currentcolor']) { c.value = v; out.push(c.value); }
         return out;",
    );
    // The value is a CSS color, serialized as `#rrggbb` (HTML Standard, "update a color well control color").
    assert_eq!(out, r##"["#000000","#abcdef","#abcdef","#a0b1c2","#000000","#000000","#aabbcc","#ff0000","#0080ff","#000000","#000000"]"##);
}

#[test]
fn date_and_time_inputs_keep_only_valid_strings() {
    let mut h = harness("<input id=i type=date value='2024-02-30'>");
    let out = eval(
        &mut h,
        "const i = document.getElementById('i');
         const out = [i.value];
         const set = (type, ...values) => { i.type = type; for (const v of values) { i.value = v; out.push(i.value); } };
         set('date', '2024-02-29', ' 2024-02-29', '2024-2-29');
         set('month', '2024-02', '2024-13');
         set('week', '2020-W53', '2021-W53');
         set('time', '13:45:30.5', '13:45 ', '24:00');
         set('datetime-local', '2024-01-01 10:00:00', '2024-01-01T10:00:30.500', '2024-01-01');
         return out;",
    );
    assert_eq!(
        out,
        r#"["","2024-02-29","","","2024-02","","2020-W53","","13:45:30.5","","","2024-01-01T10:00","2024-01-01T10:00:30.5",""]"#
    );
}

#[test]
fn a_range_input_is_clamped_and_on_a_step() {
    let mut h = harness(
        "<input id=a type=range><input id=b type=range value=abc><input id=c type=range min=0 max=10 value=20>
         <input id=d type=range min=0 max=5><input id=e type=range min=10 max=0 value=3><input id=f type=range min=0 step=0.1 value=0.3>
         <input id=g type=range step=any value=3.3><input id=h type=range min=1 step=2 value=4><input id=i type=range min=0 step=5 value=12>
         <input id=j type=range min=0 max=10 step=3 value=10><input id=k type=range min=-5.5 max=5.5>",
    );
    let out = eval(
        &mut h,
        "const out = [...'abcdefghijk'].map((id) => document.getElementById(id).value);
         const c = document.getElementById('c');
         c.value = '-5'; out.push(c.value);
         c.value = '7.5'; out.push(c.value);
         c.setAttribute('max', '6'); out.push(c.value, c.valueAsNumber);
         return out;",
    );
    assert_eq!(out, r#"["50","50","10","3","10","0.3","3.3","5","10","9","0.5","0","8","6",6]"#);
}

#[test]
fn the_form_submits_the_sanitized_values() {
    let h = harness(
        "<form id=f><input name=t value='a&#10;b'><input name=n type=number value=x><input name=c type=color value=BLUE>
         <input name=r type=range min=0 max=4 value=9><input name=d type=date value=2024-1-1></form>",
    );
    let dom = h.page.dom();
    let pairs = name_value_pairs(&forms::entry_list(dom, h.id("f"), None, (0, 0)));
    let pairs: Vec<(&str, &str)> = pairs.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
    assert_eq!(pairs, [("t", "ab"), ("n", ""), ("c", "#0000ff"), ("r", "4"), ("d", "")]);
}

#[test]
fn text_typed_in_a_number_input_that_is_not_a_number_is_bad_input() {
    let mut h = harness(&format!("{PLAIN}<input id=n type=number required>"));
    h.click_id("n");
    h.text("1e");
    let out = eval(&mut h, "const n = document.getElementById('n'); return [n.value, n.validity.badInput, n.validity.valueMissing];");
    assert_eq!(out, r#"["",true,false]"#);
    h.text("2");
    let out = eval(&mut h, "const n = document.getElementById('n'); return [n.value, n.validity.badInput, n.valueAsNumber];");
    assert_eq!(out, r#"["1e2",false,100]"#);
}

#[test]
fn length_limits_use_the_rules_for_non_negative_integers() {
    let mut h = harness(&format!("{PLAIN}<input id=a maxlength='3abc'><input id=b maxlength=' +2'><input id=c minlength='4x'>"));
    h.click_id("a");
    h.text("abcdef");
    h.click_id("b");
    h.text("abcdef");
    assert_eq!(h.value("a"), "abc");
    assert_eq!(h.value("b"), "ab");
    h.click_id("c");
    h.text("abc");
    let out = eval(&mut h, "return document.getElementById('c').validity.tooShort;");
    assert_eq!(out, "true");
}

#[test]
fn tabindex_uses_the_rules_for_integers() {
    let mut h = harness(&format!("{PLAIN}<input id=a tabindex='2x'><input id=b tabindex=' +1'><input id=c tabindex='-1x'><input id=d>"));
    let mut order = Vec::new();
    for _ in 0..3 {
        h.key("Tab");
        order.push(eval(&mut h, "return document.activeElement.id;"));
    }
    // 1, 2, then the elements with 0 in tree order. `c` has -1: sequential navigation skips it.
    assert_eq!(order, [r#""b""#, r#""a""#, r#""d""#]);
}

/// Two documents whose attributes give the same numbers have the same layout.
fn same_layout(lenient: &str, canonical: &str) {
    let a = harness(&format!("{PLAIN}{lenient}")).page.dump_layout();
    let b = harness(&format!("{PLAIN}{canonical}")).page.dump_layout();
    assert_eq!(a, b, "{lenient}");
}

#[test]
fn presentational_attributes_parse_numbers_with_the_rules_of_html() {
    // Integers and non-negative integers: the characters after the number do not count.
    same_layout(
        "<table><tr><td colspan='2x'>a<td>b<tr><td>c<td>d<td>e</table>",
        "<table><tr><td colspan=2>a<td>b<tr><td>c<td>d<td>e</table>",
    );
    same_layout("<table><tr><td colspan=0>a<td>b<tr><td>c<td>d</table>", "<table><tr><td>a<td>b<tr><td>c<td>d</table>");
    same_layout("<table><tr><td colspan=99999999999>a</table>", "<table><tr><td colspan=1000>a</table>");
    same_layout("<textarea cols=' 5px' rows='3 rows'></textarea>", "<textarea cols=5 rows=3></textarea>");
    same_layout("<input size='4abc'>", "<input size=4>");
    same_layout("<select size=' 3x'><option>a</select>", "<select size=3><option>a</select>");
    same_layout("<ol start=' 5th'><li>a<li value='+9x'>b</ol>", "<ol start=5><li>a<li value=9>b</ol>");
    same_layout("<canvas width=' 30px' height='+20'></canvas>", "<canvas width=30 height=20></canvas>");
    same_layout("<iframe width='50abc' height='40.5'></iframe>", "<iframe width=50 height=40.5></iframe>");
    // Pixel lengths are non-negative integers.
    same_layout(
        "<table cellspacing='3.9' cellpadding='+2'><tr><td>a<td>b</table>",
        "<table cellspacing=3 cellpadding=2><tr><td>a<td>b</table>",
    );
    same_layout("<table border='2.5x'><tr><td>a</table>", "<table border=2><tr><td>a</table>");
    same_layout("<table border='x'><tr><td>a</table>", "<table border=1><tr><td>a</table>");
    // Dimension values: a unit after the number does not count, and `%` gives a percentage.
    same_layout("<table width='200em'><tr><td width='50 px'>a<td>b</table>", "<table width=200><tr><td width=50>a<td>b</table>");
    same_layout("<hr width='50.5%x'>", "<hr width='50.5%'>");
    // The width of a cell ignores zero. The height of a table does not.
    same_layout("<table><tr><td width=0>a<td>b</table>", "<table><tr><td>a<td>b</table>");
    same_layout("<table height=0><tr><td>a</table>", "<table style='height:0'><tr><td>a</table>");
    // A legacy font size is relative to 3 with a sign. No digits give no hint.
    same_layout("<font size='+1'>a</font>", "<font size=4>a</font>");
    same_layout("<font size='-9'>a</font>", "<font size=1>a</font>");
    same_layout("<font size='abc'>a</font>", "<font>a</font>");
    // `frameborder` is an integer: zero or an error removes the border.
    same_layout("<iframe frameborder='1x'></iframe>", "<iframe></iframe>");
    same_layout("<iframe frameborder='x'></iframe>", "<iframe frameborder=0></iframe>");
}

#[test]
fn hspace_and_vspace_are_dimensions() {
    let h = harness(&format!("{PLAIN}<div style='width:200px'><img id=i hspace='10%' vspace=' 4px' style='width:10px;height:10px;display:block'></div>"));
    let r = h.rect("i");
    assert_eq!((r.x, r.y), (20.0, 4.0));
}
