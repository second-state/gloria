//! The pixels of a canvas: `ImageData`, `getImageData`, `putImageData`, `toDataURL`, and `toBlob`.

mod common;

use common::{harness, Harness, PLAIN};

const PAGE: &str = "<canvas id=c width=4 height=3></canvas><script>var c = document.getElementById('c'), x = c.getContext('2d');
function name(f) { try { f(); return 'no error'; } catch (e) { return e.name; } }
function all() { return Array.from(x.getImageData(0, 0, c.width, c.height).data); }
function fresh() { c.width = c.width; }
// An image with a different value in each byte.
function sample(w, h) { const d = new ImageData(w, h); for (let i = 0; i < d.data.length; i++) d.data[i] = (i * 7 + 3) % 256; return d; }
</script>";

fn page() -> Harness {
    harness(&format!("{PLAIN}{PAGE}"))
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ fresh(); {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn base64(text: &str) -> Vec<u8> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        _ => 63,
    } as u32;
    let mut out = Vec::new();
    for chunk in text.trim_end_matches('=').as_bytes().chunks(4) {
        let n = chunk.iter().fold(0, |n, c| n << 6 | value(*c)) << (6 * (4 - chunk.len()));
        out.extend_from_slice(&n.to_be_bytes()[1..chunk.len()]);
    }
    out
}

#[test]
fn the_image_data_constructor() {
    let mut h = page();
    assert_eq!(eval(&mut h, "const d = new ImageData(2, 3); return [d.width, d.height, d.data.length, d.data instanceof Uint8ClampedArray, d.colorSpace, String(d), d.data.every((v) => v === 0), d.data === d.data]"), r#"[2,3,24,true,"srgb","[object ImageData]",true,true]"#);
    assert_eq!(eval(&mut h, "const a = new Uint8ClampedArray(24); const d = new ImageData(a, 2), e = new ImageData(a, 3, 2); return [d.width, d.height, d.data === a, e.height]"), "[2,3,true,2]");
    assert_eq!(
        eval(
            &mut h,
            "const a = new Uint8ClampedArray(24); return [name(() => new ImageData(0, 1)), name(() => new ImageData(1, 0)), name(() => new ImageData(a, 0)), name(() => new ImageData(a, 5)), name(() => new ImageData(a, 2, 2)), name(() => new ImageData(new Uint8ClampedArray(0), 1)), name(() => new ImageData(new Uint8ClampedArray(7), 1)), name(() => new ImageData(1)), name(() => ImageData(1, 1)), name(() => new ImageData(1, 1, { colorSpace: 'display-p3' })), name(() => new ImageData(1, 1, { colorSpace: 'srgb' })), name(() => new ImageData(65536, 65536)), name(() => new ImageData(new Uint8Array(4), 1))]"
        ),
        r#"["IndexSizeError","IndexSizeError","IndexSizeError","IndexSizeError","IndexSizeError","InvalidStateError","InvalidStateError","TypeError","TypeError","TypeError","no error","RangeError","IndexSizeError"]"#
    );
    // The data is writable, and the properties are not.
    assert_eq!(eval(&mut h, "const d = new ImageData(1, 1); d.data[0] = 300; d.data[1] = -5; d.data[2] = 1.5; d.width = 5; return [Array.from(d.data), d.width]"), "[[255,0,2,0],1]");
}

#[test]
fn create_image_data() {
    let mut h = page();
    assert_eq!(eval(&mut h, "const d = x.createImageData(2, 3), e = x.createImageData(-2, -3.9), f = x.createImageData(sample(5, 1)); return [d.width, d.height, e.width, e.height, f.width, f.height, f.data.every((v) => v === 0), d instanceof ImageData]"), "[2,3,2,3,5,1,true,true]");
    assert_eq!(eval(&mut h, "return [name(() => x.createImageData(0, 1)), name(() => x.createImageData(1, 0.5)), name(() => x.createImageData()), name(() => x.createImageData({})), name(() => x.createImageData(1e9, 1e9))]"), r#"["IndexSizeError","IndexSizeError","TypeError","TypeError","RangeError"]"#);
}

#[test]
fn put_then_get_gives_each_byte_back() {
    let mut h = page();
    // The bitmap has no premultiplied alpha: each value of each channel comes back, also with a small alpha.
    assert_eq!(eval(&mut h, "const d = sample(4, 3); x.putImageData(d, 0, 0); const g = x.getImageData(0, 0, 4, 3); return [g.width, g.height, g.data.every((v, i) => v === d.data[i]), g.data !== d.data]"), "[4,3,true,true]");
    assert_eq!(eval(&mut h, "const d = new ImageData(new Uint8ClampedArray([255, 128, 1, 1, 9, 8, 7, 0]), 2); x.putImageData(d, 1, 1); return Array.from(x.getImageData(1, 1, 2, 1).data)"), "[255,128,1,1,9,8,7,0]");
    // The copy replaces the pixels: it does not blend, and it ignores the state.
    assert_eq!(eval(&mut h, "x.fillStyle = '#ff0000'; x.fillRect(0, 0, 4, 3); x.globalAlpha = 0.5; x.globalCompositeOperation = 'destination-over'; x.translate(2, 2); x.scale(3, 3); x.shadowColor = '#000'; x.shadowOffsetX = 1; x.putImageData(new ImageData(new Uint8ClampedArray([0, 255, 0, 128]), 1), 1, 0); return all().slice(0, 12)"), "[255,0,0,255,0,255,0,128,255,0,0,255]");
    // A place that is partly outside of the bitmap.
    assert_eq!(eval(&mut h, "const d = sample(4, 3); x.putImageData(d, -2, -1); x.putImageData(d, 3, 2); const a = all(); return [a.slice(0, 4), Array.from(d.data.slice(24, 28)), a.slice(44, 48), Array.from(d.data.slice(0, 4)), a.slice(8, 12)]"), "[[171,178,185,192],[171,178,185,192],[3,10,17,24],[3,10,17,24],[0,0,0,0]]");
    assert_eq!(eval(&mut h, "const d = sample(2, 2); x.putImageData(d, 10, 10); x.putImageData(d, -5, 0); x.putImageData(d, 1e12, -1e12); return all().some((v) => v !== 0)"), "false");
}

#[test]
fn the_dirty_rectangle_of_put_image_data() {
    let mut h = page();
    let alphas = "(() => { const d = x.getImageData(0, 0, 4, 3).data; let s = ''; for (let i = 3; i < d.length; i += 4) s += d[i] ? 'X' : '.'; return s; })()";
    let opaque = "const d = new ImageData(4, 3); d.data.fill(255);";
    assert_eq!(eval(&mut h, &format!("{opaque} x.putImageData(d, 0, 0, 1, 1, 2, 1); return {alphas}")), r#"".....XX.....""#);
    // The pixel (0, 0) of the image is at the place of the call, also with a dirty rectangle.
    assert_eq!(eval(&mut h, &format!("{opaque} x.putImageData(d, 1, 1, 0, 0, 2, 1); return {alphas}")), r#"".....XX.....""#);
    assert_eq!(eval(&mut h, &format!("{opaque} x.putImageData(d, 1, 0, 2, 2, 5, 5); return {alphas}")), r#""...........X""#);
    // A negative size names the same rectangle. A rectangle outside of the image is cut.
    assert_eq!(eval(&mut h, &format!("{opaque} x.putImageData(d, 0, 0, 3, 2, -2, -1); return {alphas}")), r#"".....XX.....""#);
    assert_eq!(eval(&mut h, &format!("{opaque} x.putImageData(d, 0, 0, -1, -1, 2, 2); return {alphas}")), r#""X...........""#);
    assert_eq!(eval(&mut h, &format!("{opaque} x.putImageData(d, 0, 0, 0, 0, 0, 3); x.putImageData(d, 0, 0, 9, 9, 1, 1); return {alphas}")), r#""............""#);
    assert_eq!(eval(&mut h, &format!("{opaque} return [name(() => x.putImageData(d, 0)), name(() => x.putImageData({{ data: d.data, width: 4, height: 3 }}, 0, 0)), name(() => x.putImageData(d, 0, 0, 1, 1)), name(() => x.putImageData(d, NaN, Infinity))]")), r#"["TypeError","TypeError","TypeError","no error"]"#);
    // The data is a view of a part of a buffer.
    assert_eq!(eval(&mut h, "const b = new ArrayBuffer(16); new Uint8Array(b).fill(200, 8, 12); x.putImageData(new ImageData(new Uint8ClampedArray(b, 8, 4), 1), 0, 0); return all().slice(0, 8)"), "[200,200,200,200,0,0,0,0]");
}

#[test]
fn get_image_data() {
    let mut h = page();
    // A rectangle that is partly outside of the bitmap has transparent black there.
    assert_eq!(eval(&mut h, "x.fillStyle = '#ff0000'; x.fillRect(0, 0, 4, 3); const g = x.getImageData(-1, -1, 3, 2); return [g.width, g.height, Array.from(g.data)]"), "[3,2,[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,255,0,0,255,255,0,0,255]]");
    assert_eq!(eval(&mut h, "x.fillRect(0, 0, 4, 3); const g = x.getImageData(3, 2, 2, 2); return [Array.from(g.data).filter((v, i) => i % 4 === 3)]"), "[[255,0,0,0]]");
    // A negative size names the same rectangle. The numbers are integers.
    assert_eq!(eval(&mut h, "x.fillRect(1, 1, 1, 1); const g = x.getImageData(2, 2, -1, -1), f = x.getImageData(1.9, 1.9, 1.9, 1.9); return [g.width, g.height, g.data[3], f.width, f.data[3]]"), "[1,1,255,1,255]");
    assert_eq!(eval(&mut h, "return [name(() => x.getImageData(0, 0, 0, 1)), name(() => x.getImageData(0, 0, 1, 0.5)), name(() => x.getImageData(0, 0, 1)), name(() => x.getImageData(0, 0, 100000, 100000)), name(() => x.getImageData(0, 0, 1, 1, { colorSpace: 'display-p3' }))]"), r#"["IndexSizeError","IndexSizeError","TypeError","RangeError","TypeError"]"#);
    // The result is a copy.
    assert_eq!(eval(&mut h, "const g = x.getImageData(0, 0, 1, 1); g.data[3] = 255; return x.getImageData(0, 0, 1, 1).data[3]"), "0");
    // A context without alpha.
    assert_eq!(eval(&mut h, "const y = document.createElement('canvas').getContext('2d', { alpha: false }); y.fillStyle = 'rgba(255, 0, 0, 0.5)'; y.fillRect(0, 0, 1, 1); y.clearRect(1, 0, 1, 1); y.putImageData(new ImageData(new Uint8ClampedArray([0, 0, 255, 0]), 1), 2, 0); return Array.from(y.getImageData(0, 0, 4, 1).data)"), "[128,0,0,255,0,0,0,255,0,0,0,255,0,0,0,255]");
}

#[test]
fn the_png_of_a_canvas_decodes_to_the_same_pixels() {
    let mut h = page();
    let got = eval(&mut h, "const d = sample(4, 3); x.putImageData(d, 0, 0); return [c.toDataURL(), Array.from(d.data)]");
    let (url, pixels) = got.trim_start_matches("[\"").split_once("\",").unwrap();
    let pixels: Vec<u8> = pixels.trim_matches(['[', ']']).split(',').map(|v| v.parse().unwrap()).collect();
    let png = base64(url.strip_prefix("data:image/png;base64,").unwrap());
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    let image = gloria::image::decode(&png).unwrap();
    assert_eq!((image.width, image.height), (4, 3));
    assert_eq!(image.rgba, pixels);
    // The page loads the file as an image again.
    assert_eq!(eval(&mut h, "const d = sample(4, 3); x.putImageData(d, 0, 0); globalThis.img = new Image(); img.src = c.toDataURL(); return 1"), "1");
    h.settle();
    assert_eq!(eval(&mut h, "x.drawImage(img, 0, 0); const d = sample(4, 3).data; return [img.naturalWidth, img.naturalHeight, all().every((v, i) => Math.abs(v - d[i]) <= (d[i - i % 4 + 3] < 255 ? 255 : 0))]"), "[4,3,true]");
}

#[test]
fn a_canvas_gives_a_jpeg_file_with_a_quality() {
    let mut h = page();
    let set = "x.fillStyle = '#c86432'; x.fillRect(0, 0, 999, 999); x.fillStyle = '#fff'; x.fillRect(1, 1, 1, 1);";
    let got = eval(&mut h, &format!("{set} return c.toDataURL('image/JPEG', 1)"));
    let file = base64(got.trim_matches('"').strip_prefix("data:image/jpeg;base64,").unwrap());
    let image = gloria::image::decode(&file).unwrap();
    let (w, hh) = (image.width, image.height);
    assert_eq!(eval(&mut h, "return [c.width, c.height]"), format!("[{w},{hh}]"));
    let last = &image.rgba[image.rgba.len() - 4..];
    assert!(last.iter().zip([200, 100, 50, 255]).all(|(a, b)| a.abs_diff(b) < 12), "{last:?}");
    // The quality counts only if it is a number from 0 to 1. The default is 0.92.
    let out = eval(
        &mut h,
        "const d = document.createElement('canvas'); d.width = d.height = 64; const y = d.getContext('2d');
         for (let i = 0; i < 484; i++) { y.fillStyle = `rgb(${i >> 1} ${i * 37 % 256} ${255 - (i >> 2)})`; y.fillRect(i % 22 * 3, (i / 22 | 0) * 3, 3, 3); }
         const u = (q) => d.toDataURL('image/jpeg', q), n = u(undefined);
         return [u(0.1).length < u(0.5).length, u(0.5).length < n.length, n.length < u(1).length, ['0.1', 2, -1, NaN, null, 0.92].every((q) => u(q) === n)]",
    );
    assert_eq!(out, "[true,true,true,true]");
    // `toBlob` gives the type of the file that it made.
    eval(&mut h, "globalThis.got = []; c.toBlob((b) => got.push(b.type), 'image/jpeg', 0.5); c.toBlob((b) => got.push(b.type), 'image/webp'); new OffscreenCanvas(2, 2).convertToBlob({ type: 'image/jpeg', quality: 0.5 }).catch(() => 0); const o = new OffscreenCanvas(2, 2); o.getContext('2d'); o.convertToBlob({ type: 'image/jpeg', quality: 0.5 }).then((b) => got.push(b.type)); return 1");
    h.settle();
    assert_eq!(eval(&mut h, "return got"), r#"["image/jpeg","image/png","image/jpeg"]"#);
}

#[test]
fn to_data_url() {
    let mut h = page();
    // A type that the page does not write gives a PNG file.
    assert_eq!(eval(&mut h, "const a = c.toDataURL(); return [a.startsWith('data:image/png;base64,iVBOR'), c.toDataURL('image/jpg', 0.5) === a, c.toDataURL('image/webp') === a, c.toDataURL('x') === a, c.toDataURL(undefined) === a]"), "[true,true,true,true,true]");
    // A canvas without a context is transparent black. A canvas without pixels gives `data:,`.
    assert_eq!(eval(&mut h, "const d = document.createElement('canvas'); d.width = 4; d.height = 3; const z = document.createElement('canvas'); z.width = 0; const y = z.getContext('2d'); return [d.toDataURL() === c.toDataURL(), z.toDataURL(), document.createElement('canvas').toDataURL().length > 100]"), r#"[true,"data:,",true]"#);
    assert_eq!(eval(&mut h, "x.fillRect(0, 0, 1, 1); const a = c.toDataURL(); x.fillRect(1, 0, 1, 1); return a === c.toDataURL()"), "false");
    assert_eq!(eval(&mut h, "return name(() => c.toDataURL.call({}))"), r#""TypeError""#);
}

#[test]
fn to_blob() {
    let mut h = page();
    assert_eq!(eval(&mut h, "globalThis.got = []; x.fillRect(0, 0, 2, 2); c.toBlob((b) => { got.push(b); b.arrayBuffer().then((a) => got.push(Array.from(new Uint8Array(a).slice(0, 4)))); }); x.clearRect(0, 0, 4, 3); return [got.length, name(() => c.toBlob()), name(() => c.toBlob(5))]"), r#"[0,"TypeError","TypeError"]"#);
    h.clock.advance(1.0);
    h.settle();
    // The blob has the pixels of the time of the call.
    assert_eq!(h.page.eval("JSON.stringify([got.length, got[0] instanceof Blob, got[0].type, got[0].size > 50, got[1]])").unwrap(), r#"[2,true,"image/png",true,[137,80,78,71]]"#);
    // A canvas without pixels gives `null`. Another type gives a PNG file.
    assert_eq!(eval(&mut h, "globalThis.got = []; const z = document.createElement('canvas'); z.height = 0; z.toBlob((b) => got.push(b)); c.toBlob((b) => got.push(b.type), 'image/avif', 0.9); return 1"), "1");
    h.clock.advance(1.0);
    h.settle();
    assert_eq!(h.page.eval("JSON.stringify(got)").unwrap(), r#"[null,"image/png"]"#);
}
