//! The native functions of the resource entries of `performance` (`common.js`). `crate::resource_timing` decides which facts
//! an entry has. The bindings give the URL and the initiator type of a fetch; the origin, the headers, the bytes, and
//! the times come from `page::Core`.

use super::{arg, core, hook, node_arg, nv, string, with_core, R};
use crate::dom::DomTree;
use crate::geom::Rect;
use crate::metrics::{Entry, EVENTS};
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

/// `$.metricEntries()`: the entries of the paints, of the layout shifts, and of the events that the bindings did not get. An
/// entry is a list: the type, the name, `startTime`, `duration`, and the facts of the type (`common.js`).
fn metric_entries(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    let entries = with_core(vm, |vm, c| {
        c.give_frame(vm);
        c.metrics.take()
    })
    .unwrap_or_default();
    vm.tick(entries.len() as u64 * 4)?;
    let rect = |vm: &mut Vm, r: Rect| {
        let r = if r.is_empty() { Rect::default() } else { r };
        Value::obj(vm.new_array([r.x, r.y, r.width, r.height].map(|v| Value::num(f64::from(v))).to_vec()))
    };
    let mut out = Vec::with_capacity(entries.len());
    for e in entries {
        let (kind, name, start, duration) = match &e {
            Entry::Paint { contentful, presentation, .. } => ("paint", if *contentful { "first-contentful-paint" } else { "first-paint" }, *presentation, 0.0),
            Entry::Largest { presentation, .. } => ("largest-contentful-paint", "", *presentation, 0.0),
            Entry::Shift { time, .. } => ("layout-shift", "", *time, 0.0),
            Entry::Event { first, event, start, duration, .. } => (if *first { "first-input" } else { "event" }, EVENTS[*event], *start, *duration),
        };
        let mut facts = vec![vm.str(kind), vm.str(name), Value::num(start), Value::num(duration)];
        match e {
            Entry::Paint { paint, presentation, .. } => facts.extend([Value::num(paint), Value::num(presentation)]),
            Entry::Largest { paint, presentation, largest } => {
                let id = largest.node.and_then(|n| vm.attr(n, "id")).unwrap_or_default().to_string();
                let (loaded, url, _) = largest.image.unwrap_or_default();
                facts.extend([nv(largest.node), Value::num(f64::from(largest.size).floor()), Value::num(loaded), Value::num(paint), Value::num(presentation), vm.str(&id), vm.str(short_url(&url))]);
            }
            Entry::Shift { value, recent, last_input, sources, .. } => {
                let mut list = Vec::with_capacity(sources.len());
                for s in sources {
                    let (before, after) = (rect(vm, s.before), rect(vm, s.after));
                    list.push(Value::obj(vm.new_array(vec![nv(s.node), before, after])));
                }
                facts.extend([Value::num(f64::from(value)), Value::bool(recent), Value::num(last_input), Value::obj(vm.new_array(list))]);
            }
            Entry::Event { begin, finish, cancelable, target, interaction, .. } => facts.extend([Value::num(begin), Value::num(finish), Value::bool(cancelable), nv(target), Value::num(f64::from(interaction))]),
        }
        out.push(Value::obj(vm.new_array(facts)));
    }
    Ok(Value::obj(vm.new_array(out)))
}

/// The URL of an image in an entry. A `data:` URL has at most 100 characters there.
fn short_url(url: &str) -> &str {
    let end = if url.starts_with("data:") { url.char_indices().nth(100).map_or(url.len(), |(i, _)| i) } else { url.len() };
    &url[..end]
}

/// `$.metricWatch(types, least)`: the types of `$.metricEntries` that the observers want, as bits in the order of `metricTypes`
/// of `common.js`, and the shortest duration of an event.
fn metric_watch(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let types = vm.to_number(arg(args, 0))? as u8;
    let least = vm.to_number(arg(args, 1))?;
    let work = with_core(vm, |vm, c| c.watch_metrics(vm, types, least)).unwrap_or(0);
    vm.tick(work as u64)?;
    Ok(Value::UNDEFINED)
}

/// `$.eventCounts()`: the name and the number of each event of `performance.eventCounts`, and then the number of interactions.
fn event_counts(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    let (counts, interactions) = core(vm).map(|c| (c.metrics.counts().to_vec(), c.metrics.interactions())).unwrap_or_default();
    let mut out = Vec::with_capacity(2 * EVENTS.len() + 1);
    for (name, n) in EVENTS.iter().zip(counts) {
        out.extend([vm.str(name), Value::num(f64::from(n))]);
    }
    out.push(Value::num(f64::from(interactions)));
    Ok(Value::obj(vm.new_array(out)))
}

/// `$.inThisDocument(node)`: the node is in the tree of this document, and not in a shadow tree.
fn in_this_document(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let n = node_arg(vm, arg(args, 0))?;
    Ok(Value::bool(crate::dom::in_doc(vm, n) && (n == vm.document() || vm.document_of(n) == vm.document())))
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    vm.method(internal, "metricEntries", 0, metric_entries);
    vm.method(internal, "metricWatch", 2, metric_watch);
    vm.method(internal, "eventCounts", 0, event_counts);
    vm.method(internal, "inThisDocument", 1, in_this_document);
    vm.method(internal, "timingStart", 3, timing_start);
    vm.method(internal, "timingEnd", 2, timing_end);
    vm.method(internal, "resourceEntries", 0, resource_entries);
}
