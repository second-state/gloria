//! The DOM tree API and its storage.
//!
//! A node is a host object in the heap of the engine (docs/browser-design.md, section 3). `Dom` is the VM of the
//! engine: the engine owns the heap, so the DOM tree has no owner of its own. The functions of the DOM tree API are
//! the trait `DomTree`. Style, layout, selector matching, paint, and the bindings use only these functions.
//! The fields of a node are private.

pub(crate) mod options;
pub(crate) mod ranges;

use crate::geom::{Point, Rect};
use crate::js::sheets::SharedRules;
use crate::net::form::{Entry, EntryValue};
use crate::style::{ComputedStyle, Display};
use gloria_js::{HostHooks, HostObject, ObjId, Tracer, Value, Vm};
use html5ever::{LocalName, Namespace, QualName};
use std::cell::Cell;
use std::rc::Rc;

/// The heap that holds the nodes of one document. It is the VM of the engine with the state of `install`.
pub type Dom = Vm;

/// The handle of a node: the index of its object in the heap. A handle is valid while the GC can reach the node.
/// A node in the document is reachable, because the document is a root.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u32);

impl NodeId {
    /// The JavaScript value of the node. The node is the object: there is no wrapper.
    pub fn value(self) -> Value {
        Value::obj(ObjId(self.0))
    }

    /// The node of a JavaScript value, if the value is a node.
    pub fn from_value(vm: &Vm, v: Value) -> Option<NodeId> {
        vm.host_data::<Node>(v)?;
        Some(NodeId(v.as_obj()?.0))
    }
}

fn opt_value(n: Option<NodeId>) -> Value {
    n.map_or(Value::NULL, NodeId::value)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Document,
    Doctype,
    Element,
    Text,
    Comment,
    /// A `DocumentFragment`, the content of a `<template>` element, or a shadow root.
    Fragment,
    /// A processing instruction of an XML document.
    ProcessingInstruction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuirksMode {
    NoQuirks,
    LimitedQuirks,
    Quirks,
}

/// The states of an element that selectors can read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ElementState(pub u32);

impl ElementState {
    pub const HOVER: ElementState = ElementState(1);
    pub const ACTIVE: ElementState = ElementState(2);
    pub const FOCUS: ElementState = ElementState(4);
    pub const CHECKED: ElementState = ElementState(8);
    pub const DISABLED: ElementState = ElementState(16);
    /// The element has the focus and the user agent shows a focus ring (`:focus-visible`).
    pub const FOCUS_VISIBLE: ElementState = ElementState(32);
    /// The element is the target of the fragment of the URL (`:target`).
    pub const TARGET: ElementState = ElementState(64);
    /// The element is a custom element that has its definition (`:defined`).
    pub const CUSTOM_DEFINED: ElementState = ElementState(128);
    /// The element is a modal dialog (`:modal`). It is in the top layer.
    pub const MODAL: ElementState = ElementState(256);
    /// The element is a popover that shows (`:popover-open`). It is in the top layer.
    pub const POPOVER_OPEN: ElementState = ElementState(512);
    /// The list of the `select` element shows (`:open`).
    pub const PICKER_OPEN: ElementState = ElementState(1024);
    /// The states of an element in the top layer (`crate::toplayer`).
    pub const TOP_LAYER: ElementState = ElementState(256 | 512 | 4096);
    /// An element on the full screen (`:fullscreen`). The root element is one without a place in the top layer, because
    /// it is under each other element.
    pub const FULLSCREEN: ElementState = ElementState(2048);
    pub const FULLSCREEN_LAYER: ElementState = ElementState(2048 | 4096);
    /// Each state of an element that `crate::toplayer` has.
    pub const IN_TOP: ElementState = ElementState(256 | 512 | 2048 | 4096 | 32768);
    /// The modal dialog or the popover closed, and a transition of `overlay` can keep it in the top layer
    /// (`crate::toplayer::leave`). It keeps the state `MODAL` or `POPOVER_OPEN` too.
    pub const LEAVING: ElementState = ElementState(32768);
    /// The element or an element below it in the composed tree has the focus (`:focus-within`). The tree keeps it
    /// current: `set_state` of `FOCUS`, and each removal and insertion of a node with it (`focus_within`).
    pub const FOCUS_WITHIN: ElementState = ElementState(65536);
    /// The number of the states.
    pub const COUNT: usize = 17;
    /// The `indeterminate` property of a check box is true (`:indeterminate`).
    pub const INDETERMINATE: ElementState = ElementState(8192);
    /// The user changed the control, or tried to submit its form (`:user-valid` and `:user-invalid`; HTML Standard,
    /// section 4.10.21.1, "user validity").
    pub const USER_VALIDITY: ElementState = ElementState(16384);
    pub fn contains(self, other: ElementState) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn intersects(self, other: ElementState) -> bool {
        self.0 & other.0 != 0
    }
}

/// An attribute of an element (DOM, section 4.9.2): a namespace, a prefix, a local name, and a value. The
/// namespace and the local name identify the attribute in its element.
#[derive(Clone, Debug)]
pub struct Attr {
    pub name: QualName,
    pub value: String,
}

impl Attr {
    /// True if the qualified name of the attribute is `name`: the local name, or the prefix, ':', and the local
    /// name. The comparison makes no string.
    pub fn has_qualified_name(&self, name: &str) -> bool {
        match &self.name.prefix {
            None => &*self.name.local == name,
            Some(p) => name.strip_prefix(&**p).and_then(|r| r.strip_prefix(':')) == Some(&*self.name.local),
        }
    }

    /// The qualified name: the local name, or the prefix, ':', and the local name.
    pub fn qualified_name(&self) -> String {
        match &self.name.prefix {
            None => self.name.local.to_string(),
            Some(p) => format!("{p}:{}", self.name.local),
        }
    }
}

/// The pseudo-elements that have a style slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pseudo {
    Before,
    After,
    /// The marker of a list item.
    Marker,
    /// The placeholder text of a text control.
    Placeholder,
    /// The selected text of an element.
    Selection,
    FirstLetter,
    /// `::-webkit-scrollbar` for the vertical scroll bar (`crate::bars`). A page also hides the scroll bars of a box with it.
    Scrollbar,
    /// The same for the horizontal scroll bar.
    ScrollbarH,
    /// `::details-content`: the box of the content of a `details` element.
    DetailsContent,
    /// The box below an element of the top layer.
    Backdrop,
    /// `::file-selector-button`: the button of a file control.
    FileButton,
    /// The style that the content of an element inherits on the first formatted line of a block container with a
    /// `::first-line` style: the style of `::first-line`, or the style of an inline element on that line.
    FirstLine,
    /// The styles of `::before`, `::after`, and `::first-letter` on that line.
    LineBefore,
    LineAfter,
    LineLetter,
    /// `::highlight(name)`. No element has a style in this slot: `RuleSet::highlight` computes the style for the paint.
    Highlight,
}

impl Pseudo {
    pub const COUNT: usize = 16;
    pub const ALL: [Pseudo; Pseudo::COUNT] = [
        Pseudo::Before,
        Pseudo::After,
        Pseudo::Marker,
        Pseudo::Placeholder,
        Pseudo::Selection,
        Pseudo::FirstLetter,
        Pseudo::Scrollbar,
        Pseudo::ScrollbarH,
        Pseudo::DetailsContent,
        Pseudo::Backdrop,
        Pseudo::FileButton,
        Pseudo::FirstLine,
        Pseudo::LineBefore,
        Pseudo::LineAfter,
        Pseudo::LineLetter,
        Pseudo::Highlight,
    ];
}

#[derive(Debug)]
pub struct ElementData {
    pub name: QualName,
    pub attrs: Vec<Attr>,
    id: Option<String>,
    classes: Vec<String>,
    state: ElementState,
    template_contents: Option<NodeId>,
    /// The shadow root of a shadow host.
    shadow_root: Option<NodeId>,
    /// For a `slot` element in a shadow tree: the nodes that are assigned to it, in the order of the flat tree.
    assigned: Vec<NodeId>,
    /// For a `slot` element: the nodes of `slot.assign()`. A shadow root with manual slot assignment reads them.
    manual: Vec<NodeId>,
    /// The elements that a script set with a property that refers to elements (`js/refs.rs`), by the name of the
    /// attribute. A later write of the attribute removes them.
    references: Vec<(LocalName, Vec<NodeId>)>,
    /// The value of a text control after a change by the user or by a script. `None` means: the default value.
    value: Option<String>,
    /// The last change of `value` was by the user: `maxlength` and `minlength` apply only then.
    user_value: bool,
    /// The checkedness of an `input`, or the selectedness of an `option`, changed after the element was made. Then the
    /// `checked` attribute, or the `selected` attribute, does not set it.
    checked_dirty: bool,
    /// The selectedness of an `option` (`options`).
    selected: bool,
    /// For a `select` without `multiple`: its selected option, which is below it in the tree.
    current: Option<NodeId>,
    /// For a `select`: a script selected no option. The next change of the list selects the default option.
    none_chosen: bool,
    /// The selection of a text control: the anchor and the focus, as byte offsets in the value.
    selection: (usize, usize),
    /// The direction of the selection of a text control (`selectionDirection`): 0 none, 1 forward, 2 backward.
    selection_direction: u8,
    /// The message of `setCustomValidity`. An empty message means: no custom error.
    custom_validity: String,
    /// The state of an autonomous custom element that a script gave a form association or custom states
    /// (`ElementInternals`).
    custom: Option<Box<CustomData>>,
    /// The state of an `audio` element or of a `video` element.
    media: Option<Box<crate::media::Element>>,
    /// The "is value" of the element (DOM Standard): the name of the definition of a customized built-in element.
    /// The parser reads it from the `is` attribute, and `createElement` from its options. It does not change
    /// when the attribute changes.
    is_value: Option<Box<str>>,
    /// What a script changed in the sheet of a `style` element or of a `link` element.
    sheet_edit: Option<Box<SheetEdit>>,
    /// The number of changes of the content of a `style` element, and of its moves. Each one makes a new sheet.
    sheet_number: u32,
    /// The selected files of a file control.
    files: Vec<ControlFile>,
    /// The scroll offset of a scroll container.
    scroll: Point,
    /// The line of the start tag in the text of the document. It starts at 1. It is 0 for an element that the
    /// parser of the document did not make.
    source_line: u32,
    /// For an element that shows an image: the source for which it gets a `load` or an `error` event, as a number that
    /// `page::Core` makes (`Core::note_image`). 0: no source.
    pub(crate) image_source: std::cell::Cell<u64>,
    /// For an element with `loading="lazy"`: the source whose load the page started when the box came near the
    /// viewport (`crate::lazy`), as the number of `Core::image_number`. 0: none.
    pub(crate) lazy_source: std::cell::Cell<u64>,
    /// The element anchors a `:has()` that the matcher evaluated (`css::invalidate::SUBJECT_ANCHOR`,
    /// `OTHER_ANCHOR`). The bits stay: the invalidation of `:has()` reads them.
    pub(crate) has_anchor: Cell<u8>,
    /// The "force async" flag of a `script` element (HTML Standard, section 4.12.1.1). It is true for an element that a
    /// script made, until the element gets the `async` attribute or a value for the `async` property.
    force_async: bool,
    /// The "explicitly enabled" flag of a `link` element (HTML Standard, section 4.6.7): a script removed its `disabled`
    /// attribute. The sheet of such an element applies also if its title is not the title of the preferred set.
    explicitly_enabled: bool,
    /// The facts for the security policies of the document.
    pub(crate) policy: ElementPolicy,
}

/// The changes of a script in the sheet of an element (`js/globals.js`, `CSSStyleSheet`).
#[derive(Debug, Default)]
pub(crate) struct SheetEdit {
    /// The sheet at the time of the change: the number of a `style` element (`sheet_number`), or the number of the load
    /// of a `link` element (`page::LinkSheet`).
    source: String,
    /// The rules, or `None` for the rules of the source.
    pub rules: Option<SharedRules>,
    /// The media queries in the place of the `media` attribute.
    pub media: Option<String>,
    /// The rules of the sheets that the sheet imports. The path has the index of each `@import` rule.
    pub imports: Vec<(Vec<u32>, SharedRules)>,
}

impl SheetEdit {
    pub(crate) fn new(source: String, rules: Option<SharedRules>, media: Option<String>, imports: Vec<(Vec<u32>, SharedRules)>) -> SheetEdit {
        SheetEdit { source, rules, media, imports }
    }
}

/// A selected file of a file control. The bytes are only in the buffer, which the `File` object uses too. No script
/// gets the buffer, and no part of the page has a path of the file.
#[derive(Clone, Debug)]
pub(crate) struct ControlFile {
    /// The `File` object of the bindings.
    pub object: Value,
    /// The name without a directory.
    pub name: String,
    pub content_type: String,
    /// The ArrayBuffer with the bytes.
    pub buffer: Value,
}

/// The selected files of a file control. The list is empty for each other element.
pub(crate) fn files(vm: &Vm, n: NodeId) -> &[ControlFile] {
    match &node(vm, n).data {
        NodeData::Element(e) => &e.files,
        _ => &[],
    }
}

fn files_size(list: &[ControlFile]) -> usize {
    list.iter().map(|f| std::mem::size_of::<ControlFile>() + f.name.len() + f.content_type.len()).sum()
}

/// Replaces the selected files of a file control.
pub(crate) fn set_files(vm: &mut Vm, n: NodeId, list: Vec<ControlFile>) {
    let bytes = files_size(&list);
    let NodeData::Element(e) = &mut node_mut(vm, n).data else { return };
    if e.files.is_empty() && list.is_empty() {
        return;
    }
    e.files = list;
    vm.note_host_bytes(bytes);
    note(vm, Change::Value(n));
}

/// What the security policies of the document must know about an element (`crate::policy`).
#[derive(Clone, Debug, Default)]
pub(crate) struct ElementPolicy {
    /// The cryptographic nonce (HTML Standard, "nonce attributes"). The `nonce` attribute sets it. The attribute is
    /// empty after the element came into a document with the policy of a header, so that a selector cannot read it.
    pub(crate) nonce: Option<Box<str>>,
    /// The tag of the parser had an attribute two times: the element is not nonceable.
    pub(crate) duplicate_attrs: bool,
    /// The answer of the policies for the value of the `style` attribute. `None`: nothing asked them yet.
    pub(crate) style: Cell<Option<bool>>,
    /// True if the event handler attributes were there before the document got its first policy.
    pub(crate) handlers: Cell<bool>,
    /// What Trusted Types know about a script element. A copy of the element has nothing.
    script: Option<Box<TrustedText>>,
}

/// The texts that Trusted Types accepted for a script element.
#[derive(Clone, Debug, Default)]
struct TrustedText {
    /// The digest of the text of the element (`js::trusted::trust_script`).
    digest: Option<Box<[u8]>>,
    /// The text of a module script that waits for the page.
    run: Option<Box<str>>,
}

impl ElementPolicy {
    /// The digest of `DomTree::set_trusted_script`.
    pub(crate) fn script_digest(&self) -> Option<&[u8]> {
        self.script.as_ref()?.digest.as_deref()
    }

    /// An attribute without a namespace got a new value.
    fn attr_changed(&mut self, name: &str, value: Option<&str>) {
        match name {
            "nonce" => self.nonce = value.map(Into::into),
            "style" => self.style.set(None),
            _ if name.starts_with("on") => self.handlers.set(false),
            _ => {}
        }
    }
}

impl ElementData {
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }
    /// The elements that a script set for an attribute (`js/refs.rs`).
    pub(crate) fn references(&self, name: &str) -> Option<&[NodeId]> {
        self.references.iter().find(|r| &*r.0 == name).map(|r| &r.1[..])
    }
    pub fn classes(&self) -> &[String] {
        &self.classes
    }
    /// The value of the attribute without a namespace whose local name is `name`. The engine reads the
    /// attributes of HTML, CSS, and SVG with this function.
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attr_ns("", name)
    }
    /// The value of the attribute with the namespace `ns` ("" for no namespace) and the local name `local`.
    pub fn attr_ns(&self, ns: &str, local: &str) -> Option<&str> {
        self.find_ns(ns, local).map(|a| a.value.as_str())
    }
    /// "Get an attribute by namespace and local name" (DOM, section 4.9.2). `ns` is "" for no namespace.
    pub fn find_ns(&self, ns: &str, local: &str) -> Option<&Attr> {
        self.attrs.iter().find(|a| &*a.name.ns == ns && &*a.name.local == local)
    }
    /// The first attribute whose qualified name is `name` ("get an attribute by name", DOM, section 4.9.2,
    /// after the change of the name to lower case).
    pub fn find_qualified(&self, name: &str) -> Option<&Attr> {
        self.attrs.iter().find(|a| a.has_qualified_name(name))
    }
    pub fn is_html(&self, name: &str) -> bool {
        self.name.ns == html5ever::ns!(html) && &*self.name.local == name
    }
    /// The value of the attribute of a table of the document (`Table`).
    fn indexed(&self, t: Table) -> Option<&str> {
        match t {
            Table::Id => self.id.as_deref(),
            _ => self.attr(t.attr()),
        }
    }
    fn refresh(&mut self) {
        self.id = self.attr("id").map(str::to_string);
        self.classes = self.attr("class").map(|c| c.split_ascii_whitespace().map(str::to_string).collect()).unwrap_or_default();
        let disabled = self.attr("disabled").is_some();
        self.state.0 = (self.state.0 & !ElementState::DISABLED.0) | if disabled { ElementState::DISABLED.0 } else { 0 };
    }
    /// The checkedness comes from the `checked` attribute while the dirty checkedness flag is false. Only a new
    /// element, a reset, and a change of the `checked` attribute call this function: the loss of the checkedness in
    /// a radio button group stays when another attribute changes. The result is the new checkedness.
    fn refresh_checked(&mut self) -> bool {
        if !self.checked_dirty {
            let checked = self.attr("checked").is_some();
            self.state.0 = (self.state.0 & !ElementState::CHECKED.0) | if checked { ElementState::CHECKED.0 } else { 0 };
        }
        self.state.contains(ElementState::CHECKED)
    }
}

/// The submission value of a form-associated custom element (`ElementInternals.setFormValue`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum FormValue {
    /// The element adds no entry to the entry list.
    #[default]
    None,
    /// A string or a file: one entry with the `name` attribute of the element.
    One(EntryValue),
    /// The entries of a `FormData` object, with their own names.
    List(Vec<Entry>),
}

/// The state of an autonomous custom element that has an `ElementInternals` object.
#[derive(Debug, Default)]
pub struct CustomData {
    /// The definition of the element has `formAssociated`.
    pub form_associated: bool,
    pub value: FormValue,
    /// The validity flags of `setValidity`: one bit for each flag, in the order of `VALIDITY_FLAGS`.
    pub validity: u16,
    /// The validation message of `setValidity`.
    pub message: String,
    /// The validation anchor of `setValidity`: the element that gets the focus for a report.
    pub anchor: Option<NodeId>,
    /// The custom states (`internals.states`). `:state()` reads them for each rule and each element: a set gives
    /// the answer without a walk of the states. The bindings keep the order of the addition.
    pub states: std::collections::HashSet<String>,
}

/// The names of the validity flags of a form-associated custom element, in the order of `ValidityState`.
pub const VALIDITY_FLAGS: [&str; 10] =
    ["valueMissing", "typeMismatch", "patternMismatch", "tooLong", "tooShort", "rangeUnderflow", "rangeOverflow", "stepMismatch", "badInput", "customError"];

impl CustomData {
    /// The bytes of the blocks of the data, for the heap limit.
    pub(crate) fn bytes(&self) -> usize {
        let entry = |e: &EntryValue| match e {
            EntryValue::Text(t) => t.capacity(),
            EntryValue::File(f) => f.name.capacity() + f.content_type.capacity() + f.bytes.capacity(),
        };
        let value = match &self.value {
            FormValue::None => 0,
            FormValue::One(v) => entry(v),
            FormValue::List(list) => list.iter().map(|e| std::mem::size_of::<Entry>() + e.name.capacity() + entry(&e.value)).sum(),
        };
        std::mem::size_of::<CustomData>() + value + self.message.capacity() + self.states.iter().map(|s| std::mem::size_of::<String>() + s.capacity()).sum::<usize>()
    }
}

/// The custom data of an element.
pub(crate) fn custom_data(vm: &Vm, n: NodeId) -> Option<&CustomData> {
    match &node(vm, n).data {
        NodeData::Element(e) => e.custom.as_deref(),
        _ => None,
    }
}

/// The state of a media element, if it has one (`crate::media::state`).
pub(crate) fn media(vm: &Vm, n: NodeId) -> Option<&crate::media::Element> {
    match &node(vm, n).data {
        NodeData::Element(e) => e.media.as_deref(),
        _ => None,
    }
}

pub(crate) fn media_slot(vm: &mut Vm, n: NodeId) -> Option<&mut Option<Box<crate::media::Element>>> {
    match &mut node_mut(vm, n).data {
        NodeData::Element(e) => Some(&mut e.media),
        _ => None,
    }
}

pub(crate) fn media_mut(vm: &mut Vm, n: NodeId) -> Option<&mut crate::media::Element> {
    media_slot(vm, n)?.as_deref_mut()
}

/// The media elements of the document of a node.
pub(crate) fn media_of(vm: &mut Vm, n: NodeId) -> &mut crate::media::DocMedia {
    let doc = vm.document_of(n);
    &mut vm.doc_data_mut(doc).media
}

/// True if a page shows the document of the node.
pub(crate) fn is_shown(vm: &Vm, n: NodeId) -> bool {
    vm.doc_data(vm.document_of(n)).shown
}

/// The "is value" of an element.
pub(crate) fn is_value(vm: &Vm, n: NodeId) -> Option<&str> {
    match &node(vm, n).data {
        NodeData::Element(e) => e.is_value.as_deref(),
        _ => None,
    }
}

/// Sets the "is value" of an element that `createElement` made.
pub(crate) fn set_is_value(vm: &mut Vm, n: NodeId, value: &str) {
    if let NodeData::Element(e) = &mut node_mut(vm, n).data {
        e.is_value = Some(value.into());
        vm.note_host_bytes(value.len());
    }
}

/// The custom data of an element. An element without it gets empty data. `None` for a node that is not an element.
pub(crate) fn custom_data_mut(vm: &mut Vm, n: NodeId) -> Option<&mut CustomData> {
    match &mut node_mut(vm, n).data {
        NodeData::Element(e) => Some(e.custom.get_or_insert_with(Default::default)),
        _ => None,
    }
}

/// The number of elements in the table of the ids of a document that have the id. With more than one,
/// `DomTree::element_by_id` walks the tree.
pub(crate) fn id_count(vm: &Vm, doc: NodeId, id: &str) -> usize {
    match &node(vm, doc).data {
        NodeData::Document(d) => d.ids.get(id).map_or(0, |set| set.len()),
        _ => 0,
    }
}

/// `DomTree::element_by_id`, with the walk through the tree counted as steps of the task. Only a document has a table, and
/// the table does not know the first one of two elements with the same id.
pub(crate) fn id_element(vm: &mut Vm, root: NodeId, id: &str) -> gloria_js::JsResult<Option<NodeId>> {
    if matches!(node(vm, root).data, NodeData::Document(_)) && id_count(vm, root, id) < 2 {
        return Ok(vm.element_by_id(root, id));
    }
    let (mut found, mut steps) = (None, 1);
    let mut cur = vm.first_child(root);
    while let Some(n) = cur {
        steps += 1;
        if vm.element(n).is_some_and(|e| e.id() == Some(id)) {
            found = cur;
            break;
        }
        cur = vm.next_in_tree(root, n, false);
    }
    vm.tick(steps)?;
    Ok(found)
}

/// True if an element of the tree of a document has a `form` attribute: its form owner can be a form that is not
/// its ancestor.
pub(crate) fn has_form_refs(vm: &Vm, doc: NodeId) -> bool {
    matches!(&node(vm, doc).data, NodeData::Document(d) if !d.form_refs.is_empty())
}

/// A name of a subtree that can change the form owner of a control or a radio button group when the subtree comes
/// or goes (`form_names`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FormName {
    /// An id or the value of a `form` attribute: a control with a `form` attribute that names it, or a form with it
    /// as its id, can get another form owner or other controls.
    Owner(String),
    /// The name of a radio button: the buttons with this name can be in another group.
    Radio(String),
    /// The subtree has more names than a change keeps: each control and each form can change.
    Many,
}

/// The largest number of names that `form_names` gives, and the largest number of their bytes. A script controls the
/// names, and the list of the changes of a document keeps them.
const MAX_FORM_NAMES: usize = 64;
const MAX_FORM_NAME_BYTES: usize = 4096;

/// The names of the element `n` and of its descendants that can change a form owner or a radio button group: the
/// ids and the values of the `form` attributes (only if the document has an element with a `form` attribute), and
/// the names of the radio buttons. A control without a `form` attribute has its form owner among its ancestors.
/// Above the limits, the walk stops, and the result is one `FormName::Many`.
pub(crate) fn form_names(vm: &Vm, n: NodeId) -> Vec<FormName> {
    let mut names = Vec::new();
    if !vm.is_element(n) {
        return names;
    }
    let document = vm.document_of(n);
    let refs = has_form_refs(vm, document);
    // A radio button in the document has a name: without a name in the table of the document, the walk finds nothing.
    let radios = !in_doc(vm, n) || matches!(&node(vm, document).data, NodeData::Document(d) if !d.table(Table::Name).is_empty());
    if !refs && !radios {
        return names;
    }
    // The list is short, so the search in it is a small amount of work for each element.
    let mut bytes = 0;
    let mut add = |name: &str, radio: bool| {
        let known = names.iter().any(|known| matches!(known, FormName::Owner(k) if !radio && k == name) || matches!(known, FormName::Radio(k) if radio && k == name));
        if !known {
            bytes += name.len();
            names.push(if radio { FormName::Radio(name.to_string()) } else { FormName::Owner(name.to_string()) });
        }
        names.len() <= MAX_FORM_NAMES && bytes <= MAX_FORM_NAME_BYTES
    };
    for d in std::iter::once(n).chain(vm.descendants(n)) {
        let Some(e) = vm.element(d) else { continue };
        let mut room = true;
        if refs {
            for name in [e.attr("id"), e.attr("form")].into_iter().flatten() {
                room &= add(name, false);
            }
        }
        if let Some(name) = e.attr("name").filter(|name| radios && !name.is_empty() && crate::forms::is_radio(vm, d)) {
            room &= add(name, true);
        }
        if !room {
            return vec![FormName::Many];
        }
    }
    names
}

/// Records a change of the custom states or of the form association of an element: the styles of the element
/// and of the elements after it can change.
pub(crate) fn note_custom(vm: &mut Vm, n: NodeId) {
    note(vm, Change::Custom(n));
}

/// Makes the value of an `input` come from its `value` attribute again: the dirty value flag becomes false. The
/// checkedness stays (`DomTree::reset_control_value` resets both).
pub(crate) fn clear_dirty_value(vm: &mut Vm, n: NodeId) {
    if let NodeData::Element(e) = &mut node_mut(vm, n).data {
        if e.value.take().is_some() {
            note(vm, Change::Value(n));
        }
    }
}

/// A radio button that is checked after a change of its checkedness, its name, its form owner, its type, or its
/// tree unchecks the other buttons of its group (HTML Standard, section 4.10.5.1.18).
pub(crate) fn radio_changed(vm: &mut Vm, n: NodeId) {
    if vm.checked(n) && crate::forms::is_radio(vm, n) {
        crate::forms::uncheck_group(vm, n);
    }
}

/// The radio buttons in the tree of `n` (`n` included, the shadow trees not) changed their tree, so their groups
/// can be different. While no element was checked, no walk is necessary.
fn radios_after_move(vm: &mut Vm, n: NodeId) {
    if !state(vm).has_checked || !vm.is_element(n) {
        return;
    }
    let mut all = vec![n];
    all.extend(vm.descendants(n));
    for x in all {
        if vm.checked(x) {
            radio_changed(vm, x);
        }
    }
}

/// For a name and a form owner of a document: (a button is required, a button is checked).
type RadioGroups = std::collections::HashMap<(NodeId, String, Option<NodeId>), (bool, bool)>;

/// True for each of the two if a button of the radio button group of `n` is required, or is checked. The styles ask this
/// for each button of a group, so the answer stays for one version of the tree.
pub(crate) fn radio_group_has(vm: &Dom, n: NodeId, find: impl FnOnce() -> (bool, bool)) -> (bool, bool) {
    if !in_doc(vm, n) {
        return find();
    }
    let key = (vm.document_of(n), vm.attr(n, "name").unwrap_or("").to_string(), crate::forms::form_owner(vm, n));
    // A button without a name is alone in its group.
    if key.1.is_empty() {
        return find();
    }
    let state = state(vm);
    let mut groups = state.radio_groups.borrow_mut();
    if groups.0 != state.version {
        *groups = (state.version, RadioGroups::new());
    }
    *groups.1.entry(key).or_insert_with(find)
}

/// The states of `document.readyState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyState {
    Loading,
    Interactive,
    Complete,
}

/// The data of a document node.
pub struct DocumentData {
    quirks: QuirksMode,
    /// The counter of the bytes of the styles of the document (`crate::count`), if a page or an SVG file counts them.
    pub(crate) styles: Option<Rc<crate::count::Counter>>,
    /// True for an HTML document. False for an XML document (`DOMParser`, `createDocument`, `responseXML`).
    pub html: bool,
    /// The MIME type of the document (`document.contentType`).
    pub content_type: String,
    /// True if a page shows the document. A document that a script made (`DOMParser`, `createHTMLDocument`) and
    /// the owner of the content of a `template` are not shown: their scripts do not run and their images do not load.
    pub shown: bool,
    /// The document that owns the content of the `template` elements of this document. The page does not show it.
    template_owner: Option<NodeId>,
    pub ready_state: ReadyState,
    /// The parser of `document.open` for a document that no page shows (`js/open.rs`).
    pub(crate) opened: Option<Box<crate::html::DocumentParser>>,
    /// The elements that have the hover chain, the active chain, and the focus.
    pub hover: Option<NodeId>,
    pub active: Option<NodeId>,
    pub focus: Option<NodeId>,
    /// During the `click` event that the page dispatches at a `use` element: the element, and the link in its copy.
    pub(crate) copied_link: Option<(NodeId, NodeId)>,
    /// The number of frames that the document made until now: the slot of the next frame (`FrameRec::slot`).
    pub(crate) frame_slots: u32,
    /// The `script` element that runs now.
    pub current_script: Option<NodeId>,
    /// The nodes that the HTML parser holds while it is paused for a script. They are roots until the parse ends.
    pub parser_nodes: Vec<NodeId>,
    /// The parser made a `link` or a `style` element after the last call of `Core::sheets_block_scripts`.
    pub(crate) parsed_sheets: bool,
    /// The nodes that Rust code of the page holds during a call into the engine. They are roots.
    pub pinned: Vec<NodeId>,
    /// The ArrayBuffers with the files of the form that the page submits now. They are roots.
    pub(crate) form_files: Vec<ObjId>,
    /// The changes since the last `take_changes`. `None` means: all of the document can be different.
    /// The nodes of the changes are roots.
    changes: Option<Vec<Change>>,
    /// The number of changes of the nodes, the attributes, and the texts that have this document.
    pub(crate) tree_changes: u64,
    /// The number of changes of the texts that the form controls show, and of the `inert` attributes. The layout does not
    /// change with them, and a text search must read them again.
    pub(crate) shown_values: u64,
    /// The `slot` elements whose assigned nodes changed and that did not get their `slotchange` event. They are roots.
    slot_signals: Vec<NodeId>,
    /// The `details` elements whose `open` attribute changed and that did not get their `toggle` event, each with
    /// the state before the first change: true for open. They are roots.
    details_toggles: Vec<(NodeId, bool)>,
    /// The sheets of `document.adoptedStyleSheets`: the media query and the rules of each sheet.
    adopted: Vec<AdoptedSheet>,
    /// The elements of the tree of the document that have an `id` attribute, by the id (`set_tree_flags`,
    /// `id_changed`). The nodes are not roots: each one is in the tree of the document.
    ids: Index,
    /// The elements of the tree of the document that have a `name` attribute, by the value. The same rules as for
    /// `ids` apply. The named properties of a form read this table and `ids`.
    names: Index,
    /// The elements of the tree of the document that have a `form` attribute, by the value. The same rules as for
    /// `ids` apply. `form.elements` reads this table.
    form_refs: Index,
    /// The selection of the document: the anchor and the focus. The nodes are roots. Each node is connected:
    /// `remove` moves an end that is in a tree that leaves the document.
    selection: Option<(Boundary, Boundary)>,
    /// The number of the changes of the selection. The page reads it for the `selectionchange` event and for paint.
    pub(crate) selection_epoch: u64,
    /// The highlights of `CSS.highlights`.
    pub(crate) highlights: crate::highlight::Highlights,
    /// The list of the live ranges in the nodes of the document (`ranges`).
    ranges: Option<Value>,
    /// `window.event`: the event whose listener runs now.
    pub(crate) current_event: Value,
    /// A script has the Range object of the selection (`js/editing.rs`, `sel_watch`).
    pub(crate) selection_watch: bool,
    /// The histories of the editing hosts for undo and redo. The hosts are roots.
    pub(crate) edits: crate::editing::commands::EditState,
    /// `document.designMode` is `on`.
    pub(crate) design_mode: bool,
    /// The mouse and the fingers over the document (`input/pointer.rs`). Their nodes are roots.
    pub(crate) pointers: Vec<PointerState>,
    /// The elements that the mouse events say the mouse is over.
    pub(crate) mouse_over: Over,
    /// The element that a finger scrolls (`input/touch.rs`). It is a root.
    pub(crate) touch_scroller: Option<NodeId>,
    /// The nodes that the page holds while it dispatches the events of one input event. They are roots.
    pub(crate) held: Vec<NodeId>,
    /// The Content Security Policies of the document: the same object as `page::Core::csp` of its frame. A document
    /// that no frame shows has none.
    pub(crate) csp: Rc<crate::csp::Policies>,
    /// The top layer and the open dialogs. The elements are roots.
    pub(crate) top: crate::toplayer::TopLayer,
    /// The media elements that load, play, or changed.
    pub(crate) media: crate::media::DocMedia,
    /// The elements that got a new style with another layout (`StyleLog`).
    pub(crate) style_log: StyleLog,
}

/// The elements of a document that got a style with another layout, for the intrinsic widths that the page keeps
/// between the layout passes (`layout::kept`). `set_style` and `set_pseudo_style` write it, for each pass of the
/// cascade, for the animations, and for each other writer of a style. The nodes are not roots.
#[derive(Default)]
pub(crate) struct StyleLog {
    /// The page keeps intrinsic widths of the document: the setters record.
    pub on: bool,
    pub nodes: Vec<NodeId>,
    /// The list had no room: each element can have a new style.
    pub full: bool,
    /// The page keeps the box tree of the document (`layout::tree::update`): the setters record each element with another
    /// style, also a style that needs no layout, because the boxes hold the styles.
    pub boxes_on: bool,
    pub boxes: Vec<NodeId>,
    pub boxes_full: bool,
}

impl StyleLog {
    /// The most elements in the list. A larger change is a new layout of most of the document.
    const MAX: usize = 4096;

    fn add(&mut self, n: NodeId) {
        if self.nodes.len() < Self::MAX {
            self.nodes.push(n);
        } else {
            self.full = true;
        }
    }

    fn add_box(&mut self, n: NodeId) {
        if self.boxes.len() == Self::MAX {
            // Changes without layout can give new styles to the same elements many times.
            self.boxes.sort_unstable_by_key(|n| n.0);
            self.boxes.dedup();
        }
        if self.boxes.len() < Self::MAX {
            self.boxes.push(n);
        } else {
            self.boxes_full = true;
        }
    }
}

/// The element that a pointer is over, and the elements that got the enter event: the element and its ancestors
/// in the flat tree, from the root.
#[derive(Default)]
pub(crate) struct Over {
    pub target: Option<NodeId>,
    pub entered: Vec<NodeId>,
}

/// The state of a pointer over a document.
#[derive(Default)]
pub(crate) struct PointerState {
    /// The number that the events have (`pointerId`).
    pub id: u32,
    /// The finger is on the screen, or the button of the mouse is down.
    pub down: bool,
    /// The element that the finger touched: the target of its touch events.
    pub target: Option<NodeId>,
    /// The element that a script or the touch asked to capture the pointer, and the element that captures it now.
    /// The second one follows the first one before the next event (`Page::process_capture`).
    pub pending: Option<NodeId>,
    pub capture: Option<NodeId>,
    pub over: Over,
}

impl DocumentData {
    /// The nodes of the state of the pointers.
    fn pointer_nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        let of = |o: &'_ Over| o.target.into_iter().chain(o.entered.iter().copied()).collect::<Vec<_>>();
        self.pointers
            .iter()
            .flat_map(move |p| [p.target, p.pending, p.capture].into_iter().flatten().chain(of(&p.over)))
            .chain(of(&self.mouse_over))
            .chain(self.touch_scroller)
            .chain(self.held.iter().copied())
    }
}

/// One end of the selection of a document. The form of each end follows the changes of the tree as a boundary
/// point of a live range does (DOM Standard, section 5.5), and no change of the tree walks a list of siblings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Boundary {
    /// A place in the text of a text node, of a comment, or of a processing instruction: a byte offset.
    Data(NodeId, usize),
    /// A place between the children of a node: after the child `after`, or before the first child (`None`).
    Child(NodeId, Option<NodeId>),
}

impl Boundary {
    fn node(&self) -> NodeId {
        match *self {
            Boundary::Data(n, _) | Boundary::Child(n, _) => n,
        }
    }
}

/// A boundary point of the DOM Standard: a node and an offset. The offset is a byte offset in the text of a
/// text node, a comment, or a processing instruction, and the number of a child for each other node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Pos {
    pub node: NodeId,
    pub offset: usize,
}

impl Pos {
    pub fn new(node: NodeId, offset: usize) -> Pos {
        Pos { node, offset }
    }
}

/// A table of a document: the elements by the value of an attribute. A set for each value: many elements can
/// have the same name, and a removal must not search a list.
type Index = std::collections::HashMap<String, std::collections::HashSet<NodeId>>;

/// The tables of a document that find the elements by the value of an attribute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Table {
    /// The `id` attribute.
    Id,
    /// The `name` attribute.
    Name,
    /// The `form` attribute.
    Form,
}

impl Table {
    const ALL: [Table; 3] = [Table::Id, Table::Name, Table::Form];

    fn attr(self) -> &'static str {
        match self {
            Table::Id => "id",
            Table::Name => "name",
            Table::Form => "form",
        }
    }
}

impl DocumentData {
    fn table(&self, t: Table) -> &Index {
        match t {
            Table::Id => &self.ids,
            Table::Name => &self.names,
            Table::Form => &self.form_refs,
        }
    }

    fn table_mut(&mut self, t: Table) -> &mut Index {
        match t {
            Table::Id => &mut self.ids,
            Table::Name => &mut self.names,
            Table::Form => &mut self.form_refs,
        }
    }
}

/// The data of a shadow root.
#[derive(Clone, Debug)]
pub struct ShadowData {
    pub host: NodeId,
    /// The mode: `open` (true) or `closed`.
    pub open: bool,
    pub delegates_focus: bool,
    /// The slot assignment is manual (`slot.assign()`), not by the name of the slot.
    pub manual: bool,
    pub clonable: bool,
    pub serializable: bool,
    /// The parser made the shadow root from a `template` element, and no script attached it again.
    pub declarative: bool,
    /// The `slot` elements of the shadow tree, in tree order.
    slots: Vec<NodeId>,
    /// The sheets of `shadowRoot.adoptedStyleSheets`: the media query and the rules of each sheet.
    adopted: Vec<AdoptedSheet>,
}

impl ShadowData {
    pub fn new(host: NodeId, open: bool) -> ShadowData {
        ShadowData { host, open, delegates_focus: false, manual: false, clonable: false, serializable: false, declarative: false, slots: Vec::new(), adopted: Vec::new() }
    }
}

/// The names of the HTML elements that can be a shadow host. An element with a custom element name can be one too.
const SHADOW_HOSTS: [&str; 18] =
    ["article", "aside", "blockquote", "body", "div", "footer", "h1", "h2", "h3", "h4", "h5", "h6", "header", "main", "nav", "p", "section", "span"];

/// True if the name is a possible name of a custom element. The check of `customElements.define` is stricter.
pub(crate) fn is_custom_name(name: &str) -> bool {
    const RESERVED: [&str; 8] =
        ["annotation-xml", "color-profile", "font-face", "font-face-src", "font-face-uri", "font-face-format", "font-face-name", "missing-glyph"];
    name.starts_with(|c: char| c.is_ascii_lowercase()) && name.contains('-') && !name.contains(|c: char| c.is_ascii_uppercase()) && !RESERVED.contains(&name)
}

/// One change of the document. The page reads the changes to find the elements that need new styles
/// (`crate::css::invalidate`).
#[derive(Clone, Debug)]
pub(crate) enum Change {
    /// An attribute changed. `ns` is its namespace ("" for no namespace), and `old` is its value before the change.
    Attr { node: NodeId, ns: Namespace, name: LocalName, old: Option<String> },
    /// The state of an element changed. `old` is the state before the change.
    State { node: NodeId, old: ElementState },
    /// `child` is a new child of `parent`.
    Insert { parent: NodeId, child: NodeId },
    /// `parent` lost a child. `next` is the next element sibling of the child at that time, `element` is true if the
    /// child was an element, and `forms` has the names of the child that can change a form owner (`form_names`).
    Remove { parent: NodeId, next: Option<NodeId>, element: bool, forms: Box<[FormName]> },
    /// The text of a text node changed.
    Text(NodeId),
    /// The value or the selectedness of a form control changed.
    Value(NodeId),
    /// The descendants of an element need new styles: its effects changed a property that they inherit
    /// (`request_restyle`).
    Restyle(NodeId),
    /// The flat tree below an element changed: the element got a shadow root, or the assigned nodes of the slots
    /// of its shadow tree changed. The element is the shadow host.
    Flat(NodeId),
    /// The adopted style sheets of a document or of a shadow root changed. The node is the document or the shadow root.
    Sheets(NodeId),
    /// The custom states of an element changed, or the element became a form-associated custom element
    /// (`:state()`, `:disabled`).
    Custom(NodeId),
}

impl Change {
    pub(crate) fn nodes(&self) -> [Option<NodeId>; 2] {
        match *self {
            Change::Attr { node, .. }
            | Change::State { node, .. }
            | Change::Text(node)
            | Change::Value(node)
            | Change::Restyle(node)
            | Change::Flat(node)
            | Change::Sheets(node)
            | Change::Custom(node) => {
                [Some(node), None]
            }
            Change::Insert { parent, child } => [Some(parent), Some(child)],
            Change::Remove { parent, next, .. } => [Some(parent), next],
        }
    }
}

/// The largest number of changes that the document keeps. With more changes, all of the document can be different.
const MAX_CHANGES: usize = 512;

enum NodeData {
    Document(Box<DocumentData>),
    Doctype { name: String, public_id: String, system_id: String },
    Element(Box<ElementData>),
    Text(String),
    Comment(String),
    /// A fragment. A shadow root has its data.
    Fragment(Option<Box<ShadowData>>),
    Pi { target: String, data: String },
}

/// One listener of an event target.
#[derive(Clone)]
pub struct Listener {
    /// The type of the event.
    pub kind: Rc<str>,
    /// The callback: a function, or an object with `handleEvent`. For an event handler (`onclick`), it is the
    /// function, or `undefined` while the source text of the attribute is not compiled.
    pub callback: Value,
    pub capture: bool,
    pub once: bool,
    pub passive: bool,
    /// The listener is the event handler of the target (`onclick`), not a listener of `addEventListener`.
    pub handler: bool,
    /// The listener was removed. A dispatch that copied the list reads this flag before each call.
    pub removed: Rc<Cell<bool>>,
}

/// The data of an event target that scripts use: its listeners, and the objects that the bindings keep for it
/// (`classList`, `style`, `childNodes`: one object for each node).
#[derive(Default)]
pub struct JsData {
    pub listeners: Vec<Listener>,
    pub slots: Vec<Value>,
    /// The `Attr` objects of the attributes of an element: one object for each attribute
    /// (`js::collections::attr_object`).
    pub attrs: Vec<Value>,
}

impl JsData {
    pub(crate) fn trace(&self, tracer: &mut Tracer) {
        for l in &self.listeners {
            tracer.mark(l.callback);
        }
        for s in self.slots.iter().chain(&self.attrs) {
            tracer.mark(*s);
        }
    }
}

/// A sheet of `adoptedStyleSheets`.
#[derive(Clone, Debug)]
pub(crate) struct AdoptedSheet {
    pub(crate) media: Rc<str>,
    pub(crate) rules: SharedRules,
    /// The version of `rules` when the document got the sheet: a change of the rules is a change of this list.
    pub(crate) version: u64,
}

impl PartialEq for AdoptedSheet {
    fn eq(&self, other: &AdoptedSheet) -> bool {
        self.media == other.media && self.version == other.version && Rc::ptr_eq(&self.rules, &other.rules)
    }
}

/// The host data of a node.
pub struct Node {
    parent: Option<NodeId>,
    first_child: Option<NodeId>,
    last_child: Option<NodeId>,
    prev: Option<NodeId>,
    next: Option<NodeId>,
    /// The owner document. It is `None` for the document.
    document: Option<NodeId>,
    /// True if the root of the node is a document, and for a document (`set_tree_flags`).
    in_doc: bool,
    /// True if the shadow-including root of the node is a document, and for a document.
    connected: bool,
    /// What the metrics of the page know about the node (`crate::metrics`).
    metrics: u8,
    data: NodeData,
    style: Option<Rc<ComputedStyle>>,
    /// The styles of the pseudo-elements. Most nodes have none.
    pseudo_styles: Option<Box<PseudoStyles>>,
    layout_rect: Option<Rect>,
    /// True if the first box of the node is an inline box: a transform and a filter do not change it.
    inline_box: bool,
    /// The `slot` element that the node is assigned to. Only a child of a shadow host has one.
    slot: Option<NodeId>,
    js: Option<Box<JsData>>,
    live: Rc<Cell<usize>>,
}

type PseudoStyles = [Option<Rc<ComputedStyle>>; Pseudo::COUNT];

impl Node {
    /// True for a `source` element and a `track` element.
    fn is_media_child(&self) -> bool {
        matches!(&self.data, NodeData::Element(e) if e.is_html("source") || e.is_html("track"))
    }

    /// The bytes of the blocks that the node owns: the heap limit of the page counts them. The number is an
    /// estimate: it has the text, the attributes, the listeners, and the part of the node in its computed styles.
    fn owned_bytes(&self) -> usize {
        /// The estimate for one block of the system allocator.
        const BLOCK: usize = 16;
        let text = |t: &String| t.capacity();
        let data = match &self.data {
            NodeData::Text(t) | NodeData::Comment(t) => text(t),
            NodeData::Pi { target, data } => text(target) + text(data),
            NodeData::Doctype { name, public_id, system_id } => text(name) + text(public_id) + text(system_id),
            NodeData::Element(e) => {
                let attrs: usize = e.attrs.iter().map(|a| BLOCK + text(&a.value)).sum();
                let classes: usize = e.classes.iter().map(|c| BLOCK + text(c)).sum();
                std::mem::size_of::<ElementData>()
                    + BLOCK
                    + e.attrs.capacity() * std::mem::size_of::<Attr>()
                    + attrs
                    + e.classes.capacity() * std::mem::size_of::<String>()
                    + classes
                    + e.id.as_ref().map_or(0, text)
                    + e.value.as_ref().map_or(0, text)
                    + text(&e.custom_validity)
                    + e.custom.as_ref().map_or(0, |c| BLOCK + c.bytes())
                    + e.media.as_ref().map_or(0, |m| BLOCK + m.bytes())
                    + e.is_value.as_ref().map_or(0, |v| BLOCK + v.len())
                    + e.policy.nonce.as_ref().map_or(0, |v| BLOCK + v.len())
                    + e.policy.script.as_ref().map_or(0, |v| 2 * BLOCK + std::mem::size_of::<TrustedText>() + v.digest.as_ref().map_or(0, |d| d.len()) + v.run.as_ref().map_or(0, |r| r.len()))
                    + e.sheet_edit.as_ref().map_or(0, |edit| std::mem::size_of::<SheetEdit>() + text(&edit.source))
                    + (e.assigned.capacity() + e.manual.capacity()) * std::mem::size_of::<NodeId>()
                    + e.references.iter().map(|r| std::mem::size_of_val(r) + r.1.capacity() * std::mem::size_of::<NodeId>()).sum::<usize>()
                    + e.files.iter().map(|f| std::mem::size_of::<ControlFile>() + f.name.capacity() + f.content_type.capacity()).sum::<usize>()
            }
            NodeData::Document(d) => {
                let ids: usize = Table::ALL
                    .iter()
                    .flat_map(|t| d.table(*t))
                    .map(|(id, list)| ID_ENTRY_BYTES + id.capacity() + list.capacity() * std::mem::size_of::<NodeId>())
                    .sum();
                std::mem::size_of::<DocumentData>() + BLOCK + ids
            }
            NodeData::Fragment(Some(s)) => std::mem::size_of::<ShadowData>() + BLOCK + s.slots.capacity() * std::mem::size_of::<NodeId>(),
            NodeData::Fragment(None) => 0,
        };
        // Many nodes can have the same computed style: each node counts its part.
        let style = |s: &Option<Rc<ComputedStyle>>| s.as_ref().map_or(0, |s| (std::mem::size_of::<ComputedStyle>() + BLOCK) / Rc::strong_count(s));
        let styles = style(&self.style) + self.pseudo_styles.as_ref().map_or(0, |p| std::mem::size_of::<PseudoStyles>() + BLOCK + p.iter().map(style).sum::<usize>());
        let js = self.js.as_ref().map_or(0, |js| {
            std::mem::size_of::<JsData>() + BLOCK + js.listeners.capacity() * (std::mem::size_of::<Listener>() + BLOCK) + (js.slots.capacity() + js.attrs.capacity()) * 8
        });
        std::mem::size_of::<Node>() + data + styles + js
    }
}

impl HostObject for Node {
    fn heap_size(&self) -> usize {
        self.owned_bytes()
    }
    fn trace(&self, tracer: &mut Tracer) {
        for link in [self.parent, self.first_child, self.last_child, self.prev, self.next, self.document, self.slot].into_iter().flatten() {
            tracer.mark(link.value());
        }
        match &self.data {
            NodeData::Element(e) => {
                tracer.mark(opt_value(e.template_contents));
                tracer.mark(opt_value(e.shadow_root));
                tracer.mark(opt_value(e.custom.as_ref().and_then(|c| c.anchor)));
                for n in e.assigned.iter().chain(&e.manual).chain(e.references.iter().flat_map(|r| &r.1)) {
                    tracer.mark(n.value());
                }
                for n in e.media.iter().flat_map(|m| m.nodes()) {
                    tracer.mark(n.value());
                }
                for f in &e.files {
                    tracer.mark(f.object);
                    tracer.mark(f.buffer);
                }
            }
            NodeData::Fragment(Some(s)) => {
                tracer.mark(s.host.value());
                for n in &s.slots {
                    tracer.mark(n.value());
                }
            }
            NodeData::Document(d) => {
                for n in [d.hover, d.active, d.focus, d.current_script, d.template_owner].into_iter().flatten() {
                    tracer.mark(n.value());
                }
                for n in d.parser_nodes.iter().chain(&d.pinned) {
                    tracer.mark(n.value());
                }
                for f in &d.form_files {
                    tracer.mark(Value::obj(*f));
                }
                for n in d.changes.iter().flatten().flat_map(Change::nodes).flatten() {
                    tracer.mark(n.value());
                }
                for n in &d.slot_signals {
                    tracer.mark(n.value());
                }
                for (n, _) in &d.details_toggles {
                    tracer.mark(n.value());
                }
                for n in d.media.nodes() {
                    tracer.mark(n.value());
                }
                for b in d.selection.iter().flat_map(|(a, f)| [a, f]) {
                    tracer.mark(b.node().value());
                    if let Boundary::Child(_, Some(after)) = b {
                        tracer.mark(after.value());
                    }
                }
                for n in d.pointer_nodes() {
                    tracer.mark(n.value());
                }
                tracer.mark(d.current_event);
                for range in d.highlights.ranges.iter().flatten().chain(&d.ranges) {
                    tracer.mark(*range);
                }
                for n in d.edits.nodes().chain(d.top.nodes()) {
                    tracer.mark(n.value());
                }
            }
            _ => {}
        }
        if let Some(js) = &self.js {
            js.trace(tracer);
        }
    }

    fn hooks(&self) -> Option<&'static HostHooks> {
        // A form and a document have properties with the names of their controls and elements. A form and a `select`
        // element have their controls and options with an index.
        match &self.data {
            NodeData::Element(e) if e.is_html("form") => Some(&crate::js::collections::FORM_HOOKS),
            NodeData::Element(e) if e.is_html("select") => Some(&crate::js::collections::SELECT_HOOKS),
            NodeData::Document(_) => Some(&crate::js::collections::NAMED_NODE_HOOKS),
            _ => None,
        }
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        self.live.set(self.live.get() - 1);
    }
}

/// The host data of an event target that is not a node: the window, an `AbortSignal`.
pub struct Target {
    pub js: JsData,
    /// The target that gets an event after this one ("get the parent"): an object, or `undefined`.
    pub parent: Value,
}

impl Default for Target {
    fn default() -> Target {
        Target { js: JsData::default(), parent: Value::UNDEFINED }
    }
}

impl HostObject for Target {
    fn trace(&self, tracer: &mut Tracer) {
        self.js.trace(tracer);
        tracer.mark(self.parent);
    }
}

/// The state of one frame while its realm is not the current realm: its document, its bindings, and the part of
/// the state of the page that belongs to one document. For the frame of the current realm, the three values are
/// in `DomState` and in `page::Core`, and the entry holds the values of no frame.
pub(crate) struct FrameEntry {
    document: NodeId,
    js: Option<Box<crate::js::Js>>,
    pub(crate) core: Box<crate::page::FrameCore>,
}

/// The state of the DOM tree in the host state of the VM.
pub struct DomState {
    /// The document of the current frame. The heap can have more documents: each node knows its owner document.
    document: NodeId,
    /// The frames of the page, by the id of their realm. The entry of a realm goes away when the GC frees the realm.
    pub(crate) frames: std::collections::HashMap<u16, FrameEntry>,
    /// The realm of the frame whose document and bindings are in this struct now.
    pub(crate) current: u16,
    /// A number that grows with each change to the tree, to an attribute, to a text, or to a state.
    version: u64,
    /// The number of changes of the version that changed only the state of an element (`set_state`).
    state_changes: u64,
    /// The number of insertions and removals of nodes.
    structure_version: u64,
    /// The number of changes that scripts made to live ranges (`ranges`).
    pub(crate) range_edits: u64,
    /// A number that grows when the named elements of a document can be different (`names_after_move`).
    names_version: u64,
    /// True after the first element that can give a document a named property. While it is false, an
    /// insertion does not look for such an element in the tree that comes.
    has_named: bool,
    /// The number of nodes that exist.
    live: Rc<Cell<usize>>,
    /// True after the first shadow root of the heap. While it is false, no function looks for shadow trees.
    has_shadow: bool,
    /// True after the first element with the checkedness. While it is false, an insertion or a removal does not
    /// look for radio buttons (`radios_after_move`).
    has_checked: bool,
    /// True after the first `option` element. While it is false, an insertion or a removal does not look for options.
    has_options: bool,
    /// A `base` element came into a document, went out of it, or got another `href` (`base_changed`).
    base_moved: bool,
    /// What the buttons of each radio button group have, for one version of the tree (`radio_group_has`).
    radio_groups: std::cell::RefCell<(u64, RadioGroups)>,
    /// True after the first `inert` attribute. While it is false, no function looks for it (`crate::toplayer::is_inert`).
    pub(crate) has_inert: bool,
    /// The prototype of a node when the VM has no bindings.
    node_proto: ObjId,
    /// The number of `Page::set_touch_points`. The bindings read it before the page gives the VM its state.
    pub(crate) touch_points: u32,
    /// True if the document whose bindings the page makes now is a secure context. A native function asks
    /// `frames::secure_context`.
    pub(crate) secure: bool,
    /// The bindings: the prototypes of the interfaces. `None` in a VM that runs no scripts.
    pub(crate) js: Option<Box<crate::js::Js>>,
    /// The state of the page that the native functions of the bindings use.
    pub(crate) page: Option<Box<crate::page::Core>>,
}

impl DocumentData {
    fn new(html: bool, content_type: &str) -> DocumentData {
        DocumentData {
            styles: None,
            quirks: QuirksMode::NoQuirks,
            html,
            content_type: content_type.to_string(),
            shown: false,
            template_owner: None,
            ready_state: ReadyState::Loading,
            opened: None,
            hover: None,
            active: None,
            focus: None,
            copied_link: None,
            frame_slots: 0,
            current_script: None,
            parser_nodes: Vec::new(),
            parsed_sheets: false,
            pinned: Vec::new(),
            form_files: Vec::new(),
            changes: None,
            tree_changes: 0,
            shown_values: 0,
            slot_signals: Vec::new(),
            details_toggles: Vec::new(),
            adopted: Vec::new(),
            ids: std::collections::HashMap::new(),
            names: std::collections::HashMap::new(),
            form_refs: std::collections::HashMap::new(),
            selection: None,
            selection_epoch: 0,
            highlights: Default::default(),
            ranges: None,
            current_event: Value::UNDEFINED,
            selection_watch: false,
            edits: Default::default(),
            design_mode: false,
            pointers: Vec::new(),
            mouse_over: Over::default(),
            touch_scroller: None,
            held: Vec::new(),
            csp: Rc::default(),
            top: Default::default(),
            media: Default::default(),
            style_log: StyleLog::default(),
        }
    }
}

/// Puts the state of the DOM tree and an empty document into a VM. The document is a root of the GC.
pub fn install(vm: &mut Vm) {
    let live = Rc::new(Cell::new(0));
    let node_proto = vm.realm.object_proto;
    let current = vm.current_realm();
    let mut frames = std::collections::HashMap::new();
    frames.insert(current, FrameEntry { document: NodeId(0), js: None, core: Box::default() });
    vm.set_host_state(Box::new(DomState { document: NodeId(0), frames, current, version: 0, state_changes: 0, structure_version: 0, range_edits: 0, names_version: 0, has_named: false, live, has_shadow: false, has_checked: false, has_options: false, base_moved: false, radio_groups: Default::default(), has_inert: false, node_proto, touch_points: 0, secure: false, js: None, page: None }));
    vm.set_realm_hooks(Some(gloria_js::RealmHooks { entered: realm_entered, freed: realm_freed }));
    vm.set_roots_hook(crate::page::task_roots);
    let mut data = DocumentData::new(true, "text/html");
    data.shown = true;
    let document = alloc(vm, None, NodeData::Document(Box::new(data)));
    state_mut(vm).document = document;
    // The handle is never released: the document lives as long as the VM.
    vm.root(document.value());
}

/// The engine changed the current realm. If the new realm is the realm of a frame, the document and the bindings
/// of that frame become the current ones, and also the state of the page for one document.
fn realm_entered(vm: &mut Vm, _from: u16, to: u16) {
    let Some(s) = vm.host_state_mut::<DomState>() else { return };
    if to == s.current || !s.frames.contains_key(&to) {
        return;
    }
    for realm in [s.current, to] {
        if let Some(entry) = s.frames.get_mut(&realm) {
            std::mem::swap(&mut s.document, &mut entry.document);
            std::mem::swap(&mut s.js, &mut entry.js);
        }
    }
    s.current = to;
    if let Some(core) = s.page.as_deref_mut() {
        sync_core(&mut s.frames, to, core);
    }
}

/// The GC freed a realm: the state of its frame goes away.
fn realm_freed(vm: &mut Vm, id: u16) {
    if let Some(s) = vm.host_state_mut::<DomState>() {
        s.frames.remove(&id);
    }
}

/// Gives `core` the state of the frame `current`, if it has the state of another frame.
fn sync_core(frames: &mut std::collections::HashMap<u16, FrameEntry>, current: u16, core: &mut crate::page::Core) {
    if core.realm == current {
        return;
    }
    for realm in [core.realm, current] {
        if let Some(entry) = frames.get_mut(&realm) {
            core.swap_frame(&mut entry.core);
        }
    }
    core.realm = current;
    // The module loader gives a script the files of its own document.
    core.enter_modules();
}

/// Makes the state of the page the state of the frame of the current realm. The realm can change while the VM
/// does not have the state of the page; the code that gets the state back calls this function.
pub(crate) fn sync_page(vm: &mut Vm, core: &mut crate::page::Core) {
    let s = state_mut(vm);
    sync_core(&mut s.frames, s.current, core);
}

/// Makes a realm with an empty document for a frame. The document is not a root: the caller keeps it in a handle
/// until the bindings of the realm keep it. Returns the id of the realm and the document.
/// `foreign`: the document is a foreign document (`frames::foreign_core`). Its realm is a guest realm of the
/// engine: the heap counts its values for the part of the foreign documents ("The heap limit" in the design).
pub(crate) fn create_frame_realm(vm: &mut Vm, core: Box<crate::page::FrameCore>, foreign: bool) -> Option<(u16, NodeId)> {
    let realm = vm.create_realm_in(foreign).ok()?;
    let from = vm.enter_realm(realm);
    let mut data = DocumentData::new(true, "text/html");
    data.shown = true;
    let document = alloc(vm, None, NodeData::Document(Box::new(data)));
    vm.leave_realm(from);
    state_mut(vm).frames.insert(realm, FrameEntry { document, js: None, core });
    Some((realm, document))
}

/// The document of a frame.
pub(crate) fn frame_document(vm: &Vm, realm: u16) -> Option<NodeId> {
    let s = state(vm);
    if s.current == realm {
        Some(s.document)
    } else {
        s.frames.get(&realm).map(|e| e.document)
    }
}

/// True if a frame of the page shows a document.
pub(crate) fn is_shown_document(vm: &Vm, document: NodeId) -> bool {
    let s = state(vm);
    (s.document == document && s.page.as_ref().is_some_and(|c| !c.dead))
        || s.frames.iter().any(|(realm, e)| *realm != s.current && e.document == document && !e.core.dead)
}

/// Makes a VM that has an empty document and no bindings.
pub fn new_dom() -> Dom {
    let mut vm = Vm::new();
    install(&mut vm);
    vm
}

pub(crate) fn state(vm: &Vm) -> &DomState {
    vm.host_state::<DomState>().expect("the VM has the state of the DOM tree")
}

pub(crate) fn state_mut(vm: &mut Vm) -> &mut DomState {
    vm.host_state_mut::<DomState>().expect("the VM has the state of the DOM tree")
}

/// Makes a node. `document` is its owner document; a document has none.
fn alloc(vm: &mut Vm, document: Option<NodeId>, data: NodeData) -> NodeId {
    let s = state(vm);
    let proto = match (&s.js, &data) {
        (None, _) => s.node_proto,
        (Some(js), NodeData::Document(d)) => js.proto(if d.html { "HTMLDocument" } else { "XMLDocument" }),
        (Some(js), NodeData::Doctype { .. }) => js.proto("DocumentType"),
        (Some(js), NodeData::Element(e)) => js.element_proto(&e.name),
        (Some(js), NodeData::Text(_)) => js.proto("Text"),
        (Some(js), NodeData::Comment(_)) => js.proto("Comment"),
        (Some(js), NodeData::Fragment(None)) => js.proto("DocumentFragment"),
        (Some(js), NodeData::Fragment(Some(_))) => js.proto("ShadowRoot"),
        (Some(js), NodeData::Pi { .. }) => js.proto("ProcessingInstruction"),
    };
    let live = s.live.clone();
    live.set(live.get() + 1);
    if matches!(&data, NodeData::Element(e) if gives_name(e)) {
        state_mut(vm).has_named = true;
    }
    let node = Node {
        parent: None,
        first_child: None,
        last_child: None,
        prev: None,
        next: None,
        document,
        in_doc: matches!(data, NodeData::Document(_)),
        connected: matches!(data, NodeData::Document(_)),
        metrics: 0,
        data,
        style: None,
        pseudo_styles: Default::default(),
        layout_rect: None,
        inline_box: false,
        slot: None,
        js: None,
        live,
    };
    NodeId(vm.new_host_object(proto, Box::new(node)).0)
}

#[inline]
fn node(vm: &Vm, n: NodeId) -> &Node {
    crate::work::node();
    vm.host_data::<Node>(n.value()).expect("the handle refers to a node")
}

/// True if `n` names a node that a document shows. `n` can be the identity of a node that the collector freed: a table
/// that is not a root of the collector drops such an item. Another node can have the identity now, so the table must
/// be correct with the item of another node.
pub(crate) fn is_live(vm: &Vm, n: NodeId) -> bool {
    vm.live_host_data::<Node>(n.value()).is_some_and(|node| node.connected) && vm.is_connected(n)
}

/// Calls `visit` for each node below `n` in tree order. It reads each node one time.
fn walk_below(vm: &Vm, n: NodeId, mut visit: impl FnMut(NodeId, &Node)) {
    // The next siblings of the nodes from `n` to the current node.
    let mut later = Vec::new();
    let mut next = node(vm, n).first_child;
    while let Some(c) = next {
        let node = node(vm, c);
        visit(c, node);
        next = match node.first_child {
            Some(first) => {
                later.extend(node.next);
                Some(first)
            }
            None => node.next.or_else(|| later.pop()),
        };
    }
}

/// True if a style slot gets another style object: the setters of the styles record only such a change (`StyleLog`).
fn other_style(old: Option<&Rc<ComputedStyle>>, new: Option<&Rc<ComputedStyle>>) -> bool {
    match (old, new) {
        (Some(a), Some(b)) => !Rc::ptr_eq(a, b),
        (a, b) => a.is_some() != b.is_some(),
    }
}

#[inline]
fn node_mut(vm: &mut Vm, n: NodeId) -> &mut Node {
    crate::work::node();
    vm.host_data_mut::<Node>(n.value()).expect("the handle refers to a node")
}

fn changes_mut(vm: &mut Vm) -> &mut Option<Vec<Change>> {
    let document = state(vm).document;
    match &mut node_mut(vm, document).data {
        NodeData::Document(d) => &mut d.changes,
        _ => unreachable!("the document handle refers to a document"),
    }
}

/// The selection of a document after the node `n` left its parent: an end that was in `n` or after `n` is now
/// at the place where `n` was (DOM Standard, "remove": the live ranges).
fn selection_after_remove(vm: &mut Vm, document: NodeId, n: NodeId, parent: NodeId, prev: Option<NodeId>) {
    let NodeData::Document(d) = &node(vm, document).data else { return };
    let Some((anchor, focus)) = d.selection else { return };
    let fix = |vm: &Vm, b: Boundary| match b {
        Boundary::Child(p, Some(after)) if after == n && p == parent => Boundary::Child(parent, prev),
        b if !node(vm, b.node()).connected => Boundary::Child(parent, prev),
        b => b,
    };
    let new = (fix(vm, anchor), fix(vm, focus));
    if new != (anchor, focus) {
        // An end goes to the parent only if the parent is in the document.
        let connected = node(vm, parent).connected;
        if let NodeData::Document(d) = &mut node_mut(vm, document).data {
            d.selection = connected.then_some(new);
            d.selection_epoch += 1;
        }
    }
}

/// A change of a text: the byte offset of the change, the bytes that went away, and the new bytes.
pub(crate) type TextEdit = (usize, usize, usize);

/// The change between two texts as one replacement: the part between the longest common start and the longest
/// common end.
fn text_edit(old: &str, new: &str) -> TextEdit {
    let (a, b) = (old.as_bytes(), new.as_bytes());
    let mut start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    while !old.is_char_boundary(start) {
        start -= 1;
    }
    let mut tail = a[start..].iter().rev().zip(b[start..].iter().rev()).take_while(|(x, y)| x == y).count();
    while !old.is_char_boundary(old.len() - tail) {
        tail -= 1;
    }
    (start, old.len() - start - tail, new.len() - start - tail)
}

/// The selection of a document and the ranges after the text of `n` changed (DOM Standard, "replace data").
/// Without `edit`, the change is the difference between the two texts.
fn ranges_after_text(vm: &mut Vm, n: NodeId, old: &str, new: &str, edit: Option<TextEdit>) {
    if ranges::touches(vm, n) {
        let (start, removed, added) = edit.unwrap_or_else(|| text_edit(old, new));
        let units = |text: &str| text.encode_utf16().count();
        ranges::after_text(vm, n, (units(&old[..start]), units(&old[start..start + removed]), units(&new[start..start + added])));
    }
    let Some(document) = node(vm, n).document else { return };
    let NodeData::Document(d) = &node(vm, document).data else { return };
    let Some((anchor, focus)) = d.selection else { return };
    if anchor.node() != n && focus.node() != n {
        return;
    }
    let (start, removed, added) = edit.unwrap_or_else(|| text_edit(old, new));
    let fix = |b: Boundary| match b {
        Boundary::Data(node, offset) if node == n && offset > start => {
            Boundary::Data(node, if offset <= start + removed { start } else { offset - removed + added })
        }
        b => b,
    };
    let fixed = (fix(anchor), fix(focus));
    if fixed != (anchor, focus) {
        if let NodeData::Document(d) = &mut node_mut(vm, document).data {
            d.selection = Some(fixed);
            d.selection_epoch += 1;
        }
    }
}

/// The adopted style sheets of a document or of a shadow root.
pub(crate) fn adopted_sheets(vm: &Vm, root: NodeId) -> &[AdoptedSheet] {
    match &node(vm, root).data {
        NodeData::Document(d) => &d.adopted,
        NodeData::Fragment(Some(s)) => &s.adopted,
        _ => &[],
    }
}

/// Sets the adopted style sheets of a document or of a shadow root.
pub(crate) fn set_adopted_sheets(vm: &mut Vm, root: NodeId, sheets: Vec<AdoptedSheet>) {
    let list = match &mut node_mut(vm, root).data {
        NodeData::Document(d) => &mut d.adopted,
        NodeData::Fragment(Some(s)) => &mut s.adopted,
        _ => return,
    };
    if *list != sheets {
        *list = sheets;
        note(vm, Change::Sheets(root));
    }
}

/// What a script changed in the sheet of an element, if `source` is the source at the time of the change.
pub(crate) fn sheet_edit<'a>(vm: &'a Vm, n: NodeId, source: &str) -> Option<&'a SheetEdit> {
    vm.element(n)?.sheet_edit.as_deref().filter(|e| e.source == source)
}

/// The change of the sheet of a `style` element.
pub(crate) fn style_edit(vm: &Vm, n: NodeId) -> Option<&SheetEdit> {
    vm.element(n)?.sheet_edit.as_deref()
}

/// The number of the sheet of a `style` element (`Element::sheet_number`).
pub(crate) fn sheet_number(vm: &Vm, n: NodeId) -> u32 {
    vm.element(n).map_or(0, |e| e.sheet_number)
}

/// Records the change that a script made in the sheet of a `style` element or of a `link` element.
pub(crate) fn set_sheet_edit(vm: &mut Vm, n: NodeId, edit: SheetEdit) {
    if let Some(e) = vm.element_mut(n) {
        e.sheet_edit = Some(Box::new(edit));
        // The rules of the document are different now: all styles are unknown.
        touch(vm, n);
    }
}

/// The content of `n` changed, or `n` came into a document: a `style` element gets a new sheet (HTML, section 4.2.6).
fn new_style_sheet(vm: &mut Vm, n: NodeId) {
    if let NodeData::Element(e) = &mut node_mut(vm, n).data {
        if &*e.name.local == "style" {
            e.sheet_number = e.sheet_number.wrapping_add(1);
            e.sheet_edit = None;
        }
    }
}

/// Records a change of an unknown kind in the document of a node.
fn touch(vm: &mut Vm, n: NodeId) {
    state_mut(vm).version += 1;
    let document = node(vm, n).document.unwrap_or(n);
    if let NodeData::Document(d) = &mut node_mut(vm, document).data {
        d.changes = None;
    }
}

/// Records a change.
fn note(vm: &mut Vm, change: Change) {
    state_mut(vm).version += 1;
    match change {
        Change::Insert { parent, .. } | Change::Remove { parent, .. } => new_style_sheet(vm, parent),
        Change::Text(text) => {
            if let Some(parent) = node(vm, text).parent {
                new_style_sheet(vm, parent);
            }
        }
        // A new value of the attribute takes the place of the media queries of a script.
        Change::Attr { node: n, ref name, .. } if &**name == "media" => {
            if let NodeData::Element(e) = &mut node_mut(vm, n).data {
                if let Some(edit) = &mut e.sheet_edit {
                    edit.media = None;
                }
            }
        }
        _ => {}
    }
    push_change(vm, change);
}

fn push_change(vm: &mut Vm, change: Change) {
    // The page lays out only the documents that it shows: the document of each frame. A change in another
    // document is not recorded: the list would keep the nodes of that document alive.
    let [Some(n), _] = change.nodes() else { return };
    let (document, connected) = (node(vm, n).document.unwrap_or(n), node(vm, n).connected);
    let NodeData::Document(d) = &mut node_mut(vm, document).data else { return };
    if matches!(change, Change::Attr { .. } | Change::Insert { .. } | Change::Remove { .. } | Change::Text(_)) {
        d.tree_changes += 1;
    }
    if matches!(&change, Change::Value(_)) || matches!(&change, Change::Attr { name, .. } if matches!(&**name, "value" | "placeholder" | "inert")) {
        d.shown_values += 1;
    }
    // A change in a tree that is not in the document has no effect until the tree comes, and the change that inserts
    // the tree gives it new styles.
    if !d.shown || (matches!(change, Change::Attr { .. } | Change::Insert { .. } | Change::Remove { .. } | Change::Text(_)) && !connected) {
        return;
    }
    match &mut d.changes {
        Some(list) if list.len() < MAX_CHANGES => list.push(change),
        changes => *changes = None,
    }
}

/// Takes out of the list of changes of the document the changes that hold a node that left the document with `n`:
/// the list must not keep a removed node alive. The removal of `n` gives new styles to the places around it, and an
/// insertion of the subtree gives the subtree new styles. A removal whose next sibling was `n` gets `next`, the next
/// element sibling of `n`. A change of the style sheets stays.
fn forget_changes(vm: &mut Vm, parent: NodeId, n: NodeId, next: Option<NodeId>) {
    let Some(document) = node(vm, parent).document else { return };
    let NodeData::Document(d) = &mut node_mut(vm, document).data else { return };
    let Some(mut list) = d.changes.take() else { return };
    list.retain_mut(|c| {
        if let Change::Remove { next: after, .. } = c {
            if *after == Some(n) {
                *after = next;
            }
        }
        matches!(c, Change::Sheets(_)) || c.nodes().into_iter().flatten().all(|x| node(vm, x).connected)
    });
    if let NodeData::Document(d) = &mut node_mut(vm, document).data {
        d.changes = Some(list);
    }
}

/// Sets the flags `in_doc` and `connected` of `n` and of the nodes below it, the shadow trees included, and
/// keeps the tables of the document (`Table`). A caller calls this function after it changed the parent of `n`.
/// All nodes of one tree have the same flags, so the function does nothing if `n` has the flags already: an
/// insertion into a tree that is not in a document, and a node without children, need no walk.
/// The result is the list of the elements of the top layer that are not in the document now.
/// Sets or clears `ElementState::FOCUS_WITHIN` on `from` and on its ancestors in the composed tree. `from` got or lost
/// the focus, or a node with the focus in it came or went below `from`. The walk stops at an element that keeps the
/// state: with `on`, an element that has it; without `on`, an element that has the focus or a child in the composed
/// tree with the state. A moved node can keep the focus while the old shadow hosts around it keep it too, so the
/// state can come from more than one element.
fn focus_within(vm: &mut Vm, from: Option<NodeId>, on: bool) {
    let mut cur = from;
    while let Some(x) = cur {
        if vm.is_element(x) {
            let s = vm.state(x);
            let keep = if on {
                s.contains(ElementState::FOCUS_WITHIN)
            } else {
                let within = |c: NodeId| vm.state(c).contains(ElementState::FOCUS_WITHIN);
                !s.contains(ElementState::FOCUS_WITHIN)
                    || s.contains(ElementState::FOCUS)
                    || vm.children(x).any(within)
                    || vm.shadow_root(x).is_some_and(|r| vm.children(r).any(within))
            };
            if keep {
                return;
            }
            vm.set_state(x, ElementState::FOCUS_WITHIN, on);
        }
        cur = vm.composed_parent(x);
    }
}

/// Takes the styles away from each node of a document and of its shadow trees. The page refused the styles of a
/// pass, or the document left its frame: the document shows nothing, the budget gets the bytes of its styles back, and
/// the next pass, if there is one, computes all styles (docs/browser-design.md, section 9, "The layout limit").
pub(crate) fn forget_styles(vm: &mut Vm, document: NodeId) {
    for n in vm.composed_descendants(document) {
        let node = node_mut(vm, n);
        node.style = None;
        node.pseudo_styles = None;
    }
}

fn set_tree_flags(vm: &mut Vm, n: NodeId, in_doc: bool, connected: bool) -> Vec<NodeId> {
    {
        let node = node(vm, n);
        if node.in_doc == in_doc && node.connected == connected {
            return Vec::new();
        }
    }
    let checked = state(vm).has_checked;
    // The `meta` elements that came into the document, and the elements with a nonce.
    let (mut metas, mut nonces) = (Vec::new(), Vec::new());
    let mut styles = Vec::new();
    // The media elements that went out of the document.
    let mut medias = Vec::new();
    // The open dialogs that came into the document or went out of it.
    let mut dialogs = Vec::new();
    let mut top = Vec::new();
    // The ids that came into a document or went out of it (`radios_after_id`).
    let mut ids = Vec::new();
    let mut bases = false;
    let mut stack = vec![(n, in_doc)];
    while let Some((x, in_doc)) = stack.pop() {
        let node = node_mut(vm, x);
        let was = std::mem::replace(&mut node.in_doc, in_doc);
        let comes = connected && !node.connected;
        if node.connected && !connected {
            // A node outside of the document that the page shows has no style, as a node in an element without a box.
            // No code reads such a style, and its bytes would stay in the layout limit until a collection frees the node.
            node.style = None;
            node.pseudo_styles = None;
        }
        node.connected = connected;
        if let NodeData::Element(e) = &node.data {
            if comes && &*e.name.local == "meta" {
                metas.push(x);
            }
            if was != in_doc && e.is_html("base") {
                bases = true;
            }
            if comes && &*e.name.local == "style" {
                styles.push(x);
            }
            if was && !in_doc && e.media.is_some() {
                medias.push(x);
            }
            if comes && e.policy.nonce.is_some() {
                nonces.push(x);
            }
            if &*e.name.local == "dialog" && e.attr("open").is_some() {
                dialogs.push(x);
            }
            if !connected && e.state.intersects(ElementState::IN_TOP) {
                top.push(x);
            }
        }
        let mut cur = node.first_child;
        let document = node.document;
        let (values, shadow) = match &node.data {
            NodeData::Element(e) if was != in_doc => (Table::ALL.map(|t| e.indexed(t).map(str::to_string)), e.shadow_root),
            NodeData::Element(e) => (Default::default(), e.shadow_root),
            _ => (Default::default(), None),
        };
        if let Some(document) = document {
            for (t, value) in Table::ALL.into_iter().zip(values) {
                if let Some(value) = value {
                    index_value(vm, document, t, x, &value, in_doc);
                    if checked && t == Table::Id {
                        ids.push((document, value));
                    }
                }
            }
        }
        while let Some(c) = cur {
            stack.push((c, in_doc));
            cur = node_mut(vm, c).next;
        }
        // The root of a shadow tree is not a document.
        stack.extend(shadow.map(|s| (s, false)));
    }
    state_mut(vm).base_moved |= bases;
    for (document, id) in ids {
        radios_after_id(vm, document, &id);
    }
    for style in styles {
        new_style_sheet(vm, style);
    }
    for meta in metas {
        meta_policy(vm, meta);
    }
    for n in nonces {
        hide_nonce(vm, n);
    }
    for n in dialogs {
        crate::toplayer::dialog_changed(vm, n);
    }
    for n in medias {
        crate::media::moved(vm, n, false);
    }
    top
}

fn base_href_changed(vm: &mut Vm, n: NodeId) {
    if vm.is_html(n, "base") && node(vm, n).in_doc {
        state_mut(vm).base_moved = true;
        base_changed(vm);
    }
}

/// Reads the base URL of the document again if a `base` element changed (`Core::refresh_base`). The next statement of
/// the script sees the new URL.
fn base_changed(vm: &mut Vm) {
    if std::mem::take(&mut state_mut(vm).base_moved) {
        let walk = crate::js::with_core(vm, |vm, c| c.refresh_base(vm)).unwrap_or(0);
        vm.steps += walk;
    }
}

/// The policies of the owner document of a node.
fn policies_of(vm: &Vm, n: NodeId) -> Option<Rc<crate::csp::Policies>> {
    match &node(vm, node(vm, n).document?).data {
        NodeData::Document(d) => Some(d.csp.clone()),
        _ => None,
    }
}

/// An element with a nonce came into the document. If a header gave the document a policy, the `nonce` attribute
/// gets the empty value (HTML Standard, "nonce attributes"). The element keeps its nonce.
fn hide_nonce(vm: &mut Vm, n: NodeId) {
    if !policies_of(vm, n).is_some_and(|p| p.hides_nonces()) {
        return;
    }
    if let NodeData::Element(e) = &mut node_mut(vm, n).data {
        if let Some(a) = e.attrs.iter_mut().find(|a| a.name.ns.is_empty() && &*a.name.local == "nonce") {
            a.value.clear();
        }
    }
}

/// A `meta` element came into the document, or its attributes changed. If it has a Content Security Policy and it
/// is a child of a `head` element, the document gets the policy. The policy stays when the element goes away.
fn meta_policy(vm: &mut Vm, n: NodeId) {
    if !node(vm, n).connected || !vm.is_html(n, "meta") || !vm.parent(n).is_some_and(|p| vm.is_html(p, "head")) {
        return;
    }
    let Some(equiv) = vm.attr(n, "http-equiv") else { return };
    let report_only = equiv.eq_ignore_ascii_case("content-security-policy-report-only");
    if !report_only && !equiv.eq_ignore_ascii_case("content-security-policy") {
        return;
    }
    let Some(policies) = policies_of(vm, n) else { return };
    if report_only {
        return policies.note("The page ignores a report-only Content Security Policy in a 'meta' element.".to_string());
    }
    let first = policies.is_empty();
    let added = vm.attr(n, "content").is_some_and(|text| policies.add_meta(text));
    if added && first {
        // The attributes that are in the document now were there before the policy: they stay permitted.
        let Some(document) = node(vm, n).document else { return };
        for x in vm.composed_descendants(document) {
            if let NodeData::Element(e) = &node(vm, x).data {
                e.policy.style.set(Some(e.policy.style.get().unwrap_or(true)));
                e.policy.handlers.set(true);
            }
        }
    }
}

/// The shadow-including root of `n`, if `n` is not deep in its tree. A debug build compares the flag
/// `connected` with it; the limit keeps the time of the comparison constant.
fn near_root(vm: &Vm, n: NodeId) -> Option<NodeId> {
    let mut cur = n;
    for _ in 0..64 {
        match vm.composed_parent(cur) {
            Some(p) => cur = p,
            None => return Some(cur),
        }
    }
    None
}

/// Puts the element `n` with the attribute value `value` into the table `t` of `document`, or takes it out.
fn index_value(vm: &mut Vm, document: NodeId, t: Table, n: NodeId, value: &str, add: bool) {
    let NodeData::Document(d) = &mut node_mut(vm, document).data else { return };
    let table = d.table_mut(t);
    if add {
        let grown = match table.get_mut(value) {
            Some(set) => {
                set.insert(n);
                std::mem::size_of::<NodeId>()
            }
            None => {
                table.insert(value.to_string(), std::collections::HashSet::from([n]));
                ID_ENTRY_BYTES + value.len()
            }
        };
        vm.note_host_bytes(grown);
    } else if let Some(set) = table.get_mut(value) {
        set.remove(&n);
        if set.is_empty() {
            table.remove(value);
        }
    }
}

/// The estimate of the bytes of one entry of a table of a document, without the text of the value.
const ID_ENTRY_BYTES: usize = 64;

/// The attribute of the table `t` of `n` was `old`. The table of the document gets the new value.
fn indexed_changed(vm: &mut Vm, n: NodeId, t: Table, old: Option<String>) {
    let node = node(vm, n);
    let (true, Some(document), NodeData::Element(e)) = (node.in_doc, node.document, &node.data) else { return };
    let new = e.indexed(t);
    if new == old.as_deref() {
        return;
    }
    let new = new.map(str::to_string);
    if let Some(old) = old {
        index_value(vm, document, t, n, &old, false);
    }
    if let Some(new) = new {
        index_value(vm, document, t, n, &new, true);
    }
}

/// The table of the attribute `name`, other than the table of the ids. The `id` attribute has its own field.
fn table_of(name: &str) -> Option<Table> {
    match name {
        "name" => Some(Table::Name),
        "form" => Some(Table::Form),
        _ => None,
    }
}

/// The `id` attribute of `n` was `old`. The table of the ids of the document gets the new id, and the radio
/// buttons whose `form` attribute names the old or the new id can have another form owner (`radios_after_id`).
fn id_changed(vm: &mut Vm, n: NodeId, old: Option<String>) {
    let node = node(vm, n);
    let ids = match (state(vm).has_checked && node.in_doc, node.document, &node.data) {
        (true, Some(document), NodeData::Element(e)) if e.id() != old.as_deref() => Some((document, [old.clone(), e.id().map(str::to_string)])),
        _ => None,
    };
    indexed_changed(vm, n, Table::Id, old);
    for (document, id) in ids.into_iter().flat_map(|(d, ids)| ids.into_iter().flatten().map(move |id| (d, id))) {
        radios_after_id(vm, document, &id);
    }
}

/// An element with the id `id` came into the tree of `document`, went out of it, or got or lost the id. The form
/// owner of each control whose `form` attribute names the id can be different (HTML Standard, "reset the form
/// owner"), so each checked radio button among them unchecks the other buttons of its new group. The table of the
/// `form` attributes gives the controls: the function does not walk the document. While no element was checked,
/// the function does nothing. The order of the buttons has no effect: two of them that come into one group had the
/// same name and the same form owner before, so at most one of them is checked.
fn radios_after_id(vm: &mut Vm, document: NodeId, id: &str) {
    if !state(vm).has_checked {
        return;
    }
    let radios: Vec<NodeId> = indexed(vm, document, Table::Form, id).filter(|r| in_doc(vm, *r) && vm.checked(*r) && vm.attr(*r, "form") == Some(id)).collect();
    for r in radios {
        radio_changed(vm, r);
    }
}

/// The elements of the tree of `document` whose attribute of the table `t` has the value `value`, in no order.
/// The list can have an element that has another value now: a caller checks the attribute of each element.
pub(crate) fn indexed<'a>(vm: &'a Vm, document: NodeId, t: Table, value: &str) -> impl Iterator<Item = NodeId> + 'a {
    let set = match &node(vm, document).data {
        NodeData::Document(d) => d.table(t).get(value),
        _ => None,
    };
    set.into_iter().flatten().copied()
}

/// The flags of a node for `crate::metrics`.
pub(crate) fn metrics(vm: &Vm, n: NodeId) -> u8 {
    node(vm, n).metrics
}

pub(crate) fn set_metrics(vm: &mut Vm, n: NodeId, flag: u8) {
    node_mut(vm, n).metrics |= flag;
}

/// True if `n` is in the tree of a document. A node of a shadow tree is not.
pub(crate) fn in_doc(vm: &Vm, n: NodeId) -> bool {
    node(vm, n).in_doc
}

/// Compares the flags of the nodes of the current document and the table of its ids with a walk of the tree.
/// `Page::check_incremental` calls this function.
pub(crate) fn check_tree_tables(vm: &Vm) -> Result<(), String> {
    let document = state(vm).document;
    let mut tables: [Index; 3] = Default::default();
    let mut stack = vec![(document, true)];
    while let Some((n, in_doc)) = stack.pop() {
        let node = node(vm, n);
        if node.in_doc != in_doc || !node.connected {
            return Err(format!("the node {n:?} has the flags in_doc {} and connected {}; the tree says {in_doc} and true", node.in_doc, node.connected));
        }
        options::check(vm, n)?;
        if let NodeData::Element(e) = &node.data {
            for (t, table) in Table::ALL.into_iter().zip(&mut tables) {
                if let (true, Some(value)) = (in_doc, e.indexed(t)) {
                    table.entry(value.to_string()).or_default().insert(n);
                }
            }
            stack.extend(e.shadow_root.map(|s| (s, false)));
        }
        stack.extend(vm.children(n).map(|c| (c, in_doc)));
    }
    // `FOCUS_WITHIN` is on each element that has `FOCUS` and on each of their ancestors in the composed tree.
    let mut within = std::collections::HashSet::new();
    for n in vm.composed_descendants(document) {
        if vm.state(n).contains(ElementState::FOCUS) {
            let mut cur = Some(n);
            while let Some(x) = cur.filter(|x| within.insert(*x)) {
                cur = vm.composed_parent(x);
            }
        }
    }
    for n in vm.composed_descendants(document).into_iter().filter(|n| vm.is_element(*n)) {
        if vm.state(n).contains(ElementState::FOCUS_WITHIN) != within.contains(&n) {
            return Err(format!("the element {n:?} has the state FOCUS_WITHIN {}; the tree says {}", !within.contains(&n), within.contains(&n)));
        }
    }
    for (t, values) in Table::ALL.into_iter().zip(&tables) {
        let table = vm.doc_data(document).table(t);
        if table.len() != values.len() || values.iter().any(|(v, list)| table.get(v) != Some(list)) {
            return Err(format!("the table of the attribute {} has {} values; the tree has {}", t.attr(), table.len(), values.len()));
        }
    }
    Ok(())
}

/// The elements whose `name` attribute is a named property of their document (HTML Standard, "Named access on
/// the Document object").
pub(crate) const NAMED_ELEMENTS: [&str; 5] = ["form", "img", "embed", "iframe", "object"];

fn can_give_name(e: &ElementData) -> bool {
    e.name.ns == html5ever::ns!(html) && NAMED_ELEMENTS.contains(&&*e.name.local)
}

/// True if the element gives its document a named property.
fn gives_name(e: &ElementData) -> bool {
    can_give_name(e) && e.attr("name").is_some_and(|v| !v.is_empty())
}

/// The node `n` came into a tree or went out of a tree. The version of the names grows if the tree of `n` has
/// an element that gives a name. The usual node has no children, and the answer needs no walk.
fn names_after_move(vm: &mut Vm, n: NodeId) {
    if !state(vm).has_named {
        return;
    }
    let found = match &node(vm, n).data {
        NodeData::Element(e) if gives_name(e) => true,
        _ if node(vm, n).first_child.is_none() => false,
        _ => {
            // The shadow trees are not included: an element of a shadow tree gives no name to the document.
            let mut found = false;
            let mut cur = node(vm, n).first_child;
            while let Some(c) = cur {
                if matches!(&node(vm, c).data, NodeData::Element(e) if gives_name(e)) {
                    found = true;
                    break;
                }
                cur = vm.next_in_tree(n, c, false);
            }
            found
        }
    };
    if found {
        state_mut(vm).names_version += 1;
    }
}

/// Asks for new styles for an element and its descendants. This is not a change of the tree: the version stays.
pub(crate) fn request_restyle(vm: &mut Vm, node: NodeId) {
    push_change(vm, Change::Restyle(node));
}

/// Takes the changes since the last call. `None` means: all of the document can be different.
pub(crate) fn take_changes(vm: &mut Vm) -> Option<Vec<Change>> {
    changes_mut(vm).replace(Vec::new())
}

/// True if a viewport tag can have changed after the last `take_changes`. The function does not look into an inserted
/// subtree: a tag there has its effect at the next update.
pub(crate) fn viewport_tag_changed(vm: &Vm) -> bool {
    let is_meta = |n: NodeId| vm.is_html(n, "meta");
    vm.document_data().changes.iter().flatten().any(|c| match c {
        Change::Attr { node, name, .. } => &**name == "content" && is_meta(*node),
        Change::Insert { child, .. } => is_meta(*child),
        _ => false,
    })
}

/// True if the next `take_changes` can have a removal of a node.
pub(crate) fn changes_remove(vm: &Vm) -> bool {
    vm.document_data().changes.as_ref().is_none_or(|list| list.iter().any(|c| matches!(c, Change::Remove { .. })))
}

/// True if the next `take_changes` gives `None`.
pub(crate) fn changes_unknown(vm: &Vm) -> bool {
    vm.document_data().changes.is_none()
}

/// The listeners and the slots of an event target: a node, an `Attr` object, or a `Target`.
pub fn js_data(vm: &Vm, target: Value) -> Option<&JsData> {
    match vm.host_data::<Node>(target) {
        Some(n) => n.js.as_deref(),
        None => vm.host_data::<Target>(target).map(|t| &t.js).or_else(|| crate::js::collections::attr_data(vm, target).map(|a| &a.js)),
    }
}

/// The same, for a change. The function makes the data of a node when the node has none.
pub fn js_data_mut(vm: &mut Vm, target: Value) -> Option<&mut JsData> {
    if vm.host_data::<Node>(target).is_some() {
        return vm.host_data_mut::<Node>(target).map(|n| &mut **n.js.get_or_insert_with(Default::default));
    }
    if vm.host_data::<Target>(target).is_some() {
        return vm.host_data_mut::<Target>(target).map(|t| &mut t.js);
    }
    crate::js::collections::attr_data_mut(vm, target).map(|a| &mut a.js)
}

pub struct Children<'a> {
    dom: &'a Vm,
    next: Option<NodeId>,
}

impl Iterator for Children<'_> {
    type Item = NodeId;
    fn next(&mut self) -> Option<NodeId> {
        let n = self.next?;
        self.next = node(self.dom, n).next;
        Some(n)
    }
}

/// The children of a node in the flat tree (`DomTree::flat_children`).
pub enum FlatChildren<'a> {
    Tree(Children<'a>),
    Assigned(std::slice::Iter<'a, NodeId>),
}

impl Iterator for FlatChildren<'_> {
    type Item = NodeId;
    fn next(&mut self) -> Option<NodeId> {
        match self {
            FlatChildren::Tree(c) => c.next(),
            FlatChildren::Assigned(a) => a.next().copied(),
        }
    }
}

// ---- Slot assignment (DOM Standard, "Finding slots and slotables") ----

fn is_slot(vm: &Vm, n: NodeId) -> bool {
    matches!(&node(vm, n).data, NodeData::Element(e) if e.name.ns == html5ever::ns!(html) && e.name.local == html5ever::local_name!("slot"))
}

/// The `slot` elements in a subtree, with its root, in tree order.
fn slots_in(vm: &Vm, n: NodeId) -> Vec<NodeId> {
    let mut out: Vec<NodeId> = if is_slot(vm, n) { vec![n] } else { Vec::new() };
    out.extend(vm.descendants(n).into_iter().filter(|d| is_slot(vm, *d)));
    out
}

/// Records that a slot needs a `slotchange` event.
fn signal_slot(vm: &mut Vm, slot: NodeId) {
    let document = state(vm).document;
    if let NodeData::Document(d) = &mut node_mut(vm, document).data {
        if !d.slot_signals.contains(&slot) {
            d.slot_signals.push(slot);
        }
    }
}

/// Finds the `slot` elements of a shadow tree again, after a subtree with a slot came or went.
fn refresh_slots(vm: &mut Vm, root: NodeId) {
    let slots: Vec<NodeId> = vm.descendants(root).into_iter().filter(|d| is_slot(vm, *d)).collect();
    if let NodeData::Fragment(Some(s)) = &mut node_mut(vm, root).data {
        s.slots = slots;
    }
}

/// Assigns the children of the host to the slots of a shadow tree ("assign slottables for a tree"). A slot whose
/// nodes changed gets a `slotchange` event later, and the host gets `Change::Flat`.
fn assign_slots(vm: &mut Vm, root: NodeId) {
    let Some((host, manual, slots)) = vm.shadow_data(root).map(|s| (s.host, s.manual, s.slots.clone())) else { return };
    let mut new: Vec<Vec<NodeId>> = vec![Vec::new(); slots.len()];
    if manual {
        for (i, slot) in slots.iter().enumerate() {
            new[i] = vm.element(*slot).map(|e| e.manual.iter().copied().filter(|n| node(vm, *n).parent == Some(host)).collect()).unwrap_or_default();
        }
    } else if !slots.is_empty() {
        let names: Vec<&str> = slots.iter().map(|s| vm.attr(*s, "name").unwrap_or("")).collect();
        for c in vm.children(host) {
            let name = match &node(vm, c).data {
                NodeData::Element(e) => e.attr("slot").unwrap_or(""),
                NodeData::Text(_) => "",
                _ => continue,
            };
            // The first slot with the name gets the node.
            if let Some(i) = names.iter().position(|n| *n == name) {
                new[i].push(c);
            }
        }
    }
    let mut changed = false;
    for (slot, nodes) in slots.iter().zip(&new) {
        if vm.assigned_nodes(*slot) != nodes.as_slice() {
            changed = true;
            if let NodeData::Element(e) = &mut node_mut(vm, *slot).data {
                e.assigned = nodes.clone();
            }
            signal_slot(vm, *slot);
        }
    }
    let children: Vec<NodeId> = vm.children(host).collect();
    for c in children {
        node_mut(vm, c).slot = None;
    }
    for (slot, nodes) in slots.iter().zip(new) {
        for n in nodes {
            node_mut(vm, n).slot = Some(*slot);
        }
    }
    if changed {
        note(vm, Change::Flat(host));
    }
}

fn slots_after_insert(vm: &mut Vm, parent: NodeId, child: NodeId) {
    if let Some(root) = vm.shadow_root(parent) {
        assign_slots(vm, root);
    }
    if let Some(root) = vm.containing_shadow_root(parent) {
        if !slots_in(vm, child).is_empty() {
            refresh_slots(vm, root);
            assign_slots(vm, root);
        }
        // The fallback content of a slot changed.
        if is_slot(vm, parent) && vm.assigned_nodes(parent).is_empty() {
            signal_slot(vm, parent);
        }
    }
}

/// `n` was a child of `parent`.
fn slots_after_remove(vm: &mut Vm, parent: NodeId, n: NodeId) {
    node_mut(vm, n).slot = None;
    if let Some(root) = vm.shadow_root(parent) {
        assign_slots(vm, root);
    }
    // A slot that is not in a shadow tree has no assigned nodes.
    let gone = slots_in(vm, n);
    for slot in &gone {
        let nodes = match &mut node_mut(vm, *slot).data {
            NodeData::Element(e) => std::mem::take(&mut e.assigned),
            _ => Vec::new(),
        };
        if !nodes.is_empty() {
            for a in nodes {
                node_mut(vm, a).slot = None;
            }
            signal_slot(vm, *slot);
        }
    }
    if let Some(root) = vm.containing_shadow_root(parent) {
        if !gone.is_empty() {
            refresh_slots(vm, root);
            assign_slots(vm, root);
            // The nodes of a slot that went can have no slot now: the host needs new styles.
            let host = vm.shadow_host(root).expect("a shadow root");
            note(vm, Change::Flat(host));
        }
        if is_slot(vm, parent) && vm.assigned_nodes(parent).is_empty() {
            signal_slot(vm, parent);
        }
    }
}

/// The attribute `slot` of a child of a host changed, or the attribute `name` of a slot.
fn slots_after_attr(vm: &mut Vm, n: NodeId, name: &str) {
    if name == "slot" {
        if let Some(root) = vm.parent(n).and_then(|p| vm.shadow_root(p)) {
            assign_slots(vm, root);
        }
    } else if is_slot(vm, n) {
        if let Some(root) = vm.containing_shadow_root(n) {
            assign_slots(vm, root);
        }
    }
}

/// True if an element had the `inert` attribute.
pub(crate) fn has_inert(vm: &Vm) -> bool {
    state(vm).has_inert
}

/// The content language of an element (HTML Standard, "the `lang` and `xml:lang` attributes"): the attribute of the
/// element or of its nearest ancestor. The parent of a shadow root is its host. The value "" is an unknown language.
pub(crate) fn content_language(vm: &Vm, n: NodeId) -> &str {
    let mut at = Some(n);
    while let Some(x) = at {
        if let Some(e) = vm.element(x) {
            let xml = e.attrs.iter().find(|a| &*a.name.local == "lang" && a.name.ns == html5ever::ns!(xml));
            if let Some(v) = xml.map(|a| a.value.as_str()).or_else(|| e.attr("lang")) {
                return v;
            }
        }
        at = vm.parent(x).or_else(|| vm.shadow_host(x));
    }
    ""
}

/// True for a `details` element that is open.
fn is_open_details(vm: &Vm, n: NodeId) -> bool {
    vm.is_html(n, "details") && vm.has_attr(n, "open")
}

/// The other open `details` elements of the tree of `n` that have the `name` of `n` (HTML Standard, "details name
/// group"). The list is empty if `n` has no name.
fn open_details_of_group(vm: &Vm, n: NodeId) -> Vec<NodeId> {
    let Some(name) = vm.attr(n, "name").filter(|v| !v.is_empty()) else { return Vec::new() };
    // The group is in one tree: a shadow tree has its own groups.
    vm.descendants(vm.root_of(n)).into_iter().filter(|d| *d != n && is_open_details(vm, *d) && vm.attr(*d, "name") == Some(name)).collect()
}

/// The work after a change of the `open` attribute of a `details` element: the element gets a `toggle` event
/// later, and an element that opens closes the other elements of its name group.
fn details_after_open(vm: &mut Vm, n: NodeId, was_open: bool) {
    let open = vm.has_attr(n, "open");
    if open == was_open {
        return;
    }
    let document = vm.document_of(n);
    if let NodeData::Document(d) = &mut node_mut(vm, document).data {
        // The event of two changes has the state before the first one.
        if d.shown && !d.details_toggles.iter().any(|(e, _)| *e == n) {
            d.details_toggles.push((n, was_open));
        }
    }
    if open {
        for other in open_details_of_group(vm, n) {
            vm.remove_attr(other, "open");
        }
    }
}

/// A `details` element that is open got a name or came into a tree: it closes if its name group has an open element.
fn details_joins_group(vm: &mut Vm, n: NodeId) {
    if is_open_details(vm, n) && !open_details_of_group(vm, n).is_empty() {
        vm.remove_attr(n, "open");
    }
}

/// A text with a line feed for each end of a line ("normalize newlines", Infra Standard).
pub(crate) fn lines(text: String) -> String {
    if text.contains('\r') { text.replace("\r\n", "\n").replace('\r', "\n") } else { text }
}

/// The DOM tree API. `Vm` implements it: call the functions on the VM (`dom.parent(n)`).
pub trait DomTree {
    #[doc(hidden)]
    fn vm(&self) -> &Vm;
    #[doc(hidden)]
    fn vm_mut(&mut self) -> &mut Vm;

    fn document(&self) -> NodeId {
        state(self.vm()).document
    }

    /// The version of the nodes and of their attributes. A change of the state of an element (`:hover`, `:checked`)
    /// does not change it. A fragment tree of the same tree version has only nodes that are in the heap.
    fn tree_version(&self) -> u64 {
        let s = state(self.vm());
        s.version - s.state_changes
    }

    fn version(&self) -> u64 {
        state(self.vm()).version
    }

    /// A number that grows with each insertion and each removal of a node. A change of an attribute, of a
    /// text, or of a state does not change it.
    fn structure_version(&self) -> u64 {
        state(self.vm()).structure_version
    }

    /// A number that grows when the set of the elements that give a document a named property can be
    /// different: such an element came into a tree, went out of a tree, or its `name` attribute changed.
    fn names_version(&self) -> u64 {
        state(self.vm()).names_version
    }

    /// The number of nodes that exist in the heap: the nodes that the GC did not collect.
    fn live_nodes(&self) -> usize {
        state(self.vm()).live.get()
    }

    /// The data of the document that the page shows.
    fn document_data(&self) -> &DocumentData {
        self.doc_data(self.document())
    }

    fn document_data_mut(&mut self) -> &mut DocumentData {
        let doc = self.document();
        self.doc_data_mut(doc)
    }

    /// The data of a document. `doc` is a document node.
    fn doc_data(&self, doc: NodeId) -> &DocumentData {
        match &node(self.vm(), doc).data {
            NodeData::Document(d) => d,
            _ => unreachable!("the handle refers to a document"),
        }
    }

    fn doc_data_mut(&mut self, doc: NodeId) -> &mut DocumentData {
        match &mut node_mut(self.vm_mut(), doc).data {
            NodeData::Document(d) => d,
            _ => unreachable!("the handle refers to a document"),
        }
    }

    /// The document of a node: its owner document, or the node if it is a document.
    fn document_of(&self, n: NodeId) -> NodeId {
        node(self.vm(), n).document.unwrap_or(n)
    }

    /// Makes a document that the page does not show. It has no children.
    fn create_document(&mut self, html: bool, content_type: &str) -> NodeId {
        alloc(self.vm_mut(), None, NodeData::Document(Box::new(DocumentData::new(html, content_type))))
    }

    /// The document that owns the content of the `template` elements of `doc`. The function makes it at the first
    /// call. Such a document is its own owner of template content.
    fn template_owner(&mut self, doc: NodeId) -> NodeId {
        if let Some(owner) = self.doc_data(doc).template_owner {
            return owner;
        }
        let (html, content_type) = (self.doc_data(doc).html, self.doc_data(doc).content_type.clone());
        let owner = self.create_document(html, &content_type);
        self.doc_data_mut(owner).template_owner = Some(owner);
        self.doc_data_mut(doc).template_owner = Some(owner);
        owner
    }

    fn quirks_mode(&self) -> QuirksMode {
        self.document_data().quirks
    }

    fn set_quirks_mode(&mut self, mode: QuirksMode) {
        self.document_data_mut().quirks = mode;
    }

    fn quirks_mode_of(&self, doc: NodeId) -> QuirksMode {
        self.doc_data(doc).quirks
    }

    fn set_quirks_mode_of(&mut self, doc: NodeId, mode: QuirksMode) {
        self.doc_data_mut(doc).quirks = mode;
    }

    fn kind(&self, n: NodeId) -> NodeKind {
        match node(self.vm(), n).data {
            NodeData::Document(_) => NodeKind::Document,
            NodeData::Doctype { .. } => NodeKind::Doctype,
            NodeData::Element(_) => NodeKind::Element,
            NodeData::Text(_) => NodeKind::Text,
            NodeData::Comment(_) => NodeKind::Comment,
            NodeData::Fragment(_) => NodeKind::Fragment,
            NodeData::Pi { .. } => NodeKind::ProcessingInstruction,
        }
    }

    fn parent(&self, n: NodeId) -> Option<NodeId> {
        node(self.vm(), n).parent
    }
    fn first_child(&self, n: NodeId) -> Option<NodeId> {
        node(self.vm(), n).first_child
    }
    fn last_child(&self, n: NodeId) -> Option<NodeId> {
        node(self.vm(), n).last_child
    }
    fn prev_sibling(&self, n: NodeId) -> Option<NodeId> {
        node(self.vm(), n).prev
    }
    fn next_sibling(&self, n: NodeId) -> Option<NodeId> {
        node(self.vm(), n).next
    }
    fn children(&self, n: NodeId) -> Children<'_> {
        Children { dom: self.vm(), next: self.first_child(n) }
    }

    /// The owner document of a node. It is `None` for the document.
    fn owner_document(&self, n: NodeId) -> Option<NodeId> {
        node(self.vm(), n).document
    }

    /// The parent, if the parent is an element.
    fn parent_element(&self, n: NodeId) -> Option<NodeId> {
        self.parent(n).filter(|p| self.is_element(*p))
    }

    /// The node at the top of the tree that contains `n`.
    fn root_of(&self, n: NodeId) -> NodeId {
        let mut cur = n;
        while let Some(p) = self.parent(cur) {
            cur = p;
        }
        cur
    }

    /// True if the node is in a document that a page shows. The steps of the page for a node that comes into a
    /// document use this function: a script runs, an image loads.
    fn is_connected(&self, n: NodeId) -> bool {
        // A node that is connected has the document of its shadow-including root as its owner document.
        let connected = node(self.vm(), n).connected && self.doc_data(self.document_of(n)).shown;
        debug_assert!(crate::work::uncounted(|| near_root(self.vm(), n).is_none_or(|root| connected == matches!(&node(self.vm(), root).data, NodeData::Document(d) if d.shown))));
        connected
    }

    /// True if the shadow-including root of the node is a document: the `isConnected` of the DOM Standard.
    fn in_document(&self, n: NodeId) -> bool {
        let connected = node(self.vm(), n).connected;
        debug_assert!(crate::work::uncounted(|| near_root(self.vm(), n).is_none_or(|root| connected == (self.kind(root) == NodeKind::Document))));
        connected
    }

    /// The first element in the tree of `root` that has the id `id`. For a document, the function reads the
    /// table of the ids: it does not walk the tree.
    fn element_by_id(&self, root: NodeId, id: &str) -> Option<NodeId> {
        let has_id = |n: NodeId| self.element(n).is_some_and(|e| e.id() == Some(id));
        if let NodeData::Document(d) = &node(self.vm(), root).data {
            match d.ids.get(id) {
                None => return None,
                // The usual document has one element with an id.
                Some(set) if set.len() == 1 => {
                    let n = *set.iter().next().expect("one element");
                    if has_id(n) && node(self.vm(), n).in_doc && self.document_of(n) == root {
                        return Some(n);
                    }
                }
                // The first one in tree order is the answer: the walk finds it.
                Some(_) => {}
            }
        }
        let mut cur = self.first_child(root);
        while let Some(n) = cur {
            if has_id(n) {
                return Some(n);
            }
            cur = self.next_in_tree(root, n, false);
        }
        None
    }

    // Shadow trees and the flat tree (docs/browser-design.md, section 3, "Shadow trees").

    /// True if the heap has a shadow root. While it is false, the tree functions do not look for shadow trees.
    fn has_shadow_trees(&self) -> bool {
        state(self.vm()).has_shadow
    }

    /// The shadow root of a shadow host.
    fn shadow_root(&self, host: NodeId) -> Option<NodeId> {
        self.element(host)?.shadow_root
    }

    /// The data of a shadow root. It is `None` for each other node.
    fn shadow_data(&self, root: NodeId) -> Option<&ShadowData> {
        match &node(self.vm(), root).data {
            NodeData::Fragment(Some(s)) => Some(s),
            _ => None,
        }
    }

    fn shadow_data_mut(&mut self, root: NodeId) -> Option<&mut ShadowData> {
        match &mut node_mut(self.vm_mut(), root).data {
            NodeData::Fragment(Some(s)) => Some(s),
            _ => None,
        }
    }

    /// True if the handle refers to a node that is a shadow root. The handle can be the handle of an object that
    /// is not a node.
    fn is_shadow_root_node(&self, n: NodeId) -> bool {
        matches!(self.vm().host_data::<Node>(n.value()), Some(Node { data: NodeData::Fragment(Some(_)), .. }))
    }

    /// True if `attachShadow` can give a shadow root to the element (DOM Standard, "valid shadow host name").
    fn can_be_shadow_host(&self, n: NodeId) -> bool {
        self.element(n).is_some_and(|e| e.name.ns == html5ever::ns!(html) && (SHADOW_HOSTS.contains(&&*e.name.local) || is_custom_name(&e.name.local)))
    }

    /// The host of a shadow root.
    fn shadow_host(&self, root: NodeId) -> Option<NodeId> {
        self.shadow_data(root).map(|s| s.host)
    }

    /// The shadow root of the shadow tree that contains the node, if the node is in a shadow tree.
    fn containing_shadow_root(&self, n: NodeId) -> Option<NodeId> {
        if !self.has_shadow_trees() {
            return None;
        }
        let root = self.root_of(n);
        self.shadow_data(root).map(|_| root)
    }

    /// The root of the node in the tree that has each shadow tree below its host (the shadow-including root).
    fn composed_root(&self, n: NodeId) -> NodeId {
        let mut root = self.root_of(n);
        while let Some(host) = self.shadow_host(root) {
            root = self.root_of(host);
        }
        root
    }

    /// The parent of the node, or the host if the node is a shadow root.
    fn composed_parent(&self, n: NodeId) -> Option<NodeId> {
        self.parent(n).or_else(|| self.shadow_host(n))
    }

    /// True if `other` is `n`, a descendant of `n`, or a node in a shadow tree below `n`.
    fn composed_contains(&self, n: NodeId, other: NodeId) -> bool {
        let mut cur = Some(other);
        while let Some(c) = cur {
            if c == n {
                return true;
            }
            cur = self.composed_parent(c);
        }
        false
    }

    /// All nodes below `n` in tree order, with the nodes of the shadow trees. The shadow root of an element comes
    /// before the children of the element. `n` is not included.
    fn composed_descendants(&self, n: NodeId) -> Vec<NodeId> {
        if !self.has_shadow_trees() {
            return self.descendants(n);
        }
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = vec![n];
        let mut first = true;
        while let Some(c) = stack.pop() {
            if !std::mem::take(&mut first) {
                out.push(c);
            }
            let at = stack.len();
            stack.extend(self.children(c));
            stack[at..].reverse();
            stack.extend(self.shadow_root(c));
        }
        out
    }

    /// The `slot` element that a child of a shadow host is assigned to.
    fn assigned_slot(&self, n: NodeId) -> Option<NodeId> {
        node(self.vm(), n).slot
    }

    /// The nodes that are assigned to a `slot` element.
    fn assigned_nodes(&self, slot: NodeId) -> &[NodeId] {
        self.element(slot).map_or(&[], |e| &e.assigned)
    }

    /// The children of a node in the flat tree: the children of the shadow root for a shadow host, the assigned
    /// nodes for a slot that has assigned nodes, and the children for each other node.
    fn flat_children(&self, n: NodeId) -> FlatChildren<'_> {
        if let NodeData::Element(e) = &node(self.vm(), n).data {
            if let Some(root) = e.shadow_root {
                return FlatChildren::Tree(self.children(root));
            }
            if !e.assigned.is_empty() {
                return FlatChildren::Assigned(e.assigned.iter());
            }
        }
        FlatChildren::Tree(self.children(n))
    }

    /// The parent of a node in the flat tree. A child of a shadow host without a slot has none, and the fallback
    /// content of a slot with assigned nodes has none: such a node makes no box.
    fn flat_parent(&self, n: NodeId) -> Option<NodeId> {
        let this = node(self.vm(), n);
        let p = this.parent?;
        match &node(self.vm(), p).data {
            NodeData::Fragment(Some(s)) => Some(s.host),
            NodeData::Element(e) if e.shadow_root.is_some() => this.slot,
            NodeData::Element(e) if !e.assigned.is_empty() => None,
            _ => Some(p),
        }
    }

    /// The parent in the flat tree, if it is an element.
    fn flat_parent_element(&self, n: NodeId) -> Option<NodeId> {
        self.flat_parent(n).filter(|p| self.is_element(*p))
    }

    /// All nodes below `n` in the flat tree, in the order of the flat tree. `n` is not included.
    fn flat_descendants(&self, n: NodeId) -> Vec<NodeId> {
        if !self.has_shadow_trees() {
            return self.descendants(n);
        }
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = self.flat_children(n).collect();
        stack.reverse();
        while let Some(c) = stack.pop() {
            out.push(c);
            let at = stack.len();
            stack.extend(self.flat_children(c));
            stack[at..].reverse();
        }
        out
    }

    /// Gives an element a shadow root. The caller made the checks of `attachShadow`.
    fn attach_shadow(&mut self, data: ShadowData) -> NodeId {
        let host = data.host;
        let doc = self.document_of(host);
        let root = alloc(self.vm_mut(), Some(doc), NodeData::Fragment(Some(Box::new(ShadowData { slots: Vec::new(), ..data }))));
        if let Some(e) = self.element_mut(host) {
            e.shadow_root = Some(root);
        }
        node_mut(self.vm_mut(), root).connected = node(self.vm(), host).connected;
        state_mut(self.vm_mut()).has_shadow = true;
        // The children of the host are not in the flat tree now.
        note(self.vm_mut(), Change::Flat(host));
        root
    }

    /// Sets the nodes of `slot.assign()`. A node goes out of the list of each other slot.
    fn set_manual_slot(&mut self, slot: NodeId, nodes: Vec<NodeId>) {
        if !self.has_shadow_trees() && self.element(slot).is_none_or(|e| e.manual.is_empty()) && nodes.is_empty() {
            return;
        }
        // The roots of the shadow trees whose slots have one of the nodes.
        let mut roots: Vec<NodeId> = Vec::new();
        for n in &nodes {
            if let Some(host) = self.parent(*n) {
                if let Some(root) = self.shadow_root(host) {
                    let others: Vec<NodeId> = self.shadow_data(root).map(|s| s.slots.clone()).unwrap_or_default();
                    for o in others.into_iter().filter(|o| *o != slot) {
                        if let Some(e) = self.element_mut(o) {
                            e.manual.retain(|m| m != n);
                        }
                    }
                    roots.push(root);
                }
            }
        }
        if let Some(e) = self.element_mut(slot) {
            e.manual = nodes;
        }
        roots.extend(self.containing_shadow_root(slot));
        roots.sort_unstable();
        roots.dedup();
        for root in roots {
            assign_slots(self.vm_mut(), root);
        }
    }

    /// Takes the `slot` elements that wait for their `slotchange` event.
    fn take_slot_signals(&mut self) -> Vec<NodeId> {
        std::mem::take(&mut self.document_data_mut().slot_signals)
    }

    fn has_slot_signals(&self) -> bool {
        !self.document_data().slot_signals.is_empty()
    }

    /// Takes the `details` elements that wait for their `toggle` event, each with its state before the change.
    fn take_details_toggles(&mut self) -> Vec<(NodeId, bool)> {
        std::mem::take(&mut self.document_data_mut().details_toggles)
    }

    fn has_details_toggles(&self) -> bool {
        !self.document_data().details_toggles.is_empty()
    }

    /// True if `other` is `n` or a descendant of `n`.
    /// The number of a node in the list of the children of its parent.
    fn index_of(&self, n: NodeId) -> usize {
        let mut i = 0;
        let mut cur = self.prev_sibling(n);
        while let Some(p) = cur {
            i += 1;
            cur = self.prev_sibling(p);
        }
        i
    }

    /// The child with the number `index`.
    fn child_at(&self, n: NodeId, index: usize) -> Option<NodeId> {
        self.children(n).nth(index)
    }

    /// The length of a node (DOM Standard): the bytes of its text, or the number of its children.
    fn node_length(&self, n: NodeId) -> usize {
        match self.text(n) {
            Some(t) => t.len(),
            None => self.children(n).count(),
        }
    }

    /// The selection of a document: the anchor and the focus. Each node is connected.
    fn selection_of(&self, doc: NodeId) -> Option<(Pos, Pos)> {
        let (anchor, focus) = self.doc_data(doc).selection?;
        let pos = |b: Boundary| match b {
            Boundary::Data(n, offset) => {
                let text = self.text(n).unwrap_or("");
                let mut offset = offset.min(text.len());
                while !text.is_char_boundary(offset) {
                    offset -= 1;
                }
                Pos { node: n, offset }
            }
            Boundary::Child(n, after) => Pos { node: n, offset: after.filter(|a| self.parent(*a) == Some(n)).map_or(0, |a| self.index_of(a) + 1) },
        };
        Some((pos(anchor), pos(focus)))
    }

    /// The selection of the document that the page shows.
    fn doc_selection(&self) -> Option<(Pos, Pos)> {
        self.selection_of(self.document())
    }

    /// Sets the selection of a document, or removes it (`None`). An end in a node that is not connected to this
    /// document removes the selection. Returns true if the selection changed.
    fn set_selection_of(&mut self, doc: NodeId, to: Option<(Pos, Pos)>) -> bool {
        let old = self.selection_of(doc);
        let to = to.filter(|(a, f)| [a, f].iter().all(|p| self.is_connected(p.node) && self.document_of(p.node) == doc));
        let boundary = |p: Pos| match self.text(p.node) {
            Some(_) => Boundary::Data(p.node, p.offset),
            None => Boundary::Child(p.node, p.offset.checked_sub(1).and_then(|i| self.child_at(p.node, i).or(self.last_child(p.node)))),
        };
        let new = to.map(|(a, f)| (boundary(a), boundary(f)));
        let d = self.doc_data_mut(doc);
        d.selection = new;
        let changed = self.selection_of(doc) != old;
        if changed {
            self.doc_data_mut(doc).selection_epoch += 1;
        }
        changed
    }

    fn set_doc_selection(&mut self, to: Option<(Pos, Pos)>) -> bool {
        let doc = self.document();
        self.set_selection_of(doc, to)
    }

    fn contains(&self, n: NodeId, other: NodeId) -> bool {
        let mut cur = Some(other);
        while let Some(c) = cur {
            if c == n {
                return true;
            }
            cur = self.parent(c);
        }
        false
    }

    fn element(&self, n: NodeId) -> Option<&ElementData> {
        match &node(self.vm(), n).data {
            NodeData::Element(e) => Some(e),
            _ => None,
        }
    }

    fn is_element(&self, n: NodeId) -> bool {
        matches!(node(self.vm(), n).data, NodeData::Element(_))
    }

    fn local_name(&self, n: NodeId) -> Option<&LocalName> {
        self.element(n).map(|e| &e.name.local)
    }

    /// True if the node is an HTML element with this name.
    fn is_html(&self, n: NodeId, name: &str) -> bool {
        self.element(n).is_some_and(|e| e.is_html(name))
    }

    fn attr(&self, n: NodeId, name: &str) -> Option<&str> {
        self.element(n)?.attr(name)
    }

    fn has_attr(&self, n: NodeId, name: &str) -> bool {
        self.attr(n, name).is_some()
    }

    /// The text of a text node or of a comment, or the data of a processing instruction.
    fn text(&self, n: NodeId) -> Option<&str> {
        match &node(self.vm(), n).data {
            NodeData::Text(t) | NodeData::Comment(t) | NodeData::Pi { data: t, .. } => Some(t),
            _ => None,
        }
    }

    /// The target of a processing instruction.
    fn pi_target(&self, n: NodeId) -> Option<&str> {
        match &node(self.vm(), n).data {
            NodeData::Pi { target, .. } => Some(target),
            _ => None,
        }
    }

    /// The text of all text nodes below the node, in tree order.
    fn text_content(&self, n: NodeId) -> String {
        let mut out = String::new();
        if let NodeData::Text(t) = &node(self.vm(), n).data {
            out.push_str(t);
        }
        for d in self.descendants(n) {
            if let NodeData::Text(t) = &node(self.vm(), d).data {
                out.push_str(t);
            }
        }
        out
    }

    fn doctype(&self, n: NodeId) -> Option<(&str, &str, &str)> {
        match &node(self.vm(), n).data {
            NodeData::Doctype { name, public_id, system_id } => Some((name, public_id, system_id)),
            _ => None,
        }
    }

    fn state(&self, n: NodeId) -> ElementState {
        self.element(n).map(|e| e.state).unwrap_or_default()
    }

    fn template_contents(&self, n: NodeId) -> Option<NodeId> {
        self.element(n)?.template_contents
    }

    /// The root element (`<html>`) of the document that the page shows.
    fn root_element(&self) -> Option<NodeId> {
        self.root_element_of(self.document())
    }

    /// The root element of a document.
    fn root_element_of(&self, doc: NodeId) -> Option<NodeId> {
        self.children(doc).find(|c| self.is_element(*c))
    }

    /// All nodes below `n` in tree order. `n` is not included.
    fn descendants(&self, n: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        walk_below(self.vm(), n, |c, _| out.push(c));
        out
    }

    /// The elements of `composed_descendants` for which `keep` is true. The walk reads each node one time, so it
    /// costs less than a filter of the list.
    fn composed_elements(&self, n: NodeId, keep: impl Fn(&ElementData) -> bool) -> Vec<NodeId>
    where
        Self: Sized,
    {
        if self.has_shadow_trees() {
            return self.composed_descendants(n).into_iter().filter(|c| self.element(*c).is_some_and(&keep)).collect();
        }
        let mut out = Vec::new();
        walk_below(self.vm(), n, |c, node| {
            if let NodeData::Element(e) = &node.data {
                if keep(e) {
                    out.push(c);
                }
            }
        });
        out
    }

    /// The node after `n` in tree order that is below `root`. With `skip_children`, the search does not go into `n`.
    fn next_in_tree(&self, root: NodeId, n: NodeId, skip_children: bool) -> Option<NodeId> {
        if !skip_children {
            if let Some(c) = self.first_child(n) {
                return Some(c);
            }
        }
        let mut cur = n;
        while cur != root {
            if let Some(s) = self.next_sibling(cur) {
                return Some(s);
            }
            cur = self.parent(cur)?;
        }
        None
    }

    // The style slot and the layout slot.

    fn style(&self, n: NodeId) -> Option<&Rc<ComputedStyle>> {
        node(self.vm(), n).style.as_ref()
    }
    fn set_style(&mut self, n: NodeId, style: Option<Rc<ComputedStyle>>) {
        // Each style of a document with a counter counts its bytes (`crate::count`): a style without a count is a hole
        // in the layout limit.
        debug_assert!(style.as_ref().is_none_or(|s| s.count.is_counted()) || self.document_data().styles.is_none(), "a style without a count");
        // Only another style object can change the layout. The log is in the document: most calls do not read it.
        let (doc, other) = {
            let old = node(self.vm(), n);
            (old.document.unwrap_or(n), other_style(old.style.as_ref(), style.as_ref()))
        };
        if other && self.doc_data(doc).style_log.on {
            let changed = match (&node(self.vm(), n).style, &style) {
                // A full pass of the cascade makes equal styles: the comparison is faster than `same_layout`.
                (Some(a), Some(b)) => **a != **b && !a.same_layout(b),
                _ => true,
            };
            if changed {
                self.doc_data_mut(doc).style_log.add(n);
            }
        }
        // The boxes hold the style object: another object, also with the same values, needs new boxes.
        if other && self.doc_data(doc).style_log.boxes_on {
            self.doc_data_mut(doc).style_log.add_box(n);
        }
        node_mut(self.vm_mut(), n).style = style;
    }
    fn pseudo_style(&self, n: NodeId, pseudo: Pseudo) -> Option<&Rc<ComputedStyle>> {
        node(self.vm(), n).pseudo_styles.as_ref()?[pseudo as usize].as_ref()
    }
    fn set_pseudo_style(&mut self, n: NodeId, pseudo: Pseudo, style: Option<Rc<ComputedStyle>>) {
        debug_assert!(style.as_ref().is_none_or(|s| s.count.is_counted()) || self.document_data().styles.is_none(), "a style without a count");
        // The cascade calls this for each pseudo-element of each element, and most have no style: such a call does
        // not read the log.
        let (doc, other) = {
            let old = node(self.vm(), n);
            let slot = old.pseudo_styles.as_ref().and_then(|list| list[pseudo as usize].as_ref());
            (old.document.unwrap_or(n), other_style(slot, style.as_ref()))
        };
        if other && self.doc_data(doc).style_log.on {
            // The box of a pseudo-element has no element: the boxes around it have its intrinsic widths.
            let changed = match (self.pseudo_style(n, pseudo), &style) {
                (Some(a), Some(b)) => **a != **b,
                _ => true,
            };
            if changed {
                self.doc_data_mut(doc).style_log.add(n);
            }
        }
        if other && self.doc_data(doc).style_log.boxes_on {
            self.doc_data_mut(doc).style_log.add_box(n);
        }
        let styles = &mut node_mut(self.vm_mut(), n).pseudo_styles;
        if style.is_some() || styles.is_some() {
            let list = styles.get_or_insert_default();
            list[pseudo as usize] = style;
            if list.iter().all(Option::is_none) {
                *styles = None;
            }
        }
    }
    /// The border box of the first box of the node, in page coordinates without scroll offsets. A node that is not
    /// connected (`is_connected`) has no box: a layout empties the slots of the nodes of its document only, so the
    /// slot of a node that went out of the document can keep an old box.
    fn layout_rect(&self, n: NodeId) -> Option<Rect> {
        let node = node(self.vm(), n);
        node.layout_rect.filter(|_| node.connected && self.doc_data(self.document_of(n)).shown)
    }
    /// `inline` is true if the box is an inline box (not an atomic inline).
    fn set_layout_rect(&mut self, n: NodeId, rect: Option<Rect>, inline: bool) {
        let node = node_mut(self.vm_mut(), n);
        node.layout_rect = rect;
        node.inline_box = inline;
    }
    /// True if the box of a node is the containing block of the fixed boxes in it (`ComputedStyle::contains_fixed`).
    fn contains_fixed(&self, n: NodeId) -> bool {
        let root = self.root_element() == Some(n);
        self.style(n).is_some_and(|s| s.contains_fixed(root, node(self.vm(), n).inline_box))
    }
    /// The same for the boxes with `position: absolute` (`ComputedStyle::contains_absolute`).
    fn contains_absolute(&self, n: NodeId) -> bool {
        let root = self.root_element() == Some(n);
        self.style(n).is_some_and(|s| s.contains_absolute(root, node(self.vm(), n).inline_box))
    }
    /// The style of `::details-content` that a child of a `details` element inherits. `None`: the node is the summary, or
    /// its parent is another element.
    fn details_content(&self, n: NodeId) -> Option<&Rc<ComputedStyle>> {
        let style = self.pseudo_style(self.parent(n)?, Pseudo::DetailsContent)?;
        (!crate::input::focus::is_details_summary(self.vm(), n)).then_some(style)
    }

    /// True if an element around the node does not show its content (`content-visibility: hidden`).
    fn is_skipped(&self, n: NodeId) -> bool {
        let (mut below, mut at) = (n, self.flat_parent_element(n));
        while let Some(p) = at {
            let skips = |s: &Rc<ComputedStyle>| s.skips_content(s.display.is_inline_box());
            if self.style(p).is_some_and(skips) || self.details_content(below).is_some_and(|s| s.display == crate::style::Display::None || skips(s)) {
                return true;
            }
            below = p;
            at = self.flat_parent_element(p);
        }
        false
    }
    /// The style of a node whose box can have a transform: each box that is not an inline box (CSS Transforms 1,
    /// "transformable element").
    fn transformable_style(&self, n: NodeId) -> Option<&Rc<ComputedStyle>> {
        let node = node(self.vm(), n);
        node.style.as_ref().filter(|_| !node.inline_box && node.layout_rect.is_some())
    }

    /// The scroll offset of a scroll container.
    fn scroll_offset(&self, n: NodeId) -> Point {
        let node = node(self.vm(), n);
        let NodeData::Element(e) = &node.data else { return Point::default() };
        // An element that is not a scroll container now keeps its offset, as in Chrome, and the offset has no effect. The
        // text of a control scrolls in each case. An element without a box, and an inline box, does not scroll.
        let boxed = |s: &ComputedStyle| s.scrolls() && !matches!(s.display, Display::None | Display::Contents | Display::Inline);
        let used = e.scroll == Point::default() || matches!(&*e.name.local, "input" | "textarea") || node.style.as_ref().is_some_and(|s| boxed(s));
        if used { e.scroll } else { Point::default() }
    }

    /// The line of the start tag of an element in the text of the document, or 0 (see `ElementData`).
    fn source_line(&self, n: NodeId) -> u32 {
        self.element(n).map_or(0, |e| e.source_line)
    }

    /// The "force async" flag of a `script` element.
    fn force_async(&self, n: NodeId) -> bool {
        self.element(n).is_some_and(|e| e.force_async)
    }

    /// The "explicitly enabled" flag of a `link` element.
    fn explicitly_enabled(&self, n: NodeId) -> bool {
        self.element(n).is_some_and(|e| e.explicitly_enabled)
    }

    fn clear_force_async(&mut self, n: NodeId) {
        if let NodeData::Element(e) = &mut node_mut(self.vm_mut(), n).data {
            e.force_async = false;
        }
    }

    fn set_source_line(&mut self, n: NodeId, line: u32) {
        if let NodeData::Element(e) = &mut node_mut(self.vm_mut(), n).data {
            e.source_line = line;
        }
    }

    /// Sets the nonce of an element, and not its `nonce` attribute (`ElementPolicy`).
    fn set_nonce(&mut self, n: NodeId, nonce: &str) {
        if let NodeData::Element(e) = &mut node_mut(self.vm_mut(), n).data {
            e.policy.nonce = Some(nonce.into());
        }
    }

    /// Trusted Types accepted the text of a script element with this digest (`TrustedText::digest`).
    fn set_trusted_script(&mut self, n: NodeId, digest: Vec<u8>) {
        if let NodeData::Element(e) = &mut node_mut(self.vm_mut(), n).data {
            e.policy.script.get_or_insert_default().digest = Some(digest.into());
        }
    }

    /// Keeps the text that a script element runs later (`TrustedText::run`).
    fn set_script_run(&mut self, n: NodeId, text: String) {
        self.vm_mut().note_host_bytes(text.len());
        if let NodeData::Element(e) = &mut node_mut(self.vm_mut(), n).data {
            e.policy.script.get_or_insert_default().run = Some(text.into());
        }
    }

    /// Takes the text of `set_script_run`.
    fn take_script_run(&mut self, n: NodeId) -> Option<String> {
        match &mut node_mut(self.vm_mut(), n).data {
            NodeData::Element(e) => e.policy.script.as_mut()?.run.take().map(String::from),
            _ => None,
        }
    }

    /// The tag of an element has an attribute two times (`ElementPolicy`).
    fn set_duplicate_attributes(&mut self, n: NodeId) {
        if let NodeData::Element(e) = &mut node_mut(self.vm_mut(), n).data {
            e.policy.duplicate_attrs = true;
        }
    }

    /// Sets the scroll offset. This is not a change of the tree: the version stays.
    fn set_scroll_offset(&mut self, n: NodeId, to: Point) {
        if let NodeData::Element(e) = &mut node_mut(self.vm_mut(), n).data {
            e.scroll = to;
        }
    }

    // The state of form controls.

    fn element_mut(&mut self, n: NodeId) -> Option<&mut ElementData> {
        match &mut node_mut(self.vm_mut(), n).data {
            NodeData::Element(e) => Some(e),
            _ => None,
        }
    }

    /// The value of a form control. An `input` has its changed value, or its `value` attribute after the value
    /// sanitization algorithm of its type (`forms::value` gives the value of a script). A `textarea` has its
    /// changed value or the text of its child text nodes. A `select` has the value of its first selected option.
    /// An `option` has its `value` attribute or its text.
    fn control_value(&self, n: NodeId) -> String {
        let Some(e) = self.element(n) else { return String::new() };
        if let Some(v) = &e.value {
            return v.clone();
        }
        if e.is_html("textarea") {
            // The child text content (HTML Standard, section 4.10.11): the text of a descendant element is not a part.
            let text = self.children(n).filter_map(|c| match &node(self.vm(), c).data {
                NodeData::Text(t) => Some(t.as_str()),
                _ => None,
            });
            lines(text.collect())
        } else if e.is_html("select") {
            options::selected(self.vm(), n).map(|o| self.control_value(o)).unwrap_or_default()
        } else if e.is_html("option") {
            match e.attr("value") {
                Some(v) => v.to_string(),
                None => self.text_content(n).split_ascii_whitespace().collect::<Vec<_>>().join(" "),
            }
        } else if e.is_html("input") {
            crate::forms::sanitize(self.vm(), n, e.attr("value").unwrap_or(""))
        } else {
            e.attr("value").unwrap_or("").to_string()
        }
    }

    /// Sets the value of a text control. The value does not come from the content after this call. The lines of a
    /// `textarea` end with a line feed (`lines`).
    fn set_control_value(&mut self, n: NodeId, value: &str) {
        if let Some(e) = self.element_mut(n) {
            if e.value.as_deref() != Some(value) {
                e.value = Some(value.to_string());
                e.user_value = false;
                note(self.vm_mut(), Change::Value(n));
            } else if std::mem::take(&mut e.user_value) {
                note(self.vm_mut(), Change::Value(n));
            }
        }
    }

    /// Sets the value of a text control for the user.
    fn set_user_value(&mut self, n: NodeId, value: &str) {
        self.set_control_value(n, value);
        if let Some(e) = self.element_mut(n) {
            e.user_value = true;
        }
    }

    /// True if the last change of the value of the text control was by the user.
    fn has_user_value(&self, n: NodeId) -> bool {
        self.element(n).is_some_and(|e| e.value.is_some() && e.user_value)
    }

    /// The CSS text of a `style` element: its text content, or the rules that a script changed.
    fn sheet_text(&self, n: NodeId) -> String {
        let text = self.text_content(n);
        match style_edit(self.vm(), n).and_then(|e| e.rules.as_ref()) {
            Some(rules) => rules.text().to_string(),
            None => text,
        }
    }

    /// True if the user or a script changed the value of the text control.
    fn has_changed_value(&self, n: NodeId) -> bool {
        self.element(n).is_some_and(|e| e.value.is_some())
    }

    /// Makes the value, the checkedness, and the selectedness of a control come from the content again: the dirty
    /// flags become false. A form reset uses this function. A radio button that the `checked` attribute checks
    /// unchecks the other buttons of its group.
    fn reset_control_value(&mut self, n: NodeId) {
        let Some(e) = self.element_mut(n) else { return };
        let dirty = std::mem::take(&mut e.checked_dirty);
        let (input, checked) = (e.is_html("input"), e.attr("checked").is_some());
        let files = !std::mem::take(&mut e.files).is_empty();
        // The caller finds the selected option of the `select` after this (`options::settle`).
        let selected = e.is_html("option") && e.attr("selected").is_some();
        let changed = std::mem::replace(&mut e.selected, selected) != selected;
        if e.value.take().is_some() | changed | dirty | files {
            note(self.vm_mut(), Change::Value(n));
        }
        // A button that its group unchecked is not dirty, so the checkedness can be different without a flag.
        if input {
            self.set_state(n, ElementState::CHECKED, checked);
            if checked {
                radio_changed(self.vm_mut(), n);
            }
        }
    }

    /// The checkedness of a check box or of a radio button.
    fn checked(&self, n: NodeId) -> bool {
        self.state(n).contains(ElementState::CHECKED)
    }

    /// Sets the checkedness. After this call, a change of the `checked` attribute does not change the checkedness.
    /// A checked radio button unchecks the other buttons of its group (`crate::forms::radio_group`).
    fn set_checked(&mut self, n: NodeId, on: bool) {
        if let Some(e) = self.element_mut(n) {
            e.checked_dirty = true;
        }
        self.set_state(n, ElementState::CHECKED, on);
        if on {
            state_mut(self.vm_mut()).has_checked = true;
            radio_changed(self.vm_mut(), n);
        }
    }

    /// The `option` elements of a `select`, in tree order.
    fn select_options(&self, select: NodeId) -> Vec<NodeId> {
        options::each_option(self.vm(), select).collect()
    }

    /// The selectedness of an `option`.
    fn option_selected(&self, n: NodeId) -> bool {
        self.element(n).is_some_and(|e| e.selected)
    }

    fn set_option_selected(&mut self, n: NodeId, on: bool) {
        options::set_option(self.vm_mut(), n, on, true);
    }

    /// The index of the first selected option of a `select`.
    fn selected_index(&self, select: NodeId) -> Option<usize> {
        let option = options::selected(self.vm(), select)?;
        options::each_option(self.vm(), select).position(|o| o == option)
    }

    /// Selects one option of a `select` and removes the selectedness of the others. `None` selects no option.
    fn set_selected_index(&mut self, select: NodeId, index: Option<usize>) {
        let option = index.and_then(|i| options::each_option(self.vm(), select).nth(i));
        options::select_only(self.vm_mut(), select, option);
    }

    /// The selection of a text control: the anchor and the focus, as byte offsets in the value.
    /// The two are equal when the selection is only a caret.
    fn selection(&self, n: NodeId) -> (usize, usize) {
        self.element(n).map(|e| e.selection).unwrap_or_default()
    }

    /// Sets the selection of a text control. The function does not change the version: the tree is the same.
    fn set_selection(&mut self, n: NodeId, anchor: usize, focus: usize) {
        if let Some(e) = self.element_mut(n) {
            e.selection = (anchor, focus);
            e.selection_direction = 0;
        }
    }

    fn selection_direction(&self, n: NodeId) -> u8 {
        self.element(n).map_or(0, |e| e.selection_direction)
    }

    fn set_selection_direction(&mut self, n: NodeId, direction: u8) {
        if let Some(e) = self.element_mut(n) {
            e.selection_direction = direction;
        }
    }

    /// The message that a script gave the control with `setCustomValidity`.
    fn custom_validity(&self, n: NodeId) -> Option<&str> {
        self.element(n).map(|e| e.custom_validity.as_str()).filter(|m| !m.is_empty())
    }

    fn set_custom_validity(&mut self, n: NodeId, message: &str) {
        if let Some(e) = self.element_mut(n) {
            if e.custom_validity != message {
                e.custom_validity = message.to_string();
                // `:valid` and `:invalid` read the message.
                note(self.vm_mut(), Change::Value(n));
            }
        }
    }

    /// The form of a control: the element that the `form` attribute names, or the nearest `form` ancestor.
    fn form_owner(&self, n: NodeId) -> Option<NodeId> {
        crate::forms::form_owner(self.vm(), n)
    }

    // Changes.

    fn create_element(&mut self, name: QualName, attrs: Vec<Attr>) -> NodeId {
        let doc = self.document();
        self.create_element_in(doc, name, attrs)
    }

    /// Makes an element whose owner document is `doc`.
    fn create_element_in(&mut self, doc: NodeId, name: QualName, attrs: Vec<Attr>) -> NodeId {
        // An element of a parser gets its "is value" from the `is` attribute of its tag.
        let is_value = attrs.iter().find(|a| a.name.ns.is_empty() && &*a.name.local == "is").map(|a| a.value.as_str().into());
        let mut e = ElementData {
            name,
            attrs,
            id: None,
            classes: Vec::new(),
            state: ElementState::default(),
            template_contents: None,
            shadow_root: None,
            assigned: Vec::new(),
            manual: Vec::new(),
            references: Vec::new(),
            value: None,
            checked_dirty: false,
            user_value: false,
            selected: false,
            current: None,
            none_chosen: false,
            selection: (0, 0),
            selection_direction: 0,
            custom_validity: String::new(),
            custom: None,
            media: None,
            is_value,
            sheet_edit: None,
            sheet_number: 0,
            files: Vec::new(),
            scroll: Point::default(),
            source_line: 0,
            image_source: Default::default(),
            lazy_source: Default::default(),
            has_anchor: Cell::new(0),
            force_async: true,
            explicitly_enabled: false,
            policy: ElementPolicy::default(),
        };
        e.policy.nonce = e.attr("nonce").map(Into::into);
        e.refresh();
        if e.refresh_checked() {
            state_mut(self.vm_mut()).has_checked = true;
        }
        if e.attr("inert").is_some() {
            state_mut(self.vm_mut()).has_inert = true;
        }
        if e.is_html("option") {
            e.selected = e.attr("selected").is_some();
            state_mut(self.vm_mut()).has_options = true;
        }
        let is_template = e.is_html("template");
        let is_media = e.is_html("video") || e.is_html("audio");
        let id = alloc(self.vm_mut(), Some(doc), NodeData::Element(Box::new(e)));
        if is_media {
            crate::media::created(self.vm_mut(), id);
        }
        if is_template {
            let owner = self.template_owner(doc);
            let contents = alloc(self.vm_mut(), Some(owner), NodeData::Fragment(None));
            if let NodeData::Element(e) = &mut node_mut(self.vm_mut(), id).data {
                e.template_contents = Some(contents);
            }
        }
        id
    }

    /// Makes an HTML element without attributes.
    fn create_html_element(&mut self, name: &str) -> NodeId {
        self.create_element(QualName::new(None, html5ever::ns!(html), LocalName::from(name)), Vec::new())
    }

    fn create_text(&mut self, text: &str) -> NodeId {
        let doc = self.document();
        self.create_text_in(doc, text)
    }

    fn create_comment(&mut self, text: &str) -> NodeId {
        let doc = self.document();
        self.create_comment_in(doc, text)
    }

    fn create_fragment(&mut self) -> NodeId {
        let doc = self.document();
        self.create_fragment_in(doc)
    }

    fn create_doctype(&mut self, name: &str, public_id: &str, system_id: &str) -> NodeId {
        let doc = self.document();
        self.create_doctype_in(doc, name, public_id, system_id)
    }

    fn create_text_in(&mut self, doc: NodeId, text: &str) -> NodeId {
        alloc(self.vm_mut(), Some(doc), NodeData::Text(text.to_string()))
    }

    fn create_comment_in(&mut self, doc: NodeId, text: &str) -> NodeId {
        alloc(self.vm_mut(), Some(doc), NodeData::Comment(text.to_string()))
    }

    fn create_fragment_in(&mut self, doc: NodeId) -> NodeId {
        alloc(self.vm_mut(), Some(doc), NodeData::Fragment(None))
    }

    fn create_pi_in(&mut self, doc: NodeId, target: &str, data: &str) -> NodeId {
        alloc(self.vm_mut(), Some(doc), NodeData::Pi { target: target.to_string(), data: data.to_string() })
    }

    fn create_doctype_in(&mut self, doc: NodeId, name: &str, public_id: &str, system_id: &str) -> NodeId {
        alloc(
            self.vm_mut(),
            Some(doc),
            NodeData::Doctype { name: name.to_string(), public_id: public_id.to_string(), system_id: system_id.to_string() },
        )
    }

    /// Makes a copy of a node. With `deep`, the copy has copies of all descendants. The copy has no parent and no listeners.
    fn clone_node(&mut self, n: NodeId, deep: bool) -> NodeId {
        let doc = self.document_of(n);
        self.clone_node_in(n, deep, doc)
    }

    /// Makes a copy of a node whose owner document is `doc` (`importNode`).
    fn clone_node_in(&mut self, n: NodeId, deep: bool, doc: NodeId) -> NodeId {
        let root = self.clone_one(n, doc);
        // A list of work, not recursion: a tree has no depth limit. An item is a node, its copy, the owner
        // document of the copies of its children, and true if the children get copies.
        let mut work = vec![(n, root, doc, deep)];
        while let Some((from, to, doc, deep)) = work.pop() {
            // A shadow root that is clonable gets a copy with all its descendants, also when `deep` is false.
            if let Some(data) = self.shadow_root(from).and_then(|r| self.shadow_data(r)).filter(|s| s.clonable).cloned() {
                if self.shadow_root(to).is_none() {
                    let from_root = self.shadow_root(from).expect("a shadow host");
                    let to_root = self.attach_shadow(ShadowData { host: to, ..data });
                    work.push((from_root, to_root, doc, true));
                }
            }
            if !deep {
                continue;
            }
            if let (Some(from), Some(to)) = (self.template_contents(from), self.template_contents(to)) {
                let owner = self.document_of(to);
                work.push((from, to, owner, true));
            }
            let kids: Vec<NodeId> = self.children(from).collect();
            for k in kids {
                let c = self.clone_one(k, doc);
                self.append_child(to, c);
                work.push((k, c, doc, true));
            }
        }
        root
    }

    /// Makes a copy of a node without its descendants.
    #[doc(hidden)]
    fn clone_one(&mut self, n: NodeId, doc: NodeId) -> NodeId {
        enum Source {
            Element,
            Text(String),
            Comment(String),
            Doctype(String, String, String),
            Pi(String, String),
            Fragment,
        }
        let source = match &node(self.vm(), n).data {
            NodeData::Element(_) => Source::Element,
            NodeData::Text(t) => Source::Text(t.clone()),
            NodeData::Comment(t) => Source::Comment(t.clone()),
            NodeData::Doctype { name, public_id, system_id } => Source::Doctype(name.clone(), public_id.clone(), system_id.clone()),
            NodeData::Pi { target, data } => Source::Pi(target.clone(), data.clone()),
            NodeData::Fragment(_) | NodeData::Document(_) => Source::Fragment,
        };
        match source {
            Source::Element => {
                let (name, attrs, value, dirty, state, is_value, policy, files) = {
                    let e = self.element(n).expect("an element");
                    (e.name.clone(), e.attrs.clone(), e.value.clone(), e.checked_dirty && !e.is_html("option"), e.state, e.is_value.clone(), e.policy.clone(), e.files.clone())
                };
                let copy = self.create_element_in(doc, name, attrs);
                self.vm_mut().note_host_bytes(value.as_ref().map_or(0, |v| v.len()) + files_size(&files));
                if let NodeData::Element(c) = &mut node_mut(self.vm_mut(), copy).data {
                    c.value = value;
                    // As in Chrome, the copy of a file control has its files.
                    c.files = files;
                    // The copy of an option has the selectedness of its attribute, as in Chrome.
                    c.checked_dirty = dirty;
                    // The copy has the "is value" of the node, not the value of the `is` attribute now.
                    c.is_value = is_value;
                    // The copy has the nonce, and a style that a script set stays permitted.
                    c.policy = ElementPolicy { script: None, ..policy };
                    c.state.0 = (c.state.0 & !ElementState::CHECKED.0) | (state.0 & ElementState::CHECKED.0);
                }
                // A script that ran, or that must not run, does not run in its copy (HTML Standard, "already started").
                use crate::js::node::{set_slot, slot, SLOT_STARTED};
                if self.is_html(n, "script") && slot(self.vm(), n.value(), SLOT_STARTED) == Value::TRUE {
                    set_slot(self.vm_mut(), copy.value(), SLOT_STARTED, Value::TRUE);
                }
                copy
            }
            Source::Text(t) => self.create_text_in(doc, &t),
            Source::Comment(t) => self.create_comment_in(doc, &t),
            Source::Doctype(a, b, c) => self.create_doctype_in(doc, &a, &b, &c),
            Source::Pi(target, data) => self.create_pi_in(doc, &target, &data),
            Source::Fragment => self.create_fragment_in(doc),
        }
    }

    /// Sets the text of a text node or of a comment.
    fn set_text(&mut self, n: NodeId, text: &str) {
        self.edit_text(n, text, None);
    }

    /// The same, with the part of the text that changes. The ranges and the selection follow that change.
    fn edit_text(&mut self, n: NodeId, text: &str, edit: Option<TextEdit>) {
        if let NodeData::Text(t) | NodeData::Comment(t) | NodeData::Pi { data: t, .. } = &mut node_mut(self.vm_mut(), n).data {
            let old = std::mem::replace(t, text.to_string());
            self.vm_mut().note_host_bytes(text.len());
            note(self.vm_mut(), Change::Text(n));
            ranges_after_text(self.vm_mut(), n, &old, text, edit);
        }
    }

    /// Adds text to the end of a text node.
    fn append_text(&mut self, n: NodeId, text: &str) {
        if let NodeData::Text(t) = &mut node_mut(self.vm_mut(), n).data {
            t.push_str(text);
            self.vm_mut().note_host_bytes(text.len());
            note(self.vm_mut(), Change::Text(n));
        }
    }

    fn append_child(&mut self, parent: NodeId, child: NodeId) {
        self.insert_before(parent, child, None);
    }

    /// Puts `child` into `parent` before the node `before`, or at the end. The function removes `child` from its old parent first.
    /// A child that comes from another document gets the document of the parent (the "adopt" algorithm).
    fn insert_before(&mut self, parent: NodeId, child: NodeId, before: Option<NodeId>) {
        self.remove(child);
        let doc = self.document_of(parent);
        if node(self.vm(), child).document != Some(doc) {
            self.adopt(child, doc);
        }
        let vm = self.vm_mut();
        let prev = match before {
            Some(b) => node(vm, b).prev,
            None => node(vm, parent).last_child,
        };
        {
            let c = node_mut(vm, child);
            c.parent = Some(parent);
            c.prev = prev;
            c.next = before;
        }
        match prev {
            Some(p) => node_mut(vm, p).next = Some(child),
            None => node_mut(vm, parent).first_child = Some(child),
        }
        match before {
            Some(b) => node_mut(vm, b).prev = Some(child),
            None => node_mut(vm, parent).last_child = Some(child),
        }
        note(vm, Change::Insert { parent, child });
        // A node that has the focus in it can come back before the focus fixup (`Page::forget_removed_nodes`).
        if vm.state(child).contains(ElementState::FOCUS_WITHIN) {
            focus_within(vm, Some(parent), true);
        }
        state_mut(vm).structure_version += 1;
        let (in_doc, connected) = (node(vm, parent).in_doc, node(vm, parent).connected);
        set_tree_flags(vm, child, in_doc, connected);
        names_after_move(vm, child);
        if state(vm).has_shadow {
            slots_after_insert(vm, parent, child);
        }
        // Only the node that came is examined, not its descendants: the parser inserts each element alone.
        details_joins_group(vm, child);
        radios_after_move(vm, child);
        options::after_insert(vm, parent, child);
        if node(vm, child).is_media_child() {
            crate::media::child_came(vm, parent, child);
        }
        base_changed(vm);
    }

    /// Gives a node and its descendants the owner document `doc`. The content of a `template` element goes to
    /// the document that owns the template content of `doc`. The function does not remove the node from its parent.
    fn adopt(&mut self, n: NodeId, doc: NodeId) {
        if self.kind(n) == NodeKind::Document {
            return;
        }
        let old = self.document_of(n);
        let mut all = vec![n];
        all.extend(self.composed_descendants(n));
        for d in all {
            node_mut(self.vm_mut(), d).document = Some(doc);
            if crate::media::is_media(self.vm(), d) {
                crate::media::moved(self.vm_mut(), d, true);
            }
            if let Some(contents) = self.template_contents(d) {
                let owner = self.template_owner(doc);
                if self.document_of(contents) != owner {
                    self.adopt(contents, owner);
                }
            }
        }
        if old != doc {
            ranges::after_adopt(self.vm_mut(), old);
        }
    }

    /// Removes the node from its parent. The node keeps its children.
    fn remove(&mut self, n: NodeId) {
        let vm = self.vm_mut();
        let (parent, prev, next) = {
            let node = node(vm, n);
            (node.parent, node.prev, node.next)
        };
        let Some(parent) = parent else { return };
        let groups = if state(vm).has_checked && vm.is_element(n) && in_doc(vm, n) { crate::forms::groups_without(vm, n) } else { Vec::new() };
        // Before the tables of the document change.
        let forms = if vm.is_connected(parent) { form_names(vm, n) } else { Vec::new() };
        match prev {
            Some(p) => node_mut(vm, p).next = next,
            None => node_mut(vm, parent).first_child = next,
        }
        match next {
            Some(x) => node_mut(vm, x).prev = prev,
            None => node_mut(vm, parent).last_child = prev,
        }
        let node = node_mut(vm, n);
        node.parent = None;
        node.prev = None;
        node.next = None;
        let element = matches!(node.data, NodeData::Element(_));
        let document = node.document;
        // The focus went out of the ancestors.
        if vm.state(n).contains(ElementState::FOCUS_WITHIN) {
            focus_within(vm, Some(parent), false);
        }
        let top = set_tree_flags(vm, n, false, false);
        if let Some(document) = document {
            selection_after_remove(vm, document, n, parent, prev);
            ranges::after_remove(vm, n, parent, prev);
            crate::toplayer::after_remove(vm, document, top);
        }
        let mut next = next;
        while let Some(x) = next.filter(|x| !vm.is_element(*x)) {
            next = vm.next_sibling(x);
        }
        if vm.is_connected(parent) {
            forget_changes(vm, parent, n, next);
        }
        note(vm, Change::Remove { parent, next, element, forms: forms.into() });
        state_mut(vm).structure_version += 1;
        names_after_move(vm, n);
        if state(vm).has_shadow {
            slots_after_remove(vm, parent, n);
        }
        radios_after_move(vm, n);
        options::after_remove(vm, parent, n);
        if self::node(vm, n).is_media_child() {
            crate::media::child_went(vm, parent);
        }
        base_changed(vm);
        // The validity and `:indeterminate` of the buttons that stay read the button that went.
        for r in groups {
            note(vm, Change::Value(r));
        }
    }

    /// Sets the attribute without a namespace whose local name is `name`.
    fn set_attr(&mut self, n: NodeId, name: &str, value: &str) {
        self.set_attr_ns(n, QualName::new(None, html5ever::ns!(), LocalName::from(name)), value);
    }

    /// Sets the attribute with the namespace and the local name of `name`. An attribute that exists gets the
    /// value and the prefix of `name`, and it keeps its place in the list. Else the element gets a new attribute
    /// at the end of the list.
    fn set_attr_ns(&mut self, n: NodeId, name: QualName, value: &str) {
        if let NodeData::Element(e) = &mut node_mut(self.vm_mut(), n).data {
            // Only an attribute without a namespace has a meaning for HTML. The name "" matches no rule below.
            let (ns, local) = (name.ns.clone(), name.local.clone());
            let key: &str = if ns.is_empty() { &local } else { "" };
            let old_id = if key == "id" { e.id.take() } else { None };
            let old = match e.attrs.iter_mut().find(|a| a.name.ns == name.ns && a.name.local == name.local) {
                Some(a) => {
                    a.name.prefix = name.prefix;
                    Some(std::mem::replace(&mut a.value, value.to_string()))
                }
                None => {
                    e.attrs.push(Attr { name, value: value.to_string() });
                    None
                }
            };
            e.refresh();
            e.references.retain(|r| &*r.0 != key);
            e.policy.attr_changed(key, Some(value));
            e.force_async &= key != "async";
            let meta = matches!(key, "http-equiv" | "content") && &*e.name.local == "meta";
            let checked = key == "checked" && e.refresh_checked();
            let details = matches!(key, "open" | "name") && &*e.name.local == "details" && e.name.ns == html5ever::ns!(html);
            let was = old.is_some();
            let named = key == "name" && can_give_name(e);
            let table = table_of(key).map(|t| (t, old.clone()));
            let old_type = if key == "type" { old.clone() } else { None };
            self.vm_mut().note_host_bytes(value.len() + if old.is_none() { std::mem::size_of::<Attr>() + 16 } else { 0 });
            note(self.vm_mut(), Change::Attr { node: n, ns, name: local.clone(), old });
            if named {
                let s = state_mut(self.vm_mut());
                s.has_named = true;
                s.names_version += 1;
            }
            if key == "id" {
                id_changed(self.vm_mut(), n, old_id);
            }
            if let Some((t, old)) = table {
                indexed_changed(self.vm_mut(), n, t, old);
            }
            if matches!(key, "slot" | "name") && state(self.vm()).has_shadow {
                slots_after_attr(self.vm_mut(), n, key);
            }
            match key {
                "open" if details => details_after_open(self.vm_mut(), n, was),
                "name" if details => details_joins_group(self.vm_mut(), n),
                "width" | "height" => crate::canvas::size_attr_changed(self.vm_mut(), n),
                "type" => crate::forms::type_changed(self.vm_mut(), n, old_type.as_deref()),
                "checked" if checked => {
                    state_mut(self.vm_mut()).has_checked = true;
                    radio_changed(self.vm_mut(), n);
                }
                "name" | "form" => radio_changed(self.vm_mut(), n),
                "open" => crate::toplayer::dialog_changed(self.vm_mut(), n),
                "popover" => crate::toplayer::popover_attr_changed(self.vm_mut(), n),
                "inert" => state_mut(self.vm_mut()).has_inert = true,
                "selected" | "disabled" | "multiple" | "size" => options::after_attr(self.vm_mut(), n, key, was),
                "href" => base_href_changed(self.vm_mut(), n),
                "src" | "preload" | "autoplay" | "muted" | "default" | "kind" | "label" | "srclang" => crate::media::attr_changed(self.vm_mut(), n, key, true, was),
                _ if meta => meta_policy(self.vm_mut(), n),
                _ => {}
            }
        }
    }

    /// Keeps the elements that a script set for the attribute `name` (`js/refs.rs`).
    fn set_references(&mut self, n: NodeId, name: &str, list: Vec<NodeId>) {
        let bytes = std::mem::size_of_val(&list[..]);
        if let NodeData::Element(e) = &mut node_mut(self.vm_mut(), n).data {
            e.references.retain(|r| &*r.0 != name);
            e.references.push((LocalName::from(name), list));
            self.vm_mut().note_host_bytes(bytes);
        }
    }

    /// Removes the attribute without a namespace whose local name is `name`. Returns true if the element had the
    /// attribute.
    fn remove_attr(&mut self, n: NodeId, name: &str) -> bool {
        self.remove_attr_ns(n, "", name)
    }

    /// Removes the attribute with the namespace `ns` ("" for no namespace) and the local name `local`. Returns
    /// true if the element had the attribute.
    fn remove_attr_ns(&mut self, n: NodeId, ns: &str, local: &str) -> bool {
        if let NodeData::Element(e) = &mut node_mut(self.vm_mut(), n).data {
            let same = |a: &Attr| &*a.name.ns == ns && &*a.name.local == local;
            if let Some(at) = e.attrs.iter().position(same) {
                let old = e.attrs.remove(at);
                e.attrs.retain(|a| !same(a));
                let key = if ns.is_empty() { local } else { "" };
                let old_id = if key == "id" { e.id.take() } else { None };
                e.refresh();
                e.references.retain(|r| &*r.0 != key);
                e.policy.attr_changed(key, None);
                e.explicitly_enabled |= key == "disabled" && &*e.name.local == "link" && e.name.ns == html5ever::ns!(html);
                if key == "checked" {
                    e.refresh_checked();
                }
                let details = key == "open" && &*e.name.local == "details" && e.name.ns == html5ever::ns!(html);
                let named = key == "name" && can_give_name(e);
                let table = table_of(key).map(|t| (t, Some(old.value.clone())));
                let old_type = (key == "type").then(|| old.value.clone());
                crate::js::collections::attr_removed(self.vm_mut(), n, ns, local, &old.value);
                note(self.vm_mut(), Change::Attr { node: n, ns: old.name.ns, name: old.name.local, old: Some(old.value) });
                if named {
                    state_mut(self.vm_mut()).names_version += 1;
                }
                if key == "id" {
                    id_changed(self.vm_mut(), n, old_id);
                }
                if let Some((t, old)) = table {
                    indexed_changed(self.vm_mut(), n, t, old);
                }
                if matches!(key, "slot" | "name") && state(self.vm()).has_shadow {
                    slots_after_attr(self.vm_mut(), n, key);
                }
                if details {
                    details_after_open(self.vm_mut(), n, true);
                }
                if matches!(key, "width" | "height") {
                    crate::canvas::size_attr_changed(self.vm_mut(), n);
                }
                if key == "type" {
                    crate::forms::type_changed(self.vm_mut(), n, old_type.as_deref());
                }
                match key {
                    "name" | "form" => radio_changed(self.vm_mut(), n),
                    "open" => crate::toplayer::dialog_changed(self.vm_mut(), n),
                    "popover" => crate::toplayer::popover_attr_changed(self.vm_mut(), n),
                    "selected" | "disabled" | "multiple" | "size" => options::after_attr(self.vm_mut(), n, key, true),
                    "href" => base_href_changed(self.vm_mut(), n),
                    "preload" | "autoplay" | "muted" => crate::media::attr_changed(self.vm_mut(), n, key, false, true),
                    _ => {}
                }
                return true;
            }
        }
        false
    }

    /// Adds the attributes that the element does not have. The HTML parser uses this function.
    fn add_attrs_if_missing(&mut self, n: NodeId, attrs: Vec<Attr>) {
        if let NodeData::Element(e) = &mut node_mut(self.vm_mut(), n).data {
            let old_id = e.id.take();
            let old = [Table::Name, Table::Form].map(|t| e.indexed(t).map(str::to_string));
            for a in attrs {
                if !e.attrs.iter().any(|x| x.name == a.name) {
                    if a.name.ns.is_empty() {
                        e.policy.attr_changed(&a.name.local, Some(&a.value));
                    }
                    e.attrs.push(a);
                }
            }
            e.refresh();
            let named = gives_name(e);
            touch(self.vm_mut(), n);
            id_changed(self.vm_mut(), n, old_id);
            for (t, old) in [Table::Name, Table::Form].into_iter().zip(old) {
                indexed_changed(self.vm_mut(), n, t, old);
            }
            if named {
                let s = state_mut(self.vm_mut());
                s.has_named = true;
                s.names_version += 1;
            }
        }
    }

    fn set_state(&mut self, n: NodeId, state: ElementState, on: bool) {
        let mut focus = false;
        if let NodeData::Element(e) = &mut node_mut(self.vm_mut(), n).data {
            let old = e.state;
            if on {
                e.state.0 |= state.0;
            } else {
                e.state.0 &= !state.0;
            }
            if old != e.state {
                focus = (old.0 ^ e.state.0) & ElementState::FOCUS.0 != 0;
                note(self.vm_mut(), Change::State { node: n, old });
                state_mut(self.vm_mut()).state_changes += 1;
            }
        }
        if focus {
            focus_within(self.vm_mut(), Some(n), on);
        }
    }
}

impl DomTree for Vm {
    fn vm(&self) -> &Vm {
        self
    }
    fn vm_mut(&mut self) -> &mut Vm {
        self
    }
}
