//! The attack tests of a second independent review of the count of the layout limit (docs/browser-design.md, section 9,
//! "The layout limit"): a style that stays in its slot while the style of its parent gets other objects, the styles of
//! the elements without a box, and the styles that a script reads.

mod common;

use common::{harness, Harness};
use gloria::dom::DomTree;
use gloria::find::FindOptions;
use gloria::navigate::PageEvent;

const LIMIT: usize = 1 << 19;
/// The bytes of one shadow of a `text-shadow` list.
const SHADOW: usize = std::mem::size_of::<gloria::style::Shadow>();

fn limited(html: &str) -> Harness {
    let mut h = harness(html);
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

/// Advances the time of the page by `frames` frames of `ms` milliseconds.
fn run_frames(h: &mut Harness, frames: usize, ms: f64) {
    for _ in 0..frames {
        h.clock.advance(ms);
        h.page.pump();
        h.page.display_list();
    }
}

/// `list(n, k)` is the text of a `text-shadow` list with `n` shadows.
const LIST: &str = "function list(n, k) { return Array.from({ length: n }, (_, i) => (i + (k || 0)) + 'px 0 red').join(','); }";

/// Each style that a style slot of the document or of its shadow trees holds, with the slots of the pseudo-elements.
fn slot_styles(h: &Harness) -> Vec<std::rc::Rc<gloria::style::ComputedStyle>> {
    let dom = h.page.dom();
    let mut out = Vec::new();
    for n in dom.composed_descendants(dom.document()) {
        out.extend(dom.style(n).cloned());
        out.extend(gloria::dom::Pseudo::ALL.iter().filter_map(|p| dom.pseudo_style(n, *p).cloned()));
    }
    out
}

/// The bytes of the texts of the custom property `name` that the style slots hold: each text counts one time.
fn texts(h: &Harness, name: &str) -> usize {
    let mut seen = std::collections::HashMap::new();
    for s in slot_styles(h) {
        if let Some(text) = s.custom.get(name) {
            seen.insert(text.address(), text.len());
        }
    }
    seen.values().sum()
}

/// The bytes of the `text-shadow` lists that the style slots hold: each list counts one time.
fn shadow_bytes(h: &Harness) -> usize {
    let mut seen = std::collections::HashMap::new();
    for s in slot_styles(h) {
        seen.insert(s.text_shadow.address(), s.text_shadow.len() * SHADOW);
    }
    seen.values().sum()
}

/// The bytes of the lists of `font-feature-settings` that the style slots hold: each list counts one time.
fn feature_bytes(h: &Harness) -> usize {
    let mut seen = std::collections::HashMap::new();
    for s in slot_styles(h) {
        if let Some(l) = &s.inherited.font.features.0 {
            seen.insert(l.address(), std::mem::size_of_val(&**l));
        }
    }
    seen.values().sum()
}

/// A child that declares a custom property has a copy of the map of its parent, and a copy counts no text. The parent
/// changes a value that the child declares too: the map of the child has the same values, so the child keeps its
/// copy, and the map that made the texts goes away.
#[test]
fn the_texts_of_a_map_count_after_the_parent_changed_a_value_that_the_child_declares() {
    // With the estimate that the count at the allocation replaced: 40 children hold 40 texts of 100 001 bytes, the page counts 168 373 bytes, and the limit is 524 288.
    // `#p` makes a text of 100 001 bytes for `--y`. Each round gives `#p` another `--k`, which each child declares:
    // `#p` makes the text again. Then one child gets another `--q`: its new map is a copy of the map of `#p` of that
    // round. After 40 rounds, each child has the text of another round.
    let sheet = format!(":root {{ --x: {} }} body {{ visibility: hidden }} #p {{ --y: var(--x) var(--x); --k: 0 }} .c {{ --k: 0 }}", "x".repeat(50000));
    let mut h = limited(&format!("<!doctype html><style>{sheet}</style><body><div id=p>{}</div></body>", "<i class=c></i>".repeat(40)));
    assert_eq!((ends(&mut h), texts(&h, "--y")), (vec![], 100_001));
    let mut found = Vec::new();
    for round in 0..40 {
        eval(&mut h, &format!("document.getElementById('p').style.setProperty('--k', {round} + 1); 0"));
        h.page.display_list();
        eval(&mut h, &format!("document.querySelectorAll('.c')[{round}].style.setProperty('--q', {round}); 0"));
        h.page.display_list();
        found.extend(ends(&mut h));
        if !found.is_empty() {
            break;
        }
    }
    // A layout pass counts each style again.
    eval(&mut h, "document.body.appendChild(document.createElement('b')); 0");
    found.extend(ends(&mut h));
    let (real, count) = (texts(&h, "--y"), h.page.layout_memory().0);
    assert!(!found.is_empty() || count + 4096 >= real, "the maps hold {real} bytes of texts, the page counts {count} bytes, the limit is {LIMIT}, and the page did not refuse the document");
}

/// The children of an element with a registered property that does not inherit get a copy of its map without that
/// value (`CustomMap::child`). The copy counts no text. The element changes the value: the children get a copy with
/// the same values, they keep their styles, and the map that made the texts goes away.
#[test]
fn the_texts_of_the_map_of_the_children_count_after_the_parent_changed_a_property_that_does_not_inherit() {
    // With the estimate that the count at the allocation replaced: 40 children hold 40 texts of 100 001 bytes, the page counts 194 847 bytes, and the limit is 524 288.
    let sheet = format!("@property --own {{ syntax: '*'; inherits: false; initial-value: 0 }} :root {{ --x: {} }} body {{ visibility: hidden }} #p {{ --y: var(--x) var(--x) }} .c.b {{ outline-color: blue }}", "x".repeat(50000));
    let mut h = limited(&format!("<!doctype html><style>{sheet}</style><body><div id=p>{}</div></body>", "<i class=c></i>".repeat(40)));
    assert_eq!((ends(&mut h), texts(&h, "--y")), (vec![], 100_001));
    let mut found = Vec::new();
    for round in 0..40 {
        eval(&mut h, &format!("document.getElementById('p').style.setProperty('--own', {round} + 1); 0"));
        h.page.display_list();
        // The new style of one child has the map that `#p` gives to its children now.
        eval(&mut h, &format!("document.querySelectorAll('.c')[{round}].classList.toggle('b'); 0"));
        h.page.display_list();
        found.extend(ends(&mut h));
        if !found.is_empty() {
            break;
        }
    }
    // A layout pass counts each style again.
    eval(&mut h, "document.body.appendChild(document.createElement('b')); 0");
    found.extend(ends(&mut h));
    let (real, count) = (texts(&h, "--y"), h.page.layout_memory().0);
    assert!(!found.is_empty() || count + 4096 >= real, "the maps hold {real} bytes of texts, the page counts {count} bytes, the limit is {LIMIT}, and the page did not refuse the document");
}

/// A child with a value of its own in the group of the inherited properties has the inner groups of its parent, and it
/// does not count them. The parent gets a new style with a new inner group, and the child keeps its style, because
/// its values are the same: the old inner group is in the count of no style.
#[test]
fn a_group_of_the_parent_counts_after_the_parent_got_a_new_one_and_the_child_kept_its_style() {
    // With the estimate that the count at the allocation replaced: 40 children hold 40 lists of 24 000 bytes (960 000 bytes), the page counts 171 410 bytes, and the limit is 524 288.
    // `#p` declares a list of 3000 font features (24 000 bytes). Each round gives `#p` another `fill`, which each child
    // declares, so `#p` gets a new group of the font properties. Then one child gets another `fill`: its new style has
    // the group of that round. No change needs a layout pass.
    let tags: Vec<String> = (0..3000).map(|i| format!("'{}' 1", [i / 1000, i / 100 % 10, i / 10 % 10, i % 10].map(|d| (b'a' + d as u8) as char).iter().collect::<String>())).collect();
    let sheet = format!("body {{ visibility: hidden }} #p {{ font-feature-settings: {} }} .c {{ fill: red }}", tags.join(","));
    let mut h = limited(&format!("<!doctype html><style>{sheet}</style><body><div id=p>{}</div></body>", "<i class=c></i>".repeat(40)));
    assert_eq!((ends(&mut h), feature_bytes(&h)), (vec![], 24_000));
    let mut found = Vec::new();
    for round in 0..40 {
        eval(&mut h, &format!("document.getElementById('p').style.fill = 'rgb(0,0,{round})'; 0"));
        h.page.display_list();
        eval(&mut h, &format!("document.querySelectorAll('.c')[{round}].style.fill = 'rgb(1,0,{round})'; 0"));
        h.page.display_list();
        found.extend(ends(&mut h));
        if !found.is_empty() {
            break;
        }
    }
    let (real, count) = (feature_bytes(&h), h.page.layout_memory().0);
    assert!(!found.is_empty() || count + 4096 >= real, "the styles hold {real} bytes of font features, the page counts {count} bytes, the limit is {LIMIT}, and the page did not refuse the document");
}

/// The cascade gives a style to each element, also to an element that gets no box. A layout pass counts only the
/// styles of the elements that the tree builder reads.
#[test]
fn the_styles_of_the_elements_without_a_box_count() {
    // With the estimate that the count at the allocation replaced: 80 elements in a `canvas` hold 3 840 000 bytes of shadows, the page counts 5376 bytes, and the limit is 524 288.
    let cases = [
        ("canvas", "<canvas id=w></canvas>", "p"),
        ("svg", "<svg id=w></svg>", "g"),
        ("details", "<details id=w><summary>s</summary></details>", "p"),
        ("content-visibility", "<div id=w style='content-visibility: hidden'></div>", "p"),
        ("select", "<select id=w></select>", "option"),
        ("video", "<video id=w></video>", "p"),
        ("textarea", "<textarea id=w></textarea>", "p"),
        ("object", "<object id=w></object>", "p"),
        ("progress", "<progress id=w></progress>", "p"),
        ("iframe", "<iframe id=w></iframe>", "p"),
    ];
    let mut failed = Vec::new();
    for (name, wrap, child) in cases {
        let mut h = limited(&format!("<!doctype html><body style='visibility: hidden'>{wrap}</body>"));
        eval(&mut h, &format!("{LIST} var w = document.getElementById('w'); var ns = w.namespaceURI; 0"));
        let mut found = Vec::new();
        // Each round adds two elements with a list of 1000 shadows (48 000 bytes) each: one pass of the cascade fits.
        for round in 0..40 {
            eval(&mut h, &format!("for (let i = 0; i < 2; i++) {{ const c = document.createElementNS(ns, '{child}'); c.style.textShadow = list(1000, {round} * 2 + i); w.appendChild(c); }} 0"));
            run_frames(&mut h, 1, 20.0);
            found.extend(ends(&mut h));
            if !found.is_empty() {
                break;
            }
        }
        let (real, count) = (shadow_bytes(&h), h.page.layout_memory().0);
        if found.is_empty() && count + 4096 < real {
            failed.push(format!("{name}: the style slots hold {real} bytes of shadows, and the page counts {count} bytes"));
        }
    }
    assert!(failed.is_empty(), "the limit is {LIMIT}, and the page did not refuse the document:\n{}", failed.join("\n"));
}

/// The children of a `details` element inherit from `::details-content`. A list of that pseudo-element counts one
/// time, not one time for each child.
#[test]
fn the_children_of_details_do_not_each_count_a_list_of_details_content() {
    // With the estimate that the count at the allocation replaced: one list of 48 000 bytes and 40 children: the page counts 2 101 320 bytes and refuses a document that holds less than 1/4 of the limit.
    let mut h = limited("<!doctype html><body style='visibility: hidden'><details open id=d><summary>s</summary></details></body>");
    eval(&mut h, &format!("{LIST} var d = document.getElementById('d'); var s = document.createElement('style'); s.textContent = 'details::details-content {{ text-shadow: ' + list(1000) + ' }}'; document.head.appendChild(s); d.insertAdjacentHTML('beforeend', '<p>x</p>'.repeat(40)); 0"));
    run_frames(&mut h, 2, 100.0);
    let (found, real, count) = (ends(&mut h), shadow_bytes(&h), h.page.layout_memory());
    assert!(found.is_empty() && count.0 < LIMIT, "the style slots hold {real} bytes of shadows, the page counted {count:?}, the limit is {LIMIT}, and the refusals are {found:?}");
}

/// The scenarios of the long runs: a name, the style sheet, the content of the body, and the script of one round.
const ROUNDS: [(&str, &str, &str, &str); 13] = [
    ("patches", "#p { text-shadow: 1px 1px red, 2px 2px blue, 3px 3px red }", "<div id=p><i>a</i><i>b</i><i>c</i><i>d</i></div>", "p.children[i % 4].style.outlineColor = i % 2 ? 'red' : 'blue';"),
    ("pseudo", ".c::before { content: 'x'; text-shadow: 1px 1px red, 2px 2px blue } .c.on::before { color: red } .c::after { content: 'y'; transition: color 1s }", "<div id=p><i class=c>a</i><i class=c>b</i></div>", "p.children[i % 2].classList.toggle('on');"),
    ("custom", "#p { --y: var(--k) var(--k) x } i { --z: var(--y) } b { color: var(--y, red) }", "<div id=p><i>a</i><b>b</b><i>c</i></div>", "p.style.setProperty('--k', 'k' + i % 7);"),
    ("control", "", "<div id=p><input id=f><textarea id=g></textarea></div>", "f.value = 'v' + i % 9; g.value = 'w' + i % 5;"),
    ("container", "#p { container-type: inline-size; width: 400px } @container (min-width: 300px) { i { text-shadow: 1px 1px red, 2px 2px blue } }", "<div id=p><i>a</i><i>b</i></div>", "p.style.width = i % 2 ? '200px' : '400px';"),
    ("display", "#p { text-shadow: 1px 1px red, 2px 2px blue } i::before { content: 'x' }", "<div id=p><i>a</i><i>b</i></div>", "p.style.display = i % 2 ? 'none' : '';"),
    ("remove", "#p { text-shadow: 1px 1px red, 2px 2px blue } i { box-shadow: 0 0 1px red, 0 0 2px red }", "<div id=p><i>a</i><i>b</i></div>", "const c = p.firstChild; c.remove(); if (i % 3) p.offsetWidth; p.appendChild(c);"),
    ("bars", "#p { overflow: scroll; height: 50px } #p::-webkit-scrollbar { width: 12px; background: red } #p::-webkit-scrollbar-thumb { background: blue; box-shadow: 0 0 1px red } #p.on::-webkit-scrollbar-thumb { background: green }", "<div id=p><i>a</i><br><br><br><br><br><i>b</i></div>", "p.classList.toggle('on');"),
    ("transition", "i { transition: opacity 0.05s, text-shadow 0.05s } i.on { opacity: 0.5; text-shadow: 1px 1px red, 2px 2px blue }", "<div id=p><i>a</i><i>b</i></div>", "p.children[i % 2].classList.toggle('on');"),
    ("slot", "", "<div id=p><i>a</i><i slot=b>b</i></div>", "if (!p.shadowRoot) p.attachShadow({ mode: 'open' }).innerHTML = '<style>slot { text-shadow: 1px 1px red, 2px 2px blue } ::slotted(i) { outline: 1px solid red }</style><slot></slot><u><slot name=b></slot></u>'; p.children[i % 2].slot = p.children[i % 2].slot ? '' : 'b';"),
    ("first-line", "#p::first-line { text-shadow: 1px 1px red, 2px 2px blue } #p.on::first-line { color: red } #p::first-letter { color: blue }", "<div id=p>some text <i>a</i><i>b</i></div>", "p.classList.toggle('on');"),
    ("details", "details::details-content { color: red } summary::marker { color: blue }", "<details id=p><summary>s</summary><i>a</i><i>b</i></details>", "p.open = !p.open;"),
    ("dialog", "dialog::backdrop { background: red; box-shadow: 0 0 1px red } dialog { text-shadow: 1px 1px red }", "<div><dialog id=p><i>a</i></dialog></div>", "if (p.open) p.close(); else p.showModal();"),
];

/// 1000 rounds of one operation: the count does not drift. After the rounds, a layout pass gives the count of a page
/// that has the same document from the start.
#[test]
fn a_long_run_of_one_operation_does_not_move_the_count() {
    let mut failed = Vec::new();
    for (name, sheet, body, round) in ROUNDS {
        let mut h = harness(&format!("<!doctype html><style>{sheet}</style><body>{body}</body>"));
        eval(&mut h, &format!("var p = document.getElementById('p'), f = document.getElementById('f'), g = document.getElementById('g'); function round(i) {{ {round} }} 0"));
        let mut counts = Vec::new();
        for i in 0..1000 {
            eval(&mut h, &format!("round({i}); 0"));
            run_frames(&mut h, 1, 16.0);
            counts.push(h.page.layout_memory().0);
        }
        assert_eq!(ends(&mut h), [""; 0], "{name}");
        // The transitions end, and the engine frees their objects.
        run_frames(&mut h, 4, 100.0);
        h.page.gc();
        run_frames(&mut h, 2, 100.0);
        h.page.check_incremental().unwrap_or_else(|e| panic!("{name}: {}", &e[..e.len().min(600)]));
        let before = h.page.layout_memory().0;
        // A layout pass counts each style again.
        eval(&mut h, "document.body.appendChild(document.createElement('b')).remove(); 0");
        run_frames(&mut h, 2, 100.0);
        let after = h.page.layout_memory().0;
        // The same document in a new page. A shadow tree is not in the text of the document.
        let html = eval(&mut h, "document.documentElement.outerHTML");
        let mut fresh = harness(&format!("<!doctype html>{html}"));
        eval(&mut fresh, "var p = document.getElementById('p'); if (p.matches('dialog')) { if (p.open) { p.removeAttribute('open'); p.showModal(); } } 0");
        run_frames(&mut fresh, 2, 100.0);
        let new = fresh.page.layout_memory().0;
        let max = |r: std::ops::Range<usize>| counts[r].iter().copied().max().unwrap();
        let min = |r: std::ops::Range<usize>| counts[r].iter().copied().min().unwrap();
        eprintln!("{name}: first 100 {}..{}, last 100 {}..{}, before a layout pass {before}, after it {after}, a new page {new}", min(0..100), max(0..100), min(900..1000), max(900..1000));
        if max(900..1000) > max(0..100) + 512 || min(900..1000) + 512 < min(0..100) {
            failed.push(format!("{name}: the first 100 rounds held {} to {} bytes, and the last 100 rounds held {} to {}", min(0..100), max(0..100), min(900..1000), max(900..1000)));
        }
        // The text of the document has no shadow tree and no value of a control.
        if name != "slot" && name != "control" && after.abs_diff(new) > 512 {
            failed.push(format!("{name}: the page counts {after} bytes after a layout pass, and a new page with the same document counts {new}"));
        }
        if before.abs_diff(after) > after / 4 {
            failed.push(format!("{name}: the page counts {before} bytes before a layout pass and {after} after it"));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}






const BUSY: &str = "<!doctype html><style>\
    @property --a { syntax: '<length>'; inherits: false; initial-value: 0px } @property --b { syntax: '<color>'; inherits: true; initial-value: black } \
    @property --n { syntax: '<number>'; inherits: false; initial-value: 0 } \
    :root { --gap: 4px; --c: #336; --pad: calc(var(--gap) * 2) } \
    @keyframes grow { to { --a: 40px; --n: 1 } } @keyframes tint { from { --b: red } to { --b: blue } } @keyframes spin { to { transform: rotate(360deg) } } \
    .card { --a: 2px; --own: var(--gap) var(--pad); padding: var(--pad); margin-left: var(--a); color: var(--b); font-variant-numeric: tabular-nums; text-shadow: 1px 1px 2px gray; \
      transition: --a 0.3s, --b 0.3s, opacity 0.3s, background-color 0.2s } \
    .card.on { --a: 20px; --b: green; --c: #633; opacity: 0.7; background-color: #eee; accent-color: red } \
    .card.grow { animation: grow 0.7s infinite alternate } .card.tint { animation: tint 1.1s infinite } .card.spin i { display: inline-block; animation: spin 1s linear infinite } \
    .card span { color: var(--c); border-left: var(--a) solid; fill: red } .card span.x { outline: 1px solid var(--b); letter-spacing: 1px } .card::before { content: '>'; color: var(--b); transition: color 0.3s } \
    .card i { opacity: var(--n) } details::details-content { color: var(--c) } \
    </style><body></body>";

const BUSY_SETUP: &str = "var cards = []; function card(i) { const d = document.createElement('div'); d.className = 'card' + (i % 3 ? '' : ' grow') + (i % 4 ? '' : ' tint') + (i % 5 ? '' : ' spin'); \
    d.innerHTML = '<span>text ' + i + '</span><i>i</i><span class=x>more</span>' + (i % 6 ? '' : '<details><summary>s</summary><span>in</span></details>') + (i % 7 ? '' : '<input value=v><progress></progress>'); return d; } \
    for (let i = 0; i < 24; i++) { const d = card(i); document.body.appendChild(d); cards.push(d); } 0";

/// The scripts of the long runs of the busy page: `frame(i)` runs before each frame.
const BUSY_RUNS: [(&str, &str); 5] = [
    ("effects", "function frame(i) {}"),
    ("class toggles", "function frame(i) { cards[i % cards.length].classList.toggle('on'); cards[(i * 7) % cards.length].lastChild.classList.toggle('x'); }"),
    ("custom values", "function frame(i) { cards[i % cards.length].style.setProperty('--c', 'rgb(0,0,' + i % 200 + ')'); cards[(i * 5) % cards.length].style.setProperty('--a', i % 30 + 'px'); document.documentElement.style.setProperty('--gap', i % 9 + 'px'); }"),
    ("new and removed elements", "function frame(i) { const k = i % cards.length; const n = card(i); cards[k].replaceWith(n); cards[k] = n; if (i % 3 == 0) n.classList.add('on'); const d = cards[(i * 11) % cards.length].querySelector('details'); if (d) d.open = !d.open; }"),
    ("late registration", "function frame(i) { cards[i % cards.length].classList.toggle('on'); if (i % 100 == 50) CSS.registerProperty({ name: '--late' + i, syntax: '<length>', inherits: i % 200 == 50, initialValue: '1px' }); if (i % 100 == 60) cards[i % cards.length].style.setProperty('--late' + (i - 10), '5px'); }"),
];

/// Runs the busy page for `frames` frames of 50 ms. Returns the count after each frame, the refusals, and the peak.
fn busy_run(name: &str, script: &str, limit: Option<usize>, frames: usize) -> (Vec<usize>, Vec<String>, usize) {
    let mut h = harness(BUSY);
    if let Some(limit) = limit {
        h.page.set_layout_limit(limit);
    }
    eval(&mut h, &format!("{script} {BUSY_SETUP}"));
    let mut counts = Vec::new();
    let mut found = Vec::new();
    for i in 0..frames {
        eval(&mut h, &format!("frame({i}); 0"));
        run_frames(&mut h, 1, 50.0);
        counts.push(h.page.layout_memory().0);
        found.extend(ends(&mut h));
    }
    if found.is_empty() {
        h.page.check_incremental().unwrap_or_else(|e| panic!("{name}: {}", &e[..e.len().min(600)]));
    }
    (counts, found, h.page.layout_memory().1)
}

/// An ordinary page with registered custom properties, effects on them, class toggles, and new elements runs 300
/// frames: the count does not grow, and a limit of 3/2 of the largest count after a frame does not end the document.
/// A change of a custom property of the root element gives each element a new style while the boxes have the old
/// styles: that run fits in 135 % of its count and not in 125 %. The other runs fit in 125 %.
#[test]
fn a_long_run_of_a_page_with_custom_properties_fits_in_a_limit_a_little_above_its_count() {
    // With the estimate that the count at the allocation replaced: with class toggles, a limit of 5/4 of the largest count (996 075 for 796 860) gives 33 refusals in 300 frames; 3/2 gives none.
    let mut failed = Vec::new();
    for (name, script) in BUSY_RUNS {
        let (counts, found, peak) = busy_run(name, script, None, 300);
        let max = |r: std::ops::Range<usize>| counts[r].iter().copied().max().unwrap();
        assert_eq!(found, [""; 0], "{name}");
        // A registration makes the maps larger.
        if name != "late registration" && max(250..300) > max(0..100) + 2048 {
            failed.push(format!("{name}: the first 100 frames held {} bytes, and the last 50 frames held {}", max(0..100), max(250..300)));
        }
        let top = max(0..300);
        let limit = top + top / 2;
        let (_, found, _) = busy_run(name, script, Some(limit), 300);
        if !found.is_empty() {
            failed.push(format!("{name}: the largest count after a frame is {top}, the largest count in a pass is {peak}, the limit is {limit}, and 300 frames gave {} refusals", found.len()));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// A slotted element that goes to another slot keeps its style if the values are the same. A list of the new slot
/// with the values of the list of the old slot counts one time, not one time for each slotted element.
#[test]
fn the_elements_that_go_to_a_slot_with_an_equal_list_do_not_each_count_the_list() {
    // With the estimate that the count at the allocation replaced: two lists of 48 000 bytes and 40 slotted elements: the page counts 2 139 160 bytes and refuses a document that holds less than 1/4 of the limit.
    let mut h = limited("<!doctype html><body style='visibility: hidden'><div id=host></div></body>");
    eval(&mut h, &format!("{LIST} var host = document.getElementById('host'); host.attachShadow({{ mode: 'open' }}).innerHTML = '<style>slot {{ text-shadow: ' + list(1000) + ' }}</style><slot></slot><slot name=b></slot>'; host.innerHTML = '<i>x</i>'.repeat(40); 0"));
    run_frames(&mut h, 2, 100.0);
    assert_eq!((ends(&mut h), shadow_bytes(&h)), (vec![], 96_000));
    let before = h.page.layout_memory().0;
    eval(&mut h, "for (const c of host.children) c.slot = 'b'; 0");
    run_frames(&mut h, 2, 100.0);
    let (found, real, count) = (ends(&mut h), shadow_bytes(&h), h.page.layout_memory());
    assert!(found.is_empty() && count.0 < LIMIT, "the style slots hold {real} bytes of shadows, the page counted {before} bytes before the change of the slots and {count:?} after it, the limit is {LIMIT}, and the refusals are {found:?}");
}

/// The resident memory of the process in bytes, from `ps`. The page has no number for the styles that it keeps for
/// the reads of a script.
fn resident() -> usize {
    let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output().expect("ps");
    String::from_utf8_lossy(&out.stdout).trim_ascii().parse::<usize>().expect("a number") * 1024
}

/// An element in an element with `display: none` has no style slot. The page makes its style when a script reads it,
/// and it keeps 1000 of these styles (`Core::style_of`). They are styles of the page: the limit must hold for them.
#[test]
fn the_styles_that_a_script_reads_in_an_element_without_a_box_count() {
    // With the estimate that the count at the allocation replaced: 1000 reads make the process larger by 480 231 424 bytes, the page counts 4840 bytes, and the limit is 524 288.
    // A rule gives each of 1000 paragraphs a list of 10 000 shadows (480 000 bytes).
    let mut h = harness("<!doctype html><body><div id=w style='display: none'></div></body>");
    eval(&mut h, &format!("{LIST} var w = document.getElementById('w'); var s = document.createElement('style'); s.textContent = '#w > p {{ text-shadow: ' + list(10000) + ' }}'; document.head.appendChild(s); w.innerHTML = '<p></p>'.repeat(1000); 0"));
    run_frames(&mut h, 2, 20.0);
    // The parsed sheet has the list too, and it counts. The limit is for the other bytes.
    let limit = LIMIT + h.page.layout_memory().0;
    h.page.set_layout_limit(limit);
    assert_eq!(ends(&mut h), [""; 0]);
    let before = resident();
    // The page keeps no style that does not fit, and the reads after it get no value.
    eval(&mut h, "let n = 0; for (const c of w.children) n += getComputedStyle(c).display.length; n");
    let (grown, count, found) = (resident().saturating_sub(before), h.page.layout_memory().0, ends(&mut h));
    assert!(!found.is_empty() || grown < 64 << 20, "1000 reads of a style made the process larger by {grown} bytes, the page counts {count} bytes, the limit is {limit}, and the page did not refuse the document");
}

/// A document that the page refused has no style and no box. The functions of the host and the reads of a script
/// work, the time of 20 000 reads of a style has a bound, and the document comes back when it fits.
#[test]
fn a_refused_document_answers_the_host_and_the_scripts() {
    let mut h = limited("<!doctype html><style>p { transition: opacity 1s } @keyframes k { to { opacity: 0 } } #q { animation: k 1s infinite }</style><body><input id=f value=text><textarea id=g>more</textarea><video id=v></video><details id=d><summary>s</summary>in</details><p id=q>needle</p><div id=w></div></body>");
    eval(&mut h, "var w = document.getElementById('w'), q = document.getElementById('q'), f = document.getElementById('f'); var seen = [];\
        new IntersectionObserver((l) => seen.push('i' + l.length)).observe(q); new ResizeObserver((l) => seen.push('r' + l.length)).observe(q); 0");
    run_frames(&mut h, 2, 20.0);
    assert_eq!(ends(&mut h), [""; 0]);
    assert_ne!(eval(&mut h, "q.getBoundingClientRect().height"), "0");
    h.click_id("f");
    eval(&mut h, "getSelection().selectAllChildren(q); q.style.opacity = 0.5; q.animate({ opacity: [0, 1] }, 1000); 0");
    // 5000 paragraphs do not fit.
    eval(&mut h, "w.innerHTML = '<p>x</p>'.repeat(5000); 0");
    run_frames(&mut h, 2, 20.0);
    assert_eq!(ends(&mut h).len(), 1);
    // The styles are gone. The rule set of the document stays: it has the map of the registered properties (128 bytes).
    assert!(h.page.layout_memory().0 <= 128, "{}", h.page.layout_memory().0);
    // The host.
    assert_eq!(h.page.find("needle", FindOptions::default()).matches, 0);
    h.settle();
    assert_eq!(h.page.hit_test(10.0, 10.0), None);
    h.click(10.0, 10.0);
    h.text("typed");
    h.key("Tab");
    h.page.select_all();
    h.page.selected_text();
    h.page.copy();
    run_frames(&mut h, 3, 400.0);
    // The scripts.
    let start = std::time::Instant::now();
    assert_eq!(eval(&mut h, "let n = 0; for (let k = 0; k < 4; k++) for (const c of w.children) n += getComputedStyle(c).display.length + c.offsetWidth; n"), "0");
    assert!(start.elapsed() < common::limit(5), "20 000 reads of a style in a refused document: {:?}", start.elapsed());
    eval(&mut h, "f.focus(); f.select(); f.value = 'new'; document.getElementById('g').value = 'other'; document.getElementById('d').open = true; q.scrollIntoView(); document.elementFromPoint(5, 5);\
        document.getElementById('v').load(); getSelection().toString(); q.getAnimations().length; q.remove(); document.body.appendChild(q); document.caretPositionFromPoint && document.caretPositionFromPoint(5, 5); 0");
    run_frames(&mut h, 3, 400.0);
    assert_eq!(ends(&mut h), [""; 0]);
    // The document fits again.
    eval(&mut h, "w.textContent = ''; 0");
    run_frames(&mut h, 3, 20.0);
    assert_eq!(ends(&mut h), [""; 0]);
    assert_ne!(eval(&mut h, "q.getBoundingClientRect().height"), "0");
    assert_eq!(h.page.find("needle", FindOptions::default()).matches, 1);
    h.settle();
    assert_eq!(eval(&mut h, "f.value"), "new");
    h.page.check_incremental().unwrap();
}

/// The page collects the heap in `pump` before it refuses a document. The nodes that a script removed in the same task
/// and that the page still reads (the focus, the pointer, the selection, the observers, a transition) stay.
#[test]
fn the_collection_before_a_refusal_keeps_the_nodes_that_the_page_reads() {
    let mut h = limited("<!doctype html><style>p { transition: opacity 1s } a { display: block }</style><body><input id=f><a id=l href='#x'>link</a><p id=q>text</p><p id=x>x</p><div id=w></div></body>");
    eval(&mut h, &format!("{LIST} var w = document.getElementById('w'), q = document.getElementById('q'), f = document.getElementById('f'), l = document.getElementById('l'); var seen = [];\
        new IntersectionObserver((e) => seen.push(e.length)).observe(q); new ResizeObserver((e) => seen.push(e.length)).observe(q);\
        document.addEventListener('scroll', () => seen.push('s')); l.addEventListener('click', () => {{ l.remove(); }}); 0"));
    run_frames(&mut h, 2, 20.0);
    let mut found = Vec::new();
    for round in 0..12 {
        h.click_id("f");
        h.moved(20.0, 30.0);
        eval(&mut h, "getSelection().selectAllChildren(q); q.style.opacity = q.style.opacity == 0.5 ? 1 : 0.5; scrollTo(0, 5); 0");
        if h.page.dom().descendants(h.page.dom().document()).iter().any(|n| h.page.dom().attr(*n, "id") == Some("l")) {
            h.down(20.0, 30.0);
        }
        // The animations that a script canceled hold 400 shadows each, and no object has a reference. The elements
        // that the page reads leave the document in the task that makes the document too large.
        eval(&mut h, &format!("for (let i = 0; i < 30; i++) q.animate({{ textShadow: [list(200, i), list(200, {round})] }}, 1e8).cancel();\
            f.remove(); q.remove(); w.innerHTML = '<p>x</p>'.repeat(40); 0"));
        h.up(20.0, 30.0);
        h.text("typed");
        run_frames(&mut h, 2, 20.0);
        found.extend(ends(&mut h));
        eval(&mut h, "w.textContent = ''; document.body.prepend(f, l, q); q.getBoundingClientRect(); 0");
        run_frames(&mut h, 2, 20.0);
        h.page.check_incremental().unwrap_or_else(|e| panic!("round {round}: {}", &e[..e.len().min(600)]));
    }
    // The collection frees the animations: the document with 40 paragraphs fits.
    assert_eq!(found, [""; 0], "the page counts {:?}", h.page.layout_memory());
}
