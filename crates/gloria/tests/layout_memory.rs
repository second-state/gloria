//! The layout limit of a page (docs/browser-design.md, section 9, "The layout limit"): a script that is not
//! trusted cannot make the styles, the fragment trees, and the display lists of the documents larger than the
//! limit of the host.
//!
//! One `p` element with text needs approximately 2.6 KiB: two computed styles and three fragments. The limit
//! of the tests is 512 KiB, so a document with 400 such elements is too large, and a document with 20 is not.

mod common;

use common::{empty, harness, Harness};
use gloria::budget::DEFAULT_LAYOUT_BYTES;
use gloria::dom::DomTree;
use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;
use gloria::page::LogLevel;

const LIMIT: usize = 1 << 19;
const A: &str = "http://a.test";
const B: &str = "http://b.test";

/// `fill(n)` adds `n` paragraphs to the body.
const FILL: &str = "function fill(n) { let s = ''; for (let i = 0; i < n; i++) s += '<p>hello world</p>'; document.body.insertAdjacentHTML('beforeend', s); }";

fn limited() -> Harness {
    let mut h = harness("<!doctype html><title>t</title><body></body>");
    h.page.set_layout_limit(LIMIT);
    h
}

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    h.settle();
    out
}

/// The URLs of the `PageEvent::OutOfMemory` that the host got.
fn ends(h: &mut Harness) -> Vec<String> {
    h.page.take_events().into_iter().filter_map(|e| if let PageEvent::OutOfMemory { url } = e { Some(url) } else { None }).collect()
}

/// The number of lines of the console log that say that the page does not show a document.
fn lines(h: &mut Harness) -> usize {
    h.page.take_log().into_iter().filter(|l| l.level == LogLevel::Error && l.text.contains("more memory than the layout limit of the page")).count()
}

const WIDTH: &str = "document.body.getBoundingClientRect().width";

/// The script makes a document whose layout is too large: the host gets the event one time, the document
/// shows nothing, no node has a box, and the page held no more than the limit. Then a script makes the
/// document small, and the page shows it.
fn too_large(script: &str) {
    let mut h = limited();
    eval(&mut h, script);
    assert_eq!(ends(&mut h), ["http://portal.test/"], "{script}");
    assert_eq!(lines(&mut h), 1, "{script}");
    assert!(h.page.display_list().items.is_empty(), "{script}");
    assert_eq!(eval(&mut h, WIDTH), "0", "{script}");
    let (held, peak) = h.page.layout_memory();
    assert!(held <= peak && peak <= LIMIT, "{script}: the page held {held} bytes, and the peak is {peak}");
    // The state stays, and the host gets no second event for it.
    h.settle();
    assert_eq!(ends(&mut h), [""; 0], "{script}");
    eval(&mut h, "for (const s of document.querySelectorAll('style')) s.remove(); document.body.removeAttribute('style'); document.body.innerHTML = '<p id=p>text</p>'; 0");
    assert_eq!(eval(&mut h, "document.getElementById('p').getBoundingClientRect().width > 0"), "true", "{script}");
    assert!(!h.page.display_list().items.is_empty(), "{script}");
    assert_eq!(ends(&mut h), [""; 0], "{script}");
    assert!(h.page.layout_memory().0 > 0, "{script}");
}

#[test]
fn the_default_is_a_limit_and_a_page_counts_its_layout() {
    let mut h = harness("<!doctype html><body><p>one</p><p>two</p></body>");
    let (held, peak) = h.page.layout_memory();
    assert!(held > 2 * std::mem::size_of::<gloria::style::ComputedStyle>() && held <= peak && peak < DEFAULT_LAYOUT_BYTES, "{held} {peak}");
    // More content holds more bytes, and the bytes go back when the content goes away.
    eval(&mut h, &format!("{FILL} fill(50)"));
    let more = h.page.layout_memory().0;
    assert!(more > held + 50 * 2048, "{held} {more}");
    eval(&mut h, "document.body.innerHTML = '<p>one</p><p>two</p>'; 0");
    // A list that styles share counts as one part for each owner, and the nodes that the heap did not free
    // are owners too. Thus the number is not exactly the first number.
    let back = h.page.layout_memory().0;
    assert!(back.abs_diff(held) < 1024, "{held} {back}");
    assert_eq!(ends(&mut h), [""; 0]);
}

#[test]
fn a_document_below_the_limit_shows() {
    let mut h = limited();
    eval(&mut h, &format!("{FILL} fill(20)"));
    assert_eq!(ends(&mut h), [""; 0]);
    assert_eq!(eval(&mut h, "document.querySelectorAll('p')[19].getBoundingClientRect().width > 0"), "true");
    let (held, _) = h.page.layout_memory();
    assert!(held > 20 * 2048 && held < LIMIT, "{held}");
}

#[test]
fn many_elements_of_one_script_are_too_large() {
    too_large(&format!("{FILL} fill(400)"));
    too_large("for (let i = 0; i < 400; i++) { const p = document.createElement('p'); p.appendChild(document.createTextNode('hello world')); document.body.appendChild(p); }");
    too_large("document.body.innerHTML = '<div><p>a<b>b</b><i>c</i></p></div>'; for (let i = 0; i < 8; i++) document.body.appendChild(document.body.cloneNode(true));");
    too_large("for (let i = 0; i < 800; i++) document.body.appendChild(document.createElement('div'));");
    too_large("for (let i = 0; i < 800; i++) { const s = document.createElement('span'); s.textContent = 'x'; document.body.appendChild(s); }");
    too_large("let s = ''; for (let i = 0; i < 500; i++) s += '<span>x'; document.body.innerHTML = s;");
    too_large("for (let i = 0; i < 400; i++) { const h = document.createElement('div'); document.body.appendChild(h); h.attachShadow({ mode: 'open' }).innerHTML = '<p>hello <slot></slot></p>'; }");
}

#[test]
fn long_text_is_too_large() {
    // The fragments of the lines have a copy of the text.
    too_large("document.body.appendChild(document.createTextNode('hello world '.repeat(100000)));");
    too_large("document.body.textContent = 'helloworld'.repeat(120000);");
    too_large("document.body.style.whiteSpace = 'pre'; document.body.textContent = 'hello world\\n'.repeat(30000);");
}

#[test]
fn a_long_word_that_breaks_between_its_characters_does_not_fill_the_table_of_the_widths() {
    // Each line measures the rest of the word. The table of the widths does not keep these long texts.
    let mut h = limited();
    eval(&mut h, "document.body.style.overflowWrap = 'anywhere'; document.body.textContent = 'x'.repeat(40000); 0");
    assert_eq!(ends(&mut h), [""; 0]);
    assert_ne!(eval(&mut h, "document.body.getBoundingClientRect().height"), "0");
    let (_, peak) = h.page.layout_memory();
    assert!(peak <= LIMIT, "{peak}");
}

#[test]
fn the_lists_of_a_style_count_for_each_element() {
    // The cascade makes a copy of each list for each element. 100 elements are small without the lists. The URL of an
    // image in a rule is one text that the elements share with the sheet: it counts nothing. A URL from `var()` is a
    // text of each element.
    const SHEET: &str = "function sheet(text) { const s = document.createElement('style'); s.textContent = text; document.head.appendChild(s); }";
    const FEW: &str = "let s = ''; for (let i = 0; i < 100; i++) s += '<p>x</p>'; document.body.innerHTML = s;";
    let big = "const big = 'abcdefghij'.repeat(4000);";
    let mut h = limited();
    eval(&mut h, &format!("{FEW} 0"));
    assert_eq!(ends(&mut h), [""; 0]);
    for rule in [
        "'p { box-shadow: ' + Array.from({ length: 2000 }, (_, i) => i + 'px 0 red').join(',') + ' }'",
        "'p { text-shadow: ' + Array.from({ length: 2000 }, (_, i) => i + 'px 0 red').join(',') + ' }'",
        "':root { --u: url(data:image/png,' + big + ') } p { background-image: var(--u) }'",
        "'p::before { content: \\'' + big + '\\' }'",
        "':root { --a: ' + big + ' } p { --b: var(--a) 1 }'",
        "'p { font-family: ' + big + ' }'",
        "'p { grid-template-columns: ' + '1px '.repeat(4000) + ' }'",
    ] {
        too_large(&format!("{SHEET} {big} sheet({rule}); {FEW}"));
    }
}

#[test]
fn tables_grids_and_flex_containers_are_too_large() {
    too_large("let s = '<table>'; for (let r = 0; r < 20; r++) { s += '<tr>'; for (let c = 0; c < 30; c++) s += '<td>x</td>'; s += '</tr>'; } document.body.innerHTML = s + '</table>';");
    too_large("let s = '<table><tr>'; for (let c = 0; c < 600; c++) s += '<td>x</td>'; document.body.innerHTML = s + '</tr></table>';");
    too_large("let s = '<div style=\"display:grid;grid-template-columns:repeat(20,1fr)\">'; for (let i = 0; i < 600; i++) s += '<div>x</div>'; document.body.innerHTML = s + '</div>';");
    too_large("let s = '<div style=\"display:flex;flex-wrap:wrap\">'; for (let i = 0; i < 600; i++) s += '<div>x</div>'; document.body.innerHTML = s + '</div>';");
    // Flex containers in flex containers: the layout keeps a copy of the result of each level.
    too_large("let g = document.body; for (let i = 0; i < 300; i++) { const c = document.createElement('div'); c.style.display = 'flex'; c.appendChild(document.createTextNode('x')); g.appendChild(c); g = c; }");
}

#[test]
fn the_parts_of_the_boxes_in_many_columns_are_too_large() {
    // Each of the 60 blocks has a part in each of the columns after its top, and the container has 1000 columns.
    too_large("document.body.style.cssText = 'columns:2;column-fill:auto;height:1px'; let g = document.body; for (let i = 0; i < 60; i++) { const c = document.createElement('div'); c.style.paddingTop = '10px'; g.appendChild(c); g = c; }");
    // The gaps of 1000 columns in each of 20 containers.
    too_large("let s = ''; for (let i = 0; i < 20; i++) s += '<div style=\"column-width:1px;column-gap:0;width:1000px\"><div style=\"height:2000px\"></div></div>'; document.body.innerHTML = s;");
}

#[test]
fn replaced_elements_and_controls_are_too_large() {
    too_large("for (let i = 0; i < 800; i++) document.body.appendChild(document.createElement('img'));");
    too_large("let s = ''; for (let i = 0; i < 800; i++) s += '<svg width=10 height=10><rect width=5 height=5 fill=red></rect></svg>'; document.body.innerHTML = s;");
    too_large("for (let i = 0; i < 800; i++) document.body.appendChild(document.createElement('canvas'));");
    too_large("for (let i = 0; i < 800; i++) document.body.appendChild(document.createElement('input'));");
}

#[test]
fn styles_without_boxes_and_generated_content_are_too_large() {
    // An element with `display: none` has a computed style and no box.
    too_large("for (let i = 0; i < 800; i++) { const d = document.createElement('div'); d.style.display = 'none'; document.body.appendChild(d); }");
    too_large("const st = document.createElement('style'); st.textContent = 'p::before{content:\"hello\"} p::after{content:\"world\"}'; document.head.appendChild(st); let s = ''; for (let i = 0; i < 200; i++) s += '<p></p>'; document.body.innerHTML = s;");
    too_large("let s = '<ol>'; for (let i = 0; i < 300; i++) s += '<li>x</li>'; document.body.innerHTML = s + '</ol>';");
}

#[test]
fn a_display_list_with_many_tiles_is_too_large() {
    // The layout of 20 boxes is small. Each box has thousands of tiles of its background, and each tile is one item.
    let mut h = limited();
    eval(&mut h, "for (let i = 0; i < 20; i++) { const d = document.createElement('div'); d.style.cssText = 'height:100px;background:linear-gradient(red,blue) 0 0/1px 1px'; document.body.appendChild(d); }");
    assert_eq!(ends(&mut h), ["http://portal.test/"]);
    assert_eq!(lines(&mut h), 1);
    assert!(h.page.display_list().items.is_empty());
    let (held, peak) = h.page.layout_memory();
    assert!(held > 0 && peak <= LIMIT, "{held} {peak}");
    // The boxes exist: only the list is too large.
    assert_eq!(eval(&mut h, "document.body.firstChild.getBoundingClientRect().height"), "100");
    // An animation frame without a change gives no second event.
    h.settle();
    assert_eq!(ends(&mut h), [""; 0]);
    eval(&mut h, "document.body.innerHTML = '<p>text</p>'; 0");
    assert!(!h.page.display_list().items.is_empty());
    assert_eq!(ends(&mut h), [""; 0]);
    // One box with the tiles is below the limit.
    eval(&mut h, "document.body.innerHTML = '<div style=\"height:100px;background:linear-gradient(red,blue) 0 0/1px 1px\"></div>'; 0");
    assert!(h.page.display_list().items.len() >= 3000);
    assert_eq!(ends(&mut h), [""; 0]);
}

#[test]
fn a_script_that_reads_the_layout_in_a_loop_gets_one_pass_after_the_refusal() {
    let mut h = limited();
    let out = eval(&mut h, &format!("{FILL} const seen = []; for (let i = 0; i < 40; i++) {{ fill(25); seen.push(document.body.offsetHeight > 0); }} seen.lastIndexOf(true) + ',' + seen.indexOf(false)"));
    // The reads give a height while the document is below the limit, and zero after that.
    let (last_good, first_bad) = out.split_once(',').unwrap();
    let (last_good, first_bad): (i32, i32) = (last_good.parse().unwrap(), first_bad.parse().unwrap());
    assert!(last_good >= 2 && first_bad == last_good + 1 && first_bad < 20, "{out}");
    assert_eq!(ends(&mut h), ["http://portal.test/"]);
    assert_eq!(lines(&mut h), 1);
}

#[test]
fn the_page_tries_again_after_each_change_and_reports_each_new_refusal() {
    let mut h = limited();
    eval(&mut h, &format!("{FILL} fill(400)"));
    assert_eq!(ends(&mut h).len(), 1);
    // A change that keeps the document large: the page tries, and the state is the same.
    eval(&mut h, "fill(1)");
    assert_eq!(ends(&mut h), [""; 0]);
    assert_eq!(eval(&mut h, WIDTH), "0");
    // The document becomes small, then large again.
    eval(&mut h, "document.body.innerHTML = ''; fill(10)");
    assert_eq!(eval(&mut h, WIDTH), "384");
    assert_eq!(ends(&mut h), [""; 0]);
    eval(&mut h, "fill(400)");
    assert_eq!(ends(&mut h).len(), 1);
    assert_eq!(eval(&mut h, WIDTH), "0");
}

#[test]
fn a_timer_that_adds_elements_without_end_stays_below_the_limit() {
    let mut h = limited();
    eval(&mut h, &format!("{FILL} setInterval(() => fill(50), 10); 0"));
    for _ in 0..30 {
        h.clock.advance(10.0);
        h.settle();
        let (held, peak) = h.page.layout_memory();
        assert!(held <= LIMIT && peak <= LIMIT, "{held} {peak}");
    }
    assert_eq!(ends(&mut h).len(), 1);
    assert_eq!(eval(&mut h, "document.querySelectorAll('p').length >= 1500"), "true");
}

#[test]
fn a_new_document_starts_with_no_layout_memory() {
    let mut h = limited();
    eval(&mut h, &format!("{FILL} fill(400)"));
    assert_eq!(ends(&mut h).len(), 1);
    h.page.load_html("<!doctype html><body><p id=p>new</p></body>", "http://portal.test/next");
    h.settle();
    assert!(h.rect("p").width > 0.0);
    let (held, _) = h.page.layout_memory();
    assert!(held > 0 && held < 64 * 1024, "{held}");
    assert_eq!(ends(&mut h), [""; 0]);
}

/// A page at `http://a.test/` with a frame of each origin. The limit is 512 KiB.
fn framed(src: &str) -> Harness {
    let mut h = empty();
    h.page.set_layout_limit(LIMIT);
    let document = |body: &str| ScriptedResponse::html(&format!("<!doctype html><body><script>{FILL}</script>{body}</body>"));
    h.net.respond("GET", &format!("{A}/"), document(&format!("<p id=top>top</p><iframe src='{src}'></iframe>")));
    h.net.respond("GET", &format!("{A}/frame"), document(""));
    h.net.respond("GET", &format!("{B}/frame"), document(""));
    h.page.navigate(&format!("{A}/"));
    for _ in 0..6 {
        h.clock.advance(20.0);
        h.settle();
    }
    h
}

fn eval_frame(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval_in_frame(0, code).unwrap_or_else(|e| panic!("{code}: {e}"));
    h.settle();
    out
}

#[test]
fn a_foreign_frame_holds_at_most_one_half_and_the_page_keeps_its_layout() {
    // 120 paragraphs need more than one half of the limit, and less than the limit.
    let mut h = framed(&format!("{B}/frame"));
    eval_frame(&mut h, "fill(120)");
    assert_eq!(ends(&mut h), [format!("{B}/frame")]);
    assert_eq!(eval_frame(&mut h, WIDTH), "0");
    // The document of the page has its boxes, and it can add content.
    assert_eq!(eval(&mut h, "document.getElementById('top').getBoundingClientRect().width > 0"), "true");
    eval(&mut h, "fill(60)");
    assert_eq!(eval(&mut h, "document.querySelectorAll('p')[60].getBoundingClientRect().width > 0"), "true");
    assert_eq!(ends(&mut h), [""; 0]);
    assert!(h.page.layout_memory().1 <= LIMIT);
    // A frame of the origin of the page has no such part.
    let mut h = framed(&format!("{A}/frame"));
    eval_frame(&mut h, "fill(120)");
    assert_eq!(ends(&mut h), [""; 0]);
    assert_eq!(eval_frame(&mut h, "document.querySelectorAll('p')[119].getBoundingClientRect().width > 0"), "true");
}

#[test]
fn a_foreign_frame_at_its_limit_does_not_take_the_memory_of_the_page() {
    let mut h = framed(&format!("{B}/frame"));
    // The frame fills its half in steps: each step is a new pass.
    for _ in 0..12 {
        eval_frame(&mut h, "fill(10)");
    }
    assert_eq!(ends(&mut h).len(), 1);
    // The page has the other half.
    eval(&mut h, "fill(60)");
    assert_eq!(eval(&mut h, "document.querySelectorAll('p')[60].getBoundingClientRect().width > 0"), "true");
    assert_eq!(ends(&mut h), [""; 0]);
}

/// The size of one computed style: each element with a style holds at least these bytes.
const STYLE: usize = std::mem::size_of::<gloria::style::ComputedStyle>();

/// `add(n, html)` adds `n` copies of `html` to the body.
const ADD: &str = "function add(n, html) { document.body.insertAdjacentHTML('beforeend', html.repeat(n)); }";

#[test]
fn the_styles_of_the_elements_count_when_the_page_does_not_keep_the_box_tree() {
    // A counter that shows makes each layout pass build the box tree from nothing, and the tree goes away at the end of
    // the pass. The computed styles of the elements stay in the nodes.
    let sheet = |content: &str| format!("<!doctype html><style>p {{ counter-increment: c }} p::before {{ content: {content} }}</style><body></body>");
    let mut kept = harness(&sheet("'1'"));
    let mut built = harness(&sheet("counter(c)"));
    for h in [&mut kept, &mut built] {
        eval(h, &format!("{ADD} add(300, '<p>x</p>')"));
    }
    let (kept, built) = (kept.page.layout_memory().0, built.page.layout_memory().0);
    // Each paragraph has its style and the style of `::before`.
    assert!(built > 300 * 2 * STYLE, "{built}");
    // The page with the kept tree holds the boxes too, and no other part is different.
    assert!(built < kept && built > kept / 2, "{built} {kept}");
}

#[test]
fn the_styles_of_the_elements_without_a_box_count() {
    // The last one has an annotation container: the builder makes its box and drops it.
    for html in [
        "<div style=\"display:none\"></div>",
        "<div style=\"display:contents\"></div>",
        "<div style=\"display:contents\"><span style=\"display:none\"></span></div>",
        "<ruby>x<rtc><rt>y</rt></rtc></ruby>",
    ] {
        let mut h = harness("<!doctype html><body><p>text</p></body>");
        let before = h.page.layout_memory().0;
        eval(&mut h, &format!("{ADD} add(500, '{html}')"));
        let after = h.page.layout_memory().0;
        let elements = 500 * html.matches("</").count();
        assert!(after > before + elements * STYLE, "{html}: {before} {after}");
        // The bytes go back when the elements go away.
        eval(&mut h, "document.body.innerHTML = '<p>text</p>'; 0");
        let back = h.page.layout_memory().0;
        assert!(back.abs_diff(before) < 1024, "{html}: {before} {back}");
    }
    // The root element has no box: no element has one, and the root element has a style.
    let mut h = harness("<!doctype html><html style=\"display:none\"><body><p>text</p></body></html>");
    eval(&mut h, "0");
    assert!(h.page.layout_memory().0 > STYLE, "{}", h.page.layout_memory().0);
}

/// The contents that a script adds in many tasks, with a layout pass after each task. The first two have no box, and
/// the last one is in a document that does not keep its box tree.
const STEPS: [(&str, &str); 4] = [
    ("", "<div style=\"display:none\"></div>"),
    ("", "<div style=\"display:contents\"></div>"),
    ("", "<p>x</p>"),
    ("p { counter-increment: c } p::before { content: counter(c) }", "<p>x</p>"),
];

#[test]
fn the_bytes_grow_with_the_elements_that_many_tasks_add() {
    for (sheet, html) in STEPS {
        let mut h = harness(&format!("<!doctype html><style>{sheet}</style><body></body>"));
        eval(&mut h, &format!("{ADD} 0"));
        let mut last = h.page.layout_memory().0;
        for step in 0..20 {
            eval(&mut h, &format!("add(50, '{html}')"));
            let now = h.page.layout_memory().0;
            assert!(now > last + 50 * STYLE, "{sheet} {html}: step {step}: {last} {now}");
            last = now;
        }
        assert_eq!(ends(&mut h), [""; 0]);
    }
}

#[test]
fn many_elements_of_many_tasks_are_too_large() {
    // Each task adds less than the limit. The page must not forget the styles of the earlier tasks.
    for (sheet, html) in STEPS {
        let mut h = limited();
        eval(&mut h, &format!("{ADD} const s = document.createElement('style'); s.textContent = '{sheet}'; document.head.appendChild(s); 0"));
        let mut steps = 0;
        let mut found = Vec::new();
        while found.is_empty() && steps < 60 {
            eval(&mut h, &format!("add(50, '{html}')"));
            found = ends(&mut h);
            steps += 1;
        }
        // 50 elements hold more than 41 KiB of styles (840 bytes for each), so 13 tasks reach the limit of 512 KiB.
        assert_eq!(found, ["http://portal.test/"], "{sheet} {html}: {:?} after {steps} tasks", h.page.layout_memory());
        assert!(steps <= 13, "{sheet} {html}: {steps}");
        assert!(h.page.layout_memory().1 <= LIMIT, "{sheet} {html}");
        assert_eq!(eval(&mut h, WIDTH), "0", "{sheet} {html}");
    }
}

#[test]
fn new_styles_without_a_layout_take_the_place_of_the_old_styles() {
    // A change of a paint property gives each element a new style and no layout pass. A partial pass of the cascade
    // counts only a style that is an addition, so the page holds the same bytes after each task. The second document
    // does not keep its box tree.
    for sheet in ["", "p { counter-increment: c } p::before { content: counter(c) }"] {
        let mut h = harness(&format!("<!doctype html><style>{sheet}</style><body></body>"));
        h.page.set_layout_limit(1 << 20);
        eval(&mut h, &format!("{ADD} add(100, '<p>x</p>')"));
        h.page.display_list();
        let layout = h.page.layout_memory().0;
        // A box tree that the page keeps holds the styles of the last layout pass, so the first new styles are an
        // addition: the style of each paragraph and the style of its text. Each style after them takes the place of
        // a style.
        eval(&mut h, "for (const p of document.querySelectorAll('p')) p.style.color = 'red'; 0");
        h.page.display_list();
        let first = h.page.layout_memory().0;
        assert!(layout > 100 * STYLE && first >= layout && first < layout + 100 * 2 * (STYLE + 256), "{sheet}: {layout} {first}");
        for step in 0..40 {
            eval(&mut h, &format!("for (const p of document.querySelectorAll('p')) p.style.color = 'rgb({step}, 0, 0)'; 0"));
            h.page.display_list();
            let now = h.page.layout_memory().0;
            assert!(now.abs_diff(first) < 1024, "{sheet}: step {step}: {first} {now}");
        }
        assert_eq!(ends(&mut h), [""; 0], "{sheet}");
        assert_eq!(eval(&mut h, "getComputedStyle(document.querySelector('p')).color"), "rgb(39, 0, 0)", "{sheet}");
    }
}

#[test]
fn the_frames_of_an_animation_of_a_paint_property_hold_the_same_bytes() {
    for sheet in [
        "@keyframes k { from { background-color: red } to { background-color: blue } } p { animation: k 100s linear infinite }",
        "p { transition: color 100s linear } p.on { color: red }",
    ] {
        let mut h = harness(&format!("<!doctype html><style>{sheet}</style><body></body>"));
        h.page.set_layout_limit(3 << 19);
        eval(&mut h, &format!("{ADD} add(100, '<p>x</p>')"));
        eval(&mut h, "for (const p of document.querySelectorAll('p')) p.className = 'on'; 0");
        // The first frame after the layout pass adds its styles to the styles that the kept box tree holds.
        for _ in 0..2 {
            h.clock.advance(100.0);
            h.page.pump();
            h.page.display_list();
        }
        let first = h.page.layout_memory().0;
        assert!(first > 100 * STYLE, "{sheet}: {first}");
        let color = "getComputedStyle(document.querySelector('p')).color + getComputedStyle(document.querySelector('p')).backgroundColor";
        let start = eval(&mut h, color);
        for frame in 0..60 {
            h.clock.advance(100.0);
            h.page.pump();
            h.page.display_list();
            let now = h.page.layout_memory().0;
            // The estimate of a style changes a little with the owners of its groups. It does not grow with the frames.
            // The base style that the animator keeps has groups of its own while the slot has the style of a frame, and
            // the first new style of an element after a layout pass is an addition.
            assert!(now.abs_diff(first) < 100 * 4096, "{sheet}: frame {frame}: {first} {now}");
        }
        // The frames gave new styles.
        assert_ne!(eval(&mut h, color), start, "{sheet}");
        assert_eq!(ends(&mut h), [""; 0], "{sheet}");
    }
}

/// `shadows(n)` gives each paragraph a `text-shadow` with `n` shadows. The paragraphs do not show, so the change needs no
/// layout and adds no display item.
const SHADOWS: &str = "function shadows(n) { const list = Array.from({ length: n }, (_, i) => i + 'px 0 red').join(','); for (const p of document.querySelectorAll('p')) p.style.textShadow = list; }";
const HIDDEN: &str = "<p style=\"visibility:hidden\">x</p>";

/// The two documents of the tests of a larger style: the page keeps the box tree of the first one only.
const SHEETS: [&str; 2] = ["", "p { counter-increment: c } p::before { content: counter(c) }"];

#[test]
fn a_larger_style_without_a_layout_counts() {
    for sheet in SHEETS {
        let mut h = harness(&format!("<!doctype html><style>{sheet}</style><body></body>"));
        eval(&mut h, &format!("{ADD} {SHADOWS} add(50, '{HIDDEN}')"));
        h.page.display_list();
        let small = h.page.layout_memory().0;
        eval(&mut h, "shadows(2000)");
        h.page.display_list();
        let large = h.page.layout_memory().0;
        // One shadow has more than 16 bytes.
        assert!(large > small + 50 * 2000 * 16, "{sheet}: {small} {large}");
        // The next layout pass counts the styles again. The bytes of a list are an estimate with a part for each owner,
        // and the owners are not the same in the two counts.
        eval(&mut h, "document.body.appendChild(document.createElement('i')); 0");
        let again = h.page.layout_memory().0;
        assert!(again > small + 50 * 2000 * 16 && again <= large + 4096, "{sheet}: {large} {again}");
        assert_eq!(ends(&mut h), [""; 0], "{sheet}");
        // With a small limit, the page refuses the styles without a layout pass.
        let mut h = limited();
        eval(&mut h, &format!("{ADD} {SHADOWS} const s = document.createElement('style'); s.textContent = '{sheet}'; document.head.appendChild(s); add(50, '{HIDDEN}')"));
        assert_eq!(ends(&mut h), [""; 0], "{sheet}");
        eval(&mut h, "shadows(2000)");
        assert_eq!(ends(&mut h), ["http://portal.test/"], "{sheet}");
        assert!(h.page.layout_memory().1 <= LIMIT, "{sheet}");
    }
}

#[test]
fn styles_that_grow_in_many_tasks_without_a_layout_are_too_large() {
    for sheet in SHEETS {
        let mut h = limited();
        eval(&mut h, &format!("{ADD} {SHADOWS} const s = document.createElement('style'); s.textContent = '{sheet}'; document.head.appendChild(s); add(50, '{HIDDEN}')"));
        let mut steps = 0;
        let mut found = Vec::new();
        while found.is_empty() && steps < 40 {
            steps += 1;
            eval(&mut h, &format!("shadows({})", steps * 100));
            found = ends(&mut h);
        }
        // Each task adds more than 80 KiB to the styles.
        assert_eq!(found, ["http://portal.test/"], "{sheet}: {:?} after {steps} tasks", h.page.layout_memory());
        assert!(steps <= 8, "{sheet}: {steps}");
        assert!(h.page.layout_memory().1 <= LIMIT, "{sheet}");
    }
}

#[test]
fn styles_that_grow_and_shrink_without_a_layout_hold_the_bytes_of_the_current_styles() {
    for sheet in SHEETS {
        let mut h = harness(&format!("<!doctype html><style>{sheet}</style><body></body>"));
        eval(&mut h, &format!("{ADD} {SHADOWS} add(50, '{HIDDEN}')"));
        // The first change is different: a box tree that the page keeps holds the styles of the last layout pass.
        eval(&mut h, "shadows(1)");
        let mut sizes = Vec::new();
        for n in [1000, 10] {
            eval(&mut h, &format!("shadows({n})"));
            sizes.push(h.page.layout_memory().0);
        }
        assert!(sizes[0] > sizes[1] + 50 * 990 * 16, "{sheet}: {sizes:?}");
        for round in 0..20 {
            for (n, size) in [(1000, sizes[0]), (10, sizes[1])] {
                eval(&mut h, &format!("shadows({n})"));
                let now = h.page.layout_memory().0;
                assert!(now.abs_diff(size) < 1024, "{sheet}: round {round}, {n} shadows: {size} {now}");
            }
        }
        assert_eq!(ends(&mut h), [""; 0], "{sheet}");
        // A list that the paragraphs inherit: each element counts a part of it, and the parts change with each element.
        let mut h = harness(&format!("<!doctype html><style>{sheet} body {{ visibility: hidden }}</style><body></body>"));
        eval(&mut h, &format!("{ADD} add(200, '<p>x</p>'); function shadows(n) {{ document.body.style.textShadow = Array.from({{ length: n }}, (_, i) => i + 'px 0 red').join(','); }} shadows(1)"));
        let mut sizes = Vec::new();
        for n in [1000, 10] {
            eval(&mut h, &format!("shadows({n})"));
            sizes.push(h.page.layout_memory().0);
        }
        for round in 0..20 {
            for (n, size) in [(1000, sizes[0]), (10, sizes[1])] {
                eval(&mut h, &format!("shadows({n})"));
                let now = h.page.layout_memory().0;
                assert!(now.abs_diff(size) < 1024, "{sheet}: inherited, round {round}, {n} shadows: {size} {now}");
            }
        }
        assert_eq!(ends(&mut h), [""; 0], "{sheet}");
    }
}

#[test]
fn the_styles_of_the_frames_of_an_animation_count() {
    let list = |n: usize| (0..n).map(|i| format!("{i}px 0 red")).collect::<Vec<_>>().join(",");
    for sheet in [
        format!("@keyframes k {{ from {{ text-shadow: 0 0 red }} to {{ text-shadow: {} }} }} p.on {{ animation: k 100s linear infinite }}", list(1000)),
        format!("p {{ text-shadow: 0 0 red; transition: text-shadow 100s linear }} p.on {{ text-shadow: {} }}", list(1000)),
    ] {
        let name = &sheet[..12];
        let mut h = harness(&format!("<!doctype html><style>{sheet}</style><body></body>"));
        eval(&mut h, &format!("{ADD} add(50, '{HIDDEN}')"));
        h.page.display_list();
        let small = h.page.layout_memory().0;
        eval(&mut h, "for (const p of document.querySelectorAll('p')) p.className = 'on'; 0");
        for _ in 0..3 {
            h.clock.advance(100.0);
            h.page.pump();
            h.page.display_list();
        }
        // Each paragraph has a style with the shadows of its frame.
        let first = h.page.layout_memory().0;
        assert!(first > small + 50 * 1000 * 16, "{name}: {small} {first}");
        for frame in 0..60 {
            h.clock.advance(100.0);
            h.page.pump();
            h.page.display_list();
            let now = h.page.layout_memory().0;
            assert!(now.abs_diff(first) < 1024, "{name}: frame {frame}: {first} {now}");
        }
        assert_eq!(ends(&mut h), [""; 0], "{name}");
        // With a small limit, the page refuses the styles of the frames.
        let mut h = limited();
        eval(&mut h, &format!("{ADD} const s = document.createElement('style'); s.textContent = '{sheet}'; document.head.appendChild(s); add(50, '{HIDDEN}')"));
        assert_eq!(ends(&mut h), [""; 0], "{name}");
        eval(&mut h, "for (const p of document.querySelectorAll('p')) p.className = 'on'; 0");
        let mut found = ends(&mut h);
        for _ in 0..3 {
            h.clock.advance(100.0);
            h.page.pump();
            h.page.display_list();
            found.extend(ends(&mut h));
        }
        assert_eq!(found, ["http://portal.test/"], "{name}: {:?}", h.page.layout_memory());
        assert!(h.page.layout_memory().1 <= LIMIT, "{name}");
    }
}

/// The number of the elements whose style has a `text-shadow` list of more than 100 shadows.
fn long_lists(h: &Harness) -> usize {
    let dom = h.page.dom();
    dom.descendants(dom.document()).into_iter().filter(|n| dom.style(*n).is_some_and(|s| s.text_shadow.len() > 100)).count()
}

#[test]
fn one_frame_of_an_animation_stops_at_the_limit() {
    // The bytes of the list of one paragraph in a frame.
    const LIST: usize = 1200 * std::mem::size_of::<gloria::style::Shadow>();
    // The paragraphs. The last keyframe of each paragraph has a list too, and the page counts it: the keyframes and the
    // lists of a frame for each paragraph do not fit in one pass.
    const COUNT: usize = 6;
    let list = (0..1200).map(|i| format!("{i}px 0 red")).collect::<Vec<_>>().join(",");
    // The effects start after a delay, so the pass of the cascade makes small styles and the keyframes, which fit. The
    // first frame after the delay gives each paragraph a list of its own: the lists of the keyframes and of the
    // frame have more than the limit.
    for (sheet, start) in [
        (
            format!("@keyframes k {{ from {{ text-shadow: 0 0 red }} to {{ text-shadow: {list} }} }} p.on {{ animation: k 100s linear 1s infinite }}"),
            "for (const p of document.querySelectorAll('p')) p.className = 'on'; 0".to_string(),
        ),
        (String::new(), format!("for (const p of document.querySelectorAll('p')) p.animate({{ textShadow: ['0 0 red', '{list}'] }}, {{ duration: 100000, delay: 1000 }}); 0")),
    ] {
        let name = if sheet.is_empty() { "animate()" } else { "@keyframes" };
        let mut h = harness("<!doctype html><title>t</title><body></body>");
        eval(&mut h, &format!("{ADD} const s = document.createElement('style'); s.textContent = '{sheet}'; document.head.appendChild(s); 0"));
        h.page.display_list();
        // The parsed sheet has the list too, and it counts. The limit is for the other bytes.
        let limit = LIMIT + h.page.layout_memory().0;
        h.page.set_layout_limit(limit);
        eval(&mut h, &format!("add({COUNT}, '{HIDDEN}')"));
        eval(&mut h, &start);
        h.page.display_list();
        assert_eq!((ends(&mut h), long_lists(&h)), (vec![], 0), "{name}");
        h.clock.advance(1100.0);
        h.page.pump();
        h.page.display_list();
        // The page refuses the frame. The frame stopped before it made a list for each paragraph, and the lists that
        // stay are the ones of the pass of the cascade that tried again.
        assert_eq!(ends(&mut h), ["http://portal.test/"], "{name}: {:?}", h.page.layout_memory());
        let made = long_lists(&h);
        assert!(2 * COUNT * LIST > LIMIT && made < COUNT, "{name}: {made} paragraphs have a list of {LIST} bytes");
        // The frames after the refusal make no more.
        for frame in 0..5 {
            h.clock.advance(100.0);
            h.page.pump();
            h.page.display_list();
            let now = long_lists(&h);
            assert!(now < COUNT, "{name}: frame {frame}: {now} paragraphs have a list of {LIST} bytes");
        }
        assert_eq!(ends(&mut h), [""; 0], "{name}");
        assert!(h.page.layout_memory().1 <= limit, "{name}");
        // The page shows the document again after the effects go away.
        eval(&mut h, "for (const p of document.querySelectorAll('p')) { p.className = ''; for (const a of p.getAnimations()) a.cancel(); } 0");
        assert_eq!(eval(&mut h, "document.body.getBoundingClientRect().width > 0"), "true", "{name}");
        assert_eq!((ends(&mut h), long_lists(&h)), (vec![], 0), "{name}");
    }
}

#[test]
fn the_frames_of_an_animation_near_the_limit_run() {
    // The styles of a frame take the place of the styles of the frame before it, so the frames need no room for a
    // second set of styles.
    let list = (0..1000).map(|i| format!("{i}px 0 red")).collect::<Vec<_>>().join(",");
    let sheet = format!("@keyframes k {{ from {{ text-shadow: 0 0 red }} to {{ text-shadow: {list} }} }} p.on {{ animation: k 100s linear infinite }}");
    let mut peak = DEFAULT_LAYOUT_BYTES;
    for limit in [None, Some(5)] {
        let mut h = harness(&format!("<!doctype html><style>{sheet}</style><body></body>"));
        if let Some(part) = limit {
            h.page.set_layout_limit(peak / 4 * part);
        }
        eval(&mut h, &format!("{ADD} add(50, '{HIDDEN}')"));
        eval(&mut h, "for (const p of document.querySelectorAll('p')) p.className = 'on'; 0");
        for _ in 0..60 {
            h.clock.advance(100.0);
            h.page.pump();
            h.page.display_list();
        }
        assert_eq!(ends(&mut h), [""; 0], "{limit:?}: {:?}", h.page.layout_memory());
        assert!(eval(&mut h, "getComputedStyle(document.querySelector('p')).textShadow.split('px,').length") == "1000", "{limit:?}");
        peak = h.page.layout_memory().1;
        assert!(peak > 50 * 1000 * 16, "{limit:?}: {peak}");
    }
}

/// The pages of the tests of the styles that the tree builder makes: the content of a paragraph and a style sheet. In the
/// first page a paragraph has no such style. In the others it has the style of a text box, and in the last one the styles
/// of nine anonymous blocks too.
const BUILDER_STYLES: [(&str, &str); 3] = [
    ("", ""),
    ("x", ""),
    ("a<b></b>b<b></b>c<b></b>d<b></b>e<b></b>f<b></b>g<b></b>h<b></b>i", "b { display: block; text-shadow: none }"),
];

#[test]
fn the_styles_of_the_tree_builder_take_no_part_of_the_lists_of_their_elements() {
    // Each paragraph has its own list of 2000 shadows.
    let lists = 50 * 2000 * std::mem::size_of::<gloria::style::Shadow>();
    for (content, sheet) in BUILDER_STYLES {
        let mut h = harness(&format!("<!doctype html><style>{sheet}</style><body></body>"));
        eval(&mut h, &format!("{ADD} {SHADOWS} add(50, '<p style=\"visibility:hidden\">{content}</p>')"));
        h.page.display_list();
        let small = h.page.layout_memory().0;
        let mut counts = Vec::new();
        // The new styles go into the fragment tree without a layout pass.
        eval(&mut h, "shadows(2000)");
        h.page.display_list();
        counts.push(h.page.layout_memory().0);
        // A layout pass builds the boxes of the paragraphs again, while the styles of the old boxes have the lists.
        eval(&mut h, "document.body.appendChild(document.createElement('i')); 0");
        counts.push(h.page.layout_memory().0);
        eval(&mut h, "for (const p of document.querySelectorAll('p')) p.append('z'); 0");
        counts.push(h.page.layout_memory().0);
        // A build of the box tree from nothing.
        h.page.check_incremental().unwrap();
        counts.push(h.page.layout_memory().0);
        // The first new style of an element after a layout pass is an addition: the bound has the old styles too.
        for count in &counts {
            assert!(*count >= small + lists && *count < 2 * small + lists + lists / 16, "{content}: {small} {lists} {counts:?}");
        }
    }
    // A list that 200 paragraphs inherit: the count has the bytes of one list, with and without the text boxes.
    let list = 20000 * std::mem::size_of::<gloria::style::Shadow>();
    for content in ["", "x"] {
        let mut h = harness("<!doctype html><style>body { visibility: hidden }</style><body></body>");
        eval(&mut h, &format!("{ADD} add(200, '<p>{content}</p>')"));
        let small = h.page.layout_memory().0;
        eval(&mut h, "document.body.style.textShadow = Array.from({ length: 20000 }, (_, i) => i + 'px 0 red').join(','); 0");
        let mut counts = vec![h.page.layout_memory().0];
        eval(&mut h, "document.body.appendChild(document.createElement('i')); 0");
        counts.push(h.page.layout_memory().0);
        h.page.check_incremental().unwrap();
        counts.push(h.page.layout_memory().0);
        for count in &counts {
            assert!(*count + 4096 >= small + list && *count < 2 * small + list + list / 16, "{content:?}: {small} {list} {counts:?}");
        }
    }
}

#[test]
fn lists_behind_the_styles_of_the_tree_builder_are_too_large() {
    // One paragraph has a list of 144 000 bytes, so four of them are above the limit. Each task builds the boxes of
    // a paragraph again while the styles of its old boxes have its list.
    for (content, sheet) in &BUILDER_STYLES[1..] {
        let mut h = limited();
        eval(&mut h, &format!("{ADD} const s = document.createElement('style'); s.textContent = '{sheet}'; document.head.appendChild(s); const list = Array.from({{ length: 3000 }}, (_, i) => i + 'px 0 red').join(','); 0"));
        let mut steps = 0;
        let mut found = Vec::new();
        while found.is_empty() && steps < 40 {
            steps += 1;
            eval(&mut h, &format!("add(1, '<p style=\"visibility:hidden\">{content}</p>'); document.body.lastChild.style.textShadow = list; 0"));
            found = ends(&mut h);
            if found.is_empty() {
                eval(&mut h, "document.body.lastChild.append('z'); 0");
                found = ends(&mut h);
            }
        }
        assert_eq!(found, ["http://portal.test/"], "{content}: {:?} after {steps} paragraphs", h.page.layout_memory());
        assert!(steps <= 4, "{content}: {steps}");
        assert!(h.page.layout_memory().1 <= LIMIT, "{content}");
    }
}

/// A sheet with a text of 50 000 bytes in `--x`, and a rule that makes a text of 100 001 bytes from it.
fn doubled(selector: &str) -> String {
    format!("<!doctype html><style>:root {{ --x: {} }} body {{ visibility: hidden }} {selector} {{ --y: var(--x) var(--x) }}</style><body></body>", "x".repeat(50000))
}

#[test]
fn a_map_of_custom_properties_counts_in_full_for_each_number_of_owners() {
    // Each `div` makes a text of 100 001 bytes. Its children inherit its map: the map has 1, 2, 10, or 41 owners.
    let texts = 50 * 100_001;
    for kids in [0, 1, 9, 40] {
        let content = format!("<div>{}</div>", "<i></i>".repeat(kids));
        let mut small = harness(&doubled("s"));
        eval(&mut small, &format!("{ADD} add(50, '{content}')"));
        let small = small.page.layout_memory().0;
        let mut h = harness(&doubled("div"));
        eval(&mut h, &format!("{ADD} add(50, '{content}')"));
        let mut counts = vec![h.page.layout_memory().0];
        // A layout pass.
        eval(&mut h, "document.body.appendChild(document.createElement('b')); 0");
        counts.push(h.page.layout_memory().0);
        h.page.check_incremental().unwrap();
        counts.push(h.page.layout_memory().0);
        for count in &counts {
            assert!(*count >= small + texts && *count < small + texts + texts / 16, "{kids} children: {small} {texts} {counts:?}");
        }
    }
    // A map that the body makes and that 2000 elements inherit counts one time.
    let mut small = harness(&doubled("s"));
    eval(&mut small, &format!("{ADD} add(2000, '<p></p>')"));
    let small = small.page.layout_memory().0;
    let mut h = harness(&doubled("body"));
    eval(&mut h, &format!("{ADD} add(2000, '<p></p>')"));
    let count = h.page.layout_memory().0;
    assert!(count + 4096 >= small + 100_001 && count < small + 100_001 + 4096, "{small} {count}");
}

#[test]
fn maps_of_custom_properties_with_many_owners_are_too_large() {
    // Each task adds a `div` whose map holds 100 001 bytes of text and has ten owners: six of them are above the limit.
    let content = format!("<div>{}</div>", "<i></i>".repeat(9));
    let mut small = harness(&doubled("s"));
    small.page.set_layout_limit(LIMIT);
    let mut h = harness(&doubled("div"));
    h.page.set_layout_limit(LIMIT);
    let mut steps = 0;
    let mut found = Vec::new();
    while found.is_empty() && steps < 40 {
        steps += 1;
        eval(&mut small, &format!("{ADD} add(1, '{content}')"));
        eval(&mut h, &format!("{ADD} add(1, '{content}')"));
        found = ends(&mut h);
    }
    assert_eq!(found, ["http://portal.test/"], "{:?} after {steps} elements", h.page.layout_memory());
    assert!(steps <= 6, "{steps}");
    assert!(h.page.display_list().items.is_empty());
    assert!(h.page.layout_memory().1 <= LIMIT, "{:?}", h.page.layout_memory());
    // The same elements without the texts are small.
    assert_eq!(ends(&mut small), [""; 0]);
}

/// Advances the time of the page by `frames` frames of 100 ms.
fn run_frames(h: &mut Harness, frames: usize) {
    for _ in 0..frames {
        h.clock.advance(100.0);
        h.page.pump();
        h.page.display_list();
    }
}

#[test]
fn the_styles_that_the_animator_keeps_take_no_part_of_the_lists_of_their_elements() {
    // Each paragraph has its own list of 2000 shadows, and an effect on another property. The animator keeps the base
    // style of the cascade and a style for each keyframe: they have the list too.
    let lists = 50 * 2000 * std::mem::size_of::<gloria::style::Shadow>();
    for sheet in [
        "@keyframes k { from { opacity: 0.5 } to { opacity: 1 } } p { animation: k 100s linear infinite }",
        "@keyframes k { from { opacity: 0.5 } 50% { opacity: 0.2 } to { opacity: 1 } } p { animation: k 100s linear infinite }",
        "@keyframes k { from { transform: scale(0.5) } to { transform: none } } p { animation: k 100s linear infinite }",
        "p { opacity: 0.9; transition: opacity 100s linear } p.on { opacity: 0.5 }",
    ] {
        let mut h = harness(&format!("<!doctype html><style>{sheet}</style><body></body>"));
        eval(&mut h, &format!("{ADD} {SHADOWS} add(50, '{HIDDEN}')"));
        eval(&mut h, "for (const p of document.querySelectorAll('p')) p.className = 'on'; 0");
        run_frames(&mut h, 2);
        let small = h.page.layout_memory().0;
        let mut counts = Vec::new();
        eval(&mut h, "shadows(2000)");
        h.page.display_list();
        counts.push(h.page.layout_memory().0);
        // A layout pass counts the style of each paragraph again.
        eval(&mut h, "document.body.appendChild(document.createElement('i')); 0");
        counts.push(h.page.layout_memory().0);
        // Each frame gives the style slot a new style with the list, while a box has the style before it.
        run_frames(&mut h, 3);
        counts.push(h.page.layout_memory().0);
        eval(&mut h, "document.body.appendChild(document.createElement('i')); 0");
        counts.push(h.page.layout_memory().0);
        h.page.check_incremental().unwrap();
        counts.push(h.page.layout_memory().0);
        for count in &counts {
            assert!(*count + lists / 16 >= small + lists && *count < 2 * small + lists + lists / 16, "{sheet}: {small} {lists} {counts:?}");
        }
        assert_eq!(ends(&mut h), [""; 0], "{sheet}");
    }
}

#[test]
fn the_keyframes_of_an_element_count() {
    // One paragraph has 20 animations with 20 keyframes each, and each keyframe has its own list of 500 shadows.
    let lists = 20 * 20 * 500 * std::mem::size_of::<gloria::style::Shadow>();
    let list = (0..500).map(|i| format!("{i}px 0 red")).collect::<Vec<_>>().join(",");
    let frames = (0..20).map(|i| format!("{}% {{ text-shadow: {i}px {list} }}", i * 5)).collect::<Vec<_>>().join(" ");
    let rules = (0..20).map(|i| format!("@keyframes k{i} {{ {frames} }}")).collect::<Vec<_>>().join(" ");
    let names = (0..20).map(|i| format!("k{i} 100s")).collect::<Vec<_>>().join(",");
    let starts = [
        ("@keyframes", format!("document.querySelector('p').style.animation = '{names}'; 0")),
        ("animate()", format!("for (let i = 0; i < 20; i++) document.querySelector('p').animate(Array.from({{ length: 20 }}, (_, j) => ({{ textShadow: j + 'px {list}' }})), 100000); 0")),
    ];
    for (name, start) in &starts {
        let mut h = harness(&format!("<!doctype html><style>{rules}</style><body>{HIDDEN}</body>"));
        h.page.display_list();
        let small = h.page.layout_memory().0;
        eval(&mut h, start);
        h.page.display_list();
        let held = h.page.layout_memory().0;
        assert!(held >= small + lists && held < 2 * small + lists + lists / 4, "{name}: {small} {lists} {held}");
        run_frames(&mut h, 3);
        let held = h.page.layout_memory().0;
        assert!(held >= small + lists && held < 2 * small + lists + lists / 4, "{name}: {small} {lists} {held}");
        // The bytes go back with the animations.
        eval(&mut h, "const p = document.querySelector('p'); p.style.animation = ''; for (const a of p.getAnimations()) a.effect = null; 0");
        run_frames(&mut h, 2);
        assert!(h.page.layout_memory().0 < 2 * small, "{name}: {small} {:?}", h.page.layout_memory());
        assert_eq!(ends(&mut h), [""; 0], "{name}");
        // With a small limit, the page refuses the keyframes, and it stops before it makes all of them. The keyframes of a
        // sheet count when the parser makes them.
        let mut h = limited();
        eval(&mut h, &format!("document.body.innerHTML = '{HIDDEN}'; 0"));
        assert_eq!(ends(&mut h), [""; 0], "{name}");
        let sheet = *name == "@keyframes";
        if sheet {
            eval(&mut h, &format!("const s = document.createElement('style'); s.textContent = '{rules}'; document.head.appendChild(s); 0"));
        } else {
            eval(&mut h, start);
        }
        assert_eq!(ends(&mut h), ["http://portal.test/"], "{name}: {:?}", h.page.layout_memory());
        run_frames(&mut h, 3);
        assert_eq!(ends(&mut h), [""; 0], "{name}");
        assert!(h.page.layout_memory().1 <= LIMIT, "{name}");
        let end = if sheet { "document.querySelector('style').remove(); 0" } else { "for (const a of document.querySelector('p').getAnimations()) a.effect = null; 0" };
        eval(&mut h, end);
        assert_eq!(eval(&mut h, "document.querySelector('p').getBoundingClientRect().width > 0"), "true", "{name}");
        assert_eq!(ends(&mut h), [""; 0], "{name}");
    }
}

#[test]
fn the_values_of_a_transition_and_the_base_style_under_an_effect_count() {
    let lists = 50 * 2000 * std::mem::size_of::<gloria::style::Shadow>();
    // A transition keeps its start value and its end value, and the base style has the list of the cascade. The style
    // slot has the list of the frame.
    let mut h = harness("<!doctype html><style>p { transition: text-shadow 100s linear }</style><body></body>");
    eval(&mut h, &format!("{ADD} {SHADOWS} add(50, '{HIDDEN}')"));
    h.page.display_list();
    let small = h.page.layout_memory().0;
    eval(&mut h, "shadows(1999)");
    h.page.display_list();
    eval(&mut h, "shadows(2000)");
    run_frames(&mut h, 3);
    let mut counts = vec![h.page.layout_memory().0];
    eval(&mut h, "document.body.appendChild(document.createElement('i')); 0");
    counts.push(h.page.layout_memory().0);
    h.page.check_incremental().unwrap();
    counts.push(h.page.layout_memory().0);
    for count in &counts {
        assert!(*count + lists / 16 >= small + 4 * lists && *count < 2 * small + 5 * lists + lists / 16, "{small} {lists} {counts:?}");
    }
    // An animation gives the style slot small lists after its delay. Then only the base style has the list of the
    // cascade.
    let sheet = "@keyframes k { from { text-shadow: 0 0 red } to { text-shadow: 3px 3px blue } } p { animation: k 100s linear 1s infinite }";
    let mut h = harness(&format!("<!doctype html><style>{sheet}</style><body></body>"));
    eval(&mut h, &format!("{ADD} {SHADOWS} add(50, '{HIDDEN}')"));
    h.page.display_list();
    let small = h.page.layout_memory().0;
    eval(&mut h, "shadows(2000)");
    h.page.display_list();
    let mut counts = vec![h.page.layout_memory().0];
    run_frames(&mut h, 15);
    assert_eq!(long_lists(&h), 0);
    counts.push(h.page.layout_memory().0);
    eval(&mut h, "document.body.appendChild(document.createElement('i')); 0");
    run_frames(&mut h, 1);
    counts.push(h.page.layout_memory().0);
    h.page.check_incremental().unwrap();
    run_frames(&mut h, 1);
    counts.push(h.page.layout_memory().0);
    // Before the next layout pass, the count has the list also for the style that the boxes had.
    for count in &counts {
        assert!(*count >= small + lists && *count < 2 * (small + lists) + lists / 16, "{small} {lists} {counts:?}");
    }
    assert!(counts[2] < 2 * small + lists + lists / 16 && counts[3] < 2 * small + lists + lists / 16, "{small} {lists} {counts:?}");
}

// ---- The count at the allocation (`crate::count`) ----

/// `list(n)` is the text of a `text-shadow` list with `n` shadows.
const LIST: &str = "function list(n) { return Array.from({ length: n }, (_, i) => i + 'px 0 red').join(','); }";
/// The bytes of one shadow of a `text-shadow` list.
const SHADOW: usize = std::mem::size_of::<gloria::style::Shadow>();

fn counted(h: &mut Harness) -> usize {
    h.page.display_list();
    h.page.layout_memory().0
}

/// A node that leaves the document loses its style. A script that keeps the node keeps no list of the style: the
/// bytes leave the count with the node, and they come back with it.
#[test]
fn a_list_of_a_removed_node_that_a_script_keeps_leaves_the_count() {
    let list = 2000 * SHADOW;
    let mut h = harness("<!doctype html><body><p id=p>x</p></body>");
    eval(&mut h, &format!("{LIST} var p = document.getElementById('p'); p.style.textShadow = list(2000); 0"));
    let with = counted(&mut h);
    assert!(with > list, "{with}");
    eval(&mut h, "p.remove(); 0");
    let without = counted(&mut h);
    assert!(without + list <= with, "{with} {without}");
    assert_eq!(eval(&mut h, "p.style.textShadow.split(',').length"), "2000");
    eval(&mut h, "document.body.appendChild(p); 0");
    let again = counted(&mut h);
    assert!(again >= without + list && again < with + 1024, "{with} {without} {again}");
}

/// The page keeps the styles that a script reads in an element without a box (`Core::style_of`). Each of them counts
/// with its list while the page keeps it.
#[test]
fn the_kept_styles_of_the_reads_of_a_script_are_in_the_count() {
    let each = STYLE + 100 * SHADOW;
    let mut h = harness("<!doctype html><body><div id=w style='display:none'></div></body>");
    eval(&mut h, &format!("{LIST} var w = document.getElementById('w'); w.innerHTML = '<p></p>'.repeat(500); for (const c of w.children) c.style.textShadow = list(100); 0"));
    let before = counted(&mut h);
    assert!(before < 100 * each, "{before}");
    h.page.eval("var n = 0; for (const c of w.children) n += getComputedStyle(c).textShadow.length; 0").unwrap();
    let read = h.page.layout_memory().0;
    assert!(read >= before + 500 * each, "{before} {read}");
    // A change of the tree makes the kept styles old: the next read drops them.
    h.page.eval("w.lastChild.remove(); getComputedStyle(w.firstChild).display").unwrap();
    let after = h.page.layout_memory().0;
    assert!(after < before + 4 * each, "{before} {after}");
}

/// An element with `display: contents` has a style and no box. Its lists count.
#[test]
fn the_lists_of_the_elements_without_a_box_are_in_the_count() {
    let mut h = harness("<!doctype html><body></body>");
    eval(&mut h, &format!("{LIST} document.body.innerHTML = '<div style=\"display:contents\">x</div>'.repeat(50); 0"));
    let before = counted(&mut h);
    eval(&mut h, "for (const d of document.body.children) d.style.textShadow = list(200); 0");
    let after = counted(&mut h);
    assert!(after >= before + 50 * 200 * SHADOW, "{before} {after}");
}

/// Lists, custom properties, effects, pseudo-elements, and reads in an element without a box: when the script removes
/// all of them and the engine collects, the page counts the bytes of the empty document again.
#[test]
fn the_count_goes_back_to_the_count_of_the_empty_document() {
    let mut h = harness("<!doctype html><style>p::before { content: 'a' } .k { animation: k 9s infinite; transition: text-shadow 5s } @keyframes k { to { --x: 1px; text-shadow: 1px 1px red, 2px 2px blue } } @property --x { syntax: '<length>'; inherits: false; initial-value: 0px }</style><body></body>");
    let frames = |h: &mut Harness| {
        for _ in 0..3 {
            h.clock.advance(100.0);
            h.page.pump();
            h.page.display_list();
        }
    };
    frames(&mut h);
    let empty = h.page.layout_memory().0;
    eval(&mut h, &format!("{LIST} var kept = []; for (let i = 0; i < 60; i++) {{ const p = document.createElement('p'); p.textContent = 'x'; p.style.textShadow = list(50 + i); p.style.setProperty('--y', 'v'.repeat(1000 + i)); if (i % 3 == 0) p.className = 'k'; if (i % 4 == 0) kept.push(p.animate({{ textShadow: [list(20), list(30)] }}, 1e6)); if (i % 5 == 0) p.style.display = 'none'; p.innerHTML += '<b>y</b>'; document.body.appendChild(p); kept.push(p); }} 0"));
    frames(&mut h);
    eval(&mut h, "for (const b of document.querySelectorAll('b')) getComputedStyle(b).color; for (const p of document.querySelectorAll('p')) p.style.textShadow = list(40); 0");
    frames(&mut h);
    let full = h.page.layout_memory().0;
    assert!(full > empty + 60 * (STYLE + 40 * SHADOW), "{empty} {full}");
    assert_eq!(ends(&mut h), [""; 0]);
    eval(&mut h, "document.body.textContent = ''; kept = null; 0");
    frames(&mut h);
    h.page.gc();
    frames(&mut h);
    assert_eq!(h.page.layout_memory().0, empty, "the page with the content counted {full}");
}

/// The lists of the styles of a foreign frame count in the part of the foreign documents. 30 lists of 9600 bytes
/// are more than one half of 512 KiB. The text does not show, so the display list has no copy of a list.
#[test]
fn the_lists_of_a_foreign_frame_are_in_its_half() {
    let script = format!("{LIST} document.body.style.visibility = 'hidden'; document.body.innerHTML = '<p>x</p>'.repeat(30); for (const p of document.querySelectorAll('p')) p.style.textShadow = list(200); 0");
    let mut h = framed(&format!("{B}/frame"));
    eval_frame(&mut h, &script);
    assert_eq!(ends(&mut h), [format!("{B}/frame")]);
    assert_eq!(eval_frame(&mut h, WIDTH), "0");
    assert_eq!(eval(&mut h, "document.getElementById('top').getBoundingClientRect().width > 0"), "true");
    assert!(h.page.layout_memory().0 < 30 * 200 * SHADOW);
    // A frame of the origin of the page has the limit of the page.
    let mut h = framed(&format!("{A}/frame"));
    eval_frame(&mut h, &script);
    assert_eq!(ends(&mut h), [""; 0]);
    assert!(h.page.layout_memory().0 > 30 * 200 * SHADOW);
}

/// A script reads the style of an element without a box. The page keeps such styles for the next reads. Above the
/// limit it drops the kept ones and makes the style again. If that one style does not fit, the read gives no value,
/// and the page refuses the document.
#[test]
fn a_read_of_one_style_that_does_not_fit_ends_the_document() {
    let mut h = limited();
    eval(&mut h, "document.documentElement.style.setProperty('--l', Array.from({ length: 8000 }, (_, i) => i + 'px 0 red').join(',')); document.body.innerHTML = '<p id=v>shown</p><div style=\"display: none\"><p id=h style=\"text-shadow: var(--l), var(--l), var(--l), var(--l)\">t</p><p id=s>t</p></div>'; 0");
    assert_eq!(ends(&mut h), [""; 0]);
    assert_eq!(eval(&mut h, "[getComputedStyle(document.getElementById('s')).display, document.getElementById('v').offsetHeight > 0].join()"), "block,true");
    assert_eq!(eval(&mut h, "getComputedStyle(document.getElementById('h')).textShadow"), "");
    assert_eq!(ends(&mut h), ["http://portal.test/"]);
    assert_eq!(eval(&mut h, "document.getElementById('v').offsetHeight"), "0");
    // The page tries again after a change.
    eval(&mut h, "document.getElementById('h').remove(); 0");
    assert_eq!(eval(&mut h, "[getComputedStyle(document.getElementById('s')).display, document.getElementById('v').offsetHeight > 0].join()"), "block,true");
    assert_eq!(ends(&mut h), [""; 0]);
}

/// The values that the parser of a style sheet makes count for the document when the parser makes them: the texts
/// of the custom properties of 20 000 rules do not fit. The page refuses the document while the sheet is there.
#[test]
fn the_values_of_a_sheet_that_do_not_fit_end_the_document() {
    const RULES: &str = "Array.from({ length: 20000 }, (_, i) => '.a' + i + ' { --v' + i + ': ' + 'x'.repeat(100) + ' }').join(' ')";
    // A `style` element.
    let mut h = limited();
    eval(&mut h, "document.body.innerHTML = '<p id=v>shown</p>'; 0");
    let small = h.page.layout_memory().0;
    assert_ne!(eval(&mut h, "document.getElementById('v').offsetHeight"), "0");
    eval(&mut h, &format!("var s = document.createElement('style'); s.textContent = {RULES}; document.head.appendChild(s); 0"));
    assert_eq!(ends(&mut h), ["http://portal.test/"]);
    // The parser stopped at the limit, and the page dropped the parsed sheets of the refused document.
    assert!(h.page.layout_memory().0 <= small, "{}", h.page.layout_memory().0);
    assert_eq!(eval(&mut h, "document.getElementById('v').offsetHeight"), "0");
    // The sheet goes away: its values go away, and the page shows the document again.
    eval(&mut h, "s.remove(); 0");
    assert_ne!(eval(&mut h, "document.getElementById('v').offsetHeight"), "0");
    assert!(h.page.layout_memory().0.abs_diff(small) < 1024, "{} {small}", h.page.layout_memory().0);
    assert_eq!(ends(&mut h), [""; 0]);
    // A sheet that a script makes, and a rule that a script adds.
    eval(&mut h, &format!("var c = new CSSStyleSheet(); c.replaceSync({RULES}); document.adoptedStyleSheets = [c]; 0"));
    assert_eq!(ends(&mut h), ["http://portal.test/"]);
    eval(&mut h, "document.adoptedStyleSheets = []; 0");
    assert_ne!(eval(&mut h, "document.getElementById('v').offsetHeight"), "0");
    eval(&mut h, "var t = document.createElement('style'); document.head.appendChild(t); t.sheet.insertRule('p { --big: ' + 'x'.repeat(1000000) + ' }', 0); 0");
    assert_eq!(ends(&mut h), ["http://portal.test/"]);
    eval(&mut h, "t.sheet.deleteRule(0); 0");
    assert_ne!(eval(&mut h, "document.getElementById('v').offsetHeight"), "0");
    assert!(h.page.layout_memory().0.abs_diff(small) < 1024, "{} {small}", h.page.layout_memory().0);
}
