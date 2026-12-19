//! The performance entries about the paint and the input of a document: `paint`, `largest-contentful-paint`, `layout-shift`,
//! `event`, and `first-input`. The numbers of the layout shifts and the rules for the largest content were read from Chrome.
//! `Page::display_list` is the time of the paint. A host that does not take the list gets no entries of it.

mod common;

use common::{empty, Harness, ORIGIN};
use gloria::host::ScriptedResponse;

/// The host shows the page: it takes the list 5 ms after the page made it.
fn show(h: &mut Harness) {
    h.settle();
    h.clock.advance(5.0);
    h.page.display_list();
    for _ in 0..3 {
        h.settle();
    }
}

fn open(html: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(&format!("<!doctype html><style>body {{ margin: 0 }}</style>{html}")));
    h.page.navigate(&format!("{ORIGIN}/"));
    h
}

const LOG: &str = "<script>
  globalThis.log = [];
  const name = (n) => n === null ? 'null' : n === undefined ? '-' : n.nodeType === 3 ? '#text' : n.id || n.localName;
  const rect = (r) => [r.x, r.y, r.width, r.height].join();
  const watch = (type, show, options) => new PerformanceObserver((l) => { for (const e of l.getEntries()) log.push(show(e)); }).observe({ type, buffered: true, ...options });
  const take = () => { const t = log.join('\\n'); log = []; return t; };
</script>";

fn take(h: &mut Harness) -> String {
    h.page.eval("take()").unwrap()
}

#[test]
fn the_paint_entries_have_the_time_at_which_the_host_took_the_list() {
    let mut h = open(&format!("{LOG}<script>watch('paint', (e) => [e.name, e.startTime, e.duration, e.paintTime, e.presentationTime, e instanceof PerformancePaintTiming].join(' '))</script><div style='height: 10px; background: red' id=a></div>"));
    h.settle();
    assert_eq!(take(&mut h), "", "the host did not take the list");
    show(&mut h);
    let first = take(&mut h);
    assert!(first.starts_with("first-paint 5 0 0 5 true") && !first.contains('\n'), "{first}");
    // A text is content. The text is in the second paint.
    h.page.eval("a.textContent = 'text'").unwrap();
    show(&mut h);
    assert_eq!(take(&mut h), "first-contentful-paint 10 0 5 10 true");
    h.page.eval("a.textContent = 'more text'").unwrap();
    show(&mut h);
    assert_eq!(take(&mut h), "", "each entry comes one time");
    assert_eq!(h.page.eval("performance.getEntriesByType('paint').map((e) => e.name).join()").unwrap(), "first-paint,first-contentful-paint");
    assert_eq!(h.page.eval("JSON.stringify(performance.getEntriesByName('first-paint')[0])").unwrap(), r#"{"name":"first-paint","entryType":"paint","startTime":5,"duration":0,"paintTime":0,"presentationTime":5}"#);
}

#[test]
fn an_observer_gets_one_more_call_of_pump_and_no_loop() {
    let mut h = open(&format!("{LOG}<script>watch('paint', (e) => e.name)</script>text"));
    let mut pump = h.page.pump();
    for _ in 0..20 {
        pump = h.page.pump();
    }
    assert_eq!(pump.next_timer, None, "a host that takes no list gets no loop of calls");
    h.page.display_list();
    h.page.eval("document.body.append('more')").unwrap();
    let pump = h.page.pump();
    assert!(pump.needs_paint && pump.next_timer.is_some(), "the page wants the time of the paint");
}

#[test]
fn content_that_does_not_show_is_no_content() {
    for (html, entries) in [
        ("", ""),
        ("<p style='opacity: 0'>text</p>", ""),
        ("<p style='visibility: hidden'>text</p>", ""),
        ("<p>  </p>", ""),
        ("<hr>", "first-paint"),
        ("<div style='height: 9px; background: linear-gradient(red, blue)'></div>", "first-paint"),
        ("<p style='color: transparent'>text</p>", "first-paint,first-contentful-paint"),
        ("<svg width=10 height=10><circle r=5 /></svg>", "first-paint,first-contentful-paint"),
        ("<canvas id=c width=5 height=5></canvas>", ""),
        ("<canvas id=c width=5 height=5></canvas><script>c.getContext('2d').fillRect(0, 0, 5, 5)</script>", "first-paint,first-contentful-paint"),
        ("<input value=text>", "first-paint,first-contentful-paint"),
        ("<style>body { background: blue }</style>", "first-paint"),
    ] {
        let mut h = open(html);
        show(&mut h);
        assert_eq!(h.page.eval("performance.getEntriesByType('paint').map((e) => e.name).join()").unwrap(), entries, "{html}");
    }
}

const LARGEST: &str = "<script>watch('largest-contentful-paint', (e) => [name(e.element), e.size, e.url.replace(location.origin, ''), e.startTime === e.renderTime, e.loadTime > 0, e.id].join(' '))</script>";

/// A PNG file of one color.
fn png(width: u32, height: u32) -> ScriptedResponse {
    let mut h = empty();
    h.settle();
    let text = h.page.eval(&format!("(() => {{ const c = document.createElement('canvas'); c.width = {width}; c.height = {height}; return c.toDataURL(); }})()")).unwrap();
    let bytes = gloria::net::http::forgiving_base64_decode(text.split_once(',').unwrap().1).unwrap();
    ScriptedResponse::new(200, "image/png", &bytes)
}

#[test]
fn the_largest_content_is_a_block_of_text_or_an_image() {
    let mut h = open(&format!("{LOG}{LARGEST}<div style='font: 20px/20px x'><p id=a style='margin: 0'>hello <b>bold</b></p><p id=b style='margin: 0'>abc</p></div>"));
    show(&mut h);
    // The text has 10 characters of 10 pixels.
    assert_eq!(take(&mut h), "a 2000  true false a");
    h.page.eval("b.textContent = 'a text that is longer'").unwrap();
    show(&mut h);
    assert_eq!(take(&mut h), "", "a block counts one time");
    h.page.eval("b.insertAdjacentHTML('afterend', '<p id=c>a new text that is longer</p>')").unwrap();
    show(&mut h);
    assert_eq!(take(&mut h), "c 5000  true false c");
    // An input of the user ends the search.
    h.key("a");
    h.page.eval("c.insertAdjacentHTML('afterend', '<p id=d>a new text that is much much longer</p>')").unwrap();
    show(&mut h);
    assert_eq!(take(&mut h), "");
}

/// A new style without a new layout can show a text: a color that is not transparent, `visibility: visible`, or an
/// opacity above 0. The search runs again only for such a style, for a scroll, a new layout, or a new image
/// (`metrics::reads_change`).
#[test]
fn a_new_style_shows_a_text_that_did_not_show() {
    let mut h = open(&format!(
        "{LOG}{LARGEST}<div style='font: 20px/20px x'><p id=a style='margin: 0'>hi</p><p id=b style='margin: 0; color: transparent'>a long hidden text</p>
         <p id=c style='margin: 0; visibility: hidden'>a longer hidden text here</p><p id=d style='margin: 0; opacity: 0'>the longest hidden text of all</p>
         <p id=e style='margin: 0; position: absolute; top: 400px'>a text below the viewport, very long</p></div>"
    ));
    show(&mut h);
    assert_eq!(take(&mut h), "a 400  true false a");
    let searches = gloria::work::searches();
    h.page.eval("a.style.color = 'red'; a.style.backgroundColor = 'yellow'").unwrap();
    show(&mut h);
    assert_eq!(take(&mut h), "");
    assert_eq!(gloria::work::searches(), searches, "a new color of a text that shows changes nothing that the search reads");
    for (script, entry) in [
        ("b.style.color = 'black'", "b 3600  true false b"),
        ("c.style.visibility = 'visible'", "c 5000  true false c"),
        ("d.style.opacity = '1'", "d 6000  true false d"),
        // A scroll shows a text. The search runs after the next new style.
        ("scrollTo(0, 200); a.style.color = 'blue'", "e 7200  true false e"),
    ] {
        h.page.eval(script).unwrap();
        show(&mut h);
        assert_eq!(take(&mut h), entry, "{script}");
    }
}

#[test]
fn an_image_has_at_most_its_natural_size() {
    let mut h = open(&format!("{LOG}{LARGEST}<img id=a src=a.png width=300 height=200>"));
    h.net.respond("GET", &format!("{ORIGIN}/a.png"), png(30, 20));
    h.net.hold("GET", &format!("{ORIGIN}/a.png"));
    h.page.pump();
    h.clock.advance(3.0);
    h.net.release("GET", &format!("{ORIGIN}/a.png"));
    show(&mut h);
    assert_eq!(take(&mut h), "a 600 /a.png true true a");
    h.page.eval("a.insertAdjacentHTML('afterend', '<div id=b style=\"position: absolute; top: 0; left: 350px; width: 20px; height: 200px; background: url(b.png)\">')").unwrap();
    h.net.respond("GET", &format!("{ORIGIN}/b.png"), png(60, 40));
    show(&mut h);
    assert_eq!(take(&mut h), "b 2400 /b.png true true b");
}

#[test]
fn a_removed_element_is_null() {
    let mut h = open(&format!("{LOG}<p id=a>text</p>"));
    show(&mut h);
    h.page.eval("globalThis.got = []; new PerformanceObserver((l) => got.push(...l.getEntries())).observe({ type: 'largest-contentful-paint', buffered: true })").unwrap();
    show(&mut h);
    assert_eq!(h.page.eval("got.length + ' ' + (got[0].element === a)").unwrap(), "1 true");
    assert_eq!(h.page.eval("a.remove(); got[0].element + ' ' + got[0].id").unwrap(), "null a");
    // The page did not give the entry to the bindings when the element went away.
    let mut h = open(&format!("{LOG}<p id=a>text</p>"));
    h.settle();
    h.page.display_list();
    h.page.eval("a.remove(); 0").unwrap();
    h.settle();
    h.page.eval(&LARGEST["<script>".len()..LARGEST.len() - "</script>".len()]).unwrap();
    show(&mut h);
    let text = take(&mut h);
    assert!(text.is_empty() || text.starts_with("null "), "{text}");
}

const SHIFT: &str = "<script>watch('layout-shift', (e) => e.value.toFixed(6) + ' ' + e.hadRecentInput + ' ' + e.sources.map((s) => name(s.node) + ' ' + rect(s.previousRect) + '>' + rect(s.currentRect)).join(' ; '))</script>";

/// The viewport has 400x300 pixels: the value for one box that moves by `d` is the area of the two rectangles / 120000 * d / 400.
#[test]
fn a_layout_shift_is_the_area_and_the_distance_of_what_moved() {
    let boxed = ".b { width: 100px; height: 100px; background: red }";
    for (html, script, entry) in [
        ("<div id=g></div><div id=x class=b></div>", "g.style.height = '40px'", "0.011667 false x 0,0,100,100>0,40,100,100"),
        ("<div id=g></div><div id=x class=b></div>", "g.style.height = '2px'", ""),
        ("<div id=g></div><div id=x style='height: 100px'></div>", "g.style.height = '40px'", ""),
        ("<div id=g></div><div id=x><div class=b></div><div class=b></div></div>", "g.style.height = '40px'", "0.080000 false x 0,0,400,200>0,40,400,200"),
        ("<div id=x class=b></div>", "x.style.marginLeft = '80px'", "0.030000 false x 0,0,100,100>80,0,100,100"),
        ("<div id=x class=b></div>", "x.style.transform = 'translate(80px)'", ""),
        ("<div id=g></div><div id=x class=b style='visibility: hidden'></div>", "g.style.height = '40px'", ""),
        ("<div id=g></div><div id=x class=b style='opacity: 0'></div>", "g.style.height = '40px'", ""),
        ("<div id=x class=b></div>", "x.style.height = '200px'", ""),
        ("<div style='height: 60px; overflow: hidden'><div id=g></div><div id=x class=b></div></div>", "g.style.height = '40px'", "0.005000 false x 0,0,100,60>0,40,100,20"),
        ("<div style='height: 290px'></div><div id=g></div><div id=x class=b></div>", "g.style.height = '40px'", "0.000833 false x 0,290,100,10>0,0,0,0"),
        ("<div style='height: 200px; overflow: scroll' id=s><div class=b id=x></div><div style='height: 900px'></div></div>", "s.scrollTop = 50", ""),
        ("<div style='height: 200px; overflow: scroll' id=s><div id=g></div><div class=b id=x></div><div style='height: 900px'></div></div>", "s.scrollTop = 50; g.style.height = '50px'", ""),
        ("<div class=b id=x></div>", "document.body.innerHTML = '<div style=\"height: 40px\"></div><div class=b id=x></div>'", ""),
        ("<div id=p style='width: 200px'><div id=x class=b style='margin-left: auto'></div></div>", "p.style.width = '300px'", "0.041667 false x 100,0,100,100>200,0,100,100"),
        ("<div dir=rtl id=p style='width: 200px'><div id=x class=b></div></div>", "p.style.width = '300px'", "0.041667 false x 100,0,100,100>200,0,100,100"),
        ("<div id=g></div><div id=x class=b></div><div style='position: absolute; left: 300px; top: 0'><div id=h></div><div id=y class=b></div></div>", "g.style.height = '40px'; h.style.height = '20px'", "0.021667 false x 0,0,100,100>0,40,100,100 ; y 300,0,100,100>300,20,100,100"),
    ] {
        let mut h = open(&format!("<style>{boxed}</style>{LOG}{SHIFT}{html}"));
        show(&mut h);
        assert_eq!(take(&mut h), "", "{html}");
        h.page.eval(&format!("{script}; 0")).unwrap();
        show(&mut h);
        assert_eq!(take(&mut h), entry, "{html} {script}");
    }
}

#[test]
fn a_late_observer_compares_with_the_boxes_of_now() {
    let mut h = open(&format!("{LOG}<div id=g></div><div id=x style='width: 100px; height: 100px; background: red'></div>"));
    show(&mut h);
    h.page.eval(&SHIFT["<script>".len()..SHIFT.len() - "</script>".len()]).unwrap();
    h.page.eval("g.style.height = '40px'; 0").unwrap();
    show(&mut h);
    assert_eq!(take(&mut h), "0.011667 false x 0,0,100,100>0,40,100,100");
}

#[test]
fn a_shift_after_an_input_has_the_flag() {
    let mut h = open(&format!("{LOG}{SHIFT}<div id=g></div><div id=x style='width: 100px; height: 100px; background: red'></div>"));
    show(&mut h);
    h.key("a");
    h.page.eval("g.style.height = '40px'; 0").unwrap();
    show(&mut h);
    assert!(take(&mut h).contains(" true "));
    h.clock.advance(600.0);
    h.page.eval("g.style.height = '80px'; 0").unwrap();
    show(&mut h);
    assert!(take(&mut h).contains(" false "));
}

const EVENTS: &str = "<script>const event = (e) => [e.entryType, e.name, e.startTime, e.duration, e.processingStart - e.startTime, e.processingEnd - e.processingStart, e.cancelable, name(e.target), e.interactionId > 0].join(' ')</script>";

#[test]
fn the_events_of_the_user_have_entries() {
    let mut h = open(&format!("{LOG}{EVENTS}<script>watch('event', event, {{ durationThreshold: 16 }}); watch('first-input', event)</script><button id=a style='width: 100px; height: 50px'>a</button>"));
    show(&mut h);
    h.clock.advance(95.0);
    h.page.eval("a.onclick = () => { a.textContent = 'b'; }; 0").unwrap();
    h.down(20.0, 20.0);
    h.up(20.0, 20.0);
    h.settle();
    h.clock.advance(40.0);
    h.page.display_list();
    h.settle();
    let text = take(&mut h);
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.contains(&"first-input pointerdown 100 40 0 0 true a true"), "{text}");
    assert!(lines.contains(&"event click 100 40 0 0 true a true"), "{text}");
    assert!(lines.contains(&"event mousedown 100 40 0 0 true a false"), "{text}");
    assert_eq!(h.page.eval("[performance.eventCounts.get('click'), performance.eventCounts.size, performance.interactionCount, performance.getEntriesByType('first-input').length, performance.getEntriesByType('event').length].join()").unwrap(), "1,36,1,1,0");
    // A key is an interaction too. An event that changes nothing has a short duration and no entry.
    h.key("x");
    show(&mut h);
    assert_eq!(h.page.eval("[performance.eventCounts.get('keydown'), performance.interactionCount].join()").unwrap(), "1,2");
    // An event of a script is no event of the user.
    h.page.eval("a.click(); a.dispatchEvent(new MouseEvent('click')); 0").unwrap();
    show(&mut h);
    assert_eq!(h.page.eval("performance.eventCounts.get('click')").unwrap(), "1");
}

#[test]
fn the_buffer_has_the_slow_events() {
    let mut h = open(&format!("{LOG}{EVENTS}<button id=a style='width: 100px; height: 50px'>a</button><script>a.onclick = () => {{ a.textContent += 'b'; }}</script>"));
    show(&mut h);
    for wait in [80.0, 200.0] {
        h.click(20.0, 20.0);
        h.clock.advance(wait);
        h.page.display_list();
        h.settle();
    }
    h.page.eval("watch('event', (e) => e.name + ' ' + e.duration, { durationThreshold: 16 }); 0").unwrap();
    show(&mut h);
    let text = take(&mut h);
    assert!(text.contains("click 200") && !text.contains("80"), "{text}");
    h.page.eval("watch('event', (e) => e.name + ' ' + e.duration, { durationThreshold: 1000 }); 0").unwrap();
    show(&mut h);
    assert_eq!(take(&mut h), "");
}

#[test]
fn the_supported_types_are_the_types_with_entries() {
    let mut h = open("");
    show(&mut h);
    assert_eq!(h.page.eval("PerformanceObserver.supportedEntryTypes.join()").unwrap(), "event,first-input,largest-contentful-paint,layout-shift,mark,measure,navigation,paint,resource");
}

#[test]
fn a_frame_of_another_origin_keeps_its_entries() {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(&format!("<!doctype html>{LOG}<script>for (const t of PerformanceObserver.supportedEntryTypes) if (t !== 'resource' && t !== 'navigation') watch(t, (e) => e.entryType + ' ' + e.name + ' ' + name(e.target || e.element), {{ durationThreshold: 16 }})</script><body style='margin: 0'><iframe id=f src='http://b.test/' style='border: 0; width: 300px; height: 200px'></iframe>")));
    h.net.respond("GET", "http://b.test/", ScriptedResponse::html("<!doctype html><style>body { margin: 0 }</style><button id=secret style='width: 200px; height: 100px'>text of the frame</button><script>secret.onclick = () => { secret.style.marginTop = '50px'; document.title = performance.eventCounts.get('pointerdown'); }</script>"));
    h.page.navigate(&format!("{ORIGIN}/"));
    show(&mut h);
    show(&mut h);
    take(&mut h);
    h.click(20.0, 20.0);
    h.settle();
    h.clock.advance(200.0);
    show(&mut h);
    let text = take(&mut h);
    assert!(!text.contains("click") && !text.contains("pointerdown") && !text.contains("secret") && !text.contains("contentful"), "{text}");
    assert_eq!(h.page.eval("performance.eventCounts.get('click')").unwrap(), "0");
}

#[test]
fn a_hostile_page_changes_only_its_own_entries() {
    let mut h = open(&format!("{LOG}<button id=a style='width: 100px; height: 50px'>a</button>"));
    show(&mut h);
    h.page
        .eval("Array.prototype.push = Map.prototype.get = WeakRef.prototype.deref = Object.prototype.toJSON = () => { throw 1 };
            Object.defineProperty(a, 'isConnected', { get() { throw 1 } });
            for (const k of ['name', 'element', 'target', 'duration']) Object.defineProperty(Object.prototype, k, { get() { return 'bad'; }, set() { throw 2 }, configurable: true });
            globalThis.got = 0; new PerformanceObserver((l) => { got += l.getEntries().length; a.remove(); }).observe({ type: 'event', durationThreshold: 0 }); a.onpointerdown = () => { a.remove(); }; 0")
        .unwrap();
    h.click(20.0, 20.0);
    h.settle();
    h.clock.advance(50.0);
    show(&mut h);
    assert_ne!(h.page.eval("got").unwrap(), "0");
    // The members need an entry, and the constructors need a key.
    for code in ["new PerformancePaintTiming()", "new LayoutShift()", "new EventCounts()", "Object.getOwnPropertyDescriptor(PerformancePaintTiming.prototype, 'paintTime').get.call({})", "PerformanceEventTiming.prototype.toJSON.call(performance.getEntriesByType('paint')[0])"] {
        assert_eq!(h.page.eval(&format!("(() => {{ try {{ {code}; return 'no error'; }} catch (e) {{ return e.constructor.name; }} }})()")).unwrap(), "TypeError", "{code}");
    }
}

#[test]
fn the_entries_that_wait_have_a_limit() {
    let mut h = open(&format!("{LOG}<button id=a style='width: 100px; height: 50px'>a</button>"));
    show(&mut h);
    for _ in 0..400 {
        h.click(20.0, 20.0);
    }
    h.clock.advance(300.0);
    show(&mut h);
    h.page.eval("watch('event', (e) => e.name, { durationThreshold: 16 }); 0").unwrap();
    show(&mut h);
    assert!(take(&mut h).lines().count() <= 150);
    assert_eq!(h.page.eval("performance.eventCounts.get('click')").unwrap(), "400");
}

#[test]
fn a_tap_is_one_interaction() {
    use gloria::page::{InputEvent, TouchPhase};
    let mut h = open(&format!("{LOG}{EVENTS}<script>watch('event', event, {{ durationThreshold: 16 }}); watch('first-input', event)</script><button id=a style='width: 100px; height: 50px'>a</button><script>a.onclick = () => {{ a.textContent += 'b'; }}</script>"));
    h.page.set_touch_points(5);
    show(&mut h);
    for phase in [TouchPhase::Start, TouchPhase::End] {
        h.page.handle_event(InputEvent::Touch { id: 1, x: 12.0, y: 12.0, phase });
    }
    h.settle();
    h.clock.advance(50.0);
    show(&mut h);
    let text = take(&mut h);
    assert!(text.contains("first-input pointerdown") && text.contains("event click") && text.contains("event touchend"), "{text}");
    assert_eq!(h.page.eval("performance.interactionCount").unwrap(), "1");
}
