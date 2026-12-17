//! A canvas in the page: its box, its image in the display list, and the life of its bitmap.

mod common;

use common::{empty, harness, Harness, PLAIN};
use gloria::host::ScriptedResponse;
use gloria::paint::{DisplayItem, ImageId};
use gloria::geom::Rect;

/// The image items of the display list: the rectangle, the image, and the part of the image.
fn images(h: &Harness) -> Vec<(Rect, ImageId, Rect)> {
    h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Image { rect, image, source, .. } = i { Some((*rect, *image, *source)) } else { None }).collect()
}

fn pixel(h: &Harness, id: ImageId, x: u32, y: u32) -> [u8; 4] {
    let image = h.page.image(id).expect("the page has the image of the display list");
    let at = ((y * image.width + x) * 4) as usize;
    image.rgba[at..at + 4].try_into().unwrap()
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn check(h: &mut Harness) {
    h.page.check_incremental().unwrap();
}

#[test]
fn a_canvas_is_a_replaced_box_with_the_size_of_its_attributes() {
    let mut h = harness(&format!("{PLAIN}<canvas id=a></canvas><canvas id=b width=40 height=30></canvas><canvas id=c width=40 height=30 style='width:80px'></canvas><canvas id=d width=40 height=30 style='display:block;height:15px'></canvas><canvas id=e width=x height=-5></canvas><canvas id=z width=0 height=0></canvas>"));
    let size = |h: &Harness, id: &str| (h.rect(id).width, h.rect(id).height);
    assert_eq!(size(&h, "a"), (300.0, 150.0));
    assert_eq!(size(&h, "b"), (40.0, 30.0));
    // The other side follows the ratio of the bitmap.
    assert_eq!(size(&h, "c"), (80.0, 60.0));
    assert_eq!(size(&h, "d"), (20.0, 15.0));
    assert_eq!(size(&h, "e"), (300.0, 150.0));
    assert_eq!(size(&h, "z"), (0.0, 0.0));
    // A canvas without a draw has no item in the display list.
    assert_eq!(images(&h).len(), 0);
    // A new size is a new layout.
    assert_eq!(eval(&mut h, "const b = document.getElementById('b'); b.width = 100; b.setAttribute('height', '7'); return [b.width, b.height, b.offsetWidth, b.offsetHeight]"), "[100,7,100,7]");
    h.settle();
    assert_eq!(size(&h, "b"), (100.0, 7.0));
    check(&mut h);
}

#[test]
fn a_draw_gives_a_new_image_and_no_new_layout() {
    let mut h = harness(&format!("<!doctype html>{PLAIN}<p id=p>text</p><canvas id=c width=40 height=30 style='display:block'></canvas><script>var x = document.getElementById('c').getContext('2d');</script>"));
    assert_eq!(images(&h).len(), 0);
    let layout = h.page.dump_layout();
    eval(&mut h, "x.fillStyle = '#ff0000'; x.fillRect(0, 0, 20, 30); return 1");
    assert!(h.settle().needs_paint || !images(&h).is_empty());
    let first = images(&h);
    assert_eq!(first.len(), 1);
    assert_eq!((first[0].0, first[0].2), (Rect::new(0.0, 60.0, 40.0, 30.0), Rect::new(0.0, 0.0, 40.0, 30.0)));
    assert_eq!((pixel(&h, first[0].1, 5, 5), pixel(&h, first[0].1, 25, 5)), ([255, 0, 0, 255], [0, 0, 0, 0]));
    assert_eq!(h.page.dump_layout(), layout);
    // No draw: the page has nothing to paint, and the image stays.
    h.clock.advance(100.0);
    assert!(!h.page.pump().needs_paint);
    assert_eq!(images(&h), first);
    // The next draw gives an image with another id: a host that keeps textures by id sees the change.
    eval(&mut h, "x.fillStyle = '#0000ff'; x.fillRect(20, 0, 20, 30); return 1");
    assert!(h.page.pump().needs_paint);
    let second = images(&h);
    assert_ne!(second[0].1, first[0].1);
    assert_eq!((pixel(&h, second[0].1, 5, 5), pixel(&h, second[0].1, 25, 5)), ([255, 0, 0, 255], [0, 0, 255, 255]));
    assert_eq!(h.page.dump_layout(), layout);
    // A call that changes no pixel asks for no paint.
    eval(&mut h, "x.save(); x.lineWidth = 3; x.beginPath(); x.rect(0, 0, 5, 5); x.restore(); x.getImageData(0, 0, 1, 1); x.measureText('a'); return 1");
    assert!(!h.page.pump().needs_paint);
    assert_eq!(images(&h), second);
    // A draw in a timer and in an animation frame.
    eval(&mut h, "setTimeout(() => x.clearRect(0, 0, 40, 30), 10); return 1");
    h.clock.advance(20.0);
    h.settle();
    let third = images(&h);
    assert_eq!(pixel(&h, third[0].1, 5, 5), [0, 0, 0, 0]);
    eval(&mut h, "requestAnimationFrame(() => { x.fillStyle = '#00ff00'; x.fillRect(0, 0, 40, 30); }); return 1");
    h.clock.advance(20.0);
    h.settle();
    assert_eq!(pixel(&h, images(&h)[0].1, 5, 5), [0, 255, 0, 255]);
    // A new size clears the bitmap: the canvas has no item again.
    eval(&mut h, "x.canvas.width = 40; return 1");
    h.settle();
    assert_eq!(images(&h).len(), 0);
    check(&mut h);
}

#[test]
fn the_style_of_the_element_sizes_and_places_the_image() {
    let mut h = harness(&format!(
        "{PLAIN}<style>canvas {{ display: block }}</style><canvas id=a width=40 height=20 style='width:80px;height:80px;padding:5px;border:1px solid'></canvas><canvas id=b width=40 height=20 style='width:80px;height:80px;object-fit:contain'></canvas><canvas id=c width=40 height=20 style='display:none'></canvas><canvas id=d width=40 height=20 style='visibility:hidden'></canvas>
<script>for (const c of document.querySelectorAll('canvas')) c.getContext('2d').fillRect(0, 0, 10, 10);</script>"
    ));
    let list = images(&h);
    assert_eq!(list.len(), 2);
    // The default of `object-fit` is `fill`: the bitmap fills the content box.
    assert_eq!(list[0].0, Rect::new(6.0, 6.0, 80.0, 80.0));
    assert_eq!(list[1].0, Rect::new(0.0, 92.0 + 20.0, 80.0, 40.0));
    // A canvas that the page does not show keeps its bitmap, and a script reads it.
    assert_eq!(eval(&mut h, "return document.getElementById('c').getContext('2d').getImageData(5, 5, 1, 1).data[3]"), "255");
    eval(&mut h, "document.getElementById('c').style.display = 'block'; return 1");
    h.settle();
    assert_eq!(images(&h).len(), 3);
    check(&mut h);
}

#[test]
fn a_context_without_alpha_shows_black_before_the_first_draw() {
    let mut h = harness(&format!("{PLAIN}<canvas id=c width=10 height=10></canvas><script>var x = document.getElementById('c').getContext('2d', {{ alpha: false }});</script>"));
    let list = images(&h);
    assert_eq!(list.len(), 1);
    assert_eq!(pixel(&h, list[0].1, 5, 5), [0, 0, 0, 255]);
    eval(&mut h, "x.canvas.height = 10; return 1");
    h.settle();
    assert_eq!(pixel(&h, images(&h)[0].1, 5, 5), [0, 0, 0, 255]);
}

#[test]
fn a_canvas_outside_of_the_document_draws_and_shows_after_the_insert() {
    let mut h = harness(&format!("{PLAIN}<div id=host></div>"));
    eval(&mut h, "globalThis.c = document.createElement('canvas'); c.width = 8; c.height = 8; const x = c.getContext('2d'); x.fillStyle = '#ff0000'; x.fillRect(0, 0, 8, 8); return 1");
    assert!(images(&h).is_empty());
    eval(&mut h, "document.getElementById('host').appendChild(c); return 1");
    h.settle();
    let list = images(&h);
    assert_eq!(list.len(), 1);
    assert_eq!(pixel(&h, list[0].1, 4, 4), [255, 0, 0, 255]);
    // A copy of the element has no context and no pixels.
    assert_eq!(eval(&mut h, "const k = c.cloneNode(true); document.body.appendChild(k); return [k.width, k.getContext('2d').getImageData(4, 4, 1, 1).data[3]]"), "[8,0]");
    // A canvas in a shadow tree.
    eval(&mut h, "const root = document.getElementById('host').attachShadow({ mode: 'open' }); const s = document.createElement('canvas'); s.width = 6; s.height = 6; root.appendChild(s); s.getContext('2d').fillRect(0, 0, 6, 6); return 1");
    h.settle();
    let list = images(&h);
    assert_eq!(list.len(), 1, "the canvas of the shadow tree shows, and the light child does not");
    assert_eq!(list[0].2, Rect::new(0.0, 0.0, 6.0, 6.0));
    check(&mut h);
}

#[test]
fn the_context_and_the_bitmap_live_with_the_element() {
    let mut h = harness(&format!("{PLAIN}<canvas id=c width=10 height=10></canvas>"));
    // No script holds the context: the element holds it.
    eval(&mut h, "const x = document.getElementById('c').getContext('2d'); x.fillStyle = '#ff0000'; x.fillRect(0, 0, 10, 10); x.mark = 'kept'; return 1");
    h.settle();
    h.page.gc();
    h.page.gc();
    assert_eq!(eval(&mut h, "const x = document.getElementById('c').getContext('2d'); return [x.mark, x.fillStyle, x.getImageData(5, 5, 1, 1).data[0], x.canvas === document.getElementById('c')]"), r##"["kept","#ff0000",255,true]"##);
    assert_eq!(h.page.canvas_memory(), 400);
    // A script holds only the context: the context holds the element.
    eval(&mut h, "globalThis.x = document.getElementById('c').getContext('2d'); x.canvas.remove(); return 1");
    h.settle();
    h.page.gc();
    assert!(images(&h).is_empty());
    assert_eq!(eval(&mut h, "return [x.canvas.width, x.getImageData(5, 5, 1, 1).data[0]]"), "[10,255]");
    // Nothing holds them: the memory comes back.
    eval(&mut h, "globalThis.x = null; return 1");
    h.settle();
    h.page.gc();
    assert_eq!(h.page.canvas_memory(), 0);
    // A gradient, a pattern, and a path outlive their context.
    eval(&mut h, "globalThis.keep = (() => { const c = document.createElement('canvas'), x = c.getContext('2d'); x.fillRect(0, 0, 1, 1); return [x.createPattern(c, 'repeat'), x.createLinearGradient(0, 0, 1, 1), new Path2D('M0 0h5v5z')]; })(); return 1");
    h.settle();
    h.page.gc();
    assert_eq!(eval(&mut h, "const c = document.createElement('canvas'), x = c.getContext('2d'); x.fillStyle = keep[0]; x.fillRect(0, 0, 5, 5); x.fillStyle = keep[1]; x.fill(keep[2]); return x.getImageData(0, 0, 1, 1).data[3]"), "255");
}

#[test]
fn a_canvas_of_a_frame_shows_in_the_page() {
    let mut h = empty();
    let frame = "<!doctype html><style>html,body{margin:0}</style><canvas id=k width=20 height=20 style='display:block'></canvas><script>var x = document.getElementById('k').getContext('2d'); x.fillStyle = '#ff0000'; x.fillRect(0, 0, 20, 20);</script>";
    h.net.respond("GET", "http://a.test/", ScriptedResponse::html("<!doctype html><style>html,body{margin:0}iframe{border:0;display:block;margin:10px}</style><iframe id=f src='/frame' width=100 height=50></iframe>"));
    h.net.respond("GET", "http://a.test/frame", ScriptedResponse::html(frame));
    h.page.navigate("http://a.test/");
    for _ in 0..6 {
        h.clock.advance(20.0);
        h.settle();
    }
    let list = images(&h);
    assert_eq!(list.len(), 1);
    assert_eq!((list[0].0.width, list[0].0.height), (20.0, 20.0));
    assert_eq!(pixel(&h, list[0].1, 5, 5), [255, 0, 0, 255]);
    // A draw in the frame paints the page again.
    h.page.eval_in_frame(0, "x.fillStyle = '#0000ff'; x.fillRect(0, 0, 20, 20); 1").unwrap();
    assert!(h.page.pump().needs_paint);
    let next = images(&h);
    assert_ne!(next[0].1, list[0].1);
    assert_eq!(pixel(&h, next[0].1, 5, 5), [0, 0, 255, 255]);
    // The page draws on the canvas of the frame of its origin.
    h.page.eval("frames[0].x.clearRect(0, 0, 20, 20); 1").unwrap();
    assert!(h.page.pump().needs_paint);
    assert_eq!(pixel(&h, images(&h)[0].1, 5, 5), [0, 0, 0, 0]);
}

#[test]
fn the_page_frees_the_images_of_old_draws() {
    let mut h = harness(&format!("{PLAIN}<canvas id=c width=10 height=10></canvas><script>var x = document.getElementById('c').getContext('2d');</script>"));
    let mut ids = std::collections::HashSet::new();
    for i in 0..50 {
        eval(&mut h, &format!("x.fillRect({i} % 10, 0, 1, 1); return 1"));
        h.settle();
        let list = images(&h);
        assert_eq!(list.len(), 1);
        ids.insert(list[0].1);
    }
    // Each draw has its own id, and the page has only the pixels of the last one.
    assert_eq!(ids.len(), 50);
    assert_eq!(ids.iter().filter(|id| h.page.image(**id).is_some()).count(), 1);
    assert_eq!(h.page.image_memory().0, 10 * 10 * 4);
    check(&mut h);
}
