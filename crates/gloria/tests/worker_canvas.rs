//! The canvas of a dedicated worker: `OffscreenCanvas`, `ImageBitmap`, `createImageBitmap`, the messages with
//! bitmaps and canvases, the placeholder of a `canvas` element, and the font set of a worker.

mod common;
mod workers;

use common::{Harness, ORIGIN};
use gloria::host::{FixedText, ManualClock, ScriptedNetwork, ScriptedResponse, TestEntropy};
use gloria::page::{Hosts, Page, Viewport};
use gloria::paint::{DisplayItem, ImageId};
use workers::{ask, errors, eval, eval_worker, json, run, script, EVAL};

/// The functions of the script of a worker in these tests.
const TOOLS: &str = "
function px(g, x, y) { return Array.from(g.getImageData(x, y, 1, 1).data).join(); }
function at(source, x, y) { const g = new OffscreenCanvas(8, 8).getContext('2d'); g.drawImage(source, 0, 0); return px(g, x, y); }
function filled(width, height, color) { const o = new OffscreenCanvas(width, height); const g = o.getContext('2d'); g.fillStyle = color; g.fillRect(0, 0, width, height); return o; }
function names(list) { return list.map((f) => { try { f(); return 'ok'; } catch (e) { return e.name; } }).join(); }
";

/// A page with the worker `w`, whose script has `TOOLS` and evaluates the text of each message.
fn start(body: &str) -> Harness {
    let mut h = workers::harness(&format!("<!doctype html><title>t</title><style>body {{ margin: 0 }}</style><body>{body}<script>{TOOLS}</script></body>"));
    h.net.respond("GET", &format!("{ORIGIN}/eval.js"), script(&format!("{TOOLS}{EVAL}")));
    eval(&mut h, "globalThis.answer = undefined; globalThis.w = new Worker('/eval.js'); w.onmessage = (e) => { answer = e.data; }; 0");
    h
}

fn images(h: &Harness) -> Vec<ImageId> {
    h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Image { image, .. } = i { Some(*image) } else { None }).collect()
}

fn pixel(h: &Harness, id: ImageId, x: u32, y: u32) -> [u8; 4] {
    let image = h.page.image(id).expect("the page has the image of the display list");
    let at = ((y * image.width + x) * 4) as usize;
    image.rgba[at..at + 4].try_into().unwrap()
}

#[test]
fn a_worker_draws_into_an_offscreen_canvas() {
    let mut h = start("");
    assert_eq!(
        ask(&mut h, "const o = new OffscreenCanvas(4, 4); const g = o.getContext('2d'); g.fillStyle = '#f00'; g.fillRect(0, 0, 2, 4);
          const grad = g.createLinearGradient(0, 0, 4, 0); grad.addColorStop(0, '#00f'); grad.addColorStop(1, '#00f');
          g.fillStyle = grad; g.beginPath(); g.rect(2, 0, 1, 4); g.fill(new Path2D('M3 0h1v4h-1z'));
          [g instanceof OffscreenCanvasRenderingContext2D, g.canvas === o, px(g, 0, 0), px(g, 2, 0), px(g, 3, 3), g.getTransform() instanceof DOMMatrix, new ImageData(1, 1).data.length,
           typeof g.measureText('ab').width, g.font, o.getContext('webgl'), typeof HTMLCanvasElement, typeof CanvasRenderingContext2D].join(' ')"),
        r#""true true 255,0,0,255 0,0,0,0 0,0,255,255 true 4 number 10px sans-serif  undefined undefined""#
    );
    // `currentColor` is black, and a relative length is relative to the default font.
    assert_eq!(ask(&mut h, "const g = new OffscreenCanvas(1, 1).getContext('2d'); g.fillStyle = 'currentColor'; g.font = '2em serif'; g.letterSpacing = '1em'; [g.fillStyle, g.font, g.letterSpacing].join()"), r##""#000000,20px serif,20px""##);
    assert_eq!(ask(&mut h, "filled(3, 2, '#0f0').convertToBlob().then((b) => createImageBitmap(b)).then((b) => [b.width, b.height, at(b, 2, 1)].join(' '))"), r#""3 2 0,255,0,255""#);
    assert_eq!(
        ask(&mut h, "Promise.all([createImageBitmap(filled(2, 2, '#00f'), 0, 0, 1, 1), createImageBitmap(new ImageData(new Uint8ClampedArray([1, 2, 3, 255]), 1, 1)), createImageBitmap(new Blob(['x'])).catch((e) => e.name)])
          .then(([a, b, c]) => [a.width, at(a, 0, 0), at(b, 0, 0), c].join(' '))"),
        r#""1 0,0,255,255 1,2,3,255 InvalidStateError""#
    );
    assert_eq!(ask(&mut h, "const o = new OffscreenCanvas(2, 2); const r = o.getContext('bitmaprenderer'); r.transferFromImageBitmap(filled(2, 2, '#f0f').transferToImageBitmap()); [r instanceof ImageBitmapRenderingContext, at(o, 1, 1)].join(' ')"), r#""true 255,0,255,255""#);
    assert!(errors(&mut h).is_empty());
}

#[test]
fn a_bitmap_goes_between_a_page_and_a_worker() {
    let mut h = start("");
    // From the worker: a clone keeps the bitmap, a transfer closes it.
    eval(&mut h, "globalThis.got = []; w.onmessage = (e) => { got.push(e.data); }; w.postMessage(`const b = filled(2, 2, '#f00').transferToImageBitmap(); postMessage({ b }); const kept = b.width; postMessage({ b, kept }, [b]); globalThis.sent = b; 0`); 0");
    run(&mut h);
    assert_eq!(json(&mut h, "[got.length, got[0].b instanceof ImageBitmap, got[0].b !== got[1].b, got[0].b.width, got[1].b.height, got[1].kept, at(got[0].b, 1, 1), at(got[1].b, 1, 1)]"), r#"[3,true,true,2,2,2,"255,0,0,255","255,0,0,255"]"#);
    eval(&mut h, "w.onmessage = (e) => { answer = e.data; }; 0");
    assert_eq!(ask(&mut h, "sent.width"), "0");
    // To the worker.
    eval(&mut h, "globalThis.b = filled(3, 1, '#00f').transferToImageBitmap(); w.postMessage(`onmessage = (e) => { postMessage([e.data instanceof ImageBitmap, e.data.width, e.data.height, at(e.data, 2, 0)]); }; undefined`); 0");
    eval(&mut h, "w.postMessage(b); 0");
    assert_eq!(json(&mut h, "[answer, b.width]"), r#"[[true,3,1,"0,0,255,255"],3]"#);
    eval(&mut h, "w.postMessage(b, [b]); 0");
    assert_eq!(json(&mut h, "[answer, b.width]"), r#"[[true,3,1,"0,0,255,255"],0]"#);
    // A closed bitmap does not go.
    assert_eq!(json(&mut h, "names([() => w.postMessage(b), () => w.postMessage(1, [b])])"), r#""DataCloneError,DataCloneError""#);
    assert!(errors(&mut h).is_empty());
}

#[test]
fn a_bitmap_goes_through_a_message_port_and_a_broadcast_channel_refuses_nothing() {
    let mut h = start("");
    eval(&mut h, "const ch = new MessageChannel(); ch.port1.onmessage = (e) => { answer = [e.data.width, at(e.data, 0, 0)]; }; w.postMessage(`onmessage = (e) => { e.data.postMessage(filled(1, 1, '#0f0').transferToImageBitmap()); }; undefined`); globalThis.port = ch.port2; 0");
    eval(&mut h, "w.postMessage(port, [port]); 0");
    run(&mut h);
    assert_eq!(json(&mut h, "answer"), r#"[1,"0,255,0,255"]"#);
    // A channel takes a bitmap, and it takes no canvas (a channel has no transfer).
    eval(&mut h, "globalThis.got = []; const a = new BroadcastChannel('c'), b = new BroadcastChannel('c'); b.onmessage = (e) => got.push(e.data.width); a.postMessage(filled(5, 1, '#000').transferToImageBitmap()); globalThis.refused = names([() => a.postMessage(new OffscreenCanvas(1, 1))]); 0");
    run(&mut h);
    assert_eq!(json(&mut h, "[got, refused]"), r#"[[5],"DataCloneError"]"#);
}

#[test]
fn a_placeholder_shows_the_frames_of_a_worker() {
    let mut h = start("<canvas id=c width=6 height=4 style='display:block'></canvas>");
    eval(&mut h, "w.postMessage(`onmessage = (e) => { globalThis.o = e.data.canvas; globalThis.g = o.getContext('2d'); g.fillStyle = '#f00'; g.fillRect(0, 0, 6, 4); postMessage([o instanceof OffscreenCanvas, o.width, o.height]); onmessage = (e) => postMessage((0, eval)(e.data)); }; undefined`); 0");
    eval(&mut h, "const o = document.getElementById('c').transferControlToOffscreen(); w.postMessage({ canvas: o }, [o]); globalThis.moved = [o.width, o.height]; 0");
    assert_eq!(json(&mut h, "[answer, moved]"), "[[true,6,4],[0,0]]");
    let first = images(&h);
    assert_eq!(first.len(), 1);
    assert_eq!(pixel(&h, first[0], 5, 3), [255, 0, 0, 255]);
    // The page reads the frame, and the canvas has no context of the page.
    assert_eq!(json(&mut h, "[at(document.getElementById('c'), 0, 0), names([() => document.getElementById('c').getContext('2d')])]"), r#"["255,0,0,255","InvalidStateError"]"#);
    run(&mut h);
    // The next frame: a draw in a timer of the worker asks the page for paint only.
    let layout = h.page.dump_layout();
    eval(&mut h, "w.postMessage(`setTimeout(() => { g.fillStyle = '#00f'; g.fillRect(0, 0, 3, 4); }, 10); 1`); 0");
    h.clock.advance(20.0);
    run(&mut h);
    let second = images(&h);
    assert_ne!(second[0], first[0]);
    assert_eq!((pixel(&h, second[0], 0, 0), pixel(&h, second[0], 5, 3)), ([0, 0, 255, 255], [255, 0, 0, 255]));
    assert_eq!(h.page.dump_layout(), layout);
    // A new size of the canvas of the worker gives a frame with that size.
    eval(&mut h, "w.postMessage(`o.width = 2; g.fillStyle = '#0f0'; g.fillRect(0, 0, 2, 4); 1`); 0");
    let third = images(&h);
    let image = h.page.image(third[0]).unwrap();
    assert_eq!((image.width, image.height, pixel(&h, third[0], 1, 1)), (2, 4, [0, 255, 0, 255]));
    // The worker ends: the canvas keeps its last frame.
    eval(&mut h, "w.terminate(); 0");
    run(&mut h);
    assert_eq!(images(&h), third);
    assert!(errors(&mut h).is_empty());
    h.page.check_incremental().unwrap();
}

#[test]
fn a_frame_comes_at_the_end_of_a_task_of_the_worker() {
    let mut h = start("<canvas id=c width=4 height=4 style='display:block'></canvas>");
    // A loop in the code of `eval` does not suspend, so the worker has a script of its own.
    h.net.respond("GET", &format!("{ORIGIN}/long.js"), script("let g; function spin(n) { let s = 0; for (let i = 0; i < n; i++) s = (s + i * 7) % 1000003; return s; }
      onmessage = (e) => { if (!g) { g = e.data.getContext('2d'); return; } g.fillStyle = '#f00'; g.fillRect(0, 0, 4, 4); const n = spin(e.data); g.fillStyle = '#00f'; g.fillRect(0, 0, 4, 4); postMessage(n); };"));
    eval(&mut h, "w.terminate(); answer = undefined; globalThis.w = new Worker('/long.js'); w.onmessage = (e) => { answer = e.data; }; const o = document.getElementById('c').transferControlToOffscreen(); w.postMessage(o, [o]); 0");
    assert_eq!(images(&h).len(), 0);
    // The task of the worker is longer than a slice: the page runs, and the canvas shows no part of the work.
    h.page.set_worker_budget(20_000, 50_000_000);
    h.page.eval("w.postMessage(300000); 0").unwrap();
    let mut slices = 0;
    for _ in 0..10_000 {
        let pump = h.page.pump();
        if h.page.eval("typeof answer === 'number'").unwrap() == "true" {
            break;
        }
        slices += 1;
        assert!(images(&h).is_empty(), "the canvas shows a part of a task");
        assert!(pump.next_timer.is_some());
    }
    assert!(slices > 5, "{slices}");
    run(&mut h);
    let shown = images(&h);
    assert_eq!(shown.len(), 1);
    assert_eq!(pixel(&h, shown[0], 0, 0), [0, 0, 255, 255]);
}

#[test]
fn the_canvases_of_a_worker_count_for_the_page() {
    let mut h = start("");
    h.page.set_canvas_limit(1024 * 1024);
    let before = h.page.canvas_memory();
    assert_eq!(ask(&mut h, "globalThis.o = filled(100, 50, '#000'); globalThis.b = filled(10, 10, '#000').transferToImageBitmap(); 1"), "1");
    assert_eq!(h.page.canvas_memory() - before, 100 * 50 * 4 + 10 * 10 * 4);
    // The page has no room for a large canvas of the worker: the draws do nothing, and a bitmap fails.
    assert_eq!(ask(&mut h, "const g = new OffscreenCanvas(600, 600).getContext('2d'); g.fillRect(0, 0, 1, 1); createImageBitmap(o, { resizeWidth: 1000, resizeHeight: 1000 }).then(() => 'ok', (e) => [px(g, 0, 0), e.name].join(' '))"), r#""0,0,0,0 InvalidStateError""#);
    // The memory comes back with the worker.
    eval(&mut h, "w.terminate(); 0");
    run(&mut h);
    assert_eq!(h.page.canvas_memory(), before);
}

#[test]
fn a_canvas_goes_to_a_worker_of_a_worker_and_back() {
    let mut h = start("<canvas id=c width=2 height=2 style='display:block'></canvas>");
    h.net.respond("GET", &format!("{ORIGIN}/inner.js"), script("onmessage = (e) => { const o = e.data; postMessage([o.width, o.height], []); postMessage(o, [o]); };"));
    // The worker gives the canvas to its worker, gets it back, and draws.
    eval(&mut h, "w.postMessage(`const inner = new Worker('/inner.js'); const seen = []; inner.onmessage = (e) => { if (Array.isArray(e.data)) { seen.push(e.data.join()); return; } const g = e.data.getContext('2d'); g.fillStyle = '#f0f'; g.fillRect(0, 0, 2, 2); postMessage(seen.concat('drawn')); }; onmessage = (e) => inner.postMessage(e.data, [e.data]); undefined`); 0");
    eval(&mut h, "const o = document.getElementById('c').transferControlToOffscreen(); w.postMessage(o, [o]); 0");
    run(&mut h);
    assert_eq!(json(&mut h, "answer"), r#"["2,2","drawn"]"#);
    let shown = images(&h);
    assert_eq!(shown.len(), 1);
    assert_eq!(pixel(&h, shown[0], 1, 1), [255, 0, 255, 255]);
    assert!(errors(&mut h).is_empty());
}

#[test]
fn a_canvas_that_no_script_gets_goes_away() {
    let mut h = start("<canvas id=c width=2 height=2></canvas>");
    // The worker ends before it gets the message.
    eval(&mut h, "const o = new OffscreenCanvas(3, 3); w.postMessage(o, [o]); w.terminate(); globalThis.moved = o.width; 0");
    run(&mut h);
    assert_eq!(json(&mut h, "moved"), "0");
    // A message that fails takes no canvas.
    eval(&mut h, "globalThis.kept = new OffscreenCanvas(3, 3); globalThis.w2 = new Worker('/eval.js'); globalThis.r = names([() => w2.postMessage({ kept, f() {} }, [kept]), () => w2.postMessage(kept), () => w2.postMessage(kept, [kept, kept])]); 0");
    assert_eq!(json(&mut h, "[r, kept.width]"), r#"["DataCloneError,DataCloneError,DataCloneError",3]"#);
    assert!(errors(&mut h).is_empty());
}

const BLOCKS: &[u8] = include_bytes!("../../gloria-ref/pages/blocks.ttf");

/// A page with a host that adds web fonts, and the worker `w`. The second value reads the fonts of the host.
fn start_with_fonts() -> (Harness, FixedText) {
    let text = FixedText::with_web_fonts();
    let net = ScriptedNetwork::new();
    let clock = ManualClock::new();
    let hosts = Hosts { text: Box::new(text.clone()), network: Box::new(net.clone()), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    net.respond("GET", &format!("{ORIGIN}/blocks.ttf"), ScriptedResponse::new(200, "font/ttf", BLOCKS));
    net.respond("GET", &format!("{ORIGIN}/eval.js"), script(&format!("{TOOLS}{EVAL}")));
    let mut h = Harness { page, net, clock };
    h.page.load_html("<!doctype html><title>t</title><body><span id=t style='font: 20px Blocks'>abcd</span></body>", &format!("{ORIGIN}/"));
    h.settle();
    eval(&mut h, "globalThis.answer = undefined; globalThis.w = new Worker('/eval.js'); w.onmessage = (e) => { answer = e.data; }; 0");
    (h, text)
}

#[test]
fn a_worker_has_a_font_set_for_the_text_of_its_canvases() {
    let (mut h, text) = start_with_fonts();
    assert_eq!(
        ask(&mut h, "[fonts instanceof FontFaceSet, self.fonts === fonts, fonts.size, fonts.status, typeof FontFace, typeof FontFaceSetLoadEvent, names([() => Object.getOwnPropertyDescriptor(WorkerGlobalScope.prototype, 'fonts').get.call({})])].join(' ')"),
        r#""true true 0 loaded function function TypeError""#
    );
    // A character is 0.5 em wide in the font of the host and 1 em wide in a web font.
    let width = "(() => { const g = new OffscreenCanvas(1, 1).getContext('2d'); g.font = '20px Blocks'; return g.measureText('abcd').width; })()";
    assert_eq!(ask(&mut h, width), "40");
    // A face from a URL: the worker loads the file.
    assert_eq!(
        ask(&mut h, "globalThis.events = []; fonts.onloading = () => events.push('loading'); fonts.onloadingdone = (e) => events.push('done ' + e.fontfaces.length);
          globalThis.face = new FontFace('Blocks', 'url(/blocks.ttf)'); fonts.add(face); [face.status, fonts.size, fonts.check('20px Blocks')].join(' ')"),
        r#""unloaded 1 false""#
    );
    assert_eq!(ask(&mut h, &format!("face.load().then((f) => [f === face, face.status, fonts.status, fonts.check('20px Blocks'), {width}].join(' '))")), r#""true loaded loaded true 80""#);
    assert_eq!(ask(&mut h, "fonts.ready.then(() => events.join())"), r#""loading,done 1""#);
    assert_eq!(text.web_fonts().len(), 1);
    assert!(h.net.take_requests().iter().any(|r| r.url.ends_with("/blocks.ttf")));
    // The font of the worker is not a font of the document, and the font goes away with the face.
    assert_eq!(h.rect("t").width, 40.0);
    assert_eq!(ask(&mut h, &format!("fonts.delete(face); [fonts.size, {width}].join(' ')")), r#""0 40""#);
    // A face from bytes.
    assert_eq!(ask(&mut h, &format!("fetch('/blocks.ttf').then((r) => r.arrayBuffer()).then((bytes) => {{ const f = new FontFace('Blocks', bytes); fonts.add(f); return [f.status, {width}].join(' '); }})")), r#""loaded 80""#);
    // A file that does not come.
    assert_eq!(ask(&mut h, "new FontFace('None', 'url(/none.ttf)').load().then(() => 'ok', (e) => e.name)"), r#""NetworkError""#);
    // The fonts of the worker go away with the worker.
    eval(&mut h, "w.terminate(); 0");
    run(&mut h);
    h.page.eval("document.body.append('x'); 0").unwrap();
    h.settle();
    assert_eq!(text.web_fonts().len(), 0);
}
