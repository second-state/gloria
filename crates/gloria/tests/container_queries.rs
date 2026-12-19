//! Container queries (CSS Conditional 5): `container-type`, `container-name`, `@container`, the container units, the
//! containment of a container, and `CSSContainerRule`. The expected values of the tables come from Chrome.

mod common;

use common::{harness, Harness};
use gloria::work::{boxes, nodes};
use gloria::page::Viewport;

fn eval(h: &mut Harness, js: &str) -> String {
    h.page.eval(js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

/// `t` shows a style sheet and a content in a box of 400px, and it gives the result of an expression. `sh` does the
/// same with a shadow tree in a box of 300px.
const PAGE: &str = "<!DOCTYPE html><div id=host></div><script>
    const host = document.getElementById('host');
    const $ = (i) => document.getElementById(i);
    const cs = (i, p, q) => getComputedStyle(typeof i == 'string' ? $(i) : i, q).getPropertyValue(p);
    const R = (i) => { const r = $(i).getBoundingClientRect(), o = $('w').getBoundingClientRect(); return [r.x - o.x, r.y - o.y, r.width, r.height].map((v) => Math.round(v * 100) / 100).join() };
    const run = (js, r) => { try { return String(new Function('S', 'r', 'return ' + js)($('S') && $('S').sheet, r)) } catch (e) { return 'throws ' + e } };
    const t = (css, html, js) => {
      host.innerHTML = '<style id=S>' + css + '</style><div id=w style=\"width:400px;font-size:16px;line-height:20px;position:relative\">' + html + '</div>';
      return run(js);
    };
    const sh = (outer, inner, light, js) => {
      host.innerHTML = '<style>' + outer + '</style><div id=w style=\"width:400px\"><div id=h style=\"width:300px\">' + light + '</div></div>';
      const root = $('h').attachShadow({ mode: 'open' });
      root.innerHTML = inner;
      return run(js, root);
    };
    </script>";

fn page() -> Harness {
    let mut h = common::empty();
    h.page.set_viewport(Viewport { width: 800.0, height: 600.0, device_pixel_ratio: 1.0 });
    h.page.load_html(PAGE, "http://portal.test/");
    h.settle();
    h
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'").replace('\n', "\\n"))
}

/// Calls a function of the page with each row, and compares the result.
fn check(h: &mut Harness, rows: impl Iterator<Item = (String, String)>) {
    let mut wrong = Vec::new();
    for (call, want) in rows {
        let got = eval(h, &call);
        if got != want {
            wrong.push(format!("{call}\n  want {want}\n  got  {got}"));
        }
    }
    assert!(wrong.is_empty(), "{} rows:\n{}", wrong.len(), wrong.join("\n"));
    h.page.check_incremental().expect("the incremental update");
}

const CONDITIONS: &[(&str, bool)] = &[
    ("(min-width: 300px)", true),
    ("(min-width: 301px)", false),
    ("(width = 300px)", true),
    ("(width >= 300px)", true),
    ("(200px < width <= 300px)", true),
    ("(300px > width)", false),
    ("(inline-size > 100px)", true),
    ("(height > 0px)", false),
    ("(block-size >= 0px)", false),
    ("(orientation: landscape)", false),
    ("(aspect-ratio > 1/1)", false),
    ("(min-aspect-ratio: 1/1)", false),
    ("not (width > 500px)", true),
    ("(width > 100px) and (width < 200px)", false),
    ("(width > 400px) or (width < 350px)", true),
    ("not ((width > 400px) or (width < 350px))", false),
    ("(width)", true),
    ("(height)", false),
    ("(orientation)", false),
    ("(width > 100px) and (height > 0px)", false),
    ("(width > 100px) or (height > 0px)", false),
    ("not (height > 0px)", false),
    ("(width > 100px) or (foo > 2)", false),
    ("(foo: bar)", false),
    ("not (foo: bar)", false),
    ("foo(1px)", false),
    ("not foo(1px)", false),
    ("(width > 10em)", true),
    ("(width > 20em)", false),
    ("(width > calc(100px + 10em))", true),
    ("(width > 50cqw)", false),
    ("(width > 10vw)", true),
    ("(resolution > 1dpi)", false),
    ("(prefers-reduced-motion)", false),
    ("style(--x)", false),
    ("style(--x: 1)", false),
    ("style(color: red)", false),
    ("((width > 100px))", true),
    ("(width > 100px) and (not (width > 400px))", true),
    ("(width > 100px) and not (width > 400px)", false),
    ("(width > 100px) and (width > 50px) or (width > 1px)", false),
    ("(width > 1)", false),
    ("(width > -1px)", true),
    ("(width > 0)", true),
    ("(width: 300px)", true),
    ("(width: auto)", false),
    ("(min-width: 300px", false),
    ("width > 100px", false),
    ("(min-width > 10px)", false),
    ("(100px < width > 10px)", false),
    ("(width > 100px),(width>2000px)", true),
    ("(width > 1000px),(width>200px)", true),
    ("", false),
    ("scroll-state(stuck: top)", false),
    ("not scroll-state(stuck: top)", false),
    ("(width > max(10px, 20%))", false),
    ("(device-width > 1px)", false),
];

const STYLES: &[(&str, &str, bool)] = &[
    ("#a{--x:1}", "style(--x: 1)", true),
    ("#a{--x:1}", "style(--x:1 )", true),
    ("#a{--x: 1 }", "style(--x: 1)", true),
    ("#a{--x:1.0}", "style(--x: 1)", false),
    ("#a{--x:A}", "style(--x: a)", false),
    ("#a{--x:a  b}", "style(--x: a b)", false),
    ("#a{--x:a/**/ b}", "style(--x: a b)", false),
    ("#a{--x:1}", "style(--x)", true),
    ("#a{--x:}", "style(--x)", true),
    ("#a{--x:}", "style(--x:)", true),
    ("#a{--x:1}", "style(not (--x: 2))", true),
    ("#a{--x:1}", "not style(--x: 2)", true),
    ("#a{--x:1;--y:2}", "style((--x: 1) and (--y: 2))", true),
    ("#a{--x:1;--y:2}", "style((--x: 2) or (--y: 2))", true),
    ("#a{--x:1;--y:1}", "style(--x: var(--y))", true),
    ("#b{--x:1}#a{--x:2}", "style(--x: 1)", true),
    ("#b{--x:1}#a{--x:2}", "style(--x: 2)", false),
    ("#e{--x:1}", "style(--x: 1)", false),
    ("#b{--x:1}#a{--x:2;container-name:a}", "a style(--x: 2)", true),
    ("#b{--x:1}#a{--x:2;container-type:size}", "style(--x: 2)", false),
    ("#b{--x:1}#a{--x:2;container-type:size}", "(width > 0px) and style(--x: 2)", true),
    ("", "style(--x: initial)", true),
    ("#a{--x:1}", "style(--x: initial)", false),
    ("#a{--x:1}", "style(--x: inherit)", true),
    ("#a{--x:1}", "style(--x: 1 !important)", true),
    ("#a{--x:10}", "style(--x > 5)", true),
    ("#a{--x:10}", "style(5 < --x < 20)", true),
    ("#a{--x:10px}", "style(--x >= 10px)", true),
    ("#a{--x:10px}", "style(--x >= 20px)", false),
    ("#a{--x:10}", "style((--x > 5) and (--x < 9))", false),
    ("#a{--x:10}", "style(not (--x > 50))", true),
    ("#a{--x:10;--y:5}", "style(--x > --y)", true),
    ("#a{--x:10;--y:5}", "style(--x > var(--y))", true),
    ("#a{--x:10px}", "style(1em > --x)", true),
    ("#a{--x:10px}", "style(1em = 16px)", true),
    ("#a{--x:1}", "style(--x: 1) and style(--y)", false),
    ("#a{--x:1}", "style(--x: 1) or style(--y)", true),
    ("#a{--x:1}", "STYLE(--x: 1)", true),
    ("#a{--x:1}", "style(--X: 1)", false),
    ("#a{--x:1}", "style(display: block)", false),
    ("#a{--x:1}", "style(display: block) or style(--x:1)", false),
    ("#a{--x:1}", "(style(--x: 1))", true),
    ("#a{--x:1}", "style()", false),
    ("#a{--x:red}", "style(--x: RED)", false),
    (r#"#a{--x:"a"}"#, "style(--x: 'a')", false),
    ("#a{--x:1}", "style(--x: 1;)", false),
    ("#a{--x:1}", "style((--x: 1))", true),
    ("#a{--x:10%}", "style(--x > 5%)", true),
    ("#a{--x:10s}", "style(--x > 5000ms)", true),
    ("#a{--x:10}", "style(--x > 5px)", false),
];

const CASES: &[(&str, &str, &str, &str)] = &[
    (".c{container: c1 / inline-size}#e{width:1px}@container c1 (width > 1px) {#e{width:10px}}", r#"<div class=c id=c style="width:300px"><div id=e></div></div>"#, "cs('e','width')", "10px"),
    (".c{container: c1 / inline-size}#e{width:1px}@container c2 (width > 1px) {#e{width:10px}}", r#"<div class=c id=c style="width:300px"><div id=e></div></div>"#, "cs('e','width')", "1px"),
    (".c{container: c1 / inline-size}#e{width:1px}@container none (width > 1px) {#e{width:10px}}", r#"<div class=c id=c style="width:300px"><div id=e></div></div>"#, "cs('e','width')", "1px"),
    (".c{container: c1 / inline-size}#e{width:1px}@container and (width > 1px) {#e{width:10px}}", r#"<div class=c id=c style="width:300px"><div id=e></div></div>"#, "cs('e','width')", "1px"),
    (".c{container: c1 / inline-size}#e{width:1px}@container or (width > 1px) {#e{width:10px}}", r#"<div class=c id=c style="width:300px"><div id=e></div></div>"#, "cs('e','width')", "1px"),
    (".c{container: c1 / inline-size}#e{width:1px}@container not (width > 1px) {#e{width:10px}}", r#"<div class=c id=c style="width:300px"><div id=e></div></div>"#, "cs('e','width')", "1px"),
    (r#".c{container: c1 / inline-size}#e{width:1px}@container "c1" (width > 1px) {#e{width:10px}}"#, r#"<div class=c id=c style="width:300px"><div id=e></div></div>"#, "cs('e','width')", "1px"),
    (".c{container: c1 / inline-size}#e{width:1px}@container C1 (width > 1px) {#e{width:10px}}", r#"<div class=c id=c style="width:300px"><div id=e></div></div>"#, "cs('e','width')", "1px"),
    (".c{container: c1 / inline-size}#e{width:1px}@container c1 not (width > 1000px) {#e{width:10px}}", r#"<div class=c id=c style="width:300px"><div id=e></div></div>"#, "cs('e','width')", "10px"),
    (".c{container: c1 / inline-size}#e{width:1px}@container c1 {#e{width:10px}}", r#"<div class=c id=c style="width:300px"><div id=e></div></div>"#, "cs('e','width')", "10px"),
    (".c{container: c1 / inline-size}#e{width:1px}@container c2 {#e{width:10px}}", r#"<div class=c id=c style="width:300px"><div id=e></div></div>"#, "cs('e','width')", "1px"),
    (".c{container: c1 / inline-size}#e{width:1px}@container c1 c2 (width > 1px) {#e{width:10px}}", r#"<div class=c id=c style="width:300px"><div id=e></div></div>"#, "cs('e','width')", "1px"),
    (".c{container: c1 / inline-size}#e{width:1px}@container auto (width>1px) {#e{width:10px}}", r#"<div class=c id=c style="width:300px"><div id=e></div></div>"#, "cs('e','width')", "1px"),
    (".c{container: c1 / inline-size}#e{width:1px}@container normal (width>1px) {#e{width:10px}}", r#"<div class=c id=c style="width:300px"><div id=e></div></div>"#, "cs('e','width')", "1px"),
    (".c{container: c1 / inline-size}#e{width:1px}@container inherit (width>1px) {#e{width:10px}}", r#"<div class=c id=c style="width:300px"><div id=e></div></div>"#, "cs('e','width')", "1px"),
    (".c{container: c1 / inline-size}#e{width:1px}@container default (width>1px) {#e{width:10px}}", r#"<div class=c id=c style="width:300px"><div id=e></div></div>"#, "cs('e','width')", "1px"),
    (".c{container: c1 / inline-size}#e{width:1px}@container c1(width>1px) {#e{width:10px}}", r#"<div class=c id=c style="width:300px"><div id=e></div></div>"#, "cs('e','width')", "1px"),
    ("#a{--x:1}#e{width:1px}@container (width > 250px) {#e{width:10px}}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "1px"),
    ("#a{--x:1}#e{width:1px}@container (width < 250px) {#e{width:10px}}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "10px"),
    ("#a{--x:1}#e{width:1px}@container (height > 100px) {#e{width:10px}}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "10px"),
    ("#a{--x:1}#e{width:1px}@container (width > 250px) and (height > 100px) {#e{width:10px}}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "10px"),
    ("#a{--x:1}#e{width:1px}@container a (width > 250px) {#e{width:10px}}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "10px"),
    ("#a{--x:1}#e{width:1px}@container b (width > 250px) {#e{width:10px}}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "1px"),
    ("#a{--x:1}#e{width:1px}@container b (height > 0px) {#e{width:10px}}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "1px"),
    ("#a{--x:1}#e{width:1px}@container c (width > 0px) {#e{width:10px}}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "1px"),
    ("#a{--x:1}#e{width:1px}@container c not (width > 0px) {#e{width:10px}}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "1px"),
    ("#a{--x:1}#e{width:1px}@container (width>250px) and style(--x:1) {#e{width:10px}}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "1px"),
    ("#e{width:10cqw}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "20px"),
    ("#e{width:10cqw;writing-mode:vertical-rl}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "20px"),
    ("#b{writing-mode:vertical-rl;height:150px}#e{width:10cqw}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "30px"),
    ("#e{width:10cqw}", "<div id=e></div>", "cs('e','width')+' '+innerWidth+' '+innerHeight", "80px 800 600"),
    ("#a{width:10cqw}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('a','width')", "300px"),
    ("#e{width:10cqh}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "20px"),
    ("#e{width:10cqh;writing-mode:vertical-rl}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "20px"),
    ("#b{writing-mode:vertical-rl;height:150px}#e{width:10cqh}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "15px"),
    ("#e{width:10cqh}", "<div id=e></div>", "cs('e','width')+' '+innerWidth+' '+innerHeight", "60px 800 600"),
    ("#a{width:10cqh}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('a','width')", "300px"),
    ("#e{width:10cqi}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "20px"),
    ("#e{width:10cqi;writing-mode:vertical-rl}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "20px"),
    ("#b{writing-mode:vertical-rl;height:150px}#e{width:10cqi}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "15px"),
    ("#e{width:10cqi}", "<div id=e></div>", "cs('e','width')+' '+innerWidth+' '+innerHeight", "80px 800 600"),
    ("#a{width:10cqi}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('a','width')", "300px"),
    ("#e{width:10cqb}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "20px"),
    ("#e{width:10cqb;writing-mode:vertical-rl}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "20px"),
    ("#b{writing-mode:vertical-rl;height:150px}#e{width:10cqb}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "30px"),
    ("#e{width:10cqb}", "<div id=e></div>", "cs('e','width')+' '+innerWidth+' '+innerHeight", "60px 800 600"),
    ("#a{width:10cqb}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('a','width')", "300px"),
    ("#e{width:10cqmin}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "20px"),
    ("#e{width:10cqmin;writing-mode:vertical-rl}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "20px"),
    ("#b{writing-mode:vertical-rl;height:150px}#e{width:10cqmin}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "15px"),
    ("#e{width:10cqmin}", "<div id=e></div>", "cs('e','width')+' '+innerWidth+' '+innerHeight", "60px 800 600"),
    ("#a{width:10cqmin}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('a','width')", "300px"),
    ("#e{width:10cqmax}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "20px"),
    ("#e{width:10cqmax;writing-mode:vertical-rl}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "20px"),
    ("#b{writing-mode:vertical-rl;height:150px}#e{width:10cqmax}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "30px"),
    ("#e{width:10cqmax}", "<div id=e></div>", "cs('e','width')+' '+innerWidth+' '+innerHeight", "80px 800 600"),
    ("#a{width:10cqmax}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('a','width')", "300px"),
    ("#e{width:calc(1cqw + 1px)}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "3px"),
    ("#e{width:calc(1cqw + 1px);writing-mode:vertical-rl}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "3px"),
    ("#b{writing-mode:vertical-rl;height:150px}#e{width:calc(1cqw + 1px)}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('e','width')", "4px"),
    ("#e{width:calc(1cqw + 1px)}", "<div id=e></div>", "cs('e','width')+' '+innerWidth+' '+innerHeight", "9px 800 600"),
    ("#a{width:calc(1cqw + 1px)}", r#"<div id=a style="width:300px;container:a/size;height:200px"><div id=b style="width:200px;container:b/inline-size"><div id=c style="width:100px;container-name:c"><div id=e></div></div></div></div>"#, "cs('a','width')", "300px"),
    ("#a{container-type:size;width:300px;height:210px}#e{width:10cqi;writing-mode:vertical-rl;height:10cqb}", "<div id=a><div id=e></div></div>", "cs('e','width')+cs('e','height')", "21px30px"),
    (r#"#a{container-type:inline-size;width:300px;color:red}@container (width>200px){#a{color:lime}#a::before{content:"x";color:lime;width:10cqw;display:block}}"#, "<div id=a>t</div>", "cs('a','color')+cs('a','color','::before')+cs('a','width','::before')", "rgb(255, 0, 0)rgb(0, 255, 0)30px"),
    ("#a{container-type:size;display:inline-block}@container (width >= 0px){#e{color:lime}}", r#"<div id=a><span id=e>abc</span><div style="width:50px;height:30px"></div></div>"#, "R('a')+' '+cs('e','color')+' '+cs('a','container-type')", "0,0,0,0 rgb(0, 255, 0) size"),
    ("#a{container-type:size;display:flex}@container (width >= 0px){#e{color:lime}}", r#"<div id=a><span id=e>abc</span><div style="width:50px;height:30px"></div></div>"#, "R('a')+' '+cs('e','color')+' '+cs('a','container-type')", "0,0,400,0 rgb(0, 255, 0) size"),
    ("#a{container-type:size;display:inline-flex}@container (width >= 0px){#e{color:lime}}", r#"<div id=a><span id=e>abc</span><div style="width:50px;height:30px"></div></div>"#, "R('a')+' '+cs('e','color')+' '+cs('a','container-type')", "0,0,0,0 rgb(0, 255, 0) size"),
    ("#a{container-type:size;display:grid}@container (width >= 0px){#e{color:lime}}", r#"<div id=a><span id=e>abc</span><div style="width:50px;height:30px"></div></div>"#, "R('a')+' '+cs('e','color')+' '+cs('a','container-type')", "0,0,400,0 rgb(0, 255, 0) size"),
    ("#a{container-type:size;display:table}@container (width >= 0px){#e{color:lime}}", r#"<div id=a><span id=e>abc</span><div style="width:50px;height:30px"></div></div>"#, "R('a')+' '+cs('e','color')+' '+cs('a','container-type')", "0,0,50,50 rgb(0, 0, 0) size"),
    ("#a{container-type:size;display:table-cell}@container (width >= 0px){#e{color:lime}}", r#"<div id=a><span id=e>abc</span><div style="width:50px;height:30px"></div></div>"#, "R('a')+' '+cs('e','color')+' '+cs('a','container-type')", "0,0,50,50 rgb(0, 0, 0) size"),
    ("#a{container-type:size;display:table-row}@container (width >= 0px){#e{color:lime}}", r#"<div id=a><span id=e>abc</span><div style="width:50px;height:30px"></div></div>"#, "R('a')+' '+cs('e','color')+' '+cs('a','container-type')", "0,0,50,50 rgb(0, 0, 0) size"),
    ("#a{container-type:size;display:block;float:left}@container (width >= 0px){#e{color:lime}}", r#"<div id=a><span id=e>abc</span><div style="width:50px;height:30px"></div></div>"#, "R('a')+' '+cs('e','color')+' '+cs('a','container-type')", "0,0,0,0 rgb(0, 255, 0) size"),
    ("#a{container-type:size;display:block;position:absolute}@container (width >= 0px){#e{color:lime}}", r#"<div id=a><span id=e>abc</span><div style="width:50px;height:30px"></div></div>"#, "R('a')+' '+cs('e','color')+' '+cs('a','container-type')", "0,0,0,0 rgb(0, 255, 0) size"),
    ("#a{container-type:size;display:flow-root}@container (width >= 0px){#e{color:lime}}", r#"<div id=a><span id=e>abc</span><div style="width:50px;height:30px"></div></div>"#, "R('a')+' '+cs('e','color')+' '+cs('a','container-type')", "0,0,400,0 rgb(0, 255, 0) size"),
    ("#a{container-type:size;display:list-item}@container (width >= 0px){#e{color:lime}}", r#"<div id=a><span id=e>abc</span><div style="width:50px;height:30px"></div></div>"#, "R('a')+' '+cs('e','color')+' '+cs('a','container-type')", "0,0,400,0 rgb(0, 255, 0) size"),
    ("#a{container-type:size;display:inline-table}@container (width >= 0px){#e{color:lime}}", r#"<div id=a><span id=e>abc</span><div style="width:50px;height:30px"></div></div>"#, "R('a')+' '+cs('e','color')+' '+cs('a','container-type')", "0,0,50,50 rgb(0, 0, 0) size"),
    ("#a{container-type:inline-size;display:inline-block}@container (width >= 0px){#e{color:lime}}", r#"<div id=a><span id=e>abc</span><div style="width:50px;height:30px"></div></div>"#, "R('a')+' '+cs('e','color')", "0,0,0,50 rgb(0, 255, 0)"),
    ("#a{container-type:inline-size;display:flex}@container (width >= 0px){#e{color:lime}}", r#"<div id=a><span id=e>abc</span><div style="width:50px;height:30px"></div></div>"#, "R('a')+' '+cs('e','color')", "0,0,400,30 rgb(0, 255, 0)"),
    ("#a{container-type:inline-size;display:inline-flex}@container (width >= 0px){#e{color:lime}}", r#"<div id=a><span id=e>abc</span><div style="width:50px;height:30px"></div></div>"#, "R('a')+' '+cs('e','color')", "0,0,0,30 rgb(0, 255, 0)"),
    ("#a{container-type:inline-size;display:grid}@container (width >= 0px){#e{color:lime}}", r#"<div id=a><span id=e>abc</span><div style="width:50px;height:30px"></div></div>"#, "R('a')+' '+cs('e','color')", "0,0,400,50 rgb(0, 255, 0)"),
    ("#a{container-type:inline-size;display:table}@container (width >= 0px){#e{color:lime}}", r#"<div id=a><span id=e>abc</span><div style="width:50px;height:30px"></div></div>"#, "R('a')+' '+cs('e','color')", "0,0,50,50 rgb(0, 0, 0)"),
    ("#a{container-type:inline-size;display:table-cell}@container (width >= 0px){#e{color:lime}}", r#"<div id=a><span id=e>abc</span><div style="width:50px;height:30px"></div></div>"#, "R('a')+' '+cs('e','color')", "0,0,50,50 rgb(0, 0, 0)"),
    ("#a{container-type:inline-size;display:block;float:left}@container (width >= 0px){#e{color:lime}}", r#"<div id=a><span id=e>abc</span><div style="width:50px;height:30px"></div></div>"#, "R('a')+' '+cs('e','color')", "0,0,0,50 rgb(0, 255, 0)"),
    ("#a{container-type:inline-size;display:block;position:absolute}@container (width >= 0px){#e{color:lime}}", r#"<div id=a><span id=e>abc</span><div style="width:50px;height:30px"></div></div>"#, "R('a')+' '+cs('e','color')", "0,0,0,50 rgb(0, 255, 0)"),
    ("#a{container-type:inline-size;display:flow-root}@container (width >= 0px){#e{color:lime}}", r#"<div id=a><span id=e>abc</span><div style="width:50px;height:30px"></div></div>"#, "R('a')+' '+cs('e','color')", "0,0,400,50 rgb(0, 255, 0)"),
    ("#a{container-type:size;display:inline-grid;grid-template-columns:20px 1fr auto;grid-template-rows:30px auto;gap:5px}", r#"<div id=a><div style="width:50px;height:50px"></div><div id=e style="width:50px;height:50px"></div><div style="width:50px;height:50px"></div><div id=f>x</div></div>"#, "R('a')+' '+R('e')+' '+R('f')", "0,0,30,35 25,0,50,50 0,35,20,20"),
    ("#a{container-type:inline-size;display:inline-grid;grid-template-columns:20px 1fr auto;gap:5px}", r#"<div id=a><div style="width:50px;height:50px"></div><div id=e style="width:50px;height:50px"></div></div>"#, "R('a')+' '+R('e')", "0,0,30,50 25,0,50,50"),
    ("#a{container-type:size;display:flex;min-height:15px}", r#"<div id=a><div id=e style="width:50px;height:50%">x</div></div>"#, "R('a')+' '+R('e')", "0,0,400,15 0,0,50,20"),
    ("#a{container-type:size;display:flex;flex-direction:column;min-height:100px}", r#"<div id=a><div id=e style="flex:1">x</div></div>"#, "R('a')+' '+R('e')", "0,0,400,100 0,0,400,100"),
    ("#a{container-type:size;display:grid;min-height:100px}", "<div id=a><div id=e>x</div></div>", "R('a')+' '+R('e')", "0,0,400,100 0,0,400,100"),
    ("#a{container-type:size;min-height:100px}", r#"<div id=a><div id=e style="height:50%">x</div></div>"#, "R('a')+' '+R('e')", "0,0,400,100 0,0,400,20"),
    ("#a{container-type:size;aspect-ratio:4/1;width:200px}", r#"<div id=a><div id=e style="height:50%">x</div></div>"#, "R('a')+' '+R('e')", "0,0,200,50 0,0,200,25"),
    ("#a{container-type:size;column-count:2;column-gap:10px;display:inline-block}", "<div id=a>abc def</div>", "R('a')", "0,0,10,0"),
    ("#f{display:flex}#a{container-type:inline-size}", "<div id=f><div id=a>abc</div><div id=e>abc</div></div>", "R('a')+' '+R('e')", "0,0,0,20 0,0,24,20"),
    ("#f{display:flex}#a{container-type:inline-size;flex:1}", r#"<div id=f><div id=a>abc</div><div id=e style="width:30px">abc</div></div>"#, "R('a')+' '+R('e')", "0,0,370,20 370,0,30,20"),
    ("#f{display:flex}#a{container-type:size;flex:1}", r#"<div id=f><div id=a>abc</div><div id=e style="width:30px;height:44px">abc</div></div>"#, "R('a')+' '+R('e')", "0,0,370,44 370,0,30,44"),
    ("#f{display:grid;grid-template-columns:auto 1fr}#a{container-type:inline-size}", "<div id=f><div id=a>abc</div><div id=e>abc</div></div>", "R('a')+' '+R('e')", "0,0,0,20 0,0,400,20"),
    ("#a{container-type:inline-size;writing-mode:vertical-rl;width:50px}", r#"<div id=a><div id=e style="width:20px;height:50px">x</div></div>"#, "R('a')+' '+R('e')", "0,0,50,0 30,0,20,50"),
    ("#a{container-type:inline-size;writing-mode:vertical-rl}", r#"<div id=a><div id=e style="width:20px;height:50px">x</div></div>"#, "R('a')+' '+R('e')", "0,0,20,0 0,0,20,50"),
    ("#a{container-type:inline-size;margin:7px 0;border:0}#e{margin:9px 0}", "<div id=a><div id=e>x</div></div>", "R('a')+' '+R('e')", "0,0,400,38 0,9,400,20"),
    ("#a{container-type:inline-size}", r#"<div id=a><div style="float:left;width:5px;height:40px"></div></div>"#, "R('a')", "0,0,400,40"),
    ("#a{container-type:inline-size}", r#"<div style="float:left;width:5px;height:40px"></div><div id=a>x</div>"#, "R('a')", "5,0,395,20"),
    ("#a{container-type:inline-size}#e{position:relative;z-index:5}#f{position:relative;z-index:1}", r#"<div id=a style="height:10px"><div id=e style="height:10px"></div></div><div id=f style="height:10px;margin-top:-10px"></div>"#, "(()=>{const r=$('f').getBoundingClientRect();return document.elementFromPoint(r.x+2,r.y+2).id})()", "e"),
    ("#w{counter-reset:n 1}#a{container-type:inline-size}#e{counter-increment:n 100}#f{display:inline-block}#f::before{content:counter(n)}#h{display:inline-block}#h::before{content:counter(n)}", "<div id=a><div id=e></div><span id=h></span></div><span id=f></span>", "$('f').offsetWidth+' '+$('h').offsetWidth", "8 24"),
    (r#"#a{container-type:inline-size}span{display:inline-block}#e::before{content:open-quote}#f::before,#g::before{content:open-quote}#w{quotes:"a" "b" "cccccc" "d"}"#, "<div id=a><span id=e></span></div><span id=f></span><span id=g></span>", "$('e').offsetWidth+' '+$('f').offsetWidth+' '+$('g').offsetWidth", "8 8 48"),
    ("", r#"<div id=a style="container:a"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container','a')", "a ; a ; normal ; container: a; ; true"),
    ("", r#"<div id=a style="container:a / size"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container','a / size')", "a / size ; a ; size ; container: a / size; ; true"),
    ("", r#"<div id=a style="container:a b / inline-size"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container','a b / inline-size')", "a b / inline-size ; a b ; inline-size ; container: a b / inline-size; ; true"),
    ("", r#"<div id=a style="container:none / size"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container','none / size')", "none / size ; none ; size ; container: none / size; ; true"),
    ("", r#"<div id=a style="container:size"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container','size')", "size ; size ; normal ; container: size; ; true"),
    ("", r#"<div id=a style="container:normal"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container','normal')", "normal ; normal ; normal ; container: normal; ; true"),
    ("", r#"<div id=a style="container:a / normal"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container','a / normal')", "a ; a ; normal ; container: a; ; true"),
    ("", r#"<div id=a style="container:a / size foo"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container','a / size foo')", "none ; none ; normal ;  ; false"),
    ("", r#"<div id=a style="container-type:block-size"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container-type','block-size')", "none ; none ; normal ;  ; false"),
    ("", r#"<div id=a style="container-type:inline-size"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container-type','inline-size')", "none / inline-size ; none ; inline-size ; container-type: inline-size; ; true"),
    ("", r#"<div id=a style="container-name:a b"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container-name','a b')", "a b ; a b ; normal ; container-name: a b; ; true"),
    ("", r#"<div id=a style="container-name:a a"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container-name','a a')", "a a ; a a ; normal ; container-name: a a; ; true"),
    ("", r#"<div id=a style="container-name:none a"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container-name','none a')", "none ; none ; normal ;  ; false"),
    ("", r#"<div id=a style="container-name:and"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container-name','and')", "none ; none ; normal ;  ; false"),
    ("", r#"<div id=a style="container-name:not"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container-name','not')", "none ; none ; normal ;  ; false"),
    ("", r#"<div id=a style="container-name:or"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container-name','or')", "none ; none ; normal ;  ; false"),
    ("", r#"<div id=a style="container-name:"x""></div>"#, r#"cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container-name','"x"')"#, "none ; none ; normal ;  ; false"),
    ("", r#"<div id=a style="container-name:inherit"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container-name','inherit')", "none ; none ; normal ; container-name: inherit; ; true"),
    ("", r#"<div id=a style="container-name:auto"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container-name','auto')", "auto ; auto ; normal ; container-name: auto; ; true"),
    ("", r#"<div id=a style="container-name:default"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container-name','default')", "none ; none ; normal ;  ; false"),
    ("", r#"<div id=a style="container-name:normal"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container-name','normal')", "normal ; normal ; normal ; container-name: normal; ; true"),
    ("", r#"<div id=a style="container:/ size"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container','/ size')", "none ; none ; normal ;  ; false"),
    ("", r#"<div id=a style="container:a/size"></div>"#, "cs('a','container')+' ; '+cs('a','container-name')+' ; '+cs('a','container-type')+' ; '+$('a').style.cssText+' ; '+CSS.supports('container','a/size')", "a / size ; a ; size ; container: a / size; ; true"),
    (r#"@property --x{syntax:"<length>";inherits:true;initial-value:0px}#a{--x:16px}#e{width:1px}@container style(--x: 1em){#e{width:10px}}"#, "<div id=a><div id=b><div id=e></div></div></div>", "cs('e','width')", "10px"),
    (r#"@property --x{syntax:"<length>";inherits:true;initial-value:0px}#e{width:1px}@container style(--x: 0px){#e{width:10px}}"#, "<div id=a><div id=b><div id=e></div></div></div>", "cs('e','width')", "10px"),
    (r#"@property --x{syntax:"<length>";inherits:true;initial-value:0px}#e{width:1px}@container style(--x){#e{width:10px}}"#, "<div id=a><div id=b><div id=e></div></div></div>", "cs('e','width')", "1px"),
    (r#"@property --x{syntax:"<length>";inherits:false;initial-value:0px}#a{--x:4px;container-name:a}#e{width:1px}@container a style(--x:4px){#e{width:10px}}"#, "<div id=a><div id=b><div id=e></div></div></div>", "cs('e','width')", "10px"),
    ("@media all{@container (width>1px){@layer x{#e{width:10px}}}}", r#"<div style="container-type:inline-size"><div id=e></div></div>"#, "cs('e','width')", "10px"),
    (r#"@container (width>1px){@keyframes k{from{width:10px}to{width:10px}}@property --q{syntax:"<length>";inherits:false;initial-value:3px}}#e{animation:k 1s}"#, "<div id=e></div>", "cs('e','width')+cs('e','--q')", "10px3px"),
    ("#c{container-type:inline-size}@container (width>1px){@container (width>500px){#e{width:10px}}}", "<div id=c><div id=e></div></div>", "cs('e','width')", "400px"),
    ("#c{container:c/inline-size}#d{container:d/inline-size;width:50px}@container c (width>100px){@container d (width<100px){#e{width:10px}}}", "<div id=c><div id=d><div id=e></div></div></div>", "cs('e','width')", "10px"),
];

const SHADOW: &[(&str, &str, &str, &str, &str)] = &[
    ("#h{container:h/inline-size}", "<style>@container (width>250px){#e{width:10px}}</style><div id=e></div>", "", "cs(r.getElementById('e'),'width')", "10px"),
    ("#h{container:h/inline-size}", "<style>@container h (width>250px){#e{width:10px}}</style><div id=e></div>", "", "cs(r.getElementById('e'),'width')", "10px"),
    ("", "<style>:host{container:h/inline-size}@container h (width>250px){#e{width:10px}}</style><div id=e></div>", "", "cs(r.getElementById('e'),'width')", "10px"),
    ("#w{container:w/inline-size}", "<style>@container (width>350px){:host{height:10px}}</style>", "", "cs('h','height')", "10px"),
    ("", "<style>:host{container-type:inline-size}@container (width>250px){:host{height:10px}}</style>", "", "cs('h','height')", "0px"),
    ("@container (width<150px){#l{height:10px}}", "<style>#i{container-type:inline-size;width:100px}</style><div id=i><slot></slot></div>", "<div id=l></div>", "cs('l','height')", "10px"),
    ("@container i (width<150px){#l{height:10px}}", "<style>#i{container:i/inline-size;width:100px}</style><div id=i><slot></slot></div>", "<div id=l></div>", "cs('l','height')", "10px"),
    ("", "<style>#i{container-type:inline-size;width:100px}@container (width<150px){::slotted(#l){height:10px}}</style><div id=i><slot></slot></div>", "<div id=l></div>", "cs('l','height')", "10px"),
    ("", "<style>#i{container:i/inline-size;width:100px}@container i (width<150px){::slotted(#l){height:10px}}</style><div id=i><slot></slot></div>", "<div id=l></div>", "cs('l','height')", "10px"),
    ("#w{container-type:inline-size}@container (width<150px){#h::part(p){height:10px}}", "<style>#i{container-type:inline-size;width:100px}</style><div id=i><div id=e part=p></div></div>", "", "cs(r.getElementById('e'),'height')", "10px"),
    ("#w{container:w/inline-size}@container w (width>150px){#h::part(p){height:10px}}", "<style>#i{container-type:inline-size;width:100px}</style><div id=i><div id=e part=p></div></div>", "", "cs(r.getElementById('e'),'height')", "10px"),
    ("@container i (width<150px){#h::part(p){height:10px}}", "<style>#i{container:i/inline-size;width:100px}</style><div id=i><div id=e part=p></div></div>", "", "cs(r.getElementById('e'),'height')", "10px"),
    ("", "<style>#i{container-type:inline-size;width:100px}</style><div id=i><slot></slot></div>", r#"<div id=l style="width:10cqw"></div>"#, "cs('l','width')", "10px"),
    ("@container style(--x:1){#l{height:10px}}", "<style>#i{--x:1}</style><div id=i><slot></slot></div>", "<div id=l></div>", "cs('l','height')", "10px"),
    ("@container style(--x:1){#l{height:10px}}", "<style>slot{--x:1}</style><div id=i><slot></slot></div>", "<div id=l></div>", "cs('l','height')", "10px"),
];
#[test]
fn a_condition_reads_the_size_of_the_container() {
    let html = "<div class=c id=c style=\"width:300px\"><div id=e></div></div>";
    let rows = CONDITIONS.iter().map(|(query, matches)| {
        let css = format!(".c{{container-type:inline-size}}#e{{width:1px}}@container {query} {{#e{{width:10px}}}}");
        let want = if *matches { "10px" } else { "1px" };
        (format!("t({}, {}, \"cs('e','width')\")", quote(&css), quote(html)), want.to_string())
    });
    check(&mut page(), rows);
}

#[test]
fn a_style_query_reads_the_custom_properties_of_the_container() {
    let html = "<div id=a><div id=b><div id=e></div></div></div>";
    let rows = STYLES.iter().map(|(css, query, matches)| {
        let css = format!("{css}#e{{width:1px}}@container {query}{{#e{{width:10px}}}}");
        let want = if *matches { "10px" } else { "1px" };
        (format!("t({}, {}, \"cs('e','width')\")", quote(&css), quote(html)), want.to_string())
    });
    check(&mut page(), rows);
}

/// An element in an element with `display: none` has no style slot: the page makes its style for a script, with the
/// style queries of the elements around it, also of the elements without a slot. The cases of the last column have the
/// results of Chrome.
#[test]
fn a_style_query_in_an_element_without_a_box() {
    let css = "#a{--k:3}#e{width:1px}@container style(--k: 3){#e{width:10px}}@container style(--j: 2){#e{height:5px}}";
    let rows = [
        ("<div id=a style=display:none><div id=b><div id=e></div></div></div>", "cs('e','width') + cs('e','height')", "10pxauto"),
        ("<div id=a><div id=b style=display:none><div id=e></div></div></div>", "cs('e','width') + cs('e','height')", "10pxauto"),
        ("<div id=a style=display:none><div id=b style=--j:2><div id=e></div></div></div>", "cs('e','width') + cs('e','height')", "10px5px"),
        ("<div id=a style=display:none><div id=b style=--k:4><div id=e></div></div></div>", "cs('e','width')", "1px"),
    ];
    let rows = rows.iter().map(|(html, js, want)| (format!("t({}, {}, {})", quote(css), quote(html), quote(js)), want.to_string()));
    check(&mut page(), rows);
}

#[test]
fn the_container_the_units_and_the_containment_are_as_in_chrome() {
    let rows = CASES.iter().map(|(css, html, js, want)| (format!("t({}, {}, {})", quote(css), quote(html), quote(js)), want.to_string()));
    check(&mut page(), rows);
}

#[test]
fn a_container_is_in_the_flat_tree() {
    let rows = SHADOW.iter().map(|(outer, inner, light, js, want)| {
        (format!("sh({}, {}, {}, {})", quote(outer), quote(inner), quote(light), quote(js)), want.to_string())
    });
    check(&mut page(), rows);
}

/// The width of the body is 400px.
const LIVE: &str = "<!DOCTYPE html><style>body{margin:0}#c{container-type:inline-size;width:300px}#e{height:5px;background:red}
    @container (width > 200px) { #e { height: 10px } }
    @container (width > 250px) { #e { background: lime } }</style>
    <div id=c><div><div id=e></div></div></div><div id=after style='height:1px'></div>
    <script>const c = document.getElementById('c'), e = document.getElementById('e'); const log = [];
    const look = () => getComputedStyle(e).height + ' ' + getComputedStyle(e).backgroundColor;
    for (const type of ['transitionrun', 'transitionend', 'transitioncancel', 'animationstart', 'animationcancel']) document.addEventListener(type, (x) => log.push(x.type + ' ' + (x.propertyName || x.animationName)));
    </script>";

#[test]
fn a_change_of_the_size_gives_the_content_new_styles() {
    let mut h = harness(LIVE);
    assert_eq!((h.rect("e").height, h.rect("after").y), (10.0, 10.0));
    for (width, want) in [
        ("260px", "10px rgb(0, 255, 0)"),
        ("210px", "10px rgb(255, 0, 0)"),
        ("100px", "5px rgb(255, 0, 0)"),
        ("60vw", "10px rgb(255, 0, 0)"),
        ("300px", "10px rgb(0, 255, 0)"),
    ] {
        assert_eq!(eval(&mut h, &format!("c.style.width = '{width}'; look()")), want, "{width}");
        h.settle();
        h.page.check_incremental().unwrap_or_else(|e| panic!("{width}: {e}"));
    }
    // The size of the viewport changes the size of the container.
    eval(&mut h, "c.style.width = '60vw'");
    h.settle();
    assert_eq!(h.rect("e").height, 10.0);
    h.page.set_viewport(Viewport { width: 320.0, height: 300.0, device_pixel_ratio: 1.0 });
    h.settle();
    assert_eq!((h.rect("e").height, h.rect("after").y), (5.0, 5.0));
    h.page.check_incremental().unwrap();
    // The element is in a container, and then it is not.
    assert_eq!(eval(&mut h, "c.style.width = '300px'; look()"), "10px rgb(0, 255, 0)");
    assert_eq!(eval(&mut h, "c.style.containerType = 'normal'; look()"), "5px rgb(255, 0, 0)");
    assert_eq!(eval(&mut h, "c.style.containerType = ''; look()"), "10px rgb(0, 255, 0)");
    h.page.check_incremental().unwrap();
    assert_eq!(eval(&mut h, "c.style.display = 'contents'; look()"), "5px rgb(255, 0, 0)");
    h.page.check_incremental().unwrap();
}

#[test]
fn a_change_of_a_custom_property_gives_the_content_new_styles() {
    let mut h = harness(
        "<!DOCTYPE html><style>#e{height:5px}@container style(--wide: 1){#e{height:10px}}</style><div id=c><div id=p><div id=e></div></div></div>
         <script>const c = document.getElementById('c'); const look = () => getComputedStyle(document.getElementById('e')).height</script>",
    );
    assert_eq!(eval(&mut h, "look()"), "5px");
    // The property is inherited: the parent of the element has it too.
    assert_eq!(eval(&mut h, "c.style.setProperty('--wide', '1'); look()"), "10px");
    h.page.check_incremental().unwrap();
    assert_eq!(eval(&mut h, "c.style.setProperty('--wide', '2'); look()"), "5px");
    h.page.check_incremental().unwrap();
}

#[test]
fn the_first_layout_starts_no_transition() {
    let style = "<style>#e{transition:height 1s,background-color 1s;animation:none}@keyframes k{from{opacity:0}to{opacity:1}}\
        #f{animation:k 1s}@container (width > 200px){#f{animation:none}}</style>";
    let mut h = harness(&LIVE.replace("<div id=c>", &format!("{style}<div id=c><div id=f></div>")));
    assert_eq!(eval(&mut h, "look() + ' ' + getComputedStyle(document.getElementById('f')).opacity"), "10px rgb(0, 255, 0) 1");
    h.settle();
    assert_eq!(eval(&mut h, "log.join()"), "");
    // A later change of the size starts the transitions one time.
    assert_eq!(eval(&mut h, "c.style.width = '100px'; look()"), "10px rgb(0, 255, 0)");
    h.settle();
    h.clock.advance(500.0);
    h.settle();
    assert_eq!(eval(&mut h, "getComputedStyle(e).height != '10px' && getComputedStyle(e).height != '5px'"), "true");
    h.clock.advance(600.0);
    h.settle();
    assert_eq!(eval(&mut h, "look() + ' ' + log.join()"), "5px rgb(255, 0, 0) animationstart k,transitionrun height,transitionrun background-color,transitionend height,transitionend background-color");
}

/// `n` containers, one in the other. Each is 1px narrower than the container around it, because of a rule that its query applies.
fn nested(n: usize, rules: &str) -> String {
    let mut html = format!("<!DOCTYPE html><style>body{{margin:0}}div{{container-type:inline-size}}{rules}</style>");
    html.push_str(&"<div>".repeat(n));
    html.push_str("<p id=e style='margin:0;height:1px'>");
    html
}

#[test]
fn a_chain_of_containers_is_complete_after_one_update() {
    // Each container needs the size of the container around it: a pass finds one level.
    let mut h = harness(&nested(12, "@container (width >= 0px){div{margin-left:1px}}"));
    assert_eq!(h.rect("e").x, 11.0);
    h.page.check_incremental().unwrap();
}

/// The number of boxes that the layout makes for a page, and the number of nodes that it reads.
fn work_of(html: &str) -> (u64, u64) {
    let before = (boxes(), nodes());
    let h = harness(html);
    drop(h);
    (boxes() - before.0, nodes() - before.1)
}

#[test]
fn nested_containers_have_a_limit_of_work() {
    for rules in [
        "@container (width >= 0px){div{margin-left:1px}}",
        "@container (width > 10px){div{width:calc(100cqw - 1px)}}@container missing (width > 10px){div{width:1px}}",
        "div{container-type:size;display:inline-flex;min-height:50cqi}@container (aspect-ratio < 2){div{display:inline-grid}}",
    ] {
        let (small, large) = (work_of(&nested(30, rules)), work_of(&nested(60, rules)));
        // A pass finds one level, and it is linear. Thus the work of all updates is at most quadratic.
        assert!(large.0 < small.0 * 5, "{rules}: boxes {small:?} {large:?}");
        assert!(large.1 < small.1 * 5, "{rules}: nodes {small:?} {large:?}");
    }
}

#[test]
fn a_page_without_a_container_has_no_more_work() {
    let html = |css: &str| format!("<!DOCTYPE html><style>{css}</style>{}", "<div><p>text</p></div>".repeat(50));
    let plain = work_of(&html(""));
    assert_eq!(work_of(&html("@container (width > 1px) { p { color: red } }")).0, plain.0, "a rule without a container");
    // A query that changes only the paint needs no second layout, and no query needs no second pass.
    assert_eq!(work_of(&html("div { container-name: a }")), work_of(&html("div { quotes: none }")), "a name");
    let contained = work_of(&html("div { container-type: inline-size }")).0;
    let painted = work_of(&html("div { container-type: inline-size } @container (width > 1px) { p { color: red } }")).0;
    assert_eq!(painted, contained, "a query for the paint");
}

#[test]
fn a_layout_with_the_same_sizes_gives_no_new_styles() {
    // The work of a change of the layout outside of the containers: with a query, and without a query.
    let work = |css: &str| {
        let rows = "<div class=c><p>text</p></div>".repeat(100);
        let mut h = harness(&format!("<!DOCTYPE html><style>.c{{container-type:inline-size}}{css}</style>{rows}<div id=e></div>"));
        let before = (boxes(), nodes());
        eval(&mut h, "document.getElementById('e').style.height = '7px'");
        h.settle();
        (boxes() - before.0, nodes() - before.1)
    };
    let (query, plain) = (work("@container (width > 1px){p{height:10px}}"), work("p{height:10px}"));
    assert_eq!(query.0, plain.0);
    assert!(query.1 <= plain.1 + 1000, "{query:?} {plain:?}");
}

#[test]
fn the_properties_are_supported_and_have_a_text() {
    let mut h = harness(LIVE);
    for (text, want) in [
        ("container-type: inline-size", true),
        ("container-type: size", true),
        ("container-type: block-size", false),
        ("container-type: scroll-state", false),
        ("container-name: a b", true),
        ("container-name: none a", false),
        ("container: a / size", true),
        ("width: 10cqmin", true),
    ] {
        assert_eq!(eval(&mut h, &format!("CSS.supports('{}')", text)), want.to_string(), "{text}");
    }
    assert_eq!(eval(&mut h, "const s = getComputedStyle(c); [s.container, s.containerType, s.containerName].join()"), "none / inline-size,inline-size,none");
}
