//! The attack tests of an independent review of the survey of the CSS of Chrome: the limits of the work and of the
//! memory, the interactions of the new properties, and the values that a page can give them.

mod common;

use common::{harness, limit, Harness};
use gloria::find::FindOptions;
use gloria::navigate::PageEvent;
use gloria::host::{FixedText, FontId, FontMetrics, FontQuery, OutlineCommand, ScriptedNetwork, TestEntropy, TextHost};
use gloria::page::{Hosts, Page, Viewport};
use gloria::paint::DisplayItem;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The marks hide the text in each place that shows a text to the user or gives it to another program.
#[test]
fn text_security_shows_no_character() {
    for (css, text) in [
        ("", "secret text of a page"),
        // The first line has text of its own when a property changes the characters.
        (".a::first-line { text-transform: uppercase }", "secret text of a page"),
        (".a::first-line { -webkit-text-security: none }", "secret text of a page"),
        (".a::first-letter { -webkit-text-security: none; float: left }", "secret text of a page"),
        (".a { width: 60px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis }", "secret text of a page"),
        (".a { text-transform: uppercase; width: 20px }", "\u{df}ecr\u{ad}et te\u{ad}xt secret"),
        (".a { text-emphasis: 'q' }", "\u{5d0}\u{5d1} secret"),
    ] {
        let mut h = harness(&format!("<style>body {{ margin: 0 }} .a {{ -webkit-text-security: disc }} {css}</style><div id=a class=a>{text}</div>"));
        js(&mut h, "getSelection().selectAllChildren(a); 0");
        h.page.pump();
        let shown = h.texts().concat();
        assert!(!shown.is_empty() && shown.chars().all(|c| c == '\u{2022}' || c == '\u{2026}' || (c == 'q' && css.contains("'q'"))), "{css}: {shown}");
        assert_eq!(h.page.find("secret", FindOptions::default()).matches, 0, "{css}");
        let copied = h.page.selected_text();
        assert!(copied.chars().all(|c| c == '\u{2022}') && copied.chars().count() == text.chars().count(), "{css}: {copied}");
        assert_eq!(js(&mut h, "a.innerText"), copied, "{css}");
        assert_eq!(h.page.check_incremental(), Ok(()), "{css}");
    }
}

/// A mark has three bytes: a boundary point in the node is in the place of its own mark, also after a space.
#[test]
fn text_security_keeps_the_places_of_the_characters() {
    let mut h = harness("<style>body { margin: 0 } p { margin: 0; -webkit-text-security: disc }</style><p id=a>ab  cd\u{e9}\u{1f600}f</p>");
    let rects = js(&mut h, "const t = a.firstChild, r = new Range(), out = []; for (const [f, e] of [[0, 1], [1, 2], [2, 3], [3, 4], [4, 5], [6, 7], [7, 9], [9, 10]]) { r.setStart(t, f); r.setEnd(t, e); const b = r.getBoundingClientRect(); out.push(b.x + ' ' + b.width); } out.join()");
    assert_eq!(rects, "0 8,8 8,16 8,24 8,32 8,48 8,56 8,64 8");
}

/// The lines of a motion path have many more bytes than its text: they are in the count of the layout limit.
#[test]
fn a_motion_path_counts_its_lines() {
    let mut h = harness("<body></body>");
    h.page.set_layout_limit(32 << 20);
    js(&mut h, "let s = ''; for (let i = 0; i < 300; i++) { let d = 'M0 0'; for (let j = 0; j < 280; j++) d += 'T' + (j % 2 ? 9999 : i) + ' 1'; s += `<p style=\"offset-path: path('${d}'); offset-distance: 30px\">a</p>`; } document.body.innerHTML = s; 0");
    let t = Instant::now();
    h.settle();
    assert!(t.elapsed() < limit(10), "{:?}", t.elapsed());
    assert!(h.page.take_events().iter().any(|e| matches!(e, PageEvent::OutOfMemory { .. })));
    assert!(h.texts().is_empty());
}

#[test]
fn a_motion_path_ends_at_its_last_point() {
    let many: String = (0..400).map(|i| format!("C 0 500 500 0 {i} 100")).collect();
    let mut h = harness(&format!("<body style='margin:0'><p id=a style=\"width:0;height:0;margin:0;offset-path: path('M0 0{many}L 7000 100'); offset-distance: 100%\"></p>"));
    assert_eq!(js(&mut h, "const r = a.getBoundingClientRect(); r.x + ' ' + r.y"), "7000 100");
}

/// No value of a motion path gives a number that is not finite to the paint: the display list is equal to itself.
#[test]
fn a_motion_path_gives_finite_numbers() {
    for style in [
        "offset-path: path('M0 0H50V50Z'); offset-distance: calc(infinity * 1px)",
        "offset-path: path('M0 0H50V50Z'); offset-distance: calc(-infinity * 1%)",
        "offset-path: path('M0 0H1e38V1e38H-1e38Z'); offset-distance: calc(infinity * 1%)",
        "offset-path: path('M1e38 1e38C0 0 -1e38 0 1e38 0z'); zoom: 4",
        "offset-path: path('M3e38 3e38L-3e38 -3e38'); offset-distance: 50%; offset-anchor: calc(infinity * 1px) 0; zoom: 2",
        "offset-path: path('M0 0H9'); offset-rotate: calc(infinity * 1deg)",
    ] {
        let mut h = harness(&format!("<p id=a style=\"{style}\">a<b>b</b></p>"));
        let list = h.page.display_list().clone();
        assert!(list == list.clone(), "{style}: {list:?}");
        let rect = js(&mut h, "const r = a.getBoundingClientRect(); [r.x, r.y, r.width, r.height].every(Number.isFinite)");
        assert_eq!(rect, "true", "{style}");
    }
}

/// A `revert` looks for the declaration before it: the work is not the number of the rules times the number of the
/// properties for each element.
#[test]
fn many_declarations_of_all_take_little_time() {
    let names = "let names = [...getComputedStyle(document.documentElement)].filter((n) => !n.startsWith('-webkit'));";
    for code in [
        "s = `p { ${names.map((n) => n + ': revert').join(';')} }` + 'p { all: revert } '.repeat(60000)",
        "s = `@layer a, b; @layer b { p { ${names.map((n) => n + ': revert-layer').join(';')} } ` + 'p { all: revert-layer } '.repeat(60000) + '}'",
        "s = `p { --r: revert; ${names.map((n) => n + ': var(--r)').join(';')} }` + 'p { all: revert } '.repeat(60000)",
        "for (let i = 0; i < 3000; i++) s += `@layer l${i} { p { all: revert-layer; color: revert-layer } }`",
        "s = 'p { all: initial } '.repeat(60000)",
        "s = 'p { ' + 'all: initial; color: revert;'.repeat(60000) + '}'",
        "s = '@keyframes k { from { left: 0; top: 0; color: red; opacity: 0 } to { left: 10px } } p { animation: k 10s; } ' + 'p { all: initial !important; color: red !important } '.repeat(30000)",
        "s = '@keyframes k { ' ; for (let i = 0; i < 3000; i++) s += (i / 30) + '% { all: ' + (i % 2 ? 'initial' : 'unset') + '; left: 1px }'; s += '} p { animation: k 10s }'",
    ] {
        let mut h = harness("<body><p>a</p><p>b</p><p>c</p></body>");
        js(&mut h, &format!("{names} let s = ''; {code}; const e = document.createElement('style'); e.textContent = s; document.head.append(e); 0"));
        let t = Instant::now();
        h.settle();
        assert!(t.elapsed() < limit(3), "{code}: {:?}", t.elapsed());
        let t = Instant::now();
        for _ in 0..10 {
            h.clock.advance(16.0);
            h.settle();
        }
        assert!(t.elapsed() < limit(1), "{code}: {:?}", t.elapsed());
        assert_eq!(h.texts().len(), 3, "{code}");
    }
}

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

/// Declarations of the survey, with the values at the limits of their ranges.
const DECLARATIONS: &[&str] = &[
    "all: initial", "all: inherit", "all: unset", "all: revert", "all: revert-layer", "all: var(--a)", "all: unset !important", "color: revert-layer", "margin: revert", "color: red !important",
    "offset-path: path('M0 0H100V50')", "offset-path: path('M0 0Z')", "offset-path: path('')", "offset-path: none", "offset-path: path('M1e38 1e38C0 0 -1e38 0 1e38 0z')", "offset-distance: calc(infinity * 1%)",
    "offset-distance: 30%", "offset-distance: calc(NaN * 1px)", "offset-rotate: reverse 30deg", "offset-rotate: calc(infinity * 1deg)", "offset-anchor: 5px 100%", "offset: path('M0 0 10 10') 5px auto / 1px 1px",
    "display: -webkit-box", "display: -webkit-inline-box; -webkit-box-orient: vertical", "-webkit-box-flex: 3", "-webkit-box-flex: calc(infinity)", "-webkit-box-ordinal-group: 0", "-webkit-box-pack: justify; -webkit-box-align: end", "-webkit-box-direction: reverse",
    "display: flex; align-items: last baseline; justify-content: safe center", "display: grid; place-items: legacy right; align-content: unsafe end", "align-self: self-end", "justify-self: left", "place-content: space-evenly right", "display: inline; width: 20px", "display: contents", "display: none", "display: block",
    "box-decoration-break: clone; padding: 3px; border: 2px solid", "box-decoration-break: clone; margin: 0 calc(infinity * 1px)", "box-decoration-break: clone; margin: 0 -50px; padding: 1px", "background-blend-mode: multiply, screen; background: linear-gradient(red, blue), linear-gradient(in hsl longer hue, red 50%, 50%, red), green",
    "background: linear-gradient(in oklch, red calc(infinity * 1%), 0%, blue -1e30px), repeating-radial-gradient(0px 0px, red, blue 0px), conic-gradient(from calc(NaN * 1deg), red, blue 0deg)", "background-position-x: right 10%, 5px", "background: repeating-linear-gradient(in hsl, red 0px, 30%, blue 0px)",
    "-webkit-text-security: disc", "-webkit-text-security: square", "-webkit-text-security: none", "-webkit-text-stroke: 2px red", "-webkit-text-stroke: calc(infinity * 1px) blue", "-webkit-text-stroke-width: 0.1px", "text-transform: uppercase", "white-space: pre", "font-style: oblique 20deg", "font-style: oblique calc(infinity * 1deg)",
    "cx: 30px; cy: calc(10% + 2px); r: 12px", "r: calc(infinity * 1px)", "rx: 5px; ry: auto", "rx: auto; ry: 30%", "x: 5px; y: -3%", "d: path('M0 0H30V30z')", "d: none", "d: path('M0 0')", "width: 50%; height: 12px", "fill: red; stroke: blue; stroke-width: 3px",
    "animation: k 10s linear", "animation: k 1s linear infinite; animation-composition: add", "animation: m 2s steps(3) infinite alternate", "animation: n 3s infinite; animation-composition: accumulate, add", "animation: none", "transition: all 1s linear allow-discrete", "transition: opacity 1s, offset-distance 2s", "opacity: 0.4", "opacity: 1",
    "--a: initial", "--a: revert", "--a: red", "zoom: 2", "zoom: 0.5", "writing-mode: vertical-rl", "direction: rtl", "columns: 3; column-gap: 1px", "position: absolute; inset: 1px auto auto 10%", "position: relative; overflow: hidden", "float: inline-end; clear: inline-start", "transform: rotate(40deg)", "will-change: transform",
    "aspect-ratio: 0 / 0", "aspect-ratio: auto 3 / 0", "aspect-ratio: 2", "font-size: calc(infinity * 1px)", "font-size: calc(NaN * 1px)", "font-size: 12px", "line-height: 0", "outline: auto 3px", "outline-offset: -200px; outline: 1px solid", "border: 0.3px solid; border-radius: 50%", "text-indent: 50%", "word-spacing: 50%; letter-spacing: 10%",
    "color: light-dark(red, light-dark(blue, rgb(from red r g calc(b / 0))))", "color: color-mix(in srgb, red 0%, blue 0%)", "color-scheme: dark", "fill: light-dark(red, blue)", "text-emphasis: dot; line-height: 3", "text-align: justify; text-align-last: justify", "width: 0", "width: 60px", "height: 10px", "container-type: inline-size",
];

const PAGE: &str = "<!DOCTYPE html><style id=st>@layer l, m; @keyframes k { from { offset-distance: 0; left: 1px; opacity: 0; d: path('M0 0H9V9z'); r: 1px; all: unset } 50% { color: red; -webkit-text-stroke-width: 3px } to { offset-distance: 100%; offset-path: path('M0 0H50V90'); margin-left: 40px; r: 40px; aspect-ratio: 3 } }
             @keyframes m { from { background-position: 10px 5%; transform: rotate(9deg); rx: 2px } to { background: linear-gradient(red, blue) 9px 9px; transform: scale(2); all: initial; width: 80px } } @keyframes n { to { margin: 9px; offset-rotate: 90deg; fill: red; opacity: revert; display: none; aspect-ratio: 0 / 1 } }</style>
             <body><div class='n a'>one <span class='n b'>two words <span class='n c'>\u{5d0}\u{5d1} 12</span> of text</span> end</div><p class='n d'>a paragraph with <b class='n a'>bold</b> text</p>
             <svg class='n b' width=90 height=60 viewBox='0 0 30 20'><g class='n c'><rect class='n a' x=1 y=2 width=9 height=9 rx=2 /><circle class='n b' cx=5 cy=5 r=4 /><ellipse class='n d' cx=5 cy=5 rx=4 /><path class='n d' d='M0 0L9 9 3 3z' /><text class='n a' x=3 y=9>text</text></g></svg>
             <div class='n c'><div class='n d'>x</div><div class='n a'>y<br>z</div><input class='n b' value=v><textarea class='n c'>t t</textarea></div></body>";

const SELECTORS: &[&str] = &[".a", ".b", ".c", ".d", "svg *", "span", "p", ".a::before", ".b::first-line", ".c::first-letter", ".d::selection", "*", ":host", "::slotted(*)", "path", "rect"];

/// Random changes of the rules and of the tree with the properties of the survey: the incremental update gives the result of
/// a full one, and no value stops the page.
#[test]
fn random_changes_give_the_result_of_a_full_update() {
    let seeds = std::env::var("CSS_REVIEW_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(30u64);
    let only = std::env::var("CSS_REVIEW_SEED").ok().and_then(|s| s.parse::<u64>().ok());
    for seed in only.map_or(1..seeds + 1, |s| s..s + 1) {
        let mut r = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut h = harness(PAGE);
        js(&mut h, "var all = () => [...document.querySelectorAll('.n')], node = (i) => { const l = all(); return l[i % l.length] || document.body; }, sheet = () => document.getElementById('st').sheet; 0");
        let mut log: Vec<String> = Vec::new();
        for _ in 0..40 {
            let (a, b) = (r.below(64), r.below(64));
            let (class, selector) = (r.of(&["a", "b", "c", "d"]), r.of(SELECTORS));
            // The full update of `check_incremental` forgets the sizes of the containers, and that can end a transition.
            let containers = seed % 2 == 1;
            let mut declarations: Vec<&str> = (0..1 + r.below(4)).map(|_| r.of(DECLARATIONS)).collect();
            declarations.retain(|d| !containers || !d.starts_with("transition"));
            let rule = format!("{selector} {{ {} }}", declarations.join("; "));
            let rule = match r.below(6) {
                0 => format!("@layer l {{ {rule} }}"),
                1 => format!("@layer m {{ {rule} }}"),
                2 => format!("@starting-style {{ {rule} }}"),
                3 if containers => format!("@container (width > 100px) {{ {rule} }}"),
                _ => rule,
            };
            let op = match r.below(12) {
                0..=3 => format!("sheet().insertRule({rule:?}, sheet().cssRules.length)"),
                4 => format!("{{ const s = sheet(); if (s.cssRules.length > 4) s.deleteRule(4 + {a} % (s.cssRules.length - 4)) }}"),
                5 => format!("node({a}).classList.toggle('{class}')"),
                6 | 7 => format!("node({a}).style.cssText = {:?}", declarations.join(";")),
                8 => format!("{{ const e = node({a}), t = node({b}); if (!e.contains(t) && !t.contains(e) && e.namespaceURI === t.namespaceURI) t.after(e); }}"),
                9 => format!("{{ const e = node({a}); e.setAttribute(['d', 'r', 'rx', 'x', 'width', 'cy'][{b} % 6], ['M0 0H9', '5', '', '-3', '50%', 'q'][{a} % 6]); }}"),
                10 => format!("{{ const e = node({a}); e.animate([{{ offsetDistance: '10%', marginLeft: '3px', color: 'red' }}, {{ offsetPath: \"path('M0 0H9')\", d: \"path('M0 0L9 9 3 3z')\", marginLeft: '9px' }}], {{ duration: 500, fill: 'both', composite: ['add', 'replace'][{b} % 2] }}); }}"),
                _ => format!("node({a}).textContent && node({b}).getBoundingClientRect(); getSelection().selectAllChildren(node({a})); node({a}).innerText; document.elementFromPoint({a}, {b})"),
            };
            js(&mut h, &format!("{op}; 0"));
            // The page reads a new selection of a script at the next `pump`.
            if r.below(3) > 0 || op.contains("getSelection") {
                h.clock.advance(r.below(400) as f64);
                h.page.pump();
            }
            log.push(op);
            if let Err(e) = h.page.check_incremental() {
                panic!("seed {seed}, operation {}: {e}\n{}", log.len(), log.join("\n"));
            }
        }
    }
}

/// `all` gives the same styles as the same keyword in each longhand: in layers, with `!important`, in a `style`
/// attribute, with a presentational hint, and for each pseudo-element.
#[test]
fn all_is_the_list_of_its_longhands() {
    const KEYWORDS: &[&str] = &["initial", "inherit", "unset", "revert", "revert-layer"];
    const OTHERS: &[&str] = &[
        "color: red", "text-align: revert", "font: revert-layer", "line-height: 3", "color: revert", "margin-left: 3px", "margin: 1px 2px 3px 4px", "margin: revert-layer", "display: block", "display: revert", "font: 20px serif", "width: 30px", "opacity: 0.5", "--x: 4", "border: 1px solid blue",
        "border-color: revert", "background: red", "text-align: right", "direction: rtl", "list-style: square", "color: revert-layer", "width: revert-layer", "visibility: hidden", "font-size: inherit", "display: inherit", "width: inherit",
    ];
    let seeds = std::env::var("CSS_REVIEW_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(40u64);
    for seed in 1..seeds + 1 {
        let mut r = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut sheet = String::new();
        let mut style = String::new();
        let declarations = |r: &mut Random| {
            let mut out = String::new();
            for _ in 0..1 + r.below(4) {
                let what = if r.below(2) == 0 { format!("all: {}", r.of(KEYWORDS)) } else { r.of(OTHERS).to_string() };
                out += &format!("{what}{}; ", if r.below(5) == 0 && !what.contains("--") { " !important" } else { "" });
            }
            out
        };
        for _ in 0..2 + r.below(5) {
            let rule = format!("{} {{ {} }}", r.of(&[".a", "b", "p", "*", "input", "i", ".a::before", "b::after", "p > *"]), declarations(&mut r));
            sheet += &match r.below(4) {
                0 => format!("@layer m {{ {rule} }}\n"),
                1 => format!("@layer l {{ {rule} }}\n"),
                _ => format!("{rule}\n"),
            };
        }
        if r.below(2) == 0 {
            style = declarations(&mut r);
        }
        let run = |long: bool| {
            let mut h = harness("<!DOCTYPE html><p class=a align=center>one <b class=a>two <i>three</i></b><input width=9></p><table class=a width=50 bgcolor=red><td class=a>c</table>");
            js(&mut h, &format!("var names = [...getComputedStyle(document.body)].filter((n) => n !== 'direction' && n !== 'unicode-bidi' && !n.startsWith('--'));
                var long = (s) => {long} ? s.replace(/all: ([a-z-]+)( !important)?;/g, (_, k, i) => names.map((n) => `${{n}}: ${{k}}${{i || ''}};`).join(' ')) : s;
                const sheet = new CSSStyleSheet(); sheet.replaceSync(long({:?})); document.adoptedStyleSheets = [sheet]; for (const e of document.querySelectorAll('b, td')) e.style.cssText = long({style:?}); 0", format!("@layer l, m; .a::before, b::after {{ content: 'x' }}\n{sheet}")));
            h.settle();
            js(&mut h, "[...document.querySelectorAll('body *')].flatMap((e) => [null, '::before', '::after'].map((p) => { const s = getComputedStyle(e, p); return e.localName + (p || '') + ' ' + names.map((n) => n + ': ' + s.getPropertyValue(n)).join('; '); })).join('\\n')")
        };
        let (all, long) = (run(false), run(true));
        for (a, b) in all.lines().zip(long.lines()) {
            let differences: Vec<_> = a.split("; ").zip(b.split("; ")).filter(|(a, b)| a != b).take(5).collect();
            assert!(differences.is_empty(), "seed {seed}: {} {differences:?}\n{sheet}\nstyle: {style}", a.split(' ').next().unwrap());
        }
        assert_eq!(all.len(), long.len());
    }
}

#[test]
fn the_removal_of_all_removes_each_longhand() {
    let mut h = harness("<p id=a style='color: red; all: initial; margin: 3px; direction: rtl; --x: 1'>a</p>");
    assert_eq!(js(&mut h, "a.style.all = ''; a.style.cssText"), "direction: rtl; --x: 1;");
}

#[test]
fn the_path_of_a_property_has_no_fill_rule() {
    let mut h = harness("<p>a</p>");
    for (text, ok) in [("path('M0 0H9')", "true"), ("path(nonzero, 'M0 0H9')", "false"), ("path(evenodd, 'M0 0H9')", "false"), ("path()", "false"), ("path('M0 0H9' 'M0 0')", "false")] {
        assert_eq!(js(&mut h, &format!("CSS.supports('offset-path', {text:?})")), ok, "{text}");
        assert_eq!(js(&mut h, &format!("CSS.supports('d', {text:?})")), ok, "{text}");
    }
    assert_eq!(js(&mut h, "CSS.supports('clip-path', \"path(evenodd, 'M0 0H9')\")"), "true");
    for (text, ok) in [("polygon(evenodd, 0 0, 9px 0, 9px 9px)", "true"), ("shape(evenodd from 0 0, line to 9px 9px)", "true"), ("padding-box path(evenodd, 'M0 0H9')", "false"), ("path('')", "false")] {
        assert_eq!(js(&mut h, &format!("CSS.supports('offset-path', {text:?})")), ok, "{text}");
    }
}

/// The style of an element with effects has the values of the geometry attributes: a change of an attribute gives a
/// new style, and the values stay correct after the effects end.
#[test]
fn a_geometry_attribute_changes_the_style_of_an_element_with_effects() {
    for style in ["transition: opacity 1s", "opacity: 1", "animation: q 0.1s; --k: 1"] {
        for (name, a, b) in [("x", "1", "20"), ("width", "9", "30"), ("rx", "2", "4"), ("d", "M0 0H9V9z", "M0 0H20V20z")] {
            for how in ["el.setAttribute(N, V)", "el.animate({ opacity: [0, 1] }, 100)", "el.style.x = '3px'; getComputedStyle(el).x; el.style.x = ''"] {
                let tag = if name == "d" { "path" } else { "rect" };
                let code = format!("globalThis.el = document.getElementById('el'); const r = el.getBoundingClientRect(); [r.x, r.y, r.width, r.height, getComputedStyle(el)['{name}']].join()");
                let mut h = harness(&format!("<style>@keyframes q {{ from {{ opacity: 0 }} }}</style><svg width=100 height=100><{tag} id=el style='{style}' {name}='{a}' y=1 width=9 height=9 x=1 /></svg>"));
                js(&mut h, &format!("const N = '{name}', V = '{b}'; globalThis.el = document.getElementById('el'); {how}; 0"));
                for _ in 0..5 {
                    h.clock.advance(300.0);
                    h.settle();
                }
                js(&mut h, &format!("el.setAttribute('{name}', '{b}'); 0"));
                h.settle();
                let got = js(&mut h, &code);
                let mut full = harness(&format!("<svg width=100 height=100><{tag} id=el {name}='{b}' y=1 width=9 height=9 x=1 /></svg>"));
                assert_eq!(got, js(&mut full, &code), "{style} {name} {how}");
                assert_eq!(h.page.check_incremental(), Ok(()), "{style} {name} {how}");
            }
        }
    }
}

/// A property that is not inherited and that a child reads with `inherit` has the value of the same frame.
#[test]
fn a_child_inherits_the_animated_value_of_the_frame() {
    for (parent, child) in [
        ("", "margin-left: inherit"),
        ("", "all: inherit"),
        ("", "margin-left: inherit; animation: o 3s infinite"),
        ("", "margin-left: inherit; animation: n 3s infinite; animation-composition: accumulate"),
        ("margin-left: 7px", "all: inherit; animation-composition: accumulate"),
        ("} #a::before { content: 'x'; margin-left: inherit", ""),
        ("display: list-item", "display: contents } #b::before { content: 'x'; margin-left: inherit"),
    ] {
        let mut h = harness(&format!("<style>@keyframes n {{ to {{ margin-left: 90px }} }} @keyframes o {{ to {{ opacity: 0 }} }} #a {{ animation: n 3s linear infinite; {parent} }} #b {{ {child} }}</style><div id=a>x<div id=b>y</div></div>"));
        for step in 0..8 {
            h.clock.advance(100.0);
            if step == 4 {
                js(&mut h, "a.style.color = 'red'; 0");
            }
            h.page.pump();
            if child == "margin-left: inherit" {
                assert_eq!(js(&mut h, "getComputedStyle(a).marginLeft === getComputedStyle(b).marginLeft && parseFloat(getComputedStyle(b).marginLeft) > 0"), "true");
            }
            assert_eq!(h.page.check_incremental(), Ok(()), "{parent} | {child}, step {step}");
        }
    }
}

/// The parts of an inline box know their place in the full box only if the box has an image: the first image makes a layout.
#[test]
fn the_first_image_of_an_inline_box_makes_a_layout() {
    for (name, image) in [("background-image", "linear-gradient(to right, red, blue)"), ("mask-image", "linear-gradient(to right, red, blue)"), ("border-image-source", "linear-gradient(red, blue)")] {
        let mut h = harness("<div style='width: 60px'><span id=a style='border: 3px solid'>one two three four five</span></div>");
        js(&mut h, &format!("a.style.setProperty('{name}', '{image}'); 0"));
        h.settle();
        assert_eq!(h.page.check_incremental(), Ok(()), "{name}");
    }
}

/// A calculation of a relative color can divide by zero. Its text must parse again: a style object keeps the declaration.
#[test]
fn a_color_with_an_infinite_number_keeps_its_declaration() {
    let mut h = harness("<p id=a>a</p>");
    for (value, text, computed) in [
        ("rgb(from red calc(1 / 0) g b)", "rgb(from red calc(infinity) g b)", "color(srgb 3.40282e+38 0 0)"),
        ("rgb(from red calc(r / 0) g b)", "rgb(from red calc(r / 0) g b)", "color(srgb 3.40282e+38 0 0)"),
        ("rgb(from red r calc(-infinity) b)", "rgb(from red r calc(-infinity) b)", "color(srgb 1 -3.40282e+38 0)"),
        ("rgb(from red r g b / calc(infinity))", "rgb(from red r g b / calc(infinity))", "color(srgb 1 0 0)"),
        ("rgb(from red max(r, infinity) g b)", "rgb(from red max(r, infinity) g b)", "color(srgb 3.40282e+38 0 0)"),
        ("rgb(from currentcolor calc(r * infinity) g b)", "rgb(from currentcolor calc(infinity * r) g b)", "color(srgb 0 0 0)"),
        ("hsl(calc(infinity) 50% 50%)", "rgb(191, 64, 64)", "rgb(191, 64, 64)"),
        ("oklch(0.5 0.1 calc(infinity))", "oklch(0.5 0.1 0)", "oklch(0.5 0.1 0)"),
        // The percentage of a mix can be a calculation, and two equal hues have the full circle between them.
        ("color-mix(in srgb, red calc(10% + 5%), blue)", "color-mix(in srgb, red 15%, blue 85%)", "color(srgb 0.15 0 0.85)"),
        ("color-mix(in srgb, red calc(-5%), blue)", "color-mix(in srgb, red 0%, blue 100%)", "color(srgb 0 0 1)"),
        ("color-mix(in hsl longer hue, red 25%, red)", "color-mix(in hsl longer hue, red 25%, red 75%)", "color(srgb 0.5 0 1)"),
    ] {
        let got = js(&mut h, &format!("a.style.cssText = ''; a.style.color = {value:?}; a.style.color + ' | ' + getComputedStyle(a).color"));
        assert_eq!(got, format!("{text} | {computed}"), "{value}");
    }
}

/// The results of calculations move into the range of the property, and their texts are valid CSS. Chrome gives these texts.
#[test]
fn a_calculation_moves_into_the_range() {
    let mut h = harness("<svg><circle id=a r=3 /></svg>");
    for (name, value, computed) in [
        ("font-style", "oblique calc(91deg)", "oblique 90deg"),
        ("font-style", "oblique calc(infinity * -1deg)", "oblique -90deg"),
        ("offset-distance", "calc(infinity * 1%)", "3.40282e+38%"),
        ("background-position-x", "calc(infinity * -1%)", "-3.40282e+38%"),
        ("r", "calc(-1%)", "0%"),
        ("stroke-width", "calc(-1%)", "0%"),
        // The offset of an outline is a whole number of device pixels, and not zero.
        ("outline-offset", "0.3px", "1px"),
        ("outline-offset", "-0.3px", "-1px"),
        ("outline-offset", "-1.5px", "-1px"),
    ] {
        let got = js(&mut h, &format!("{{ const a = document.getElementById('a'); a.style.cssText = ''; a.style.setProperty('{name}', '{value}'); getComputedStyle(a).getPropertyValue('{name}') }}"));
        assert_eq!(got, computed, "{name}: {value}");
    }
    let finite = js(&mut h, "{ const a = document.getElementById('a'); a.style.r = 'calc(infinity * 1%)'; String(Number.isFinite(a.getBBox().width) && !/inf/.test(getComputedStyle(a).r)) }");
    assert_eq!(finite, "true");
}

/// The text of each component of a list comes from a table: a list of 20000 items does not take the time of its square.
#[test]
fn a_style_object_reads_a_long_list_in_little_time() {
    for (name, item, last) in [("transition", "left 1s", "top"), ("animation", "k 1s", "k"), ("background", "linear-gradient(red, blue) 1px 2px", "none"), ("background-position", "left top", "1px 2px")] {
        let mut h = harness("<p id=a>a</p>");
        let t = Instant::now();
        let text = js(&mut h, &format!("a.style.setProperty('{name}', '{item}, '.repeat(20000) + '{last}'); a.style.color; a.style.getPropertyValue('{name}')"));
        assert!(t.elapsed() < limit(3), "{name}: {:?}", t.elapsed());
        assert!(text.len() > 20000 * 7, "{name}: {}", text.len());
    }
    // The same texts as for a short list.
    let mut h = harness("<p id=a>a</p>");
    let one = "1s, opacity 1000ms 2s linear, left 3s ease 1s, all 0s";
    let long = js(&mut h, &format!("a.style.transition = '{one}'; const short = a.style.transition; a.style.transition = Array(30).fill('{one}').join(', '); String(a.style.transition === Array(30).fill(short).join(', '))"));
    assert_eq!(long, "true");
}

/// A host reads the stops of a gradient for each pixel, and a wide line around a glyph reaches each row of the screen.
#[test]
fn the_paint_of_gradients_and_strokes_has_a_limit() {
    let mut h = harness(&format!("<div style='height: 9px; background: linear-gradient(in hsl longer hue, {}blue)'></div>", "red, blue, ".repeat(5000)));
    let stops = |h: &Harness| h.page.display_list().items.iter().map(|i| if let DisplayItem::Gradient { gradient, .. } = i { gradient.stops.len() } else { 0 }).sum::<usize>();
    assert_eq!(stops(&h), 10001);
    js(&mut h, "document.querySelector('div').style.background = 'linear-gradient(in hsl longer hue, red, blue)'; 0");
    h.settle();
    assert_eq!(stops(&h), 17);
}

/// `:user-valid` applies after each submission, also without the validation. A radio button without a checked button in
/// its group is indeterminate. Chrome gives these answers.
#[test]
fn the_states_of_controls_follow_the_form() {
    let mut h = harness("<style>:user-invalid { color: red } :user-valid { color: green } :indeterminate { width: 99px } :invalid { height: 33px }</style>
        <form id=f novalidate onsubmit='return false'><input id=a required><input id=b value=x></form>
        <form id=g><div id=w><input type=radio name=r id=r1 required></div><input type=radio name=r id=r2><input type=radio id=r3><input type=radio name=q checked id=r4><input type=radio name=q id=r5><progress id=p></progress><input type=checkbox id=c><input id=t></form>");
    let all = |h: &mut Harness, s: &str| js(h, &format!("[...document.querySelectorAll('[id]')].filter((e) => e.matches('{s}')).map((e) => e.id).join()"));
    let check = |h: &mut Harness| {
        h.settle();
        assert_eq!(h.page.check_incremental(), Ok(()));
    };
    assert_eq!(all(&mut h, ":indeterminate"), "r1,r2,r3,p");
    js(&mut h, "globalThis.box = w; f.requestSubmit(); 0");
    check(&mut h);
    assert_eq!((all(&mut h, ":user-valid"), all(&mut h, ":user-invalid")), ("b".to_string(), "a".to_string()));
    js(&mut h, "f.reset(); c.indeterminate = t.indeterminate = true; 0");
    check(&mut h);
    assert_eq!(all(&mut h, ":user-valid"), "");
    assert_eq!(all(&mut h, ":indeterminate"), "r1,r2,r3,p,c");
    for (op, want) in [("r1.checked = true", "r3,p,c"), ("w.remove()", "r2,r3,p,c"), ("r4.remove()", "r2,r3,r5,p,c"), ("r5.before(box)", "r3,r5,p,c"), ("r1.name = 'q'", "r2,r3,p,c"), ("c.type = 'text'", "r2,r3,p"), ("p.value = 0.5", "r2,r3"), ("g.after(r1)", "r2,r3,r5")] {
        js(&mut h, &format!("{op}; 0"));
        check(&mut h);
        assert_eq!(all(&mut h, ":indeterminate"), want, "{op}");
    }
}

/// Each radio button reads its group. The styles of 4000 buttons of one group took minutes with `:valid`.
#[test]
fn a_large_radio_group_gets_its_styles_in_little_time() {
    for css in [":valid { color: red }", ":indeterminate { color: red }"] {
        let mut h = harness(&format!("<style>{css}</style><form id=f></form>"));
        let t = Instant::now();
        js(&mut h, "f.innerHTML = '<input type=radio name=r required>'.repeat(4000); 0");
        h.settle();
        js(&mut h, "f.lastChild.checked = true; 0");
        h.settle();
        assert!(t.elapsed() < limit(5), "{css}: {:?}", t.elapsed());
        assert_eq!(js(&mut h, "getComputedStyle(f.firstChild).color"), if css.starts_with(":v") { "rgb(255, 0, 0)" } else { "rgb(0, 0, 0)" });
    }
}

/// A Text interface whose outlines a test sets.
struct Outlines(FixedText, Rc<RefCell<Vec<OutlineCommand>>>);

impl TextHost for Outlines {
    fn font(&mut self, query: &FontQuery) -> FontId {
        self.0.font(query)
    }
    fn metrics(&mut self, font: FontId, size: f32) -> FontMetrics {
        self.0.metrics(font, size)
    }
    fn measure(&mut self, font: FontId, size: f32, text: &str) -> f32 {
        self.0.measure(font, size, text)
    }
    fn outline(&mut self, _: FontId, _: f32, _: &str, _: f32, _: f32) -> Option<Vec<OutlineCommand>> {
        Some(self.1.borrow().clone())
    }
}

/// An empty contour of a host stopped the engine, and a wide line around much text took 18 seconds.
#[test]
fn the_stroke_of_a_text_takes_each_outline_of_a_host() {
    use OutlineCommand::{Close, CurveTo, LineTo, MoveTo, QuadTo};
    let outline = Rc::new(RefCell::new(Vec::new()));
    let hosts = Hosts { text: Box::new(Outlines(FixedText::new(), outline.clone())), network: Box::new(ScriptedNetwork::new()), clock: Box::new(gloria::host::ManualClock::new()), entropy: Box::new(TestEntropy::new()) };
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    let points = |page: &mut Page| {
        page.pump();
        let items = &page.display_list().items;
        let all = items.iter().filter_map(|i| if let DisplayItem::PushClipPolygon { points, .. } = i { Some(points) } else { None });
        all.flatten().inspect(|p| assert!(p.x.is_finite() && p.y.is_finite(), "{p:?}")).count()
    };
    let (nan, inf, max) = (f32::NAN, f32::INFINITY, f32::MAX);
    let glyph = vec![MoveTo(0.0, 0.0), LineTo(5.0, 0.0), CurveTo(9.0, 9.0, 3.0, 7.0, 0.0, 5.0), Close];
    for commands in [
        vec![],
        vec![Close, Close],
        vec![MoveTo(1.0, 1.0), Close, MoveTo(2.0, 2.0), MoveTo(3.0, 3.0), Close],
        vec![MoveTo(nan, 1.0), LineTo(inf, nan), QuadTo(nan, nan, nan, nan), Close],
        vec![MoveTo(max, -max), LineTo(-max, max), CurveTo(max, max, -max, -max, max, -max), Close],
        glyph.clone(),
    ] {
        *outline.borrow_mut() = commands;
        for style in ["", "writing-mode: vertical-rl", "text-shadow: 1px 1px 2px red", "text-decoration: underline", "zoom: 3"] {
            for width in ["0.1px", "3px", "1e30px", "calc(infinity * 1px)", "calc(NaN * 1px)"] {
                page.load_html(&format!("<p style='-webkit-text-stroke: {width} red; {style}'>ab cd"), "http://portal.test/");
                points(&mut page);
            }
        }
    }
    // The budget of the points counts a wide line as more points.
    *outline.borrow_mut() = glyph;
    let mut count = |width: &str| {
        page.load_html(&format!("<p style='-webkit-text-stroke: {width} red'>{}", "a<b>b</b> ".repeat(20_000)), "http://portal.test/");
        points(&mut page)
    };
    let (thin, wide) = (count("1px"), count("1000px"));
    assert!(thin > 100_000 && wide < thin, "{thin} {wide}");
}

/// An empty query in a list matches nothing, and a comment is between two words. Chrome gives these answers.
#[test]
fn a_media_query_has_an_answer_for_unusual_text() {
    let mut h = harness("<style id=s></style><p id=a>a</p>");
    for (text, matches, normal) in [
        ("print,", false, "print, not all"),
        (",print", false, "not all, print"),
        (",", false, "not all, not all"),
        ("", true, ""),
        ("screen/**/and/**/(width)", true, "screen and (width)"),
        ("not (foo)", false, "not (foo)"),
        ("(foo) or (width)", true, "(foo) or (width)"),
        ("not print and (foo)", true, "not print and (foo)"),
    ] {
        let got = js(&mut h, &format!("{{ const m = matchMedia('{text}'); s.textContent = '@media {text} {{ p {{ --x: 1 }} }}'; m.matches + '|' + m.media + '|' + (getComputedStyle(a).getPropertyValue('--x') === '1') + '|' + s.sheet.cssRules[0].media.mediaText }}"));
        assert_eq!(got, format!("{matches}|{normal}|{matches}|{normal}"), "{text}");
    }
}

/// A comment can be between each two tokens of a declaration, and it can have a `!`. Chrome gives these answers.
#[test]
fn a_comment_does_not_change_a_declaration() {
    let mut h = harness("<style id=s></style><p id=a>a</p>");
    for (text, color, custom) in [
        ("color: red/**/!/**/important", "red !important", ""),
        ("color: red !important /* very important! */", "red !important", ""),
        ("color: /* !important */ red", "red", ""),
        ("color: red /* !important */", "red", ""),
        ("color: red !/*!*/important /**/ ", "red !important", ""),
        ("color: rgb(1,2,3)/**/!important", "rgb(1, 2, 3) !important", ""),
        ("color: red !important !/**/important", "", ""),
        ("--x: /**/2/**/", "", "2"),
        ("--x: a/**/b/**/ /**/c/**/ !important", "", "a/**/b/**/ /**/c !important"),
        ("--x: /**/", "", ""),
        ("--x: {a/*}*/ b} /**/", "", "{a/*}*/ b}"),
    ] {
        let wanted = format!("{color}|{custom}|{}", custom.trim_end_matches(" !important"));
        let read = |o: &str| format!("const t = {o}, f = (n) => t.getPropertyValue(n) + (t.getPropertyPriority(n) && ' !important'); f('color') + '|' + f('--x') + '|' + getComputedStyle(a).getPropertyValue('--x')");
        let got = js(&mut h, &format!("{{ s.textContent = `p {{ {text} }}`; {} }}", read("s.sheet.cssRules[0].style")));
        assert_eq!(got, wanted, "{text} in a rule");
        let got = js(&mut h, &format!("{{ s.textContent = ''; a.style.cssText = `{text}`; const r = (() => {{ {} }})(); a.style.cssText = ''; r }}", read("a.style").replace("; f('color')", "; return f('color')")));
        assert_eq!(got, wanted, "{text} in an attribute");
    }
}

/// A length of SVG has values between a percentage and a number of pixels, and it adds to the value below it. An animated
/// line has a whole number of device pixels, as a line without an animation. Chrome gives these values.
#[test]
fn the_animated_values_of_svg_lengths_and_of_lines() {
    let mut h = harness("<style>#a { cx: 10px; stroke-width: 10%; border: 2px solid; outline: 2px solid }</style><svg><circle id=a r=3 /></svg>");
    js(&mut h, "globalThis.el = document.getElementById('a'); 0");
    for (frames, options, name, value) in [
        ("{ cx: ['10%', '5px'] }", "", "cx", "calc(5% + 2.5px)"),
        ("{ r: ['10px', '50%'] }", "", "r", "calc(25% + 5px)"),
        ("{ strokeDasharray: ['1px 2px', '3px'] }", "", "strokeDasharray", "2px, 2.5px"),
        ("{ strokeDasharray: ['1px', 'none'] }", "", "strokeDasharray", "none"),
        ("{ cx: ['5px', '5px'] }", "composite: 'add'", "cx", "15px"),
        ("{ strokeWidth: ['5px', '5px'] }", "composite: 'accumulate'", "strokeWidth", "calc(10% + 5px)"),
        ("{ borderTopWidth: ['1px', '2.5px'] }", "", "borderTopWidth", "1px"),
        ("{ borderTopWidth: ['0px', '1px'] }", "", "borderTopWidth", "1px"),
        ("{ outlineOffset: ['-3px', '0px'] }", "", "outlineOffset", "-1px"),
    ] {
        let got = js(&mut h, &format!("{{ const a = el.animate({frames}, {{ duration: 1000, {options} }}); a.pause(); a.currentTime = 500; const v = getComputedStyle(el).{name}; a.cancel(); v }}"));
        assert_eq!(got, value, "{frames}");
    }
    // Two long lists do not make a list with the length of their product.
    js(&mut h, "el.animate({ strokeDasharray: [Array(999).fill('1px').join(), Array(1000).fill('1px').join()] }, 1000).currentTime = 500; 0");
    h.settle();
}

/// A point at a corner of a path has the direction of the line that ends there, and the end of a contour is not the
/// start of the next one. Chrome gives these values.
#[test]
fn a_corner_of_a_path_belongs_to_the_line_before_it() {
    let mut h = harness(
        "<style>#m { position: absolute; left: 0; top: 0; width: 20px; height: 10px }</style><div id=m></div>\
         <svg><path id=p d='M0 0H50M100 100V150'/></svg>",
    );
    js(&mut h, "globalThis.m = document.getElementById('m'); globalThis.box = () => { const r = m.getBoundingClientRect(); return [r.x, r.y, r.width, r.height].map(Math.round).join() }; 0");
    for (path, distance, value) in [
        ("M0 0H50V50H0Z", "0%", "-10,-5,20,10"),
        ("M0 0H50V50H0Z", "25%", "40,-5,20,10"),
        ("M0 0H50V50H0Z", "50%", "45,40,10,20"),
        ("M0 0H50V50H0Z", "150%", "45,40,10,20"),
        ("M0 0H50V50", "50px", "40,-5,20,10"),
        ("M0 0H50M100 100V150", "50px", "40,-5,20,10"),
    ] {
        assert_eq!(js(&mut h, &format!("m.style.offset = 'path(\"{path}\") {distance}'; box()")), value, "{path} {distance}");
    }
    assert_eq!(js(&mut h, "const end = document.getElementById('p').getPointAtLength(50); [end.x, end.y].join()"), "50,0");
}
