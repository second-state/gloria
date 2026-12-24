//! The limits of a canvas for input that is not trusted: the size of a bitmap, the memory of the canvases of a
//! page, the length of a path, a dash list, the stack of states, and the stops of a gradient.

mod common;

use common::{harness, Harness, PLAIN};
use gloria::canvas::{MAX_PAGE_BYTES, MAX_PIXELS, MAX_SIDE};

const PAGE: &str = "<canvas id=c width=10 height=10></canvas><script>var c = document.getElementById('c'), x = c.getContext('2d');
function make(w, h) { const d = document.createElement('canvas'); d.width = w; d.height = h; return d; }
function name(f) { try { f(); return 'no error'; } catch (e) { return e.name; } }
</script>";

fn page() -> Harness {
    harness(&format!("{PLAIN}{PAGE}"))
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The warnings of the console log that have a text.
fn warnings(h: &mut Harness, text: &str) -> usize {
    h.page.take_log().into_iter().filter(|m| m.text.contains(text)).count()
}

#[test]
fn a_bitmap_is_made_at_the_first_draw() {
    let mut h = page();
    assert_eq!(h.page.canvas_memory(), 0);
    // The largest canvas: the context costs nothing before a draw.
    assert_eq!(eval(&mut h, "globalThis.d = make(4096, 4096); globalThis.y = d.getContext('2d'); y.fillStyle = 'red'; y.save(); y.beginPath(); y.rect(0, 0, 5, 5); y.clearRect(0, 0, 10, 10); return [d.width, y.isContextLost()]"), "[4096,false]");
    assert_eq!(h.page.canvas_memory(), 0);
    assert_eq!(eval(&mut h, "x.fillRect(0, 0, 1, 1); return 1"), "1");
    assert_eq!(h.page.canvas_memory(), 400);
    assert_eq!(eval(&mut h, "y.fillRect(0, 0, 1, 1); return Array.from(y.getImageData(0, 0, 1, 1).data)"), "[255,0,0,255]");
    assert_eq!(h.page.canvas_memory(), 400 + MAX_PIXELS * 4);
    // A new size frees the bitmap.
    assert_eq!(eval(&mut h, "d.width = 5; c.height = 10; return 1"), "1");
    assert_eq!(h.page.canvas_memory(), 0);
    // A read makes no bitmap.
    assert_eq!(eval(&mut h, "x.getImageData(0, 0, 1, 1); c.toDataURL(); x.isPointInPath(0, 0); x.clearRect(0, 0, 5, 5); return 1"), "1");
    assert_eq!(h.page.canvas_memory(), 0);
    assert_eq!(warnings(&mut h, "canvas"), 0);
}

#[test]
fn a_canvas_that_is_too_large_has_no_bitmap() {
    let mut h = page();
    eval(&mut h, "x.fillRect(0, 0, 1, 1); return 1");
    for (w, hh) in [(MAX_SIDE + 1, 1), (1, MAX_SIDE + 1), (4097, 4097), (2_000_000_000, 2_000_000_000)] {
        let got = eval(
            &mut h,
            &format!(
                "const d = make({w}, {hh}), y = d.getContext('2d'); y.fillRect(0, 0, 10, 10); y.rect(0, 0, 5, 5); y.clip(); y.stroke(); y.drawImage(c, 0, 0); y.putImageData(new ImageData(1, 1), 0, 0); y.fillText('a', 0, 10); return [y instanceof CanvasRenderingContext2D, d.getContext('2d') === y, d.width, y.isContextLost(), Array.from(y.getImageData(0, 0, 1, 1).data), d.toDataURL(), y.isPointInPath(1, 1), y.createPattern(d, 'repeat'), name(() => x.drawImage(d, 0, 0)), y.measureText('ab').width]"
            ),
        );
        assert_eq!(got, format!("[true,true,{w},false,[0,0,0,0],\"data:,\",true,null,\"no error\",10]"), "{w} by {hh}");
        assert_eq!(h.page.canvas_memory(), 400, "only the small canvas has a bitmap");
        assert_eq!(warnings(&mut h, "it has no bitmap"), 1, "one warning for each context");
    }
    // `toBlob` gives `null`. The same canvas without a context gives the same results.
    assert_eq!(eval(&mut h, "globalThis.got = 'none'; make(20000, 2).toBlob((b) => { got = b; }); return [make(20000, 2).toDataURL(), x.createPattern(make(20000, 2), 'repeat')]"), r#"["data:,",null]"#);
    h.clock.advance(1.0);
    h.settle();
    assert_eq!(h.page.eval("String(got)").unwrap(), "null");
    // A smaller size makes the canvas work again, and a larger size stops it again.
    assert_eq!(eval(&mut h, "const d = make(20000, 2), y = d.getContext('2d'); d.width = 2; y.fillRect(0, 0, 2, 2); const a = y.getImageData(0, 0, 1, 1).data[3]; d.height = 20000; y.fillRect(0, 0, 2, 2); return [a, y.getImageData(0, 0, 1, 1).data[3]]"), "[255,0]");
    // The largest sizes work.
    assert_eq!(eval(&mut h, &format!("const d = make({MAX_SIDE}, 2), y = d.getContext('2d'); y.fillRect({MAX_SIDE} - 1, 1, 1, 1); const url = d.toDataURL(); return [y.getImageData({MAX_SIDE} - 1, 1, 1, 1).data[3], url.startsWith('data:image/png;base64,iVBOR'), url.length > 200]")), "[255,true,true]");
    // The box of the element has the size of the attributes.
    let mut h = harness(&format!("{PLAIN}<canvas id=c width=20000 height=30></canvas><script>document.getElementById('c').getContext('2d').fillRect(0, 0, 5, 5)</script>"));
    assert_eq!(h.rect("c").width, 20000.0);
    assert_eq!(warnings(&mut h, "it has no bitmap"), 1);
}

#[test]
fn the_canvases_of_a_page_share_a_limit_of_memory() {
    let mut h = page();
    let each = MAX_PIXELS * 4;
    let count = MAX_PAGE_BYTES / each;
    // The canvases that the limit permits work. The next one loses its context.
    assert_eq!(eval(&mut h, &format!("globalThis.all = []; for (let i = 0; i < {count} + 1; i++) {{ const d = make(4096, 4096), y = d.getContext('2d'); y.fillRect(0, 0, 1, 1); all.push(y); }} return all.map((y) => y.isContextLost() ? 'lost' : y.getImageData(0, 0, 1, 1).data[3])")), "[255,255,255,255,\"lost\"]");
    assert_eq!(h.page.canvas_memory(), count * each);
    assert_eq!(warnings(&mut h, "lost its context"), 1);
    // A context without a bitmap draws nothing and reads transparent black.
    assert_eq!(eval(&mut h, "const y = all[4]; y.fillRect(0, 0, 9, 9); y.rect(0, 0, 5, 5); y.clip(); return [Array.from(y.getImageData(0, 0, 1, 1).data), y.canvas.toDataURL(), name(() => x.drawImage(y.canvas, 0, 0)), x.createPattern(y.canvas, 'repeat')]"), r#"[[0,0,0,0],"data:,","no error",null]"#);
    // The memory of a canvas that no script holds comes back after a collection, and a new size brings a lost
    // context back.
    assert_eq!(eval(&mut h, "globalThis.lost = all[4]; all.length = 2; return 1"), "1");
    // The list of the changes of the tree holds the elements until the next update of the page.
    h.settle();
    h.page.gc();
    assert_eq!(h.page.canvas_memory(), 2 * each);
    assert_eq!(eval(&mut h, "const y = make(4096, 4096).getContext('2d'); y.fillRect(0, 0, 1, 1); all.push(y); const was = lost.isContextLost(); lost.fillRect(0, 0, 1, 1); const still = lost.isContextLost(); lost.canvas.width = 10; lost.fillRect(0, 0, 1, 1); return [y.isContextLost(), was, still, lost.isContextLost(), lost.getImageData(0, 0, 1, 1).data[3]]"), "[false,true,true,false,255]");
    assert_eq!(h.page.canvas_memory(), 3 * each + 10 * 4096 * 4);
    eval(&mut h, "globalThis.all = null; globalThis.lost = null; return 1");
    h.settle();
    h.page.gc();
    assert_eq!(h.page.canvas_memory(), 0);
}

#[test]
fn a_host_sets_a_smaller_limit_of_memory() {
    let mut h = page();
    h.page.set_canvas_limit(100 * 100 * 4);
    assert_eq!(eval(&mut h, "const a = make(100, 100).getContext('2d'); a.fillRect(0, 0, 1, 1); const b = make(10, 10).getContext('2d'); b.fillRect(0, 0, 1, 1); globalThis.keep = [a, b]; return [a.isContextLost(), b.isContextLost()]"), "[false,true]");
    assert_eq!(h.page.canvas_memory(), 100 * 100 * 4);
    // The limit is never more than the limit of the engine.
    h.page.set_canvas_limit(usize::MAX);
    assert_eq!(eval(&mut h, "const b = keep[1]; b.canvas.width = 10; b.fillRect(0, 0, 1, 1); return b.isContextLost()"), "false");
}

#[test]
fn the_masks_of_clipping_regions_count_for_the_limit() {
    let mut h = page();
    // One bitmap of 64 MiB, and a mask of 16 MiB for each saved clipping region.
    let masks = (MAX_PAGE_BYTES - MAX_PIXELS * 4) / MAX_PIXELS;
    assert_eq!(eval(&mut h, &format!("globalThis.d = make(4096, 4096); globalThis.y = d.getContext('2d'); y.fillRect(0, 0, 1, 1); y.rect(0, 0, 2, 2); let n = 0; while (!y.isContextLost() && n < 100) {{ y.save(); y.clip(); n++; }} return [n, y.isContextLost()]")), format!("[{},true]", masks + 1));
    assert_eq!(h.page.canvas_memory(), 0);
    assert_eq!(warnings(&mut h, "lost its context"), 1);
    // A clip without `save` frees the mask before it.
    assert_eq!(eval(&mut h, "d.width = 4096; y.fillRect(0, 0, 1, 1); y.rect(0, 0, 2, 2); for (let i = 0; i < 20; i++) y.clip(); return y.isContextLost()"), "false");
    assert_eq!(h.page.canvas_memory(), MAX_PIXELS * 5);
    assert_eq!(eval(&mut h, "y.reset(); return 1"), "1");
    assert_eq!(h.page.canvas_memory(), 0);
}

#[test]
fn a_path_has_a_largest_number_of_segments() {
    let mut h = page();
    assert_eq!(eval(&mut h, "x.moveTo(0, 0); for (let i = 0; i < 200100; i++) x.lineTo(i % 7, i % 5); x.rect(0, 0, 10, 10); x.fill(); const p = new Path2D(); for (let i = 0; i < 200100; i++) p.lineTo(i % 7, i % 5); p.rect(0, 0, 10, 10); x.fill(p); return [x.getImageData(9, 9, 1, 1).data[3], x.isPointInPath(9, 9), x.isPointInPath(p, 9, 9)]"), "[0,false,false]");
    assert_eq!(warnings(&mut h, "more than 200000 segments"), 1);
    // `beginPath` makes the path work again.
    assert_eq!(eval(&mut h, "x.beginPath(); x.rect(0, 0, 10, 10); x.fill(); return x.getImageData(9, 9, 1, 1).data[3]"), "255");
    // Path data of SVG has the same limit.
    assert_eq!(eval(&mut h, "const p = new Path2D('M0 0' + 'h1v1'.repeat(150000) + 'M0 0h10v10h-10z'); return x.isPointInPath(p, 5, 9)"), "false");
}

#[test]
fn the_other_lists_have_limits() {
    let mut h = page();
    assert_eq!(eval(&mut h, "x.setLineDash([1, 2]); x.setLineDash(new Array(1025).fill(1)); const a = x.getLineDash(); x.setLineDash(new Array(1024).fill(1)); return [a, x.getLineDash().length]"), "[[1,2],1024]");
    assert_eq!(warnings(&mut h, "dash list"), 1);
    // An odd list counts two times: 513 items are 1026 items.
    assert_eq!(eval(&mut h, "x.setLineDash([3]); x.setLineDash(new Array(513).fill(1)); return x.getLineDash()"), "[3,3]");
    // `save` does nothing at 1024 states.
    assert_eq!(eval(&mut h, "for (let i = 1; i <= 1100; i++) { x.lineWidth = i; x.save(); } x.lineWidth = 5000; let n = 0, last = 5000; for (;;) { x.restore(); if (x.lineWidth === last) break; last = x.lineWidth; n++; } return [n, last]"), "[1024,1]");
    assert_eq!(warnings(&mut h, "saved states"), 1);
    assert_eq!(eval(&mut h, "const g = x.createLinearGradient(0, 0, 10, 0); for (let i = 0; i < 1024; i++) g.addColorStop(0, '#ff0000'); g.addColorStop(1, '#0000ff'); g.addColorStop(1, '#0000ff'); x.fillStyle = g; x.fillRect(0, 0, 10, 10); return Array.from(x.getImageData(9, 0, 1, 1).data)"), "[255,0,0,255]");
    assert_eq!(warnings(&mut h, "color stops"), 2);
}

#[test]
fn a_shadow_with_a_very_large_blur_does_not_take_much_time_or_memory() {
    let mut h = page();
    assert_eq!(eval(&mut h, "x.shadowColor = '#ff0000'; x.shadowBlur = 1e9; x.shadowOffsetX = 1e9; x.fillRect(0, 0, 5, 5); x.shadowOffsetX = 0; x.fillRect(0, 0, 5, 5); x.lineWidth = 1e9; x.strokeRect(0, 0, 5, 5); return x.getImageData(2, 2, 1, 1).data[3]"), "255");
    // Numbers at the end of the range of a float.
    assert_eq!(eval(&mut h, "x.reset(); x.fillRect(-1e30, -1e30, 2e30, 2e30); x.moveTo(1e300, 0); x.lineTo(0, 1e300); x.lineTo(-1e300, -1e300); x.fill(); x.stroke(); x.arc(0, 0, 1e30, 0, 7); x.fill(); x.scale(1e200, 1e200); x.scale(1e200, 1e200); x.fillRect(0, 0, 1, 1); x.setLineDash([1e-30, 1e-30]); x.strokeRect(0, 0, 10, 10); return typeof x.getImageData(0, 0, 1, 1).data[3]"), r#""number""#);
}

#[test]
fn a_filter_with_a_very_large_reach_draws_without_the_filter() {
    let mut h = page();
    // The buffer of the filter is the shape and the reach of the filter, inside the bitmap and the reach around
    // it. Above `filter::MAX_PIXELS` the page draws the shape without the filter and writes a warning.
    assert_eq!(eval(&mut h, "const d = make(2000, 2000).getContext('2d'); d.filter = 'blur(1000px)'; d.fillStyle = '#ff0000'; d.fillRect(0, 0, 2000, 2000); return Array.from(d.getImageData(0, 0, 1, 1).data)"), "[255,0,0,255]");
    assert_eq!(warnings(&mut h, "without the filter"), 1);
    // A blur of a small shape on a large bitmap needs a small buffer: the filter applies.
    assert_eq!(eval(&mut h, "const d = make(2000, 2000).getContext('2d'); d.filter = 'blur(1000px)'; d.fillRect(1000, 1000, 2, 2); return d.getImageData(1000, 1000, 1, 1).data[3] < 255"), "true");
    // A number at the end of the range of a float. The blur has its largest radius: its work is more than the
    // usual step budget.
    h.page.set_step_budget(0);
    assert_eq!(eval(&mut h, "x.filter = 'blur(1e30px) hue-rotate(1e30deg)'; x.fillRect(0, 0, 5, 5); x.fillRect(-1e30, -1e30, 2e30, 2e30); return typeof x.getImageData(0, 0, 1, 1).data[3]"), r#""number""#);
    assert_eq!(warnings(&mut h, "without the filter"), 0);
    // The offset of a drop shadow has a limit too, but the reach of the largest offset is too large for a buffer.
    assert_eq!(eval(&mut h, "x.reset(); x.filter = 'drop-shadow(1e30px -1e30px 1e30px red)'; x.fillRect(0, 0, 5, 5); return x.getImageData(1, 1, 1, 1).data[3]"), "255");
    assert_eq!(warnings(&mut h, "without the filter"), 1);
}

#[test]
fn the_work_of_a_draw_counts_for_the_step_budget_of_a_task() {
    let mut h = page();
    eval(&mut h, "globalThis.d = make(400, 400); globalThis.y = d.getContext('2d'); y.fillRect(0, 0, 400, 400); globalThis.data = y.getImageData(0, 0, 400, 400); globalThis.long = new Path2D(); for (let i = 0; i < 20000; i++) long.lineTo(i % 400, (i * 7) % 400); globalThis.g = y.createConicGradient(0, 200, 200); g.addColorStop(0, 'red'); g.addColorStop(1, 'blue'); globalThis.p = y.createPattern(c, 'repeat'); globalThis.opaque = make(400, 400).getContext('2d', { alpha: false }); return 1");
    // Each loop has 200 turns, which are some thousand steps of the interpreter. The work of its calls is more
    // than the budget.
    h.page.set_step_budget(100_000);
    for call in [
        "y.fillRect(0, 0, 400, 400)",
        "y.fillStyle = g; y.fillRect(0, 0, 400, 400)",
        "y.fillStyle = p; y.fillRect(0, 0, 400, 400)",
        "y.globalCompositeOperation = 'copy'; y.fillRect(0, 0, 1, 1)",
        "y.shadowColor = 'black'; y.shadowBlur = 20; y.fillRect(100, 100, 200, 200)",
        "y.filter = 'blur(20px)'; y.fillRect(100, 100, 200, 200)",
        "y.filter = 'grayscale(1) sepia(1) invert(1)'; y.fillRect(0, 0, 400, 400)",
        "y.clearRect(0, 0, 400, 400)",
        "y.strokeRect(10, 10, 300, 300)",
        "y.fill(long)",
        "y.lineWidth = 0.1; y.stroke(long)",
        "y.setLineDash([1, 1]); y.stroke(long)",
        "y.rect(0, 0, 300, 300); y.clip()",
        "y.isPointInPath(long, 5, 5)",
        "y.isPointInStroke(long, 5, 5)",
        "y.drawImage(d, 0, 0)",
        "y.drawImage(c, 0, 0, 400, 400)",
        "y.getImageData(0, 0, 400, 400)",
        "y.putImageData(data, 0, 0)",
        "d.toDataURL()",
        "d.toBlob(() => {})",
        "make(400, 400).toDataURL()",
        "y.createPattern(make(400, 400), 'repeat')",
        "new Path2D(long)",
        "new Path2D().addPath(long)",
        "make(400, 400).getContext('2d', { alpha: false })",
        // A new size of a context without alpha makes a new bitmap. The setter of the attribute gives no error:
        // the interpreter stops the task at its next check.
        "opaque.canvas.width = 400",
    ] {
        eval(&mut h, "y.reset(); y.beginPath(); y.fillRect(0, 0, 1, 1); return 1");
        let result = h.page.eval(&format!("for (let i = 0; i < 200; i++) {{ {call}; }} 'all calls ran'"));
        assert!(result.is_err(), "{call}: {result:?}");
        assert_eq!(warnings(&mut h, "more steps than the budget"), 1, "{call}");
    }
    // The next task draws: the stop of a task leaves no state in the context.
    assert_eq!(eval(&mut h, "y.reset(); y.fillStyle = '#ff0000'; y.fillRect(0, 0, 2, 2); return Array.from(y.getImageData(1, 1, 1, 1).data)"), "[255,0,0,255]");
    // One draw with much work stops before its end: the rasterizer gets only the work that the task has left.
    h.page.set_step_budget(1_000_000);
    eval(&mut h, "globalThis.wide = make(2000, 2000).getContext('2d'); wide.fillRect(0, 0, 1, 1); return 1");
    let start = gloria::work::items_done();
    assert!(h.page.eval("wide.fill(long, 'evenodd'); 'the draw ran'").is_err());
    let stopped = gloria::work::items_done() - start;
    h.page.set_step_budget(0);
    let start = gloria::work::items_done();
    assert!(h.page.eval("wide.fill(long, 'evenodd'); 'the draw ran'").is_ok());
    let whole = gloria::work::items_done() - start;
    assert!(stopped > 0 && stopped < whole, "the work of the draw that stopped: {stopped}, of the whole draw: {whole}");
}

#[test]
fn the_usual_draws_of_a_task_are_in_the_step_budget() {
    // The default budget: a task draws a scene of 1000 by 1000 pixels with some thousand shapes, reads it, and
    // makes its file.
    let mut h = page();
    let got = eval(
        &mut h,
        "const d = make(1000, 1000), y = d.getContext('2d'); const g = y.createLinearGradient(0, 0, 1000, 1000); g.addColorStop(0, '#102030'); g.addColorStop(1, '#f0e0d0'); y.fillStyle = g; y.fillRect(0, 0, 1000, 1000); \
         y.shadowColor = 'rgba(0, 0, 0, 0.5)'; y.shadowBlur = 8; for (let i = 0; i < 200; i++) { y.fillStyle = `hsl(${i * 7}, 80%, 50%)`; y.beginPath(); y.arc((i * 37) % 1000, (i * 91) % 1000, 20 + i % 30, 0, 7); y.fill(); } y.shadowColor = 'transparent'; \
         y.lineWidth = 2; for (let i = 0; i < 3000; i++) { y.strokeRect((i * 13) % 950, (i * 29) % 950, 40, 40); y.fillRect((i * 17) % 990, (i * 23) % 990, 6, 6); } \
         for (let i = 0; i < 20; i++) y.drawImage(d, i, i, 500, 500); const data = y.getImageData(0, 0, 1000, 1000); y.putImageData(data, 0, 0); return [data.data.length, d.toDataURL().length > 1000]",
    );
    assert_eq!(got, "[4000000,true]");
    assert_eq!(warnings(&mut h, "more steps than the budget"), 0);
}

#[test]
fn the_font_of_a_context_has_a_limit_and_a_part_of_the_budget() {
    let mut h = page();
    // A text above `MAX_FONT_BYTES` is not a font: the context keeps its font.
    assert_eq!(eval(&mut h, "x.font = '12px a'; x.font = '10px ' + 'f'.repeat(5000); return x.font"), r#""12px a""#);
    assert_eq!(eval(&mut h, "x.font = '10px ' + 'f'.repeat(4000); return x.font.length"), "4005");
    // The font is in the budget of the canvases, and the saved states share it.
    let one = h.page.canvas_memory();
    assert!((8000..9000).contains(&one), "{one}");
    assert_eq!(eval(&mut h, "for (let k = 0; k < 1000; k++) x.save(); return x.font.length"), "4005");
    assert_eq!(h.page.canvas_memory(), one);
    // A saved state keeps its font, and the font goes away with its last state.
    assert_eq!(eval(&mut h, "x.font = '11px b'; x.restore(); return x.font.length"), "4005");
    assert_eq!(eval(&mut h, "for (let k = 0; k < 1000; k++) x.restore(); x.font = '11px b'; return x.font"), r#""11px b""#);
    assert!(h.page.canvas_memory() < 300, "{}", h.page.canvas_memory());
    // A font that does not fit in the budget changes nothing.
    h.page.set_canvas_limit(100);
    assert_eq!(eval(&mut h, "x.font = '10px ' + 'f'.repeat(4000); return x.font"), r#""11px b""#);
}
