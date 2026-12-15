//! The `change` event of `MediaQueryList` (CSSOM View, sections 4.2 and 13.2): after `resize` and before the animation
//! frame callbacks, one time for each change of the answer. The expected lists are the ones of Chrome.

mod common;

use common::{harness, Harness, PLAIN};
use gloria::page::Viewport;

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn take(h: &mut Harness) -> String {
    h.page.pump();
    js(h, "log.splice(0, log.length).join(' ')")
}

fn width(h: &mut Harness, width: f32) {
    let v = h.page.viewport();
    h.page.set_viewport(Viewport { width, ..v });
}

fn page(script: &str) -> Harness {
    let mut h = harness(&format!("<!doctype html>{PLAIN}<script>var log = []; const say = (m) => log.push(m);{script}</script>"));
    take(&mut h);
    h
}

#[test]
fn a_new_size_of_the_viewport_gives_a_change_event() {
    let mut h = page(
        "const a = matchMedia('(min-width: 500px)'), b = matchMedia('(min-width: 600px)');
         a.onchange = function (e) { say(['on', e.constructor.name, e.type, e.matches, e.media, this === a, e.target === a, e.bubbles, e.cancelable, e.isTrusted, a.matches].join()); };
         a.addEventListener('change', () => say('listener'));
         b.addListener((e) => say('b:' + e.matches));
         onresize = () => { say('resize'); requestAnimationFrame(() => say('raf')); };",
    );
    width(&mut h, 800.0);
    assert_eq!(take(&mut h), "resize on,MediaQueryListEvent,change,true,(min-width: 500px),true,true,false,false,true,true listener b:true raf");
    assert_eq!(take(&mut h), "");
    width(&mut h, 550.0);
    assert_eq!(take(&mut h), "resize b:false raf", "the answer of `a` is the same");
    // Two changes in one frame that give the first answer again are no change.
    width(&mut h, 100.0);
    width(&mut h, 560.0);
    assert_eq!(take(&mut h), "resize resize raf raf");
    width(&mut h, 100.0);
    assert!(take(&mut h).starts_with("resize on,MediaQueryListEvent,change,false,"));
    js(&mut h, "a.onchange = null");
    width(&mut h, 900.0);
    assert_eq!(take(&mut h), "resize listener b:true raf");
}

#[test]
fn each_setting_of_the_host_that_a_query_reads_gives_the_event() {
    let mut h = page(
        "for (const q of ['(prefers-reduced-motion: reduce)', '(pointer: coarse)', '(hover: hover)', '(min-resolution: 2dppx)', '(orientation: portrait)'])
           matchMedia(q).onchange = (e) => say(e.media + e.matches);",
    );
    h.page.set_reduced_motion(true);
    assert_eq!(take(&mut h), "(prefers-reduced-motion: reduce)true");
    h.page.set_touch_points(5);
    assert_eq!(take(&mut h), "(pointer: coarse)true (hover: hover)false");
    h.page.set_viewport(Viewport { width: 400.0, height: 900.0, device_pixel_ratio: 2.0 });
    assert_eq!(take(&mut h), "(min-resolution: 2dppx)true (orientation: portrait)true");
}

#[test]
fn a_list_without_a_reference_keeps_its_listener() {
    let mut h = page("matchMedia('(min-width: 500px)').addEventListener('change', (e) => say('kept:' + e.matches)); matchMedia('(min-width: 501px)').onchange = (e) => say('handler:' + e.matches);");
    js(&mut h, "for (let i = 0; i < 300000; i++) ({ i })");
    width(&mut h, 800.0);
    assert_eq!(take(&mut h), "kept:true handler:true");
}

#[test]
fn a_list_that_a_listener_makes_gets_no_event_for_the_old_change() {
    let mut h = page(
        "const old = matchMedia('(min-width: 500px)');
         onresize = () => { matchMedia('(min-width: 500px)').onchange = (e) => say('new:' + e.matches); old.onchange = (e) => say('old:' + e.matches); };",
    );
    width(&mut h, 800.0);
    assert_eq!(take(&mut h), "old:true", "the answer of the new list did not change after the page made it");
    js(&mut h, "onresize = null");
    width(&mut h, 100.0);
    assert_eq!(take(&mut h), "old:false new:false");
}

#[test]
fn a_frame_has_the_queries_of_its_own_viewport() {
    let mut h = harness(&format!(
        "<!doctype html>{PLAIN}<script>var log = []; matchMedia('(min-width: 250px)').onchange = () => log.push('top')</script>
         <iframe id=f style='width:200px' srcdoc=\"<script>matchMedia('(min-width: 250px)').onchange = (e) => parent.log.push('frame:' + e.matches)</script>\"></iframe>"
    ));
    // The script of the frame runs before the first layout gives the frame its width.
    h.settle();
    take(&mut h);
    take(&mut h);
    js(&mut h, "f.style.width = '300px'");
    let now = gloria::host::Clock::now(&h.clock);
    // The layout of this call makes the frame larger. The event comes in the next frame, and the page asks for it.
    assert_eq!(h.page.pump().next_timer, Some(now));
    assert_eq!(take(&mut h), "frame:true");
    assert_ne!(h.page.pump().next_timer, Some(now));
}

#[test]
fn the_lists_that_a_page_drops_go_away() {
    let mut h = page("");
    let mut bytes = |h: &mut Harness, n: u32| {
        // A query in a loop, with a listener that the page removes: the usual hook of a UI library.
        js(h, &format!("for (let i = 0; i < {n}; i++) {{ const m = matchMedia('(min-width: ' + i + 'px)'), f = () => say('no'); m.addEventListener('change', f); m.removeEventListener('change', f); m.onchange = f; m.onchange = null; }}"));
        js(h, "for (let i = 0; i < 300000; i++) ({ i })");
        h.page.pump();
        h.page.heap_memory().bytes
    };
    bytes(&mut h, 1000);
    let first = bytes(&mut h, 1000);
    for _ in 0..10 {
        bytes(&mut h, 3000);
    }
    let last = bytes(&mut h, 1000);
    assert!(last < first + 2_000_000, "{first} {last}");
    width(&mut h, 900.0);
    assert_eq!(take(&mut h), "");
}

#[test]
fn the_event_has_a_constructor() {
    let mut h = page("");
    assert_eq!(
        js(&mut h, "const e = new MediaQueryListEvent('change', { media: 'x', matches: 1 }), d = new MediaQueryListEvent('q'); [e.media, e.matches, d.media === '', d.matches, String(e), e instanceof Event, (() => { try { new MediaQueryListEvent(); } catch (x) { return x.name; } })()].join()"),
        "x,true,true,false,[object MediaQueryListEvent],true,TypeError"
    );
}
