//! The native functions of `globals.js`: the report of a script error, `CSS.supports`, random bytes for `crypto`,
//! and the switch of the observers of the layout.

use std::hash::{BuildHasher, Hasher};

use super::{arg, core, string, R};
use crate::page::LogLevel;
use gloria_js::{ObjId, Value, Vm};

/// `$.scriptError(message, url)`: an error of a script that no code of the page handled. The console log gets the
/// message with the URL, and the host gets `PageEvent::ScriptError`.
fn script_error(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let message = string(vm, arg(args, 0))?;
    let url = string(vm, arg(args, 1))?;
    if let Some(c) = core(vm) {
        c.log(LogLevel::Error, if url.is_empty() { message.clone() } else { format!("{message} ({url})") });
        c.script_errors.push((message, url));
    }
    Ok(Value::UNDEFINED)
}

/// `$.cssSupports(condition)` and `$.cssSupports(property, value)`: `CSS.supports`.
fn css_supports(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let first = string(vm, arg(args, 0))?;
    let ok = if args.len() >= 2 {
        let value = string(vm, arg(args, 1))?;
        crate::css::sheet::supports_declaration(first.trim(), &value)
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

/// `$.image(what, el)`. `load`: a script set the `src` or the `srcset` of the image, so the page loads the source
/// that the element selects and sends `load` or `error` to the element.
/// `info`: `[complete, naturalWidth, naturalHeight, currentSrc]`.
fn image(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let what = string(vm, arg(args, 0))?;
    let el = super::this_el(vm, arg(args, 1))?;
    if what == "load" {
        super::with_core(vm, |vm, c| c.script_image(vm, el));
        return Ok(Value::UNDEFINED);
    }
    let Some((complete, width, height, current)) = super::with_core(vm, |vm, c| c.image_facts(vm, el)) else { return Ok(Value::UNDEFINED) };
    let values = vec![Value::bool(complete), Value::num(width as f64), Value::num(height as f64), vm.str(&current)];
    Ok(Value::obj(vm.new_array(values)))
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] = &[("image", 2, image), ("scriptError", 2, script_error), ("cssSupports", 2, css_supports), ("randomBytes", 1, random_bytes), ("observing", 1, observing)];
    for (name, length, f) in list {
        vm.method(internal, name, *length, *f);
    }
}
