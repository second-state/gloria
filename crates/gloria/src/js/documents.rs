//! The native functions of `documents.js`: the documents that a script makes (`DOMParser`,
//! `document.implementation`, `responseXML`), the move of a node from one document to another, the XML
//! serializer, and the box of a text node for `Range`.

use super::node::{remove_node, set_slot, SLOT_STARTED};
use super::{arg, dom_err, node_arg, string, with_core, R};
use crate::dom::{DomTree, NodeId, NodeKind};
use crate::geom::Rect;

use gloria_js::{JsResult, ObjId, Value, Vm};

fn doc_arg(vm: &mut Vm, v: Value) -> JsResult<NodeId> {
    match NodeId::from_value(vm, v).filter(|n| vm.kind(*n) == NodeKind::Document) {
        Some(n) => Ok(n),
        None => vm.type_err("The argument is not a Document"),
    }
}

/// `$.createDocument(html, contentType)`: an empty document that the page does not show.
fn create_document(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let html = vm.to_boolean(arg(args, 0));
    let content_type = string(vm, arg(args, 1))?;
    Ok(vm.create_document(html, &content_type).value())
}

/// `$.parseDocument(text, contentType, shadow, sanitizer, safe)`: a document from HTML text or from XML text. No script of the
/// text runs. With `shadow`, a `template` element with `shadowrootmode` makes a shadow root, and the
/// sanitizer changes the tree (`parseHTML`, `parseHTMLUnsafe`).
/// XML text that is not well-formed gives `[document, message]`: the document has the `parsererror` element.
fn parse_document(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let text = string(vm, arg(args, 0))?;
    let content_type = string(vm, arg(args, 1))?;
    let html = content_type == "text/html";
    let doc = vm.create_document(html, &content_type);
    let mut error = Value::NULL;
    if html {
        if vm.to_boolean(arg(args, 2)) {
            let rules = super::sanitizer::Rules::read(vm, arg(args, 3), arg(args, 4));
            crate::html::parse_into_with(&text, vm, doc, rules.shadow_roots());
            // The walk is fast in a fragment: the nodes have no place in the tables of a document.
            let part = vm.create_fragment_in(doc);
            while let Some(child) = vm.first_child(doc) {
                vm.append_child(part, child);
            }
            rules.apply(vm, part)?;
            while let Some(child) = vm.first_child(part) {
                vm.append_child(doc, child);
            }
        } else {
            crate::html::parse_into(&text, vm, doc);
        }
    } else if let Err(e) = crate::xml::parse_or_error_document(vm, doc, &text) {
        error = vm.str(&e.message);
    }
    // A script of this document does not run when a script moves it into the document of the page.
    for s in vm.composed_descendants(doc) {
        if vm.is_html(s, "script") {
            set_slot(vm, s.value(), SLOT_STARTED, Value::TRUE);
        }
    }
    Ok(Value::obj(vm.new_array(vec![doc.value(), error])))
}

/// `$.serializeXml(node)`.
fn serialize_xml(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let n = node_arg(vm, arg(args, 0))?;
    let mut out = String::new();
    // `XMLSerializer` does not require well-formed XML, so the serializer gives no error.
    let _ = crate::xml::serialize(vm, n, false, &mut out);
    Ok(vm.str(&out))
}

/// `$.serializeDocument(document)`: the text of the fragment serializing algorithm for the document with "require
/// well-formed" false, and true for an HTML document (XHR, "send()").
fn serialize_document(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let doc = doc_arg(vm, arg(args, 0))?;
    let html = vm.doc_data(doc).html;
    let mut out = String::new();
    if html {
        crate::html::serialize_children(vm, doc, &mut out);
    } else {
        // Without "require well-formed" the serializer gives no error.
        let _ = crate::xml::serialize(vm, doc, false, &mut out);
    }
    let text = vm.str(&out);
    Ok(Value::obj(vm.new_array(vec![text, Value::bool(html)])))
}

/// `$.importNode(document, node, deep)`: a copy of the node that the document owns.
fn import_node(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let doc = doc_arg(vm, arg(args, 0))?;
    if super::collections::attr_data(vm, arg(args, 1)).is_some() {
        return Ok(super::collections::clone_attr(vm, arg(args, 1), doc));
    }
    let n = node_arg(vm, arg(args, 1))?;
    if vm.kind(n) == NodeKind::Document {
        return dom_err(vm, "NotSupportedError", "A document cannot be imported");
    }
    let deep = vm.to_boolean(arg(args, 2));
    let copy = vm.clone_node_in(n, deep, doc);
    super::node::load_images(vm, copy);
    Ok(copy.value())
}

/// `$.adoptNode(document, node)`: removes the node from its parent and gives it to the document.
fn adopt_node(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let doc = doc_arg(vm, arg(args, 0))?;
    if super::collections::attr_data(vm, arg(args, 1)).is_some() {
        super::collections::adopt_attr(vm, arg(args, 1), doc);
        return Ok(arg(args, 1));
    }
    let n = node_arg(vm, arg(args, 1))?;
    if vm.kind(n) == NodeKind::Document {
        return dom_err(vm, "NotSupportedError", "A document cannot be adopted");
    }
    let old = vm.document_of(n);
    remove_node(vm, n)?;
    vm.adopt(n, doc);
    super::node::adopted(vm, n, old, doc)?;
    Ok(n.value())
}

/// `$.createDoctype(document, name, publicId, systemId)`.
fn create_doctype(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let doc = doc_arg(vm, arg(args, 0))?;
    let name = string(vm, arg(args, 1))?;
    let public_id = string(vm, arg(args, 2))?;
    let system_id = string(vm, arg(args, 3))?;
    Ok(vm.create_doctype_in(doc, &name, &public_id, &system_id).value())
}

/// `$.doctypeIds(doctype)`: `[publicId, systemId]`.
fn doctype_ids(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let n = node_arg(vm, arg(args, 0))?;
    let (public_id, system_id) = vm.doctype(n).map(|d| (d.1.to_string(), d.2.to_string())).unwrap_or_default();
    let values = vec![vm.str(&public_id), vm.str(&system_id)];
    Ok(Value::obj(vm.new_array(values)))
}

/// `$.isShown(document)`: true for the document of the page.
fn is_shown(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let doc = doc_arg(vm, arg(args, 0))?;
    Ok(Value::bool(vm.doc_data(doc).shown))
}

/// `$.customDefined(element)`: the custom element has its definition. The selector `:defined` reads this state.
fn custom_defined(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let el = super::this_el(vm, arg(args, 0))?;
    vm.set_state(el, crate::dom::ElementState::CUSTOM_DEFINED, true);
    Ok(Value::UNDEFINED)
}

/// `$.isValue(element)`: the "is value" of the element, or null.
fn is_value(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let el = super::this_el(vm, arg(args, 0))?;
    let value = crate::dom::is_value(vm, el).map(str::to_string);
    Ok(super::opt_str(vm, value.as_deref()))
}

/// `$.setIsValue(element, value)`: gives an element that `createElement` made its "is value".
fn set_is_value(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let el = super::this_el(vm, arg(args, 0))?;
    let value = string(vm, arg(args, 1))?;
    crate::dom::set_is_value(vm, el, &value);
    Ok(Value::UNDEFINED)
}

/// `$.htmlInterface(localName)`: the name of the interface of the HTML element with the local name.
fn html_interface(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let name = string(vm, arg(args, 0))?;
    Ok(vm.str(super::interface_name(&name)))
}

/// `$.piTarget(node)`.
fn pi_target(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let n = node_arg(vm, arg(args, 0))?;
    let target = vm.pi_target(n).unwrap_or("").to_string();
    Ok(vm.str(&target))
}

/// `$.textRects(text, from, to)`: the rectangles of the fragments of a part of a text node, as `$.rects` gives
/// them. A part without characters has one rectangle without a width.
fn text_rects(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let n = node_arg(vm, arg(args, 0))?;
    let (from, to) = (vm.to_number(arg(args, 1))? as usize, vm.to_number(arg(args, 2))? as usize);
    let Some(text) = vm.text(n).filter(|_| vm.is_connected(n)) else { return super::window::rect_list(vm, Vec::new()) };
    let part = (super::window::from_utf16(text, from), super::window::from_utf16(text, to));
    let full = part == (0, text.len()) && part.1 != 0;
    let (list, scroll, sticky) = with_core(vm, |vm, c| {
        c.update_layout(vm);
        let sticky = c.update_sticky(vm);
        let list: Vec<Rect> = if full {
            c.boxes(vm).map(|b| b.text(n).collect()).unwrap_or_default()
        } else if let Some(root) = c.current_fragment(vm) {
            let map = crate::editing::geom::Map::build(vm, root, c.scroll);
            map.text_parts(vm, c.hosts.text.get_mut().as_mut(), n, part)
        } else {
            Vec::new()
        };
        (list, c.scroll, sticky)
    })
    .unwrap_or_default();
    // The scroll offsets and the transforms of the boxes around the text, as for the box of an element. The
    // rectangles of the map have the scroll offsets already.
    let place = super::window::place(vm, n, scroll, &sticky)?;
    let shift = vm.flat_parent_element(n).and_then(|p| sticky.get(&p)).copied().unwrap_or_default();
    let offset = if full { (shift.x - place.scroll.x, shift.y - place.scroll.y) } else { (0.0, 0.0) };
    super::window::rect_list(vm, list.into_iter().map(|r| place.bounds(r.translate(offset.0, offset.1))).collect())
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] = &[
        ("createDocument", 2, create_document),
        ("parseDocument", 2, parse_document),
        ("serializeXml", 1, serialize_xml),
        ("serializeDocument", 1, serialize_document),
        ("importNode", 3, import_node),
        ("adoptNode", 2, adopt_node),
        ("createDoctype", 4, create_doctype),
        ("doctypeIds", 1, doctype_ids),
        ("isShown", 1, is_shown),
        ("customDefined", 1, custom_defined),
        ("isValue", 1, is_value),
        ("setIsValue", 2, set_is_value),
        ("htmlInterface", 1, html_interface),
        ("piTarget", 1, pi_target),
        ("textRects", 3, text_rects),
    ];
    for (name, length, func) in list {
        vm.method(internal, name, *length, *func);
    }
}
