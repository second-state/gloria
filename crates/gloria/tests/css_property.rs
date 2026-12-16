//! Registered custom properties (CSS Properties and Values API 1): `@property`, `CSS.registerProperty`, the computed
//! values, the transitions and the animations, and `CSSPropertyRule`. The expected values of the tables come from Chrome.

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, js: &str) -> String {
    h.page.eval(js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

/// `p` has a font size of 20px and a line height of 30px, and `e` is its child.
const PAGE: &str = "<!DOCTYPE html><style id=st></style><div id=p style='font-size:20px;line-height:30px'><div id=e></div></div>\
    <script>const st = document.getElementById('st'), p = document.getElementById('p'), e = document.getElementById('e');
    const value = (name, x = e) => getComputedStyle(x).getPropertyValue(name);
    const attempt = (f) => { try { f(); return 'ok' } catch (x) { return x.name } };</script>";

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// The syntax, the initial value, the value of the element, and the computed values without it and with it.
const VALUES: &[(&str, &str, &str, &str, &str)] = &[
    (r##"<length>"##, r##"0px"##, r##"2em"##, r##"0px"##, r##"40px"##),
    (r##"<length>"##, r##"1in"##, r##"calc(1em + 10px)"##, r##"96px"##, r##"30px"##),
    (r##"<length>"##, r##"0px"##, r##"5%"##, r##"0px"##, r##"0px"##),
    (r##"<length>"##, r##"0px"##, r##"1lh"##, r##"0px"##, r##"30px"##),
    (r##"<length>"##, r##"0px"##, r##"10vw"##, r##"0px"##, r##"80px"##),
    (r##"<length>"##, r##"3px"##, r##"0"##, r##"3px"##, r##"0px"##),
    (r##"<length>"##, r##"0px"##, r##"-5px"##, r##"0px"##, r##"-5px"##),
    (r##"<number>"##, r##"1.50"##, r##"1e3"##, r##"1.5"##, r##"1000"##),
    (r##"<number>"##, r##"0"##, r##"calc(1/4)"##, r##"0"##, r##"0.25"##),
    (r##"<number>"##, r##"0"##, r##"5px"##, r##"0"##, r##"0"##),
    (r##"<integer>"##, r##"1"##, r##"3.0"##, r##"1"##, r##"1"##),
    (r##"<integer>"##, r##"1"##, r##"calc(2.6)"##, r##"1"##, r##"3"##),
    (r##"<integer>"##, r##"1"##, r##"7"##, r##"1"##, r##"7"##),
    (r##"<percentage>"##, r##"0%"##, r##"calc(10% + 5%)"##, r##"0%"##, r##"15%"##),
    (r##"<length-percentage>"##, r##"0px"##, r##"calc(10% + 2em)"##, r##"0px"##, r##"calc(10% + 40px)"##),
    (r##"<length-percentage>"##, r##"5%"##, r##"calc(10px + 1em)"##, r##"5%"##, r##"30px"##),
    (r##"<length-percentage>"##, r##"0px"##, r##"min(10%, 2em)"##, r##"0px"##, r##"min(10%, 40px)"##),
    (r##"<color>"##, r##"black"##, r##"red"##, r##"rgb(0, 0, 0)"##, r##"rgb(255, 0, 0)"##),
    (r##"<color>"##, r##"black"##, r##"#f00a"##, r##"rgb(0, 0, 0)"##, r##"rgba(255, 0, 0, 0.667)"##),
    (r##"<color>"##, r##"black"##, r##"currentcolor"##, r##"rgb(0, 0, 0)"##, r##"currentcolor"##),
    (r##"<color>"##, r##"rgb(1,2,3)"##, r##"hsl(120 100% 50%)"##, r##"rgb(1, 2, 3)"##, r##"rgb(0, 255, 0)"##),
    (r##"<color>"##, r##"black"##, r##"color(srgb 1 0 0)"##, r##"rgb(0, 0, 0)"##, r##"color(srgb 1 0 0)"##),
    (r##"<color>"##, r##"black"##, r##"oklch(0.5 0.1 20)"##, r##"rgb(0, 0, 0)"##, r##"oklch(0.5 0.1 20)"##),
    (r##"<color>"##, r##"black"##, r##"color-mix(in srgb, red, blue)"##, r##"rgb(0, 0, 0)"##, r##"color(srgb 0.5 0 0.5)"##),
    (r##"<color>"##, r##"black"##, r##"transparent"##, r##"rgb(0, 0, 0)"##, r##"rgba(0, 0, 0, 0)"##),
    (r##"<color>"##, r##"black"##, r##"canvastext"##, r##"rgb(0, 0, 0)"##, r##"rgb(0, 0, 0)"##),
    (r##"<angle>"##, r##"0deg"##, r##"0.5turn"##, r##"0deg"##, r##"180deg"##),
    (r##"<angle>"##, r##"0deg"##, r##"calc(1rad)"##, r##"0deg"##, r##"57.29578deg"##),
    (r##"<angle>"##, r##"1deg"##, r##"0"##, r##"1deg"##, r##"1deg"##),
    (r##"<time>"##, r##"0s"##, r##"500ms"##, r##"0s"##, r##"0.5s"##),
    (r##"<time>"##, r##"1ms"##, r##"calc(1s + 20ms)"##, r##"0.001s"##, r##"1.02s"##),
    (r##"<resolution>"##, r##"1dppx"##, r##"96dpi"##, r##"1dppx"##, r##"1dppx"##),
    (r##"<resolution>"##, r##"1dppx"##, r##"2x"##, r##"1dppx"##, r##"2dppx"##),
    (r##"<transform-function>"##, r##"scale(1)"##, r##"translate(2em, 10%)"##, r##"scale(1)"##, r##"translate(40px, 10%)"##),
    (r##"<transform-list>"##, r##"scale(1)"##, r##"translateX(2em) rotate(0.25turn)"##, r##"scale(1)"##, r##"translateX(40px) rotate(90deg)"##),
    (r##"<transform-list>"##, r##"scale(1)"##, r##"none"##, r##"scale(1)"##, r##"none"##),
    (r##"<transform-list>"##, r##"scale(1)"##, r##"matrix(1,0,0,1,5,6) skewX(10deg)"##, r##"scale(1)"##, r##"matrix(1, 0, 0, 1, 5, 6) skewX(10deg)"##),
    (r##"<custom-ident>"##, r##"bar"##, r##"foo"##, r##"bar"##, r##"foo"##),
    (r##"<custom-ident>"##, r##"bar"##, r##"Foo"##, r##"bar"##, r##"Foo"##),
    (r##"<custom-ident>"##, r##"bar"##, r##"initial"##, r##"bar"##, r##"bar"##),
    (r##"<custom-ident>"##, r##"bar"##, r##"default"##, r##"bar"##, r##"bar"##),
    (r##"<string>"##, r##""x""##, r##""a b""##, r##""x""##, r##""a b""##),
    (r##"<string>"##, r##""x""##, r##"'q'"##, r##""x""##, r##""q""##),
    (r##"<image>"##, r##"linear-gradient(red, blue)"##, r##"url(a.png)"##, r##"linear-gradient(red, blue)"##, r##"url("a.png")"##),
    (r##"<image>"##, r##"linear-gradient(red, blue)"##, r##"linear-gradient(currentcolor, 2em, blue)"##, r##"linear-gradient(red, blue)"##, r##"linear-gradient(currentcolor, 2em, blue)"##),
    (r##"<image>"##, r##"linear-gradient(red, blue)"##, r##"none"##, r##"linear-gradient(red, blue)"##, r##"linear-gradient(red, blue)"##),
    (r##"<length>+"##, r##"0px"##, r##"1px 2em"##, r##"0px"##, r##"1px 40px"##),
    (r##"<length>#"##, r##"0px"##, r##"1px,2em , 3px"##, r##"0px"##, r##"1px, 40px, 3px"##),
    (r##"<length>#"##, r##"0px"##, r##"1px 2px"##, r##"0px"##, r##"0px"##),
    (r##"<color>+"##, r##"black"##, r##"red blue"##, r##"rgb(0, 0, 0)"##, r##"rgb(255, 0, 0) rgb(0, 0, 255)"##),
    (r##"<length> | auto"##, r##"0px"##, r##"auto"##, r##"0px"##, r##"auto"##),
    (r##"auto | <length>"##, r##"0px"##, r##"AUTO"##, r##"0px"##, r##"0px"##),
    (r##"a|b|c"##, r##"a"##, r##"b"##, r##"a"##, r##"b"##),
    (r##"<length>|<percentage>"##, r##"0px"##, r##"5%"##, r##"0px"##, r##"5%"##),
    (r##"<number> | <integer>"##, r##"0"##, r##"2"##, r##"0"##, r##"2"##),
    (r##"*"##, r##""##, r##"  a  b "##, r##""##, r##"a  b"##),
    (r##"*"##, r##" foo "##, r##"x"##, r##"foo"##, r##"x"##),
];

/// The syntax, the initial value, and the result of `CSS.registerProperty`.
const REGISTRATIONS: &[(&str, Option<&str>, &str)] = &[
    (r##"<length>"##, None, "SyntaxError"),
    (r##"<length>"##, Some(r##"2em"##), "SyntaxError"),
    (r##"<length>"##, Some(r##"var(--x)"##), "SyntaxError"),
    (r##"<length>"##, Some(r##"5vw"##), "ok"),
    (r##"<length>"##, Some(r##"5cqw"##), "SyntaxError"),
    (r##"<length>"##, Some(r##"red"##), "SyntaxError"),
    (r##"<length>"##, Some(r##""##), "SyntaxError"),
    (r##""##, Some(r##""##), "SyntaxError"),
    (r##"<foo>"##, Some(r##"x"##), "SyntaxError"),
    (r##"<length"##, Some(r##"0px"##), "SyntaxError"),
    (r##"<length>++"##, Some(r##"0px"##), "SyntaxError"),
    (r##"<length>+#"##, Some(r##"0px"##), "SyntaxError"),
    (r##"<length>  |  <color>"##, Some(r##"0px"##), "ok"),
    (r##" <length> "##, Some(r##"0px"##), "ok"),
    (r##"<length> +"##, Some(r##"0px"##), "SyntaxError"),
    (r##"< length>"##, Some(r##"0px"##), "SyntaxError"),
    (r##"inherit"##, Some(r##"inherit"##), "SyntaxError"),
    (r##"default"##, Some(r##"default"##), "SyntaxError"),
    (r##"| a"##, Some(r##"a"##), "SyntaxError"),
    (r##"a |"##, Some(r##"a"##), "SyntaxError"),
    (r##"a b"##, Some(r##"a"##), "SyntaxError"),
    (r##"<transform-list>+"##, Some(r##"scale(1)"##), "SyntaxError"),
    (r##"<transform-list>"##, Some(r##"scale(1)"##), "ok"),
    (r##"*|a"##, Some(r##"a"##), "SyntaxError"),
    (r##"*"##, Some(r##"var(--x)"##), "SyntaxError"),
    (r##"*"##, Some(r##"a)"##), "SyntaxError"),
    (r##"<color>"##, Some(r##"currentcolor"##), "ok"),
    (r##"<length>"##, Some(r##"1rem"##), "SyntaxError"),
    (r##"<length>"##, Some(r##"calc(1px + 2em)"##), "SyntaxError"),
    (r##"<custom-ident>"##, Some(r##"inherit"##), "SyntaxError"),
    (r##"\61"##, Some(r##"a"##), "ok"),
    (r##"<LENGTH>"##, Some(r##"0px"##), "SyntaxError"),
    (r##"<length>"##, Some(r##"0"##), "ok"),
];


#[test]
fn a_registered_property_has_a_computed_value_of_its_syntax() {
    let mut h = harness(PAGE);
    for (i, (syntax, initial, value, want_initial, want)) in VALUES.iter().enumerate() {
        let got = eval(
            &mut h,
            &format!(
                "CSS.registerProperty({{ name: '--v{i}', syntax: {}, inherits: false, initialValue: {} }});
                 var before = value('--v{i}'); e.style.setProperty('--v{i}', {}); before + ' | ' + value('--v{i}')",
                quote(syntax),
                quote(initial),
                quote(value)
            ),
        );
        // The viewport of the test is not the one of Chrome.
        if value.contains("vw") {
            continue;
        }
        assert_eq!(got, format!("{want_initial} | {want}"), "{syntax} / {initial} / {value}");
    }
}

#[test]
fn register_property_checks_its_arguments() {
    let mut h = harness(PAGE);
    for (i, (syntax, initial, want)) in REGISTRATIONS.iter().enumerate() {
        let initial = initial.map(|t| format!(", initialValue: {}", quote(t))).unwrap_or_default();
        let got = eval(&mut h, &format!("attempt(() => CSS.registerProperty({{ name: '--r{i}', syntax: {}, inherits: true{initial} }}))", quote(syntax)));
        assert_eq!(got, *want, "{syntax} {initial}");
    }
    for (definition, want) in [
        ("{ name: 'x', syntax: '*', inherits: true }", "SyntaxError"),
        ("{ name: '--', syntax: '*', inherits: true }", "SyntaxError"),
        ("{ name: '--dup', syntax: '*', inherits: true }", "ok"),
        ("{ name: '--dup', syntax: '*', inherits: true }", "InvalidModificationError"),
        ("{ name: '--a1', syntax: '*' }", "TypeError"),
        ("{ name: '--a2', inherits: true }", "ok"),
        ("{ syntax: '*', inherits: true }", "TypeError"),
        ("undefined", "TypeError"),
    ] {
        assert_eq!(eval(&mut h, &format!("attempt(() => CSS.registerProperty({definition}))")), want, "{definition}");
    }
}

/// The text of the sheet, an expression, and its value.
const RULES: &[(&str, &str, &str)] = &[
    ("@property --q { syntax: '<length>'; inherits: false; initial-value: 4px } #p { --q: 2em; width: var(--q) } #e { width: var(--q) }", "[value('--q', p), value('--q'), value('width', p), value('width')]", "40px,4px,40px,4px"),
    ("@property --q { syntax: '<length>'; inherits: true; initial-value: 4px } #p { --q: 2em } #e { font-size: 10px; width: var(--q) }", "[value('--q', p), value('--q'), value('width'), value('--q', document.documentElement)]", "40px,40px,40px,4px"),
    ("@property --q { syntax: '<length>'; inherits: true; initial-value: 4px } #p { --q: foo } #e { --q: red }", "[value('--q', p), value('--q')]", "4px,4px"),
    ("@property --q { syntax: '<length>'; inherits: true; initial-value: 4px } #p { --q: 9px } #e { --q: red }", "[value('--q', p), value('--q')]", "9px,9px"),
    ("@property --q { syntax: '<length>'; inherits: false; initial-value: 4px } #p { --q: 9px } #e { --q: inherit }", "[value('--q', p), value('--q')]", "9px,9px"),
    ("@property --q { syntax: '<length>'; inherits: true; initial-value: 4px } #p { --q: 9px } #e { --q: initial }", "[value('--q', p), value('--q')]", "9px,4px"),
    ("@property --q { syntax: '<length>'; inherits: false; initial-value: 4px } #p { --q: 9px } #e { --q: unset }", "[value('--q', p), value('--q')]", "9px,4px"),
    // A cycle with the font size or with the line height: both values are not valid.
    ("@property --q { syntax: '<length>'; inherits: true; initial-value: 4px } #e { --q: 2em; font-size: var(--q) }", "[value('font-size'), value('--q')]", "20px,4px"),
    ("@property --q { syntax: '<length>'; inherits: true; initial-value: 4px } #e { --q: 8px; font-size: var(--q) }", "[value('font-size'), value('--q')]", "8px,8px"),
    ("@property --q { syntax: '<length>'; inherits: true; initial-value: 4px } #e { --q: 1lh; line-height: var(--q) }", "[value('line-height'), value('--q')]", "30px,4px"),
    ("@property --q { syntax: '<length>'; inherits: true; initial-value: 4px } #e { --q: 2em; line-height: var(--q) }", "[value('line-height'), value('--q')]", "40px,40px"),
    ("@property --q { syntax: '<length>'; inherits: true; initial-value: 4px } #e { --q: 3em; font-size: 10px; line-height: 2 } #e { width: var(--q); height: 1lh }", "[value('width'), value('--q'), value('height')]", "30px,30px,20px"),
    ("@property --q { syntax: '<length>'; inherits: true; initial-value: 4px } #e { --z: var(--q); --q: 1em; font-size: calc(var(--z) + 1px) }", "[value('font-size'), value('--q'), value('--z')]", "20px,4px,"),
    ("@property --q { syntax: '<length>'; inherits: true; initial-value: 4px } :root { --q: 2rem; font-size: var(--q) }", "[value('font-size', document.documentElement), value('--q', document.documentElement)]", "16px,4px"),
    ("@property --q { syntax: '<length>'; inherits: true } ", "[value('--q') + '.']", "."),
    ("@property --q { syntax: '*' }", "[value('--q') + '.']", "."),
    ("@property --q { syntax: '<length>'; inherits: true; initial-value: 4em }", "[value('--q') + '.']", "."),
    ("@property --q { syntax: '*'; inherits: false } #p { --q: 1 }", "[value('--q', p), value('--q') + '.']", "1,."),
    // The last valid rule wins, and a later layer wins.
    ("@property --q { syntax: '<length>'; inherits: false; initial-value: 4px } @property --q { syntax: '<color>'; inherits: false; initial-value: red }", "[value('--q')]", "rgb(255, 0, 0)"),
    ("@property --q { syntax: '<color>'; inherits: false; initial-value: red } @property --q { syntax: '<length>'; inherits: false }", "[value('--q')]", "rgb(255, 0, 0)"),
    ("@layer a, b; @layer b { @property --q { syntax: '<color>'; inherits: false; initial-value: red } } @layer a { @property --q { syntax: '<length>'; inherits: false; initial-value: 5px } }", "[value('--q')]", "rgb(255, 0, 0)"),
    ("@media print { @property --q { syntax: '<color>'; inherits: false; initial-value: red } }", "[value('--q') + '.']", "."),
    // `var()` has the initial value, not its fallback.
    ("@property --q { syntax: '<length>'; inherits: false; initial-value: 4px } #e { width: var(--q, 9px); height: var(--nope, 9px) }", "[value('width'), value('height')]", "4px,9px"),
    ("@property --q { syntax: '<length>'; inherits: false; initial-value: 4px } #e::before { content: ''; display: block; width: var(--q); --q: 2em; height: var(--q) }", "[getComputedStyle(e, '::before').width, getComputedStyle(e, '::before').height]", "40px,40px"),
];

#[test]
fn property_rules_register_custom_properties() {
    let mut h = harness(PAGE);
    // The maps of the engine have another order in each run: the order must not change a value.
    for _ in 0..8 {
        for (css, js, want) in RULES {
            assert_eq!(eval(&mut h, &format!("st.textContent = {}; String({js})", quote(css))), *want, "{css}");
        }
    }
    assert_eq!(h.page.check_incremental(), Ok(()));
}

#[test]
fn a_registration_of_a_script_wins_over_a_rule() {
    let mut h = harness(PAGE);
    let js = "st.textContent = \"@property --q { syntax: '<color>'; inherits: false; initial-value: red } #e { --q: 2em }\"; var a = value('--q');
        CSS.registerProperty({ name: '--q', syntax: '<length>', inherits: false, initialValue: '1px' }); [a, value('--q'), value('--q', p)].join()";
    assert_eq!(eval(&mut h, js), "rgb(255, 0, 0),40px,1px");
}

#[test]
fn a_rule_in_a_shadow_tree_registers_nothing() {
    let mut h = harness(PAGE);
    let js = "const r = e.attachShadow({ mode: 'open' }); r.innerHTML = \"<style>@property --q { syntax: '<length>'; inherits: false; initial-value: 4px }</style><i></i>\";
        [value('--q', r.lastChild), value('--q')].join('/')";
    assert_eq!(eval(&mut h, js), "/");
}

#[test]
fn the_initial_value_follows_the_viewport() {
    let mut h = harness(PAGE);
    eval(&mut h, "CSS.registerProperty({ name: '--q', syntax: '<length>', inherits: false, initialValue: '10vw' })");
    h.page.set_viewport(gloria::page::Viewport { width: 500.0, height: 400.0, device_pixel_ratio: 1.0 });
    h.page.pump();
    assert_eq!(eval(&mut h, "value('--q')"), "50px");
    h.page.set_viewport(gloria::page::Viewport { width: 300.0, height: 400.0, device_pixel_ratio: 1.0 });
    h.page.pump();
    assert_eq!(eval(&mut h, "value('--q')"), "30px");
}

#[test]
fn a_property_rule_has_an_object() {
    let mut h = harness(PAGE);
    let js = "st.textContent = \"@property --q{syntax:'<length>';inherits:false;initial-value:4px} @property --w{syntax:'*';inherits:true}\";
        [...st.sheet.cssRules].map((r) => [r.cssText, r.constructor.name, r.name, r.syntax, r.inherits, r.initialValue, r.type, r instanceof CSSRule].join('|')).join('\\n')";
    assert_eq!(
        eval(&mut h, js),
        "@property --q { syntax: \"<length>\"; inherits: false; initial-value: 4px; }|CSSPropertyRule|--q|<length>|false|4px|0|true\n\
         @property --w { syntax: \"*\"; inherits: true; }|CSSPropertyRule|--w|*|true||0|true"
    );
    // A rule that a script inserts registers the property, and a rule that it removes does not.
    let js = "st.textContent = ''; st.sheet.insertRule(\"@property --s { syntax: '<length>'; inherits: false; initial-value: 7px }\"); var a = value('--s'); st.sheet.deleteRule(0); [a, value('--s')].join('/')";
    assert_eq!(eval(&mut h, js), "7px/");
}

// ---- Transitions and animations ----

const DEFINITIONS: &str = "@property --n { syntax: '<number>'; inherits: false; initial-value: 0 }
@property --l { syntax: '<length>'; inherits: true; initial-value: 10px }
@property --c { syntax: '<color>'; inherits: false; initial-value: black }
@property --lp { syntax: '<length-percentage>'; inherits: false; initial-value: 0px }
@property --i { syntax: '<integer>'; inherits: false; initial-value: 0 }
@property --t { syntax: '<transform-list>'; inherits: false; initial-value: scale(1) }
@property --ls { syntax: '<length>#'; inherits: false; initial-value: 0px }
@property --id { syntax: '<custom-ident>'; inherits: false; initial-value: a }
@property --any { syntax: '*'; inherits: false }
@keyframes k1 { from { --n: 1 } to { --n: 3 } }
@keyframes k2 { to { --l: 2em } }
@keyframes k3 { from { --u: 1px } to { --u: 2px } }
@keyframes k4 { from { --l: 10px; width: var(--l) } to { --l: 30px; width: var(--l) } }";

/// The page with the definitions. `run(before, after, ms)` gives `e` a style, then changes it, and puts each animation
/// to a time.
fn animated() -> Harness {
    let mut h = harness(PAGE);
    let js = format!(
        "st.textContent = {}; var run = (before, after, ms) => {{
            e.style.cssText = ''; value('width'); document.getAnimations().forEach((a) => a.cancel());
            e.style.cssText = before + '; transition: none'; value('width');
            e.style.cssText = before; value('width');
            if (after) {{ e.style.cssText = before + ';' + after; value('width'); }}
            const all = document.getAnimations();
            for (const a of all) {{ a.pause(); a.currentTime = ms; }}
            return all.length;
        }}; 0",
        quote(DEFINITIONS).replace('\n', " ")
    );
    eval(&mut h, &js);
    h
}

/// The style, the style after the change, the time, the names of the properties, and the number of animations with
/// the values.
const EFFECTS: &[(&str, &str, u32, &str, &str)] = &[
    ("animation: k1 1s linear", "", 500, "--n", "1: 2"),
    ("animation: k2 1s linear", "", 500, "--l", "1: 25px"),
    ("--l: 20px; animation: k2 1s linear", "", 500, "--l", "1: 30px"),
    // A property without a registration changes at the middle.
    ("animation: k3 1s linear", "", 400, "--u", "1: 1px"),
    ("animation: k3 1s linear", "", 500, "--u", "1: 2px"),
    ("animation: k2 1s linear; width: var(--l); height: calc(var(--l) * 2); --z: calc(var(--l) + 1px)", "", 500, "width height --z", "1: 25px 50px calc(25px + 1px)"),
    ("animation: k4 1s linear", "", 500, "--l width", "1: 20px 20px"),
    ("transition: --n 1s linear; --n: 0", "--n: 10", 250, "--n", "1: 2.5"),
    ("transition: --c 1s linear; --c: red", "--c: blue", 500, "--c", "1: rgb(128, 0, 128)"),
    ("transition: --lp 1s linear; --lp: 10px", "--lp: 50%", 500, "--lp", "1: calc(25% + 5px)"),
    ("transition: --i 1s linear; --i: 1", "--i: 4", 500, "--i", "1: 3"),
    ("transition: --t 1s linear; --t: translateX(10px)", "--t: translateX(30px)", 500, "--t", "1: translateX(20px)"),
    ("transition: --t 1s linear; --t: none", "--t: rotate(30deg)", 500, "--t", "1: rotate(15deg)"),
    ("transition: --ls 1s linear; --ls: 1px, 2px", "--ls: 3px, 6px", 500, "--ls", "1: 2px, 4px"),
    ("transition: --ls 1s linear; --ls: 1px, 2px", "--ls: 3px", 500, "--ls", "0: 3px"),
    ("transition: --id 1s linear; --id: a", "--id: b", 400, "--id", "0: b"),
    ("transition: --id 1s linear allow-discrete; --id: a", "--id: b", 400, "--id", "1: a"),
    ("transition: --id 1s linear allow-discrete; --id: a", "--id: b", 600, "--id", "1: b"),
    ("transition: --any 1s linear allow-discrete; --any: 1px", "--any: 2px", 400, "--any", "1: 1px"),
    ("transition: --u 1s linear allow-discrete; --u: 1px", "--u: 2px", 400, "--u", "0: 2px"),
    // `all` does not name the custom properties, as in Chrome.
    ("transition: all 1s linear; --n: 0", "--n: 10", 250, "--n", "0: 10"),
    // The names of custom properties have a case.
    ("transition: --N 1s linear; --n: 0", "--n: 10", 250, "--n", "0: 10"),
    ("transition: --l 1s linear; --l: 100px; width: var(--l)", "--l: 200px", 500, "--l width", "1: 150px 150px"),
    // The transition of the width goes to the value without the transition of the custom property.
    ("transition: --l 1s linear, width 1s linear; --l: 100px; width: var(--l)", "--l: 200px", 500, "--l width", "2: 150px 150px"),
];

#[test]
fn registered_properties_have_transitions_and_animations() {
    let mut h = animated();
    for (before, after, ms, names, want) in EFFECTS {
        let js = format!("run({}, {}, {ms}) + ': ' + '{names}'.split(' ').map((n) => value(n)).join(' ')", quote(before), quote(after));
        assert_eq!(eval(&mut h, &js), *want, "{before} -> {after} @{ms}");
    }
    eval(&mut h, "run('', '', 0)");
    assert_eq!(h.page.check_incremental(), Ok(()));
}

#[test]
fn the_web_animations_api_takes_custom_properties() {
    let mut h = animated();
    for (css, frames, options, ms, name, want) in [
        ("", "{ '--n': [0, 10] }", "", 300, "--n", "3"),
        ("--n: 5", "{ '--n': [0, 10] }", "composite: 'add'", 300, "--n", "8"),
        ("--n: 5", "{ '--n': 10 }", "", 500, "--n", "7.5"),
        ("--c: rgb(10, 20, 30)", "{ '--c': ['rgb(10, 10, 10)', 'rgb(20, 20, 20)'] }", "composite: 'add'", 500, "--c", "rgb(25, 35, 45)"),
        ("--u: 5", "{ '--u': ['a', 'b'] }", "", 300, "--u", "a"),
        ("--ls: 1px, 2px", "{ '--ls': ['1px, 1px', '3px, 3px'] }", "composite: 'add'", 500, "--ls", "3px, 4px"),
        ("--t: scale(2)", "{ '--t': ['rotate(0deg)', 'rotate(90deg)'] }", "composite: 'add'", 500, "--t", "scale(2) rotate(45deg)"),
        ("font-size: 10px", "{ '--l': ['1em', '3em'] }", "", 500, "--l", "20px"),
    ] {
        let js = format!("e.style.cssText = '{css}'; var a = e.animate({frames}, {{ duration: 1000, {options} }}); a.pause(); a.currentTime = {ms}; var v = value('{name}'); a.cancel(); v");
        assert_eq!(eval(&mut h, &js), want, "{css} {frames} {options}");
    }
    // A child inherits the value of the animation, and `commitStyles` writes it.
    let js = "e.style.cssText = ''; e.innerHTML = '<i style=\"display: block; width: var(--l)\"></i>';
        var a = e.animate({ '--l': ['0px', '100px'] }, 1000); a.pause(); a.currentTime = 500;
        var v = [value('--l', e.firstChild), value('width', e.firstChild)]; a.currentTime = 250; a.commitStyles(); a.cancel(); [v, e.style.cssText].join('/')";
    assert_eq!(eval(&mut h, js), "50px,50px/--l: 25px;");
}

#[test]
fn a_transition_of_a_custom_property_runs_in_the_frames_of_the_page() {
    let mut h = animated();
    eval(&mut h, "window.log = []; for (const t of ['transitionrun', 'transitionstart', 'transitionend']) e.addEventListener(t, (x) => log.push(t + ' ' + x.propertyName));
        e.style.cssText = 'transition: --l 100ms linear; --l: 0px; width: var(--l)'; value('width'); 0");
    h.page.pump();
    h.clock.advance(1000.0);
    h.page.pump();
    eval(&mut h, "log.length = 0; e.style.setProperty('--l', '100px'); value('width')");
    let mut seen = Vec::new();
    for _ in 0..6 {
        seen.push(eval(&mut h, "value('width')"));
        h.clock.advance(25.0);
        h.page.pump();
    }
    assert_eq!(seen, ["0px", "25px", "50px", "75px", "100px", "100px"]);
    assert_eq!(eval(&mut h, "log.join()"), "transitionrun --l,transitionstart --l,transitionend --l");
    assert_eq!(h.page.check_incremental(), Ok(()));
    // Nothing runs now: the page does not ask for frames.
    assert_eq!(h.page.pump().next_timer, None);
}

#[test]
fn a_finished_animation_of_a_custom_property_is_replaced_by_one_of_the_same_property() {
    let mut h = animated();
    let js = "var one = e.animate({ '--n': [1, 2] }, { duration: 10, fill: 'forwards' }), two = e.animate({ width: ['1px', '2px'] }, { duration: 10, fill: 'forwards' }); 0";
    eval(&mut h, js);
    for _ in 0..3 {
        h.clock.advance(20.0);
        h.page.pump();
    }
    assert_eq!(eval(&mut h, "[one.replaceState, two.replaceState, value('--n')].join()"), "active,active,2");
    eval(&mut h, "var three = e.animate({ '--n': [3, 4] }, { duration: 10, fill: 'forwards' }); 0");
    for _ in 0..3 {
        h.clock.advance(20.0);
        h.page.pump();
    }
    assert_eq!(eval(&mut h, "[one.replaceState, three.replaceState, value('--n')].join()"), "removed,active,4");
}

#[test]
fn a_registered_transform_list_mixes_the_functions_of_three_dimensions() {
    let mut h = harness(PAGE);
    eval(&mut h, "CSS.registerProperty({name: '--t', syntax: '<transform-list>', inherits: false, initialValue: 'none'}); e.style.transform = 'var(--t)'");
    // The middle of each animation, as the matrix of Chrome.
    for (from, to, want) in [
        ("rotate3d(1,0,0,0deg)", "rotate3d(1,0,0,90deg)", "matrix3d(1, 0, 0, 0, 0, 0.707107, 0.707107, 0, 0, -0.707107, 0.707107, 0, 0, 0, 0, 1)"),
        ("rotate3d(1,0,0,30deg)", "rotate3d(0,1,0,90deg)", "matrix3d(0.702914, 0.108741, -0.702914, 0, 0.108741, 0.960198, 0.257284, 0, 0.702914, -0.257284, 0.663112, 0, 0, 0, 0, 1)"),
        ("perspective(100px)", "perspective(200px)", "matrix3d(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, -0.0075, 0, 0, 0, 1)"),
        ("perspective(100px) rotateX(10deg)", "perspective(none) rotateX(50deg)", "matrix3d(1, 0, 0, 0, 0, 0.866025, 0.5, -0.0025, 0, -0.5, 0.866025, -0.00433013, 0, 0, 0, 1)"),
        ("translateX(10px)", "rotateX(60deg)", "matrix3d(1, 0, 0, 0, 0, 0.866025, 0.5, 0, 0, -0.5, 0.866025, 0, 5, 0, 0, 1)"),
        ("translate(10px)", "translate3d(30px,0,10px)", "matrix3d(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 20, 0, 5, 1)"),
    ] {
        let code = format!("(() => {{ const a = e.animate({{'--t': ['{from}', '{to}']}}, 1000); a.pause(); a.currentTime = 500; const t = getComputedStyle(e).transform; a.cancel(); return t }})()");
        assert_eq!(eval(&mut h, &code), want, "{from} {to}");
    }
}
