//! The native functions of the XPath interfaces (`xpath.js`, `crate::xpath`).

use super::collections::{attr_data, attr_object};
use super::{arg, dom_err, node_arg, string, R};
use crate::dom::{DomTree, NodeKind};
use crate::xpath::eval::{Context, Eval, Item, Val};
use crate::xpath::{parse, Error, Parsed, Type};
use gloria_js::heap::{HostObject, Tracer};
use gloria_js::{ObjId, Value, Vm};
use std::rc::Rc;

/// The data of an `XPathExpression`.
struct Expression(Rc<Parsed>);

impl HostObject for Expression {
    fn trace(&self, _: &mut Tracer) {}

    fn heap_size(&self) -> usize {
        self.0.bytes
    }
}

/// `$.xpathParse(text)`: `[expression, prefix, ...]`.
fn xpath_parse(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let text = string(vm, arg(args, 0))?;
    vm.tick(text.len() as u64 / 4 + 1)?;
    let parsed = match parse(&text) {
        Ok(p) => p,
        Err(Error::Syntax(at)) => {
            let at = text[..at].chars().count();
            return dom_err(vm, "SyntaxError", &format!("The XPath expression has an error at character {}", at + 1));
        }
        Err(Error::TooLarge) => return vm.range_err("The XPath expression is too long or nests too deep"),
    };
    vm.heap_room(parsed.bytes, "The XPath expression needs too much memory")?;
    let prefixes: Vec<Value> = parsed.prefixes.iter().map(|p| vm.str(p)).collect();
    let proto = vm.realm.object_proto;
    let mut out = vec![Value::obj(vm.new_host_object(proto, Box::new(Expression(Rc::new(parsed)))))];
    out.extend(prefixes);
    Ok(Value::obj(vm.new_array(out)))
}

/// The types of `XPathResult`.
const NUMBER: i32 = 1;
const STRING: i32 = 2;
const BOOLEAN: i32 = 3;
const UNORDERED_ITERATOR: i32 = 4;
const ANY_UNORDERED: i32 = 8;
const FIRST_ORDERED: i32 = 9;

/// `$.xpathEval(expression, namespaces, node, type)`: `[type, value, document]`. The value of a node set is an array of nodes.
/// For the types with one node, the array has at most one. The document is null if the result is not an iterator.
fn xpath_eval(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let Some(parsed) = vm.host_data::<Expression>(arg(args, 0)).map(|e| e.0.clone()) else { return vm.type_err("Illegal invocation") };
    let mut namespaces = Vec::new();
    for v in vm.array_elems(arg(args, 1)) {
        let text = string(vm, v)?;
        vm.tick(text.len() as u64 / super::BYTES_PER_STEP)?;
        namespaces.push(html5ever::Namespace::from(text));
    }
    let target = arg(args, 2);
    let item = match attr_data(vm, target).map(|a| (a.element(vm), a.ns().to_string(), a.local().to_string())) {
        Some((el, ns, local)) => {
            let place = el.and_then(|el| {
                let at = vm.element(el)?.attrs.iter().position(|a| *a.name.ns == *ns && *a.name.local == *local)?;
                Some(Item { node: el, attr: at as u32 + 1 })
            });
            // An attribute without an element is in no tree. The data model of XPath has no such node.
            let Some(item) = place else { return dom_err(vm, "NotSupportedError", "The attribute has no element") };
            item
        }
        None => Item::node(node_arg(vm, target)?),
    };
    if item.attr == 0 && matches!(vm.kind(item.node), NodeKind::Fragment | NodeKind::Doctype) {
        return dom_err(vm, "NotSupportedError", "The node cannot be the context of an XPath expression");
    }
    let wanted = vm.to_int32(arg(args, 3))?;
    let natural = match parsed.expr.kind() {
        Type::Number => NUMBER,
        Type::String => STRING,
        Type::Boolean => BOOLEAN,
        Type::Nodes => UNORDERED_ITERATOR,
    };
    let kind = if (1..=9).contains(&wanted) { wanted } else { natural };
    if kind >= UNORDERED_ITERATOR && natural != UNORDERED_ITERATOR {
        return vm.type_err("The value of the XPath expression is not a node set");
    }
    let mut eval = Eval::new(vm, &namespaces);
    let mut value = eval.eval(&parsed.expr, Context { item, position: 1, size: 1 })?;
    value = match kind {
        NUMBER => Val::Number(eval.number(value)?),
        STRING => Val::String(eval.string(value)?),
        BOOLEAN => Val::Boolean(eval.boolean(&value)),
        _ => value,
    };
    eval.finish()?;
    let value = match value {
        Val::Number(n) => Value::num(n),
        Val::Boolean(b) => Value::bool(b),
        Val::String(s) => {
            vm.check_str_len(s.len())?;
            vm.str(&s)
        }
        Val::Nodes(mut list) => {
            if matches!(kind, ANY_UNORDERED | FIRST_ORDERED) {
                list.truncate(1);
            }
            vm.heap_room(list.len() * std::mem::size_of::<Value>(), "The result of the XPath expression is too large")?;
            let mut out = Vec::with_capacity(list.len());
            for item in list {
                out.push(if item.attr == 0 { item.node.value() } else { attribute(vm, item)? });
            }
            Value::obj(vm.new_array(out))
        }
    };
    // An iterator ends when the document changes.
    let document = if matches!(kind, 4 | 5) { vm.document_of(item.node).value() } else { Value::NULL };
    Ok(Value::obj(vm.new_array(vec![Value::int(kind), value, document])))
}

/// The `Attr` object of an item.
fn attribute(vm: &mut Vm, item: Item) -> R {
    // The search for the object of an attribute reads the list of the objects of the element.
    vm.tick(u64::from(item.attr) + 4)?;
    let Some(a) = vm.element(item.node).and_then(|e| e.attrs.get(item.attr as usize - 1)) else { return Ok(Value::NULL) };
    let (ns, local) = (a.name.ns.to_string(), a.name.local.to_string());
    Ok(attr_object(vm, item.node.value(), &ns, &local))
}

/// `$.treeChanges(document)`: the number of the changes of the nodes, attributes, and texts of a document.
fn tree_changes(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let n = node_arg(vm, arg(args, 0))?;
    let document = vm.document_of(n);
    Ok(Value::num(vm.doc_data(document).tree_changes as f64))
}

pub(super) fn install_internal(vm: &mut Vm, internal: ObjId) {
    vm.method(internal, "xpathParse", 1, xpath_parse);
    vm.method(internal, "xpathEval", 4, xpath_eval);
    vm.method(internal, "treeChanges", 1, tree_changes);
}
