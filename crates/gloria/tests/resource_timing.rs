//! `PerformanceResourceTiming`, its buffer, and `PerformanceObserver` for `resource`. The facts of the first tests were read
//! from Chrome with two servers of this computer. The attack tests show that a document learns no fact about a resource of
//! another origin that the standard hides.

mod common;

use common::{empty, Harness, ORIGIN};
use gloria::host::ScriptedResponse;
use gloria::net::cache::HttpCache;

const B: &str = "http://b.test";

fn settle(h: &mut Harness) {
    for _ in 0..6 {
        h.settle();
    }
}

/// A page whose document is `html`. `prepare` sets the responses of the resources.
fn open(html: &str, prepare: impl Fn(&Harness)) -> Harness {
    let mut h = empty();
    prepare(&h);
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(&format!("<!doctype html>{html}")));
    h.page.navigate(&format!("{ORIGIN}/"));
    settle(&mut h);
    h
}

fn text(body: &str) -> ScriptedResponse {
    ScriptedResponse::new(200, "text/plain", body.as_bytes())
}

fn run(h: &mut Harness, body: &str) -> String {
    h.page.eval(&format!("globalThis.result = 'pending'; (async () => {{ {body} }})().then((v) => {{ result = String(v); }}, (e) => {{ result = 'error ' + e; }}); 0")).unwrap();
    settle(h);
    h.page.eval("result").unwrap()
}

/// One line for each entry: the URL without the origin of the document, the type, and the times (`0`: zero, `s`: the
/// start, `+`: later), the sizes, and the status.
const SHOW: &str = "const show = (e) => e.name.replace(location.origin, '') + ' ' + e.initiatorType + ' '
    + ['redirectStart', 'redirectEnd', 'fetchStart', 'domainLookupStart', 'connectStart', 'connectEnd', 'secureConnectionStart', 'requestStart', 'responseStart', 'responseEnd'].map((k) => (e[k] === 0 ? '0' : e[k] === e.startTime ? 's' : '+')).join('')
    + ' ' + [e.transferSize, e.encodedBodySize, e.decodedBodySize, e.responseStatus, e.contentType || '-'].join();
  const all = () => performance.getEntriesByType('resource').map(show).join('\\n');";

/// Fetches `url` with `init`. The response comes 5 ms after each request. The result is the entry.
fn fetched(h: &mut Harness, url: &str, init: &str, hops: &[&str]) -> String {
    for hop in hops {
        h.net.hold("GET", hop);
    }
    h.page.eval(&format!("performance.clearResourceTimings(); globalThis.done = false; fetch('{url}', {{ {init} }}).then((r) => r.text(), () => 0).then(() => {{ done = true; }}); 0")).unwrap();
    settle(h);
    for hop in hops {
        h.clock.advance(5.0);
        h.net.release("GET", hop);
        settle(h);
    }
    assert_eq!(h.page.eval("done").unwrap(), "true", "{url}");
    h.page.eval(&format!("(() => {{ {SHOW} return all(); }})()")).unwrap()
}

fn plain() -> Harness {
    let h = open("<p>text</p>", |_| {});
    h.clock.advance(50.0);
    h
}

#[test]
fn the_resources_of_a_document_have_entries_with_their_initiators() {
    let png: &[u8] = include_bytes!("../../gloria-ref/pages/dot.png");
    let mut h = open(
        "<link rel=stylesheet href=/a.css><script src=/a.js></script><script type=module src=/m.js></script><div></div><img src=/i.png><input type=image src=/in.png><video poster=/v.png></video>
         <svg><image href=/s.png /></svg><iframe src=/frame></iframe><img src='data:image/png,x'>",
        |h| {
            h.net.respond("GET", &format!("{ORIGIN}/a.css"), ScriptedResponse::new(200, "text/css", b"@import '/b.css'; div { background: url(/bg.png) }"));
            h.net.respond("GET", &format!("{ORIGIN}/b.css"), ScriptedResponse::new(200, "text/css", b"p { color: red }"));
            h.net.respond("GET", &format!("{ORIGIN}/a.js"), ScriptedResponse::new(200, "text/javascript", b"0;"));
            h.net.respond("GET", &format!("{ORIGIN}/m.js"), ScriptedResponse::new(200, "text/javascript", b"import '/n.js';"));
            h.net.respond("GET", &format!("{ORIGIN}/n.js"), ScriptedResponse::new(200, "text/javascript", b"0;"));
            for name in ["bg", "i", "in", "v", "s"] {
                h.net.respond("GET", &format!("{ORIGIN}/{name}.png"), ScriptedResponse::new(200, "image/png", png));
            }
            h.net.respond("GET", &format!("{ORIGIN}/frame"), ScriptedResponse::html("<p>frame"));
        },
    );
    let out = h.page.eval("performance.getEntriesByType('resource').map((e) => [e.name.replace(location.origin, ''), e.initiatorType, e.renderBlockingStatus, e.responseStatus].join()).sort().join(' ')").unwrap();
    assert_eq!(
        out,
        "/a.css,link,blocking,200 /a.js,script,blocking,200 /b.css,css,blocking,200 /bg.png,css,non-blocking,200 /frame,iframe,non-blocking,200 /i.png,img,non-blocking,200 \
         /in.png,input,non-blocking,200 /m.js,script,non-blocking,200 /n.js,script,non-blocking,200 /s.png,image,non-blocking,200 /v.png,video,non-blocking,200"
    );
    let same = h.page.eval("const e = performance.getEntriesByType('resource'); [e[0] === performance.getEntriesByType('resource')[0], e[0] instanceof PerformanceResourceTiming, e[0] instanceof PerformanceEntry, e[0].startTime + e[0].duration === e[0].responseEnd, performance.getEntriesByName(e[0].name).length].join()").unwrap();
    assert_eq!(same, "true,true,true,true,1");
}

#[test]
fn an_entry_has_the_times_the_sizes_and_the_status_of_its_request() {
    let mut h = plain();
    let a = &format!("{ORIGIN}/a");
    h.net.respond("GET", a, text("0123456789"));
    assert_eq!(fetched(&mut h, "/a#part", "", &[a]), "/a#part fetch 00ssss0s++ 310,10,10,200,text/plain");
    assert_eq!(h.page.eval("const x = performance.getEntriesByType('resource')[0]; [x.responseStart - x.startTime, x.duration, x.startTime * 10 % 1].join()").unwrap(), "5,5,0");
    h.net.respond("GET", a, ScriptedResponse::new(404, "text/plain", b"no"));
    assert_eq!(fetched(&mut h, "/a", "", &[a]), "/a fetch 00ssss0s++ 302,2,2,404,text/plain");
    // The host gives the decoded bytes, and the header tells the size of the encoded bytes.
    h.net.respond("GET", a, text("0123456789").header("Content-Encoding", "gzip").header("Content-Length", "4"));
    assert_eq!(fetched(&mut h, "/a", "", &[a]), "/a fetch 00ssss0s++ 304,4,10,200,text/plain");
    h.net.respond("GET", a, ScriptedResponse::error("no network"));
    assert_eq!(fetched(&mut h, "/a", "", &[a]), "/a fetch 00s000000+ 0,0,0,0,-");
    assert_eq!(fetched(&mut h, "data:text/plain,a", "", &[]), "");
}

#[test]
fn a_redirect_in_the_origin_has_its_times() {
    let mut h = plain();
    let (r, a) = (&format!("{ORIGIN}/r"), &format!("{ORIGIN}/a"));
    h.net.respond("GET", r, ScriptedResponse::redirect(302, "/a"));
    h.net.respond("GET", a, text("body"));
    assert_eq!(fetched(&mut h, "/r", "", &[r, a]), "/r fetch s+++++0+++ 304,4,4,200,text/plain");
    assert_eq!(fetched(&mut h, "/r", "redirect: 'manual'", &[r]), "/r fetch 00s000000+ 0,0,0,0,-");
    assert_eq!(fetched(&mut h, "/r", "redirect: 'error'", &[r]), "/r fetch 00s000000+ 0,0,0,0,-");
}

#[test]
fn a_response_of_the_cache_says_so() {
    let mut h = plain();
    h.page.set_http_cache(Some(HttpCache::new()));
    h.net.respond("GET", &format!("{ORIGIN}/a"), text("body").header("Cache-Control", "max-age=100"));
    let code = "for (let i = 0; i < 2; i++) await (await fetch('/a')).text(); return performance.getEntriesByType('resource').map((e) => [e.transferSize, e.encodedBodySize, e.deliveryType].join()).join(' ')";
    assert_eq!(run(&mut h, code), "304,4, 0,4,cache");
    let mut h = plain();
    h.page.set_http_cache(Some(HttpCache::new()));
    for name in ["a", "b"] {
        h.net.respond("GET", &format!("{ORIGIN}/{name}"), ScriptedResponse::new(200, "text/html", b"<p>").header("Cache-Control", "max-age=100"));
    }
    run(&mut h, "await (await fetch('/a')).text(); await (await fetch('/b')).text(); performance.clearResourceTimings(); document.body.innerHTML = '<iframe src=/a></iframe><link rel=stylesheet href=/b>'; return 0");
    assert_eq!(run(&mut h, "return performance.getEntriesByType('resource').map((e) => e.initiatorType + e.deliveryType).sort().join()"), "iframecache,linkcache");
}

#[test]
fn a_resource_of_another_origin_shows_only_its_start_and_its_end() {
    let mut h = plain();
    let a = &format!("{B}/a");
    let opaque = "http://b.test/a fetch 00s000000+ 0,0,0,0,-";
    let full = |status: &str| format!("http://b.test/a fetch 00ssss0s++ 304,4,4,{status}");
    h.net.respond("GET", a, text("body"));
    assert_eq!(fetched(&mut h, a, "mode: 'no-cors'", &[a]), opaque);
    // The CORS check fails: a network error, also with the header.
    h.net.respond("GET", a, text("body").header("Timing-Allow-Origin", "*"));
    assert_eq!(fetched(&mut h, a, "", &[a]), opaque);
    assert_eq!(fetched(&mut h, a, "mode: 'no-cors'", &[a]), full("0,-"));
    h.net.respond("GET", a, text("body").header("Access-Control-Allow-Origin", "*"));
    assert_eq!(fetched(&mut h, a, "", &[a]), "http://b.test/a fetch 00s000000+ 0,0,0,200,text/plain");
    for (value, shown) in [("*", true), (ORIGIN, true), ("http://x.test, *", true), ("http://x.test", false), ("null", false), ("", false), ("http://b.test", false), ("HTTP://PORTAL.TEST", false)] {
        h.net.respond("GET", a, text("body").header("Access-Control-Allow-Origin", "*").header("Timing-Allow-Origin", value));
        let want = if shown { full("200,text/plain") } else { "http://b.test/a fetch 00s000000+ 0,0,0,200,text/plain".to_string() };
        assert_eq!(fetched(&mut h, a, "", &[a]), want, "{value}");
    }
}

#[test]
fn a_redirect_of_another_origin_does_not_leak() {
    let mut h = plain();
    let (own, back, b, b2, c) = (&format!("{ORIGIN}/own"), &format!("{ORIGIN}/back"), &format!("{B}/b"), &format!("{B}/b2"), &"http://c.test/c".to_string());
    let open = |r: ScriptedResponse| r.header("Access-Control-Allow-Origin", "*");
    let tao = |r: ScriptedResponse, v: &str| r.header("Timing-Allow-Origin", v);
    // Own origin, then another one: each response of the other origin needs the header.
    h.net.respond("GET", own, ScriptedResponse::redirect(302, b));
    h.net.respond("GET", b, open(text("body")));
    assert_eq!(fetched(&mut h, "/own", "", &[own, b]), "/own fetch 00s000000+ 0,0,0,200,text/plain");
    h.net.respond("GET", b, tao(open(text("body")), ORIGIN));
    assert_eq!(fetched(&mut h, "/own", "", &[own, b]), "/own fetch s+++++0+++ 304,4,4,200,text/plain");
    // A hop without the header hides the facts, also if the last response has the header.
    h.net.respond("GET", b, open(ScriptedResponse::redirect(302, b2)));
    h.net.respond("GET", b2, tao(open(text("body")), "*"));
    assert_eq!(fetched(&mut h, "/own", "", &[own, b, b2]), "/own fetch 00s000000+ 0,0,0,200,text/plain");
    // After another origin, a response of the own origin needs the header too, and the origin is not its name.
    h.net.respond("GET", b, tao(open(ScriptedResponse::redirect(302, back)), "*"));
    for (value, shown) in [(ORIGIN, false), ("null", true), ("*", true)] {
        h.net.respond("GET", back, tao(open(text("body")), value));
        let want = if shown { "http://b.test/b fetch s+++++0+++ 304,4,4,200,text/plain" } else { "http://b.test/b fetch 00s000000+ 0,0,0,200,text/plain" };
        assert_eq!(fetched(&mut h, b, "", &[b, back]), want, "{value}");
    }
    // Two other origins, in the mode `no-cors`: no status.
    h.net.respond("GET", b, ScriptedResponse::redirect(302, c));
    h.net.respond("GET", c, text("secret"));
    assert_eq!(fetched(&mut h, b, "mode: 'no-cors'", &[b, c]), "http://b.test/b fetch 00s000000+ 0,0,0,0,-");
    // A host that followed a redirect itself.
    h.net.respond("GET", own, tao(open(text("body")), "*").at(b));
    assert_eq!(fetched(&mut h, "/own", "", &[own]), "/own fetch 00s000000+ 0,0,0,200,text/plain");
}

#[test]
fn a_synchronous_request_does_not_leak_the_status_of_a_failed_check() {
    let mut h = plain();
    h.net.respond("GET", &format!("{B}/a"), ScriptedResponse::new(403, "text/secret", b"body").header("Timing-Allow-Origin", "*"));
    h.net.respond("GET", &format!("{ORIGIN}/a"), text("body"));
    let code = format!("{SHOW} for (const u of ['{B}/a', '/a']) {{ const x = new XMLHttpRequest(); x.open('GET', u, false); try {{ x.send(); }} catch {{}} }} return all().replaceAll('+', 's')");
    assert_eq!(run(&mut h, &code), "http://b.test/a xmlhttprequest 00s000000s 0,0,0,0,-\n/a xmlhttprequest 00ssss0sss 304,4,4,200,text/plain");
}

#[test]
fn the_files_of_a_closed_sheet_have_no_entry() {
    // Chrome does the same: the document must not learn what a sheet of another origin names.
    let css = "@import '/b.css'; @import 'http://portal.test/own.css'; div { background: url(/bg.png) } p { --x: url(/x.png) }";
    for (cors, want) in [("", "http://b.test/a.css /own.png"), ("crossorigin", "/own.css /own.png http://b.test/a.css http://b.test/b.css http://b.test/bg.png /nested.png")] {
        let mut h = open(&format!("<link {cors} rel=stylesheet href={B}/a.css><div id=d></div><img src=/own.png>"), |h| {
            h.net.respond("GET", &format!("{B}/a.css"), ScriptedResponse::new(200, "text/css", css.as_bytes()).header("Access-Control-Allow-Origin", "*").header("Timing-Allow-Origin", "*"));
            h.net.respond("GET", &format!("{B}/b.css"), ScriptedResponse::new(200, "text/css", b""));
            h.net.respond("GET", &format!("{ORIGIN}/own.css"), ScriptedResponse::new(200, "text/css", b"#d { list-style-image: url(/nested.png) }"));
        });
        let out = h.page.eval("performance.getEntriesByType('resource').map((e) => e.name.replace(location.origin, '')).sort().join(' ')").unwrap();
        let mut want: Vec<&str> = want.split(' ').collect();
        want.sort();
        assert_eq!(out, want.join(" "), "{cors}");
    }
}

#[test]
fn a_document_sees_only_its_own_entries() {
    let mut h = open("<iframe id=f src=/frame></iframe><iframe id=g src=http://b.test/frame></iframe>", |h| {
        for origin in [ORIGIN, B] {
            h.net.respond("GET", &format!("{origin}/frame"), ScriptedResponse::html("<link rel=stylesheet href=/secret.css><script>onmessage = (e) => e.source.postMessage(JSON.stringify(performance.getEntriesByType('resource').map((e) => e.name)), '*')</script>").header("Timing-Allow-Origin", "x"));
            h.net.respond("GET", &format!("{origin}/secret.css"), ScriptedResponse::new(200, "text/css", b""));
            h.net.respond("GET", &format!("{origin}/next"), ScriptedResponse::html("next"));
            h.net.respond("GET", &format!("{origin}/new"), ScriptedResponse::html("new"));
        }
    });
    let names = format!("{SHOW} return all().replaceAll('+', 's')");
    assert_eq!(run(&mut h, &names), "/frame iframe 0000000000 497,197,197,200,text/html\nhttp://b.test/frame iframe 0000000000 0,0,0,0,-".replace("497,197,197", &sizes(&mut h)));
    let asked = run(&mut h, "const got = []; onmessage = (e) => got.push(e.data); f.contentWindow.postMessage(1, '*'); g.contentWindow.postMessage(1, '*'); await new Promise((r) => setTimeout(r)); await new Promise((r) => setTimeout(r)); return got.sort().join()");
    assert_eq!(asked, r#"["http://b.test/secret.css"],["http://portal.test/secret.css"]"#);
    // A navigation of the frame by its document or by `location` has no entry. A new `src` has one.
    run(&mut h, "f.contentWindow.location = '/next'; g.contentWindow.location = 'http://b.test/next'; return 0");
    run(&mut h, "f.src = '/new'; return 0");
    assert_eq!(run(&mut h, "return performance.getEntriesByType('resource').map((e) => e.name.replace(location.origin, '')).join(' ')"), "/frame http://b.test/frame /new");
    // The times and the redirects of another origin.
    let (own, b) = (format!("{ORIGIN}/go"), format!("{B}/new"));
    h.net.respond("GET", &own, ScriptedResponse::redirect(302, &b));
    for (tao, want) in [("", "/go iframe 00s000000+ 0,0,0,0,-"), ("*", "/go iframe s+++++0+++ 303,3,3,0,-")] {
        h.net.respond("GET", &b, ScriptedResponse::html("new").header("Timing-Allow-Origin", tao));
        h.net.hold("GET", &own);
        h.net.hold("GET", &b);
        h.clock.advance(20.0);
        run(&mut h, "performance.clearResourceTimings(); g.src = ''; return 0");
        run(&mut h, "g.src = '/go'; return 0");
        for u in [&own, &b] {
            h.clock.advance(5.0);
            h.net.release("GET", u);
            settle(&mut h);
        }
        assert_eq!(run(&mut h, &format!("{SHOW} return all()")), want);
    }
}

fn sizes(h: &mut Harness) -> String {
    h.page.eval("const z = performance.getEntriesByType('resource')[0]; [z.decodedBodySize + 300, z.decodedBodySize, z.decodedBodySize].join()").unwrap()
}

#[test]
fn a_worker_has_its_own_entries() {
    let mut h = open("<p>", |h| {
        h.net.respond("GET", &format!("{ORIGIN}/w.js"), ScriptedResponse::new(200, "text/javascript", b"importScripts('/i.js'); new PerformanceObserver((l) => postMessage('seen ' + l.getEntries().map((e) => e.name))).observe({ type: 'resource' });
            fetch('/data').then((r) => r.text()).then(() => postMessage(performance.getEntriesByType('resource').map((e) => [e.name, e.initiatorType, e.decodedBodySize].join()).join(' ')))"));
        h.net.respond("GET", &format!("{ORIGIN}/i.js"), ScriptedResponse::new(200, "text/javascript", b"0;"));
        h.net.respond("GET", &format!("{ORIGIN}/data"), text("body"));
    });
    h.page.eval("globalThis.got = [], w = new Worker('/w.js'); w.onmessage = (e) => got.push(e.data); 0").unwrap();
    for _ in 0..9 {
        h.clock.advance(5.0);
        settle(&mut h);
    }
    let out = run(&mut h, "return got.sort().join('; ') + '; ' + performance.getEntriesByType('resource').map((e) => [e.name, e.initiatorType].join())");
    assert_eq!(out, "http://portal.test/i.js,other,2 http://portal.test/data,fetch,4; seen http://portal.test/data; http://portal.test/w.js,other");
}

#[test]
fn the_buffer_has_a_limit_and_an_event() {
    let mut h = plain();
    for i in 0..300 {
        h.net.respond("GET", &format!("{ORIGIN}/{i}"), text("x"));
    }
    let names = "performance.getEntriesByType('resource').map((e) => e.name.slice(-1)).join('')";
    // The numbers are the numbers of Chrome.
    let start = format!("performance.clearResourceTimings(); performance.setResourceTimingBufferSize(2); let n = 0, seen = 0; const o = new PerformanceObserver((l) => {{ seen += l.getEntries().length; }}); o.observe({{ type: 'resource' }});
        const go = async () => {{ for (let i = 0; i < 5; i++) {{ await (await fetch('/' + i)).text(); await new Promise((r) => setTimeout(r, 1)); }} o.disconnect(); return n + ' ' + seen + ' ' + {names}; }};");
    let full = "performance.onresourcetimingbufferfull = (e) => { n++; EXTRA event = [e.isTrusted, e.bubbles, e.cancelable, e.target === performance].join(); };";
    let wait = |h: &mut Harness, code: &str| {
        h.page.eval(&format!("globalThis.event = ''; globalThis.result = ''; (async () => {{ {start} {code} return await go(); }})().then((v) => {{ result = v; }}, (e) => {{ result = 'error ' + e; }}); 0")).unwrap();
        for _ in 0..40 {
            h.clock.advance(2.0);
            h.settle();
        }
        h.page.eval("result + ' ' + event").unwrap()
    };
    assert_eq!(wait(&mut h, &full.replace("EXTRA", "")), "3 5 01 true,false,false,true");
    assert_eq!(wait(&mut h, &full.replace("EXTRA", "if (n === 1) performance.setResourceTimingBufferSize(9);")), "1 5 01234 true,false,false,true");
    assert_eq!(h.page.eval(&format!("performance.setResourceTimingBufferSize(0); {names}")).unwrap(), "01234");
    assert_eq!(h.page.eval("let r; try { performance.setResourceTimingBufferSize(); } catch (e) { r = e.name; } r + performance.setResourceTimingBufferSize.length").unwrap(), "TypeError1");
}

#[test]
fn a_document_that_never_reads_its_entries_keeps_250() {
    let mut h = plain();
    for i in 0..300 {
        h.net.respond("GET", &format!("{ORIGIN}/{i}"), text("x"));
    }
    h.page.eval("globalThis.full = 0; performance.addEventListener('resourcetimingbufferfull', () => { full++; }); for (let i = 0; i < 300; i++) fetch('/' + i).then((r) => r.text()); 0").unwrap();
    for _ in 0..40 {
        h.settle();
    }
    assert_eq!(h.page.eval("performance.getEntriesByType('resource').length + ' ' + (full > 0)").unwrap(), "250 true");
}

#[test]
fn an_observer_gets_the_new_entries_and_the_buffer() {
    let mut h = plain();
    h.net.respond("GET", &format!("{ORIGIN}/a"), text("x"));
    h.net.respond("GET", &format!("{ORIGIN}/b"), text("x"));
    let out = run(&mut h, "await (await fetch('/a')).text();
        const got = [[], []]; const make = (i) => new PerformanceObserver((l) => got[i].push(...l.getEntriesByType('resource').map((e) => e.name.slice(-1))));
        make(0).observe({ entryTypes: ['resource'] }); make(1).observe({ type: 'resource', buffered: true });
        await (await fetch('/b')).text(); for (let i = 0; i < 4; i++) await new Promise((r) => setTimeout(r));
        return got.map((g) => g.join('')).join() + ' ' + PerformanceObserver.supportedEntryTypes");
    assert_eq!(out, "b,ab event,first-input,largest-contentful-paint,layout-shift,mark,measure,navigation,paint,resource");
}

#[test]
fn a_script_cannot_change_or_make_an_entry() {
    let mut h = plain();
    h.net.respond("GET", &format!("{B}/a"), text("body"));
    let out = run(&mut h, "await fetch('http://b.test/a', { mode: 'no-cors' }).then((r) => r.text()); await 0;
        const e = performance.getEntriesByType('resource')[0], get = (k, o) => { try { return Object.getOwnPropertyDescriptor(PerformanceResourceTiming.prototype, k).get.call(o); } catch (x) { return x.name; } };
        const made = []; for (const f of [() => new PerformanceResourceTiming(), () => new Performance(), () => Reflect.construct(PerformanceResourceTiming, [{}, {}, () => []])]) { try { f(); made.push('made'); } catch (x) { made.push(x.name); } }
        Object.defineProperty(e, 'name', { value: 'forged' }); Object.defineProperty(e, 'entryType', { value: 'mark' });
        const names = performance.getEntriesByName('http://b.test/a', 'resource').length + performance.getEntriesByName('forged').length;
        return [get('transferSize', e), get('transferSize', {}), get('transferSize', performance.mark('m')), made, names, e.toJSON().responseStatus, e.toJSON().name, String(performance), performance instanceof EventTarget].join()");
    assert_eq!(out, "0,TypeError,TypeError,TypeError,TypeError,TypeError,1,0,http://b.test/a,[object Performance],true");
    let keys = h.page.eval("Object.keys(performance.getEntriesByType('resource')[0].toJSON()).join()").unwrap();
    assert_eq!(keys, "name,entryType,startTime,duration,initiatorType,nextHopProtocol,deliveryType,renderBlockingStatus,contentType,workerStart,redirectStart,redirectEnd,fetchStart,domainLookupStart,domainLookupEnd,connectStart,secureConnectionStart,connectEnd,requestStart,responseStart,responseEnd,transferSize,encodedBodySize,decodedBodySize,responseStatus");
}

/// Fetches with long URLs that fail at once must not hold memory that no limit counts.
#[test]
fn the_names_of_the_entries_count_in_the_heap() {
    let mut h = plain();
    h.page.set_heap_limit(64 << 20);
    let _ = h.page.eval("const long = 'http://b.test:25/' + 'a'.repeat(1 << 20); for (let i = 0; i < 400; i++) fetch(long + i).catch(() => 0); 0");
    settle(&mut h);
    let events = h.page.take_events();
    assert!(events.iter().any(|e| matches!(e, gloria::navigate::PageEvent::OutOfMemory { .. })), "{events:?}");
}
