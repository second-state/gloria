//! The icons, the theme color, and the manifest for the frame of a browser (`Page::page_info`), and the ICO decoder.

mod common;

use common::{empty, harness, Harness};
use gloria::geom::Color;
use gloria::host::{Request, ScriptedResponse};
use gloria::icons::IconKind;
use gloria::navigate::PageEvent;
use gloria::page::ColorScheme;

const SIZES: &[u8] = include_bytes!("ico/sizes.ico");

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn header<'a>(r: &'a Request, name: &str) -> Option<&'a str> {
    r.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

fn icon_events(h: &mut Harness) -> Vec<(String, bool)> {
    h.page.take_events().into_iter().filter_map(|e| if let PageEvent::IconLoaded { url, ok } = e { Some((url, ok)) } else { None }).collect()
}

fn changes(h: &mut Harness) -> usize {
    h.settle();
    h.page.take_events().iter().filter(|e| **e == PageEvent::PageInfoChanged).count()
}

#[test]
fn the_elements_of_the_document_give_the_icons() {
    let mut h = harness(
        "<base href='/a/'><link rel='shortcut ICON' href='i.png' sizes='16x16 32X32 0x1 01x2 x ax3' type='image/png'><link rel=icon href=//cdn.test/i.svg sizes=any type=image/svg+xml>\
         <link rel=icon href=x.avif type=image/avif><link rel=icon><link rel=icon href='dark.png' media='(prefers-color-scheme: dark)'>\
         <link rel=apple-touch-icon href=apple.png sizes=180x180><link rel='alternate stylesheet' href=s.css><link rel=manifest href=m.json><link rel=manifest href=m2.json>\
         <meta name=theme-color content='not a color'><meta name=Theme-Color media='(prefers-color-scheme: dark)' content='#123'><meta name=theme-color content=' rgb(1 2 3) '><meta name=theme-color content=red>\
         <body><link rel=icon href=body.ico><div id=d></div><script>d.attachShadow({mode: 'open'}).innerHTML = '<link rel=icon href=shadow.ico>'</script>",
    );
    let info = h.page.page_info();
    let icons: Vec<_> = info.icons.iter().map(|i| (i.kind, i.url.as_str(), i.sizes.clone(), i.any_size)).collect();
    assert_eq!(
        icons,
        [
            (IconKind::Icon, "http://portal.test/a/i.png", vec![(16, 16), (32, 32)], false),
            (IconKind::Icon, "http://cdn.test/i.svg", vec![], true),
            (IconKind::AppleTouch, "http://portal.test/a/apple.png", vec![(180, 180)], false),
            (IconKind::Icon, "http://portal.test/a/body.ico", vec![], false),
        ]
    );
    assert_eq!(info.theme_color, Some(Color::rgb(1, 2, 3)));
    assert_eq!(info.manifest.as_deref(), Some("http://portal.test/a/m.json"));
    assert_eq!(changes(&mut h), 1);
    h.page.set_color_scheme(ColorScheme::Dark);
    assert_eq!(changes(&mut h), 1);
    assert_eq!(h.page.page_info().theme_color, Some(Color::rgb(0x11, 0x22, 0x33)));
    assert!(h.page.page_info().icons.iter().any(|i| i.url.ends_with("/dark.png")));
    js(&mut h, "document.querySelector('link').href = 'new.png'");
    assert_eq!(changes(&mut h), 1);
    js(&mut h, "document.body.append('text')");
    assert_eq!(changes(&mut h), 0);
    // The page loads no icon and no manifest itself.
    assert!(h.net.requests().iter().all(|r| !r.url.contains("png") && !r.url.contains("json") && !r.url.contains("ico")), "{:?}", h.net.requests());
}

#[test]
fn a_page_without_an_icon_has_the_default_one() {
    let mut h = harness("<link rel=apple-touch-icon href=a.png>");
    assert_eq!(h.page.page_info().icons.iter().map(|i| i.url.as_str()).collect::<Vec<_>>(), ["http://portal.test/a.png", "http://portal.test/favicon.ico"]);
    h.page.load_html("<p>x", "about:blank");
    h.settle();
    assert!(h.page.page_info().icons.is_empty());
    // A frame has no icons.
    let h = harness("<iframe srcdoc='<link rel=icon href=frame.png><meta name=theme-color content=red>'></iframe>");
    assert_eq!(h.page.page_info().icons.len(), 1);
    assert_eq!(h.page.page_info().theme_color, None);
}

#[test]
fn the_host_asks_for_an_icon() {
    let mut h = empty();
    h.net.respond("GET", "http://portal.test/favicon.ico", ScriptedResponse::new(200, "image/x-icon", SIZES));
    h.page.load_html("<p>x", "http://portal.test/");
    h.settle();
    let url = "http://portal.test/favicon.ico";
    assert!(h.net.requests().is_empty());
    for (size, side) in [(16, 16), (17, 32), (33, 48), (100, 48), (0, 32)] {
        assert!(h.page.request_icon(url, size));
        assert!(h.page.take_icon(url).is_none());
        h.settle();
        assert_eq!(icon_events(&mut h), [(url.to_string(), true)]);
        let image = h.page.take_icon(url).unwrap();
        assert_eq!((image.width, image.height), (side, side), "{size}");
        assert!(h.page.take_icon(url).is_none());
    }
    let r = &h.net.requests()[0];
    assert_eq!(header(r, "Referer"), Some("http://portal.test/"));
    // Only the URLs of the page.
    assert!(!h.page.request_icon("http://portal.test/other", 16));
    assert!(!h.page.request_icon("http://evil.test/favicon.ico", 16));
    // A script does not see the load.
    assert_eq!(js(&mut h, "performance.getEntriesByType('resource').length"), "0");
}

#[test]
fn an_icon_does_not_hold_the_load_event() {
    let mut h = empty();
    h.net.hold("GET", "http://portal.test/i.png");
    h.net.hold("GET", "http://portal.test/p.png");
    h.page.load_html("<link rel=icon href=i.png><img src=p.png><script>window.onload = () => document.title = 'loaded'</script>", "http://portal.test/");
    h.page.pump();
    assert!(h.page.request_icon("http://portal.test/i.png", 16));
    h.net.release("GET", "http://portal.test/p.png");
    h.settle();
    assert_eq!(h.page.title(), "loaded");
    // A new document ends the request.
    h.page.load_html("<p>x", "http://portal.test/2");
    h.net.release("GET", "http://portal.test/i.png");
    h.settle();
    assert!(icon_events(&mut h).is_empty());
}

#[test]
fn svg_and_data_icons_decode() {
    let mut h = harness(
        "<link rel=icon href=\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 2 1'><rect width='2' height='1' fill='red'/></svg>\">\
         <link rel=icon href='data:image/png,broken'>",
    );
    let urls: Vec<String> = h.page.page_info().icons.into_iter().map(|i| i.url).collect();
    assert!(h.page.request_icon(&urls[0], 20));
    let image = h.page.take_icon(&urls[0]).unwrap();
    assert_eq!((image.width, image.height), (20, 20));
    assert_eq!(&image.rgba[(10 * 20 + 10) * 4..][..4], [255, 0, 0, 255]);
    assert!(h.page.request_icon(&urls[1], 20));
    assert_eq!(icon_events(&mut h).iter().map(|e| e.1).collect::<Vec<_>>(), [true, false]);
}

/// The attack tests: the policies of the document, mixed content, cookies, and the limits.
#[test]
fn the_policies_apply_to_an_icon() {
    let mut h = empty();
    h.page.load_html(
        "<meta http-equiv=Content-Security-Policy content=\"img-src 'self'\"><link rel=icon href=http://cdn.test/i.png><link rel=icon href='data:image/png,x'><link rel=icon href=/ok.png>",
        "http://portal.test/",
    );
    h.settle();
    let urls: Vec<String> = h.page.page_info().icons.into_iter().map(|i| i.url).collect();
    for url in &urls {
        h.page.request_icon(url, 16);
    }
    h.settle();
    assert_eq!(h.net.requests().iter().map(|r| r.url.as_str()).collect::<Vec<_>>(), ["http://portal.test/ok.png"]);
    assert_eq!(icon_events(&mut h).len(), 3);

    let mut h = empty();
    h.page.load_html("<link rel=icon href=http://cdn.test/i.png>", "https://portal.test/");
    h.settle();
    h.page.request_icon("http://cdn.test/i.png", 16);
    h.settle();
    // The page asks with TLS, as for an `img` element.
    assert!(h.net.requests().iter().all(|r| r.url.starts_with("https:")), "{:?}", h.net.requests());
}

#[test]
fn an_icon_of_another_site_gets_no_lax_cookie_and_anonymous_gets_none() {
    let mut h = empty();
    let set = |path: &str, cookie: &str| ScriptedResponse::html(&format!("<link rel=icon href=https://cdn.test/a><link rel=icon crossorigin href=https://cdn.test/b><p>{path}")).header("Set-Cookie", cookie);
    h.net.respond("GET", "https://cdn.test/", ScriptedResponse::html("<p>x").header("Set-Cookie", "lax=1").header("Set-Cookie", "none=1; SameSite=None; Secure"));
    h.net.respond("GET", "https://portal.test/", set("/", "own=1"));
    h.page.navigate("https://cdn.test/");
    h.settle();
    h.page.navigate("https://portal.test/");
    h.settle();
    h.net.take_requests();
    h.page.request_icon("https://cdn.test/a", 16);
    h.page.request_icon("https://cdn.test/b", 16);
    h.settle();
    let requests = h.net.requests();
    assert_eq!((header(&requests[0], "Sec-Fetch-Dest"), header(&requests[0], "Sec-Fetch-Mode")), (Some("image"), Some("no-cors")));
    assert_eq!(header(&requests[0], "Cookie"), Some("none=1"));
    assert_eq!((header(&requests[1], "Cookie"), header(&requests[1], "Origin")), (None, Some("https://portal.test")));
}

#[test]
fn a_script_cannot_make_the_lists_large() {
    let mut h = harness("<script>for (let i = 0; i < 5000; i++) { const l = document.createElement('link'); l.rel = 'icon'; l.href = 'i' + i; document.head.append(l) }</script>");
    let urls: Vec<String> = h.page.page_info().icons.into_iter().map(|i| i.url).collect();
    assert_eq!(urls.len(), 64);
    assert_eq!(urls.iter().filter(|u| h.page.request_icon(u, 16)).count(), 16);
    let mut h = harness("<script>const l = document.createElement('link'); l.rel = 'icon'; l.href = 'data:,' + 'x'.repeat(3e6); document.head.append(l)</script>");
    assert_eq!(h.page.page_info().icons.len(), 1);
    // A large file stops.
    let url = "http://portal.test/favicon.ico";
    h.net.respond("GET", url, ScriptedResponse::new(200, "image/png", &vec![0; 5 << 20]));
    h.page.request_icon(url, 16);
    h.settle();
    assert_eq!(icon_events(&mut h), [(url.to_string(), false)]);
}

// ---- The ICO decoder. The pixels come from Chrome 159. ----

#[test]
fn the_ico_files_have_the_pixels_of_chrome() {
    const R: [u8; 4] = [255, 0, 0, 255];
    const G: [u8; 4] = [0, 128, 0, 255];
    const B: [u8; 4] = [0, 0, 255, 255];
    const C: [u8; 4] = [0, 0, 0, 0];
    let files: [(&str, &[u8], [[u8; 4]; 6]); 8] = [
        ("b1", include_bytes!("ico/b1.ico"), [R, R, R, C, G, C]),
        ("b4", include_bytes!("ico/b4.ico"), [R, G, C, B, R, R]),
        ("b8", include_bytes!("ico/b8.ico"), [R, G, C, B, R, R]),
        ("b16", include_bytes!("ico/b16.ico"), [R, [0, 132, 0, 255], C, B, R, R]),
        ("b24", include_bytes!("ico/b24.ico"), [R, G, C, B, R, R]),
        ("b32", include_bytes!("ico/b32.ico"), [R, G, C, B, R, R]),
        ("mask32", include_bytes!("ico/mask32.ico"), [R, G, C, B, R, R]),
        ("cursor", include_bytes!("ico/cursor.cur"), [R, G, C, B, R, R]),
    ];
    for (name, data, want) in files {
        let image = gloria::image::decode(data).unwrap_or_else(|| panic!("{name} does not decode"));
        assert_eq!((image.width, image.height), (9, 5), "{name}");
        let at = |x: usize, y: usize| -> [u8; 4] { image.rgba[(y * 9 + x) * 4..][..4].try_into().unwrap() };
        let got = [at(0, 0), at(0, 4), at(4, 4), at(8, 4), at(7, 0), at(8, 0)];
        // The color of a pixel without alpha does not show.
        let same = got.iter().zip(&want).all(|(a, b)| a == b || (a[3] == 0 && b[3] == 0));
        assert!(same, "{name}: {got:?}");
    }
    let image = gloria::image::decode(SIZES).unwrap();
    assert_eq!((image.width, &image.rgba[..4]), (48, &B[..]));
    // An `img` element shows the file.
    let mut h = empty();
    h.net.respond("GET", "http://portal.test/i.ico", ScriptedResponse::new(200, "image/x-icon", SIZES));
    h.page.load_html("<picture><source type=image/x-icon srcset=i.ico><img src=no.png id=i></picture>", "http://portal.test/");
    h.settle();
    assert_eq!(js(&mut h, "i.naturalWidth"), "48");
}

#[test]
fn a_damaged_ico_file_does_not_stop_the_page() {
    let files: [&[u8]; 6] = [SIZES, include_bytes!("ico/b1.ico"), include_bytes!("ico/b8.ico"), include_bytes!("ico/b16.ico"), include_bytes!("ico/b24.ico"), include_bytes!("ico/mask32.ico")];
    let mut seed = 7u32;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as usize
    };
    for data in files {
        for end in 0..data.len().min(200) {
            gloria::image::decode(&data[..end]);
        }
        for _ in 0..3000 {
            let mut data = data.to_vec();
            for _ in 0..1 + next() % 4 {
                let at = next() % data.len().min(120);
                data[at] = [0, 1, 0x7F, 0x80, 0xFF, next() as u8][next() % 6];
            }
            gloria::image::decode(&data);
        }
    }
    // A file with a large directory, in which each entry is the full file.
    let mut data = vec![0, 0, 1, 0, 0xFF, 0xFF];
    for _ in 0..0xFFFF {
        data.extend([0, 0, 0, 0, 1, 0, 32, 0, 0xFF, 0xFF, 0xFF, 0x7F, 0, 0, 0, 0]);
    }
    assert!(gloria::image::decode(&data).is_none());
}
