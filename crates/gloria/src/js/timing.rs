//! The native functions of the resource entries of `performance` (`common.js`). `crate::resource_timing` decides which facts
//! an entry has. The bindings give the URL and the initiator type of a fetch; the origin, the headers, the bytes, and
//! the times come from `page::Core`.

use super::{arg, core, hook, string, R};
use crate::resource_timing::Record;
use gloria_js::{ObjId, Value, Vm};

/// `$.timingStart(url, initiator, cors)`: a fetch of a script starts. `cors`: null, or true if the request has CORS mode
/// and credentials, or false if it has CORS mode without credentials. The result is the number of the record for
/// `$.netStart` and `$.timingEnd`, or 0 for a URL that has no entry.
fn timing_start(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let url = string(vm, arg(args, 0))?;
    let initiator = match string(vm, arg(args, 1))?.as_str() {
        "fetch" => "fetch",
        "xmlhttprequest" => "xmlhttprequest",
        "beacon" => "beacon",
        _ => "other",
    };
    let cors = arg(args, 2).as_bool();
    let Some(c) = core(vm) else { return Ok(Value::int(0)) };
    let number = Record::new(&c.origin, &url, initiator, cors, false, c.script_clock()).map_or(0, |r| c.timings.begin(r));
    Ok(Value::num(number as f64))
}

/// `$.timingEnd(number, failed)`: the fetch is at its end. `failed`: the script got a network error, or it stopped the
/// fetch.
fn timing_end(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let number = vm.to_number(arg(args, 0))? as u32;
    let failed = vm.to_boolean(arg(args, 1));
    let Some(c) = core(vm) else { return Ok(Value::UNDEFINED) };
    let Some(record) = c.timings.close(number) else { return Ok(Value::UNDEFINED) };
    c.end_timing(Some(Box::new(record)), failed);
    // A script can start many fetches with long URLs that fail at once: the heap then counts their entries.
    if c.timings.full() {
        hook(vm, "resourceEntries", &[])?;
    }
    Ok(Value::UNDEFINED)
}

/// `$.resourceEntries()`: the entries that the bindings did not get, in the order of their ends. An entry is the
/// list of `name`, `startTime`, `duration`, and the members of `PerformanceResourceTiming` in the order of `resourceMembers` of
/// `common.js`.
fn resource_entries(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    let entries = core(vm).map(|c| c.timings.take()).unwrap_or_default();
    vm.tick(entries.len() as u64 * 4)?;
    let mut out = Vec::with_capacity(entries.len());
    for e in entries {
        // The host does not tell the times of the connection: they are the start of the request.
        let connect = Value::num(e.request_start);
        let mut facts = vec![vm.str(&e.name), Value::num(e.start), Value::num(crate::script_time::whole_steps(e.response_end - e.start))];
        for text in [e.initiator, "", if e.cached { "cache" } else { "" }, if e.blocking { "blocking" } else { "non-blocking" }, &e.content_type] {
            facts.push(vm.str(text));
        }
        facts.extend([0.0, e.redirect_start, e.redirect_end, e.fetch_start].map(Value::num));
        facts.extend([connect, connect, connect, Value::num(e.secure_start), connect, connect]);
        facts.extend([e.response_start, e.response_end, e.transfer as f64, e.encoded as f64, e.decoded as f64, e.status as f64].map(Value::num));
        out.push(Value::obj(vm.new_array(facts)));
    }
    Ok(Value::obj(vm.new_array(out)))
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    vm.method(internal, "timingStart", 3, timing_start);
    vm.method(internal, "timingEnd", 2, timing_end);
    vm.method(internal, "resourceEntries", 0, resource_entries);
}
