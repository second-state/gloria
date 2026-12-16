//! The Fullscreen API: the request to the host, the answer, the events, the frames, and the end.

mod common;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;

const SCRIPT: &str = "<script>var log = []; const $ = (id) => document.getElementById(id);
    for (const t of ['fullscreenchange', 'fullscreenerror']) document.addEventListener(t, (e) => log.push(t.slice(10) + ':' + (e.target.id || e.target.nodeName) + ':' + e.isTrusted + e.bubbles + e.composed));
    const ask = (el) => el.requestFullscreen().then((v) => log.push('ok' + v), (e) => log.push(e.name));
    const leave = () => document.exitFullscreen().then(() => log.push('left'), (e) => log.push(e.name));
    const take = () => { const l = log.join(); log = []; return l; };</script>";

fn page(html: &str) -> Harness {
    let mut h = empty();
    h.page.set_fullscreen_supported(true);
    h.page.load_html(&format!("<!DOCTYPE html><style>body{{margin:0}}</style>{SCRIPT}{html}"), "http://portal.test/");
    h.settle();
    h.page.take_events();
    h
}

fn js(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    h.settle();
    out
}

/// The user presses a key, and a script asks in the time of the activation.
fn ask(h: &mut Harness, code: &str) {
    h.key("a");
    js(h, code);
}

fn events(h: &mut Harness) -> Vec<String> {
    h.settle();
    let name = |e| match e {
        PageEvent::FullscreenRequested { origin } => Some(format!("asked {origin}")),
        PageEvent::FullscreenEnded => Some("ended".to_string()),
        _ => None,
    };
    h.page.take_events().into_iter().filter_map(name).collect()
}

/// The host shows the page on the full screen.
fn grant(h: &mut Harness) {
    h.page.set_fullscreen(true);
    h.settle();
}

#[test]
fn the_host_answers_a_request() {
    let mut h = page("<div id=d style='width: 10px; margin: 5px; transform: rotate(3deg)'>text</div>");
    assert_eq!(js(&mut h, "document.fullscreenEnabled + ' ' + document.fullscreenElement"), "true null");
    ask(&mut h, "ask($('d'))");
    assert_eq!(events(&mut h), ["asked http://portal.test"]);
    assert_eq!(js(&mut h, "take() + document.fullscreenElement"), "null");
    grant(&mut h);
    assert!(h.page.is_fullscreen());
    assert_eq!(js(&mut h, "take()"), "okundefined,change:d:truetruetrue");
    assert_eq!(js(&mut h, "document.fullscreenElement.id + ' ' + document.fullscreen + ' ' + $('d').matches(':fullscreen') + ' ' + JSON.stringify($('d').getBoundingClientRect())"), {
        let v = "{\"x\":0,\"y\":0,\"width\":W,\"height\":H,\"top\":0,\"right\":W,\"bottom\":H,\"left\":0}".replace('W', &js(&mut h, "innerWidth")).replace('H', &js(&mut h, "innerHeight"));
        format!("d true true {v}")
    });
    assert_eq!(js(&mut h, "getComputedStyle($('d'), '::backdrop').backgroundColor"), "rgb(0, 0, 0)");
    h.page.check_incremental().unwrap();
    js(&mut h, "leave()");
    assert_eq!(js(&mut h, "take() + ' ' + document.fullscreenElement + ' ' + $('d').matches(':fullscreen') + ' ' + $('d').offsetWidth"), "left,change:d:truetruetrue null false 10");
    assert_eq!(events(&mut h), ["ended"]);
    assert!(!h.page.is_fullscreen());
    h.page.check_incremental().unwrap();
}

#[test]
fn the_host_refuses_a_request() {
    let mut h = page("<div id=d>text</div>");
    ask(&mut h, "ask($('d'))");
    events(&mut h);
    h.page.set_fullscreen(false);
    assert_eq!(js(&mut h, "0"), "0");
    assert_eq!(js(&mut h, "take() + document.fullscreenElement"), "TypeError,error:d:truetruetruenull");
    assert!(events(&mut h).is_empty());
    // A host without the feature: the default.
    let mut h = empty();
    h.page.load_html(&format!("{SCRIPT}<div id=d>"), "http://portal.test/");
    h.settle();
    ask(&mut h, "ask($('d'))");
    assert_eq!(js(&mut h, "document.fullscreenEnabled + ' ' + take()"), "false TypeError,error:d:truetruetrue");
    assert!(events(&mut h).is_empty());
    // An answer without a request does nothing.
    h.page.set_fullscreen(true);
    assert!(events(&mut h).is_empty());
    assert!(!h.page.is_fullscreen());
}

#[test]
fn a_request_needs_the_user_and_a_good_element() {
    let mut h = page("<div id=d></div><dialog id=g></dialog><div id=p popover>p</div><svg id=s><g id=sg /></svg>");
    js(&mut h, "ask($('d'))");
    assert_eq!(js(&mut h, "take()"), "TypeError,error:d:truetruetrue");
    for code in ["ask($('g'))", "ask($('sg'))", "$('p').showPopover(); ask($('p'))"] {
        ask(&mut h, code);
        assert!(js(&mut h, "take()").starts_with("TypeError,error:"), "{code}");
    }
    ask(&mut h, "ask(document.createElement('p'))");
    assert_eq!(js(&mut h, "take()"), "TypeError,error:#document:truetruetrue");
    ask(&mut h, "$('d').requestFullscreen({navigationUI: 'x'}).catch((e) => log.push('bad ' + e.name)); Element.prototype.requestFullscreen.call({}).catch((e) => log.push('brand ' + e.name))");
    assert_eq!(js(&mut h, "take()"), "bad TypeError,brand TypeError");
    js(&mut h, "leave()");
    assert_eq!(js(&mut h, "take()"), "TypeError");
    assert!(events(&mut h).is_empty());
    // One action of the user permits one request.
    ask(&mut h, "ask($('d')); ask($('s'))");
    assert_eq!(js(&mut h, "take()"), "TypeError,error:s:truetruetrue");
    assert_eq!(events(&mut h).len(), 1);
    grant(&mut h);
    assert_eq!(js(&mut h, "take()"), "okundefined,change:d:truetruetrue");
    // The element is in the top layer, so it is not a popover.
    assert_eq!(js(&mut h, "$('d').popover = 'auto'; try { $('d').showPopover(); 'shown' } catch (e) { e.name }"), "InvalidStateError");
}

#[test]
fn the_escape_key_ends_it_and_the_page_does_not_see_the_key() {
    let mut h = page("<div id=d><div id=p popover>p</div></div><script>addEventListener('keydown', (e) => { log.push(e.key); e.preventDefault() })</script>");
    ask(&mut h, "ask($('d'))");
    grant(&mut h);
    js(&mut h, "$('p').showPopover(); take()");
    h.key("Escape");
    assert_eq!(js(&mut h, "take() + $('p').matches(':popover-open')"), "change:d:truetruetruetrue");
    assert_eq!(events(&mut h).last().unwrap(), "ended");
    // The host can end it too.
    ask(&mut h, "ask($('d'))");
    grant(&mut h);
    js(&mut h, "take()");
    h.page.set_fullscreen(false);
    h.settle();
    assert_eq!(js(&mut h, "take() + document.fullscreenElement"), "change:d:truetruetruenull");
}

#[test]
fn the_root_element_and_elements_in_an_element() {
    let mut h = page("<div id=d><p id=e>e</p></div><div style='height: 3000px'></div>");
    ask(&mut h, "ask(document.documentElement)");
    grant(&mut h);
    assert_eq!(js(&mut h, "take() + ' ' + document.documentElement.matches(':fullscreen') + ' ' + getComputedStyle(document.documentElement).position + (document.documentElement.offsetHeight >= 3000)"), "okundefined,change:HTML:truetruetrue true statictrue");
    // The page is on the full screen: the next request needs no answer.
    ask(&mut h, "ask($('d'))");
    ask(&mut h, "ask($('e'))");
    assert_eq!(js(&mut h, "take() + ' ' + document.fullscreenElement.id"), "okundefined,change:d:truetruetrue,okundefined,change:e:truetruetrue e");
    h.page.check_incremental().unwrap();
    // Each call leaves one element.
    js(&mut h, "leave()");
    assert_eq!(js(&mut h, "take() + ' ' + document.fullscreenElement.id"), "left,change:e:truetruetrue d");
    js(&mut h, "leave()");
    js(&mut h, "take(); leave()");
    assert_eq!(js(&mut h, "take() + ' ' + document.fullscreenElement"), "left,change:HTML:truetruetrue null");
    assert_eq!(events(&mut h), ["asked http://portal.test", "ended"]);
    h.page.check_incremental().unwrap();
}

#[test]
fn an_element_that_leaves_the_document_ends_it() {
    let mut h = page("<div id=w><div id=d>d</div></div>");
    ask(&mut h, "ask($('d'))");
    grant(&mut h);
    js(&mut h, "take(); $('w').remove()");
    assert_eq!(js(&mut h, "take() + ' ' + document.fullscreenElement"), "change:#document:truetruetrue null");
    assert_eq!(events(&mut h).last().unwrap(), "ended");
    // An element that leaves before the answer.
    let mut h = page("<div id=d>d</div>");
    ask(&mut h, "ask($('d')); $('d').remove()");
    grant(&mut h);
    assert_eq!(js(&mut h, "take() + ' ' + document.fullscreenElement"), "TypeError,error:#document:truetruetrue null");
    // The host showed the full screen for nothing, so it gets the end.
    assert_eq!(events(&mut h), ["asked http://portal.test", "ended"]);
    // A new document.
    let mut h = page("<div id=d>d</div>");
    ask(&mut h, "ask($('d'))");
    grant(&mut h);
    events(&mut h);
    h.page.load_html("<p>x", "http://portal.test/2");
    assert_eq!(events(&mut h), ["ended"]);
    assert!(!h.page.is_fullscreen());
}

#[test]
fn a_shadow_tree_hides_the_element() {
    let mut h = page("<div id=host></div><script>const root = $('host').attachShadow({mode: 'open'}); root.innerHTML = '<p id=in>in</p>'</script>");
    ask(&mut h, "ask(root.firstChild)");
    grant(&mut h);
    assert_eq!(js(&mut h, "take() + ' ' + document.fullscreenElement.id + ' ' + root.fullscreenElement.id"), "okundefined,change:host:truetruetrue host in");
}

// ---- Frames ----

const INNER: &str = "<p id=q>q</p>";

fn framed(attributes: &str, origin: &str) -> Harness {
    let mut h = empty();
    h.page.set_fullscreen_supported(true);
    h.net.respond("GET", &format!("{origin}/f"), ScriptedResponse::html(&format!("<!DOCTYPE html>{SCRIPT}{INNER}<script>onmessage = async (e) => {{ const r = await eval(e.data); parent.postMessage(String(r), '*') }}</script>")));
    h.page.load_html(
        &format!("<!DOCTYPE html>{SCRIPT}<iframe id=f {attributes} src='{origin}/f' style='width: 200px; height: 200px; border: 3px solid'></iframe><script>var got = ''; onmessage = (e) => got = e.data</script>"),
        "http://portal.test/",
    );
    h.settle();
    h.page.take_events();
    h
}

/// Runs code in the frame, also in a frame of another origin.
fn inner(h: &mut Harness, code: &str) -> String {
    js(h, &format!("got = '?'; $('f').contentWindow.postMessage({code:?}, '*')"));
    h.settle();
    js(h, "got")
}

#[test]
fn a_frame_of_another_origin_needs_the_permission() {
    let other = "http://other.test";
    let cases = [
        ("", other, "false"),
        ("", "http://portal.test", "true"),
        ("allowfullscreen", other, "true"),
        ("allow=fullscreen", other, "true"),
        ("allow='camera; fullscreen *'", other, "true"),
        ("allow=\"fullscreen 'self'\"", other, "false"),
        ("allow='fullscreen http://other.test/x'", other, "true"),
        ("allow='fullscreen http://third.test'", other, "false"),
        // The attribute `allow` is stronger.
        ("allow=\"fullscreen 'none'\" allowfullscreen", other, "false"),
        ("allow=\"fullscreen 'none'\"", "http://portal.test", "false"),
        ("sandbox='allow-scripts'", "http://portal.test", "false"),
        ("sandbox='allow-scripts' allowfullscreen", "http://portal.test", "true"),
    ];
    for (attributes, origin, want) in cases {
        let mut h = framed(attributes, origin);
        assert_eq!(inner(&mut h, "document.fullscreenEnabled"), want, "{attributes} {origin}");
    }
}

#[test]
fn a_frame_shows_its_element_through_the_frames_around_it() {
    let mut h = framed("allowfullscreen", "http://other.test");
    h.click(50.0, 50.0);
    inner(&mut h, "ask($('q')), 0");
    // The host knows the origin that asked.
    assert_eq!(events(&mut h), ["asked http://other.test"]);
    grant(&mut h);
    assert_eq!(js(&mut h, "take() + ' ' + document.fullscreenElement.id + ' ' + ($('f').offsetWidth === innerWidth)"), "change:f:truetruetrue f true");
    assert_eq!(inner(&mut h, "take() + ' ' + document.fullscreenElement.id"), "okundefined,change:q:truetruetrue q");
    // The frame leaves: the document around it leaves too.
    inner(&mut h, "leave(), 0");
    assert_eq!(js(&mut h, "take() + ' ' + document.fullscreenElement"), "change:f:truetruetrue null");
    assert_eq!(inner(&mut h, "take()"), "left,change:q:truetruetrue");
    assert_eq!(events(&mut h), ["ended"]);
}

#[test]
fn a_frame_that_goes_away_ends_it() {
    for end in ["$('f').remove()", "$('f').src = '/nothing'"] {
        let mut h = framed("allowfullscreen", "http://other.test");
        h.click(50.0, 50.0);
        inner(&mut h, "ask($('q')), 0");
        grant(&mut h);
        js(&mut h, end);
        assert_eq!(js(&mut h, "String(document.fullscreenElement)"), "null", "{end}");
        assert_eq!(events(&mut h).last().unwrap(), "ended", "{end}");
    }
}

// ---- The attack tests ----

/// A listener that asks again in each event does not hold the page, and it gets no request to the host.
#[test]
fn a_page_cannot_ask_without_an_end() {
    let mut h = page("<div id=d></div><script>document.addEventListener('fullscreenerror', () => ask($('d')))</script>");
    js(&mut h, "for (let i = 0; i < 5000; i++) ask($('d')); ''");
    for _ in 0..20 {
        h.page.pump();
    }
    assert!(events(&mut h).is_empty());
    assert_eq!(js(&mut h, "String(document.fullscreenElement)"), "null");
}

/// The page cannot stay on the full screen against the user.
#[test]
fn a_page_cannot_come_back_without_the_user() {
    let mut h = page("<div id=d></div><script>document.addEventListener('fullscreenchange', () => { if (!document.fullscreenElement) ask($('d')) })</script>");
    ask(&mut h, "ask($('d'))");
    grant(&mut h);
    h.key("Escape");
    assert_eq!(events(&mut h), ["asked http://portal.test", "ended"]);
    assert_eq!(js(&mut h, "String(document.fullscreenElement)"), "null");
}

/// A listener that removes the nodes of the operation.
#[test]
fn a_listener_can_remove_each_node() {
    let mut h = page("<div id=w><div id=d><p id=e></p></div></div><script>document.addEventListener('fullscreenchange', () => { $('w')?.remove(); document.body.innerHTML = '' })</script>");
    ask(&mut h, "ask($('d'))");
    grant(&mut h);
    h.page.gc();
    h.settle();
    h.page.gc();
    assert_eq!(js(&mut h, "String(document.fullscreenElement)"), "null");
    assert_eq!(events(&mut h).last().unwrap(), "ended");
}

/// A frame without the permission cannot use the method of another frame of its origin, or the element of the
/// document around it.
#[test]
fn a_frame_cannot_use_another_document() {
    let mut h = framed("allow=\"fullscreen 'none'\"", "http://portal.test");
    h.click(50.0, 50.0);
    js(&mut h, "$('f').contentWindow.eval(\"ask($('q'))\")");
    js(&mut h, "Element.prototype.requestFullscreen.call($('f').contentDocument.getElementById('q')).catch((e) => log.push(e.name))");
    assert!(events(&mut h).is_empty());
    assert!(js(&mut h, "take()").starts_with("TypeError"));
}
