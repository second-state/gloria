//! Tests of discrete transitions and of `@starting-style` (CSS Transitions Level 2). A `ManualClock` gives the
//! time, so each value is exact.

mod common;

use common::*;
use gloria::page::Pump;

const BASE: &str = "<!doctype html><style>html,body{margin:0}</style>";

/// The script that records each event of a transition in `window.log`.
const LOG: &str = "<script>window.log = [];
for (const type of ['transitionrun', 'transitionstart', 'transitionend', 'transitioncancel'])
  document.addEventListener(type, (e) => log.push(e.type + ' ' + e.propertyName + ' ' + e.elapsedTime + ' ' + e.target.id));
</script>";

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

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

fn log(h: &mut Harness) -> Vec<String> {
    let text = eval(h, "(() => { const out = log.join('|'); log.length = 0; return out; })()");
    text.split('|').filter(|s| !s.is_empty()).map(str::to_string).collect()
}

fn set_class(h: &mut Harness, id: &str, class: &str) {
    eval(h, &format!("document.getElementById('{id}').className = '{class}'"));
}

fn has_box(h: &Harness, id: &str) -> bool {
    h.page.dump_layout().contains(&format!("#{id}>"))
}

#[test]
fn the_transition_shorthand_has_the_behavior() {
    let mut h = page(
        "<style>#a{transition: opacity 1s, display 2s allow-discrete, allow-discrete 1s width}
        #b{transition: all 1s; transition-behavior: allow-discrete, normal}
        #c{transition: 1s allow-discrete allow-discrete normal}</style><div id=a></div><div id=b></div><div id=c></div>",
    );
    assert_eq!(computed(&mut h, "a", "transition-behavior"), "normal, allow-discrete, allow-discrete");
    assert_eq!(computed(&mut h, "b", "transition-behavior"), "allow-discrete, normal");
    // An item has at most one behavior and one property: the declaration is dropped.
    assert_eq!(computed(&mut h, "c", "transition-behavior"), "normal");
    assert_eq!(
        eval(
            &mut h,
            "[CSS.supports('transition-behavior', 'allow-discrete'), CSS.supports('transition-behavior', 'normal, allow-discrete'),
              CSS.supports('transition', 'display 1s allow-discrete'), CSS.supports('transition-behavior', 'discrete'),
              CSS.supports('transition', '1s allow-discrete allow-discrete normal')]"
        ),
        "true,true,true,false,false"
    );
}

#[test]
fn a_discrete_property_changes_at_the_middle() {
    let mut h = page(&format!(
        "<style>#a{{width:100px;height:20px;float:left;transition:float 1s linear allow-discrete}}#a.on{{float:right}}
        #b{{width:100px;height:20px;float:left;clear:both;transition:float 1s linear}}#b.on{{float:right}}</style>
        <div id=a></div><div id=b></div>{LOG}"
    ));
    h.page.pump();
    set_class(&mut h, "a", "on");
    set_class(&mut h, "b", "on");
    h.page.pump();
    // Without `allow-discrete` the value changes immediately, and no transition starts.
    assert_eq!(h.rect("b").x, 300.0);
    assert_eq!(h.rect("a").x, 0.0);
    assert_eq!(log(&mut h), ["transitionrun float 0 a", "transitionstart float 0 a"]);
    step(&mut h, 499.0);
    assert_eq!(h.rect("a").x, 0.0);
    assert_eq!(computed(&mut h, "a", "float"), "left");
    step(&mut h, 2.0);
    assert_eq!(h.rect("a").x, 300.0);
    assert_eq!(computed(&mut h, "a", "float"), "right");
    assert_eq!(log(&mut h), [] as [&str; 0]);
    let pump = step(&mut h, 499.0);
    assert_eq!(log(&mut h), ["transitionend float 1 a"]);
    assert_eq!(pump.next_timer, None);
    assert_eq!(h.rect("a").x, 300.0);
}

#[test]
fn all_with_allow_discrete_has_the_discrete_properties() {
    let mut h = page(&format!(
        "<style>#a{{width:100px;height:20px;opacity:1;text-align:left;border-top-style:solid;transition:all 1s linear allow-discrete}}
        #a.on{{opacity:0;text-align:right;border-top-style:dashed}}</style><div id=a>x</div>{LOG}"
    ));
    h.page.pump();
    set_class(&mut h, "a", "on");
    h.page.pump();
    let mut events = log(&mut h);
    events.sort();
    assert_eq!(
        events,
        [
            "transitionrun border-top-style 0 a",
            "transitionrun opacity 0 a",
            "transitionrun text-align 0 a",
            "transitionstart border-top-style 0 a",
            "transitionstart opacity 0 a",
            "transitionstart text-align 0 a"
        ]
    );
    step(&mut h, 250.0);
    assert!(near(number(&mut h, "a", "opacity"), 0.75));
    assert_eq!(computed(&mut h, "a", "text-align"), "left");
    step(&mut h, 500.0);
    assert_eq!(computed(&mut h, "a", "text-align"), "right");
    assert_eq!(computed(&mut h, "a", "border-top-style"), "dashed");
    step(&mut h, 250.0);
    assert_eq!(log(&mut h).len(), 3);
}

#[test]
fn a_discrete_transition_that_goes_back_starts_from_the_value_of_now() {
    let mut h = page(&format!(
        "<style>#a{{width:100px;height:20px;float:left;transition:float 1s linear allow-discrete}}#a.on{{float:right}}</style>
        <div id=a></div>{LOG}"
    ));
    h.page.pump();
    set_class(&mut h, "a", "on");
    h.page.pump();
    step(&mut h, 250.0);
    // Before the middle the value is the old value: the change back starts no transition.
    set_class(&mut h, "a", "");
    h.page.pump();
    assert_eq!(log(&mut h), ["transitionrun float 0 a", "transitionstart float 0 a", "transitioncancel float 0.25 a"]);
    assert_eq!(h.rect("a").x, 0.0);
    assert_eq!(step(&mut h, 100.0).next_timer, None);
    // After the middle the value is the new value: the change back is a transition.
    set_class(&mut h, "a", "on");
    h.page.pump();
    step(&mut h, 750.0);
    assert_eq!(h.rect("a").x, 300.0);
    set_class(&mut h, "a", "");
    h.page.pump();
    assert_eq!(
        log(&mut h),
        ["transitionrun float 0 a", "transitionstart float 0 a", "transitioncancel float 0.75 a", "transitionrun float 0 a", "transitionstart float 0 a"]
    );
    // The transition goes back: it has the part of the time that the first one used.
    step(&mut h, 300.0);
    assert_eq!(h.rect("a").x, 300.0);
    step(&mut h, 100.0);
    assert_eq!(h.rect("a").x, 0.0);
    step(&mut h, 400.0);
    assert_eq!(log(&mut h), ["transitionend float 0.75 a"]);
}

#[test]
fn display_to_none_keeps_the_box_for_the_full_time() {
    let mut h = page(&format!(
        "<style>#a{{width:100px;height:20px;opacity:1;transition:opacity 1s linear, display 1s allow-discrete}}
        #a.off{{display:none;opacity:0}}</style><div id=a><span id=in>text</span></div><div id=after></div>{LOG}"
    ));
    h.page.pump();
    set_class(&mut h, "a", "off");
    h.page.pump();
    assert!(has_box(&h, "a"));
    assert_eq!(computed(&mut h, "a", "display"), "block");
    assert_eq!(log(&mut h), ["transitionrun opacity 0 a", "transitionstart opacity 0 a", "transitionrun display 0 a", "transitionstart display 0 a"]);
    step(&mut h, 900.0);
    assert!(has_box(&h, "a") && has_box(&h, "in"), "{}", h.page.dump_layout());
    assert_eq!(computed(&mut h, "a", "display"), "block");
    assert!(near(number(&mut h, "a", "opacity"), 0.1));
    assert_eq!(h.rect("after").y, 20.0);
    let pump = step(&mut h, 100.0);
    assert!(!has_box(&h, "a") && !has_box(&h, "in"), "{}", h.page.dump_layout());
    assert_eq!(computed(&mut h, "a", "display"), "none");
    assert_eq!(h.rect("after").y, 0.0);
    assert_eq!(log(&mut h), ["transitionend opacity 1 a", "transitionend display 1 a"]);
    assert_eq!(pump.next_timer, None);
    h.page.check_incremental().unwrap();
}

#[test]
fn display_from_none_shows_the_box_after_the_delay() {
    // The style before the change of an element without a box is the starting style: it has `display: none`
    // only if an `@starting-style` rule says so.
    let mut h = page(&format!(
        "<style>#a{{width:100px;height:20px;display:none;transition:display 1s allow-discrete 500ms}}
        #a.on{{display:block}} @starting-style {{ #a.on {{ display: none }} }}</style><div id=a><span id=in>text</span></div>{LOG}"
    ));
    h.page.pump();
    set_class(&mut h, "a", "on");
    h.page.pump();
    assert_eq!(log(&mut h), ["transitionrun display 0 a"]);
    // In the delay the value is the value before the change.
    assert!(!has_box(&h, "a"));
    step(&mut h, 499.0);
    assert!(!has_box(&h, "a"));
    step(&mut h, 2.0);
    assert!(has_box(&h, "a") && has_box(&h, "in"), "{}", h.page.dump_layout());
    assert_eq!(log(&mut h), ["transitionstart display 0 a"]);
    step(&mut h, 1000.0);
    assert!(has_box(&h, "a"));
    assert_eq!(log(&mut h), ["transitionend display 1 a"]);
    h.page.check_incremental().unwrap();
}

#[test]
fn an_element_without_a_transition_of_display_loses_its_box_immediately() {
    let mut h = page(&format!(
        "<style>#a{{width:100px;height:20px;opacity:1;transition:opacity 1s linear}}#a.off{{display:none;opacity:0}}</style>
        <div id=a></div>{LOG}"
    ));
    h.page.pump();
    set_class(&mut h, "a", "off");
    let pump = h.page.pump();
    assert!(!has_box(&h, "a"));
    assert_eq!(log(&mut h), [] as [&str; 0]);
    assert_eq!(pump.next_timer, None);
    // `display` in `all` without `allow-discrete` is the same.
    let mut h = page(&format!(
        "<style>#a{{width:100px;height:20px;transition:all 1s linear}}#a.off{{display:none}}</style><div id=a></div>{LOG}"
    ));
    h.page.pump();
    set_class(&mut h, "a", "off");
    h.page.pump();
    assert!(!has_box(&h, "a"));
    assert_eq!(log(&mut h), [] as [&str; 0]);
}

/// The pass that ends the transition of `display` takes the box away, so the element has no effect: the other
/// transitions that the pass started do not show in its style.
#[test]
fn an_element_that_loses_its_transition_of_display_has_the_style_of_the_cascade() {
    let mut h = page(&format!(
        "<style>#a{{transition:display 200ms allow-discrete 100ms}}#a.off{{display:none}}</style><span id=a>a</span>{LOG}"
    ));
    h.page.pump();
    set_class(&mut h, "a", "off");
    step(&mut h, 16.0);
    assert!(has_box(&h, "a"));
    eval(&mut h, "document.getElementById('a').setAttribute('style', 'transition: color 1s; color: green')");
    let pump = h.page.pump();
    assert!(!has_box(&h, "a"));
    assert_eq!(computed(&mut h, "a", "color"), "rgb(0, 128, 0)");
    assert_eq!(eval(&mut h, "document.getAnimations().length"), "0");
    assert_eq!(pump.next_timer, None);
    h.page.check_incremental().unwrap();
}

#[test]
fn a_change_back_keeps_the_box_and_reverses_the_other_transitions() {
    let mut h = page(&format!(
        "<style>#a{{width:100px;height:20px;opacity:1;transition:opacity 1s linear, display 1s allow-discrete}}
        #a.off{{display:none;opacity:0}} @starting-style {{ #a {{ opacity: 0.5 }} }}</style><div id=a></div>{LOG}"
    ));
    h.page.pump();
    step(&mut h, 2000.0);
    log(&mut h);
    set_class(&mut h, "a", "off");
    h.page.pump();
    step(&mut h, 400.0);
    assert!(near(number(&mut h, "a", "opacity"), 0.6));
    log(&mut h);
    // The element has a box, so its style before the change is not the starting style.
    set_class(&mut h, "a", "");
    h.page.pump();
    assert!(has_box(&h, "a"));
    assert_eq!(log(&mut h), ["transitioncancel opacity 0.4 a", "transitionrun opacity 0 a", "transitionstart opacity 0 a", "transitioncancel display 0.4 a"]);
    step(&mut h, 200.0);
    assert!(near(number(&mut h, "a", "opacity"), 0.8), "{}", computed(&mut h, "a", "opacity"));
    let pump = step(&mut h, 200.0);
    assert_eq!(number(&mut h, "a", "opacity"), 1.0);
    assert_eq!(log(&mut h), ["transitionend opacity 0.4 a"]);
    assert_eq!(pump.next_timer, None);
    assert!(has_box(&h, "a"));
}

#[test]
fn the_first_style_of_an_element_starts_from_its_starting_style() {
    let mut h = page(&format!(
        "<style>#a{{width:200px;height:20px;opacity:1;transition:width 1s linear, opacity 1s linear}}
        @starting-style {{ #a {{ width: 100px; opacity: 0 }} }}</style><div id=a></div>{LOG}"
    ));
    h.page.pump();
    assert_eq!(h.rect("a").width, 100.0);
    assert_eq!(log(&mut h), ["transitionrun opacity 0 a", "transitionstart opacity 0 a", "transitionrun width 0 a", "transitionstart width 0 a"]);
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 150.0);
    assert!(near(number(&mut h, "a", "opacity"), 0.5));
    let pump = step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 200.0);
    assert_eq!(pump.next_timer, None);
    assert_eq!(log(&mut h), ["transitionend opacity 1 a", "transitionend width 1 a"]);
    // A later change of the style does not read the starting style.
    eval(&mut h, "document.getElementById('a').style.width = '300px'");
    h.page.pump();
    assert_eq!(h.rect("a").width, 200.0);
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 250.0);
}

#[test]
fn an_element_that_a_script_adds_starts_from_its_starting_style() {
    let mut h = page(
        "<style>.box{width:200px;height:20px;transition:width 1s linear}
        .box { @starting-style { width: 0px } }</style><div id=host></div>",
    );
    h.page.pump();
    eval(&mut h, "const d = document.createElement('div'); d.id = 'a'; d.className = 'box'; document.getElementById('host').append(d)");
    h.page.pump();
    assert_eq!(h.rect("a").width, 0.0);
    step(&mut h, 250.0);
    assert_eq!(h.rect("a").width, 50.0);
    step(&mut h, 750.0);
    assert_eq!(h.rect("a").width, 200.0);
    h.page.check_incremental().unwrap();
}

#[test]
fn an_element_that_gets_a_box_starts_from_its_starting_style() {
    let mut h = page(&format!(
        "<style>#a{{width:200px;height:20px;display:none;opacity:1;transition:opacity 1s linear, display 1s allow-discrete}}
        #a.on{{display:block}} @starting-style {{ #a.on {{ opacity: 0 }} }}
        #a.off{{opacity:0}}</style><div id=a></div>{LOG}"
    ));
    h.page.pump();
    assert_eq!(log(&mut h), [] as [&str; 0]);
    set_class(&mut h, "a", "on");
    h.page.pump();
    // The starting style has `display: block`, so `display` has no transition.
    assert_eq!(log(&mut h), ["transitionrun opacity 0 a", "transitionstart opacity 0 a"]);
    assert!(has_box(&h, "a"));
    step(&mut h, 500.0);
    assert!(near(number(&mut h, "a", "opacity"), 0.5));
    step(&mut h, 500.0);
    assert_eq!(log(&mut h), ["transitionend opacity 1 a"]);
    // The element leaves: `display` waits for the end.
    set_class(&mut h, "a", "off");
    h.page.pump();
    step(&mut h, 500.0);
    assert!(has_box(&h, "a"));
    assert!(near(number(&mut h, "a", "opacity"), 0.5));
    step(&mut h, 500.0);
    assert!(!has_box(&h, "a"));
    log(&mut h);
    // The element comes in again: the starting style applies again.
    set_class(&mut h, "a", "on");
    h.page.pump();
    assert_eq!(log(&mut h), ["transitionrun opacity 0 a", "transitionstart opacity 0 a"]);
    step(&mut h, 250.0);
    assert!(near(number(&mut h, "a", "opacity"), 0.25));
}

#[test]
fn the_descendants_of_an_element_that_gets_a_box_have_starting_styles() {
    let mut h = page(
        "<style>#p{display:none}#p.on{display:block}
        #a{width:200px;height:20px;transition:width 1s linear} @starting-style { #a { width: 100px } }</style>
        <div id=p><div id=a></div></div>",
    );
    h.page.pump();
    set_class(&mut h, "p", "on");
    h.page.pump();
    assert_eq!(h.rect("a").width, 100.0);
    step(&mut h, 500.0);
    assert_eq!(h.rect("a").width, 150.0);
}

#[test]
fn the_rules_of_a_starting_style_follow_the_cascade() {
    // The starting style has the other rules too. A rule in `@starting-style` has the specificity and the
    // order of a rule outside of it; `@media`, `@layer`, and `@supports` apply to it.
    let mut h = page(
        "<style>div{height:20px;transition:width 1s linear}
        @starting-style { #a { width: 100px } }
        #a{width:200px}
        @starting-style { div#b { width: 100px } }
        #b{width:200px}
        @media (min-width: 5000px) { @starting-style { #c { width: 100px } } }
        #c{width:200px}
        @starting-style { @media (min-width: 10px) { #d { width: 100px } } }
        #d{width:200px}
        @layer low { @starting-style { #e { width: 100px !important } } }
        #e{width:200px}
        #f{width:200px; @starting-style { width: 50px; } }
        @starting-style { #g { width: 100px } }
        #g{width:200px; transition:none}
        </style><div id=a></div><div id=b></div><div id=c></div><div id=d></div><div id=e></div><div id=f></div><div id=g></div>",
    );
    h.page.pump();
    let widths: Vec<f32> = ["a", "b", "c", "d", "e", "f", "g"].iter().map(|id| h.rect(id).width).collect();
    // `#a`: the rule after the starting rule wins, so the two styles are the same.
    assert_eq!(widths, [200.0, 100.0, 200.0, 200.0, 100.0, 50.0, 200.0]);
    // The rules of `@starting-style` are not in the style of the element.
    step(&mut h, 2000.0);
    let widths: Vec<f32> = ["a", "b", "c", "d", "e", "f", "g"].iter().map(|id| h.rect(id).width).collect();
    assert_eq!(widths, [200.0; 7]);
    assert_eq!(computed(&mut h, "b", "width"), "200px");
    h.page.check_incremental().unwrap();
}

#[test]
fn a_starting_style_rule_is_in_the_cssom() {
    let mut h = page(
        "<style id=s>@starting-style { #a { opacity: 0 } .b { width: 1px } }
        #a { opacity: 1; transition: opacity 1s }</style><div id=a></div>",
    );
    assert_eq!(
        eval(
            &mut h,
            "(() => { const r = document.getElementById('s').sheet.cssRules[0];
               return JSON.stringify([r instanceof CSSStartingStyleRule, r instanceof CSSRule, r.cssRules.length, r.cssRules[0].selectorText,
                 r.cssRules[0].parentRule === r, r.cssRules[1].cssText, Object.prototype.toString.call(r), r.parentStyleSheet === document.getElementById('s').sheet,
                 typeof CSSStartingStyleRule, r.cssRules === r.cssRules]); })()"
        ),
        r##"[true,true,2,"#a",true,".b { width: 1px; }","[object CSSStartingStyleRule]",true,"function",true]"##
    );
    assert_eq!(eval(&mut h, "try { new CSSStartingStyleRule(); 'made' } catch (e) { e.name }"), "TypeError");
    // A rule that a script inserts applies.
    let mut h = page("<style id=s>#a { width: 200px; height: 20px; transition: width 1s linear }</style><div id=host></div>");
    h.page.pump();
    eval(
        &mut h,
        "document.getElementById('s').sheet.insertRule('@starting-style { #a { width: 100px } }', 1);
         const d = document.createElement('div'); d.id = 'a'; document.getElementById('host').append(d)",
    );
    h.page.pump();
    assert_eq!(h.rect("a").width, 100.0);
}

#[test]
fn a_starting_style_in_a_shadow_tree_applies_to_its_elements() {
    let mut h = page(
        "<style>@starting-style { #in { width: 10px } }</style><body>
        <script>const host = document.createElement('div'); host.id = 'host'; const root = host.attachShadow({ mode: 'open' });
        root.innerHTML = '<style>#in{width:200px;height:20px;transition:width 1s linear} @starting-style { #in { width: 100px } } :host { display: block; height: 50px; transition: height 1s linear } @starting-style { :host { height: 0px } }</style><div id=in></div>';
        document.body.append(host);</script>",
    );
    h.page.pump();
    assert_eq!(eval(&mut h, "document.getElementById('host').shadowRoot.getElementById('in').getBoundingClientRect().width"), "100");
    assert_eq!(h.rect("host").height, 0.0);
    step(&mut h, 500.0);
    assert_eq!(eval(&mut h, "document.getElementById('host').shadowRoot.getElementById('in').getBoundingClientRect().width"), "150");
    assert_eq!(h.rect("host").height, 25.0);
}

#[test]
fn a_script_reads_the_animation_of_a_discrete_transition() {
    let mut h = page(
        "<style>#a{width:100px;height:20px;float:left;transition:float 1s linear allow-discrete}#a.on{float:right}</style><div id=a></div>",
    );
    h.page.pump();
    set_class(&mut h, "a", "on");
    h.page.pump();
    assert_eq!(
        eval(
            &mut h,
            "(() => { const list = document.getElementById('a').getAnimations();
               return JSON.stringify([list.length, list[0] instanceof CSSTransition, list[0].transitionProperty, list[0].playState,
                 list[0].effect.getKeyframes().map((k) => k.float ?? k.cssFloat)]); })()"
        ),
        r#"[1,true,"float","running",["left","right"]]"#
    );
    // A script cancels the transition: the value is the value of the style.
    eval(&mut h, "document.getElementById('a').getAnimations()[0].cancel()");
    h.page.pump();
    assert_eq!(h.rect("a").x, 300.0);
}

#[test]
fn many_changes_of_a_discrete_transition_keep_the_incremental_update_correct() {
    let mut h = page(
        "<style>.box{width:100px;height:20px;opacity:1;transition:all 300ms linear allow-discrete}
        .box.off{display:none;opacity:0}.box.right{float:right;text-align:right}
        @starting-style { .box { opacity: 0 } }</style>
        <div id=a class=box><span>a</span></div><div id=b class=box><span>b</span></div><div id=c class=box><span>c</span></div>",
    );
    h.page.pump();
    let classes = ["box", "box off", "box right", "box off right"];
    let mut seed = 7u32;
    for round in 0..60 {
        seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
        let id = ["a", "b", "c"][(seed >> 16) as usize % 3];
        let class = classes[(seed >> 20) as usize % 4];
        set_class(&mut h, id, class);
        step(&mut h, ((seed >> 8) % 200) as f64);
        h.page.check_incremental().unwrap_or_else(|e| panic!("round {round}: {e}"));
    }
    step(&mut h, 1000.0);
    assert_eq!(step(&mut h, 1000.0).next_timer, None);
    h.page.check_incremental().unwrap();
}
