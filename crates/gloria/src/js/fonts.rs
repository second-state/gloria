//! The native functions of the CSS Font Loading API (`fonts.js`): `FontFace` and `document.fonts`.
//!
//! A face is a face of `crate::font::FontSet` of the document of the caller. The `FontFace` object of a script
//! holds a handle (`FaceHandle`) that only `fonts.js` has: the face lives while the handle lives, and the bytes
//! that a script gave for the face count in the Blob budget of the page while the handle lives. Rust takes the
//! document from the caller (`page::Core`), and it checks that a handle belongs to that document. A face of a
//! rule has no handle: the bindings name it with its number, and Rust finds the number only among the faces of
//! the rules of the document of the caller.

use super::{arg, core, string, with_core, R};
use crate::budget::Charge;
use crate::css::font_face::{valid_descriptor, FontFaceRule, SCRIPT_DESCRIPTORS};
use crate::font::{FaceId, FaceStatus};
use crate::page::{Core, LogLevel, Phase};
use gloria_js::heap::{HostObject, Tracer};
use gloria_js::{JsResult, ObjId, Value, Vm};
use std::rc::Rc;

/// The handle of the face of a `FontFace` object of a script.
struct FaceHandle {
    doc: u64,
    id: FaceId,
    /// The face of the document is alive while this token is (`FontSet::add_script_face`).
    _token: Rc<()>,
    /// The bytes of the face in the Blob budget of the page, while the host has its font.
    _charges: Vec<Charge>,
}

impl HostObject for FaceHandle {
    fn trace(&self, _: &mut Tracer) {}
}

fn status_value(status: Option<FaceStatus>) -> Value {
    Value::int(status.unwrap_or(FaceStatus::Error) as i32)
}

/// The number of the face of a handle of the document of the caller.
fn handle(vm: &mut Vm, v: Value) -> JsResult<FaceId> {
    let found = vm.host_data::<FaceHandle>(v).map(|h| (h.doc, h.id));
    match (found, core(vm).map(|c| c.doc_id)) {
        (Some((doc, id)), Some(now)) if doc == now => Ok(id),
        _ => vm.type_err("The face is not a face of this document"),
    }
}

/// The name of the descriptor of `@font-face` for an attribute of `FontFace`. `None` for `family`.
fn descriptor_name(attribute: &str) -> Option<&'static str> {
    SCRIPT_DESCRIPTORS.iter().find(|(a, _)| *a == attribute).map(|(_, d)| *d)
}

/// Makes the style and the layout current: the faces of the rules then follow the sheets of the document. The
/// global scope of a worker has no document: its set has only the faces of its scripts.
fn current(vm: &mut Vm) {
    if core(vm).is_some_and(|c| c.worker_id != 0) {
        return;
    }
    with_core(vm, |vm, core| core.update_layout(vm));
}

/// `$.fontNew(family, source, bytes, values)`: the face of a new `FontFace` object. `source` is the text of a
/// `url()` list, or `null` if `bytes` (an ArrayBuffer) has the font. `values` has the values of the descriptors in
/// the order of `SCRIPT_DESCRIPTORS`. The result is `[handle, number, status]`, or `null` if a value does not
/// match its grammar. A RangeError: the document has too many faces, or the page has no memory for the bytes.
fn font_new(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let family = string(vm, arg(args, 0))?;
    let source = match arg(args, 1) {
        v if v.is_null() => None,
        v => Some(string(vm, v)?),
    };
    let bytes = match arg(args, 2) {
        v if v.is_null() => None,
        v => Some(super::net::buffer_len(vm, v)),
    };
    let list = super::net::list(vm, arg(args, 3))?;
    let mut descriptors = Vec::with_capacity(SCRIPT_DESCRIPTORS.len());
    for ((_, name), value) in SCRIPT_DESCRIPTORS.iter().zip(list) {
        descriptors.push((*name, string(vm, value)?));
    }
    let Ok(mut rule) = FontFaceRule::for_script(&family, source.as_deref().filter(|_| bytes.is_none()), &descriptors) else { return Ok(Value::NULL) };
    // The host parses the bytes: the work counts as steps of the task.
    vm.tick(bytes.unwrap_or(0) as u64 / super::BYTES_PER_STEP + 1)?;
    let foreign = super::worker::foreign(vm);
    let Some(c) = core(vm) else { return Ok(Value::NULL) };
    c.fonts_watched = true;
    for source in &mut rule.sources {
        source.url = crate::navigate::resolve(&c.base_url, &source.url);
    }
    // A face whose data is larger than a font file holds no memory: it fails.
    let size = bytes.unwrap_or(0);
    let mut charges = Vec::new();
    if bytes.is_some() && size <= crate::font::MAX_FONT_FILE_BYTES {
        match Charge::take(&c.blob_held, size, foreign) {
            Some(charge) => charges.push(charge),
            None => {
                // The faces that the script dropped give their bytes back at the next collection.
                vm.request_gc();
                return vm.range_err("The page has no memory for the data of the font");
            }
        }
    }
    let token = Rc::new(());
    let Some(id) = c.fonts.add_script_face(rule, &token, &mut c.hosts.text) else {
        vm.request_gc();
        return vm.range_err("The document has too many FontFace objects");
    };
    if bytes.is_some() {
        let data = super::net::buffer_bytes(vm, arg(args, 2));
        let Some(c) = core(vm) else { return Ok(Value::NULL) };
        match c.fonts.load_script_bytes(id, &data, &mut c.hosts.text) {
            Ok(held) if held > size => charges.push(Charge::force(&c.blob_held, held - size, foreign)),
            Ok(_) => {}
            Err(reason) => {
                c.log(LogLevel::Warn, format!("The data of the FontFace of the family \"{family}\" is not a font: {reason}."));
                charges.clear();
            }
        }
    }
    let Some(c) = core(vm) else { return Ok(Value::NULL) };
    let (doc, status) = (c.doc_id, c.fonts.status(id));
    super::net::collect_if_many_blobs(vm, foreign);
    let proto = vm.realm.object_proto;
    let handle = vm.new_host_object(proto, Box::new(FaceHandle { doc, id, _token: token, _charges: charges }));
    Ok(Value::obj(vm.new_array(vec![Value::obj(handle), Value::num(id as f64), status_value(status)])))
}

/// `$.fontLoad(face)`: starts the load of a face that waits. `face` is the handle of a face of a script, or the
/// number of a face of a rule. The result is the status of the face after the call.
fn font_load(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let v = arg(args, 0);
    let id = match v.as_num() {
        Some(n) => {
            let id = n as FaceId;
            if core(vm).is_none_or(|c| c.fonts.is_script_face(id)) {
                return vm.type_err("The number is not the number of a face of a rule");
            }
            id
        }
        None => handle(vm, v)?,
    };
    let Some(c) = core(vm) else { return Ok(status_value(None)) };
    c.fonts_watched = true;
    // The set of the document can switch to `loading`: its event goes out at the next `pump`.
    c.fonts_changed = true;
    c.start_font(id);
    Ok(status_value(c.fonts.status(id)))
}

/// `$.fontMember(handle, member)`: puts the face of a script into the set of the document, or takes it out.
fn font_member(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let id = handle(vm, arg(args, 0))?;
    let member = vm.to_boolean(arg(args, 1));
    if let Some(c) = core(vm) {
        // The state of the set can change: the bindings get the states at the next `pump`.
        c.fonts_changed = true;
        if c.fonts.set_member(id, member, &mut c.hosts.text) {
            // The text can have another font, or it can need the file of the face.
            c.layout_dirty = true;
        }
    }
    Ok(Value::UNDEFINED)
}

/// `$.fontDescriptor(handle, attribute, value)`: sets a descriptor of the face of a script. With `null` for the
/// handle, the function only checks the value. The result is false if the value does not match the grammar of
/// the descriptor.
fn font_descriptor(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let attribute = string(vm, arg(args, 1))?;
    let value = string(vm, arg(args, 2))?;
    let name = descriptor_name(&attribute);
    if arg(args, 0).is_null() {
        return Ok(Value::bool(name.is_none_or(|n| valid_descriptor(n, &value))));
    }
    let id = handle(vm, arg(args, 0))?;
    let Some(c) = core(vm) else { return Ok(Value::TRUE) };
    let Some(mut rule) = c.fonts.script_rule(id).cloned() else { return Ok(Value::TRUE) };
    match name {
        Some(name) => {
            if rule.set_descriptor(name, &value).is_err() {
                return Ok(Value::FALSE);
            }
        }
        None => rule.family = value,
    }
    if c.fonts.set_script_rule(id, rule, &mut c.hosts.text) {
        c.layout_dirty = true;
    }
    Ok(Value::TRUE)
}

/// True if the document is no longer "pending on the environment" (CSS Font Loading, section 2.5): it is complete.
/// The global scope of a worker does not wait for a document.
fn quiet(c: &Core) -> bool {
    c.worker_id != 0 || c.phase == Phase::Complete
}

/// `$.fontStates()`: `[quiet, number, status, number, status, ...]` for each face of the document. `quiet` is true
/// if the document is complete.
fn font_states(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    current(vm);
    let Some(c) = core(vm) else { return Ok(Value::obj(vm.new_array(vec![Value::TRUE]))) };
    c.fonts_watched = true;
    let mut out = vec![Value::bool(quiet(c))];
    for (id, status) in c.fonts.states() {
        out.push(Value::num(id as f64));
        out.push(status_value(Some(status)));
    }
    Ok(Value::obj(vm.new_array(out)))
}

/// `$.fontRules()`: for each face of a rule of the document, in the order of the rules, `[number, status, family,
/// values]`, where `values` has the text of the descriptors in the order of `SCRIPT_DESCRIPTORS`.
fn font_rules(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    current(vm);
    let Some(c) = core(vm) else { return Ok(Value::obj(vm.new_array(Vec::new()))) };
    c.fonts_watched = true;
    let faces: Vec<(FaceId, FaceStatus, String, Vec<String>)> =
        c.fonts.rule_faces().map(|(id, rule, status)| (id, status, rule.family.clone(), SCRIPT_DESCRIPTORS.iter().map(|(_, d)| rule.descriptor_text(d)).collect())).collect();
    let mut out = Vec::with_capacity(faces.len());
    for (id, status, family, values) in faces {
        let family = vm.str(&family);
        let values: Vec<Value> = values.iter().map(|v| vm.str(v)).collect();
        let values = Value::obj(vm.new_array(values));
        out.push(Value::obj(vm.new_array(vec![Value::num(id as f64), status_value(Some(status)), family, values])));
    }
    Ok(Value::obj(vm.new_array(out)))
}

/// `$.fontMatch(font, text)`: the numbers of the faces of the set of the document that a value of the `font`
/// property and a text select, in the order of the set (CSS Font Loading, "find the matching font faces"). `null`:
/// the value is not a value of `font`, or it has a keyword that each property has.
fn font_match(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let font = string(vm, arg(args, 0))?;
    let text = string(vm, arg(args, 1))?;
    vm.tick((font.len() + text.len()) as u64 / super::BYTES_PER_STEP + 1)?;
    let mut parent = crate::style::ComputedStyle::initial();
    parent.font_size = 16.0;
    let ctx = crate::css::values::Ctx { em: 16.0, rem: 16.0, vw: 0.0, vh: 0.0, dark: false };
    let Some(style) = crate::css::cascade::canvas_font(&font, &parent, ctx) else { return Ok(Value::NULL) };
    current(vm);
    let Some(c) = core(vm) else { return Ok(Value::obj(vm.new_array(Vec::new()))) };
    let italic = style.font_style != crate::style::FontStyle::Normal;
    let ids = c.fonts.matching(&style.font_family, style.font_weight, italic, &text);
    let out: Vec<Value> = ids.into_iter().map(|id| Value::num(id as f64)).collect();
    Ok(Value::obj(vm.new_array(out)))
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] = &[
        ("fontNew", 4, font_new),
        ("fontLoad", 1, font_load),
        ("fontMember", 2, font_member),
        ("fontDescriptor", 3, font_descriptor),
        ("fontStates", 0, font_states),
        ("fontRules", 0, font_rules),
        ("fontMatch", 2, font_match),
    ];
    for (name, length, f) in list {
        vm.method(internal, name, *length, *f);
    }
}
