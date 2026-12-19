//! The page holds nodes outside of the heap: in lists of events, in tables of the styles, and in the state of the input.
//! Each case makes the page hold a node, removes the node, collects, and goes on. A list that is not a root of the
//! collector gives a crash ("reference to a collected slot").

mod common;
mod media_host;

use common::{empty, Harness, PLAIN};
use gloria::find::FindOptions;
use gloria::host::ScriptedResponse;

const SITE: &str = "http://a.test";

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The HTML, what the user does, and an expression that gives the node to remove.
struct Case {
    name: &'static str,
    html: &'static str,
    act: fn(&mut Harness),
    node: &'static str,
}

fn nothing(_: &mut Harness) {}

const CASES: &[Case] = &[
    Case { name: "a container query", html: "<style>#box { container-type: inline-size; width: 100px } @container (min-width: 50px) { p { color: red } }</style><div id=box><p id=x>a</p></div>", act: nothing, node: "x" },
    Case { name: "a container", html: "<style>.c { container-type: inline-size; width: 100px } @container (min-width: 50px) { p { color: red } }</style><div id=x class=c><p>a</p></div><div class=c><p>b</p></div>", act: nothing, node: "x" },
    Case { name: "a hovered element", html: "<button id=x>a</button>", act: |h| { let r = h.rect("x"); h.moved(r.x + 2.0, r.y + 2.0); }, node: "x" },
    Case { name: "a pressed element", html: "<button id=x>a</button>", act: |h| { let r = h.rect("x"); h.down(r.x + 2.0, r.y + 2.0); }, node: "x" },
    Case { name: "the focus", html: "<input id=x value=abc>", act: |h| h.click_id("x"), node: "x" },
    Case { name: "an edited control", html: "<input id=x>", act: |h| { h.click_id("x"); h.text("abc"); }, node: "x" },
    Case { name: "an edited host", html: "<div id=x contenteditable>a<b>c</b></div>", act: |h| { h.click_id("x"); h.text("abc"); }, node: "x" },
    Case { name: "an open list", html: "<select id=x><option>a<option>b</select>", act: |h| h.click_id("x"), node: "x" },
    Case { name: "a message of the validation", html: "<form><input id=x required><button id=go>go</button></form>", act: |h| h.click_id("go"), node: "x" },
    Case { name: "a modal dialog", html: "<dialog id=x><button>a</button></dialog>", act: |h| { js(h, "x.showModal()"); }, node: "x" },
    Case { name: "an open popover", html: "<button id=b popovertarget=x>b</button><div id=x popover>a</div>", act: |h| h.click_id("b"), node: "x" },
    Case { name: "the button of a popover", html: "<button id=x popovertarget=p>b</button><div id=p popover>a</div>", act: |h| h.click_id("x"), node: "x" },
    Case { name: "a transition", html: "<style>#x { transition: opacity 1s; opacity: 1 } #x.b { opacity: 0 }</style><p id=x>a</p>", act: |h| { js(h, "x.className = 'b'"); }, node: "x" },
    Case { name: "an animation of a script", html: "<p id=x>a</p>", act: |h| { js(h, "x.animate({ opacity: [0, 1] }, 1000).onfinish = () => {}; 0"); }, node: "x" },
    Case { name: "a scrolled box", html: "<div id=x style='overflow: auto; height: 40px'><p style='height: 900px'>a</p></div>", act: |h| { js(h, "x.scrollTop = 50"); }, node: "x" },
    Case { name: "a smooth scroll", html: "<div id=x style='overflow: auto; height: 40px; scroll-behavior: smooth'><p style='height: 900px'>a</p></div>", act: |h| { js(h, "x.scrollTo(0, 500)"); }, node: "x" },
    Case { name: "a snap target", html: "<div id=b style='overflow: auto; height: 40px; scroll-snap-type: y mandatory'><p id=x style='height: 90px; scroll-snap-align: start'>a</p><p style='height: 90px; scroll-snap-align: start'>b</p></div>", act: |h| { js(h, "b.scrollTop = 60"); }, node: "x" },
    Case { name: "a match of the search", html: "<p id=x>needle</p><p>needle</p>", act: |h| { h.page.find("needle", FindOptions::default()); h.page.find_next(false); }, node: "x" },
    Case { name: "a control with a match", html: "<textarea id=x>needle</textarea><p>needle</p>", act: |h| { h.page.find("needle", FindOptions::default()); h.page.find_next(false); }, node: "x" },
    Case { name: "a highlight", html: "<style>::highlight(a) { color: red }</style><p id=x>needle</p>", act: |h| { js(h, "{ const r = new Range(); r.selectNodeContents(x); CSS.highlights.set('a', new Highlight(r)); }"); }, node: "x" },
    Case { name: "a selection", html: "<p id=x>a word</p>", act: |h| { js(h, "getSelection().selectAllChildren(x)"); }, node: "x" },
    Case { name: "a frame", html: "<iframe id=x srcdoc='<p>a</p>'></iframe>", act: nothing, node: "x" },
    Case { name: "a frame that loads", html: "<iframe id=x src=/slow.html></iframe>", act: nothing, node: "x" },
    Case { name: "an image that loads", html: "<img id=x src=/slow.png>", act: nothing, node: "x" },
    Case { name: "a lazy image that waits", html: "<div style='height: 3000px'></div><img id=x loading=lazy src=/i.png>", act: |h| { js(h, "scrollTo(0, 10)"); }, node: "x" },
    Case { name: "a lazy frame that waits", html: "<div style='height: 3000px'></div><iframe id=x loading=lazy src=/f.html></iframe>", act: |h| { js(h, "scrollTo(0, 10)"); }, node: "x" },
    Case { name: "a sheet that loads", html: "<link id=x rel=stylesheet href=/a.css>", act: |h| { js(h, "x.href = '/a.css?2'; getComputedStyle(document.body).color"); }, node: "x" },
    Case { name: "a script that loads", html: "<div id=x></div>", act: |h| { js(h, "{ const s = document.createElement('script'); s.src = '/a.js'; x.append(s); }"); }, node: "x" },
    Case { name: "a drawing", html: "<svg id=x width=20 height=20><rect width=9 height=9><animate attributeName=x from=0 to=9 dur=1s /></rect></svg>", act: nothing, node: "x" },
    Case { name: "a mask of a drawing", html: "<svg width=0 height=0><mask id=x><rect width=9 height=9 fill=white /></mask></svg><p style='mask: url(#x)'>a</p>", act: nothing, node: "x" },
    Case { name: "a canvas", html: "<canvas id=x width=20 height=20></canvas>", act: |h| { js(h, "x.getContext('2d').fillRect(0, 0, 9, 9)"); }, node: "x" },
    Case { name: "a canvas of a worker", html: "<canvas id=x width=20 height=20></canvas>", act: |h| { js(h, "x.transferControlToOffscreen().getContext('2d').fillRect(0, 0, 9, 9)"); }, node: "x" },
    Case { name: "an anchor", html: "<p id=x style='anchor-name: --a'>a</p><p id=b style='position: absolute; position-anchor: --a; top: anchor(bottom)'>b</p>", act: nothing, node: "x" },
    Case { name: "a sticky box", html: "<div style='height: 2000px'><p id=x style='position: sticky; top: 0'>a</p></div>", act: |h| { js(h, "scrollTo(0, 50)"); }, node: "x" },
    Case { name: "a list of a slot", html: "<div id=b></div>", act: |h| { js(h, "{ const r = b.attachShadow({ mode: 'open', slotAssignment: 'manual' }); r.innerHTML = '<slot></slot>'; const s = document.createElement('span'); s.id = 'x'; b.append(s); r.firstChild.assign(s); r.firstChild.onslotchange = () => {}; }"); }, node: "x" },
    Case { name: "open details", html: "<details id=x><summary>a</summary>b</details>", act: |h| { js(h, "x.open = true"); }, node: "x" },
    Case { name: "a dragged element", html: "<p id=x draggable=true>a word</p>", act: |h| { let r = h.rect("x"); h.down(r.x + 2.0, r.y + 2.0); h.moved(r.x + 30.0, r.y + 2.0); }, node: "x" },
    Case { name: "a slider", html: "<input id=x type=range>", act: |h| { let r = h.rect("x"); h.down(r.x + 20.0, r.y + 4.0); }, node: "x" },
    Case { name: "a video that plays", html: "<video id=x muted loop autoplay controls src=/v.gm><track default src='data:text/vtt,WEBVTT%0A%0A00:00.000 --> 00:01.000%0Ax'></video>", act: nothing, node: "x" },
    Case { name: "the bar of a video", html: "<video id=x controls src=/v.gm style='width: 300px; height: 100px'></video>", act: |h| { let r = h.rect("x"); h.down(r.x + 150.0, r.y + 80.0); }, node: "x" },
    Case { name: "a source", html: "<video><source id=x src=/none.gm><source src=/v.gm></video>", act: |h| { js(h, "document.querySelector('video').load()"); }, node: "x" },
    Case { name: "a track", html: "<video src=/v.gm><track id=x default src=/none.vtt></video>", act: |h| { js(h, "x.src = '/none.vtt?2'; x.track.addCue(new VTTCue(0, 1, 'a'))"); }, node: "x" },
    Case { name: "a callback of a frame", html: "<video id=x src=/v.gm></video>", act: |h| { js(h, "x.requestVideoFrameCallback(() => {}); x.currentTime = 0.5"); }, node: "x" },
    Case { name: "a file control", html: "<input id=x type=file>", act: |h| h.click_id("x"), node: "x" },
    Case { name: "a picker", html: "<input id=x type=date>", act: |h| h.click_id("x"), node: "x" },
    Case { name: "an observer", html: "<p id=x>a</p>", act: |h| { js(h, "new ResizeObserver(() => {}).observe(x); new IntersectionObserver(() => {}).observe(x); new MutationObserver(() => {}).observe(x, { attributes: true }); x.title = 'a'"); }, node: "x" },
    Case { name: "the base", html: "<base id=x href=/sub/><a href=b>b</a>", act: nothing, node: "x" },
    Case { name: "the manifest and the icon", html: "<link id=x rel=icon href=/i.png><link rel=manifest href=/m>", act: |h| { h.page.page_info(); }, node: "x" },
    Case { name: "a sheet in a shadow tree", html: "<div id=x></div><div id=b></div>", act: |h| { js(h, "for (const e of [x, b]) e.attachShadow({ mode: 'open' }).innerHTML = `<style>p { color: red } :host { left: 0 }</style><p>${e.id}</p>`"); }, node: "x" },
    Case { name: "a frame with shadow trees that goes on", html: "<iframe id=x srcdoc='<div id=b></div>'></iframe>", act: |h| { js(h, "{ const w = x.contentWindow; const r = w.document.getElementById('b').attachShadow({ mode: 'open' }); r.innerHTML = '<style>p { color: red }</style><p>a</p>'; w.getComputedStyle(r.lastChild).color; x.srcdoc = '<p>b</p>'; }"); }, node: "none" },
    Case { name: "an adopted sheet", html: "<div id=x></div>", act: |h| { js(h, "{ const s = new CSSStyleSheet(); s.replaceSync('p { color: red }'); const r = x.attachShadow({ mode: 'open' }); r.innerHTML = '<p>a</p>'; r.adoptedStyleSheets = [s]; }"); }, node: "x" },
    Case { name: "the target of a fragment", html: "<p id=x>a</p><p id=y>b</p>", act: |h| { js(h, "location.hash = 'x'; document.querySelector(':target').id"); }, node: "x" },
    Case { name: "the target of a fragment in a frame", html: "<iframe id=x srcdoc='<p id=t>a</p>'></iframe>", act: |h| { js(h, "x.contentWindow.location.hash = 't'; x.contentWindow.document.querySelector(':target').id"); }, node: "x" },
    Case { name: "a frame of a waiting traversal", html: "<iframe id=x srcdoc='<p>a</p>'></iframe>", act: |h| { js(h, "x.contentWindow.location.hash = 'a'; x.contentWindow.location.hash = 'b'; history.back(); x.contentWindow.history.back()"); }, node: "x" },
    Case { name: "a kept intrinsic width", html: "<table><tr><td><div id=x style='display: inline-flex'><span>a</span></div><td>b</table>", act: |h| { js(h, "document.querySelector('td + td').textContent = 'c'; document.body.offsetWidth"); }, node: "x" },
    Case { name: "the target of an event", html: "<input id=x type=checkbox>", act: |h| h.click_id("x"), node: "x" },
    Case { name: "a kept box", html: "<div><p id=x>a <b>b</b></p><span id=s>c</span></div>", act: |h| { js(h, "s.textContent = 'd'; document.body.offsetWidth; x.querySelector('b').textContent = 'e'"); }, node: "x" },
    Case { name: "an access by a selector", html: "<p id=x class=k>a</p>", act: |h| { js(h, "document.getElementsByClassName('k').length; document.querySelectorAll('.k').length; document.evaluate('//p', document, null, 7).snapshotLength"); }, node: "x" },
];

fn page_of(case: &Case, policy: bool) -> Harness {
    let mut h = empty();
    h.page.set_touch_points(1);
    h.page.set_media_host(Box::new(media_host::TestMedia::new(&h.clock)));
    h.net.respond("GET", &format!("{SITE}/v.gm"), ScriptedResponse::new(200, "video/gmed", &media_host::gmed("1", 64, 48, 100)));
    h.net.respond("GET", &format!("{SITE}/a.css"), ScriptedResponse::new(200, "text/css", b"p { left: 0 }"));
    h.net.respond("GET", &format!("{SITE}/a.js"), ScriptedResponse::new(200, "text/javascript", b"1"));
    let meta = if policy { "<meta http-equiv=Content-Security-Policy content=\"style-src-attr 'none'\">" } else { "" };
    h.page.load_html(&format!("<!doctype html>{meta}{PLAIN}{}", case.html), &format!("{SITE}/"));
    h
}

/// Goes on after the removal: the frames, the input, and the functions of the host.
fn go_on(h: &mut Harness) {
    for step in 0..4 {
        h.page.gc();
        if step == 2 {
            // New nodes get the identities of the nodes that went away.
            js(h, "{ const top = document.documentElement || document.appendChild(document.createElement('html')); for (let i = 0; i < 100; i++) { const e = document.createElement(i % 2 ? 'p' : 'input'); e.append('a'); top.append(e); } }");
        }
        h.page.pump();
        h.page.take_events();
        h.clock.advance(300.0);
        if step == 1 {
            h.moved(5.0, 5.0);
            h.up(5.0, 5.0);
            h.key("Tab");
            h.text("k");
            h.page.find_next(true);
            h.page.selection_ends();
            h.page.copy();
        }
    }
    h.page.display_list();
    js(h, "document.elementsFromPoint(5, 5).length; if (document.documentElement) getComputedStyle(document.documentElement).color");
    h.settle();
}

fn run(case: &Case, policy: bool, pumps: u32, how: &str) {
    let mut h = page_of(case, policy);
    if pumps == 0 {
        // The document is new: the requests have no answer, and no style is there.
        h.page.pump();
    } else {
        h.settle();
        (case.act)(&mut h);
        for _ in 1..pumps {
            h.page.pump();
        }
    }
    js(&mut h, &format!("{{ const x = document.getElementById('{}'); if (x) {how}; }} 0", case.node));
    go_on(&mut h);
}

#[test]
fn the_page_goes_on_after_a_removal_and_a_collection() {
    let mut failed = Vec::new();
    for case in CASES {
        for (policy, pumps, how) in [
            (false, 0, "x.remove()"),
            (false, 1, "x.remove()"),
            (false, 2, "x.remove()"),
            (true, 1, "x.remove()"),
            (false, 0, "document.documentElement.remove()"),
            (false, 1, "document.body.textContent = ''"),
            (false, 2, "document.documentElement.remove()"),
        ] {
            if std::panic::catch_unwind(|| run(case, policy, pumps, how)).is_err() {
                failed.push(format!("{}: policy {policy}, {pumps} pumps, {how}", case.name));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The kept box tree is not a root of the collector: after a removal and a collection, new nodes get the identities of the
/// removed nodes, and the kept boxes must not take them for the old nodes.
#[test]
fn the_kept_box_tree_after_a_collection() {
    for how in ["x.remove()", "x.parentNode.textContent = ''", "x.querySelector('b').remove(); x.remove()"] {
        let mut h = empty();
        h.page.load_html(&format!("<!doctype html>{PLAIN}<div><p id=x>a <b>b</b></p><span id=s>c</span></div><section><p>f</p></section>"), &format!("{SITE}/"));
        h.settle();
        js(&mut h, "s.textContent = 'd'; document.body.offsetWidth");
        h.settle();
        js(&mut h, &format!("{{ const x = document.getElementById('x'); {how}; }} document.body.offsetWidth"));
        h.page.pump();
        h.page.gc();
        js(&mut h, "for (let i = 0; i < 50; i++) { const e = document.createElement(i % 2 ? 'p' : 'b'); e.append('n'); document.querySelector('section').append(e); }");
        h.settle();
        if let Err(e) = h.page.check_incremental() {
            panic!("{how}: {e}");
        }
    }
}

/// A new document has a new heap: an identity of the old heap names another object there, or nothing.
#[test]
fn a_large_document_goes_to_a_small_one() {
    let mut failed = Vec::new();
    for case in CASES {
        let result = std::panic::catch_unwind(|| {
            let mut h = page_of(case, false);
            h.settle();
            // The nodes of the case are at the end of the heap.
            js(&mut h, &format!("window.many = []; for (let i = 0; i < 100000; i++) many.push({{}}); {{ const e = document.getElementById('{}'); if (e) {{ const at = e.parentNode; const copy = e.cloneNode(true); e.remove(); at.prepend(copy); }} }} 0", case.node));
            h.settle();
            (case.act)(&mut h);
            h.page.pump();
            h.page.load_html("<!doctype html><p>b</p>", &format!("{SITE}/b"));
            go_on(&mut h);
        });
        if result.is_err() {
            failed.push(case.name);
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}


/// The content of `host` with the element `c`, and a script that makes the page hold `c`.
const SAME_TASK: &[(&str, &str)] = &[
    ("<input type=checkbox id=c>", "c.click()"),
    ("<a id=c href='#x'>a</a>", "c.click()"),
    ("<form id=c action='/b'><button>go</button></form>", "c.requestSubmit()"),
    ("<form action='/b'><button id=c>go</button></form>", "c.click()"),
    ("<form><input id=c required></form>", "c.reportValidity()"),
    ("<input id=c value=abc>", "c.focus(); c.select()"),
    ("<input id=c>", "c.value = 'abc'; c.setSelectionRange(1, 2)"),
    ("<input id=c type=file>", "c.click()"),
    ("<input id=c type=date>", "try { c.showPicker() } catch (e) {}"),
    ("<select id=c><option>a<option>b</select>", "c.selectedIndex = 1"),
    ("<img id=c>", "c.src = '/i.png'"),
    ("<img id=c loading=lazy src='/i.png'>", "c.offsetWidth"),
    ("<p id=c></p>", "const s = document.createElement('script'); s.src = '/a.js'; c.append(s)"),
    ("<p id=c></p>", "const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = '/a.css'; c.append(l)"),
    ("<style id=c>p { color: red }</style>", "c.sheet.insertRule('b {}'); getComputedStyle(c).color"),
    ("<p id=c>a</p>", "c.animate([{ opacity: 0 }, { opacity: 1 }], 1000)"),
    ("<p id=c style='transition: opacity 1s'>a</p>", "getComputedStyle(c).opacity; c.style.opacity = '0'; getComputedStyle(c).opacity"),
    ("<div id=c style='overflow: auto; height: 20px'><p style='height: 100px'>a</p></div>", "c.scrollTop = 10"),
    ("<p style='height: 3000px'></p><p id=c>a</p>", "c.scrollIntoView()"),
    ("<p id=c>a</p>", "location.hash = 'c'"),
    ("<dialog id=c><button>a</button></dialog>", "c.showModal()"),
    ("<div id=c popover>a</div>", "c.showPopover()"),
    ("<details id=c><summary>s</summary>a</details>", "c.open = true"),
    ("<video id=c></video>", "c.src = '/v.gm'; c.play().catch(() => {})"),
    ("<iframe id=c srcdoc='<p>a</p>'></iframe>", "c.src = '/f'"),
    ("<p id=c>abc</p>", "getSelection().selectAllChildren(c)"),
    ("<div id=c contenteditable>abc</div>", "c.focus(); document.execCommand('insertText', false, 'x')"),
    ("<p id=c>a</p>", "c.requestFullscreen().catch(() => {})"),
    ("<p id=c>a</p>", "try { c.setPointerCapture(1) } catch (e) {}"),
    ("<canvas id=c></canvas>", "c.getContext('2d').fillRect(0, 0, 1, 1)"),
    ("<svg id=c><rect width=5 height=5 /></svg>", "c.getBoundingClientRect()"),
    ("<div id=c></div>", "c.attachShadow({ mode: 'open' }).innerHTML = '<slot></slot>'; c.append('a'); c.offsetWidth"),
    ("<p id=c>abc</p>", "const r = new Range(); r.selectNodeContents(c); CSS.highlights.set('h', new Highlight(r)); c.offsetWidth"),
];

/// Garbage that makes the task collect. Each safepoint collects with GLORIA_GC_STRESS: little garbage is sufficient.
fn garbage() -> String {
    let count = if std::env::var_os("GLORIA_GC_STRESS").is_some() { 100 } else { 1_000_000 };
    format!("for (let i = 0; i < {count}; i++) ({{ a: [i] }});")
}

fn host_page() -> Harness {
    let mut h = page_of(&Case { name: "", html: "<div id=host></div>", act: nothing, node: "" }, false);
    h.settle();
    h
}

/// Runs each step on one page, because a new page for each step needs much time with GLORIA_GC_STRESS. A step that
/// fails, a step that leaves the page without the element `host` (a navigation), and a page with many elements give
/// the next step a new page.
/// The result has the names of the steps that failed.
fn on_one_page<T: Copy + std::fmt::Debug>(steps: impl Iterator<Item = T>, run: impl Fn(&mut Harness, T)) -> Vec<String> {
    let (mut page, mut failed) = (None::<Harness>, Vec::new());
    for step in steps {
        let usable = |h: &mut Harness| h.page.eval("String(!!document.getElementById('host') && document.getElementsByTagName('*').length < 1500)").is_ok_and(|r| r == "true");
        let mut h = page.take().unwrap_or_else(host_page);
        if !usable(&mut h) {
            h = host_page();
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run(&mut h, step);
            h
        }));
        match result {
            Ok(h) => page = Some(h),
            Err(_) => failed.push(format!("{step:?}")),
        }
    }
    failed
}

/// A script makes the page hold a node, removes the node, and makes garbage, all in one task. The lists of the page
/// must be roots in the task (`page::task_roots`), or the end of the task reads a slot that the collector freed.
#[test]
fn a_held_node_goes_away_in_its_task() {
    let removals = ["host.textContent = ''", "c.remove()", "document.documentElement.remove()"];
    let steps = SAME_TASK.iter().flat_map(|case| removals.iter().map(move |how| (*case, *how)));
    let failed = on_one_page(steps, |h, ((html, script), how)| {
        js(h, &format!("host.innerHTML = {html:?}; {{ const c = document.getElementById('c'); try {{ {script}; }} finally {{ {how}; }} }} {} 0", garbage()));
        go_on(h);
    });
    assert!(failed.is_empty(), "{failed:#?}");
}

/// A listener of an event of the user removes the target and makes garbage in the task of the event.
#[test]
fn a_listener_removes_the_target_of_the_user() {
    let controls = ["<input id=c value=abc>", "<button id=c>a</button>", "<a id=c href='#x'>a</a>", "<input id=c type=checkbox>", "<select id=c><option>a<option>b</select>", "<div id=c contenteditable>abc</div>"];
    let events = ["pointerdown", "mousedown", "focus", "pointerup", "mouseup", "click", "keydown", "beforeinput", "input", "keyup"];
    let steps = controls.iter().flat_map(|html| events.iter().map(move |event| (*html, *event)));
    let failed = on_one_page(steps, |h, (html, event)| {
        js(h, &format!("host.innerHTML = {html:?}; document.getElementById('c').addEventListener('{event}', () => {{ host.textContent = ''; {} }}); 0", garbage()));
        h.settle();
        h.click_id("c");
        h.text("k");
        h.key("Enter");
        go_on(h);
    });
    assert!(failed.is_empty(), "{failed:#?}");
}
