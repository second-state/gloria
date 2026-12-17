//! Tests of `filter`, `backdrop-filter`, `mix-blend-mode`, and `isolation`: the values, the stacking contexts, the
//! containing blocks, the display list, and the transitions.

mod common;

use common::*;
use gloria::geom::{Color, Point, Rect};
use gloria::host::{FixedText, FontId, FontMetrics, FontQuery, ManualClock, ScriptedNetwork, TextHost};
use gloria::page::{Hosts, Page, Viewport};
use gloria::paint::{BlendMode, DisplayItem, Filter};
use std::cell::Cell;
use std::rc::Rc;

const BASE: &str = "<!doctype html><style>html,body{margin:0} div{width:100px;height:100px}</style>";

fn page(html: &str) -> Harness {
    harness(&format!("{BASE}{html}"))
}

fn eval(h: &mut Harness, js: &str) -> String {
    h.page.eval(js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

fn computed(h: &mut Harness, id: &str, property: &str) -> String {
    eval(h, &format!("getComputedStyle(document.getElementById('{id}')).getPropertyValue('{property}')"))
}

/// The effect groups of the display list.
fn effects(h: &Harness) -> Vec<(f32, Vec<Filter>, BlendMode, bool)> {
    h.page
        .display_list()
        .items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::PushEffect { opacity, filters, blend, backdrop, .. } => Some((*opacity, filters.clone(), *blend, backdrop.is_some())),
            _ => None,
        })
        .collect()
}

/// The colors of the rectangles of the display list, in paint order.
fn rect_colors(h: &Harness) -> Vec<Color> {
    h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Rect { color, .. } = i { Some(*color) } else { None }).collect()
}

#[test]
fn the_values_parse_to_computed_values() {
    let mut h = page(
        "<style>
        #a { color: rgb(0, 0, 255); font-size: 10px; filter: blur(1em) grayscale(50%) sepia(2) hue-rotate(0.5turn) drop-shadow(1px 2px 3px); }
        #b { filter: brightness() contrast(150%) invert(.25) opacity(1.5) saturate(0) url(#f); mix-blend-mode: Multiply; isolation: isolate; }
        #c { filter: blur(2px); filter: blur(-1px); backdrop-filter: blur(4px) saturate(1.8); }
        #d { filter: grayscale(-1); mix-blend-mode: plus-darker; }
        #e { filter: blur(2px), grayscale(1); backdrop-filter: none; }
        #f { filter: drop-shadow(red 0 0) hue-rotate(0) blur(); }
        </style><div id=a></div><div id=b></div><div id=c></div><div id=d></div><div id=e></div><div id=f></div>",
    );
    assert_eq!(computed(&mut h, "a", "filter"), "blur(10px) grayscale(0.5) sepia(1) hue-rotate(180deg) drop-shadow(rgb(0, 0, 255) 1px 2px 3px)");
    assert_eq!(computed(&mut h, "b", "filter"), "brightness(1) contrast(1.5) invert(0.25) opacity(1) saturate(0) url(\"#f\")");
    assert_eq!(computed(&mut h, "b", "mix-blend-mode"), "multiply");
    assert_eq!(computed(&mut h, "b", "isolation"), "isolate");
    // A value that does not parse drops the declaration.
    assert_eq!(computed(&mut h, "c", "filter"), "blur(2px)");
    assert_eq!(computed(&mut h, "c", "backdrop-filter"), "blur(4px) saturate(1.8)");
    assert_eq!(computed(&mut h, "d", "filter"), "none");
    assert_eq!(computed(&mut h, "d", "mix-blend-mode"), "normal");
    assert_eq!(computed(&mut h, "d", "isolation"), "auto");
    assert_eq!(computed(&mut h, "e", "filter"), "none");
    assert_eq!(computed(&mut h, "e", "backdrop-filter"), "none");
    assert_eq!(computed(&mut h, "f", "filter"), "drop-shadow(rgb(255, 0, 0) 0px 0px 0px) hue-rotate(0deg) blur(0px)");
    // `CSS.supports` is true only for the values that the paint draws.
    assert_eq!(
        eval(&mut h, "[CSS.supports('filter', 'blur(1px) invert(1)'), CSS.supports('backdrop-filter', 'blur(1px)'), CSS.supports('mix-blend-mode', 'luminosity'), CSS.supports('isolation', 'isolate'), CSS.supports('filter', 'url(#f)'), CSS.supports('filter', 'blur(1px) url(f.svg#f)')].join()"),
        "true,true,true,true,true,false"
    );
}

#[test]
fn each_property_makes_a_stacking_context() {
    // The child with a negative `z-index` paints above the background of a parent that is a stacking context,
    // and below it if the parent is not one. The parent is positioned: the fragment of the child is in it.
    for (style, context) in [
        ("filter: grayscale(0)", true),
        ("filter: url(#nothing)", true),
        ("backdrop-filter: blur(1px)", true),
        ("mix-blend-mode: multiply", true),
        ("mix-blend-mode: plus-lighter", true),
        ("isolation: isolate", true),
        ("filter: none; mix-blend-mode: normal; isolation: auto", false),
    ] {
        let h = page(&format!(
            "<div style='position:relative;background:#ff0000;{style}'><div style='position:absolute;z-index:-1;background:#0000ff'></div></div>"
        ));
        let colors = rect_colors(&h);
        let red = colors.iter().position(|c| *c == Color::rgb(255, 0, 0)).expect("the parent");
        let blue = colors.iter().position(|c| *c == Color::rgb(0, 0, 255)).expect("the child");
        assert_eq!(red < blue, context, "{style}");
    }
}

#[test]
fn a_filter_is_the_containing_block_of_fixed_and_absolute_boxes() {
    let html = "<div style='height:50px'></div>
        <div id=f style='margin-left:30px;width:200px;height:100px;padding:2px;FILTER'>
          <div id=a style='position:absolute;left:5px;top:5px;width:10px;height:10px'></div>
          <div id=x style='position:fixed;left:7px;top:9px;width:10px;height:10px'></div>
        </div><div style='height:2000px'></div>";
    let rects = |h: &mut Harness| (h.rect("a"), h.rect("x"));
    let mut h = page(&html.replace("FILTER", "filter: blur(1px)"));
    // The padding box of the filter box is the containing block.
    assert_eq!(rects(&mut h), (Rect::new(35.0, 55.0, 10.0, 10.0), Rect::new(37.0, 59.0, 10.0, 10.0)));
    let mut h = page(&html.replace("FILTER", "backdrop-filter: invert(1)"));
    assert_eq!(rects(&mut h), (Rect::new(35.0, 55.0, 10.0, 10.0), Rect::new(37.0, 59.0, 10.0, 10.0)));
    // Without a filter, the viewport is the containing block of both.
    let mut h = page(&html.replace("FILTER", "mix-blend-mode: multiply"));
    assert_eq!(rects(&mut h), (Rect::new(5.0, 5.0, 10.0, 10.0), Rect::new(7.0, 9.0, 10.0, 10.0)));
    // A change of the filter from `none` runs layout again.
    eval(&mut h, "document.getElementById('f').style.filter = 'opacity(0.5)'");
    h.settle();
    assert_eq!(rects(&mut h), (Rect::new(35.0, 55.0, 10.0, 10.0), Rect::new(37.0, 59.0, 10.0, 10.0)));
    // The fixed box moves with the scroll of the page now.
    eval(&mut h, "scrollTo(0, 20)");
    h.settle();
    assert_eq!(eval(&mut h, "document.getElementById('x').getBoundingClientRect().top"), "39");
    // In a grid with a filter, a child with grid lines has its grid area as its containing block.
    let h = page(
        "<div style='height:50px'></div><div style='display:grid;grid-template-columns:40px 60px;width:100px;height:20px;filter:invert(1)'>
         <div id=g style='position:absolute;grid-column:2;left:0;top:0;width:10px;height:10px'></div>
         <div id=gf style='position:fixed;grid-column:2;left:0;top:0;width:10px;height:10px'></div></div>",
    );
    assert_eq!((h.rect("g"), h.rect("gf")), (Rect::new(40.0, 50.0, 10.0, 10.0), Rect::new(40.0, 50.0, 10.0, 10.0)));
    // A filter on the root element does not make a containing block.
    let mut h = harness(
        "<!doctype html><html style='filter:blur(1px)'><body style='margin:0'><div style='height:50px'></div>
         <div id=x style='position:fixed;left:7px;top:9px;width:10px;height:10px'></div><div style='height:2000px'></div>",
    );
    eval(&mut h, "scrollTo(0, 20)");
    h.settle();
    assert_eq!(eval(&mut h, "document.getElementById('x').getBoundingClientRect().top"), "9");
}

#[test]
fn the_display_list_has_one_effect_group() {
    let h = page("<div style='color:#00ff00;opacity:0.5;filter:grayscale(1) drop-shadow(2px 3px 4px) blur(1px) url(#x)'></div>");
    // A list with an element that is not there shows the box without the filter: the box needs only its opacity.
    assert_eq!(effects(&h), vec![]);
    assert!(h.page.display_list().items.iter().any(|i| matches!(i, DisplayItem::PushOpacity { opacity: 0.5, .. })));
    let h = page("<div style='color:#00ff00;opacity:0.5;clip-path:inset(1px);filter:grayscale(1) drop-shadow(2px 3px 4px) hue-rotate(90deg)'></div>");
    let shadow = Filter::DropShadow { offset: Point::new(2.0, 3.0), std_dev: 2.0, color: Color::rgb(0, 255, 0) };
    assert_eq!(effects(&h), vec![(0.5, vec![Filter::Grayscale(1.0), shadow, Filter::HueRotate(90.0)], BlendMode::Normal, false)]);
    let items = &h.page.display_list().items;
    // The clip of `clip-path` is around the group: the filter applies first. The group has the opacity.
    let clip = items.iter().position(|i| matches!(i, DisplayItem::PushClip { .. })).expect("a clip");
    let group = items.iter().position(|i| matches!(i, DisplayItem::PushEffect { .. })).expect("a group");
    let end = items.iter().position(|i| matches!(i, DisplayItem::PopEffect)).expect("the end of the group");
    assert!(clip < group && group < end);
    assert!(!items.iter().any(|i| matches!(i, DisplayItem::PushOpacity { .. })));
    // The backdrop is the border box with its radii.
    let h = page("<div style='margin:10px;border-radius:5px;backdrop-filter:blur(3px)'></div>");
    let backdrop = h.page.display_list().items.iter().find_map(|i| match i {
        DisplayItem::PushEffect { backdrop: Some(b), .. } => Some(b.clone()),
        _ => None,
    });
    let backdrop = backdrop.expect("a backdrop");
    assert_eq!((backdrop.rect, backdrop.radii.0[0], backdrop.filters.clone()), (Rect::new(10.0, 10.0, 100.0, 100.0), (5.0, 5.0), vec![Filter::Blur(3.0)]));
    // A long list keeps its first 32 functions.
    let h = page(&format!("<div style='filter:{}'></div>", "invert(1) ".repeat(40)));
    assert_eq!(effects(&h)[0].1.len(), gloria::filter::MAX_FILTERS);
}

#[test]
fn a_stacking_context_isolates_a_blend_mode() {
    let blend = "<div style='mix-blend-mode:difference;position:relative'></div>";
    // The blend mode of the child blends with the page: one group.
    let h = page(&format!("<div style='background:red'>{blend}</div>"));
    assert_eq!(effects(&h), vec![(1.0, vec![], BlendMode::Difference, false)]);
    // A parent that is a stacking context gets a group without effects: the child blends only inside it.
    for parent in ["isolation:isolate", "position:relative;z-index:0", "transform:rotate(1deg)"] {
        let h = page(&format!("<div style='background:red;{parent}'>{blend}</div>"));
        assert_eq!(effects(&h), vec![(1.0, vec![], BlendMode::Normal, false), (1.0, vec![], BlendMode::Difference, false)], "{parent}");
    }
    // A stacking context without a box with a blend mode needs no group.
    let h = page("<div style='isolation:isolate;background:red'><div></div></div>");
    assert_eq!(effects(&h), vec![]);
}

#[test]
fn a_transition_interpolates_the_filter_lists() {
    let mut h = page(
        "<style>div { transition: filter 1s linear, backdrop-filter 1s linear }
        #a { filter: blur(0px) } #a.on { filter: blur(10px) }
        #b.on { filter: grayscale(1) drop-shadow(2px 4px 6px #ff0000) }
        #c { filter: blur(2px) } #c.on { filter: grayscale(1) }
        #d { backdrop-filter: saturate(3) } #d.on { backdrop-filter: none }</style>
        <div id=a></div><div id=b></div><div id=c></div><div id=d></div>",
    );
    eval(&mut h, "for (const id of ['a', 'b', 'c', 'd']) document.getElementById(id).className = 'on'");
    h.page.pump();
    h.clock.advance(500.0);
    let pump = h.page.pump();
    assert!(pump.needs_paint);
    assert_eq!(computed(&mut h, "a", "filter"), "blur(5px)");
    // `none` gets the functions of the other list with their initial values.
    assert_eq!(computed(&mut h, "b", "filter"), "grayscale(0.5) drop-shadow(rgba(255, 0, 0, 0.5) 1px 2px 3px)");
    assert_eq!(computed(&mut h, "d", "backdrop-filter"), "saturate(2)");
    // Two lists with other functions have no values between them: no transition.
    assert_eq!(computed(&mut h, "c", "filter"), "grayscale(1)");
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
fn an_animation_of_a_filter_runs_no_layout() {
    let count = Rc::new(Cell::new(0));
    let clock = ManualClock::new();
    let hosts = Hosts { text: Box::new(CountingText(FixedText::new(), count.clone())), network: Box::new(ScriptedNetwork::new()), clock: Box::new(clock.clone()), entropy: Box::new(gloria::host::TestEntropy::new()) };
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    page.load_html(
        "<!doctype html><style>@keyframes glow { from { filter: blur(1px) hue-rotate(0deg) } to { filter: blur(5px) hue-rotate(90deg) } }
        #a { animation: glow 1s linear infinite; mix-blend-mode: screen }</style><div id=a>some text</div>",
        "http://portal.test/",
    );
    page.pump();
    let before = count.get();
    assert!(before > 0);
    let mut seen = Vec::new();
    for _ in 0..3 {
        clock.advance(100.0);
        assert!(page.pump().needs_paint);
        seen.push(page.display_list().items.iter().find_map(|i| if let DisplayItem::PushEffect { filters, .. } = i { Some(filters.clone()) } else { None }));
    }
    assert_eq!(count.get(), before, "layout did not run");
    assert!(seen[0] != seen[1] && seen[1] != seen[2], "{seen:?}");
}
