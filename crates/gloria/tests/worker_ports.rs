//! A `MessagePort` that goes to a worker, or comes from one. The two ports of the channel are then in two heaps,
//! and the page carries their messages.

mod common;
mod workers;

use workers::{errors, eval, json, page, run};

/// A worker that keeps the ports of its messages in `ports`, and that answers on each port with the name of the
/// message and the data.
const KEEP: &str = "self.ports = []; onmessage = (e) => { for (const p of e.ports) { ports.push(p); p.onmessage = (m) => p.postMessage([e.data, m.data]); } if (e.data === 'count') postMessage(ports.length); };";

#[test]
fn a_port_goes_to_a_worker_and_the_two_ports_talk() {
    let mut h = page(&[("/w.js", "onmessage = (e) => { const port = e.ports[0]; postMessage([e.ports.length, e.data.port === port, port instanceof MessagePort, Object.isFrozen(e.ports)]); port.onmessage = (m) => port.postMessage({ twice: m.data * 2 }); };")]);
    eval(
        &mut h,
        "globalThis.out = []; globalThis.w = new Worker('/w.js'); w.onmessage = (e) => out.push(e.data);
         globalThis.c = new MessageChannel(); c.port1.onmessage = (e) => out.push(e.data);
         // A message that the page sends before the port goes away waits at the port and goes with it.
         c.port1.postMessage(1);
         w.postMessage({ port: c.port2 }, [c.port2]);
         c.port1.postMessage(2); 0",
    );
    assert_eq!(json(&mut h, "out"), r#"[[1,true,true,true],{"twice":2},{"twice":4}]"#);
    eval(&mut h, "out.length = 0; for (let i = 0; i < 20; i++) c.port1.postMessage(i); 0");
    assert_eq!(json(&mut h, "out.map((x) => x.twice).join()"), r#""0,2,4,6,8,10,12,14,16,18,20,22,24,26,28,30,32,34,36,38""#);
    assert_eq!(h.page.worker_stats().port_ends, 2);
    // The port that went away does nothing in the page. A port goes only in the transfer list.
    assert_eq!(
        eval(&mut h, "JSON.stringify([() => c.port2.postMessage(1), () => w.postMessage(0, [c.port2]), () => w.postMessage({ p: c.port1 }), () => c.port1.postMessage(0, [c.port1])].map((f) => { try { f(); return 'ok'; } catch (e) { return e.name; } }))"),
        r#"["ok","DataCloneError","DataCloneError","DataCloneError"]"#
    );
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn a_port_comes_from_a_worker() {
    let mut h = page(&[("/w.js", "const c = new MessageChannel(); c.port1.onmessage = (e) => c.port1.postMessage(['worker got', e.data]); postMessage('port', [c.port2]); c.port1.postMessage('first');")]);
    eval(&mut h, "globalThis.out = []; globalThis.w = new Worker('/w.js'); w.onmessage = (e) => { globalThis.port = e.ports[0]; out.push([e.data, e.ports.length]); port.onmessage = (m) => out.push(m.data); }; 0");
    assert_eq!(json(&mut h, "out"), r#"[["port",1],"first"]"#);
    eval(&mut h, "port.postMessage('hello'); 0");
    assert_eq!(json(&mut h, "out[2]"), r#"["worker got","hello"]"#);
}

#[test]
fn a_port_carries_buffers_and_ports() {
    let mut h = page(&[(
        "/w.js",
        "onmessage = (e) => { const port = e.ports[0]; port.onmessage = (m) => {
           if (m.ports.length) { m.ports[0].postMessage('through the inner port'); return; }
           const b = m.data; new Uint8Array(b)[0] = 9; port.postMessage(b, [b]); }; };",
    )]);
    eval(
        &mut h,
        "globalThis.out = []; globalThis.w = new Worker('/w.js'); globalThis.c = new MessageChannel(); c.port1.onmessage = (e) => out.push([...new Uint8Array(e.data)]);
         w.postMessage(0, [c.port2]);
         globalThis.b = new Uint8Array([1, 2, 3]).buffer; c.port1.postMessage(b, [b]); globalThis.detached = b.detached; 0",
    );
    assert_eq!(json(&mut h, "[out, detached]"), "[[[9,2,3]],true]");
    // A port goes through a port.
    eval(&mut h, "globalThis.inner = new MessageChannel(); inner.port1.onmessage = (e) => out.push(e.data); c.port1.postMessage('take this', [inner.port2]); 0");
    assert_eq!(json(&mut h, "out[1]"), r#""through the inner port""#);
    assert_eq!(h.page.worker_stats().port_ends, 4);
}

#[test]
fn two_workers_talk_through_a_channel_of_the_page() {
    let mut h = page(&[
        ("/a.js", "onmessage = (e) => { const p = e.ports[0]; p.onmessage = (m) => { if (m.data < 5) p.postMessage(m.data + 1); else postMessage('a ends at ' + m.data); }; p.postMessage(0); };"),
        ("/b.js", "onmessage = (e) => { const p = e.ports[0]; p.onmessage = (m) => p.postMessage(m.data + 1); };"),
    ]);
    eval(
        &mut h,
        "globalThis.out = []; globalThis.a = new Worker('/a.js'); globalThis.b = new Worker('/b.js'); a.onmessage = (e) => out.push(e.data);
         const c = new MessageChannel(); b.postMessage(0, [c.port2]); a.postMessage(0, [c.port1]); 0",
    );
    for _ in 0..4 {
        run(&mut h);
    }
    assert_eq!(json(&mut h, "out"), r#"["a ends at 5"]"#);
    // The page has no port of the channel, and the two workers have the two ends of one pipe.
    assert_eq!(h.page.worker_stats().port_ends, 2);
}

#[test]
fn a_port_goes_to_a_worker_and_back() {
    let mut h = page(&[("/w.js", "onmessage = (e) => postMessage(e.data, [...e.ports]);")]);
    eval(
        &mut h,
        "globalThis.out = []; globalThis.w = new Worker('/w.js'); globalThis.c = new MessageChannel(); c.port1.onmessage = (e) => out.push('port1 got ' + e.data);
         c.port1.postMessage('before');
         w.onmessage = (e) => { globalThis.back = e.ports[0]; back.onmessage = (m) => { out.push('back got ' + m.data); back.postMessage('answer'); }; };
         w.postMessage('round', [c.port2]); 0",
    );
    eval(&mut h, "c.port1.postMessage('after'); 0");
    run(&mut h);
    // The message that waited at the port went to the worker with the port, and it came back with it.
    assert_eq!(json(&mut h, "out"), r#"["back got before","port1 got answer","back got after","port1 got answer"]"#);
}

#[test]
fn a_closed_port_and_a_worker_that_ended_free_the_pipe() {
    let mut h = page(&[("/keep.js", KEEP)]);
    eval(
        &mut h,
        "globalThis.out = []; globalThis.w = new Worker('/keep.js'); w.onmessage = (e) => out.push(e.data);
         globalThis.c1 = new MessageChannel(); globalThis.c2 = new MessageChannel(); globalThis.c3 = new MessageChannel();
         for (const c of [c1, c2, c3]) c.port1.onmessage = (e) => out.push(e.data);
         w.postMessage('one', [c1.port2]); w.postMessage('two', [c2.port2, c3.port2]); c1.port1.postMessage(1); c2.port1.postMessage(2); c3.port1.postMessage(3); 0",
    );
    run(&mut h);
    assert_eq!(json(&mut h, "out.sort()"), r#"[["one",1],["two",2],["two",3]]"#);
    assert_eq!(h.page.worker_stats().port_ends, 6);
    // `close()` at one end: the page drops the messages for it, and the pipe goes away when the two ends closed.
    eval(&mut h, "out.length = 0; c1.port1.close(); c1.port1.postMessage('lost'); c2.port1.postMessage(4); 0");
    run(&mut h);
    assert_eq!(json(&mut h, "out"), r#"[["two",4]]"#);
    assert_eq!(h.page.worker_stats().port_ends, 4);
    // A worker that ended closes its ends. The ports of the page do nothing after that, and the pipes go away.
    eval(&mut h, "out.length = 0; w.terminate(); c2.port1.postMessage(5); 0");
    eval(&mut h, "c2.port1.postMessage(6); c3.port1.close(); 0");
    assert_eq!(json(&mut h, "out"), "[]");
    assert_eq!(h.page.worker_stats().port_ends, 0);
    // A message with a port for a worker that ended: the page closes the port.
    eval(&mut h, "const c = new MessageChannel(); w.postMessage(0, [c.port2]); c.port1.postMessage(1); 0");
    assert_eq!(h.page.worker_stats().port_ends, 0);
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn a_worker_with_a_port_is_not_freed_and_a_navigation_frees_the_pipes() {
    let mut h = page(&[("/keep.js", KEEP)]);
    h.net.respond("GET", "http://portal.test/next", gloria::host::ScriptedResponse::html("<!doctype html><body>next"));
    // No script has the `Worker` object. The worker can get a message through the port, and it can answer.
    eval(&mut h, "globalThis.out = []; globalThis.c = new MessageChannel(); c.port1.onmessage = (e) => out.push(e.data); new Worker('/keep.js').postMessage('kept', [c.port2]); 0");
    for _ in 0..2 {
        h.page.gc();
        run(&mut h);
    }
    assert_eq!(h.page.worker_stats().live, 1);
    eval(&mut h, "c.port1.postMessage('ping'); 0");
    run(&mut h);
    assert_eq!(json(&mut h, "out"), r#"[["kept","ping"]]"#);
    h.page.navigate("http://portal.test/next");
    run(&mut h);
    let stats = h.page.worker_stats();
    assert_eq!((stats.live, stats.port_ends), (0, 0));
}

#[test]
fn the_page_has_a_limit_for_the_ports_between_heaps() {
    let mut h = page(&[("/keep.js", KEEP)]);
    let facts = eval(
        &mut h,
        "globalThis.out = []; globalThis.w = new Worker('/keep.js'); w.onmessage = (e) => out.push(e.data);
         let sent = 0, name = '';
         try { for (;;) { const c = new MessageChannel(); w.postMessage(0, [c.port2]); sent++; } } catch (e) { name = e.name; }
         JSON.stringify([sent, name])",
    );
    assert_eq!(facts, r#"[512,"DataCloneError"]"#);
    eval(&mut h, "w.postMessage('count'); 0");
    assert_eq!(json(&mut h, "out"), "[512]");
    eval(&mut h, "w.terminate(); 0");
    assert_eq!(h.page.worker_stats().port_ends, 0);
}
