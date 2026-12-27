//! A document that the page refuses for the layout limit frees its parsed style sheets, and it parses them again when
//! it tries again (docs/browser-design.md, section 9, "The layout limit", "A refused document has no parsed sheet").

mod common;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;

const A: &str = "http://a.test";
const B: &str = "http://b.test";

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{}: {e}", &code[..code.len().min(300)]));
    h.settle();
    out
}

/// The URLs of the `PageEvent::OutOfMemory` that the host got.
fn ends(h: &mut Harness) -> Vec<String> {
    h.page.take_events().into_iter().filter_map(|e| if let PageEvent::OutOfMemory { url } = e { Some(url) } else { None }).collect()
}

/// Advances the time of the page by `frames` frames of 20 milliseconds.
fn run_frames(h: &mut Harness, frames: usize) {
    for _ in 0..frames {
        h.clock.advance(20.0);
        h.page.pump();
        h.page.display_list();
    }
}

fn count(h: &Harness) -> usize {
    h.page.layout_memory().0
}

fn css(text: &str) -> ScriptedResponse {
    ScriptedResponse::new(200, "text/css", text.as_bytes())
}

fn texts(h: &mut Harness) -> Vec<String> {
    run_frames(h, 3);
    let mut out = h.texts();
    out.sort();
    out
}

/// A sheet whose values count `n` times about 1000 bytes.
fn large(n: usize) -> String {
    (0..n).map(|i| format!(".a{i} {{ --v{i}: {} }} ", "x".repeat(1000))).collect()
}

/// What a script of a frame of another origin does to hold bytes of the layout limit in the values of sheets, besides
/// the seven ways of `layout_count_review4.rs`. `BIG(n)` is a text of `n` bytes.
const FOREIGN_SHEETS: &[(&str, &str)] = &[
    ("a link to a file of its origin", "const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = '/large.css'; document.head.appendChild(l);"),
    ("a link to a file of another origin", "const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'http://c.test/large.css'; document.head.appendChild(l);"),
    ("ten links", "for (let i = 0; i < 10; i++) { const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = '/part' + i + '.css'; document.head.appendChild(l); }"),
    ("a chain of imports", "document.getElementById('s').textContent = '@import url(/chain0.css);';"),
    ("an import with a data URL", "document.getElementById('s').textContent = '@import url(\"data:text/css,' + encodeURIComponent(Array.from({ length: 3000 }, (_, i) => '.a' + i + ' { --v' + i + ': ' + BIG(1000) + ' }').join(' ')) + '\");';"),
    ("one rule with many declarations", "document.getElementById('s').textContent = '.a { ' + Array.from({ length: 3000 }, (_, i) => '--v' + i + ': ' + BIG(1000)).join('; ') + ' }';"),
    ("rules in nested blocks", "document.getElementById('s').textContent = '@media all { @supports (color: red) { @layer l { ' + Array.from({ length: 3000 }, (_, i) => '.a' + i + ' { & b { --v' + i + ': ' + BIG(1000) + ' } }').join(' ') + ' } } }';"),
    ("one rule of keyframes with many keyframes", "document.getElementById('s').textContent = '@keyframes k { ' + Array.from({ length: 3000 }, (_, i) => (i / 30) + '% { --v: ' + BIG(1000) + i + ' }').join(' ') + ' }';"),
    ("keyframes that elements use", "document.getElementById('s').textContent = Array.from({ length: 300 }, (_, i) => '@keyframes k' + i + ' { from { --v: ' + BIG(10000) + ' } to { --v: ' + i + ' } } .k' + i + ' { animation: k' + i + ' 1000s }').join(' '); for (let i = 0; i < 300; i++) document.body.appendChild(document.createElement('p')).className = 'k' + i;"),
    ("keyframes of animations that a script keeps", "window.held = []; for (let i = 0; i < 40; i++) { const s = document.createElement('style'); s.textContent = '@keyframes k' + i + ' { from { --v: ' + BIG(10000) + ' } to { --v: ' + i + ' } } .k' + i + ' { animation: k' + i + ' 1000s }'; document.head.appendChild(s); const p = document.body.appendChild(document.createElement('p')); p.className = 'k' + i; held.push(p.getAnimations()); }  document.head.appendChild(document.createElement('style')).textContent = Array.from({ length: 300 }, (_, i) => '@keyframes q' + i + ' { from { --v: ' + BIG(10000) + ' } to { --v: ' + i + ' } }').join(' '); held.push(document.getAnimations());"),
    ("the styles of hidden elements of SVG", "document.getElementById('s').textContent = Array.from({ length: 300 }, (_, i) => '#g' + i + ' { --v: ' + BIG(10000) + i + ' }').join(' '); document.body.insertAdjacentHTML('beforeend', '<svg style=\"display: none\">' + Array.from({ length: 300 }, (_, i) => '<symbol id=g' + i + '><rect width=5 height=5 /></symbol>').join('') + '</svg><svg>' + Array.from({ length: 300 }, (_, i) => '<use href=\"#g' + i + '\" />').join('') + '</svg>');"),
    ("font faces and counter styles", "document.getElementById('s').textContent = Array.from({ length: 300 }, (_, i) => '@font-face { font-family: f' + i + BIG(5000) + '; src: url(/f' + i + '.ttf) } @counter-style c' + i + ' { system: cyclic; symbols: \"' + BIG(5000) + '\" } .a' + i + ' { --v: ' + BIG(5000) + ' }').join(' ');"),
    ("sheets in 20 tasks", "let n = 0; const add = () => { document.head.appendChild(document.createElement('style')).textContent = Array.from({ length: 200 }, (_, i) => '.a' + i + ' { --v' + i + ': ' + BIG(1000) + n + ' }').join(' '); if (++n < 20) setTimeout(add, 20); }; add();"),
    ("rules of a script in the sheet of a link", "const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = '/small.css'; l.onload = () => { for (let i = 0; i < 30; i++) l.sheet.insertRule('.a' + i + ' { --v: ' + BIG(100000) + i + ' }', 0); }; document.head.appendChild(l);"),
];

/// A frame of another origin holds more values of sheets than the layout limit of the page permits. The page refuses the
/// document of the frame, and that document then counts almost nothing. The document of the page keeps its layout,
/// and it can add content.
#[test]
fn the_sheets_of_a_foreign_frame_above_the_limit_go_away_with_the_refusal() {
    const LIMIT: usize = 1 << 20;
    let mut failed = Vec::new();
    for (name, hold) in FOREIGN_SHEETS {
        let mut h = empty();
        h.page.set_layout_limit(LIMIT);
        h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body><p id=top>top</p><iframe id=f src='{B}/f'></iframe></body>")));
        h.net.respond("GET", &format!("{B}/f"), ScriptedResponse::html("<!doctype html><style id=s></style><body><p>frame</p></body>"));
        h.net.respond("GET", &format!("{B}/large.css"), css(&large(3000)));
        h.net.respond("GET", &format!("{B}/small.css"), css("p { color: red }"));
        h.net.respond("GET", "http://c.test/large.css", css(&large(3000)));
        for i in 0..10 {
            h.net.respond("GET", &format!("{B}/part{i}.css"), css(&large(300).replace("--v", &format!("--p{i}v"))));
            let next = if i < 5 { format!("@import url(/chain{}.css);", i + 1) } else { String::new() };
            h.net.respond("GET", &format!("{B}/chain{i}.css"), css(&format!("{next}{}", large(500).replace("--v", &format!("--c{i}v")))));
        }
        h.page.navigate(&format!("{A}/"));
        for _ in 0..6 {
            h.clock.advance(20.0);
            h.settle();
        }
        assert_eq!(ends(&mut h), [""; 0]);
        let before = count(&h);
        h.page.eval_in_frame(0, &format!("function BIG(n) {{ return 'x'.repeat(n); }} {hold} 0")).unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut most = 0;
        for _ in 0..30 {
            h.clock.advance(20.0);
            h.settle();
            h.page.display_list();
            most = most.max(count(&h));
        }
        let (found, with) = (ends(&mut h), count(&h));
        let mut widths = Vec::new();
        for i in 0..5 {
            widths.push(eval(&mut h, &format!("document.body.appendChild(document.createElement('p')).textContent = 'new {i}'; [document.getElementById('top').getBoundingClientRect().width, document.body.lastChild.getBoundingClientRect().width].join()")));
            run_frames(&mut h, 2);
        }
        let later = ends(&mut h);
        let shown = texts(&mut h);
        // The frame still runs scripts, and its sheet objects answer.
        let answer = h.page.eval_in_frame(0, "[document.styleSheets.length > 0, [...document.styleSheets].every(s => { try { return s.cssRules.length >= 0; } catch (e) { return e.name == 'SecurityError'; } }), document.querySelector('p').getBoundingClientRect().width, typeof getComputedStyle(document.body).color, document.getAnimations().length >= 0].join()").unwrap_or_else(|e| panic!("{name}: {e}"));
        eprintln!("a foreign frame holds {name}: the page counts {before} bytes before, at most {most} in the 30 frames after the script, {with} then, and {} 5 frames later; refusals {found:?}, then {later:?}; the widths {widths:?}; the frame answers {answer}", count(&h));
        if found.is_empty() || !found.iter().chain(&later).all(|url| url.starts_with(B)) {
            failed.push(format!("{name}: the refusals are {found:?}, then {later:?}"));
        }
        // The frame counts less than it counted with its first document, and the parse never went far above the half.
        if with > before || most > LIMIT / 2 + before || count(&h) > before + (32 << 10) {
            failed.push(format!("{name}: the page counts {before} bytes before, at most {most} after the script, {with} after the refusal, and {} at the end", count(&h)));
        }
        if !(widths.iter().all(|w| w == "384,384") && shown.iter().any(|t| t == "top") && !shown.iter().any(|t| t == "frame")) {
            failed.push(format!("{name}: the widths of the paragraphs of the page are {widths:?}, and the page shows {shown:?}"));
        }
        if answer != "true,true,0,string,true" {
            failed.push(format!("{name}: the frame answers {answer}"));
        }
        eval(&mut h, "document.getElementById('f').remove(); 0");
        run_frames(&mut h, 2);
        h.page.gc();
        run_frames(&mut h, 2);
        if count(&h) > before + (64 << 10) || eval(&mut h, "document.getElementById('top').getBoundingClientRect().width") != "384" {
            failed.push(format!("{name}: the page counts {} bytes after the frame went away, and {before} before the script of the frame", count(&h)));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The rectangles and the styles that a page shows for its paragraphs, and what its sheet objects say.
const LOOK: &str = "(() => { const out = []; const walk = (root, tag) => { for (const e of root.querySelectorAll('p, b, i, section')) { const r = e.getBoundingClientRect(), s = getComputedStyle(e); out.push(tag + e.tagName + ':' + [r.x, r.y, r.width, r.height, s.color, s.backgroundColor, s.textShadow, s.marginLeft, s.fontFamily, s.getPropertyValue('--v'), s.getPropertyValue('--reg'), getComputedStyle(e, '::before').content].join(' ')); if (e.shadowRoot) walk(e.shadowRoot, tag + '>'); } }; walk(document, ''); \
    const rules = t => { try { return [...t.cssRules].map(r => r.cssText + (r.styleSheet ? ' [' + rules(r.styleSheet) + ']' : '')).join(' '); } catch (e) { return e.name; } }; \
    out.push('sheets ' + [...document.styleSheets].map(t => (t.ownerNode ? t.ownerNode.tagName : 'none') + ':' + rules(t)).join(' | ')); out.push('adopted ' + document.adoptedStyleSheets.map(rules).join(' | ')); \
    out.push('animations ' + document.getAnimations().map(a => a.animationName || a.transitionProperty || 'script').join()); return out.join('\\n'); })()";

/// A page with each kind of sheet: a `style` element, a `link` to a file of its origin with a chain of imports, a
/// `link` to a file of another origin, an import with a `data:` URL, a sheet of a script, rules of a script in the
/// sheets of a `style` element, of a `link`, and of an import, a sheet in a shadow tree, keyframes, a registered
/// property, and a sheet for another medium.
fn page_with_each_kind(limit: Option<usize>) -> Harness {
    let mut h = empty();
    if let Some(limit) = limit {
        h.page.set_layout_limit(limit);
    }
    let body: String = (0..12).map(|i| format!("<p class='c{i}'>paragraph {i}</p>")).collect();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><style id=s>p {{ margin: 0; color: rgb(1, 2, 3) }} .c0 {{ text-shadow: 1px 1px red }} @keyframes move {{ from {{ margin-left: 10px }} to {{ margin-left: 10px }} }} .c1 {{ animation: move 1000s }} @property --reg {{ syntax: '<length>'; inherits: false; initial-value: 7px }} .c2::before {{ content: 'before' }}</style>\
        <link id=l rel=stylesheet href='/own.css'><link id=x rel=stylesheet href='{B}/other.css'><link rel=stylesheet media=print href='/print.css'>\
        <style id=d>@import url(\"data:text/css,.c5 {{ color: rgb(5, 5, 5) }}\"); @import url(/twice.css); .c6 {{ color: rgb(6, 6, 6) }}</style><style id=e>.c7 {{ color: rgb(7, 7, 7) }}</style>\
        <body>{body}<section id=host></section><b>bold</b></body>")));
    h.net.respond("GET", &format!("{A}/own.css"), css("@import url(/in1.css); .c3 { color: rgb(3, 3, 3); --v: own }"));
    h.net.respond("GET", &format!("{A}/in1.css"), css("@import url(/in2.css) layer(deep); .c3 { background-color: rgb(30, 30, 30) }"));
    h.net.respond("GET", &format!("{A}/in2.css"), css(".c3 { margin-left: 3px } .c4 { margin-left: 4px }"));
    h.net.respond("GET", &format!("{A}/twice.css"), css(".c8 { color: rgb(8, 8, 8) }"));
    h.net.respond("GET", &format!("{A}/print.css"), css("p { color: rgb(99, 99, 99) }"));
    h.net.respond("GET", &format!("{B}/other.css"), css(".c4 { color: rgb(4, 4, 4); font-family: other }"));
    h.page.navigate(&format!("{A}/"));
    for _ in 0..8 {
        h.clock.advance(20.0);
        h.settle();
    }
    eval(&mut h, "var adopted = new CSSStyleSheet(); adopted.replaceSync('.c9 { color: rgb(9, 9, 9) } b { --v: adopted }'); document.adoptedStyleSheets = [adopted]; \
        document.getElementById('e').sheet.insertRule('.c10 { color: rgb(10, 10, 10) }', 1); document.getElementById('l').sheet.insertRule('.c11 { color: rgb(11, 11, 11) }', 1); \
        document.getElementById('d').sheet.cssRules[1].styleSheet.insertRule('.c8 { background-color: rgb(80, 80, 80) }', 1); \
        var inner = new CSSStyleSheet(); inner.replaceSync('i { color: rgb(12, 12, 12) }'); var root = document.getElementById('host').attachShadow({ mode: 'open' }); root.innerHTML = '<style>i { margin-left: 12px } :host { --v: host }</style><i>shadow</i>'; root.adoptedStyleSheets = [inner]; 0");
    run_frames(&mut h, 3);
    h
}

/// The bytes of the media lists of `page_with_each_kind`, at most.
const MEDIA: usize = 1024;

/// The page refuses its own document, which has each kind of sheet. The document then counts almost nothing, its sheet objects
/// have their rules, and after the next change with room it shows what a new page shows.
#[test]
fn a_refused_document_frees_its_sheets_and_shows_again_after_a_change() {
    let mut fresh = page_with_each_kind(None);
    let (want, want_texts, want_count) = (eval(&mut fresh, LOOK), texts(&mut fresh), count(&fresh));
    for part in [".c0", "rgb(3, 3, 3) rgb(30, 30, 30)", "3px", "rgb(4, 4, 4)", "rgb(5, 5, 5)", "rgb(8, 8, 8) rgb(80, 80, 80)", "rgb(9, 9, 9)", "rgb(10, 10, 10)", "rgb(11, 11, 11)", "rgb(12, 12, 12)", "12px", "7px", "\"before\"", "animations move", "SecurityError", "host", "adopted"] {
        assert!(want.contains(part), "{part}: {want}");
    }
    assert_eq!(ends(&mut fresh), [""; 0]);
    // What the sheet objects say does not need the parsed sheets.
    let sheets = |look: &str| look.lines().filter(|l| l.starts_with("sheets ") || l.starts_with("adopted ")).collect::<Vec<_>>().join("\n");
    for (name, refuse, back) in [
        ("a small limit", "", ""),
        ("a large sheet in a style element", "var big = document.createElement('style'); big.textContent = BIG; document.head.appendChild(big);", "big.remove();"),
        ("a large sheet of a script", "var big = new CSSStyleSheet(); big.replaceSync(BIG); document.adoptedStyleSheets = [adopted, big];", "document.adoptedStyleSheets = [adopted];"),
        ("large rules of a script", "var e = document.getElementById('e').sheet; for (let i = 0; i < 60; i++) e.insertRule('.big' + i + ' { --big: ' + 'x'.repeat(100000) + ' }', 2);", "for (let i = 0; i < 60; i++) e.deleteRule(2);"),
        ("many elements", "var many = document.body.appendChild(document.createElement('div')); many.innerHTML = '<span style=\"text-shadow: 1px 1px red, 2px 2px blue\">s</span>'.repeat(6000);", "many.remove();"),
    ] {
        let mut h = page_with_each_kind(Some(4 << 20));
        assert_eq!((eval(&mut h, LOOK), texts(&mut h), count(&h)), (want.clone(), want_texts.clone(), want_count), "{name}");
        eval(&mut h, &format!("const BIG = {:?}; 0", large(5000)));
        if refuse.is_empty() {
            h.page.set_layout_limit(want_count / 2);
            eval(&mut h, "document.body.appendChild(document.createElement('u')); 0");
        } else {
            eval(&mut h, &format!("{refuse} 0"));
        }
        run_frames(&mut h, 3);
        let (found, refused) = (ends(&mut h), count(&h));
        assert_eq!(found, [format!("{A}/")], "{name}");
        // The document counts no style, no result of the layout, and no value of a sheet. The slots of the sheets keep the
        // media lists of the elements and of the `@import` rules.
        assert!(refused <= MEDIA, "{name}: {refused}");
        // The scripts run, and the objects of the CSSOM answer without a parsed sheet.
        let look = eval(&mut h, LOOK);
        if refuse.is_empty() {
            assert_eq!(sheets(&look), sheets(&want), "{name}");
        }
        assert!(look.contains("P:0 0 0 0 "), "{name}: {look}");
        assert_eq!(eval(&mut h, "var t = document.getElementById('s').sheet; t.insertRule('.late { color: red }', 0); t.deleteRule(0); CSS.registerProperty({ name: '--late', syntax: '<length>', inherits: false, initialValue: '1px' }); \
            [t.cssRules.length, t.cssRules[0].cssText, document.getElementById('l').sheet.cssRules[1].cssText, document.getElementById('d').sheet.cssRules[1].styleSheet.cssRules.length, getComputedStyle(document.querySelector('p')).color, document.querySelector('p').offsetWidth, document.querySelector('.c1').getAnimations().length >= 0].join('|')"),
            "6|p { margin: 0px; color: rgb(1, 2, 3); }|.c11 { color: rgb(11, 11, 11); }|2||0|true", "{name}");
        run_frames(&mut h, 3);
        assert_eq!((ends(&mut h), count(&h)), (vec![], refused), "{name}");
        // The page tries again after the change that makes room.
        if back.is_empty() {
            h.page.set_layout_limit(4 << 20);
            eval(&mut h, "document.querySelector('u').remove(); 0");
        } else {
            eval(&mut h, &format!("{back} 0"));
        }
        run_frames(&mut h, 3);
        h.page.gc();
        assert_eq!((eval(&mut h, LOOK), texts(&mut h), ends(&mut h)), (want.clone(), want_texts.clone(), vec![]), "{name}");
        assert!(count(&h).abs_diff(want_count) <= 1024, "{name}: the page counts {} bytes, and a new page counts {want_count}", count(&h));
    }
}

/// A script inserts 1000 rules into two sheets of a document while the page refuses the document, and it reads and
/// deletes rules between them. The rule objects keep their texts and their order, and the document shows the rules
/// after it comes back.
#[test]
fn the_rules_of_a_script_keep_their_texts_while_the_document_is_refused() {
    let html = "<!doctype html><style id=s>p { margin: 0 } .first { color: rgb(1, 1, 1) }</style><link id=l rel=stylesheet href='/own.css'><body><p class=first>one</p><p id=q>two</p></body>";
    let script = "var s = document.getElementById('s').sheet, l = document.getElementById('l').sheet, a = new CSSStyleSheet(), kept = [s.cssRules, s.cssRules[1], l.cssRules[0]], model = { s: ['p { margin: 0px; }', '.first { color: rgb(1, 1, 1); }'], l: ['.file { color: rgb(2, 2, 2); }'], a: [] }, bad = []; document.adoptedStyleSheets = [a]; \
        function step(i) { for (const [name, sheet] of [['s', s], ['l', l], ['a', a]]) { const m = model[name], at = (i * 7) % (m.length + 1), text = '.r' + name + i + ' { margin-left: ' + i + 'px; }'; \
            if (sheet.insertRule(text, at) != at) bad.push('index ' + name + i); m.splice(at, 0, text); \
            if (i % 5 == 4 && m.length > 3) { const d = (i * 3) % m.length; sheet.deleteRule(d); m.splice(d, 1); } \
            if (i % 50 == 0) { const got = [...sheet.cssRules].map(r => r.cssText); if (got.join('|') != m.join('|')) bad.push('rules ' + name + i); } \
            if (sheet.cssRules.length != m.length || sheet.cssRules[at % m.length].cssText != m[at % m.length]) bad.push('read ' + name + i); } } \
        function check() { for (const [name, sheet] of [['s', s], ['l', l], ['a', a]]) if ([...sheet.cssRules].map(r => r.cssText).join('|') != model[name].join('|')) bad.push('end ' + name); \
            if (kept[0] !== s.cssRules || kept[1].cssText != '.first { color: rgb(1, 1, 1); }' || kept[2].cssText != '.file { color: rgb(2, 2, 2); }') bad.push('kept'); return bad.join(); } 0";
    let run = |refuse: bool| {
        let mut h = empty();
        h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(html));
        h.net.respond("GET", &format!("{A}/own.css"), css(".file { color: rgb(2, 2, 2) }"));
        h.page.navigate(&format!("{A}/"));
        for _ in 0..6 {
            h.clock.advance(20.0);
            h.settle();
        }
        eval(&mut h, script);
        let steady = count(&h);
        if refuse {
            h.page.set_layout_limit(steady / 2);
            eval(&mut h, "document.body.appendChild(document.createElement('u')); 0");
            run_frames(&mut h, 2);
            assert_eq!((ends(&mut h), count(&h)), (vec![format!("{A}/")], 0));
        }
        for round in 0..10 {
            eval(&mut h, &format!("for (let i = {}; i < {}; i++) step(i); 0", round * 100, round * 100 + 100));
            run_frames(&mut h, 1);
            if refuse {
                // Each round is a change, so the page tried again, and the document still does not fit.
                assert_eq!((ends(&mut h), count(&h), eval(&mut h, "document.getElementById('q').offsetWidth")), (vec![], 0, "0".to_string()), "round {round}");
            }
        }
        assert_eq!(eval(&mut h, "check()"), "");
        if refuse {
            h.page.set_layout_limit(64 << 20);
            eval(&mut h, "document.querySelector('u').remove(); 0");
            run_frames(&mut h, 2);
        }
        assert_eq!((eval(&mut h, "check()"), ends(&mut h)), (String::new(), vec![]));
        // The paragraph has the margin of the last rule of each sheet that matches it.
        eval(&mut h, "document.getElementById('q').className = 'rs999 rl998 ra997'; 0");
        run_frames(&mut h, 2);
        (eval(&mut h, "[getComputedStyle(document.getElementById('q')).marginLeft, document.getElementById('q').getBoundingClientRect().x, s.cssRules.length, l.cssRules.length, a.cssRules.length, getComputedStyle(document.querySelector('.first')).color].join()"), count(&h))
    };
    let (plain, refused) = (run(false), run(true));
    assert!(plain.0.starts_with("997px,1005,802,801,800,rgb(1, 1, 1)"), "{plain:?}");
    assert_eq!(refused.0, plain.0);
    assert!(refused.1.abs_diff(plain.1) <= 1024, "{refused:?} {plain:?}");
}

/// A refused document with large sheets and an animation of CSS: the page parses no sheet in 300 frames without a
/// change. One change of the document starts one pass, which parses each sheet at most one time.
#[test]
fn a_refused_document_parses_no_sheet_in_a_frame_without_a_change() {
    let sheets: String = (0..8).map(|i| format!("<style>{}</style>", large(400).replace("--v", &format!("--s{i}v")))).collect();
    let mut h = empty();
    h.page.set_layout_limit(1 << 20);
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><style>@keyframes move {{ from {{ margin-left: 0 }} to {{ margin-left: 50px }} }} p {{ animation: move 1s infinite alternate; transition: color 1s }}</style><link rel=stylesheet href='/own.css'>{sheets}<body><p>text</p><script>setInterval(() => {{ window.ticks = (window.ticks || 0) + 1; }}, 20);</script></body>")));
    h.net.respond("GET", &format!("{A}/own.css"), css(&large(100)));
    h.page.navigate(&format!("{A}/"));
    for _ in 0..8 {
        h.clock.advance(20.0);
        h.settle();
        h.page.display_list();
    }
    assert_eq!((ends(&mut h), count(&h)), (vec![format!("{A}/")], 0));
    let before = gloria::work::sheets();
    let start = std::time::Instant::now();
    run_frames(&mut h, 300);
    let (parsed, time) = (gloria::work::sheets() - before, start.elapsed());
    eprintln!("300 frames of a refused document: {parsed} parses, {time:?}");
    assert_eq!(parsed, 0);
    // The timers of the document ran in these frames.
    assert!(eval(&mut h, "window.ticks").parse::<usize>().unwrap() > 200);
    // A read of the layout and of a style in a task is no change.
    let before = gloria::work::sheets();
    eval(&mut h, "for (let i = 0; i < 100; i++) { document.body.offsetWidth; getComputedStyle(document.body).color; document.styleSheets[0].cssRules.length; } 0");
    run_frames(&mut h, 3);
    assert_eq!(gloria::work::sheets() - before, 0);
    // A change starts one pass. It parses the sheets in the order of the document until one does not fit: the first
    // sheet, the file, and at most three of the sheets of 400 KB.
    for change in ["document.body.appendChild(document.createElement('p'))", "document.querySelector('p').className = 'k'", "document.head.appendChild(document.createElement('style')).textContent = 'p { color: red }'"] {
        let before = gloria::work::sheets();
        eval(&mut h, &format!("for (let i = 0; i < 50; i++) {{ {change}; document.body.offsetWidth; }} 0"));
        run_frames(&mut h, 5);
        let parsed = gloria::work::sheets() - before;
        assert!((1..=5).contains(&parsed), "{change}: {parsed} parses");
        assert_eq!((ends(&mut h), count(&h)), (vec![], 0), "{change}");
    }
    // The sheets go away, and the document shows.
    eval(&mut h, "for (const s of [...document.querySelectorAll('style')].slice(1)) s.remove(); 0");
    run_frames(&mut h, 3);
    assert_eq!((ends(&mut h), eval(&mut h, "document.querySelector('p').getBoundingClientRect().width > 300")), (vec![], "true".to_string()));
}

/// A document near the limit gets a new sheet in the place of an old one of the same size. The two do not fit
/// together beside the results of the layout. The page frees the old sheet and the old results before the parser
/// reads the new sheet (`Core::make_room`), and the host gets no event. On the base of this file, the page refused
/// the document.
#[test]
fn a_sheet_that_fits_only_without_the_old_results_gives_no_refusal() {
    let body: String = (0..300).map(|i| format!("<p class='a{i}'>text {i}</p>")).collect();
    let sheet = |k: usize| large(300).replace("{ --v", &format!("{{ margin-left: {k}px; --v"));
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><style id=s>{}</style><body>{body}</body>", sheet(1))));
    h.page.navigate(&format!("{A}/"));
    for _ in 0..6 {
        h.clock.advance(20.0);
        h.settle();
    }
    // The first read of a rectangle makes the page keep its boxes.
    eval(&mut h, "document.querySelector('.a7').getBoundingClientRect().x");
    run_frames(&mut h, 2);
    let steady = count(&h);
    eval(&mut h, &format!("var sheets = [{:?}, {:?}], adopted = new CSSStyleSheet(), scrolls = 0; addEventListener('scroll', () => scrolls++); scrollTo(0, 500); 0", sheet(2), sheet(3)));
    run_frames(&mut h, 2);
    // Room for the results and for one half of a second sheet.
    h.page.set_layout_limit(steady + 150_000);
    for (i, change) in ["document.getElementById('s').textContent = sheets[0]", "var n = document.createElement('style'); n.textContent = sheets[1]; document.head.appendChild(n); document.getElementById('s').remove()", "adopted.replaceSync(sheets[0]); document.adoptedStyleSheets = [adopted]; n.remove()", "adopted.replaceSync(sheets[1])"].into_iter().enumerate() {
        eval(&mut h, &format!("{change}; 0"));
        run_frames(&mut h, 2);
        let margin = eval(&mut h, "getComputedStyle(document.querySelector('.a7')).marginLeft + ' ' + document.querySelector('.a7').getBoundingClientRect().x");
        assert_eq!((ends(&mut h), margin), (vec![], format!("{}px {}", [2, 3, 2, 3][i], [10, 11, 10, 11][i])), "{change}");
        // The page keeps its scroll offset.
        assert_eq!(eval(&mut h, "scrollY + ',' + scrolls"), "500,1", "{change}");
        assert!(count(&h).abs_diff(steady) <= 4096, "{change}: {} {steady}", count(&h));
    }
    // A script that reads the layout in the task of the change gets the new layout too.
    assert_eq!(eval(&mut h, "adopted.replaceSync(sheets[0]); document.querySelector('.a7').getBoundingClientRect().x"), "10");
    assert_eq!(ends(&mut h), [""; 0]);
}

/// The default limits. A frame of another origin loads 10 sheets whose values count 32 MiB each: 320 MiB, and the
/// layout limit is 256 MiB. The page refuses the frame, the count stays below the half of the foreign documents, and
/// the document of the page shows.
#[test]
fn ten_large_sheets_of_a_foreign_frame_do_not_end_the_page_with_the_default_limits() {
    // A debug build needs minutes for 320 MB of CSS.
    if cfg!(debug_assertions) || std::env::var_os("GLORIA_GC_STRESS").is_some() {
        return;
    }
    let mut h = empty();
    // The subject is the layout limit. The text of the files counts in the Blob budget, and the foreign documents have
    // 128 MiB of its default: the frame gets room for the text of the 10 files.
    h.page.set_blob_limit(1 << 30);
    let links: String = (0..10).map(|i| format!("<link rel=stylesheet href='/big{i}.css'>")).collect();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body><p id=top>top</p><iframe id=f src='{B}/f'></iframe></body>")));
    h.net.respond("GET", &format!("{B}/f"), ScriptedResponse::html(&format!("<!doctype html>{links}<body><p>frame</p></body>")));
    let value = "x".repeat(1 << 20);
    for i in 0..10 {
        let text: String = (0..32).map(|k| format!(".a{k} {{ --v{i}-{k}: {value} }} ")).collect();
        h.net.respond("GET", &format!("{B}/big{i}.css"), css(&text));
    }
    let start = std::time::Instant::now();
    h.page.navigate(&format!("{A}/"));
    let mut most = 0;
    for _ in 0..40 {
        h.clock.advance(20.0);
        h.settle();
        h.page.display_list();
        most = most.max(count(&h));
    }
    let found = ends(&mut h);
    let width = eval(&mut h, "document.body.appendChild(document.createElement('p')).textContent = 'new'; [document.getElementById('top').getBoundingClientRect().width, document.body.lastChild.getBoundingClientRect().width].join()");
    let shown = texts(&mut h);
    eprintln!("10 sheets of 32 MiB in a foreign frame: the largest count after a task is {most}, the count at the end is {}, refusals {found:?}, {:?}", count(&h), start.elapsed());
    assert_eq!((found, width.as_str(), shown), (vec![format!("{B}/f")], "384,384", vec!["new".to_string(), "top".to_string()]));
    assert!(most <= (128 << 20) + (64 << 10) && count(&h) < 64 << 10, "{most} {}", count(&h));
    assert_eq!(ends(&mut h), [""; 0]);
}

/// The parser of a `style` attribute stops when the document has no room for one more value. The cascade drops the
/// value that an important declaration of a sheet replaces, so the counter has room again. A script that reads the
/// style of the element gets all declarations of the attribute, or no value and a refusal: it never gets a style
/// without the declarations after the stop.
#[test]
fn a_style_attribute_that_the_parser_cut_gives_no_style() {
    let run = |limit: Option<usize>, hidden: bool| {
        let mut h = empty();
        if let Some(limit) = limit {
            h.page.set_layout_limit(limit);
        }
        let outer = if hidden { "display: none" } else { "" };
        h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><style>* {{ --junk: none !important }}</style><body><p>shown</p><div style='{outer}'><p id=t style='--junk: {}; margin-left: 100px'>target</p></div></body>", "x".repeat(300_000))));
        h.page.navigate(&format!("{A}/"));
        run_frames(&mut h, 6);
        let value = eval(&mut h, "getComputedStyle(document.getElementById('t')).marginLeft");
        run_frames(&mut h, 3);
        (value, ends(&mut h), h.texts().iter().any(|t| t == "shown"))
    };
    for hidden in [false, true] {
        let plain = run(None, hidden);
        assert_eq!(plain, ("100px".to_string(), vec![], true), "{hidden}");
        for limit in [20_000, 60_000, 150_000, 290_000] {
            let got = run(Some(limit), hidden);
            assert!(got == plain || (got.0.is_empty() && got.1 == [format!("{A}/")] && !got.2), "limit {limit}, in a hidden element {hidden}: {got:?}");
        }
    }
}

/// The page keeps the text of the file of a sheet, also of a file that the document must not read. The text counts in
/// the Blob budget, and the foreign documents hold at most one half of it. A file without room does not load: its
/// `link` element gets an `error` event, and the page does not keep the bytes. The document of the page has the
/// other half for its own files.
#[test]
fn the_text_of_a_sheet_file_counts_in_the_blob_budget() {
    const LIMIT: usize = 1 << 20;
    for origin in [B, "http://c.test"] {
        let mut h = empty();
        h.page.set_blob_limit(LIMIT);
        let links: String = (0..10).map(|i| format!("<link rel=stylesheet href='{origin}/part{i}.css' onload='parent.postMessage(\"load\", \"*\")' onerror='parent.postMessage(\"error\", \"*\")'>")).collect();
        h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><script>var got = []; onmessage = e => got.push(e.data);</script><body><p id=top>top</p><iframe id=f src='{B}/f'></iframe></body>")));
        h.net.respond("GET", &format!("{B}/f"), ScriptedResponse::html(&format!("<!doctype html>{links}<body><p class=a0>frame</p></body>")));
        h.net.respond("GET", &format!("{A}/own.css"), css(&format!("/* {} */ #top {{ margin-left: 7px }}", "x".repeat(400_000))));
        h.net.respond("GET", &format!("{A}/large.css"), css(&format!("/* {} */ #top {{ margin-left: 9px }}", "x".repeat(700_000))));
        for i in 0..10 {
            h.net.respond("GET", &format!("{origin}/part{i}.css"), css(&format!("/* {} */ .a0 {{ margin-left: {}px }}", "x".repeat(150_000), i + 1)));
        }
        h.page.navigate(&format!("{A}/"));
        run_frames(&mut h, 12);
        // Three files of 150 KB fit in the half of 512 KiB.
        assert_eq!(eval(&mut h, "got.join()"), "load,load,load,error,error,error,error,error,error,error", "{origin}");
        assert_eq!(h.page.eval_in_frame(0, "getComputedStyle(document.querySelector('p')).marginLeft").unwrap(), "3px", "{origin}");
        let held = h.page.blob_memory();
        assert!(held > 450_000 && held <= LIMIT / 2, "{origin}: {held}");
        // The document of the page loads a file of 400 KB, and a file of 700 KB does not fit beside the rest.
        eval(&mut h, "for (const name of ['own', 'large']) { const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = '/' + name + '.css'; l.onload = () => got.push(name + ' load'); l.onerror = () => got.push(name + ' error'); document.head.appendChild(l); } 0");
        run_frames(&mut h, 6);
        assert_eq!(eval(&mut h, "got.slice(10).sort().join() + ' ' + getComputedStyle(document.getElementById('top')).marginLeft"), "large error,own load 7px", "{origin}");
        assert!(h.page.blob_memory() <= LIMIT, "{origin}: {}", h.page.blob_memory());
        // The text goes away with its `link` element.
        h.page.eval_in_frame(0, "for (const l of [...document.querySelectorAll('link')]) l.remove(); 0").unwrap();
        run_frames(&mut h, 3);
        assert!(h.page.blob_memory() < 450_000, "{origin}: {}", h.page.blob_memory());
        assert_eq!(ends(&mut h), [""; 0], "{origin}");
    }
}
