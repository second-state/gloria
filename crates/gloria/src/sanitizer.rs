//! The HTML Sanitizer API (<https://wicg.github.io/sanitizer-api/>): the configuration and the walk that removes nodes
//! and attributes (docs/browser-design.md, section 12, "The sanitizer"; `js/sanitizer.rs` has the native functions).
//!
//! The walk runs on a tree that no script sees: the new fragment or the new document, before its nodes go into the
//! tree of the page. The safe methods (`setHTML`, `parseHTML`) call it with `safe`. Then no configuration keeps a
//! thing that runs code: `Config::action` and `Config::keeps` examine the fixed lists before the lists of the script.

use crate::dom::{DomTree, NodeId, NodeKind};
use gloria_js::{JsResult, Vm};
use std::collections::BTreeMap;
use std::sync::LazyLock;

pub(crate) const HTML: &str = "http://www.w3.org/1999/xhtml";
const SVG: &str = "http://www.w3.org/2000/svg";
const MATHML: &str = "http://www.w3.org/1998/Math/MathML";
const XLINK: &str = "http://www.w3.org/1999/xlink";

/// Names with a namespace, in the order that `Sanitizer.get()` gives. An empty namespace is the null namespace.
#[derive(Clone, PartialEq)]
pub(crate) struct Names<V>(BTreeMap<Box<str>, BTreeMap<Box<str>, V>>);

impl<V> Default for Names<V> {
    fn default() -> Self {
        Names(BTreeMap::new())
    }
}

impl<V> Names<V> {
    pub(crate) fn get(&self, ns: &str, name: &str) -> Option<&V> {
        self.0.get(ns)?.get(name)
    }

    pub(crate) fn has(&self, ns: &str, name: &str) -> bool {
        self.get(ns, name).is_some()
    }

    /// Returns true if the name is new.
    pub(crate) fn insert(&mut self, ns: &str, name: &str, value: V) -> bool {
        self.0.entry(ns.into()).or_default().insert(name.into(), value).is_none()
    }

    fn remove(&mut self, ns: &str, name: &str) -> bool {
        let Some(names) = self.0.get_mut(ns) else { return false };
        let found = names.remove(name).is_some();
        // Two equal sets have equal maps.
        if names.is_empty() {
            self.0.remove(ns);
        }
        found
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &str, &V)> {
        self.0.iter().flat_map(|(ns, names)| names.iter().map(move |(name, v)| (&**ns, &**name, v)))
    }

    fn values_mut(&mut self) -> impl Iterator<Item = &mut V> {
        self.0.values_mut().flat_map(|names| names.values_mut())
    }

    fn len(&self) -> usize {
        self.0.values().map(BTreeMap::len).sum()
    }
}

impl Names<()> {
    /// Keeps the names for which `keep` is true.
    fn filter(&mut self, keep: impl Fn(&str, &str) -> bool) {
        self.0.retain(|ns, names| {
            names.retain(|name, _| keep(ns, name));
            !names.is_empty()
        });
    }

    fn bytes(&self) -> usize {
        self.iter().map(|(_, name, _)| NAME_BYTES + name.len()).sum::<usize>() + self.0.keys().map(|ns| NAME_BYTES + ns.len()).sum::<usize>()
    }
}

/// About the size of one name in a map, without its text.
const NAME_BYTES: usize = 48;

/// The attributes that an element of the list `elements` has, and the ones that it does not have.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct Local {
    pub attributes: Option<Names<()>>,
    pub remove: Option<Names<()>>,
}

/// A configuration. `None`: the dictionary does not have the member.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct Config {
    pub attributes: Option<Names<()>>,
    pub comments: Option<bool>,
    pub data: Option<bool>,
    pub elements: Option<Names<Local>>,
    pub urls: Option<bool>,
    pub instructions: Option<Names<()>>,
    pub remove_attributes: Option<Names<()>>,
    pub remove_elements: Option<Names<()>>,
    pub remove_instructions: Option<Names<()>>,
    pub replace: Option<Names<()>>,
}

/// What the walk does with an element.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Action {
    Keep,
    Remove,
    /// The children take the place of the element.
    Replace,
}

const DEFAULT_MATHML: &str = "math merror mfrac mi mmultiscripts mn mo:fence,form,largeop,lspace,maxsize,minsize,movablelimits,rspace,separator,stretchy,symmetric \
mover:accent mpadded:depth,height,lspace,voffset,width mphantom mprescripts mroot mrow ms mspace:depth,height,width msqrt mstyle msub msubsup msup mtable \
mtd:columnspan,rowspan mtext mtr munder:accentunder munderover:accent,accentunder semantics";
const DEFAULT_HTML: &str = "a:href,hreflang,type abbr address article aside b bdi bdo blockquote:cite body br caption cite code col:span colgroup:span data:value dd \
del:cite,datetime dfn div dl dt em figcaption figure footer h1 h2 h3 h4 h5 h6 head header hgroup hr html i ins:cite,datetime kbd li:value main mark menu nav \
ol:reversed,start,type p pre q rp rt ruby s samp search section small span strong sub sup table tbody td:colspan,headers,rowspan tfoot \
th:abbr,colspan,headers,rowspan,scope thead time:datetime title tr u ul var wbr";
const DEFAULT_SVG: &str = "a:href,hreflang,type circle:cx,cy,pathLength,r defs desc ellipse:cx,cy,pathLength,rx,ry foreignObject:height,width,x,y g \
line:pathLength,x1,x2,y1,y2 marker:markerHeight,markerUnits,markerWidth,orient,preserveAspectRatio,refX,refY,viewBox metadata path:d,pathLength \
polygon:pathLength,points polyline:pathLength,points rect:height,pathLength,rx,ry,width,x,y svg:height,preserveAspectRatio,viewBox,width,x,y \
text:dx,dy,lengthAdjust,rotate,textLength,x,y textPath:lengthAdjust,method,path,side,spacing,startOffset,textLength title \
tspan:dx,dy,lengthAdjust,rotate,textLength,x,y";
const DEFAULT_ATTRIBUTES: &str = "alignment-baseline baseline-shift clip-path clip-rule color color-interpolation cursor dir direction display displaystyle \
dominant-baseline fill fill-opacity fill-rule font-family font-size font-size-adjust font-stretch font-style font-variant font-weight lang letter-spacing \
marker-end marker-mid marker-start mathbackground mathcolor mathsize opacity paint-order pointer-events scriptlevel shape-rendering stop-color stop-opacity \
stroke stroke-dasharray stroke-dashoffset stroke-linecap stroke-linejoin stroke-miterlimit stroke-opacity stroke-width text-anchor text-decoration \
text-overflow text-rendering title transform transform-origin unicode-bidi vector-effect visibility white-space word-spacing writing-mode";

/// The built-in safe default configuration (the lists of Chrome 159).
pub(crate) static DEFAULT: LazyLock<Config> = LazyLock::new(|| {
    let mut elements = Names::default();
    for (ns, list) in [(MATHML, DEFAULT_MATHML), (HTML, DEFAULT_HTML), (SVG, DEFAULT_SVG)] {
        for item in list.split(' ') {
            let (name, attributes) = item.split_once(':').unwrap_or((item, ""));
            elements.insert(ns, name, Local { attributes: Some(names(attributes.split(',').filter(|a| !a.is_empty()))), remove: None });
        }
    }
    Config {
        attributes: Some(names(DEFAULT_ATTRIBUTES.split(' '))),
        comments: Some(false),
        data: Some(false),
        elements: Some(elements),
        urls: Some(false),
        instructions: Some(Names::default()),
        ..Config::default()
    }
});

fn names<'a>(list: impl Iterator<Item = &'a str>) -> Names<()> {
    let mut out = Names::default();
    for name in list {
        out.insert("", name, ());
    }
    out
}

/// The elements that run code or load a document. The safe methods always remove them.
fn unsafe_element(ns: &str, name: &str) -> bool {
    match ns {
        HTML => matches!(name, "base" | "embed" | "frame" | "iframe" | "object" | "script"),
        SVG => matches!(name, "script" | "use"),
        _ => false,
    }
}

const UNSAFE_ELEMENTS: [(&str, &str); 8] = [(HTML, "base"), (HTML, "embed"), (HTML, "frame"), (HTML, "iframe"), (HTML, "object"), (HTML, "script"), (SVG, "script"), (SVG, "use")];

/// True for an attribute whose URL a navigation uses.
fn navigates(element: (&str, &str), ns: &str, name: &str) -> bool {
    let href = name == "href" && (ns.is_empty() || ns == XLINK);
    match element.0 {
        HTML => ns.is_empty() && matches!((element.1, name), ("a" | "area" | "base", "href") | ("button" | "input", "formaction") | ("form", "action") | ("iframe", "src")),
        SVG => element.1 == "a" && href,
        MATHML => href,
        _ => false,
    }
}

/// True if the attribute can run a `javascript:` URL: the URL of a navigation, or an animation of such a URL.
fn script_url(element: (&str, &str), ns: &str, name: &str, value: &str) -> bool {
    if element.0 == SVG && matches!(element.1, "animate" | "animateTransform" | "set") && ns.is_empty() && name == "attributeName" {
        return matches!(value, "href" | "xlink:href");
    }
    navigates(element, ns, name) && crate::net::url::Url::parse(value, None).is_ok_and(|u| u.scheme() == "javascript")
}

fn data_attribute(ns: &str, name: &str) -> bool {
    ns.is_empty() && name.starts_with("data-")
}

fn has<V>(list: &Option<Names<V>>, ns: &str, name: &str) -> bool {
    list.as_ref().is_some_and(|l| l.has(ns, name))
}

fn take<V>(list: &mut Option<Names<V>>, ns: &str, name: &str) -> bool {
    list.as_mut().is_some_and(|l| l.remove(ns, name))
}

fn len<V>(list: &Option<Names<V>>) -> usize {
    list.as_ref().map_or(0, Names::len)
}

impl Config {
    /// "Canonicalize the configuration" and the check "valid". `allow`: the configuration of a `Sanitizer` object and of an
    /// unsafe method permits comments, `data-*` attributes, processing instructions, and `javascript:` URLs, if the script
    /// does not say it. `None`: the configuration is not valid.
    pub(crate) fn complete(mut self, allow: bool) -> Option<Config> {
        if self.elements.is_none() && self.remove_elements.is_none() {
            self.remove_elements = Some(Names::default());
        }
        if self.attributes.is_none() && self.remove_attributes.is_none() {
            self.remove_attributes = Some(Names::default());
        }
        if self.instructions.is_none() && self.remove_instructions.is_none() {
            *(if allow { &mut self.remove_instructions } else { &mut self.instructions }) = Some(Names::default());
        }
        self.comments.get_or_insert(allow);
        self.urls.get_or_insert(allow);
        if self.attributes.is_some() {
            self.data.get_or_insert(allow);
        }
        if let Some(elements) = &mut self.elements {
            elements.values_mut().for_each(Local::complete);
        }
        self.valid().then_some(self)
    }

    fn valid(&self) -> bool {
        let pairs = (self.elements.is_some() && self.remove_elements.is_some())
            || (self.attributes.is_some() && self.remove_attributes.is_some())
            || (self.instructions.is_some() && self.remove_instructions.is_some());
        if pairs {
            return false;
        }
        if let Some(replace) = &self.replace {
            if replace.iter().any(|(ns, name, _)| must_stay(ns, name) || has(&self.elements, ns, name) || has(&self.remove_elements, ns, name)) {
                return false;
            }
        }
        let locals = || self.elements.iter().flat_map(Names::iter).map(|(_, _, local)| local);
        match &self.attributes {
            Some(attributes) => {
                let data = self.data == Some(true);
                !(data && attributes.iter().any(|(ns, name, _)| data_attribute(ns, name)))
                    && locals().all(|local| {
                        let given = local.attributes.as_ref().is_none_or(|l| l.iter().all(|(ns, name, _)| !attributes.has(ns, name) && !(data && data_attribute(ns, name))));
                        given && local.remove.as_ref().is_none_or(|l| l.iter().all(|(ns, name, _)| attributes.has(ns, name)))
                    })
            }
            None => {
                let removed = |l: &Names<()>| l.iter().any(|(ns, name, _)| has(&self.remove_attributes, ns, name));
                self.data.is_none()
                    && locals().all(|local| !(local.attributes.is_some() && local.remove.is_some()) && !local.attributes.as_ref().is_some_and(removed) && !local.remove.as_ref().is_some_and(removed))
            }
        }
    }

    /// The number of the names: the work of an operation that reads the full configuration.
    pub(crate) fn len(&self) -> usize {
        let locals: usize = self.elements.iter().flat_map(Names::iter).map(|(_, _, l)| 1 + len(&l.attributes) + len(&l.remove)).sum();
        [&self.attributes, &self.instructions, &self.remove_attributes, &self.remove_elements, &self.remove_instructions, &self.replace].into_iter().map(len).sum::<usize>() + locals
    }

    pub(crate) fn bytes(&self) -> usize {
        let size = |l: &Option<Names<()>>| l.as_ref().map_or(0, Names::bytes);
        let locals: usize = self.elements.iter().flat_map(Names::iter).map(|(_, name, l)| NAME_BYTES + size_of::<Local>() + name.len() + size(&l.attributes) + size(&l.remove)).sum();
        [&self.attributes, &self.instructions, &self.remove_attributes, &self.remove_elements, &self.remove_instructions, &self.replace].into_iter().map(size).sum::<usize>() + locals + size_of::<Config>()
    }

    // ---- The methods of `Sanitizer`. Each returns true if the configuration changed. ----

    pub(crate) fn allow_element(&mut self, ns: &str, name: &str, mut local: Local) -> bool {
        if self.elements.is_none() {
            if local.attributes.is_some() || len(&local.remove) > 0 {
                return false;
            }
            let replaced = take(&mut self.replace, ns, name);
            return take(&mut self.remove_elements, ns, name) || replaced;
        }
        match &self.attributes {
            Some(global) => {
                let data = self.data == Some(true);
                if let Some(l) = &mut local.attributes {
                    l.filter(|ns, name| !global.has(ns, name) && !(data && data_attribute(ns, name)));
                }
                if let Some(l) = &mut local.remove {
                    l.filter(|ns, name| global.has(ns, name));
                }
            }
            None => {
                let removed = &self.remove_attributes;
                if let Some(l) = &mut local.attributes {
                    let own = local.remove.take();
                    l.filter(|ns, name| !has(&own, ns, name) && !has(removed, ns, name));
                }
                if let Some(l) = &mut local.remove {
                    l.filter(|ns, name| !has(removed, ns, name));
                }
            }
        }
        local.complete();
        let replaced = take(&mut self.replace, ns, name);
        let Some(elements) = &mut self.elements else { return replaced };
        if elements.get(ns, name) == Some(&local) {
            return replaced;
        }
        elements.insert(ns, name, local);
        true
    }

    pub(crate) fn remove_element(&mut self, ns: &str, name: &str) -> bool {
        let replaced = take(&mut self.replace, ns, name);
        let changed = match &mut self.remove_elements {
            Some(list) => list.insert(ns, name, ()),
            None => take(&mut self.elements, ns, name),
        };
        changed || replaced
    }

    pub(crate) fn replace_element(&mut self, ns: &str, name: &str) -> bool {
        if must_stay(ns, name) || has(&self.replace, ns, name) {
            return false;
        }
        take(&mut self.elements, ns, name);
        take(&mut self.remove_elements, ns, name);
        self.replace.get_or_insert_default().insert(ns, name, ())
    }

    pub(crate) fn allow_attribute(&mut self, ns: &str, name: &str) -> bool {
        let Some(list) = &mut self.attributes else { return take(&mut self.remove_attributes, ns, name) };
        if (self.data == Some(true) && data_attribute(ns, name)) || !list.insert(ns, name, ()) {
            return false;
        }
        for local in self.elements.iter_mut().flat_map(Names::values_mut) {
            take(&mut local.attributes, ns, name);
        }
        true
    }

    pub(crate) fn remove_attribute(&mut self, ns: &str, name: &str) -> bool {
        let mut changed = match &mut self.remove_attributes {
            Some(list) => {
                if list.has(ns, name) {
                    return false;
                }
                list.insert(ns, name, ())
            }
            None => take(&mut self.attributes, ns, name),
        };
        for local in self.elements.iter_mut().flat_map(Names::values_mut) {
            changed |= take(&mut local.attributes, ns, name);
            take(&mut local.remove, ns, name);
        }
        changed
    }

    pub(crate) fn allow_instruction(&mut self, target: &str) -> bool {
        match &mut self.instructions {
            Some(list) => list.insert("", target, ()),
            None => take(&mut self.remove_instructions, "", target),
        }
    }

    pub(crate) fn remove_instruction(&mut self, target: &str) -> bool {
        match &mut self.remove_instructions {
            Some(list) => list.insert("", target, ()),
            None => take(&mut self.instructions, "", target),
        }
    }

    /// `removeUnsafe`. As in Chrome, the result says nothing about the change of `javascriptURLs`.
    pub(crate) fn remove_unsafe(&mut self) -> bool {
        let mut changed = false;
        for (ns, name) in UNSAFE_ELEMENTS {
            changed |= self.remove_element(ns, name);
        }
        for name in crate::js::trusted::HANDLERS {
            changed |= self.remove_attribute("", name);
        }
        self.urls = Some(false);
        changed
    }

    // ---- The decisions ----

    fn action(&self, ns: &str, name: &str, safe: bool) -> Action {
        if safe && unsafe_element(ns, name) {
            return Action::Remove;
        }
        if has(&self.replace, ns, name) {
            return Action::Replace;
        }
        let removed = match &self.elements {
            Some(list) => !list.has(ns, name),
            None => has(&self.remove_elements, ns, name),
        };
        if removed { Action::Remove } else { Action::Keep }
    }

    /// True if the attribute `ns`, `name` of an element stays. `local` is the entry of the element in `elements`.
    fn keeps(&self, local: Option<&Local>, ns: &str, name: &str, safe: bool) -> bool {
        if safe && ns.is_empty() && crate::js::trusted::is_handler(name) {
            return false;
        }
        if local.is_some_and(|l| has(&l.remove, ns, name)) {
            return false;
        }
        let given = local.and_then(|l| l.attributes.as_ref());
        match &self.attributes {
            Some(list) => list.has(ns, name) || given.is_some_and(|l| l.has(ns, name)) || (self.data == Some(true) && data_attribute(ns, name)),
            None => given.is_none_or(|l| l.has(ns, name)) && !has(&self.remove_attributes, ns, name),
        }
    }

    fn local(&self, ns: &str, name: &str) -> Option<&Local> {
        self.elements.as_ref()?.get(ns, name)
    }

    /// True if a `template` element with `shadowrootmode` makes a shadow root. The sanitizer works on the elements that
    /// the parser makes: without the element or without the attribute, there is no declarative shadow root.
    pub(crate) fn shadow_roots(&self, safe: bool) -> bool {
        self.action(HTML, "template", safe) == Action::Keep && self.keeps(self.local(HTML, "template"), "", "shadowrootmode", safe)
    }

    fn keeps_instruction(&self, target: &str) -> bool {
        match &self.instructions {
            Some(list) => list.has("", target),
            None => !has(&self.remove_instructions, "", target),
        }
    }
}

impl Local {
    fn complete(&mut self) {
        if self.attributes.is_none() {
            self.remove.get_or_insert_default();
        }
    }
}

/// The root elements. Their children cannot take their place.
fn must_stay(ns: &str, name: &str) -> bool {
    matches!((ns, name), (HTML, "html") | (SVG, "svg") | (MATHML, "math"))
}

/// Removes from the tree below `root` what the configuration does not permit. The nodes must not be in a tree that a
/// script or the page sees: the walk gives no mutation record and no reaction of a custom element. It has no recursion,
/// and it moves each node at most one time: a replaced element gives its children to its parent before the walk reads them.
pub(crate) fn sanitize(vm: &mut Vm, root: NodeId, config: &Config, safe: bool) -> JsResult<()> {
    let urls = !safe && config.urls == Some(true);
    let mut roots = vec![root];
    while let Some(root) = roots.pop() {
        let mut next = vm.first_child(root);
        while let Some(n) = next {
            let mut work: u64 = 1;
            let action = match vm.kind(n) {
                NodeKind::Element => {
                    let Some(name) = vm.element(n).map(|e| e.name.clone()) else { break };
                    config.action(&name.ns, &name.local, safe)
                }
                // Chrome filters in the parser, so a text that comes after a text becomes a part of it.
                NodeKind::Text => match vm.prev_sibling(n).filter(|p| vm.kind(*p) == NodeKind::Text) {
                    Some(before) => {
                        let text = vm.text(n).unwrap_or("").to_string();
                        vm.append_text(before, &text);
                        Action::Remove
                    }
                    None => Action::Keep,
                },
                NodeKind::Comment if config.comments != Some(true) => Action::Remove,
                NodeKind::ProcessingInstruction if !vm.pi_target(n).is_some_and(|t| config.keeps_instruction(t)) => Action::Remove,
                _ => Action::Keep,
            };
            match action {
                Action::Keep => {
                    work += clean_attributes(vm, n, config, safe, urls);
                    roots.extend(vm.template_contents(n));
                    roots.extend(vm.shadow_root(n));
                    next = vm.next_in_tree(root, n, false);
                }
                Action::Remove => {
                    next = vm.next_in_tree(root, n, true);
                    vm.remove(n);
                }
                Action::Replace => {
                    next = vm.first_child(n).or_else(|| vm.next_in_tree(root, n, true));
                    if let Some(parent) = vm.parent(n) {
                        while let Some(child) = vm.first_child(n) {
                            vm.insert_before(parent, child, Some(n));
                        }
                    }
                    vm.remove(n);
                }
            }
            vm.tick(work)?;
        }
    }
    Ok(())
}

/// Removes the attributes of an element. Returns the number of the attributes that the function read.
fn clean_attributes(vm: &mut Vm, n: NodeId, config: &Config, safe: bool, urls: bool) -> u64 {
    let Some(e) = vm.element(n) else { return 0 };
    let element = (&*e.name.ns, &*e.name.local);
    let local = config.local(element.0, element.1);
    let removed: Vec<html5ever::QualName> = e
        .attrs
        .iter()
        .filter(|a| !config.keeps(local, &a.name.ns, &a.name.local, safe) || (!urls && script_url(element, &a.name.ns, &a.name.local, &a.value)))
        .map(|a| a.name.clone())
        .collect();
    let count = e.attrs.len();
    for name in &removed {
        vm.remove_attr_ns(n, &name.ns, &name.local);
    }
    // Each removal looks for its attribute in the list.
    (count + count / 16 * removed.len()) as u64
}
