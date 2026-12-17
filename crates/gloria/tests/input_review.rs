//! The clipboard, the touch input, the pointers, and the trusted events: the attack tests of an independent review.
//! The attacker is a page, or a frame of another origin.

mod common;

use common::{empty, Harness, PLAIN};
use gloria::host::ScriptedResponse;
use gloria::page::{InputEvent, Key, Modifiers, PointerButton, TouchPhase};

const A: &str = "https://a.test";
const B: &str = "https://b.test";

/// The page at `https://a.test/` on a device with a touch screen.
fn open(html: &str, files: &[(&str, &str)]) -> Harness {
    let mut h = empty();
    h.page.set_touch_points(5);
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{html}")));
    for (url, html) in files {
        h.net.respond("GET", url, ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{html}")));
    }
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    h.clock.advance(60_000.0);
    h
}

fn settle(h: &mut Harness) {
    for _ in 0..6 {
        h.settle();
    }
}

fn js(h: &mut Harness, code: &str) -> String {
    let r = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    settle(h);
    r
}

fn touch(h: &mut Harness, id: u32, x: f32, y: f32, phase: TouchPhase) {
    h.page.handle_event(InputEvent::Touch { id, x, y, phase });
    settle(h);
}

fn click(h: &mut Harness, x: f32, y: f32) {
    let button = PointerButton::Primary;
    for e in [InputEvent::PointerMove { x, y }, InputEvent::PointerDown { x, y, button }, InputEvent::PointerUp { x, y, button }] {
        h.page.handle_event(e);
    }
    settle(h);
}

/// Records each trusted event of the mouse and of the pointer in the document of a frame.
const VICTIM: &str = "<script>var log = []; for (const k of ['pointerdown', 'mousedown', 'mouseup', 'click', 'touchstart', 'touchend']) addEventListener(k, (e) => log.push(k), true);</script><button style='width:300px;height:200px'>Pay</button>";

#[test]
fn a_finger_that_touched_the_page_does_not_tap_in_a_frame_of_another_origin() {
    // The page moves the frame under the finger in each event before the tap.
    for kind in ["pointerdown", "touchstart", "pointerup", "touchend", "mousemove", "mousedown"] {
        let html = format!("<iframe id=f src={B}/v style='position:absolute;left:0;top:250px;width:300px;height:200px;border:0'></iframe><script>var canceled = 0; addEventListener('pointercancel', () => canceled++); addEventListener('{kind}', () => {{ f.style.top = '0'; }})</script>");
        let mut h = open(&html, &[(&format!("{B}/v"), VICTIM)]);
        touch(&mut h, 1, 50.0, 50.0, TouchPhase::Start);
        touch(&mut h, 1, 50.0, 50.0, TouchPhase::End);
        assert_eq!(h.page.eval_in_frame(0, "log.join()").unwrap(), "", "{kind}");
        // The button of the page is not down, and the page got no event of the mouse for another pointer.
        assert_eq!(js(&mut h, "[document.querySelector(':active')?.localName, canceled].join()"), ",0", "{kind}");
        // The next touch is an action of the user in the frame.
        touch(&mut h, 1, 50.0, 50.0, TouchPhase::Start);
        touch(&mut h, 1, 50.0, 50.0, TouchPhase::End);
        assert!(h.page.eval_in_frame(0, "log.join()").unwrap().ends_with("click"), "{kind}");
    }
}

#[test]
fn a_script_makes_no_action_of_the_user() {
    let mut h = open("<button id=b>x</button><a id=a href='#x'>x</a><input id=i><iframe id=f srcdoc='<button>y</button>'></iframe><script>var out = [];
        var read = (w = window) => w.navigator.clipboard.readText().then(() => out.push('read'), (e) => out.push(e.name));</script>", &[]);
    let refused = "NotAllowedError";
    for act in [
        "b.onclick = () => read(); b.click()",
        "b.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true })); b.dispatchEvent(new PointerEvent('pointerup', { bubbles: true })); read()",
        "b.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); read()",
        "a.click(); read()",
        "i.focus(); i.select(); read()",
        "f.contentDocument.querySelector('button').click(); read(f.contentWindow)",
        "f.contentDocument.open(); f.contentDocument.write('x'); f.contentDocument.close(); read(f.contentWindow)",
    ] {
        js(&mut h, &format!("{act}; 0"));
        assert_eq!(js(&mut h, "out.splice(0).join()"), refused, "{act}");
    }
    // A click in the page is no action in the next document of the page.
    let mut h = open("<a href=/next style='display:block;height:100px'>x</a>", &[(&format!("{A}/next"), "<script>var out = []; navigator.clipboard.readText().then(() => out.push('read'), (e) => out.push(e.name))</script>")]);
    click(&mut h, 5.0, 5.0);
    assert_eq!(js(&mut h, "location.pathname + out.join()"), format!("/next{refused}"));
}

/// HTML Standard, "activation triggering input event": the press of the mouse, not the release, and not Escape.
#[test]
fn the_release_of_the_mouse_and_the_escape_key_are_no_action_of_the_user() {
    let page = "<body style='margin:0'><p style='height:100px;margin:0'>x</p><iframe srcdoc='x' style='width:100px;height:100px;border:0'></iframe><script>var out = [];
        var read = (w) => w.navigator.clipboard.readText().then(() => out.push('read'), (e) => out.push(e.name));</script>";
    let button = PointerButton::Primary;
    let mut h = open(page, &[]);
    h.page.handle_event(InputEvent::PointerDown { x: 5.0, y: 5.0, button });
    h.clock.advance(60_000.0);
    h.page.handle_event(InputEvent::PointerUp { x: 5.0, y: 150.0, button });
    js(&mut h, "read(window); read(frames[0]); 0");
    assert_eq!(js(&mut h, "out.splice(0).join()"), "NotAllowedError,NotAllowedError");
    h.page.handle_event(InputEvent::KeyDown { key: Key::Escape, modifiers: Modifiers::default() });
    js(&mut h, "read(window); 0");
    assert_eq!(js(&mut h, "out.splice(0).join()"), "NotAllowedError");
    click(&mut h, 5.0, 5.0);
    js(&mut h, "read(window); 0");
    assert_eq!(js(&mut h, "out.splice(0).join()"), "read");
}

#[test]
fn an_action_in_one_document_gives_the_clipboard_to_no_other_origin() {
    let frame = "<script>var out = []; var read = () => (async () => { if (!navigator.clipboard) throw { name: 'NotAllowedError' }; return navigator.clipboard.readText(); })().then(() => out.push('read'), (e) => out.push(e.name));</script><button style='width:100px;height:100px'>x</button>";
    let html = format!("<iframe id=f src={B}/v style='position:absolute;left:0;top:0;width:100px;height:100px;border:0'></iframe>
        <iframe sandbox=allow-scripts srcdoc=\"{}\" style='position:absolute;left:100px;top:0;width:100px;height:100px;border:0'></iframe>", frame.replace('"', "&quot;"));
    let mut h = open(&html, &[(&format!("{B}/v"), frame)]);
    for (index, x) in [(0, 50.0), (1, 150.0)] {
        click(&mut h, x, 50.0);
        h.page.eval_in_frame(index, "read(); 0").unwrap();
        settle(&mut h);
        assert_eq!(h.page.eval_in_frame(index, "out.join()").unwrap(), "NotAllowedError", "{index}");
    }
}

#[test]
fn a_script_gets_no_trusted_event_for_its_type_or_its_target() {
    let mut h = open("<form id=f><input id=i required><dialog id=d open></dialog></form><button id=b style='position:absolute;left:0;top:100px;width:100px;height:100px'>x</button>
        <script>var kept = []; b.addEventListener('click', (e) => kept.push(e));</script>", &[]);
    click(&mut h, 50.0, 150.0);
    assert_eq!(js(&mut h, "kept[0].isTrusted"), "true");
    // A kept event with a new type is an event of the script, also without a dispatch.
    assert_eq!(js(&mut h, "kept[0].initEvent('keydown', true, true); [kept[0].type, kept[0].isTrusted].join()"), "keydown,false");
    click(&mut h, 50.0, 150.0);
    assert_eq!(js(&mut h, "var seen = []; document.body.addEventListener('click', (e) => seen.push(e.isTrusted)); document.body.dispatchEvent(kept[1]); seen.join()"), "false");
    // A call of `initEvent` in the dispatch changes nothing.
    js(&mut h, "var inner = []; b.addEventListener('click', (e) => { e.initEvent('keydown', true, true); inner.push(e.type, e.isTrusted); }); 0");
    click(&mut h, 50.0, 150.0);
    assert_eq!(js(&mut h, "inner.join()"), "click,true");
    // The methods that dispatch a trusted event need an object of their interface.
    let out = js(&mut h, "
        var bad = [], host = document.createElement('div'); document.body.append(host);
        for (const k of ['close', 'invalid', 'reset', 'abort', 'error', 'message', 'click', 'cancel', 'toggle', 'readystatechange', 'submit', 'load'])
          for (const t of [window, document, host, visualViewport]) t.addEventListener(k, (e) => { if (e.isTrusted && e.target === t) bad.push(k); });
        const calls = [HTMLDialogElement.prototype.close, HTMLInputElement.prototype.checkValidity, HTMLInputElement.prototype.reportValidity, HTMLFormElement.prototype.reset,
          HTMLFormElement.prototype.requestSubmit, HTMLFormElement.prototype.checkValidity, HTMLElement.prototype.click, HTMLElement.prototype.focus, AbortController.prototype.abort,
          XMLHttpRequest.prototype.open, XMLHttpRequest.prototype.abort, MessagePort.prototype.close, EventSource.prototype.close, WebSocket.prototype.close, HTMLDialogElement.prototype.showModal];
        for (const f of calls) for (const t of [window, document, host, visualViewport, {}, null]) { try { f.call(t, 'GET', '/x'); } catch (e) {} }
        host.setAttribute('open', ''); try { HTMLDialogElement.prototype.close.call(host); } catch (e) {}
        0");
    assert_eq!(out, "0");
    settle(&mut h);
    h.clock.advance(100.0);
    settle(&mut h);
    assert_eq!(js(&mut h, "bad.join()"), "");
}

/// A small generator of random numbers: the test is the same each time.
struct Random(u64);
impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) as usize % n
    }
}

#[test]
fn a_listener_that_changes_the_tree_in_a_touch_does_not_break_the_page() {
    let acts = [
        "e.target.remove?.()",
        "document.body.innerHTML = '<p id=p>x</p><iframe src=https://b.test/v></iframe>'",
        "document.querySelector('iframe')?.remove()",
        "parent.document.querySelector('iframe')?.remove()",
        "document.open(); document.write('<p>new</p>' + extra); document.close()",
        "location.href = '/v'",
        "location.href = 'about:blank'",
        "location.reload()",
        "e.target.setPointerCapture?.(e.pointerId ?? 2)",
        "e.target.releasePointerCapture?.(e.pointerId ?? 2)",
        "document.body.setPointerCapture(e.pointerId ?? 3)",
        "e.preventDefault()",
        "document.body.style.display = 'none'",
        "document.body.prepend(e.target)",
        "const s = document.createElement('div').attachShadow({ mode: 'open' }); s.append(e.target); document.body.append(s.host)",
        "document.querySelector('iframe').style.cssText = 'position:absolute;top:0;left:' + (count % 200) + 'px'",
        "document.adoptNode(e.target)",
        "document.documentElement.remove()",
    ];
    let kinds = "['pointerdown','pointermove','pointerup','pointercancel','pointerover','pointerout','pointerenter','pointerleave','gotpointercapture','lostpointercapture','touchstart','touchmove','touchend','touchcancel','mousedown','mouseup','click']";
    let code = format!("<script>var extra = ''; window.count ??= 0; window.acts = [{}]; for (const k of {kinds}) addEventListener(k, (e) => {{ count++; if (count % 3 === 0) try {{ acts[(count * 7 + k.length) % acts.length](e); }} catch {{}} }}, {{ capture: true, passive: false }});</script>",
        acts.iter().map(|a| format!("(e) => {{ {a} }}")).collect::<Vec<_>>().join(", "));
    let body = "<div style='width:200px;height:120px;overflow:auto;background:red'><p style='height:500px'>x</p></div><input type=range style='display:block;width:200px'><select><option>1<option>2</select>";
    let inner = format!("{code}{body}");
    let html = format!("{code}{body}<iframe src={B}/v></iframe><iframe src=/v></iframe><div style='height:2000px'></div>");
    for seed in 0..40 {
        let mut h = open(&html, &[(&format!("{B}/v"), &inner), (&format!("{A}/v"), &inner)]);
        let mut r = Random(seed * 977 + 3);
        for _ in 0..120 {
            let (x, y) = (r.below(400) as f32, r.below(300) as f32);
            let phase = [TouchPhase::Start, TouchPhase::Move, TouchPhase::Move, TouchPhase::End, TouchPhase::Cancel][r.below(5)];
            match r.below(8) {
                0 => {
                    h.page.handle_event(InputEvent::PointerMove { x, y });
                }
                1 => {
                    h.page.handle_event(InputEvent::PointerDown { x, y, button: PointerButton::Primary });
                }
                2 => {
                    h.page.handle_event(InputEvent::PointerUp { x, y, button: PointerButton::Primary });
                }
                _ => {
                    h.page.handle_event(InputEvent::Touch { id: r.below(6) as u32, x, y, phase });
                }
            }
            if r.below(3) == 0 {
                h.page.pump();
            }
        }
        for id in 0..6 {
            h.page.handle_event(InputEvent::Touch { id, x: 0.0, y: 0.0, phase: TouchPhase::Cancel });
        }
        settle(&mut h);
        assert!(!h.page.touch_scrolls(), "{seed}");
        assert_eq!(js(&mut h, "1 + 1"), "2", "{seed}");
    }
}

#[test]
fn a_document_captures_no_pointer_of_another_document() {
    let inner = "<script>var log = []; for (const k of ['pointerdown', 'pointermove', 'gotpointercapture']) addEventListener(k, (e) => log.push(k + e.pointerId), true);</script><p id=p style='height:100px'>x</p>";
    // The finger touches the page. The frame of the same origin is below it.
    let html = "<div id=d style='position:absolute;left:0;top:0;width:100px;height:100px;touch-action:none'>x</div><iframe id=f src=/v style='position:absolute;left:0;top:100px;width:100px;height:100px;border:0'></iframe>
        <script>var out = [], id; d.onpointerdown = (e) => { id = e.pointerId; const w = f.contentWindow, p = w.document.getElementById('p');
          for (const g of [() => p.setPointerCapture(id), () => w.Element.prototype.setPointerCapture.call(p, id), () => w.Element.prototype.setPointerCapture.call(d, id), () => w.eval('p.setPointerCapture(parent.id)'), () => d.setPointerCapture(id + 1)]) try { g(); out.push('captured'); } catch (e) { out.push(e.name); } };</script>";
    let mut h = open(html, &[(&format!("{A}/v"), inner)]);
    touch(&mut h, 1, 50.0, 50.0, TouchPhase::Start);
    touch(&mut h, 1, 60.0, 150.0, TouchPhase::Move);
    let out = js(&mut h, "out.join()");
    assert_eq!(out.split(',').count(), 5, "{out}");
    assert!(!out.contains("captured"), "{out}");
    assert_eq!(h.page.eval_in_frame(0, "log.join()").unwrap(), "");
    touch(&mut h, 1, 60.0, 150.0, TouchPhase::End);
    // The id of a finger that went away is the id of no pointer.
    assert_eq!(js(&mut h, "try { d.setPointerCapture(id); 'captured' } catch (e) { e.name }"), "NotFoundError");
}

#[test]
fn a_popstate_listener_that_navigates_does_not_stop_the_page() {
    for act in [
        "location.hash = '#' + n",
        "location.hash = '#' + n; location.hash = '#x' + n",
        "history.back()",
        "history.pushState(n, '', '#' + n); history.back()",
        "location.replace('#' + n)",
        "document.open(); document.write('x')",
        "parent.document.querySelector('iframe')?.remove()",
        "location.href = 'about:blank'",
    ] {
        let code = format!("<script>var n = 0, bad = 0; for (const k of ['popstate', 'hashchange']) addEventListener(k, (e) => {{ if (!e.isTrusted) bad++; if (n++ < 2000) {{ {act}; }} }}); location.hash = 'a';</script>");
        let mut h = open(&format!("<iframe src={A}/v></iframe>{code}"), &[(&format!("{A}/v"), &code)]);
        // With `GLORIA_GC_STRESS=1`, each of the 2000 events collects the full heap.
        let limit = if std::env::var_os("GLORIA_GC_STRESS").is_some() { 1200 } else { 20 };
        let end = std::time::Instant::now() + std::time::Duration::from_secs(limit);
        for _ in 0..20 {
            settle(&mut h);
            assert!(std::time::Instant::now() < end, "{act}");
        }
        assert_eq!(h.page.eval("1 + 1").unwrap(), "2", "{act}");
        assert_eq!(h.page.eval("globalThis.bad ?? 0").unwrap(), "0", "{act}");
    }
}

/// A navigation to a fragment gives `popstate` in the call, as in Chrome, so a `popstate` listener that navigates to a
/// fragment calls itself. The limit of nested native calls ends the recursion with a `RangeError`: the stack does not
/// overflow, each `hashchange` comes later, and `pump` ends.
#[test]
fn a_navigation_of_a_popstate_listener_is_no_recursion() {
    let mut h = open("<script>var n = 0, log = [];
        addEventListener('popstate', () => { if (n < 3) log.push('pop' + n); if (++n <= 1000) location.hash = '#' + n; });
        addEventListener('hashchange', () => { if (n < 3) log.push('hash' + n); });</script>", &[]);
    h.page.eval("location.hash = 'a'; 0").unwrap();
    let after_one = h.page.eval("n").unwrap().parse::<u32>().unwrap();
    assert!((3..=200).contains(&after_one), "{after_one}");
    for _ in 0..20 {
        if h.page.pump().next_timer.is_none() {
            break;
        }
    }
    assert_eq!(h.page.eval("[n, history.length === n + 1, log.join()].join()").unwrap(), format!("{after_one},true,pop0,pop1,pop2"));
}

/// Each move of the mouse has six kinds of events. The page makes no object for them if nothing listens, and it
/// gives them to a listener that comes later, also to one in a shadow tree or an attribute.
#[test]
fn a_move_of_the_mouse_makes_no_event_object_without_a_listener() {
    let mut h = open("<p id=a style='height:100px;margin:0'>a</p><p id=b style='height:100px;margin:0'>b</p><div id=s style='height:100px'></div>
        <script>var log = []; s.attachShadow({ mode: 'open' }).innerHTML = '<p id=t style=\"height:100px;margin:0\">t</p>';</script>", &[]);
    let around = |h: &mut Harness| {
        for y in [50.0, 150.0, 250.0] {
            h.page.handle_event(InputEvent::PointerMove { x: 5.0, y });
        }
        h.settle();
    };
    around(&mut h);
    let before = h.page.heap_memory().bytes;
    for _ in 0..50 {
        around(&mut h);
    }
    assert_eq!(h.page.heap_memory().bytes, before);
    js(&mut h, "b.setAttribute('onmouseover', \"log.push('attribute')\"); document.addEventListener('pointermove', (e) => log.push(e.target.id));
        s.shadowRoot.addEventListener('mouseout', () => log.push('shadow')); 0");
    around(&mut h);
    around(&mut h);
    assert_eq!(js(&mut h, "log.join()"), "a,shadow,b,attribute,s,a,shadow,b,attribute,s");
}
