//! The memory limit of the images of a page (`Page::set_image_limit`; docs/browser-design.md, section 6, "The memory
//! of images"): the pixels come when a picture shows, the pixels that do not show make room, and a page that asks for
//! more gets no more.

mod common;

use common::{empty, harness, Harness, ORIGIN};
use gloria::budget::DEFAULT_IMAGE_BYTES;
use gloria::deflate::{compress, crc32, Format};
use gloria::geom::Rect;
use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;
use gloria::page::{InputEvent, Viewport};
use gloria::paint::{DisplayItem, Image, ImageId};

const MIB: usize = 1 << 20;
const FOREIGN: &str = "http://other.test";

/// A PNG file of one color.
fn png(width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
    let row: Vec<u8> = std::iter::once(0).chain(color.iter().copied().cycle().take(width as usize * 3)).collect();
    png_of(width, height, &compress(Format::Zlib, &row.repeat(height as usize)))
}

fn png_of(width: u32, height: u32, data: &[u8]) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = [width.to_be_bytes(), height.to_be_bytes()].concat();
    header.extend_from_slice(&[8, 2, 0, 0, 0]);
    for (name, body) in [(b"IHDR", &header[..]), (b"IDAT", data), (b"IEND", &[])] {
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(name);
        out.extend_from_slice(body);
        let crc = crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }
    out
}

fn base64(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    data.chunks(3)
        .map(|c| {
            let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
            (0..4).map(|i| if i <= c.len() { ABC[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' }).collect::<String>()
        })
        .collect()
}

fn data_url(data: &[u8]) -> String {
    format!("data:image/png;base64,{}", base64(data))
}

/// The color of the picture with this number.
fn color(i: u32) -> [u8; 3] {
    [(i % 250) as u8 + 5, (i / 250) as u8 * 9 + 30, 77]
}

/// A page at the origin of the tests with this body, an image limit, and the pictures `/0` to `/{count}` of `w` by `h`
/// pixels.
fn page(body: &str, limit: usize, count: u32, (w, h): (u32, u32)) -> Harness {
    let mut page = empty();
    page.page.set_image_limit(limit);
    for i in 0..count {
        page.net.respond("GET", &format!("{ORIGIN}/{i}"), ScriptedResponse::new(200, "image/png", &png(w, h, color(i))));
    }
    page.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(&format!("<!doctype html><style>html,body{{margin:0}} img{{display:block}}</style><body>{body}</body>")));
    page.page.navigate(&format!("{ORIGIN}/"));
    settle(&mut page);
    page
}

/// `settle` of the harness waits for at most 64 responses.
fn settle(h: &mut Harness) {
    for _ in 0..8 {
        h.settle();
    }
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The images of the items that touch the viewport. The list has no transform.
fn visible(h: &Harness) -> Vec<(Rect, ImageId, Rect)> {
    let view = Rect::new(0.0, 0.0, 400.0, 300.0);
    let items = h.page.display_list().items.iter();
    items.filter_map(|i| if let DisplayItem::Image { rect, image, source, .. } = i { (!rect.intersect(&view).is_empty()).then_some((*rect, *image, *source)) } else { None }).collect()
}

fn pixels(h: &Harness, id: ImageId) -> &Image {
    h.page.image(id).unwrap_or_else(|| panic!("the image {id:?} shows and has no pixels"))
}

/// The colors of the pictures that show. Each one has its pixels, and the source rectangle is in the picture.
fn colors(h: &Harness) -> Vec<[u8; 3]> {
    visible(h)
        .into_iter()
        .map(|(_, id, source)| {
            let image = pixels(h, id);
            assert!(source.right() <= image.width as f32 && source.bottom() <= image.height as f32, "{source:?} {} {}", image.width, image.height);
            [image.rgba[0], image.rgba[1], image.rgba[2]]
        })
        .collect()
}

/// The URLs of the events `ImageOutOfMemory` since the last call.
fn ends(h: &mut Harness) -> Vec<String> {
    h.page.take_events().into_iter().filter_map(|e| if let PageEvent::ImageOutOfMemory { url } = e { Some(url) } else { None }).collect()
}

fn below(h: &Harness, limit: usize) {
    let (held, peak) = h.page.image_memory();
    assert!(held <= peak && peak <= limit, "the images hold {held} bytes, the peak is {peak}, and the limit is {limit}");
}

#[test]
fn a_long_page_of_large_pictures_stays_below_the_limit() {
    // 200 pictures of 1200 by 900 pixels have 824 MiB of pixels. The one at the top shows with each of its pixels.
    let limit = 32 * MIB;
    let body: String = (0..200).map(|i| format!("<img src=/{i} width=1200 height=900>")).collect();
    let mut h = page(&body, limit, 200, (1200, 900));
    assert_eq!(colors(&h), [color(0)]);
    for step in 0..60u32 {
        h.page.handle_event(InputEvent::Wheel { x: 10.0, y: 10.0, dx: 0.0, dy: 850.0 });
        h.settle();
        let top = (step + 1) * 850;
        let expected: Vec<[u8; 3]> = (top / 900..=(top + 299) / 900).map(color).collect();
        assert_eq!(colors(&h), expected, "{step}");
        below(&h, limit);
    }
    eval(&mut h, "scrollTo(0, 1e9)");
    h.settle();
    assert_eq!(colors(&h), [color(199)]);
    // The first picture comes back with the same id and the same pixels.
    eval(&mut h, "scrollTo(0, 0)");
    h.settle();
    assert_eq!(colors(&h), [color(0)]);
    below(&h, limit);
    assert_eq!(ends(&mut h), [""; 0]);
    // The requests went out one time.
    assert_eq!(h.net.take_requests().len(), 201);
}

#[test]
fn a_picture_that_does_not_show_needs_no_pixels() {
    let body = "<div style='height:2000px'></div><img id=i src=/0 onload='window.loaded = [this.naturalWidth, this.naturalHeight, this.complete, this.offsetWidth]'>";
    let mut h = page(body, 64 * MIB, 1, (1000, 800));
    // The natural size, the box, and the event are right, and no pixels are there.
    assert_eq!(eval(&mut h, "JSON.stringify(loaded)"), "[1000,800,true,1000]");
    assert_eq!(h.rect("i").height, 800.0);
    assert!(h.page.image_memory().1 < MIB, "{:?}", h.page.image_memory());
    let item = |h: &Harness| h.page.display_list().items.iter().find_map(|i| if let DisplayItem::Image { image, .. } = i { Some(*image) } else { None }).expect("the item");
    let id = item(&h);
    assert!(h.page.image(id).is_none());
    eval(&mut h, "scrollTo(0, 1900)");
    h.settle();
    assert_eq!((item(&h), colors(&h)), (id, vec![color(0)]));
    assert!(h.page.image_memory().0 >= 1000 * 800 * 4);
    // Below one half of the limit the pixels stay.
    eval(&mut h, "scrollTo(0, 0)");
    h.settle();
    assert!(h.page.image(id).is_some());
}

#[test]
fn a_large_picture_in_a_small_box_has_fewer_pixels() {
    let mut h = page("<img id=i src=/0 width=300 height=200>", 256 * MIB, 1, (2400, 1600));
    let [(rect, small, source)] = visible(&h)[..] else { panic!("one item") };
    assert_eq!((rect.width, rect.height), (300.0, 200.0));
    // One pixel of the image for each pixel of the device: 2400 / 8.
    let image = pixels(&h, small);
    assert_eq!((image.width, image.height, source), (300, 200, Rect::new(0.0, 0.0, 300.0, 200.0)));
    assert!(h.page.image_memory().0 < MIB, "{:?}", h.page.image_memory());
    assert_eq!(eval(&mut h, "const i = document.getElementById('i'); [i.naturalWidth, i.naturalHeight] + ''"), "2400,1600");
    // A canvas gets all pixels.
    assert_eq!(eval(&mut h, "const c = document.createElement('canvas'); c.width = 2400; c.height = 1600; const y = c.getContext('2d'); y.drawImage(i, 0, 0); y.getImageData(2399, 1599, 1, 1).data + ''"), "5,30,77,255");
    assert_eq!(visible(&h)[0].1, small);
    // A device with more pixels gets more pixels, and so does a larger box.
    h.page.set_viewport(Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 2.0 });
    h.settle();
    let large = visible(&h)[0].1;
    assert_eq!((pixels(&h, large).width, large == small), (600, false));
    eval(&mut h, "i.width = 1200; i.height = 800");
    h.settle();
    let (_, id, source) = visible(&h)[0];
    assert_eq!((pixels(&h, id).width, source.width), (2400, 2400.0));
    // `pixelated` shows the pixels of the file.
    let h = page("<img src=/0 width=300 height=200 style='image-rendering:pixelated'>", 256 * MIB, 1, (2400, 1600));
    assert_eq!(visible(&h)[0].2.width, 2400.0);
}

#[test]
fn a_picture_has_one_pixel_for_each_pixel_of_the_device() {
    // An icon of a sheet of 1024 by 1024 pixels, at the size of the file and at one half of it.
    for (size, width) in [(1024, 1024), (800, 1024), (512, 512), (300, 512)] {
        let body = format!("<div style='width:16px;height:16px;background:url(/0) -32px -32px / {size}px {size}px'></div>");
        let h = page(&body, 64 * MIB, 1, (1024, 1024));
        let (_, id, source) = visible(&h)[0];
        assert_eq!((pixels(&h, id).width, source.width), (width, width as f32), "{size}");
    }
}

#[test]
fn the_search_for_what_shows_follows_transforms_and_filters() {
    // The picture is 20 pixels to the right of the viewport. In a projection, each picture counts as one that shows.
    let with = |style: &str| format!("<div style='position:absolute;left:0;top:0;width:400px;height:300px;{style}'><img src=/0 style='position:absolute;left:420px;top:0;width:1000px;height:800px'></div>");
    for (style, shows) in [("", false), ("transform:translateX(-30px)", true), ("transform:translateX(30px)", false), ("filter:blur(20px)", true), ("filter:drop-shadow(-30px 0 0 red)", true), ("overflow:hidden;transform:translateX(-30px)", false), ("perspective:100px;transform:rotateY(80deg)", true)] {
        let h = page(&with(style), 64 * MIB, 1, (1000, 800));
        let got = h.page.image_memory().1 > MIB;
        assert_eq!(got, shows, "{style}");
    }
    // The scale of a transform selects the size of the pixels.
    for (style, width) in [("transform:scale(.25)", 250), ("transform:scale(.3)", 500), ("zoom:.5", 500), ("transform:none", 1000)] {
        let h = page(&format!("<div style='{style};transform-origin:0 0'><img src=/0></div>"), 64 * MIB, 1, (1000, 800));
        let ids: Vec<ImageId> = h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Image { image, .. } = i { Some(*image) } else { None }).collect();
        assert_eq!(pixels(&h, ids[0]).width, width, "{style}");
    }
}

#[test]
fn backgrounds_masks_posters_and_borders_come_late_too() {
    let far = "<div style='height:5000px'></div>";
    let cases = [
        "<div style='width:300px;height:200px;background:url(/0) 0 0 / cover'></div>",
        "<div style='width:300px;height:200px;background:red;mask-image:url(/0)'></div>",
        "<div style='width:300px;height:200px;background:linear-gradient(red,blue);mask-image:url(/0)'></div>",
        "<div style='width:300px;height:200px;background:image-set(url(/0) 1x) 0 0 / 100% 100%'></div>",
        "<div style='width:200px;height:100px;border:50px solid;border-image:url(/0) 300 / 50px'></div>",
        "<video poster=/0 width=300 height=200></video>",
        "<input type=image src=/0 width=300 height=200>",
        "<ul><li style='list-style-image:url(/0)'>a</li></ul>",
        "<div style='filter:blur(2px)'><img src=/0 width=300 height=200></div>",
    ];
    for case in cases {
        let mut h = page(&format!("{far}{case}"), 64 * MIB, 1, (1200, 900));
        assert!(h.page.image_memory().1 < MIB, "{case}: {:?}", h.page.image_memory());
        eval(&mut h, "scrollTo(0, 1e9)");
        h.settle();
        let masks = h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::PushEffect { mask: Some(m), .. } = i { Some(m) } else { None }).flat_map(|m| &m.layers).flat_map(|l| &l.items);
        let ids: Vec<ImageId> = h.page.display_list().items.iter().chain(masks).filter_map(|i| if let DisplayItem::Image { image, .. } = i { Some(*image) } else { None }).collect();
        assert!(!ids.is_empty() && ids.iter().any(|id| h.page.image(*id).is_some_and(|i| !i.rgba.is_empty())), "{case} {ids:?}");
        below(&h, 64 * MIB);
    }
}

#[test]
fn a_picture_above_the_limit_does_not_show() {
    // The decoder needs more than the limit: the image is broken, as a file that the page does not decode.
    let body = "<img id=i src=/0 alt=no onload='window.got=\"load\"' onerror='window.got=\"error\"'>";
    let mut h = page(body, 4 * MIB, 1, (2000, 1500));
    assert_eq!(eval(&mut h, "got + i.naturalWidth + i.complete"), "error0true");
    assert_eq!(visible(&h).len(), 0);
    assert_eq!(ends(&mut h), ["http://portal.test/"]);
    below(&h, 4 * MIB);
    // Each picture fits alone, and the two that show do not fit together.
    let body = "<img src=/0 width=1200 height=100><img src=/1 width=1200 height=100>";
    let mut h = page(body, 10 * MIB, 2, (1200, 900));
    let shown: Vec<bool> = visible(&h).iter().map(|v| h.page.image(v.1).is_some()).collect();
    assert_eq!(shown, [true, false]);
    assert_eq!(ends(&mut h), ["http://portal.test/"]);
    // The host gets one event, and the next paint keeps the picture that shows.
    for _ in 0..3 {
        eval(&mut h, "document.body.append('x')");
        h.settle();
        assert!(h.page.image(visible(&h)[0].1).is_some());
    }
    assert_eq!(ends(&mut h), [""; 0]);
    below(&h, 10 * MIB);
    // The second one shows when the first one goes away.
    eval(&mut h, "document.images[0].remove()");
    h.settle();
    assert_eq!(colors(&h), [color(1)]);
}

#[test]
fn a_hostile_header_allocates_nothing() {
    for (w, h) in [(u32::MAX, u32::MAX), (0, 5), (100_000, 100_000), (8000, 8000)] {
        let url = data_url(&png_of(w, h, &[1, 2, 3]));
        let mut page = empty();
        page.page.set_image_limit(16 * MIB);
        page.page.load_html(&format!("<body><img src='{url}'><div style='width:9px;height:9px;background:url({url})'></div>"), &format!("{ORIGIN}/"));
        page.settle();
        assert_eq!(page.page.image_memory().1, 0, "{w} {h}");
    }
    // A large picture whose data is not valid keeps its box, and it shows nothing.
    let url = data_url(&png_of(1000, 1000, &[1, 2, 3]));
    let mut h = harness(&format!("<body style='margin:0'><img id=i src='{url}'>"));
    assert_eq!(h.rect("i").width, 1000.0);
    assert!(visible(&h).iter().all(|v| h.page.image(v.1).is_none()));
    assert_eq!(eval(&mut h, "try { document.createElement('canvas').getContext('2d').drawImage(i, 0, 0); 'ok' } catch (e) { e.name }"), "InvalidStateError");
    assert!(h.page.image_memory().0 < MIB);
}

#[test]
fn a_script_that_makes_images_stays_below_the_limit() {
    let limit = 16 * MIB;
    let mut h = page("<img id=i src=/0 width=400 height=300>", limit, 1, (800, 600));
    let before = h.page.image_memory().0;
    // Each URL has its own pixels: a comment in the file makes the URLs different.
    let file = data_url(&png(600, 500, [1, 2, 3]));
    let script = format!("window.keep = []; window.good = 0; for (let n = 0; n < 400; n++) {{ const m = new Image(); m.onload = () => good++; m.src = '{file}' + ' '.repeat(n); keep.push(m); m.decode().catch(() => 0); }} 0");
    eval(&mut h, &script);
    below(&h, limit);
    settle(&mut h);
    assert_eq!(eval(&mut h, "good"), "400");
    below(&h, limit);
    assert_eq!(colors(&h), [color(0)]);
    // A canvas reads each of them.
    eval(&mut h, "const y = document.createElement('canvas').getContext('2d'); for (const m of keep) y.drawImage(m, 0, 0); 0");
    below(&h, limit);
    assert_eq!(eval(&mut h, "y.getImageData(5, 5, 1, 1).data + ''"), "1,2,3,255");
    // Quick changes of one element.
    for round in 0..50 {
        eval(&mut h, &format!("for (let n = 0; n < 20; n++) i.src = '{file}' + '\\t'.repeat({round} * 20 + n + 1); 0"));
        h.settle();
        below(&h, limit);
    }
    assert_eq!(colors(&h), [[1, 2, 3]]);
    eval(&mut h, "keep = []; i.src = '/0'; 0");
    h.settle();
    assert_eq!(colors(&h), [color(0)]);
    assert!(h.page.image_memory().0 < limit, "{before} {:?}", h.page.image_memory());
}

#[test]
fn the_files_that_no_document_uses_go_away() {
    // Each file has 1 MiB that does not compress, and the limit has room for 8 of them.
    let limit = 8 * MIB;
    let mut h = page("<img id=i>", limit, 0, (1, 1));
    let mut noise: u32 = 7;
    for n in 0..40 {
        let mut file = png(20, 20, color(n));
        file.extend((0..MIB).map(|_| {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (noise >> 24) as u8
        }));
        h.net.respond("GET", &format!("{ORIGIN}/f{n}"), ScriptedResponse::new(200, "image/png", &file));
        eval(&mut h, &format!("i.src = '/f{n}'; 0"));
        h.settle();
        assert_eq!(colors(&h), [color(n)], "{n}");
        below(&h, limit);
    }
    assert_eq!(ends(&mut h), [""; 0]);
    // An image outside of the tree loads again when a canvas asks for it.
    h.net.take_requests();
    eval(&mut h, "window.far = new Image(); far.src = '/f3'; 0");
    h.settle();
    for n in 10..30 {
        eval(&mut h, &format!("i.src = '/f{n}'; 0"));
        h.settle();
        below(&h, limit);
    }
    let read = "{ const y = document.createElement('canvas').getContext('2d'); y.drawImage(far, 0, 0); y.getImageData(0, 0, 1, 1).data[0]; }";
    h.net.take_requests();
    assert_eq!(eval(&mut h, read), "0");
    h.settle();
    assert_eq!((eval(&mut h, read), h.net.take_requests().len()), ("8".to_string(), 1));
    // The first file loads again.
    eval(&mut h, "i.src = '/f0'; 0");
    h.settle();
    assert_eq!((colors(&h), h.net.take_requests().len()), (vec![color(0)], 1));
}

#[test]
fn large_files_leave_room_for_the_pixels_that_show() {
    // 40 files of 1 MiB and a limit of 16 MiB: the first ones have room, and what shows has its pixels.
    let limit = 16 * MIB;
    let mut h = empty();
    h.page.set_image_limit(limit);
    for n in 0..40 {
        let mut file = png(800, 600, color(n));
        file.resize(MIB, 0);
        h.net.respond("GET", &format!("{ORIGIN}/{n}"), ScriptedResponse::new(200, "image/png", &file));
    }
    let body: String = (0..40).map(|i| format!("<img src=/{i} width=800 height=600>")).collect();
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(&format!("<!doctype html><style>body{{margin:0}} img{{display:block}}</style>{body}")));
    h.page.navigate(&format!("{ORIGIN}/"));
    settle(&mut h);
    below(&h, limit);
    assert_eq!(colors(&h), [color(0)]);
    assert_eq!(ends(&mut h), ["http://portal.test/"]);
    for n in 0..11 {
        eval(&mut h, &format!("scrollTo(0, {})", n * 600));
        h.settle();
        assert_eq!(colors(&h), [color(n)]);
        below(&h, limit);
    }
}

#[test]
fn foreign_frames_have_one_half() {
    let limit = 32 * MIB;
    let mut h = empty();
    h.page.set_image_limit(limit);
    for (origin, n) in [(ORIGIN, 1), (FOREIGN, 2)] {
        for i in 0..20 {
            h.net.respond("GET", &format!("{origin}/{i}"), ScriptedResponse::new(200, "image/png", &png(1000, 600, color(n * 50 + i))));
        }
    }
    let frame: String = (0..20).map(|i| format!("<img src=/{i} width=1000 height=10>")).collect();
    h.net.respond("GET", &format!("{FOREIGN}/"), ScriptedResponse::html(&format!("<!doctype html><style>body{{margin:0}} img{{display:block}}</style>{frame}")));
    let body = format!("<!doctype html><style>body{{margin:0}} img{{display:block}}</style><iframe src='{FOREIGN}/' style='border:0;display:block;width:400px;height:200px'></iframe>{}", "<img src=/0 width=1000 height=50><img src=/1 width=1000 height=50>");
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(&body));
    h.page.navigate(&format!("{ORIGIN}/"));
    settle(&mut h);
    below(&h, limit);
    let shown: Vec<bool> = visible(&h).iter().map(|v| h.page.image(v.1).is_some()).collect();
    assert_eq!(shown.len(), 22);
    // The frame asks for 46 MiB. It gets less than 16 MiB, and the two pictures of the page show.
    assert!(shown[..20].iter().filter(|s| **s).count() <= 6, "{shown:?}");
    assert_eq!(shown[20..], [true, true]);
    assert_eq!(ends(&mut h), [format!("{FOREIGN}/")]);
    // The frame goes away with its images.
    eval(&mut h, "document.querySelector('iframe').remove()");
    h.settle();
    h.settle();
    assert!(h.page.image_memory().0 < 6 * MIB, "{:?}", h.page.image_memory());
}

#[test]
fn the_pictures_in_svg_count() {
    let limit = 24 * MIB;
    let picture = data_url(&png(1000, 800, [9, 8, 7]));
    let svg = |n: usize| format!("<svg xmlns='http://www.w3.org/2000/svg' width='100' height='100'><!--{n}--><image href='{picture}' width='100' height='100'/></svg>");
    let mut h = page("", limit, 1, (1000, 800));
    for n in 0..20 {
        h.net.respond("GET", &format!("{ORIGIN}/{n}.svg"), ScriptedResponse::new(200, "image/svg+xml", svg(n).as_bytes()));
    }
    // The documents keep the pixels of their pictures: 20 files ask for 61 MiB.
    eval(&mut h, "for (let n = 0; n < 20; n++) { const i = new Image(); i.src = `/${n}.svg`; document.body.append(i); } 0");
    settle(&mut h);
    below(&h, limit);
    assert!(h.page.image_memory().0 > 6 * MIB);
    assert_eq!(ends(&mut h), ["http://portal.test/"]);
    // An `image` element of the page reads the pixels of a file of the page for its drawing.
    eval(&mut h, "document.body.innerHTML = `<svg width=50 height=50><image href='/0' width=50 height=50 preserveAspectRatio=none /></svg>`; 0");
    settle(&mut h);
    let (_, id, _) = visible(&h)[0];
    assert_eq!(pixels(&h, id).rgba[..3], color(0));
    below(&h, limit);
    // The files that nothing uses go away.
    assert!(h.page.image_memory().0 < limit * 3 / 4, "{:?}", h.page.image_memory());
}

#[test]
fn a_canvas_that_shows_and_a_bitmap_of_a_blob_count() {
    let mut h = page("<canvas id=c width=1000 height=1000></canvas>", 16 * MIB, 0, (1, 1));
    eval(&mut h, "const y = c.getContext('2d'); y.fillStyle = '#123456'; y.fillRect(0, 0, 1000, 1000); 0");
    h.settle();
    assert_eq!(h.page.image_memory().0, 4_000_000);
    assert_eq!(colors(&h), [[0x12, 0x34, 0x56]]);
    // The decoder has no room for a picture with 8000 by 8000 pixels.
    let data = base64(&png_of(8000, 8000, &[1]));
    eval(&mut h, &format!("window.name1 = ''; createImageBitmap(new Blob([Uint8Array.from(atob('{data}'), c => c.charCodeAt(0))])).catch(e => name1 = e.name); 0"));
    settle(&mut h);
    assert_eq!(eval(&mut h, "name1"), "InvalidStateError");
    assert_eq!(h.page.image_memory().1, 4_000_000);
}

#[test]
fn a_navigation_gives_the_memory_back_and_an_id_never_comes_again() {
    let mut h = page("<img src=/0 width=1200 height=900>", 64 * MIB, 1, (1200, 900));
    let first = visible(&h)[0].1;
    h.page.load_html("<body style='margin:0'>", &format!("{ORIGIN}/b"));
    h.settle();
    assert_eq!(h.page.image_memory().0, 0);
    let url = data_url(&png(30, 30, [1, 1, 1]));
    h.page.load_html(&format!("<body><img src='{url}'>"), &format!("{ORIGIN}/c"));
    h.settle();
    assert_ne!(visible(&h)[0].1, first);
}

#[test]
fn the_default_is_a_limit() {
    let h = harness("<p>a</p>");
    assert_eq!(h.page.image_memory(), (0, 0));
    assert!((64 * MIB..=256 * MIB).contains(&DEFAULT_IMAGE_BYTES));
}

/// Random changes of a page with many pictures: the limit holds, and each picture that shows has its pixels.
#[test]
fn random_changes_keep_the_limit() {
    let limit = 40 * MIB;
    let body: String = (0..30).map(|i| format!("<img id=p{i} src=/{i} width=400 height=150>")).collect();
    let mut h = page(&body, limit, 60, (900, 700));
    let mut seed: u32 = 11;
    for step in 0..300 {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let (what, n, k) = (seed >> 29, (seed >> 16) % 30, (seed >> 8) % 60);
        let code = match what {
            0 | 1 => format!("scrollTo(0, {})", n * 150),
            2 => format!("document.getElementById('p{n}').src = '/{k}'"),
            3 => format!("document.getElementById('p{n}').width = {}", 100 + k * 15),
            4 => format!("document.createElement('canvas').getContext('2d').drawImage(document.getElementById('p{n}'), 0, 0)"),
            5 => format!("document.getElementById('p{n}').style.transform = 'scale({})'", k as f32 / 30.0),
            6 => format!("document.getElementById('p{n}').style.display = '{}'", if k % 2 == 0 { "none" } else { "block" }),
            _ => format!("document.body.style.zoom = {}", 0.5 + k as f32 / 40.0),
        };
        eval(&mut h, &format!("{code}; 0"));
        h.settle();
        below(&h, limit);
        let mut around = 0;
        for item in &h.page.display_list().items {
            match item {
                DisplayItem::PushTransform { .. } => around += 1,
                DisplayItem::PopTransform => around -= 1,
                DisplayItem::Image { rect, image, source, .. } if around == 0 && !rect.intersect(&Rect::new(0.0, 0.0, 400.0, 300.0)).is_empty() => {
                    let image = h.page.image(*image).unwrap_or_else(|| panic!("{step} {code}: no pixels"));
                    assert!(source.width <= image.width as f32 && image.rgba.len() == (image.width * image.height * 4) as usize);
                }
                _ => {}
            }
        }
        assert_eq!(h.page.check_incremental(), Ok(()), "{step} {code}");
    }
    assert_eq!(ends(&mut h), [""; 0]);
}
