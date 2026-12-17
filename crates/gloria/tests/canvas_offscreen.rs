//! `OffscreenCanvas`, `OffscreenCanvasRenderingContext2D`, `ImageBitmapRenderingContext`, and
//! `transferControlToOffscreen` in a document (HTML Standard, sections 4.12.5.2 and 4.12.5.3).

mod common;

use common::{harness, Harness, PLAIN};
use gloria::paint::{DisplayItem, ImageId};

const TOOLS: &str = "<script>
globalThis.out = undefined;
function px(g, x, y) { return Array.from(g.getImageData(x, y, 1, 1).data).join(); }
// The pixel (x, y) of an image source.
function at(source, x, y) {
  const c = document.createElement('canvas'); c.width = 8; c.height = 8;
  const g = c.getContext('2d'); g.drawImage(source, 0, 0);
  return px(g, x, y);
}
function names(list) { return list.map((f) => { try { f(); return 'ok'; } catch (e) { return e.name; } }).join(); }
function keep(promise, f = (x) => x) { out = 'waits'; promise.then((v) => { out = f(v); }, (e) => { out = 'rejects ' + e.name; }); }
// A bitmap of 2 by 2 pixels with one color.
function bitmap(color) { const o = new OffscreenCanvas(2, 2); const g = o.getContext('2d'); g.fillStyle = color; g.fillRect(0, 0, 2, 2); return o.transferToImageBitmap(); }
</script>";

fn page(body: &str) -> Harness {
    harness(&format!("{PLAIN}{TOOLS}{body}"))
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}")).trim_matches('"').to_string()
}

fn settle(h: &mut Harness) {
    for _ in 0..4 {
        h.clock.advance(20.0);
        h.settle();
    }
}

/// The images of the display list.
fn images(h: &Harness) -> Vec<ImageId> {
    h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Image { image, .. } = i { Some(*image) } else { None }).collect()
}

fn pixel(h: &Harness, id: ImageId, x: u32, y: u32) -> [u8; 4] {
    let image = h.page.image(id).expect("the page has the image of the display list");
    let at = ((y * image.width + x) * 4) as usize;
    image.rgba[at..at + 4].try_into().unwrap()
}

#[test]
fn the_interface_has_the_members_of_the_standard() {
    let mut h = page("");
    assert_eq!(
        eval(&mut h, "return [OffscreenCanvas.length, Object.getOwnPropertyNames(OffscreenCanvas.prototype).sort().join(), Object.prototype.toString.call(new OffscreenCanvas(1, 1)), new OffscreenCanvas(1, 1) instanceof EventTarget, Object.getPrototypeOf(OffscreenCanvas.prototype) === EventTarget.prototype].join(' ')"),
        "2 constructor,convertToBlob,getContext,height,transferToImageBitmap,width [object OffscreenCanvas] true true"
    );
    assert_eq!(eval(&mut h, "const o = new OffscreenCanvas(7.9, '3'); return [o.width, o.height].join()"), "7,3");
    assert_eq!(
        eval(&mut h, "return names([() => OffscreenCanvas(1, 1), () => new OffscreenCanvas(1), () => new OffscreenCanvas(-1, 1), () => new OffscreenCanvas(1, Infinity), () => OffscreenCanvas.prototype.width, () => OffscreenCanvas.prototype.getContext.call(document.createElement('canvas'), '2d'), () => new OffscreenCanvasRenderingContext2D(), () => new ImageBitmapRenderingContext()])"),
        "TypeError,TypeError,TypeError,TypeError,TypeError,TypeError,TypeError,TypeError"
    );
    // A subclass, and the events of an event target.
    assert_eq!(eval(&mut h, "class Mine extends OffscreenCanvas {} const m = new Mine(3, 4); let got = 0; m.addEventListener('x', () => got++); m.dispatchEvent(new Event('x')); return [m instanceof Mine, m.width, m.getContext('2d').canvas === m, got].join()"), "true,3,true,1");
}

#[test]
fn the_2d_context_draws_into_the_bitmap() {
    let mut h = page("");
    assert_eq!(
        eval(&mut h, "const o = new OffscreenCanvas(4, 4); const g = o.getContext('2d'); g.fillStyle = '#f00'; g.fillRect(0, 0, 2, 4);
          return [g instanceof OffscreenCanvasRenderingContext2D, g instanceof CanvasRenderingContext2D, Object.prototype.toString.call(g), g.canvas === o, o.getContext('2d') === g, px(g, 0, 0), px(g, 3, 0)].join(' ')"),
        "true false [object OffscreenCanvasRenderingContext2D] true true 255,0,0,255 0,0,0,0"
    );
    // The two interfaces of the 2D context have the same members.
    assert_eq!(eval(&mut h, "const a = Object.getOwnPropertyNames(CanvasRenderingContext2D.prototype).sort().join(), b = Object.getOwnPropertyNames(OffscreenCanvasRenderingContext2D.prototype).sort().join(); return [a === b, a.split(',').length > 60].join()"), "true,true");
    // The context has paths, gradients, patterns, transforms, text, and image data.
    assert_eq!(
        eval(&mut h, "const o = new OffscreenCanvas(8, 8); const g = o.getContext('2d');
          const grad = g.createLinearGradient(0, 0, 8, 0); grad.addColorStop(0, '#00f'); grad.addColorStop(1, '#00f'); g.fillStyle = grad;
          g.beginPath(); g.roundRect(0, 0, 8, 8, 0); g.fill();
          g.setTransform(new DOMMatrix([1, 0, 0, 1, 4, 0])); g.fillStyle = g.createPattern(bitmap('#0f0'), 'repeat'); g.fillRect(0, 0, 4, 8);
          g.resetTransform(); g.putImageData(new ImageData(new Uint8ClampedArray([9, 8, 7, 255]), 1, 1), 0, 7);
          g.font = '20px serif'; g.fillStyle = 'currentColor';
          return [px(g, 0, 0), px(g, 5, 5), px(g, 0, 7), g.font, g.fillStyle, typeof g.measureText('ab').width, g.getTransform().e].join(' ')"),
        "0,0,255,255 0,255,0,255 9,8,7,255 20px serif #000000 number 0"
    );
    // A canvas has one context, and WebGL is not implemented.
    assert_eq!(eval(&mut h, "const o = new OffscreenCanvas(1, 1); const first = [o.getContext('webgl'), o.getContext('webgl2'), o.getContext('webgpu'), o.getContext('nothing')]; o.getContext('2d'); return JSON.stringify([first, o.getContext('bitmaprenderer')])"), "[[null,null,null,null],null]");
    assert_eq!(eval(&mut h, "const o = new OffscreenCanvas(1, 1); const r = o.getContext('bitmaprenderer'); return [r instanceof ImageBitmapRenderingContext, r.canvas === o, o.getContext('bitmaprenderer') === r, o.getContext('2d')].join()"), "true,true,true,");
    // An OffscreenCanvas is an image source.
    assert_eq!(eval(&mut h, "const o = new OffscreenCanvas(2, 2); const g = o.getContext('2d'); g.fillStyle = '#0ff'; g.fillRect(0, 0, 2, 2); return [at(o, 1, 1), at(o, 2, 2), names([() => at(new OffscreenCanvas(0, 2), 0, 0)])].join(' ')"), "0,255,255,255 0,0,0,0 InvalidStateError");
}

#[test]
fn a_new_size_gives_a_new_bitmap() {
    let mut h = page("");
    assert_eq!(
        eval(&mut h, "const o = new OffscreenCanvas(4, 4); const g = o.getContext('2d'); g.fillStyle = '#f00'; g.fillRect(0, 0, 4, 4); g.lineWidth = 5;
          o.width = 6; const a = [o.width, o.height, px(g, 0, 0), g.lineWidth, g.fillStyle].join(' ');
          g.fillRect(0, 0, 6, 4); o.height = 4;
          return [a, px(g, 0, 0), names([() => { o.width = -1; }, () => { o.height = 2 ** 60; }])].join(' ')"),
        "6 4 0,0,0,0 1 #000000 0,0,0,0 TypeError,TypeError"
    );
    // A canvas that is larger than the limits has no bitmap: the draws do nothing.
    assert_eq!(eval(&mut h, "const o = new OffscreenCanvas(100000, 100000); const g = o.getContext('2d'); g.fillRect(0, 0, 10, 10); return [o.width, px(g, 0, 0), names([() => o.transferToImageBitmap()])].join(' ')"), "100000 0,0,0,0 InvalidStateError");
}

#[test]
fn the_memory_of_an_offscreen_canvas_counts_and_comes_back() {
    let mut h = page("");
    h.page.set_canvas_limit(1024 * 1024);
    let before = h.page.canvas_memory();
    eval(&mut h, "globalThis.o = new OffscreenCanvas(100, 50); return 0");
    // The bitmap comes with the first draw.
    assert_eq!(h.page.canvas_memory(), before);
    eval(&mut h, "o.getContext('2d').fillRect(0, 0, 1, 1); return 0");
    assert_eq!(h.page.canvas_memory() - before, 100 * 50 * 4);
    // The page has no room for a second large canvas: its draws do nothing.
    assert_eq!(eval(&mut h, "const big = new OffscreenCanvas(600, 600); const g = big.getContext('2d'); g.fillRect(0, 0, 1, 1); return px(g, 0, 0)"), "0,0,0,0");
    assert_eq!(h.page.canvas_memory() - before, 100 * 50 * 4);
    eval(&mut h, "o = null; return 0");
    h.page.gc();
    assert_eq!(h.page.canvas_memory(), before);
}

#[test]
fn convert_to_blob_gives_a_file() {
    let mut h = page("");
    eval(&mut h, "const o = new OffscreenCanvas(3, 2); const g = o.getContext('2d'); g.fillStyle = '#f00'; g.fillRect(0, 0, 3, 2); keep(o.convertToBlob({ type: 'image/jpeg', quality: 0.5 }).then((b) => b.arrayBuffer().then((data) => [b.type, b.size === data.byteLength, Array.from(new Uint8Array(data, 0, 4)).join()].join(' ')))); return 0");
    assert_eq!(eval(&mut h, "return out"), "waits");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return out"), "image/jpeg true 255,216,255,224");
    // The file has the pixels.
    eval(&mut h, "const o = new OffscreenCanvas(3, 2); const g = o.getContext('2d'); g.fillStyle = '#00f'; g.fillRect(0, 0, 3, 2); keep(o.convertToBlob().then((b) => createImageBitmap(b)), (b) => [b.width, b.height, at(b, 2, 1)].join(' ')); return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return out"), "3 2 0,0,255,255");
    // A canvas without a context is transparent black, and a canvas without pixels has no file.
    eval(&mut h, "keep(new OffscreenCanvas(2, 2).convertToBlob().then((b) => createImageBitmap(b)), (b) => [b.width, at(b, 0, 0)].join(' ')); return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return out"), "2 0,0,0,0");
    for (code, error) in [("new OffscreenCanvas(0, 2).convertToBlob()", "IndexSizeError"), ("OffscreenCanvas.prototype.convertToBlob.call({})", "TypeError"), ("new OffscreenCanvas(1, 1).convertToBlob({ get type() { throw new RangeError('x'); } })", "RangeError")] {
        eval(&mut h, &format!("keep({code}); return 0"));
        settle(&mut h);
        assert_eq!(eval(&mut h, "return out"), format!("rejects {error}"), "{code}");
    }
}

#[test]
fn transfer_to_image_bitmap_takes_the_pixels() {
    let mut h = page("");
    let before = h.page.canvas_memory();
    assert_eq!(
        eval(&mut h, "const o = new OffscreenCanvas(4, 2); const g = o.getContext('2d'); g.fillStyle = '#f00'; g.fillRect(0, 0, 4, 2); g.lineWidth = 7;
          globalThis.b = o.transferToImageBitmap();
          return [b instanceof ImageBitmap, b.width, b.height, px(g, 0, 0), g.lineWidth].join(' ')"),
        "true 4 2 0,0,0,0 7"
    );
    // The bitmap has the memory of the canvas: the page did not copy the pixels.
    assert_eq!(h.page.canvas_memory() - before, 4 * 2 * 4);
    assert_eq!(eval(&mut h, "return at(b, 3, 1)"), "255,0,0,255");
    // A canvas without a context has no bitmap to give. A canvas with a context that did not draw gives transparent black.
    assert_eq!(eval(&mut h, "const o = new OffscreenCanvas(2, 2); const first = names([() => o.transferToImageBitmap()]); o.getContext('2d'); const b = o.transferToImageBitmap(); return [first, b.width, at(b, 0, 0)].join(' ')"), "InvalidStateError 2 0,0,0,0");
}

#[test]
fn the_bitmap_renderer_of_a_canvas_element_shows_a_bitmap() {
    let mut h = page("<canvas id=c width=4 height=4 style='display:block'></canvas>");
    assert_eq!(
        eval(&mut h, "const c = document.getElementById('c'); globalThis.r = c.getContext('bitmaprenderer'); return [r instanceof ImageBitmapRenderingContext, Object.prototype.toString.call(r), r.canvas === c, c.getContext('bitmaprenderer') === r, c.getContext('2d'), Object.getOwnPropertyNames(ImageBitmapRenderingContext.prototype).sort().join()].join(' ')"),
        "true [object ImageBitmapRenderingContext] true true  canvas,constructor,transferFromImageBitmap"
    );
    h.settle();
    assert_eq!(images(&h).len(), 0);
    let before = h.page.canvas_memory();
    assert_eq!(eval(&mut h, "const b = bitmap('#f00'); r.transferFromImageBitmap(b); return [b.width, b.height, names([() => r.transferFromImageBitmap(b), () => r.transferFromImageBitmap(), () => r.transferFromImageBitmap({}), () => ImageBitmapRenderingContext.prototype.transferFromImageBitmap.call({}, null)])].join(' ')"), "0 0 InvalidStateError,TypeError,TypeError,TypeError");
    // The canvas has the memory of the bitmap.
    assert_eq!(h.page.canvas_memory() - before, 2 * 2 * 4);
    assert!(h.settle().needs_paint || !images(&h).is_empty());
    let shown = images(&h);
    assert_eq!(shown.len(), 1);
    assert_eq!(pixel(&h, shown[0], 1, 1), [255, 0, 0, 255]);
    // A script reads the pixels of the canvas.
    assert_eq!(eval(&mut h, "const c = document.getElementById('c'); return [at(c, 1, 1), c.toDataURL().slice(0, 14)].join(' ')"), "255,0,0,255 data:image/png");
    // The next bitmap, and no bitmap.
    eval(&mut h, "r.transferFromImageBitmap(bitmap('#00f')); return 0");
    h.settle();
    let next = images(&h);
    assert_ne!(next[0], shown[0]);
    assert_eq!(pixel(&h, next[0], 0, 0), [0, 0, 255, 255]);
    let with_bitmap = h.page.canvas_memory();
    eval(&mut h, "r.transferFromImageBitmap(null); return 0");
    h.settle();
    assert_eq!(images(&h).len(), 0);
    assert_eq!(with_bitmap - h.page.canvas_memory(), 2 * 2 * 4);
    assert_eq!(eval(&mut h, "return at(document.getElementById('c'), 1, 1)"), "0,0,0,0");
    // A new size of the canvas removes the bitmap.
    eval(&mut h, "r.transferFromImageBitmap(bitmap('#0f0')); document.getElementById('c').width = 5; return 0");
    h.settle();
    assert_eq!(images(&h).len(), 0);
    h.page.check_incremental().unwrap();
}

#[test]
fn the_bitmap_renderer_of_an_offscreen_canvas_gives_its_bitmap() {
    let mut h = page("");
    assert_eq!(
        eval(&mut h, "const o = new OffscreenCanvas(4, 4); const r = o.getContext('bitmaprenderer'); r.transferFromImageBitmap(bitmap('#f00'));
          const drawn = at(o, 1, 1); const b = o.transferToImageBitmap();
          return [drawn, b.width, at(b, 0, 0), at(o, 0, 0)].join(' ')"),
        "255,0,0,255 2 255,0,0,255 0,0,0,0"
    );
}

#[test]
fn a_placeholder_shows_the_frames_of_its_offscreen_canvas() {
    let mut h = page("<canvas id=c width=6 height=4 style='display:block'></canvas>");
    assert_eq!(
        eval(&mut h, "const c = document.getElementById('c'); globalThis.o = c.transferControlToOffscreen();
          return [o instanceof OffscreenCanvas, o.width, o.height, names([() => c.getContext('2d'), () => c.transferControlToOffscreen(), () => { c.width = 9; }, () => { c.height = 9; }]), c.width, c.height].join(' ')"),
        "true 6 4 InvalidStateError,InvalidStateError,InvalidStateError,InvalidStateError 6 4"
    );
    h.settle();
    assert_eq!(images(&h).len(), 0);
    // The frame is the bitmap at the end of the task that drew.
    assert_eq!(eval(&mut h, "globalThis.g = o.getContext('2d'); g.fillStyle = '#f00'; g.fillRect(0, 0, 6, 4); const during = at(document.getElementById('c'), 0, 0); g.fillStyle = '#00f'; g.fillRect(0, 0, 3, 4); return during"), "0,0,0,0");
    assert!(h.settle().needs_paint || !images(&h).is_empty());
    let first = images(&h);
    assert_eq!(first.len(), 1);
    assert_eq!((pixel(&h, first[0], 0, 0), pixel(&h, first[0], 5, 3)), ([0, 0, 255, 255], [255, 0, 0, 255]));
    assert_eq!(eval(&mut h, "const c = document.getElementById('c'); return [at(c, 0, 0), at(c, 5, 3), c.toDataURL().slice(0, 14)].join(' ')"), "0,0,255,255 255,0,0,255 data:image/png");
    // No draw: nothing to paint.
    h.settle();
    h.clock.advance(50.0);
    assert!(!h.page.pump().needs_paint);
    // The next frame has a new image, and it asks for no layout.
    let layout = h.page.dump_layout();
    eval(&mut h, "g.clearRect(0, 0, 6, 4); return 0");
    assert!(h.page.pump().needs_paint);
    h.settle();
    let second = images(&h);
    assert_ne!(second[0], first[0]);
    assert_eq!(pixel(&h, second[0], 0, 0), [0, 0, 0, 0]);
    assert_eq!(h.page.dump_layout(), layout);
    // A canvas with a context has no placeholder.
    assert_eq!(eval(&mut h, "const c = document.createElement('canvas'); c.getContext('2d'); return names([() => c.transferControlToOffscreen(), () => HTMLCanvasElement.prototype.transferControlToOffscreen.call({})])"), "InvalidStateError,TypeError");
    h.page.check_incremental().unwrap();
}

#[test]
fn a_frame_of_a_placeholder_counts_in_the_memory_of_the_canvases() {
    let mut h = page("<canvas id=c width=100 height=50></canvas>");
    let before = h.page.canvas_memory();
    eval(&mut h, "globalThis.o = document.getElementById('c').transferControlToOffscreen(); globalThis.g = o.getContext('2d'); g.fillRect(0, 0, 1, 1); return 0");
    h.settle();
    // The frame shares the pixels with the canvas until the next draw.
    let one = 100 * 50 * 4;
    assert!((one..=2 * one).contains(&(h.page.canvas_memory() - before)), "{}", h.page.canvas_memory() - before);
    eval(&mut h, "g.fillRect(0, 0, 2, 2); return 0");
    h.settle();
    assert!(h.page.canvas_memory() - before <= 2 * one, "{}", h.page.canvas_memory() - before);
    // The bitmap renderer gives its bitmap to the placeholder.
    let mut h = page("<canvas id=c width=2 height=2 style='display:block'></canvas>");
    eval(&mut h, "const o = document.getElementById('c').transferControlToOffscreen(); o.getContext('bitmaprenderer').transferFromImageBitmap(bitmap('#0f0')); return 0");
    h.settle();
    let shown = images(&h);
    assert_eq!(shown.len(), 1);
    assert_eq!(pixel(&h, shown[0], 1, 1), [0, 255, 0, 255]);
}

#[test]
fn structured_clone_moves_an_offscreen_canvas() {
    let mut h = page("<canvas id=c width=4 height=4 style='display:block'></canvas>");
    assert_eq!(
        eval(&mut h, "const o = new OffscreenCanvas(5, 3); const p = structuredClone(o, { transfer: [o] });
          return [p !== o, p instanceof OffscreenCanvas, p.width, p.height, o.width, o.height, names([() => o.getContext('2d'), () => { o.width = 3; }, () => o.transferToImageBitmap(), () => structuredClone(o, { transfer: [o] }), () => at(o, 0, 0)]), p.getContext('2d') !== null].join(' ')"),
        "true true 5 3 0 0 InvalidStateError,InvalidStateError,InvalidStateError,DataCloneError,InvalidStateError true"
    );
    // A canvas without a transfer, and a canvas with a context.
    assert_eq!(eval(&mut h, "const o = new OffscreenCanvas(1, 1); const first = names([() => structuredClone(o), () => structuredClone({ o })]); o.getContext('2d'); return [first, names([() => structuredClone(o, { transfer: [o] })]), o.width].join(' ')"), "DataCloneError,DataCloneError InvalidStateError 1");
    // The placeholder follows the canvas that moved.
    eval(&mut h, "const o = document.getElementById('c').transferControlToOffscreen(); const ch = new MessageChannel(); ch.port2.onmessage = (e) => { const g = e.data.getContext('2d'); g.fillStyle = '#f00'; g.fillRect(0, 0, 4, 4); out = 'drawn'; }; ch.port1.postMessage(o, [o]); return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return out"), "drawn");
    let shown = images(&h);
    assert_eq!(shown.len(), 1);
    assert_eq!(pixel(&h, shown[0], 3, 3), [255, 0, 0, 255]);
}
