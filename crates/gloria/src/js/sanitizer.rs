//! The native functions of `Sanitizer`, `setHTML`, and `parseHTML`. `sanitizer.js` converts the values of a script, and
//! `crate::sanitizer` has the configuration and the walk.
//!
//! A `Sanitizer` object is a host object with its configuration. Thus the functions know an object of each realm, and a
//! script cannot make one. The bindings give a configuration as an array with one value for each member of
//! `SanitizerConfig`, in the order of the names. A name is `[name, namespace]`, and the empty string is the null namespace.

use super::{arg, node_arg, string, R};
use crate::dom::NodeId;
use crate::sanitizer::{sanitize, Config, Local, Names, DEFAULT};
use gloria_js::heap::{HostObject, Tracer};
use gloria_js::{JsResult, ObjId, Value, Vm};
use std::rc::Rc;

struct Sanitizer {
    config: Rc<Config>,
    bytes: usize,
}

impl HostObject for Sanitizer {
    fn trace(&self, _: &mut Tracer) {}

    fn heap_size(&self) -> usize {
        self.bytes
    }
}

/// The configuration of a call, and if the call is one of the safe methods.
pub(crate) struct Rules {
    config: Option<Rc<Config>>,
    safe: bool,
}

impl Rules {
    /// Reads the arguments `sanitizer` and `safe` of a native function. A safe method without a `Sanitizer` object uses the
    /// default configuration. An unsafe method without one changes nothing.
    pub(crate) fn read(vm: &mut Vm, sanitizer: Value, safe: Value) -> Rules {
        Rules { config: vm.host_data::<Sanitizer>(sanitizer).map(|s| s.config.clone()), safe: vm.to_boolean(safe) }
    }

    pub(crate) fn is_safe(&self) -> bool {
        self.safe
    }

    fn config(&self) -> Option<&Config> {
        self.config.as_deref().or_else(|| self.safe.then(|| &*DEFAULT))
    }

    /// True if the parser makes declarative shadow roots.
    pub(crate) fn shadow_roots(&self) -> bool {
        self.config().is_none_or(|c| c.shadow_roots(self.safe))
    }

    /// Applies the configuration to a new fragment.
    pub(crate) fn apply(&self, vm: &mut Vm, root: NodeId) -> JsResult<()> {
        match self.config() {
            Some(config) => sanitize(vm, root, config, self.safe),
            None => Ok(()),
        }
    }
}

// ---- The conversion of a configuration ----

/// The texts of `[name, namespace, …]`, and the array.
fn name_of(vm: &mut Vm, v: Value) -> JsResult<(String, String, Vec<Value>)> {
    let parts = vm.array_elems(v);
    Ok((string(vm, arg(&parts, 0))?, string(vm, arg(&parts, 1))?, parts))
}

/// A list of names, or `None` for `undefined`. With `once`, a name that is in the list two times gives an error.
fn names_of(vm: &mut Vm, v: Value, once: bool) -> JsResult<Option<Names<()>>> {
    if v.is_undefined() {
        return Ok(None);
    }
    let mut out = Names::default();
    for item in vm.array_elems(v) {
        vm.tick(1)?;
        let (name, ns, _) = name_of(vm, item)?;
        if !out.insert(&ns, &name, ()) && once {
            return invalid(vm);
        }
    }
    Ok(Some(out))
}

fn local_of(vm: &mut Vm, parts: &[Value], once: bool) -> JsResult<Local> {
    Ok(Local { attributes: names_of(vm, arg(parts, 2), once)?, remove: names_of(vm, arg(parts, 3), once)? })
}

fn invalid<T>(vm: &mut Vm) -> JsResult<T> {
    vm.type_err("The configuration of the sanitizer is not valid")
}

fn config_of(vm: &mut Vm, v: Value, allow: bool) -> JsResult<Config> {
    let parts = vm.array_elems(v);
    let flag = |vm: &mut Vm, i: usize| Some(arg(&parts, i)).filter(|v| !v.is_undefined()).map(|v| vm.to_boolean(v));
    let mut config = Config { comments: flag(vm, 1), data: flag(vm, 2), urls: flag(vm, 4), ..Config::default() };
    if !arg(&parts, 3).is_undefined() {
        let mut elements = Names::default();
        for item in vm.array_elems(arg(&parts, 3)) {
            vm.tick(1)?;
            let (name, ns, item) = name_of(vm, item)?;
            let local = local_of(vm, &item, true)?;
            if !elements.insert(&ns, &name, local) {
                return invalid(vm);
            }
        }
        config.elements = Some(elements);
    }
    config.attributes = names_of(vm, arg(&parts, 0), true)?;
    config.instructions = names_of(vm, arg(&parts, 5), true)?;
    config.remove_attributes = names_of(vm, arg(&parts, 6), true)?;
    config.remove_elements = names_of(vm, arg(&parts, 7), true)?;
    config.remove_instructions = names_of(vm, arg(&parts, 8), true)?;
    config.replace = names_of(vm, arg(&parts, 9), true)?;
    match config.complete(allow) {
        Some(config) => Ok(config),
        None => invalid(vm),
    }
}

/// `$.sanitizerMake(parts, allow, prototype)`: a new `Sanitizer` object. `null` is the default configuration. `allow`: see
/// `Config::complete`.
fn make(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let config = if arg(args, 0).is_null() {
        DEFAULT.clone()
    } else {
        let allow = vm.to_boolean(arg(args, 1));
        config_of(vm, arg(args, 0), allow)?
    };
    let Some(proto) = arg(args, 2).as_obj() else { return vm.type_err("The argument is not an object") };
    let bytes = config.bytes();
    vm.heap_room(bytes, "The configuration of the sanitizer is too large")?;
    Ok(Value::obj(vm.new_host_object(proto, Box::new(Sanitizer { config: Rc::new(config), bytes }))))
}

/// `$.isSanitizer(value)`.
fn is_sanitizer(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    Ok(Value::bool(vm.host_data::<Sanitizer>(arg(args, 0)).is_some()))
}

fn this_config(vm: &mut Vm, v: Value) -> JsResult<Rc<Config>> {
    match vm.host_data::<Sanitizer>(v).map(|s| s.config.clone()) {
        Some(config) => Ok(config),
        None => vm.type_err("Illegal invocation"),
    }
}

fn name_array(vm: &mut Vm, list: &Option<Names<()>>) -> Value {
    let Some(list) = list else { return Value::UNDEFINED };
    let mut out = Vec::new();
    for (ns, name, _) in list.iter() {
        let parts = vec![vm.str(name), vm.str(ns)];
        out.push(Value::obj(vm.new_array(parts)));
    }
    Value::obj(vm.new_array(out))
}

/// `$.sanitizerGet(sanitizer)`: the configuration in the form that `$.sanitizerMake` gets.
fn get(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let config = this_config(vm, arg(args, 0))?;
    vm.tick(config.len() as u64)?;
    let flag = |f: Option<bool>| f.map_or(Value::UNDEFINED, Value::bool);
    let elements = match &config.elements {
        None => Value::UNDEFINED,
        Some(elements) => {
            let mut out = Vec::new();
            for (ns, name, local) in elements.iter() {
                let parts = vec![vm.str(name), vm.str(ns), name_array(vm, &local.attributes), name_array(vm, &local.remove)];
                out.push(Value::obj(vm.new_array(parts)));
            }
            Value::obj(vm.new_array(out))
        }
    };
    let parts = vec![
        name_array(vm, &config.attributes),
        flag(config.comments),
        flag(config.data),
        elements,
        flag(config.urls),
        name_array(vm, &config.instructions),
        name_array(vm, &config.remove_attributes),
        name_array(vm, &config.remove_elements),
        name_array(vm, &config.remove_instructions),
        name_array(vm, &config.replace),
    ];
    Ok(Value::obj(vm.new_array(parts)))
}

/// `$.sanitizerChange(sanitizer, method, value)`: one of the methods that change the configuration. Returns true if it
/// changed.
fn change(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let mut config = this_config(vm, arg(args, 0))?;
    let method = string(vm, arg(args, 1))?;
    let value = arg(args, 2);
    let set = |to: &mut Option<bool>, on: bool| to.replace(on) != Some(on);
    // The methods for an attribute examine each element. A call that copies the configuration is work too.
    vm.tick(config.len() as u64 / 8 + 1)?;
    let changed = match &*method {
        "setComments" | "setDataAttributes" | "setJavascriptURLs" => {
            let on = vm.to_boolean(value);
            let config = Rc::make_mut(&mut config);
            set(if method == "setComments" { &mut config.comments } else if method == "setDataAttributes" { &mut config.data } else { &mut config.urls }, on)
        }
        "removeUnsafe" => {
            vm.tick(config.len() as u64 * 8)?;
            Rc::make_mut(&mut config).remove_unsafe()
        }
        _ => {
            let (name, ns, parts) = name_of(vm, value)?;
            let local = local_of(vm, &parts, false)?;
            let config = Rc::make_mut(&mut config);
            match &*method {
                "allowElement" => config.allow_element(&ns, &name, local),
                "removeElement" => config.remove_element(&ns, &name),
                "replaceElementWithChildren" => config.replace_element(&ns, &name),
                "allowAttribute" => config.allow_attribute(&ns, &name),
                "removeAttribute" => config.remove_attribute(&ns, &name),
                "allowProcessingInstruction" => config.allow_instruction(&name),
                _ => config.remove_instruction(&name),
            }
        }
    };
    let bytes = config.bytes();
    let before = vm.host_data::<Sanitizer>(arg(args, 0)).map_or(0, |s| s.bytes);
    if bytes > before {
        vm.heap_room(bytes - before, "The configuration of the sanitizer is too large")?;
        vm.note_host_bytes(bytes - before);
    }
    if let Some(s) = vm.host_data_mut::<Sanitizer>(arg(args, 0)) {
        *s = Sanitizer { config, bytes };
    }
    Ok(Value::bool(changed))
}

/// `$.setHTML(node, text, sanitizer, safe)`: `setHTML` and `setHTMLUnsafe`. It is the setter of `innerHTML`, but a
/// `template` element with `shadowrootmode` makes a shadow root, and the sanitizer changes the fragment before its nodes
/// go into the tree.
fn set_html(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    use crate::dom::DomTree;
    let n = node_arg(vm, arg(args, 0))?;
    let text = string(vm, arg(args, 1))?;
    let rules = Rules::read(vm, arg(args, 2), arg(args, 3));
    if rules.is_safe() && vm.element(n).is_some_and(|e| &*e.name.local == "script" && (e.name.ns == html5ever::ns!(html) || e.name.ns == html5ever::ns!(svg))) {
        return Ok(Value::UNDEFINED);
    }
    let context = vm.shadow_host(n).unwrap_or(n);
    let notes = crate::media::note_count(vm, context);
    let fragment = crate::html::parse_fragment_with(vm, context, &text, true, rules.shadow_roots());
    rules.apply(vm, fragment)?;
    crate::media::forget_removed(vm, notes, fragment);
    super::node::stop_scripts(vm, fragment);
    // After the sanitizer: an image that it removed must not load.
    if !vm.is_html(context, "template") {
        super::node::load_images(vm, fragment);
    }
    let target = vm.template_contents(n).unwrap_or(n);
    super::node::replace_all(vm, target, Some(fragment))?;
    Ok(Value::UNDEFINED)
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let functions: &[super::Method] =
        &[("sanitizerMake", 3, make), ("isSanitizer", 1, is_sanitizer), ("sanitizerGet", 1, get), ("sanitizerChange", 3, change), ("setHTML", 4, set_html)];
    super::define(vm, internal, functions, &[]);
}
