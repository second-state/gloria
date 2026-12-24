//! Tests of the Web Animations API. A `ManualClock` gives the time, so each value is exact.

mod common;

use common::*;
use gloria::host::{FixedText, FontId, FontMetrics, FontQuery, ManualClock, ScriptedNetwork, ScriptedResponse, TextHost};
use gloria::page::{Hosts, Page, Pump, Viewport};
use std::cell::Cell;
use std::rc::Rc;

const BASE: &str = "<!doctype html><style>html,body{margin:0}#a,#b{width:100px;height:20px}</style>";

fn page(html: &str) -> Harness {
    harness(&format!("{BASE}{html}"))
}

/// Moves the clock and pumps one time.
fn step(h: &mut Harness, ms: f64) -> Pump {
    h.clock.advance(ms);
    h.page.pump()
}

fn html(h: &Harness, url: &str, body: &str) {
    h.net.respond("GET", url, ScriptedResponse::new(200, "text/html", body.as_bytes()));
}

fn eval(h: &mut Harness, js: &str) -> String {
    h.page.eval(js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

/// The result of a function body, as JSON.
fn json(h: &mut Harness, body: &str) -> String {
    eval(h, &format!("JSON.stringify((() => {{ {body} }})())"))
}

fn computed(h: &mut Harness, id: &str, property: &str) -> String {
    eval(h, &format!("getComputedStyle(document.getElementById('{id}')).getPropertyValue('{property}')"))
}

fn number(h: &mut Harness, id: &str, property: &str) -> f32 {
    computed(h, id, property).trim_end_matches("px").parse().expect("a number")
}

#[track_caller]
fn near(got: f32, want: f32) {
    assert!((got - want).abs() < 0.01, "{got} is not {want}");
}

/// The number that a script gives, rounded to 0.01.
fn value(h: &mut Harness, js: &str) -> f64 {
    let text = eval(h, js);
    let n: f64 = text.parse().unwrap_or_else(|_| panic!("{js} gave {text}"));
    (n * 100.0).round() / 100.0
}

const A: &str = "const a = document.getElementById('a');";

// ---- The interfaces ----

#[test]
fn the_interfaces_exist_and_their_constructors_check_the_caller() {
    let mut h = page("<div id=a></div>");
    let out = json(
        &mut h,
        "const names = ['Animation', 'AnimationEffect', 'KeyframeEffect', 'AnimationTimeline', 'DocumentTimeline', 'AnimationPlaybackEvent', 'CSSAnimation', 'CSSTransition'];
         const fails = (f) => { try { f(); return 'no error'; } catch (e) { return e.name; } };
         return [names.map((n) => typeof window[n]).join(), fails(() => new AnimationTimeline()), fails(() => new AnimationEffect()), fails(() => new CSSAnimation()),
           fails(() => new CSSTransition()), fails(() => new Animation(5)), fails(() => new Animation(null, {})), fails(() => new KeyframeEffect()),
           fails(() => new KeyframeEffect(document, [])), String(new Animation()), String(new KeyframeEffect(null, null)), String(document.timeline),
           document.timeline === document.timeline, document.timeline instanceof DocumentTimeline, new KeyframeEffect(null, []) instanceof AnimationEffect,
           typeof Element.prototype.animate, typeof Element.prototype.getAnimations, typeof document.getAnimations,
           fails(() => Element.prototype.animate.call({}, [])), fails(() => Object.getOwnPropertyDescriptor(Animation.prototype, 'playState').get.call({}))];",
    );
    assert_eq!(
        out,
        r#"["function,function,function,function,function,function,function,function","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","[object Animation]","[object KeyframeEffect]","[object DocumentTimeline]",true,true,true,"function","function","function","TypeError","TypeError"]"#
    );
}

#[test]
fn a_new_animation_is_idle_and_has_the_values_of_its_constructor() {
    let mut h = page("<div id=a></div>");
    let out = json(
        &mut h,
        "const e = new KeyframeEffect(null, null); const x = new Animation(e);
         const y = new Animation(null, null);
         x.id = 7;
         return [x.id, x.effect === e, x.timeline === document.timeline, x.startTime, x.currentTime, x.playbackRate, x.playState, x.replaceState, x.pending,
           x.ready instanceof Promise, x.finished instanceof Promise, x.onfinish, x.oncancel, x.onremove, y.timeline, y.effect, y.playState];",
    );
    assert_eq!(out, r#"["7",true,true,null,null,1,"idle","active",false,true,true,null,null,null,null,null,"idle"]"#);
}

#[test]
fn animate_plays_an_animation_that_follows_the_clock() {
    let mut h = page("<div id=a></div>");
    eval(&mut h, &format!("{A} window.x = a.animate([{{ opacity: 0 }}, {{ opacity: 1 }}], 1000); window.log = []; x.ready.then(() => log.push('ready ' + x.startTime)); x.finished.then(() => log.push('finished ' + x.currentTime)); x.onfinish = (e) => log.push('finish ' + e.currentTime + ' ' + (e instanceof AnimationPlaybackEvent))"));
    assert_eq!(json(&mut h, "return [x.playState, x.pending, x.currentTime, x.startTime, x.effect.target.id, x.id]"), r#"["running",true,0,null,"a",""]"#);
    let pump = h.page.pump();
    assert!(pump.next_timer.is_some(), "the page asks for the next frame");
    near(number(&mut h, "a", "opacity"), 0.0);
    assert_eq!(json(&mut h, "return [x.pending, x.currentTime, typeof x.startTime, log]"), r#"[false,0,"number",["ready 0"]]"#);
    step(&mut h, 250.0);
    near(number(&mut h, "a", "opacity"), 0.25);
    assert_eq!(value(&mut h, "x.currentTime"), 250.0);
    step(&mut h, 500.0);
    near(number(&mut h, "a", "opacity"), 0.75);
    let pump = step(&mut h, 300.0);
    assert_eq!(pump.next_timer, None, "no frame after the end");
    // The effect has no fill: the element has its own value again.
    near(number(&mut h, "a", "opacity"), 1.0);
    assert_eq!(json(&mut h, "return [x.playState, x.currentTime, log]"), r#"["finished",1000,["ready 0","finished 1000","finish 1000 true"]]"#);
    assert_eq!(eval(&mut h, "document.getElementById('a').getAnimations().length"), "0");
}

#[test]
fn the_timeline_of_the_document_follows_the_clock() {
    let mut h = page("<div id=a></div>");
    let start = value(&mut h, "document.timeline.currentTime");
    step(&mut h, 120.0);
    let now = value(&mut h, "document.timeline.currentTime");
    assert!((now - start - 120.0).abs() < 0.3, "{start} {now}");
    let performance = value(&mut h, "performance.now()");
    assert!((now - performance).abs() < 0.3, "the timeline has the time of performance.now: {now} {performance}");
    assert_eq!(value(&mut h, "new DocumentTimeline({ originTime: 100 }).currentTime - document.timeline.currentTime"), -100.0);
    // The document of a parser has a timeline without a time.
    assert_eq!(eval(&mut h, "new DOMParser().parseFromString('<p>', 'text/html').timeline.currentTime"), "null");
    assert_eq!(eval(&mut h, "(() => { try { new DocumentTimeline({ originTime: Infinity }); } catch (e) { return e.name; } })()"), "TypeError");
}

// ---- The timing model ----

#[test]
fn the_timing_of_an_effect_has_its_defaults_and_its_checks() {
    let mut h = page("<div id=a></div>");
    let out = json(
        &mut h,
        &format!(
            "{A} const fails = (o) => {{ try {{ new KeyframeEffect(a, [], o); return 'no error'; }} catch (e) {{ return e.name; }} }};
         const e = new KeyframeEffect(a, [], {{ duration: 200, delay: 50, endDelay: 10, iterations: 3, iterationStart: 0.5, direction: 'alternate', fill: 'both', easing: 'ease-in' }});
         return [new KeyframeEffect(a, []).getTiming(), e.getTiming(), new KeyframeEffect(a, [], 300).getTiming().duration,
           fails({{ duration: -1 }}), fails({{ duration: 'soon' }}), fails({{ iterations: -1 }}), fails({{ iterations: NaN }}), fails({{ iterationStart: -1 }}),
           fails({{ easing: 'wobble' }}), fails({{ fill: 'up' }}), fails({{ direction: 'left' }}), fails({{ delay: Infinity }}), fails(-5), fails({{ iterations: Infinity }}),
           fails({{ pseudoElement: 'before' }}), fails({{ pseudoElement: '::before' }}), fails({{ composite: 'mix' }})];"
        ),
    );
    assert_eq!(
        out,
        r#"[{"delay":0,"direction":"normal","duration":"auto","easing":"linear","endDelay":0,"fill":"auto","iterationStart":0,"iterations":1},{"delay":50,"direction":"alternate","duration":200,"easing":"ease-in","endDelay":10,"fill":"both","iterationStart":0.5,"iterations":3},300,"TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","no error","SyntaxError","no error","TypeError"]"#
    );
}

#[test]
fn the_computed_timing_follows_the_current_time() {
    let mut h = page("<div id=a></div>");
    eval(&mut h, &format!("{A} window.x = new Animation(new KeyframeEffect(a, {{ opacity: [0, 1] }}, {{ duration: 100, delay: 50, endDelay: 20, iterations: 2, direction: 'alternate', fill: 'both' }}));
        window.at = (t) => {{ x.currentTime = t; const c = x.effect.getComputedTiming(); return [c.localTime, c.progress, c.currentIteration].join(' '); }}"));
    let out = json(&mut h, "const c = x.effect.getComputedTiming(); return [c.endTime, c.activeDuration, c.localTime, c.progress, c.currentIteration, c.fill, c.duration]");
    assert_eq!(out, r#"[270,200,null,null,null,"both",100]"#);
    assert_eq!(json(&mut h, "return [at(0), at(50), at(75), at(150), at(175), at(250), at(400)]"), r#"["0 0 0","50 0 0","75 0.25 0","150 1 1","175 0.75 1","250 0 1","400 0 1"]"#);
    // Without a fill the effect has no progress outside of its active interval.
    let out = json(&mut h, "x.effect.updateTiming({ fill: 'none' }); return [at(0), at(75), at(260), x.effect.getComputedTiming().fill, x.effect.getTiming().fill]");
    assert_eq!(out, r#"["0  ","75 0.25 0","260  ","none","none"]"#);
    // The iteration start, and the default duration.
    let out = json(
        &mut h,
        "const e = new KeyframeEffect(null, null, { iterationStart: 0.25, duration: 100, fill: 'both' }); const y = new Animation(e); y.currentTime = 50;
         const c = e.getComputedTiming(); const d = new KeyframeEffect(null, null).getComputedTiming();
         return [c.progress, c.currentIteration, d.duration, d.endTime, d.fill, d.progress];",
    );
    assert_eq!(out, r#"[0.75,0,0,0,"none",null]"#);
}

#[test]
fn play_pause_seek_and_reverse_change_the_playback() {
    let mut h = page("<div id=a></div>");
    eval(&mut h, &format!("{A} window.x = a.animate({{ width: ['100px', '300px'] }}, {{ duration: 1000, fill: 'both' }})"));
    h.page.pump();
    step(&mut h, 200.0);
    assert_eq!(h.rect("a").width, 140.0);
    // A pause waits for the next frame, and the time stays.
    assert_eq!(json(&mut h, "x.pause(); return [x.playState, x.pending]"), r#"["paused",true]"#);
    h.page.pump();
    assert_eq!(json(&mut h, "return [x.playState, x.pending, x.startTime, x.currentTime]"), r#"["paused",false,null,200]"#);
    let pump = step(&mut h, 500.0);
    assert_eq!(pump.next_timer, None, "a paused animation asks for no frame");
    assert_eq!(h.rect("a").width, 140.0);
    // A seek shows at the next frame.
    eval(&mut h, "x.currentTime = 500");
    h.page.pump();
    assert_eq!(h.rect("a").width, 200.0);
    eval(&mut h, "x.play()");
    h.page.pump();
    step(&mut h, 100.0);
    assert_eq!(h.rect("a").width, 220.0);
    // The animation goes back with two times the speed.
    eval(&mut h, "x.reverse(); x.updatePlaybackRate(-2)");
    h.page.pump();
    assert_eq!(json(&mut h, "return [x.playbackRate, x.playState]"), r#"[-2,"running"]"#);
    step(&mut h, 100.0);
    assert_eq!(h.rect("a").width, 180.0);
    let pump = step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 100.0);
    assert_eq!(pump.next_timer, None);
    assert_eq!(json(&mut h, "return [x.playState, x.currentTime]"), r#"["finished",0]"#);
    // `play` starts a finished animation again from its start: here the start is the end of the effect.
    eval(&mut h, "x.play()");
    h.page.pump();
    assert_eq!(json(&mut h, "return [x.playState, x.currentTime]"), r#"["running",1000]"#);
    assert_eq!(h.rect("a").width, 300.0);
    // The setter of the playback rate keeps the current time.
    eval(&mut h, "x.playbackRate = 1; x.currentTime = 250");
    h.page.pump();
    step(&mut h, 250.0);
    assert_eq!(h.rect("a").width, 200.0);
    eval(&mut h, "x.startTime = document.timeline.currentTime - 750");
    h.page.pump();
    assert_eq!(h.rect("a").width, 250.0);
}

#[test]
fn finish_and_cancel_end_an_animation() {
    let mut h = page("<div id=a></div>");
    eval(
        &mut h,
        &format!(
            "{A} window.log = []; window.x = a.animate({{ width: ['100px', '300px'] }}, {{ duration: 1000, fill: 'forwards' }});
             x.onfinish = () => log.push('finish'); x.oncancel = (e) => log.push('cancel ' + e.currentTime + ' ' + typeof e.timelineTime);
             window.watch = () => {{ x.ready.then(() => log.push('ready'), (e) => log.push('ready ' + e.name)); x.finished.then(() => log.push('finished'), (e) => log.push('finished ' + e.name)); }}; watch();"
        ),
    );
    // `finish` resolves the two promises in the call; the event waits for the frame.
    assert_eq!(json(&mut h, "x.finish(); return [x.playState, x.pending, x.currentTime, typeof x.startTime]"), r#"["finished",false,1000,"number"]"#);
    assert_eq!(json(&mut h, "return log"), r#"["ready","finished"]"#);
    h.page.pump();
    assert_eq!(h.rect("a").width, 300.0);
    assert_eq!(json(&mut h, "return log.splice(0)"), r#"["ready","finished","finish"]"#);
    // `cancel` removes the effect, rejects the promise of a new play, and fires `cancel`.
    eval(&mut h, "x.play(); watch(); x.cancel()");
    assert_eq!(json(&mut h, "return [x.playState, x.currentTime, x.startTime, x.pending]"), r#"["idle",null,null,false]"#);
    h.page.pump();
    assert_eq!(h.rect("a").width, 100.0);
    assert_eq!(json(&mut h, "return log.splice(0)"), r#"["ready AbortError","finished AbortError","cancel null number"]"#);
    // A cancel of an idle animation does nothing.
    eval(&mut h, "x.cancel()");
    h.page.pump();
    assert_eq!(json(&mut h, "return log"), "[]");
    // The states that do not allow an operation.
    let out = json(
        &mut h,
        "const fails = (f) => { try { f(); return 'no error'; } catch (e) { return e.name; } };
         const forever = a.animate([], { duration: 100, iterations: Infinity }); const still = a.animate([], 100); still.playbackRate = 0;
         const back = new Animation(new KeyframeEffect(a, [], { duration: 100, iterations: Infinity })); back.playbackRate = -1;
         const none = new Animation(new KeyframeEffect(a, [], 100), null); const seeked = a.animate([], 100);
         const out = [fails(() => forever.finish()), fails(() => still.finish()), fails(() => back.play()), fails(() => back.pause()), fails(() => none.reverse()),
           fails(() => { seeked.currentTime = null; }), fails(() => { none.currentTime = null; }), fails(() => x.updatePlaybackRate()), fails(() => { x.playbackRate = NaN; })];
         for (const y of [forever, still, back, none, seeked]) y.cancel();
         return out;",
    );
    assert_eq!(out, r#"["InvalidStateError","InvalidStateError","InvalidStateError","InvalidStateError","InvalidStateError","TypeError","no error","TypeError","TypeError"]"#);
}

#[test]
fn a_finish_that_a_script_takes_back_fires_no_event() {
    let mut h = page("<div id=a></div>");
    eval(&mut h, &format!("{A} window.log = []; window.x = a.animate([], 1000); x.onfinish = () => log.push('finish'); x.finish(); x.currentTime = 10;"));
    assert_eq!(json(&mut h, "return [x.playState]"), r#"["running"]"#);
    h.page.pump();
    assert_eq!(json(&mut h, "return log"), "[]");
    // The promise of the finish is a new promise after the seek.
    eval(&mut h, "x.finished.then(() => log.push('finished'))");
    step(&mut h, 1000.0);
    assert_eq!(json(&mut h, "return log"), r#"["finished","finish"]"#);
}

#[test]
fn an_animation_without_a_timeline_or_without_an_effect() {
    let mut h = page("<div id=a></div>");
    // Without a timeline the play task waits.
    eval(&mut h, &format!("{A} window.x = new Animation(new KeyframeEffect(a, {{ width: ['100px', '300px'] }}, {{ duration: 1000, fill: 'both' }}), null); x.play();"));
    h.page.pump();
    step(&mut h, 100.0);
    assert_eq!(json(&mut h, "return [x.pending, x.playState, x.currentTime, x.timeline]"), r#"[true,"running",0,null]"#);
    assert_eq!(h.rect("a").width, 100.0);
    eval(&mut h, "x.timeline = document.timeline");
    h.page.pump();
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 200.0);
    // A timeline with another origin time has another time. The animation keeps its start time.
    eval(&mut h, "x.timeline = new DocumentTimeline({ originTime: document.timeline.currentTime })");
    assert_eq!(value(&mut h, "x.currentTime"), -100.0);
    // An animation without an effect is at its end at once.
    eval(&mut h, "window.y = new Animation(); y.play()");
    h.page.pump();
    assert_eq!(json(&mut h, "return [y.playState, y.currentTime]"), r#"["finished",0]"#);
    // The effect can go from one animation to another.
    let out = json(&mut h, "const e = x.effect; y.effect = e; return [x.effect, y.effect === e, e.getTiming().duration, e.getKeyframes().length, y.playState]");
    assert_eq!(out, r#"[null,true,1000,2,"running"]"#);
}

// ---- Keyframes ----

#[test]
fn the_two_forms_of_keyframes_give_the_same_keyframes() {
    let mut h = page("<div id=a></div>");
    let out = json(
        &mut h,
        &format!(
            "{A} const list = new KeyframeEffect(a, [{{ opacity: 0, marginLeft: '10px' }}, {{ opacity: 0.5, easing: 'ease-in', composite: 'add' }}, {{ opacity: 1, marginLeft: '30px', offset: 1 }}], 100);
             const object = new KeyframeEffect(a, {{ opacity: [0, 0.5, 1], marginLeft: ['10px', '30px'], easing: ['linear', 'ease-in'], composite: ['auto', 'add', 'auto'] }}, 100);
             return [list.getKeyframes(), object.getKeyframes()];"
        ),
    );
    let frames = r#"{"offset":null,"computedOffset":0,"easing":"linear","composite":"auto","marginLeft":"10px","opacity":"0"},{"offset":null,"computedOffset":0.5,"easing":"ease-in","composite":"add","opacity":"0.5"}"#;
    assert_eq!(
        out,
        format!(
            r#"[[{frames},{{"offset":1,"computedOffset":1,"easing":"linear","composite":"auto","marginLeft":"30px","opacity":"1"}}],[{frames},{{"offset":null,"computedOffset":1,"easing":"linear","composite":"auto","marginLeft":"30px","opacity":"1"}}]]"#
        )
    );
}

#[test]
fn keyframes_have_offsets_names_and_checks() {
    let mut h = page("<div id=a></div>");
    let out = json(
        &mut h,
        &format!(
            "{A} const offsets = (k) => new KeyframeEffect(a, k, 100).getKeyframes().map((f) => f.computedOffset).join(' ');
             const fails = (k) => {{ try {{ new KeyframeEffect(a, k, 100); return 'no error'; }} catch (e) {{ return e.name; }} }};
             const names = Object.keys(new KeyframeEffect(a, [{{ cssFloat: 'left', cssOffset: '1px', backgroundColor: 'red', '--x': '1', offset: 0.5, float: 'right', 'margin-left': '1px', nothing: 1, margin: '1px 2px' }}], 100).getKeyframes()[0]);
             return [offsets([{{}}, {{}}, {{}}, {{}}, {{}}]), offsets([{{}}, {{ offset: 0.1 }}, {{}}, {{}}, {{ offset: 0.7 }}, {{}}]), offsets([{{}}]), offsets({{ opacity: 1 }}), offsets({{ opacity: [0, 1, 0], offset: [0, 0.2] }}),
               offsets(null), offsets([null, undefined]), offsets(new Set([{{ opacity: 0 }}, {{ opacity: 1 }}])), names.join(),
               fails([{{ offset: 2 }}]), fails([{{ offset: 0.5 }}, {{ offset: 0.2 }}]), fails([{{ easing: 'bad' }}]), fails({{ easing: ['linear', 'bad'], opacity: 1 }}), fails([5]), fails(5),
               fails([{{ composite: 'bad' }}]), fails([{{ offset: 'x' }}]), fails({{ offset: [0.5, 0.2], opacity: [0, 1] }}), fails([{{ opacity: 'nothing valid' }}])];"
        ),
    );
    assert_eq!(
        out,
        r#"["0 0.25 0.5 0.75 1","0 0.1 0.3 0.5 0.7 1","1","1","0 0.2 1","","0 1","0 1","offset,computedOffset,easing,composite,--x,backgroundColor,cssFloat,cssOffset,margin","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","no error"]"#
    );
}

#[test]
fn a_keyframe_has_its_own_timing_function_and_the_effect_has_one_too() {
    let mut h = page("<div id=a></div>");
    eval(&mut h, &format!("{A} window.x = a.animate([{{ width: '100px', easing: 'steps(2, start)' }}, {{ width: '200px', offset: 0.5 }}, {{ width: '400px' }}], {{ duration: 1000 }}); x.pause();"));
    h.page.pump();
    let at = |h: &mut Harness, t: f64| {
        eval(h, &format!("x.currentTime = {t}"));
        h.page.pump();
        h.rect("a").width
    };
    assert_eq!(at(&mut h, 100.0), 150.0);
    assert_eq!(at(&mut h, 300.0), 200.0);
    assert_eq!(at(&mut h, 750.0), 300.0);
    // The timing function of the effect changes the progress of the full iteration.
    eval(&mut h, "x.effect.updateTiming({ easing: 'steps(2, end)' })");
    // `steps(2, start)` of the first keyframe gives one half at the start of its interval.
    assert_eq!(at(&mut h, 250.0), 150.0);
    assert_eq!(at(&mut h, 750.0), 200.0);
    // A missing keyframe at an end is the value of the element.
    eval(&mut h, "x.effect.updateTiming({ easing: 'linear' }); x.effect.setKeyframes({ width: '300px' })");
    assert_eq!(at(&mut h, 500.0), 200.0);
    eval(&mut h, "x.effect.setKeyframes([{ width: '300px', offset: 0.5 }])");
    assert_eq!(at(&mut h, 250.0), 200.0);
    assert_eq!(at(&mut h, 750.0), 200.0);
    // The values of a keyframe are relative to the element: `em`, `inherit`, and `var()`.
    eval(&mut h, "a.style.fontSize = '10px'; a.style.setProperty('--w', '50px'); x.effect.setKeyframes([{ width: '5em' }, { width: 'var(--w)' }]); x.effect.updateTiming({ fill: 'both' })");
    assert_eq!(at(&mut h, 0.0), 50.0);
    eval(&mut h, "a.style.fontSize = '30px'");
    h.page.pump();
    assert_eq!(h.rect("a").width, 150.0);
    assert_eq!(at(&mut h, 1000.0), 50.0);
}

#[test]
fn the_composite_operations_add_to_the_underlying_value() {
    let mut h = page("<div id=a style='margin-left:10px;transform:translate(5px)'></div>");
    eval(&mut h, &format!("{A} window.x = a.animate({{ marginLeft: ['20px', '40px'] }}, {{ duration: 1000, composite: 'add', fill: 'both' }}); x.pause(); x.currentTime = 500;"));
    h.page.pump();
    assert_eq!(h.rect("a").x, 40.0);
    assert_eq!(eval(&mut h, "x.effect.composite"), "add");
    eval(&mut h, "x.effect.composite = 'replace'");
    h.page.pump();
    assert_eq!(h.rect("a").x, 30.0);
    eval(&mut h, "x.effect.composite = 'accumulate'");
    h.page.pump();
    assert_eq!(h.rect("a").x, 40.0);
    // A keyframe can have its own operation, and a later animation adds to an earlier one.
    eval(&mut h, "x.effect.composite = 'replace'; x.effect.setKeyframes([{ marginLeft: '20px', composite: 'add' }, { marginLeft: '40px' }]); x.currentTime = 0;
        window.y = a.animate({ marginLeft: ['5px', '5px'] }, { duration: 1000, composite: 'add', fill: 'both' }); y.pause();");
    h.page.pump();
    assert_eq!(h.rect("a").x, 35.0);
    // `add` puts the list of a transform after the list of the element; `accumulate` adds the two translations.
    eval(&mut h, "x.cancel(); y.cancel(); window.z = a.animate({ transform: ['translate(10px)', 'translate(10px)'] }, { duration: 1000, composite: 'add', fill: 'both' }); z.pause();");
    h.page.pump();
    assert_eq!(computed(&mut h, "a", "transform"), "matrix(1, 0, 0, 1, 15, 0)");
    eval(&mut h, "z.effect.composite = 'accumulate'");
    h.page.pump();
    assert_eq!(computed(&mut h, "a", "transform"), "matrix(1, 0, 0, 1, 15, 0)");
    assert_eq!(eval(&mut h, "z.effect.composite = 'nothing'; z.effect.composite"), "accumulate");
}

#[test]
fn the_parts_of_an_effect_can_change() {
    let mut h = page("<div id=a></div><div id=b></div>");
    eval(&mut h, &format!("{A} window.b = document.getElementById('b'); window.x = a.animate({{ width: ['200px', '200px'] }}, {{ duration: 1000, fill: 'both' }});"));
    h.page.pump();
    assert_eq!((h.rect("a").width, h.rect("b").width), (200.0, 100.0));
    assert_eq!(json(&mut h, "return [a.getAnimations().length, b.getAnimations().length]"), "[1,0]");
    eval(&mut h, "x.effect.target = b");
    h.page.pump();
    assert_eq!((h.rect("a").width, h.rect("b").width), (100.0, 200.0));
    assert_eq!(json(&mut h, "return [a.getAnimations().length, b.getAnimations().length, x.effect.target.id]"), r#"[0,1,"b"]"#);
    // An effect for a pseudo-element has its timing, and it shows nothing.
    eval(&mut h, "x.effect.pseudoElement = ':before'");
    h.page.pump();
    assert_eq!(h.rect("b").width, 100.0);
    assert_eq!(json(&mut h, "return [x.effect.pseudoElement, x.playState]"), r#"["::before","running"]"#);
    eval(&mut h, "x.effect.pseudoElement = null; x.effect.target = null");
    h.page.pump();
    assert_eq!(json(&mut h, "return [x.effect.target, x.playState, b.getAnimations().length]"), r#"[null,"running",0]"#);
    // A copy of an effect has the same parts, and it has no animation.
    let out = json(&mut h, "x.effect.target = a; const copy = new KeyframeEffect(x.effect); x.effect.updateTiming({ duration: 5 });
        return [copy.target.id, copy.getTiming().duration, copy.getKeyframes().length, copy.getComputedTiming().localTime, x.effect.getTiming().duration]");
    assert_eq!(out, r#"["a",1000,2,null,5]"#);
    // The effect of an animation can be another effect, or no effect.
    eval(&mut h, "window.old = x.effect; x.effect = new KeyframeEffect(b, { width: ['300px', '300px'] }, { duration: 1000, fill: 'both' })");
    h.page.pump();
    assert_eq!((h.rect("a").width, h.rect("b").width), (100.0, 300.0));
    eval(&mut h, "x.effect = null");
    h.page.pump();
    assert_eq!(h.rect("b").width, 100.0);
    assert_eq!(json(&mut h, "return [x.effect, x.playState, old.getTiming().duration, old.getKeyframes()[0].width]"), r#"[null,"finished",5,"200px"]"#);
}

// ---- The effect stack and the cascade ----

#[test]
fn the_effects_apply_in_the_composite_order() {
    let mut h = page(
        "<style>@keyframes k { from { width: 150px; height: 50px } to { width: 150px; height: 50px } }
        #a{transition:width 10s linear, height 10s linear, margin-left 10s linear}#a.on{width:300px;height:300px;margin-left:100px;animation:k 10s}</style><div id=a></div>",
    );
    eval(&mut h, &format!("{A} a.className = 'on'"));
    h.page.pump();
    step(&mut h, 5000.0);
    // The animation of CSS changes the width and the height: they have no transition, as in Chrome.
    let r = h.rect("a");
    assert_eq!((r.x, r.width, r.height), (50.0, 150.0, 50.0));
    // An animation of a script wins over the animation of CSS, and a later one wins over an earlier one.
    eval(&mut h, "window.x = a.animate({ width: ['120px', '120px'], marginLeft: ['7px', '7px'] }, 10000); window.y = a.animate({ width: ['110px', '110px'] }, 10000);");
    h.page.pump();
    let r = h.rect("a");
    assert_eq!((r.x, r.width, r.height), (7.0, 110.0, 50.0));
    let out = json(&mut h, "return a.getAnimations().map((n) => n.constructor.name + ' ' + (n.transitionProperty || n.animationName || (n === x ? 'x' : 'y')))");
    assert_eq!(out, r#"["CSSTransition margin-left","CSSAnimation k","Animation x","Animation y"]"#);
    eval(&mut h, "y.cancel()");
    h.page.pump();
    assert_eq!(h.rect("a").width, 120.0);
    // An important declaration wins over each animation, and it goes away with its declaration.
    eval(&mut h, "a.style.setProperty('width', '33px', 'important')");
    h.page.pump();
    assert_eq!(h.rect("a").width, 33.0);
    h.page.check_incremental().unwrap();
    eval(&mut h, "a.style.width = ''");
    h.page.pump();
    assert_eq!(h.rect("a").width, 120.0);
    // The base value of a transition is the value without the effects.
    eval(&mut h, "x.cancel()");
    h.page.pump();
    assert_eq!(h.rect("a").width, 150.0);
}

#[test]
fn get_animations_gives_the_relevant_animations_in_order() {
    let mut h = page(
        "<style>@keyframes k { to { opacity: 0 } } @keyframes m { to { color: red } } .run{animation:m 1s, k 1s}</style>
        <div id=a><span id=s class=run></span></div><div id=b class=run></div>",
    );
    eval(&mut h, &format!("{A} window.s = document.getElementById('s'); window.b = document.getElementById('b'); window.x = b.animate([], 1000); window.y = s.animate([], {{ duration: 1000, id: 'why' }}); window.idle = new Animation(new KeyframeEffect(a, [], 1000));
        window.names = (list) => list.map((n) => (n.animationName || n.id || 'x') + '@' + n.effect.target.id).join(' ')"));
    assert_eq!(eval(&mut h, "names(document.getAnimations())"), "m@s k@s m@b k@b x@b why@s");
    assert_eq!(eval(&mut h, "names(a.getAnimations())"), "");
    assert_eq!(eval(&mut h, "names(a.getAnimations({ subtree: true }))"), "m@s k@s why@s");
    assert_eq!(eval(&mut h, "names(s.getAnimations())"), "m@s k@s why@s");
    assert_eq!(eval(&mut h, "document.getAnimations()[0] === s.getAnimations()[0]"), "true");
    // An animation of an element that is not in the document is not in the list of the document.
    eval(&mut h, "window.out = document.createElement('p'); window.z = out.animate([], 1000)");
    assert_eq!(json(&mut h, "return [document.getAnimations().includes(z), out.getAnimations()[0] === z, new DOMParser().parseFromString('<p>', 'text/html').getAnimations().length]"), "[false,true,0]");
    h.page.pump();
    step(&mut h, 2000.0);
    assert_eq!(eval(&mut h, "names(document.getAnimations())"), "");
    assert_eq!(eval(&mut h, "z.playState"), "finished");
}

#[test]
fn a_finished_animation_that_later_animations_cover_is_removed() {
    let mut h = page("<div id=a></div>");
    eval(
        &mut h,
        &format!(
            "{A} window.log = []; const make = (w, name) => {{ const n = a.animate({{ width: [w, w] }}, {{ duration: 100, fill: 'forwards', id: name }}); n.onremove = (e) => log.push('remove ' + name + ' ' + e.currentTime); n.onfinish = () => log.push('finish ' + name); return n; }};
             window.x = make('200px', 'x'); window.y = make('250px', 'y'); window.keep = make('220px', 'keep'); keep.persist(); window.z = make('300px', 'z');
             window.other = a.animate({{ height: ['50px', '50px'] }}, {{ duration: 100, fill: 'forwards' }});"
        ),
    );
    h.page.pump();
    assert_eq!(json(&mut h, "return [x.replaceState, keep.replaceState]"), r#"["active","persisted"]"#);
    step(&mut h, 200.0);
    assert_eq!(json(&mut h, "return [x.replaceState, y.replaceState, keep.replaceState, z.replaceState, other.replaceState]"), r#"["removed","removed","persisted","active","active"]"#);
    assert_eq!(json(&mut h, "return log"), r#"["finish x","finish y","finish keep","finish z","remove x 100","remove y 100"]"#);
    assert_eq!(json(&mut h, "return a.getAnimations().map((n) => n.id)"), r#"["keep","z",""]"#);
    assert_eq!((h.rect("a").width, h.rect("a").height), (300.0, 50.0));
    // `commitStyles` writes the value of a removed animation, and of an animation that still has its effect.
    eval(&mut h, "y.commitStyles()");
    assert_eq!(eval(&mut h, "a.style.width"), "250px");
    eval(&mut h, "z.commitStyles(); z.cancel(); keep.cancel(); other.commitStyles(); other.cancel()");
    h.page.pump();
    assert_eq!(eval(&mut h, "a.getAttribute('style')"), "width: 300px; height: 50px;");
    assert_eq!((h.rect("a").width, h.rect("a").height), (300.0, 50.0));
    // `persist` gives a removed animation its effect back.
    eval(&mut h, "a.removeAttribute('style'); x.persist()");
    h.page.pump();
    assert_eq!(json(&mut h, "return [x.replaceState, a.getAnimations().length]"), r#"["persisted",1]"#);
    assert_eq!(h.rect("a").width, 200.0);
    // An element without a box commits nothing.
    assert_eq!(eval(&mut h, "a.style.display = 'none'; (() => { try { x.commitStyles(); return 'no error'; } catch (e) { return e.name; } })()"), "InvalidStateError");
}

// ---- The animations of CSS ----

#[test]
fn an_animation_of_css_is_a_css_animation_object() {
    let mut h = page("<style>@keyframes grow { from { width: 100px } to { width: 300px } } #a.on{animation:grow 1s linear 2 alternate both}</style><div id=a></div>");
    eval(&mut h, &format!("{A} a.className = 'on'"));
    let out = json(&mut h, "const n = a.getAnimations()[0]; window.n = n; return [n instanceof CSSAnimation, n instanceof Animation, n.animationName, n.playState, n.effect instanceof KeyframeEffect, n.effect.target.id, n.effect.getTiming(), n.effect.getKeyframes(), n.effect === n.effect, String(n)]");
    assert_eq!(
        out,
        r#"[true,true,"grow","running",true,"a",{"delay":0,"direction":"alternate","duration":1000,"easing":"linear","endDelay":0,"fill":"both","iterationStart":0,"iterations":2},[{"offset":0,"computedOffset":0,"easing":"linear","composite":"auto","width":"100px"},{"offset":1,"computedOffset":1,"easing":"linear","composite":"auto","width":"300px"}],true,"[object CSSAnimation]"]"#
    );
    step(&mut h, 250.0);
    assert_eq!(h.rect("a").width, 150.0);
    assert_eq!(value(&mut h, "n.currentTime"), 250.0);
    // A script pauses the animation, and it sets its time.
    eval(&mut h, "n.pause(); n.currentTime = 500");
    h.page.pump();
    step(&mut h, 300.0);
    assert_eq!(h.rect("a").width, 200.0);
    // A change of the timing by a script stays when the style changes the same property.
    eval(&mut h, "n.effect.updateTiming({ duration: 2000 }); a.style.animationDuration = '4s'; a.style.animationDelay = '100ms'");
    h.page.pump();
    assert_eq!(json(&mut h, "return [n.effect.getTiming().duration, n.effect.getTiming().delay, a.getAnimations()[0] === n]"), "[2000,100,true]");
    // New keyframes of a script stay too.
    eval(&mut h, "n.effect.setKeyframes({ width: ['400px', '400px'] })");
    h.page.pump();
    assert_eq!(h.rect("a").width, 400.0);
    // The animation ends when the element does not name it. The object stays, and a script can play it.
    eval(&mut h, "window.log = []; n.oncancel = () => log.push('cancel'); a.addEventListener('animationcancel', () => log.push('animationcancel')); a.className = ''");
    h.page.pump();
    h.page.pump();
    assert_eq!(json(&mut h, "return [n.playState, a.getAnimations().length, log]"), r#"["idle",0,["animationcancel","cancel"]]"#);
    assert_eq!(h.rect("a").width, 100.0);
    eval(&mut h, "n.play()");
    h.page.pump();
    assert_eq!(h.rect("a").width, 400.0);
    assert_eq!(json(&mut h, "return [n.playState, a.getAnimations()[0] === n]"), r#"["running",true]"#);
}

#[test]
fn the_keyframes_of_a_script_do_not_use_the_timing_function_of_the_style() {
    let mut h = page("<style>@keyframes grow { to { width: 300px } } #a{animation:grow 1s steps(2, end) both}</style><div id=a></div>");
    eval(&mut h, &format!("{A} window.n = a.getAnimations()[0]; n.pause(); n.currentTime = 250"));
    h.page.pump();
    assert_eq!(h.rect("a").width, 100.0);
    eval(&mut h, "n.effect.setKeyframes({ width: ['100px', '300px'] })");
    h.page.pump();
    assert_eq!(h.rect("a").width, 150.0);
    // A new style of the element keeps the keyframes and their timing functions.
    eval(&mut h, "a.style.color = 'red'");
    h.page.pump();
    assert_eq!(h.rect("a").width, 150.0);
    assert_eq!(eval(&mut h, "n.effect.getKeyframes()[0].easing"), "linear");
}

#[test]
fn an_effect_of_css_on_another_element_follows_the_style_of_its_owner() {
    let mut h = page("<style>@keyframes grow { from { width: 200px } to { width: 200px } } #a.on{animation:grow 1s linear both}</style><div id=a class=on></div><div id=b></div>");
    eval(&mut h, &format!("{A} window.n = a.getAnimations()[0]; n.effect.target = document.getElementById('b')"));
    h.page.pump();
    assert_eq!((h.rect("a").width, h.rect("b").width), (100.0, 200.0));
    assert_eq!(json(&mut h, "return [a.getAnimations().length, document.getElementById('b').getAnimations()[0] === n]"), "[0,true]");
    // The style of the owner ends the animation: the other element loses the effect in the same update.
    eval(&mut h, "a.className = ''");
    assert_eq!(eval(&mut h, "getComputedStyle(document.getElementById('b')).width"), "100px");
    h.page.pump();
    assert_eq!(h.rect("b").width, 100.0);
    assert_eq!(eval(&mut h, "n.playState"), "idle");
}

#[test]
fn a_canceled_animation_of_css_does_not_start_again() {
    let mut h = page("<style>@keyframes grow { to { width: 300px } } #a{animation:grow 1s linear}</style><div id=a></div>");
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 200.0);
    eval(&mut h, &format!("{A} window.n = a.getAnimations()[0]; n.cancel()"));
    h.page.pump();
    assert_eq!(h.rect("a").width, 100.0);
    eval(&mut h, "a.style.color = 'red'");
    step(&mut h, 100.0);
    assert_eq!(h.rect("a").width, 100.0);
    assert_eq!(eval(&mut h, "a.getAnimations().length"), "0");
    // `animation-play-state` wins over an earlier `pause` of a script.
    let mut h = page("<style>@keyframes grow { to { width: 300px } } #a{animation:grow 1s linear}</style><div id=a></div>");
    eval(&mut h, &format!("{A} window.n = a.getAnimations()[0]; n.pause()"));
    h.page.pump();
    step(&mut h, 300.0);
    assert_eq!(h.rect("a").width, 100.0);
    eval(&mut h, "a.style.animationPlayState = 'paused'");
    h.page.pump();
    eval(&mut h, "a.style.animationPlayState = 'running'");
    h.page.pump();
    step(&mut h, 300.0);
    assert_eq!(h.rect("a").width, 160.0);
}

#[test]
fn a_transition_is_a_css_transition_object() {
    let mut h = page("<style>#a{transition:width 1s linear}#a.big{width:300px}</style><div id=a></div>");
    eval(&mut h, &format!("{A} a.className = 'big'"));
    let out = json(&mut h, "const n = a.getAnimations()[0]; window.n = n; return [n instanceof CSSTransition, n.transitionProperty, n.playState, n.effect.getTiming(), n.effect.getKeyframes().map((f) => f.offset + ' ' + f.width)]");
    assert_eq!(
        out,
        r#"[true,"width","running",{"delay":0,"direction":"normal","duration":1000,"easing":"linear","endDelay":0,"fill":"backwards","iterationStart":0,"iterations":1},["0 100px","1 300px"]]"#
    );
    step(&mut h, 250.0);
    assert_eq!(h.rect("a").width, 150.0);
    // The script moves the transition and changes its speed.
    eval(&mut h, "window.log = []; a.addEventListener('transitionend', (e) => log.push('transitionend ' + e.elapsedTime)); n.onfinish = () => log.push('finish'); n.currentTime = 500; n.playbackRate = 2");
    h.page.pump();
    assert_eq!(h.rect("a").width, 200.0);
    step(&mut h, 100.0);
    assert_eq!(h.rect("a").width, 240.0);
    step(&mut h, 200.0);
    assert_eq!(h.rect("a").width, 300.0);
    assert_eq!(json(&mut h, "return [log, n.playState, a.getAnimations().length]"), r#"[["transitionend 1","finish"],"finished",0]"#);
    // A canceled transition gives the end value at once, and the next change starts a new transition.
    eval(&mut h, "a.className = ''");
    h.page.pump();
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 200.0);
    eval(&mut h, "window.m = a.getAnimations()[0]; m.cancel()");
    h.page.pump();
    assert_eq!(h.rect("a").width, 100.0);
    assert_eq!(json(&mut h, "return [m !== n, m.playState, a.getAnimations().length]"), r#"[true,"idle",0]"#);
}

// ---- Events and promises ----

#[test]
fn the_events_of_a_frame_come_after_its_promises_and_before_its_callbacks() {
    let mut h = page("<div id=a></div><div id=b></div>");
    eval(
        &mut h,
        &format!(
            "{A} window.log = []; const b = document.getElementById('b');
             const x = a.animate([], 100), y = b.animate([], 50), z = a.animate([], 100);
             for (const [n, name] of [[x, 'x'], [y, 'y'], [z, 'z']]) {{ n.finished.then(() => log.push('promise ' + name)); n.addEventListener('finish', (e) => log.push('event ' + name + ' ' + e.timelineTime + ' ' + (e.target === n) + ' ' + e.bubbles)); }}
             requestAnimationFrame(function tick() {{ log.push('frame'); if (log.length < 30) requestAnimationFrame(tick); }});"
        ),
    );
    h.page.pump();
    let start = value(&mut h, "document.timeline.currentTime");
    eval(&mut h, "log.length = 0");
    step(&mut h, 100.0);
    let now = start + 100.0;
    assert_eq!(json(&mut h, "return log.slice(0, 7)"), format!(r#"["promise x","promise y","promise z","event x {now} true false","event y {now} true false","event z {now} true false","frame"]"#));
}

#[test]
fn a_listener_of_an_event_can_change_the_animations() {
    let mut h = page("<div id=a></div>");
    eval(&mut h, &format!("{A} window.count = 0; window.x = a.animate({{ width: ['100px', '300px'] }}, 100); x.onfinish = () => {{ count++; if (count < 3) x.play(); else a.remove(); }};"));
    h.page.pump();
    for _ in 0..8 {
        step(&mut h, 60.0);
    }
    assert_eq!(json(&mut h, "return [count, x.playState, document.getElementById('a')]"), r#"[3,"finished",null]"#);
}

// ---- The incremental update ----

/// A Text interface that counts the calls of `measure`: layout measures text, paint does not.
struct CountingText(FixedText, Rc<Cell<usize>>);

impl TextHost for CountingText {
    fn font(&mut self, query: &FontQuery) -> FontId {
        self.0.font(query)
    }
    fn metrics(&mut self, font: FontId, size: f32) -> FontMetrics {
        self.0.metrics(font, size)
    }
    fn measure(&mut self, font: FontId, size: f32, text: &str) -> f32 {
        self.1.set(self.1.get() + 1);
        self.0.measure(font, size, text)
    }
}

#[test]
fn an_animation_of_a_script_of_paint_properties_does_not_run_layout() {
    let count = Rc::new(Cell::new(0));
    let clock = ManualClock::new();
    let hosts = Hosts { text: Box::new(CountingText(FixedText::new(), count.clone())), network: Box::new(ScriptedNetwork::new()), clock: Box::new(clock.clone()), entropy: Box::new(gloria::host::TestEntropy::new()) };
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    page.load_html("<!doctype html><div id=a style='width:100px'>some text</div><div id=b style='width:100px'>more text</div>", "http://portal.test/");
    page.pump();
    let before = count.get();
    assert!(before > 0);
    page.eval("window.x = document.getElementById('a').animate({ opacity: [1, 0], transform: ['none', 'rotate(90deg)'], backgroundColor: ['red', 'blue'] }, 1000)").expect("the script runs");
    let list = |page: &Page| format!("{:?}", page.display_list().items);
    page.pump();
    for _ in 0..4 {
        let old = list(&page);
        clock.advance(100.0);
        assert!(page.pump().needs_paint);
        assert_ne!(old, list(&page), "the display list has the new values");
    }
    page.eval("x.currentTime = 50; x.effect.updateTiming({ duration: 2000 }); x.pause()").expect("the script runs");
    page.pump();
    page.eval("x.finish()").expect("the script runs");
    page.pump();
    assert_eq!(count.get(), before, "layout did not run");
    assert!(page.check_incremental().is_ok());
    // An animation of the width needs layout.
    page.eval("document.getElementById('b').animate({ width: ['100px', '30px'] }, 1000)").expect("the script runs");
    page.pump();
    clock.advance(100.0);
    page.pump();
    assert!(count.get() > before);
    assert!(page.check_incremental().is_ok());
}

// ---- The linear() timing function ----

#[test]
fn the_linear_timing_function_has_stops() {
    use gloria::animate::ease;
    use gloria::css::properties::easing_from_text;
    let e = easing_from_text("linear(0, 0.25 75%, 1)").expect("a timing function");
    assert_eq!(e.text(), "linear(0 0%, 0.25 75%, 1 100%)");
    assert!((ease(&e, 0.375) - 0.125).abs() < 1e-6);
    assert!((ease(&e, 0.875) - 0.625).abs() < 1e-6);
    // The stops without an input are in equal steps, and an input does not go back.
    assert_eq!(easing_from_text("linear(0, 1, 0, 1)").expect("a timing function").text(), "linear(0 0%, 1 33.3333%, 0 66.6667%, 1 100%)");
    assert_eq!(easing_from_text("linear(0, 0.5 60% 80%, 0.7 40%, 1)").expect("a timing function").text(), "linear(0 0%, 0.5 60%, 0.5 80%, 0.7 80%, 1 100%)");
    // An input outside of the stops is on the line of the nearest two stops.
    let e = easing_from_text("linear(0 20%, 1 80%)").expect("a timing function");
    assert!((ease(&e, 0.0) + 1.0 / 3.0).abs() < 1e-6);
    assert!((ease(&e, 1.0) - 4.0 / 3.0).abs() < 1e-6);
    assert!(easing_from_text("linear(0)").is_none());
    assert!(easing_from_text("linear()").is_none());
    assert!(easing_from_text("linear(0, 1) x").is_none());
    assert!(easing_from_text("linear(0 10% 20% 30%, 1)").is_none());
    assert_eq!(easing_from_text("linear").expect("a timing function").text(), "linear");

    let mut h = page("<style>#a{transition:width 1s linear(0, 0.25 75%, 1)}#a.big{width:300px}</style><div id=a></div>");
    eval(&mut h, "document.getElementById('a').className = 'big'");
    h.page.pump();
    step(&mut h, 375.0);
    assert_eq!(h.rect("a").width, 125.0);
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 225.0);
    assert_eq!(eval(&mut h, "CSS.supports('transition-timing-function', 'linear(0, 1)')"), "true");
    eval(&mut h, "window.x = document.getElementById('a').animate({ height: ['100px', '200px'] }, { duration: 1000, easing: 'linear(0, 1 50%, 1)' })");
    assert_eq!(eval(&mut h, "x.effect.getTiming().easing"), "linear(0 0%, 1 50%, 1 100%)");
    h.page.pump();
    step(&mut h, 250.0);
    assert_eq!(h.rect("a").height, 150.0);
}

// ---- Attacks and limits ----

#[test]
fn a_script_that_changes_the_built_in_objects_does_not_change_the_bindings() {
    let mut h = page("<div id=a></div>");
    eval(
        &mut h,
        &format!(
            "{A} window.calls = 0; const count = () => {{ calls++; throw new Error('a function of the page ran'); }};
             Promise.prototype.then = count; Promise.resolve = count; Map.prototype.get = count; Map.prototype.set = count; Map.prototype.delete = count; WeakMap.prototype.get = count;
             WeakRef.prototype.deref = count; Array.prototype.map = count; Array.prototype.sort = count; Array.prototype.flat = count; Array.prototype.includes = count; Array.prototype.indexOf = count;
             Array.prototype.push = count; Object.keys = count; Object.defineProperty = count; String.prototype.replace = count; String.prototype.startsWith = count; RegExp.prototype.test = count;
             Number.isFinite = count; EventTarget.prototype.dispatchEvent = count;
             Object.defineProperty = count; window.Event = count; window.Promise = count; window.DOMException = count;
             window.x = a.animate([{{ width: '100px', marginLeft: '0px' }}, {{ width: '300px', marginLeft: '10px' }}], {{ duration: 100, fill: 'forwards' }});
             window.seen = []; x.onfinish = (e) => {{ seen[seen.length] = e.type + ' ' + e.currentTime; }};"
        ),
    );
    h.page.pump();
    step(&mut h, 50.0);
    assert_eq!(h.rect("a").width, 200.0);
    step(&mut h, 60.0);
    let out = json(&mut h, "x.effect.updateTiming({ duration: 200 }); const k = x.effect.getKeyframes(); x.effect.setKeyframes({ width: ['50px', '60px'] }); const list = a.getAnimations(); x.finish(); x.cancel();
        return [calls, seen[0], k.length, list.length, list[0] === x, document.getAnimations().length, x.playState]");
    assert_eq!(out, r#"[0,"finish 100",2,1,true,0,"idle"]"#);
}

#[test]
fn a_keyframe_object_with_getters_runs_only_in_the_call() {
    let mut h = page("<div id=a></div>");
    // A getter of a keyframe changes the tree and the animations while the bindings read the keyframes.
    let out = json(
        &mut h,
        &format!(
            "{A} const log = []; let x;
             const frame = {{ get width() {{ log.push('width'); a.remove(); if (x) x.cancel(); return '200px'; }}, get offset() {{ log.push('offset'); return 0; }}, get easing() {{ log.push('easing'); return 'linear'; }}, get composite() {{ log.push('composite'); return 'add'; }} }};
             x = a.animate([frame, {{ width: '300px' }}], 1000); x.effect.setKeyframes([frame]);
             const proxy = new Proxy({{ opacity: [0, 1] }}, {{ ownKeys(t) {{ log.push('keys'); return Reflect.ownKeys(t); }} }});
             x.effect.setKeyframes(proxy);
             const options = {{ get duration() {{ log.push('duration'); x.effect.target = null; return 10; }} }};
             x.effect.updateTiming(options);
             return [log.join(' '), x.effect.getKeyframes().length, x.effect.getTiming().duration, x.effect.target];"
        ),
    );
    assert_eq!(out, r#"["composite easing offset width composite easing offset width keys duration",2,10,null]"#);
    h.page.pump();
    step(&mut h, 100.0);
}

#[test]
fn the_keyframes_and_the_animations_of_a_document_have_limits() {
    let mut h = page("<div id=a></div>");
    let out = json(
        &mut h,
        &format!(
            "{A} const fails = (f) => {{ try {{ f(); return 'no error'; }} catch (e) {{ return e.name; }} }};
             const many = (n) => Array.from({{ length: n }}, (_, i) => ({{ opacity: i / n }}));
             return [fails(() => new KeyframeEffect(a, many(4096), 100)), fails(() => new KeyframeEffect(a, many(4097), 100)), fails(() => a.animate(many(5000), 100)),
               fails(() => new KeyframeEffect(a, {{ opacity: many(5000).map((f) => f.opacity) }}, 100)), a.getAnimations().length];"
        ),
    );
    assert_eq!(out, r#"["no error","RangeError","RangeError","RangeError",0]"#);
    // A run with `GLORIA_GC_STRESS` collects at each safepoint, and the time of a collection grows with the heap:
    // 70000 objects need more time than a test can have. The limit of the number does not depend on the collector.
    if std::env::var_os("GLORIA_GC_STRESS").is_some() {
        return;
    }
    // The animations that a script holds have a largest number. The animations that it dropped go away.
    let out = json(
        &mut h,
        &format!(
            "{A} const held = []; let error = 'no error';
             try {{ for (let i = 0; i < 70000; i++) held.push(new Animation()); }} catch (e) {{ error = e.name; }}
             return [error, held.length];"
        ),
    );
    assert_eq!(out, r#"["RangeError",65536]"#);
    for _ in 0..3 {
        h.page.gc();
        h.page.pump();
        assert_eq!(eval(&mut h, "(() => { let n = 0; for (let k = 0; k < 30000; k++) { new Animation(); n++; } return n; })()"), "30000", "the animations that no script holds do not count");
    }
    // The keyframes of the animations count in the Blob budget of the page.
    h.page.set_blob_limit(4 << 20);
    let before = h.page.blob_memory();
    let out = json(
        &mut h,
        &format!(
            "{A} const frames = Array.from({{ length: 1000 }}, (_, i) => ({{ opacity: i / 1000 }})); window.kept = []; let error = 'no error';
             try {{ for (let i = 0; i < 100; i++) kept.push(a.animate(frames, {{ duration: 100000, fill: 'both' }})); }} catch (e) {{ error = e.name; }}
             return [error, kept.length > 0, kept.length < 100];"
        ),
    );
    assert_eq!(out, r#"["RangeError",true,true]"#);
    assert!(h.page.blob_memory() > before);
    assert!(h.page.blob_memory() <= 4 << 20);
    eval(&mut h, "for (const n of kept) n.cancel(); kept.length = 0");
    for _ in 0..4 {
        step(&mut h, 20.0);
        eval(&mut h, "new Animation()");
    }
}

#[test]
fn an_animation_with_a_node_of_another_document_shows_nothing_there() {
    let mut h = page("<div id=a></div><iframe id=f srcdoc=\"<!doctype html><style>html,body{margin:0}</style><div id=in style='width:50px;height:10px'></div>\"></iframe>");
    h.settle();
    let out = json(
        &mut h,
        &format!(
            "{A} const f = document.getElementById('f'); const inner = f.contentDocument.getElementById('in');
             const made = new DOMParser().parseFromString('<p id=p>x</p>', 'text/html').getElementById('p');
             window.x = Element.prototype.animate.call(inner, {{ width: ['200px', '200px'] }}, {{ duration: 1000, fill: 'both' }});
             window.y = made.animate({{ width: ['200px', '200px'] }}, 1000);
             window.own = f.contentWindow.Element.prototype.animate.call(inner, {{ height: ['30px', '30px'] }}, {{ duration: 1000, fill: 'both' }});
             const fails = (g) => {{ try {{ g(); return 'no error'; }} catch (e) {{ return e.name; }} }};
             return [x instanceof Animation, x.effect.target === inner, document.getAnimations().length, inner.getAnimations().length, made.getAnimations().length,
               own instanceof f.contentWindow.Animation, own instanceof Animation, f.contentDocument.getAnimations().length,
               fails(() => Object.getOwnPropertyDescriptor(Animation.prototype, 'playState').get.call(own)), fails(() => {{ x.effect = own.effect; }}), fails(() => new Animation(null, f.contentDocument.timeline)),
               fails(() => new f.contentWindow.Animation(x.effect))];"
        ),
    );
    assert_eq!(out, r#"[true,true,0,1,1,true,false,1,"TypeError","TypeError","TypeError","TypeError"]"#);
    h.page.pump();
    step(&mut h, 100.0);
    // The animation of the document of the frame shows; the animation that the other document made does not.
    let out = json(&mut h, "const r = document.getElementById('f').contentDocument.getElementById('in').getBoundingClientRect(); return [r.width, r.height, x.playState, y.playState]");
    assert_eq!(out, r#"[50,30,"running","running"]"#);
    // The frame goes away: the animations stay objects without an effect on a page.
    eval(&mut h, "document.getElementById('f').remove()");
    h.page.pump();
    step(&mut h, 2000.0);
    assert_eq!(json(&mut h, "return [x.playState, y.playState]"), r#"["finished","finished"]"#);
}

#[test]
fn a_cross_origin_frame_gives_no_animation() {
    let mut h = empty();
    html(&h, &format!("{ORIGIN}/"), "<!doctype html><div id=a></div><iframe id=f src='http://other.test/in'></iframe>");
    html(&h, "http://other.test/in", "<!doctype html><div id=in></div><script>window.x = document.getElementById('in').animate({ width: ['1px', '2px'] }, 100000)</script>");
    h.page.navigate(&format!("{ORIGIN}/"));
    h.settle();
    let out = json(
        &mut h,
        "const w = document.getElementById('f').contentWindow; const fails = (g) => { try { return String(g()); } catch (e) { return e.name; } };
         return [fails(() => w.x), fails(() => w.document), fails(() => w.Animation), fails(() => document.getElementById('f').contentDocument), document.getAnimations().length,
           fails(() => Document.prototype.getAnimations.call(w)), fails(() => Element.prototype.getAnimations.call(w)), fails(() => new KeyframeEffect(w, []))];",
    );
    assert_eq!(out, r#"["SecurityError","SecurityError","SecurityError","null",0,"TypeError","TypeError","TypeError"]"#);
}

#[test]
fn an_animation_keeps_its_time_when_its_target_leaves_the_document() {
    let mut h = page("<div id=a></div>");
    eval(&mut h, &format!("{A} window.log = []; window.x = a.animate({{ width: ['100px', '300px'] }}, 1000); x.onfinish = () => log.push('finish'); window.el = a;"));
    h.page.pump();
    step(&mut h, 200.0);
    eval(&mut h, "el.remove()");
    step(&mut h, 300.0);
    assert_eq!(json(&mut h, "return [x.playState, x.currentTime, el.getAnimations().length, document.getAnimations().length]"), r#"["running",500,1,0]"#);
    eval(&mut h, "document.body.append(el)");
    h.page.pump();
    assert_eq!(h.rect("a").width, 200.0);
    eval(&mut h, "el.style.display = 'none'");
    step(&mut h, 250.0);
    eval(&mut h, "el.style.display = ''");
    h.page.pump();
    assert_eq!(h.rect("a").width, 250.0);
    eval(&mut h, "el.remove()");
    step(&mut h, 300.0);
    assert_eq!(json(&mut h, "return [x.playState, log]"), r#"["finished",["finish"]]"#);
}

#[test]
fn an_animation_that_no_script_holds_runs_to_its_end() {
    let mut h = page("<div id=a></div>");
    eval(&mut h, &format!("{A} window.log = []; a.animate({{ width: ['100px', '300px'] }}, 1000).onfinish = (e) => log.push('finish ' + (e.target instanceof Animation));"));
    h.page.pump();
    for _ in 0..5 {
        step(&mut h, 100.0);
        // The collector runs: the object of the animation must stay.
        eval(&mut h, "for (let i = 0; i < 20000; i++) ({ a: [i] });");
    }
    assert_eq!(h.rect("a").width, 200.0);
    assert_eq!(eval(&mut h, "a.getAnimations().length"), "1");
    step(&mut h, 600.0);
    assert_eq!(json(&mut h, "return log"), r#"["finish true"]"#);
}

#[test]
fn an_animation_that_waits_for_its_cancel_event_stays() {
    let mut h = page("<div id=a></div>");
    eval(&mut h, &format!("{A} window.log = []; a.animate({{ width: ['100px', '300px'] }}, 1000).oncancel = (e) => log.push('cancel ' + e.target.playState); a.getAnimations()[0].cancel();"));
    // No script holds the object, and the animation is idle. The event of the next frame needs the object.
    h.page.gc();
    h.page.pump();
    assert_eq!(json(&mut h, "return log"), r#"["cancel idle"]"#);
}

#[test]
fn a_navigation_drops_the_animations_of_the_old_document() {
    let mut h = empty();
    html(&h, &format!("{ORIGIN}/"), "<!doctype html><div id=a></div><script>document.getElementById('a').animate({ width: ['1px', '2px'] }, { duration: 1000, iterations: Infinity })</script>");
    html(&h, &format!("{ORIGIN}/next"), "<!doctype html><p>next</p>");
    h.page.navigate(&format!("{ORIGIN}/"));
    h.settle();
    assert!(step(&mut h, 100.0).next_timer.is_some());
    h.page.navigate(&format!("{ORIGIN}/next"));
    h.settle();
    step(&mut h, 100.0);
    assert_eq!(step(&mut h, 100.0).next_timer, None, "the new document has no animation");
    assert_eq!(eval(&mut h, "document.getAnimations().length"), "0");
}

#[test]
fn the_limits_of_the_design_hold() {
    // A custom property in a keyframe changes the properties that read it, and `getKeyframes` gives it.
    let mut h = page("<div id=a style='--w:10px;width:var(--w)'></div>");
    eval(&mut h, &format!("{A} window.x = a.animate({{ '--w': ['200px', '200px'] }}, {{ duration: 1000, fill: 'both' }})"));
    h.page.pump();
    assert_eq!(h.rect("a").width, 200.0);
    assert_eq!(eval(&mut h, "x.effect.getKeyframes()[0]['--w']"), "200px");
    // The computed style has the text of the properties that an animation changes.
    let mut h = page("<div id=a style='transform:translate(5px, 10%) rotate(90deg);box-shadow:1px 2px 3px 4px red inset;border-radius:4px;rotate:10deg;scale:2;translate:3px 4px'></div>");
    assert_eq!(computed(&mut h, "a", "transform"), "matrix(0, 1, -1, 0, 5, 2)");
    assert_eq!(computed(&mut h, "a", "box-shadow"), "rgb(255, 0, 0) 1px 2px 3px 4px inset");
    assert_eq!(computed(&mut h, "a", "border-top-left-radius"), "4px");
    assert_eq!(json(&mut h, "const s = getComputedStyle(document.getElementById('a')); return [s.rotate, s.scale, s.translate, s.textShadow, s.transformOrigin]"), r#"["10deg","2","3px 4px","none","50px 10px"]"#);
}

// ---- Pseudo-elements ----

/// The computed value of a property of a pseudo-element of the element `c`.
fn pseudo(h: &mut Harness, selector: &str, property: &str) -> String {
    eval(h, &format!("getComputedStyle(document.getElementById('c'), '{selector}').getPropertyValue('{property}')"))
}

const C: &str = "const c = document.getElementById('c');";
/// The events of the effects of CSS at `c`, with the pseudo-element of each one.
const EVENTS: &str = "window.log = []; for (const type of ['transitionrun', 'transitionstart', 'transitionend', 'transitioncancel', 'animationstart', 'animationiteration', 'animationend', 'animationcancel'])
    c.addEventListener(type, (e) => log.push(type + ' ' + (e.propertyName ?? e.animationName) + ' ' + e.pseudoElement + ' ' + (e.target === c)));";

#[test]
fn get_computed_style_gives_the_style_of_a_pseudo_element() {
    let mut h = page("<style>#c{color:rgb(1, 2, 3)}#c::before{content:'x';display:block;height:10px;opacity:0.5}#c:after{content:'y';color:rgb(9, 9, 9)}li::marker{color:rgb(4, 5, 6)}</style><div id=c></div><ul><li id=l>item</li></ul>");
    assert_eq!(pseudo(&mut h, "::before", "height"), "10px");
    assert_eq!(pseudo(&mut h, ":before", "opacity"), "0.5");
    assert_eq!(pseudo(&mut h, "::before", "color"), "rgb(1, 2, 3)");
    assert_eq!(pseudo(&mut h, "::after", "color"), "rgb(9, 9, 9)");
    assert_eq!(eval(&mut h, "getComputedStyle(document.getElementById('l'), '::marker').color"), "rgb(4, 5, 6)");
    assert_eq!(eval(&mut h, "(s => [s.color, s.display, s.width, s.content])(getComputedStyle(document.getElementById('l'), '::before')).join()"), "rgb(0, 0, 0),inline,auto,none", "the pseudo-element has no box");
    // A selector that is not one of the three gives the style of the element, as before.
    assert_eq!(pseudo(&mut h, "", "color"), "rgb(1, 2, 3)");
    assert_eq!(json(&mut h, &format!("{C} const s = getComputedStyle(c, '::before'); try {{ s.setProperty('height', '5px'); return 'set'; }} catch (e) {{ return [e.name, s.height, String(s)]; }}")), r#"["NoModificationAllowedError","10px","[object CSSStyleDeclaration]"]"#);
}

#[test]
fn a_pseudo_element_has_transitions() {
    let mut h = page("<style>#c::before{content:'';display:block;height:10px;opacity:1;transition:height 100ms linear,opacity 100ms linear}#c.on::before{height:30px;opacity:0}</style><div id=c></div>");
    eval(&mut h, &format!("{C} {EVENTS} c.className = 'on'"));
    h.page.pump();
    assert_eq!(json(&mut h, "return log"), r#"["transitionrun opacity ::before true","transitionstart opacity ::before true","transitionrun height ::before true","transitionstart height ::before true"]"#);
    step(&mut h, 50.0);
    assert_eq!(pseudo(&mut h, "::before", "height"), "20px");
    assert_eq!(pseudo(&mut h, "::before", "opacity"), "0.5");
    assert_eq!(h.rect("c").height, 20.0);
    h.page.check_incremental().unwrap();
    // The transitions are animations of the pseudo-element, not of the element.
    let out = json(
        &mut h,
        "const all = c.getAnimations({ subtree: true }); window.t = all[0];
         return [c.getAnimations().length, all.length, document.getAnimations().length, all.map((x) => [x instanceof CSSTransition, x.transitionProperty, x.effect.target === c, x.effect.pseudoElement].join()),
           t.effect.getKeyframes().map((f) => f.height)]",
    );
    assert_eq!(out, r#"[0,2,2,["true,height,true,::before","true,opacity,true,::before"],["10px","30px"]]"#);
    // A script moves the transition of the pseudo-element.
    eval(&mut h, "t.currentTime = 75");
    h.page.pump();
    assert_eq!(h.rect("c").height, 25.0);
    step(&mut h, 60.0);
    assert_eq!(h.rect("c").height, 30.0);
    assert_eq!(pseudo(&mut h, "::before", "opacity"), "0");
    assert_eq!(json(&mut h, "return [log.slice(4), c.getAnimations({ subtree: true }).length]"), r#"[["transitionend opacity ::before true","transitionend height ::before true"],0]"#);
    // The transition goes back, and the element loses its box: no event tells it, and no effect stays.
    eval(&mut h, "log.length = 0; c.className = ''");
    h.page.pump();
    step(&mut h, 50.0);
    assert_eq!(h.rect("c").height, 20.0);
    eval(&mut h, "c.style.display = 'none'");
    h.page.pump();
    assert_eq!(json(&mut h, "return [log.filter((x) => !x.startsWith('transitionrun') && !x.startsWith('transitionstart')), document.getAnimations().length]"), "[[],0]");
    eval(&mut h, "c.style.display = ''");
    h.page.pump();
    assert_eq!(h.rect("c").height, 10.0);
    h.page.check_incremental().unwrap();
}

#[test]
fn a_pseudo_element_has_animations_of_css() {
    let mut h = page(
        "<style>@keyframes grow{from{height:10px}to{height:30px}}@keyframes fade{from{opacity:0}to{opacity:1}}
         #c{animation:fade 100ms linear}#c::before{content:'';display:block;height:0;animation:grow 100ms linear}#c::after{content:'';display:block;height:0;animation:grow 100ms linear 2}
         li{animation:fade 100ms linear}li::marker{animation:fade 100ms linear}</style><ul><li id=l>item</li></ul><div id=c></div>",
    );
    // The animations started with the document: their `animationstart` events went out before this script.
    eval(&mut h, &format!("{C} {EVENTS}"));
    h.page.pump();
    step(&mut h, 50.0);
    assert_eq!(pseudo(&mut h, "::before", "height"), "20px");
    assert_eq!(pseudo(&mut h, "::after", "height"), "20px");
    assert_eq!(h.rect("c").height, 40.0);
    assert_eq!(eval(&mut h, "getComputedStyle(document.getElementById('l'), '::marker').opacity"), "0.5");
    // The order of a document: an element, then its marker, its `::before`, and its `::after`.
    let out = json(
        &mut h,
        "const l = document.getElementById('l'); const name = (x) => (x.effect.target === l ? 'l' : 'c') + (x.effect.pseudoElement ?? '') + ' ' + x.animationName;
         return [document.getAnimations().map(name), c.getAnimations().map(name), c.getAnimations({ subtree: true }).map(name), document.getAnimations().every((x) => x instanceof CSSAnimation)]",
    );
    assert_eq!(out, r#"[["l fade","l::marker fade","c fade","c::before grow","c::after grow"],["c fade"],["c fade","c::before grow","c::after grow"],true]"#);
    step(&mut h, 60.0);
    assert_eq!(pseudo(&mut h, "::before", "height"), "0px");
    assert_eq!(pseudo(&mut h, "::after", "height"), "12px");
    assert_eq!(
        json(&mut h, "return log"),
        r#"["animationend fade  true","animationend grow ::before true","animationiteration grow ::after true"]"#
    );
    // A script pauses the animation of the pseudo-element and gives it other keyframes.
    eval(&mut h, "window.n = c.getAnimations({ subtree: true })[0]; n.pause(); n.currentTime = 150; n.effect.setKeyframes({ height: ['100px', '200px'] })");
    h.page.pump();
    assert_eq!(pseudo(&mut h, "::after", "height"), "150px");
    assert_eq!(h.rect("c").height, 150.0);
    // The style of the pseudo-element names no animation: the animation ends with a cancel.
    eval(&mut h, "log.length = 0; window.sheet = document.querySelectorAll('style')[1].sheet; sheet.insertRule('#c::after{animation:none}', sheet.cssRules.length)");
    h.page.pump();
    assert_eq!(json(&mut h, "return [log, n.playState, document.getAnimations().length]"), r#"[["animationcancel grow ::after true"],"idle",0]"#);
    assert_eq!(h.rect("c").height, 0.0);
    // The pseudo-element loses its box while an animation runs: no event tells it, as for an element.
    eval(&mut h, "log.length = 0; sheet.insertRule('@keyframes tall{from{height:10px}to{height:30px}}', 0); sheet.insertRule('#c::before{animation:tall 100ms linear}', sheet.cssRules.length)");
    h.page.pump();
    step(&mut h, 50.0);
    assert_eq!(h.rect("c").height, 20.0);
    eval(&mut h, "sheet.insertRule('#c::before{content:none}', sheet.cssRules.length)");
    h.page.pump();
    assert_eq!(json(&mut h, "return [log, document.getAnimations().length]"), r#"[["animationstart tall ::before true"],0]"#);
    assert_eq!(h.rect("c").height, 0.0);
    h.page.check_incremental().unwrap();
}

#[test]
fn animate_has_a_pseudo_element_as_its_target() {
    let mut h = page("<style>#c::before{content:'';display:block;height:10px}#c::after{content:'';display:block;height:10px}</style><div id=c></div><div id=a></div>");
    eval(&mut h, &format!("{C} window.x = c.animate({{ height: ['10px', '50px'] }}, {{ duration: 100, pseudoElement: '::before' }});"));
    h.page.pump();
    step(&mut h, 50.0);
    assert_eq!(pseudo(&mut h, "::before", "height"), "30px");
    assert_eq!(pseudo(&mut h, "::after", "height"), "10px");
    assert_eq!(h.rect("c").height, 40.0);
    let out = json(&mut h, "return [x.effect.pseudoElement, x.effect.target === c, c.getAnimations().length, c.getAnimations({ subtree: true })[0] === x, document.getAnimations()[0] === x]");
    assert_eq!(out, r#"["::before",true,0,true,true]"#);
    // The script moves the effect to the other pseudo-element, to the element, and to a pseudo-element that has no animations.
    eval(&mut h, "x.pause(); x.effect.pseudoElement = ':after'");
    h.page.pump();
    assert_eq!((pseudo(&mut h, "::before", "height"), pseudo(&mut h, "::after", "height"), h.rect("c").height), ("10px".to_string(), "30px".to_string(), 40.0));
    eval(&mut h, "x.effect.pseudoElement = null");
    h.page.pump();
    assert_eq!((pseudo(&mut h, "::after", "height"), h.rect("c").height, eval(&mut h, "c.getAnimations().length")), ("10px".to_string(), 30.0, "1".to_string()));
    eval(&mut h, "x.effect.pseudoElement = '::first-letter'");
    h.page.pump();
    assert_eq!(json(&mut h, "return [x.effect.pseudoElement, x.playState, c.getAnimations().length, c.getAnimations({ subtree: true }).length]"), r#"["::first-letter","paused",0,1]"#);
    assert_eq!(h.rect("c").height, 20.0);
    // An effect of the constructor, the composite order of the two kinds of target, and `commitStyles`.
    let out = json(
        &mut h,
        "x.cancel();
         const e = new KeyframeEffect(c, { height: ['20px', '20px'] }, { duration: 100, fill: 'both', pseudoElement: '::after' });
         window.y = new Animation(e); y.play();
         window.z = c.animate({ height: ['7px', '7px'] }, { duration: 100, fill: 'both' });
         const copy = new KeyframeEffect(e);
         const fails = (f) => { try { f(); return 'no error'; } catch (e) { return e.name; } };
         return [e.pseudoElement, copy.pseudoElement, fails(() => y.commitStyles()), fails(() => z.commitStyles()), c.getAttribute('style'), fails(() => { e.pseudoElement = 'before'; }),
           fails(() => c.animate([], { pseudoElement: '::' })), c.getAnimations({ subtree: true }).map((n) => n.effect.pseudoElement)]",
    );
    assert_eq!(out, r#"["::after","::after","NoModificationAllowedError","no error","height: 7px;","SyntaxError","SyntaxError",["::after",null]]"#);
    h.page.pump();
    assert_eq!((pseudo(&mut h, "::after", "height"), h.rect("c").height), ("20px".to_string(), 7.0));
    // An element without the pseudo-element: the animation has its timing, and it shows nothing.
    eval(&mut h, "window.w = document.getElementById('a').animate({ height: ['90px', '90px'] }, { duration: 100, pseudoElement: '::before' });");
    h.page.pump();
    step(&mut h, 50.0);
    assert_eq!((h.rect("a").height, eval(&mut h, "w.currentTime")), (20.0, "50".to_string()));
    step(&mut h, 60.0);
    assert_eq!(eval(&mut h, "w.playState"), "finished");
    h.page.check_incremental().unwrap();
}

#[test]
fn an_animation_of_a_paint_property_of_a_pseudo_element_runs_no_layout() {
    let count = Rc::new(Cell::new(0));
    let clock = ManualClock::new();
    let hosts = Hosts { text: Box::new(CountingText(FixedText::new(), count.clone())), network: Box::new(ScriptedNetwork::new()), clock: Box::new(clock.clone()), entropy: Box::new(gloria::host::TestEntropy::new()) };
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    page.load_html("<!doctype html><style>#c::before{content:'some text';display:block;opacity:1}</style><div id=c>more text</div>", "http://portal.test/");
    page.pump();
    let before = count.get();
    assert!(before > 0);
    page.eval("window.x = document.getElementById('c').animate({ opacity: [0, 1], backgroundColor: ['red', 'blue'] }, { duration: 1000, pseudoElement: '::before' })").expect("the script runs");
    let list = |page: &Page| format!("{:?}", page.display_list().items);
    page.pump();
    for _ in 0..4 {
        let old = list(&page);
        clock.advance(100.0);
        assert!(page.pump().needs_paint);
        assert_ne!(old, list(&page), "the display list has the new values");
    }
    assert_eq!(page.eval("getComputedStyle(document.getElementById('c'), '::before').opacity").expect("the script runs"), "0.4");
    assert_eq!(count.get(), before, "layout did not run");
    assert!(page.check_incremental().is_ok());
}

// ---- The composite operations of each kind of value ----

/// The computed value of `property` of `#a` with the style `under`, while an animation with one value `value`
/// and the composite operation `composite` applies.
fn composed(h: &mut Harness, under: &str, property: &str, value: &str, composite: &str) -> String {
    // The name of the member of a keyframe: `marginLeft` for `margin-left`.
    let mut member = String::new();
    for (i, word) in property.split('-').enumerate() {
        member.push_str(&if i == 0 { word.to_string() } else { word[..1].to_ascii_uppercase() + &word[1..] });
    }
    eval(
        h,
        &format!(
            "{{ {A} a.getAnimations().forEach((n) => n.cancel()); a.style.cssText = '{under}';
             const n = a.animate({{ {member}: ['{value}', '{value}'] }}, {{ duration: 1000, composite: '{composite}', fill: 'both' }}); n.pause(); n.currentTime = 500; }} 0"
        ),
    );
    h.page.pump();
    computed(h, "a", property)
}

#[test]
fn add_and_accumulate_combine_each_kind_of_value() {
    let mut h = page("<div id=a></div>");
    // (the style of the element, the property, the value of the keyframes, the result of `add`, the result of `accumulate`)
    let cases = [
        ("opacity: 0.25", "opacity", "0.5", "0.75", "0.75"),
        ("flex-grow: 2", "flex-grow", "1.5", "3.5", "3.5"),
        ("column-count: 2", "column-count", "3", "5", "5"),
        ("margin-left: 10px", "margin-left", "5px", "15px", "15px"),
        ("width: 100px", "width", "10px", "110px", "110px"),
        ("letter-spacing: 1px", "letter-spacing", "2px", "3px", "3px"),
        ("line-height: 20px", "line-height", "5px", "25px", "25px"),
        // The computed value of a number is the height of the line: 2 times the font size of 16px.
        ("line-height: 1.5", "line-height", "0.5", "32px", "32px"),
        ("background-color: rgb(10, 20, 30)", "background-color", "rgb(1, 2, 3)", "rgb(11, 22, 33)", "rgb(11, 22, 33)"),
        ("color: rgb(200, 0, 0)", "color", "rgb(100, 5, 0)", "rgb(255, 5, 0)", "rgb(255, 5, 0)"),
        ("transform-origin: 10px 20px", "transform-origin", "1px 2px", "11px 22px", "11px 22px"),
        ("translate: 10px 5px", "translate", "1px 2px", "11px 7px", "11px 7px"),
        ("rotate: 10deg", "rotate", "20deg", "30deg", "30deg"),
        ("border-spacing: 2px 4px", "border-spacing", "1px 1px", "3px 5px", "3px 5px"),
        // `scale`: `add` multiplies, and `accumulate` adds the distances from 1.
        ("scale: 2 3", "scale", "2 2", "4 6", "3 4"),
        // A list of functions: `add` puts the lists together, and `accumulate` adds function by function.
        ("transform: scale(2)", "transform", "scale(3)", "matrix(6, 0, 0, 6, 0, 0)", "matrix(4, 0, 0, 4, 0, 0)"),
        ("transform: translate(10px) rotate(90deg)", "transform", "translate(5px)", "matrix(0, 1, -1, 0, 10, 5)", "matrix(0, 1, -1, 0, 15, 0)"),
        ("filter: blur(2px)", "filter", "blur(3px)", "blur(2px) blur(3px)", "blur(5px)"),
        ("filter: brightness(2)", "filter", "brightness(3) blur(1px)", "brightness(2) brightness(3) blur(1px)", "brightness(4) blur(1px)"),
        ("filter: opacity(0.5)", "filter", "opacity(0.75)", "opacity(0.5) opacity(0.75)", "opacity(0.25)"),
        ("filter: drop-shadow(1px 2px 3px rgb(10, 20, 30))", "filter", "drop-shadow(1px 1px 1px rgb(1, 2, 3))", "drop-shadow(rgb(10, 20, 30) 1px 2px 3px) drop-shadow(rgb(1, 2, 3) 1px 1px 1px)", "drop-shadow(rgb(11, 22, 33) 2px 3px 4px)"),
        ("box-shadow: 1px 2px 3px 4px rgb(10, 20, 30)", "box-shadow", "1px 1px 1px 1px rgb(1, 2, 3)", "rgb(10, 20, 30) 1px 2px 3px 4px, rgb(1, 2, 3) 1px 1px 1px 1px", "rgb(11, 22, 33) 2px 3px 4px 5px"),
        ("text-shadow: 1px 2px 3px rgb(10, 20, 30)", "text-shadow", "1px 1px 1px rgb(1, 2, 3), 5px 5px 5px rgb(9, 9, 9)", "rgb(10, 20, 30) 1px 2px 3px, rgb(1, 2, 3) 1px 1px 1px, rgb(9, 9, 9) 5px 5px 5px", "rgb(11, 22, 33) 2px 3px 4px, rgb(9, 9, 9) 5px 5px 5px"),
        // The values without a sum: the value of the keyframe replaces the underlying value.
        ("visibility: visible", "visibility", "hidden", "hidden", "hidden"),
        ("width: auto", "width", "10px", "10px", "10px"),
        ("line-height: 1.5", "line-height", "30px", "30px", "30px"),
        ("box-shadow: 1px 2px 3px 4px rgb(10, 20, 30)", "box-shadow", "inset 1px 1px 1px 1px rgb(1, 2, 3)", "rgb(10, 20, 30) 1px 2px 3px 4px, rgb(1, 2, 3) 1px 1px 1px 1px inset", "rgb(1, 2, 3) 1px 1px 1px 1px inset"),
        ("transform: rotate(90deg)", "transform", "matrix(1, 0, 0, 1, 5, 5)", "matrix(0, 1, -1, 0, -5, 5)", "matrix(1, 0, 0, 1, 5, 5)"),
        ("text-align: left", "text-align", "right", "right", "right"),
    ];
    for (under, property, value, add, accumulate) in cases {
        assert_eq!(composed(&mut h, under, property, value, "replace"), composed(&mut h, "", property, value, "replace"), "{property}: replace");
        assert_eq!(composed(&mut h, under, property, value, "add"), add, "{under}; add {value}");
        assert_eq!(composed(&mut h, under, property, value, "accumulate"), accumulate, "{under}; accumulate {value}");
    }
    // The colors add with the alpha multiplied in.
    assert_eq!(composed(&mut h, "background-color: rgba(255, 0, 0, 0.5)", "background-color", "rgba(0, 0, 255, 0.5)", "add"), "rgb(128, 0, 128)");
    assert_eq!(composed(&mut h, "background-color: rgba(200, 0, 0, 0.5)", "background-color", "rgba(0, 100, 0, 0.25)", "add"), "rgba(133, 33, 0, 0.753)");
}

/// The computed value of `property` of `#a` at the middle of the third iteration of an animation with
/// `iterationComposite: 'accumulate'`.
fn third(h: &mut Harness, keyframes: &str, property: &str) -> String {
    eval(h, &format!("{{ {A} a.getAnimations().forEach((n) => n.cancel()); const n = a.animate({keyframes}, {{ duration: 100, iterations: 4, iterationComposite: 'accumulate', fill: 'both' }}); n.pause(); n.currentTime = 250; }} 0"));
    h.page.pump();
    computed(h, "a", property)
}

#[test]
fn iteration_composite_adds_the_last_keyframe_for_each_iteration() {
    let mut h = page("<div id=a></div>");
    let out = json(
        &mut h,
        &format!(
            "{A} const fails = (f) => {{ try {{ f(); return 'no error'; }} catch (e) {{ return e.name; }} }};
             window.x = a.animate({{ marginLeft: ['0px', '10px'] }}, {{ duration: 100, iterations: 4, iterationComposite: 'accumulate', fill: 'both' }}); x.pause(); x.currentTime = 250;
             const e = new KeyframeEffect(a, [], {{ iterationComposite: 'accumulate' }});
             return [x.effect.iterationComposite, new KeyframeEffect(a, []).iterationComposite, e.iterationComposite, new KeyframeEffect(e).iterationComposite,
               fails(() => a.animate([], {{ iterationComposite: 'add' }})), fails(() => new KeyframeEffect(a, [], {{ iterationComposite: 'no' }})),
               (e.iterationComposite = 'nothing', e.iterationComposite), (e.iterationComposite = 'replace', e.iterationComposite), 'iterationComposite' in KeyframeEffect.prototype]"
        ),
    );
    assert_eq!(out, r#"["accumulate","replace","accumulate","accumulate","TypeError","TypeError","accumulate","replace",true]"#);
    h.page.pump();
    // The third iteration at its middle: 5px, and two times the 10px of the last keyframe.
    assert_eq!(h.rect("a").x, 25.0);
    eval(&mut h, "x.currentTime = 50");
    h.page.pump();
    assert_eq!(h.rect("a").x, 5.0);
    eval(&mut h, "x.currentTime = 400");
    h.page.pump();
    assert_eq!(h.rect("a").x, 40.0);
    eval(&mut h, "x.currentTime = 250; x.effect.iterationComposite = 'replace'");
    h.page.pump();
    assert_eq!(h.rect("a").x, 5.0);
    eval(&mut h, "x.effect.iterationComposite = 'accumulate'; x.effect.updateTiming({ direction: 'alternate' }); x.currentTime = 175");
    h.page.pump();
    // The second iteration goes back: its progress is 0.25.
    assert_eq!(h.rect("a").x, 12.5);
    // The other kinds of value.
    assert_eq!(third(&mut h, "{ opacity: [0, 0.2] }", "opacity"), "0.5");
    assert_eq!(third(&mut h, "{ backgroundColor: ['rgb(0, 0, 0)', 'rgb(10, 20, 30)'] }", "background-color"), "rgb(25, 50, 75)");
    assert_eq!(third(&mut h, "{ transform: ['translate(0px) scale(1)', 'translate(10px) scale(2)'] }", "transform"), "matrix(3.5, 0, 0, 3.5, 25, 0)");
    assert_eq!(third(&mut h, "{ scale: ['1', '2'] }", "scale"), "3.5");
    assert_eq!(third(&mut h, "{ filter: ['blur(0px)', 'blur(2px)'] }", "filter"), "blur(5px)");
    assert_eq!(third(&mut h, "{ boxShadow: ['0px 0px 0px 0px rgb(0, 0, 0)', '2px 2px 0px 0px rgb(10, 0, 0)'] }", "box-shadow"), "rgb(25, 0, 0) 5px 5px 0px 0px");
    // A value without a sum does not change with the iteration.
    assert_eq!(third(&mut h, "{ visibility: ['hidden', 'visible'] }", "visibility"), "visible");
    // The length of the last keyframe adds only to a keyframe that has a length.
    assert_eq!(third(&mut h, "{ width: ['auto', '50px'] }", "width"), "150px");
    assert_eq!(third(&mut h, "{ textAlign: ['left', 'right'] }", "text-align"), "right");
    // The keyframe at the end is missing: the underlying value is the value of the last keyframe.
    eval(&mut h, "document.getElementById('a').style.marginLeft = '7px'");
    assert_eq!(third(&mut h, "[{ marginLeft: '1px', offset: 0 }]", "margin-left"), "18px");
    // With `add`, the underlying value counts one time, and the last keyframe counts for each iteration.
    eval(&mut h, "window.a = document.getElementById('a'); a.getAnimations().forEach((n) => n.cancel()); window.y = a.animate({ marginLeft: ['0px', '10px'] }, { duration: 100, iterations: 4, iterationComposite: 'accumulate', composite: 'add', fill: 'both' }); y.pause(); y.currentTime = 250;");
    h.page.pump();
    assert_eq!(h.rect("a").x, 32.0);
    // A very large number of iterations needs no loop.
    eval(&mut h, "y.cancel(); window.z = a.animate({ marginLeft: ['0px', '0.01px'] }, { duration: 1, iterations: 1e12, iterationComposite: 'accumulate', fill: 'both' }); z.pause(); z.currentTime = 1e9 + 0.5;");
    h.page.pump();
    assert_eq!(computed(&mut h, "a", "margin-left"), "1e+07px");
    h.page.check_incremental().unwrap();
}

/// An element of a document that left its frame has the functions of the realm of that document. The document has
/// no animator: `animate` throws, and the reason is not the limit of the animations.
#[test]
fn animate_in_a_document_that_left_its_frame_throws_an_invalid_state_error() {
    let mut h = page("<iframe id=f srcdoc='<p>frame</p>'></iframe>");
    h.settle();
    step(&mut h, 20.0);
    assert_eq!(eval(&mut h, "var f = document.getElementById('f'), e = f.contentDocument.querySelector('p'); e.animate([{ opacity: 0 }, { opacity: 1 }], 1000).playState"), "running");
    eval(&mut h, "document.body.appendChild(e); f.remove(); 0");
    h.settle();
    step(&mut h, 20.0);
    assert_eq!(eval(&mut h, "var out; try { e.animate([{ opacity: 0 }, { opacity: 1 }], 1000); out = 'no error'; } catch (x) { out = x.name; } out"), "InvalidStateError");
}
