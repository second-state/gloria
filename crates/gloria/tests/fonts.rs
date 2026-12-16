//! Web fonts: the page asks for the font file of an `@font-face` rule when text uses the face, gives the bytes
//! to the Text interface, and lays out the text again.
//!
//! The host is `FixedText::with_web_fonts`: a character that a web font draws is 1 em wide, and each other
//! character is 0.5 em wide. The font size is 20px, so a letter is 10px wide in the fallback font and 20px wide
//! in a web font.

mod common;

use common::{Harness, ORIGIN, PLAIN};
use gloria::host::{FixedText, FontFormats, ManualClock, ResourceKind, ScriptedNetwork, ScriptedResponse, TestEntropy};
use gloria::page::{Hosts, LogLevel, Page, Viewport};

/// The bytes of a file that `FixedText` takes as a TrueType font.
const TTF: &[u8] = &[0, 1, 0, 0, 0xAA, 0xBB];
const WOFF: &[u8] = b"wOFF-not-a-real-font";

/// A page with a host that adds fonts. The second value is a clone of the host: it reads the fonts.
fn start(text: FixedText) -> (Harness, FixedText) {
    let net = ScriptedNetwork::new();
    let clock = ManualClock::new();
    let hosts = Hosts { text: Box::new(text.clone()), network: Box::new(net.clone()), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    (Harness { page, net, clock }, text)
}

fn load(h: &mut Harness, html: &str) {
    h.page.load_html(&format!("{PLAIN}{html}"), &format!("{ORIGIN}/"));
    h.settle();
}

fn font(h: &Harness, path: &str, bytes: &[u8]) {
    h.net.respond("GET", &format!("{ORIGIN}/{path}"), ScriptedResponse::new(200, "font/ttf", bytes));
}

/// The paths of the font requests since the last call.
fn font_requests(h: &Harness) -> Vec<String> {
    h.net.take_requests().into_iter().filter(|r| r.kind == ResourceKind::Font).map(|r| r.url.replace(ORIGIN, "")).collect()
}

fn warnings(h: &mut Harness) -> Vec<String> {
    h.page.take_log().into_iter().filter(|e| matches!(e.level, LogLevel::Warn | LogLevel::Error)).map(|e| e.text).collect()
}

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"));
    h.settle();
    out
}

#[test]
fn a_font_loads_when_text_uses_its_family() {
    let (mut h, text) = start(FixedText::with_web_fonts());
    font(&h, "icons.ttf", TTF);
    font(&h, "other.ttf", TTF);
    load(
        &mut h,
        "<style>@font-face { font-family: Icons; src: url(icons.ttf) } @font-face { font-family: Other; src: url(other.ttf) }
         .i { font-family: 'icons', sans-serif } .o { font-family: Other } #hidden { display: none } #empty::before { content: '' }</style>
         <span id=plain>abcd</span><br><span id=hidden class=o>abcd</span><span id=empty class=o></span>",
    );
    // No text uses a family of the rules: the page asks for no file.
    assert_eq!(font_requests(&h), Vec::<String>::new());
    assert!(text.web_fonts().is_empty());
    assert_eq!(h.rect("plain").width, 40.0);
    // A script gives the text the family. The comparison of the names ignores the case.
    eval(&mut h, "document.getElementById('plain').className = 'i'");
    assert_eq!(font_requests(&h), ["/icons.ttf"]);
    let fonts = text.web_fonts();
    assert_eq!(fonts.len(), 1);
    assert_eq!((fonts[0].family.as_str(), fonts[0].weight, fonts[0].italic, fonts[0].bytes), ("Icons", (400, 400), false, TTF.len()));
    assert_eq!(fonts[0].unicode_ranges, [(0, 0x10FFFF)]);
    // The text has the new font: layout ran again.
    assert_eq!(h.rect("plain").width, 80.0);
    assert!(warnings(&mut h).is_empty());
    h.page.check_incremental().unwrap();
    // The page asks one time for a file.
    eval(&mut h, "document.body.appendChild(document.createElement('p')).className = 'i'; document.body.lastChild.textContent = 'more'");
    assert_eq!(font_requests(&h), Vec::<String>::new());
    assert_eq!(text.web_fonts().len(), 1);
}

#[test]
fn generated_content_uses_a_font() {
    // The usual icon font: the text is the content of `::before`.
    let (mut h, text) = start(FixedText::with_web_fonts());
    font(&h, "fa.ttf", TTF);
    load(&mut h, "<style>@font-face { font-family: 'Font Awesome'; src: url(fa.ttf) } .fa::before { font-family: 'Font Awesome'; content: '\\f007' }</style><i class=fa id=i></i>");
    assert_eq!(font_requests(&h), ["/fa.ttf"]);
    assert_eq!(text.web_fonts().len(), 1);
    assert_eq!(h.rect("i").width, 20.0);
}

#[test]
fn the_page_selects_the_face_of_the_weight_the_style_and_the_range() {
    let (mut h, text) = start(FixedText::with_web_fonts());
    for name in ["regular", "bold", "italic", "greek", "latin"] {
        font(&h, &format!("{name}.ttf"), TTF);
    }
    load(
        &mut h,
        "<style>@font-face { font-family: F; src: url(regular.ttf) } @font-face { font-family: F; src: url(bold.ttf); font-weight: 700 }
         @font-face { font-family: F; src: url(italic.ttf); font-style: italic }
         @font-face { font-family: G; src: url(greek.ttf); unicode-range: U+370-3FF } @font-face { font-family: G; src: url(latin.ttf); unicode-range: U+0-FF }
         .f { font-family: F } .g { font-family: G }</style>
         <b class=f id=b>bold</b><br><span class=g id=g>latin</span><br><span class=g id=mixed></span>",
    );
    // Bold text asks for the bold face only. Latin text asks for the face whose range has its characters.
    assert_eq!(font_requests(&h), ["/bold.ttf", "/latin.ttf"]);
    assert_eq!(h.rect("b").width, 80.0);
    assert_eq!(h.rect("g").width, 100.0);
    eval(&mut h, "document.body.appendChild(document.createElement('i')).className = 'f'; document.body.lastChild.textContent = 'x'");
    assert_eq!(font_requests(&h), ["/italic.ttf"]);
    // Greek text asks for the second face of the family. A character of no range has the fallback font.
    eval(&mut h, "document.getElementById('mixed').textContent = 'a\\u03B1\\u0416'");
    assert_eq!(font_requests(&h), ["/greek.ttf"]);
    assert_eq!(h.rect("mixed").width, 50.0);
    let fonts = text.web_fonts();
    assert_eq!(fonts.iter().map(|f| (f.weight, f.italic)).collect::<Vec<_>>(), [((700, 700), false), ((400, 400), false), ((400, 400), true), ((400, 400), false)]);
    assert_eq!(fonts[3].unicode_ranges, [(0x370, 0x3FF)]);
    h.page.check_incremental().unwrap();
}

#[test]
fn the_page_asks_for_the_first_file_whose_format_the_host_reads() {
    const CSS: &str = "<style>@font-face { font-family: F; src: local('F'), url(f.woff2) format('woff2'), url(f.eot), url(f.woff) format('woff'), url(f.ttf) format('truetype') }
        @font-face { font-family: Only2; src: url(only.woff2) } @font-face { font-family: Unknown; src: url(font.php?id=3) }</style>
        <span style='font-family: F' id=f>ab</span><span style='font-family: Only2'>cd</span><span style='font-family: Unknown' id=u>ef</span>";
    // The host reads WOFF and TrueType. The page decodes WOFF 2 for it, so the WOFF 2 file is the first file that
    // the host can use; the host gets the TrueType file that it contains.
    let (mut h, text) = start(FixedText::with_web_fonts());
    let woff2 = include_bytes!("fonts/test.woff2");
    font(&h, "f.woff2", woff2);
    font(&h, "only.woff2", b"wOF2-not-a-real-font");
    font(&h, "font.php?id=3", TTF);
    load(&mut h, CSS);
    assert_eq!(font_requests(&h), ["/f.woff2", "/only.woff2", "/font.php?id=3"]);
    let fonts = text.web_fonts();
    assert_eq!(fonts.iter().map(|f| f.family.as_str()).collect::<Vec<_>>(), ["F", "Unknown"]);
    assert_eq!(fonts[0].bytes, gloria::woff2::decode(woff2, 1 << 20).unwrap().len());
    assert!(warnings(&mut h).iter().any(|w| w.contains("only.woff2") && w.contains("WOFF 2")));
    assert_eq!((h.rect("f").width, h.rect("u").width), (40.0, 40.0));
    // A host without the function for fonts: the page asks for no file, and the text has the fallback font.
    let (mut h, text) = start(FixedText::new());
    assert_eq!(gloria::host::TextHost::font_formats(&text), FontFormats::NONE);
    load(&mut h, CSS);
    assert_eq!(font_requests(&h), Vec::<String>::new());
    assert_eq!(h.rect("f").width, 20.0);
    assert!(warnings(&mut h).is_empty());
}

#[test]
fn a_font_that_fails_leaves_the_fallback_font() {
    let (mut h, text) = start(FixedText::with_web_fonts());
    font(&h, "bad.ttf", b"<html>not a font</html>");
    h.net.respond("GET", &format!("{ORIGIN}/gone.ttf"), ScriptedResponse::new(404, "text/html", b"no"));
    font(&h, "large.ttf", &[&[0u8, 1, 0, 0][..], &vec![0u8; gloria::font::MAX_FONT_FILE_BYTES][..]].concat());
    load(
        &mut h,
        "<style>@font-face { font-family: Bad; src: url(bad.ttf) } @font-face { font-family: Gone; src: url(gone.ttf) } @font-face { font-family: Missing; src: url(missing.ttf) }
         @font-face { font-family: Large; src: url(large.ttf) }</style>
         <span style='font-family: Bad' id=a>ab</span><span style='font-family: Gone'>cd</span><span style='font-family: Missing'>ef</span><span style='font-family: Large'>gh</span>",
    );
    assert_eq!(font_requests(&h), ["/bad.ttf", "/gone.ttf", "/missing.ttf", "/large.ttf"]);
    assert!(text.web_fonts().is_empty());
    assert_eq!(h.rect("a").width, 20.0);
    let log = warnings(&mut h);
    assert_eq!(log.len(), 4, "{log:?}");
    assert!(log.iter().any(|l| l.contains("bad.ttf") && l.contains("\"Bad\"") && l.contains("not a font")), "{log:?}");
    assert!(log.iter().any(|l| l.contains("large.ttf") && l.contains("larger than the limit")), "{log:?}");
    // The page does not ask again after a failure.
    eval(&mut h, "document.body.appendChild(document.createElement('p')).style.fontFamily = 'Bad'; document.body.lastChild.textContent = 'x'");
    assert_eq!(font_requests(&h), Vec::<String>::new());
    assert!(!h.settle().loading);
}

#[test]
fn a_font_of_another_origin_needs_cors() {
    let (mut h, text) = start(FixedText::with_web_fonts());
    h.net.respond("GET", "http://fonts.test/closed.ttf", ScriptedResponse::new(200, "font/ttf", TTF));
    h.net.respond("GET", "http://fonts.test/open.ttf", ScriptedResponse::new(200, "font/ttf", TTF).header("Access-Control-Allow-Origin", "*"));
    font(&h, "same.ttf", TTF);
    load(
        &mut h,
        "<script>document.cookie = 'session=1';</script><style>@font-face { font-family: Closed; src: url(http://fonts.test/closed.ttf) } @font-face { font-family: Open; src: url(http://fonts.test/open.ttf) }
         @font-face { font-family: Same; src: url(same.ttf) }</style>
         <span style='font-family: Closed' id=c>ab</span><span style='font-family: Open' id=o>cd</span><span style='font-family: Same' id=s>ef</span>",
    );
    let requests: Vec<_> = h.net.take_requests().into_iter().filter(|r| r.kind == ResourceKind::Font).collect();
    let header = |url: &str, name: &str| {
        let r = requests.iter().find(|r| r.url.ends_with(url)).unwrap_or_else(|| panic!("no request for {url}"));
        r.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone())
    };
    // A request to another origin has the `Origin` header and no cookie.
    assert_eq!(header("closed.ttf", "Origin").as_deref(), Some(ORIGIN));
    assert_eq!(header("same.ttf", "Origin"), None);
    assert_eq!(header("same.ttf", "Cookie").as_deref(), Some("session=1"));
    assert_eq!((h.rect("c").width, h.rect("o").width, h.rect("s").width), (20.0, 40.0, 40.0));
    assert_eq!(text.web_fonts().iter().map(|f| f.family.clone()).collect::<Vec<_>>(), ["Open", "Same"]);
    let log = warnings(&mut h);
    assert!(log.iter().any(|l| l.contains("closed.ttf") && l.contains("another origin")), "{log:?}");
}

#[test]
fn font_display_limits_the_time_for_the_swap() {
    for (display, wait, used) in [("optional", 50.0, true), ("optional", 150.0, false), ("fallback", 3000.0, true), ("fallback", 3200.0, false), ("swap", 60000.0, true), ("block", 60000.0, true), ("auto", 60000.0, true)] {
        let (mut h, text) = start(FixedText::with_web_fonts());
        font(&h, "f.ttf", TTF);
        h.page.load_html(&format!("{PLAIN}<style>@font-face {{ font-family: F; src: url(f.ttf); font-display: {display} }}</style><span style='font-family: F' id=s>ab</span>"), &format!("{ORIGIN}/"));
        // The request starts in a pump. The answer comes in the next pump, after the clock moved.
        for _ in 0..8 {
            if h.net.requests().iter().any(|r| r.kind == ResourceKind::Font) {
                break;
            }
            h.page.pump();
        }
        // The text shows in the fallback font while the file loads.
        assert_eq!(h.rect("s").width, 20.0, "{display}");
        h.clock.advance(wait);
        h.settle();
        assert_eq!(text.web_fonts().len(), usize::from(used), "{display} after {wait} ms");
        assert_eq!(h.rect("s").width, if used { 40.0 } else { 20.0 }, "{display} after {wait} ms");
        assert!(warnings(&mut h).is_empty());
    }
}

#[test]
fn a_document_asks_for_a_limited_number_of_files() {
    let (mut h, text) = start(FixedText::with_web_fonts());
    let mut html = String::from("<style>");
    for i in 0..gloria::font::MAX_FONT_FILES + 4 {
        font(&h, &format!("f{i}.ttf"), TTF);
        html.push_str(&format!("@font-face {{ font-family: F{i}; src: url(f{i}.ttf) }}"));
    }
    html.push_str("</style>");
    for i in 0..gloria::font::MAX_FONT_FILES + 4 {
        html.push_str(&format!("<span style='font-family: F{i}'>a</span>"));
    }
    load(&mut h, &html);
    assert_eq!(font_requests(&h).len(), gloria::font::MAX_FONT_FILES);
    assert_eq!(text.web_fonts().len(), gloria::font::MAX_FONT_FILES);
    // A sheet keeps a limited number of rules.
    let css: String = (0..gloria::font::MAX_FONT_FACE_RULES + 10).map(|i| format!("@font-face {{ font-family: F{i}; src: url(f{i}.ttf) }}")).collect();
    assert_eq!(gloria::css::sheet::parse_stylesheet(&css, false).font_faces.len(), gloria::font::MAX_FONT_FACE_RULES);
}

#[test]
fn a_data_url_is_a_font_file() {
    let (mut h, text) = start(FixedText::with_web_fonts());
    // The bytes 00 01 00 00 AA BB in base64.
    load(&mut h, "<style>@font-face { font-family: D; src: url(data:font/ttf;base64,AAEAAKq7) } @font-face { font-family: E; src: url('data:font/ttf;base64,AAEAAKq7') format('embedded-opentype') }</style><span style='font-family: D' id=d>ab</span><span style='font-family: E' id=e>ab</span>");
    assert_eq!(font_requests(&h), Vec::<String>::new());
    // The second font names a format that the host does not read.
    assert_eq!(text.web_fonts().iter().map(|f| (f.family.clone(), f.bytes)).collect::<Vec<_>>(), [("D".to_string(), 6)]);
    assert_eq!((h.rect("d").width, h.rect("e").width), (40.0, 20.0));
    h.page.check_incremental().unwrap();
}

#[test]
fn a_family_after_a_generic_family_does_not_load() {
    let (mut h, _text) = start(FixedText::with_web_fonts());
    font(&h, "late.ttf", TTF);
    font(&h, "first.ttf", TTF);
    load(&mut h, "<style>@font-face { font-family: Late; src: url(late.ttf) } @font-face { font-family: First; src: url(first.ttf) }</style><span style='font-family: Arial, First, system-ui, Late'>ab</span>");
    assert_eq!(font_requests(&h), ["/first.ttf"]);
}

#[test]
fn a_rule_of_a_shadow_tree_is_a_rule_of_the_document() {
    let (mut h, text) = start(FixedText::with_web_fonts());
    font(&h, "shadow.ttf", TTF);
    load(
        &mut h,
        "<div id=host><template shadowrootmode=open><style>@font-face { font-family: S; src: url(shadow.ttf) } p { font-family: S; margin: 0 }</style><p>in</p></template></div>
         <span style='font-family: S' id=out>ab</span>",
    );
    assert_eq!(font_requests(&h), ["/shadow.ttf"]);
    assert_eq!(text.web_fonts().len(), 1);
    // The family is known in the document tree too.
    assert_eq!(h.rect("out").width, 40.0);
}

#[test]
fn a_font_leaves_the_host_with_its_rule_and_with_its_document() {
    let (mut h, text) = start(FixedText::with_web_fonts());
    font(&h, "a.ttf", TTF);
    font(&h, "b.ttf", TTF);
    let html = "<style id=sa>@font-face { font-family: A; src: url(a.ttf) }</style><style>@font-face { font-family: B; src: url(b.ttf) }</style>
        <span style='font-family: A' id=a>ab</span><span style='font-family: B' id=b>cd</span>";
    load(&mut h, html);
    assert_eq!(text.web_fonts().len(), 2);
    // A script removes a sheet: its font goes away, and the text has the fallback font again.
    eval(&mut h, "document.getElementById('sa').remove()");
    assert_eq!(text.web_fonts().iter().map(|f| f.family.clone()).collect::<Vec<_>>(), ["B"]);
    assert_eq!((h.rect("a").width, h.rect("b").width), (20.0, 40.0));
    h.page.check_incremental().unwrap();
    // A sheet with the same rule comes back: the page keeps the font of the rule that stayed, and loads the other.
    eval(&mut h, "const s = document.createElement('style'); s.textContent = '@font-face { font-family: A; src: url(a.ttf) } @font-face { font-family: B; src: url(b.ttf) }'; document.head.appendChild(s)");
    assert_eq!(text.web_fonts().len(), 2);
    assert_eq!(h.rect("a").width, 40.0);
    // A new document: the fonts of the old one leave the host.
    h.net.take_requests();
    load(&mut h, "<p id=p>plain</p>");
    h.page.eval("1").unwrap();
    h.settle();
    assert!(text.web_fonts().is_empty(), "{:?}", text.web_fonts());
    // The page goes away with its fonts.
    load(&mut h, html);
    assert_eq!(text.web_fonts().len(), 2);
    drop(h);
    assert!(text.web_fonts().is_empty());
}

#[test]
fn the_load_event_waits_for_a_font() {
    let (mut h, _text) = start(FixedText::with_web_fonts());
    font(&h, "f.ttf", TTF);
    load(&mut h, "<style>@font-face { font-family: F; src: url(f.ttf) }</style><span style='font-family: F' id=s>ab</span><script>globalThis.width = -1; addEventListener('load', () => { width = document.getElementById('s').offsetWidth; });</script>");
    assert_eq!(eval(&mut h, "return width"), "40");
}

#[test]
fn a_file_that_fails_gives_the_next_entry_of_src() {
    let (mut h, text) = start(FixedText::with_web_fonts());
    // The first file is not on the server, the second one is not a WOFF 2 file, and the third one is a font.
    font(&h, "bad.woff2", b"wOF2-not-a-real-font");
    font(&h, "good.ttf", TTF);
    load(&mut h, "<style>@font-face { font-family: N; src: url(none.ttf), url(bad.woff2) format('woff2'), url(good.ttf), url(more.ttf) }
        @font-face { font-family: Z; src: url(z1.ttf), url(z2.ttf) }</style>
        <span style='font-family: N' id=n>ab</span><span style='font-family: Z' id=z>ab</span>");
    let mut requests = font_requests(&h);
    requests.sort();
    assert_eq!(requests, ["/bad.woff2", "/good.ttf", "/none.ttf", "/z1.ttf", "/z2.ttf"]);
    assert_eq!(text.web_fonts().iter().map(|f| f.family.as_str()).collect::<Vec<_>>(), ["N"]);
    assert_eq!((h.rect("n").width, h.rect("z").width), (40.0, 20.0));
    assert_eq!(warnings(&mut h).len(), 4);
    h.page.check_incremental().unwrap();
}

#[test]
fn the_text_of_an_svg_element_uses_a_web_font() {
    let (mut h, _) = start(FixedText::with_web_fonts());
    font(&h, "f.ttf", TTF);
    font(&h, "g.ttf", TTF);
    let css = "<style>@font-face { font-family: F; src: url(f.ttf) } @font-face { font-family: G; src: url(g.ttf) } svg { font-size: 10px; display: block } .f { font-family: F } .g { font-family: G }</style>";
    // An SVG file does not see the fonts of the document.
    let file = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='40' height='10'%3E%3Ctext y='9' font-size='10' font-family='F'%3Ea%3C/text%3E%3C/svg%3E";
    load(&mut h, &format!("{css}<svg id=s width=40 height=10><g class=f><text y=9>a</text></g><text id=t display=none class=g>b</text></svg><img alt='' src=\"{file}\">"));
    assert_eq!(font_requests(&h), ["/f.ttf"]);
    let width = |h: &Harness, index: usize| {
        let mut images = h.page.display_list().items.iter().filter_map(|i| if let gloria::paint::DisplayItem::Image { image, .. } = i { h.page.image(*image) } else { None });
        let image = images.nth(index).expect("a drawing");
        (0..image.width as usize).filter(|x| image.rgba[(5 * image.width as usize + x) * 4 + 3] == 255).count()
    };
    assert_eq!((width(&h, 0), width(&h, 1)), (10, 5));
    // New text in a drawing asks for its font, also if no box changes.
    eval(&mut h, "const t = document.getElementById('t'); t.setAttribute('x', '20'); t.setAttribute('y', '9'); t.removeAttribute('display'); return 0;");
    assert_eq!(font_requests(&h), ["/g.ttf"]);
    assert_eq!(width(&h, 0), 20);
}
