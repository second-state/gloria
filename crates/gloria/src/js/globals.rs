//! The native functions of `globals.js`: the report of a script error, `CSS.supports`, random bytes for `crypto`,
//! and the switch of the observers of the layout.

use std::hash::{BuildHasher, Hasher};

use super::{arg, core, string, R};
use crate::page::LogLevel;
use crate::dom::DomTree;
use gloria_js::{ObjId, Value, Vm};

/// `$.scriptError(message, url, line, column, stack)`: an error of a script that no code of the page handled.
/// The console log gets the message with the position, and the host gets `PageEvent::ScriptError`.
/// A line of 0 means that the position is not known.
fn script_error(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let message = string(vm, arg(args, 0))?;
    let file = string(vm, arg(args, 1))?;
    let line = number(arg(args, 2));
    let column = number(arg(args, 3));
    let stack = if arg(args, 4).is_string() { Some(string(vm, arg(args, 4))?) } else { None };
    if let Some(c) = core(vm) {
        if line > 0 {
            c.script_error(message, Some(gloria_js::SourcePos { file, line, column }), stack);
        } else {
            c.log(LogLevel::Error, if file.is_empty() { message.clone() } else { format!("{message} ({file})") });
            c.script_errors.push(crate::page::ScriptErrorInfo { message, url: file, line: None, column: None, stack });
        }
    }
    Ok(Value::UNDEFINED)
}

/// A line or a column that a script gave: a number, or 0.
fn number(v: Value) -> u32 {
    v.as_int().map(|i| i as f64).or(v.as_num()).unwrap_or(0.0) as u32
}

/// `$.errorSite(value)`: where the engine made or threw a value that no code caught. The result is `null`, or
/// the array `[url, line, column, stack]`. `stack` is `undefined` for a value that is not an Error object.
fn error_site(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let v = arg(args, 0);
    let stack = vm.error_stack(v);
    let Some(pos) = vm.error_pos(v) else { return Ok(Value::NULL) };
    let file = vm.str(&pos.file);
    let stack = stack.map_or(Value::UNDEFINED, |s| vm.str(&s));
    Ok(Value::obj(vm.new_array(vec![file, Value::num(pos.line as f64), Value::num(pos.column as f64), stack])))
}

/// `$.stackNow()`: the lines of the active calls of scripts, for `console.trace`.
fn stack_now(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    let text: String = vm.current_stack().lines().filter(|l| !l.is_empty() && !l.ends_with("<anonymous>") && !l.ends_with("<anonymous>)")).map(|l| format!("\n{l}")).collect();
    Ok(vm.str(&text))
}

/// `$.compileAt(text, element)`: compile the text of an event handler attribute as a script of the document
/// that starts at the line of the element. The errors of the handler then have the line of the element.
fn compile_at(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let text = string(vm, arg(args, 0))?;
    let line = crate::dom::NodeId::from_value(vm, arg(args, 1)).map_or(0, |n| vm.source_line(n));
    let url = core(vm).map(|c| c.url.clone()).unwrap_or_default();
    vm.eval_script_at(&text, &url, line.saturating_sub(1), 0)
}

/// `$.sourceLine(element)`: the line of the start tag of the element in the text of the document, or 0.
fn source_line(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let line = crate::dom::NodeId::from_value(vm, arg(args, 0)).map_or(0, |n| vm.source_line(n));
    Ok(Value::num(line as f64))
}

/// `$.cssSupports(condition)` and `$.cssSupports(property, value)`: `CSS.supports`.
fn css_supports(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let first = string(vm, arg(args, 0))?;
    let ok = if args.len() >= 2 {
        let value = string(vm, arg(args, 1))?;
        crate::css::sheet::parse_declaration(first.trim(), &value, false).is_some()
    } else {
        // The text is a condition of `@supports`, or one declaration without its parentheses.
        crate::css::sheet::supports_text(&first) || crate::css::sheet::supports_text(&format!("({first})"))
    };
    Ok(Value::bool(ok))
}

/// `$.randomBytes(count)`: an ArrayBuffer with bytes that a script cannot predict.
///
/// The source is `RandomState` of the standard library: the operating system gives its keys, and each number is
/// SipHash of a counter with those keys. The engine has no other source of entropy without a new dependency.
fn random_bytes(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let count = (vm.to_number(arg(args, 0))? as usize).min(65536);
    let state = std::collections::hash_map::RandomState::new();
    let mut bytes = Vec::with_capacity(count + 8);
    let mut counter = 0u64;
    while bytes.len() < count {
        let mut hasher = state.build_hasher();
        hasher.write_u64(counter);
        bytes.extend_from_slice(&hasher.finish().to_le_bytes());
        counter += 1;
    }
    bytes.truncate(count);
    vm.new_array_buffer(&bytes).map(Value::obj)
}

/// `$.observing(on)`: true while a `ResizeObserver` or an `IntersectionObserver` has a target. The page then calls
/// the observers after each layout.
fn observing(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let on = vm.to_boolean(arg(args, 0));
    if let Some(c) = core(vm) {
        c.observing = on;
    }
    Ok(Value::UNDEFINED)
}

/// `$.image(what, el)`. `load`: a script set the `src` of the image, so the page loads it and sends `load` or
/// `error` to the element. `info`: `[complete, naturalWidth, naturalHeight]`.
fn image(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let what = string(vm, arg(args, 0))?;
    let el = super::this_el(vm, arg(args, 1))?;
    let src = vm.attr(el, "src").unwrap_or("").trim().to_string();
    let Some(c) = core(vm) else { return Ok(Value::UNDEFINED) };
    if what == "load" {
        c.script_image(el, &src);
        return Ok(Value::UNDEFINED);
    }
    let (complete, width, height) = c.image_facts(&src);
    let values = vec![Value::bool(complete), Value::num(width as f64), Value::num(height as f64)];
    Ok(Value::obj(vm.new_array(values)))
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] = &[("image", 2, image), ("scriptError", 5, script_error), ("errorSite", 1, error_site), ("stackNow", 0, stack_now), ("compileAt", 2, compile_at), ("sourceLine", 1, source_line), ("cssSupports", 2, css_supports), ("randomBytes", 1, random_bytes), ("observing", 1, observing)];
    for (name, length, f) in list {
        vm.method(internal, name, *length, *f);
    }
}
