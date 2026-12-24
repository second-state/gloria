//! The attack tests of an independent review of the count of the layout limit (docs/browser-design.md, section 9,
//! "The layout limit"): the styles that the animator keeps, the styles of the tree builder, and the maps of the custom
//! properties.

mod common;

use common::{harness, Harness};
use gloria::dom::DomTree;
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

/// `list(n)` is the text of a `text-shadow` list with `n` shadows.
const LIST: &str = "function list(n, k) { return Array.from({ length: n }, (_, i) => (i + (k || 0)) + 'px 0 red').join(','); }";

/// The bytes of the texts of the custom property `name` that the styles of the document hold: each text counts one time.
fn texts(h: &Harness, name: &str) -> usize {
    let dom = h.page.dom();
    let mut seen = std::collections::HashMap::new();
    for n in dom.descendants(dom.document()) {
        if let Some(text) = dom.style(n).and_then(|s| s.custom.get(name).cloned()) {
            seen.insert(text.address(), text.len());
        }
    }
    seen.values().sum()
}

/// The bytes of the `text-shadow` lists that the style slots of the document hold: each list counts one time.
fn shadow_bytes(h: &Harness) -> usize {
    let dom = h.page.dom();
    let mut seen = std::collections::HashMap::new();
    for n in dom.descendants(dom.document()) {
        if let Some(s) = dom.style(n) {
            seen.insert(s.text_shadow.address(), s.text_shadow.len() * SHADOW);
        }
    }
    seen.values().sum()
}

const CHURN_SHEET: &str = "@property --n { syntax: '<length>'; inherits: true; initial-value: 0px } \
    @keyframes sh { from { text-shadow: 0 0 red } to { text-shadow: 1px 1px blue, 2px 2px red, 3px 3px red } } \
    @keyframes op { from { opacity: 0.5 } 50% { opacity: 0.2; outline-offset: 3px } to { opacity: 1 } } \
    @keyframes cu { from { --n: 0px; --w: a } to { --n: 100px; --w: b } } \
    :root { --x: xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx } \
    p { visibility: hidden; --y: var(--x) var(--x); transition: text-shadow 3s linear, opacity 2s, --n 2s, display 2s allow-discrete, outline-color 1s } \
    p::before { content: 'b'; transition: text-shadow 2s } p::after { content: var(--y) } li::marker { color: red } \
    p.sh { animation: sh 1.5s linear infinite alternate } p.op { animation: op 0.7s 0.3s 3 } p.cu { animation: cu 1s infinite; outline-color: red } \
    p.tr { text-shadow: 5px 5px red, 6px 6px blue; opacity: 0.4; --n: 50px } p.tr::before { text-shadow: 1px 1px red } \
    p.hide { display: none } p.ps::before { animation: sh 0.9s infinite } \
    @starting-style { p.st { opacity: 0 } } p.st { opacity: 0.9; outline-color: blue } \
    i { --z: 1 } i.b { outline-color: blue }";

const CHURN: &str = "var all = []; var ps = () => [...document.querySelectorAll('p')]; \
    function list(n, k) { return Array.from({ length: n }, (_, i) => (i + (k || 0)) + 'px 0 red').join(','); } \
    function keep(a) { all.push(a); if (all.length > 40) all.shift().cancel(); } \
    function step(op, i, r) { const l = ps(); const p = l[i % l.length]; if (!p) { document.body.insertAdjacentHTML('beforeend', '<p>t<i>c</i></p>'); return; } \
      switch (op) { \
        case 0: p.style.textShadow = list(1 + r % 300, r); break; \
        case 1: p.style.textShadow = ''; break; \
        case 2: p.classList.toggle(['sh', 'op', 'cu', 'tr', 'hide', 'ps', 'st'][r % 7]); break; \
        case 3: keep(p.animate({ textShadow: [list(1 + r % 50), list(1 + r % 70, 3)] }, { duration: 500 + r % 3000, delay: r % 2 ? 400 : 0, fill: ['none', 'forwards', 'both'][r % 3] })); break; \
        case 4: keep(p.animate([{ opacity: 0.1, boxShadow: list(1 + r % 40) }, { opacity: 1, boxShadow: list(1 + r % 40, 1) }], { duration: 800, iterations: r % 2 ? Infinity : 1, pseudoElement: [null, '::before', '::after'][r % 3] })); break; \
        case 5: { const a = p.getAnimations({ subtree: true })[r % 3]; const f = [() => a.cancel(), () => a.finish(), () => { a.effect = null; }, () => a.commitStyles(), () => a.reverse(), () => a.pause(), () => a.effect && a.effect.setKeyframes({ textShadow: [list(1 + r % 90), 'none'] }), () => a.play()][(r >> 2) % 8]; if (a) { try { f(); } catch (e) {} } break; } \
        case 6: p.remove(); if (r % 3) document.body.insertBefore(p, document.body.children[r % 5] || null); break; \
        case 7: p.appendChild(document.createElement(r % 2 ? 'i' : 'li')).textContent = 'k'; break; \
        case 8: if (p.lastElementChild) p.lastElementChild.remove(); break; \
        case 9: document.body.insertAdjacentHTML('beforeend', '<p>n<i>c</i></p>'); if (l.length > 14) l[0].remove(); break; \
        case 10: { const c = p.querySelector('i'); if (c) c.classList.toggle('b'); break; } \
        case 11: p.style.setProperty('--y', r % 2 ? 'var(--x) ' + r : ''); break; \
        case 12: { const d = document.createElement('div'); document.body.appendChild(d); d.attachShadow({ mode: 'open' }).innerHTML = '<style>p { animation: s 1s infinite } @keyframes s { to { text-shadow: 1px 1px red } }</style><p>s<slot></slot></p>'; d.appendChild(p); if (document.querySelectorAll('div').length > 3) document.querySelector('div').remove(); break; } \
        case 13: document.documentElement.style.setProperty('--x', 'x'.repeat(1 + r % 200)); break; \
      } }";

/// A step of a generator of numbers that is the same in each run.
fn next(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    *seed >> 33
}

const ORDINARY: &str = "<!doctype html><style>\
    :root { --gap: 4px; --main: #336; --pad: calc(var(--gap) * 2) } \
    @keyframes spin { to { transform: rotate(360deg) } } @keyframes fade { from { opacity: 0.2 } 50% { opacity: 1; box-shadow: 0 0 4px red } to { opacity: 0.2 } } \
    .card { padding: var(--pad); color: var(--main); text-shadow: 1px 1px 2px gray; transition: opacity 0.3s, transform 0.3s, background-color 0.2s, box-shadow 0.3s; --own: var(--gap) var(--gap) } \
    .card.on { opacity: 0.6; transform: translateX(10px); background-color: #eee; box-shadow: 0 2px 6px black, 0 0 1px gray } \
    .spin { animation: spin 1s linear infinite } .fade { animation: fade 0.8s infinite alternate } .card::before { content: '>'; transition: color 0.3s } .card.on::before { color: red } \
    </style><body></body>";

/// The scripts of the long runs: `setup()` one time, then `frame(i)` before each frame.
const RUNS: [(&str, &str); 5] = [
    ("animations", "function frame(i) {}"),
    ("class toggles", "function frame(i) { cards[i % cards.length].classList.toggle('on'); cards[(i * 7) % cards.length].classList.toggle('on'); }"),
    ("restarts", "function frame(i) { const c = cards[i % cards.length]; c.classList.remove('fade'); if (i % 2) { c.offsetWidth; c.classList.add('fade'); } }"),
    ("new elements", "function frame(i) { const c = cards[i % cards.length]; const n = c.cloneNode(true); c.replaceWith(n); cards[i % cards.length] = n; n.classList.toggle('on'); }"),
    ("animate()", "function frame(i) { cards[i % cards.length].animate({ opacity: [0.3, 1], transform: ['scale(0.9)', 'none'] }, 200); }"),
];

const SETUP: &str = "var cards = []; for (let i = 0; i < 24; i++) { const d = document.createElement('div'); d.className = 'card' + (i % 3 ? '' : ' spin') + (i % 4 ? '' : ' fade'); d.innerHTML = '<span>text ' + i + '</span>'; document.body.appendChild(d); cards.push(d); } 0";

/// Runs the page for `frames` frames of 50 ms. Returns the count after each frame, the refusals, and the peak.
fn long_run(name: &str, script: &str, limit: Option<usize>, frames: usize, collect: bool) -> (Vec<usize>, Vec<String>, usize) {
    let mut h = harness(ORDINARY);
    if let Some(limit) = limit {
        h.page.set_layout_limit(limit);
    }
    eval(&mut h, &format!("{script} {SETUP}"));
    let mut counts = Vec::new();
    let mut found = Vec::new();
    for i in 0..frames {
        eval(&mut h, &format!("frame({i}); 0"));
        if collect {
            h.page.gc();
        }
        run_frames(&mut h, 1, 50.0);
        counts.push(h.page.layout_memory().0);
        found.extend(ends(&mut h));
    }
    if found.is_empty() {
        h.page.check_incremental().unwrap_or_else(|e| panic!("{name}: {}", &e[..e.len().min(600)]));
    }
    (counts, found, h.page.layout_memory().1)
}

/// A frame of an effect keeps the count of a list that a new style without a layout pass added.
#[test]
fn a_frame_keeps_the_count_of_a_list_that_a_style_without_a_layout_added() {
    // Each paragraph has an animation of `opacity`. A script gives one paragraph after the other a list of 2000 shadows
    // (96 000 bytes): no layout pass runs, and the page records the bytes of the new style with the list. The next frame
    // gives the slot a style with the same list. The style slots hold the lists, so the count must have them.
    let mut h = limited(&format!("<!doctype html><body>{}</body>", "<p style='visibility:hidden'>x</p>".repeat(40)));
    eval(&mut h, &format!("{LIST} var ps = [...document.querySelectorAll('p')]; for (const p of ps) p.animate({{ opacity: [0.5, 1] }}, {{ duration: 1e8 }}); 0"));
    run_frames(&mut h, 2, 100.0);
    let mut found = ends(&mut h);
    for round in 0..40 {
        eval(&mut h, &format!("ps[{round}].style.textShadow = list(2000, {round}); 0"));
        h.page.display_list();
        run_frames(&mut h, 1, 100.0);
        found.extend(ends(&mut h));
        if !found.is_empty() {
            break;
        }
    }
    let (real, count) = (shadow_bytes(&h), h.page.layout_memory().0);
    assert!(!found.is_empty() || count + 4096 >= real, "the style slots hold {real} bytes of shadows, the page counts {count} bytes, the limit is {LIMIT}, and the page did not refuse the document");
}

/// A copy of a map of custom properties counts no text. So the map that made the texts must stay while a copy lives.
#[test]
fn the_texts_of_a_copy_of_a_map_count_after_the_first_map_went_away() {
    // The style of `#p` makes a text of 100 001 bytes. Each `i` has a declaration of its own, so its map is a copy of the
    // map of `#p`. A new style of `#p` makes the text again, with the same value: the children keep their maps. Then one
    // child gets a new style, with a copy of the new map. After 40 rounds the maps hold 40 texts.
    let sheet = format!(":root {{ --x: {} }} body {{ visibility: hidden }} #p {{ --y: var(--x) var(--x) }} #p.a {{ outline-color: red }} .c {{ --z: 1 }} .c.b {{ outline-color: blue }}", "x".repeat(50000));
    let mut h = limited(&format!("<!doctype html><style>{sheet}</style><body><div id=p>{}</div></body>", "<i class=c></i>".repeat(40)));
    assert_eq!((ends(&mut h), texts(&h, "--y")), (vec![], 100_001));
    let mut found = Vec::new();
    for round in 0..40 {
        eval(&mut h, "document.getElementById('p').classList.toggle('a'); 0");
        h.page.display_list();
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

/// The style of a node that is not in the document takes no part of a list that it has from its old parent.
#[test]
fn the_styles_of_removed_nodes_take_no_part_of_a_list() {
    // Each paragraph has a list of 1333 shadows (63 984 bytes) that its 30 children inherit. A script removes the
    // children and keeps them: the paragraph counts one part of 31.
    let mut h = limited("<!doctype html><body style='visibility:hidden'></body>");
    let mut found = Vec::new();
    for round in 0..40 {
        eval(&mut h, &format!("{LIST} var keep = window.keep || (window.keep = []); var p = document.createElement('p'); p.style.textShadow = list(1333, {round}); p.innerHTML = '<i></i>'.repeat(30); document.body.appendChild(p); 0"));
        h.page.display_list();
        eval(&mut h, "for (const c of [...p.children]) { keep.push(c); c.remove(); } 0");
        h.page.display_list();
        found.extend(ends(&mut h));
        if !found.is_empty() {
            break;
        }
    }
    let (real, count) = (shadow_bytes(&h), h.page.layout_memory().0);
    assert!(!found.is_empty() || count + 4096 >= real, "the style slots hold {real} bytes of shadows, the page counts {count} bytes, the limit is {LIMIT}, and the page did not refuse the document");
}

/// Before the start of an effect (a delay), the style slot and the base style of the animator have the same lists, and
/// the count has each list one time.
#[test]
fn an_effect_that_waits_for_its_delay_counts_the_lists_one_time() {
    let list = 2000 * SHADOW;
    let mut h = harness("<!doctype html><body style='visibility:hidden'><p id=p>x</p></body>");
    eval(&mut h, &format!("{LIST} var p = document.getElementById('p'); p.style.textShadow = list(2000); 0"));
    eval(&mut h, "document.body.appendChild(document.createElement('b')); 0");
    let before = h.page.layout_memory().0;
    eval(&mut h, "p.animate({ opacity: [0.5, 1] }, { duration: 1e8, delay: 1e7 }); 0");
    run_frames(&mut h, 3, 100.0);
    // A layout pass counts each style again.
    eval(&mut h, "document.body.appendChild(document.createElement('b')); 0");
    run_frames(&mut h, 3, 100.0);
    let after = h.page.layout_memory().0;
    assert_eq!(shadow_bytes(&h), list);
    assert!(after < before + list / 2, "one list of {list} bytes: the page counted {before} bytes before the effect and {after} bytes with it");
}

/// The same, as a refusal that is false: one paragraph with a list of 192 000 bytes fits in 512 KiB. The cascade makes
/// the new list of an element while the style slot has the old one, so a pass needs the room for two lists.
#[test]
fn an_effect_that_waits_for_its_delay_does_not_end_a_document_that_fits() {
    let mut h = limited("<!doctype html><body style='visibility:hidden'><p id=p>x</p></body>");
    eval(&mut h, &format!("{LIST} var p = document.getElementById('p'); p.style.textShadow = list(4000); 0"));
    eval(&mut h, "document.body.appendChild(document.createElement('b')); 0");
    assert_eq!(ends(&mut h), [""; 0]);
    let before = h.page.layout_memory().0;
    eval(&mut h, "p.animate({ opacity: [0.5, 1] }, { duration: 1e8, delay: 1e7 }); 0");
    run_frames(&mut h, 3, 100.0);
    assert_eq!(ends(&mut h), [""; 0], "the page counted {before} bytes before the effect, and the limit is {LIMIT}");
}

/// An animation that no script can reach holds its keyframes and its values in the count until the engine collects. The
/// page collects before it refuses a document.
#[test]
fn transitions_that_a_script_canceled_do_not_end_an_empty_document() {
    // Each round makes a paragraph, starts a transition of a list of 266 shadows (12 768 bytes), cancels it with the
    // `Animation` object, and removes the paragraph. Nothing of a round stays in the document.
    let mut h = limited("<!doctype html><style>p { transition: text-shadow 3s linear }</style><body></body>");
    let empty = h.page.layout_memory().0;
    let mut found = Vec::new();
    let mut top = 0;
    for _ in 0..200 {
        eval(&mut h, &format!("{LIST} var p = document.createElement('p'); document.body.appendChild(p); p.offsetWidth; p.style.textShadow = list(266); 0"));
        run_frames(&mut h, 2, 100.0);
        eval(&mut h, "for (const a of p.getAnimations()) a.cancel(); p.remove(); p = null; 0");
        run_frames(&mut h, 2, 100.0);
        top = top.max(h.page.layout_memory().0);
        found.extend(ends(&mut h));
    }
    assert_eq!(found, [""; 0], "the empty document held {empty} bytes, and the largest count after a round is {top}");
}

/// Random changes of styles, effects, and of the tree: the page does not panic, the result agrees with an update from
/// nothing, and the count goes back when the content goes away.
#[test]
fn random_changes_with_effects_keep_the_count_and_the_layout() {
    for mut seed in [1u64, 2, 3, 4] {
        let mut h = harness(&format!("<!doctype html><style>{CHURN_SHEET}</style><body></body>"));
        let empty = h.page.layout_memory().0;
        eval(&mut h, &format!("{CHURN} for (let i = 0; i < 8; i++) step(9, 0, 0); 0"));
        let mut top = 0;
        for i in 0..600 {
            let (op, at, r) = (next(&mut seed) % 14, next(&mut seed) % 16, next(&mut seed) % 10007);
            eval(&mut h, &format!("step({op}, {at}, {r}); 0"));
            run_frames(&mut h, 1 + (r % 3) as usize, 16.0 + (r % 400) as f64);
            top = top.max(h.page.layout_memory().0);
            if i % 20 == 19 {
                h.page.check_incremental().unwrap_or_else(|e| panic!("seed {seed}, step {i} (op {op}): {}", &e[..e.len().min(600)]));
            }
        }
        assert_eq!(ends(&mut h), [""; 0]);
        eval(&mut h, "for (const a of all) a.cancel(); for (const a of document.getAnimations()) a.cancel(); all = []; document.body.innerHTML = ''; document.documentElement.removeAttribute('style'); 0");
        // The animations that no script can reach hold their keyframes until the engine collects.
        h.page.gc();
        run_frames(&mut h, 3, 100.0);
        let end = h.page.layout_memory().0;
        assert!(end < empty + 2048, "seed {seed}: the empty document held {empty} bytes, and after the changes it holds {end} (the largest count was {top})");
        h.page.check_incremental().unwrap();
    }
}

/// An ordinary page with animations and transitions runs 1000 frames: the count does not grow, and a limit a little
/// above the largest count does not end the document.
#[test]
fn a_long_run_of_an_ordinary_page_holds_the_same_bytes() {
    for (name, script) in &RUNS[..3] {
        let (counts, found, peak) = long_run(name, script, None, 1000, false);
        let max = |r: std::ops::Range<usize>| counts[r].iter().copied().max().unwrap();
        assert_eq!(found, [""; 0], "{name}");
        assert!(max(900..1000) <= max(0..200) + 1024, "{name}: the first 200 frames held {} bytes, and the last 100 frames held {}", max(0..200), max(900..1000));
        let top = max(0..1000);
        let limit = top + top / 4;
        let (_, found, _) = long_run(name, script, Some(limit), 1000, false);
        assert_eq!(found, [""; 0], "{name}: the largest count after a frame is {top}, the largest count in a pass is {peak}, and the limit is {limit}");
    }
}

/// A page that puts a new element in the place of an element in each frame holds the same bytes, and a limit of 5/4 of
/// its largest count after a frame does not end the document. A pass makes the new styles and the new boxes of the
/// changed elements while the old ones live. Without a limit the page also keeps its box tree, and a pass held 621 708
/// bytes for results of 403 358 bytes; with a limit of 11/10 the page fits, because it does not keep a box tree that
/// has no room (docs/browser-design.md, section 9, "The layout limit", "The room of a pass").
#[test]
fn a_long_run_with_new_elements_fits_in_a_limit_a_little_above_its_count() {
    let (name, script) = RUNS[3];
    let (counts, found, peak) = long_run(name, script, None, 1000, false);
    let max = |r: std::ops::Range<usize>| counts[r].iter().copied().max().unwrap();
    assert_eq!(found, [""; 0]);
    assert!(max(900..1000) <= max(0..200) + 1024, "the first 200 frames held {} bytes, and the last 100 frames held {}", max(0..200), max(900..1000));
    let top = max(0..1000);
    let limit = top + top / 4;
    let (_, found, _) = long_run(name, script, Some(limit), 300, false);
    assert_eq!(found.len(), 0, "the largest count after a frame is {top}, the largest count in a pass is {peak}, the limit is {limit}, and 300 frames gave {} refusals", found.len());
}

/// The largest value of the count is not above the limit after a frame whose styles the page refused.
#[test]
fn the_peak_with_keyframes_is_not_above_the_limit() {
    let mut h = limited("<!doctype html><body style='visibility:hidden'></body>");
    for round in 0..4 {
        eval(&mut h, &format!("{LIST} var p = document.createElement('p'); p.style.textShadow = list(2000, {round}); document.body.appendChild(p); p.animate({{ textShadow: [list(1000, 1), list(1000, 2)] }}, 1e8); 0"));
        run_frames(&mut h, 2, 100.0);
    }
    assert!(!ends(&mut h).is_empty(), "the page did not refuse the document");
    let (held, peak) = h.page.layout_memory();
    assert!(held <= peak && peak <= LIMIT, "the page held {held} bytes, the peak is {peak}, and the limit is {LIMIT}");
}

/// The keyframes of the animations of `animate()` that ended stay in the count until the engine collects. A limit of two
/// times the largest count of the animations that live does not end the document.
#[test]
fn a_long_run_of_animate_calls_holds_the_bytes_of_the_animations_that_live() {
    let (name, script) = RUNS[4];
    // With a collection after each frame, the count has no garbage.
    let (live, found, _) = long_run(name, script, None, 300, true);
    let live = live.into_iter().max().unwrap();
    assert_eq!(found, [""; 0]);
    let (counts, found, _) = long_run(name, script, Some(2 * live), 1000, false);
    assert_eq!(found, [""; 0], "the animations that live hold at most {live} bytes, the limit is {}, and the largest count is {}", 2 * live, counts.iter().max().unwrap());
}

/// The bytes of an effect go back when its element leaves the document, without a collection.
#[test]
fn the_bytes_of_an_effect_go_away_with_its_element() {
    for (sheet, start) in [
        ("p { transition: text-shadow 3s linear }", "p.style.textShadow = list(266); 0"),
        ("@keyframes k { to { text-shadow: 1px 1px red, 2px 2px red } } p { animation: k 3s }", "p.style.textShadow = list(266); 0"),
        ("p { transition: opacity 3s linear }", "p.style.textShadow = list(266); p.style.opacity = 0.5; 0"),
        ("p::before { content: 'b'; transition: text-shadow 3s }", "p.style.textShadow = list(266); 0"),
        ("@property --n { syntax: '<length>'; inherits: true; initial-value: 0px } p { transition: --n 3s }", "p.style.setProperty('--n', '90px'); p.style.textShadow = list(266); 0"),
        ("p { transition: display 3s allow-discrete }", "p.style.textShadow = list(266); p.style.display = 'none'; 0"),
        ("@starting-style { p.on { opacity: 0 } } p { transition: opacity 3s }", "p.style.textShadow = list(266); p.className = 'on'; 0"),
        ("", "p.animate({ textShadow: [list(100), list(300)] }, 3000); 0"),
        ("p::before { content: 'b' }", "p.animate({ textShadow: [list(100), list(300)] }, { duration: 3000, pseudoElement: '::before' }); 0"),
    ] {
        let mut h = harness(&format!("<!doctype html><style>{sheet}</style><body></body>"));
        let empty = h.page.layout_memory().0;
        eval(&mut h, &format!("{LIST} document.body.innerHTML = '<p>t<i>c</i></p>'; var p = document.querySelector('p'); p.offsetWidth; 0"));
        eval(&mut h, start);
        run_frames(&mut h, 2, 100.0);
        h.page.check_incremental().unwrap_or_else(|e| panic!("{sheet} {start}: {}", &e[..e.len().min(600)]));
        assert!(h.page.layout_memory().0 >= empty + 266 * SHADOW, "{sheet} {start}");
        eval(&mut h, "document.body.innerHTML = ''; p = null; 0");
        run_frames(&mut h, 2, 100.0);
        let end = h.page.layout_memory().0;
        assert!(end < empty + 1024, "{sheet} {start}: {empty} {end}");
    }
}


/// A script keeps the objects of the animations that it canceled, so a collection frees nothing: the page refuses the
/// document, tells the host one time, and shows the document again after the script let the objects go.
#[test]
fn canceled_animations_that_a_script_keeps_end_the_document_one_time() {
    let mut h = limited("<!doctype html><body style='visibility:hidden'><p id=p>x</p></body>");
    eval(&mut h, &format!("{LIST} var kept = []; var p = document.getElementById('p'); 0"));
    assert_ne!(eval(&mut h, "p.getBoundingClientRect().height"), "0");
    let mut found = Vec::new();
    for round in 0..60 {
        eval(&mut h, &format!("{{ const a = p.animate({{ textShadow: [list(300, {round}), list(300, 1)] }}, 1e8); a.cancel(); kept.push(a); }} 0"));
        run_frames(&mut h, 2, 100.0);
        found.extend(ends(&mut h));
    }
    assert_eq!(found.len(), 1, "the page held {} bytes", h.page.layout_memory().0);
    assert_eq!(eval(&mut h, "p.getBoundingClientRect().height"), "0");
    // The next collection of the engine frees the objects, and the next change of the document starts a pass.
    eval(&mut h, "kept = []; 0");
    h.page.gc();
    eval(&mut h, "p.style.outlineColor = 'red'; 0");
    run_frames(&mut h, 2, 100.0);
    assert_eq!(ends(&mut h), [""; 0]);
    assert_ne!(eval(&mut h, "p.getBoundingClientRect().height"), "0");
    assert!(h.page.layout_memory().0 < LIMIT / 4, "{}", h.page.layout_memory().0);
}

/// A document that is above the limit with animations that have an effect gets one report, also when a collection
/// frees nothing.
#[test]
fn animations_with_an_effect_above_the_limit_end_the_document_one_time() {
    let mut h = limited("<!doctype html><body style='visibility:hidden'><p id=p>x</p></body>");
    eval(&mut h, &format!("{LIST} var kept = []; var p = document.getElementById('p'); 0"));
    let mut found = Vec::new();
    for round in 0..40 {
        eval(&mut h, &format!("{{ const a = p.animate({{ textShadow: [list(300, {round}), list(300, 1)] }}, 1e8); const b = p.animate({{ opacity: [0, 1] }}, 100); b.finish(); kept.push(a, b); }} 0"));
        run_frames(&mut h, 2, 100.0);
        found.extend(ends(&mut h));
    }
    assert_eq!(found.len(), 1);
    // The styles are gone. The rule set of the document stays: it has the map of the registered properties (128 bytes).
    assert!(h.page.layout_memory().0 <= 128, "{}", h.page.layout_memory().0);
    assert_eq!(eval(&mut h, "p.getBoundingClientRect().height"), "0");
}

/// While the page refuses a document, the count is 0 and the nodes keep the styles of the pass that stopped. Many passes
/// that stop at different places do not each leave their styles in the nodes.
#[test]
fn the_passes_that_the_page_refused_leave_the_styles_of_one_pass() {
    // 12 groups of 6 paragraphs. Each round gives the paragraphs of the group before the last one a list of 2000 shadows
    // (96 000 bytes), so each pass stops in a group that the pass before it did not reach.
    let mut h = limited(&format!("<!doctype html><body style='visibility:hidden'>{}</body>", "<div><p>x</p><p>x</p><p>x</p><p>x</p><p>x</p><p>x</p></div>".repeat(12)));
    eval(&mut h, &format!("{LIST} var groups = [...document.querySelectorAll('div')]; 0"));
    let mut found = Vec::new();
    let mut top = 0;
    for round in 0..12 {
        eval(&mut h, &format!("[...groups[{}].children].forEach((p, i) => {{ p.style.textShadow = list(2000, {round} * 10 + i); }}); 0", 11 - round));
        run_frames(&mut h, 2, 100.0);
        found.extend(ends(&mut h));
        top = top.max(shadow_bytes(&h));
    }
    assert_eq!(found.len(), 1);
    // The styles are gone. The rule set of the document stays: it has the map of the registered properties (128 bytes).
    assert!(h.page.layout_memory().0 <= 128, "{}", h.page.layout_memory().0);
    assert!(top <= LIMIT + LIMIT / 4, "the style slots held {top} bytes of shadows, and the limit is {LIMIT}");
}

/// A pass of the cascade counts a list one time, also while it makes the styles of the elements that inherit the list.
#[test]
fn a_pass_counts_an_inherited_list_one_time() {
    // One list of 4166 shadows (199 968 bytes), and 40 children that inherit it.
    let mut h = limited("<!doctype html><body style='visibility:hidden'></body>");
    eval(&mut h, &format!("{LIST} var p = document.createElement('p'); p.style.textShadow = list(4166); p.innerHTML = '<i>c</i>'.repeat(40); document.body.appendChild(p); 0"));
    run_frames(&mut h, 2, 100.0);
    assert_eq!(ends(&mut h), [""; 0]);
    let (real, count) = (shadow_bytes(&h), h.page.layout_memory().0);
    assert_eq!(real, 4166 * SHADOW);
    assert!(count >= real && count < real + (LIMIT - real) / 2, "the list has {real} bytes, and the page counts {count}");
    // A new style of each child, without a layout pass, changes nothing.
    eval(&mut h, "for (const c of p.children) c.style.outlineColor = 'red'; 0");
    run_frames(&mut h, 2, 100.0);
    assert_eq!(ends(&mut h), [""; 0]);
    let after = h.page.layout_memory().0;
    assert!(after >= real && after < count + count / 2, "{count} {after}");
}

/// The children of an element with a registered property that does not inherit get one map without the value of the
/// element. The style of the element counts that map one time, and a new registration makes a new map.
#[test]
fn the_children_count_the_map_without_the_values_of_their_parent_one_time() {
    let count = |children: usize| {
        let mut h = limited("<!doctype html><body style='visibility:hidden'></body>");
        eval(&mut h, "let t = '@property --own { syntax: \"*\"; inherits: false; initial-value: 1 }'; for (let i = 0; i < 400; i++) t += `@property --a${i} { syntax: '*'; inherits: false; initial-value: 1 }`; document.head.append(Object.assign(document.createElement('style'), { textContent: t })); 0");
        eval(&mut h, &format!("document.body.innerHTML = '<div style=\"--own: 2; --late: 5\">' + '<p><i>x</i></p>'.repeat({children}) + '</div>'; 0"));
        run_frames(&mut h, 2, 100.0);
        assert_eq!(ends(&mut h), [""; 0]);
        assert_eq!(eval(&mut h, "['div', 'p', 'i'].map((s) => getComputedStyle(document.querySelector(s)).getPropertyValue('--own') + getComputedStyle(document.querySelector(s)).getPropertyValue('--late')).join()"), "25,15,15");
        (h.page.layout_memory().0, h)
    };
    // A map has 401 entries of 32 bytes. The element counts its map and the map of the children.
    let ((one, _), (many, mut h)) = (count(1), count(20));
    let map = 401 * 32;
    // The 19 other children do not count a map each.
    assert!(one >= 2 * map && (many - one) / 19 < map / 2, "{one} {many}");
    // A change of the style of each of the 20 children, without a layout pass, keeps the one map.
    eval(&mut h, "for (const c of document.querySelectorAll('p')) c.style.outlineColor = 'red'; 0");
    run_frames(&mut h, 2, 100.0);
    assert!(h.page.layout_memory().0 < many + 4 * map, "{many} {:?}", h.page.layout_memory());
    // A new registration: the map that the element kept for its children is wrong now.
    eval(&mut h, "CSS.registerProperty({ name: '--late', syntax: '*', inherits: false, initialValue: '7' }); 0");
    run_frames(&mut h, 2, 100.0);
    assert_eq!(eval(&mut h, "['div', 'p', 'i'].map((s) => getComputedStyle(document.querySelector(s)).getPropertyValue('--own') + getComputedStyle(document.querySelector(s)).getPropertyValue('--late')).join()"), "25,17,17");
    assert!(h.page.layout_memory().0 < many + 6 * map, "{many} {:?}", h.page.layout_memory());
    assert_eq!(h.page.check_incremental(), Ok(()));
}
