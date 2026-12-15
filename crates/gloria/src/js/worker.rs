//! The native functions of `worker.js` (the `Worker` interface of an owner) and of `scope.js` (the global scope
//! of a worker). They change only the records of `crate::worker::Hub`: the page runs the workers in `Page::pump`.
//!
//! A message is text and bytes. No value of the heap of the caller goes to another heap.

use super::{arg, core, string, R};
use crate::net::mime::MimeType;
use crate::worker::{Creator, Home, Message, Out, MAX_QUEUE_BYTES};
use gloria_js::{ObjId, Value, Vm};

fn id_arg(vm: &mut Vm, v: Value) -> gloria_js::JsResult<u32> {
    Ok(vm.to_number(v)? as u32)
}

/// The message of a script: the text of the records, the bytes of the ArrayBuffer objects of a list, the
/// numbers of the ends of the ports of the message, and the numbers of its `OffscreenCanvas` objects.
///
/// `room` is the number of bytes that the messages of the call can have together. Its start value is
/// `MAX_QUEUE_BYTES`: no queue takes more. A message that is larger than the room gives `None`, and the page copies
/// none of its bytes. The size of a message is not limited by the memory of the caller: the copies of one Blob
/// object share their bytes (the structured clone), and a message can have each copy.
pub(crate) fn message(vm: &mut Vm, text: Value, buffers: Value, ports: Value, surfaces: Value, room: &mut usize) -> gloria_js::JsResult<Option<Message>> {
    let text = string(vm, text)?;
    let buffers = super::net::list(vm, buffers)?;
    let size = buffers.iter().fold(text.len(), |n, b| n.saturating_add(super::net::buffer_len(vm, *b)));
    if size > *room {
        return Ok(None);
    }
    *room -= size;
    let buffers = buffers.into_iter().map(|b| super::net::buffer_bytes(vm, b)).collect();
    let mut ends = Vec::new();
    for v in super::net::list(vm, ports)? {
        ends.push(id_arg(vm, v)?);
    }
    let mut canvases = Vec::new();
    for v in super::net::list(vm, surfaces)? {
        canvases.push(id_arg(vm, v)?);
    }
    Ok(Some(Message { text, buffers, ports: ends, surfaces: canvases }))
}

/// The result of a native function that sends a message that is too large: false, as for a full queue. A document
/// that the page unloaded sends nothing, and the result is true, as `Hub` gives.
fn too_large(vm: &mut Vm) -> R {
    Ok(Value::bool(core(vm).is_none()))
}

/// The global scope of the caller, as the home of an end of a pipe.
fn home(c: &crate::page::Core) -> Home {
    Home { doc: c.doc_id, frame: c.frame_id, worker: c.worker_id }
}

/// True if the global scope of the caller is foreign (`crate::worker::Rec::foreign`).
pub(crate) fn foreign(vm: &mut Vm) -> bool {
    let document = crate::frames::foreign_document(vm);
    core(vm).is_some_and(|c| match c.worker_id {
        0 => document,
        id => c.workers.rec(id).is_some_and(|r| r.foreign),
    })
}

/// `$.portPipe()`: makes a pipe for a port that goes to another heap. The result is the number of the end of
/// the port that stays; the other end is the next number. 0: the page has too many pipes.
fn port_pipe(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    let foreign = foreign(vm);
    let end = core(vm).map_or(0, |c| {
        let home = home(c);
        c.workers.pipe(home, foreign)
    });
    Ok(Value::num(end as f64))
}

/// `$.portRoom(count)`: true if the caller can make `count` pipes now. `postMessage` asks before it moves the
/// ports of its transfer list, so a call that the page cannot do leaves each port with its owner.
fn port_room(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let count = vm.to_number(arg(args, 0))?;
    let count = if count.is_finite() && count > 0.0 { count as usize } else { 0 };
    let foreign = foreign(vm);
    Ok(Value::bool(core(vm).is_none_or(|c| c.workers.pipe_room(count, foreign))))
}

/// `$.portHome(end)`: a port came out of a message into this global scope.
fn port_home(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let end = id_arg(vm, arg(args, 0))?;
    if let Some(c) = core(vm) {
        let home = home(c);
        c.workers.home_end(end, home);
    }
    Ok(Value::UNDEFINED)
}

/// `$.portLeave(end, waiting)`: a port of this global scope goes into a message. `waiting` is a list of
/// `[text, buffers, ports, canvases]`: the messages that the port got and did not dispatch. The result is false if the page
/// has no room for them: the end is closed then.
fn port_leave(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let end = id_arg(vm, arg(args, 0))?;
    let mut waiting = Vec::new();
    // The messages go into one queue: together they have the room of one queue.
    let mut room = MAX_QUEUE_BYTES;
    let mut fits = true;
    for item in super::net::list(vm, arg(args, 1))? {
        let parts = super::net::list(vm, item)?;
        match message(vm, arg(&parts, 0), arg(&parts, 1), arg(&parts, 2), arg(&parts, 3), &mut room)? {
            Some(m) => waiting.push(m),
            None => {
                fits = false;
                break;
            }
        }
    }
    let ok = match core(vm) {
        Some(c) => {
            let doc = c.doc_id;
            c.workers.leave_end(end, doc, waiting, fits)
        }
        None => true,
    };
    Ok(Value::bool(ok))
}

/// `$.portPost(end, text, buffers, ports, canvases)`: a message from the port of the end `end` to the other end. The
/// result is false if the queue of the other end is full.
fn port_post(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let end = id_arg(vm, arg(args, 0))?;
    let mut room = MAX_QUEUE_BYTES;
    let Some(message) = message(vm, arg(args, 1), arg(args, 2), arg(args, 3), arg(args, 4), &mut room)? else { return too_large(vm) };
    let ok = match core(vm) {
        Some(c) => {
            let doc = c.doc_id;
            c.workers.post_end(end, doc, message)
        }
        None => true,
    };
    Ok(Value::bool(ok))
}

/// `$.portClose(end)`: `close()` of a port of this global scope.
fn port_close(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let end = id_arg(vm, arg(args, 0))?;
    if let Some(c) = core(vm) {
        let h = home(c);
        if c.workers.ends.get(&end).is_some_and(|e| e.home == Some(h)) {
            c.workers.close_end(end);
        }
    }
    Ok(Value::UNDEFINED)
}

/// `$.workerCreate(url, module, name)`: makes the record of a worker for the caller. The result is the id, 0 if
/// the document of the caller is not active, or the text of the reason for which the page makes no worker.
fn worker_create(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let module = vm.to_boolean(arg(args, 1));
    let name = string(vm, arg(args, 2))?;
    let foreign = foreign(vm);
    let secure = crate::frames::secure_context(vm);
    let Some(c) = core(vm) else { return Ok(Value::int(0)) };
    let by = Creator {
        doc: c.doc_id,
        frame: c.frame_id,
        worker: c.worker_id,
        origin: c.origin.clone(),
        origin_url: c.origin_url().to_string(),
        origin_has_source: c.origin_source.is_some(),
        third_party: c.third_party,
        sandbox: c.sandbox,
        csp: c.csp.clone(),
        secure,
        foreign,
    };
    let doc_id = c.new_doc_id();
    match c.workers.create(by, doc_id, module, name) {
        Ok(id) => Ok(Value::num(id as f64)),
        Err(reason) => Ok(vm.str(&reason)),
    }
}

/// `$.workerStart(id, source, url)`: the owner has the text of the script. `url` is the URL after redirects.
fn worker_start(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let id = id_arg(vm, arg(args, 0))?;
    let source = string(vm, arg(args, 1))?;
    let url = string(vm, arg(args, 2))?;
    if let Some(c) = core(vm) {
        let owner = c.doc_id;
        c.workers.start(id, owner, source, url);
    }
    Ok(Value::UNDEFINED)
}

/// `$.workerPost(id, text, buffers, ports, canvases)`: a message for a worker of the caller. The result is false if the queue of
/// the worker is full.
fn worker_post(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let id = id_arg(vm, arg(args, 0))?;
    let mut room = MAX_QUEUE_BYTES;
    let Some(message) = message(vm, arg(args, 1), arg(args, 2), arg(args, 3), arg(args, 4), &mut room)? else { return too_large(vm) };
    let ok = match core(vm) {
        Some(c) => {
            let owner = c.doc_id;
            c.workers.post(id, owner, message)
        }
        None => true,
    };
    Ok(Value::bool(ok))
}

/// `$.workerTerminate(id)`: ends a worker of the caller.
fn worker_terminate(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let id = id_arg(vm, arg(args, 0))?;
    if let Some(c) = core(vm) {
        let owner = c.doc_id;
        c.workers.terminate(id, owner);
    }
    Ok(Value::UNDEFINED)
}

/// `$.workerSend(text, buffers, ports, canvases)`: a message from the global scope of a worker to its owner. The result is false
/// if the queue of the owner is full.
fn worker_send(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let mut room = MAX_QUEUE_BYTES;
    let Some(message) = message(vm, arg(args, 0), arg(args, 1), arg(args, 2), arg(args, 3), &mut room)? else { return too_large(vm) };
    let ok = match core(vm).filter(|c| c.worker_id != 0) {
        Some(c) => {
            let id = c.worker_id;
            c.workers.send(id, Out::Message(message))
        }
        None => true,
    };
    Ok(Value::bool(ok))
}

/// `$.workerClose()`: `close()` of the global scope of a worker.
fn worker_close(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    if let Some(c) = core(vm).filter(|c| c.worker_id != 0) {
        let id = c.worker_id;
        c.workers.close(id);
        // The timers and the requests of the worker stop now.
        c.timers.clear();
        for (request, _) in c.fetches.drain() {
            c.hosts.network.cancel(request);
        }
        let doc = c.doc_id;
        c.close_sockets(Some(doc));
    }
    Ok(Value::UNDEFINED)
}

/// `$.workerInfo()`: `[name, module, closing]` of the worker of this global scope.
fn worker_info(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    let facts = core(vm).and_then(|c| {
        let id = c.worker_id;
        c.workers.rec(id).map(|r| (r.name.clone(), r.module, r.life == crate::worker::Life::Closing, r.secure))
    });
    let (name, module, closing, secure) = facts.unwrap_or_default();
    let values = vec![vm.str(&name), Value::bool(module), Value::bool(closing), Value::bool(secure)];
    Ok(Value::obj(vm.new_array(values)))
}

/// `$.workerRun(source, url)`: runs the text of a classic script of `importScripts` in the global scope. An error
/// of the script goes to the caller.
fn worker_run(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let source = string(vm, arg(args, 0))?;
    let url = string(vm, arg(args, 1))?;
    if core(vm).is_none_or(|c| c.worker_id == 0) {
        return Ok(Value::UNDEFINED);
    }
    vm.eval_script_at(&source, &url, 0, 0)?;
    Ok(Value::UNDEFINED)
}

/// `$.scriptType(contentType)`: true if the value of a `Content-Type` header is a JavaScript MIME type.
fn script_type(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let text = string(vm, arg(args, 0))?;
    Ok(Value::bool(MimeType::parse(&text).is_some_and(|m| m.is_javascript())))
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] = &[
        ("workerCreate", 3, worker_create),
        ("workerStart", 3, worker_start),
        ("workerPost", 5, worker_post),
        ("portPipe", 0, port_pipe),
        ("portRoom", 1, port_room),
        ("portHome", 1, port_home),
        ("portLeave", 2, port_leave),
        ("portPost", 5, port_post),
        ("portClose", 1, port_close),
        ("workerTerminate", 1, worker_terminate),
        ("workerSend", 4, worker_send),
        ("workerClose", 0, worker_close),
        ("workerInfo", 0, worker_info),
        ("workerRun", 2, worker_run),
        ("scriptType", 1, script_type),
    ];
    for (name, length, func) in list {
        vm.method(internal, name, *length, *func);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One buffer can be many times in the list of a message (the copies of one Blob object). The size counts it
    /// each time, and a message larger than its room gives `None` before the copy.
    #[test]
    fn a_message_larger_than_its_room_is_not_copied() {
        let mut vm = Vm::new();
        let buffer = Value::obj(vm.new_array_buffer(&[7; 1000]).unwrap());
        let list = Value::obj(vm.new_array(vec![buffer; 50]));
        let text = vm.str("abc");
        let mut room = 50_002;
        assert!(message(&mut vm, text, list, Value::UNDEFINED, Value::UNDEFINED, &mut room).unwrap().is_none());
        assert_eq!(room, 50_002);
        let mut room = 50_010;
        let m = message(&mut vm, text, list, Value::UNDEFINED, Value::UNDEFINED, &mut room).unwrap().unwrap();
        assert_eq!((m.buffers.len(), m.buffers[49].len(), room), (50, 1000, 7));
    }
}
