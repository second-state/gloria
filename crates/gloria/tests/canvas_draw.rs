//! The 2D context of a canvas: the pixels of rectangles, paths, strokes, gradients, patterns, clipping regions,
//! transforms, shadows, images, and text.
//!
//! `row(y, from, to)` gives the alpha of the pixels of a row as text: `X` is 255, `.` is 0, and `+` is a value
//! between them. With `FixedText` and a font of 20px, the outline of a character is a rectangle that is 10px
//! wide and that goes from the baseline 16px up.

mod common;

use common::{harness, Harness, PLAIN};
use gloria::host::{FixedText, FontId, FontMetrics, FontQuery, ManualClock, ScriptedNetwork, TestEntropy, TextHost};
use gloria::page::{Hosts, Page, Viewport};

const TOOLS: &str = "<script>
var c = document.getElementById('c'), x = c.getContext('2d');
function px(a, b) { return Array.from(x.getImageData(a, b, 1, 1).data); }
function al(a, b) { return x.getImageData(a, b, 1, 1).data[3]; }
function row(y, from, to) { const d = x.getImageData(from, y, to - from, 1).data; let s = ''; for (let i = 3; i < d.length; i += 4) s += d[i] === 255 ? 'X' : d[i] === 0 ? '.' : '+'; return s; }
function col(a, from, to) { const d = x.getImageData(a, from, 1, to - from).data; let s = ''; for (let i = 3; i < d.length; i += 4) s += d[i] === 255 ? 'X' : d[i] === 0 ? '.' : '+'; return s; }
function area() { const d = x.getImageData(0, 0, c.width, c.height).data; let s = 0; for (let i = 3; i < d.length; i += 4) s += d[i]; return Math.round(s / 255); }
function fresh() { c.width = c.width; }
function name(f) { try { f(); return 'no error'; } catch (e) { return e.name; } }
function near(a, b, d = 2) { return a.length === b.length && a.every((v, i) => Math.abs(v - b[i]) <= d) ? true : JSON.stringify(a); }
function small(colors, w = 2) { const s = document.createElement('canvas'); s.width = w; s.height = colors.length / w; const y = s.getContext('2d'); colors.forEach((k, i) => { y.fillStyle = k; y.fillRect(i % w, Math.floor(i / w), 1, 1); }); return s; }
</script>";

fn page() -> Harness {
    harness(&format!("{PLAIN}<canvas id=c width=40 height=40></canvas>{TOOLS}"))
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ fresh(); {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn warnings(h: &mut Harness) -> Vec<String> {
    h.page.take_log().into_iter().map(|m| m.text).collect()
}

#[test]
fn rectangles() {
    let mut h = page();
    assert_eq!(eval(&mut h, "x.fillStyle = '#ff0000'; x.fillRect(10, 10, 10, 10); return [px(10, 10), px(19, 19), al(9, 10), al(20, 10), al(10, 20), area()]"), "[[255,0,0,255],[255,0,0,255],0,0,0,100]");
    // A negative size names the same rectangle. A size of zero draws nothing.
    assert_eq!(eval(&mut h, "x.fillRect(20, 20, -10, -10); x.fillRect(30, 30, 0, 5); return [row(10, 8, 22), area()]"), r#"["..XXXXXXXXXX..",100]"#);
    assert_eq!(eval(&mut h, "x.fillRect(0, 0, 40, 40); x.clearRect(12, 12, 2, 2); return [px(12, 12), al(11, 12), al(14, 13), area()]"), "[[0,0,0,0],255,255,1596]");
    // A rectangle on half pixels covers a half of each pixel.
    assert_eq!(eval(&mut h, "x.fillRect(0.5, 0, 1, 1); return near([al(0, 0), al(1, 0), al(2, 0)], [128, 128, 0], 1)"), "true");
    assert_eq!(eval(&mut h, "x.strokeRect(5.5, 5.5, 10, 10); return [row(5, 4, 18), row(6, 4, 18), row(15, 4, 18), area()]"), r#"[".XXXXXXXXXXX..",".X.........X..",".XXXXXXXXXXX..",40]"#);
    assert_eq!(eval(&mut h, "x.lineWidth = 2; x.strokeRect(5, 5, 0, 10); x.strokeRect(20, 20, 0, 0); return [row(10, 2, 8), area()]"), r#"["..XX..",20]"#);
    // An argument that is not finite draws nothing.
    assert_eq!(eval(&mut h, "x.fillRect(0, 0, Infinity, 10); x.fillRect(NaN, 0, 10, 10); x.strokeRect(0, 0, 10, NaN); x.clearRect(0, NaN, 1, 1); return area()"), "0");
    assert_eq!(eval(&mut h, "return name(() => x.fillRect(0, 0, 1))"), r#""TypeError""#);
}

#[test]
fn global_alpha_and_colors_with_alpha() {
    let mut h = page();
    assert_eq!(eval(&mut h, "x.globalAlpha = 0.5; x.fillStyle = '#ff0000'; x.fillRect(0, 0, 1, 1); return near(px(0, 0), [255, 0, 0, 128], 1)"), "true");
    assert_eq!(eval(&mut h, "x.fillStyle = '#0000ff'; x.fillRect(0, 0, 1, 1); x.globalAlpha = 0.5; x.fillStyle = '#ff0000'; x.fillRect(0, 0, 1, 1); return near(px(0, 0), [128, 0, 127, 255], 1)"), "true");
    assert_eq!(eval(&mut h, "x.fillStyle = 'rgba(0, 255, 0, 0.25)'; x.fillRect(0, 0, 1, 1); x.fillRect(0, 0, 1, 1); return near(px(0, 0), [0, 255, 0, 112], 2)"), "true");
    assert_eq!(eval(&mut h, "x.globalAlpha = 0; x.fillRect(0, 0, 10, 10); return area()"), "0");
}

#[test]
fn paths_and_fill_rules() {
    let mut h = page();
    // A triangle.
    assert_eq!(eval(&mut h, "x.moveTo(0, 0); x.lineTo(20, 0); x.lineTo(0, 20); x.fill(); return [al(2, 2), al(15, 15), al(0, 19), area()]"), "[255,0,128,200]");
    // A path that is not closed fills as a closed path. `beginPath` drops the path.
    assert_eq!(eval(&mut h, "x.rect(0, 0, 5, 5); x.beginPath(); x.moveTo(10, 10); x.lineTo(20, 10); x.lineTo(20, 20); x.fill(); return [al(0, 0), al(18, 12), area()]"), "[0,255,50]");
    // Two squares with the same direction: `nonzero` fills the hole, `evenodd` does not.
    let nested = "x.rect(0, 0, 30, 30); x.rect(10, 10, 10, 10);";
    assert_eq!(eval(&mut h, &format!("{nested} x.fill(); return [al(15, 15), area()]")), "[255,900]");
    assert_eq!(eval(&mut h, &format!("{nested} x.fill('evenodd'); return [al(15, 15), al(5, 5), area()]")), "[0,255,800]");
    assert_eq!(eval(&mut h, &format!("{nested} x.fill('nonzero'); return area()")), "900");
    // The other direction makes a hole with both rules.
    assert_eq!(eval(&mut h, "x.rect(0, 0, 30, 30); x.moveTo(10, 10); x.lineTo(10, 20); x.lineTo(20, 20); x.lineTo(20, 10); x.closePath(); x.fill(); return [al(15, 15), area()]"), "[0,800]");
    assert_eq!(eval(&mut h, "return [name(() => x.fill('odd')), name(() => x.clip('x')), name(() => x.isPointInPath(1, 1, 'x'))]"), r#"["TypeError","TypeError","TypeError"]"#);
    // `lineTo` without a point starts a subpath. `closePath` goes back to the start of the subpath.
    assert_eq!(eval(&mut h, "x.lineTo(5, 5); x.lineTo(15, 5); x.lineTo(15, 15); x.closePath(); x.lineTo(5, 15); x.lineTo(15, 15); x.fill(); return [al(13, 7), al(7, 13), area()]"), "[255,255,100]");
    // Arguments that are not finite add nothing.
    assert_eq!(eval(&mut h, "x.moveTo(0, 0); x.lineTo(10, 0); x.lineTo(NaN, 5); x.lineTo(10, 10); x.moveTo(Infinity, 0); x.bezierCurveTo(0, 0, 0, 0, 0, NaN); x.lineTo(0, 10); x.fill(); return area()"), "100");
}

#[test]
fn arcs_and_curves() {
    let mut h = page();
    // A circle: the area is pi r r.
    assert_eq!(eval(&mut h, "x.arc(20, 20, 10, 0, 2 * Math.PI); x.fill(); return [al(20, 20), al(20, 10) > 245, al(20, 9), al(12, 12) < 8, near([area()], [314], 1)]"), "[255,true,0,true,true]");
    // A half: clockwise from 0 to pi is the lower half (y grows down).
    assert_eq!(eval(&mut h, "x.arc(20, 20, 10, 0, Math.PI); x.fill(); return [al(20, 25), al(20, 15), near([area()], [157], 2)]"), "[255,0,true]");
    assert_eq!(eval(&mut h, "x.arc(20, 20, 10, 0, Math.PI, true); x.fill(); return [al(20, 25), al(20, 15), near([area()], [157], 2)]"), "[0,255,true]");
    // More than a full turn is a full circle. An arc connects to the last point with a line.
    assert_eq!(eval(&mut h, "x.arc(20, 20, 10, 0, 7); x.fill(); return near([area()], [314], 2)"), "true");
    assert_eq!(eval(&mut h, "x.moveTo(0, 20); x.arc(20, 20, 10, -Math.PI / 2, Math.PI / 2); x.fill(); return [al(5, 20), al(25, 20), al(5, 12)]"), "[255,255,0]");
    assert_eq!(eval(&mut h, "return [name(() => x.arc(0, 0, -1, 0, 1)), name(() => x.ellipse(0, 0, -1, 1, 0, 0, 1)), name(() => x.arcTo(0, 0, 1, 1, -1)), name(() => x.arc(0, 0, 1, 0))]"), r#"["IndexSizeError","IndexSizeError","IndexSizeError","TypeError"]"#);
    // An ellipse, and an ellipse with a rotation.
    assert_eq!(eval(&mut h, "x.ellipse(20, 20, 15, 5, 0, 0, 2 * Math.PI); x.fill(); return [al(6, 20), al(20, 16), al(20, 14), al(6, 16), near([area()], [236], 2)]"), "[255,255,0,0,true]");
    assert_eq!(eval(&mut h, "x.ellipse(20, 20, 15, 5, Math.PI / 2, 0, 2 * Math.PI); x.fill(); return [al(20, 6), al(16, 20), al(14, 20), near([area()], [236], 2)]"), "[255,255,0,true]");
    // A quadratic curve and a cubic curve stay in the hull of their points.
    assert_eq!(eval(&mut h, "x.moveTo(0, 0); x.quadraticCurveTo(40, 0, 40, 40); x.lineTo(0, 40); x.fill(); return [al(5, 35), al(38, 2), al(30, 6), near([area()], [1333], 3)]"), "[255,0,0,true]");
    assert_eq!(eval(&mut h, "x.moveTo(0, 40); x.bezierCurveTo(0, 0, 40, 0, 40, 40); x.fill(); return [al(20, 20), al(20, 8), al(2, 12), near([area()], [960], 4)]"), "[255,0,0,true]");
    // `arcTo` makes a round corner: the corner point is outside, and the line to the arc is in the path.
    assert_eq!(eval(&mut h, "x.moveTo(0, 0); x.lineTo(20, 0); x.arcTo(40, 0, 40, 20, 20); x.lineTo(40, 40); x.lineTo(0, 40); x.fill(); return [al(39, 0), al(36, 3), al(30, 12), near([area()], [1600 - 86], 3)]"), "[0,0,255,true]");
    // A radius of zero, or points on one line, give a line to the first point.
    assert_eq!(eval(&mut h, "x.moveTo(0, 0); x.arcTo(20, 0, 20, 20, 0); x.lineTo(0, 20); x.fill(); return area()"), "200");
    // A rounded rectangle.
    assert_eq!(eval(&mut h, "x.roundRect(0, 0, 20, 20, 5); x.fill(); return [al(0, 0), al(5, 5), al(19, 19), al(10, 0), near([area()], [379], 2)]"), "[0,255,0,255,true]");
    assert_eq!(eval(&mut h, "x.roundRect(0, 0, 20, 20, [10, 0]); x.fill(); return [al(0, 0), al(19, 0), al(19, 19), al(0, 19)]"), "[0,255,0,255]");
    assert_eq!(eval(&mut h, "x.roundRect(0, 0, 20, 20, [0, 0, { x: 10, y: 10 }, 0]); x.fill(); return [al(0, 0), al(19, 0), al(19, 19), al(0, 19)]"), "[255,255,0,255]");
    // Radii that are too large become smaller together. No radii is a rectangle.
    assert_eq!(eval(&mut h, "x.roundRect(0, 0, 20, 20, 100); x.fill(); return near([area()], [314], 2)"), "true");
    assert_eq!(eval(&mut h, "x.roundRect(0, 0, 20, 20); x.fill(); return area()"), "400");
    assert_eq!(eval(&mut h, "return [name(() => x.roundRect(0, 0, 1, 1, -1)), name(() => x.roundRect(0, 0, 1, 1, [])), name(() => x.roundRect(0, 0, 1, 1, [1, 2, 3, 4, 5])), name(() => x.roundRect(0, 0, 1))]"), r#"["RangeError","RangeError","RangeError","TypeError"]"#);
    assert_eq!(eval(&mut h, "x.roundRect(0, 0, 20, 20, NaN); x.roundRect(0, 0, NaN, 20, 1); x.fill(); return area()"), "0");
}

#[test]
fn strokes() {
    let mut h = page();
    let line = "x.lineWidth = 4; x.beginPath(); x.moveTo(5, 10); x.lineTo(25, 10);";
    assert_eq!(eval(&mut h, &format!("{line} x.stroke(); return [row(10, 0, 30), col(10, 6, 14), area()]")), r#"[".....XXXXXXXXXXXXXXXXXXXX.....","..XXXX..",80]"#);
    assert_eq!(eval(&mut h, &format!("{line} x.lineCap = 'square'; x.stroke(); return [row(10, 0, 30), area()]")), r#"["...XXXXXXXXXXXXXXXXXXXXXXXX...",96]"#);
    assert_eq!(eval(&mut h, &format!("{line} x.lineCap = 'round'; x.stroke(); return [row(10, 0, 30), row(8, 0, 30), near([area()], [80 + 12.57], 1)]")), r#"["...+XXXXXXXXXXXXXXXXXXXXXX+...","...++XXXXXXXXXXXXXXXXXXXX++...",true]"#);
    // The joins of a corner that points up.
    let corner = "x.lineWidth = 6; x.beginPath(); x.moveTo(5, 25); x.lineTo(15, 5); x.lineTo(25, 25);";
    assert_eq!(eval(&mut h, &format!("{corner} x.stroke(); return [al(15, 0) > 0, al(14, 2), al(15, 4)]")), "[true,255,255]");
    assert_eq!(eval(&mut h, &format!("{corner} x.lineJoin = 'round'; x.stroke(); return [al(15, 0), al(15, 2) > 0, al(15, 4)]")), "[0,true,255]");
    assert_eq!(eval(&mut h, &format!("{corner} x.lineJoin = 'bevel'; x.stroke(); return [al(15, 0), al(15, 2), al(15, 4)]")), "[0,0,255]");
    // A miter that is longer than the limit is a bevel.
    assert_eq!(eval(&mut h, &format!("{corner} x.miterLimit = 2; x.stroke(); return [al(15, 0), al(15, 2), al(15, 4)]")), "[0,0,255]");
    // A closed path has a join at its start, and no caps.
    assert_eq!(eval(&mut h, "x.lineWidth = 4; x.lineCap = 'square'; x.moveTo(10, 10); x.lineTo(30, 10); x.lineTo(30, 30); x.lineTo(10, 30); x.closePath(); x.stroke(); return [al(8, 8), al(31, 31), al(7, 10), area()]"), "[255,255,0,320]");
    // The transform at the time of the stroke gives the width of the line.
    assert_eq!(eval(&mut h, "x.moveTo(5, 10); x.lineTo(25, 10); x.scale(1, 4); x.lineWidth = 2; x.stroke(); return [col(10, 4, 16), area()]"), r#"["..XXXXXXXX..",160]"#);
    // A stroke over itself in one path is one layer.
    assert_eq!(eval(&mut h, "x.globalAlpha = 0.5; x.lineWidth = 4; x.moveTo(5, 10); x.lineTo(25, 10); x.moveTo(15, 0); x.lineTo(15, 20); x.stroke(); return near([al(15, 10), al(6, 10)], [128, 128], 1)"), "true");
    assert_eq!(eval(&mut h, "return name(() => x.stroke({}))"), r#""TypeError""#);
}

#[test]
fn dashes() {
    let mut h = page();
    let line = "x.lineWidth = 2; x.moveTo(0, 5); x.lineTo(20, 5);";
    assert_eq!(eval(&mut h, &format!("x.setLineDash([4, 2]); {line} x.stroke(); return row(5, 0, 20)")), r#""XXXX..XXXX..XXXX..XX""#);
    assert_eq!(eval(&mut h, &format!("x.setLineDash([4, 2]); x.lineDashOffset = 2; {line} x.stroke(); return row(5, 0, 20)")), r#""XX..XXXX..XXXX..XXXX""#);
    assert_eq!(eval(&mut h, &format!("x.setLineDash([4, 2]); x.lineDashOffset = -1; {line} x.stroke(); return row(5, 0, 20)")), r#"".XXXX..XXXX..XXXX..X""#);
    // A list with an odd number of items counts two times: 3 on, 3 off.
    assert_eq!(eval(&mut h, &format!("x.setLineDash([3]); {line} x.stroke(); return row(5, 0, 20)")), r#""XXX...XXX...XXX...XX""#);
    // Each dash has caps.
    assert_eq!(eval(&mut h, &format!("x.setLineDash([2, 6]); x.lineCap = 'square'; {line} x.stroke(); return row(5, 0, 20)")), r#""XXX....XXXX....XXXX.""#);
    // A list of zeros, and an empty list, give a solid line.
    assert_eq!(eval(&mut h, &format!("x.setLineDash([0, 0]); {line} x.stroke(); return row(5, 0, 20)")), r#""XXXXXXXXXXXXXXXXXXXX""#);
    assert_eq!(eval(&mut h, &format!("x.setLineDash([4, 2]); x.setLineDash([]); {line} x.stroke(); return row(5, 0, 20)")), r#""XXXXXXXXXXXXXXXXXXXX""#);
    // The dashes go around a corner.
    assert_eq!(eval(&mut h, "x.lineWidth = 2; x.setLineDash([8, 4]); x.moveTo(1, 1); x.lineTo(11, 1); x.lineTo(11, 21); x.stroke(); return [row(1, 0, 13), col(11, 0, 21)]"), r#"[".XXXXXXXX....","...XXXXXXXX....XXXXXX"]"#);
}

#[test]
fn gradients() {
    let mut h = page();
    assert_eq!(
        eval(&mut h, "const g = x.createLinearGradient(0, 0, 40, 0); g.addColorStop(0, '#ff0000'); g.addColorStop(1, '#0000ff'); x.fillStyle = g; x.fillRect(0, 0, 40, 40); return [near(px(0, 5), [252, 0, 3, 255], 3), near(px(20, 30), [124, 0, 131, 255], 4), near(px(39, 0), [3, 0, 252, 255], 3)]"),
        "[true,true,true]"
    );
    // The color before the first stop and after the last stop is the color of that stop.
    assert_eq!(eval(&mut h, "const g = x.createLinearGradient(10, 0, 30, 0); g.addColorStop(0.25, '#ff0000'); g.addColorStop(0.75, '#0000ff'); x.fillStyle = g; x.fillRect(0, 0, 40, 1); return [px(0, 0), px(14, 0), px(26, 0), px(39, 0), near(px(20, 0), [121, 0, 134, 255], 8)]"), "[[255,0,0,255],[255,0,0,255],[0,0,255,255],[0,0,255,255],true]");
    // Two stops at one offset make a hard change. The stops keep the order of the calls.
    assert_eq!(eval(&mut h, "const g = x.createLinearGradient(0, 0, 40, 0); g.addColorStop(0.5, '#ff0000'); g.addColorStop(0.5, '#0000ff'); g.addColorStop(0, '#00ff00'); g.addColorStop(1, '#ffffff'); x.fillStyle = g; x.fillRect(0, 0, 40, 1); return [near(px(19, 0), [245, 10, 0, 255], 12), near(px(21, 0), [10, 10, 255, 255], 12), near(px(1, 0), [10, 245, 0, 255], 12)]"), "[true,true,true]");
    // A vertical gradient with alpha.
    assert_eq!(eval(&mut h, "const g = x.createLinearGradient(0, 0, 0, 40); g.addColorStop(0, 'rgba(255, 0, 0, 1)'); g.addColorStop(1, 'rgba(255, 0, 0, 0)'); x.fillStyle = g; x.fillRect(0, 0, 40, 40); return [near([al(5, 0), al(5, 20), al(5, 39)], [252, 124, 3], 4), px(5, 20)[0]]"), "[true,255]");
    // The transform of the draw moves the gradient.
    assert_eq!(eval(&mut h, "const g = x.createLinearGradient(0, 0, 10, 0); g.addColorStop(0, '#ff0000'); g.addColorStop(1, '#0000ff'); x.fillStyle = g; x.translate(10, 0); x.scale(2, 1); x.fillRect(-5, 0, 20, 1); return [px(5, 0), near(px(20, 0), [124, 0, 131, 255], 8), px(34, 0)]"), "[[255,0,0,255],true,[0,0,255,255]]");
    // A stroke with a gradient.
    assert_eq!(eval(&mut h, "const g = x.createLinearGradient(0, 0, 40, 0); g.addColorStop(0, '#ff0000'); g.addColorStop(1, '#0000ff'); x.strokeStyle = g; x.lineWidth = 4; x.moveTo(0, 10); x.lineTo(40, 10); x.stroke(); return [px(1, 10)[0] > 240, px(38, 10)[2] > 240, al(20, 13)]"), "[true,true,0]");
    // Radial: two circles with one center, and a cone from a small circle to a large circle beside it.
    assert_eq!(eval(&mut h, "const g = x.createRadialGradient(20, 20, 0, 20, 20, 20); g.addColorStop(0, '#ffffff'); g.addColorStop(1, '#000000'); x.fillStyle = g; x.fillRect(0, 0, 40, 40); return [px(20, 20)[0] > 240, near(px(30, 20), [121, 121, 121, 255], 8), px(39, 20)[0] < 12, px(0, 0), near(px(20, 10), [134, 134, 134, 255], 8)]"), "[true,true,true,[0,0,0,255],true]");
    assert_eq!(eval(&mut h, "const g = x.createRadialGradient(20, 20, 5, 20, 20, 10); g.addColorStop(0, '#ff0000'); g.addColorStop(1, '#0000ff'); x.fillStyle = g; x.fillRect(0, 0, 40, 40); return [px(20, 20), px(23, 20), px(39, 39), near(px(27, 20), [121, 0, 134, 255], 16)]"), "[[255,0,0,255],[255,0,0,255],[0,0,255,255],true]");
    // The cone of two circles that do not contain each other leaves the pixels outside of the cone as they are.
    assert_eq!(eval(&mut h, "const g = x.createRadialGradient(10, 20, 2, 30, 20, 6); g.addColorStop(0, '#ff0000'); g.addColorStop(1, '#0000ff'); x.fillStyle = g; x.fillRect(0, 0, 40, 40); return [near(px(8, 20), [248, 0, 7, 255], 6), px(30, 20)[2] > 200, al(10, 2), al(1, 25), al(39, 20)]"), "[true,true,0,0,255]");
    // Conic: the angle starts at the x axis and grows clockwise.
    let conic = "g.addColorStop(0, '#ff0000'); g.addColorStop(0.25, '#ff0000'); g.addColorStop(0.25, '#00ff00'); g.addColorStop(0.5, '#00ff00'); g.addColorStop(0.5, '#0000ff'); g.addColorStop(0.75, '#0000ff'); g.addColorStop(0.75, '#ffffff'); g.addColorStop(1, '#ffffff'); x.fillStyle = g; x.fillRect(0, 0, 40, 40);";
    assert_eq!(eval(&mut h, &format!("const g = x.createConicGradient(0, 20, 20); {conic} return [px(30, 30), px(10, 30), px(10, 10), px(30, 10)]")), "[[255,0,0,255],[0,255,0,255],[0,0,255,255],[255,255,255,255]]");
    assert_eq!(eval(&mut h, &format!("const g = x.createConicGradient(Math.PI / 2, 20, 20); {conic} return [px(30, 30), px(10, 30), px(10, 10), px(30, 10)]")), "[[255,255,255,255],[255,0,0,255],[0,255,0,255],[0,0,255,255]]");
    // A gradient without stops, between two equal points, or between two equal circles, paints nothing.
    assert_eq!(eval(&mut h, "x.fillStyle = x.createLinearGradient(0, 0, 40, 0); x.fillRect(0, 0, 40, 40); const g = x.createLinearGradient(5, 5, 5, 5); g.addColorStop(0, 'red'); x.fillStyle = g; x.fillRect(0, 0, 40, 40); const r = x.createRadialGradient(5, 5, 3, 5, 5, 3); r.addColorStop(0, 'red'); x.fillStyle = r; x.fillRect(0, 0, 40, 40); return area()"), "0");
    // One stop is one color.
    assert_eq!(eval(&mut h, "const g = x.createLinearGradient(0, 0, 40, 0); g.addColorStop(0.5, '#102030'); x.fillStyle = g; x.fillRect(0, 0, 40, 1); return [px(0, 0), px(39, 0)]"), "[[16,32,48,255],[16,32,48,255]]");
    assert_eq!(
        eval(&mut h, "const g = x.createLinearGradient(0, 0, 1, 1); return [name(() => g.addColorStop(2, 'red')), name(() => g.addColorStop(-0.1, 'red')), name(() => g.addColorStop(0, 'nocolor')), name(() => g.addColorStop(NaN, 'red')), name(() => x.createRadialGradient(0, 0, -1, 0, 0, 1)), name(() => x.createLinearGradient(0, 0, NaN, 0)), name(() => x.createConicGradient(0, 0)), name(() => g.addColorStop.call({}, 0, 'red'))]"),
        r#"["IndexSizeError","IndexSizeError","SyntaxError","TypeError","IndexSizeError","TypeError","TypeError","TypeError"]"#
    );
}

#[test]
fn patterns() {
    let mut h = page();
    let s = "const s = small(['#ff0000', '#00ff00', '#0000ff', '#ffffff']);";
    assert_eq!(eval(&mut h, &format!("{s} x.fillStyle = x.createPattern(s, 'repeat'); x.fillRect(0, 0, 6, 6); return [px(0, 0), px(1, 0), px(2, 0), px(3, 1), px(0, 3), al(6, 0), area()]")), "[[255,0,0,255],[0,255,0,255],[255,0,0,255],[255,255,255,255],[0,0,255,255],0,36]");
    assert_eq!(eval(&mut h, &format!("{s} x.fillStyle = x.createPattern(s, 'no-repeat'); x.fillRect(0, 0, 6, 6); return [px(1, 1), al(2, 0), al(0, 2), area()]")), "[[255,255,255,255],0,0,4]");
    assert_eq!(eval(&mut h, &format!("{s} x.fillStyle = x.createPattern(s, 'repeat-x'); x.fillRect(0, 0, 6, 6); return [px(2, 1), al(0, 2), area()]")), "[[0,0,255,255],0,12]");
    assert_eq!(eval(&mut h, &format!("{s} x.fillStyle = x.createPattern(s, 'repeat-y'); x.fillRect(0, 0, 6, 6); return [px(1, 2), al(2, 0), area()]")), "[[0,255,0,255],0,12]");
    assert_eq!(eval(&mut h, &format!("{s} x.fillStyle = x.createPattern(s, null); x.fillRect(0, 0, 6, 6); const a = area(); fresh(); x.fillStyle = x.createPattern(s, ''); x.fillRect(0, 0, 6, 6); return [a, area()]")), "[36,36]");
    // The pattern starts at the origin of the coordinates of the draw.
    assert_eq!(eval(&mut h, &format!("{s} x.fillStyle = x.createPattern(s, 'repeat'); x.translate(1, 0); x.fillRect(0, 0, 6, 6); return [al(0, 0), px(1, 0), px(2, 0)]")), "[0,[255,0,0,255],[0,255,0,255]]");
    assert_eq!(eval(&mut h, &format!("{s} x.fillStyle = x.createPattern(s, 'repeat'); x.fillRect(1, 0, 6, 6); return [px(1, 0), px(2, 0)]")), "[[0,255,0,255],[255,0,0,255]]");
    // The transform of the pattern.
    assert_eq!(eval(&mut h, &format!("{s} const p = x.createPattern(s, 'repeat'); p.setTransform({{ e: 1 }}); x.fillStyle = p; x.fillRect(0, 0, 6, 6); return [px(0, 0), px(1, 0)]")), "[[0,255,0,255],[255,0,0,255]]");
    assert_eq!(eval(&mut h, &format!("{s} const p = x.createPattern(s, 'repeat'); p.setTransform(new DOMMatrix().scale(2)); x.imageSmoothingEnabled = false; x.fillStyle = p; x.fillRect(0, 0, 8, 8); return [px(0, 0), px(1, 1), px(2, 0), px(3, 3), px(4, 0)]")), "[[255,0,0,255],[255,0,0,255],[0,255,0,255],[255,255,255,255],[255,0,0,255]]");
    assert_eq!(eval(&mut h, &format!("{s} const p = x.createPattern(s, 'repeat'); p.setTransform({{ e: 1 }}); p.setTransform(); x.fillStyle = p; x.fillRect(0, 0, 6, 6); return px(0, 0)")), "[255,0,0,255]");
    // The pattern keeps the pixels that the canvas had at the call.
    assert_eq!(eval(&mut h, &format!("{s} const p = x.createPattern(s, 'repeat'); s.getContext('2d').clearRect(0, 0, 2, 2); s.width = 1; x.fillStyle = p; x.fillRect(0, 0, 2, 2); return [px(0, 0), px(1, 1)]")), "[[255,0,0,255],[255,255,255,255]]");
    // A pattern as the style of a stroke.
    assert_eq!(eval(&mut h, &format!("{s} x.strokeStyle = x.createPattern(s, 'repeat'); x.lineWidth = 2; x.moveTo(0, 1); x.lineTo(6, 1); x.stroke(); return [px(0, 0), px(1, 1), al(0, 2)]")), "[[255,0,0,255],[255,255,255,255],0]");
    assert_eq!(
        eval(&mut h, &format!("{s} const z = document.createElement('canvas'); z.width = 0; return [name(() => x.createPattern(s, 'both')), name(() => x.createPattern(s)), name(() => x.createPattern({{}}, 'repeat')), name(() => x.createPattern(z, 'repeat')), x.createPattern(new Image(), 'repeat')]")),
        r#"["SyntaxError","TypeError","TypeError","InvalidStateError",null]"#
    );
}

#[test]
fn clipping_regions() {
    let mut h = page();
    assert_eq!(eval(&mut h, "x.rect(10, 10, 10, 10); x.clip(); x.fillRect(0, 0, 40, 40); return [al(10, 10), al(9, 10), al(20, 19), area()]"), "[255,0,0,100]");
    // The new region is the intersection with the old region.
    assert_eq!(eval(&mut h, "x.rect(10, 10, 10, 10); x.clip(); x.beginPath(); x.rect(15, 0, 20, 40); x.clip(); x.fillRect(0, 0, 40, 40); return [row(12, 8, 22), area()]"), r#"[".......XXXXX..",50]"#);
    // `restore` gives the region of the `save`. `reset` and a new size drop the region.
    assert_eq!(eval(&mut h, "x.save(); x.rect(0, 0, 5, 5); x.clip(); x.restore(); x.fillRect(0, 0, 40, 40); return area()"), "1600");
    assert_eq!(eval(&mut h, "x.rect(0, 0, 5, 5); x.clip(); x.reset(); x.fillRect(0, 0, 40, 40); return area()"), "1600");
    assert_eq!(eval(&mut h, "x.rect(0, 0, 30, 30); x.rect(10, 10, 10, 10); x.clip('evenodd'); x.fillRect(0, 0, 40, 40); return [al(15, 15), area()]"), "[0,800]");
    // The region has soft sides, and it uses the transform of the path.
    assert_eq!(eval(&mut h, "x.rect(0.5, 0, 10, 10); x.clip(); x.fillRect(0, 0, 40, 40); return near([al(0, 0), al(10, 0), al(5, 5)], [128, 128, 255], 1)"), "true");
    assert_eq!(eval(&mut h, "x.scale(2, 2); x.rect(1, 1, 4, 4); x.resetTransform(); x.clip(); x.fillRect(0, 0, 40, 40); return [al(2, 2), al(1, 1), al(9, 9), al(10, 10), area()]"), "[255,0,255,0,64]");
    // An empty path makes an empty region.
    assert_eq!(eval(&mut h, "x.clip(); x.fillRect(0, 0, 40, 40); x.strokeRect(5, 5, 5, 5); return area()"), "0");
    // The region limits `clearRect`, strokes, images, and text. It does not limit `putImageData`.
    assert_eq!(eval(&mut h, "x.fillRect(0, 0, 40, 40); x.rect(0, 0, 10, 10); x.clip(); x.clearRect(0, 0, 40, 40); return [al(5, 5), al(15, 15), area()]"), "[0,255,1500]");
    assert_eq!(eval(&mut h, "const s = small(['#ff0000'], 1); x.rect(0, 0, 10, 10); x.clip(); x.drawImage(s, 0, 0, 40, 40); x.font = '20px serif'; x.fillText('ab', 0, 36); x.putImageData(new ImageData(new Uint8ClampedArray([1, 2, 3, 4]), 1), 30, 30); return [area(), px(30, 30)]"), "[100,[1,2,3,4]]");
}

#[test]
fn transforms() {
    let mut h = page();
    assert_eq!(eval(&mut h, "x.scale(2, 2); x.fillRect(1, 1, 2, 2); return [row(3, 0, 8), area()]"), r#"["..XXXX..",16]"#);
    assert_eq!(eval(&mut h, "x.translate(20, 20); x.rotate(Math.PI / 2); x.fillRect(0, 0, 10, 2); return [col(19, 18, 32), al(21, 25), area()]"), r#"["..XXXXXXXXXX..",0,20]"#);
    // The points of the current default path use the transform at the time of each call.
    assert_eq!(eval(&mut h, "x.moveTo(0, 0); x.lineTo(10, 0); x.translate(0, 10); x.lineTo(10, 0); x.scale(100, 100); x.fill(); return [al(8, 5), al(2, 8), area()]"), "[255,0,50]");
    // A transform without an inverse: nothing is drawn, and nothing fails.
    assert_eq!(eval(&mut h, "x.scale(0, 0); x.fillRect(0, 0, 10, 10); x.strokeRect(0, 0, 10, 10); x.rect(0, 0, 5, 5); x.fill(); x.stroke(); x.drawImage(c, 0, 0); x.font = '20px serif'; x.fillText('a', 5, 5); x.arcTo(1, 1, 2, 2, 1); return [area(), x.isPointInStroke(0, 0)]"), "[0,false]");
    // A skew.
    assert_eq!(eval(&mut h, "x.transform(1, 0, 1, 1, 0, 0); x.fillRect(0, 0, 10, 10); return [al(2, 8), al(12, 8), al(18, 2), area()]"), "[0,255,0,100]");
}

#[test]
fn filters() {
    let mut h = page();
    // A color filter changes each pixel of the shape with the matrix of Filter Effects 1. The luminance of red is
    // 0.2126.
    assert_eq!(eval(&mut h, "x.filter = 'grayscale(1)'; x.fillStyle = '#ff0000'; x.fillRect(10, 10, 10, 10); return [px(15, 15), al(9, 15), area()]"), "[[54,54,54,255],0,100]");
    assert_eq!(eval(&mut h, "x.filter = 'invert(1)'; x.fillStyle = '#ff0000'; x.fillRect(0, 0, 4, 4); return px(1, 1)"), "[0,255,255,255]");
    assert_eq!(eval(&mut h, "x.filter = 'opacity(0.5)'; x.fillRect(0, 0, 4, 4); return near(px(1, 1), [0, 0, 0, 128], 1)"), "true");
    // The functions apply in their order.
    assert_eq!(eval(&mut h, "x.filter = 'invert(1) grayscale(1)'; x.fillStyle = '#ff0000'; x.fillRect(0, 0, 4, 4); return px(1, 1)"), "[201,201,201,255]");
    // A blur spreads the shape outside of its edges, and the sum of the alpha stays.
    assert_eq!(eval(&mut h, "x.filter = 'blur(2px)'; x.fillRect(15, 15, 10, 10); return [al(20, 20) > 200, al(13, 20) > 10, al(13, 20) < 128, al(5, 20), near([area()], [100], 3)]"), "[true,true,true,0,true]");
    // A drop shadow is under the shape; `currentColor` is the color of the `canvas` element.
    assert_eq!(eval(&mut h, "c.style.color = '#0000ff'; x.filter = 'drop-shadow(10px 0 0 currentColor)'; x.fillStyle = '#ff0000'; x.fillRect(2, 2, 6, 6); c.style.color = ''; return [px(3, 3), px(15, 3), al(19, 3), area()]"), "[[255,0,0,255],[0,0,255,255],0,72]");
    // The filter is in the state of `save` and `restore`. A value that does not parse changes nothing.
    assert_eq!(eval(&mut h, "x.filter = 'invert(1)'; x.save(); x.filter = 'none'; x.filter = 'blur(-1px)'; const inner = x.filter; x.restore(); x.fillRect(0, 0, 4, 4); return [inner, x.filter, px(1, 1)]"), r#"["none","invert(1)",[255,255,255,255]]"#);
    // A list with `url()` draws as `none`: a canvas has no SVG filter.
    assert_eq!(eval(&mut h, "x.filter = 'url(#f) invert(1)'; x.fillRect(0, 0, 4, 4); return [x.filter, px(1, 1)]"), r#"["url(#f) invert(1)",[0,0,0,255]]"#);
    // The filter applies to strokes, images, and text. `clearRect` and `putImageData` have no filter.
    assert_eq!(eval(&mut h, "x.filter = 'invert(1)'; x.lineWidth = 2; x.strokeRect(3, 3, 6, 6); return px(3, 5)"), "[255,255,255,255]");
    assert_eq!(eval(&mut h, "x.filter = 'invert(1)'; x.drawImage(small(['#00ff00'], 1), 2, 2, 4, 4); return px(3, 3)"), "[255,0,255,255]");
    assert_eq!(eval(&mut h, "x.filter = 'invert(1)'; x.font = '20px serif'; x.fillText('a', 0, 20); return px(5, 10)"), "[255,255,255,255]");
    assert_eq!(eval(&mut h, "x.fillRect(0, 0, 40, 40); x.filter = 'blur(4px) invert(1)'; x.clearRect(2, 2, 6, 6); x.putImageData(new ImageData(2, 2), 20, 20); return [px(1, 1), px(3, 3), 1600 - area()]"), "[[0,0,0,255],[0,0,0,0],40]");
    // The shadow comes from the filtered shape. The global alpha and the clipping region apply after the filter.
    assert_eq!(eval(&mut h, "x.filter = 'invert(1)'; x.shadowColor = '#ff0000'; x.shadowOffsetX = 20; x.globalAlpha = 0.5; x.fillStyle = '#000000'; x.fillRect(2, 2, 6, 6); return [near(px(3, 3), [255, 255, 255, 128], 1), near(px(23, 3), [255, 0, 0, 128], 1)]"), "[true,true]");
    assert_eq!(eval(&mut h, "x.rect(0, 0, 20, 40); x.clip(); x.filter = 'blur(3px)'; x.fillRect(10, 10, 20, 20); return [al(19, 20) > 0, al(20, 20), al(25, 20)]"), "[true,0,0]");
    // A shape outside of the bitmap brings its blur and its shadow into the bitmap.
    assert_eq!(eval(&mut h, "x.filter = 'drop-shadow(30px 0 0 #ff0000)'; x.fillRect(-20, 0, 10, 10); return [px(15, 5), area()]"), "[[255,0,0,255],100]");
    assert_eq!(eval(&mut h, "x.filter = 'blur(2px)'; x.fillRect(-10, 0, 10, 10); return [al(0, 5) > 100, al(1, 5) > 0, al(8, 5)]"), "[true,true,0]");
    // The operator `copy` clears the bitmap outside of the filtered shape.
    assert_eq!(eval(&mut h, "x.fillRect(0, 0, 40, 40); x.globalCompositeOperation = 'copy'; x.filter = 'invert(1)'; x.fillRect(10, 10, 4, 4); return [px(11, 11), al(30, 30)]"), "[[255,255,255,255],0]");
    assert!(warnings(&mut h).is_empty());
}

#[test]
fn shadows() {
    let mut h = page();
    let on = "x.shadowColor = '#ff0000'; x.shadowOffsetX = 20;";
    assert_eq!(eval(&mut h, &format!("{on} x.fillRect(2, 2, 6, 6); return [px(3, 3), px(23, 3), al(15, 3), area()]")), "[[0,0,0,255],[255,0,0,255],0,72]");
    // The offsets do not use the transform.
    assert_eq!(eval(&mut h, &format!("{on} x.scale(2, 2); x.fillRect(1, 1, 3, 3); return [al(3, 3), al(23, 3), al(27, 7), al(28, 3), area()]")), "[255,255,255,0,72]");
    // A shape outside of the bitmap gives a shadow in the bitmap.
    assert_eq!(eval(&mut h, "x.shadowColor = '#ff0000'; x.shadowOffsetX = 50; x.fillRect(-40, 0, 10, 10); return [px(10, 5), area()]"), "[[255,0,0,255],100]");
    // The blur makes the sides soft: the shadow is larger, and its sum stays.
    assert_eq!(eval(&mut h, "x.shadowColor = '#ff0000'; x.shadowOffsetY = 20; x.shadowBlur = 6; x.fillRect(15, 5, 10, 10); const a = al(20, 30), b = al(14, 30), e = al(8, 30); return [a > 200, b > 20 && b < 160, e < 12, near([area()], [200], 6), px(20, 30)[0]]"), "[true,true,true,true,255]");
    // The alpha of the color, and the global alpha, apply to the shadow.
    assert_eq!(eval(&mut h, "x.shadowColor = 'rgba(255, 0, 0, 0.5)'; x.shadowOffsetX = 20; x.fillRect(2, 2, 6, 6); return near(px(23, 3), [255, 0, 0, 128], 1)"), "true");
    assert_eq!(eval(&mut h, &format!("{on} x.globalAlpha = 0.5; x.fillRect(2, 2, 6, 6); return near([al(23, 3), al(3, 3)], [128, 128], 1)")), "true");
    // The shadow of a shape with alpha is weaker.
    assert_eq!(eval(&mut h, &format!("{on} x.fillStyle = 'rgba(0, 0, 0, 0.5)'; x.fillRect(2, 2, 6, 6); return near([al(23, 3)], [128], 1)")), "true");
    // No shadow: a transparent color, or no offset and no blur. `clearRect` and `putImageData` have no shadow.
    assert_eq!(eval(&mut h, "x.shadowOffsetX = 20; x.shadowBlur = 3; x.fillRect(2, 2, 6, 6); return area()"), "36");
    assert_eq!(eval(&mut h, &format!("{on} x.fillRect(0, 0, 40, 40); x.clearRect(2, 2, 6, 6); x.putImageData(new ImageData(2, 2), 10, 10); return 1600 - area()")), "40");
    // A stroke, an image, and text have shadows. The shadow is under the shape.
    assert_eq!(eval(&mut h, &format!("{on} x.lineWidth = 2; x.strokeRect(3, 3, 6, 6); return [px(22, 5), al(25, 6)]")), "[[255,0,0,255],0]");
    assert_eq!(eval(&mut h, &format!("{on} x.drawImage(small(['#00ff00'], 1), 2, 2, 4, 4); return [px(3, 3), px(23, 3)]")), "[[0,255,0,255],[255,0,0,255]]");
    assert_eq!(eval(&mut h, &format!("{on} x.font = '20px serif'; x.fillText('a', 0, 20); return [px(5, 10), px(25, 10)]")), "[[0,0,0,255],[255,0,0,255]]");
    assert_eq!(eval(&mut h, "x.shadowColor = '#ff0000'; x.shadowOffsetX = 2; x.fillRect(2, 2, 6, 6); return [px(7, 3), px(8, 3)]"), "[[0,0,0,255],[255,0,0,255]]");
    // The clipping region limits the shadow.
    assert_eq!(eval(&mut h, &format!("{on} x.rect(0, 0, 15, 40); x.clip(); x.fillRect(2, 2, 6, 6); return area()")), "36");
}

#[test]
fn images() {
    let mut h = page();
    let s = "const s = small(['#ff0000', '#00ff00', '#0000ff', 'rgba(255, 255, 255, 0.5)']);";
    assert_eq!(eval(&mut h, &format!("{s} x.drawImage(s, 5, 5); return [px(5, 5), px(6, 5), px(5, 6), near(px(6, 6), [255, 255, 255, 128], 1), area()]")), "[[255,0,0,255],[0,255,0,255],[0,0,255,255],true,4]");
    // A larger size without smoothing: each pixel of the image is a square.
    assert_eq!(eval(&mut h, &format!("{s} x.imageSmoothingEnabled = false; x.drawImage(s, 0, 0, 8, 8); return [px(0, 0), px(3, 3), px(4, 0), px(7, 3), px(0, 4), px(3, 7)]")), "[[255,0,0,255],[255,0,0,255],[0,255,0,255],[0,255,0,255],[0,0,255,255],[0,0,255,255]]");
    // With smoothing, the colors mix between the centers of the pixels of the image, and not at the sides.
    assert_eq!(eval(&mut h, &format!("{s} x.drawImage(s, 0, 0, 8, 8); const m = px(4, 0); return [px(0, 0), px(7, 0), m[0] > 60 && m[0] < 200 && m[1] > 60 && m[1] < 200, al(8, 0)]")), "[[255,0,0,255],[0,255,0,255],true,0]");
    // A source rectangle. The filter does not read pixels outside of it.
    assert_eq!(eval(&mut h, &format!("{s} x.drawImage(s, 1, 0, 1, 1, 10, 10, 6, 6); return [px(10, 10), px(15, 15), al(9, 10), area()]")), "[[0,255,0,255],[0,255,0,255],0,36]");
    // A source rectangle that is partly outside of the image: only the part in the image shows.
    assert_eq!(eval(&mut h, &format!("{s} x.imageSmoothingEnabled = false; x.drawImage(s, 1, 1, 2, 2, 0, 0, 8, 8); return [al(0, 0), al(3, 3), al(4, 0), area()]")), "[128,128,0,8]");
    assert_eq!(eval(&mut h, &format!("{s} x.drawImage(s, 5, 5, 2, 2, 0, 0, 8, 8); return area()")), "0");
    // Negative sizes name the same rectangles.
    assert_eq!(eval(&mut h, &format!("{s} x.imageSmoothingEnabled = false; x.drawImage(s, 2, 2, -2, -2, 8, 8, -8, -8); return [px(0, 0), px(7, 0), px(0, 7)]")), "[[255,0,0,255],[0,255,0,255],[0,0,255,255]]");
    // The transform, the global alpha, and the compositing operation apply.
    assert_eq!(eval(&mut h, &format!("{s} x.imageSmoothingEnabled = false; x.globalAlpha = 0.5; x.translate(10, 0); x.scale(2, 2); x.drawImage(s, 0, 0); return [near(px(10, 0), [255, 0, 0, 128], 1), near(px(13, 1), [0, 255, 0, 128], 1), al(9, 0)]")), "[true,true,0]");
    // A canvas draws itself: the image is the bitmap before the call.
    assert_eq!(eval(&mut h, "x.fillStyle = '#ff0000'; x.fillRect(0, 0, 10, 10); x.drawImage(c, 5, 5); return [px(12, 12), al(15, 15), al(25, 25), area()]"), "[[255,0,0,255],0,0,175]");
    // A canvas without a context is transparent.
    assert_eq!(eval(&mut h, "x.fillRect(0, 0, 40, 40); x.globalCompositeOperation = 'copy'; x.drawImage(document.createElement('canvas'), 0, 0); return area()"), "0");
    assert_eq!(
        eval(&mut h, &format!("{s} const z = document.createElement('canvas'); z.height = 0; return [name(() => x.drawImage(z, 0, 0)), name(() => x.drawImage({{}}, 0, 0)), name(() => x.drawImage(s)), name(() => x.drawImage(s, 0)), name(() => x.drawImage(document.body, 0, 0)), name(() => x.drawImage(s, NaN, 0)), name(() => x.drawImage(s, 0, 0, 0, 5)), name(() => x.drawImage(new Image(), 0, 0)), area()]")),
        r#"["InvalidStateError","TypeError","TypeError","TypeError","TypeError","no error","no error","no error",0]"#
    );
}

#[test]
fn images_of_img_elements() {
    let mut h = page();
    // The PNG file of a canvas is the image of an `img` element.
    eval(&mut h, "const s = small(['#ff0000', '#00ff00', '#0000ff', '#ffffff']); globalThis.img = new Image(); img.src = s.toDataURL(); globalThis.broken = new Image(); broken.src = 'data:image/png;base64,AAAA'; globalThis.svg = new Image(); svg.src = \"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><rect width='5' height='10' fill='%23ff0000'/></svg>\"; return 1");
    h.settle();
    assert_eq!(eval(&mut h, "return [img.complete, img.naturalWidth, svg.naturalWidth, broken.naturalWidth]"), "[true,2,10,0]");
    assert_eq!(eval(&mut h, "x.drawImage(img, 3, 3); return [px(3, 3), px(4, 3), px(3, 4), px(4, 4), area()]"), "[[255,0,0,255],[0,255,0,255],[0,0,255,255],[255,255,255,255],4]");
    assert_eq!(eval(&mut h, "x.fillStyle = x.createPattern(img, 'repeat'); x.fillRect(0, 0, 4, 4); return [px(2, 2), px(3, 3)]"), "[[255,0,0,255],[255,255,255,255]]");
    assert_eq!(eval(&mut h, "return [name(() => x.drawImage(broken, 0, 0)), name(() => x.createPattern(broken, 'repeat'))]"), r#"["InvalidStateError","InvalidStateError"]"#);
    // An SVG image has no pixels of its own: the page draws it at the size of the call.
    assert_eq!(eval(&mut h, "x.drawImage(svg, 0, 0); return [px(2, 5), al(7, 5), area()]"), "[[255,0,0,255],0,50]");
    assert_eq!(eval(&mut h, "x.drawImage(svg, 0, 0, 40, 40); return [px(19, 20), al(20, 20), area()]"), "[[255,0,0,255],0,800]");
    assert_eq!(eval(&mut h, "x.scale(4, 4); x.drawImage(svg, 0, 0, 5, 10, 0, 0, 5, 10); return [px(19, 39), al(20, 20), area()]"), "[[255,0,0,255],0,800]");
    // An image of the document, with a size of CSS that the canvas does not use.
    let mut h = harness(&format!("{PLAIN}<canvas id=c width=40 height=40></canvas>{TOOLS}<img id=i style='width: 100px'>"));
    eval(&mut h, "document.getElementById('i').src = small(['#ff0000', '#00ff00']).toDataURL(); return 1");
    h.settle();
    assert_eq!(eval(&mut h, "x.drawImage(document.getElementById('i'), 0, 0); return [px(0, 0), px(1, 0), area()]"), "[[255,0,0,255],[0,255,0,255],2]");
}

#[test]
fn text() {
    let mut h = page();
    let font = "x.font = '20px serif';";
    assert_eq!(eval(&mut h, &format!("{font} x.fillText('ab', 0, 20); return [row(10, 0, 22), col(5, 2, 22), area()]")), r#"["XXXXXXXXXXXXXXXXXXXX..","..XXXXXXXXXXXXXXXX..",320]"#);
    assert_eq!(eval(&mut h, &format!("{font} x.fillStyle = '#ff0000'; x.fillText('a', 5.5, 20); return [px(6, 10), near([al(5, 10), al(15, 10)], [128, 128], 1)]")), "[[255,0,0,255],true]");
    // A space has no outline.
    assert_eq!(eval(&mut h, &format!("{font} x.fillText('a b', 0, 20); return row(10, 0, 32)")), r#""XXXXXXXXXX..........XXXXXXXXXX..""#);
    // The alignment.
    for (align, direction, expected) in [
        ("left", "ltr", "..........XXXXXXXXXXXXXXXXXXXX"),
        ("start", "ltr", "..........XXXXXXXXXXXXXXXXXXXX"),
        ("center", "ltr", "XXXXXXXXXXXXXXXXXXXX.........."),
        ("right", "ltr", "XXXXXXXXXX...................."),
        ("end", "ltr", "XXXXXXXXXX...................."),
        ("start", "rtl", "XXXXXXXXXX...................."),
        ("end", "rtl", "..........XXXXXXXXXXXXXXXXXXXX"),
        ("left", "rtl", "..........XXXXXXXXXXXXXXXXXXXX"),
    ] {
        let got = eval(&mut h, &format!("{font} x.textAlign = '{align}'; x.direction = '{direction}'; x.fillText('ab', 10, 20); return row(10, 0, 30)"));
        assert_eq!(got, format!("\"{expected}\""), "{align} {direction}");
    }
    // The baseline: the ascent of the font is 16 and the descent is 4.
    for (baseline, top) in [("alphabetic", 4), ("top", 20), ("middle", 10), ("ideographic", 0), ("bottom", 0)] {
        let got = eval(&mut h, &format!("{font} x.textBaseline = '{baseline}'; x.fillText('a', 0, 20); return [al(5, {top}), {top} === 0 ? 0 : al(5, {top} - 1), al(5, {top} + 15), al(5, {top} + 16)]"));
        assert_eq!(got, "[255,0,255,0]", "{baseline}");
    }
    // The hanging baseline is at 0.8 of the ascent.
    assert_eq!(eval(&mut h, &format!("{font} x.textBaseline = 'hanging'; x.fillText('a', 0, 20); return [al(5, 15), near([al(5, 16)], [51], 4), al(5, 17), al(5, 31), near([al(5, 32)], [204], 4), al(5, 33)]")), "[0,true,255,255,true,0]");
    // A text that is wider than the maximum width becomes narrower. A narrower text stays.
    assert_eq!(eval(&mut h, &format!("{font} x.fillText('abcd', 0, 20, 20); return [row(10, 0, 22), area()]")), r#"["XXXXXXXXXXXXXXXXXXXX..",320]"#);
    assert_eq!(eval(&mut h, &format!("{font} x.fillText('a', 0, 20, 20); return area()")), "160");
    assert_eq!(eval(&mut h, &format!("{font} x.textAlign = 'center'; x.fillText('abcd', 20, 20, 20); return row(10, 8, 32)")), r#""..XXXXXXXXXXXXXXXXXXXX..""#);
    assert_eq!(eval(&mut h, &format!("{font} x.fillText('a', 0, 20, 0); x.fillText('a', 0, 20, -1); x.fillText('a', 0, 20, NaN); x.fillText('a', NaN, 20); x.fillText('', 0, 20); return area()")), "0");
    assert_eq!(eval(&mut h, "return [name(() => x.fillText('a', 0)), name(() => x.strokeText('a')), name(() => x.measureText())]"), r#"["TypeError","TypeError","TypeError"]"#);
    // The stroke of the outlines.
    assert_eq!(eval(&mut h, &format!("{font} x.lineWidth = 2; x.strokeText('a', 10, 30); return [row(14, 8, 22), row(20, 8, 22), area()]")), r#"[".XXXXXXXXXXXX.",".XX........XX.",104]"#);
    // The spacing after each character, and after each space.
    assert_eq!(eval(&mut h, &format!("{font} x.letterSpacing = '5px'; x.fillText('ab', 0, 20); return [row(10, 0, 27), x.measureText('ab').width]")), r#"["XXXXXXXXXX.....XXXXXXXXXX..",30]"#);
    assert_eq!(eval(&mut h, &format!("{font} x.font = '10px serif'; x.wordSpacing = '5px'; x.fillText('a b', 0, 20); return [row(15, 0, 22), x.measureText('a b').width]")), r#"["XXXXX..........XXXXX..",20]"#);
    // The transform applies to text. Tabs and line ends are spaces.
    assert_eq!(eval(&mut h, &format!("{font} x.scale(0.5, 0.5); x.fillText('a\\n\\tb', 0, 20); return [row(5, 0, 22), area()]")), r#"["XXXXX..........XXXXX..",80]"#);
    // A gradient as the style of text.
    assert_eq!(eval(&mut h, &format!("{font} const g = x.createLinearGradient(0, 0, 20, 0); g.addColorStop(0, '#ff0000'); g.addColorStop(1, '#0000ff'); x.fillStyle = g; x.fillText('ab', 0, 20); return [px(0, 10)[0] > 230, px(19, 10)[2] > 230]")), "[true,true]");
}

#[test]
fn text_metrics() {
    let mut h = page();
    let read = "((m) => [m.width, m.actualBoundingBoxLeft, m.actualBoundingBoxRight, m.actualBoundingBoxAscent, m.actualBoundingBoxDescent, m.fontBoundingBoxAscent, m.fontBoundingBoxDescent, m.emHeightAscent, m.emHeightDescent, m.alphabeticBaseline, m.ideographicBaseline].map((v) => Math.round(v * 100) / 100 + 0))";
    assert_eq!(eval(&mut h, &format!("x.font = '20px serif'; return {read}(x.measureText('abc'))")), "[30,0,30,16,0,16,4,16,4,0,-4]");
    assert_eq!(eval(&mut h, &format!("x.font = '20px serif'; x.textAlign = 'center'; x.textBaseline = 'top'; return {read}(x.measureText('abc'))")), "[30,15,15,0,16,0,20,0,20,-16,-20]");
    assert_eq!(eval(&mut h, &format!("x.font = '20px serif'; x.textAlign = 'right'; x.textBaseline = 'bottom'; return {read}(x.measureText('ab'))")), "[20,20,0,20,-4,20,0,20,0,4,0]");
    // The default font is 10px. A wide character is 1 em wide. An empty text has no size.
    assert_eq!(eval(&mut h, "return [x.measureText('abcd').width, x.measureText('\\u4e2d').width, x.measureText('').width, x.measureText('').actualBoundingBoxRight, x.measureText(5).width, x.measureText('a') instanceof TextMetrics, String(x.measureText('a'))]"), r#"[20,10,0,0,5,true,"[object TextMetrics]"]"#);
    // The spaces at the ends count for the width, and not for the box of the ink.
    assert_eq!(eval(&mut h, "x.font = '20px serif'; const m = x.measureText(' a '); return [m.width, m.actualBoundingBoxLeft, m.actualBoundingBoxRight]"), "[30,-10,20]");
}

/// A Text interface without `outline`: the default of the trait.
struct NoOutlines(FixedText);

impl TextHost for NoOutlines {
    fn font(&mut self, query: &FontQuery) -> FontId {
        self.0.font(query)
    }
    fn metrics(&mut self, font: FontId, size: f32) -> FontMetrics {
        self.0.metrics(font, size)
    }
    fn measure(&mut self, font: FontId, size: f32, text: &str) -> f32 {
        self.0.measure(font, size, text)
    }
}

#[test]
fn a_host_without_outlines_measures_text_and_draws_none() {
    let net = ScriptedNetwork::new();
    let hosts = Hosts { text: Box::new(NoOutlines(FixedText::new())), network: Box::new(net.clone()), clock: Box::new(ManualClock::new()), entropy: Box::new(TestEntropy::new()) };
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    page.load_html(&format!("<canvas id=c width=40 height=40></canvas>{TOOLS}"), "http://portal.test/");
    page.pump();
    let got = page.eval("x.font = '20px serif'; x.fillText('ab', 0, 20); x.strokeText('ab', 0, 20); x.fillText('c', 0, 20); const m = x.measureText('abc'); JSON.stringify([area(), m.width, m.actualBoundingBoxRight, m.actualBoundingBoxAscent, m.actualBoundingBoxDescent])").unwrap();
    assert_eq!(got, "[0,30,30,16,4]");
    let warnings: Vec<String> = page.take_log().into_iter().map(|m| m.text).collect();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("TextHost::outline"), "{warnings:?}");
}

#[test]
fn path_objects() {
    let mut h = page();
    assert_eq!(eval(&mut h, "const p = new Path2D(); p.rect(5, 5, 10, 10); x.fill(p); return [al(5, 5), al(15, 15), area(), String(p), p instanceof Path2D]"), r#"[255,0,100,"[object Path2D]",true]"#);
    // The path data of SVG.
    assert_eq!(eval(&mut h, "x.fill(new Path2D('M5 5h10v10h-10z')); return area()"), "100");
    assert_eq!(eval(&mut h, "x.fill(new Path2D('M 0 0 L 20 0 L 0 20 Z m 20 20 l 10 0 l 0 10 l -10 0 z')); return [al(2, 2), al(25, 25), area()]"), "[255,255,300]");
    assert_eq!(eval(&mut h, "x.fill(new Path2D('M20 10 A10 10 0 1 1 20 30 A10 10 0 1 1 20 10Z')); return near([area()], [314], 2)"), "true");
    // Path data with an error gives the part before the error.
    assert_eq!(eval(&mut h, "x.fill(new Path2D('M0 0h10v10h-10z M20 20 L x')); x.fill(new Path2D('nothing')); return area()"), "100");
    // A copy does not change with its source.
    assert_eq!(eval(&mut h, "const p = new Path2D(); p.rect(0, 0, 10, 10); const q = new Path2D(p); p.rect(20, 20, 10, 10); x.fill(q); return area()"), "100");
    // The transform of the context applies when the path is used, to the whole path.
    assert_eq!(eval(&mut h, "const p = new Path2D(); p.rect(0, 0, 5, 5); x.translate(10, 10); x.scale(2, 2); x.fill(p); return [al(10, 10), al(19, 19), al(9, 9), area()]"), "[255,255,0,100]");
    // The current default path stays as it is.
    assert_eq!(eval(&mut h, "x.rect(0, 0, 5, 5); const p = new Path2D(); p.rect(20, 20, 5, 5); x.fill(p); x.clearRect(0, 0, 40, 40); x.fill(); return [al(2, 2), al(22, 22)]"), "[255,0]");
    // The rule, the stroke, and the clip of a path object.
    let nested = "const p = new Path2D(); p.rect(0, 0, 30, 30); p.rect(10, 10, 10, 10);";
    assert_eq!(eval(&mut h, &format!("{nested} x.fill(p, 'evenodd'); return area()")), "800");
    assert_eq!(eval(&mut h, &format!("{nested} x.clip(p, 'evenodd'); x.fillRect(0, 0, 40, 40); return area()")), "800");
    assert_eq!(eval(&mut h, "const p = new Path2D('M5 10H25'); x.lineWidth = 4; x.stroke(p); return area()"), "80");
    // `addPath` with a transform.
    assert_eq!(eval(&mut h, "const p = new Path2D(), q = new Path2D(); q.rect(0, 0, 5, 5); p.addPath(q); p.addPath(q, { e: 10, f: 10 }); p.addPath(q, new DOMMatrix().translate(20, 20).scale(2)); x.fill(p); return [al(2, 2), al(12, 12), al(29, 29), al(7, 7), area()]"), "[255,255,255,0,150]");
    assert_eq!(eval(&mut h, "const p = new Path2D(), q = new Path2D(); q.rect(0, 0, 5, 5); p.addPath(q, { a: NaN }); x.fill(p); return [area(), name(() => p.addPath({})), name(() => p.addPath()), name(() => Path2D()), name(() => p.rect.call({}, 0, 0, 1, 1))]"), r#"[0,"TypeError","TypeError","TypeError","TypeError"]"#);
    // The other path functions.
    assert_eq!(eval(&mut h, "const p = new Path2D(); p.moveTo(0, 0); p.lineTo(10, 0); p.quadraticCurveTo(10, 10, 0, 10); p.closePath(); p.arc(30, 30, 5, 0, 7); p.ellipse(30, 10, 5, 2, 0, 0, 7); p.roundRect(0, 20, 10, 10, 2); p.moveTo(20, 20); p.bezierCurveTo(25, 20, 25, 25, 20, 25); p.arcTo(15, 25, 15, 20, 2); x.fill(p); return area() > 250"), "true");
}

#[test]
fn points_in_paths_and_strokes() {
    let mut h = page();
    assert_eq!(eval(&mut h, "x.rect(10, 10, 10, 10); return [x.isPointInPath(15, 15), x.isPointInPath(5, 15), x.isPointInPath(10, 10), x.isPointInPath(20.5, 15), x.isPointInPath(NaN, 15), x.isPointInPath(15, Infinity)]"), "[true,false,true,false,false,false]");
    // The point is in the coordinates of the bitmap: the transform at the call does not move it.
    assert_eq!(eval(&mut h, "x.translate(10, 10); x.rect(0, 0, 10, 10); x.scale(5, 5); return [x.isPointInPath(15, 15), x.isPointInPath(5, 5)]"), "[true,false]");
    let nested = "x.rect(0, 0, 30, 30); x.rect(10, 10, 10, 10);";
    assert_eq!(eval(&mut h, &format!("{nested} return [x.isPointInPath(15, 15), x.isPointInPath(15, 15, 'nonzero'), x.isPointInPath(15, 15, 'evenodd'), x.isPointInPath(5, 5, 'evenodd')]")), "[true,true,false,true]");
    // A path object uses the transform at the call.
    assert_eq!(eval(&mut h, "const p = new Path2D(); p.rect(0, 0, 10, 10); x.translate(20, 20); return [x.isPointInPath(p, 25, 25), x.isPointInPath(p, 5, 5), x.isPointInPath(p, 25, 25, 'evenodd')]"), "[true,false,true]");
    assert_eq!(eval(&mut h, "x.lineWidth = 4; x.moveTo(5, 10); x.lineTo(25, 10); return [x.isPointInStroke(15, 11.5), x.isPointInStroke(15, 12.5), x.isPointInStroke(4, 10), x.isPointInStroke(15, NaN)]"), "[true,false,false,false]");
    assert_eq!(eval(&mut h, "x.lineWidth = 4; x.lineCap = 'square'; const p = new Path2D('M5 10H25'); return [x.isPointInStroke(p, 4, 10), x.isPointInStroke(p, 2, 10)]"), "[true,false]");
    // The dashes count.
    assert_eq!(eval(&mut h, "x.lineWidth = 4; x.setLineDash([5, 5]); x.moveTo(0, 10); x.lineTo(30, 10); return [x.isPointInStroke(2, 10), x.isPointInStroke(7, 10), x.isPointInStroke(12, 10)]"), "[true,false,true]");
    // The calls draw nothing.
    assert_eq!(eval(&mut h, "x.rect(0, 0, 10, 10); x.isPointInPath(5, 5); x.isPointInStroke(0, 0); return area()"), "0");
}

#[test]
fn the_limits_of_text_give_a_warning() {
    let mut h = page();
    assert_eq!(eval(&mut h, "const t = 'a'.repeat(70000); x.fillText(t, 0, 20); return [area(), x.measureText(t).width]"), "[0,0]");
    let got = warnings(&mut h);
    assert_eq!(got.iter().filter(|w| w.contains("65536 bytes")).count(), 1, "{got:?}");
}
