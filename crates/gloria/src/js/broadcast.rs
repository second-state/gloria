//! The native functions of `BroadcastChannel` (`common.js`). They change only the records of
//! `crate::broadcast::Channels`. The global scope and the origin of a channel come from the state of the caller
//! (`page::Core`). The number of a channel that the bindings give is not a fact: Rust checks that the channel
//! belongs to the global scope of the caller.

use super::{arg, core, string, R};
use crate::worker::{Home, MAX_QUEUE_BYTES};
use gloria_js::{ObjId, Value, Vm};

fn id_arg(vm: &mut Vm, v: Value) -> gloria_js::JsResult<u32> {
    Ok(vm.to_number(v)? as u32)
}

/// `$.channelOpen(name)`: makes the record of a channel of the caller. The result is its number, 0 if the
/// document of the caller is not active, or the text of the reason for which the page makes no channel.
fn channel_open(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let name = string(vm, arg(args, 0))?;
    let foreign = super::worker::foreign(vm);
    let Some(c) = core(vm) else { return Ok(Value::int(0)) };
    let home = Home { doc: c.doc_id, frame: c.frame_id, worker: c.worker_id };
    let origin = c.origin.clone();
    let memory = c.workers.memory.clone();
    match c.channels.open(name, origin, home, foreign, &memory) {
        Ok(id) => Ok(Value::num(id as f64)),
        Err(reason) => Ok(vm.str(reason)),
    }
}

/// `$.channelPost(id, text, buffers)`: `postMessage` of a channel of the caller. `text` is the text of the
/// records of the structured clone, and `buffers` is a list of ArrayBuffer objects. The result is false if a
/// queue of a receiver is full, or if the page has no memory for the message.
fn channel_post(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let id = id_arg(vm, arg(args, 0))?;
    // A message that is larger than one queue goes to no channel, and the page copies none of its bytes.
    let mut room = MAX_QUEUE_BYTES;
    let Some(message) = super::worker::message(vm, arg(args, 1), arg(args, 2), Value::UNDEFINED, Value::UNDEFINED, &mut room)? else {
        return Ok(Value::bool(core(vm).is_none()));
    };
    let foreign = super::worker::foreign(vm);
    // The work counts before it starts. If the step budget ends the task, no channel gets the message.
    let steps = core(vm).map_or(0, |c| c.channels.post_steps(id));
    vm.tick(steps)?;
    let Some(c) = core(vm) else { return Ok(Value::TRUE) };
    let (doc, origin) = (c.doc_id, c.origin.serialize());
    Ok(Value::bool(c.channels.post(id, doc, message, origin, foreign, &c.workers)))
}

/// `$.channelClose(id)`: `close()` of a channel of the caller.
fn channel_close(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let id = id_arg(vm, arg(args, 0))?;
    let Some(c) = core(vm) else { return Ok(Value::UNDEFINED) };
    let (steps, doc) = (c.channels.close_steps(id), c.doc_id);
    // The channel closes before the step budget can end the task: the bindings forgot it already.
    c.channels.close(id, doc);
    vm.tick(steps)?;
    Ok(Value::UNDEFINED)
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    vm.method(internal, "channelOpen", 1, channel_open);
    vm.method(internal, "channelPost", 3, channel_post);
    vm.method(internal, "channelClose", 1, channel_close);
}
