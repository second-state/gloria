//! The links of SVG: an `a` element with `href` or `xlink:href` in an inline `svg` element. It follows the path of the
//! links of HTML (`navigate::link_href`, `Page::follow_link`), so these tests compare the two.

mod common;

use common::{empty, harness, Harness, ORIGIN, PLAIN};
use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;

/// A page with one link in an `svg` element. The link has a square of 100 pixels at the start of the page.
fn link(attributes: &str) -> Harness {
    page(&format!("{PLAIN}<body><svg id=s width=200 height=200><a id=l {attributes}><rect id=r width=100 height=100 /></a></svg>"))
}

fn page(html: &str) -> Harness {
    let mut h = empty();
    for path in ["/", "/next", "/next?a=1", "/inner"] {
        h.net.respond("GET", &format!("{ORIGIN}{path}"), ScriptedResponse::html("<title>next</title><p>next"));
    }
    h.net.respond("GET", &format!("{ORIGIN}/page"), ScriptedResponse::html(html));
    h.page.navigate(&format!("{ORIGIN}/page"));
    h.settle();
    h.page.take_events();
    h
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("String((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn url(h: &mut Harness) -> String {
    eval(h, "return location.href")
}

fn click(h: &mut Harness) {
    h.click(50.0, 50.0);
    h.settle();
}

#[test]
fn a_click_follows_the_link() {
    for attributes in ["href=/next", "xlink:href=/next", "href=' /next\n' xlink:href=/other", "href=/next target=_self", "href=/next target=nobody", "href=/next rel=noopener"] {
        let mut h = link(attributes);
        click(&mut h);
        assert_eq!(url(&mut h), format!("{ORIGIN}/next"), "{attributes}");
    }
    // The link gives a file, as in HTML.
    let mut h = link("href=/next download");
    click(&mut h);
    assert!(h.page.take_events().iter().any(|e| matches!(e, gloria::navigate::PageEvent::Download(d) if d.url.ends_with("/next"))));
    // `xlink:href` has no effect when `href` is there, also when `href` is empty. The empty URL is the page.
    for attributes in ["", "id=l", "href='' xlink:href=/next", "data-href=/next", "xlink:title=/next"] {
        let mut h = link(attributes);
        click(&mut h);
        assert_eq!(url(&mut h), format!("{ORIGIN}/page"), "{attributes}");
    }
}

#[test]
fn a_click_on_a_text_or_a_nested_shape_follows_the_link_and_a_click_next_to_it_does_not() {
    let body = format!("{PLAIN}<body><svg width=200 height=200><a href=/next><g><text id=t y=20 font-size=20>Text</text><g><circle cx=100 cy=100 r=20 /></g></g></a></svg>");
    for (x, y, path) in [(10.0, 14.0, "/next"), (100.0, 100.0, "/next"), (180.0, 180.0, "/page"), (82.0, 82.0, "/page")] {
        let mut h = page(&body);
        h.click(x, y);
        h.settle();
        assert_eq!(url(&mut h), format!("{ORIGIN}{path}"), "{x} {y}");
    }
}

#[test]
fn a_listener_can_cancel_the_click() {
    let mut h = link("href=/next onclick='event.preventDefault(); this.setAttribute(\"class\", event.target.id)'");
    click(&mut h);
    assert_eq!(url(&mut h), format!("{ORIGIN}/page"));
    assert_eq!(eval(&mut h, "return document.getElementById('l').getAttribute('class')"), "r");
}

#[test]
fn an_event_of_a_script_follows_the_link_also_without_a_tree() {
    let click = "dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }))";
    let mut h = link("href=/next");
    eval(&mut h, &format!("document.getElementById('r').{click}"));
    h.settle();
    assert_eq!(url(&mut h), format!("{ORIGIN}/next"));
    // The element that a script makes for the click and that is in no document.
    let mut h = link("");
    eval(&mut h, &format!("const a = document.createElementNS('http://www.w3.org/2000/svg', 'a'); a.href.baseVal = '/next'; a.{click}"));
    h.settle();
    assert_eq!(url(&mut h), format!("{ORIGIN}/next"));
}

#[test]
fn enter_follows_the_link_and_the_tab_key_finds_it() {
    let mut h = page(&format!(
        "{PLAIN}<body><a id=first href=/x>x</a><svg width=200 height=100>
        <a id=one href=/next><rect width=10 height=10 /></a><a id=none><rect width=10 height=10 /></a>
        <a id=gone href=/x style='display:none'><rect width=10 height=10 /></a><g display=none><a id=deep href=/x><rect width=10 height=10 /></a></g>
        <a id=hidden href=/x visibility=hidden><rect width=10 height=10 /></a><defs><a id=def href=/x><rect width=10 height=10 /></a></defs>
        <a id=minus href=/x tabindex=-1><rect width=10 height=10 /></a><a id=two xlink:href=/next><text y=20>two</text></a><rect id=rect tabindex=0 width=10 height=10 /></svg><a id=last href=/x>x</a>"
    ));
    let mut order = Vec::new();
    for _ in 0..5 {
        h.key("Tab");
        h.settle();
        order.push(eval(&mut h, "return document.activeElement.id"));
    }
    assert_eq!(order, ["first", "one", "two", "rect", "last"]);
    assert_eq!(eval(&mut h, "document.getElementById('none').focus(); return document.activeElement.id"), "last");
    eval(&mut h, "document.getElementById('two').focus()");
    h.key("Enter");
    h.settle();
    assert_eq!(url(&mut h), format!("{ORIGIN}/next"));
}

#[test]
fn enter_on_a_focused_element_that_is_not_a_link_does_nothing() {
    let mut h = link("tabindex=0");
    eval(&mut h, "document.getElementById('l').focus()");
    h.key("Enter");
    h.settle();
    assert_eq!(url(&mut h), format!("{ORIGIN}/page"));
}

#[test]
fn the_focus_and_a_fragment_scroll_to_an_element_of_a_drawing() {
    let mut h = page(&format!("{PLAIN}<body><svg width=200 height=3000><a id=l href=/next><rect id=r y=2000 width=10 height=10 /></a></svg>"));
    h.key("Tab");
    h.settle();
    let y = h.page.scroll_offset().y;
    assert!((1700.0..=2000.0).contains(&y), "{y}");
    eval(&mut h, "scrollTo(0, 0); location.hash = 'r'");
    h.settle();
    assert_eq!(h.page.scroll_offset().y, 2000.0);
}

#[test]
fn the_selectors_the_cursor_and_the_style_follow_chrome() {
    let mut h = page(&format!(
        "{PLAIN}<style>:link rect {{ fill: rgb(1, 2, 3) }}</style><body><svg id=s width=200 height=200><a id=l><rect id=r width=100 height=100 /></a></svg><a id=html href=/x>x</a>"
    ));
    let state = "const l = document.getElementById('l'), c = getComputedStyle(l); return [l.matches(':link'), l.matches(':any-link'), c.color, c.textDecorationLine, c.cursor, getComputedStyle(document.getElementById('r')).fill]";
    assert_eq!(eval(&mut h, state), "false,false,rgb(0, 0, 0),none,auto,rgb(0, 0, 0)");
    assert_eq!(format!("{:?}", h.page.cursor_at(50.0, 50.0)), "Default");
    let link = "true,true,rgb(0, 0, 0),none,pointer,rgb(1, 2, 3)";
    for set in ["l.setAttribute('href', '/next')", "l.removeAttribute('href'); l.setAttributeNS('http://www.w3.org/1999/xlink', 'xlink:href', '/next')"] {
        assert_eq!(eval(&mut h, &format!("const l = document.getElementById('l'); {set};")), "undefined");
        h.settle();
        assert_eq!(eval(&mut h, state), link, "{set}");
        assert_eq!(format!("{:?}", h.page.cursor_at(50.0, 50.0)), "Pointer");
        h.page.check_incremental().unwrap();
    }
    assert_eq!(eval(&mut h, "document.getElementById('l').removeAttributeNS('http://www.w3.org/1999/xlink', 'href')"), "undefined");
    h.settle();
    assert_eq!(eval(&mut h, state), "false,false,rgb(0, 0, 0),none,auto,rgb(0, 0, 0)");
    // The style of a link of HTML did not change, and the link is not in `document.links`.
    assert_eq!(eval(&mut h, "const c = getComputedStyle(document.getElementById('html')); return [c.color, c.textDecorationLine, document.links.length]"), "rgb(0, 0, 238),underline,1");
}

#[test]
fn the_referrer_policy_and_rel_are_the_ones_of_the_link() {
    let referrer = |attributes: &str| {
        let mut h = link(attributes);
        click(&mut h);
        let requests = h.net.requests();
        let last = requests.last().unwrap();
        assert_eq!(last.url, format!("{ORIGIN}/next"));
        last.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case("referer")).map(|(_, v)| v.clone())
    };
    assert_eq!(referrer("href=/next"), Some(format!("{ORIGIN}/page")));
    assert_eq!(referrer("href=/next rel='x NoReferrer'"), None);
    assert_eq!(referrer("href=/next referrerpolicy=no-referrer"), None);
    assert_eq!(referrer("href=/next referrerpolicy=origin"), Some(format!("{ORIGIN}/")));
}

#[test]
fn another_scheme_goes_to_the_host() {
    let mut h = link("href='mailto:someone@example.com'");
    click(&mut h);
    assert_eq!(h.page.take_events(), [PageEvent::OpenUrlRequest { url: "mailto:someone@example.com".to_string() }]);
}

#[test]
fn a_target_names_a_frame() {
    let mut h = page(&format!("{PLAIN}<body><svg width=200 height=200><a href=/next target=kid><rect width=100 height=100 /></a></svg><iframe name=kid src=/inner></iframe>"));
    click(&mut h);
    assert_eq!(eval(&mut h, "return [location.pathname, frames[0].location.pathname]"), "/page,/next");
}

#[test]
fn a_javascript_url_runs_in_its_document_and_the_policy_can_refuse_it() {
    let mut h = link("href='javascript:window.ran = 1; void 0'");
    click(&mut h);
    assert_eq!(eval(&mut h, "return [window.ran, location.pathname]"), "1,/page");
    let body = "<meta http-equiv=Content-Security-Policy content=\"script-src 'nonce-a'\"><svg width=200 height=200><a href='javascript:window.ran = 1; void 0'><rect width=100 height=100 /></a></svg>";
    let mut h = page(&format!("{PLAIN}{body}"));
    click(&mut h);
    assert_eq!(h.page.take_log().iter().filter(|l| l.text.contains("Content-Security-Policy") || l.text.contains("Content Security Policy")).count().min(1), 1);
    assert_eq!(h.page.eval("String(window.ran)").unwrap(), "undefined");
}

/// A page with a frame that has an SVG link at the start of the page. The listener of the page gets the messages.
fn framed(sandbox: &str, attributes: &str) -> Harness {
    let mut h = empty();
    let frame = format!("{PLAIN}<body><svg width=200 height=200><a id=l {attributes}><rect width=100 height=100 /></a></svg>");
    h.net.respond("GET", "http://b.test/frame", ScriptedResponse::html(&frame));
    h.net.respond("GET", "http://b.test/next", ScriptedResponse::html("<title>next</title>"));
    h.net.respond("GET", &format!("{ORIGIN}/inner"), ScriptedResponse::html("<title>inner</title>"));
    let html = format!("{PLAIN}<body><script>var pwned = 0, got = []; onmessage = (e) => got.push(e.data)</script><iframe style='border:0;display:block' width=300 height=200 {sandbox} src='http://b.test/frame'></iframe><iframe name=other src=/inner></iframe>");
    h.net.respond("GET", &format!("{ORIGIN}/page"), ScriptedResponse::html(&html));
    h.page.navigate(&format!("{ORIGIN}/page"));
    h.settle();
    h.page.take_events();
    click(&mut h);
    h
}

fn frame_state(h: &mut Harness) -> String {
    eval(h, "return [pwned, got, document.title, location.pathname, frames[1].document.title]")
}

#[test]
fn a_link_of_a_foreign_frame_navigates_only_its_frame() {
    let mut h = framed("", "href=/next");
    assert_eq!(h.page.eval_in_frame(0, "location.href").unwrap(), "http://b.test/next");
    assert_eq!(frame_state(&mut h), "0,,,/page,inner");
}

#[test]
fn a_javascript_url_in_a_sandboxed_frame_does_not_run() {
    let send = "href=\"javascript:parent.postMessage('ran', '*')\"";
    assert_eq!(frame_state(&mut framed("", send)), "0,ran,,/page,inner");
    assert_eq!(frame_state(&mut framed("sandbox", send)), "0,,,/page,inner");
    assert_eq!(frame_state(&mut framed("sandbox=allow-same-origin", &format!("xlink:{send}"))), "0,,,/page,inner");
}

#[test]
fn a_javascript_url_does_not_run_in_another_document() {
    // The target is the top document, or another frame with the origin of the page.
    for target in ["_top", "_parent", "other"] {
        for sandbox in ["", "sandbox='allow-scripts allow-top-navigation'"] {
            let mut h = framed(sandbox, &format!("target={target} href='javascript:window.pwned = 1; document.title = 1; void 0'"));
            assert_eq!(frame_state(&mut h), "0,,,/page,inner", "{target} {sandbox}");
        }
    }
}

#[test]
fn the_sandbox_keeps_the_top_frame_and_the_host() {
    let mut h = framed("sandbox=allow-scripts", "target=_top href=http://b.test/next");
    assert_eq!(frame_state(&mut h), "0,,,/page,inner");
    let mut h = framed("sandbox=allow-scripts", "target=_blank href=http://b.test/next");
    assert_eq!(frame_state(&mut h), "0,,,/page,inner");
    let mut h = framed("sandbox=allow-scripts", "href=mailto:a@example.com");
    assert!(!h.page.take_events().iter().any(|e| matches!(e, PageEvent::OpenUrlRequest { .. })));
    // A frame without a sandbox can navigate the top frame with an action of the user.
    let mut h = framed("", "target=_top href=http://b.test/next");
    assert_eq!(url(&mut h), "http://b.test/next");
}

#[test]
fn a_link_in_an_editing_host_is_text() {
    let mut h = page(&format!("{PLAIN}<body><div contenteditable><svg width=200 height=200><a id=l href=/next><rect width=100 height=100 /></a></svg></div>"));
    click(&mut h);
    assert_eq!(url(&mut h), format!("{ORIGIN}/page"));
}

#[test]
fn an_anchor_in_an_svg_file_is_not_a_link_of_the_page() {
    let mut h = harness("");
    h.net.respond("GET", &format!("{ORIGIN}/a.svg"), ScriptedResponse::new(200, "image/svg+xml", b"<svg xmlns='http://www.w3.org/2000/svg' width='200' height='200'><a href='/next'><rect width='100' height='100'/></a></svg>"));
    h.page.load_html(&format!("{PLAIN}<body><img src=/a.svg>"), &format!("{ORIGIN}/page"));
    h.settle();
    click(&mut h);
    assert_eq!(url(&mut h), format!("{ORIGIN}/page"));
}

/// The focus ring is around the link. Only the keyboard shows it.
#[test]
fn a_link_with_the_focus_has_a_ring() {
    use gloria::paint::DisplayItem;
    let blue = |h: &Harness| {
        let image = h.page.display_list().items.iter().find_map(|i| if let DisplayItem::Image { image, .. } = i { h.page.image(*image) } else { None }).unwrap();
        let at = |x: usize| &image.rgba[(30 * 100 + x) * 4..][..3];
        (0..100).filter(|x| at(*x) == [0x1a, 0x73, 0xe8]).collect::<Vec<_>>()
    };
    let mut h = page(&format!("{PLAIN}<body><svg width=100 height=100><a href='#x'><rect x=20 y=20 width=40 height=30 fill=silver /></a></svg>"));
    assert_eq!(blue(&h), []);
    h.key("Tab");
    h.settle();
    assert_eq!(blue(&h), [17, 18, 61, 62]);
    h.page.focus_element(None, false);
    h.settle();
    h.click(30.0, 30.0);
    h.settle();
    assert_eq!((eval(&mut h, "return document.activeElement.localName"), blue(&h)), ("a".to_string(), vec![]));
}

/// The copy of a link in a `use` element is a link: the `use` element gets the events and the focus, as in Chrome.
#[test]
fn a_link_in_a_copy_is_a_link() {
    let r = "<rect id=r width=100 height=100 />";
    let cases = [
        (format!("<defs><a id=l href='#x'>{r}</a></defs><use id=u href='#l' />"), "#x", "u", "u", "#x"),
        (format!("<defs><g id=g><a id=l href='#x'>{r}</a></g></defs><use id=u href='#g' />"), "#x", "u", "u", "#x"),
        (format!("<defs><a id=l href='#x'>{r}</a></defs><use id=u href='#r' />"), "", "", "", ""),
        (format!("<defs><a id=l href='#x'>{r}</a></defs><a id=o href='#outer'><use id=u href='#l' /></a>"), "#x", "u", "o", "#outer"),
        (format!("<defs>{r}</defs><a id=o href='#outer'><use id=u href='#r' /></a>"), "#outer", "o", "o", "#outer"),
        (format!("<defs><a id=l href='#x'>{r}</a><use id=v href='#l' /></defs><use id=u href='#v' />"), "#x", "u", "u", "#x"),
        (format!("<symbol id=g><a id=l href='#x'>{r}</a></symbol><use id=u href='#g' />"), "#x", "u", "u", "#x"),
        (format!("<defs><a id=l xlink:href='#x'>{r}</a></defs><use id=u href='#l' />"), "#x", "u", "u", "#x"),
        // The link at the point counts, not the first one.
        (format!("<defs><g id=g><a href='#far'><rect x=150 width=9 height=9 /></a><a href='#x'>{r}</a></g></defs><use id=u href='#g' />"), "#x", "u", "u", "#far"),
    ];
    for (content, clicked, focus, tab, entered) in cases {
        let text = format!("{PLAIN}<body><svg width=200 height=200>{content}</svg><script>var log = []; document.onclick = (e) => log.push(e.target.id)</script>");
        let mut h = page(&text);
        click(&mut h);
        assert_eq!(eval(&mut h, "return [location.hash, document.activeElement.id, log].join()"), format!("{clicked},{focus},u"), "{content}");
        assert_eq!(h.page.cursor_at(50.0, 50.0) == gloria::style::Cursor::Pointer, !clicked.is_empty(), "{content}");
        let mut h = page(&text);
        h.key("Tab");
        assert_eq!(eval(&mut h, "return document.activeElement.id"), tab, "{content}");
        h.key("Enter");
        h.settle();
        assert_eq!(eval(&mut h, "return location.hash"), entered, "{content}");
    }
    // A listener cancels the click. An event of a script does not go into the copy.
    let text = format!("{PLAIN}<body><svg width=200 height=200><defs><a id=l href='#x'>{r}</a></defs><use id=u href='#l' /></svg>");
    let mut h = page(&text);
    h.page.eval("var [u, l] = ['u', 'l'].map((id) => document.getElementById(id)); 0").unwrap();
    eval(&mut h, "u.onclick = (e) => e.preventDefault()");
    click(&mut h);
    assert_eq!(eval(&mut h, "u.onclick = null; return location.hash"), "");
    eval(&mut h, "u.dispatchEvent(new MouseEvent('click', { bubbles: true }))");
    h.settle();
    assert_eq!(eval(&mut h, "return location.hash"), "");
    // A link that goes away during the click is followed, as each other link.
    eval(&mut h, "u.onclick = () => { l.remove(); l = null; for (let i = 0; i < 30000; i++) ({ i }) }");
    click(&mut h);
    assert_eq!(eval(&mut h, "return location.hash"), "#x");
}
