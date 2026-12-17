//! The objects with properties that the host calculates: `NodeList`, `HTMLCollection`, `DOMTokenList`, `NamedNodeMap`,
//! `DOMStringMap`, and `CSSStyleDeclaration`. One host type has all of them: `Collection`.
//!
//! A live collection reads the tree at each access. It keeps no list.

use super::node::{remove_attribute, remove_attribute_ns, set_attribute, set_attribute_ns, SLOT_LIST};
use super::{arg, define, js, js_mut, nv, opt_str, string, this_el, with_core, R};
use crate::css::declarations::{Block, BlockKind};
use crate::css::properties::{canonical_name, longhand_names, standard_name, Prop as CssProp, LOGICAL_LONGHANDS};
use crate::dom::{self, DomTree, NodeId, NodeKind, Table};
use crate::style::{ComputedStyle, LineHeight, Size};
use gloria_js::heap::{CONFIGURABLE, ENUMERABLE, WEC, WRITABLE};
use gloria_js::{HostHooks, HostObject, JsResult, ObjId, Prop, PropKey, Tracer, Value, Vm};
use html5ever::{LocalName, Namespace, Prefix, QualName};
use std::collections::HashMap;

pub(crate) enum Kind {
    /// `childNodes`: a live `NodeList`.
    ChildNodes,
    /// `children`.
    Children,
    /// `getElementsByTagName`.
    Tag(String),
    /// `getElementsByTagNameNS`: the namespace (an empty text for no namespace) and the name.
    TagNs(String, String),
    /// `getElementsByClassName`.
    Class(Vec<String>),
    /// `getElementsByName`: a live `NodeList`.
    Name(String),
    /// The elements of a document that have this name for the window (`named::has_name`).
    WindowNames(String),
    /// `querySelectorAll`: a `NodeList` that does not change.
    Static(Vec<Value>),
    /// `document.forms` and the other lists by element name. With `true`, an element needs an `href` attribute.
    Tags(&'static [&'static str], bool),
    /// `form.elements`.
    FormElements,
    /// `fieldset.elements`: the listed elements below the root.
    Listed,
    /// The controls of a form with a name: the `RadioNodeList` of `form.elements[name]`.
    Controls(String),
    /// `select.options`.
    Options,
    /// `select.selectedOptions`.
    SelectedOptions,
    /// `document.all`: all elements.
    All,
    /// The elements of `document.all` with a name, if there are two or more.
    AllNamed(String),
    /// `document.anchors`: the `a` elements with a `name` attribute.
    Anchors,
    /// The child elements with one of these names: `table.tBodies`, the `rows` of a table section, `row.cells`.
    ChildTags(&'static [&'static str]),
    /// `table.rows`: the rows of the `thead` elements, then the rows of the table and of its `tbody` elements, then
    /// the rows of the `tfoot` elements.
    TableRows,
    /// `classList`: the tokens of an attribute.
    Tokens(&'static str),
    /// `attributes`.
    Attrs,
    /// `dataset`.
    Dataset,
    /// `element.style`.
    Style,
    /// `cssRules`. The root is the array of the bindings with the rules: no script gets the array.
    Rules,
    /// `style` of a style rule. The root is the rule: the bindings keep its text (`hooks.ruleBlock`).
    RuleStyle(BlockKind),
    /// The result of `getComputedStyle`.
    Computed(StyleOf),
}

/// The element or the pseudo-element of a computed style.
#[derive(Clone, PartialEq)]
pub(crate) enum StyleOf {
    Element,
    /// `None`: a pseudo-element whose style the engine does not keep. It has only the inherited values.
    Pseudo(Option<crate::dom::Pseudo>),
    /// A part of a scroll bar.
    Bar(crate::bars::Piece),
    /// `::highlight(name)`.
    Highlight(std::rc::Rc<str>),
    /// The text is not a pseudo-element: the style has no property.
    Nothing,
}

impl StyleOf {
    fn parse(text: &str) -> StyleOf {
        let old = ["before", "after", "first-letter", "first-line"].iter().find(|n| text.eq_ignore_ascii_case(n));
        let old = old.map(|n| format!("::{n}"));
        if old.is_none() && !text.contains(':') {
            return StyleOf::Element;
        }
        if text.ends_with([' ', '\t', '\n', '\r', '\x0C']) {
            return StyleOf::Nothing;
        }
        crate::css::select::parse_pseudo(old.as_deref().unwrap_or(text)).map_or(StyleOf::Nothing, |p| match &p {
            crate::css::select::PseudoElement::Bar(piece) => StyleOf::Bar(*piece),
            crate::css::select::PseudoElement::Highlight(name) => StyleOf::Highlight((*name.0).into()),
            _ => StyleOf::Pseudo(crate::css::select::pseudo_slot(&p)),
        })
    }
}

/// The boxes that give the used values of a computed style.
#[derive(Clone, Copy)]
pub(crate) enum Owner<'a> {
    /// There is no box.
    None,
    Element(NodeId),
    /// The pseudo-element of an element, with this style in its slot.
    Pseudo(NodeId, &'a std::rc::Rc<ComputedStyle>),
}

pub(crate) struct Collection {
    root: Value,
    kind: Kind,
    cache: Cache,
    /// The `RadioNodeList` objects that the `elements` of a form gave (`MAX_RADIOS` at most): a name gives one object.
    radios: Vec<(Box<str>, Value)>,
}

const MAX_RADIOS: usize = 64;

/// The nodes of a live collection that the last reads found: the first nodes of the collection in tree order,
/// or all of them. A script reads `list.length` and `list[i]` in a loop, and each read must not walk the tree.
///
/// The cache is valid only while the version of the tree is `version`. The GC does not trace `list`: while the
/// version is the same, each node is in the tree of the root, and the root keeps it. After a change, no code
/// reads the list, so a node that went out of the tree is free for the GC.
struct Cache {
    /// `DomTree::structure_version` or `DomTree::version` at the time of the walk (`cache_version`).
    version: u64,
    list: Vec<Value>,
    /// True if `list` has all nodes of the collection.
    done: bool,
    /// The places in `list` of its first nodes (`place_of`).
    places: HashMap<NodeId, usize>,
}

impl Cache {
    fn new() -> Cache {
        Cache { version: u64::MAX, list: Vec::new(), done: false, places: HashMap::new() }
    }
}

impl HostObject for Collection {
    fn heap_size(&self) -> usize {
        let kind = match &self.kind {
            Kind::Tag(a) | Kind::Name(a) | Kind::WindowNames(a) | Kind::Controls(a) | Kind::AllNamed(a) => a.len(),
            Kind::Class(names) => names.iter().map(|n| n.len() + std::mem::size_of::<String>()).sum(),
            Kind::TagNs(a, b) => a.len() + b.len(),
            Kind::Static(list) => list.capacity() * std::mem::size_of::<Value>(),
            _ => 0,
        };
        kind + self.cache.places.capacity() * std::mem::size_of::<(NodeId, usize)>() + self.cache.list.capacity() * std::mem::size_of::<Value>() + self.radios.iter().map(|(n, _)| n.len() + std::mem::size_of::<(Box<str>, Value)>()).sum::<usize>()
    }
    fn trace(&self, tracer: &mut Tracer) {
        tracer.mark(self.root);
        for (_, v) in &self.radios {
            tracer.mark(*v);
        }
        if let Kind::Static(list) = &self.kind {
            for v in list {
                tracer.mark(*v);
            }
        }
    }
    fn hooks(&self) -> Option<&'static HostHooks> {
        Some(&HOOKS)
    }
    fn html_dda(&self) -> Option<gloria_js::NativeFn> {
        matches!(self.kind, Kind::All).then_some(all_item)
    }
}

static HOOKS: HostHooks = HostHooks { get_own: Some(get_own), set: Some(set), delete: Some(delete), own_keys: Some(own_keys) };

/// An `Attr` object. An attribute of an element has one object (`attr_object`): its value is in the element.
/// An attribute that no element has (`createAttribute`, or an attribute that its element removed) keeps its
/// value and its node document here.
pub(crate) struct AttrRef {
    /// The element, or null.
    element: Value,
    /// The element finds the attribute by its namespace and its local name. The prefix is a copy of the prefix
    /// in the element (`set_attr_node` changes both).
    local: String,
    namespace: Option<String>,
    prefix: Option<String>,
    /// The value while the element is null.
    value: String,
    /// The node document while the element is null.
    document: Value,
    /// The listeners and the slots of the object: an `Attr` is a `Node`, and thus an `EventTarget`. The slot
    /// `SLOT_CHILD_NODES` has its `childNodes`.
    pub(crate) js: dom::JsData,
}

impl AttrRef {
    /// The element of the attribute, or `None`.
    pub(crate) fn element(&self, vm: &Vm) -> Option<NodeId> {
        NodeId::from_value(vm, self.element)
    }

    pub(crate) fn local(&self) -> &str {
        &self.local
    }

    /// The namespace, or "" for no namespace.
    pub(crate) fn ns(&self) -> &str {
        self.namespace.as_deref().unwrap_or("")
    }

    /// The namespace, the prefix, and the local name for the tree.
    fn qual_name(&self) -> QualName {
        QualName::new(self.prefix.as_deref().map(Prefix::from), Namespace::from(self.ns()), LocalName::from(&*self.local))
    }

    /// The qualified name: `name` and `nodeName`.
    pub(crate) fn qualified_name(&self) -> String {
        match &self.prefix {
            Some(p) => format!("{p}:{}", self.local),
            None => self.local.clone(),
        }
    }
}

impl HostObject for AttrRef {
    fn heap_size(&self) -> usize {
        self.local.capacity()
            + self.value.capacity()
            + self.namespace.as_ref().map_or(0, String::capacity)
            + self.prefix.as_ref().map_or(0, String::capacity)
            + self.js.listeners.capacity() * std::mem::size_of::<dom::Listener>()
            + self.js.slots.capacity() * std::mem::size_of::<Value>()
    }
    fn trace(&self, tracer: &mut Tracer) {
        tracer.mark(self.element);
        tracer.mark(self.document);
        self.js.trace(tracer);
    }
}

/// The data of an `Attr` object, or `None` for another value.
pub(crate) fn attr_data(vm: &Vm, v: Value) -> Option<&AttrRef> {
    vm.host_data::<AttrRef>(v)
}

pub(crate) fn attr_data_mut(vm: &mut Vm, v: Value) -> Option<&mut AttrRef> {
    vm.host_data_mut::<AttrRef>(v)
}

pub(crate) fn new(vm: &mut Vm, root: Value, kind: Kind) -> Value {
    let name = match kind {
        Kind::ChildNodes | Kind::Name(_) | Kind::Static(_) => "NodeList",
        Kind::Controls(_) => "RadioNodeList",
        Kind::FormElements => "HTMLFormControlsCollection",
        Kind::Options => "HTMLOptionsCollection",
        Kind::All => "HTMLAllCollection",
        Kind::Children | Kind::Tag(_) | Kind::TagNs(..) | Kind::Class(_) | Kind::WindowNames(_) | Kind::Tags(..) | Kind::Listed | Kind::SelectedOptions | Kind::AllNamed(_) | Kind::Anchors | Kind::ChildTags(_) | Kind::TableRows => "HTMLCollection",
        Kind::Tokens(_) => "DOMTokenList",
        Kind::Attrs => "NamedNodeMap",
        Kind::Dataset => "DOMStringMap",
        Kind::Rules => "CSSRuleList",
        Kind::Style | Kind::RuleStyle(_) | Kind::Computed(_) => "CSSStyleDeclaration",
    };
    let proto = js(vm).proto(name);
    let dda = matches!(kind, Kind::All);
    let data = Box::new(Collection { root, kind, cache: Cache::new(), radios: Vec::new() });
    Value::obj(if dda { vm.new_html_dda(proto, data) } else { vm.new_host_object(proto, data) })
}

/// The collection of a node that is the same object at each read (`childNodes`, `classList`, `style`).
pub(crate) fn cached(vm: &mut Vm, root: Value, slot: usize, kind: Kind) -> Value {
    let old = super::node::slot(vm, root, slot);
    if old.is_object() {
        return old;
    }
    let c = new(vm, root, kind);
    super::node::set_slot(vm, root, slot, c);
    c
}

fn data(vm: &Vm, o: ObjId) -> Option<&Collection> {
    vm.host_data::<Collection>(Value::obj(o))
}

fn root_node(vm: &Vm, c: &Collection) -> Option<NodeId> {
    NodeId::from_value(vm, c.root)
}

/// The listed elements of HTML. The form-associated custom elements are listed elements too (`forms::is_form_associated`).
const LISTED: &[&str] = &["button", "fieldset", "input", "object", "output", "select", "textarea"];

/// True if the element can be in `form.elements`: a listed element that is not an image button.
fn is_form_control(vm: &Vm, n: NodeId) -> bool {
    (LISTED.iter().any(|t| vm.is_html(n, t)) || crate::forms::is_form_associated(vm, n))
        && !(vm.is_html(n, "input") && vm.attr(n, "type").is_some_and(|t| t.eq_ignore_ascii_case("image")))
}

/// How a live collection finds its nodes.
enum Walk {
    /// The children of the root, in order.
    Children,
    /// The descendants of the root, in tree order.
    Descendants,
    /// The collection has no simple order in the tree: `all_nodes` makes the full list.
    Full,
}

fn walk_of(kind: &Kind) -> Walk {
    match kind {
        Kind::ChildNodes | Kind::Children | Kind::ChildTags(_) => Walk::Children,
        Kind::Tag(_) | Kind::TagNs(..) | Kind::Class(_) | Kind::Name(_) | Kind::WindowNames(_) | Kind::Tags(..) | Kind::Options | Kind::All | Kind::AllNamed(_) | Kind::Anchors | Kind::Listed => Walk::Descendants,
        _ => Walk::Full,
    }
}

/// The version that the cache of a collection compares. The nodes of most collections change only with an
/// insertion or a removal: an element keeps its name. The other collections read attributes.
fn cache_version(vm: &Vm, kind: &Kind) -> u64 {
    match kind {
        Kind::ChildNodes | Kind::Children | Kind::Tag(_) | Kind::TagNs(..) | Kind::Tags(_, false) | Kind::Options | Kind::All | Kind::ChildTags(_) | Kind::TableRows => {
            vm.structure_version()
        }
        _ => vm.version(),
    }
}

/// True if the node `n` below the root of the collection is in the collection (`Walk::Children` and
/// `Walk::Descendants`).
fn in_collection(vm: &Vm, kind: &Kind, n: NodeId) -> bool {
    if let Kind::ChildNodes = kind {
        return true;
    }
    let Some(e) = vm.element(n) else { return false };
    match kind {
        Kind::Children | Kind::All => true,
        Kind::AllNamed(name) => is_named_in_all(vm, n, name),
        Kind::Tag(name) => {
            // The name of the element is the name of the collection, or that name in lower case.
            let local = &*e.name.local;
            name == "*" || local == name || (local.len() == name.len() && local.bytes().zip(name.bytes()).all(|(l, n)| l == n.to_ascii_lowercase()))
        }
        Kind::TagNs(ns, name) => (ns == "*" || *e.name.ns == **ns) && (name == "*" || *e.name.local == **name),
        Kind::Class(names) => !names.is_empty() && names.iter().all(|c| e.classes().iter().any(|x| x == c)),
        Kind::Name(name) => e.attr("name") == Some(name.as_str()),
        Kind::WindowNames(name) => super::named::has_name(vm, n, name),
        Kind::Tags(tags, href) => tags.iter().any(|t| e.is_html(t)) && (!href || e.attr("href").is_some()),
        Kind::Options => e.is_html("option"),
        Kind::Anchors => e.is_html("a") && e.attr("name").is_some(),
        Kind::Listed => LISTED.iter().any(|t| e.is_html(t)) || crate::forms::is_form_associated(vm, n),
        Kind::ChildTags(tags) => tags.iter().any(|t| e.is_html(t)),
        _ => false,
    }
}

/// All nodes of a collection that is `Walk::Full`.
fn all_nodes(vm: &Vm, kind: &Kind, root: NodeId) -> Vec<Value> {
    match kind {
        Kind::FormElements => {
            // The controls of the form can be outside of the form element (the `form` attribute).
            crate::forms::owned_by_form(vm, root)
                .into_iter()
                .filter(|n| is_form_control(vm, *n))
                .map(NodeId::value)
                .collect()
        }
        Kind::Controls(name) => with_name(vm, &all_nodes(vm, &Kind::FormElements, root), name),
        Kind::SelectedOptions => {
            vm.select_options(root).into_iter().filter(|o| vm.option_selected(*o)).map(NodeId::value).collect()
        }
        Kind::TableRows => {
            let rows = |section: NodeId| vm.children(section).filter(|n| vm.is_html(*n, "tr")).collect::<Vec<_>>();
            let sections = |name: &str| vm.children(root).filter(|n| vm.is_html(*n, name)).flat_map(rows).collect::<Vec<_>>();
            let body: Vec<NodeId> = vm.children(root).flat_map(|n| if vm.is_html(n, "tr") { vec![n] } else if vm.is_html(n, "tbody") { rows(n) } else { Vec::new() }).collect();
            sections("thead").into_iter().chain(body).chain(sections("tfoot")).map(NodeId::value).collect()
        }
        _ => Vec::new(),
    }
}

/// Makes the cache of a live collection current, and long enough for a read. With `want`, the walk stops when
/// the cache has the node with that index: `list[0]` after a change of the tree does not walk all of the tree.
/// Without `want`, the cache gets all nodes.
fn fill(vm: &mut Vm, o: ObjId, want: Option<usize>) {
    let Some(c) = data(vm, o) else { return };
    if matches!(c.kind, Kind::Static(_)) {
        return;
    }
    let version = cache_version(vm, &c.kind);
    let fresh = c.cache.version != version;
    let have = if fresh { 0 } else { c.cache.list.len() };
    if !fresh && (c.cache.done || want.is_some_and(|w| w < have)) {
        return;
    }
    let enough = |count: usize| want.is_some_and(|w| w < count);
    let mut add: Vec<Value> = Vec::new();
    let mut done = true;
    let mut steps = 0;
    if let Some(root) = root_node(vm, c) {
        let last = if fresh { None } else { c.cache.list.last().and_then(|v| NodeId::from_value(vm, *v)) };
        let walk = walk_of(&c.kind);
        let next = |n: Option<NodeId>| match (&walk, n) {
            (Walk::Children, None) => vm.first_child(root),
            (Walk::Children, Some(n)) => vm.next_sibling(n),
            (_, None) => vm.next_in_tree(root, root, false),
            // An option of a `select` in a `select` belongs only to the inner one.
            (_, Some(n)) => vm.next_in_tree(root, n, matches!(c.kind, Kind::Options) && vm.is_html(n, "select")),
        };
        match walk {
            Walk::Full => {
                add = all_nodes(vm, &c.kind, root);
                steps = add.len() as u64;
            }
            _ => {
                let mut cur = next(last);
                while let Some(n) = cur {
                    steps += 1;
                    if in_collection(vm, &c.kind, n) {
                        add.push(n.value());
                        if enough(have + add.len()) {
                            done = false;
                            break;
                        }
                    }
                    cur = next(Some(n));
                }
            }
        }
    }
    let grown = add.len() * std::mem::size_of::<Value>();
    let c = vm.host_data_mut::<Collection>(Value::obj(o)).expect("a collection");
    if fresh {
        c.cache.list.clear();
        c.cache.places.clear();
        c.cache.version = version;
    }
    c.cache.list.extend(add);
    c.cache.done = done;
    vm.steps += steps;
    vm.note_host_bytes(grown);
}

/// The nodes of a collection of nodes.
fn nodes(vm: &mut Vm, o: ObjId) -> Vec<Value> {
    fill(vm, o, None);
    match data(vm, o) {
        Some(Collection { kind: Kind::Static(list), .. }) => list.clone(),
        Some(c) => c.cache.list.clone(),
        None => Vec::new(),
    }
}

/// The number of the nodes of a collection of nodes.
fn count(vm: &mut Vm, o: ObjId) -> usize {
    fill(vm, o, None);
    match data(vm, o) {
        Some(Collection { kind: Kind::Static(list), .. }) => list.len(),
        Some(c) => c.cache.list.len(),
        None => 0,
    }
}

/// The node of a collection of nodes with the index `i`.
fn node_at(vm: &mut Vm, o: ObjId, i: usize) -> Option<Value> {
    fill(vm, o, Some(i));
    match data(vm, o)? {
        Collection { kind: Kind::Static(list), .. } => list.get(i).copied(),
        c => c.cache.list.get(i).copied(),
    }
}

/// The index of a node in a live collection. A table has the places, so a script can ask for the index of each node.
fn place_of(vm: &mut Vm, o: ObjId, n: NodeId) -> Option<usize> {
    fill(vm, o, None);
    let c = data(vm, o)?;
    let have = c.cache.places.len();
    let new: Vec<(NodeId, usize)> = c.cache.list[have..].iter().enumerate().filter_map(|(i, v)| Some((NodeId::from_value(vm, *v)?, have + i))).collect();
    if !new.is_empty() {
        vm.steps += new.len() as u64;
        let c = vm.host_data_mut::<Collection>(Value::obj(o)).expect("a collection");
        let before = c.cache.places.capacity();
        c.cache.places.extend(new);
        let grown = (c.cache.places.capacity() - before) * std::mem::size_of::<(NodeId, usize)>();
        vm.note_host_bytes(grown);
    }
    data(vm, o)?.cache.places.get(&n).copied()
}

/// `$.placeOf(list, node)`: the index of a node in a live collection, or -1.
fn internal_place_of(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let o = this_collection(vm, arg(args, 0))?;
    let n = super::this_node(vm, arg(args, 1))?;
    Ok(Value::num(place_of(vm, o, n).map_or(-1.0, |i| i as f64)))
}

/// `$.selectedIndex(select)`: the index of the first selected option, or -1.
fn internal_selected_index(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let Some(option) = dom::options::selected(vm, el) else { return Ok(Value::num(-1.0)) };
    let list = cached(vm, el.value(), SLOT_LIST, Kind::Options).as_obj().expect("a collection");
    Ok(Value::num(place_of(vm, list, option).map_or(-1.0, |i| i as f64)))
}

/// `$.selectOnly(select, option)`: `option` is the only selected option. With null, no option is selected.
fn internal_select_only(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let option = NodeId::from_value(vm, arg(args, 1));
    dom::options::select_only(vm, el, option);
    Ok(Value::UNDEFINED)
}

/// The rules of a `CSSRuleList`.
fn rules<'a>(vm: &'a Vm, c: &Collection) -> &'a [Value] {
    match c.root.as_obj().map(|o| &vm.heap.obj(o).kind) {
        Some(gloria_js::heap::ObjectKind::Array(a)) => &a.elems,
        _ => &[],
    }
}

fn tokens(vm: &Vm, c: &Collection) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    token_text(vm, c).split_ascii_whitespace().filter(|t| seen.insert(*t)).map(str::to_string).collect()
}

/// The value of the attribute of a token list.
fn token_text<'a>(vm: &'a Vm, c: &Collection) -> &'a str {
    let Kind::Tokens(attr) = c.kind else { return "" };
    root_node(vm, c).and_then(|n| vm.attr(n, attr)).unwrap_or("")
}

/// The number of the attributes of the element of a `NamedNodeMap`.
fn attr_count(vm: &Vm, c: &Collection) -> usize {
    root_node(vm, c).and_then(|n| vm.element(n)).map_or(0, |e| e.attrs.len())
}

/// The namespace and the local name of the attribute with the index `i` of the element of a `NamedNodeMap`.
fn attr_at(vm: &Vm, c: &Collection, i: usize) -> Option<(String, String)> {
    let a = root_node(vm, c).and_then(|n| vm.element(n))?.attrs.get(i)?;
    Some((a.name.ns.to_string(), a.name.local.to_string()))
}

/// "Get an attribute by name" (DOM, section 4.9.2): the namespace and the local name of the first attribute whose
/// qualified name is `name`, after the change to lower case for an HTML element in an HTML document.
pub(crate) fn attr_by_name(vm: &Vm, el: NodeId, name: &str) -> Option<(String, String)> {
    let name = super::node::html_name(vm, el, name);
    let a = vm.element(el)?.find_qualified(&name)?;
    Some((a.name.ns.to_string(), a.name.local.to_string()))
}

/// The `Attr` object of the attribute of an element with the namespace `ns` ("" for no namespace) and the local
/// name `local`. Each read gives the same object.
pub(crate) fn attr_object(vm: &mut Vm, element: Value, ns: &str, local: &str) -> Value {
    if let Some(a) = cached_attr(vm, element, ns, local) {
        return a;
    }
    let prefix = NodeId::from_value(vm, element).and_then(|el| vm.element(el)?.find_ns(ns, local)?.name.prefix.as_ref().map(|p| p.to_string()));
    let namespace = (!ns.is_empty()).then(|| ns.to_string());
    let proto = js(vm).proto("Attr");
    let data = AttrRef { element, local: local.to_string(), namespace, prefix, value: String::new(), document: Value::NULL, js: dom::JsData::default() };
    let a = Value::obj(vm.new_host_object(proto, Box::new(data)));
    if let Some(d) = dom::js_data_mut(vm, element) {
        d.attrs.push(a);
    }
    a
}

fn cached_attr(vm: &Vm, element: Value, ns: &str, local: &str) -> Option<Value> {
    dom::js_data(vm, element)?.attrs.iter().copied().find(|a| vm.host_data::<AttrRef>(*a).is_some_and(|r| r.local == local && r.ns() == ns))
}

/// The element removed its attribute with the namespace `ns` and the local name `local`: the `Attr` object of the
/// attribute keeps the value and the node document, and it has no element.
pub(crate) fn attr_removed(vm: &mut Vm, element: NodeId, ns: &str, local: &str, value: &str) {
    let Some(a) = cached_attr(vm, element.value(), ns, local) else { return };
    detach(vm, element, a, value.to_string());
}

fn detach(vm: &mut Vm, element: NodeId, a: Value, value: String) {
    let document = vm.document_of(element).value();
    if let Some(d) = dom::js_data_mut(vm, element.value()) {
        d.attrs.retain(|x| *x != a);
    }
    vm.note_host_bytes(value.len());
    let r = vm.host_data_mut::<AttrRef>(a).expect("an attribute");
    r.element = Value::NULL;
    r.value = value;
    r.document = document;
}

/// A new `Attr` object without an element (`createAttribute`, `createAttributeNS`).
pub(crate) fn new_attr(vm: &mut Vm, document: NodeId, namespace: Option<String>, prefix: Option<String>, local: String) -> Value {
    let proto = js(vm).proto("Attr");
    let data = AttrRef { element: Value::NULL, local, namespace, prefix, value: String::new(), document: document.value(), js: dom::JsData::default() };
    Value::obj(vm.new_host_object(proto, Box::new(data)))
}

/// The value of an `Attr` object.
pub(crate) fn attr_text(vm: &Vm, a: &AttrRef) -> String {
    match a.element(vm) {
        Some(el) => vm.element(el).and_then(|e| e.attr_ns(a.ns(), &a.local)).unwrap_or("").to_string(),
        None => a.value.clone(),
    }
}

/// The node document of an `Attr` object.
pub(crate) fn attr_document(vm: &Vm, a: &AttrRef) -> Value {
    match a.element(vm) {
        Some(el) => vm.document_of(el).value(),
        None => a.document,
    }
}

/// "Set an existing attribute value" (DOM, section 4.9.2).
pub(crate) fn set_attr_text(vm: &mut Vm, attr: Value, v: String) -> JsResult<()> {
    let a = attr_data(vm, attr).expect("an attribute");
    let v = match a.element(vm) {
        Some(el) => {
            let name = a.qual_name();
            super::trusted::attribute(vm, el, &name.ns, &name.local, super::trusted::Input::Text(v))?
        }
        None => v,
    };
    // The default policy can take the attribute away from the element.
    let a = attr_data(vm, attr).expect("an attribute");
    match a.element(vm) {
        Some(el) => {
            let name = a.qual_name();
            set_attribute_ns(vm, el, name, &v)
        }
        None => {
            vm.note_host_bytes(v.len());
            attr_data_mut(vm, attr).expect("an attribute").value = v;
            Ok(())
        }
    }
}

/// A copy of an `Attr` object without an element, in the document `document` ("clone a node", DOM, section 4.4).
pub(crate) fn clone_attr(vm: &mut Vm, attr: Value, document: NodeId) -> Value {
    let a = attr_data(vm, attr).expect("an attribute");
    let (namespace, prefix, local, value) = (a.namespace.clone(), a.prefix.clone(), a.local.clone(), attr_text(vm, a));
    vm.note_host_bytes(value.len());
    let copy = new_attr(vm, document, namespace, prefix, local);
    attr_data_mut(vm, copy).expect("an attribute").value = value;
    copy
}

/// `adoptNode` of an `Attr` object. An attribute of an element gets its node document from the element.
pub(crate) fn adopt_attr(vm: &mut Vm, attr: Value, document: NodeId) {
    let a = attr_data_mut(vm, attr).expect("an attribute");
    if a.element.is_null() {
        a.document = document.value();
    }
}

/// "Set an attribute" (DOM, section 4.9.2): `setAttributeNode`, `setAttributeNodeNS`, `setNamedItem`, and
/// `setNamedItemNS`. The result is the `Attr` object that `attr` replaced, or null.
pub(crate) fn set_attr_node(vm: &mut Vm, element: NodeId, attr: Value) -> R {
    let Some(r) = vm.host_data::<AttrRef>(attr) else { return vm.type_err("The argument is not an Attr") };
    let (name, text) = (r.qual_name(), attr_text(vm, r));
    let text = super::trusted::attribute(vm, element, &name.ns, &name.local, super::trusted::Input::Text(text))?;
    let r = vm.host_data::<AttrRef>(attr).expect("an attribute");
    if !r.element.is_null() && r.element != element.value() {
        return super::dom_err(vm, "InUseAttributeError", "The attribute belongs to another element");
    }
    let old_value = vm.element(element).and_then(|e| e.attr_ns(&name.ns, &name.local)).map(str::to_string);
    let old = old_value.as_ref().map(|_| attr_object(vm, element.value(), &name.ns, &name.local));
    if old == Some(attr) {
        return Ok(attr);
    }
    if let (Some(old), Some(value)) = (old, old_value) {
        detach(vm, element, old, value);
    }
    let r = vm.host_data_mut::<AttrRef>(attr).expect("an attribute");
    r.value = String::new();
    r.element = element.value();
    r.document = Value::NULL;
    if let Some(d) = dom::js_data_mut(vm, element.value()) {
        d.attrs.push(attr);
    }
    // The new attribute takes the place of the old one in the list, with its own prefix.
    set_attribute_ns(vm, element, name, &text)?;
    Ok(old.unwrap_or(Value::NULL))
}

/// `dataset.fooBar` is the attribute `data-foo-bar`.
fn dataset_attr(name: &str) -> String {
    let mut out = String::from("data-");
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn dataset_name(attr: &str) -> Option<String> {
    let rest = attr.strip_prefix("data-")?;
    let mut out = String::new();
    let mut chars = rest.chars().peekable();
    while let Some(c) = chars.next() {
        match chars.peek() {
            Some(n) if c == '-' && n.is_ascii_lowercase() => {
                out.push(n.to_ascii_uppercase());
                chars.next();
            }
            _ => out.push(c),
        }
    }
    Some(out)
}

// ---- The declarations of a `style` attribute and of a rule ----

/// The CSS name of a property of a style object: `backgroundColor` and `background-color` are `background-color`,
/// and `webkitTransform` is `transform`. `None` means that the name is not a property that the style system knows.
fn css_name(name: &str) -> Option<String> {
    if name.starts_with("--") {
        return Some(name.to_string());
    }
    standard_name(&dashed(name))
}

/// The name of a member of a style object as a CSS name.
fn dashed(name: &str) -> String {
    let mut out = String::new();
    if name == "cssFloat" {
        out.push_str("float");
    } else {
        // `webkitTextFillColor` is `-webkit-text-fill-color` (CSSOM, "webkit-cased attribute").
        if name.strip_prefix("webkit").is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase())) {
            out.push('-');
        }
        for c in name.chars() {
            if c.is_ascii_uppercase() {
                out.push('-');
                out.push(c.to_ascii_lowercase());
            } else {
                out.push(c);
            }
        }
    }
    out
}

/// The name of the property or of the descriptor of a member of a declaration block.
fn member_name(kind: &Kind, name: &str) -> Option<String> {
    match kind {
        Kind::RuleStyle(BlockKind::FontFace) => Some(dashed(name)).filter(|n| crate::css::declarations::is_descriptor(n)),
        Kind::RuleStyle(BlockKind::Function) => Some(name.to_string()).filter(|n| n == "result"),
        Kind::RuleStyle(BlockKind::PositionTry) => css_name(name).filter(|n| crate::css::properties::position_try_property(n)),
        _ => css_name(name),
    }
}

/// The standard name of a property for `getPropertyValue` and the other methods, which take the CSS name only.
fn property_name(name: &str) -> Option<String> {
    if name.starts_with("--") {
        return Some(name.to_string());
    }
    standard_name(&name.to_ascii_lowercase())
}

/// The same for the style object `o`, which can have descriptors.
fn style_name(vm: &Vm, o: ObjId, name: &str) -> Option<String> {
    match data(vm, o).map(|c| &c.kind) {
        Some(Kind::RuleStyle(BlockKind::Function)) => Some(if name.starts_with("--") { name.to_string() } else { name.to_ascii_lowercase() }).filter(|n| n.starts_with("--") || n == "result"),
        Some(Kind::RuleStyle(BlockKind::FontFace)) => Some(name.to_ascii_lowercase()).filter(|n| crate::css::declarations::is_descriptor(n)),
        _ => property_name(name),
    }
}

/// The declaration block of a style object. `None` for a computed style.
fn block(vm: &mut Vm, o: ObjId) -> JsResult<Option<Block>> {
    let Some(c) = data(vm, o) else { return Ok(None) };
    let text = match &c.kind {
        Kind::Style => root_node(vm, c).map(|el| style_of(vm, el)).unwrap_or_default(),
        Kind::RuleStyle(kind) => {
            let (rule, kind) = (c.root, *kind);
            let text = super::hook(vm, "ruleBlock", &[rule])?;
            let text = string(vm, text)?;
            super::count_css(vm, text.len())?;
            return Ok(Some(Block::parse_as(&text, kind, super::has_quirks(vm))));
        }
        _ => return Ok(None),
    };
    super::count_css(vm, text.len())?;
    Ok(Some(Block::parse(&text, super::has_quirks(vm))))
}

/// The `style` attribute of an element, or the empty text if the policies of the document do not permit it.
pub(crate) fn style_of(vm: &mut Vm, el: NodeId) -> String {
    let text = crate::policy::style_text(vm, el).unwrap_or("").to_string();
    super::with_core(vm, crate::policy::report_styles);
    text
}

/// Sets the `style` attribute for the CSSOM or for a command of the page: it needs no permission of a policy.
pub(crate) fn set_style(vm: &mut Vm, el: NodeId, text: &str) -> JsResult<()> {
    set_attribute(vm, el, "style", text)?;
    crate::policy::trust_style(vm, el);
    Ok(())
}

/// Gives a changed declaration block to its element or to its rule.
fn store_block(vm: &mut Vm, o: ObjId, block: &Block) -> JsResult<()> {
    let Some(c) = data(vm, o) else { return Ok(()) };
    let (root, text) = (c.root, block.text());
    match (&c.kind, root_node(vm, c)) {
        (Kind::Style, Some(el)) => set_style(vm, el, &text),
        (Kind::RuleStyle(_), _) => {
            let text = vm.str(&text);
            super::hook(vm, "setRuleBlock", &[root, text]).map(|_| ())
        }
        _ => Ok(()),
    }
}

/// Sets a property of the `style` attribute of an element.
pub(crate) fn set_decl(vm: &mut Vm, el: NodeId, name: &str, value: &str, important: bool) -> JsResult<()> {
    let text = style_of(vm, el);
    super::count_css(vm, text.len() + value.len())?;
    let mut block = Block::parse(&text, super::has_quirks(vm));
    if !block.set(name, value, important) {
        return Ok(());
    }
    set_style(vm, el, &block.text())
}

// ---- Computed values as text ----

fn kebab(debug: &str) -> String {
    let mut out = String::new();
    for (i, c) in debug.chars().enumerate() {
        if c.is_ascii_uppercase() && i > 0 {
            out.push('-');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

fn px(v: f32) -> String {
    format!("{}px", number_text(v))
}

/// The value of `color` and its serialization. A color that is not an sRGB color of the old forms keeps its
/// color space (`ComputedStyle::color_wide`), if no animation changed the color after the cascade.
fn own_color(s: &ComputedStyle) -> (crate::css::color::AbsColor, String) {
    match s.inherited.color_wide {
        Some(wide) if wide.to_color() == s.color => (wide, wide.text()),
        _ => (s.color.into(), crate::css::color::legacy_text(s.color)),
    }
}

/// The used value of a color property as text.
fn color(c: &crate::css::values::CssColor, s: &ComputedStyle) -> String {
    let (current, text) = own_color(s);
    c.used_text(current, &text)
}

/// The text of a maximum.
fn limit(s: &Size) -> String {
    if s.is_auto() { "none".to_string() } else { size(s) }
}

fn size(s: &Size) -> String {
    match s {
        Size::Lp(lp) => crate::css::serialize::lp(lp),
        Size::Auto => "auto".to_string(),
        Size::FitContentFn(lp) => format!("fit-content({})", lp_text(lp)),
        Size::Calc(c) => {
            let number = crate::css::serialize::number;
            let scaled = if c.scale == 1.0 { "size".to_string() } else { format!("{} * size", number(c.scale)) };
            let parts = [(c.add.percent * 100.0, "%"), (c.add.px, "px")].into_iter().filter(|p| p.0 != 0.0);
            let mut sum: Vec<String> = parts.map(|(v, unit)| number(v) + unit).collect();
            sum.push(if sum.is_empty() || c.scale == 1.0 { scaled } else { format!("({scaled})") });
            format!("calc-size({}, {})", kebab(&format!("{:?}", c.basis)), sum.join(" + "))
        }
        other => kebab(&format!("{other:?}")),
    }
}

/// The computed value of a filter list as text.
fn filters_text(list: &[crate::style::FilterFn<f32>], s: &ComputedStyle) -> String {
    use crate::style::FilterFn as F;
    if list.is_empty() {
        return "none".to_string();
    }
    let num = number_text;
    let parts: Vec<String> = list
        .iter()
        .map(|f| match f {
            F::Blur(v) => format!("blur({})", px(*v)),
            F::Brightness(a) => format!("brightness({})", num(*a)),
            F::Contrast(a) => format!("contrast({})", num(*a)),
            F::Grayscale(a) => format!("grayscale({})", num(*a)),
            F::HueRotate(a) => format!("hue-rotate({}deg)", num(*a)),
            F::Invert(a) => format!("invert({})", num(*a)),
            F::Opacity(a) => format!("opacity({})", num(*a)),
            F::Saturate(a) => format!("saturate({})", num(*a)),
            F::Sepia(a) => format!("sepia({})", num(*a)),
            F::DropShadow(x, y, b, c) => format!("drop-shadow({} {} {} {})", color(c, s), px(*x), px(*y), px(*b)),
            F::Url(u) => format!("url(\"{}\")", u.replace('\\', "\\\\").replace('"', "\\\"")),
        })
        .collect();
    parts.join(" ")
}

fn number_text(v: f32) -> String {
    crate::css::serialize::number(v)
}

fn lp_text(l: &crate::css::values::LP) -> String {
    crate::css::serialize::lp(l)
}

/// The computed value of a list of shadows as text. A text shadow has no spread.
fn shadows_text(list: &[crate::style::Shadow], spread: bool, s: &ComputedStyle) -> String {
    if list.is_empty() {
        return "none".to_string();
    }
    let parts: Vec<String> = list
        .iter()
        .map(|d| {
            let mut text = format!("{} {} {} {}", color(&d.color, s), px(d.x), px(d.y), px(d.blur));
            if spread {
                text.push(' ');
                text.push_str(&px(d.spread));
            }
            if d.inset {
                text.push_str(" inset");
            }
            text
        })
        .collect();
    parts.join(", ")
}

/// The value of `transform` as text. With the size of the border box, the text is the matrix of the list (the
/// resolved value); without it, the text is the list of the functions.
fn transform_text(list: &[crate::style::TransformOp<crate::css::values::LP>], border_box: Option<(f32, f32)>) -> String {
    use crate::style::TransformOp as T;
    if list.is_empty() {
        return "none".to_string();
    }
    // A sine of `f32` that should be zero is smaller than this number.
    let matrix = |m: &[f32; 6]| format!("matrix({})", m.map(|v| six_digits(if v.abs() < 5e-7 { 0.0 } else { v.into() })).join(", "));
    let matrix3 = |m: [f64; 16]| format!("matrix3d({})", m.map(six_digits).join(", "));
    if let Some((w, h)) = border_box {
        if list.iter().any(T::is_3d) {
            let m = crate::matrix::Matrix4::of_list(list, (w, h));
            return m.as_2d().map_or_else(|| matrix3(m.0), |m| matrix(&m));
        }
        let fixed: Vec<_> = list
            .iter()
            .map(|op| match op {
                T::Translate(x, y) => T::Translate(crate::css::values::LP::px(x.resolve(w)), crate::css::values::LP::px(y.resolve(h))),
                other => other.clone(),
            })
            .collect();
        if let Some(m) = crate::animate::list_matrix(&fixed) {
            return matrix(&m);
        }
    }
    let parts: Vec<String> = list
        .iter()
        .map(|op| match op {
            T::Translate(x, y) => format!("translate({}, {})", lp_text(x), lp_text(y)),
            T::Scale(x, y) => format!("scale({}, {})", number_text(*x), number_text(*y)),
            T::Rotate(a) => format!("rotate({}deg)", number_text(*a)),
            T::Skew(x, y) => format!("skew({}deg, {}deg)", number_text(*x), number_text(*y)),
            T::Matrix(m) => matrix(m),
            T::Translate3(x, y, z) => format!("translate3d({}, {}, {})", lp_text(x), lp_text(y), lp_text(z)),
            T::Scale3(s) => format!("scale3d({})", s.map(number_text).join(", ")),
            T::Rotate3(axis, a) => format!("rotate3d({}, {}deg)", axis.map(number_text).join(", "), number_text(*a)),
            T::Matrix3(m) => matrix3(m.map(f64::from)),
            T::Perspective(d) => format!("perspective({})", d.as_ref().map_or("none".to_string(), lp_text)),
        })
        .collect();
    parts.join(" ")
}

/// A number of a matrix. A value that is only an error of the calculation is zero.
fn six_digits(v: f64) -> String {
    crate::css::serialize::number64(if v.abs() < 1e-10 { 0.0 } else { v })
}

/// The computed value of `translate`, `rotate`, or `scale` as text: the shortest form.
fn single_transform_text(list: &[crate::style::TransformOp<crate::css::values::LP>]) -> String {
    use crate::style::TransformOp as T;
    let zero = crate::css::values::LP::ZERO;
    match list.first() {
        None => "none".to_string(),
        Some(T::Translate(x, y)) if *y == zero => lp_text(x),
        Some(T::Translate(x, y)) => format!("{} {}", lp_text(x), lp_text(y)),
        Some(T::Translate3(x, y, z)) => format!("{} {} {}", lp_text(x), lp_text(y), lp_text(z)),
        Some(T::Scale(x, y)) if x == y => number_text(*x),
        Some(T::Scale(x, y)) => format!("{} {}", number_text(*x), number_text(*y)),
        Some(T::Scale3(s)) => s.map(number_text).join(" "),
        Some(T::Rotate(a)) => format!("{}deg", number_text(*a)),
        Some(T::Rotate3(axis, a)) => {
            let angle = format!("{}deg", number_text(*a));
            match axis {
                [x, y, z] if *x > 0.0 && *y == 0.0 && *z == 0.0 => format!("x {angle}"),
                [x, y, z] if *x == 0.0 && *y > 0.0 && *z == 0.0 => format!("y {angle}"),
                _ => format!("{} {angle}", axis.map(|v| six_digits(v.into())).join(" ")),
            }
        }
        // The other functions are not a value of these properties.
        Some(_) => "none".to_string(),
    }
}

/// The computed value of `text-emphasis-style` as text. `filled` is the default, so it is not in the text.
fn emphasis_text(s: &ComputedStyle) -> String {
    use crate::style::TextEmphasisStyle as T;
    match &s.inherited.text.emphasis_style {
        T::None => "none".to_string(),
        T::Shape { open, shape } => {
            let shape = kebab(&format!("{:?}", T::used_shape(*shape, s.writing_mode)));
            if *open { format!("open {shape}") } else { shape }
        }
        T::Str(text) => format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"")),
    }
}

/// The longhands whose resolved value is the used value if the element has a box (CSSOM, section 9).
const USED: [&str; 14] = [
    "width", "height", "top", "right", "bottom", "left", "margin-top", "margin-right", "margin-bottom", "margin-left", "padding-top",
    "padding-right", "padding-bottom", "padding-left",
];

/// One side of the edges of a box.
fn side(edges: crate::geom::Edges, name: &str) -> f32 {
    match name {
        "top" => edges.top,
        "right" => edges.right,
        "bottom" => edges.bottom,
        _ => edges.left,
    }
}

/// The computed value of a property as text. The used value is given for the properties of `USED` when `of` has a box.
pub(crate) fn computed_text(vm: &Vm, of: Owner, s: &ComputedStyle, name: &str) -> Option<String> {
    let kw = |v: &dyn std::fmt::Debug| Some(kebab(&format!("{v:?}")));
    let prefixed = |v: &dyn std::fmt::Debug| kw(v).map(|t| if t.starts_with("webkit-") { format!("-{t}") } else { t });
    let border = |style: crate::style::BorderStyle, width: f32| {
        if matches!(style, crate::style::BorderStyle::None | crate::style::BorderStyle::Hidden) {
            0.0
        } else {
            width
        }
    };
    // The lengths of the result have no zoom: the caller gives the style without it.
    let el = match of {
        Owner::Element(el) => Some(el),
        _ => None,
    };
    let zoom = match of {
        Owner::Element(el) => vm.style(el).map_or(1.0, |s| s.used_zoom()),
        Owner::Pseudo(_, style) => style.used_zoom(),
        Owner::None => 1.0,
    };
    let mut own = Vec::new();
    let boxes = match dom::state(vm).page.as_deref().filter(|_| USED.contains(&name)).and_then(|core| core.boxes(vm)) {
        Some(boxes) => match of {
            Owner::Element(el) => boxes.of(el),
            Owner::Pseudo(_, style) => {
                own.extend(boxes.of_pseudo(std::rc::Rc::as_ptr(style)));
                &own[..]
            }
            Owner::None => &[],
        },
        None => &[],
    };
    let mut plain = Vec::new();
    let boxes = if zoom == 1.0 {
        boxes
    } else {
        plain.extend_from_slice(boxes);
        plain.iter_mut().for_each(|b| crate::zoom::Scale::scale(b, 1.0 / zoom));
        &plain[..]
    };
    let size_of = |el: NodeId| vm.layout_rect(el).map(|r| (r.width / zoom, r.height / zoom));
    let pair = |r: &[crate::css::values::LP; 2]| if r[0] == r[1] { lp_text(&r[0]) } else { format!("{} {}", lp_text(&r[0]), lp_text(&r[1])) };
    if let (Some(axis), Some(el)) = (["grid-template-columns", "grid-template-rows"].iter().position(|n| *n == name), el) {
        let tracks = dom::state(vm).page.as_deref().and_then(|core| core.boxes(vm)).and_then(|boxes| boxes.tracks(el));
        if let Some(tracks) = tracks {
            return Some(crate::css::serialize::used_tracks_text(&tracks[axis], zoom));
        }
    }
    let bare_table = s.border_collapse == crate::style::BorderCollapse::Collapse && matches!(s.display, crate::style::Display::Table | crate::style::Display::InlineTable);
    Some(match name {
        "content" => content_text(vm, of, s),
        "display" if s.display == crate::style::Display::BlockRuby => "block ruby".to_string(),
        "display" if s.legacy_box => if s.display == crate::style::Display::Flex { "-webkit-box" } else { "-webkit-inline-box" }.to_string(),
        "display" => return kw(&s.display),
        "transition-behavior" => s.transition_behavior.0.iter().map(|b| kebab(&format!("{b:?}"))).collect::<Vec<_>>().join(", "),
        "position" => return kw(&s.position),
        "float" => return kw(&s.float),
        "clear" => return kw(&s.clear),
        "box-sizing" => return kw(&s.box_sizing),
        "visibility" => return kw(&s.visibility),
        // The text of an `input` scrolls in the box, so its style is the one of a scroll container. Chrome has a box in
        // the box for it, and the element has `clip`.
        "overflow-x" | "overflow-y" if el.is_some_and(|el| vm.is_html(el, "input") && crate::input::text_control_kind(vm, el).is_some()) => "clip".to_string(),
        "overflow-x" => return kw(&s.overflow_x),
        "overflow-y" => return kw(&s.overflow_y),
        "text-align" => return prefixed(&s.text_align),
        "direction" => return kw(&s.direction),
        "writing-mode" => return kw(&s.writing_mode),
        "text-orientation" => return kw(&s.text_orientation),
        "text-combine-upright" => return kw(&s.text_combine_upright),
        "unicode-bidi" => return kw(&s.unicode_bidi),
        "white-space-collapse" => return kw(&s.white_space_collapse),
        "text-wrap-mode" => return kw(&s.text_wrap_mode),
        "text-wrap-style" => return kw(&s.text_wrap_style),
        "word-break" => return kw(&s.word_break),
        "overflow-wrap" => return kw(&s.overflow_wrap),
        "line-break" => return kw(&s.line_break),
        "hyphens" => return kw(&s.hyphens),
        "cursor" => return kw(&s.cursor),
        // `visiblePainted` is one word.
        "pointer-events" => format!("{:?}", s.pointer_events).to_ascii_lowercase(),
        "user-select" => return kw(&s.user_select),
        "-webkit-touch-callout" => return kw(&s.inherited.text.touch_callout),
        "touch-action" => s.touch_action.text(),
        "appearance" => return kw(&s.appearance),
        "image-rendering" => return prefixed(&s.image_rendering),
        "image-orientation" => return kw(&s.inherited.image_orientation),
        "font-style" => s.font_style.text(),
        // The old flexible box is a flex container with the values of its own properties.
        "flex-direction" if s.legacy_box => "row".to_string(),
        "justify-content" | "align-items" if s.legacy_box => "normal".to_string(),
        "flex-direction" => return kw(&s.flex_direction),
        "flex-wrap" => return kw(&s.flex_wrap),
        "justify-content" => return Some(s.justify_content.text()),
        "align-items" => return Some(s.align_items.text()),
        "border-collapse" => return kw(&s.border_collapse),
        "table-layout" => return kw(&s.table_layout),
        "list-style-type" => match &s.list_style_type {
            crate::style::ListStyleType::None => "none".to_string(),
            crate::style::ListStyleType::Style(style) => crate::css::counter::style_text(style),
            crate::style::ListStyleType::Str(text) => format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"")),
        },
        "column-span" => return kw(&s.column_span),
        "column-fill" => return kw(&s.column_fill),
        "break-inside" => return kw(&s.break_inside),
        "border-top-style" => return kw(&s.border_top_style),
        "border-image-slice" => crate::css::serialize::slice_text(&s.border_image_slice),
        "border-image-width" => crate::css::serialize::edges_text(&s.border_image_width),
        "border-image-outset" => crate::css::serialize::edges_text(&s.border_image_outset),
        "border-image-repeat" => crate::css::serialize::border_repeat_text(s.border_image_repeat),
        "border-right-style" => return kw(&s.border_right_style),
        "border-bottom-style" => return kw(&s.border_bottom_style),
        "border-left-style" => return kw(&s.border_left_style),
        "color" => own_color(s).1,
        "background-color" => color(&s.background_color, s),
        "border-top-color" => color(&s.border_top_color, s),
        "border-right-color" => color(&s.border_right_color, s),
        "border-bottom-color" => color(&s.border_bottom_color, s),
        "border-left-color" => color(&s.border_left_color, s),
        "font-size" => px(s.font_size),
        "font-weight" => s.font_weight.to_string(),
        "font-family" => crate::css::serialize::families_text(&s.font_family),
        // An infinite height is the largest number, as in Chrome.
        "line-height" => match s.line_height {
            LineHeight::Normal => "normal".to_string(),
            LineHeight::Number(n) => px((n * s.font_size).min(f32::MAX)),
            LineHeight::Px(p) => px(p.min(f32::MAX)),
        },
        "opacity" => number_text(s.opacity),
        "filter" => filters_text(&s.filter, s),
        "backdrop-filter" => filters_text(&s.backdrop_filter, s),
        "mix-blend-mode" => s.mix_blend_mode.name().to_string(),
        "isolation" => return kw(&s.isolation),
        "interpolate-size" => return kw(&s.interpolate_size),
        "z-index" => s.z_index.map_or("auto".to_string(), |z| z.to_string()),
        "flex-grow" => number_text(s.flex_grow),
        "flex-shrink" => number_text(s.flex_shrink),
        "order" => s.order.to_string(),
        "column-count" => s.column_count.map_or("auto".to_string(), |n| n.to_string()),
        "column-width" => size(&s.column_width),
        "column-gap" if s.column_gap.is_normal() => "normal".to_string(),
        "column-gap" => lp_text(&s.column_gap),
        "letter-spacing" if s.letter_spacing == 0.0 => "normal".to_string(),
        "letter-spacing" => px(s.letter_spacing),
        "word-spacing" => px(s.word_spacing),
        "width" | "height" if boxes.first().is_none_or(|b| b.inline) => size(if name == "width" { &s.width } else { &s.height }),
        // A block that breaks between columns has more than one box: they share its height.
        "width" | "height" => {
            let border_box = s.box_sizing == crate::style::BoxSizing::BorderBox;
            let inner = |outer: f32, extra: f32| if border_box { outer } else { (outer - extra).max(0.0) };
            px(match name {
                "width" => inner(boxes[0].rect.width, boxes[0].border.horizontal() + boxes[0].padding.horizontal()),
                _ => boxes.iter().map(|b| inner(b.rect.height, b.border.vertical() + b.padding.vertical())).sum(),
            })
        }
        // The margins and the paddings have no effect on the rows and the groups of a table.
        "top" | "right" | "bottom" | "left" if s.is_positioned() && !boxes.is_empty() => {
            let used = side(boxes[0].inset, name);
            if used.is_nan() { "auto".to_string() } else { px(used) }
        }
        "margin-top" | "margin-right" | "margin-bottom" | "margin-left" if !boxes.is_empty() && !s.display.is_table_row_or_group() => {
            px(side(boxes[0].margin, &name["margin-".len()..]))
        }
        // The first and the last box of an inline element have its paddings at the sides. A table with collapsed borders
        // does not use its padding.
        "padding-top" | "padding-right" | "padding-bottom" | "padding-left" if !boxes.is_empty() && !s.display.is_table_row_or_group() && !bare_table => {
            px(boxes.iter().map(|b| side(b.padding, &name["padding-".len()..])).fold(0.0, f32::max))
        }
        // Only for an item of a flex container or of a grid, `auto` can have an effect. The text for another element is
        // `0px` (CSS Sizing 3, section 5.2).
        "min-width" | "min-height" => match if name == "min-width" { &s.min_width } else { &s.min_height } {
            Size::Auto if !is_item(vm, &of, s) => "0px".to_string(),
            min => size(min),
        },
        "max-width" => limit(&s.max_width),
        "max-height" => limit(&s.max_height),
        "top" => size(&s.top),
        "right" => size(&s.right),
        "bottom" => size(&s.bottom),
        "left" => size(&s.left),
        "margin-top" => size(&s.margin_top),
        "margin-right" => size(&s.margin_right),
        "margin-bottom" => size(&s.margin_bottom),
        "margin-left" => size(&s.margin_left),
        "padding-top" => lp_text(&s.padding_top),
        "padding-right" => lp_text(&s.padding_right),
        "padding-bottom" => lp_text(&s.padding_bottom),
        "padding-left" => lp_text(&s.padding_left),
        "border-top-width" => px(border(s.border_top_style, s.border_top_width)),
        "border-right-width" => px(border(s.border_right_style, s.border_right_width)),
        "border-bottom-width" => px(border(s.border_bottom_style, s.border_bottom_width)),
        "border-left-width" => px(border(s.border_left_style, s.border_left_width)),
        "border-top-left-radius" => pair(&s.border_top_left_radius),
        "border-top-right-radius" => pair(&s.border_top_right_radius),
        "border-bottom-right-radius" => pair(&s.border_bottom_right_radius),
        "border-bottom-left-radius" => pair(&s.border_bottom_left_radius),
        "outline-width" => px(s.outline_width),
        "outline-color" => color(&s.outline_color, s),
        "outline-offset" => px(s.outline_offset),
        "ruby-position" => return kw(&s.ruby_position).map(|v| v.replace("alternate-under", "alternate under")),
        "ruby-align" => return kw(&s.ruby_align),
        "text-emphasis-style" => emphasis_text(s),
        "-webkit-text-fill-color" => color(&s.inherited.text_fill_color, s),
        "-webkit-text-stroke-color" => color(&s.inherited.text.stroke_color, s),
        "text-emphasis-color" => color(&s.inherited.text.emphasis_color, s),
        "accent-color" => s.inherited.accent_color.as_ref().map_or("auto".to_string(), |c| color(c, s)),
        "caret-color" => color(s.inherited.text.caret_color.as_ref().unwrap_or(&crate::css::values::CssColor::Current), s),
        "scrollbar-color" => s.inherited.text.scrollbar_color.0.as_ref().map_or("auto".to_string(), |c| format!("{} {}", color(&c[0], s), color(&c[1], s))),
        "text-emphasis-position" => {
            use crate::style::TextEmphasisPosition as T;
            match s.text_emphasis_position {
                T::OverRight => "over",
                T::OverLeft => "over left",
                T::UnderRight => "under",
                T::UnderLeft => "under left",
            }
            .to_string()
        }
        "text-underline-position" => return kw(&s.text_underline_position).map(|v| v.replace('-', " ")),
        "text-decoration-color" => color(&s.text_decoration_color, s),
        "row-gap" if s.row_gap.is_normal() => "normal".to_string(),
        "row-gap" => lp_text(&s.row_gap),
        "flex-basis" => size(&s.flex_basis),
        "box-shadow" => shadows_text(&s.box_shadow, true, s),
        "text-shadow" => shadows_text(&s.text_shadow, false, s),
        "transform" => transform_text(&s.transform, el.and_then(size_of)),
        // The resolved value of an origin is the used value, if the element has a box (CSSOM, section 9).
        "transform-origin" | "perspective-origin" => {
            let origin = if name == "transform-origin" { [&s.transform_origin[0], &s.transform_origin[1]] } else { [&s.perspective_origin[0], &s.perspective_origin[1]] };
            let [x, y] = match el.and_then(size_of) {
                Some((w, h)) => [px(origin[0].resolve(w)), px(origin[1].resolve(h))],
                None => origin.map(lp_text),
            };
            match &s.transform_origin[2] {
                z if name == "transform-origin" && z.px != 0.0 => format!("{x} {y} {}", lp_text(z)),
                _ => format!("{x} {y}"),
            }
        }
        "translate" => single_transform_text(&s.translate),
        "rotate" => single_transform_text(&s.rotate),
        "scale" => single_transform_text(&s.scale),
        "perspective" => s.perspective.map_or("none".to_string(), px),
        "transform-style" if s.transform_style == crate::style::TransformStyle::Preserve3d => "preserve-3d".to_string(),
        "transform-style" => "flat".to_string(),
        "backface-visibility" => return kw(&s.backface_visibility),
        "scroll-behavior" => return kw(&s.scroll_behavior),
        "overscroll-behavior-x" => return kw(&s.overscroll_behavior_x),
        "overscroll-behavior-y" => return kw(&s.overscroll_behavior_y),
        "scroll-snap-stop" => return kw(&s.scroll_snap_stop),
        "scroll-snap-type" => {
            let axis = kw(&s.scroll_snap_type.axis)?;
            if s.scroll_snap_type.mandatory { axis + " mandatory" } else { axis }
        }
        "scroll-snap-align" => {
            let [block, inline] = s.scroll_snap_align;
            if block == inline { return kw(&block) } else { format!("{} {}", kw(&block)?, kw(&inline)?) }
        }
        "scroll-padding-top" => size(&s.scroll_padding_top),
        "scroll-padding-right" => size(&s.scroll_padding_right),
        "scroll-padding-bottom" => size(&s.scroll_padding_bottom),
        "scroll-padding-left" => size(&s.scroll_padding_left),
        "scroll-margin-top" => px(s.scroll_margin_top),
        "scroll-margin-right" => px(s.scroll_margin_right),
        "scroll-margin-bottom" => px(s.scroll_margin_bottom),
        "scroll-margin-left" => px(s.scroll_margin_left),
        "contain" => s.contain.text(),
        "content-visibility" => return kw(&s.content_visibility),
        "contain-intrinsic-width" | "contain-intrinsic-height" => {
            let v = if name == "contain-intrinsic-width" { s.contain_intrinsic_width } else { s.contain_intrinsic_height };
            let length = v.length.map_or("none".to_string(), px);
            if v.auto { format!("auto {length}") } else { length }
        }
        "will-change" => crate::css::serialize::will_change_text(&s.will_change.names),
        "zoom" => s.zoom.0.to_string(),
        "overflow-clip-margin" => {
            let m = s.overflow_clip_margin;
            match (m.edge, m.distance) {
                (crate::style::BgBox::PaddingBox, d) => px(d),
                (edge, 0.0) => return kw(&edge),
                (edge, d) => format!("{} {}", kw(&edge)?, px(d)),
            }
        }
        "clip" => s.clip.map_or("auto".to_string(), |edges| {
            let edge = |e: Option<f32>| e.map_or("auto".to_string(), |v| lp_text(&crate::css::values::LP::px(v)));
            format!("rect({})", edges.map(edge).join(", "))
        }),
        "object-position" => format!("{} {}", lp_text(&s.object_position[0]), lp_text(&s.object_position[1])),
        "border-spacing" if s.border_spacing[0] == s.border_spacing[1] => px(s.border_spacing[0]),
        "border-spacing" => format!("{} {}", px(s.border_spacing[0]), px(s.border_spacing[1])),
        _ if name.starts_with("--") => crate::css::functions::without_marks(s.custom.get(name)?).into_owned(),
        _ => return other_text(vm, s, CssProp::from_name(name)?),
    })
}

/// True if the owner of a style is an item of a flex container or of a grid.
fn is_item(vm: &Vm, of: &Owner, s: &ComputedStyle) -> bool {
    use crate::style::Display as D;
    let mut around = match of {
        Owner::Element(el) if vm.style(*el).is_some() => vm.flat_parent_element(*el),
        Owner::Pseudo(el, _) => Some(*el),
        _ => None,
    };
    // An element with `display: contents` has no box.
    let container = loop {
        match around.and_then(|n| Some((n, vm.style(n)?.display))) {
            Some((n, D::Contents)) => around = vm.flat_parent_element(n),
            found => break found.map(|f| f.1),
        }
    };
    matches!(container, Some(D::Flex | D::InlineFlex | D::Grid | D::InlineGrid)) && !matches!(s.display, D::None | D::Contents) && !s.is_out_of_flow()
}

/// The computed value of a longhand that `crate::css::serialize` writes.
fn other_text(vm: &Vm, s: &ComputedStyle, prop: CssProp) -> Option<String> {
    let core = dom::state(vm).page.as_deref();
    let rem = vm.root_element().and_then(|r| vm.style(r)).map_or(16.0, |s| s.rem());
    let (vw, vh) = core.map_or((0.0, 0.0), |c| (c.viewport.width, c.viewport.height));
    let mut ctx = crate::css::values::Ctx::new(s.font_size, rem, vw, vh);
    ctx.dark = s.inherited.dark;
    let url = |url: &str| match core {
        Some(c) => resolved_url(c, url),
        None => url.to_string(),
    };
    crate::css::serialize::Computed { style: s, ctx, color: &|c| color(c, s), url: &url }.text(prop)
}

/// The computed value of `content`: strings without a space between them are one.
fn content_text(vm: &Vm, of: Owner, s: &ComputedStyle) -> String {
    use crate::style::{Content, ContentItem as Item};
    let items = match &s.content {
        Content::None if !matches!(of, Owner::Element(_)) => return "none".to_string(),
        Content::None | Content::Normal => return "normal".to_string(),
        Content::Items(items) => items,
    };
    let mut list: Vec<Item> = Vec::new();
    for item in items.iter() {
        match (list.last_mut(), item.clone()) {
            (Some(Item::Text(text)), Item::Text(more)) => text.push_str(&more),
            (_, item) => list.push(item),
        }
    }
    let core = dom::state(vm).page.as_deref();
    crate::css::serialize::content_list_text(&list, &|url| core.map_or(url.to_string(), |c| resolved_url(c, url)))
}

/// The text of a URL in a computed value. An empty URL and a fragment stay.
fn resolved_url(core: &crate::page::Core, url: &str) -> String {
    if url.is_empty() || url.starts_with('#') { url.to_string() } else { crate::navigate::resolve(&core.base_url, url) }
}

/// The names of the longhands of a computed style, in lexicographical order (CSSOM, `getComputedStyle`). The
/// custom properties of the element are not in the list.
fn computed_names(c: &Collection) -> &'static [&'static str] {
    if matches!(c.kind, Kind::Computed(StyleOf::Nothing)) {
        return &[];
    }
    static NAMES: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        let mut names: Vec<&str> = CssProp::ALL.iter().filter(|p| !p.is_part()).map(|p| p.name()).chain(LOGICAL_LONGHANDS).collect();
        // Each browser has the names with a prefix at the end.
        names.sort_unstable_by_key(|name| (name.starts_with('-'), *name));
        names
    })
}

fn computed_value(vm: &mut Vm, el: NodeId, of: StyleOf, name: &str) -> String {
    // The style must be current.
    with_core(vm, |vm, core| core.update_layout(vm));
    let style = match of {
        StyleOf::Element => with_core(vm, |vm, core| core.style_of(vm, el)).flatten(),
        StyleOf::Pseudo(pseudo) => with_core(vm, |vm, core| core.pseudo_style(vm, el, pseudo)).flatten(),
        StyleOf::Bar(piece) => with_core(vm, |vm, core| core.bar_style(vm, el, piece)).flatten(),
        StyleOf::Highlight(ref name) => with_core(vm, |vm, core| core.highlight_style(vm, el, name)).flatten(),
        StyleOf::Nothing => None,
    };
    with_core(vm, |vm, core| vm.steps = vm.steps.saturating_add(std::mem::take(&mut core.style_work)));
    let Some(mut style) = style else { return String::new() };
    // The used values are the values of the box of the element (`USED`).
    let slot = style.clone();
    // The values of a box with an anchor are the ones of its position option.
    if of == StyleOf::Element && crate::css::properties::position_try_property(name) {
        if let Some(option) = with_core(vm, |_, core| core.option_style(el)).flatten() {
            style = option;
        }
        if style.has_anchor_lengths() {
            // No layout has the box: the functions have no anchor.
            let mut own = (*style).clone();
            own.place_anchors(&mut |_, _| None);
            style = std::rc::Rc::new(own);
        }
    }
    if let Some(element) = vm.element(el).filter(|e| of == StyleOf::Element && (crate::svg::style::GEOMETRY.contains(&name) || name == "d") && e.name.ns == html5ever::ns!(svg)) {
        let mut own = (*style).clone();
        crate::svg::inline::fill_geometry(element, &mut own);
        style = std::rc::Rc::new(own);
    }
    let owner = if of == StyleOf::Element { Owner::Element(el) } else { Owner::Pseudo(el, &slot) };
    if style.used_zoom() != 1.0 {
        style = std::rc::Rc::new(style.without_zoom());
    }
    // A flow-relative name has the value of the physical side for the writing mode and the direction.
    let longhand = |name: &str| {
        let physical = LOGICAL_LONGHANDS.contains(&name).then(|| CssProp::from_name(canonical_name(name))).flatten();
        let physical = physical.map(|p| p.physical(crate::writing::Mode::of(style.writing_mode), style.direction).name());
        computed_text(vm, owner, &style, physical.unwrap_or(name)).unwrap_or_default()
    };
    let Some(names) = longhand_names(name) else { return longhand(name) };
    // As in Chrome, a shorthand has the template of the style, and the tracks of the layout only without a template.
    let template = |name: &str| match name {
        "grid-template-columns" => Some(&style.grid_template_columns),
        "grid-template-rows" => Some(&style.grid_template_rows),
        _ => None,
    };
    let value = |name: &&str| match template(name).filter(|t| !t.is_empty()) {
        Some(t) => crate::css::serialize::tracks_text(t, &lp_text),
        None => longhand(name),
    };
    let mut values: Vec<String> = names.iter().map(value).collect();
    if name == "animation" {
        // The text of the longhand for `auto` is `0s`, and the shorthand has no duration then.
        let text = |v: &f32| if *v == 0.0 && v.is_sign_negative() { "auto".to_string() } else { format!("{}s", number_text(v / 1000.0)) };
        values[0] = style.animation_duration.0.iter().map(text).collect::<Vec<_>>().join(", ");
    }
    let values: Vec<&str> = values.iter().map(String::as_str).collect();
    crate::css::serialize::shorthand_text(name, &values, Some(&own_color(&style).1)).unwrap_or_default()
}

// ---- The hooks ----

fn key_name(vm: &Vm, key: PropKey) -> Option<String> {
    match key {
        PropKey::Atom(a) => Some(vm.heap.atom_to_rust(a)),
        _ => None,
    }
}

fn get_own(vm: &mut Vm, o: ObjId, key: PropKey) -> Option<Prop> {
    let c = data(vm, o)?;
    let read_only = |value: Value| Some(Prop::Data { value, flags: ENUMERABLE | CONFIGURABLE });
    let writable = |value: Value| Some(Prop::Data { value, flags: WEC });
    match (&c.kind, key) {
        (Kind::Tokens(_), PropKey::Index(i)) => {
            let (t, work) = (tokens(vm, c).into_iter().nth(i as usize), token_text(vm, c).len() as u64);
            vm.steps += work;
            read_only(vm.str(&t?))
        }
        (Kind::Attrs, _) => {
            let root = c.root;
            let (ns, local) = match key {
                PropKey::Index(i) => attr_at(vm, c, i as usize)?,
                _ => {
                    // The names of the properties are the qualified names. For an HTML element in an HTML
                    // document, a name with an ASCII upper case letter is not a property (DOM, section 4.9.1).
                    let name = key_name(vm, key)?;
                    let el = root_node(vm, c)?;
                    if super::node::html_name(vm, el, &name) != name {
                        return None;
                    }
                    let found = attr_by_name(vm, el, &name)?;
                    if !named_shows(vm, o, key) {
                        return None;
                    }
                    found
                }
            };
            let a = attr_object(vm, root, &ns, &local);
            Some(Prop::Data { value: a, flags: if matches!(key, PropKey::Index(_)) { ENUMERABLE | CONFIGURABLE } else { CONFIGURABLE } })
        }
        (Kind::Dataset, _) => {
            let root = root_node(vm, c)?;
            let name = match key {
                PropKey::Index(_) => vm.key_display(key),
                _ => key_name(vm, key)?,
            };
            let attr = dataset_attr(&name);
            let v = vm.attr(root, &attr)?.to_string();
            writable(vm.str(&v))
        }
        (Kind::Style | Kind::RuleStyle(_), PropKey::Atom(_)) => {
            let name = member_name(&c.kind, &key_name(vm, key)?)?;
            let v = block(vm, o).ok()??.value(&name);
            writable(vm.str(&v))
        }
        (Kind::Style | Kind::RuleStyle(_), PropKey::Index(i)) => {
            let name = block(vm, o).ok()??.name(i as usize)?.to_string();
            read_only(vm.str(&name))
        }
        (Kind::Computed(_), PropKey::Index(i)) => read_only(vm.str(computed_names(c).get(i as usize)?)),
        (Kind::Computed(pseudo), PropKey::Atom(_)) => {
            let pseudo = pseudo.clone();
            let name = css_name(&key_name(vm, key)?)?;
            let el = root_node(vm, c)?;
            let v = computed_value(vm, el, pseudo, &name);
            read_only(vm.str(&v))
        }
        (Kind::Style | Kind::RuleStyle(_) | Kind::Computed(_), _) => None,
        (Kind::Rules, PropKey::Index(i)) => {
            let rule = rules(vm, c).get(i as usize).copied()?;
            read_only(rule)
        }
        (_, PropKey::Index(i)) => read_only(node_at(vm, o, i as usize)?),
        (Kind::All, PropKey::Atom(_)) => {
            let name = key_name(vm, key)?;
            if !named_shows(vm, o, key) {
                return None;
            }
            let found = all_named(vm, o, name)?;
            Some(Prop::Data { value: found, flags: CONFIGURABLE })
        }
        (Kind::Children | Kind::Tag(_) | Kind::TagNs(..) | Kind::Class(_) | Kind::WindowNames(_) | Kind::Tags(..) | Kind::FormElements | Kind::Listed | Kind::Options | Kind::SelectedOptions | Kind::AllNamed(_) | Kind::Anchors | Kind::ChildTags(_) | Kind::TableRows, PropKey::Atom(_)) => {
            let name = key_name(vm, key)?;
            // The check of the prototypes is first: a read of `length` must not search the nodes.
            if !named_shows(vm, o, key) {
                return None;
            }
            let found = named_member(vm, o, &name)?;
            Some(Prop::Data { value: found, flags: CONFIGURABLE })
        }
        _ => None,
    }
}

/// A named property of a collection shows: the prototypes have no property with the name (WebIDL, the named
/// property visibility algorithm), and the code that reads is not the bindings. Without the rule, an element
/// with the id `length` or `item` is in the place of the member of the interface, for a script and for the
/// bindings.
fn named_shows(vm: &mut Vm, o: ObjId, key: PropKey) -> bool {
    if vm.heap.trusted {
        return false;
    }
    match vm.heap.proto_of(o).as_obj() {
        Some(proto) => !vm.has_property(proto, key).unwrap_or(true),
        None => true,
    }
}

/// The elements whose `name` attribute is a name in `document.all` (HTML Standard, "all"-named elements).
const NAMED_IN_ALL: &[&str] =
    &["a", "button", "embed", "form", "frame", "frameset", "iframe", "img", "input", "map", "meta", "object", "select", "textarea"];

fn is_named_in_all(vm: &Vm, n: NodeId, name: &str) -> bool {
    vm.attr(n, "id") == Some(name) || (vm.attr(n, "name") == Some(name) && NAMED_IN_ALL.iter().any(|t| vm.is_html(n, t)))
}

/// The element of `document.all` with a name, or a collection if there is more than one.
fn all_named(vm: &mut Vm, o: ObjId, name: String) -> Option<Value> {
    if name.is_empty() {
        return None;
    }
    let root = data(vm, o)?.root;
    let list = new(vm, root, Kind::AllNamed(name));
    let found = list.as_obj().expect("a collection");
    match count(vm, found) {
        0 => None,
        1 => node_at(vm, found, 0),
        _ => Some(list),
    }
}

/// `document.all.item(nameOrIndex)`, and a call of `document.all`.
fn all_item(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let o = this_all(vm, this)?;
    let what = arg(args, 0);
    if what.is_undefined() {
        return Ok(Value::NULL);
    }
    let key = vm.to_key(what)?;
    Ok(match key {
        PropKey::Index(i) => node_at(vm, o, i as usize),
        PropKey::Atom(a) => {
            let name = vm.heap.atom_to_rust(a);
            all_named(vm, o, name)
        }
        _ => return vm.type_err("A symbol is not a name"),
    }
    .unwrap_or(Value::NULL))
}

fn all_named_item(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let o = this_all(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    Ok(all_named(vm, o, name).unwrap_or(Value::NULL))
}

fn this_all(vm: &mut Vm, this: Value) -> JsResult<ObjId> {
    let o = this_collection(vm, this)?;
    match data(vm, o) {
        Some(Collection { kind: Kind::All, .. }) => Ok(o),
        _ => vm.type_err("Illegal invocation"),
    }
}

/// The elements of a list that have this id or this name.
fn with_name(vm: &Vm, list: &[Value], name: &str) -> Vec<Value> {
    let has = |n: NodeId| vm.attr(n, "id") == Some(name) || vm.attr(n, "name") == Some(name);
    list.iter().copied().filter(|v| NodeId::from_value(vm, *v).is_some_and(has)).collect()
}

/// The value of a named property of a collection of elements. Two or more controls of a form with one name give a
/// `RadioNodeList` (HTML, 2.6.4.2).
fn named_member(vm: &mut Vm, o: ObjId, name: &str) -> Option<Value> {
    if let Some(list) = data(vm, o)?.radios.iter().find(|(n, _)| &**n == name).map(|(_, v)| *v) {
        // The list keeps its nodes, so this does not search the controls for each read.
        if count(vm, list.as_obj()?) > 1 {
            return Some(list);
        }
    }
    let list = nodes(vm, o);
    vm.steps += list.len() as u64;
    let c = data(vm, o)?;
    if let (Kind::FormElements, false) = (&c.kind, name.is_empty()) {
        if with_name(vm, &list, name).len() > 1 {
            return Some(radio_list(vm, o, name));
        }
    }
    named(vm, &list, name)
}

fn radio_list(vm: &mut Vm, elements: ObjId, name: &str) -> Value {
    let c = data(vm, elements).expect("a collection");
    if let Some((_, v)) = c.radios.iter().find(|(n, _)| &**n == name) {
        return *v;
    }
    let root = c.root;
    let list = new(vm, root, Kind::Controls(name.to_string()));
    let c = vm.host_data_mut::<Collection>(Value::obj(elements)).expect("a collection");
    if c.radios.len() == MAX_RADIOS {
        c.radios.remove(0);
    }
    c.radios.push((name.into(), list));
    vm.note_host_bytes(name.len());
    list
}

/// The first element of a list that has this id or this name.
fn named(vm: &Vm, list: &[Value], name: &str) -> Option<Value> {
    if name.is_empty() {
        return None;
    }
    list.iter().copied().find(|v| {
        NodeId::from_value(vm, *v).is_some_and(|n| vm.attr(n, "id") == Some(name) || vm.attr(n, "name") == Some(name))
    })
}

fn set(vm: &mut Vm, o: ObjId, key: PropKey, value: Value) -> JsResult<Option<bool>> {
    let Some(c) = data(vm, o) else { return Ok(None) };
    let root = root_node(vm, c);
    match (&c.kind, key) {
        (Kind::Dataset, _) => {
            let Some(el) = root else { return Ok(None) };
            let attr = dataset_attr(&vm.key_display(key));
            let v = string(vm, value)?;
            set_attribute(vm, el, &attr, &v)?;
            Ok(Some(true))
        }
        (Kind::Style | Kind::RuleStyle(_), PropKey::Atom(_)) => {
            let Some(name) = key_name(vm, key).and_then(|n| member_name(&c.kind, &n)) else { return Ok(None) };
            let v = if value.is_null() { String::new() } else { string(vm, value)? };
            change_block(vm, o, |block| block.set(&name, &v, false))?;
            Ok(Some(true))
        }
        (Kind::Computed(_), PropKey::Atom(_)) => Ok(key_name(vm, key).and_then(|n| css_name(&n)).map(|_| false)),
        (Kind::Style | Kind::RuleStyle(_) | Kind::Computed(_), _) => Ok(None),
        (Kind::Options, PropKey::Index(_)) => match c.root.as_obj() {
            Some(select) => select_set(vm, select, key, value),
            None => Ok(None),
        },
        (_, PropKey::Index(_)) => Ok(Some(false)),
        _ => Ok(None),
    }
}

fn delete(vm: &mut Vm, o: ObjId, key: PropKey) -> JsResult<Option<bool>> {
    let Some(c) = data(vm, o) else { return Ok(None) };
    if let (Kind::Dataset, Some(el)) = (&c.kind, root_node(vm, c)) {
        let attr = dataset_attr(&vm.key_display(key));
        remove_attribute(vm, el, &attr)?;
        return Ok(Some(true));
    }
    Ok(None)
}

fn own_keys(vm: &mut Vm, o: ObjId) -> Vec<PropKey> {
    let Some(c) = data(vm, o) else { return Vec::new() };
    let count = match &c.kind {
        Kind::Tokens(_) => tokens(vm, c).len(),
        Kind::Attrs => attr_count(vm, c),
        Kind::Dataset => {
            // The attributes without a namespace whose names start with "data-" (HTML, section 3.2.6.6).
            let attrs = root_node(vm, c).and_then(|n| vm.element(n)).map(|e| &e.attrs[..]).unwrap_or_default();
            let names: Vec<String> = attrs.iter().filter(|a| a.name.ns.is_empty()).filter_map(|a| dataset_name(&a.name.local)).collect();
            return names.iter().map(|n| vm.key(n)).collect();
        }
        Kind::Style | Kind::RuleStyle(_) | Kind::Computed(_) => {
            let descriptors = matches!(c.kind, Kind::RuleStyle(BlockKind::FontFace | BlockKind::Function));
            let count = if let Kind::Computed(_) = c.kind { computed_names(c).len() } else { block(vm, o).ok().flatten().map_or(0, |b| b.len()) };
            let names = if descriptors { &[] } else { crate::css::properties::member_names() };
            let mut keys: Vec<PropKey> = (0..count as u32).map(PropKey::Index).collect();
            keys.extend(names.iter().map(|n| vm.key(n)));
            return keys;
        }
        Kind::Rules => rules(vm, c).len(),
        _ => count(vm, o),
    };
    (0..count as u32).map(PropKey::Index).collect()
}

// ---- The named properties of a form and of a document ----

pub(crate) static NAMED_NODE_HOOKS: HostHooks = HostHooks { get_own: Some(node_get_own), ..HostHooks::NONE };
pub(crate) static FORM_HOOKS: HostHooks = HostHooks { get_own: Some(form_get_own), own_keys: Some(list_keys), ..HostHooks::NONE };
pub(crate) static SELECT_HOOKS: HostHooks = HostHooks { get_own: Some(select_get_own), set: Some(select_set), own_keys: Some(list_keys), ..HostHooks::NONE };

/// The `elements` of a form, or the `options` of a `select` element.
fn list_of(vm: &mut Vm, o: ObjId) -> Option<ObjId> {
    let kind = if vm.is_html(NodeId(o.0), "form") { Kind::FormElements } else { Kind::Options };
    cached(vm, Value::obj(o), SLOT_LIST, kind).as_obj()
}

fn list_keys(vm: &mut Vm, o: ObjId) -> Vec<PropKey> {
    let count = list_of(vm, o).map_or(0, |list| count(vm, list));
    (0..count as u32).map(PropKey::Index).collect()
}

fn form_get_own(vm: &mut Vm, o: ObjId, key: PropKey) -> Option<Prop> {
    match key {
        PropKey::Index(i) => {
            let list = list_of(vm, o)?;
            Some(Prop::Data { value: node_at(vm, list, i as usize)?, flags: ENUMERABLE | CONFIGURABLE })
        }
        _ => node_get_own(vm, o, key),
    }
}

fn select_get_own(vm: &mut Vm, o: ObjId, key: PropKey) -> Option<Prop> {
    let PropKey::Index(i) = key else { return None };
    let list = list_of(vm, o)?;
    Some(Prop::Data { value: node_at(vm, list, i as usize)?, flags: ENUMERABLE | CONFIGURABLE | WRITABLE })
}

/// `select[2] = option`: the bindings do the steps ("set the value of a new indexed property", HTML, 2.6.4.3).
fn select_set(vm: &mut Vm, o: ObjId, key: PropKey, value: Value) -> JsResult<Option<bool>> {
    let PropKey::Index(i) = key else { return Ok(None) };
    super::hook(vm, "setOption", &[Value::obj(o), Value::num(i as f64), value])?;
    Ok(Some(true))
}

fn node_get_own(vm: &mut Vm, o: ObjId, key: PropKey) -> Option<Prop> {
    // The names of a document and of a form hide the members of the interface, as the HTML Standard says for
    // a script. The bindings read the members: an `img` with the name `createTextNode` must not be the
    // function that `append` calls.
    if vm.heap.trusted {
        return None;
    }
    let name = key_name(vm, key)?;
    let n = NodeId(o.0);
    let found = if vm.kind(n) == NodeKind::Document {
        // Most reads of a property find no name. The table changes only when an element that gives a name
        // comes, goes, or gets another name (`DomTree::names_version`): a script that builds a tree reads
        // `document.createElement` for each node, and that read must not walk the document.
        // The table is for the document of the page. Another document is small: the search reads its tree.
        let version = vm.names_version();
        if n == vm.document() && js(vm).names.0 != version {
            let mut names = Vec::new();
            for d in vm.descendants(n) {
                if dom::NAMED_ELEMENTS.iter().any(|t| vm.is_html(d, t)) {
                    if let Some(v) = vm.attr(d, "name").filter(|v| !v.is_empty()) {
                        names.push(v.to_string());
                    }
                }
            }
            js_mut(vm).names = (version, names);
        }
        if n == vm.document() && !js(vm).names.1.contains(&name) {
            return None;
        }
        vm.descendants(n)
            .into_iter()
            .find(|d| dom::NAMED_ELEMENTS.iter().any(|t| vm.is_html(*d, t)) && vm.attr(*d, "name") == Some(name.as_str()))?
    } else {
        let listed = |d: NodeId| is_form_control(vm, d);
        let named = |d: NodeId| vm.attr(d, "name") == Some(name.as_str()) || vm.attr(d, "id") == Some(name.as_str());
        if dom::in_doc(vm, n) {
            // Most reads of a property find no control (`form.appendChild`). The tables of the names and of the ids
            // of the document give the elements with the name: the search does not walk the document.
            let doc = vm.document_of(n);
            let ours = |d: NodeId| dom::in_doc(vm, d) && vm.document_of(d) == doc && named(d) && listed(d) && crate::forms::form_owner(vm, d) == Some(n);
            let mut all = [Table::Name, Table::Id].into_iter().flat_map(|t| dom::indexed(vm, doc, t, &name)).filter(|d| ours(*d));
            let Some(first) = all.next() else {
                drop(all);
                if ![Table::Name, Table::Id].into_iter().flat_map(|t| dom::indexed(vm, doc, t, &name)).any(|d| vm.is_html(d, "img")) {
                    return None;
                }
                return form_image(vm, n, &name);
            };
            // An element can be in the two tables.
            if all.any(|d| d != first) {
                drop(all);
                return controls(vm, o, name);
            }
            first
        } else {
            let top = vm.root_of(n);
            let mut found = crate::forms::owned_by(vm, top, Some(n)).into_iter().filter(|d| listed(*d) && named(*d));
            let Some(first) = found.next() else {
                return form_image(vm, n, &name);
            };
            if found.next().is_some() {
                return controls(vm, o, name);
            }
            first
        }
    };
    Some(Prop::Data { value: found.value(), flags: CONFIGURABLE })
}

/// The first `img` element of a form with a name that no control has. The nearest `form` ancestor of the image is its form.
fn form_image(vm: &mut Vm, form: NodeId, name: &str) -> Option<Prop> {
    let all = vm.descendants(form);
    vm.steps += all.len() as u64;
    let named = |d: NodeId| vm.attr(d, "name") == Some(name) || vm.attr(d, "id") == Some(name);
    let of_form = |d: NodeId| std::iter::successors(vm.parent(d), |p| vm.parent(*p)).find(|p| vm.is_html(*p, "form")) == Some(form);
    let image = all.into_iter().find(|d| vm.is_html(*d, "img") && named(*d) && of_form(*d))?;
    Some(Prop::Data { value: image.value(), flags: CONFIGURABLE })
}

/// The property of a form for a name that two or more controls have.
fn controls(vm: &mut Vm, form: ObjId, name: String) -> Option<Prop> {
    let elements = list_of(vm, form)?;
    Some(Prop::Data { value: named_member(vm, elements, &name)?, flags: CONFIGURABLE })
}

// ---- The native functions ----

fn this_collection(vm: &mut Vm, this: Value) -> JsResult<ObjId> {
    vm.check_host_this::<Collection>(this)
}

fn length(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let o = this_collection(vm, this)?;
    let c = data(vm, o).expect("a collection");
    let n = match &c.kind {
        Kind::Tokens(_) => {
            let (n, work) = (tokens(vm, c).len(), token_text(vm, c).len() as u64);
            vm.steps += work;
            n
        }
        Kind::Attrs => attr_count(vm, c),
        Kind::Style | Kind::RuleStyle(_) => block(vm, o)?.map_or(0, |b| b.len()),
        Kind::Computed(_) => computed_names(c).len(),
        Kind::Rules => rules(vm, c).len(),
        Kind::Dataset => 0,
        _ => count(vm, o),
    };
    Ok(Value::int(n as i32))
}

fn item(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let o = this_collection(vm, this)?;
    let i = vm.to_number(arg(args, 0))?;
    if !(0.0..4294967295.0).contains(&i) {
        return Ok(Value::NULL);
    }
    let is_style = matches!(data(vm, o).expect("a collection").kind, Kind::Style | Kind::RuleStyle(_) | Kind::Computed(_));
    Ok(match get_own(vm, o, PropKey::Index(i as u32)) {
        Some(Prop::Data { value, .. }) => value,
        _ if is_style => vm.str(""),
        _ => Value::NULL,
    })
}

fn named_item(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let o = this_collection(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    if let Kind::Attrs = data(vm, o).expect("a collection").kind {
        let root = data(vm, o).expect("a collection").root;
        let found = NodeId::from_value(vm, root).and_then(|el| attr_by_name(vm, el, &name));
        return Ok(match found {
            Some((ns, local)) => attr_object(vm, root, &ns, &local),
            None => Value::NULL,
        });
    }
    Ok(named_member(vm, o, &name).unwrap_or(Value::NULL))
}

/// `$.owner(collection, kind)`: the element of a token list, of a style object, or of a list of options.
/// The prelude uses it as the brand check of its functions.
fn internal_owner(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let o = this_collection(vm, arg(args, 0))?;
    let want = string(vm, arg(args, 1))?;
    let c = data(vm, o).expect("a collection");
    // `tokensAttr` gives the name of the attribute of a token list.
    if let (Kind::Tokens(attr), "tokensAttr") = (&c.kind, want.as_str()) {
        let attr = *attr;
        return Ok(vm.str(attr));
    }
    let ok = matches!(
        (&c.kind, want.as_str()),
        (Kind::Tokens(_), "tokens") | (Kind::Style, "style") | (Kind::Computed(_), "computed") | (Kind::Options, "options") | (Kind::Controls(_), "controls") | (Kind::Attrs, "attrs")
    ) || want == "list";
    if !ok {
        return vm.type_err("Illegal invocation");
    }
    Ok(c.root)
}

/// `$.collection(root, kind)`: `formElements`, `options`, `computed`, `tokens:<attribute>`.
fn internal_collection(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    // The root of the style of a rule is the rule. The bindings give it after a brand check.
    if string(vm, arg(args, 1))? == "ruleStyle" {
        let kind = BlockKind::of_rule(&string(vm, arg(args, 2))?);
        return Ok(new(vm, arg(args, 0), Kind::RuleStyle(kind)));
    }
    if string(vm, arg(args, 1))? == "rules" {
        return Ok(new(vm, arg(args, 0), Kind::Rules));
    }
    super::this_node(vm, arg(args, 0))?;
    let kind = match string(vm, arg(args, 1))?.as_str() {
        "formElements" => return Ok(cached(vm, arg(args, 0), SLOT_LIST, Kind::FormElements)),
        "options" => return Ok(cached(vm, arg(args, 0), SLOT_LIST, Kind::Options)),
        "selectedOptions" => Kind::SelectedOptions,
        "all" => Kind::All,
        "forms" => Kind::Tags(&["form"], false),
        "images" => Kind::Tags(&["img"], false),
        "links" => Kind::Tags(&["a", "area"], true),
        "scripts" => Kind::Tags(&["script"], false),
        "embeds" => Kind::Tags(&["embed"], false),
        "applets" => Kind::Tags(&[], false),
        "anchors" => Kind::Anchors,
        "static" => {
            let list = arg(args, 2);
            Kind::Static(vm.array_elems(list).to_vec())
        }
        "part" => Kind::Tokens("part"),
        "listed" => Kind::Listed,
        "datalistOptions" => Kind::Tags(&["option"], false),
        "areas" => Kind::Tags(&["area"], false),
        "htmlFor" => Kind::Tokens("for"),
        "sizes" => Kind::Tokens("sizes"),
        "tBodies" => Kind::ChildTags(&["tbody"]),
        "sectionRows" => Kind::ChildTags(&["tr"]),
        "cells" => Kind::ChildTags(&["td", "th"]),
        "tableRows" => Kind::TableRows,
        "computed" => {
            let pseudo = args.get(2).copied();
            Kind::Computed(match pseudo {
                Some(text) => StyleOf::parse(&string(vm, text)?),
                None => StyleOf::Element,
            })
        }
        "linkRel" | "sheetRel" => Kind::Tokens("rel"),
        "sandbox" => Kind::Tokens("sandbox"),
        "controlsList" => Kind::Tokens("controlslist"),
        _ => return vm.type_err("The collection kind is not known"),
    };
    Ok(new(vm, arg(args, 0), kind))
}

/// The style object, and the element with the pseudo-element for a computed style.
type ThisStyle = (ObjId, Option<(NodeId, StyleOf)>);

fn this_style(vm: &mut Vm, this: Value) -> JsResult<ThisStyle> {
    let o = this_collection(vm, this)?;
    let c = data(vm, o).expect("a collection");
    match (&c.kind, root_node(vm, c)) {
        (Kind::Style, Some(_)) | (Kind::RuleStyle(_), _) => Ok((o, None)),
        (Kind::Computed(pseudo), Some(el)) => Ok((o, Some((el, pseudo.clone())))),
        _ => vm.type_err("Illegal invocation"),
    }
}

/// The style object of a call that changes it. A computed style is read-only.
fn this_writable(vm: &mut Vm, this: Value) -> JsResult<ObjId> {
    match this_style(vm, this)? {
        (o, None) => Ok(o),
        _ => super::dom_err(vm, "NoModificationAllowedError", "A computed style is read-only"),
    }
}

/// Changes the declaration block of a style object. `change` gives true if the block changed.
fn change_block(vm: &mut Vm, o: ObjId, change: impl FnOnce(&mut Block) -> bool) -> JsResult<()> {
    let Some(mut block) = block(vm, o)? else { return Ok(()) };
    if change(&mut block) {
        store_block(vm, o, &block)?;
    }
    Ok(())
}

fn css_text(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let (o, _) = this_style(vm, this)?;
    let text = block(vm, o)?.map(|b| b.text()).unwrap_or_default();
    Ok(vm.str(&text))
}

fn set_css_text(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let o = this_writable(vm, this)?;
    let block = css_argument(vm, arg(args, 0))?;
    store_block(vm, o, &block)?;
    Ok(Value::UNDEFINED)
}

/// The declarations of a value that a script gives to `cssText`. `null` is the empty text.
fn css_argument(vm: &mut Vm, v: Value) -> JsResult<Block> {
    let text = if v.is_null() { String::new() } else { string(vm, v)? };
    super::count_css(vm, text.len())?;
    Ok(Block::parse(&text, super::has_quirks(vm)))
}

/// `element.style = text` sets the `cssText` of the style of the element.
pub(crate) fn set_element_css(vm: &mut Vm, el: NodeId, v: Value) -> R {
    let block = css_argument(vm, v)?;
    set_style(vm, el, &block.text())?;
    Ok(Value::UNDEFINED)
}

/// `$.styleText(style)` and `$.setStyleText(style, text)`: `cssText` of a style object for the bindings.
fn style_text(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    css_text(vm, arg(args, 0), &[])
}

fn set_style_text(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    set_css_text(vm, arg(args, 0), &[arg(args, 1)])
}

fn get_property_value(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let (o, computed) = this_style(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    let Some(name) = style_name(vm, o, &name) else { return Ok(vm.str("")) };
    let v = match computed {
        Some((el, pseudo)) => computed_value(vm, el, pseudo, &name),
        None => block(vm, o)?.map(|b| b.value(&name)).unwrap_or_default(),
    };
    Ok(vm.str(&v))
}

fn get_property_priority(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let (o, _) = this_style(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    let important = match (style_name(vm, o, &name), block(vm, o)?) {
        (Some(name), Some(block)) => block.important(&name),
        _ => false,
    };
    Ok(vm.str(if important { "important" } else { "" }))
}

fn set_property(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let o = this_writable(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    let value = if arg(args, 1).is_null() { String::new() } else { string(vm, arg(args, 1))? };
    let priority = if arg(args, 2).is_nullish() { String::new() } else { string(vm, arg(args, 2))? };
    let important = priority.eq_ignore_ascii_case("important");
    if let Some(name) = style_name(vm, o, &name).filter(|_| important || priority.is_empty()) {
        change_block(vm, o, |block| block.set(&name, &value, important))?;
    }
    Ok(Value::UNDEFINED)
}

fn remove_property(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let o = this_writable(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    let mut old = String::new();
    if let Some(name) = style_name(vm, o, &name) {
        change_block(vm, o, |block| {
            old = block.value(&name);
            block.remove(&name)
        })?;
    }
    Ok(vm.str(&old))
}

/// `parentRule`: the rule of the style object of a rule, or null.
fn parent_rule(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let (o, _) = this_style(vm, this)?;
    let c = data(vm, o).expect("a collection");
    Ok(if matches!(c.kind, Kind::RuleStyle(_)) { c.root } else { Value::NULL })
}

fn this_attr(vm: &mut Vm, this: Value) -> JsResult<()> {
    vm.check_host_this::<AttrRef>(this).map(|_| ())
}

fn attr_ref(vm: &Vm, this: Value) -> &AttrRef {
    vm.host_data::<AttrRef>(this).expect("an attribute")
}

fn attr_name(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    this_attr(vm, this)?;
    let name = attr_ref(vm, this).qualified_name();
    Ok(vm.str(&name))
}

fn attr_local_name(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    this_attr(vm, this)?;
    let name = attr_ref(vm, this).local.clone();
    Ok(vm.str(&name))
}

fn attr_value(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    this_attr(vm, this)?;
    let v = attr_text(vm, attr_ref(vm, this));
    Ok(vm.str(&v))
}

fn set_attr_value(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    this_attr(vm, this)?;
    let v = string(vm, arg(args, 0))?;
    set_attr_text(vm, this, v)?;
    Ok(Value::UNDEFINED)
}

fn attr_owner(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    this_attr(vm, this)?;
    let a = attr_ref(vm, this);
    let has = a.element(vm).is_some_and(|e| vm.element(e).is_some_and(|e| e.find_ns(a.ns(), &a.local).is_some()));
    Ok(if has { a.element } else { nv(None) })
}

fn attr_namespace(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    this_attr(vm, this)?;
    let ns = attr_ref(vm, this).namespace.clone();
    Ok(opt_str(vm, ns.as_deref()))
}

fn attr_prefix(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    this_attr(vm, this)?;
    let prefix = attr_ref(vm, this).prefix.clone();
    Ok(opt_str(vm, prefix.as_deref()))
}

fn attr_specified(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    this_attr(vm, this)?;
    Ok(Value::TRUE)
}

/// The element of a `NamedNodeMap`.
fn this_attr_map(vm: &mut Vm, this: Value) -> JsResult<NodeId> {
    let o = this_collection(vm, this)?;
    let c = data(vm, o).expect("a collection");
    match (&c.kind, root_node(vm, c)) {
        (Kind::Attrs, Some(el)) => Ok(el),
        _ => vm.type_err("Illegal invocation"),
    }
}

/// A namespace argument (`DOMString?`): "" for null and for the empty string.
pub(crate) fn namespace_arg(vm: &mut Vm, v: Value) -> JsResult<String> {
    if v.is_nullish() {
        return Ok(String::new());
    }
    string(vm, v)
}

/// The `Attr` object of the attribute with a namespace and a local name, or null.
fn attr_ns_object(vm: &mut Vm, el: NodeId, ns: &str, local: &str) -> Value {
    let has = vm.element(el).is_some_and(|e| e.find_ns(ns, local).is_some());
    if has {
        attr_object(vm, el.value(), ns, local)
    } else {
        Value::NULL
    }
}

/// `getNamedItemNS` of `NamedNodeMap`.
fn get_named_item_ns(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_attr_map(vm, this)?;
    let ns = namespace_arg(vm, arg(args, 0))?;
    let local = string(vm, arg(args, 1))?;
    Ok(attr_ns_object(vm, el, &ns, &local))
}

/// Removes the attribute with a namespace and a local name and gives its `Attr` object, or throws a
/// `NotFoundError`. `shown` is the name for the message.
fn remove_found(vm: &mut Vm, el: NodeId, found: Option<(String, String)>, shown: &str) -> R {
    let Some((ns, local)) = found.filter(|(ns, local)| vm.element(el).is_some_and(|e| e.find_ns(ns, local).is_some())) else {
        return super::dom_err(vm, "NotFoundError", &format!("The element has no attribute '{shown}'"));
    };
    let a = attr_object(vm, el.value(), &ns, &local);
    remove_attribute_ns(vm, el, &ns, &local)?;
    Ok(a)
}

/// `removeNamedItem` of `NamedNodeMap`: "remove an attribute by name".
fn remove_named_item(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_attr_map(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    let found = attr_by_name(vm, el, &name);
    remove_found(vm, el, found, &name)
}

/// `removeNamedItemNS` of `NamedNodeMap`.
fn remove_named_item_ns(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_attr_map(vm, this)?;
    let ns = namespace_arg(vm, arg(args, 0))?;
    let local = string(vm, arg(args, 1))?;
    remove_found(vm, el, Some((ns, local.clone())), &local)
}

/// `getAttributeNodeNS` of `Element`.
fn get_attribute_node_ns(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let ns = namespace_arg(vm, arg(args, 0))?;
    let local = string(vm, arg(args, 1))?;
    Ok(attr_ns_object(vm, el, &ns, &local))
}

/// `removeAttributeNode` of `Element`.
fn remove_attribute_node(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_el(vm, this)?;
    let attr = arg(args, 0);
    let Some(a) = attr_data(vm, attr) else { return vm.type_err("The argument is not an Attr") };
    if a.element != el.value() {
        return super::dom_err(vm, "NotFoundError", "The attribute is not an attribute of this element");
    }
    let (ns, local) = (a.ns().to_string(), a.local.clone());
    remove_attribute_ns(vm, el, &ns, &local)?;
    Ok(attr)
}

/// `setNamedItem` and `setNamedItemNS` of `NamedNodeMap`.
fn set_named_item(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let el = this_attr_map(vm, this)?;
    set_attr_node(vm, el, arg(args, 0))
}

pub(crate) fn install(vm: &mut Vm, protos: &HashMap<&'static str, ObjId>) {
    for name in ["NodeList", "HTMLCollection", "HTMLAllCollection", "DOMTokenList", "NamedNodeMap", "CSSRuleList"] {
        define(vm, protos[name], &[("item", 1, item)], &[("length", length, None)]);
    }
    define(vm, protos["HTMLCollection"], &[("namedItem", 1, named_item)], &[]);
    define(vm, protos["HTMLAllCollection"], &[("item", 0, all_item), ("namedItem", 1, all_named_item)], &[]);
    define(
        vm,
        protos["NamedNodeMap"],
        &[
            ("getNamedItem", 1, named_item),
            ("getNamedItemNS", 2, get_named_item_ns),
            ("setNamedItem", 1, set_named_item),
            ("setNamedItemNS", 1, set_named_item),
            ("removeNamedItem", 1, remove_named_item),
            ("removeNamedItemNS", 2, remove_named_item_ns),
        ],
        &[],
    );
    define(vm, protos["Element"], &[("getAttributeNodeNS", 2, get_attribute_node_ns), ("removeAttributeNode", 1, remove_attribute_node)], &[]);
    define(
        vm,
        protos["CSSStyleDeclaration"],
        &[
            ("item", 1, item),
            ("getPropertyValue", 1, get_property_value),
            ("getPropertyPriority", 1, get_property_priority),
            ("setProperty", 2, set_property),
            ("removeProperty", 1, remove_property),
        ],
        &[("length", length, None), ("cssText", css_text, Some(set_css_text)), ("parentRule", parent_rule, None)],
    );
    define(
        vm,
        protos["Attr"],
        &[],
        &[
            ("name", attr_name, None),
            ("localName", attr_local_name, None),
            ("value", attr_value, Some(set_attr_value)),
            ("ownerElement", attr_owner, None),
            ("specified", attr_specified, None),
            ("namespaceURI", attr_namespace, None),
            ("prefix", attr_prefix, None),
        ],
    );
    let _ = WRITABLE;
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    vm.method(internal, "owner", 2, internal_owner);
    vm.method(internal, "placeOf", 2, internal_place_of);
    vm.method(internal, "selectedIndex", 1, internal_selected_index);
    vm.method(internal, "selectOnly", 2, internal_select_only);
    vm.method(internal, "collection", 3, internal_collection);
    vm.method(internal, "styleText", 1, style_text);
    vm.method(internal, "setStyleText", 2, set_style_text);
}
