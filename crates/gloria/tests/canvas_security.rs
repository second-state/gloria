//! The origin-clean flag of a canvas: the attack tests.
//!
//! The page does no CORS check, so a script must not read the pixels of an image from another origin. A draw
//! of such an image clears the origin-clean flag of the canvas, and `getImageData`, `toDataURL`, and `toBlob`
//! of a canvas without the flag throw a `SecurityError`. Each test is one way to read the pixels of the image
//! of the other origin, and it must fail.
//!
//! The page is at `http://a.test`. The other origin is `http://b.test`. The image of the other origin is red.

mod common;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;

const A: &str = "http://a.test";
const B: &str = "http://b.test";

const TOOLS: &str = "<script>
function make() { const c = document.createElement('canvas'); c.width = 4; c.height = 4; return c; }
// What a script learns from a canvas: the pixels, or the names of the errors.
function read(c) {
  const out = [];
  for (const f of [() => Array.from(c.getContext('2d').getImageData(0, 0, 1, 1).data).join(), () => c.toDataURL().slice(0, 14), () => (c.toBlob(() => {}), 'blob')]) {
    try { out.push(f()); } catch (e) { out.push(e.name); }
  }
  return out;
}
const BLOCKED = 'SecurityError,SecurityError,SecurityError', CLEAN = '255,0,0,255,data:image/png,blob';
function image(id) { return document.getElementById(id); }
// Draws an image on a new canvas and gives what a script can read then.
function drawn(source) { const c = make(); c.getContext('2d').drawImage(source, 0, 0); return read(c).join(); }
</script>";

fn red() -> ScriptedResponse {
    let pixels: Vec<u8> = [255, 0, 0, 255].repeat(16);
    ScriptedResponse::new(200, "image/png", &gloria::canvas::encode_png(&pixels, 4, 4).unwrap())
}

fn svg() -> ScriptedResponse {
    ScriptedResponse::new(200, "image/svg+xml", b"<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'><rect width='4' height='4' fill='#ff0000'/></svg>")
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

fn eval_frame(h: &mut Harness, index: usize, code: &str) -> String {
    h.page.eval_in_frame(index, &format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}")).trim_matches('"').to_string()
}

#[test]
fn an_image_of_the_same_origin_keeps_the_canvas_clean() {
    let mut h = page("<img id=i src='/red.png'><img id=d>", &[(&format!("{A}/red.png"), red()), (&format!("{A}/red.svg"), svg())]);
    assert_eq!(eval(&mut h, "return drawn(image('i')) === CLEAN"), "true");
    // An image of a `data:` URL, an SVG image of the same origin, and a canvas.
    eval(&mut h, "const c = make(); c.getContext('2d').drawImage(image('i'), 0, 0); image('d').src = c.toDataURL(); globalThis.s = new Image(); s.src = '/red.svg'; return 1");
    settle(&mut h);
    assert_eq!(eval(&mut h, "const c = make(); c.getContext('2d').drawImage(image('i'), 0, 0); return [drawn(image('d')) === CLEAN, drawn(s) === CLEAN, drawn(c) === CLEAN, read(make()).join()].join(' ')"), "true true true 0,0,0,0,data:image/png,blob");
}

#[test]
fn an_image_of_another_origin_taints_the_canvas() {
    let mut h = page(&format!("<img id=i src='{B}/red.png'>"), &[(&format!("{B}/red.png"), red()), (&format!("{B}/red.svg"), svg())]);
    // The image shows, and a script can draw it.
    assert_eq!(eval(&mut h, "return [image('i').naturalWidth, image('i').complete].join()"), "4,true");
    assert_eq!(eval(&mut h, "return drawn(image('i'))"), "SecurityError,SecurityError,SecurityError");
    // Each form of `drawImage`, also a draw of one pixel, of a part outside of the canvas, and with no alpha.
    for call in ["y.drawImage(i, 0, 0, 1, 1)", "y.drawImage(i, 0, 0, 1, 1, 0, 0, 1, 1)", "y.drawImage(i, 100, 100)", "y.globalAlpha = 0; y.drawImage(i, 0, 0)", "y.rect(0, 0, 0, 0); y.clip(); y.drawImage(i, 0, 0)", "y.globalCompositeOperation = 'destination-over'; y.drawImage(i, 0, 0)"] {
        assert_eq!(eval(&mut h, &format!("const c = make(), y = c.getContext('2d'), i = image('i'); {call}; return read(c).join() === BLOCKED")), "true", "{call}");
    }
    // The flag does not come back: not with a clear, not with a reset, and not with a new size.
    for call in ["y.clearRect(0, 0, 4, 4)", "y.reset()", "c.width = 4", "c.width = 8; c.height = 8", "y.putImageData(new ImageData(4, 4), 0, 0)", "y.globalCompositeOperation = 'copy'; y.fillRect(0, 0, 4, 4)"] {
        assert_eq!(eval(&mut h, &format!("const c = make(), y = c.getContext('2d'); y.drawImage(image('i'), 0, 0); {call}; return read(c).join() === BLOCKED")), "true", "{call}");
    }
    // An image that a script makes, and an SVG image.
    eval(&mut h, &format!("globalThis.made = new Image(); made.src = '{B}/red.png'; globalThis.vector = new Image(); vector.src = '{B}/red.svg'; return 1"));
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [made.naturalWidth, drawn(made) === BLOCKED, vector.naturalWidth, drawn(vector) === BLOCKED].join()"), "4,true,4,true");
    // The `crossorigin` attribute does not help: the page does no CORS check.
    h.net.respond("GET", &format!("{B}/red.png?cors"), red().header("Access-Control-Allow-Origin", "*"));
    eval(&mut h, &format!("globalThis.cors = new Image(); cors.crossOrigin = 'anonymous'; cors.setAttribute('crossorigin', 'anonymous'); cors.src = '{B}/red.png?cors'; return 1"));
    settle(&mut h);
    assert_eq!(eval(&mut h, "return cors.naturalWidth ? drawn(cors) : 'not loaded'"), "SecurityError,SecurityError,SecurityError");
    // A tainted canvas still draws and measures. It gives no pixels in another way.
    assert_eq!(
        eval(&mut h, "const c = make(), y = c.getContext('2d'); y.drawImage(image('i'), 0, 0); y.fillRect(0, 0, 2, 2); y.rect(0, 0, 2, 2); return [y.isPointInPath(1, 1), y.measureText('ab').width, y.createImageData(1, 1).data.join(), y.isContextLost()].join(' ')"),
        "true 10 0,0,0,0 false"
    );
}

#[test]
fn a_redirect_to_another_origin_taints_the_image() {
    let files = [
        // The page follows the redirect.
        (format!("{A}/moved.png"), ScriptedResponse::redirect(302, &format!("{B}/red.png"))),
        (format!("{B}/red.png"), red()),
        // From the other origin back to the origin of the page.
        (format!("{B}/back.png"), ScriptedResponse::redirect(302, &format!("{A}/red.png"))),
        (format!("{A}/red.png"), red()),
        // Through the other origin: a to b to a.
        (format!("{A}/round.png"), ScriptedResponse::redirect(307, &format!("{B}/back.png"))),
        // The host follows the redirect itself and tells the last URL.
        (format!("{A}/host.png"), red().at(&format!("{B}/red.png"))),
        // A redirect in the origin of the page.
        (format!("{A}/local.png"), ScriptedResponse::redirect(301, "/red.png")),
    ];
    let files: Vec<(&str, ScriptedResponse)> = files.iter().map(|(u, r)| (u.as_str(), r.clone())).collect();
    let mut h = page(&format!("<img id=moved src='/moved.png'><img id=back src='{B}/back.png'><img id=round src='/round.png'><img id=host src='/host.png'><img id=local src='/local.png'><img id=plain src='/red.png'>"), &files);
    assert_eq!(eval(&mut h, "return ['moved', 'back', 'round', 'host', 'local', 'plain'].map((id) => image(id).naturalWidth).join()"), "4,4,4,4,4,4");
    for id in ["moved", "back", "round", "host"] {
        assert_eq!(eval(&mut h, &format!("return drawn(image('{id}'))")), "SecurityError,SecurityError,SecurityError", "{id}");
    }
    for id in ["local", "plain"] {
        assert_eq!(eval(&mut h, &format!("return drawn(image('{id}')) === CLEAN")), "true", "{id}");
    }
}

#[test]
fn a_pattern_of_a_tainted_source_taints_the_canvas() {
    let mut h = page(&format!("<img id=i src='{B}/red.png'><img id=own src='/red.png'>"), &[(&format!("{B}/red.png"), red()), (&format!("{A}/red.png"), red())]);
    // The pattern alone taints nothing. Each draw with it does.
    assert_eq!(eval(&mut h, "const c = make(), y = c.getContext('2d'); const p = y.createPattern(image('i'), 'repeat'); y.fillStyle = p; y.strokeStyle = p; return read(c).join()"), "0,0,0,0,data:image/png,blob");
    for call in ["y.fillStyle = p; y.fillRect(0, 0, 4, 4)", "y.strokeStyle = p; y.strokeRect(0, 0, 4, 4)", "y.fillStyle = p; y.rect(0, 0, 4, 4); y.fill()", "y.strokeStyle = p; y.moveTo(0, 0); y.lineTo(4, 4); y.stroke()", "y.fillStyle = p; y.font = '20px serif'; y.fillText('a', 0, 4)", "y.strokeStyle = p; y.strokeText('a', 0, 4)", "y.fillStyle = p; y.fill(new Path2D('M0 0h4v4z'))", "y.fillStyle = p; y.fillRect(100, 100, 1, 1)"] {
        assert_eq!(eval(&mut h, &format!("const c = make(), y = c.getContext('2d'); const p = y.createPattern(image('i'), 'repeat'); {call}; return read(c).join() === BLOCKED")), "true", "{call}");
    }
    // The pattern of one context taints another context.
    assert_eq!(eval(&mut h, "const p = make().getContext('2d').createPattern(image('i'), 'no-repeat'); const c = make(), y = c.getContext('2d'); y.fillStyle = p; y.fillRect(0, 0, 4, 4); return read(c).join() === BLOCKED"), "true");
    // A pattern of a tainted canvas. The canvas of the pattern becomes clean pixels later: the pattern stays tainted.
    assert_eq!(eval(&mut h, "const t = make(); t.getContext('2d').drawImage(image('i'), 0, 0); const c = make(), y = c.getContext('2d'); const p = y.createPattern(t, 'repeat'); y.fillStyle = p; y.fillRect(0, 0, 4, 4); return read(c).join() === BLOCKED"), "true");
    // The flag of the canvas at the time of `createPattern` counts.
    assert_eq!(eval(&mut h, "const t = make(); const c = make(), y = c.getContext('2d'); const p = y.createPattern(t, 'repeat'); t.getContext('2d').drawImage(image('i'), 0, 0); y.fillStyle = p; y.fillRect(0, 0, 4, 4); return read(c).join()"), "0,0,0,0,data:image/png,blob");
    // A pattern in a saved state.
    assert_eq!(eval(&mut h, "const c = make(), y = c.getContext('2d'); y.save(); y.fillStyle = y.createPattern(image('i'), 'repeat'); y.restore(); y.fillRect(0, 0, 4, 4); const before = read(c).join(); y.save(); y.fillStyle = y.createPattern(image('i'), 'repeat'); y.save(); y.fillStyle = 'red'; y.restore(); y.fillRect(0, 0, 4, 4); return [before.startsWith('0,0,0,255'), read(c).join() === BLOCKED].join()"), "true,true");
    // A clean pattern.
    assert_eq!(eval(&mut h, "const c = make(), y = c.getContext('2d'); y.fillStyle = y.createPattern(image('own'), 'repeat'); y.fillRect(0, 0, 4, 4); return read(c).join() === CLEAN"), "true");
}

#[test]
fn a_tainted_canvas_taints_the_canvas_that_draws_it() {
    let mut h = page(&format!("<img id=i src='{B}/red.png'>"), &[(&format!("{B}/red.png"), red())]);
    assert_eq!(eval(&mut h, "const t = make(); t.getContext('2d').drawImage(image('i'), 0, 0); return drawn(t)"), "SecurityError,SecurityError,SecurityError");
    // Through a chain of canvases, and a canvas that draws itself.
    assert_eq!(eval(&mut h, "let t = make(); t.getContext('2d').drawImage(image('i'), 0, 0); for (let n = 0; n < 5; n++) { const next = make(); next.getContext('2d').drawImage(t, 0, 0); t = next; } t.getContext('2d').drawImage(t, 0, 0); return read(t).join() === BLOCKED"), "true");
    // A clean canvas that a tainted canvas drew stays clean, and the order of the draws counts.
    assert_eq!(eval(&mut h, "const clean = make(); clean.getContext('2d').fillStyle = 'red'; const t = make(), a = make(); a.getContext('2d').drawImage(t, 0, 0); t.getContext('2d').drawImage(image('i'), 0, 0); t.getContext('2d').drawImage(clean, 0, 0); return [read(a).join(), read(clean).join(), read(t).join() === BLOCKED].join(' ')"), "0,0,0,0,data:image/png,blob 0,0,0,0,data:image/png,blob true");
    // An `ImageData` object from the time before the draw stays as it was: it has no pixels of the image.
    assert_eq!(eval(&mut h, "const c = make(), y = c.getContext('2d'); const d = y.getImageData(0, 0, 4, 4); y.drawImage(image('i'), 0, 0); return d.data.join('').replace(/0/g, '').length"), "0");
    // The image of a tainted canvas does not come out through an `img` element: `toDataURL` throws first.
    assert_eq!(eval(&mut h, "const t = make(); t.getContext('2d').drawImage(image('i'), 0, 0); try { new Image().src = t.toDataURL(); return 'leak'; } catch (e) { return e.name; }"), "SecurityError");
}

#[test]
fn a_canvas_of_a_frame_of_another_origin_is_not_reachable() {
    let frame = format!("<!doctype html><body>{TOOLS}<canvas id=k width=4 height=4></canvas><img id=i src='/red.png'><script>var k = document.getElementById('k'); k.getContext('2d').fillStyle = 'red'; k.getContext('2d').fillRect(0, 0, 4, 4);</script></body>");
    let mut h = page(&format!("<canvas id=mine width=4 height=4></canvas><iframe id=f src='{B}/frame'></iframe>"), &[(&format!("{B}/frame"), ScriptedResponse::html(&frame)), (&format!("{B}/red.png"), red())]);
    assert_eq!(eval_frame(&mut h, 0, "return read(k).join() === CLEAN"), "true");
    // The page gets no object of the frame: not the canvas, not its context, and not the image.
    for attempt in ["frames[0].document.getElementById('k')", "frames[0].k", "document.getElementById('f').contentDocument.getElementById('k')", "frames[0].document.images[0]", "frames[0].CanvasRenderingContext2D", "document.getElementById('f').contentWindow.k.toDataURL()"] {
        let got = eval(&mut h, &format!("try {{ const v = {attempt}; if (v === undefined || v === null) return 'nothing'; const c = make(); c.getContext('2d').drawImage(v, 0, 0); return 'drew ' + read(c).join(); }} catch (e) {{ return e.name; }}"));
        assert!(got == "nothing" || got == "SecurityError" || got == "TypeError", "{attempt}: {got}");
    }
    // The cross-origin window and the frame element are not image sources.
    assert_eq!(eval(&mut h, "return [frames[0], document.getElementById('f')].map((v) => { try { make().getContext('2d').drawImage(v, 0, 0); return 'drew'; } catch (e) { return e.name; } }).join()"), "TypeError,TypeError");
    // The frame gets no object of the page.
    for attempt in ["parent.document.getElementById('mine')", "top.mine", "parent.make", "frameElement"] {
        let got = eval_frame(&mut h, 0, &format!("try {{ const v = {attempt}; if (v === undefined || v === null) return 'nothing'; return 'got ' + typeof v; }} catch (e) {{ return e.name; }}"));
        assert!(got == "nothing" || got == "SecurityError", "{attempt}: {got}");
    }
    // The image is of the origin of the frame: the frame reads it, and the page does not, also by its URL.
    assert_eq!(eval_frame(&mut h, 0, "return drawn(image('i')) === CLEAN"), "true");
    eval(&mut h, &format!("globalThis.same = new Image(); same.src = '{B}/red.png'; return 1"));
    settle(&mut h);
    assert_eq!(eval(&mut h, "return drawn(same)"), "SecurityError,SecurityError,SecurityError");
    assert_eq!(eval_frame(&mut h, 0, "return drawn(image('i')) === CLEAN"), "true");
}

#[test]
fn a_frame_of_the_same_origin_shares_its_canvases_and_its_images_with_their_flags() {
    let frame = format!("<!doctype html><body>{TOOLS}<canvas id=k width=4 height=4></canvas><img id=own src='/red.png'><img id=far src='{B}/red.png'><script>var k = document.getElementById('k'); k.getContext('2d').fillStyle = 'red'; k.getContext('2d').fillRect(0, 0, 4, 4);</script></body>");
    let mut h = page("<iframe id=f src='/frame'></iframe>", &[(&format!("{A}/frame"), ScriptedResponse::html(&frame)), (&format!("{A}/red.png"), red()), (&format!("{B}/red.png"), red())]);
    // The page draws the canvas and the images of the frame. The image of the other origin taints.
    assert_eq!(eval(&mut h, "const d = frames[0].document; return [drawn(d.getElementById('k')) === CLEAN, drawn(d.getElementById('own')) === CLEAN, drawn(d.getElementById('far')) === BLOCKED].join()"), "true,true,true");
    // A tainted canvas of the frame taints a canvas of the page, and a pattern of the image does it too.
    assert_eq!(eval(&mut h, "const d = frames[0].document, t = frames[0].make(); t.getContext('2d').drawImage(d.getElementById('far'), 0, 0); const c = make(), y = c.getContext('2d'); y.fillStyle = y.createPattern(d.getElementById('far'), 'repeat'); y.fillRect(0, 0, 1, 1); return [drawn(t) === BLOCKED, read(c).join() === BLOCKED, frames[0].read(t).join() === BLOCKED].join()"), "true,true,true");
    // The context of the frame draws an image of the page.
    assert_eq!(eval(&mut h, "const k = frames[0].k; const c = make(); c.getContext('2d').fillStyle = 'red'; c.getContext('2d').fillRect(0, 0, 4, 4); k.getContext('2d').drawImage(c, 0, 0); return read(k).join() === CLEAN"), "true");
}

#[test]
fn a_document_with_an_opaque_origin_reads_no_image_of_a_url() {
    // A sandboxed frame without `allow-same-origin` has an origin of its own: each image with an HTTP URL has
    // another origin, also the URL of the frame itself.
    let frame = format!("<!doctype html><body>{TOOLS}<img id=i src='/red.png'><img id=d src='data:image/svg+xml,<svg xmlns=%22http://www.w3.org/2000/svg%22 width=%224%22 height=%224%22><rect width=%224%22 height=%224%22 fill=%22%23ff0000%22/></svg>'></body>");
    let mut h = page("<iframe id=f sandbox='allow-scripts' src='/frame'></iframe>", &[(&format!("{A}/frame"), ScriptedResponse::html(&frame)), (&format!("{A}/red.png"), red())]);
    assert_eq!(eval_frame(&mut h, 0, "return [image('i').naturalWidth, drawn(image('i'))].join(' ')"), "4 SecurityError,SecurityError,SecurityError");
    assert_eq!(eval_frame(&mut h, 0, "return drawn(image('d')) === CLEAN"), "true");
}
