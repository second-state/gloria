//! The structured clone algorithm: `structuredClone`, the state of a history entry, `postMessage` of a window,
//! and `MessageChannel`.

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

#[test]
fn structured_clone_copies_the_types_of_the_standard() {
    let mut h = harness("<!doctype html><body><p id=p>x</p></body>");
    assert_eq!(
        eval(
            &mut h,
            "const date = new Date(86400000), bytes = new Uint8Array([1, 2, 3, 4]);
             const v = { date, re: /a+/gi, map: new Map([[1, { deep: true }], ['k', date]]), set: new Set([1, 'two', date]),
               buffer: bytes.buffer, view: bytes.subarray(1, 3), words: new Uint16Array(bytes.buffer), data: new DataView(bytes.buffer, 2),
               big: 12n, nan: NaN, zero: -0, none: undefined, boxed: new String('s'), holes: [1, , 3], err: new RangeError('bad', { cause: 7 }) };
             v.self = v; v.map.set('self', v);
             const c = structuredClone(v);
             return [c !== v, c.date instanceof Date && c.date !== date && c.date.getTime(), c.re.source + '/' + c.re.flags,
               c.map.get(1).deep, c.map.get('k') === c.date, c.set.has('two'), c.set.has(c.date), c.set.size,
               c.buffer !== v.buffer && c.buffer.byteLength, Array.from(c.view), c.view.buffer === c.buffer, c.words.buffer === c.buffer, c.words.length,
               c.data.byteOffset, c.data.buffer === c.buffer, typeof c.big, Number.isNaN(c.nan), Object.is(c.zero, -0), 'none' in c && c.none === undefined,
               typeof c.boxed === 'object' && c.boxed + '', c.holes.length, 1 in c.holes, c.err instanceof RangeError, c.err.message, c.err.cause,
               typeof c.err.stack, c.self === c, c.map.get('self') === c];"
        ),
        r#"[true,86400000,"a+/gi",true,true,true,true,3,4,[2,3],true,true,2,2,true,"bigint",true,true,true,"s",3,false,true,"bad",7,"string",true,true]"#
    );
}

#[test]
fn structured_clone_refuses_functions_and_nodes() {
    let mut h = harness("<!doctype html><body><p id=p>x</p></body>");
    assert_eq!(
        eval(
            &mut h,
            "const name = (v, o) => { try { structuredClone(v, o); return 'ok'; } catch (e) { return e instanceof DOMException ? e.name + ' ' + e.code : String(e); } };
             const buffer = new ArrayBuffer(8);
             return [name(() => 1), name({ a: [function () {}] }), name(document.getElementById('p')), name({ n: document }), name(Symbol('s')),
               name(window), name(new Event('x')), name(new WeakMap()), name(1, { transfer: [{}] }), name(buffer, { transfer: [buffer, buffer] }), buffer.byteLength];"
        ),
        r#"["DataCloneError 25","DataCloneError 25","DataCloneError 25","DataCloneError 25","DataCloneError 25","DataCloneError 25","DataCloneError 25","DataCloneError 25","DataCloneError 25","DataCloneError 25",8]"#
    );
}

#[test]
fn a_transfer_moves_an_array_buffer() {
    let mut h = harness("<!doctype html><body></body>");
    assert_eq!(
        eval(
            &mut h,
            "const buffer = new Uint8Array([5, 6, 7]).buffer;
             const c = structuredClone({ buffer, n: 1 }, { transfer: [buffer] });
             return [buffer.byteLength, buffer.detached, c.buffer.byteLength, Array.from(new Uint8Array(c.buffer)),
               (() => { try { structuredClone(buffer); } catch (e) { return e.name; } })()];"
        ),
        r#"[0,true,3,[5,6,7],"DataCloneError"]"#
    );
}

#[test]
fn the_state_of_a_history_entry_is_a_structured_clone() {
    let mut h = harness("<!doctype html><body></body>");
    assert_eq!(
        eval(
            &mut h,
            "globalThis.popped = [];
             addEventListener('popstate', (e) => { const s = e.state; popped.push(s === null ? null : [s.when instanceof Date && s.when.getTime(), s.map instanceof Map && s.map.get('a'), s.self === s, Array.from(s.bytes), s.re.test('xyz')]); });
             const state = { when: new Date(5000), map: new Map([['a', 1]]), bytes: new Uint8Array([9, 8]), re: /y/ };
             state.self = state;
             history.replaceState(state, '');
             const now = history.state;
             let refused;
             try { history.pushState({ f() {} }, '', '#no'); } catch (e) { refused = e.name; }
             history.pushState({ n: 2 }, '', '#two');
             return [now !== state, now.when.getTime(), now.map.get('a'), now.self === now, refused, history.state.n, location.hash];"
        ),
        r##"[true,5000,1,true,"DataCloneError",2,"#two"]"##
    );
    h.page.eval("history.back()").unwrap();
    h.settle();
    assert_eq!(eval(&mut h, "return [popped, history.state.when.getTime(), history.state.self === history.state]"), "[[[5000,1,true,[9,8],true]],5000,true]");
}

#[test]
fn post_message_of_a_window_sends_a_clone_in_a_later_task() {
    let mut h = harness("<!doctype html><body></body>");
    assert_eq!(
        eval(
            &mut h,
            "globalThis.got = [];
             const sent = { map: new Map([['k', new Date(7)]]) };
             addEventListener('message', (e) => got.push([e.data !== sent, e.data === 'port' ? e.ports[0] instanceof MessagePort : e.data.map.get('k').getTime(), e.origin === location.origin, e.source === window, e.ports.length]));
             postMessage(sent, '*');
             const channel = new MessageChannel();
             postMessage('port', { targetOrigin: location.origin, transfer: [channel.port2] });
             postMessage('other', 'http://else.test');
             let refused;
             try { postMessage(() => 1, '*'); } catch (e) { refused = e.name; }
             return [got.length, refused];"
        ),
        r#"[0,"DataCloneError"]"#
    );
    h.settle();
    assert_eq!(eval(&mut h, "return got"), "[[true,7,true,true,0],[true,true,true,true,1]]");
}

#[test]
fn a_message_channel_carries_messages_between_its_ports() {
    let mut h = harness("<!doctype html><body></body>");
    assert_eq!(
        eval(
            &mut h,
            "globalThis.log = [];
             const { port1, port2 } = new MessageChannel();
             port2.onmessage = (e) => { log.push('2:' + JSON.stringify(e.data)); if (e.data.reply) port2.postMessage({ answer: e.data.reply * 2 }); };
             port1.addEventListener('message', (e) => log.push('1:' + JSON.stringify(e.data)));
             port1.postMessage({ reply: 21 });
             port1.postMessage({ n: 2 });
             let refused;
             try { port1.postMessage(document.body); } catch (e) { refused = e.name; }
             try { port1.postMessage(1, [port1]); } catch (e) { refused += ' ' + e.name; }
             return [log.length, refused, port1 instanceof MessagePort && port1 instanceof EventTarget, String(port1)];"
        ),
        r#"[0,"DataCloneError DataCloneError",true,"[object MessagePort]"]"#
    );
    h.settle();
    // `addEventListener` does not start a port: the answer waits until `start`.
    assert_eq!(eval(&mut h, "return log"), r#"["2:{\"reply\":21}","2:{\"n\":2}"]"#);
    assert_eq!(eval(&mut h, "const c = new MessageChannel(); globalThis.keep = c; c.port2.onmessage = () => log.push('closed'); c.port2.close(); c.port1.postMessage('lost'); c.port1.onmessage = () => log.push('closed'); c.port2.postMessage('lost'); return 1"), "1");
    h.settle();
    assert_eq!(eval(&mut h, "return log.length"), "2");
}

#[test]
fn a_port_moves_through_a_message() {
    let mut h = harness("<!doctype html><body></body>");
    eval(
        &mut h,
        "globalThis.log = [];
         const outer = new MessageChannel(), inner = new MessageChannel();
         inner.port1.onmessage = (e) => log.push('inner1:' + e.data);
         // A message that waits in the port moves with the port.
         inner.port1.postMessage('early');
         outer.port2.onmessage = (e) => {
           const port = e.ports[0];
           log.push('moved:' + (port instanceof MessagePort) + ':' + (port !== inner.port2) + ':' + (e.data.port === port));
           port.onmessage = (m) => { log.push('inner2:' + m.data); port.postMessage('pong'); };
         };
         outer.port1.postMessage({ port: inner.port2 }, [inner.port2]);
         globalThis.after = (() => { try { outer.port1.postMessage(inner.port2, [inner.port2]); } catch (e) { return e.name; } })();
         return 1;",
    );
    // Each message is a task of its own, and a pump runs the tasks that are ready at its start.
    for _ in 0..3 {
        h.settle();
    }
    assert_eq!(eval(&mut h, "return [after, log]"), r#"["DataCloneError",["moved:true:true:true","inner2:early","inner1:pong"]]"#);
}
