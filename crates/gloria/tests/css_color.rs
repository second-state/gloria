//! The colors of CSS Color 4 and 5 in a page: the computed values, the display list, `CSS.supports`, and `@supports`.
//!
//! The numbers of the conversions are in the unit tests of `css/color.rs`.

mod common;

use common::{harness, Harness};
use gloria::geom::Color;
use gloria::paint::DisplayItem;

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

const STYLE_OF: &str = "const cs = (id, p) => getComputedStyle(document.getElementById(id))[p];";

#[test]
fn the_computed_value_keeps_the_color_space() {
    let mut h = harness(
        "<style>
         #a{color:oklch(0.7 0.1 30);background-color:lab(50 20 -30);border:1px solid color(display-p3 1 0.5 0)}
         #b{color:hsl(120 100% 25%);background-color:rgb(from red g r b / 50%)}
         #c{color:color-mix(in srgb, red, blue);background-color:hsl(from white h s l)}
         #d{color:rgb(10 20 30 / 0.5);background-color:color-mix(in oklab, oklab(0.2 0.1 0.1), oklab(0.6 -0.1 0.3))}
         </style><div id=a><span id=a2>x</span></div><div id=b></div><div id=c></div><div id=d></div>",
    );
    let got = eval(
        &mut h,
        &format!(
            "{STYLE_OF} return [cs('a','color'), cs('a2','color'), cs('a','backgroundColor'), cs('a','borderTopColor'),
             cs('b','color'), cs('b','backgroundColor'), cs('c','color'), cs('c','backgroundColor'), cs('d','color'), cs('d','backgroundColor')];"
        ),
    );
    assert_eq!(
        got,
        r#"["oklch(0.7 0.1 30)","oklch(0.7 0.1 30)","lab(50 20 -30)","color(display-p3 1 0.5 0)","rgb(0, 128, 0)","color(srgb 0 1 0 / 0.5)","color(srgb 0.5 0 0.5)","color(srgb 1 1 1)","rgba(10, 20, 30, 0.502)","oklab(0.4 0 0.2)"]"#
    );
}

#[test]
fn current_color_in_an_expression_follows_the_color_of_the_element() {
    let mut h = harness(
        "<style>
         #p{color:rgb(0 0 255)}
         #a{border:2px solid rgb(from currentColor b g r);background-color:color-mix(in srgb, currentColor, white)}
         #b{color:rgb(from currentColor b g r)}
         #c{color:red;--tint:color-mix(in srgb, currentColor 25%, white);background-color:var(--tint);width:10px;height:10px}
         </style><div id=p><div id=a>x</div><div id=b><i id=b2>y</i></div><div id=c></div></div>",
    );
    let script = format!(
        "{STYLE_OF} return [cs('a','borderTopColor'), cs('a','backgroundColor'), cs('b','color'), cs('b2','color'), cs('c','backgroundColor')];"
    );
    assert_eq!(
        eval(&mut h, &script),
        r#"["color(srgb 1 0 0)","color(srgb 0.5 0.5 1)","color(srgb 1 0 0)","color(srgb 1 0 0)","color(srgb 1 0.75 0.75)"]"#
    );
    // The color of the element changes: the expression gives a new color without a new declaration.
    eval(&mut h, "document.getElementById('p').style.color = 'rgb(0 255 0)'; return 0;");
    h.settle();
    assert_eq!(
        eval(&mut h, &script),
        r#"["color(srgb 0 1 0)","color(srgb 0.5 1 0.5)","color(srgb 0 1 0)","color(srgb 0 1 0)","color(srgb 1 0.75 0.75)"]"#
    );
}

#[test]
fn the_display_list_has_srgb_colors() {
    let h = harness(
        "<style>html,body{margin:0}
         #a{width:10px;height:10px;background:hsl(from white h s l)}
         #b{width:10px;height:10px;background:oklch(from red l c h / 0.5)}
         #c{width:10px;height:10px;background:color-mix(in srgb, #f00 50%, #00f)}
         #d{width:10px;height:10px;background:color(display-p3 0 1 0)}</style>
         <div id=a></div><div id=b></div><div id=c></div><div id=d></div>",
    );
    let colors: Vec<Color> = h
        .page
        .display_list()
        .items
        .iter()
        .filter_map(|i| if let DisplayItem::Rect { color, .. } = i { Some(*color) } else { None })
        .collect();
    // The last color is out of the sRGB gamut: the gamut mapping of CSS Color 4 gives a color near the green of sRGB.
    assert_eq!(colors[..3], [Color::WHITE, Color::rgba(255, 0, 0, 128), Color::rgb(128, 0, 128)]);
    assert!(colors[3].g > 240 && colors[3].r < 30, "{:?}", colors[3]);
}

#[test]
fn supports_is_true_only_for_the_forms_that_parse() {
    let mut h = harness(
        "<style>#a{color:rgb(1 2 3)}
         @supports (color: hsl(from white h s l)) { #a{color:rgb(4 5 6)} }
         @supports (color: hsl(from white h s x)) { #a{color:rgb(7 8 9)} }
         #b{color:rgb(1 2 3);color:rgb(from red r g)}</style><p id=a></p><p id=b></p>",
    );
    let yes = [
        "(color: hsl(from white h s l))",
        "(color: rgb(from red r g b / 50%))",
        "(color: oklch(from var(--x) l c h))",
        "(background-color: color-mix(in oklch, red, blue))",
        "(color: color(display-p3 1 0 0))",
        "(color: lab(50 20 30))",
        "(color: light-dark(red, blue))",
        "(border-color: rgb(from currentColor r g b))",
        "(box-shadow: 0 0 1px oklch(from red l c h))",
        "(background: linear-gradient(lch(50 20 30), color-mix(in srgb, red, blue)))",
    ];
    let no = [
        "(color: hsl(from white h s x))",
        "(color: rgb(from red r g))",
        "(color: color-mix(in srgb, red))",
        "(color: color(lab 1 2 3))",
        "(color: rgb(from red, r, g, b))",
        "(color: lab(1, 2, 3))",
    ];
    let list = |items: &[&str]| items.iter().map(|c| format!("CSS.supports('{c}')")).collect::<Vec<_>>().join(",");
    assert_eq!(eval(&mut h, &format!("return [{}];", list(&yes))), format!("[{}]", vec!["true"; yes.len()].join(",")));
    assert_eq!(eval(&mut h, &format!("return [{}];", list(&no))), format!("[{}]", vec!["false"; no.len()].join(",")));
    assert_eq!(eval(&mut h, "return [CSS.supports('color', 'oklab(from red l a b)'), CSS.supports('color', 'oklab(from red l a c)')];"), "[true,false]");
    // The rule of `@supports` follows the same answer, and a declaration that does not parse is dropped.
    assert_eq!(eval(&mut h, &format!("{STYLE_OF} return [cs('a','color'), cs('b','color')];")), r#"["rgb(4, 5, 6)","rgb(1, 2, 3)"]"#);
    // The style of an element takes the value, and it gives the color without the origin color.
    assert_eq!(
        eval(&mut h, "const s = document.getElementById('a').style; s.color = 'rgb(from red r g)'; const bad = s.color; s.color = 'rgb(from red b g r)'; return [bad, s.color, getComputedStyle(document.getElementById('a')).color];"),
        r#"["","color(srgb 0 0 1)","color(srgb 0 0 1)"]"#
    );
}

#[test]
fn a_canvas_takes_the_new_colors() {
    let mut h = harness("<canvas id=c width=4 height=4 style='color:rgb(0 0 255)'></canvas>");
    let got = eval(
        &mut h,
        "const x = document.getElementById('c').getContext('2d');
         x.fillStyle = 'oklch(from red l c h)'; const a = x.fillStyle;
         x.fillStyle = 'rgb(from currentColor b g r)'; const b = x.fillStyle;
         x.fillStyle = 'rgb(from red r g)'; return [a, b, x.fillStyle];",
    );
    assert_eq!(got, r##"["#ff0000","#ff0000","#ff0000"]"##);
}
