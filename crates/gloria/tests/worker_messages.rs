//! Messages between a document and a dedicated worker: the echo, the order, the queue before the script of the
//! worker ran, the structured clone of each type, and the transfer of an ArrayBuffer.

mod common;
mod workers;

use workers::{errors, eval, json, page, run};

const ECHO: &str = "onmessage = (e) => postMessage(e.data);";

#[test]
fn a_worker_answers_a_message() {
    let mut h = page(&[("/echo.js", "onmessage = (e) => postMessage({ got: e.data, type: typeof e.data });")]);
    eval(&mut h, "globalThis.out = []; globalThis.w = new Worker('/echo.js'); w.onmessage = (e) => out.push(e.data); w.postMessage('hello'); 0");
    assert_eq!(json(&mut h, "out"), r#"[{"got":"hello","type":"string"}]"#);
    assert_eq!(errors(&mut h), Vec::<String>::new());
    // The request for the script is a request of the document: it has the `Referer` header.
    let requests = h.net.take_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].url, "http://portal.test/echo.js");
    assert!(requests[0].headers.iter().any(|(n, v)| n == "Referer" && v == "http://portal.test/"));
}

#[test]
fn the_event_of_a_message_has_the_standard_shape() {
    let mut h = page(&[("/w.js", "addEventListener('message', (e) => postMessage([e instanceof MessageEvent, e.type, e.origin, e.source, e.ports.length, e.target === self, e.lastEventId]));")]);
    eval(
        &mut h,
        "globalThis.out = []; globalThis.w = new Worker('/w.js');
         w.addEventListener('message', (e) => out.push(e.data, [e instanceof MessageEvent, e.type, e.origin, e.source, e.ports.length, e.target === w, e.bubbles, e.cancelable]));
         w.postMessage(1); 0",
    );
    assert_eq!(json(&mut h, "out"), r#"[[true,"message","",null,0,true,""],[true,"message","",null,0,true,false,false]]"#);
}

#[test]
fn the_messages_keep_their_order_in_the_two_directions() {
    let mut h = page(&[("/echo.js", ECHO)]);
    eval(&mut h, "globalThis.out = []; globalThis.w = new Worker('/echo.js'); w.onmessage = (e) => out.push(e.data); for (let i = 0; i < 100; i++) w.postMessage(i); 0");
    let expected: Vec<String> = (0..100).map(|i| i.to_string()).collect();
    assert_eq!(json(&mut h, "out"), format!("[{}]", expected.join(",")));
    // A message of a later task comes after the messages of an earlier task.
    eval(&mut h, "out.length = 0; w.postMessage('a'); setTimeout(() => w.postMessage('c'), 0); w.postMessage('b'); 0");
    assert_eq!(json(&mut h, "out"), r#"["a","b","c"]"#);
}

#[test]
fn a_message_before_the_script_of_the_worker_ran_waits() {
    let mut h = page(&[("/late.js", "postMessage('start'); onmessage = (e) => postMessage(e.data * 10);")]);
    // The script does not come yet: the network keeps the request open.
    h.net.hold("GET", "http://portal.test/late.js");
    h.page.eval("globalThis.out = []; globalThis.w = new Worker('/late.js'); w.onmessage = (e) => out.push(e.data); w.postMessage(1); w.postMessage(2); 0").unwrap();
    for _ in 0..5 {
        h.page.pump();
    }
    assert_eq!(json(&mut h, "out"), "[]");
    assert_eq!(h.page.worker_stats().engines, 0, "the page makes the engine when it has the script");
    h.page.eval("w.postMessage(3); 0").unwrap();
    h.net.release("GET", "http://portal.test/late.js");
    run(&mut h);
    assert_eq!(json(&mut h, "out"), r#"["start",10,20,30]"#);
}

#[test]
fn each_cloneable_type_goes_to_the_worker_and_back() {
    let mut h = page(&[("/echo.js", ECHO)]);
    eval(
        &mut h,
        "globalThis.out = null; globalThis.w = new Worker('/echo.js');
         const shared = { n: 1 };
         const cycle = { name: 'cycle' }; cycle.self = cycle;
         const sparse = [1, , 3]; sparse.extra = 'x';
         globalThis.sent = {
           primitives: [undefined, null, true, false, 0, -0, 1.5, NaN, Infinity, -Infinity, 'text', '\\ud800 lone', 10n ** 30n],
           boxed: [new Boolean(false), new Number(7), new String('s'), Object(5n)],
           date: new Date(86400000), badDate: new Date(NaN),
           regexp: /a+b/giu,
           map: new Map([[1, 'one'], [shared, new Set([shared, 'x'])]]),
           set: new Set([1, 'two', shared]),
           shared1: shared, shared2: shared,
           cycle, sparse,
           errors: [new RangeError('range'), new Error('plain', { cause: 'why' }), new DOMException('dom', 'AbortError')],
           buffer: new Uint8Array([1, 2, 3, 250]).buffer,
           views: [new Uint8Array([9, 8, 7]), new Int16Array([-2, 300]), new Float64Array([0.5, -1e300]), new BigInt64Array([-5n]), new DataView(new Uint8Array([1, 2, 3, 4]).buffer, 1, 2)],
           nested: { a: [{ b: { c: [1, 2, { d: 'deep' }] } }] },
         };
         w.onmessage = (e) => { out = e.data; };
         w.postMessage(sent); 0",
    );
    let facts = json(
        &mut h,
        "(() => { const o = out; const d = (v) => typeof v === 'bigint' ? v + 'n' : Object.is(v, -0) ? '-0' : String(v);
           return {
             same: o !== sent,
             primitives: o.primitives.map(d),
             boxed: o.boxed.map((b) => [Object.prototype.toString.call(b), d(b.valueOf())]),
             date: [o.date instanceof Date, o.date.getTime(), d(o.badDate.getTime())],
             regexp: [o.regexp instanceof RegExp, o.regexp.source, o.regexp.flags],
             map: [o.map instanceof Map, o.map.get(1), [...o.map.keys()][1] === o.shared1, [...o.map.values()][1].has(o.shared1)],
             set: [o.set instanceof Set, o.set.size, o.set.has(o.shared1)],
             shared: o.shared1 === o.shared2,
             cycle: o.cycle.self === o.cycle,
             sparse: [o.sparse.length, 1 in o.sparse, o.sparse[2], o.sparse.extra],
             errors: o.errors.map((e) => [e.constructor.name, e.name, e.message, e instanceof Error, 'cause' in e ? e.cause : null]),
             buffer: [o.buffer instanceof ArrayBuffer, [...new Uint8Array(o.buffer)], sent.buffer.byteLength],
             views: o.views.map((v) => [v.constructor.name, v instanceof DataView ? [v.byteOffset, v.byteLength, v.getUint8(0)] : [...v].map(d)]),
             nested: o.nested.a[0].b.c[2].d,
           }; })()",
    );
    assert_eq!(
        facts,
        concat!(
            r#"{"same":true,"#,
            r#""primitives":["undefined","null","true","false","0","-0","1.5","NaN","Infinity","-Infinity","text","\ud800 lone","1000000000000000000000000000000n"],"#,
            r#""boxed":[["[object Boolean]","false"],["[object Number]","7"],["[object String]","s"],["[object BigInt]","5n"]],"#,
            r#""date":[true,86400000,"NaN"],"#,
            r#""regexp":[true,"a+b","giu"],"#,
            r#""map":[true,"one",true,true],"#,
            r#""set":[true,3,true],"#,
            r#""shared":true,"cycle":true,"#,
            r#""sparse":[3,false,3,"x"],"#,
            r#""errors":[["RangeError","RangeError","range",true,null],["Error","Error","plain",true,"why"],["DOMException","AbortError","dom",true,null]],"#,
            r#""buffer":[true,[1,2,3,250],4],"#,
            r#""views":[["Uint8Array",["9","8","7"]],["Int16Array",["-2","300"]],["Float64Array",["0.5","-1e+300"]],["BigInt64Array",["-5n"]],["DataView",[1,2,2]]],"#,
            r#""nested":"deep"}"#
        )
    );
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn a_value_that_cannot_be_cloned_throws_in_the_sender() {
    let mut h = page(&[("/w.js", "onmessage = (e) => { try { postMessage(e.data === 'f' ? () => 1 : Symbol('s')); } catch (x) { postMessage([x.name, x instanceof DOMException]); } };")]);
    eval(&mut h, "globalThis.out = []; globalThis.w = new Worker('/w.js'); w.onmessage = (e) => out.push(e.data); 0");
    let thrown = eval(
        &mut h,
        "JSON.stringify([() => 1, Symbol('s'), document.body, window, new WeakMap(), { deep: [function f() {}] }, new (class A {})() && Promise.resolve()].map((v) => { try { w.postMessage(v); return 'sent'; } catch (e) { return e.name; } }))",
    );
    assert_eq!(thrown, r#"["DataCloneError","DataCloneError","DataCloneError","DataCloneError","DataCloneError","DataCloneError","DataCloneError"]"#);
    // No message went to the worker.
    eval(&mut h, "w.postMessage('f'); w.postMessage('s'); 0");
    assert_eq!(json(&mut h, "out"), r#"[["DataCloneError",true],["DataCloneError",true]]"#);
}

#[test]
fn a_transfer_moves_the_bytes_and_detaches_the_source() {
    let mut h = page(&[(
        "/w.js",
        "onmessage = (e) => { const b = e.data.buffer; const view = new Uint8Array(b); view[0] = 99; postMessage({ back: b, sum: view.reduce((a, x) => a + x, 0) }, [b]); postMessage([b.byteLength, b.detached]); };",
    )]);
    eval(
        &mut h,
        "globalThis.out = []; globalThis.w = new Worker('/w.js'); w.onmessage = (e) => out.push(e.data);
         globalThis.b = new Uint8Array([1, 2, 3, 4]).buffer; globalThis.kept = new Uint8Array([5, 6]).buffer;
         w.postMessage({ buffer: b, kept }, [b]);
         globalThis.after = [b.byteLength, b.detached, kept.byteLength, kept.detached]; 0",
    );
    assert_eq!(json(&mut h, "after"), "[0,true,2,false]");
    assert_eq!(json(&mut h, "[out[0].sum, [...new Uint8Array(out[0].back)], out[1]]"), "[108,[99,2,3,4],[0,true]]");
    // The options object with `transfer`, a view of a buffer in the list, and the errors of a bad list.
    let facts = eval(
        &mut h,
        "(() => { const a = new ArrayBuffer(8); const v = new Uint8Array(a, 2, 4); w.postMessage(v, { transfer: [a] });
           const tries = [[1, [1]], [a, [a]], [new ArrayBuffer(1), 5], [0, [new ArrayBuffer(1), null]]].map(([m, t]) => { try { w.postMessage(m, t); return 'sent'; } catch (e) { return e.name; } });
           const twice = new ArrayBuffer(2); let same; try { w.postMessage(0, [twice, twice]); same = 'sent'; } catch (e) { same = e.name + ':' + twice.detached; }
           return JSON.stringify([a.detached, v.length, tries, same]); })()",
    );
    assert_eq!(facts, r#"[true,0,["DataCloneError","DataCloneError","TypeError","DataCloneError"],"DataCloneError:false"]"#);
}

#[test]
fn a_message_port_does_not_go_to_a_worker() {
    let mut h = page(&[("/w.js", "onmessage = (e) => { const c = new MessageChannel(); try { postMessage('p', [c.port1]); } catch (x) { postMessage(x.name); } c.port2.onmessage = (m) => postMessage('local ' + m.data); c.port1.postMessage(e.data); };")]);
    let thrown = eval(
        &mut h,
        "globalThis.out = []; globalThis.w = new Worker('/w.js'); w.onmessage = (e) => out.push(e.data);
         const c = new MessageChannel(); let r = []; 
         try { w.postMessage('x', [c.port1]); r.push('sent'); } catch (e) { r.push(e.name); }
         try { w.postMessage({ port: c.port2 }); r.push('sent'); } catch (e) { r.push(e.name); }
         c.port2.onmessage = (e) => out.push('page ' + e.data); c.port1.postMessage('still works');
         w.postMessage('go'); JSON.stringify(r)",
    );
    assert_eq!(thrown, r#"["DataCloneError","DataCloneError"]"#);
    // A channel works in the page and in the worker: the two ports are in one heap.
    assert_eq!(json(&mut h, "out.sort()"), r#"["DataCloneError","local go","page still works"]"#);
}

#[test]
fn the_queue_of_a_worker_has_a_limit() {
    let mut h = page(&[("/w.js", "let n = 0; onmessage = (e) => { n++; if (e.data === 'count') postMessage(n); if (e.data === 'flood') { let sent = 0; try { for (;;) { postMessage(0); sent++; } } catch (x) { self.r = [x.name, sent]; } } if (e.data === 'report') postMessage(self.r); };")]);
    let facts = eval(
        &mut h,
        "globalThis.out = []; globalThis.w = new Worker('/w.js'); w.onmessage = (e) => { if (e.data !== 0) out.push(e.data); };
         let sent = 0, name = '';
         try { for (;;) { w.postMessage(1); sent++; } } catch (e) { name = e.name; }
         JSON.stringify([sent, name])",
    );
    assert_eq!(facts, r#"[1024,"QuotaExceededError"]"#);
    eval(&mut h, "w.postMessage('count'); 0");
    assert_eq!(json(&mut h, "out"), "[1025]");
    // The queue of the owner has the same limit.
    eval(&mut h, "out.length = 0; w.postMessage('flood'); 0");
    eval(&mut h, "w.postMessage('report'); 0");
    assert_eq!(json(&mut h, "out"), r#"[["QuotaExceededError",1024]]"#);
    // A message that is larger than the queue does not go.
    let big = eval(&mut h, "(() => { try { w.postMessage(new ArrayBuffer(65 << 20)); return 'sent'; } catch (e) { return e.name; } })()");
    assert_eq!(big, "QuotaExceededError");
}
