//! Images of `img` elements: the selection of the source (`srcset`, `sizes`, `picture`), the box of an image that
//! did not load, the ratio from the `width` and `height` attributes, and `image-rendering`.

mod common;

use common::{empty, Harness, ORIGIN, PLAIN};
use gloria::host::ScriptedResponse;
use gloria::page::Viewport;
use gloria::paint::{DisplayItem, Sampling};

/// A GIF image of a size. The frame has no pixels, so the image is transparent.
fn gif(width: u16, height: u16) -> ScriptedResponse {
    let mut out = b"GIF89a".to_vec();
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    // No global color table. Then the image descriptor of a frame at 0,0.
    out.extend_from_slice(&[0, 0, 0, 0x2C, 0, 0, 0, 0]);
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    // The LZW data has a clear code and an end code.
    out.extend_from_slice(&[0, 2, 1, 0x2C, 0, 0x3B]);
    ScriptedResponse::new(200, "image/gif", &out)
}

fn url(path: &str) -> String {
    format!("{ORIGIN}{path}")
}

/// Loads a document at a viewport width and a device pixel ratio. `images` are the paths and the sizes of the images
/// that the network has.
fn load(html: &str, width: f32, ratio: f32, images: &[(&str, u16, u16)]) -> Harness {
    let mut h = empty();
    h.page.set_viewport(Viewport { width, height: 300.0, device_pixel_ratio: ratio });
    for (path, w, height) in images {
        h.net.respond("GET", &url(path), gif(*w, *height));
    }
    h.net.respond("GET", &url("/page"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{html}")));
    h.page.navigate(&url("/page"));
    h.settle();
    h
}

/// The paths of the images that the page asked for since the last call, in order.
fn asked(h: &Harness) -> Vec<String> {
    h.net.take_requests().into_iter().map(|r| r.url.trim_start_matches(ORIGIN).to_string()).filter(|u| u != "/page").collect()
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn size(h: &Harness, id: &str) -> (f32, f32) {
    let r = h.rect(id);
    (r.width, r.height)
}

const FACTS: &str = "const i = document.getElementById('i'); return [i.currentSrc.replace(location.origin, ''), i.naturalWidth, i.naturalHeight, i.complete];";

#[test]
fn srcset_with_densities_follows_the_device_pixel_ratio() {
    let images = [("/a.gif", 100, 50), ("/a-2x.gif", 200, 100), ("/a-3x.gif", 300, 150)];
    let html = "<img id=i src='/a.gif' srcset='/a-2x.gif 2x, /a-3x.gif 3x' alt=a>";
    // The `src` is the candidate with the density 1.
    let mut h = load(html, 400.0, 1.0, &images);
    assert_eq!(asked(&h), ["/a.gif"]);
    assert_eq!(size(&h, "i"), (100.0, 50.0));
    assert_eq!(eval(&mut h, FACTS), r#"["/a.gif",100,50,true]"#);
    // The image with 200 pixels has the density 2: its natural width is 100 CSS pixels.
    let mut h = load(html, 400.0, 2.0, &images);
    assert_eq!(asked(&h), ["/a-2x.gif"]);
    assert_eq!(size(&h, "i"), (100.0, 50.0));
    assert_eq!(eval(&mut h, FACTS), r#"["/a-2x.gif",100,50,true]"#);
    // A ratio between two candidates takes the next larger one. A ratio above all candidates takes the largest one.
    assert_eq!(asked(&load(html, 400.0, 2.5, &images)), ["/a-3x.gif"]);
    assert_eq!(asked(&load(html, 400.0, 4.0, &images)), ["/a-3x.gif"]);
}

#[test]
fn srcset_with_widths_follows_sizes_and_the_viewport() {
    let images = [("/s.gif", 200, 100), ("/m.gif", 400, 200), ("/l.gif", 800, 400), ("/x.gif", 10, 10)];
    let html = "<img id=i src='/fallback.gif' srcset='/s.gif 200w, /m.gif 400w, /l.gif 800w' sizes='(max-width: 500px) 100vw, 200px'>";
    // A viewport of 400 pixels: the source size is 400 pixels.
    let mut h = load(html, 400.0, 1.0, &images);
    assert_eq!(asked(&h), ["/m.gif"]);
    assert_eq!(size(&h, "i"), (400.0, 200.0));
    let mut two = load(html, 400.0, 2.0, &images);
    assert_eq!(asked(&two), ["/l.gif"]);
    assert_eq!(size(&two, "i"), (400.0, 200.0));
    assert_eq!(eval(&mut two, FACTS), r#"["/l.gif",400,200,true]"#);
    // A viewport of 1000 pixels: the source size is 200 pixels.
    let wide = load(html, 1000.0, 1.0, &images);
    assert_eq!(asked(&wide), ["/s.gif"]);
    assert_eq!(size(&wide, "i"), (200.0, 100.0));
    assert_eq!(asked(&load(html, 1000.0, 2.0, &images)), ["/m.gif"]);

    // A new viewport selects again, and the page loads only the new source.
    h.page.set_viewport(Viewport { width: 1000.0, height: 300.0, device_pixel_ratio: 1.0 });
    h.settle();
    assert_eq!(asked(&h), ["/s.gif"]);
    assert_eq!(size(&h, "i"), (200.0, 100.0));
    assert_eq!(eval(&mut h, FACTS), r#"["/s.gif",200,100,true]"#);
    // A source that is loaded needs no request.
    h.page.set_viewport(Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    h.settle();
    assert_eq!(asked(&h), [] as [&str; 0]);
    assert_eq!(size(&h, "i"), (400.0, 200.0));
    // A script changes the attributes: the element selects again and gets a `load` event.
    eval(&mut h, "const i = document.getElementById('i'); window.loads = 0; i.onload = () => loads++; i.sizes = '100px'; return 0;");
    h.settle();
    // The source size is 100 pixels: the image with 200 pixels has the density 2. It is loaded.
    assert_eq!(asked(&h), [] as [&str; 0]);
    assert_eq!(size(&h, "i"), (100.0, 50.0));
    eval(&mut h, "document.getElementById('i').setAttribute('srcset', '/x.gif 1x'); return 0;");
    h.settle();
    assert_eq!(asked(&h), ["/x.gif"]);
    assert_eq!(eval(&mut h, &format!("const facts = (() => {{ {FACTS} }})(); return [facts, loads];")), r#"[["/x.gif",10,10,true],2]"#);
}

#[test]
fn picture_takes_the_first_source_that_matches() {
    let images = [("/wide.gif", 300, 100), ("/narrow.gif", 100, 100), ("/narrow-2x.gif", 200, 200), ("/fallback.gif", 50, 50)];
    let html = "<picture>
          <source srcset='/a.avif' type='image/avif'>
          <source srcset='/a.heic 1x, /a-2x.heic 2x' type='image/heic'>
          <source srcset='/wide.gif' media='(min-width: 800px)'>
          <source srcset='/narrow.gif, /narrow-2x.gif 2x' type='image/gif'>
          <img id=i src='/fallback.gif' alt=a>
        </picture>";
    // The engine does not decode AVIF and HEIC: it skips those sources.
    let mut h = load(html, 400.0, 1.0, &images);
    assert_eq!(asked(&h), ["/narrow.gif"]);
    assert_eq!(size(&h, "i"), (100.0, 100.0));
    assert_eq!(eval(&mut h, FACTS), r#"["/narrow.gif",100,100,true]"#);
    let two = load(html, 400.0, 2.0, &images);
    assert_eq!(asked(&two), ["/narrow-2x.gif"]);
    assert_eq!(size(&two, "i"), (100.0, 100.0));
    // The media query of a source reads the viewport.
    let wide = load(html, 1000.0, 2.0, &images);
    assert_eq!(asked(&wide), ["/wide.gif"]);
    assert_eq!(size(&wide, "i"), (300.0, 100.0));
    h.page.set_viewport(Viewport { width: 900.0, height: 300.0, device_pixel_ratio: 1.0 });
    h.settle();
    assert_eq!(asked(&h), ["/wide.gif"]);
    // Without a source that matches, the `img` gives the image.
    let plain = load("<picture><source srcset='/a.avif' type='image/avif'><img id=i src='/fallback.gif'></picture>", 400.0, 1.0, &images);
    assert_eq!(asked(&plain), ["/fallback.gif"]);
    assert_eq!(size(&plain, "i"), (50.0, 50.0));
    // A script removes the source: the element selects again.
    eval(&mut h, "document.querySelector('source[media]').remove(); return 0;");
    h.settle();
    assert_eq!(asked(&h), [] as [&str; 0]);
    assert_eq!(eval(&mut h, FACTS), r#"["/narrow.gif",100,100,true]"#);
}

#[test]
fn webp_is_an_image_in_each_place_for_an_image() {
    let webp = |name: &str| std::fs::read(format!("{}/tests/webp/{name}.webp", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let mut h = empty();
    h.net.respond("GET", &url("/a.webp"), ScriptedResponse::new(200, "image/webp", &webp("lossy-q50")));
    h.net.respond("GET", &url("/b.webp"), ScriptedResponse::new(200, "image/webp", &webp("lossless-colors16")));
    // The bytes give the format: the type and the extension are wrong.
    h.net.respond("GET", &url("/c.png"), ScriptedResponse::new(200, "image/png", &webp("alpha-coded")));
    h.net.respond("GET", &url("/d.webp"), ScriptedResponse::new(200, "image/webp", &webp("animation-offset")));
    h.net.respond("GET", &url("/e.webp"), ScriptedResponse::new(200, "image/webp", &webp("lossless-1x1")));
    h.net.respond(
        "GET",
        &url("/page"),
        ScriptedResponse::html(&format!(
            "<!doctype html>{PLAIN}<style>#bg {{ width: 50px; height: 20px; background: url(/b.webp) }}</style>
             <picture><source srcset='/a.avif' type='image/avif'><source srcset='/a.webp' type='image/webp'><img id=i src='/fallback.gif'></picture>
             <div id=bg></div><img id=c src='/c.png'><img id=d src='/d.webp'><img id=e src='/e.webp'><canvas id=canvas width=4 height=4></canvas>"
        )),
    );
    h.page.navigate(&url("/page"));
    h.settle();
    // The `picture` element takes the WebP source, and each request for an image says that the page takes WebP.
    let requests: Vec<_> = h.net.take_requests().into_iter().filter(|r| !r.url.ends_with("/page")).collect();
    let mut paths: Vec<&str> = requests.iter().map(|r| r.url.trim_start_matches(ORIGIN)).collect();
    paths.sort();
    assert_eq!(paths, ["/a.webp", "/b.webp", "/c.png", "/d.webp", "/e.webp"]);
    for request in &requests {
        let accept = request.headers.iter().find(|(name, _)| name == "Accept").map(|(_, value)| value.as_str());
        assert_eq!(accept, Some("image/webp,image/png,image/jpeg,image/*;q=0.8,*/*;q=0.5"), "{}", request.url);
    }
    assert_eq!(eval(&mut h, FACTS), r#"["/a.webp",97,61,true]"#);
    assert_eq!((size(&h, "i"), size(&h, "c"), size(&h, "d"), size(&h, "e")), ((97.0, 61.0), (97.0, 61.0), (97.0, 61.0), (1.0, 1.0)));
    // The background is an image of the display list: 61 by 37 pixels.
    let background = h.page.display_list().items.iter().any(|item| matches!(item, DisplayItem::Image { image, .. } if h.page.image(*image).is_some_and(|i| (i.width, i.height) == (61, 37))));
    assert!(background, "{:?}", h.page.display_list().items);
    // A canvas draws the picture. The pixel of the lossless file is (200, 100, 50); the first frame of the
    // animation does not cover the pixel (0, 0); the alpha plane makes the pixel (60, 30) transparent.
    let pixels = eval(
        &mut h,
        "const y = document.getElementById('canvas').getContext('2d');
         y.drawImage(document.getElementById('e'), 0, 0);
         y.drawImage(document.getElementById('d'), 0, 0, 1, 1, 1, 0, 1, 1);
         y.drawImage(document.getElementById('d'), 36, 12, 1, 1, 2, 0, 1, 1);
         y.drawImage(document.getElementById('c'), 60, 30, 1, 1, 3, 0, 1, 1);
         y.drawImage(document.getElementById('c'), 40, 5, 1, 1, 0, 1, 1, 1);
         const d = y.getImageData(0, 0, 4, 2).data;
         return [[...d.slice(0, 4)], d[7], d[11], d[15], d[19]];",
    );
    assert_eq!(pixels, "[[200,100,50,255],0,255,0,255]");
}

#[test]
fn the_bytes_of_an_image_give_its_format() {
    // A GIF image with the `Content-Type` of a PNG image and the extension of a JPEG image.
    let mut h = empty();
    let mut response = gif(30, 20);
    response.headers = vec![("Content-Type".to_string(), "image/png".to_string())];
    h.net.respond("GET", &url("/photo.jpg"), response);
    h.net.respond("GET", &url("/page"), ScriptedResponse::html("<!doctype html><img id=i src='/photo.jpg'>"));
    h.page.navigate(&url("/page"));
    h.settle();
    assert_eq!(size(&h, "i"), (30.0, 20.0));
}

#[test]
fn an_image_that_failed_shows_an_icon_and_its_alt_text() {
    let mut h = empty();
    h.net.respond("GET", &url("/bad.png"), ScriptedResponse::new(200, "image/png", b"not an image"));
    h.net.respond("GET", &url("/webp.png"), ScriptedResponse::new(200, "image/webp", b"RIFF\x10\0\0\0WEBPVP8 ........"));
    h.net.respond("GET", &url("/ok.gif"), gif(40, 30));
    h.net.hold("GET", &url("/slow.gif"));
    h.net.respond(
        "GET",
        &url("/page"),
        ScriptedResponse::html(&format!(
            "<!doctype html>{PLAIN}<style>div{{height:60px}} img{{vertical-align:top}}</style><script>var log = [];</script>
             <div><img id=b1 src='/missing.png' alt='Photo' onerror=\"log.push('error ' + this.complete + ' ' + this.naturalWidth)\"></div>
             <div><img id=b2 src='/bad.png' alt='A long text' width=100 height=40></div>
             <div><img id=b3 src='/missing.png' alt='' width=100 height=40></div>
             <div><img id=b4 src='/webp.png'></div>
             <div><img id=n1 alt='No source'><img id=n2><img id=n3 width=30 height=20></div>
             <div><img id=s1 src='/slow.gif' alt='Slow'></div>
             <div><img id=s2 src='/slow.gif' alt='Slow' width=80 height=40></div>
             <div><img id=ok src='/ok.gif' alt='Fine' onload=\"log.push('load')\"></div>"
        )),
    );
    h.page.navigate(&url("/page"));
    h.settle();
    let dump = h.page.dump_layout();
    let lines: Vec<&str> = dump.lines().map(str::trim_ascii).collect();
    let after = |id: &str, count: usize| {
        let at = lines.iter().position(|l| l.contains(&format!("<img#{id}>"))).unwrap_or_else(|| panic!("{id} has no box\n{dump}"));
        lines[at..=at + count].join(" | ")
    };
    // Without a size: a box with the icon (20 by 16 with its gap) and the text (5 characters of 10 pixels).
    assert_eq!(after("b1", 3), "block <img#b1> 0,0 70x20 | line 0,0 70x20 | replaced <anon> 0,0 20x16 | text \"Photo\" 20,0 50x20", "{dump}");
    // With a size: the box keeps its size, and it clips its content. The text has two lines.
    assert_eq!(
        after("b2", 5),
        "block <img#b2> 0,60 100x40 | line 0,60 100x20 | replaced <anon> 0,60 20x16 | text \"A long\" 20,60 60x20 | line 0,80 100x20 | text \"text\" 0,80 40x20",
        "{dump}"
    );
    // An empty `alt`: an inline box without content.
    assert!(dump.contains("inline <img#b3> 0,120 0x0"), "{dump}");
    // A format that the engine does not decode, and no `alt` attribute: only the icon.
    assert_eq!(after("b4", 2), "block <img#b4> 0,180 20x20 | line 0,180 20x20 | replaced <anon> 0,180 20x16", "{dump}");
    // No source: the `alt` text, or an empty box, or the box of the size. No icon.
    assert_eq!(after("n1", 2), "block <img#n1> 0,240 90x20 | line 0,240 90x20 | text \"No source\" 0,240 90x20", "{dump}");
    assert_eq!(after("n2", 1), "block <img#n2> 90,240 0x0 | replaced <img#n3> 90,240 30x20", "{dump}");
    // The image loads: the `alt` text, or the box of the size. No icon.
    assert_eq!(after("s1", 2), "block <img#s1> 0,300 40x20 | line 0,300 40x20 | text \"Slow\" 0,300 40x20", "{dump}");
    assert_eq!(after("s2", 0), "replaced <img#s2> 0,360 80x40", "{dump}");
    assert_eq!(after("ok", 0), "replaced <img#ok> 0,420 40x30", "{dump}");
    // The display list has the lines of three icons.
    let lines = h.page.display_list().items.iter().filter(|i| matches!(i, DisplayItem::Line { .. })).count();
    assert_eq!(lines, 9);
    let facts = eval(
        &mut h,
        "const f = (id) => { const i = document.getElementById(id); return [i.complete, i.naturalWidth, i.naturalHeight]; };
         return [log, f('b1'), f('b2'), f('n2'), f('s1'), f('ok')];",
    );
    assert_eq!(facts, r#"[["error true 0","load"],[true,0,0],[true,0,0],[true,0,0],[false,0,0],[true,40,30]]"#);
}

#[test]
fn the_width_and_height_attributes_give_the_ratio_before_the_load() {
    let mut h = empty();
    h.net.hold("GET", &url("/slow.gif"));
    h.net.respond("GET", &url("/square.gif"), gif(50, 50));
    h.net.respond(
        "GET",
        &url("/page"),
        ScriptedResponse::html(&format!(
            "<!doctype html>{PLAIN}<style>img{{display:block;max-width:100%;height:auto}}</style>
             <div style='width:120px'><img id=a src='/slow.gif' width=240 height=180></div>
             <img id=b src='/slow.gif' width=200 height=50 style='width:100px'>
             <img id=c src='/square.gif' width=200 height=50 style='width:100px'>
             <img id=d src='/slow.gif' width=200 style='width:100px'>"
        )),
    );
    h.page.navigate(&url("/page"));
    h.settle();
    // The box has the ratio of the attributes while the image loads.
    assert_eq!(size(&h, "a"), (120.0, 90.0));
    assert_eq!(size(&h, "b"), (100.0, 25.0));
    // An image that is loaded has its own ratio.
    assert_eq!(size(&h, "c"), (100.0, 100.0));
    // One attribute gives no ratio: the box has the default height.
    assert_eq!(size(&h, "d"), (100.0, 24.0));
}

#[test]
fn image_rendering_sets_the_sampling_of_the_image_item() {
    let mut h = load(
        "<style>.art{image-rendering:pixelated} #bg{width:20px;height:20px;background:url(/a.gif) 0 0/20px 20px;image-rendering:crisp-edges}</style>
         <img id=a src='/a.gif' width=40><span class=art><img id=b src='/a.gif' width=40></span>
         <img id=c src='/a.gif' width=40 style='image-rendering:smooth'><div id=bg></div>",
        400.0,
        1.0,
        &[("/a.gif", 4, 4)],
    );
    let samplings: Vec<Sampling> =
        h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Image { sampling, .. } = i { Some(*sampling) } else { None }).collect();
    // The property is inherited: the image in the `span` has the value of the `span`.
    // The background of the block is painted before the images of the line.
    assert_eq!(samplings, [Sampling::Nearest, Sampling::Smooth, Sampling::Nearest, Sampling::Smooth]);
    let values = eval(&mut h, "return ['a', 'b', 'c'].map((id) => getComputedStyle(document.getElementById(id)).imageRendering);");
    assert_eq!(values, r#"["auto","pixelated","smooth"]"#);
    assert_eq!(eval(&mut h, "return [CSS.supports('image-rendering', 'pixelated'), CSS.supports('image-rendering', 'blurry')];"), "[true,false]");
    assert_eq!(eval(&mut h, "const i = document.getElementById('a'); i.loading = 'LAZY'; return [i.loading, i.decoding, i.getAttribute('loading')];"), r#"["lazy","auto","LAZY"]"#);
    // `name` reflects its attribute, and the named property of the document follows the new value.
    let named = "const i = document.getElementById('a'); const before = i.name; i.name = 'pic'; \
                 return [before, i.name, i.getAttribute('name'), document.pic === i];";
    assert_eq!(eval(&mut h, named), r#"["","pic","pic",true]"#);
    // `crossOrigin` is a CORS settings attribute: null for no attribute, `anonymous` for an empty or unknown value.
    let cors = "const out = []; for (const tag of ['img', 'script', 'link']) { const e = document.createElement(tag); \
                out.push(e.crossOrigin); e.crossOrigin = ''; out.push(e.crossOrigin); e.crossOrigin = 'USE-Credentials'; \
                out.push(e.crossOrigin, e.getAttribute('crossorigin')); e.crossOrigin = 'x'; out.push(e.crossOrigin); \
                e.crossOrigin = null; out.push(e.hasAttribute('crossorigin')); } return out;";
    let one = r#"null,"anonymous","use-credentials","USE-Credentials","anonymous",false"#;
    assert_eq!(eval(&mut h, cors), format!("[{one},{one},{one}]"));
}
