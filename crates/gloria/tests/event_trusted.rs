//! `Event.isTrusted`: true for an event of the user agent, also when the bindings dispatch it. False for an event
//! that a script dispatches and for the event of `element.click()` (DOM Standard, "fire an event"; HTML Standard,
//! "fire a synthetic pointer event").

mod common;
use common::harness;

/// Waits for the events and gives the records in the order of the alphabet.
fn run(page: &str, script: &str) -> String {
    let mut h = harness(page);
    h.page.eval(&format!("window.seen = new Set(); window.rec = (e) => {{ seen.add(e.type + ':' + e.isTrusted); }};\n{script}\n0")).unwrap();
    for _ in 0..20 {
        h.settle();
        h.clock.advance(20.0);
    }
    h.page.eval("[...seen].sort().join(' ')").unwrap()
}

#[test]
fn an_event_that_the_bindings_dispatch_is_trusted() {
    let out = run(
        "<!doctype html><body><form id=f><input id=i required></form><details id=d><summary>s</summary>x</details><dialog id=g>g</dialog></body>",
        "for (const t of ['message', 'popstate', 'hashchange', 'unhandledrejection']) addEventListener(t, (e) => { rec(e); e.preventDefault(); });
         window.postMessage('a', '*');
         const { port1, port2 } = new MessageChannel(); port1.onmessage = (e) => seen.add('port:' + e.isTrusted); port2.postMessage(1);
         const c = new AbortController(); c.signal.onabort = rec; c.abort();
         f.onreset = rec; f.reset();
         i.oninvalid = rec; i.checkValidity();
         d.ontoggle = rec; d.open = true;
         g.onclose = rec; g.show(); g.close();
         Promise.reject(new Error('x'));
         location.hash = 'h';",
    );
    assert_eq!(out, "abort:true close:true hashchange:true invalid:true message:true popstate:true port:true reset:true toggle:true unhandledrejection:true");
}

#[test]
fn an_event_of_a_script_is_not_trusted() {
    let out = run(
        "<!doctype html><body><button id=b>b</button></body>",
        "b.onclick = rec; b.onfoo = rec; b.addEventListener('foo', rec); b.click(); b.dispatchEvent(new Event('foo'));
         // An event of the user agent is not trusted after a script dispatches it again.
         const c = new AbortController(); let kept; c.signal.onabort = (e) => { kept = e; }; c.abort();
         const first = kept.isTrusted; b.addEventListener('abort', rec); b.dispatchEvent(kept); seen.add('first:' + first);",
    );
    assert_eq!(out, "abort:false click:false first:true foo:false");
}

#[test]
fn a_navigation_to_a_fragment_gives_popstate_before_hashchange() {
    let mut h = harness("<!doctype html><body><a id=a href='#x'>a</a></body>");
    h.page
        .eval(
            "window.log = []; addEventListener('popstate', (e) => log.push('pop ' + e.state + ' ' + history.state + ' ' + location.hash));
             addEventListener('hashchange', () => log.push('hash ' + location.hash));
             history.replaceState('s', ''); location.hash = 'h'; 0",
        )
        .unwrap();
    h.settle();
    assert_eq!(h.page.eval("log.splice(0).join(', ') + ' ' + history.length").unwrap(), "pop null null #h, hash #h 2");
    // The same fragment again: `location.hash` does nothing, and a link replaces the entry.
    h.page.eval("history.replaceState('s', ''); location.hash = 'h'; 0").unwrap();
    h.settle();
    assert_eq!(h.page.eval("log.splice(0).join(', ') + ' ' + history.state").unwrap(), " s");
    // The last of two changes in one task wins.
    h.page.eval("location.hash = 'q'; location.hash = 'h'; 0").unwrap();
    h.settle();
    assert_eq!(h.page.eval("log.length = 0; location.hash").unwrap(), "#h");
    h.page.eval("history.replaceState('s', ''); log.length = 0; a.href = '#h'; a.click(); 0").unwrap();
    h.settle();
    assert_eq!(h.page.eval("log.splice(0).join(', ') + ' ' + history.state + ' ' + history.length").unwrap(), "pop null null #h null 4");
    h.page.eval("history.back(); 0").unwrap();
    h.settle();
    assert_eq!(h.page.eval("log.splice(0).join(', ')").unwrap(), "pop null null #q, hash #q");
}
