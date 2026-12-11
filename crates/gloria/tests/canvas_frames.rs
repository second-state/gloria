//! The memory of the canvases of a page with frames (`gloria::canvas::Budget`).
//!
//! A document whose origin is not the origin of the document of the page is a foreign document. The canvases of
//! all foreign documents together hold at most one half of the limit of the page.
//!
//! The page is at `http://a.test`. The other origin is `http://b.test`. One bitmap of 2048 by 2048 pixels has
//! 16 MiB: the limit of the page is 16 such bitmaps, and the half is 8.

mod common;

use common::{empty, Harness};
use gloria::canvas::MAX_PAGE_BYTES;
use gloria::host::ScriptedResponse;

const A: &str = "http://a.test";
const B: &str = "http://b.test";
const EACH: usize = 2048 * 2048 * 4;

/// `fill(n, side)` makes `n` canvases, draws on each, keeps them, and returns the number of contexts that the
/// page did not lose.
const TOOLS: &str = "<script>
var keep = [];
function fill(n, side) {
  let good = 0;
  for (let i = 0; i < n; i++) {
    const c = document.createElement('canvas');
    c.width = c.height = side || 2048;
    const y = c.getContext('2d');
    y.fillRect(0, 0, 1, 1);
    if (!y.isContextLost()) good++;
    keep.push(y);
  }
  return good;
}
</script>";

fn document(body: &str) -> ScriptedResponse {
    ScriptedResponse::html(&format!("<!doctype html><body>{TOOLS}{body}</body>"))
}

fn settle(h: &mut Harness) {
    for _ in 0..6 {
        h.clock.advance(20.0);
        h.settle();
    }
}

/// A page at `http://a.test/` with this body. Each of the two origins has an empty document at `/frame`.
fn page(body: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), document(body));
    h.net.respond("GET", &format!("{A}/frame"), document(""));
    h.net.respond("GET", &format!("{B}/frame"), document(""));
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    h
}

/// Collects the heap. The list of the changes of the tree holds the elements until the next update of the page.
fn collect(h: &mut Harness) {
    h.settle();
    h.page.gc();
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn eval_frame(h: &mut Harness, index: usize, code: &str) -> String {
    h.page.eval_in_frame(index, code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

#[test]
fn a_foreign_frame_fills_its_half_and_the_page_still_draws() {
    let mut h = page(&format!("<iframe src='{B}/frame'></iframe>"));
    assert_eq!(eval_frame(&mut h, 0, "fill(40)"), "8");
    assert_eq!(h.page.canvas_memory(), MAX_PAGE_BYTES / 2);
    // The page has the other half.
    assert_eq!(eval(&mut h, "fill(8)"), "8");
    assert_eq!(h.page.canvas_memory(), MAX_PAGE_BYTES);
    assert_eq!(eval(&mut h, "fill(1)"), "0");
    // A pattern and the mask of a clipping region of the frame count for its half also.
    assert_eq!(eval(&mut h, "keep = []; 1"), "1");
    collect(&mut h);
    assert_eq!(h.page.canvas_memory(), MAX_PAGE_BYTES / 2);
    assert_eq!(eval_frame(&mut h, 0, "const y = keep[0]; let name = 'no error'; try { y.createPattern(y.canvas, 'repeat'); } catch (e) { name = e.name; } name"), "InvalidStateError");
    assert_eq!(eval_frame(&mut h, 0, "const z = keep[1]; z.rect(0, 0, 9, 9); z.clip(); z.isContextLost()"), "true");
    assert_eq!(h.page.canvas_memory(), MAX_PAGE_BYTES / 2 - EACH);
}

#[test]
fn the_page_uses_the_full_limit_when_no_foreign_frame_holds_memory() {
    let mut h = page(&format!("<iframe src='{B}/frame'></iframe>"));
    assert_eq!(eval(&mut h, "fill(17)"), "16");
    assert_eq!(h.page.canvas_memory(), MAX_PAGE_BYTES);
    // The total is a limit for the frame also.
    assert_eq!(eval_frame(&mut h, 0, "fill(1, 64)"), "0");
}

#[test]
fn a_frame_of_the_origin_of_the_page_is_not_foreign() {
    let mut h = page("<iframe src='/frame'></iframe><iframe srcdoc='<p>text</p>'></iframe>");
    assert_eq!(eval_frame(&mut h, 0, "fill(12)"), "12");
    assert_eq!(h.page.canvas_memory(), 12 * EACH);
    // The document of `srcdoc` has the origin of the page. It has no script of its own: the page makes its canvases.
    assert_eq!(eval(&mut h, "const d = frames[1].document; let good = 0; for (let i = 0; i < 3; i++) { const c = d.createElement('canvas'); c.width = c.height = 2048; const y = c.getContext('2d'); y.fillRect(0, 0, 1, 1); if (!y.isContextLost()) good++; keep.push(y); } good"), "3");
    assert_eq!(eval(&mut h, "fill(2)"), "1");
    assert_eq!(h.page.canvas_memory(), MAX_PAGE_BYTES);
}

#[test]
fn a_sandboxed_frame_is_foreign() {
    // The URL of the frame has the origin of the page. The sandbox gives its document an opaque origin.
    let mut h = page("<iframe sandbox='allow-scripts' src='/frame'></iframe>");
    assert_eq!(eval_frame(&mut h, 0, "fill(10)"), "8");
    assert_eq!(h.page.canvas_memory(), MAX_PAGE_BYTES / 2);
    assert_eq!(eval(&mut h, "fill(8)"), "8");
}

#[test]
fn two_foreign_frames_share_the_half() {
    let mut h = page(&format!("<iframe src='{B}/frame'></iframe><iframe sandbox='allow-scripts' src='{B}/frame'></iframe>"));
    assert_eq!(eval_frame(&mut h, 0, "fill(5)"), "5");
    assert_eq!(eval_frame(&mut h, 1, "fill(5)"), "3");
    assert_eq!(h.page.canvas_memory(), MAX_PAGE_BYTES / 2);
}

#[test]
fn the_half_follows_the_limit_of_the_host() {
    let mut h = page(&format!("<iframe src='{B}/frame'></iframe>"));
    let each = 100 * 100 * 4;
    h.page.set_canvas_limit(8 * each);
    assert_eq!(eval_frame(&mut h, 0, "fill(6, 100)"), "4");
    assert_eq!(h.page.canvas_memory(), 4 * each);
    assert_eq!(eval(&mut h, "fill(6, 100)"), "4");
    assert_eq!(h.page.canvas_memory(), 8 * each);
    // A larger limit gives a larger half. The contexts that the frame lost stay lost.
    h.page.set_canvas_limit(16 * each);
    assert_eq!(eval_frame(&mut h, 0, "fill(6, 100)"), "4");
    assert_eq!(h.page.canvas_memory(), 12 * each);
}

#[test]
fn a_collection_gives_the_memory_back_to_the_half_of_the_foreign_frames() {
    let mut h = page(&format!("<iframe src='{B}/frame'></iframe>"));
    assert_eq!(eval_frame(&mut h, 0, "fill(8)"), "8");
    assert_eq!(eval(&mut h, "fill(4)"), "4");
    assert_eq!(h.page.canvas_memory(), 12 * EACH);
    // The frame drops its canvases. The bytes of the page stay.
    assert_eq!(eval_frame(&mut h, 0, "keep = []; 1"), "1");
    collect(&mut h);
    assert_eq!(h.page.canvas_memory(), 4 * EACH);
    // The half of the foreign frames is empty again: the frame gets 8 bitmaps, not 12.
    assert_eq!(eval_frame(&mut h, 0, "fill(12)"), "8");
    assert_eq!(h.page.canvas_memory(), 12 * EACH);
    // The page drops its canvases. The half of the foreign frames stays full.
    assert_eq!(eval(&mut h, "keep = []; 1"), "1");
    collect(&mut h);
    assert_eq!(h.page.canvas_memory(), 8 * EACH);
    assert_eq!(eval_frame(&mut h, 0, "fill(1, 64)"), "0");
    assert_eq!(eval(&mut h, "fill(8)"), "8");
}

#[test]
fn a_frame_that_makes_a_canvas_for_each_task_does_not_lose_a_context() {
    // The collector counts objects, and a context is one object with 16 MiB. The page asks for a collection
    // when the half of the foreign frames is nearly full.
    let mut h = page(&format!("<iframe src='{B}/frame'></iframe>"));
    for _ in 0..40 {
        assert_eq!(eval_frame(&mut h, 0, "keep = []; fill(1)"), "1");
        h.settle();
    }
    assert!(h.page.canvas_memory() <= MAX_PAGE_BYTES / 2);
}

#[test]
fn a_navigation_of_the_page_gives_the_frames_their_new_classes() {
    let mut h = page(&format!("<iframe src='{B}/frame'></iframe>"));
    assert_eq!(eval_frame(&mut h, 0, "fill(8)"), "8");
    assert_eq!(eval(&mut h, "fill(2)"), "2");
    // The new document of the page has the other origin. The canvases of the old documents go away with them.
    h.net.respond("GET", &format!("{B}/"), document(&format!("<iframe src='/frame'></iframe><iframe src='{A}/frame'></iframe>")));
    h.page.navigate(&format!("{B}/"));
    settle(&mut h);
    assert_eq!(h.page.canvas_memory(), 0);
    // The frame of `b.test` has the origin of the page now, and the frame of `a.test` is foreign.
    assert_eq!(eval_frame(&mut h, 1, "fill(9)"), "8");
    assert_eq!(eval_frame(&mut h, 0, "fill(9)"), "8");
    assert_eq!(h.page.canvas_memory(), MAX_PAGE_BYTES);
}

#[test]
fn a_navigation_of_a_frame_gives_its_new_document_its_class() {
    let mut h = page("<iframe id=f src='/frame'></iframe>");
    assert_eq!(eval_frame(&mut h, 0, "fill(10)"), "10");
    // The frame goes to the other origin. Its old document has no reference: a collection frees its canvases.
    eval(&mut h, &format!("document.getElementById('f').src = '{B}/frame'; 1"));
    settle(&mut h);
    collect(&mut h);
    assert_eq!(h.page.canvas_memory(), 0);
    assert_eq!(eval_frame(&mut h, 0, "fill(10)"), "8");
}
