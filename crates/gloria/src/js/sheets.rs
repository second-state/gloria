//! The texts of the rules of a style sheet that a script changed (`js/globals.js`, "The style sheets of the
//! elements"). The bindings keep the rule objects in an array, and Rust keeps the text of each rule at the same index.
//! Thus `insertRule` gives Rust one text, not the text of the sheet: the libraries that write CSS from scripts call
//! it for each rule.

use super::{arg, string, R};
use gloria_js::heap::{HostObject, ObjectKind, Tracer};
use gloria_js::{ObjId, Value, Vm};
use std::cell::RefCell;
use std::rc::Rc;

/// The sheet object, the elements, and the documents and shadow roots that adopt the sheet share one list.
pub(crate) type SharedRules = Rc<RuleTexts>;

#[derive(Debug, Default)]
pub(crate) struct RuleTexts(RefCell<State>);

#[derive(Debug, Default)]
struct State {
    texts: Vec<Rc<str>>,
    bytes: usize,
    /// The number of changes.
    version: u64,
    /// The text of all rules, since the last change.
    joined: Option<Rc<str>>,
}

impl RuleTexts {
    pub(crate) fn text(&self) -> Rc<str> {
        let state = &mut *self.0.borrow_mut();
        if state.joined.is_none() {
            crate::work::items(state.texts.len() as u64);
            state.joined = Some(Rc::from(state.texts.join("\n")));
        }
        state.joined.clone().expect("the text is there")
    }

    pub(crate) fn version(&self) -> u64 {
        self.0.borrow().version
    }

    fn len(&self) -> usize {
        self.0.borrow().texts.len()
    }

    fn splice(&self, at: usize, del: usize, new: Vec<Rc<str>>) {
        let state = &mut *self.0.borrow_mut();
        crate::work::items((new.len() + del) as u64);
        let added: usize = new.iter().map(|t| t.len()).sum();
        let removed: usize = state.texts.splice(at..at + del, new).map(|t| t.len()).sum();
        state.bytes = state.bytes + added - removed;
        state.version += 1;
        state.joined = None;
    }
}

struct Handle(SharedRules);

impl HostObject for Handle {
    fn trace(&self, _: &mut Tracer) {}
    fn heap_size(&self) -> usize {
        let state = self.0 .0.borrow();
        std::mem::size_of::<State>() + state.texts.capacity() * std::mem::size_of::<Rc<str>>() + state.texts.len() * 32 + state.bytes + state.joined.as_ref().map_or(0, |t| t.len())
    }
}

/// The list of a handle that `$.ruleTexts` gave.
pub(crate) fn rules_of(vm: &Vm, v: Value) -> Option<SharedRules> {
    vm.host_data::<Handle>(v).map(|h| h.0.clone())
}

/// The text of a rule. A change of a nested rule gives the text of each rule around it again, so its bytes are steps.
fn text_arg(vm: &mut Vm, v: Value) -> Result<Rc<str>, Value> {
    let text = string(vm, v)?;
    vm.tick(text.len() as u64 / 16 + 1)?;
    Ok(Rc::from(text))
}

fn rules_arg(vm: &mut Vm, v: Value) -> Result<SharedRules, Value> {
    match rules_of(vm, v) {
        Some(rules) => Ok(rules),
        None => vm.type_err("The argument is not a list of rule texts"),
    }
}

/// `$.ruleTexts(texts)`: a list with the texts of an array.
fn rule_texts(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let mut texts = Vec::new();
    for v in vm.array_elems(arg(args, 0)) {
        texts.push(text_arg(vm, v)?);
    }
    let rules = SharedRules::default();
    rules.splice(0, 0, texts);
    let proto = vm.realm.object_proto;
    Ok(Value::obj(vm.new_host_object(proto, Box::new(Handle(rules)))))
}

/// The number of elements of an array without holes at its end that this code can change, or `None`.
fn plain_len(vm: &Vm, list: ObjId) -> Option<usize> {
    let o = vm.heap.obj(list);
    match &o.kind {
        ObjectKind::Array(a) if o.extensible && a.length_writable && a.length as usize == a.elems.len() => Some(a.elems.len()),
        _ => None,
    }
}

/// `$.ruleSplice(texts, rules, index, remove, rule, text)`: removes `remove` rules at the index of the array `rules`
/// and of the list, and inserts `rule` with its text there if `text` is a string. The work does not grow with the
/// number of rules, as the work of `splice` does. Returns false without a change if the two do not have the same length: a
/// script changed the array.
fn rule_splice(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let rules = rules_arg(vm, arg(args, 0))?;
    let (at, del) = (vm.to_number(arg(args, 2))? as usize, vm.to_number(arg(args, 3))? as usize);
    let text = if arg(args, 5).is_undefined() { None } else { Some(text_arg(vm, arg(args, 5))?) };
    let Some(list) = arg(args, 1).as_obj().filter(|o| plain_len(vm, *o) == Some(rules.len())) else { return Ok(Value::FALSE) };
    if at + del > rules.len() {
        return Ok(Value::FALSE);
    }
    vm.tick(1 + (rules.len() - at) as u64 / 64)?;
    let mut grown = 0;
    if let ObjectKind::Array(a) = &mut vm.heap.obj_mut(list).kind {
        let before = a.elems.capacity();
        a.elems.splice(at..at + del, text.iter().map(|_| arg(args, 4)));
        a.length = a.elems.len() as u32;
        grown = (a.elems.capacity() - before) * 8;
    }
    vm.heap.charge(grown + text.as_ref().map_or(0, |t: &Rc<str>| t.len() + 48));
    rules.splice(at, del, text.into_iter().collect());
    Ok(Value::TRUE)
}

/// `$.ruleText(texts, rules, rule, text)`: gives a rule of the array a new text. Returns false if the array does not
/// have the rule, or if a script changed the array.
fn rule_text(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let rules = rules_arg(vm, arg(args, 0))?;
    let text = text_arg(vm, arg(args, 3))?;
    let Some(list) = arg(args, 1).as_obj().filter(|o| plain_len(vm, *o) == Some(rules.len())) else { return Ok(Value::FALSE) };
    vm.tick(1 + rules.len() as u64 / 64)?;
    let ObjectKind::Array(a) = &vm.heap.obj(list).kind else { return Ok(Value::FALSE) };
    let Some(at) = a.elems.iter().position(|v| *v == arg(args, 2)) else { return Ok(Value::FALSE) };
    vm.heap.charge(text.len() + 48);
    rules.splice(at, 1, vec![text]);
    Ok(Value::TRUE)
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    vm.method(internal, "ruleTexts", 1, rule_texts);
    vm.method(internal, "ruleSplice", 6, rule_splice);
    vm.method(internal, "ruleText", 4, rule_text);
}
