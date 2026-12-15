//! `ImageBitmap` and `createImageBitmap` (HTML Standard, section 8.10): the sources, the rectangle, the options,
//! `close`, the structured clone, and the memory of the bitmaps.

mod common;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;

const A: &str = "http://a.test";

const TOOLS: &str = "<script>
globalThis.out = undefined;
// The four channels of the pixel (x, y) of a bitmap or of a canvas.
function at(source, x, y) {
  const c = document.createElement('canvas'); c.width = 8; c.height = 8;
  const g = c.getContext('2d'); g.drawImage(source, 0, 0);
  return Array.from(g.getImageData(x, y, 1, 1).data).join();
}
// A canvas of 4 by 2 pixels: the first line is red, green, blue, white; the second line is black.
function stripes() {
  const c = document.createElement('canvas'); c.width = 4; c.height = 2;
  const g = c.getContext('2d');
  ['#f00', '#0f0', '#00f', '#fff'].forEach((color, i) => { g.fillStyle = color; g.fillRect(i, 0, 1, 1); });
  g.fillStyle = '#000'; g.fillRect(0, 1, 4, 1);
  return c;
}
// Keeps the value of a promise, or the name of its error, in `out`.
function keep(promise, f = (x) => x) { out = 'waits'; promise.then((v) => { out = f(v); }, (e) => { out = 'rejects ' + e.name; }); }
</script>";

fn png(pixels: &[u8], width: u32, height: u32) -> ScriptedResponse {
    ScriptedResponse::new(200, "image/png", &gloria::canvas::encode_png(pixels, width, height).unwrap())
}

fn settle(h: &mut Harness) {
    for _ in 0..6 {
        h.clock.advance(20.0);
        h.settle();
    }
}

fn page(body: &str, files: &[(&str, ScriptedResponse)]) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body>{TOOLS}{body}</body>")));
    for (url, response) in files {
        h.net.respond("GET", url, response.clone());
    }
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    h
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}")).trim_matches('"').to_string()
}

/// Runs a script that calls `keep`, and gives the value of the promise.
fn wait(h: &mut Harness, code: &str) -> String {
    eval(h, &format!("{code}; return 0"));
    settle(h);
    eval(h, "return out")
}

#[test]
fn the_interface_has_the_members_of_the_standard() {
    let mut h = page("", &[]);
    assert_eq!(
        eval(&mut h, "return [typeof ImageBitmap, typeof createImageBitmap, createImageBitmap.length, Object.getOwnPropertyNames(ImageBitmap.prototype).sort().join(), Object.prototype.toString.call(ImageBitmap.prototype)].join(' ')"),
        "function function 1 close,constructor,height,width [object ImageBitmap]"
    );
    // The constructor is not for scripts, and the members check their object.
    assert_eq!(
        eval(&mut h, "return [() => new ImageBitmap(), () => ImageBitmap(), () => ImageBitmap.prototype.width, () => ImageBitmap.prototype.close.call({})].map((f) => { try { f(); return 'ok'; } catch (e) { return e.name; } }).join()"),
        "TypeError,TypeError,TypeError,TypeError"
    );
    assert_eq!(wait(&mut h, "keep(createImageBitmap(stripes()), (b) => [b instanceof ImageBitmap, b.width, b.height, at(b, 0, 0), at(b, 1, 0), at(b, 3, 0), at(b, 2, 1), at(b, 5, 0)].join(' '))"), "true 4 2 255,0,0,255 0,255,0,255 255,255,255,255 0,0,0,255 0,0,0,0");
}

#[test]
fn each_kind_of_source_gives_a_bitmap() {
    let red: Vec<u8> = [255, 0, 0, 255].repeat(6);
    let mut h = page("<img id=i src='/red.png'><img id=none>", &[(&format!("{A}/red.png"), png(&red, 3, 2))]);
    let size = "(b) => [b.width, b.height, at(b, 0, 0)].join(' ')";
    assert_eq!(wait(&mut h, &format!("keep(createImageBitmap(document.getElementById('i')), {size})")), "3 2 255,0,0,255");
    assert_eq!(wait(&mut h, &format!("keep(createImageBitmap(new ImageData(new Uint8ClampedArray([0, 0, 255, 255, 0, 255, 0, 255]), 2, 1)), {size})")), "2 1 0,0,255,255");
    assert_eq!(wait(&mut h, &format!("const o = new OffscreenCanvas(5, 3); o.getContext('2d').fillRect(0, 0, 5, 3); keep(createImageBitmap(o), {size})")), "5 3 0,0,0,255");
    assert_eq!(wait(&mut h, &format!("keep(createImageBitmap(stripes()).then((b) => createImageBitmap(b, 1, 0, 2, 1)), {size})")), "2 1 0,255,0,255");
    // A Blob with an image file: the promise waits for a later task.
    h.net.respond("GET", &format!("{A}/red.png"), png(&red, 3, 2));
    eval(&mut h, &format!("fetch('/red.png').then((r) => r.blob()).then((blob) => {{ globalThis.blob = blob; }}); return 0"));
    settle(&mut h);
    assert_eq!(eval(&mut h, &format!("keep(createImageBitmap(blob), {size}); return out")), "waits");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return out"), "3 2 255,0,0,255");
    // The sources without an image.
    assert_eq!(wait(&mut h, "keep(createImageBitmap(new Blob(['no image'])))"), "rejects InvalidStateError");
    assert_eq!(wait(&mut h, "keep(createImageBitmap(document.getElementById('none')))"), "rejects InvalidStateError");
    assert_eq!(wait(&mut h, "keep(createImageBitmap(document.createElement('canvas')).then((b) => createImageBitmap((b.close(), b))))"), "rejects InvalidStateError");
    assert_eq!(wait(&mut h, "const c = document.createElement('canvas'); c.width = 0; keep(createImageBitmap(c))"), "rejects InvalidStateError");
    assert_eq!(wait(&mut h, "keep(createImageBitmap({}))"), "rejects TypeError");
    assert_eq!(wait(&mut h, "keep(createImageBitmap())"), "rejects TypeError");
    assert_eq!(wait(&mut h, "keep(createImageBitmap(stripes(), 0, 0, 1))"), "rejects TypeError");
}

#[test]
fn the_rectangle_cuts_the_source() {
    let mut h = page("", &[]);
    let read = "(b) => [b.width, b.height, at(b, 0, 0), at(b, 1, 0)].join(' ')";
    assert_eq!(wait(&mut h, &format!("keep(createImageBitmap(stripes(), 2, 0, 2, 1), {read})")), "2 1 0,0,255,255 255,255,255,255");
    // A negative size names the rectangle from its other corner.
    assert_eq!(wait(&mut h, &format!("keep(createImageBitmap(stripes(), 2, 1, -2, -1), {read})")), "2 1 255,0,0,255 0,255,0,255");
    // The part of the rectangle outside of the source is transparent black.
    assert_eq!(wait(&mut h, &format!("keep(createImageBitmap(stripes(), 3, 0, 3, 1), {read})")), "3 1 255,255,255,255 0,0,0,0");
    assert_eq!(wait(&mut h, "keep(createImageBitmap(stripes(), 0, 0, 0, 1))"), "rejects RangeError");
    assert_eq!(wait(&mut h, "keep(createImageBitmap(stripes(), 0, 0, 1, 0))"), "rejects RangeError");
}

#[test]
fn the_options_resize_and_flip_the_bitmap() {
    let mut h = page("", &[]);
    assert_eq!(wait(&mut h, "keep(createImageBitmap(stripes(), { imageOrientation: 'flipY' }), (b) => [at(b, 0, 0), at(b, 0, 1)].join(' '))"), "0,0,0,255 255,0,0,255");
    assert_eq!(wait(&mut h, "keep(createImageBitmap(stripes(), { resizeWidth: 8, resizeQuality: 'pixelated' }), (b) => [b.width, b.height, at(b, 1, 0), at(b, 2, 0), at(b, 7, 1), at(b, 0, 2)].join(' '))"), "8 4 255,0,0,255 0,255,0,255 255,255,255,255 0,0,0,255");
    assert_eq!(wait(&mut h, "keep(createImageBitmap(stripes(), { resizeHeight: 1 }), (b) => [b.width, b.height].join(' '))"), "2 1");
    assert_eq!(wait(&mut h, "keep(createImageBitmap(stripes(), 0, 0, 2, 2, { resizeWidth: 6, resizeHeight: 3, premultiplyAlpha: 'none', colorSpaceConversion: 'none', imageOrientation: 'from-image', resizeQuality: 'high' }), (b) => [b.width, b.height].join(' '))"), "6 3");
    // A value that is not in an enumeration, and a size that is zero or too large.
    for (options, error) in [
        ("{ imageOrientation: 'up' }", "TypeError"),
        ("{ premultiplyAlpha: 'yes' }", "TypeError"),
        ("{ colorSpaceConversion: 'srgb' }", "TypeError"),
        ("{ resizeQuality: 'best' }", "TypeError"),
        ("{ resizeWidth: -1 }", "TypeError"),
        ("{ resizeWidth: 0 }", "InvalidStateError"),
        ("{ resizeHeight: 0 }", "InvalidStateError"),
        ("{ resizeWidth: 100000, resizeHeight: 100000 }", "InvalidStateError"),
        ("{ get resizeWidth() { throw new RangeError('x'); } }", "RangeError"),
    ] {
        assert_eq!(wait(&mut h, &format!("keep(createImageBitmap(stripes(), {options}))")), format!("rejects {error}"), "{options}");
    }
}

#[test]
fn close_frees_the_pixels() {
    let mut h = page("", &[]);
    assert_eq!(wait(&mut h, "keep(createImageBitmap(stripes()), (b) => { globalThis.b = b; return 1; })"), "1");
    let before = h.page.canvas_memory();
    assert_eq!(eval(&mut h, "b.close(); b.close(); const c = document.createElement('canvas').getContext('2d'); let drawn; try { c.drawImage(b, 0, 0); drawn = 'ok'; } catch (e) { drawn = e.name; } return [b.width, b.height, drawn].join(' ')"), "0 0 InvalidStateError");
    assert_eq!(before - h.page.canvas_memory(), 4 * 2 * 4);
}

#[test]
fn a_bitmap_counts_in_the_memory_of_the_canvases() {
    let mut h = page("", &[]);
    h.page.set_canvas_limit(1024 * 1024);
    let before = h.page.canvas_memory();
    // A global holds the canvas: a collection must not free it before the count.
    assert_eq!(wait(&mut h, "globalThis.o = new OffscreenCanvas(100, 100); o.getContext('2d').fillRect(0, 0, 1, 1); globalThis.list = []; keep(createImageBitmap(o), (b) => { list.push(b); return 1; })"), "1");
    assert_eq!(h.page.canvas_memory() - before, 2 * 100 * 100 * 4);
    // The page has no room for a large bitmap.
    assert_eq!(wait(&mut h, "keep(createImageBitmap(list[0], { resizeWidth: 1000, resizeHeight: 1000 }))"), "rejects InvalidStateError");
    // A bitmap and a canvas that no script holds give their memory back.
    eval(&mut h, "list.length = 0; delete globalThis.o; return 0");
    h.page.gc();
    assert_eq!(h.page.canvas_memory(), before);
}

#[test]
fn structured_clone_copies_and_transfers_a_bitmap() {
    let mut h = page("", &[]);
    assert_eq!(wait(&mut h, "keep(createImageBitmap(stripes()), (b) => { globalThis.b = b; return 1; })"), "1");
    h.page.gc();
    let before = h.page.canvas_memory();
    // A clone shares the pixels: the page counts them one time.
    assert_eq!(eval(&mut h, "globalThis.c = structuredClone({ b }).b; return [c !== b, c instanceof ImageBitmap, c.width, c.height].join(' ')"), "true true 4 2");
    assert_eq!(h.page.canvas_memory(), before);
    assert_eq!(eval(&mut h, "b.close(); return [b.width, c.width].join(' ')"), "0 4");
    assert_eq!(h.page.canvas_memory(), before);
    assert_eq!(eval(&mut h, "return [at(c, 0, 0), at(c, 1, 0)].join(' ')"), "255,0,0,255 0,255,0,255");
    // A transfer closes the first object.
    assert_eq!(eval(&mut h, "globalThis.d = structuredClone(c, { transfer: [c] }); return [c.width, d.width, at(d, 2, 0)].join(' ')"), "0 4 0,0,255,255");
    // A closed bitmap does not go into a message.
    assert_eq!(eval(&mut h, "return [() => structuredClone(c), () => structuredClone(1, { transfer: [c] }), () => structuredClone(d, { transfer: [d, d] })].map((f) => { try { f(); return 'ok'; } catch (e) { return e.name; } }).join()"), "DataCloneError,DataCloneError,DataCloneError");
    assert_eq!(eval(&mut h, "return d.width"), "4");
    // A message channel of the page.
    eval(&mut h, "const ch = new MessageChannel(); ch.port2.onmessage = (e) => { out = [e.data.width, at(e.data, 3, 0)].join(' '); }; ch.port1.postMessage(d, [d]); return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [out, d.width].join(' ')"), "4 255,255,255,255 0");
    // The state of a history entry is text for a later document: a bitmap is not a state.
    assert_eq!(eval(&mut h, "return createImageBitmap(stripes()).then((b) => { try { history.pushState(b, ''); out = 'ok'; } catch (e) { out = e.name; } }), 0"), "0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return out"), "DataCloneError");
}
