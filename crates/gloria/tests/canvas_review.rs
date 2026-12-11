//! The attack tests of an independent review of the 2D context of a canvas.
//!
//! Each test is one attempt to read the pixels of an image of another origin, to stop the page (a panic, a call
//! that does not end, memory without a limit), or to get an object of another origin through a canvas.
//! A test that passes shows that the attack does not work.
//!
//! The page is at `http://a.test`. The other origin is `http://b.test`. The image of the other origin is red.

mod common;

use common::{empty, Harness};
use gloria::canvas::{MAX_PAGE_BYTES, MAX_PIXELS};
use gloria::host::{FixedText, FontId, FontMetrics, FontQuery, OutlineCommand, ScriptedResponse, TestEntropy, TextHost};
use gloria::page::{Hosts, Page, Viewport};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

const A: &str = "http://a.test";
const B: &str = "http://b.test";

const TOOLS: &str = "<script>
function make(w, h) { const c = document.createElement('canvas'); c.width = w || 4; c.height = h || 4; return c; }
function read(c) {
  const out = [];
  for (const f of [() => Array.from(c.getContext('2d').getImageData(0, 0, 1, 1).data).join(), () => c.toDataURL().slice(0, 14), () => (c.toBlob(() => {}), 'blob')]) {
    try { out.push(f()); } catch (e) { out.push(e.name); }
  }
  return out;
}
const BLOCKED = 'SecurityError,SecurityError,SecurityError', CLEAN = '255,0,0,255,data:image/png,blob', EMPTY = '0,0,0,0,data:image/png,blob';
function image(id) { return document.getElementById(id); }
function drawn(source) { const c = make(); c.getContext('2d').drawImage(source, 0, 0); return read(c).join(); }
function name(f) { try { f(); return 'no error'; } catch (e) { return e.name; } }
</script>";

fn red() -> ScriptedResponse {
    let pixels: Vec<u8> = [255, 0, 0, 255].repeat(16);
    ScriptedResponse::new(200, "image/png", &gloria::canvas::encode_png(&pixels, 4, 4).unwrap())
}

fn settle(h: &mut Harness) {
    for _ in 0..6 {
        h.clock.advance(20.0);
        h.settle();
    }
}

fn page(body: &str, files: &[(&str, ScriptedResponse)]) -> Harness {
    let mut h = empty();
    open(&mut h, body, files);
    h
}

fn open(h: &mut Harness, body: &str, files: &[(&str, ScriptedResponse)]) {
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body>{TOOLS}{body}</body>")));
    for (url, response) in files {
        h.net.respond("GET", url, response.clone());
    }
    h.page.navigate(&format!("{A}/"));
    settle(h);
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}")).trim_matches('"').to_string()
}

fn eval_frame(h: &mut Harness, index: usize, code: &str) -> String {
    h.page.eval_in_frame(index, &format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}")).trim_matches('"').to_string()
}

/// The two images of most tests: `far` is of the other origin, and `own` is of the origin of the page.
fn two_images() -> Harness {
    page(&format!("<img id=far src='{B}/red.png'><img id=own src='/red.png'>"), &[(&format!("{B}/red.png"), red()), (&format!("{A}/red.png"), red())])
}

// ---- (a) The pixels of an image of another origin ----

#[test]
fn an_argument_with_a_side_effect_does_not_read_a_tainted_canvas() {
    let mut h = two_images();
    // The canvas is clean when the call starts. The conversion of an argument draws the image.
    for call in [
        "y.getImageData({ valueOf() { y.drawImage(far, 0, 0); return 0; } }, 0, 1, 1).data.join()",
        "y.getImageData(0, 0, 1, { valueOf() { y.drawImage(far, 0, 0); return 1; } }).data.join()",
        "y.getImageData(0, 0, 1, 1, { get colorSpace() { y.drawImage(far, 0, 0); return 'srgb'; } }).data.join()",
        "c.toDataURL({ toString() { y.drawImage(far, 0, 0); return 'image/png'; } }, { valueOf() { y.drawImage(far, 0, 0); return 1; } })",
        "c.toBlob(() => {}, { toString() { y.drawImage(far, 0, 0); return 'image/png'; } })",
    ] {
        let got = eval(&mut h, &format!("const c = make(), y = c.getContext('2d'), far = image('far'); let got; try {{ got = String({call}); }} catch (e) {{ got = e.name; }} return [got.includes('255'), read(c).join()].join(' ')"));
        // The call gave no pixel of the image. The canvas is tainted if the draw ran.
        assert!(got == format!("false {}", "SecurityError,SecurityError,SecurityError") || got == "false 0,0,0,0,data:image/png,blob", "{call}: {got}");
    }
    // The image source changes while `drawImage` reads its numbers: the flag and the pixels are of one image.
    assert_eq!(
        eval(&mut h, &format!("const c = make(), y = c.getContext('2d'), i = new Image(); i.src = '/red.png'; y.drawImage(i, {{ valueOf() {{ i.src = '{B}/red.png'; return 0; }} }}, 0); return read(c).join()")),
        "SecurityError,SecurityError,SecurityError"
    );
    assert_eq!(eval(&mut h, &format!("const c = make(), y = c.getContext('2d'), i = new Image(); i.src = '{B}/red.png'; y.drawImage(i, {{ valueOf() {{ i.src = '/red.png'; return 0; }} }}, 0); return read(c).join() === CLEAN")), "true");
    // The repetition of a pattern has a side effect: the pattern has the flag of its pixels.
    assert_eq!(
        eval(&mut h, "const t = make(), c = make(), y = c.getContext('2d'); const p = y.createPattern(t, { toString() { t.getContext('2d').drawImage(image('far'), 0, 0); return 'repeat'; } }); y.fillStyle = p; y.fillRect(0, 0, 4, 4); return read(c).join()"),
        "SecurityError,SecurityError,SecurityError"
    );
}

#[test]
fn a_canvas_has_one_context_also_when_an_option_asks_for_it() {
    let mut h = two_images();
    // The getter of `alpha` asks for the context of the same canvas. The canvas must have one context: a second
    // one has its own origin-clean flag and its own bitmap.
    assert_eq!(eval(&mut h, "const c = make(); let inner; const outer = c.getContext('2d', { get alpha() { inner = c.getContext('2d'); return true; } }); return [outer === inner, c.getContext('2d') === outer, outer.canvas === c].join()"), "true,true,true");
    // The flag of the canvas follows each context that a script has.
    assert_eq!(
        eval(&mut h, "const c = make(); let inner; const outer = c.getContext('2d', { get alpha() { inner = c.getContext('2d'); return true; } }); inner.drawImage(image('far'), 0, 0); return [read(c).join(), name(() => outer.getImageData(0, 0, 1, 1)), name(() => inner.getImageData(0, 0, 1, 1))].join(' ')"),
        "SecurityError,SecurityError,SecurityError SecurityError SecurityError"
    );
}

#[test]
fn the_source_selection_of_an_image_gives_the_flag_of_the_file_that_it_shows() {
    let files = [(format!("{B}/red.png"), red()), (format!("{A}/red.png"), red())];
    let files: Vec<(&str, ScriptedResponse)> = files.iter().map(|(u, r)| (u.as_str(), r.clone())).collect();
    let body = format!(
        "<img id=set src='/red.png' srcset='{B}/red.png 1x'>\
         <picture><source srcset='{B}/red.png'><img id=pic src='/red.png'></picture>\
         <img id=back src='{B}/red.png' srcset='/red.png 1x'>\
         <img id=own src='/red.png'><img id=far src='{B}/red.png'>"
    );
    let mut h = page(&body, &files);
    assert_eq!(eval(&mut h, "return ['set', 'pic', 'back'].map((id) => image(id).naturalWidth).join()"), "4,4,4");
    assert_eq!(eval(&mut h, "return [drawn(image('set')), drawn(image('pic')), drawn(image('back')) === CLEAN].join(' ')"), "SecurityError,SecurityError,SecurityError SecurityError,SecurityError,SecurityError true");
    // A script changes the source to a file that the page has. The element shows the new file at once.
    assert_eq!(eval(&mut h, &format!("const i = image('own'); const before = drawn(i) === CLEAN; i.src = '{B}/red.png'; const now = drawn(i); i.removeAttribute('src'); i.srcset = '{B}/red.png 2x'; return [before, now, drawn(i)].join(' ')")), "true SecurityError,SecurityError,SecurityError SecurityError,SecurityError,SecurityError");
    // A source that the page does not have yet: the element has no image, and the draw does nothing.
    h.net.respond("GET", &format!("{B}/late.png"), red());
    assert_eq!(eval(&mut h, &format!("globalThis.late = image('far'); late.src = '{B}/late.png'; return drawn(late)")), "0,0,0,0,data:image/png,blob");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return drawn(late)"), "SecurityError,SecurityError,SecurityError");
    // The same file with another fragment or another query is another image with its own flag.
    h.net.respond("GET", &format!("{B}/red.png?x"), red());
    eval(&mut h, &format!("globalThis.frag = new Image(); frag.src = '{B}/red.png#f'; globalThis.query = new Image(); query.src = '{B}/red.png?x'; return 1"));
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [frag, query].map((i) => i.naturalWidth === 0 || drawn(i) === BLOCKED).join()"), "true,true");
}

#[test]
fn a_frame_of_another_origin_does_not_read_an_image_of_the_page_through_a_redirect() {
    // The frame is at b.test. Its image is a URL of b.test that redirects to a file of a.test. The origin of the
    // bytes is not the origin of the frame, also when the page that has the frame is at a.test.
    let frame = format!("<!doctype html><body>{TOOLS}<img id=hop src='/hop.png'><img id=direct src='{A}/red.png'><img id=mine src='/mine.png'></body>");
    let files = [
        (format!("{B}/frame"), ScriptedResponse::html(&frame)),
        (format!("{B}/hop.png"), ScriptedResponse::redirect(302, &format!("{A}/red.png"))),
        (format!("{B}/mine.png"), red()),
        (format!("{A}/red.png"), red()),
    ];
    let files: Vec<(&str, ScriptedResponse)> = files.iter().map(|(u, r)| (u.as_str(), r.clone())).collect();
    let mut h = page(&format!("<img id=own src='/red.png'><iframe src='{B}/frame'></iframe>"), &files);
    assert_eq!(eval_frame(&mut h, 0, "return ['hop', 'direct', 'mine'].map((id) => image(id).naturalWidth).join()"), "4,4,4");
    assert_eq!(eval_frame(&mut h, 0, "return [drawn(image('hop')), drawn(image('direct')), drawn(image('mine')) === CLEAN].join(' ')"), "SecurityError,SecurityError,SecurityError SecurityError,SecurityError,SecurityError true");
    // The page reads its own image, also after the frame loaded the same URL.
    assert_eq!(eval(&mut h, "return drawn(image('own')) === CLEAN"), "true");
    // An image that the frame starts later, while the page is the current document.
    h.net.respond("GET", &format!("{B}/hop2.png"), ScriptedResponse::redirect(307, &format!("{A}/red.png")));
    eval_frame(&mut h, 0, "globalThis.later = new Image(); later.src = '/hop2.png'; return 1");
    eval(&mut h, "return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return [later.naturalWidth, drawn(later)].join(' ')"), "4 SecurityError,SecurityError,SecurityError");
}

#[test]
fn an_image_document_in_a_frame_does_not_give_the_image_of_another_origin() {
    // The URL of the frame is of the origin of the page. The answer is an image of the other origin: after a
    // redirect that the page follows, and after a redirect that the host follows. The page shows the image as
    // a document with one `img` element. The page must not read that element.
    let files = [
        (format!("{A}/moved.png"), ScriptedResponse::redirect(302, &format!("{B}/red.png"))),
        (format!("{A}/host.png"), red().at(&format!("{B}/red.png"))),
        (format!("{A}/red.png"), red()),
        (format!("{B}/red.png"), red()),
    ];
    let files: Vec<(&str, ScriptedResponse)> = files.iter().map(|(u, r)| (u.as_str(), r.clone())).collect();
    let mut h = page("<iframe src='/moved.png'></iframe><iframe src='/host.png'></iframe><iframe src='/red.png'></iframe>", &files);
    for frame in 0..2 {
        let got = eval(&mut h, &format!("try {{ const i = frames[{frame}].document.images[0]; return i ? drawn(i) : 'no image'; }} catch (e) {{ return e.name; }}"));
        assert!(["SecurityError", "TypeError", "no image", "SecurityError,SecurityError,SecurityError", "0,0,0,0,data:image/png,blob"].contains(&got.as_str()), "the frame {frame}: {got}");
        // The image of the frame is not in the list of the page under the URL of the page.
        let url = ["/moved.png", "/host.png"][frame];
        eval(&mut h, &format!("globalThis.again = new Image(); again.src = '{url}'; return 1"));
        settle(&mut h);
        assert_eq!(eval(&mut h, "return again.naturalWidth === 0 ? 'no image' : drawn(again)"), "SecurityError,SecurityError,SecurityError", "{url}");
    }
    // An image document of the origin of the page is a document that the page reads.
    assert_eq!(eval(&mut h, "const i = frames[2].document.images[0]; return i.naturalWidth === 0 || drawn(i) === CLEAN"), "true");
}

#[test]
fn a_frame_without_a_url_of_its_own_has_the_rules_of_its_origin() {
    let srcdoc = format!("{TOOLS}<img id=far src=\"{B}/red.png\"><img id=own src=\"{A}/red.png\">").replace('\'', "&#39;");
    let body = format!("<iframe id=doc srcdoc='{srcdoc}'></iframe><iframe id=box sandbox='allow-scripts' srcdoc='{srcdoc}'></iframe><iframe id=blank></iframe>");
    let mut h = page(&body, &[(&format!("{B}/red.png"), red()), (&format!("{A}/red.png"), red())]);
    // A `srcdoc` document has the origin of the page.
    assert_eq!(eval_frame(&mut h, 0, "return [drawn(image('far')), drawn(image('own')) === CLEAN].join(' ')"), "SecurityError,SecurityError,SecurityError true");
    // In a sandbox it has an origin of its own: each HTTP image is of another origin.
    assert_eq!(eval_frame(&mut h, 1, "return [image('own').naturalWidth, drawn(image('far')), drawn(image('own'))].join(' ')"), "4 SecurityError,SecurityError,SecurityError SecurityError,SecurityError,SecurityError");
    // The page does not get a node of the sandboxed document, and the sandboxed document gets none of the page.
    assert_eq!(eval(&mut h, "return name(() => drawn(document.getElementById('box').contentDocument.getElementById('own')))"), "TypeError");
    let got = eval_frame(&mut h, 1, "return name(() => drawn(parent.document.getElementById('doc')))");
    assert!(got == "SecurityError" || got == "TypeError", "{got}");
    // An image that the page makes in the `about:blank` document, and an image that it moves there.
    eval(&mut h, &format!("const d = document.getElementById('blank').contentDocument; globalThis.inBlank = d.createElement('img'); inBlank.src = '{B}/red.png'; d.body.append(inBlank); globalThis.ownBlank = d.createElement('img'); ownBlank.src = '{A}/red.png'; d.body.append(ownBlank); return 1"));
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [inBlank.naturalWidth === 0 || drawn(inBlank) === BLOCKED, ownBlank.naturalWidth === 0 || drawn(ownBlank) === CLEAN].join()"), "true,true");
}

#[test]
fn a_node_that_moves_to_another_document_keeps_its_flag() {
    let mut h = page(&format!("<img id=far src='{B}/red.png'><img id=own src='/red.png'><iframe id=f src='/frame'></iframe><template id=t></template>"), &[(&format!("{B}/red.png"), red()), (&format!("{A}/red.png"), red()), (&format!("{A}/frame"), ScriptedResponse::html("<!doctype html><body></body>"))]);
    // A tainted canvas in each kind of document.
    for target in ["new DOMParser().parseFromString('<body></body>', 'text/html')", "document.implementation.createHTMLDocument('')", "frames[0].document", "image('t').content.ownerDocument"] {
        let got = eval(&mut h, &format!("const c = make(), y = c.getContext('2d'); y.drawImage(image('far'), 0, 0); const d = {target}; d.adoptNode(c); const there = [c.getContext('2d') === y, read(c).join() === BLOCKED]; (d.body || d).appendChild(c); there.push(read(c).join() === BLOCKED); document.adoptNode(c); document.body.append(c); there.push(read(c).join() === BLOCKED, c.getContext('2d') === y); c.remove(); return there.join()"));
        assert_eq!(got, "true,true,true,true,true", "{target}");
    }
    // A copy of a tainted canvas has no pixels.
    assert_eq!(eval(&mut h, "const c = make(); c.getContext('2d').drawImage(image('far'), 0, 0); const copy = c.cloneNode(true), other = document.importNode(c, true); return [read(copy).join(), read(other).join()].join(' ')"), "0,0,0,0,data:image/png,blob 0,0,0,0,data:image/png,blob");
    // The image of the other origin in each kind of document: no draw of it gives a clean canvas with pixels.
    for target in ["new DOMParser().parseFromString('<body></body>', 'text/html')", "document.implementation.createHTMLDocument('')", "frames[0].document", "image('t').content"] {
        let got = eval(&mut h, &format!("const i = image('far').cloneNode(), d = {target}; (d.body || d).appendChild(i); const moved = drawn(i); const made = (d.ownerDocument || d).createElement('img'); made.src = '{B}/red.png'; return [moved, drawn(made)].join(' ')"));
        for part in got.split(' ') {
            assert!(part == "SecurityError,SecurityError,SecurityError" || part == "0,0,0,0,data:image/png,blob", "{target}: {got}");
        }
    }
    settle(&mut h);
    // The frame goes to the other origin. The nodes that the page kept do not become clean.
    h.net.respond("GET", &format!("{B}/next"), ScriptedResponse::html(&format!("<!doctype html><body><img id=far src='{B}/red.png'></body>")));
    eval(&mut h, &format!("const d = frames[0].document; globalThis.kept = d.createElement('img'); kept.src = '{B}/red.png'; d.body.append(kept); globalThis.keptCanvas = d.createElement('canvas'); d.body.append(keptCanvas); return 1"));
    settle(&mut h);
    assert_eq!(eval(&mut h, "keptCanvas.getContext('2d').drawImage(kept, 0, 0); return [drawn(kept), read(keptCanvas).join()].join(' ')"), "SecurityError,SecurityError,SecurityError SecurityError,SecurityError,SecurityError");
    eval(&mut h, &format!("document.getElementById('f').src = '{B}/next'; return 1"));
    settle(&mut h);
    let got = eval(&mut h, "return [drawn(kept), read(keptCanvas).join(), name(() => frames[0].document.getElementById('far'))].join(' ')");
    let parts: Vec<&str> = got.split(' ').collect();
    assert!(parts[0] == "SecurityError,SecurityError,SecurityError" || parts[0] == "0,0,0,0,data:image/png,blob", "{got}");
    assert_eq!(parts[1], "SecurityError,SecurityError,SecurityError", "{got}");
    assert!(parts[2] == "SecurityError" || parts[2] == "TypeError", "{got}");
}

#[test]
fn an_image_in_a_shadow_tree_has_its_flag() {
    let mut h = page(&format!("<div id=host></div><img id=far src='{B}/red.png'>"), &[(&format!("{B}/red.png"), red()), (&format!("{A}/red.png"), red())]);
    eval(&mut h, &format!("const root = image('host').attachShadow({{ mode: 'closed' }}); root.innerHTML = \"<img id=far src='{B}/red.png'><img id=own src='/red.png'><canvas id=k width=4 height=4></canvas>\"; globalThis.root = root; return 1"));
    settle(&mut h);
    assert_eq!(eval(&mut h, "const far = root.getElementById('far'), own = root.getElementById('own'), k = root.getElementById('k'); k.getContext('2d').drawImage(far, 0, 0); return [drawn(far), drawn(own) === CLEAN, read(k).join(), drawn(k)].join(' ')"), "SecurityError,SecurityError,SecurityError true SecurityError,SecurityError,SecurityError SecurityError,SecurityError,SecurityError");
}

#[test]
fn a_script_does_not_get_the_bytes_of_the_image_in_another_way() {
    let mut h = two_images();
    // `fetch` and `XMLHttpRequest` without CORS give no bytes, so a script makes no `blob:` or `data:` URL of them.
    eval(
        &mut h,
        &format!(
            "globalThis.got = []; \
             fetch('{B}/red.png').then((r) => r.arrayBuffer()).then((b) => got.push('cors ' + b.byteLength), (e) => got.push('cors ' + e.name)); \
             fetch('{B}/red.png', {{ mode: 'no-cors' }}).then((r) => r.blob()).then((b) => got.push('opaque ' + b.size), (e) => got.push('opaque ' + e.name)); \
             const x = new XMLHttpRequest(); x.open('GET', '{B}/red.png'); x.responseType = 'arraybuffer'; x.onloadend = () => got.push('xhr ' + (x.response ? x.response.byteLength : 0)); x.send(); return 1"
        ),
    );
    settle(&mut h);
    assert_eq!(eval(&mut h, "return got.sort().join()"), "cors TypeError,opaque 0,xhr 0");
    // The members of the image and of the canvas that are not pixels give nothing of the file.
    assert_eq!(eval(&mut h, "const c = make(), y = c.getContext('2d'); y.drawImage(image('far'), 0, 0); y.rect(0, 0, 4, 4); return [y.isPointInPath(1, 1), y.isPointInStroke(1, 1), y.isPointInPath(9, 9), y.measureText('').width, y.getContextAttributes().alpha, typeof y.createImageData(1, 1), y.createImageData(y.createImageData(2, 2)).data.join('')].join()"), "true,false,false,0,true,object,0000000000000000");
    // `toBlob` reads the bitmap in the call. A draw before the callback does not come into the file.
    eval(&mut h, "globalThis.sizes = []; const c = make(), y = c.getContext('2d'); c.toBlob((b) => sizes.push(b.size)); y.drawImage(image('far'), 0, 0); make().toBlob((b) => sizes.push(b.size)); return 1");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return sizes.length === 2 && sizes[0] === sizes[1]"), "true");
    // The context without alpha has the same flag.
    assert_eq!(eval(&mut h, "const c = make(), y = c.getContext('2d', { alpha: false }); y.drawImage(image('far'), 0, 0); return read(c).join()"), "SecurityError,SecurityError,SecurityError");
    // A pattern with a transform, and a pattern that a gradient-free state kept, taint the canvas.
    assert_eq!(eval(&mut h, "const c = make(), y = c.getContext('2d'), p = y.createPattern(image('far'), 'repeat'); p.setTransform(new DOMMatrix([0, 0, 0, 0, 0, 0])); y.fillStyle = p; y.fillRect(0, 0, 4, 4); const flat = read(c).join(); p.setTransform({ a: NaN }); y.fillRect(0, 0, 4, 4); return [flat === BLOCKED || flat === EMPTY, read(c).join() === BLOCKED || read(c).join() === EMPTY].join()"), "true,true");
}

#[test]
fn a_value_that_is_not_an_image_or_a_canvas_is_not_an_image_source() {
    let mut h = page(&format!("<svg id=v width=4 height=4><image href='{B}/red.png' width=4 height=4 /><rect width=4 height=4 fill=red /></svg><div id=bg style='width:4px;height:4px;background:url({B}/red.png)'></div><picture id=p><img id=far src='{B}/red.png'></picture><iframe id=f src='{B}/red.png'></iframe><input id=in type=image src='{B}/red.png'><object id=o data='{B}/red.png'></object>"), &[(&format!("{B}/red.png"), red())]);
    for value in ["image('v')", "image('v').firstElementChild", "image('bg')", "image('p')", "image('f')", "image('in')", "image('o')", "document", "window", "new ImageData(4, 4)", "new Proxy(image('far'), {})", "Object.create(image('far'))", "{ __proto__: HTMLImageElement.prototype }", "document.createElementNS('http://www.w3.org/2000/svg', 'img')", "document.createElementNS('http://www.w3.org/2000/svg', 'canvas')", "null", "undefined", "image('far').src", "frames[0]"] {
        let got = eval(&mut h, &format!("const c = make(), y = c.getContext('2d'); const errors = [name(() => y.drawImage({value}, 0, 0)), name(() => y.createPattern({value}, 'repeat'))].join(); return [errors, read(c).join()].join(' ')"));
        assert_eq!(got, "TypeError,TypeError 0,0,0,0,data:image/png,blob", "{value}");
    }
}

#[test]
fn an_svg_image_of_the_page_brings_no_file_of_another_origin() {
    // The SVG file is of the origin of the page, so a draw of it keeps the canvas clean. Each reference in it
    // goes to the other origin. No reference starts a request, and no pixel of the other file shows.
    let file = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' width='4' height='4'>\
         <style>@import url({B}/red.css); rect {{ fill: url({B}/red.svg#g); background: url({B}/red.png) }}</style>\
         <image href='{B}/red.png' width='4' height='4'/><image xlink:href='{B}/red.png' width='4' height='4'/>\
         <use href='{B}/red.svg#r'/><use xlink:href='{B}/red.svg#r'/><rect width='4' height='4' fill='url({B}/red.svg#g)'/>\
         <rect width='4' height='4' fill='none' filter='url({B}/red.svg#f)' mask='url({B}/red.svg#m)'/>\
         <foreignObject width='4' height='4'><img xmlns='http://www.w3.org/1999/xhtml' src='{B}/red.png'/></foreignObject></svg>"
    );
    let mut h = page("<img id=v src='/refs.svg'>", &[(&format!("{A}/refs.svg"), ScriptedResponse::new(200, "image/svg+xml", file.as_bytes())), (&format!("{B}/red.png"), red())]);
    let got = eval(&mut h, "const v = image('v'), c = make(), y = c.getContext('2d'); y.drawImage(v, 0, 0); const d = Array.from(y.getImageData(0, 0, 4, 4).data); let red = 0; for (let i = 0; i < d.length; i += 4) if (d[i] > 200 && d[i + 1] < 50 && d[i + 3] > 200) red++; return [v.naturalWidth, red, c.toDataURL().slice(0, 14)].join()");
    assert_eq!(got, "4,0,data:image/png");
    let far: Vec<String> = h.net.requests().into_iter().map(|r| r.url).filter(|u| u.starts_with(B)).collect();
    assert!(far.is_empty(), "{far:?}");
}

#[test]
fn the_file_of_a_canvas_has_each_pixel_of_the_canvas() {
    let mut h = two_images();
    h.page.set_step_budget(0);
    // Pixels without a pattern, rows that repeat, and one color: the page decodes the file to the same pixels.
    // The pixels are opaque: a draw of an image keeps each byte of an opaque pixel.
    for (w, hh, kind) in [(97, 53, "noise"), (300, 40, "rows"), (64, 64, "flat"), (1, 1, "noise"), (700, 3, "noise"), (3, 700, "rows")] {
        let got = eval(&mut h, &format!("const c = make({w}, {hh}), y = c.getContext('2d'), d = y.createImageData({w}, {hh}); let seed = 7; for (let i = 0; i < d.data.length; i++) {{ seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0; const row = Math.floor(i / ({w} * 4)); d.data[i] = '{kind}' === 'noise' ? seed >>> 24 : '{kind}' === 'rows' ? (i % ({w} * 4)) * 7 + (row % 3 === 0 ? row : 0) : 99; if (i % 4 === 3) d.data[i] = 255; }} y.putImageData(d, 0, 0); globalThis.want = Array.from(y.getImageData(0, 0, {w}, {hh}).data).join(); globalThis.file = new Image(); file.src = c.toDataURL(); return want.length > 0"));
        assert_eq!(got, "true");
        settle(&mut h);
        let got = eval(&mut h, &format!("const c = make({w}, {hh}), y = c.getContext('2d'); y.drawImage(file, 0, 0); return [file.naturalWidth, file.naturalHeight, Array.from(y.getImageData(0, 0, {w}, {hh}).data).join() === want].join()"));
        assert_eq!(got, format!("{w},{hh},true"), "{kind}");
    }
}

// ---- (b) Panics, calls that do not end, and memory ----

/// The numbers that a script gives to each numeric parameter.
const NUMBERS: &str = "[NaN, Infinity, -Infinity, 0, -0, -1, 1, 0.5, 3, 7.25, 1e-320, 1e-40, -1e-40, 1e10, -1e10, 1e39, -1e39, 1e308, -1e308, 2147483647, 2147483648, -2147483649, 4294967296, 4294967297, 9007199254740992, 16, 100, -100]";

const FUZZ: &str = "
const V = NUMBERS;
let seed = 12345;
function rnd(n) { seed = (Math.imul(seed, 1103515245) + 12345) >>> 0; return (seed >>> 8) % n; }
function v() { return V[rnd(V.length)]; }
// Mostly small numbers, so a part of the calls draws something.
function w() { return rnd(3) === 0 ? v() : rnd(40) - 10 + rnd(4) / 4; }
const names = new Set();
function attempt(f) { try { f(); } catch (e) { names.add(e instanceof Error || e instanceof DOMException ? e.name : 'not an error: ' + e); } }
const source = make(5, 3); source.getContext('2d').fillStyle = '#12345678'; source.getContext('2d').fillRect(1, 0, 3, 3);
const empty = make(3, 3);
function round(pick) {
  const c = make(1 + rnd(20), 1 + rnd(20));
  const y = c.getContext('2d', { alpha: rnd(4) !== 0 });
  const setters = ['lineWidth', 'miterLimit', 'lineDashOffset', 'shadowOffsetX', 'shadowOffsetY', 'shadowBlur', 'globalAlpha'];
  for (let n = rnd(5); n > 0; n--) { const s = setters[rnd(setters.length)]; attempt(() => { y[s] = pick(); }); }
  if (rnd(2)) y.shadowColor = ['red', 'rgba(0,0,255,0.5)', 'transparent'][rnd(3)];
  if (rnd(3) === 0) attempt(() => y.setLineDash([pick(), pick(), pick()].slice(0, 1 + rnd(3))));
  y.lineCap = ['butt', 'round', 'square'][rnd(3)];
  y.lineJoin = ['miter', 'round', 'bevel'][rnd(3)];
  y.globalCompositeOperation = ['source-over', 'copy', 'destination-in', 'xor', 'multiply', 'hue', 'lighter', 'source-in', 'color-dodge', 'soft-light'][rnd(10)];
  y.imageSmoothingEnabled = rnd(2) === 0;
  const transforms = [() => y.scale(pick(), pick()), () => y.rotate(pick()), () => y.translate(pick(), pick()), () => y.transform(pick(), pick(), pick(), pick(), pick(), pick()), () => y.setTransform(pick(), pick(), pick(), pick(), pick(), pick()), () => y.setTransform({ a: pick(), d: pick(), e: pick() })];
  for (let n = rnd(3); n > 0; n--) attempt(transforms[rnd(transforms.length)]);
  const styles = [
    () => { const g = y.createLinearGradient(pick(), pick(), pick(), pick()); g.addColorStop(0, 'red'); g.addColorStop(1, 'blue'); return g; },
    () => { const g = y.createRadialGradient(pick(), pick(), pick(), pick(), pick(), pick()); g.addColorStop(0, 'red'); g.addColorStop(0.5, '#0f08'); g.addColorStop(1, 'blue'); return g; },
    () => { const g = y.createConicGradient(pick(), pick(), pick()); g.addColorStop(0, 'red'); g.addColorStop(1, 'blue'); return g; },
    () => { const p = y.createPattern(source, ['repeat', 'repeat-x', 'repeat-y', 'no-repeat'][rnd(4)]); if (rnd(2)) p.setTransform({ a: pick(), b: pick(), c: pick(), d: pick(), e: pick(), f: pick() }); return p; },
    () => 'rgba(10, 200, 30, 0.7)',
  ];
  attempt(() => { y.fillStyle = styles[rnd(styles.length)](); });
  attempt(() => { y.strokeStyle = styles[rnd(styles.length)](); });
  const path = (t) => [
    () => t.moveTo(pick(), pick()), () => t.lineTo(pick(), pick()), () => t.quadraticCurveTo(pick(), pick(), pick(), pick()),
    () => t.bezierCurveTo(pick(), pick(), pick(), pick(), pick(), pick()), () => t.arcTo(pick(), pick(), pick(), pick(), pick()),
    () => t.arc(pick(), pick(), pick(), pick(), pick(), rnd(2) === 0), () => t.ellipse(pick(), pick(), pick(), pick(), pick(), pick(), pick(), rnd(2) === 0),
    () => t.rect(pick(), pick(), pick(), pick()), () => t.roundRect(pick(), pick(), pick(), pick(), [pick(), { x: pick(), y: pick() }].slice(0, 1 + rnd(2))), () => t.closePath(),
  ];
  const own = path(y), p2 = new Path2D(), other = path(p2);
  for (let n = 1 + rnd(6); n > 0; n--) { attempt(own[rnd(own.length)]); attempt(other[rnd(other.length)]); }
  attempt(() => p2.addPath(new Path2D('M1 1L5 9A3 4 30 1 0 2 2Z'), { a: pick(), d: pick(), f: pick() }));
  const draws = [
    () => y.fill(), () => y.fill('evenodd'), () => y.stroke(), () => y.fill(p2), () => y.stroke(p2), () => y.clip(), () => y.clip(p2, 'evenodd'),
    () => y.fillRect(pick(), pick(), pick(), pick()), () => y.strokeRect(pick(), pick(), pick(), pick()), () => y.clearRect(pick(), pick(), pick(), pick()),
    () => y.isPointInPath(pick(), pick()), () => y.isPointInPath(p2, pick(), pick(), 'evenodd'), () => y.isPointInStroke(pick(), pick()), () => y.isPointInStroke(p2, pick(), pick()),
    () => y.drawImage(source, pick(), pick()), () => y.drawImage(source, pick(), pick(), pick(), pick()), () => y.drawImage(source, pick(), pick(), pick(), pick(), pick(), pick(), pick(), pick()),
    () => y.drawImage(c, pick(), pick()), () => y.drawImage(empty, pick(), pick(), pick(), pick()), () => y.drawImage(image('own'), pick(), pick(), pick(), pick(), pick(), pick(), pick(), pick()),
    () => y.drawImage(image('vector'), pick(), pick(), pick(), pick()), () => y.drawImage(image('dense'), pick(), pick()), () => y.drawImage(image('dense'), pick(), pick(), pick(), pick(), pick(), pick(), pick(), pick()),
    () => y.drawImage(image('thin'), pick(), pick()), () => y.drawImage(image('thin'), pick(), pick(), pick(), pick()), () => y.drawImage(image('thick'), pick(), pick()), () => y.drawImage(image('thick'), pick(), pick(), pick(), pick(), pick(), pick(), pick(), pick()), () => y.createPattern(image('thick'), 'repeat'), () => { y.fillStyle = y.createPattern(image('thin'), 'repeat'); y.fillRect(0, 0, 9, 9); },
    () => y.getImageData(pick(), pick(), pick(), pick()), () => y.createImageData(pick(), pick()), () => new ImageData(pick(), pick()),
    () => y.putImageData(new ImageData(3, 2), pick(), pick()), () => y.putImageData(new ImageData(3, 2), pick(), pick(), pick(), pick(), pick(), pick()),
    () => y.fillText('ab c', pick(), pick()), () => y.strokeText('ab c', pick(), pick(), pick()), () => y.measureText('ab c'),
    () => { y.font = Math.abs(pick()) + 'px serif'; y.letterSpacing = pick() + 'px'; y.wordSpacing = pick() + 'px'; y.fillText('a b', 1, 9); },
    () => c.toDataURL(), () => { c.width = pick(); }, () => { c.height = pick(); }, () => y.save(), () => y.restore(), () => y.reset(),
  ];
  for (let n = 6 + rnd(10); n > 0; n--) attempt(draws[rnd(draws.length)]);
}
";

fn fuzz_page() -> Harness {
    let script = FUZZ.replace("NUMBERS", NUMBERS);
    let svg = ScriptedResponse::new(200, "image/svg+xml", b"<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'><rect width='4' height='4' fill='#ff0000'/></svg>");
    page(&format!("<img id=own src='/red.png'><img id=vector src='/red.svg'><img id=dense srcset='/red.png?d 0.001x'><img id=thin srcset='/red.png?d 1e-45x'><img id=thick srcset='/red.png?d 3e38x'><script>{script}</script>"), &[(&format!("{A}/red.png"), red()), (&format!("{A}/red.png?d"), red()), (&format!("{A}/red.svg"), svg)])
}

#[test]
fn no_number_of_an_argument_stops_the_page() {
    let mut h = fuzz_page();
    h.page.set_step_budget(0);
    let rounds = if cfg!(debug_assertions) { 80 } else { 600 };
    for i in 0..rounds {
        // Rounds with the numbers of the list only, and rounds with mostly small numbers.
        let pick = if i % 2 == 0 { "v" } else { "w" };
        eval(&mut h, &format!("for (let n = 0; n < 10; n++) round({pick}); return 1"));
        h.settle();
    }
    let names = eval(&mut h, "return Array.from(names).sort().join()");
    for name in names.split(',').filter(|n| !n.is_empty()) {
        assert!(["TypeError", "RangeError", "IndexSizeError", "InvalidStateError", "SyntaxError", "NotSupportedError"].contains(&name), "an error of a call has the name {name}");
    }
}

#[test]
fn a_large_blur_and_large_line_numbers_end() {
    let mut h = two_images();
    let start = Instant::now();
    for blur in ["1e3", "1e5", "1e10", "1e20", "1e39", "1e308", "5e-324"] {
        let got = eval(&mut h, &format!("const c = make(20, 20), y = c.getContext('2d'); y.shadowColor = 'red'; y.shadowBlur = {blur}; y.shadowOffsetX = 1; y.fillRect(5, 5, 5, 5); y.globalCompositeOperation = 'copy'; y.fillRect(5, 5, 5, 5); return Array.from(y.getImageData(7, 7, 1, 1).data).length"));
        assert_eq!(got, "4", "{blur}");
    }
    for width in ["1e10", "1e30", "1e39", "1e308", "1e-320", "5e-324"] {
        for style in ["y.lineWidth = N", "y.lineWidth = 2; y.miterLimit = N", "y.lineWidth = 2; y.lineDashOffset = N; y.setLineDash([3, 2])", "y.lineWidth = 2; y.lineDashOffset = -N; y.setLineDash([3, 2])", "y.lineWidth = 2; y.setLineDash([N, N])", "y.lineWidth = 2; y.setLineDash([N, 1])", "y.lineWidth = 2; y.setLineDash([1, N])", "y.lineWidth = N; y.setLineDash([N, N]); y.lineDashOffset = N"] {
            let style = style.replace('N', width);
            let got = eval(&mut h, &format!("const c = make(20, 20), y = c.getContext('2d'); y.lineJoin = 'round'; y.lineCap = 'round'; {style}; y.moveTo(1, 1); y.lineTo(18, 3); y.lineTo(2, 18); y.bezierCurveTo(30, 30, -9, 4, 10, 10); y.closePath(); y.stroke(); y.strokeRect(2, 2, 9, 9); return [y.isPointInStroke(5, 5)].length"));
            assert_eq!(got, "1", "{style}");
        }
    }
    // Dashes of zero, and dashes that are much shorter than the line.
    for dashes in ["[0, 0]", "[0]", "[1e-30, 1e-30]", "[1e-45, 0]", "[0, 1e-45]", "[1e-7, 1e-7]", "[0.001]"] {
        let got = eval(&mut h, &format!("const c = make(400, 400), y = c.getContext('2d'); y.setLineDash({dashes}); y.lineCap = 'round'; y.moveTo(0, 0); y.lineTo(1e7, 1e7); y.lineTo(-1e7, 3); y.arc(200, 200, 1e6, 0, 7); y.stroke(); return y.isPointInStroke(3, 3) !== undefined"));
        assert_eq!(got, "true", "{dashes}");
    }
    eprintln!("the draws with large numbers took {:?}", start.elapsed());
    assert!(start.elapsed().as_secs() < if cfg!(debug_assertions) { 600 } else { 60 }, "the draws took {:?}", start.elapsed());
}

#[test]
fn a_long_path_with_dashes_and_a_long_stack_of_states_end() {
    let mut h = two_images();
    h.page.set_step_budget(0);
    let (segments, saves) = if cfg!(debug_assertions) { (20_000, 20_000) } else { (250_000, 1_000_000) };
    let start = Instant::now();
    // More segments than the limit of a path, with dashes, round joins, and a shadow.
    let got = eval(&mut h, &format!("const c = make(600, 600), y = c.getContext('2d'); for (let i = 0; i < {segments}; i++) y.lineTo((i * 7919) % 600, (i * 104729) % 600); y.setLineDash([2, 1]); y.lineJoin = 'round'; y.lineCap = 'round'; y.lineWidth = 3; y.shadowColor = 'red'; y.shadowBlur = 20; y.stroke(); y.fill('evenodd'); y.clip(); const p = new Path2D(); for (let i = 0; i < {segments}; i++) p.quadraticCurveTo(i % 600, (i * 31) % 600, (i * 17) % 600, i % 599); y.stroke(p); return [y.isPointInStroke(p, 5, 5), y.isPointInPath(p, 5, 5)].length"));
    assert_eq!(got, "2");
    let path_time = start.elapsed();
    // `save()` keeps a bounded number of states, also with a clip and a long font value in each of them.
    let got = eval(&mut h, &format!("const c = make(64, 64), y = c.getContext('2d'); y.rect(0, 0, 9, 9); y.clip(); y.setLineDash(new Array(1000).fill(1)); for (let i = 0; i < {saves}; i++) y.save(); let n = 0; for (let i = 0; i < {saves}; i++) {{ y.lineWidth = 7; y.restore(); if (y.lineWidth !== 7) n++; }} return n"));
    assert_eq!(got, "1024");
    // A Path2D of text with more commands than the limit, and arcs with numbers that are not usual.
    let got = eval(&mut h, "const p = new Path2D('M0 0' + 'l1 1'.repeat(300000)); const q = new Path2D('M0 0A1e308 1e-308 1e308 1 1 5 5A0 0 0 0 0 9 9a1e30 1e30 0 1 1 1e-30 0Q1e39 1e39 -1e39 1e39T1 1e400z'); const c = make(), y = c.getContext('2d'); y.stroke(p); y.fill(q); y.stroke(q); return y.isPointInPath(q, 1, 1) !== undefined");
    assert_eq!(got, "true");
    eprintln!("the long paths took {path_time:?}, all took {:?}", start.elapsed());
    let limit = if cfg!(debug_assertions) { 900 } else { 90 };
    assert!(start.elapsed().as_secs() < limit, "the path took {path_time:?}, all took {:?}", start.elapsed());
}

#[test]
fn the_file_of_the_largest_canvas_ends() {
    if cfg!(debug_assertions) {
        // The debug build needs minutes for 16 million pixels. The release build runs this test.
        return;
    }
    let mut h = two_images();
    h.page.set_step_budget(0);
    let start = Instant::now();
    // A canvas with the largest number of pixels. Gradients, a pattern, and thin lines give pixels that do not compress well.
    let got = eval(
        &mut h,
        "globalThis.big = make(4096, 4096); const y = big.getContext('2d'); const g = y.createConicGradient(0.3, 2000, 2100); for (let i = 0; i <= 100; i++) g.addColorStop(i / 100, `rgb(${(i * 97) % 256}, ${(i * 57) % 256}, ${(i * 31) % 256})`); y.fillStyle = g; y.fillRect(0, 0, 4096, 4096); \
         const r = y.createRadialGradient(1000, 1000, 5, 3000, 2500, 3000); r.addColorStop(0, 'rgba(255, 0, 0, 0.5)'); r.addColorStop(1, 'rgba(0, 20, 255, 0.4)'); y.fillStyle = r; y.fillRect(0, 0, 4096, 4096); \
         const url = big.toDataURL(); return [url.slice(0, 22), url.length > 100000]",
    );
    assert_eq!(got, "[\"data:image/png;base64,\",true]");
    let file_time = start.elapsed();
    // Each operator that changes all pixels, a shadow, and a self draw on the largest canvas.
    let got = eval(&mut h, "const y = big.getContext('2d'); y.globalCompositeOperation = 'copy'; y.fillRect(1, 1, 2, 2); y.globalCompositeOperation = 'source-over'; y.shadowColor = 'blue'; y.shadowBlur = 300; y.fillRect(100, 100, 3800, 3800); y.shadowBlur = 0; y.shadowColor = 'transparent'; y.drawImage(big, 5, 5, 4000, 4000); y.rect(9, 9, 4000, 4000); y.clip(); return y.getImageData(0, 0, 4096, 4096).data.length");
    assert_eq!(got, format!("{}", MAX_PIXELS * 4));
    assert!(h.page.canvas_memory() <= MAX_PAGE_BYTES);
    eprintln!("the file of the largest canvas took {file_time:?}, all took {:?}", start.elapsed());
    assert!(start.elapsed().as_secs() < 120, "the file took {file_time:?}, all took {:?}", start.elapsed());
}

#[test]
fn the_memory_of_the_canvases_has_its_limit_for_each_kind_of_buffer() {
    let mut h = two_images();
    h.page.set_step_budget(0);
    // Patterns of one large canvas: each pattern keeps the pixels of its time, and the limit counts each of them.
    let got = eval(&mut h, "globalThis.keep = []; const c = make(2048, 2048), y = c.getContext('2d'); let errors = 0; for (let i = 0; i < 40; i++) { y.fillRect(i, i, 1, 1); try { keep.push(y.createPattern(c, 'repeat')); } catch (e) { errors++; } } return [keep.length < 20, errors > 0, y.isContextLost()].join()");
    assert!(got.starts_with("true,true"), "{got}");
    assert!(h.page.canvas_memory() <= MAX_PAGE_BYTES, "{}", h.page.canvas_memory());
    // Clipping regions in saved states of many canvases.
    let got = eval(&mut h, "keep.length = 0; const all = []; let lost = 0; for (let i = 0; i < 40; i++) { const c = make(2048, 2048), y = c.getContext('2d'); for (let s = 0; s < 8; s++) { y.save(); y.rect(s, s, 900, 900); y.clip(); } y.fillRect(0, 0, 1, 1); if (y.isContextLost()) lost++; all.push(y); } globalThis.keep = all; return lost > 0");
    assert_eq!(got, "true");
    assert!(h.page.canvas_memory() <= MAX_PAGE_BYTES, "{}", h.page.canvas_memory());
    // The memory of the bitmaps and of the clipping regions comes back when the canvases get a new size.
    let before = h.page.canvas_memory();
    eval(&mut h, "for (const y of keep) y.canvas.width = 1; keep.length = 0; return 1");
    assert!(h.page.canvas_memory() < before, "{} {before}", h.page.canvas_memory());
}

#[test]
fn patterns_that_a_script_dropped_do_not_hold_the_memory_of_the_page() {
    let mut h = two_images();
    h.page.set_step_budget(0);
    // A page makes a pattern of a large canvas for each frame and drops the pattern of the frame before. The
    // collector counts objects, and a pattern is one object with 16 MB: the limit must not stop this page.
    let got = eval(&mut h, "const c = make(2048, 2048), y = c.getContext('2d'), out = make(64, 64), z = out.getContext('2d'); let errors = 0; for (let i = 0; i < 100; i++) { y.fillRect(i % 9, 0, 1, 1); try { z.fillStyle = z.createPattern(c, 'repeat'); z.fillRect(0, 0, 64, 64); } catch (e) { errors++; } } return [errors, y.isContextLost(), z.isContextLost()].join()");
    assert_eq!(got, "0,false,false");
    assert!(h.page.canvas_memory() <= MAX_PAGE_BYTES);
    // The same with one pattern for each task, and with canvases that the script drops.
    eval(&mut h, "globalThis.c = make(2048, 2048); globalThis.y = c.getContext('2d'); globalThis.z = make(64, 64).getContext('2d'); globalThis.errors = 0; return 1");
    for _ in 0..60 {
        eval(&mut h, "y.fillRect(1, 0, 1, 1); try { z.fillStyle = z.createPattern(c, 'repeat'); z.fillRect(0, 0, 64, 64); } catch (e) { errors++; } const t = make(1024, 1024).getContext('2d'); t.fillRect(0, 0, 1, 1); if (t.isContextLost()) errors++; return 1");
        h.settle();
    }
    assert_eq!(eval(&mut h, "return [errors, y.isContextLost(), z.isContextLost()].join()"), "0,false,false");
}

#[test]
fn a_canvas_of_a_document_that_the_page_unloaded_counts_for_the_limit() {
    let mut h = page("<iframe id=f src='/frame'></iframe>", &[(&format!("{A}/frame"), ScriptedResponse::html("<!doctype html><body></body>"))]);
    h.page.set_step_budget(0);
    // The page keeps the window and the document of a frame, and it removes the frame. The canvases that the
    // old document makes, and their patterns, are in the memory of the page.
    let got = eval(&mut h, "const f = image('f'), w = f.contentWindow, d = f.contentDocument; f.remove(); globalThis.keep = []; let lost = 0; for (let i = 0; i < 40; i++) { const c = d.createElement('canvas'); c.width = 2048; c.height = 2048; const y = w.HTMLCanvasElement.prototype.getContext.call(c, '2d'); if (!y) { lost++; continue; } y.fillRect(0, 0, 1, 1); let p = null; try { p = y.createPattern(c, 'repeat'); y.fillRect(1, 1, 1, 1); } catch (e) {} if (y.isContextLost()) lost++; keep.push(y, p); } return lost > 0");
    assert_eq!(got, "true", "40 bitmaps of 16 MB and 40 patterns are more than the limit of {MAX_PAGE_BYTES} bytes");
    assert!(h.page.canvas_memory() <= MAX_PAGE_BYTES);
    assert!(h.page.canvas_memory() >= MAX_PAGE_BYTES / 2, "the limit counts the bitmaps: {}", h.page.canvas_memory());
}

#[test]
fn the_step_budget_of_a_task_stops_a_script_that_only_draws() {
    // The defect: the step budget of a task (`Page::set_step_budget`) counts interpreter steps only. A draw on
    // a canvas is one step, and it can change 16 million pixels: measured 1.25 s for each `fillRect` of this
    // test in a release build. The default budget of 200 000 000 steps thus permits a task that does not end
    // in a useful time. The matcher of RegExp adds its work to `Vm::steps` (`builtins/regexp.rs`,
    // `run_matcher`); the draws, `getImageData`, `putImageData`, `toDataURL`, and `clip` can do the same.
    // The number of pixels for one step needs a measurement with the saved pages of the acceptance run.
    let mut h = two_images();
    // The script has few interpreter steps, and each draw changes 16 million pixels.
    h.page.set_step_budget(200_000);
    eval(&mut h, "globalThis.big = make(4096, 4096); globalThis.y = big.getContext('2d'); const g = y.createConicGradient(0, 2000, 2000); g.addColorStop(0, 'red'); g.addColorStop(1, 'blue'); y.fillStyle = g; y.globalCompositeOperation = 'copy'; y.shadowColor = 'black'; y.shadowBlur = 50; return 1");
    let start = Instant::now();
    let result = h.page.eval("for (let i = 0; i < 40; i++) y.fillRect(0, 0, 4096, 4096); 'all draws ran'");
    let time = start.elapsed();
    assert!(result.is_err() || time.as_secs() < 5, "the task ran {time:?} with a budget of 200000 steps: {result:?}");
}

#[test]
fn a_frame_of_another_origin_does_not_take_the_canvas_memory_of_the_page() {
    // The defect: `Core::canvas_held` is one number for all documents of a page. A frame of another origin
    // that keeps patterns or bitmaps up to `MAX_PAGE_BYTES` makes each later bitmap of the page fail: the
    // context of the page is lost. A limit for each origin (or for each document) stops this.
    let frame = format!("<!doctype html><body>{TOOLS}</body>");
    let mut h = page(&format!("<iframe src='{B}/frame'></iframe>"), &[(&format!("{B}/frame"), ScriptedResponse::html(&frame))]);
    eval_frame(&mut h, 0, "globalThis.keep = []; for (let i = 0; i < 40; i++) { const y = make(2048, 2048).getContext('2d'); y.fillRect(0, 0, 1, 1); keep.push(y); } return 1");
    assert_eq!(eval(&mut h, "const y = make(64, 64).getContext('2d'); y.fillRect(0, 0, 1, 1); return y.isContextLost()"), "false");
}

#[test]
fn image_data_with_data_that_changes_does_not_stop_the_page() {
    let mut h = two_images();
    for case in [
        // A buffer that became shorter, and a buffer that went to another object.
        "const b = new ArrayBuffer(64, { maxByteLength: 64 }), d = new ImageData(new Uint8ClampedArray(b), 4, 4); b.resize(4); y.putImageData(d, 0, 0)",
        "const a = new Uint8ClampedArray(64), d = new ImageData(a, 4, 4); a.buffer.transfer(); y.putImageData(d, 0, 0)",
        "const a = new Uint8ClampedArray(64), d = new ImageData(a, 4, 4); structuredClone(a.buffer, { transfer: [a.buffer] }); y.putImageData(d, 0, 0)",
        // A view of a part of a buffer, and a view whose members a subclass replaced.
        "const d = new ImageData(new Uint8ClampedArray(new ArrayBuffer(80), 16, 64), 4, 4); y.putImageData(d, 0, 0)",
        "class Evil extends Uint8ClampedArray { get byteOffset() { return 1e15; } } y.putImageData(new ImageData(new Evil(64), 4, 4), 0, 0)",
        "class Evil extends Uint8ClampedArray { get byteOffset() { return -8; } } y.putImageData(new ImageData(new Evil(64), 4, 4), 0, 0)",
        "class Evil extends Uint8ClampedArray { get byteOffset() { return NaN; } } y.putImageData(new ImageData(new Evil(64), 4, 4), 0, 0)",
        "class Evil extends Uint8ClampedArray { get buffer() { return new ArrayBuffer(3); } } y.putImageData(new ImageData(new Evil(64), 4, 4), 0, 0)",
        "class Evil extends Uint8ClampedArray { get buffer() { return { byteLength: 64 }; } } y.putImageData(new ImageData(new Evil(64), 4, 4), 0, 0)",
        "class Evil extends Uint8ClampedArray { get length() { return 1 << 30; } } y.putImageData(new ImageData(new Evil(64), 1 << 14, 1 << 14), 0, 0)",
        "class Evil extends Uint8ClampedArray { get length() { return 2 ** 40; } } y.putImageData(new ImageData(new Evil(64), 2 ** 19), 0, 0)",
        "const d = new ImageData(new Uint8ClampedArray(new SharedArrayBuffer(64)), 4, 4); y.putImageData(d, 0, 0)",
        // An object that is not an ImageData.
        "y.putImageData(Object.create(ImageData.prototype), 0, 0)",
        "y.putImageData({ data: new Uint8ClampedArray(64), width: 4, height: 4 }, 0, 0)",
        // The dirty rectangle and the place.
        "y.putImageData(new ImageData(4, 4), -2147483648, -2147483648, -2147483648, -2147483648, 2147483647, 2147483647)",
        "y.putImageData(new ImageData(4, 4), 2147483647, 2147483647, 2147483647, 2147483647, -2147483648, -2147483648)",
        "y.putImageData(new ImageData(4, 4), 1e300, -1e300, 3, 3, 1e300, 1e300)",
        // The rectangle of a read.
        "y.getImageData(-2147483648, -2147483648, 2147483647, 1)",
        "y.getImageData(0, 0, -2147483648, 1)",
        "y.getImageData(2147483647, 2147483647, 4096, 4096).data.length",
        "y.getImageData(-5, -5, 4096, 4096).data.length",
        "y.getImageData(0, 0, 65536, 65536)",
        "y.getImageData(0, 0, 4294967297, 4294967297)",
        "y.getImageData(1e300, 1e300, 1e-300, 0.9)",
        "new ImageData(4294967297, 1)",
        "new ImageData(65536, 65536)",
        "new ImageData(new Uint8ClampedArray(8), 4294967298)",
        "y.createImageData(-2147483648, 1)",
    ] {
        let got = eval(&mut h, &format!("const c = make(), y = c.getContext('2d'); y.fillRect(0, 0, 1, 1); return name(() => {{ {case}; }})"));
        assert!(["no error", "TypeError", "RangeError", "IndexSizeError", "InvalidStateError", "DataCloneError"].contains(&got.as_str()), "{case}: {got}");
    }
    // A read of a rectangle that is partly in the bitmap gives the pixels at their places.
    assert_eq!(eval(&mut h, "const c = make(), y = c.getContext('2d'); y.fillStyle = '#010203'; y.fillRect(0, 0, 1, 1); const d = y.getImageData(-1, -1, 3, 3).data; return [d.length, d[16], d[17], d[18], d[19], d[0]].join()"), "36,1,2,3,255,0");
}

#[test]
fn a_change_of_the_canvas_in_an_argument_does_not_stop_the_page() {
    let mut h = two_images();
    for case in [
        "y.fillRect({ valueOf() { c.width = 1; return 0; } }, 0, 4, 4)",
        "y.drawImage(c, { valueOf() { c.width = 0; return 0; } }, 0)",
        "y.drawImage(c, 0, 0, { valueOf() { c.width = 90000; return 4; } }, 4)",
        "y.drawImage(other, { valueOf() { other.height = 0; return 0; } }, 0, 2, 2, 0, 0, 2, 2)",
        "y.getImageData(0, 0, { valueOf() { c.width = 1; c.height = 1; return 4; } }, 4)",
        "y.putImageData(d, { valueOf() { c.width = 1; d.data.buffer.transfer(); return 0; } }, 0)",
        "y.putImageData(d, 0, 0, 0, 0, { valueOf() { y.reset(); c.height = 2; return 4; } }, 4)",
        "y.setLineDash({ *[Symbol.iterator]() { yield 1; c.width = 2; yield 2; y.setLineDash([5]); yield 3; } }); y.strokeRect(0, 0, 3, 3)",
        "y.setLineDash([{ valueOf() { y.setLineDash([9, 9]); return 1; } }, 2]); y.strokeRect(0, 0, 3, 3)",
        "y.arc(0, 0, { valueOf() { y.beginPath(); y.reset(); return 2; } }, 0, 7); y.fill()",
        "y.fill(new Path2D(), { toString() { c.width = 3; return 'evenodd'; } })",
        "y.isPointInPath({ valueOf() { c.width = 0; return 1; } }, 1)",
        "y.fillText({ toString() { c.width = 0; y.font = '99px x'; return 'abc'; } }, 0, 3)",
        "y.createPattern(other, { toString() { other.width = 0; return 'repeat'; } })",
        "y.createPattern(c, 'repeat').setTransform({ get a() { c.width = 1; return 2; } })",
        "const g = y.createLinearGradient(0, 0, 4, 4); g.addColorStop({ valueOf() { for (let i = 0; i < 2000; i++) g.addColorStop(0.5, 'red'); return 0.1; } }, 'blue'); y.fillStyle = g; y.fillRect(0, 0, 4, 4)",
        "y.fillStyle = { toString() { c.width = 9; return 'currentColor'; } }; y.fillRect(0, 0, 4, 4)",
        "y.font = { toString() { c.remove(); return '2em serif'; } }; y.fillText('a', 0, 3)",
        "c.toBlob(() => { c.width = 0; }); c.width = 1",
        "y.roundRect(0, 0, 4, 4, { *[Symbol.iterator]() { c.width = 1; yield 1; yield { get x() { y.reset(); return 1; }, y: 1 }; } }); y.fill()",
        "y.drawImage(image('own'), { valueOf() { image('own').remove(); image('own2'); return 0; } }, 0)",
    ] {
        let got = eval(&mut h, &format!("const c = make(), y = c.getContext('2d'), other = make(), d = new ImageData(4, 4); document.body.append(c); other.getContext('2d').fillRect(0, 0, 2, 2); y.fillRect(0, 0, 1, 1); const got = name(() => {{ {case}; }}); c.remove(); return got"));
        assert!(["no error", "TypeError", "RangeError", "IndexSizeError", "InvalidStateError"].contains(&got.as_str()), "{case}: {got}");
        settle(&mut h);
    }
}

#[test]
fn a_context_and_its_canvas_keep_each_other() {
    let mut h = two_images();
    h.page.set_step_budget(0);
    // The context alone: the canvas, the bitmap, and the styles stay. The canvas alone: the context stays.
    eval(&mut h, "globalThis.alone = (() => { const c = make(), y = c.getContext('2d'); y.fillStyle = y.createPattern(image('own'), 'repeat'); y.save(); y.strokeStyle = y.createLinearGradient(0, 0, 4, 0); y.strokeStyle.addColorStop(0, '#00ff00'); y.fillRect(0, 0, 4, 4); return y; })(); globalThis.bare = (() => { const c = make(), y = c.getContext('2d'); y.fillStyle = '#0000ff'; y.fillRect(0, 0, 4, 4); y.drawImage(image('far'), 9, 9); y.mark = 7; return c; })(); return 1");
    // Garbage, so the collector runs.
    for _ in 0..3 {
        eval(&mut h, "let junk = []; for (let i = 0; i < 20000; i++) junk.push({ i, c: i % 500 === 0 ? make().getContext('2d') : null, p: new Path2D() }); junk = null; return 1");
        settle(&mut h);
    }
    assert_eq!(eval(&mut h, "const y = alone, c = y.canvas; y.lineWidth = 4; y.strokeRect(0, 0, 4, 4); y.restore(); y.fillRect(1, 1, 1, 1); return [c.getContext('2d') === y, Array.from(y.getImageData(1, 1, 1, 1).data).join(), Array.from(y.getImageData(0, 0, 1, 1).data).join(), y.fillStyle instanceof CanvasPattern].join(' ')"), "true 255,0,0,255 0,255,0,255 true");
    assert_eq!(eval(&mut h, "const y = bare.getContext('2d'); return [y.mark, y.canvas === bare, read(bare).join()].join(' ')"), "7 true SecurityError,SecurityError,SecurityError");
}

/// A Text interface whose outlines and numbers a test sets.
struct HostileText {
    inner: FixedText,
    outline: Rc<RefCell<Option<Vec<OutlineCommand>>>>,
    width: Rc<RefCell<Option<f32>>>,
}

impl TextHost for HostileText {
    fn font(&mut self, query: &FontQuery) -> FontId {
        self.inner.font(query)
    }
    fn metrics(&mut self, font: FontId, size: f32) -> FontMetrics {
        let mut m = self.inner.metrics(font, size);
        if let Some(w) = *self.width.borrow() {
            (m.ascent, m.descent) = (w, -w);
        }
        m
    }
    fn measure(&mut self, font: FontId, size: f32, text: &str) -> f32 {
        self.width.borrow().unwrap_or_else(|| self.inner.measure(font, size, text))
    }
    fn outline(&mut self, _: FontId, _: f32, _: &str, _: f32, _: f32) -> Option<Vec<OutlineCommand>> {
        self.outline.borrow().clone()
    }
}

#[test]
fn outlines_and_numbers_of_a_host_that_are_not_usual_do_not_stop_the_page() {
    use OutlineCommand::{Close, CurveTo, LineTo, MoveTo, QuadTo};
    let outline = Rc::new(RefCell::new(None));
    let width = Rc::new(RefCell::new(None));
    let mut h = empty();
    let hosts = Hosts { text: Box::new(HostileText { inner: FixedText::new(), outline: outline.clone(), width: width.clone() }), network: Box::new(h.net.clone()), clock: Box::new(h.clock.clone()), entropy: Box::new(TestEntropy::new()) };
    h.page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    open(&mut h, "<canvas id=c width=40 height=40></canvas>", &[]);
    // The longest outline has 400 000 commands, and one task draws it 36 times: that work is more than the
    // step budget of a task. This test is about the values of the host, so it has no budget.
    h.page.set_step_budget(0);
    let (nan, inf, max) = (f32::NAN, f32::INFINITY, f32::MAX);
    let mut long = vec![MoveTo(0.0, 0.0)];
    long.extend((0..if cfg!(debug_assertions) { 5_000 } else { 400_000 }).map(|i| if i % 3 == 0 { CurveTo(i as f32, 1.0, 2.0, i as f32, 5.0, 5.0) } else { LineTo((i % 40) as f32, (i % 37) as f32) }));
    let outlines: Vec<Option<Vec<OutlineCommand>>> = vec![
        None,
        Some(vec![]),
        Some(vec![Close, Close, Close]),
        Some(vec![LineTo(3.0, 3.0), QuadTo(1.0, 1.0, 2.0, 9.0), Close, CurveTo(0.0, 0.0, 1.0, 1.0, 2.0, 2.0)]),
        Some(vec![MoveTo(nan, nan), LineTo(nan, 1.0), LineTo(1.0, nan), QuadTo(nan, nan, nan, nan), CurveTo(nan, 0.0, nan, 0.0, nan, 0.0), Close]),
        Some(vec![MoveTo(inf, -inf), LineTo(-inf, inf), QuadTo(inf, inf, -inf, -inf), CurveTo(inf, 0.0, 0.0, -inf, inf, inf), Close]),
        Some(vec![MoveTo(max, max), LineTo(-max, max), QuadTo(max, -max, -max, -max), CurveTo(max, max, -max, -max, max, -max), Close, MoveTo(1.0, 1.0), LineTo(30.0, 1.0), LineTo(30.0, 30.0), Close]),
        Some(vec![MoveTo(1e-40, 1e-40), LineTo(1e-45, 5.0), CurveTo(1e30, 1e30, -1e30, 1e30, 0.0, 0.0), Close]),
        Some(long),
    ];
    let widths = [None, Some(nan), Some(inf), Some(-inf), Some(-5.0), Some(0.0), Some(max), Some(1e-45)];
    for (i, o) in outlines.iter().enumerate() {
        for w in widths {
            *outline.borrow_mut() = o.clone();
            *width.borrow_mut() = w;
            let got = eval(
                &mut h,
                "const y = image('c').getContext('2d'); y.reset(); y.lineWidth = 3; y.setLineDash([2, 1]); y.shadowColor = 'red'; y.shadowBlur = 3; let n = 0; \
                 for (const align of ['start', 'end', 'center']) for (const base of ['top', 'middle', 'alphabetic', 'bottom']) { y.textAlign = align; y.textBaseline = base; y.fillText('ab c', 5, 20); y.strokeText('ab c', 5, 20, 7); y.fillText('ab', 5, 20, 1e-300); const m = y.measureText('ab c'); n += Object.keys(Object.getPrototypeOf(m)).map((k) => typeof m[k]).filter((t) => t === 'number').length; } \
                 return [n, y.getImageData(0, 0, 40, 40).data.length].join()",
            );
            assert_eq!(got, "144,6400", "the outline {i} with the width {w:?}");
            h.settle();
        }
    }
}

// ---- (c) An object of another origin ----

#[test]
fn a_canvas_api_gives_no_object_of_another_origin() {
    let frame = format!("<!doctype html><body>{TOOLS}<canvas id=k width=4 height=4></canvas><img id=i src='/red.png'><script>var k = document.getElementById('k'), ky = k.getContext('2d'); ky.fillStyle = 'red'; ky.fillRect(0, 0, 4, 4); var pattern = ky.createPattern(k, 'repeat'), gradient = ky.createLinearGradient(0, 0, 1, 1), path = new Path2D(), data = ky.getImageData(0, 0, 1, 1);</script></body>");
    let mut h = page(&format!("<canvas id=mine width=4 height=4></canvas><iframe id=f src='{B}/frame'></iframe><iframe id=s sandbox='allow-scripts allow-same-origin' src='{B}/frame'></iframe>"), &[(&format!("{B}/frame"), ScriptedResponse::html(&frame)), (&format!("{B}/red.png"), red())]);
    // The page reaches no object of the canvas of the frame through the window of the frame.
    for attempt in ["frames[0].ky", "frames[0].pattern", "frames[0].gradient", "frames[0].path", "frames[0].data", "frames[1].k", "frames[0].Path2D", "frames[0].ImageData", "frames[0].DOMMatrix", "document.getElementById('f').contentWindow.ky.canvas", "document.getElementById('s').contentDocument.getElementById('k')"] {
        let got = eval(&mut h, &format!("try {{ const v = {attempt}; return v === undefined || v === null ? 'nothing' : 'got ' + typeof v; }} catch (e) {{ return e.name; }}"));
        assert!(got == "nothing" || got == "SecurityError" || got == "TypeError", "{attempt}: {got}");
    }
    // The members of the canvas objects of the page give objects of the page only.
    assert_eq!(
        eval(&mut h, "const c = image('mine'), y = c.getContext('2d'); const m = y.getTransform(), d = y.getImageData(0, 0, 1, 1), t = y.measureText('a'); return [y.canvas === c, m instanceof DOMMatrix, d instanceof ImageData, d.data instanceof Uint8ClampedArray, t instanceof TextMetrics, Object.getPrototypeOf(y) === CanvasRenderingContext2D.prototype, y.canvas.ownerDocument === document].join()"),
        "true,true,true,true,true,true,true"
    );
    // A message to the frame does not carry a canvas object.
    for value in ["image('mine')", "image('mine').getContext('2d')", "image('mine').getContext('2d').createPattern(image('mine'), 'repeat')", "new Path2D()", "image('mine').getContext('2d').createLinearGradient(0, 0, 1, 1)"] {
        let got = eval(&mut h, &format!("return name(() => frames[0].postMessage({value}, '*'))"));
        assert_eq!(got, "DataCloneError", "{value}");
    }
    // The frame does not reach the canvas of the page.
    for attempt in ["parent.mine", "top.document", "parent.image", "frameElement"] {
        let got = eval_frame(&mut h, 0, &format!("try {{ const v = {attempt}; return v === undefined || v === null ? 'nothing' : 'got ' + typeof v; }} catch (e) {{ return e.name; }}"));
        assert!(got == "nothing" || got == "SecurityError", "{attempt}: {got}");
    }
    // The two frames of b.test have one origin, so they share their canvases. The page stays outside.
    assert_eq!(eval_frame(&mut h, 0, "return read(parent.frames[1].k).join() === CLEAN"), "true");
}
