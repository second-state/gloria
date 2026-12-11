//! The native functions of `worker.js` (the `Worker` interface of an owner) and of `scope.js` (the global scope
//! of a worker). They change only the records of `crate::worker::Hub`: the page runs the workers in `Page::pump`.
//!
//! A message is text and bytes. No value of the heap of the caller goes to another heap.

use super::{arg, core, string, R};
use crate::net::mime::MimeType;
use crate::worker::{Creator, Message, Out};
use gloria_js::{ObjId, Value, Vm};

fn id_arg(vm: &mut Vm, v: Value) -> gloria_js::JsResult<u32> {
    Ok(vm.to_number(v)? as u32)
}

/// The message of a script: the text of the records, and the bytes of the ArrayBuffer objects of a list.
fn message(vm: &mut Vm, text: Value, buffers: Value) -> gloria_js::JsResult<Message> {
    let text = string(vm, text)?;
    let buffers = super::net::list(vm, buffers)?.into_iter().map(|b| super::net::buffer_bytes(vm, b)).collect();
    Ok(Message { text, buffers })
}

/// `$.workerCreate(url, module, name)`: makes the record of a worker for the caller. The result is the id, 0 if
/// the document of the caller is not active, or the text of the reason for which the page makes no worker.
fn worker_create(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let module = vm.to_boolean(arg(args, 1));
    let name = string(vm, arg(args, 2))?;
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

/// `$.workerPost(id, text, buffers)`: a message for a worker of the caller. The result is false if the queue of
/// the worker is full.
fn worker_post(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let id = id_arg(vm, arg(args, 0))?;
    let message = message(vm, arg(args, 1), arg(args, 2))?;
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

/// `$.workerSend(text, buffers)`: a message from the global scope of a worker to its owner. The result is false
/// if the queue of the owner is full.
fn worker_send(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let message = message(vm, arg(args, 0), arg(args, 1))?;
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
    }
    Ok(Value::UNDEFINED)
}

/// `$.workerInfo()`: `[name, module, closing]` of the worker of this global scope.
fn worker_info(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    let facts = core(vm).and_then(|c| {
        let id = c.worker_id;
        c.workers.rec(id).map(|r| (r.name.clone(), r.module, r.life == crate::worker::Life::Closing))
    });
    let (name, module, closing) = facts.unwrap_or_default();
    let values = vec![vm.str(&name), Value::bool(module), Value::bool(closing)];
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
        ("workerPost", 3, worker_post),
        ("workerTerminate", 1, worker_terminate),
        ("workerSend", 2, worker_send),
        ("workerClose", 0, worker_close),
        ("workerInfo", 0, worker_info),
        ("workerRun", 2, worker_run),
        ("scriptType", 1, script_type),
    ];
    for (name, length, func) in list {
        vm.method(internal, name, *length, *func);
    }
}
