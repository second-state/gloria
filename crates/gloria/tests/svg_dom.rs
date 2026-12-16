//! The SVG DOM of an inline `svg`: the interfaces of the elements, the attributes that they reflect, the geometry, and
//! the hit test. The numbers are the ones of Chrome, if the test does not say something else.
//!
//! The test host gives each character a width of 0.5 em, an ascent of 0.8 em, and a descent of 0.2 em.

mod common;

use common::{harness, Harness, PLAIN};
use std::fmt::Write;

const NS: &str = "http://www.w3.org/2000/svg";

fn load(body: &str) -> Harness {
    load_into(common::empty(), body)
}

fn load_into(mut h: Harness, body: &str) -> Harness {
    h.page.load_html(&format!("<!doctype html>{PLAIN}<style>svg {{ display: block }}</style>{body}"), "http://portal.test/");
    h.settle();
    let script = format!(
        "var $ = (id) => document.getElementById(id); var make = (name, attrs = {{}}) => {{ const e = document.createElementNS('{NS}', name); for (const k in attrs) e.setAttribute(k, attrs[k]); return e; }};
         var fix = (v) => +v.toFixed(2); var R = (r) => [r.x, r.y, r.width, r.height].map(fix).join(' '); var M = (m) => [m.a, m.b, m.c, m.d, m.e, m.f].map(fix).join(' ');
         var error = (f) => {{ try {{ f(); return 'no error'; }} catch (e) {{ return e.name; }} }}; var at = (x, y) => {{ const e = document.elementFromPoint(x, y); return e && (e.id || e.tagName); }};"
    );
    h.page.eval(&script).unwrap();
    h
}

#[track_caller]
fn check(h: &mut Harness, rows: &[(&str, &str)]) {
    let mut wrong = String::new();
    for (code, expected) in rows {
        let got = h.page.eval(&format!("String({code})")).unwrap_or_else(|e| format!("throws {e}"));
        if got.trim_matches('"') != *expected {
            writeln!(wrong, "{code}\n    gives    {got}\n    expected {expected}").unwrap();
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

const DRAWING: &str = "<svg id=s width=200 height=100 viewBox='0 0 100 50'>\
    <g id=g transform='translate(10 5)'><rect id=r x=1 y=2 width='30%' height=10 stroke=red stroke-width=4 /><circle id=c cx=50 cy=20 r=10 fill=none stroke=blue stroke-width=2 /></g>\
    <path id=p d='M0 0H30V40' fill=none stroke=black /><polygon id=pg points='60,30 70,30 65,40' />\
    <text id=t x=10 y=45 font-size=10>Hello <tspan id=ts>big</tspan> x</text>\
    <defs><rect id=dr width=7 height=9 /></defs><use id=u href='#dr' x=80 y=30 />\
    <svg id=in x=5 y=5 width=20 height=20 viewBox='0 0 10 10'><rect id=ir width=4 height=4 /></svg></svg>\
    <div style='padding: 7px; transform: scale(2); transform-origin: 0 0'><svg id=s2 width=50 height=50 style='border: 3px solid'><rect id=r2 x=10 y=10 width=10 height=10 transform='rotate(45)' /></svg></div>";

#[test]
fn each_element_has_its_interface() {
    let mut h = load(DRAWING);
    check(
        &mut h,
        &[
            ("$('s') instanceof SVGSVGElement && $('s') instanceof SVGGraphicsElement && $('s') instanceof SVGElement", "true"),
            ("['r', 'c', 'p', 'pg', 't', 'ts', 'u', 'g'].map((i) => $(i).constructor.name).join()", "SVGRectElement,SVGCircleElement,SVGPathElement,SVGPolygonElement,SVGTextElement,SVGTSpanElement,SVGUseElement,SVGGElement"),
            ("$('r') instanceof SVGGeometryElement", "true"),
            ("$('t') instanceof SVGTextPositioningElement && $('t') instanceof SVGTextContentElement", "true"),
            ("make('linearGradient') instanceof SVGGradientElement", "true"),
            ("make('feFuncR') instanceof SVGComponentTransferFunctionElement", "true"),
            ("make('animateTransform') instanceof SVGAnimationElement", "true"),
            ("Object.prototype.toString.call(make('feGaussianBlur'))", "[object SVGFEGaussianBlurElement]"),
            ("make('unknown').constructor.name", "SVGElement"),
            ("make('PATH').constructor.name", "SVGElement"),
            ("error(() => new SVGPathElement())", "TypeError"),
            ("error(() => new SVGLength())", "TypeError"),
            ("$('r').ownerSVGElement.id + ' ' + $('ir').ownerSVGElement.id + ' ' + $('s').ownerSVGElement", "s in null"),
            ("$('ir').viewportElement.id + ' ' + $('ir').nearestViewportElement.id + ' ' + $('ir').farthestViewportElement.id", "in in s"),
            ("SVGLength.SVG_LENGTHTYPE_PX + SVGTransform.SVG_TRANSFORM_ROTATE + SVGUnitTypes.SVG_UNIT_TYPE_OBJECTBOUNDINGBOX", "11"),
            ("SVGPreserveAspectRatio.SVG_MEETORSLICE_SLICE + ' ' + SVGMarkerElement.SVG_MARKERUNITS_STROKEWIDTH", "2 2"),
        ],
    );
}

#[test]
fn the_boxes_and_the_matrices_have_the_numbers_of_chrome() {
    let mut h = load(DRAWING);
    check(
        &mut h,
        &[
            // The stroke does not count.
            ("R($('r').getBBox())", "1 2 30 10"),
            ("R($('c').getBBox())", "40 10 20 20"),
            ("R($('g').getBBox())", "1 2 59 28"),
            ("R($('p').getBBox())", "0 0 30 40"),
            ("R($('t').getBBox())", "10 37 55 10"),
            ("R($('ts').getBBox())", "40 37 15 10"),
            ("R($('dr').getBBox())", "0 0 7 9"),
            ("R($('u').getBBox())", "80 30 7 9"),
            ("R($('in').getBBox())", "0 0 4 4"),
            ("M($('r').getCTM())", "2 0 0 2 20 10"),
            ("M($('s').getCTM())", "2 0 0 2 0 0"),
            ("M($('in').getCTM())", "4 0 0 4 10 10"),
            ("M($('ir').getCTM())", "2 0 0 2 5 5"),
            ("M($('ir').getScreenCTM())", "4 0 0 4 10 10"),
            ("M($('r2').getCTM())", "0.71 0.71 -0.71 0.71 0 0"),
            ("M($('r2').getScreenCTM())", "1.41 1.41 -1.41 1.41 20 120"),
            ("R($('r').getBoundingClientRect())", "22 14 60 20"),
            ("R($('dr').getBoundingClientRect())", "0 0 0 0"),
            ("$('r').getClientRects().length + ' ' + $('dr').getClientRects().length + ' ' + $('r').clientWidth", "1 0 0"),
            ("R(make('rect', { width: 5, height: 5 }).getBBox())", "0 0 0 0"),
        ],
    );
    // A change shows at once.
    check(
        &mut h,
        &[
            ("($('r').setAttribute('width', 5), R($('r').getBBox()))", "1 2 5 10"),
            ("($('s').setAttribute('viewBox', '0 0 50 25'), M($('r').getCTM()))", "4 0 0 4 40 20"),
            ("($('s').style.width = '100px', M($('r').getCTM()))", "2 0 0 2 20 35"),
            ("(scrollTo(0, 20), document.body.style.height = '2000px', scrollTo(0, 20), M($('r').getScreenCTM()))", "2 0 0 2 20 15"),
            ("($('s').style.display = 'none', R($('r').getBBox()))", "0 0 0 0"),
        ],
    );
}

#[test]
fn a_shape_gives_its_length_and_its_points() {
    shape_points(load(DRAWING));
}

fn shape_points(mut h: Harness) {
    check(
        &mut h,
        &[
            ("$('p').getTotalLength()", "70"),
            ("[0, 20, 35, 1000, -5].map((d) => $('p').getPointAtLength(d)).map((p) => p.x + ',' + p.y).join(' ')", "0,0 20,0 30,5 30,40 0,0"),
            ("$('r').getTotalLength()", "80"),
            ("fix($('c').getTotalLength())", "62.84"),
            ("(() => { const p = $('c').getPointAtLength(0); return p.x + ' ' + p.y; })()", "60 20"),
            ("fix(make('path', { d: 'M0 0C0 10 10 10 10 0' }).getTotalLength())", "20"),
            ("make('path').getTotalLength()", "0"),
            ("error(() => make('path').getPointAtLength(0))", "InvalidStateError"),
            ("error(() => $('p').getPointAtLength(NaN))", "TypeError"),
            // The fill and the stroke, also if the element has no color for them.
            ("[[50, 20], [61.1, 20], [60.9, 20], [75, 20]].map(([x, y]) => $('c').isPointInFill({ x, y }) + ' ' + $('c').isPointInStroke({ x, y })).join()", "true false,false false,false true,false false"),
            ("$('p').isPointInFill(new DOMPoint(25, 10)) + ' ' + $('p').isPointInFill()", "true true"),
        ],
    );
    check(&mut h, &[("($('p').setAttribute('d', 'M0 0H10'), $('p').getTotalLength() + ' ' + $('p').getPointAtLength(4).x)", "10 4")]);
}

/// The page keeps the lines of the last path by its node. After a collection, a new element can have the place of that node.
#[test]
fn a_new_shape_does_not_get_the_lines_of_a_freed_one() {
    let mut h = common::empty();
    h.page.set_engine_setup(Box::new(|engine| engine.set_gc_stress(1)));
    shape_points(load_into(h, DRAWING));
}

#[test]
fn an_attribute_of_a_length_reads_and_writes_the_attribute() {
    let mut h = load(DRAWING);
    check(
        &mut h,
        &[
            ("$('r').width.baseVal.value + ' ' + $('r').width.baseVal.valueAsString + ' ' + $('r').width.baseVal.unitType + ' ' + $('r').width.baseVal.valueInSpecifiedUnits", "30 30% 2 30"),
            ("$('r').rx.baseVal.value + ' ' + $('s').width.baseVal.value", "0 200"),
            ("($('r').height.baseVal.value = 12, $('r').getAttribute('height'))", "12"),
            ("($('r').width.baseVal.value = 50, $('r').getAttribute('width'))", "50%"),
            ("($('r').x.baseVal.valueAsString = '1in', $('r').x.baseVal.value + ' ' + $('r').getAttribute('x'))", "96 1in"),
            ("($('r').x.baseVal.value = 48, $('r').x.baseVal.valueAsString)", "0.5in"),
            ("($('r').x.baseVal.value = 96, $('r').x.baseVal.convertToSpecifiedUnits(6), $('r').getAttribute('x'))", "2.54cm"),
            ("($('r').x.baseVal.newValueSpecifiedUnits(5, 7), $('r').getAttribute('x'))", "7px"),
            ("error(() => $('r').x.baseVal.valueAsString = 'red')", "SyntaxError"),
            ("error(() => $('r').x.baseVal.value = Infinity)", "TypeError"),
            ("$('r').x === $('r').x && $('r').x.baseVal === $('r').x.baseVal", "true"),
            ("(() => { const l = $('s').createSVGLength(); l.valueAsString = '1in'; return l.value + ' ' + l.unitType; })()", "96 8"),
            ("($('p').pathLength.baseVal = 3, $('p').getAttribute('pathLength'))", "3"),
            ("$('t').x.baseVal.length + ' ' + $('t').x.baseVal[0].value + ' ' + ($('t').x.baseVal.getItem(0).value = 12, $('t').getAttribute('x'))", "1 10 12"),
        ],
    );
}

#[test]
fn a_list_of_transforms_or_points_reads_and_writes_the_attribute() {
    let mut h = load(DRAWING);
    check(
        &mut h,
        &[
            ("$('g').transform.baseVal.numberOfItems + ' ' + $('g').transform.baseVal.getItem(0).type + ' ' + M($('g').transform.baseVal.getItem(0).matrix)", "1 2 1 0 0 1 10 5"),
            ("($('g').transform.baseVal.getItem(0).setTranslate(3, 4), $('g').getAttribute('transform'))", "translate(3 4)"),
            ("(() => { const t = $('s').createSVGTransform(); t.setRotate(90, 1, 2); $('g').transform.baseVal.appendItem(t); return $('g').getAttribute('transform') + ' ' + M($('g').getCTM()); })()", "translate(3 4) rotate(90 1 2) 0 2 -2 0 12 10"),
            ("(() => { const t = make('g', { transform: 'rotate(45 10 10) skewX(10)' }).transform.baseVal; return t[0].angle + ' ' + M(t[0].matrix) + ' ' + M(t[1].matrix); })()", "45 0.71 0.71 -0.71 0.71 10 -4.14 1 0 0.18 1 0 0"),
            ("M($('g').transform.baseVal.consolidate().matrix) + ' ' + $('g').transform.baseVal.length", "0 1 -1 0 6 5 1"),
            ("($('g').transform.baseVal.clear(), $('g').getAttribute('transform') + '|' + $('g').transform.baseVal.consolidate())", "|null"),
            ("error(() => $('g').transform.baseVal.getItem(0))", "IndexSizeError"),
            ("$('pg').points.length + ' ' + $('pg').points[1].x + ' ' + $('pg').points[9]", "3 70 undefined"),
            ("($('pg').points.getItem(1).x = 71, $('pg').getAttribute('points'))", "60 30 71 30 65 40"),
            ("($('pg').points.appendItem($('s').createSVGPoint()), $('pg').points.removeItem(0), $('pg').getAttribute('points'))", "71 30 65 40 0 0"),
            ("($('pg').setAttribute('points', '1 2'), $('pg').points.length + ' ' + $('pg').points[0].y)", "1 2"),
            ("[...$('pg').points].length", "1"),
        ],
    );
}

#[test]
fn the_other_attributes_of_the_dom() {
    let mut h = load(DRAWING);
    check(
        &mut h,
        &[
            ("R($('s').viewBox.baseVal)", "0 0 100 50"),
            ("($('s').viewBox.baseVal.x = 5, $('s').getAttribute('viewBox'))", "5 0 100 50"),
            ("$('r2').ownerSVGElement.viewBox.baseVal && 'a box'", "a box"),
            ("($('r').className.baseVal = 'a b', $('r').getAttribute('class') + ' ' + $('r').classList.length)", "a b 2"),
            ("$('u').href.baseVal", "#dr"),
            ("$('s').preserveAspectRatio.baseVal.align + ' ' + $('s').preserveAspectRatio.baseVal.meetOrSlice", "6 1"),
            ("$('s').getElementById('r').id + ' ' + $('s').getElementById('r2') + ' ' + $('s').getElementById('a b')", "r null null"),
            ("M($('s').createSVGMatrix().translate(3, 4).inverse())", "1 0 0 1 -3 -4"),
            ("(() => { const p = $('s').createSVGPoint(); p.x = 5; p.y = 6; const q = p.matrixTransform($('r').getScreenCTM().inverse()); return q.x + ' ' + q.y; })()", "-2.5 -2"),
            ("(() => { const e = make('use'); e.setAttributeNS('http://www.w3.org/1999/xlink', 'xlink:href', '#x'); const old = e.href.baseVal; e.href.baseVal = '#y'; return old + ' ' + e.getAttribute('xlink:href') + ' ' + e.hasAttribute('href'); })()", "#x #y false"),
            ("make('linearGradient').gradientUnits.baseVal", "2"),
        ],
    );
}

#[test]
fn a_text_gives_the_places_of_its_characters() {
    let mut h = load(DRAWING);
    check(
        &mut h,
        &[
            ("$('t').getNumberOfChars() + ' ' + $('ts').getNumberOfChars()", "11 3"),
            ("$('t').getComputedTextLength() + ' ' + $('ts').getComputedTextLength() + ' ' + $('t').getSubStringLength(1, 2)", "55 15 10"),
            ("(() => { const a = $('t').getStartPositionOfChar(6), b = $('t').getEndPositionOfChar(6); return [a.x, a.y, b.x, b.y].join(); })()", "40,45,45,45"),
            ("R($('t').getExtentOfChar(1)) + ' ' + $('t').getRotationOfChar(1)", "15 37 5 10 0"),
            ("$('t').getCharNumAtPosition({ x: 17, y: 40 }) + ' ' + $('t').getCharNumAtPosition({ x: 0, y: 0 })", "1 -1"),
            ("error(() => $('t').getStartPositionOfChar(11)) + ' ' + error(() => $('t').getSubStringLength(11, 1))", "IndexSizeError IndexSizeError"),
            ("$('t').textLength.baseVal.value + ' ' + $('t').lengthAdjust.baseVal", "55 1"),
        ],
    );
}

#[test]
fn the_hit_test_finds_the_shapes() {
    let mut h = load(DRAWING);
    check(
        &mut h,
        &[
            // The drawing that shows last, a shape with only a stroke, a `use` element, and a text.
            ("[[25, 17], [30, 30], [60, 20], [119, 50], [99, 50], [130, 62], [165, 65], [22, 86]].map((p) => at(...p)).join()", "ir,r,p,s,c,pg,u,t"),
            ("[[190, 90], [31, 160], [20, 180], [300, 30]].map((p) => at(...p)).join()", "s,r2,s2,BODY"),
            ("getComputedStyle($('r')).pointerEvents", "auto"),
            ("($('c').style.pointerEvents = 'all', at(119, 50) + ' ' + getComputedStyle($('c')).pointerEvents)", "c all"),
            ("($('c').style.pointerEvents = 'visiblePainted', at(119, 50) + ' ' + getComputedStyle($('c')).pointerEvents)", "s visiblepainted"),
            ("($('c').setAttribute('style', ''), $('c').setAttribute('pointer-events', 'fill'), at(119, 50) + at(99, 50))", "cs"),
            ("($('r').style.pointerEvents = 'none', at(30, 30))", "s"),
            ("($('p').style.visibility = 'hidden', at(60, 20))", "s"),
            // The content takes the point also if the `svg` element does not.
            ("($('s').style.pointerEvents = 'none', $('c').style.pointerEvents = 'all', at(119, 50) + ' ' + at(190, 90))", "c BODY"),
        ],
    );
}

#[test]
fn a_clip_path_limits_the_hit_test() {
    let mut h = load(
        "<svg id=s width=100 height=100><clipPath id=k><circle cx=50 cy=50 r=20 /></clipPath><rect id=r width=100 height=100 clip-path='url(#k)' />\
         <svg id=in width=10 height=10><rect id=out width=90 height=10 /></svg><text id=t y=90 transform='translate(0 5)'>ab</text></svg>",
    );
    check(&mut h, &[("[[50, 50], [75, 50], [5, 5], [50, 5], [3, 93]].map((p) => at(...p)).join()", "r,s,out,s,t")]);
}

#[test]
fn the_user_sends_events_to_a_shape() {
    let mut h = load(
        "<style>rect:hover { fill: red }</style><a id=a href='#there'><svg id=s width=100 height=100><g id=g><rect id=r width=50 height=50 /></g></svg></a>\
         <script>var log = []; for (const t of ['click', 'mouseover']) document.addEventListener(t, (e) => log.push(t + ' ' + e.target.id + ' ' + e.composedPath().length));</script>",
    );
    h.moved(20.0, 20.0);
    h.settle();
    check(&mut h, &[("log.join()", "mouseover r 8"), ("$('r').matches(':hover') + ' ' + getComputedStyle($('r')).fill", "true rgb(255, 0, 0)")]);
    h.click(20.0, 20.0);
    check(&mut h, &[("log.slice(1).join() + ' ' + location.hash", "click r 8 #there")]);
    h.click(80.0, 80.0);
    check(&mut h, &[("log.slice(2).join()", "mouseover s 6,click s 6")]);
}

#[test]
fn the_geometry_of_input_that_is_not_trusted_has_an_end() {
    // Cycles and deep references.
    let mut h = load(
        "<svg id=s width=100 height=100><use id=u1 href='#u2' /><use id=u2 href='#u1' /><g id=loop><use id=u3 href='#loop' /></g>\
         <clipPath id=k clip-path='url(#k)'><rect width=100 height=100 /></clipPath><rect id=r width=100 height=100 clip-path='url(#k)' /><textPath id=tp href='#tp'>a</textPath></svg>",
    );
    check(
        &mut h,
        &[
            ("R($('u1').getBBox()) + ' ' + R($('loop').getBBox()) + ' ' + R($('tp').getBBox())", "0 0 0 0 0 0 0 0 0 0 0 0"),
            ("typeof at(50, 50)", "string"),
            ("M(make('g', { transform: 'scale(0)' }).getCTM()) + ' ' + typeof make('g', { transform: 'scale(1e38) scale(1e38)' }).getCTM().a", "0 0 0 0 0 0 number"),
            ("make('path', { d: 'M0 0' + 'L1e38 1e38L-1e38 -1e38'.repeat(9) }).getTotalLength() > 0", "true"),
        ],
    );
}

/// A loop of geometry calls costs steps, so the budget of a task ends it.
#[test]
fn the_geometry_of_a_large_path_costs_steps() {
    // A collection drops the lines that the page keeps. With a collection at each safepoint, each call makes them again.
    let mut h = common::empty();
    h.page.set_engine_setup(Box::new(|engine| engine.set_gc_stress(0)));
    let mut h = load_into(h, "<svg width=100 height=100><rect id=r width=9 height=9 /><path id=p /></svg>");
    let mut steps = |setup: &str, body: &str| {
        h.page.eval(&format!("{setup}; 0")).unwrap();
        h.page.eval(&format!("{body}; 0")).unwrap();
        h.page.dom().steps
    };
    let small = steps("$('p').setAttribute('d', 'M0 0' + 'L1 1L2 0'.repeat(10))", "$('p').isPointInFill({ x: 1, y: 1 })");
    let large = steps("$('p').setAttribute('d', 'M0 0' + 'L1 1L2 0'.repeat(10000))", "$('p').isPointInFill({ x: 1, y: 1 })");
    assert!(large > small + 20_000, "{small} {large}");
    let hit = steps("0", "document.elementFromPoint(90, 90)");
    assert!(hit > 20_000, "{hit}");
    // The points of one path are the points of one walk.
    let one = steps("$('p').getTotalLength()", "$('p').getPointAtLength(1)");
    assert!(one < 10_000, "{one}");
}
