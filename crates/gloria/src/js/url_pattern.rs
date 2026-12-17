//! The native functions of `URLPattern` (`net.js`, `crate::net::url_pattern`).

use super::{arg, string, R};
use crate::net::url_pattern::{Error, Init, Match, UrlPattern};
use gloria_js::heap::{HostObject, Tracer};
use gloria_js::{JsResult, Value, Vm};
use std::rc::Rc;

/// The data of a `URLPattern`.
struct Pattern(Rc<UrlPattern>);

impl HostObject for Pattern {
    fn trace(&self, _: &mut Tracer) {}

    fn heap_size(&self) -> usize {
        self.0.bytes()
    }
}

enum Input {
    Text(String),
    Init(Init),
}

/// Reads an input of `patternInput` of `net.js` and counts its bytes as steps.
fn input(vm: &mut Vm, v: Value) -> JsResult<Input> {
    if v.as_str().is_some() {
        let text = string(vm, v)?;
        vm.tick(text.len() as u64 + 1)?;
        return Ok(Input::Text(text));
    }
    let mut init = Init::default();
    for (i, v) in vm.array_elems(v).into_iter().enumerate().take(9).filter(|(_, v)| !v.is_undefined()) {
        let text = string(vm, v)?;
        vm.tick(text.len() as u64 + 1)?;
        match i {
            8 => init.base = Some(text),
            _ => init.parts[i] = Some(text),
        }
    }
    Ok(Input::Init(init))
}

fn optional(vm: &mut Vm, v: Value) -> JsResult<Option<String>> {
    if v.is_undefined() {
        return Ok(None);
    }
    let text = string(vm, v)?;
    vm.tick(text.len() as u64 + 1)?;
    Ok(Some(text))
}

/// Runs a function with the steps that the task has.
fn run<T>(vm: &mut Vm, f: impl FnOnce(&mut u64) -> Result<T, Error>) -> JsResult<T> {
    let before = if vm.step_limit() == 0 { u64::MAX } else { vm.step_limit().saturating_sub(vm.steps) };
    let mut steps = before;
    let result = f(&mut steps);
    vm.tick(before - steps)?;
    match result {
        Ok(v) => Ok(v),
        Err(Error::Type(text)) => vm.type_err(&text),
        Err(Error::Unsupported(text)) => vm.unsupported(&text),
        // One step more than the limit ends the task.
        Err(Error::Steps) => vm.tick(before).and_then(|()| vm.type_err("The match needs too much time")),
    }
}

/// `$.urlPattern(input, base, ignoreCase)`: `[pattern, protocol, ..., hash, hasRegExpGroups]`.
pub(super) fn make(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let given = input(vm, arg(args, 0))?;
    let base = optional(vm, arg(args, 1))?;
    let ignore_case = arg(args, 2) == Value::TRUE;
    let pattern = run(vm, |steps| match given {
        Input::Text(text) => UrlPattern::from_text(&text, base, ignore_case, steps),
        Input::Init(_) if base.is_some() => Err(Error::Type("The base URL of an object is its member 'baseURL'".to_string())),
        Input::Init(init) => UrlPattern::from_init(&init, ignore_case, steps),
    })?;
    vm.heap_room(pattern.bytes(), "The pattern needs too much memory")?;
    let mut out = vec![Value::UNDEFINED];
    out.extend(pattern.components.iter().map(|c| vm.str(&c.pattern)));
    out.push(Value::bool(pattern.has_regexp_groups()));
    let proto = vm.realm.object_proto;
    out[0] = Value::obj(vm.new_host_object(proto, Box::new(Pattern(Rc::new(pattern)))));
    Ok(Value::obj(vm.new_array(out)))
}

/// `$.urlPatternExec(pattern, input, base)`: null, or a list for each component: the input, and the name and the value of
/// each group.
pub(super) fn exec(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let Some(pattern) = vm.host_data::<Pattern>(arg(args, 0)).map(|p| p.0.clone()) else { return vm.type_err("Illegal invocation") };
    let given = input(vm, arg(args, 1))?;
    let base = optional(vm, arg(args, 2))?;
    let found = run(vm, |steps| match given {
        Input::Text(text) => pattern.match_text(&text, base.as_deref(), steps),
        Input::Init(_) if base.is_some() => Err(Error::Type("The base URL of an object is its member 'baseURL'".to_string())),
        Input::Init(init) => pattern.match_init(&init, steps),
    })?;
    let Some(found) = found else { return Ok(Value::NULL) };
    let mut out = Vec::with_capacity(8);
    for (Match { input, groups }, component) in found.iter().zip(&pattern.components) {
        vm.tick(groups.len() as u64 + 1)?;
        let units: Vec<u16> = input.encode_utf16().collect();
        let mut list = vec![vm.str(input)];
        for (range, name) in groups.iter().zip(&component.names) {
            list.push(vm.str(name));
            list.push(match range {
                Some((from, to)) => vm.str(&String::from_utf16_lossy(&units[*from..*to])),
                None => Value::UNDEFINED,
            });
        }
        out.push(Value::obj(vm.new_array(list)));
    }
    Ok(Value::obj(vm.new_array(out)))
}
