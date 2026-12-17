//! `ReportingObserver`: which document gets a report, the limits, and the attacks. The page `reporting.html` of
//! `crates/gloria-ref/tests/chrome` compares the interfaces and the calls with Chrome.

mod common;
mod policies;

use policies::*;
use std::time::Instant;

/// `watch(options)`: an observer that puts the main facts of each report into the list `got`.
const WATCH: &str = "globalThis.got = []; globalThis.watch = (options) => { const o = new ReportingObserver((l) => { for (const { body: b } of l) got.push([b.effectiveDirective, b.blockedURL, b.disposition].join(' ')); }, options); o.observe(); return o; };";

fn strict(policy: &str, body: &str, files: &[(&str, gloria::host::ScriptedResponse)]) -> Harness {
    let mut h = page(policy, body, files);
    eval(&mut h, &format!("{WATCH} return 0"));
    h
}

#[test]
fn an_observer_gets_the_violations_of_its_document() {
    let mut h = strict("img-src 'none'; connect-src 'self'", "", &[]);
    eval(&mut h, "watch(); new Image().src = 'https://b.test/x?secret#part'; fetch('https://u:p@c.test/').catch(() => {}); fetch('https://c.test/y#part').catch(() => {}); return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return got"), r#"["img-src https://b.test/x?secret enforce","connect-src https://c.test/y enforce"]"#);
    // The record and the event have the same facts.
    let code = "addEventListener('securitypolicyviolation', (e) => got.push([e.blockedURI, e.lineNumber, e.columnNumber, e.sourceFile, e.statusCode, e.originalPolicy, e.documentURI])); got.length = 0;
        new ReportingObserver(([{ body: b, url }]) => got.push([b.blockedURL, b.lineNumber ?? 0, b.columnNumber ?? 0, b.sourceFile ?? '', b.statusCode, b.originalPolicy, url])).observe(); fetch('https://d.test/').catch(() => {}); return 0";
    eval(&mut h, code);
    settle(&mut h);
    assert_eq!(eval(&mut h, "const lists = got.filter(Array.isArray); return [lists.length, JSON.stringify(lists[0]) === JSON.stringify(lists[1]), lists[0][6]]"), r#"[2,true,"http://a.test/"]"#);

    let mut h = open(&format!("{A}/"), doc("").header("Content-Security-Policy-Report-Only", "img-src 'none'"), &[]);
    eval(&mut h, &format!("{WATCH} watch(); new Image().src = '/x'; return 0"));
    settle(&mut h);
    assert_eq!(eval(&mut h, "return got"), r#"["img-src http://a.test/x report"]"#);
}

#[test]
fn a_frame_of_another_origin_gives_no_report_to_the_page() {
    let frame = doc(&format!("<script>{WATCH} watch({{ buffered: true }}); new Image().src = '/in-frame?secret'; setTimeout(() => parent.postMessage(got, '*'), 50);</script>")).header("Content-Security-Policy", "img-src 'none'");
    let mut h = strict("img-src 'none'; frame-src https://b.test", "<script>globalThis.sent = []; onmessage = (e) => sent.push(...e.data);</script>", &[("https://b.test/f", frame)]);
    eval(&mut h, "watch({ buffered: true }); new Image().src = '/in-page'; document.body.append(Object.assign(document.createElement('iframe'), { src: 'https://b.test/f' })); return 0");
    settle(&mut h);
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [got, sent]"), r#"[["img-src http://a.test/in-page enforce"],["img-src https://b.test/in-frame?secret enforce"]]"#);
    // The frame navigates itself to an origin that the page refuses: the page learns only the origin.
    eval(&mut h, "got.length = 0; return 0");
    h.page.eval_in_frame(0, "location.href = 'https://c.test/path?secret'; 0").unwrap();
    settle(&mut h);
    let got = eval(&mut h, "return got");
    assert!(got.contains("frame-src https://c.test") && !got.contains("secret") && !got.contains("path"), "{got}");
}

#[test]
fn a_worker_has_the_observer_and_its_own_reports() {
    let code = "const o = new ReportingObserver((l, self) => { postMessage(l.map((r) => [r.type, r.url, r.body.effectiveDirective, r.body.sample, self === o])); }, { buffered: true }); try { (0, eval)('1'); } catch (e) { postMessage(e.name); } o.observe();
        postMessage([typeof ReportBody, typeof CSPViolationReportBody, typeof ReportingObserver]);";
    let files = [(&*format!("{A}/w.js"), js(code).header("Content-Security-Policy", "script-src 'self' 'report-sample'"))];
    let mut h = strict("", "", &files);
    eval(&mut h, "watch(); globalThis.messages = []; globalThis.w = new Worker('/w.js'); w.onmessage = (e) => messages.push(e.data); return 0");
    settle(&mut h);
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [messages, got]"), r#"[["EvalError",["function","undefined","function"],[["csp-violation","http://a.test/w.js","script-src","1",true]]],[]]"#);
}

#[test]
fn the_buffer_has_a_limit_and_a_callback_that_violates_again_does_not_stop_the_page() {
    let mut h = strict("script-src 'unsafe-inline'", "", &[]);
    for _ in 0..4 {
        eval(&mut h, "for (let i = 0; i < 90; i++) try { (0, eval)('1'); } catch {} return 0");
        settle(&mut h);
    }
    assert_eq!(eval(&mut h, "const o = new ReportingObserver(() => {}, { buffered: true }); o.observe(); return o.takeRecords().length"), "100");
    let started = Instant::now();
    eval(&mut h, "globalThis.n = 0; new ReportingObserver(() => { n++; try { (0, eval)('1'); } catch {} }).observe(); try { (0, eval)('1'); } catch {} return 0");
    settle(&mut h);
    assert!(h.page.eval("n").unwrap().parse::<u32>().unwrap() > 1);
    assert!(started.elapsed() < common::limit(5), "{:?}", started.elapsed());
}

#[test]
fn a_script_cannot_change_a_report_for_another_observer() {
    let mut h = strict("script-src 'unsafe-inline'", "", &[]);
    let code = r#"
      globalThis.log = [];
      const boom = () => { log.push('called'); return []; };
      const first = new ReportingObserver((l) => {
        const r = l[0], j = r.toJSON(); j.type = j.body.sample = 'x'; j.body.effectiveDirective = 'x'; r.own = 1; l.length = 0; l[0] = 1;
        try { CSPViolationReportBody.prototype.toJSON.call(r); } catch (e) { log.push(e.name); }
      }, { types: { *[Symbol.iterator]() { yield 'csp-violation'; yield { toString: () => 'x' }; } } });
      const second = new ReportingObserver((l) => { const r = l[0]; log.push(l.length, r.type, r.body.effectiveDirective, r.toJSON().body.effectiveDirective); });
      first.takeRecords = second.takeRecords = boom; first.observe(); second.observe();
      ReportingObserver.prototype.takeRecords = boom; Array.prototype.push = Array.prototype.shift = Array.prototype.filter = boom; Array.prototype[Symbol.iterator] = boom; Reflect.apply = boom; globalThis.ReportBody = null;
      log.push = function (...a) { for (let i = 0; i < a.length; i++) this[this.length] = a[i]; };
      try { (0, eval)('1'); } catch {} return 0"#;
    h.page.eval(&format!("(() => {{ {code} }})()")).unwrap();
    settle(&mut h);
    assert_eq!(h.page.eval("JSON.stringify(log)").unwrap(), r#"["TypeError",1,"csp-violation","script-src","script-src"]"#);
}

#[test]
fn a_document_that_went_away_gets_no_callback() {
    let frame = doc("<script>globalThis.o = new ReportingObserver((l) => parent.got.push('frame ' + l.length)); o.observe();</script>").header("Content-Security-Policy", "script-src 'unsafe-inline'");
    let mut h = strict("", "<iframe src='/f'></iframe>", &[(&format!("{A}/f"), frame)]);
    settle(&mut h);
    eval(&mut h, "const f = document.querySelector('iframe'); try { f.contentWindow.eval('1'); } catch (e) { got.push(e.name); } f.remove(); return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return got"), r#"["EvalError"]"#);
}
