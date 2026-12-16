//! The native functions of the CSS Custom Highlight API (`highlight.js`, `crate::highlight`).

use super::{arg, core, with_core};
use crate::dom::DomTree;
use crate::highlight::{Highlight, Highlights};
use gloria_js::value::ObjId;
use gloria_js::{JsResult, Value, Vm};

type R = JsResult<Value>;

/// A longer name of a highlight matches no rule: the names are copies of strings of a script.
const MAX_NAME: usize = 1024;

/// `$.highlightsChanged()`: the next update asks the bindings for the highlights.
fn changed(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    vm.document_data_mut().highlights.changed = true;
    Ok(Value::UNDEFINED)
}

/// `$.setHighlights([name, priority, list, ...], lists)`: the registered highlights in the order of the registry. `list`
/// is the index of the ranges of the highlight in `lists`.
fn set(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let mut out = Highlights::default();
    for ranges in vm.array_elems(arg(args, 1)) {
        let ranges = vm.array_elems(ranges);
        vm.tick(ranges.len() as u64)?;
        out.ranges.push(ranges.into_iter().filter(|r| crate::dom::ranges::is_range(vm, *r)).collect());
    }
    for item in vm.array_elems(arg(args, 0)).as_chunks::<3>().0 {
        // The names of the registry are strings. A highlight with a long name stays in the list: the bindings know a
        // highlight by its number.
        let long = item[0].as_str().is_none_or(|s| vm.heap.str_len(s) > MAX_NAME);
        let name = if long { String::new() } else { vm.to_rust_string(item[0])? };
        out.list.push(Highlight { name: name.into(), priority: vm.to_int32(item[1])?, ranges: vm.to_number(item[2])? as usize });
    }
    let count = out.ranges.len();
    out.list.retain(|h| h.ranges < count);
    vm.document_data_mut().highlights = out;
    if let Some(c) = core(vm) {
        c.highlights_changed(true);
    }
    Ok(Value::UNDEFINED)
}

/// `$.highlightsFromPoint(x, y, roots)`: the highlights at a point of the viewport, the top one first. Each item has the
/// index of the highlight and the indices of its ranges. `roots` has the shadow roots whose text counts.
fn from_point(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let (x, y) = (vm.to_number(arg(args, 0))? as f32, vm.to_number(arg(args, 1))? as f32);
    let mut roots = vec![vm.document()];
    for root in vm.array_elems(arg(args, 2)) {
        roots.push(super::node_arg(vm, root)?);
    }
    let (found, steps) = with_core(vm, |vm, c| {
        c.update_layout(vm);
        c.highlights_at(vm, x, y, &roots)
    })
    .unwrap_or_default();
    vm.tick(steps)?;
    let items: Vec<Value> = found
        .into_iter()
        .map(|(at, ranges)| {
            let item = std::iter::once(at).chain(ranges).map(|i| Value::num(i as f64)).collect();
            Value::obj(vm.new_array(item))
        })
        .collect();
    Ok(Value::obj(vm.new_array(items)))
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] = &[("highlightsChanged", 0, changed), ("setHighlights", 2, set), ("highlightsFromPoint", 3, from_point)];
    for (name, length, func) in list {
        vm.method(internal, name, *length, *func);
    }
}
