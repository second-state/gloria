//! Tests of transitions and animations. A `ManualClock` gives the time, so each value is exact.

mod common;

use common::*;
use gloria::host::{FixedText, FontId, FontMetrics, FontQuery, ManualClock, ScriptedNetwork, TextHost};
use gloria::page::{Hosts, Page, Pump, Viewport};
use gloria::paint::DisplayItem;
use std::cell::Cell;
use std::rc::Rc;

const BASE: &str = "<!doctype html><style>html,body{margin:0}</style>";

fn page(html: &str) -> Harness {
    harness(&format!("{BASE}{html}"))
}

/// Moves the clock and pumps one time.
fn step(h: &mut Harness, ms: f64) -> Pump {
    h.clock.advance(ms);
    h.page.pump()
}

fn eval(h: &mut Harness, js: &str) -> String {
    h.page.eval(js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

fn computed(h: &mut Harness, id: &str, property: &str) -> String {
    eval(h, &format!("getComputedStyle(document.getElementById('{id}')).getPropertyValue('{property}')"))
}

fn number(h: &mut Harness, id: &str, property: &str) -> f32 {
    computed(h, id, property).trim_end_matches("px").parse().expect("a number")
}

/// The time of the next frame that the page asks for. The effects sample at the clock of the scripts, whose steps
/// of 0.1 ms have edges that move by up to 0.1 ms (`script_time`): the time is within 0.2 ms of the time of a
/// clock without steps.
#[track_caller]
fn assert_wake(next: Option<f64>, want: f64, why: &str) {
    let got = next.unwrap_or_else(|| panic!("no next frame; {why}"));
    assert!((got - want).abs() < 0.2, "{got} is not {want}; {why}");
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

fn opacities(h: &Harness) -> Vec<f32> {
    h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::PushOpacity { opacity, .. } = i { Some(*opacity) } else { None }).collect()
}

fn matrices(h: &Harness) -> Vec<[f32; 6]> {
    h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::PushTransform { matrix } = i { Some(*matrix) } else { None }).collect()
}

/// The script that records each event of a transition or an animation in `window.log`.
const LOG: &str = "<script>window.log = [];
for (const type of ['transitionrun', 'transitionstart', 'transitionend', 'transitioncancel', 'animationstart', 'animationiteration', 'animationend', 'animationcancel'])
  document.addEventListener(type, (e) => log.push(e.type + ' ' + (e.propertyName || e.animationName) + ' ' + e.elapsedTime + ' ' + e.target.id));
</script>";

fn log(h: &mut Harness) -> Vec<String> {
    let text = eval(h, "(() => { const out = log.join('|'); log.length = 0; return out; })()");
    text.split('|').filter(|s| !s.is_empty()).map(str::to_string).collect()
}

#[test]
fn a_linear_transition_of_width_follows_the_clock() {
    let mut h = page("<style>#a{width:100px;height:20px;transition:width 1s linear}#a.big{width:300px}</style><div id=a></div>");
    assert_eq!(h.page.pump().next_timer, None, "a page without an effect does not ask for a frame");
    eval(&mut h, "document.getElementById('a').className = 'big'");
    let pump = h.page.pump();
    assert_wake(pump.next_timer, 16.0, "");
    assert_eq!(h.rect("a").width, 100.0);
    let pump = step(&mut h, 500.0);
    assert!(pump.needs_paint);
    assert_wake(pump.next_timer, 516.0, "");
    assert_eq!(h.rect("a").width, 200.0);
    assert_eq!(computed(&mut h, "a", "width"), "200px");
    assert!(h.page.dump_layout().contains("<div#a> 0,0 200x20"), "{}", h.page.dump_layout());
    step(&mut h, 250.0);
    assert_eq!(h.rect("a").width, 250.0);
    let pump = step(&mut h, 250.0);
    assert_eq!(h.rect("a").width, 300.0);
    assert_eq!(pump.next_timer, None, "the page asks for no frame after the end");
    let pump = step(&mut h, 100.0);
    assert!(!pump.needs_paint);
    assert_eq!(h.rect("a").width, 300.0);
}

#[test]
fn the_ease_timing_function_is_a_cubic_bezier_curve() {
    use gloria::animate::ease;
    use gloria::style::{Easing, StepPosition};
    assert!((ease(&Easing::EASE, 0.5) - 0.8024).abs() < 0.0001, "{}", ease(&Easing::EASE, 0.5));
    assert!((ease(&Easing::CubicBezier(0.42, 0.0, 1.0, 1.0), 0.5) - 0.3154).abs() < 0.0001);
    assert!((ease(&Easing::CubicBezier(0.42, 0.0, 0.58, 1.0), 0.5) - 0.5).abs() < 0.0001);
    assert_eq!(ease(&Easing::Linear, 0.3), 0.3);
    assert_eq!(ease(&Easing::Steps(4, StepPosition::End), 0.6), 0.5);
    assert_eq!(ease(&Easing::Steps(4, StepPosition::Start), 0.6), 0.75);
    assert_eq!(ease(&Easing::Steps(1, StepPosition::End), 0.99), 0.0);
    assert_eq!(ease(&Easing::Steps(1, StepPosition::End), 1.0), 1.0);
    assert_eq!(ease(&Easing::Steps(1, StepPosition::Start), 0.0), 1.0);
    assert_eq!(ease(&Easing::Steps(3, StepPosition::None), 0.5), 0.5);
    assert_eq!(ease(&Easing::Steps(3, StepPosition::Both), 0.5), 0.5);

    // The default timing function of a transition is `ease`.
    let mut h = page("<style>#a{width:100px;height:20px;opacity:1;transition:opacity 1s}#a.on{opacity:0}</style><div id=a></div>");
    eval(&mut h, "document.getElementById('a').className = 'on'");
    h.page.pump();
    step(&mut h, 500.0);
    assert!(near(number(&mut h, "a", "opacity"), 0.1976), "{}", computed(&mut h, "a", "opacity"));
    assert!(near(opacities(&h)[0], 0.1976));
}

#[test]
fn a_transition_has_a_delay_and_a_list_of_properties() {
    let mut h = page(
        "<style>#a{width:100px;height:20px;opacity:1;margin-left:0;transition:width 1s linear 500ms, opacity 2s linear, margin 1s steps(2)}
        #a.on{width:200px;opacity:0;margin-left:100px}</style><div id=a></div>",
    );
    eval(&mut h, "document.getElementById('a').className = 'on'");
    h.page.pump();
    step(&mut h, 250.0);
    // The width waits for its delay. The margin is a longhand of the shorthand in the list.
    assert_eq!(h.rect("a").width, 100.0);
    assert_eq!(h.rect("a").x, 0.0);
    assert!(near(number(&mut h, "a", "opacity"), 0.875));
    step(&mut h, 750.0);
    assert_eq!(h.rect("a").width, 150.0);
    assert_eq!(h.rect("a").x, 100.0);
    assert!(near(number(&mut h, "a", "opacity"), 0.5));
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 200.0);
    let pump = step(&mut h, 500.0);
    assert_eq!(number(&mut h, "a", "opacity"), 0.0);
    assert_eq!(pump.next_timer, None);

    // In the delay the page asks for the time at which the delay ends, not for each frame.
    let mut h = page("<style>#a{width:100px;height:20px;transition:all 1s linear 2s}#a.on{width:200px}</style><div id=a></div>");
    eval(&mut h, "document.getElementById('a').className = 'on'");
    assert_wake(h.page.pump().next_timer, 2000.0, "");
    assert_wake(step(&mut h, 2500.0).next_timer, 2516.0, "");
    assert_eq!(h.rect("a").width, 150.0);
}

#[test]
fn a_transition_that_goes_back_starts_from_the_current_value() {
    let mut h = page(&format!("{LOG}<style>#a{{width:100px;height:20px;transition:width 1s linear}}#a.big{{width:300px}}</style><div id=a></div>"));
    eval(&mut h, "document.getElementById('a').className = 'big'");
    h.page.pump();
    step(&mut h, 400.0);
    assert_eq!(h.rect("a").width, 180.0);
    eval(&mut h, "document.getElementById('a').className = ''");
    h.page.pump();
    assert_eq!(h.rect("a").width, 180.0);
    // The way back has the length of the part that the first transition did: 400 ms.
    step(&mut h, 200.0);
    assert_eq!(h.rect("a").width, 140.0);
    let pump = step(&mut h, 200.0);
    assert_eq!(h.rect("a").width, 100.0);
    assert_eq!(pump.next_timer, None);
    assert_eq!(
        log(&mut h),
        ["transitionrun width 0 a", "transitionstart width 0 a", "transitioncancel width 0.4 a", "transitionrun width 0 a", "transitionstart width 0 a", "transitionend width 0.4 a"]
    );

    // A new end value in the middle of a transition: the new transition starts from the value of now.
    let mut h = page("<style>#a{width:100px;height:20px;transition:width 1s linear}</style><div id=a></div>");
    eval(&mut h, "document.getElementById('a').style.width = '300px'");
    h.page.pump();
    step(&mut h, 500.0);
    eval(&mut h, "document.getElementById('a').style.width = '400px'");
    h.page.pump();
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 300.0);
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 400.0);
}

#[test]
fn hover_starts_a_transition_of_a_color() {
    let mut h = page(
        "<style>#b{width:100px;height:40px;background-color:rgb(255,0,0);color:rgb(0,0,0);transition:background-color 1s linear, color 1s linear}
        #b:hover{background-color:rgb(0,0,255);color:rgb(200,100,40)}</style><div id=b>x</div>",
    );
    h.moved(50.0, 20.0);
    assert_eq!(computed(&mut h, "b", "background-color"), "rgb(255, 0, 0)");
    step(&mut h, 250.0);
    assert_eq!(computed(&mut h, "b", "background-color"), "rgb(191, 0, 64)");
    assert_eq!(computed(&mut h, "b", "color"), "rgb(50, 25, 10)");
    let rects: Vec<_> = h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Rect { color, .. } = i { Some((color.r, color.g, color.b)) } else { None }).collect();
    assert!(rects.contains(&(191, 0, 64)), "{rects:?}");
    // The pointer leaves in the middle: the colors go back.
    h.moved(300.0, 200.0);
    step(&mut h, 250.0);
    assert_eq!(computed(&mut h, "b", "background-color"), "rgb(255, 0, 0)");
    assert_eq!(computed(&mut h, "b", "color"), "rgb(0, 0, 0)");
}

#[test]
fn the_properties_of_columns_are_interpolated() {
    let mut h = page(
        "<style>#m{column-count:1;column-gap:0;column-rule:2px solid rgb(0, 0, 0);transition:all 1s linear}
        #m.on{column-count:5;column-gap:40px;column-rule:10px solid rgb(200, 100, 0)}
        #w{column-width:100px;transition:column-width 1s linear}#w.on{column-width:300px}
        #n{column-count:auto;column-width:50px;transition:column-count 1s linear}#n.on{column-count:4}</style>
        <div id=m><div style='height:20px'></div></div><div id=w></div><div id=n></div>",
    );
    eval(&mut h, "for (const id of ['m', 'w', 'n']) document.getElementById(id).className = 'on'");
    h.page.pump();
    step(&mut h, 500.0);
    // The count is an integer: 3 at the middle.
    assert_eq!(computed(&mut h, "m", "column-count"), "3");
    assert_eq!(computed(&mut h, "m", "column-gap"), "20px");
    assert_eq!(computed(&mut h, "m", "column-rule-width"), "6px");
    assert_eq!(computed(&mut h, "m", "column-rule-color"), "rgb(100, 50, 0)");
    assert_eq!(computed(&mut h, "w", "column-width"), "200px");
    // `auto` has no value between it and a number: the value changes at once.
    assert_eq!(computed(&mut h, "n", "column-count"), "4");
    // The layout has the three columns of the middle: 20 pixels of content in parts of 6.67 pixels.
    assert_eq!(h.page.dump_layout().lines().filter(|l| l.contains("<div> ") && l.ends_with(" 120x6.67")).count(), 3, "{}", h.page.dump_layout());
    step(&mut h, 500.0);
    assert_eq!(computed(&mut h, "m", "column-count"), "5");
}

#[test]
fn values_without_a_middle_do_not_make_a_transition() {
    let mut h = page(
        "<style>#a{width:auto;height:20px;visibility:visible;text-align:left;transition:all 1s linear}
        #a.on{width:200px;visibility:hidden;text-align:right}</style><div id=a></div>",
    );
    eval(&mut h, "document.getElementById('a').className = 'on'");
    h.page.pump();
    // `auto` has no middle, and `text-align` has no values between its keywords: they change at once.
    assert_eq!(h.rect("a").width, 200.0);
    assert_eq!(computed(&mut h, "a", "text-align"), "right");
    // `visibility` stays `visible` to the end.
    step(&mut h, 900.0);
    assert_eq!(computed(&mut h, "a", "visibility"), "visible");
    step(&mut h, 100.0);
    assert_eq!(computed(&mut h, "a", "visibility"), "hidden");
}

#[test]
fn a_transform_is_interpolated() {
    let mut h = page(
        "<style>#a{width:100px;height:100px;transition:transform 1s linear}#a.r{transform:rotate(90deg)}
        #b{width:100px;height:100px;transform:translate(10px,0) scale(1);transition:transform 1s linear}#b.r{transform:translate(110px,0) scale(3)}
        #c{width:100px;height:100px;transform:scale(2);transition:transform 1s linear}#c.r{transform:rotate(90deg) translate(40px,0)}</style>
        <div id=a></div><div id=b></div><div id=c></div>",
    );
    eval(&mut h, "for (const el of document.querySelectorAll('div')) el.className = 'r'");
    h.page.pump();
    step(&mut h, 500.0);
    let m = matrices(&h);
    assert_eq!(m.len(), 3);
    // `none` to `rotate(90deg)`: 45 degrees.
    let half = std::f32::consts::FRAC_1_SQRT_2;
    assert!(near(m[0][0], half) && near(m[0][1], half) && near(m[0][2], -half) && near(m[0][3], half), "{:?}", m[0]);
    // Two lists with the same functions: each function is interpolated. The origin is the middle of the box.
    assert!(near(m[1][0], 2.0) && near(m[1][3], 2.0), "{:?}", m[1]);
    assert!(near(m[1][4], 60.0 - 50.0), "{:?}", m[1]);
    // Two lists with different functions: the matrices are interpolated. The rotation is 45 degrees and the
    // scale is 1.5.
    assert!(near(m[2][0], 1.5 * half) && near(m[2][1], 1.5 * half), "{:?}", m[2]);
    step(&mut h, 500.0);
    let m = matrices(&h);
    assert!(near(m[2][0], 0.0) && near(m[2][1], 1.0), "{:?}", m[2]);
}

#[test]
fn an_animation_runs_its_keyframes() {
    let mut h = page(&format!(
        "{LOG}<style>@keyframes grow {{ from {{ width: 100px }} to {{ width: 300px }} }}
        #a{{height:20px;width:50px;animation:grow 1s linear 500ms 2 alternate both}}</style><div id=a></div>"
    ));
    // The delay, with `backwards`: the value of the first keyframe.
    assert_eq!(h.rect("a").width, 100.0);
    assert_wake(h.page.pump().next_timer, 500.0, "");
    assert_wake(step(&mut h, 500.0).next_timer, 516.0, "");
    assert_eq!(h.rect("a").width, 100.0);
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 200.0);
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 300.0);
    // The second iteration goes back.
    step(&mut h, 250.0);
    assert_eq!(h.rect("a").width, 250.0);
    step(&mut h, 250.0);
    assert_eq!(h.rect("a").width, 200.0);
    let pump = step(&mut h, 500.0);
    // The end, with `forwards`: the value at the end of the last iteration.
    assert_eq!(h.rect("a").width, 100.0);
    assert_eq!(pump.next_timer, None);
    step(&mut h, 5000.0);
    assert_eq!(h.rect("a").width, 100.0);
    assert_eq!(log(&mut h), ["animationstart grow 0 a", "animationiteration grow 1 a", "animationend grow 2 a"]);
}

#[test]
fn an_animation_without_a_fill_mode_shows_only_while_it_runs() {
    let mut h = page(
        "<style>@-webkit-keyframes grow { 0% { width: 100px } 100% { width: 300px } }
        #a{height:20px;width:50px;-webkit-animation:grow 1s linear 500ms}</style><div id=a></div>",
    );
    assert_eq!(h.rect("a").width, 50.0);
    step(&mut h, 1000.0);
    assert_eq!(h.rect("a").width, 200.0);
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 50.0);
}

#[test]
fn a_keyframe_that_is_missing_uses_the_value_of_the_style() {
    let mut h = page(
        "<style>@keyframes bump { 50% { width: 300px } }
        @keyframes hold { from { margin-left: 0; animation-timing-function: step-end } 50% { margin-left: 100px } to { margin-left: 200px } }
        #a{height:20px;width:100px;animation:bump 1s linear, hold 1s linear}</style><div id=a></div>",
    );
    step(&mut h, 250.0);
    assert_eq!(h.rect("a").width, 200.0);
    // The timing function of the first keyframe holds the value to the second keyframe.
    assert_eq!(h.rect("a").x, 0.0);
    step(&mut h, 250.0);
    assert_eq!(h.rect("a").width, 300.0);
    assert_eq!(h.rect("a").x, 100.0);
    step(&mut h, 250.0);
    assert_eq!(h.rect("a").width, 200.0);
    assert_eq!(h.rect("a").x, 150.0);
}

#[test]
fn the_timing_of_an_animation() {
    // A negative delay starts in the middle.
    let mut h = page(&format!(
        "{LOG}<style>@keyframes grow {{ from {{ width: 100px }} to {{ width: 300px }} }}
        div{{height:20px;width:50px}}
        #a{{animation:grow 1s linear -500ms}}
        #b{{animation:grow 1s linear 1.5 forwards}}
        #c{{animation:grow 1s linear infinite reverse}}
        #d{{animation:grow 1s steps(2, jump-start) infinite alternate-reverse}}</style>
        <div id=a></div><div id=b></div><div id=c></div><div id=d></div>"
    ));
    assert_eq!(h.rect("a").width, 200.0);
    assert_eq!(h.rect("c").width, 300.0);
    assert_eq!(log(&mut h)[0], "animationstart grow 0.5 a");
    step(&mut h, 250.0);
    assert_eq!(h.rect("a").width, 250.0);
    assert_eq!(h.rect("b").width, 150.0);
    assert_eq!(h.rect("c").width, 250.0);
    // `alternate-reverse` goes back first: the progress is 0.75, and the first step of two is at once.
    assert_eq!(h.rect("d").width, 300.0);
    step(&mut h, 1000.0);
    assert_eq!(h.rect("a").width, 50.0);
    assert_eq!(h.rect("b").width, 150.0);
    assert_eq!(h.rect("c").width, 250.0);
    assert_eq!(h.rect("d").width, 200.0);
    let pump = step(&mut h, 1000.0);
    // A count of 1.5 ends in the middle of the second iteration.
    assert_eq!(h.rect("b").width, 200.0);
    assert_eq!(h.rect("c").width, 250.0);
    assert_wake(pump.next_timer, 2266.0, "an animation without an end asks for each frame");
    let events = log(&mut h);
    assert!(events.contains(&"animationend grow 1 a".to_string()), "{events:?}");
    assert!(events.contains(&"animationend grow 1.5 b".to_string()), "{events:?}");
    assert!(events.contains(&"animationiteration grow 2 c".to_string()), "{events:?}");
}

#[test]
fn a_paused_animation_keeps_its_value() {
    let mut h = page(
        "<style>@keyframes grow { from { width: 100px } to { width: 300px } }
        #a{height:20px;width:50px;animation:grow 1s linear}</style><div id=a></div>",
    );
    step(&mut h, 250.0);
    assert_eq!(h.rect("a").width, 150.0);
    eval(&mut h, "document.getElementById('a').style.animationPlayState = 'paused'");
    h.page.pump();
    let pump = step(&mut h, 1000.0);
    assert_eq!(h.rect("a").width, 150.0);
    assert_eq!(pump.next_timer, None, "a paused animation asks for no frame");
    eval(&mut h, "document.getElementById('a').style.animationPlayState = 'running'");
    h.page.pump();
    step(&mut h, 250.0);
    assert_eq!(h.rect("a").width, 200.0);
    // Without the name the animation stops, and it tells the page.
    eval(&mut h, "window.got = ''; document.addEventListener('animationcancel', (e) => { got = e.animationName + ' ' + e.elapsedTime; });
        document.getElementById('a').style.animationName = 'none'");
    h.page.pump();
    assert_eq!(h.rect("a").width, 50.0);
    assert_eq!(eval(&mut h, "got"), "grow 0.5");
}

#[test]
fn an_animation_changes_opacity_transform_and_keywords() {
    let mut h = page(
        "<style>@keyframes spin { to { transform: rotate(360deg) } }
        @keyframes pulse { from { opacity: 1 } 50% { opacity: 0.2 } to { opacity: 1 } }
        @keyframes side { from { text-align: left; visibility: hidden } to { text-align: right; visibility: visible } }
        div{width:100px;height:100px}
        #a{animation:spin 1s linear infinite}
        #b{animation:pulse 2s linear infinite}
        #c{animation:side 1s linear both}</style>
        <div id=a></div><div id=b></div><div id=c></div>",
    );
    step(&mut h, 250.0);
    let m = matrices(&h)[0];
    assert!(near(m[0], 0.0) && near(m[1], 1.0) && near(m[2], -1.0) && near(m[3], 0.0), "{m:?}");
    assert!(near(opacities(&h)[0], 0.8));
    assert_eq!(computed(&mut h, "c", "text-align"), "left");
    assert_eq!(computed(&mut h, "c", "visibility"), "visible");
    step(&mut h, 500.0);
    let m = matrices(&h)[0];
    assert!(near(m[0], 0.0) && near(m[1], -1.0), "{m:?}");
    assert!(near(opacities(&h)[0], 0.4));
    // A keyword changes at the middle.
    assert_eq!(computed(&mut h, "c", "text-align"), "right");
}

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
fn an_effect_of_paint_properties_does_not_run_layout() {
    let count = Rc::new(Cell::new(0));
    let clock = ManualClock::new();
    let hosts = Hosts { text: Box::new(CountingText(FixedText::new(), count.clone())), network: Box::new(ScriptedNetwork::new()), clock: Box::new(clock.clone()), entropy: Box::new(gloria::host::TestEntropy::new()) };
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    page.load_html(
        "<!doctype html><style>@keyframes spin { to { transform: rotate(360deg) } }
        @keyframes pulse { to { opacity: 0; background-color: blue; border-color: red; box-shadow: 0 0 10px black } }
        @keyframes grow { to { width: 300px } }
        #a{width:100px;animation:spin 1s linear infinite}
        #b{width:100px;border:2px solid green;animation:pulse 1s linear infinite}
        #c{width:100px}
        #c.on{animation:grow 1s linear infinite}</style>
        <div id=a>some text</div><div id=b>more text</div><div id=c>the last text</div>",
        "http://portal.test/",
    );
    page.pump();
    let before = count.get();
    assert!(before > 0);
    let list = |page: &Page| format!("{:?}", page.display_list().items);
    for _ in 0..4 {
        let old = list(&page);
        clock.advance(100.0);
        assert!(page.pump().needs_paint);
        assert_ne!(old, list(&page), "the display list has the new values");
    }
    assert_eq!(count.get(), before, "layout did not run");
    // An animation of the width needs layout.
    page.eval("document.getElementById('c').className = 'on'").expect("the script runs");
    page.pump();
    let before = count.get();
    clock.advance(100.0);
    page.pump();
    assert!(count.get() > before);
}

#[test]
fn the_events_of_a_transition_have_the_property_and_the_time() {
    let mut h = page(
        "<style>#a{width:100px;height:20px;opacity:1;transition:width 1s linear 500ms, opacity 500ms linear}#a.on{width:200px;opacity:0.5}</style>
        <div id=a ontransitionend=\"window.attr = (window.attr || '') + event.propertyName + ' '\"></div>
        <script>window.log = [];
        const a = document.getElementById('a');
        for (const type of ['transitionrun', 'transitionstart', 'transitionend'])
          a.addEventListener(type, (e) => log.push(e.type + ' ' + e.propertyName + ' ' + e.elapsedTime + ' ' + e.bubbles + ' ' + (e instanceof TransitionEvent)));
        a.ontransitionstart = (e) => { window.prop = e.propertyName; };
        </script>",
    );
    eval(&mut h, "a.className = 'on'");
    h.page.pump();
    assert_eq!(log(&mut h), ["transitionrun opacity 0 true true", "transitionstart opacity 0 true true", "transitionrun width 0 true true"]);
    step(&mut h, 500.0);
    assert_eq!(log(&mut h), ["transitionend opacity 0.5 true true", "transitionstart width 0 true true"]);
    step(&mut h, 1000.0);
    assert_eq!(log(&mut h), ["transitionend width 1 true true"]);
    assert_eq!(eval(&mut h, "attr + prop"), "opacity width width");
    assert_eq!(
        eval(&mut h, "const e = new AnimationEvent('animationend', { animationName: 'x', elapsedTime: 2 }); [e.animationName, e.elapsedTime, e.pseudoElement, 'onanimationend' in a, 'animate' in a]"),
        "x,2,,true,true"
    );
}

#[test]
fn an_event_listener_can_start_the_next_effect() {
    let mut h = page(
        "<style>#a{width:100px;height:20px;transition:width 1s linear}#a.on{width:200px}#a.back{width:100px}</style><div id=a></div>
        <script>const a = document.getElementById('a'); a.addEventListener('transitionend', () => { a.className = 'back'; });</script>",
    );
    eval(&mut h, "a.className = 'on'");
    h.page.pump();
    let pump = step(&mut h, 1000.0);
    // The listener changed the class in this `pump`: the way back starts, and the page asks for a frame.
    assert_eq!(h.rect("a").width, 200.0);
    assert_wake(pump.next_timer, 1016.0, "");
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 150.0);
}

#[test]
fn a_change_of_the_document_at_the_end_of_a_transition_starts_no_transition() {
    let mut h = page("<style>#a{width:100px;height:20px;transition:width 1s linear}#a.big{width:300px}</style><div id=a></div><p id=p>");
    eval(&mut h, "document.getElementById('a').className = 'big'");
    h.page.pump();
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 200.0);
    // The cascade runs in the `pump` in which the transition ends. The slot has the value of the last frame, but
    // the style before the change is the style of the cascade.
    eval(&mut h, "document.getElementById('p').className = 'other'");
    let pump = step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 300.0);
    assert_eq!(pump.next_timer, None);
    // The same in the middle: the transition goes on.
    eval(&mut h, "document.getElementById('a').className = ''");
    h.page.pump();
    eval(&mut h, "document.getElementById('p').className = ''");
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 200.0);
    eval(&mut h, "document.getElementById('p').className = 'other'");
    step(&mut h, 250.0);
    assert_eq!(h.rect("a").width, 150.0);
}

#[test]
fn an_element_without_a_box_has_no_effect() {
    let mut h = page(
        "<style>@keyframes grow { from { width: 100px } to { width: 300px } }
        #a{height:20px;width:50px;animation:grow 1s linear infinite}</style><div id=a></div>",
    );
    step(&mut h, 250.0);
    eval(&mut h, "document.getElementById('a').style.display = 'none'");
    assert_eq!(h.page.pump().next_timer, None);
    // The animation starts again when the element gets a box.
    eval(&mut h, "document.getElementById('a').style.display = ''");
    h.page.pump();
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 200.0);
    // An element that a script removes takes its animation with it.
    eval(&mut h, "document.getElementById('a').remove()");
    assert_eq!(h.page.pump().next_timer, None);
    h.page.gc();
    assert_eq!(step(&mut h, 100.0).next_timer, None);
}

#[test]
fn the_page_tells_media_queries_that_the_user_wants_less_motion() {
    let mut h = page(
        "<style>@keyframes grow { from { width: 100px } to { width: 300px } }
        #a{height:20px;width:50px;animation:grow 1s linear infinite}
        @media (prefers-reduced-motion: reduce) { #a { animation: none } }</style><div id=a></div>",
    );
    let query = "[matchMedia('(prefers-reduced-motion: reduce)').matches, matchMedia('(prefers-reduced-motion: no-preference)').matches, matchMedia('(prefers-reduced-motion)').matches]";
    assert_eq!(eval(&mut h, query), "false,true,false");
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 200.0);
    h.page.set_reduced_motion(true);
    let pump = h.page.pump();
    assert_eq!(eval(&mut h, query), "true,false,true");
    assert_eq!(h.rect("a").width, 50.0);
    assert_eq!(pump.next_timer, None);
}

#[test]
fn supports_is_true_for_transitions_and_animations() {
    let mut h = page("<div id=a></div>");
    assert_eq!(
        eval(
            &mut h,
            "[CSS.supports('transition', 'width 1s'), CSS.supports('animation', 'spin 1s linear infinite'), CSS.supports('transition-timing-function', 'cubic-bezier(0.1, 0.7, 1, 0.1)'),
              CSS.supports('animation-timing-function', 'linear(0, 0.5, 1)'), CSS.supports('-webkit-animation-name', 'spin'), 'animate' in document.body]"
        ),
        "true,true,true,true,true,true"
    );
}

/// A box with a content of 200 by 100 pixels. The class `open` changes its size.
fn sized(style: &str, open: &str) -> Harness {
    page(&format!(
        "<style>#a{{overflow:hidden;transition:width 1s linear,height 1s linear;{style}}}#a.open{{{open}}}#c{{width:200px;height:100px}}</style>\
         <div id=w style='width:400px'><div id=a><div id=c></div></div></div>"
    ))
}

fn open(h: &mut Harness) {
    eval(h, "document.getElementById('a').className = 'open'");
    h.page.pump();
}

#[test]
fn interpolate_size_gives_a_transition_between_a_length_and_a_keyword() {
    // CSS Values 5, section 11: with `allow-keywords`, `auto` is `calc-size(auto, size)`.
    let mut h = sized("height:20px;interpolate-size:allow-keywords", "height:auto");
    open(&mut h);
    assert_eq!(h.rect("a").height, 20.0);
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").height, 60.0);
    assert_eq!(computed(&mut h, "a", "height"), "60px");
    step(&mut h, 250.0);
    assert_eq!(h.rect("a").height, 80.0);
    step(&mut h, 250.0);
    assert_eq!(h.rect("a").height, 100.0);
    assert_eq!(h.page.pump().next_timer, None);
    // The way back starts from `auto`.
    eval(&mut h, "document.getElementById('a').className = ''");
    h.page.pump();
    assert_eq!(h.rect("a").height, 100.0);
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").height, 60.0);
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").height, 20.0);

    // The width of a block: `auto` is the width of the containing block.
    let mut h = sized("width:100px;interpolate-size:allow-keywords", "width:auto");
    open(&mut h);
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 250.0);
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 400.0);
    // The content keywords.
    for (keyword, middle, end) in [("min-content", 100.0, 200.0), ("max-content", 100.0, 200.0), ("fit-content", 100.0, 200.0)] {
        let mut h = sized("width:0;interpolate-size:allow-keywords", &format!("width:{keyword}"));
        open(&mut h);
        assert_eq!(h.rect("a").width, 0.0, "{keyword}");
        step(&mut h, 500.0);
        assert_eq!(h.rect("a").width, middle, "{keyword}");
        step(&mut h, 500.0);
        assert_eq!(h.rect("a").width, end, "{keyword}");
    }
    // A percentage and a keyword.
    let mut h = sized("width:50%;interpolate-size:allow-keywords", "width:max-content");
    open(&mut h);
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 200.0);
}

#[test]
fn interpolate_size_is_inherited_and_numeric_only_is_the_initial_value() {
    // Without the property, the two values have no values between them: the height changes at once.
    let mut h = sized("height:20px", "height:auto");
    open(&mut h);
    assert_eq!(h.rect("a").height, 100.0);
    assert_eq!(h.page.pump().next_timer, None);
    assert_eq!(computed(&mut h, "a", "interpolate-size"), "numeric-only");
    // The property is inherited: the usual place for it is the root element.
    let mut h = page(
        "<style>:root{interpolate-size:allow-keywords}#a{height:0;overflow:hidden;transition:height 1s linear}#a.open{height:auto}#c{height:100px}</style>\
         <div id=a><div id=c></div></div>",
    );
    assert_eq!(computed(&mut h, "a", "interpolate-size"), "allow-keywords");
    open(&mut h);
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").height, 50.0);
    // Two keywords have no values between them.
    let mut h = sized("width:min-content;interpolate-size:allow-keywords", "width:auto");
    open(&mut h);
    assert_eq!(h.rect("a").width, 400.0);
    // `allow-keywords` does not change the other properties: `margin-left: auto` and a length do not interpolate.
    let mut h = page(
        "<style>#a{interpolate-size:allow-keywords;width:100px;height:10px;margin-left:0;transition:margin-left 1s linear}#a.open{margin-left:auto}</style>\
         <div style='width:400px'><div id=a></div></div>",
    );
    open(&mut h);
    assert_eq!(h.rect("a").x, 300.0);
}

#[test]
fn calc_size_interpolates_with_a_length_without_interpolate_size() {
    let mut h = sized("height:0", "height:calc-size(auto, size)");
    open(&mut h);
    assert_eq!(h.rect("a").height, 0.0);
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").height, 50.0);
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").height, 100.0);
    // Two values of `calc-size()` with the same basis.
    let mut h = sized("height:calc-size(auto, size * 0.5)", "height:calc-size(auto, size + 20px)");
    open(&mut h);
    assert_eq!(h.rect("a").height, 50.0);
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").height, 85.0);
    // Two different bases have no values between them.
    let mut h = sized("width:calc-size(min-content, size * 0.5)", "width:calc-size(auto, size)");
    open(&mut h);
    assert_eq!(h.rect("a").width, 400.0);
    // A keyword without `allow-keywords` does not interpolate with `calc-size()`.
    let mut h = sized("height:calc-size(auto, size * 0.5)", "height:auto");
    open(&mut h);
    assert_eq!(h.rect("a").height, 100.0);
}

#[test]
fn an_animation_reads_interpolate_size() {
    let mut h = page(
        "<style>@keyframes grow{from{height:0}to{height:auto}}\
         #a{overflow:hidden;interpolate-size:allow-keywords;animation:grow 1s linear both}#c{height:100px}</style>\
         <div id=a><div id=c></div></div>",
    );
    h.page.pump();
    assert_eq!(h.rect("a").height, 0.0);
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").height, 50.0);
    step(&mut h, 600.0);
    assert_eq!(h.rect("a").height, 100.0);
    // The events of a transition to a keyword.
    let mut h = page(&format!(
        "<style>#a{{height:0;overflow:hidden;interpolate-size:allow-keywords;transition:height 1s linear}}#a.open{{height:auto}}#c{{height:100px}}</style>\
         <div id=a><div id=c></div></div>{LOG}"
    ));
    open(&mut h);
    step(&mut h, 500.0);
    step(&mut h, 600.0);
    assert_eq!(log(&mut h), ["transitionrun height 0 a", "transitionstart height 0 a", "transitionend height 1 a"]);
}
