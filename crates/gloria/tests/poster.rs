//! The `poster` of a `video` element: the box shows the picture until the video has a frame to show. These pages have no media host.

mod common;

use common::{empty, Harness, ORIGIN, PLAIN};
use gloria::geom::Rect;
use gloria::host::ScriptedResponse;
use gloria::page::Viewport;
use gloria::paint::DisplayItem;

/// A BMP of `w` by `h` pixels.
fn picture(w: u32, h: u32) -> Vec<u8> {
    let size = w * h * 4;
    let mut out = b"BM".to_vec();
    out.extend((54 + size).to_le_bytes());
    out.extend([0; 4]);
    out.extend(54u32.to_le_bytes());
    out.extend(40u32.to_le_bytes());
    out.extend(w.to_le_bytes());
    out.extend(h.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(32u16.to_le_bytes());
    out.extend([0; 24]);
    out.extend((0..w * h).flat_map(|_| [0, 0, 200, 255]));
    out
}

fn load(html: &str) -> Harness {
    let mut h = empty();
    h.page.set_viewport(Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    h.net.respond("GET", &format!("{ORIGIN}/p.bmp"), ScriptedResponse::new(200, "image/bmp", &picture(100, 40)));
    h.net.respond("GET", &format!("{ORIGIN}/q.bmp"), ScriptedResponse::new(200, "image/bmp", &picture(30, 30)));
    h.net.respond("GET", &format!("{ORIGIN}/page"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{html}")));
    h.page.navigate(&format!("{ORIGIN}/page"));
    h.settle();
    h
}

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    h.settle();
    out
}

fn images(h: &Harness) -> Vec<Rect> {
    h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Image { rect, .. } = i { Some(*rect) } else { None }).collect()
}

#[test]
fn the_poster_gives_the_box_its_size_and_its_picture() {
    let h = load("<video id=v poster=/p.bmp></video>");
    let r = h.rect("v");
    assert_eq!((r.width, r.height), (100.0, 40.0));
    assert_eq!(images(&h), [r]);
}

#[test]
fn the_picture_keeps_its_ratio_in_the_box() {
    // The style sheet of the user agent has `object-fit: contain`.
    let h = load("<video id=v poster=/p.bmp width=200 height=200 style='display:block'></video>");
    assert_eq!((h.rect("v").width, h.rect("v").height), (200.0, 200.0));
    assert_eq!(images(&h), [Rect::new(0.0, 60.0, 200.0, 80.0)]);
    let h = load("<video id=v poster=/p.bmp width=200 height=200 style='display:block;object-fit:fill'></video>");
    assert_eq!(images(&h), [Rect::new(0.0, 0.0, 200.0, 200.0)]);
    let h = load("<video id=v poster=/p.bmp style='display:block;width:50px'></video>");
    assert_eq!(images(&h), [Rect::new(0.0, 0.0, 50.0, 20.0)]);
}

#[test]
fn without_a_picture_the_box_is_empty() {
    for html in ["<video id=v></video>", "<video id=v poster></video>", "<video id=v poster=/no.bmp></video>", "<video id=v poster='data:text/plain,a'></video>"] {
        let h = load(html);
        assert_eq!((h.rect("v").width, h.rect("v").height), (300.0, 150.0), "{html}");
        assert_eq!(images(&h), [], "{html}");
        // No icon of a broken image, and no content of the element.
        assert!(!h.page.display_list().items.iter().any(|i| matches!(i, DisplayItem::Border { .. } | DisplayItem::Text { .. })), "{html}");
    }
}

#[test]
fn a_script_changes_the_poster() {
    let mut h = load("<video id=v poster=/p.bmp></video>");
    eval(&mut h, "document.getElementById('v').setAttribute('poster', 'q.bmp')");
    assert_eq!((h.rect("v").width, h.rect("v").height), (30.0, 30.0));
    eval(&mut h, "document.getElementById('v').removeAttribute('poster')");
    assert_eq!((h.rect("v").width, h.rect("v").height, images(&h).len()), (300.0, 150.0, 0));
    h.page.check_incremental().expect("the incremental update");
}

#[test]
fn the_request_is_the_request_of_an_image() {
    // Only a secure origin gets the headers of Fetch Metadata.
    let mut h = empty();
    let html = "<!doctype html><meta name=referrer content=origin><video src=/v.mp4 poster=/p.bmp><source src=/w.mp4></video>";
    h.net.respond("GET", "https://a.test/page", ScriptedResponse::html(html));
    h.page.navigate("https://a.test/page");
    h.settle();
    let all = h.net.requests();
    // The page does not load the media.
    assert_eq!(all.iter().map(|r| r.url.as_str()).collect::<Vec<_>>(), ["https://a.test/page", "https://a.test/p.bmp"]);
    let header = |name: &str| all[1].headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
    assert_eq!(header("Referer"), Some("https://a.test/".to_string()));
    assert_eq!([header("Sec-Fetch-Dest"), header("Sec-Fetch-Mode"), header("Sec-Fetch-Site")].map(|v| v.unwrap_or_default()), ["image", "no-cors", "same-origin"]);
}

#[test]
fn a_poster_gives_no_event_to_the_element() {
    let mut h = load("<video id=v></video><script>var seen = []; for (const t of ['load', 'error']) document.getElementById('v').addEventListener(t, () => seen.push(t));</script>");
    for url in ["/p.bmp", "/no.bmp"] {
        eval(&mut h, &format!("document.getElementById('v').setAttribute('poster', '{url}')"));
    }
    assert_eq!(eval(&mut h, "seen.join()"), "");
}
