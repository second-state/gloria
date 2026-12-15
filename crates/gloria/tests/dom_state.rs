//! The state of a page that a script changes: `document.cookie`, `localStorage`, `sessionStorage`, the session
//! history (`pushState`, `popstate`, `hashchange`), `location`, `window.open`, `window.close`, the events of the
//! life of a document, the visibility, and `document.referrer`.

mod common;

use common::{empty, harness, Harness, ORIGIN};
use gloria::host::{Request, ScriptedResponse};
use gloria::navigate::PageEvent;
use gloria::page::Dialogs;

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn header(request: &Request, name: &str) -> Option<String> {
    request.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone())
}

fn history(h: &Harness) -> (Vec<String>, usize) {
    let (urls, index) = h.page.history();
    (urls.into_iter().map(str::to_string).collect(), index)
}

/// A page that records the events of the window in `log`.
const LOGGER: &str = "<!doctype html><title>t</title><body><p id=a>a</p><script>
    var log = [];
    addEventListener('popstate', (e) => log.push('popstate ' + JSON.stringify(e.state) + ' ' + location.pathname + location.hash));
    addEventListener('hashchange', (e) => log.push('hashchange ' + e.oldURL.split('/').pop() + ' > ' + e.newURL.split('/').pop()));
</script></body>";

#[test]
fn document_cookie_reads_and_writes_the_jar() {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/login"), ScriptedResponse::html("<!doctype html><body></body>").header("Set-Cookie", "sid=1; Path=/; HttpOnly").header("Set-Cookie", "theme=dark; Path=/"));
    h.net.respond("GET", &format!("{ORIGIN}/api"), ScriptedResponse::new(200, "text/plain", b"ok"));
    h.page.navigate(&format!("{ORIGIN}/login"));
    h.settle();
    // A script does not see an `HttpOnly` cookie, and it cannot replace it.
    let out = eval(
        &mut h,
        "const first = document.cookie;
         document.cookie = 'user=li; Path=/';
         document.cookie = 'sid=stolen';
         document.cookie = 'other=1; Domain=else.test';
         document.cookie = 'gone=1; Max-Age=0';
         document.cookie = 'deep=1; Path=/deep';
         return [first, document.cookie];",
    );
    assert_eq!(out, r#"["theme=dark","theme=dark; user=li"]"#);
    h.net.take_requests();
    h.page.eval("fetch('/api'); 0").unwrap();
    h.settle();
    assert_eq!(header(&h.net.take_requests()[0], "Cookie").as_deref(), Some("sid=1; theme=dark; user=li"));
    // The script removes a cookie with a date in the past.
    assert_eq!(eval(&mut h, "document.cookie = 'user=; expires=Thu, 01 Jan 1970 00:00:00 GMT; Path=/'; return document.cookie;"), r#""theme=dark""#);
}

#[test]
fn local_storage_keeps_items_for_each_origin() {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/a"), ScriptedResponse::html("<!doctype html><body>a</body>"));
    h.net.respond("GET", &format!("{ORIGIN}/b"), ScriptedResponse::html("<!doctype html><body>b</body>"));
    h.net.respond("GET", "http://else.test/", ScriptedResponse::html("<!doctype html><body>c</body>"));
    h.page.navigate(&format!("{ORIGIN}/a"));
    h.settle();
    h.page.take_events();
    let out = eval(
        &mut h,
        "localStorage.setItem('token', 'abc');
         localStorage.count = 5;
         localStorage['a b'] = 'x';
         sessionStorage.setItem('tab', '1');
         const first = [localStorage.length, localStorage.getItem('token'), localStorage.token, localStorage.count, localStorage.key(0), localStorage.key(9), localStorage.getItem('none'), localStorage.none,
                        Object.keys(localStorage), 'token' in localStorage, 'none' in localStorage, JSON.stringify(localStorage)];
         delete localStorage.count;
         localStorage.removeItem('a b');
         let quota = '';
         try { localStorage.setItem('big', 'x'.repeat(6 * 1024 * 1024)); } catch (e) { quota = e.name; }
         return [first, localStorage.length, quota, typeof localStorage.getItem, Object.prototype.toString.call(localStorage), localStorage === window.localStorage, sessionStorage.tab];",
    );
    assert_eq!(
        out,
        r#"[[3,"abc","abc","5","token",null,null,null,["token","count","a b"],true,false,"{\"token\":\"abc\",\"count\":\"5\",\"a b\":\"x\"}"],1,"QuotaExceededError","function","[object Storage]",true,"1"]"#
    );
    assert!(h.page.take_events().contains(&PageEvent::StorageChanged { origin: ORIGIN.to_string() }));
    // Another document of the origin reads the items. Another origin does not.
    h.page.navigate(&format!("{ORIGIN}/b"));
    h.settle();
    assert_eq!(eval(&mut h, "return [localStorage.getItem('token'), sessionStorage.getItem('tab')];"), r#"["abc","1"]"#);
    h.page.navigate("http://else.test/");
    h.settle();
    assert_eq!(eval(&mut h, "return [localStorage.getItem('token'), localStorage.length, sessionStorage.length];"), "[null,0,0]");
    // The host saves the items and gives them to a new page.
    let saved = h.page.storage().clone();
    assert_eq!(saved.items(ORIGIN), [("token".to_string(), "abc".to_string())]);
    let mut next = empty();
    next.page.set_storage(saved);
    next.page.load_html("<!doctype html><body></body>", &format!("{ORIGIN}/c"));
    next.settle();
    assert_eq!(eval(&mut next, "localStorage.clear(); return [localStorage.length];"), "[0]");
    assert_eq!(next.page.storage().areas().count(), 0);
}

#[test]
fn push_state_changes_the_url_without_a_load() {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/app"), ScriptedResponse::html(LOGGER));
    h.net.respond("GET", &format!("{ORIGIN}/other"), ScriptedResponse::html("<!doctype html><body>other</body>"));
    h.page.navigate(&format!("{ORIGIN}/app"));
    h.settle();
    h.page.take_events();
    h.net.take_requests();
    let out = eval(
        &mut h,
        "const before = [history.length, history.state];
         history.pushState({ step: 1 }, '', '/app/one?x=1');
         const one = [location.href, history.length, history.state.step, document.URL];
         history.pushState({ step: 2 }, '', 'two');
         history.replaceState({ step: 3 }, '', '#frag');
         const errors = [];
         for (const f of [() => history.pushState(null, '', 'http://else.test/'), () => history.pushState(() => 1, '')]) { try { f(); } catch (e) { errors.push(e.name); } }
         return [before, one, location.pathname + location.hash, history.length, history.state, errors, log];",
    );
    assert_eq!(out, format!(r#"[[1,null],["{ORIGIN}/app/one?x=1",2,1,"{ORIGIN}/app/one?x=1"],"/app/two#frag",3,{{"step":3}},["SecurityError","DataCloneError"],[]]"#));
    // No request, and the host sees the entries and the new URL.
    assert!(h.net.take_requests().is_empty());
    assert_eq!(history(&h), (vec![format!("{ORIGIN}/app"), format!("{ORIGIN}/app/one?x=1"), format!("{ORIGIN}/app/two#frag")], 2));
    assert_eq!(h.page.url(), format!("{ORIGIN}/app/two#frag"));
    let events = h.page.take_events();
    assert_eq!(events.iter().filter(|e| matches!(e, PageEvent::UrlChanged { .. })).count(), 3);
    assert!(!events.iter().any(|e| matches!(e, PageEvent::NavigationStarted { .. })));

    // `back` gives the state of the entry in a `popstate` event. The page loads nothing.
    h.page.eval("history.back(); 0").unwrap();
    h.settle();
    assert_eq!(eval(&mut h, "return [log.splice(0), history.state, location.pathname];"), r#"[["popstate {\"step\":1} /app/one","hashchange one?x=1 > two#frag"],{"step":1},"/app/one"]"#.replace("hashchange one?x=1 > two#frag", "hashchange two#frag > one?x=1"));
    h.page.go_back();
    assert_eq!(eval(&mut h, "return [log.splice(0), history.state, location.pathname];"), r#"[["popstate null /app"],null,"/app"]"#);
    h.page.eval("history.go(2); 0").unwrap();
    h.settle();
    assert_eq!(eval(&mut h, "return [log.splice(0)[0], history.state.step];"), r##"["popstate {\"step\":3} /app/two#frag",3]"##);
    assert!(h.net.take_requests().is_empty());

    // After another document, `back` loads the URL of the entry again, and the new document reads the state.
    h.page.navigate(&format!("{ORIGIN}/other"));
    h.settle();
    h.net.respond("GET", &format!("{ORIGIN}/app/two"), ScriptedResponse::html("<!doctype html><body><script>var seen = history.state && history.state.step;</script></body>"));
    h.page.go_back();
    h.settle();
    assert_eq!(eval(&mut h, "return [seen, location.href];"), format!(r#"[3,"{ORIGIN}/app/two#frag"]"#));
}

#[test]
fn a_fragment_change_dispatches_hashchange() {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/doc"), ScriptedResponse::html(LOGGER));
    h.page.navigate(&format!("{ORIGIN}/doc"));
    h.settle();
    h.net.take_requests();
    h.page.eval("location.hash = 'a'; 0").unwrap();
    h.settle();
    h.page.eval("location.hash = '#a'; location.href = '#b'; 0").unwrap();
    h.settle();
    h.page.eval("location.replace('#c'); 0").unwrap();
    h.settle();
    assert_eq!(eval(&mut h, "return [log.splice(0), location.hash, history.length];"), r##"[["popstate null /doc#a","hashchange doc > doc#a","popstate null /doc#b","hashchange doc#a > doc#b","popstate null /doc#c","hashchange doc#b > doc#c"],"#c",3]"##);
    assert_eq!(history(&h), (vec![format!("{ORIGIN}/doc"), format!("{ORIGIN}/doc#a"), format!("{ORIGIN}/doc#c")], 2));
    h.page.go_back();
    assert_eq!(eval(&mut h, "return log.splice(0);"), r##"["popstate null /doc#a","hashchange doc#c > doc#a"]"##);
    assert!(h.net.take_requests().is_empty());
}

#[test]
fn the_setters_of_location_navigate() {
    let mut h = empty();
    let page = |name: &str| ScriptedResponse::html(&format!("<!doctype html><title>{name}</title><body>{name}<script>var ref = document.referrer;</script></body>"));
    for name in ["one", "two", "three", "four"] {
        h.net.respond("GET", &format!("{ORIGIN}/{name}"), page(name));
    }
    h.net.respond("GET", &format!("{ORIGIN}/two?q=1"), page("query"));
    h.page.navigate(&format!("{ORIGIN}/one"));
    h.settle();
    h.page.eval("location.href = '/two'; 0").unwrap();
    h.settle();
    assert_eq!(eval(&mut h, "return [document.title, ref, document.domain];"), format!(r#"["two","{ORIGIN}/one","portal.test"]"#));
    // `replace` puts the new document in the place of the current entry.
    h.page.eval("location.replace('three'); 0").unwrap();
    h.settle();
    assert_eq!(history(&h), (vec![format!("{ORIGIN}/one"), format!("{ORIGIN}/three")], 1));
    h.page.eval("location.assign('/four'); 0").unwrap();
    h.settle();
    h.page.eval("window.location = '/two'; 0").unwrap();
    h.settle();
    h.page.eval("location.search = '?q=1'; 0").unwrap();
    h.settle();
    assert_eq!(eval(&mut h, "return [document.title, location.search];"), r#"["query","?q=1"]"#);
    assert_eq!(history(&h).0.len(), 5);
    // `reload` asks for the document again and keeps the entries. The referrer of the document stays.
    h.net.take_requests();
    h.page.eval("location.reload(); 0").unwrap();
    h.settle();
    assert_eq!(h.net.take_requests().iter().map(|r| r.url.clone()).collect::<Vec<_>>(), [format!("{ORIGIN}/two?q=1")]);
    assert_eq!(history(&h).0.len(), 5);
    assert_eq!(eval(&mut h, "return ref;"), format!(r#""{ORIGIN}/two""#));
}

#[test]
fn open_and_close_ask_the_host() {
    let mut h = harness("<!doctype html><body></body>");
    h.page.take_events();
    assert_eq!(eval(&mut h, "const w = open('/help?topic=1', '_blank'); close(); return [w, open()];"), "[null,null]");
    assert_eq!(h.page.take_events(), [PageEvent::OpenUrlRequest { url: format!("{ORIGIN}/help?topic=1") }, PageEvent::CloseRequest]);
    assert_eq!(h.page.url(), format!("{ORIGIN}/"));
}

struct Answer(bool);
impl Dialogs for Answer {
    fn alert(&mut self, _: &str) {}
    fn confirm(&mut self, _: &str) -> bool {
        self.0
    }
    fn prompt(&mut self, _: &str, _: &str) -> Option<String> {
        None
    }
}

#[test]
fn a_document_gets_the_events_of_its_life() {
    let mut h = empty();
    // The old document tells the server with a beacon that it goes away. The request leaves before the new document.
    h.net.respond(
        "GET",
        &format!("{ORIGIN}/one"),
        ScriptedResponse::html(
            "<!doctype html><body><script>
               var log = [];
               addEventListener('pageshow', (e) => log.push('pageshow'));
               addEventListener('beforeunload', (e) => { navigator.sendBeacon('/bye', 'beforeunload'); if (window.keep) e.preventDefault(); });
               addEventListener('pagehide', (e) => navigator.sendBeacon('/bye', 'pagehide ' + e.persisted));
               addEventListener('unload', () => { navigator.sendBeacon('/bye', 'unload'); location.href = '/trap'; });
               document.addEventListener('visibilitychange', () => log.push(document.visibilityState + ' ' + document.hidden));
             </script></body>",
        ),
    );
    h.net.respond("GET", &format!("{ORIGIN}/two"), ScriptedResponse::html("<!doctype html><body>two</body>"));
    h.net.respond("POST", &format!("{ORIGIN}/bye"), ScriptedResponse::new(204, "", b""));
    h.page.navigate(&format!("{ORIGIN}/one"));
    h.settle();
    h.page.set_visible(false);
    h.page.set_visible(false);
    h.page.set_visible(true);
    assert_eq!(eval(&mut h, "return log;"), r#"["pageshow","hidden true","visible false"]"#);

    // The listener asks to keep the document, and the user agrees: the page does not navigate. The question needs
    // an action of the user in the document (sticky activation).
    h.click(5.0, 5.0);
    h.page.set_dialogs(Box::new(Answer(false)));
    h.page.eval("window.keep = true; 0").unwrap();
    h.net.take_requests();
    h.page.take_events();
    h.page.navigate(&format!("{ORIGIN}/two"));
    h.settle();
    assert_eq!(h.page.url(), format!("{ORIGIN}/one"));
    assert_eq!(h.page.take_events(), [PageEvent::NavigationAborted { url: format!("{ORIGIN}/two") }]);
    // The user leaves.
    h.page.set_dialogs(Box::new(Answer(true)));
    h.net.take_requests();
    h.page.navigate(&format!("{ORIGIN}/two"));
    h.settle();
    assert_eq!(h.page.url(), format!("{ORIGIN}/two"));
    let requests = h.net.take_requests();
    let lines: Vec<String> = requests.iter().map(|r| format!("{} {}", r.url.rsplit('/').next().unwrap(), String::from_utf8_lossy(&r.body))).collect();
    assert_eq!(lines, ["bye beforeunload", "two ", "bye pagehide false", "bye unload"]);
}

#[test]
fn an_input_event_of_a_deletion_has_its_input_type() {
    let mut h = harness(&format!("{}<input id=i value=abc><script>var log = []; document.getElementById('i').addEventListener('input', (e) => log.push(e.inputType));</script>", common::PLAIN));
    h.click_id("i");
    h.key("End");
    h.key("Backspace");
    h.text("x");
    h.key("Home");
    h.key("Delete");
    assert_eq!(eval(&mut h, "return [log, document.getElementById('i').value];"), r#"[["deleteContentBackward","insertText","deleteContentForward"],"bx"]"#);
}

#[test]
fn a_submission_checks_the_pattern() {
    let mut h = harness(&format!("{}<form action=/go><input id=code name=code pattern='[0-9]{{4}}' value=12a><button id=b>Go</button></form>", common::PLAIN));
    h.net.respond("GET", &format!("{ORIGIN}/go?code=1234"), ScriptedResponse::html("<!doctype html><body>done</body>"));
    h.page.take_events();
    h.click_id("b");
    h.settle();
    let events = h.page.take_events();
    assert!(events.iter().any(|e| matches!(e, PageEvent::ValidationFailed { problem: gloria::forms::ValidationProblem::PatternMismatch, .. })), "{events:?}");
    assert_eq!(h.page.url(), format!("{ORIGIN}/"));
    h.page.eval("document.getElementById('code').value = '1234'; 0").unwrap();
    h.click_id("b");
    h.settle();
    assert_eq!(h.page.url(), format!("{ORIGIN}/go?code=1234"));
}
