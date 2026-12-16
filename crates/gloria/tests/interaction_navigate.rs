//! Navigation: links, fragments, requests with cookies, redirects, `Refresh`, the decoding of a response,
//! responses that are not HTML, errors, and the session history.

mod common;

use gloria::dom::DomTree;
use common::{empty, harness, Harness, ORIGIN, PLAIN};
use gloria::host::{Request, ScriptedResponse};
use gloria::navigate::PageEvent;

fn header<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    request.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

fn url(path: &str) -> String {
    format!("{ORIGIN}{path}")
}

/// A page at `http://portal.test/` that came through the network.
fn loaded(html: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &url("/"), ScriptedResponse::html(html));
    h.page.navigate(&url("/"));
    h.settle();
    h
}

#[test]
fn a_click_on_a_link_navigates_and_reports_the_events() {
    let mut h = loaded(&format!("{PLAIN}<title>Start</title><a id=a href='next?x=1'><span id=inner>next</span></a>"));
    assert_eq!(
        h.page.take_events(),
        [
            PageEvent::NavigationStarted { url: url("/") },
            PageEvent::NavigationCommitted { url: url("/"), status: 200 },
            PageEvent::UrlChanged { url: url("/") },
            PageEvent::TitleChanged { title: "Start".to_string() },
            PageEvent::LoadFinished { url: url("/") },
            // The default icon of the server.
            PageEvent::PageInfoChanged,
        ]
    );
    h.net.take_requests();
    h.net.respond("GET", &url("/next?x=1"), ScriptedResponse::html("<title>Next</title><p>second"));
    h.click_id("inner");
    let requests = h.net.take_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!((requests[0].method.as_str(), requests[0].url.as_str()), ("GET", url("/next?x=1").as_str()));
    assert_eq!(header(&requests[0], "Referer"), Some("http://portal.test/"));
    assert_eq!(header(&requests[0], "Origin"), None);
    assert_eq!(h.page.url(), url("/next?x=1"));
    assert_eq!(h.page.title(), "Next");
    assert_eq!(
        h.page.take_events(),
        [
            PageEvent::NavigationStarted { url: url("/next?x=1") },
            PageEvent::NavigationCommitted { url: url("/next?x=1"), status: 200 },
            PageEvent::UrlChanged { url: url("/next?x=1") },
            PageEvent::TitleChanged { title: "Next".to_string() },
            PageEvent::LoadFinished { url: url("/next?x=1") },
        ]
    );
}

#[test]
fn enter_on_a_link_follows_it_and_other_schemes_go_to_the_host() {
    let mut h = loaded(&format!("{PLAIN}<a id=a href=/k>key</a> <a id=m href='mailto:someone@example.com'>mail</a> <a id=j href='javascript:void(0)'>js</a>"));
    h.net.take_requests();
    h.page.take_events();
    h.click_id("m");
    assert_eq!(h.page.take_events(), [PageEvent::OpenUrlRequest { url: "mailto:someone@example.com".to_string() }]);
    h.click_id("j");
    assert!(h.net.requests().is_empty());
    assert_eq!(h.page.url(), url("/"));
    h.net.respond("GET", &url("/k"), ScriptedResponse::html("k"));
    h.page.focus_element(Some(h.id("a")), true);
    h.key("Enter");
    assert_eq!(h.page.url(), url("/k"));
}

#[test]
fn a_fragment_scrolls_the_document_and_loads_nothing() {
    let mut h = loaded(&format!(
        "{PLAIN}<style>:target{{color:rgb(1,2,3)}}</style><a id=a href='#part'>go</a><a id=t href='#top'>top</a>
         <div style='height:1000px'></div><h2 id=part style='margin:0'>Part</h2><div style='height:1000px'></div>"
    ));
    h.net.take_requests();
    h.page.take_events();
    h.click_id("a");
    assert!(h.net.requests().is_empty());
    assert_eq!(h.page.url(), url("/#part"));
    assert_eq!(h.page.take_events(), [PageEvent::UrlChanged { url: url("/#part") }]);
    assert_eq!(h.page.scroll_offset().y, 1020.0);
    assert_eq!(h.page.dom().style(h.id("part")).unwrap().color, gloria::geom::Color::rgb(1, 2, 3));
    assert_eq!(h.page.history(), (vec![url("/").as_str(), url("/#part").as_str()], 1));
    // Back goes to the entry without the fragment: the same document, the old scroll offset, no request.
    h.page.go_back();
    h.settle();
    assert!(h.net.requests().is_empty());
    assert_eq!(h.page.url(), url("/"));
    assert_eq!(h.page.scroll_offset().y, 0.0);
    assert_ne!(h.page.dom().style(h.id("part")).unwrap().color, gloria::geom::Color::rgb(1, 2, 3));
    h.page.go_forward();
    h.settle();
    assert_eq!(h.page.url(), url("/#part"));
    assert_eq!(h.page.scroll_offset().y, 1020.0);
}

#[test]
fn a_document_with_a_fragment_in_its_url_scrolls_after_the_load() {
    let mut h = empty();
    h.net.respond("GET", &url("/doc"), ScriptedResponse::html(&format!("{PLAIN}<div style='height:700px'></div><p id=x style='margin:0'>x</p><div style='height:900px'></div>")));
    h.page.navigate(&url("/doc#x"));
    h.settle();
    assert_eq!(h.net.requests()[0].url, url("/doc#x"));
    assert_eq!(h.page.scroll_offset().y, 700.0);
}

#[test]
fn a_redirect_after_a_post_keeps_the_cookies_and_changes_the_method() {
    let mut h = loaded(&format!("{PLAIN}<form action=/login method=post><input name=user value=li><button id=go>Go</button></form>"));
    h.net.take_requests();
    h.page.take_events();
    h.net.respond(
        "POST",
        &url("/login"),
        ScriptedResponse::redirect(302, "/home?ok=1").header("Set-Cookie", "sid=abc123; Path=/; HttpOnly").header("Set-Cookie", "theme=dark"),
    );
    h.net.respond("GET", &url("/home?ok=1"), ScriptedResponse::html("<title>Home</title>welcome"));
    h.click_id("go");
    let requests = h.net.take_requests();
    assert_eq!(requests.len(), 2);
    assert_eq!((requests[0].method.as_str(), requests[0].url.as_str()), ("POST", url("/login").as_str()));
    assert_eq!(requests[0].body, b"user=li");
    assert_eq!(header(&requests[0], "Cookie"), None);
    assert_eq!((requests[1].method.as_str(), requests[1].url.as_str()), ("GET", url("/home?ok=1").as_str()));
    assert!(requests[1].body.is_empty());
    assert_eq!(header(&requests[1], "Content-Type"), None);
    assert_eq!(header(&requests[1], "Cookie"), Some("sid=abc123; theme=dark"));
    assert_eq!(h.page.url(), url("/home?ok=1"));
    assert_eq!(
        h.page.take_events(),
        [
            PageEvent::NavigationStarted { url: url("/login") },
            PageEvent::Redirected { from: url("/login"), to: url("/home?ok=1") },
            PageEvent::NavigationCommitted { url: url("/home?ok=1"), status: 200 },
            PageEvent::UrlChanged { url: url("/home?ok=1") },
            PageEvent::TitleChanged { title: "Home".to_string() },
            PageEvent::LoadFinished { url: url("/home?ok=1") },
        ]
    );
    // The redirect makes one history entry.
    assert_eq!(h.page.history(), (vec![url("/").as_str(), url("/home?ok=1").as_str()], 1));
}

#[test]
fn a_307_redirect_keeps_the_method_and_the_body() {
    let mut h = loaded(&format!("{PLAIN}<form action=/a method=post><input name=k value=v><button id=go>Go</button></form>"));
    h.net.take_requests();
    h.net.respond("POST", &url("/a"), ScriptedResponse::redirect(307, "http://other.test/b"));
    h.net.respond("POST", "http://other.test/b", ScriptedResponse::html("done"));
    h.click_id("go");
    let requests = h.net.take_requests();
    assert_eq!(requests.len(), 2);
    assert_eq!((requests[1].method.as_str(), requests[1].url.as_str()), ("POST", "http://other.test/b"));
    assert_eq!(requests[1].body, b"k=v");
    assert_eq!(header(&requests[1], "Content-Type"), Some("application/x-www-form-urlencoded"));
    assert_eq!(h.page.url(), "http://other.test/b");
}

#[test]
fn a_host_that_follows_redirects_gives_the_last_url() {
    let mut h = empty();
    h.net.respond("GET", &url("/old"), ScriptedResponse::html("<a id=a href=rel>rel</a>").at(&url("/dir/new")));
    h.page.navigate(&url("/old"));
    h.settle();
    assert_eq!(h.page.url(), url("/dir/new"));
    assert!(h.page.take_events().contains(&PageEvent::Redirected { from: url("/old"), to: url("/dir/new") }));
    // A relative URL uses the URL of the response.
    h.net.respond("GET", &url("/dir/rel"), ScriptedResponse::html("rel"));
    h.click_id("a");
    assert_eq!(h.page.url(), url("/dir/rel"));
}

#[test]
fn a_redirect_loop_stops_with_an_error_page() {
    let mut h = empty();
    h.net.respond("GET", &url("/a"), ScriptedResponse::redirect(302, "/b"));
    h.net.respond("GET", &url("/b"), ScriptedResponse::redirect(302, "/a"));
    h.page.navigate(&url("/a"));
    h.settle();
    assert_eq!(h.net.requests().len(), h.page.settings().max_redirects as usize + 1);
    assert!(h.page.take_events().iter().any(|e| matches!(e, PageEvent::LoadFailed { error, .. } if error == "there are too many redirects")));
    assert_eq!(h.page.title(), "This page did not load");
}

#[test]
fn a_meta_refresh_navigates_when_its_time_comes() {
    let mut h = empty();
    h.net.respond("GET", &url("/"), ScriptedResponse::html("<meta http-equiv=refresh content='2; url=/next'>wait"));
    h.net.respond("GET", &url("/next"), ScriptedResponse::html("<title>After</title>"));
    h.page.navigate(&url("/"));
    let pump = h.settle();
    assert_eq!(pump.next_timer, Some(2000.0));
    h.clock.advance(1999.0);
    h.settle();
    assert_eq!(h.page.url(), url("/"));
    h.clock.advance(1.0);
    let pump = h.settle();
    assert_eq!(h.page.url(), url("/next"));
    assert_eq!(h.page.title(), "After");
    assert_eq!(pump.next_timer, None);
    assert_eq!(header(&h.net.requests()[1], "Referer"), Some("http://portal.test/"));
    assert_eq!(h.page.history().0.len(), 2);
}

#[test]
fn a_refresh_header_works_and_a_new_navigation_cancels_it() {
    let mut h = empty();
    h.net.respond("GET", &url("/"), ScriptedResponse::html("<a id=a href=/other>o</a>").header("Refresh", "5; url=http://portal.test/late"));
    h.net.respond("GET", &url("/other"), ScriptedResponse::html("other"));
    h.net.respond("GET", &url("/late"), ScriptedResponse::html("late"));
    h.page.navigate(&url("/"));
    assert_eq!(h.settle().next_timer, Some(5000.0));
    h.click_id("a");
    assert_eq!(h.page.url(), url("/other"));
    h.clock.advance(10_000.0);
    assert_eq!(h.settle().next_timer, None);
    assert_eq!(h.page.url(), url("/other"));

    // A refresh without a URL loads the document again and makes no history entry.
    let mut h = empty();
    h.net.respond("GET", &url("/"), ScriptedResponse::html("<meta http-equiv=refresh content=1>"));
    h.page.navigate(&url("/"));
    h.settle();
    h.clock.advance(1000.0);
    h.settle();
    assert_eq!(h.net.requests().len(), 2);
    assert_eq!(h.page.history(), (vec![url("/").as_str()], 0));
}

#[test]
fn the_session_history_goes_back_and_forward() {
    let mut h = empty();
    for (path, body) in [("/1", "<title>One</title><a id=a href=/2>2</a><div style='height:2000px'></div>"), ("/2", "<title>Two</title><a id=a href=/3>3</a>"), ("/3", "<title>Three</title><a id=a href=/4>4</a>"), ("/4", "<title>Four</title>")] {
        h.net.respond("GET", &url(path), ScriptedResponse::html(&format!("{PLAIN}{body}")));
    }
    assert!(!h.page.can_go_back() && !h.page.can_go_forward());
    h.page.navigate(&url("/1"));
    h.settle();
    h.page.scroll_to(0.0, 400.0);
    h.settle();
    h.page.scroll_to(0.0, 0.0);
    h.settle();
    h.click_id("a");
    h.click_id("a");
    assert_eq!(h.page.history(), (vec![url("/1").as_str(), url("/2").as_str(), url("/3").as_str()], 2));
    assert!(h.page.can_go_back() && !h.page.can_go_forward());

    h.page.go_back();
    h.settle();
    assert_eq!((h.page.url(), h.page.title()), (url("/2").as_str(), "Two"));
    assert!(h.page.can_go_forward());
    h.page.go_back();
    h.settle();
    assert_eq!(h.page.title(), "One");
    assert!(!h.page.can_go_back());
    // At the first entry, back does nothing.
    let count = h.net.requests().len();
    h.page.go_back();
    h.settle();
    assert_eq!(h.net.requests().len(), count);

    // The scroll offset of an entry comes back.
    h.page.scroll_to(0.0, 400.0);
    h.settle();
    h.page.go_forward();
    h.settle();
    assert_eq!(h.page.title(), "Two");
    assert_eq!(h.page.scroll_offset().y, 0.0);
    h.page.go_back();
    h.settle();
    assert_eq!(h.page.scroll_offset().y, 400.0);

    // A new navigation removes the entries after the current one.
    h.page.go_forward();
    h.settle();
    h.page.navigate(&url("/4"));
    h.settle();
    assert_eq!(h.page.history(), (vec![url("/1").as_str(), url("/2").as_str(), url("/4").as_str()], 2));
    assert!(!h.page.can_go_forward());

    // Reload asks for the document again and keeps the entry.
    let count = h.net.requests().len();
    h.page.reload();
    h.settle();
    assert_eq!(h.net.requests().len(), count + 1);
    assert_eq!(h.page.history().0.len(), 3);
    assert_eq!(h.page.title(), "Four");
}

#[test]
fn the_bytes_of_a_document_are_decoded_in_one_place() {
    let page = |response: ScriptedResponse| {
        let mut h = empty();
        h.net.respond("GET", &url("/"), response);
        h.page.navigate(&url("/"));
        h.settle();
        let events = h.page.take_events();
        (h.page.title().to_string(), events)
    };
    // UTF-8 from the header.
    assert_eq!(page(ScriptedResponse::html("<title>中文 é</title>")).0, "中文 é");
    // No declaration: valid UTF-8 is UTF-8.
    assert_eq!(page(ScriptedResponse::new(200, "text/html", "<title>中文</title>".as_bytes())).0, "中文");
    // No declaration and not UTF-8: windows-1252.
    assert_eq!(page(ScriptedResponse::new(200, "text/html", b"<title>caf\xE9 \x80</title>")).0, "café €");
    // A `meta` element names the encoding.
    assert_eq!(page(ScriptedResponse::new(200, "text/html", b"<meta charset=windows-1252><title>\xC3\xA9</title>")).0, "Ã©");
    // An encoding with a data table.
    let (title, events) = page(ScriptedResponse::new(200, "text/html; charset=gbk", b"<title>\xD6\xD0 ok</title>"));
    assert_eq!(title, "中 ok");
    assert!(!events.iter().any(|e| matches!(e, PageEvent::UnsupportedEncoding { .. })), "{events:?}");
    assert_eq!(page(ScriptedResponse::new(200, "text/html", b"<meta charset=shift_jis><title>\x93\xFA\x96\x7B</title>")).0, "日本");
    assert_eq!(page(ScriptedResponse::new(200, "text/html", b"<meta charset=big5><title>\xA4\xA4</title>")).0, "中");
    // An encoding without a decoder: the page tells the host and reads the bytes as windows-1252.
    let (title, events) = page(ScriptedResponse::new(200, "text/html; charset=x-user-defined", b"<title>\xE9</title>"));
    assert_eq!(title, "é");
    assert!(events.contains(&PageEvent::UnsupportedEncoding { url: url("/"), encoding: "x-user-defined".to_string() }), "{events:?}");
    // A byte order mark wins.
    assert_eq!(page(ScriptedResponse::new(200, "text/html; charset=windows-1252", "\u{FEFF}<title>é</title>".as_bytes())).0, "é");
}

#[test]
fn a_response_that_is_not_html_has_a_sensible_result() {
    let mut h = loaded("<title>Start</title>start");
    h.page.take_events();
    // Text shows as text.
    h.net.respond("GET", &url("/notes.txt"), ScriptedResponse::new(200, "text/plain; charset=utf-8", b"a <b> & c\nline 2"));
    h.page.navigate(&url("/notes.txt"));
    h.settle();
    assert_eq!(h.page.title(), "notes.txt");
    let dom = h.page.dom();
    let pre = dom.descendants(dom.document()).into_iter().find(|n| dom.is_html(*n, "pre")).expect("a pre element");
    assert_eq!(dom.text_content(pre), "a <b> & c\nline 2");
    // JSON is text.
    h.net.respond("GET", &url("/data.json"), ScriptedResponse::new(200, "application/json", b"{\"a\":1}"));
    h.page.navigate(&url("/data.json"));
    h.settle();
    assert_eq!(h.page.url(), url("/data.json"));
    h.page.take_events();

    // A type that the page cannot show: the host gets an event and the document stays.
    h.net.respond("GET", &url("/file.zip"), ScriptedResponse::new(200, "application/zip", b"PK\x03\x04"));
    h.page.navigate(&url("/file.zip"));
    h.settle();
    assert_eq!(h.page.url(), url("/data.json"));
    let mut events = h.page.take_events();
    let file = events.remove(2);
    assert!(matches!(&file, PageEvent::Download(d) if d.file_name == "file.zip"), "{file:?}");
    assert_eq!(
        events,
        [
            PageEvent::NavigationStarted { url: url("/file.zip") },
            PageEvent::UnsupportedContent { url: url("/file.zip"), content_type: "application/zip".to_string() },
            PageEvent::NavigationAborted { url: url("/file.zip") },
        ]
    );
    assert!(!h.page.is_loading());

    // Status 204 keeps the document.
    h.net.respond("GET", &url("/nothing"), ScriptedResponse::new(204, "", b""));
    h.page.navigate(&url("/nothing"));
    h.settle();
    assert_eq!(h.page.url(), url("/data.json"));
    assert_eq!(h.page.history().0.len(), 3);
}

#[test]
fn errors_show_a_page() {
    let mut h = loaded("<title>Start</title>");
    h.page.take_events();
    // An error status with a body shows the body.
    h.net.respond("GET", &url("/missing"), ScriptedResponse::new(404, "text/html", b"<title>Not here</title>gone"));
    h.page.navigate(&url("/missing"));
    h.settle();
    assert_eq!(h.page.title(), "Not here");
    assert!(h.page.take_events().contains(&PageEvent::NavigationCommitted { url: url("/missing"), status: 404 }));
    // An error status without a body shows a page of the engine.
    h.net.respond("GET", &url("/broken"), ScriptedResponse::new(500, "text/html", b""));
    h.page.navigate(&url("/broken"));
    h.settle();
    assert_eq!(h.page.title(), "HTTP error 500");
    // A request that fails shows the error. The URL is the URL that failed, so that reload tries again.
    h.net.respond("GET", &url("/down"), ScriptedResponse::error("connection refused"));
    h.page.navigate(&url("/down"));
    h.settle();
    assert_eq!(h.page.title(), "This page did not load");
    assert_eq!(h.page.url(), url("/down"));
    let events = h.page.take_events();
    assert!(events.contains(&PageEvent::LoadFailed { url: url("/down"), error: "connection refused".to_string() }), "{events:?}");
    assert!(h.texts().iter().any(|t| t.contains("connection")));
    h.net.respond("GET", &url("/down"), ScriptedResponse::html("<title>Up</title>"));
    h.page.reload();
    h.settle();
    assert_eq!(h.page.title(), "Up");
}

#[test]
fn sub_resources_send_and_store_cookies() {
    let mut h = empty();
    h.net.respond("GET", &url("/"), ScriptedResponse::html("<link rel=stylesheet href=/s.css><img src=/moved.png><a id=a href=/next>n</a>").header("Set-Cookie", "sid=1"));
    h.net.respond("GET", &url("/s.css"), ScriptedResponse::new(200, "text/css", b"body{color:red}").header("Set-Cookie", "css=2"));
    h.net.respond("GET", &url("/moved.png"), ScriptedResponse::redirect(302, "/real.png").header("Set-Cookie", "img=3"));
    h.net.respond("GET", &url("/real.png"), ScriptedResponse::new(200, "image/png", b"not a png"));
    h.net.respond("GET", &url("/next"), ScriptedResponse::html("next"));
    h.page.navigate(&url("/"));
    h.settle();
    let requests = h.net.take_requests();
    let find = |path: &str| requests.iter().find(|r| r.url == url(path)).unwrap_or_else(|| panic!("no request for {path}"));
    assert_eq!(header(find("/"), "Cookie"), None);
    assert_eq!(header(find("/s.css"), "Cookie"), Some("sid=1"));
    assert_eq!(header(find("/s.css"), "Referer"), Some("http://portal.test/"));
    assert_eq!(header(find("/s.css"), "Accept"), Some("text/css,*/*;q=0.1"));
    assert!(header(find("/moved.png"), "Cookie").is_some());
    // The page follows the redirect of an image.
    assert!(header(find("/real.png"), "Cookie").unwrap().contains("img=3"));
    h.click_id("a");
    assert_eq!(header(&h.net.take_requests()[0], "Cookie"), Some("sid=1; css=2; img=3"));
}

#[test]
fn stop_cancels_a_navigation() {
    let mut h = harness("<title>Start</title><a id=a href=/slow>slow</a>");
    h.page.take_events();
    h.net.respond("GET", &url("/slow"), ScriptedResponse::html("<title>Slow</title>"));
    h.page.navigate(&url("/slow"));
    assert!(h.page.is_loading());
    h.page.stop();
    h.settle();
    assert_eq!(h.page.title(), "Start");
    assert!(!h.page.is_loading());
    assert!(h.page.take_events().contains(&PageEvent::NavigationAborted { url: url("/slow") }));
}

#[test]
fn a_meta_refresh_that_a_script_inserts_navigates() {
    // The element is in the document before it has its attributes, and in the other document it has them first.
    for script in [
        "const m = document.createElement('meta'); document.head.append(m); m.httpEquiv = 'refresh'; m.content = '1; url=/next';",
        "const m = document.createElement('meta'); m.setAttribute('http-equiv', 'Refresh'); m.setAttribute('content', '1;url=/next'); document.head.append(m);",
        "document.head.insertAdjacentHTML('beforeend', '<meta http-equiv=refresh content=\"1; url=/next\">');",
    ] {
        let mut h = empty();
        h.net.respond("GET", &url("/"), ScriptedResponse::html(&format!("<title>Before</title><body><script>{script}</script>")));
        h.net.respond("GET", &url("/next"), ScriptedResponse::html("<title>After</title>"));
        h.page.navigate(&url("/"));
        let pump = h.settle();
        assert_eq!(pump.next_timer, Some(1000.0), "{script}");
        assert_eq!(h.page.title(), "Before");
        h.clock.advance(1000.0);
        h.settle();
        assert_eq!(h.page.url(), url("/next"), "{script}");
    }
    // An element that is not in the document does nothing.
    let mut h = empty();
    h.net.respond("GET", &url("/"), ScriptedResponse::html("<script>const m = document.createElement('meta'); m.httpEquiv = 'refresh'; m.content = '0; url=/next';</script>"));
    h.page.navigate(&url("/"));
    assert_eq!(h.settle().next_timer, None);
}

#[test]
fn a_document_in_a_legacy_encoding_uses_it_for_its_resources_and_its_forms() {
    let mut h = empty();
    // "中文" in GBK is D6 D0 CE C4.
    let html = b"<meta charset=gbk><title>t</title><link rel=stylesheet href=a.css><script src=a.js></script>\
        <form id=f action=/go><input name=q value='\xD6\xD0\xCE\xC4 a'><input name=e value='x'></form>\
        <form id=p action=/post method=post><input name=q value='\xD6\xD0'></form>".to_vec();
    h.net.respond("GET", &url("/"), ScriptedResponse::new(200, "text/html", &html));
    h.net.respond("GET", &url("/a.css"), ScriptedResponse::new(200, "text/css", b"body { font-family: '\xD6\xD0' }"));
    h.net.respond("GET", &url("/a.js"), ScriptedResponse::new(200, "text/javascript", b"window.fromScript = '\xCE\xC4';"));
    h.net.respond("GET", &url("/data"), ScriptedResponse::new(200, "text/plain; charset=gbk", b"\xD6\xD0"));
    h.page.navigate(&url("/"));
    h.settle();
    assert_eq!(h.page.eval("document.characterSet + ' ' + window.fromScript + ' ' + getComputedStyle(document.body).fontFamily").unwrap().replace(['"', '\''], ""), "GBK 文 中");
    // `responseText` uses the encoding of `Content-Type`. (`Response.text()` is always UTF-8.)
    h.page.eval("const x = new XMLHttpRequest(); x.open('GET', '/data'); x.onload = () => { window.fetched = x.responseText; }; x.send()").unwrap();
    h.settle();
    assert_eq!(h.page.eval("window.fetched").unwrap(), "中");
    // A GET form: the query has the bytes of GBK.
    h.net.take_requests();
    h.net.respond("GET", &url("/go?q=%D6%D0%CE%C4+a&e=x"), ScriptedResponse::html("<title>got</title>"));
    h.page.eval("document.forms.f.submit()").unwrap();
    h.settle();
    assert_eq!(h.page.title(), "got", "{:?}", h.net.requests().iter().map(|r| r.url.clone()).collect::<Vec<_>>());
    // A POST form: the body has the bytes of GBK.
    h.page.navigate(&url("/"));
    h.settle();
    h.net.take_requests();
    h.page.eval("document.forms.p.q.value += '\u{1F600}'; document.forms.p.submit()").unwrap();
    h.settle();
    let requests = h.net.take_requests();
    let post = requests.iter().find(|r| r.method == "POST").expect("the POST request");
    // A character that GBK does not have becomes a numeric character reference.
    assert_eq!(String::from_utf8_lossy(&post.body), "q=%D6%D0%26%23128512%3B");
}

#[test]
fn a_frame_has_its_own_encoding() {
    let mut h = empty();
    h.net.respond("GET", &url("/"), ScriptedResponse::html("<title>t</title><iframe src=/inner></iframe>"));
    h.net.respond("GET", &url("/inner"), ScriptedResponse::new(200, "text/html; charset=gbk", b"<title>\xD6\xD0</title>"));
    h.page.navigate(&url("/"));
    h.settle();
    let script = "const d = document.querySelector('iframe').contentDocument; d.characterSet + ' ' + d.title + ' ' + document.characterSet";
    assert_eq!(h.page.eval(script).unwrap(), "GBK 中 UTF-8");
}
