//! Two network login pages that work with scripts, from the first request to the page that says "connected".
//! The first one uses `fetch` and JSON. The second one uses `XMLHttpRequest`, `document.cookie`, and a `Refresh`.
//!
//! The network is a `ScriptedNetwork`, so the tests name the exact requests. The text is real text (`CosmicText`).
//! With `GLORIA_PNG_DIR=<directory>` each step writes a PNG file, so that a person can look at the pages.

use gloria::dom::DomTree;
use gloria::host::{Request, ScriptedNetwork, ScriptedResponse, TestEntropy};
use gloria::navigate::PageEvent;
use gloria::page::{Hosts, InputEvent, Page, PointerButton, Viewport};
use gloria::paint::DisplayItem;
use gloria_ref::{engine_setup, log_lines, render_page, save_png, settle, CosmicText, ManualClock, SharedText};

const ORIGIN: &str = "http://portal.test";

struct Host {
    page: Page,
    net: ScriptedNetwork,
    clock: ManualClock,
    text: SharedText,
}

fn host() -> Host {
    let net = ScriptedNetwork::new();
    let clock = ManualClock::new();
    let text = SharedText::new(CosmicText::new());
    let hosts = Hosts { text: Box::new(text.clone()), network: Box::new(net.clone()), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let mut page = Page::new(hosts, Viewport { width: 420.0, height: 560.0, device_pixel_ratio: 1.0 });
    page.set_engine_setup(engine_setup());
    Host { page, net, clock, text }
}

impl Host {
    fn click(&mut self, id: &str) {
        let dom = self.page.dom();
        let node = dom.descendants(dom.document()).into_iter().find(|n| dom.attr(*n, "id") == Some(id)).unwrap_or_else(|| panic!("no element has the id {id}"));
        let rect = dom.layout_rect(node).unwrap_or_else(|| panic!("{id} has no box"));
        let scroll = self.page.scroll_offset();
        let (x, y) = (rect.x + rect.width / 2.0 - scroll.x, rect.y + rect.height / 2.0 - scroll.y);
        self.clock.advance(1000.0);
        self.page.handle_event(InputEvent::PointerMove { x, y });
        self.page.handle_event(InputEvent::PointerDown { x, y, button: PointerButton::Primary });
        self.page.handle_event(InputEvent::PointerUp { x, y, button: PointerButton::Primary });
        settle(&mut self.page);
    }

    fn type_text(&mut self, text: &str) {
        self.page.handle_event(InputEvent::Text(text.to_string()));
        settle(&mut self.page);
    }

    /// The text that the page paints.
    fn shown(&self) -> String {
        let items = &self.page.display_list().items;
        items.iter().filter_map(|i| if let DisplayItem::Text { text, .. } = i { Some(text.as_str()) } else { None }).collect::<Vec<_>>().join(" ")
    }

    fn picture(&self, name: &str) {
        if let Ok(dir) = std::env::var("GLORIA_PNG_DIR") {
            save_png(&render_page(&self.page, &self.text), &std::path::Path::new(&dir).join(format!("{name}.png"))).expect("the PNG file is written");
        }
    }

    fn requests(&self) -> Vec<Request> {
        self.net.take_requests()
    }
}

fn header(request: &Request, name: &str) -> Option<String> {
    request.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone())
}

fn lines(requests: &[Request]) -> Vec<String> {
    requests.iter().map(|r| format!("{} {}", r.method, r.url.trim_start_matches(ORIGIN))).collect()
}

const STYLE: &str = "<style>
  body { font: 16px sans-serif; margin: 0; background: #e8eef7; color: #1f2937 }
  .card { max-width: 320px; margin: 36px auto; padding: 24px; background: #fff; border-radius: 12px; box-shadow: 0 2px 10px rgba(0,0,0,.2) }
  h1 { font-size: 22px; margin: 0 0 12px }
  label { display: block; margin: 14px 0 4px; font-size: 14px }
  input { width: 100%; box-sizing: border-box; padding: 8px; font-size: 16px; border: 1px solid #94a3b8; border-radius: 6px }
  button { margin-top: 18px; width: 100%; padding: 10px; font-size: 16px; background: #2563eb; color: #fff; border: 0; border-radius: 6px }
  #msg { color: #b91c1c; min-height: 20px; margin: 10px 0 0 }
  .ok { color: #15803d; font-weight: bold }
</style>";

const FETCH_LOGIN: &str = "<h1>Hotel Wi-Fi</h1>
<p id=state>The page checks the connection.</p>
<form id=form hidden>
  <label for=room>Room</label><input id=room name=room required>
  <label for=code>Access code</label><input id=code name=code type=password required>
  <button id=go>Connect</button>
  <p id=msg></p>
</form>
<script>
  const params = new URLSearchParams(location.search);
  const $ = (id) => document.getElementById(id);
  fetch('/api/status').then((r) => r.json()).then((s) => {
    if (s.online) { location.href = '/welcome'; return; }
    $('state').textContent = 'Sign in to use the network of ' + s.site + '.';
    $('form').hidden = false;
    $('room').value = params.get('room') || '';
  });
  $('form').addEventListener('submit', async (e) => {
    e.preventDefault();
    $('msg').textContent = '';
    const r = await fetch('/api/login', { method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ room: $('room').value, code: $('code').value, mac: params.get('mac') }) });
    const out = await r.json();
    if (out.ok) { localStorage.setItem('room', $('room').value); location.href = out.redirect; }
    else { $('msg').textContent = out.error; $('code').value = ''; }
  });
</script>";

fn document(title: &str, body: &str) -> ScriptedResponse {
    ScriptedResponse::html(&format!("<!doctype html><html><head><meta charset=utf-8><meta name=viewport content='width=device-width'><title>{title}</title>{STYLE}</head><body><div class=card>{body}</div></body></html>"))
}

fn json(body: &str) -> ScriptedResponse {
    ScriptedResponse::new(200, "application/json", body.as_bytes())
}

#[test]
fn a_portal_with_fetch_logs_in() {
    let mut h = host();
    let url = |path: &str| format!("{ORIGIN}{path}");
    h.net.respond("GET", &url("/login?mac=aa-bb-cc&room=204"), document("Hotel Wi-Fi", FETCH_LOGIN));
    h.net.respond("GET", &url("/api/status"), json(r#"{"online": false, "site": "Hotel Aurora"}"#));
    h.net.respond("POST", &url("/api/login"), json(r#"{"ok": false, "error": "The access code is not correct."}"#));
    h.net.respond(
        "GET",
        &url("/welcome"),
        document("Connected", "<h1>Connected</h1><p id=who class=ok></p><p>You can close this page.</p><script>document.getElementById('who').textContent = 'Room ' + localStorage.getItem('room') + ' is online.';</script>"),
    );
    h.page.navigate(&url("/login?mac=aa-bb-cc&room=204"));
    settle(&mut h.page);
    assert_eq!(lines(&h.requests()), ["GET /login?mac=aa-bb-cc&room=204", "GET /api/status"]);
    // The script got the status and showed the form, with the room of the query.
    let shown = h.shown();
    assert!(shown.contains("Sign in to use the network of Hotel Aurora.") && shown.contains("Access code") && shown.contains("204"), "{shown}");
    h.picture("portal-fetch-1-form");

    // A wrong code: the script shows the error of the server and stays on the page.
    h.click("code");
    h.type_text("0000");
    h.click("go");
    let requests = h.requests();
    assert_eq!(lines(&requests), ["POST /api/login"]);
    assert_eq!(String::from_utf8_lossy(&requests[0].body), r#"{"room":"204","code":"0000","mac":"aa-bb-cc"}"#);
    assert_eq!(header(&requests[0], "Content-Type").as_deref(), Some("application/json"));
    assert_eq!(header(&requests[0], "Origin").as_deref(), Some(ORIGIN));
    assert_eq!(header(&requests[0], "Referer"), Some(url("/login?mac=aa-bb-cc&room=204")));
    assert!(h.shown().contains("The access code is not correct."), "{}", h.shown());
    assert_eq!(h.page.url(), url("/login?mac=aa-bb-cc&room=204"));
    h.picture("portal-fetch-2-error");

    // The correct code: the server answers with the next URL, and the script goes there.
    h.net.respond("POST", &url("/api/login"), json(r#"{"ok": true, "redirect": "/welcome"}"#));
    h.page.take_events();
    h.click("code");
    h.type_text("4711");
    h.click("go");
    let requests = h.requests();
    assert_eq!(lines(&requests), ["POST /api/login", "GET /welcome"]);
    assert_eq!(String::from_utf8_lossy(&requests[0].body), r#"{"room":"204","code":"4711","mac":"aa-bb-cc"}"#);
    assert_eq!(h.page.url(), url("/welcome"));
    assert_eq!(h.page.title(), "Connected");
    assert!(h.shown().contains("Room 204 is online."), "{}", h.shown());
    let events = h.page.take_events();
    assert!(events.contains(&PageEvent::LoadFinished { url: url("/welcome") }), "{events:?}");
    assert!(!events.iter().any(|e| matches!(e, PageEvent::ScriptError { .. })), "{events:?}");
    assert_eq!(log_lines(&mut h.page), Vec::<String>::new());
    h.picture("portal-fetch-3-welcome");
}

const XHR_PORTAL: &str = "<h1>Cafe network</h1>
<p id=terms>Read the terms of use, then accept them to go online.</p>
<p id=state></p>
<button id=accept disabled>Accept and connect</button>
<script>
  var state = document.getElementById('state'), button = document.getElementById('accept');
  var start = new XMLHttpRequest();
  start.open('GET', '/session');
  start.onreadystatechange = function () {
    if (start.readyState !== 4) return;
    if (start.status === 200) {
      state.textContent = 'Session ' + JSON.parse(start.responseText).session + ' is ready.';
      button.disabled = false;
    } else {
      state.textContent = 'The network does not answer.';
    }
  };
  start.send();
  button.onclick = function () {
    var x = new XMLHttpRequest();
    x.open('POST', '/accept');
    x.setRequestHeader('Content-Type', 'application/x-www-form-urlencoded');
    x.onload = function () {
      if (x.status !== 204) { state.textContent = 'The server said ' + x.status + '.'; return; }
      document.cookie = 'accepted=1; path=/';
      location.replace('/wait');
    };
    x.send('terms=1&lang=' + encodeURIComponent(navigator.language));
  };
</script>";

#[test]
fn a_portal_with_xhr_cookies_and_a_refresh_logs_in() {
    let mut h = host();
    let url = |path: &str| format!("{ORIGIN}{path}");
    h.net.respond("GET", &url("/"), document("Cafe network", XHR_PORTAL));
    h.net.respond("GET", &url("/session"), json(r#"{"session": "S-17"}"#).header("Set-Cookie", "sid=S-17; Path=/; HttpOnly"));
    h.net.respond("POST", &url("/accept"), ScriptedResponse::new(204, "", b""));
    h.net.respond(
        "GET",
        &url("/wait"),
        document("One moment", "<h1>One moment</h1><p>The network opens the connection.</p>").header("Refresh", "2; url=/online"),
    );
    h.net.respond("GET", &url("/online"), document("Online", "<h1>Online</h1><p class=ok id=c></p><script>document.getElementById('c').textContent = 'Cookies of the page: ' + document.cookie;</script>"));
    h.page.navigate(&url("/"));
    settle(&mut h.page);
    assert_eq!(lines(&h.requests()), ["GET /", "GET /session"]);
    assert!(h.shown().contains("Session S-17 is ready."), "{}", h.shown());
    h.picture("portal-xhr-1-terms");

    h.click("accept");
    let requests = h.requests();
    assert_eq!(lines(&requests), ["POST /accept", "GET /wait"]);
    assert_eq!(String::from_utf8_lossy(&requests[0].body), "terms=1&lang=en");
    assert_eq!(header(&requests[0], "Content-Type").as_deref(), Some("application/x-www-form-urlencoded"));
    // The cookie of the session goes with the request of the script. The script cannot read it.
    assert_eq!(header(&requests[0], "Cookie").as_deref(), Some("sid=S-17"));
    assert_eq!(header(&requests[1], "Cookie").as_deref(), Some("sid=S-17; accepted=1"));
    assert_eq!(h.page.url(), url("/wait"));
    // `location.replace`: the terms page is not in the session history.
    assert_eq!(h.page.history(), (vec![url("/wait").as_str()], 0));
    h.picture("portal-xhr-2-wait");

    // The `Refresh` header of the page goes to the last page after two seconds.
    let pump = h.page.pump();
    assert!(pump.next_timer.is_some());
    h.clock.advance(1999.0);
    settle(&mut h.page);
    assert_eq!(h.page.url(), url("/wait"));
    h.clock.advance(1.0);
    settle(&mut h.page);
    assert_eq!(h.page.url(), url("/online"));
    assert_eq!(lines(&h.requests()), ["GET /online"]);
    assert!(h.shown().contains("Cookies of the page: accepted=1"), "{}", h.shown());
    assert_eq!(log_lines(&mut h.page), Vec::<String>::new());
    h.picture("portal-xhr-3-online");
}
