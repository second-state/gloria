//! Formulas with percentages, `::first-line`, highlights, anchors, breaks, and `text-box-trim`: the attack tests of an
//! independent review. `ranges_review.rs` has the attack tests of the live ranges.

mod common;

use common::{empty, harness, Harness};
use gloria::host::ScriptedResponse;
use std::time::{Duration, Instant};

const A: &str = "http://a.test";
const B: &str = "http://b.test";

fn eval(h: &mut Harness, js: &str) -> String {
    h.page.eval(js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

fn eval_frame(h: &mut Harness, js: &str) -> String {
    h.page.eval_in_frame(0, js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

/// A page with a style sheet and a body. The result has the time of the update.
fn styled(css: &str, body: &str) -> (Harness, Duration) {
    let mut h = harness("<!DOCTYPE html><style id=st></style><body></body>");
    eval(&mut h, &format!("document.getElementById('st').textContent = {css:?}; 0"));
    let start = Instant::now();
    eval(&mut h, &format!("document.body.innerHTML = {body:?}; 0"));
    h.settle();
    (h, start.elapsed())
}

/// A page at `http://a.test/` with a frame of `http://b.test`.
fn framed(page: &str, frame: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html>{page}<iframe src='{B}/frame'></iframe>")));
    h.net.respond("GET", &format!("{B}/frame"), ScriptedResponse::html(&format!("<!doctype html>{frame}")));
    h.page.navigate(&format!("{A}/"));
    for _ in 0..6 {
        h.clock.advance(20.0);
        h.settle();
    }
    h
}

/// The limit of a time. The code of a debug build is many times slower, and a test with GC stress has no limit.
fn limit(seconds: u64) -> Duration {
    if std::env::var_os("GLORIA_GC_STRESS").is_some() {
        return Duration::MAX;
    }
    Duration::from_secs(seconds * if cfg!(debug_assertions) { 20 } else { 1 })
}

/// The lengths of a page had their formulas in one table for all documents: a frame removed them.
#[test]
fn a_frame_cannot_take_the_formulas_of_the_page() {
    let mut h = framed("<style>p { width: calc(abs(10% - 5px) + 100px) }</style><body style='margin:0; width:300px'><p id=p>x</p><b id=b></b>", "<body></body>");
    let read = "document.getElementById('p').getBoundingClientRect().width + ' ' + getComputedStyle(document.getElementById('p')).maxWidth";
    assert_eq!(eval(&mut h, read), "125 none");
    for round in 0..4 {
        eval_frame(&mut h, &format!("document.body.innerHTML = Array.from({{length: 8000}}, (_, i) => `<i style=\"width: calc(abs(${{i}}px - 5%) + {round}px)\"></i>`).join(''); document.body.offsetWidth"));
        h.settle();
    }
    // A layout without new styles for the paragraph.
    eval(&mut h, "document.getElementById('b').textContent = 'new'; 0");
    assert_eq!(eval(&mut h, read), "125 none");
}

/// A document with many formulas lost the first ones, and each new formula needed a search in all of them.
#[test]
fn a_document_with_many_formulas_keeps_them() {
    let body: String = (0..40_000).map(|i| format!("<i style='display:block;width:calc(abs({i}px - 5%) + 1px)'></i>")).collect();
    let (mut h, time) = styled("body { margin: 0; width: 200px }", &body);
    assert_eq!(eval(&mut h, "const l = document.querySelectorAll('i'); [0, 1, 20000, 39999].map((i) => l[i].offsetWidth).join()"), "11,10,19991,39990");
    assert!(time < limit(5), "{time:?}");
}

/// A length owns its formula, so the memory of the formulas counts for the document that has them: above the limit the
/// document shows nothing, and a frame cannot use the part of the page.
#[test]
fn the_memory_of_formulas_is_in_the_layout_limit() {
    let sides = ["top", "right", "bottom", "left"];
    let long = format!("calc(abs(1px - 5%){})", " + abs(2px - 5%)".repeat(39));
    let css = sides.iter().map(|s| format!("padding-{s}:{long};margin-{s}:{long};{s}:{long};")).collect::<String>();
    // The peak has the styles of the elements in a layout pass.
    let memory = |css: &str| {
        let (mut h, _) = styled(&format!("i {{ {css} }}"), &"<i></i>".repeat(1000));
        eval(&mut h, "document.body.offsetWidth");
        h.page.layout_memory().1
    };
    let (with, without) = (memory(&css), memory("padding: 1px; margin: 1px; top: 1px; left: 1px"));
    // 12 formulas for each element, each with 40 functions of 4 parts.
    assert!(with > without + 1000 * 12 * 40 * 4 * 32, "{with} {without}");
}

/// The lengths between two large formulas have a formula that is too large: the length was zero.
#[test]
fn a_transition_between_large_formulas_is_not_zero() {
    let large = |n: usize| format!("calc(abs({n}px - 5%){})", " + abs(200px - 5%)".repeat(45));
    let (mut h, _) = styled("i { display: block; transition: width 1s linear }", "<i id=i></i>");
    eval(&mut h, &format!("var i = document.getElementById('i'); i.style.width = '{}'; i.offsetWidth", large(100)));
    eval(&mut h, &format!("i.style.width = '{}'; i.offsetWidth", large(400)));
    h.clock.advance(300.0);
    h.settle();
    let width: f64 = eval(&mut h, "i.offsetWidth").parse().unwrap();
    assert!(width > 5000.0, "{width}");
}

/// Each start of a transition before the end of the last one makes the formula larger.
#[test]
fn a_transition_that_starts_again_and_again_ends() {
    let (mut h, _) = styled("i { display: block; transition: width 1s linear }", "<i id=i></i>");
    eval(&mut h, "var i = document.getElementById('i'); i.style.width = 'calc(abs(100px - 5%))'; i.offsetWidth");
    let start = Instant::now();
    for n in 0..200 {
        eval(&mut h, &format!("i.style.width = 'calc(abs({}px - 5%) + 100px)'; i.offsetWidth", 500 + n));
        h.clock.advance(50.0);
        h.settle();
        let width: f64 = eval(&mut h, "i.offsetWidth").parse().unwrap();
        assert!(width > 20.0, "{n}: {width}");
    }
    assert!(start.elapsed() < limit(5));
}

/// A property without negative values keeps them out of a formula too.
#[test]
fn a_formula_gives_no_negative_padding() {
    let (mut h, _) = styled("body { margin: 0; width: 200px } i { display: block; padding: calc(abs(5% - 1px) - 100px); width: calc(abs(5% - 1px) - 100px); height: 10px; min-width: calc(abs(5% - 1px) - 100px); border-radius: calc(abs(5% - 1px) - 100px); column-gap: calc(abs(5% - 1px) - 100px) } b { display: flex; gap: calc(abs(5% - 1px) - 100px) } b > u { width: 10px; flex: none }", "<i></i><b><u></u><u id=u></u></b>");
    assert_eq!(eval(&mut h, "const r = document.querySelector('i').getBoundingClientRect(); [r.x, r.y, r.width, r.height, document.getElementById('u').offsetLeft].join()"), "0,0,0,10,10");
}

/// The time that a loop of a script takes until its 20 million steps end. The interpreter alone needs less than 0.2 seconds.
fn drain(css: &str, body: &str, setup: &str, each: &str) -> Duration {
    let (mut h, _) = styled(css, body);
    eval(&mut h, &format!("{setup}; 0"));
    h.page.set_step_budget(if cfg!(debug_assertions) { 2_000_000 } else { 20_000_000 });
    let start = Instant::now();
    let out = h.page.eval(&format!("for (;;) {{ {each} }}"));
    assert_eq!(out.unwrap_err().to_string(), "the task stopped", "{each}");
    start.elapsed()
}

/// Each of these calls needed up to 10 milliseconds and counted as a few steps: a loop ran for minutes or for hours.
#[test]
fn the_work_of_a_layout_and_of_a_text_counts() {
    if std::env::var_os("GLORIA_GC_STRESS").is_some() {
        return;
    }
    let marks = "var r = new Range(); r.selectNodeContents(p); CSS.highlights.set('a', new Highlight(r))";
    for (body, setup, each) in [
        (format!("<p id=p>{}</p>", "word ".repeat(20_000)), marks, "CSS.highlights.highlightsFromPoint(5, 5)"),
        ("<textarea id=t style='width:10px'></textarea>".to_string(), "t.value = 'word '.repeat(20000)", "t.scrollTop"),
        ("<textarea id=t wrap=off style='width:100px'></textarea>".to_string(), "t.value = 'word '.repeat(20000)", "t.scrollHeight"),
        ("<p>one <b>two</b> three</p>".repeat(1000), "var n = 0", "document.body.style.width = 300 + n++ % 100 + 'px'; document.body.offsetHeight"),
        ("<p>one <b>two</b> three</p>".repeat(1000), "var n = 0", "document.body.style.color = n++ % 2 ? 'red' : 'blue'; getComputedStyle(document.body.lastChild).color"),
    ] {
        let t = drain("::highlight(a) { color: red }", &body, setup, each);
        println!("{each} {t:?}");
        assert!(t < limit(15), "{each}: {t:?}");
    }
}

/// Each lookup of an anchor read the list of all anchors, and each containing block copied the list.
#[test]
fn many_anchors_and_many_boxes() {
    let many = if cfg!(debug_assertions) { 500 } else { 8000 };
    let css: String = (0..many).map(|i| format!("#a{i}{{anchor-name:--a{i}}}#b{i}{{position:absolute;left:anchor(--a{i} right,0px);top:anchor(--a{i} top,0px)}}")).collect();
    let body: String = (0..many).map(|i| format!("<p id=a{i}>x</p><i id=b{i}>y</i>")).collect();
    let sum = "calc(0px".to_string() + &" + anchor(--x right,0px)".repeat(80) + ")";
    let options = vec!["flip-inline"; 60].join(",");
    let anchors = "<p style='anchor-name:--x'>x</p>".repeat(many / 2);
    for (what, css, body) in [
        ("names", css.as_str(), body),
        ("containing blocks", "", anchors.clone() + &"<div style='position:fixed'><i style='position:fixed;left:anchor(--x right,0px)'>y</i></div>".repeat(many / 2)),
        ("functions", "", anchors.clone() + &format!("<i style='position:absolute;left:{sum};right:{sum};top:0;margin-left:0;position-try-fallbacks:{options}'>y</i>").repeat(many / 20)),
        ("nested", "", anchors + &"<div style='position:fixed;left:anchor(--x right,0px)'>".repeat(200)),
    ] {
        let (_, t) = styled(css, &body);
        assert!(t < limit(8), "{what}: {t:?}");
    }
}

/// The last anchor in tree order wins, also if it is in another containing block, and `anchor-scope` and a shadow tree limit a name.
#[test]
fn the_anchor_that_a_name_finds() {
    let css = "body { margin: 0 } p, b, i { display: block; margin: 0; height: 10px } .x { anchor-name: --x } i { position: absolute; top: anchor(--x bottom, 999px) } .s { anchor-scope: --x }";
    let body = "<p class=x></p><p class=x></p><i id=a></i><div class=s><p class=x></p><i id=b></i></div><div style='position:fixed;top:100px;height:50px'><p class=x></p><i style='position:fixed' id=d></i></div><div id=h><template shadowrootmode=open><p></p></template></div>";
    let (mut h, _) = styled(css, "");
    eval(&mut h, &format!("document.body.setHTMLUnsafe({body:?}); h.shadowRoot.innerHTML = '<style>p {{ anchor-name: --x; margin: 0; height: 10px }} i {{ position: absolute; top: anchor(--x bottom, 999px) }}</style><p></p><i></i>'; 0"));
    h.settle();
    let tops = eval(&mut h, "[a, b, d, h.shadowRoot.querySelector('i')].map((e) => Math.round(e.getBoundingClientRect().top)).join()");
    assert_eq!(tops, "20,30,110,40");
}

/// 2000 ranges at the end of a list with 20000 children: each paint searched the index of a child for each range.
#[test]
fn many_highlights_in_a_long_list() {
    let (nodes, ranges, paints) = if cfg!(debug_assertions) { (1000, 200, 2) } else { (20_000, 2000, 20) };
    let setup = format!("var p = document.createElement('p'); for (let i = 0; i < {nodes}; i++) p.append(document.createElement('b')); document.body.append(p); var h = new Highlight(), at = {nodes} - 100");
    for range in ["new Range(); r.setStart(p, at); r.setEnd(p, at + 1)", "new StaticRange({startContainer: p, startOffset: at, endContainer: p, endOffset: at + 1})"] {
        let (mut h, _) = styled("::highlight(a) { color: red }", "");
        eval(&mut h, &format!("{setup}; for (let i = 0; i < {ranges}; i++) {{ const r = {range}; h.add(r); }} CSS.highlights.set('a', h); 0"));
        let start = Instant::now();
        for i in 0..paints {
            eval(&mut h, &format!("p.lastChild.remove(); h.priority = {i}; 0"));
            h.clock.advance(20.0);
            h.settle();
        }
        let t = start.elapsed();
        assert!(t < limit(10), "{range} {t:?}");
    }
}

/// A name that is too long for Rust changed the numbers of the highlights: a script got another highlight, or an error.
#[test]
fn a_highlight_with_a_long_name_keeps_the_numbers() {
    let (mut h, _) = styled("body { margin: 0 }", "<p id=p style='margin:0'>one two</p>");
    let code = "var range = (a, b) => { const r = new Range(); r.setStart(p.firstChild, a); r.setEnd(p.firstChild, b); return r; };
      var first = new Highlight(range(0, 7)), second = new Highlight(range(0, 7), range(0, 7)), third = new Highlight(range(4, 7));
      CSS.highlights.set('x'.repeat(2000), first); CSS.highlights.set('b', second); CSS.highlights.set('c', third);
      CSS.highlights.highlightsFromPoint(2, 5).map((r) => [r.highlight === first, r.highlight === second, r.ranges.length]).join('|')";
    assert_eq!(eval(&mut h, code), "false,true,2|true,false,1");
}

/// Values that run a script during a call, a wrong `this`, proxies, and built-in objects that the page changed.
#[test]
fn the_bindings_of_highlights() {
    let (mut h, _) = styled("body { margin: 0 }", "<p id=p style='margin:0'>one two</p><div id=s></div>");
    let code = "var log = [], r = new Range(); r.selectNodeContents(p); var hi = new Highlight(r), reg = CSS.highlights, tries = {
        add: () => Highlight.prototype.add.call({}, r), proxy: () => Highlight.prototype.add.call(new Proxy(hi, {}), r), inherit: () => Object.create(hi).size, size: () => Object.getOwnPropertyDescriptor(Highlight.prototype, 'size').get.call(new Set()),
        range: () => new Highlight(new Proxy(r, {})), range2: () => hi.add({startContainer: p}), set: () => reg.set('a', new Proxy(hi, {})), set2: () => HighlightRegistry.prototype.set.call({}, 'a', hi), make: () => new HighlightRegistry(), from: () => HighlightRegistry.prototype.highlightsFromPoint.call(new Proxy(reg, {}), 1, 1), roots: () => reg.highlightsFromPoint(1, 1, {shadowRoots: [document]}), type: () => hi.type = Symbol(), entries: () => HighlightRegistry.prototype.entries.call(new Map()) };
      for (const k in tries) { try { tries[k](); log.push(k); } catch (e) { if (!(e instanceof TypeError)) log.push(k + e); } } log.join()";
    assert_eq!(eval(&mut h, code), "");
    let code = "reg.set('a', hi); var hits = (l) => l.map((x) => (x.highlight === hi) + ':' + x.ranges.map((y) => y === r).join('+')).join();
      var during = hits(reg.highlightsFromPoint({valueOf() { reg.clear(); return 1; }}, {valueOf() { reg.set('b', new Highlight()); reg.set('c', hi); return 1; }}, {get shadowRoots() { hi.add(new Range()); return []; }}));
      var itself = []; for (const x of hi) { itself.push(1); if (itself.length < 10) { hi.delete(x); hi.add(x); } } reg.forEach((v, k) => { if (reg.size < 10) reg.set(k + 'x', v); }); [during, itself.length, reg.size].join('|')";
    assert_eq!(eval(&mut h, code), "true:true|11|10");
    let code = "for (const C of [Set, Map, Array]) for (const k of ['forEach', 'values', 'keys', 'entries', 'has', 'get', 'set', 'add', 'map', 'push', Symbol.iterator]) if (k in C.prototype) C.prototype[k] = () => { throw new Error('changed ' + String(k)); };
      hi.add(new Range()); var l = reg.highlightsFromPoint(1, 1); l.length + ' ' + l[0].ranges.length + ' ' + (l[0].highlight === hi)";
    assert_eq!(eval(&mut h, code), "5 1 true");
    h.settle();
}

/// A document of another origin sees no highlight, no range, and no anchor of the page, and the page sees none of it.
#[test]
fn the_highlights_and_the_anchors_of_a_frame() {
    let css = "<style>body { margin: 0 } p { margin: 0; anchor-name: --same } ::highlight(h) { color: red } i { position: absolute; left: anchor(--SIDE right, 7px) }</style>";
    let frame = css.replace("SIDE", "page") + "<p id=p>in the frame</p><i id=i>x</i><script>var r = new Range(); r.selectNodeContents(p); CSS.highlights.set('h', new Highlight(r))</script>";
    let page = css.replace("SIDE", "frame") + "<style>iframe { position: absolute; left: 0; top: 0; border: 0 } .page { anchor-name: --page; width: 50px }</style><p id=p class=page>in the page</p><i id=i>x</i>";
    let mut h = framed(&page, &frame);
    assert_eq!(eval(&mut h, "CSS.highlights.size + ' ' + CSS.highlights.highlightsFromPoint(5, 5).length + ' ' + i.getBoundingClientRect().left"), "0 0 7");
    assert_eq!(eval_frame(&mut h, "CSS.highlights.highlightsFromPoint(5, 5).length + ' ' + i.getBoundingClientRect().left"), "1 7");
    eval(&mut h, "var r = new Range(); r.selectNodeContents(p); CSS.highlights.set('h', new Highlight(r)); 0");
    h.settle();
    assert_eq!(eval_frame(&mut h, "CSS.highlights.clear(); CSS.highlights.highlightsFromPoint(5, 5).length"), "0");
    assert_eq!(eval(&mut h, "CSS.highlights.highlightsFromPoint(5, 5).length"), "1");
}

/// The highlighted parts were one value for all documents: a page and a frame with highlights showed only the ones of one of
/// them, and a change of a range in the second document did not show.
#[test]
fn the_highlights_of_two_documents_show() {
    let css = |color: &str| format!("<style>::highlight(h) {{ color: {color} }}</style><p id=p>some text</p><script>var r = new Range(); r.setStart(p.firstChild, 0); r.setEnd(p.firstChild, 4); CSS.highlights.set('h', new Highlight(r))</script>");
    let mut h = framed(&css("#f00"), &css("#00f"));
    let shown = |h: &mut Harness| {
        h.settle();
        let items = &h.page.display_list().items;
        ["red", "blue"].map(|c| {
            let wanted = if c == "red" { (255, 0, 0) } else { (0, 0, 255) };
            items.iter().filter_map(|i| match i {
                gloria::paint::DisplayItem::Text { text, color, .. } if (color.r, color.g, color.b) == wanted => Some(text.to_string()),
                _ => None,
            }).collect::<String>()
        })
    };
    let first = shown(&mut h);
    assert!(first.iter().all(|t| !t.is_empty()), "{first:?}");
    let clip = |h: &mut Harness| format!("{:?}", h.page.display_list().items).len();
    let before = clip(&mut h);
    eval_frame(&mut h, "r.setEnd(p.firstChild, 0); 0");
    eval(&mut h, "r.setEnd(p.firstChild, 3); 0");
    let after = shown(&mut h);
    assert!(!after[0].is_empty() && after[1].is_empty(), "{after:?} {before}");
}

/// `new Text()` and `new Comment()` made a `DocumentFragment`. The values are the values of Chrome.
#[test]
fn the_constructors_of_text_and_comment() {
    let (mut h, _) = styled("", "");
    let code = "[Text, Comment, DocumentFragment].map((C) => { class D extends C {} const n = new C('x<'), d = new D(), k = Reflect.construct(C, ['y'], D); return [n.nodeType, n.nodeName, n.data, n instanceof C, n.ownerDocument === document, n.parentNode, d instanceof D, d.data, k.data, k instanceof D].join(); }).join(' ')
      + ' ' + (() => { try { Text('x'); } catch (e) { return e.name; } })() + ' ' + document.body.appendChild(new Text('shown')).wholeText + document.body.textContent";
    assert_eq!(eval(&mut h, code), "3,#text,x<,true,true,,true,,y,true 8,#comment,x<,true,true,,true,,y,true 11,#document-fragment,,true,true,,true,,,true TypeError shownshown");
}

/// An element in an element with `display: none` has no box, but `getComputedStyle` gives its computed values. The values
/// are the values of Chrome.
#[test]
fn the_computed_style_in_a_hidden_element() {
    let css = "#o { display: none; font-size: 20px; --v: 3px } #n { width: 50%; margin: 1em; color: red; line-height: 2; height: calc(1em + 3px); padding: 5% } #n::before { content: 'q'; color: blue } #n i:hover { color: red } .w i { width: var(--v) }";
    let (mut h, _) = styled(css, "<div id=o><p id=n>x<i id=i>y</i></p></div>");
    let code = "var s = getComputedStyle(n), t = getComputedStyle(i), read = (s, ...names) => names.map((p) => s[p]).join('|'); read(s, 'display', 'width', 'height', 'marginTop', 'paddingLeft', 'color', 'fontSize', 'lineHeight', 'left', 'transform', 'gridTemplateColumns', 'borderTopWidth', 'opacity') + ' ' + read(t, 'display', 'width', 'color', 'fontSize') + ' ' + read(getComputedStyle(n, '::before'), 'content', 'color', 'fontSize')";
    assert_eq!(eval(&mut h, code), "block|50%|23px|20px|5%|rgb(255, 0, 0)|20px|40px|auto|none|none|0px|1 inline|auto|rgb(255, 0, 0)|20px \"q\"|rgb(0, 0, 255)|20px");
    // A change of the tree and of the rules.
    let code = "o.className = 'w'; const a = t.width; n.style.color = 'green'; const b = t.color; st.sheet.insertRule('i { color: blue !important }', 0); const c = t.color; const loose = document.createElement('b'); const d = getComputedStyle(loose).color; o.style.display = 'block'; [a, b, c, d, t.width, t.color].join()";
    assert_eq!(eval(&mut h, code), "3px,rgb(0, 128, 0),rgb(0, 0, 255),,3px,rgb(0, 0, 255)");
    // The work counts as steps, also in a deep tree.
    if std::env::var_os("GLORIA_GC_STRESS").is_none() {
        let setup = "var d = document.createElement('div'), n = d; d.style.display = 'none'; for (let i = 0; i < 3000; i++) { n.append(document.createElement('b')); n = n.lastChild; } document.body.append(d); var k = 0";
        let t = drain("b { color: red }", "", setup, "d.title = k++; getComputedStyle(n).color");
        assert!(t < limit(10), "{t:?}");
    }
}

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n
    }
    fn of<'a>(&mut self, list: &[&'a str]) -> &'a str {
        list[self.below(list.len())]
    }
}

/// The rules of the random test: each new feature, with sizes that are zero, very large, or not a number.
const RULES: &[&str] = &[
    ".a::first-line { font-size: 30px; text-transform: uppercase; letter-spacing: 3px }", ".b::first-line { font-size: 2px; word-spacing: 90px; color: red }", "div::first-line { text-transform: lowercase; line-height: 0 }", "p::first-line { font-size: 0 }",
    ".a::first-letter { font-size: 40px; float: left }", ".c::first-letter { text-transform: uppercase; padding: 3px }", "div::first-letter { float: left; margin: -20px }", ".b::before { content: '\u{DF}\u{1F600}e\u{301}'; text-transform: uppercase }",
    ".a { anchor-name: --x }", ".b { anchor-name: --y, --x; anchor-scope: --y }", ".c { position: absolute; left: anchor(--x right, 3px); top: anchor(--y 30%); width: anchor-size(--x width, 10px) }", ".d { position: fixed; position-anchor: --x; position-area: top left; position-try-fallbacks: flip-block, flip-inline, --t, bottom }",
    "@position-try --t { left: anchor(left); top: auto; width: 1000px; margin: 5px }", "@position-try --t { position-area: center }", ".a.b { position: absolute; position-anchor: --y; inset: auto; align-self: anchor-center; position-try: most-width --t, flip-start }", ".d { position-visibility: no-overflow; anchor-scope: all }",
    ".c { position: absolute; anchor-name: --x; left: calc(anchor(--x left, 0px) + 1px); bottom: anchor(--x inside) }", "span { position: absolute; top: anchor(--y bottom); right: calc(abs(anchor(--x center) - 50%)) }", ".b { position: relative; overflow: auto; height: 40px }",
    ".a { column-count: 3; orphans: 3; widows: 4 }", ".b { columns: 1px; column-fill: auto; height: 20px; column-gap: calc(abs(5% - 20px)) }", ".c { break-inside: avoid-column; break-before: column }", "p { orphans: 100000; widows: 100000; column-count: 2 }", "span { column-span: all; display: block }", ".d { columns: 4; column-rule: 1px solid; row-gap: 3px }",
    ".a { text-box: trim-both cap alphabetic }", "div { text-box-trim: trim-start; text-box-edge: ex }", "p { text-box: trim-end text; line-height: 0 }", ".c { text-box-trim: trim-both; line-height: 900px }",
    ".a { hanging-punctuation: first last allow-end }", "p { hanging-punctuation: force-end last; text-align: justify; width: 60px }", ".b { hanging-punctuation: first; text-indent: -40px each-line; direction: rtl }",
    "::highlight(h) { color: red; background: calc(1px) }", "::highlight(h) { text-decoration: underline; background: yellow }", ".a::highlight(h) { color: light-dark(red, blue) }", "::selection { color: green }",
    ".a { width: calc(abs(20% - 100px)); padding: calc(sign(1% - 3px) * 5px) }", ".b { width: calc(min(10%, 20px) / 0); margin: calc(abs(1% - 2px) * -1) }", ".c { font-size: 0; height: round(13%, 7px); min-height: calc(hypot(1%, 3px)) }", "span { width: calc(NaN * 1%); text-indent: calc(abs(5% - 30px)) }",
    ".d { writing-mode: vertical-rl }", "section { writing-mode: sideways-lr; container-type: inline-size }", "@container (width > 100px) { .c { position-anchor: --x; left: anchor(left); top: anchor(top, 10cqw) } }", ".a { display: inline-block }", ".b { display: flex; flex-wrap: wrap }", ".c { display: grid; grid-template-columns: repeat(2, 1fr) }", "span { float: left; width: 30% }", ".d { display: none }", "i { display: inline-block; text-box: trim-both }",
    ".a { zoom: 1.5 }", "p { white-space: pre-wrap; tab-size: 0 }", ".b { line-clamp: 2 }", ".c { transform: rotate(3deg); overflow: hidden }", "* { margin: 0; padding: 0 }",
    ".a { transition: all 1s; left: 30px }", ".b { position: sticky; top: 3px }",
];
const CLASSES: &[&str] = &["a", "b", "c", "d"];
const TEXTS: &[&str] = &["", " ", "one two three four five six seven", "\u{201C}Quote, \u{3002}end.\u{201D}", "\u{DF}\u{FB01}x \u{DF}\u{DF}\u{DF} wide\u{AD}word", "\u{5D0}\u{5D1} abc \u{5D2}", "a\tb\nc\n\n", "\u{65E5}\u{672C}\u{8A9E}\u{3001}\u{300C}\u{6587}\u{300D}", "\u{1F600}\u{200D}\u{1F600}e\u{301}"];

/// Random rules, texts, trees, ranges, highlights, and scroll offsets: nothing panics, each update ends, and the
/// incremental update gives the result of a full one. `CSS_REVIEW_SEEDS` sets the number of seeds.
#[test]
fn random_changes_with_the_new_features() {
    let set = std::env::var("CSS_REVIEW_SEEDS").ok().and_then(|s| s.parse().ok());
    let seeds = set.unwrap_or(if std::env::var_os("GLORIA_GC_STRESS").is_some() { 1 } else if cfg!(debug_assertions) { 6 } else { 40u64 });
    let only = std::env::var("CSS_REVIEW_SEED").ok().and_then(|s| s.parse::<u64>().ok());
    for seed in only.map_or(1..seeds + 1, |s| s..s + 1) {
        let mut r = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut h = harness("<!DOCTYPE html><style id=st></style><body></body>");
        eval(&mut h, "var made = 0, hosts = [document.body];
          const build = (root, depth) => { for (let i = 0; i < 3; i++) { const e = document.createElement(['section', 'div', 'p', 'span', 'i', 'div'][(made * 7 + i) % 6]); made++; e.className = 'n ' + 'abcd'[made % 4]; e.append('some text here'); if (made % 11 === 0) e.popover = 'manual'; root.append(e);
            if (depth > 0) { if (made % 7 === 1 && ['div', 'section', 'p', 'span'].includes(e.localName)) { const s = e.attachShadow({ mode: 'open' }); s.innerHTML = '<style></style>in <slot></slot> out'; build(s, depth - 1); hosts.push(s); } build(e, depth - 1); e.append('tail, of \u{201C}text.\u{201D}'); } } };
          build(document.body, 2);
          var sheets = () => [document.getElementById('st').sheet, ...hosts.slice(1).map((h) => h.querySelector('style').sheet)].filter((s) => s);
          var loose = document.createElement('p'), ranges = [];
          var node = (a, b) => { const l = hosts[a % hosts.length].querySelectorAll('.n'); return l[b % l.length] ?? loose; };
          var text = (e, i) => { const l = [...e.childNodes].filter((n) => n.nodeType === 3); return l[i % l.length] ?? e.appendChild(new Text()); }; 0");
        let mut log: Vec<String> = Vec::new();
        for _ in 0..40 {
            let (a, b, c, d) = (r.below(64), r.below(64), r.below(64), r.below(64));
            let (class, rule, text) = (r.of(CLASSES), r.of(RULES), r.of(TEXTS));
            let op = match r.below(18) {
                0..=5 => format!("sheets()[{a} % sheets().length].insertRule({rule:?}, 0)"),
                6 => format!("{{ const s = sheets()[{a} % sheets().length]; if (s.cssRules.length) s.deleteRule({b} % s.cssRules.length) }}"),
                7 | 8 => format!("node({a}, {b}).classList.toggle('{class}')"),
                9 => format!("text(node({a}, {b}), {c}).data = {text:?}"),
                10 => format!("{{ const t = text(node({a}, {b}), {c}); t.splitText({d} % (t.length + 1)) }}"),
                11 => format!("{{ const e = node({a}, {b}), t = node({c}, {d}); if (!e.contains(t) && !t.contains(e) && e.getRootNode() === t.getRootNode()) t.after(e); }}"),
                12 => format!("node({a}, {b}).remove()"),
                13 => format!("{{ const q = new Range(), e = node({a}, {b}); q.selectNodeContents(e); ranges.push(q); if ({c} % 2) q.setEnd(text(e, {d}), 0); CSS.highlights.set('h', new Highlight(...ranges)); }}"),
                14 => format!("{{ const e = node({a}, {b}); e.scrollTop = {c}; e.scrollLeft = {d}; window.scrollTo(0, {c} * 5); CSS.highlights.highlightsFromPoint({c}, {d}); }}"),
                15 => format!("{{ const e = node({a}, {b}); if (e.popover) e.togglePopover({{ source: node({c}, {d}) }}); else e.normalize(); }}"),
                16 => format!("{{ const e = node({a}, {b}); e.style.width = ['', '0px', '30px', '1000px', '50%', 'min-content'][{c} % 6]; e.style.height = ['', '0px', '15px'][{d} % 3]; getComputedStyle(e).left + getComputedStyle(e, '::first-line').fontSize + e.getClientRects().length; }}"),
                _ => {
                    h.page.set_viewport(gloria::page::Viewport { width: [500.0, 1.0, 800.0][a % 3], height: [400.0, 0.0, 700.0][b % 3], device_pixel_ratio: 1.0 });
                    "0".to_string()
                }
            };
            log.push(op.clone());
            // The log shows the operation that stops the process.
            if only.is_some() {
                println!("{op}");
            }
            let start = Instant::now();
            eval(&mut h, &format!("{op}; 0"));
            if r.below(3) > 0 {
                h.clock.advance(10.0);
                h.page.pump();
            }
            if let Err(e) = h.page.check_incremental() {
                panic!("seed {seed}, operation {}: {e}\n{}", log.len(), log.join("\n"));
            }
            assert!(start.elapsed() < limit(5), "seed {seed}, operation {}: {:?}", log.len(), start.elapsed());
        }
    }
}
