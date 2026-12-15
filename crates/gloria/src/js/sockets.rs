//! The native functions of `WebSocket` and `EventSource` (`sockets.js`). The records of the sockets are in
//! `crate::sockets`, and the request of an `EventSource` is a request of `net.js`. The number of a socket that the
//! bindings give is not a fact: Rust checks that the socket belongs to the global scope of the caller.

use super::{arg, core, string, R};
use crate::budget::{Budget, Charge};
use crate::net::event_stream::EventStream;
use crate::net::url::Url;
use crate::net::websocket::{is_protocol, BINARY, TEXT};
use gloria_js::{JsResult, ObjId, Value, Vm};
use std::rc::Rc;

/// `$.socketOpen(url, base, protocols)`: the steps of the constructor of `WebSocket`. The result is
/// `[id, url, origin]`, or the text of the `SyntaxError`. The number 0: the global scope is not active.
fn socket_open(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let input = string(vm, arg(args, 0))?;
    let base = match arg(args, 1) {
        base if base.is_undefined() => None,
        base => Url::parse(&string(vm, base)?, None).ok(),
    };
    let mut protocols: Vec<String> = Vec::new();
    for v in super::net::list(vm, arg(args, 2))? {
        let name = string(vm, v)?;
        vm.tick(protocols.len() as u64)?;
        if !is_protocol(&name) || protocols.iter().any(|p| p.eq_ignore_ascii_case(&name)) {
            return Ok(vm.str(&format!("'{name}' is not a subprotocol, or it is in the list two times")));
        }
        protocols.push(name);
    }
    let Ok(mut url) = Url::parse(&input, base.as_ref()) else { return Ok(vm.str(&format!("'{input}' is not a valid URL"))) };
    match url.scheme() {
        "http" => url.set_protocol("ws"),
        "https" => url.set_protocol("wss"),
        _ => {}
    }
    if !matches!(url.scheme(), "ws" | "wss") {
        return Ok(vm.str(&format!("The scheme of '{input}' is not ws and not wss")));
    }
    if url.fragment().is_some() {
        return Ok(vm.str(&format!("The URL '{input}' has a fragment")));
    }
    let foreign = super::worker::foreign(vm);
    let pos = vm.current_pos();
    let id = core(vm).map_or(0, |c| c.open_socket(&url, protocols, foreign, pos));
    let values = vec![Value::num(id as f64), vm.str(&url.href()), vm.str(&url.origin().serialize())];
    Ok(Value::obj(vm.new_array(values)))
}

fn id_arg(vm: &mut Vm, args: &[Value]) -> JsResult<u32> {
    Ok(vm.to_number(arg(args, 0))? as u32)
}

/// `$.socketSend(id, data)`: `data` is a string or an ArrayBuffer. False: the socket does not take the message.
fn socket_send(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let id = id_arg(vm, args)?;
    let data = arg(args, 1);
    let (opcode, bytes) = match vm.array_buffer_bytes(data) {
        Some(bytes) => (BINARY, bytes),
        None => (TEXT, string(vm, data)?.into_bytes()),
    };
    vm.tick(bytes.len() as u64 / super::BYTES_PER_STEP)?;
    Ok(Value::bool(core(vm).is_some_and(|c| c.send_socket(id, opcode, &bytes))))
}

/// `$.socketClose(id, fail, code, reason)`: `code` is a number, or `null` for a Close frame without a code.
fn socket_close(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let id = id_arg(vm, args)?;
    let fail = vm.to_boolean(arg(args, 1));
    let code = match arg(args, 2) {
        code if code.is_nullish() => None,
        code => Some(vm.to_number(code)? as u16).filter(|c| matches!(c, 1000 | 3000..=4999)),
    };
    let reason = string(vm, arg(args, 3))?;
    if let Some(c) = core(vm) {
        c.close_socket(id, fail, code, &reason);
    }
    Ok(Value::UNDEFINED)
}

/// `$.socketBuffered(id)`: the bytes of the messages that the host did not take.
fn socket_buffered(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let id = id_arg(vm, args)?;
    Ok(Value::num(core(vm).map_or(0, |c| c.sockets.buffered(id, c.doc_id)) as f64))
}

/// The parser of the stream of an `EventSource`: a host object that only `sockets.js` holds. The bytes that it
/// keeps are in the budget of the messages.
struct StreamState {
    parser: EventStream,
    held: Option<Charge>,
    memory: Rc<Budget>,
    foreign: bool,
}

impl gloria_js::HostObject for StreamState {
    fn trace(&self, _: &mut gloria_js::Tracer) {}
}

/// `$.eventStream(lastId)`: the parser of a new event stream, or `null` if the global scope is not active.
fn event_stream(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let last_id = string(vm, arg(args, 0))?;
    let foreign = super::worker::foreign(vm);
    let Some(memory) = core(vm).map(|c| c.workers.memory.clone()) else { return Ok(Value::NULL) };
    let proto = vm.realm.object_proto;
    let state = StreamState { parser: EventStream::new(&last_id), held: None, memory, foreign };
    Ok(Value::obj(vm.new_host_object(proto, Box::new(state))))
}

/// `$.eventStreamPush(state, buffer)`: reads the next bytes. The result is `[lastId, retry, events]`: `lastId` is the
/// new last event ID, or `null` if the bytes did not change it, `retry` is the reconnection time that the bytes set,
/// or `null`, and each event is `[type, data, lastEventId]`. `null` in the place of the result: the
/// page has no memory for the event that is not complete. With `null` in the place of the buffer, the stream is at its
/// end, and the bytes of the event that is not complete go back to the page.
fn event_stream_push(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let end = arg(args, 1).is_null();
    let bytes = super::net::buffer_bytes(vm, arg(args, 1));
    vm.tick(bytes.len() as u64 / super::BYTES_PER_STEP)?;
    let Some(state) = vm.host_data_mut::<StreamState>(arg(args, 0)) else { return vm.type_err("Illegal invocation") };
    let before = state.parser.last_id().clone();
    let events = state.parser.push(&bytes);
    drop(bytes);
    state.held = None;
    if end {
        state.parser = EventStream::new("");
        return Ok(Value::NULL);
    }
    state.held = Charge::take(&state.memory, state.parser.held(), state.foreign);
    if state.held.is_none() {
        state.parser = EventStream::new("");
        return Ok(Value::NULL);
    }
    let (last_id, retry) = (state.parser.last_id().clone(), state.parser.take_retry());
    // The events with one ID share one string.
    let mut id: Option<(Rc<str>, Value)> = None;
    let mut id_value = |vm: &mut Vm, text: Rc<str>| match &id {
        Some((last, value)) if Rc::ptr_eq(last, &text) => *value,
        _ => {
            let value = vm.str(&text);
            id = Some((text, value));
            value
        }
    };
    let mut list = Vec::with_capacity(events.len());
    for e in events {
        let values = vec![vm.str(&e.kind), vm.str(&e.data), id_value(vm, e.last_id)];
        list.push(Value::obj(vm.new_array(values)));
    }
    let last_id = if Rc::ptr_eq(&before, &last_id) { Value::NULL } else { id_value(vm, last_id) };
    let values = vec![last_id, retry.map_or(Value::NULL, |ms| Value::num(ms as f64)), Value::obj(vm.new_array(list))];
    Ok(Value::obj(vm.new_array(values)))
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] = &[
        ("socketOpen", 3, socket_open),
        ("socketSend", 2, socket_send),
        ("socketClose", 4, socket_close),
        ("socketBuffered", 1, socket_buffered),
        ("eventStream", 1, event_stream),
        ("eventStreamPush", 2, event_stream_push),
    ];
    for (name, length, func) in list {
        vm.method(internal, name, *length, *func);
    }
}
