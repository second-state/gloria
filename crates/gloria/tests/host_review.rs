//! The attack tests of an independent review of the host features: the text search, the icons, the downloads, the full
//! screen, and the print events.

mod common;

use common::{empty, harness, Harness, PLAIN};
use gloria::find::FindOptions;
use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;
use std::time::{Duration, Instant};

const A: &str = "http://a.test";
const B: &str = "http://b.test";

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The limit of a time. The code of a debug build is many times slower, and a test with GC stress has no limit.
fn limit(seconds: u64) -> Duration {
    if stress() {
        return Duration::MAX;
    }
    Duration::from_secs(seconds * if cfg!(debug_assertions) { 20 } else { 1 })
}

fn stress() -> bool {
    std::env::var_os("GLORIA_GC_STRESS").is_some()
}

/// Collects the nodes that nothing holds.
fn collect(h: &mut Harness) {
    h.page.gc();
}

/// A page with the full screen.
fn screen(html: &str) -> Harness {
    let mut h = empty();
    h.page.set_fullscreen_supported(true);
    h.page.load_html(&format!("<!doctype html>{PLAIN}<script>var log = []; const $ = (id) => document.getElementById(id);</script>{html}"), &format!("{A}/"));
    h.settle();
    h.page.take_events();
    h
}

/// The user presses a key, a script asks, and the host shows the page on the full screen.
fn fill(h: &mut Harness, id: &str) {
    h.key("a");
    js(h, &format!("$('{id}').requestFullscreen().catch((e) => log.push(e.name)); 0"));
    h.settle();
    h.page.set_fullscreen(true);
    h.settle();
}

// ---- The text search ----

/// Each line of a text control was one copy of its value.
#[test]
fn a_control_with_many_lines_does_not_stop_the_search() {
    let mut h = harness(&format!("{PLAIN}<textarea id=t></textarea>"));
    js(&mut h, "t.value = '\\n'.repeat(1000000) + 'needle'; 0");
    h.settle();
    let start = Instant::now();
    h.page.find("needle", FindOptions::default());
    for _ in 0..20 {
        h.page.pump();
    }
    let r = h.page.find_result().unwrap();
    assert_eq!((r.matches, r.complete), (1, true));
    assert!(start.elapsed() < limit(5), "{:?}", start.elapsed());
}

/// The paint copied the text of a line for each match in it.
#[test]
fn many_matches_in_one_line_do_not_make_the_page_blank() {
    let mut h = harness(&format!("{PLAIN}<pre id=t style='margin:0'></pre><p id=p>text</p>"));
    js(&mut h, "t.textContent = 'ab'.repeat(40000); 0");
    h.settle();
    h.page.take_events();
    let before = h.page.layout_memory().0;
    let start = Instant::now();
    assert_eq!(h.page.find("a", FindOptions::default()).matches, 40000);
    h.settle();
    assert!(start.elapsed() < limit(5), "{:?}", start.elapsed());
    assert!(!h.page.take_events().iter().any(|e| matches!(e, PageEvent::OutOfMemory { .. })));
    assert!(h.page.display_list().items.len() > 1);
    assert!(h.page.layout_memory().0 < before + (40 << 20), "{} {before}", h.page.layout_memory().0);
}

/// The same for the value of a control.
#[test]
fn many_matches_in_one_control_do_not_stop_the_paint() {
    let mut h = harness(&format!("{PLAIN}<input id=t>"));
    js(&mut h, "t.value = 'ab'.repeat(40000); 0");
    h.settle();
    let start = Instant::now();
    assert_eq!(h.page.find("a", FindOptions::default()).matches, 40000);
    h.settle();
    assert!(start.elapsed() < limit(5), "{:?}", start.elapsed());
}

/// The search keeps nodes between two calls of the host. A script can remove them, and the collector frees them.
#[test]
fn the_end_of_a_search_does_not_use_old_nodes() {
    for change in ["p.remove()", "p.firstChild.data = ''", "p.firstChild.data = '\u{e9}\u{e9}\u{e9}\u{e9}'", "document.body.textContent = ''", "p.firstChild.splitText(3)"] {
        for select in [true, false] {
            let mut h = harness("<p id=p>a needle</p>");
            h.page.find("needle", FindOptions::default());
            h.settle();
            js(&mut h, &format!("{change}; 0"));
            collect(&mut h);
            js(&mut h, "for (let i = 0; i < 100; i++) document.createElement('b'); 0");
            h.page.end_find(select);
            h.settle();
            js(&mut h, "getSelection().toString()");
            h.page.copy();
        }
    }
}

/// Content without boxes changes without a layout.
#[test]
fn hidden_content_can_change_during_a_search() {
    for outer in ["<div id=a hidden=until-found>", "<details id=a><summary>s</summary>"] {
        for change in ["p.remove()", "p.firstChild.data = 'x'", "p.firstChild.data = 'xx needle'", "p.firstChild.data = '\u{20ac}\u{20ac}\u{20ac}'", "p.textContent = 'needle needle'"] {
            let mut h = harness(&format!("<p>needle</p>{outer}<p id=p>a needle</p></div>"));
            assert_eq!(h.page.find("needle", FindOptions::default()).matches, 2);
            h.settle();
            js(&mut h, &format!("{change}; 0"));
            collect(&mut h);
            js(&mut h, "for (let i = 0; i < 100; i++) document.createElement('b'); 0");
            h.settle();
            let want = match change {
                "p.textContent = 'needle needle'" => 3,
                "p.firstChild.data = 'xx needle'" => 2,
                _ => 1,
            };
            assert_eq!(h.page.find_result().unwrap().matches, want, "{outer} {change}");
            h.page.find_next(true);
            h.settle();
            h.page.end_find(true);
        }
    }
}

/// The search of a long text stops in the middle of a node, and the text changes before the next part.
#[test]
fn the_text_can_change_between_two_parts_of_a_search() {
    for (outer, change) in [("hidden=until-found", "p.firstChild.data = '\u{20ac}'.repeat(900000)"), ("hidden=until-found", "p.firstChild.data = ''"), ("", "p.firstChild.data = '\u{20ac}'.repeat(900000)"), ("", "p.firstChild.data = ''")] {
        let mut h = harness(&format!("<div {outer}><p id=p>x</p></div>"));
        js(&mut h, "p.firstChild.data = 'a'.repeat(2500000); 0");
        h.settle();
        assert!(!h.page.find("needle", FindOptions::default()).complete);
        js(&mut h, &format!("{change}; 0"));
        for _ in 0..8 {
            h.page.pump();
        }
        assert_eq!(h.page.find_result().unwrap().matches, 0);
    }
}

/// The listeners of `beforematch` run between the steps that show a match.
#[test]
fn a_listener_of_beforematch_can_free_the_nodes_of_the_search() {
    for action in [
        "a.remove()", "b.remove()", "c.remove()", "a.innerHTML = ''", "a.before(b)", "b.after(a)", "c.removeAttribute('hidden')", "document.body.innerHTML = '<p hidden=until-found>needle</p>'.repeat(50)",
        "document.body.append(a)", "document.adoptNode(a)", "for (const d of document.querySelectorAll('[hidden]')) d.hidden = false",
    ] {
        for target in if stress() { &["b"][..] } else { &["a", "b", "c"] } {
            let mut h = harness("<div id=a hidden=until-found><div id=b hidden=until-found><details id=d><div id=c hidden=until-found>needle</div></details></div></div>");
            h.page.eval("window.gone = []; 0").unwrap();
            js(&mut h, &format!("{target}.addEventListener('beforematch', () => {{ {action}; for (let i = 0; i < {}; i++) document.createElement('b').append('needle'); }}); 0", if stress() { 30 } else { 3000 }));
            h.page.find("needle", FindOptions::default());
            collect(&mut h);
            h.settle();
            h.page.find_next(false);
            h.settle();
            h.page.end_find(true);
            h.settle();
        }
    }
}

/// A listener that hides the content again does not keep the page busy.
#[test]
fn a_page_cannot_make_the_search_run_for_ever() {
    let mut h = harness("<div id=a hidden=until-found>needle</div><script>var n = 0; a.addEventListener('beforematch', () => { n++; Promise.resolve().then(() => a.hidden = 'until-found'); setTimeout(() => a.hidden = 'until-found'); })</script>");
    h.page.find("needle", FindOptions::default());
    for _ in 0..20 {
        h.page.pump();
    }
    assert!(js(&mut h, "n").parse::<u32>().unwrap() <= 4, "{}", js(&mut h, "n"));
}

/// The host sends input, zooms, prints, and navigates while a search runs.
#[test]
fn print_during_a_search() {
    let mut h = harness("<style>@media print { .s { display: none } }</style><p class=s>needle</p><p>needle</p><script>onbeforeprint = () => document.body.append('needle'); onafterprint = () => document.body.lastChild.remove()</script>");
    assert_eq!(h.page.find("needle", FindOptions::default()).matches, 2);
    h.settle();
    h.page.begin_print();
    h.settle();
    assert_eq!(h.page.find_result().unwrap().matches, 3);
    h.page.end_print();
    h.settle();
    assert_eq!(h.page.find_result().unwrap().matches, 2);
}

/// The marks of the matches are display items: a host with a small limit must not lose the page to a search.
#[test]
fn a_search_does_not_make_a_large_page_blank() {
    for frame in [false, true] {
        let mut h = harness(&format!("<!doctype html>{PLAIN}<body></body>"));
        let text = "('<p>' + 'a b '.repeat(20) + '</p>').repeat(4000)";
        js(&mut h, &if frame { format!("const f = document.createElement('iframe'); f.sandbox = ''; f.srcdoc = {text}; document.body.append(f); 0") } else { format!("document.body.innerHTML = {text}; 0") });
        h.settle();
        let before = h.page.layout_memory().0;
        h.page.set_layout_limit(before * if frame { 4 } else { 2 });
        h.page.take_events();
        assert_eq!(h.page.find("a", FindOptions::default()).matches, 80000);
        h.settle();
        assert!(!h.page.take_events().iter().any(|e| matches!(e, PageEvent::OutOfMemory { .. })), "{frame}");
        assert!(h.page.display_list().items.len() > 4000);
    }
}

/// The search marks only a part of very many matches. The active match is one of them.
#[test]
fn the_active_match_has_its_color_among_many() {
    let lines = "document.body.innerHTML = '<p>' + 'a b '.repeat(20) + '</p>'.repeat(1); document.body.innerHTML = ('<p>' + 'a b '.repeat(20) + '</p>').repeat(4000)";
    let line = "const p = document.createElement('pre'); p.textContent = 'ab'.repeat(40000); document.body.append(p)";
    let input = "const p = document.createElement('input'); p.value = 'ab'.repeat(40000); document.body.append(p)";
    let area = "const p = document.createElement('textarea'); p.value = 'ab ab ab ab\\n'.repeat(10000); document.body.append(p)";
    for make in [lines, line, input, area] {
        let mut h = harness(&format!("<!doctype html>{PLAIN}<body></body>"));
        js(&mut h, &format!("{make}; 0"));
        h.settle();
        h.page.find("a", FindOptions::default());
        h.page.find_next(true);
        h.settle();
        let r = h.page.find_result().unwrap();
        assert_eq!(r.active, Some(r.matches), "{make}");
        let color = gloria::geom::Color::rgb(0xff, 0x96, 0x32);
        let shown = |i: &gloria::paint::DisplayItem| matches!(i, gloria::paint::DisplayItem::Rect { rect, color: c, .. } if *c == color && rect.x >= -10.0 && rect.x < 400.0 && rect.y >= -20.0 && rect.y < 300.0 && rect.width > 0.0);
        let start = Instant::now();
        assert!(h.page.display_list().items.iter().any(shown), "{make}");
        h.page.find_next(false);
        h.settle();
        assert!(h.page.display_list().items.iter().any(shown), "{make}");
        assert!(start.elapsed() < limit(3), "{make} {:?}", start.elapsed());
    }
}

// ---- The full screen ----

/// The user presses Escape, and the host tells the end before the next `pump`: the next full screen stays.
#[test]
fn two_ends_of_the_full_screen_are_one_end() {
    let mut h = screen("<div id=d>text</div>");
    fill(&mut h, "d");
    assert!(h.page.is_fullscreen());
    let (key, modifiers) = gloria::input::parse_key("Escape").unwrap();
    h.page.handle_event(gloria::page::InputEvent::KeyDown { key, modifiers });
    h.page.set_fullscreen(false);
    h.settle();
    assert!(!h.page.is_fullscreen());
    fill(&mut h, "d");
    assert!(h.page.is_fullscreen(), "{}", js(&mut h, "log.join()"));
}

/// The listeners of the events and the handlers of the promises can give the page or a frame another document.
#[test]
fn a_navigation_in_the_events_of_the_full_screen() {
    for action in ["location.href = 'about:blank'", "location.href = 'http://a.test/next'", "document.open(); document.write('x'); document.close()", "$('f').remove()", "$('f').src = 'about:blank'", "$('d').remove()", "document.body.innerHTML = ''", "parent.location.href = 'about:blank'", "location.reload()"] {
        for place in ["addEventListener('fullscreenchange', () => { ACTION })", "$('p').addEventListener('beforetoggle', () => { ACTION })", "then = () => { ACTION }", "addEventListener('resize', () => { ACTION })"] {
            for answer in [true, false] {
                // The collector needs minutes for all cases with GC stress.
                if stress() && (!answer || place.contains("resize")) {
                    continue;
                }
                let mut h = empty();
                h.page.set_fullscreen_supported(true);
                let body = format!("<!doctype html><div id=d>d</div><div id=p popover>p</div><iframe id=f srcdoc='<p id=q>q</p>' allowfullscreen></iframe><script>var log = [], then = () => 0; const $ = (id) => document.getElementById(id); addEventListener('load', () => {{ {} }})</script>", place.replace("ACTION", action));
                h.net.respond("GET", "http://a.test/", ScriptedResponse::html(&body));
                h.net.respond("GET", "http://a.test/next", ScriptedResponse::html("<p>next</p>"));
                h.page.navigate("http://a.test/");
                h.settle();
                h.key("a");
                // The page can have another document now.
                let _ = h.page.eval("$('p')?.showPopover(); $('d')?.requestFullscreen().then(() => then(), () => then()); document.exitFullscreen().then(() => then(), () => then()); $('d')?.requestFullscreen().catch(() => 0); 0");
                h.settle();
                collect(&mut h);
                h.page.set_fullscreen(answer);
                h.settle();
                h.page.set_viewport(gloria::page::Viewport { width: 800.0, height: 600.0, device_pixel_ratio: 1.0 });
                h.settle();
                h.key("Escape");
                h.settle();
                h.page.set_fullscreen(false);
                h.settle();
                assert!(!h.page.is_fullscreen(), "{place} {action}");
                h.page.check_incremental().unwrap();
            }
        }
    }
}

/// A host that takes the feature away gets no request.
#[test]
fn a_host_without_the_full_screen_gets_no_request() {
    let mut h = screen("<div id=d>text</div>");
    h.key("a");
    js(&mut h, "$('d').requestFullscreen().catch((e) => log.push(e.name)); 0");
    h.page.set_fullscreen_supported(false);
    h.settle();
    assert!(!h.page.take_events().iter().any(|e| matches!(e, PageEvent::FullscreenRequested { .. })));
    assert_eq!(js(&mut h, "log.join()"), "TypeError");
}

// ---- The downloads ----

/// A refused download gave the host its full URL, and a script can ask in a loop.
#[test]
fn refused_downloads_do_not_fill_the_memory() {
    let mut h = harness("<a id=a download=x>a</a>");
    h.page.take_events();
    js(&mut h, "a.href = 'data:text/plain,' + 'x'.repeat(4 << 20); 0");
    let start = Instant::now();
    for _ in 0..10 {
        js(&mut h, "for (let i = 0; i < 100; i++) a.click(); 0");
        h.settle();
    }
    assert!(start.elapsed() < limit(10), "{:?}", start.elapsed());
    let events = h.page.take_events();
    let bytes: usize = events.iter().map(|e| if let PageEvent::DownloadBlocked { url, .. } = e { url.len() } else { 0 }).sum();
    let files = events.iter().filter(|e| matches!(e, PageEvent::Download(_))).count();
    assert!(files <= 1 && bytes < 4 << 20, "{files} {bytes}");
}

/// The name of a `download` attribute is as long as the script wants, for each click.
#[test]
fn long_names_of_downloads_do_not_fill_the_memory() {
    let mut h = harness("<a id=a>a</a>");
    js(&mut h, "a.href = URL.createObjectURL(new Blob(['x'])); a.download = 'x'.repeat(16 << 20); 0");
    let start = Instant::now();
    js(&mut h, "for (let i = 0; i < 2000; i++) a.click(); 0");
    h.settle();
    assert!(start.elapsed() < limit(5), "{:?}", start.elapsed());
}

/// The end of a name that the page cut can be a dot or a space: Windows removes them.
#[test]
fn a_cut_name_has_a_safe_end() {
    for (name, bad) in [(format!("{}.exe.{}", "x".repeat(195), "y".repeat(30)), '.'), (format!("{} {}", "x".repeat(199), "y".repeat(30)), ' ')] {
        let mut h = harness("<a id=a href='/x'>a</a>");
        js(&mut h, &format!("a.download = {name:?}; 0"));
        h.page.take_events();
        h.click_id("a");
        h.settle();
        let events = h.page.take_events();
        let Some(PageEvent::Download(d)) = events.iter().find(|e| matches!(e, PageEvent::Download(_))) else { panic!("{events:?}") };
        assert!(!d.file_name.ends_with(bad), "{:?}", d.file_name);
    }
}

/// The names of the devices of Windows, with each form that Windows reads.
#[test]
fn no_name_is_a_device() {
    for name in ["con", "NUL.txt", "com1.pdf", "LPT9", "COM\u{b9}.txt", "lpt\u{b2}", "com\u{b3}.a.b", "CONIN$", "conout$.txt", "aux .txt"] {
        let mut h = harness("<a id=a href='/x'>a</a>");
        js(&mut h, &format!("a.download = {name:?}; 0"));
        h.page.take_events();
        h.click_id("a");
        h.settle();
        let events = h.page.take_events();
        let Some(PageEvent::Download(d)) = events.iter().find(|e| matches!(e, PageEvent::Download(_))) else { panic!("{events:?}") };
        assert!(d.file_name.starts_with('_'), "{:?}", d.file_name);
    }
}

// ---- The icons and the page information ----

/// The URLs of the page information go to the host, and the host loads the manifest.
#[test]
fn the_page_information_has_only_urls_that_the_page_can_load() {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<link rel=manifest href='file:///etc/passwd'><link rel=icon href='file:///etc/passwd'><link rel=icon href='javascript:alert(1)'><link rel=icon href='blob:http://b.test/1'>"));
    h.page.navigate(&format!("{A}/"));
    h.settle();
    let info = h.page.page_info();
    assert_eq!(info.manifest, None, "{info:?}");
    assert!(info.icons.iter().all(|i| !i.url.starts_with("file:") && !i.url.starts_with("javascript:") && !i.url.starts_with("blob:")), "{info:?}");
    assert!(!h.net.requests().iter().any(|r| r.url.starts_with("file:")));
}

/// A download that a redirect sends to another origin: the request for the host has the cookies and the `Referer` of the
/// new URL only. The bytes of a file and the sandbox follow the document that asked.
#[test]
fn a_download_through_a_redirect_has_no_secrets_of_another_site() {
    let mut h = empty();
    let html = ScriptedResponse::html("<!doctype html><script>document.cookie = 'own=1'</script>").header("Set-Cookie", "secret=1; HttpOnly");
    h.net.respond("GET", &format!("{A}/page?token=5"), html);
    h.net.respond("GET", &format!("{B}/"), ScriptedResponse::html("<!doctype html>b").header("Set-Cookie", "strict=1; SameSite=Strict").header("Set-Cookie", "lax=1; SameSite=Lax"));
    h.net.respond("GET", &format!("{A}/go"), ScriptedResponse::redirect(302, &format!("{B}/file")).header("Set-Cookie", "step=1"));
    h.net.respond("GET", &format!("{B}/file"), ScriptedResponse::new(200, "application/x-thing", b"bytes").header("Set-Cookie", "late=1; SameSite=Lax"));
    for url in [format!("{B}/"), format!("{A}/page?token=5")] {
        h.page.navigate(&url);
        h.settle();
    }
    h.page.take_events();
    js(&mut h, "location.href = '/go'");
    h.settle();
    let files: Vec<_> = h.page.take_events().into_iter().filter_map(|e| if let PageEvent::Download(d) = e { Some(*d) } else { None }).collect();
    assert_eq!(files.len(), 1);
    let request = files[0].request.as_ref().unwrap();
    let header = |name: &str| request.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str());
    assert_eq!((request.url.as_str(), files[0].url.as_str(), files[0].origin.as_str()), ("http://b.test/file", "http://b.test/file", A));
    let cookies = header("Cookie").unwrap_or_default();
    assert!(cookies.contains("lax=1") && !cookies.contains("strict") && !cookies.contains("secret") && !cookies.contains("own") && !cookies.contains("step"), "{cookies}");
    assert_eq!(header("Referer"), Some("http://a.test/"), "the path and the query of the page stay in the page");
}

/// The host holds the bytes of a `data:` file, so they are in the memory of the page.
#[test]
fn the_bytes_of_a_data_url_count_in_the_blob_memory() {
    let mut h = screen("<a id=a download=x>a</a>");
    h.page.set_blob_limit(1 << 20);
    // An action of the user: the page can give more than one file.
    h.key("Shift");
    js(&mut h, "document.getElementById('a').href = 'data:,' + 'x'.repeat(600 << 10); for (let i = 0; i < 3; i++) document.getElementById('a').click()");
    let events = h.page.take_events();
    let files: Vec<_> = events.iter().filter(|e| matches!(e, PageEvent::Download(_))).collect();
    let blocked: Vec<_> = events.iter().filter_map(|e| if let PageEvent::DownloadBlocked { url, reason } = e { Some((url.len(), reason.as_str())) } else { None }).collect();
    assert_eq!((files.len(), blocked), (1, vec![(2048, "the page has no memory for the file"); 2]));
    assert!(h.page.blob_memory() >= 600 << 10);
    drop(events);
    assert!(h.page.blob_memory() < 1 << 10);
}

/// Icon files with random sizes, offsets, and headers: each load ends, and an image has the bytes of its size.
#[test]
fn random_icon_files() {
    let mut r = Random(0x1234_5678_9ABC_DEF1);
    let mut h = empty();
    let (mut images, mut links) = (0, String::new());
    for i in 1..=if stress() { 48 } else { 3200 } {
        // Most numbers are good, so that the decoder comes to the pixels.
        let odd32 = |r: &mut Random, good: u32| if r.below(12) > 0 { good } else { r.of(&[0, 1, 2, 3, 22, 39, 40, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF, 0xFFFF_FFF4, 65536, 1 << 20]) };
        let (width, height) = (1 + r.below(40) as u32, 1 + r.below(40) as u32);
        let bits = r.of(&[1u16, 4, 8, 16, 24, 32, 32, 0, 2, 255]);
        let count = 1 + r.below(3) as u16;
        let mut file = vec![0, 0, 1, 0];
        file.extend((if r.below(10) == 0 { u16::MAX } else { count }).to_le_bytes());
        let at = 6 + 16 * u32::from(count);
        for _ in 0..count {
            file.extend([r.below(256) as u8, r.below(256) as u8, 0, 0, 1, 0]);
            file.extend(bits.to_le_bytes());
            let (length, offset) = (odd32(&mut r, 20000), odd32(&mut r, at));
            file.extend(length.to_le_bytes());
            file.extend(offset.to_le_bytes());
        }
        let png = r.below(6) == 0;
        if png {
            file.extend(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR");
        }
        let compression = if r.below(4) == 0 { 3 } else { 0 };
        for good in [40, width, height * if r.below(6) == 0 { u32::MAX - 1 } else { 2 }] {
            let v = odd32(&mut r, good);
            file.extend(v.to_le_bytes());
        }
        file.extend(1u16.to_le_bytes());
        file.extend(bits.to_le_bytes());
        for good in [compression, 0, 0, 0, 0, 0, 0xFF_0000, 0xFF00, 0xFF] {
            let v = odd32(&mut r, good);
            file.extend(v.to_le_bytes());
        }
        let rest = r.below(9000);
        file.extend((0..rest).map(|_| r.below(256) as u8));
        let data: String = file.iter().map(|b| format!("%{b:02X}")).collect();
        links += &format!("<link rel=icon href='data:image/x-icon,{data}'>");
        // A new document needs more time than its icons.
        if i % 16 != 0 {
            continue;
        }
        h.page.load_html(&format!("<!doctype html>{}", std::mem::take(&mut links)), &format!("{A}/{i}"));
        h.page.pump();
        let icons = h.page.page_info().icons;
        assert_eq!(icons.len(), 16);
        for icon in &icons {
            h.page.request_icon(&icon.url, 16);
        }
        h.settle();
        for image in icons.iter().filter_map(|i| h.page.take_icon(&i.url)) {
            images += 1;
            assert_eq!(image.rgba.len(), (image.width * image.height * 4) as usize);
        }
        h.page.take_events();
    }
    assert!(images > 5, "{images}");
}

/// The results of Chrome for the same page.
#[test]
fn the_properties_are_the_ones_of_chrome() {
    let mut h = empty();
    h.page.load_html("<!doctype html><body onbeforeprint='log.push(1)' onafterprint='log.push(2)'><p id=u hidden=until-found onbeforematch='log.push(event.type + this.hidden + event.bubbles + event.cancelable + event.composed)'>needle</p><script>var log = [];</script>", &format!("{A}/"));
    h.settle();
    let hidden = "const p = document.createElement('p'); let out = ''; for (const v of [true, 1, 'x', {}, 10n, false, 0, NaN, '', null, undefined, 'UNTIL-FOUND']) { p.hidden = v; out += p.hidden + ' '; } out";
    assert_eq!(js(&mut h, hidden), "true true true true true false false false false false false until-found ");
    assert_eq!(js(&mut h, "[typeof document.body.onbeforeprint, document.body.onbeforeprint === onbeforeprint, 'onbeforematch' in document, 'onfullscreenchange' in window].join(' ')"), "function true true false");
    h.page.begin_print();
    h.page.end_print();
    h.page.find("needle", FindOptions::default());
    h.settle();
    assert_eq!(js(&mut h, "log.join(' ') + ' ' + document.getElementById('u').hidden"), "1 2 beforematchuntil-foundtruefalsefalse false");
}

// ---- All features together ----

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n
    }
    fn of<T: Copy>(&mut self, list: &[T]) -> T {
        list[self.below(list.len())]
    }
}

/// What a script does, in a task of its own or in a listener. `any()` is a random element of the document.
const SCRIPTS: &[&str] = &[
    "any().requestFullscreen().then(act, act)", "any().requestFullscreen().then(act, act)", "document.exitFullscreen().then(act, act)", "any().remove()", "any().replaceWith(...any().childNodes)", "any().append(any().cloneNode(true))",
    "any().hidden = 'until-found'", "any().hidden = false", "any().innerHTML = '<p hidden=until-found>needle <b>nee</b>dle</p>'", "any().textContent = 'needle and needle'", "any().append('a needle')", "any().normalize()",
    "for (const d of document.querySelectorAll('details')) d.toggleAttribute('open')", "const p = document.querySelector('[popover]'); if (p) p.togglePopover()", "const d = document.querySelector('dialog'); if (d) d.open ? d.close() : d.showModal()",
    "tag('width=device-width')", "tag('width=700, initial-scale=2')", "tag('width=1, minimum-scale=10, maximum-scale=0')", "tag('initial-scale=0, user-scalable=no')", "tag('width=device-width, interactive-widget=resizes-content')", "for (const t of document.querySelectorAll('meta')) t.remove()",
    "any().style.cssText = 'position:fixed;top:0;width:90%'", "any().style.cssText = 'position:sticky;top:3px;font-size:0'", "any().style.cssText = 'overflow:auto;height:60px;scroll-behavior:smooth'", "any().style.cssText = 'touch-action:none;user-select:none'", "any().style.cssText = 'zoom:2;transform:rotate(9deg)'", "any().style.cssText = ''", "any().style.display = 'none'",
    "scrollTo({ top: 400, left: 100, behavior: 'smooth' })", "any().scrollIntoView({ behavior: 'smooth' })", "any().scrollTop = 1e9", "scrollBy(-1e9, 30)", "visualViewport.scale + visualViewport.pageTop + innerWidth", "any().focus()", "document.activeElement.blur()", "any().click()",
    "getSelection().selectAllChildren(any())", "getSelection().removeAllRanges()", "print()", "document.querySelector('a').click()", "const a = document.createElement('a'); a.download = any().id; a.href = URL.createObjectURL(new Blob(['x'])); a.click(); URL.revokeObjectURL(a.href)", "open('http://b.test/2')",
    "const l = document.createElement('link'); l.rel = 'icon'; l.href = '/i' + count + '.ico'; document.head.append(l)", "const f = document.createElement('iframe'); f.allow = 'fullscreen'; f.srcdoc = INNER; any().append(f)", "for (const f of document.querySelectorAll('iframe')) f.remove()", "const f = document.querySelector('iframe'); if (f) f.src = 'http://b.test/'",
    "any().setPointerCapture(1)", "any().draggable = true", "any().contentEditable = 'true'", "any().inert = true", "for (const e of document.querySelectorAll('[inert]')) e.inert = false", "history.pushState(1, '', '#' + count)", "any().value = 'needle'", "any().showPicker()", "document.querySelector('textarea')?.setSelectionRange(0, 3)",
    "any().attachShadow({ mode: 'open' }).innerHTML = 'needle <slot></slot>'", "document.adoptNode(any())", "throw 1", "await_gc()",
];
/// Rare actions that give a frame another document.
const ENDS: &[&str] = &["location.href = 'about:blank'", "location.reload()", "document.open(); document.write('<p>needle'); document.close()", "document.body.remove()", "document.documentElement.remove()", "location.href = 'http://a.test/2'", "parent.document.querySelector('iframe').remove()"];

const EVENTS: &str = "['contextmenu', 'fullscreenchange', 'fullscreenerror', 'beforematch', 'toggle', 'beforetoggle', 'touchstart', 'touchmove', 'touchend', 'touchcancel', 'pointerdown', 'pointerup', 'pointercancel', 'gotpointercapture', 'mousedown', 'click', 'dblclick', 'selectstart', 'selectionchange', 'focus', 'blur', 'dragstart', 'dragenter', 'dragover', 'drop', 'dragend', 'wheel', 'keydown', 'input', 'beforeinput', 'scroll', 'scrollend']";

/// The document of the random test: its listeners do random actions from a list.
fn random_page(inner: bool) -> String {
    let body = "<div id=a style='width:900px'><p id=p>a needle in a <a href='/file' download='x.exe'>link needle</a> and text</p><img id=im src='http://a.test/i.png' width=40 height=30></div>
        <div id=b hidden=until-found>needle<details id=d><summary>more</summary>needle</details></div><input id=i value='a needle'><textarea id=t>needle\nneedle</textarea><input type=password value=needle><input type=date id=da>
        <dialog id=g>needle<button>b</button></dialog><div id=o popover>needle</div><div id=s style='overflow:auto;height:50px'><div style='height:300px;position:sticky;top:0'>needle</div></div><div style='height:900px;width:1200px'>end needle</div>";
    let script = format!(
        "var count = 0, left = 0, deep = 0, list = [], rate = 4; const INNER = {INNER_PAGE:?};
         const any = () => {{ const l = document.querySelectorAll('body *:not(script)'); return l[(count * 31 + 7) % l.length] ?? document.body ?? document.createElement('p'); }};
         const tag = (text) => {{ let t = document.querySelector('meta'); if (!t) {{ t = document.createElement('meta'); t.name = 'viewport'; document.head?.append(t); }} t.content = text; }};
         const await_gc = () => {{ for (let i = 0; i < 300; i++) document.createElement('b').append('x'); }};
         // `left` ends a loop that the actions make.
         const act = (e) => {{ count++; if (--left < 0 || deep > 1 || count % rate || !list.length) return; deep++; try {{ list[count % list.length](); }} finally {{ deep--; }} if (e?.cancelable && count % 3 === 0) e.preventDefault(); }};
         for (const k of {EVENTS}) document.addEventListener(k, act, {{ capture: true, passive: false }});
         for (const k of ['resize', 'beforeprint', 'afterprint', 'pagehide']) addEventListener(k, act); for (const k of ['resize', 'scroll', 'scrollend']) visualViewport.addEventListener(k, act);"
    );
    format!("<!doctype html><meta name=viewport content='width=800'>{PLAIN}{body}{}<script>{script}</script>", if inner { String::new() } else { format!("<iframe id=f allow='fullscreen *' style='width:300px;height:200px' src='{B}/'></iframe><iframe srcdoc='{INNER_PAGE}'></iframe>") })
}

const INNER_PAGE: &str = "<p id=q>a needle</p><input value=needle><div hidden=until-found>needle</div>";

/// One step of the random test.
#[derive(Clone, Debug)]
struct Step {
    kind: usize,
    x: f32,
    y: f32,
    odd: f32,
    id: usize,
    n: usize,
    code: String,
    /// The time that goes on before `pump`.
    wait: Option<f64>,
    check: bool,
    escape: bool,
    take: bool,
}

fn step(r: &mut Random) -> Step {
    let actions: Vec<String> = (0..4).map(|_| format!("() => {{ {} }}", if r.below(25) == 0 { r.of(ENDS) } else { r.of(SCRIPTS) })).collect();
    Step {
        kind: r.below(30),
        x: r.below(430) as f32 - 10.0,
        y: r.below(330) as f32 - 10.0,
        odd: r.of(&[0.0, -1.0, 1.0, 2.0, 5.0, 100.0, 1e9, 3e38, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.3, 1e-30]),
        id: r.below(3),
        n: r.below(1000),
        code: format!("left = 200; list = [{}]; rate = {}; count = {}; {{ {} }} 0", actions.join(","), 1 + r.below(6), r.below(1000), r.of(SCRIPTS)),
        wait: (r.below(4) > 0).then(|| r.of(&[0.0, 1.0, 16.0, 16.0, 300.0, 517.0, 2000.0])),
        // The check makes a new layout, so it starts a search again: the old nodes of a search must get their steps too.
        check: r.below(3) == 0,
        escape: r.below(10) == 0,
        take: r.below(5) == 0,
    }
}

fn take_step(h: &mut Harness, s: &Step) {
    use gloria::input::{DragContent, SelectionEnd};
    use gloria::page::{InputEvent, PointerButton, TouchPhase, Viewport};
    let &Step { kind, x, y, odd, id, n, .. } = s;
    match kind {
        // A script of the list can throw, and the frame can be away.
        0..=4 => drop(if n % 3 == 0 { h.page.eval_in_frame(n % 2, &s.code) } else { h.page.eval(&s.code) }),
        5..=9 => {
            let phase = [TouchPhase::Start, TouchPhase::Start, TouchPhase::Move, TouchPhase::Move, TouchPhase::End, TouchPhase::Cancel][n % 6];
            h.page.handle_event(InputEvent::Touch { id: id as u32, x: if n % 50 == 0 { odd } else { x }, y, phase });
        }
        10 => {
            h.page.handle_event(InputEvent::Touch { id: id as u32, x, y, phase: TouchPhase::Start });
            h.clock.advance(501.0);
            h.page.pump();
            h.clock.advance(17.0);
            h.page.pump();
        }
        11 => {
            let button = [PointerButton::Primary, PointerButton::Secondary, PointerButton::Middle][id];
            h.page.handle_event(InputEvent::PointerDown { x, y, button });
            if n % 3 > 0 {
                h.page.handle_event(InputEvent::PointerMove { x: y, y: x });
                h.page.handle_event(InputEvent::PointerUp { x: y, y: x, button });
            }
        }
        12 => h.page.handle_event(if id == 0 { InputEvent::PointerCancel } else { InputEvent::Wheel { x, y, dx: odd, dy: y } }),
        13 | 14 => h.key(["Escape", "a", "Tab", "ContextMenu", "Shift+F10", "Enter", "PageDown", "Backspace"][n % 8]),
        15 | 16 => {
            let options = FindOptions { match_case: id == 0, whole_word: id == 1, backward: x > 200.0 };
            h.page.find(["needle", "n", "needle and", "", "e", "more"][n % 6], options);
        }
        17 => drop(h.page.find_next(id == 0)),
        18 => h.page.end_find(id == 0),
        19 | 20 => h.page.set_fullscreen(id > 0),
        21 => h.page.set_page_scale(odd, x, y),
        22 => h.page.set_keyboard_height(if id == 0 { odd } else { 120.0 }),
        23 => h.page.set_viewport(Viewport { width: [400.0, 300.0, 0.0, 1.0, 900.0][n % 5], height: [300.0, 400.0, 0.0, 1.0][n % 4], device_pixel_ratio: [1.0, 2.0, 3.0][id] }),
        24 => match id {
            0 => h.page.set_touch_points([0, 5][n % 2]),
            1 => h.page.set_wide_fallback(x > 200.0),
            _ => h.page.set_fullscreen_supported(x > 50.0),
        },
        25 => if id == 0 { h.page.begin_print() } else { h.page.end_print() },
        26 => {
            for icon in h.page.page_info().icons {
                h.page.request_icon(&icon.url, 1 << (n % 12));
                h.page.take_icon(&icon.url);
            }
        }
        27 => {
            h.page.selection_ends();
            h.page.move_selection_end(if id == 0 { SelectionEnd::Start } else { SelectionEnd::End }, x, y);
            h.page.copy();
        }
        28 => {
            let content = DragContent { data: vec![("text/plain".to_string(), "needle".to_string())], files: Vec::new() };
            h.page.drag_over(x, y, &content);
            if id == 0 {
                h.page.drag_leave();
            } else {
                h.page.drop_content(y, x, content);
            }
        }
        _ => drop(h.page.gc()),
    }
    if let Some(ms) = s.wait {
        h.clock.advance(ms);
        h.page.pump();
    }
}

/// The steps of one seed. The text says what is wrong.
fn take_steps(seed: u64, steps: &[Step]) -> Result<(), String> {
    let mut h = empty();
    h.page.set_fullscreen_supported(true);
    h.page.set_touch_points(if seed.is_multiple_of(4) { 0 } else { 5 });
    h.page.set_wide_fallback(seed.is_multiple_of(3));
    h.page.set_scrollbars(seed.is_multiple_of(2));
    for url in [format!("{A}/"), format!("{A}/2"), format!("{B}/")] {
        let page = random_page(url.starts_with(B));
        for _ in 0..40 {
            h.net.respond("GET", &url, ScriptedResponse::html(&page));
        }
    }
    h.page.navigate(&format!("{A}/"));
    h.settle();
    for s in steps {
        let start = Instant::now();
        take_step(&mut h, s);
        let v = h.page.visual_viewport();
        let inside = |at: f32, size: f32, all: f32| at >= 0.0 && at + size.min(all) <= all + 0.1;
        if !(v.scale >= v.min_scale && v.scale <= v.max_scale && v.scale.is_finite() && inside(v.offset.x, v.size.width, v.layout_size.width) && inside(v.offset.y, v.size.height, v.layout_size.height)) {
            return Err(format!("{v:?}"));
        }
        if s.check {
            // The marks of a new selection come in `pump`. The page asks for a call until they are there.
            for _ in 0..200 {
                if h.page.pump().next_timer.is_none_or(|t| t > gloria::host::Clock::now(&h.clock)) {
                    break;
                }
            }
            h.page.check_incremental()?;
        }
        if start.elapsed() > limit(5) {
            return Err(format!("{:?}", start.elapsed()));
        }
        if s.escape {
            // The user always gets out of the full screen. A script with an activation can ask again.
            h.page.take_events();
            let was = h.page.is_fullscreen();
            h.key("Escape");
            if was && !h.page.take_events().contains(&PageEvent::FullscreenEnded) {
                return Err("the page stays on the full screen".to_string());
            }
        }
        if s.take {
            h.page.take_events();
            h.page.take_log();
        }
    }
    Ok(())
}

/// Random actions of the user, of the host, and of the scripts of two origins: nothing panics, each step ends, the state
/// stays in its limits, and the incremental update gives the result of a full one. `HOST_REVIEW_SEEDS` sets the number of
/// seeds, and `HOST_REVIEW_SEED` selects one. The failure has the steps that it needs.
#[test]
fn random_actions_of_the_user_the_host_and_the_page() {
    let number = |name: &str| std::env::var(name).ok().and_then(|s| s.parse::<u64>().ok());
    let seeds = number("HOST_REVIEW_SEEDS").unwrap_or(if stress() { 2 } else if cfg!(debug_assertions) { 6 } else { 60 });
    let run = |seed: u64, steps: &[Step]| std::panic::catch_unwind(|| take_steps(seed, steps)).unwrap_or_else(|e| Err(e.downcast_ref::<String>().cloned().or(e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()));
    for seed in number("HOST_REVIEW_SEED").map_or(1..seeds + 1, |s| s..s + 1) {
        let mut r = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut steps: Vec<Step> = (0..60).map(|_| step(&mut r)).collect();
        let Err(mut why) = run(seed, &steps) else { continue };
        // Takes away the steps that the failure does not need.
        let mut size = steps.len() / 2;
        while size > 0 {
            let mut at = 0;
            while at < steps.len() {
                let mut less = steps.clone();
                less.drain(at..(at + size).min(steps.len()));
                match run(seed, &less) {
                    Err(e) if e.get(..20) == why.get(..20) => (steps, why) = (less, e),
                    _ => at += size,
                }
            }
            size /= 2;
        }
        panic!("seed {seed}: {why}\n{steps:#?}");
    }
}
