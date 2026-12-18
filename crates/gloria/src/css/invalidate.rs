//! Style invalidation: from the changes of the document to the elements that need new styles.
//!
//! `Features` says what the selectors of a rule set read. `invalidate` reads the changes that the DOM tree recorded
//! (`crate::dom::Change`) and gives the roots for `RuleSet::restyle`. The analysis is conservative: when it does not
//! know the effect of a change, the result asks for new styles for the full document.

use super::select::{Impl, PseudoClass};
use crate::dom::{Change, Dom, DomTree, ElementState, NodeId};
use selectors::parser::{Combinator, Component, Selector};
use std::collections::{HashMap, HashSet};

/// The elements whose selector matching a change of one element can change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Reach {
    /// No element: no selector reads the thing that changed.
    #[default]
    None,
    /// Only the element that changed: each selector reads the thing in the compound selector of its subject.
    Element,
    /// The element, its descendants, and (if a selector has a sibling combinator) its later siblings and their
    /// descendants: a selector reads the thing at the left of a combinator.
    Subtree,
}

/// What the selectors of a rule set read.
#[derive(Default, Clone)]
pub(crate) struct Features {
    /// A selector has a part that the analysis does not know, for example `:has()`.
    unknown: bool,
    /// A selector has the combinator `+` or `~`.
    sibling: bool,
    /// A selector has `:focus-within`: the focus of an element changes the matching of its ancestors.
    focus_within: bool,
    /// The names of classes, ids, and attributes, without upper case letters.
    classes: HashMap<String, Reach>,
    ids: HashMap<String, Reach>,
    attrs: HashMap<String, Reach>,
    /// One entry for each bit of `ElementState`.
    states: [Reach; ElementState::COUNT],
    /// The pseudo-classes that read the position of an element in its parent (`:first-child`, `:nth-of-type()`).
    structural: Reach,
    empty: Reach,
    /// The pseudo-classes that read the value of a form control (`:placeholder-shown`, `:checked` of an `option`).
    value: Reach,
    /// The pseudo-classes that read the custom states or the form association of an element (`:state()`,
    /// `:disabled`).
    custom: Reach,
    /// The pseudo-classes that read the validity of a form control (`:valid`, `:invalid`, `:in-range`,
    /// `:out-of-range`).
    validity: Reach,
    /// The lists of parent rules that `scan` read (`PseudoClass::Nested`), with the largest reach: many rules share one.
    nested: HashMap<*const selectors::SelectorList<Impl>, Reach>,
    /// A selector has `:dir()`: a text or a value can change the directionality of an element with `dir=auto`.
    dir: bool,
}

fn key(name: &str) -> String {
    name.to_ascii_lowercase()
}

fn raise(slot: &mut Reach, reach: Reach) {
    *slot = (*slot).max(reach);
}

impl Features {
    /// Adds the things that a selector of a rule reads.
    pub(crate) fn add(&mut self, selector: &Selector<Impl>) {
        self.scan(selector, Reach::Element);
    }

    /// Adds the things that a selector of the prelude of an `@scope` rule reads. It decides for the element that it
    /// matches and for the descendants of the element if the rules of the scope apply.
    pub(crate) fn add_scope(&mut self, selector: &Selector<Impl>) {
        self.scan(selector, Reach::Subtree);
    }

    /// Adds the things that the selectors of another rule set read.
    pub(crate) fn merge(&mut self, other: &Features) {
        self.unknown |= other.unknown;
        self.sibling |= other.sibling;
        self.focus_within |= other.focus_within;
        self.dir |= other.dir;
        for (to, from) in [(&mut self.classes, &other.classes), (&mut self.ids, &other.ids), (&mut self.attrs, &other.attrs)] {
            for (name, reach) in from {
                raise(to.entry(name.clone()).or_default(), *reach);
            }
        }
        for (to, from) in self.states.iter_mut().zip(other.states) {
            raise(to, from);
        }
        raise(&mut self.structural, other.structural);
        raise(&mut self.empty, other.empty);
        raise(&mut self.value, other.value);
        raise(&mut self.custom, other.custom);
        raise(&mut self.validity, other.validity);
    }

    /// `reach` is the reach of the rightmost compound selector: `Element` if it matches the subject of the rule.
    fn scan(&mut self, selector: &Selector<Impl>, mut reach: Reach) {
        let mut iter = selector.iter();
        loop {
            let mut bar = false;
            for component in &mut iter {
                bar |= matches!(component, Component::PseudoElement(super::select::PseudoElement::Bar(_)));
                // The states after a part of a scroll bar are not the states of an element (`crate::bars`).
                if !bar {
                    self.component(component, reach);
                }
            }
            match iter.next_sequence() {
                None => break,
                // The compound selector at the left of a pseudo-element matches the same element.
                Some(Combinator::PseudoElement) => {}
                Some(combinator) => {
                    match combinator {
                        // The element at the left of `::slotted()` is the slot, and the element at the left of
                        // `::part()` is a shadow host. The subject is below them in the flat tree.
                        Combinator::Child | Combinator::Descendant | Combinator::SlotAssignment | Combinator::Part => {}
                        Combinator::NextSibling | Combinator::LaterSibling => self.sibling = true,
                        Combinator::PseudoElement => {}
                    }
                    reach = Reach::Subtree;
                }
            }
        }
    }

    fn attr(&mut self, name: &str, reach: Reach) {
        raise(self.attrs.entry(key(name)).or_default(), reach);
    }

    fn state(&mut self, state: ElementState, reach: Reach) {
        raise(&mut self.states[state.0.trailing_zeros() as usize], reach);
    }

    fn component(&mut self, component: &Component<Impl>, reach: Reach) {
        match component {
            Component::ID(id) => raise(self.ids.entry(key(&id.0)).or_default(), reach),
            Component::Class(class) => raise(self.classes.entry(key(&class.0)).or_default(), reach),
            Component::AttributeInNoNamespaceExists { local_name, .. } => self.attr(&local_name.0, reach),
            Component::AttributeInNoNamespace { local_name, .. } => self.attr(&local_name.0, reach),
            Component::AttributeOther(a) => self.attr(&a.local_name.0, reach),
            Component::Negation(list) | Component::Is(list) | Component::Where(list) => {
                for s in list.slice() {
                    self.scan(s, reach);
                }
            }
            // `:host(S)` and `::slotted(S)`: the compound selector `S` matches the element that the outer
            // compound selector matches.
            Component::Host(None) => {}
            Component::Host(Some(s)) | Component::Slotted(s) => self.scan(s, reach),
            Component::Part(_) => {
                self.attr("part", reach);
                // A host gives the names of the parts of its shadow tree to the tree outside.
                self.attr("exportparts", Reach::Subtree);
            }
            Component::Nth(_) => raise(&mut self.structural, reach),
            Component::Empty => raise(&mut self.empty, reach),
            // An ancestor of the host changes: the host and its shadow tree are below that ancestor.
            Component::NonTSPseudoClass(PseudoClass::HostContext(list)) => {
                for s in list.0.slice() {
                    self.scan(s, Reach::Subtree);
                }
            }
            Component::NonTSPseudoClass(PseudoClass::Nested(list)) => {
                let seen = self.nested.entry(std::rc::Rc::as_ptr(&list.0)).or_default();
                if *seen < reach {
                    *seen = reach;
                    if crate::guard::stack_low() {
                        self.unknown = true;
                        return;
                    }
                    for s in list.0.slice() {
                        self.scan(s, reach);
                    }
                }
            }
            Component::NonTSPseudoClass(pc) => self.pseudo_class(pc, reach),
            // These parts do not change while the document is the same document.
            Component::LocalName(_)
            | Component::ExplicitUniversalType
            | Component::ExplicitAnyNamespace
            | Component::ExplicitNoNamespace
            | Component::DefaultNamespace(_)
            | Component::Namespace(..)
            | Component::Root
            | Component::Scope
            | Component::ImplicitScope
            | Component::ParentSelector
            | Component::Invalid(_)
            | Component::PseudoElement(_)
            | Component::Combinator(_) => {}
            // `:has()` and `:nth-child(... of S)`.
            _ => self.unknown = true,
        }
    }

    /// The things that `El::match_non_ts_pseudo_class` reads for a pseudo-class.
    fn pseudo_class(&mut self, pc: &PseudoClass, reach: Reach) {
        use PseudoClass as P;
        match pc {
            P::Hover => self.state(ElementState::HOVER, reach),
            P::Active => self.state(ElementState::ACTIVE, reach),
            P::Focus => self.state(ElementState::FOCUS, reach),
            P::FocusVisible => self.state(ElementState::FOCUS_VISIBLE, reach),
            P::FocusWithin => self.focus_within = true,
            P::Target => self.state(ElementState::TARGET, reach),
            P::Defined => self.state(ElementState::CUSTOM_DEFINED, reach),
            P::InternalModalLayer => self.state(ElementState::MODAL, reach),
            P::InternalPopoverLayer => self.state(ElementState::POPOVER_OPEN, reach),
            P::Modal => {
                self.state(ElementState::MODAL, reach);
                self.state(ElementState::LEAVING, reach);
            }
            P::Fullscreen => self.state(ElementState::FULLSCREEN, reach),
            P::PopoverOpen => {
                self.state(ElementState::POPOVER_OPEN, reach);
                self.state(ElementState::LEAVING, reach);
            }
            P::Open => {
                self.state(ElementState::PICKER_OPEN, reach);
                self.attr("open", reach);
            }
            P::Lang(_) => self.attr("lang", Reach::Subtree),
            P::Checked => {
                self.state(ElementState::CHECKED, reach);
                self.attr("checked", reach);
                self.attr("selected", reach);
                raise(&mut self.value, reach);
            }
            P::Default => {
                self.attr("checked", reach);
                self.attr("selected", reach);
            }
            // A `fieldset` or an `optgroup` with `disabled` disables its descendants. A custom element that
            // becomes form-associated can become disabled.
            P::Disabled | P::Enabled => {
                self.attr("disabled", Reach::Subtree);
                raise(&mut self.custom, reach);
            }
            P::State(_) => raise(&mut self.custom, reach),
            // The directionality comes from the `dir` attribute of the element or of an ancestor, or from the text
            // of an element with `dir=auto` (`auto_roots`).
            P::Dir(_) => {
                self.attr("dir", Reach::Subtree);
                self.attr("type", reach);
                self.dir = true;
            }
            P::ReadOnly | P::ReadWrite => {
                self.attr("readonly", reach);
                self.attr("disabled", Reach::Subtree);
            }
            P::Link | P::AnyLink => self.attr("href", reach),
            P::Required | P::Optional => self.attr("required", reach),
            P::PlaceholderShown => {
                self.attr("placeholder", reach);
                self.attr("value", reach);
                raise(&mut self.value, reach);
            }
            // `Invalidation::validity` finds the elements for a change of a control.
            P::Valid | P::Invalid | P::InRange | P::OutOfRange => raise(&mut self.validity, reach),
            P::UserValid | P::UserInvalid => {
                self.state(ElementState::USER_VALIDITY, reach);
                raise(&mut self.validity, reach);
            }
            P::Indeterminate => {
                self.state(ElementState::INDETERMINATE, reach);
                self.attr("value", reach);
                // A radio button reads the buttons of its group.
                raise(&mut self.validity, reach);
            }
            // These pseudo-classes match no element. `scan` reads the selectors of `:host-context()`.
            P::Visited | P::Never(_) | P::Bar(_) | P::Autofill | P::HostContext(_) | P::Nested(_) => {}
        }
    }

    fn of(map: &HashMap<String, Reach>, name: &str) -> Reach {
        map.get(&key(name)).copied().unwrap_or_default()
    }
}

/// The attributes that give presentational hints (`presentational_hints` in the cascade), with their reach.
fn hint_reach(name: &str) -> Reach {
    match name {
        // The `cellpadding` of a table sets the padding of its cells.
        "cellpadding" => Reach::Subtree,
        "width" | "height" | "bgcolor" | "text" | "color" | "face" | "size" | "align" | "valign" | "nowrap" | "border" | "contenteditable" | "cellspacing"
        | "hspace" | "vspace" | "clear" | "frameborder" | "transform" => Reach::Element,
        // The presentation attributes of an SVG element.
        _ if crate::svg::style::PRESENTATION.contains(&name) => Reach::Element,
        _ => Reach::None,
    }
}

/// The result of `invalidate`.
#[derive(Default)]
pub(crate) struct Invalidation {
    /// All elements need new styles.
    pub full: bool,
    /// The elements that need new styles. With `true`, all descendants of the element need new styles too.
    /// With `false`, a descendant needs a new style only if the style of its parent changed.
    pub roots: Vec<(NodeId, bool)>,
    /// The box tree can be different: layout must run.
    pub layout: bool,
    /// The display list can be different.
    pub paint: bool,
}

impl Invalidation {
    /// Adds the roots for a change of one element with a reach.
    fn element(&mut self, dom: &Dom, features: &Features, node: NodeId, reach: Reach) {
        match reach {
            Reach::None => {}
            Reach::Element => self.roots.push((node, false)),
            Reach::Subtree => {
                self.roots.push((node, true));
                if features.sibling {
                    let mut next = dom.next_sibling(node);
                    while let Some(n) = next {
                        if dom.is_element(n) {
                            self.roots.push((n, true));
                        }
                        next = dom.next_sibling(n);
                    }
                }
            }
        }
    }

    /// Adds the roots for a change of the validity of a control: the control, the buttons of its radio button
    /// group, the `fieldset` elements around it, and its form.
    fn validity(&mut self, dom: &Dom, features: &Features, node: NodeId) {
        let reach = features.validity;
        if reach == Reach::None {
            return;
        }
        // The selectedness of an option is a part of the value of its `select`.
        let mut node = node;
        if dom.is_html(node, "option") {
            let mut cur = dom.parent_element(node);
            while let Some(p) = cur.filter(|p| !dom.is_html(*p, "select")) {
                cur = dom.parent_element(p);
            }
            let Some(select) = cur else { return };
            node = select;
        }
        if crate::forms::is_radio(dom, node) {
            for r in crate::forms::radio_group(dom, node) {
                self.element(dom, features, r, reach);
            }
        }
        self.element(dom, features, node, reach);
        if let Some(form) = crate::forms::form_owner(dom, node) {
            self.element(dom, features, form, reach);
        }
        self.groups(dom, features, dom.parent_element(node));
    }

    /// Adds the roots for the `fieldset` and `form` elements from `from` up: a control below them came, went,
    /// or changed its validity.
    fn groups(&mut self, dom: &Dom, features: &Features, from: Option<NodeId>) {
        let mut cur = from;
        while let Some(p) = cur {
            if dom.is_html(p, "fieldset") || dom.is_html(p, "form") {
                self.element(dom, features, p, features.validity);
            }
            cur = dom.parent_element(p);
        }
    }

    /// Adds the element whose auto directionality a change of the text or of the value at `n` can change.
    fn auto_dir(&mut self, dom: &Dom, features: &Features, n: NodeId) {
        if features.dir {
            if let Some(e) = crate::direction::auto_ancestor(dom, n) {
                self.roots.push((e, true));
            }
        }
    }

    /// Adds the roots for a change of the children of `parent`. `element` is true if the child that came or went
    /// is an element.
    fn children(&mut self, dom: &Dom, features: &Features, parent: NodeId, element: bool) {
        self.layout = true;
        if let Some(host) = dom.shadow_host(parent) {
            // A child of a shadow root: the elements of the shadow tree need new styles.
            self.roots.push((host, true));
            return;
        }
        if !dom.is_element(parent) {
            // A child of the document: the root element can be a different element.
            self.full = true;
            return;
        }
        // The parent: `:empty`, and the value of a `textarea` is its text.
        self.element(dom, features, parent, features.empty.max(features.value));
        if !element {
            // The text of an `option` is its value, and the text of a `textarea` is its default value.
            if dom.is_html(parent, "option") || dom.is_html(parent, "textarea") {
                self.validity(dom, features, parent);
            }
            return;
        }
        if features.validity != Reach::None {
            // A control that came or went changes the validity of the groups around it. A control with a `form`
            // attribute can have a form at another place of the document.
            if crate::dom::has_form_refs(dom, dom.document_of(parent)) {
                self.full = true;
                return;
            }
            if dom.is_html(parent, "select") || dom.is_html(parent, "optgroup") || dom.is_html(parent, "datalist") {
                self.full = true;
                return;
            }
            self.groups(dom, features, Some(parent));
        }
        if features.focus_within {
            // An element with the focus can have new ancestors.
            self.full = true;
            return;
        }
        // The other children: sibling combinators and `:nth-child()`. The first `legend` of a `fieldset` that is
        // disabled is not disabled.
        // The `source` elements of a `picture` can give the size of its `img` (`srcset::dimension_source`).
        let subtree = features.sibling || dom.is_html(parent, "fieldset") || dom.is_html(parent, "picture");
        // `sibling-index()` and `sibling-count()` read the place of the element.
        let place = if super::math::has_sibling_functions() { Reach::Element } else { Reach::None };
        let reach = if subtree { Reach::Subtree } else { features.structural.max(place) };
        if reach != Reach::None {
            for c in dom.children(parent).filter(|c| dom.is_element(*c)) {
                self.roots.push((c, reach == Reach::Subtree));
            }
        }
    }
}

/// True if a change can change the things that the page reads from the document outside of style and layout:
/// the title, the base URL, the style sheets, and the URLs of the images (`Core::collect`).
pub(crate) fn changes_resources(change: &Change) -> bool {
    match change {
        Change::Insert { .. } | Change::Remove { .. } | Change::Text(_) => true,
        // `disabled` on a `link` element takes its sheet away. `content` is the value of `<meta name=color-scheme>`
        // and of `<meta name=viewport>`.
        Change::Attr { name, .. } => matches!(&**name, "href" | "rel" | "media" | "src" | "type" | "srcset" | "sizes" | "disabled" | "poster" | "content" | "loading"),
        Change::State { .. } | Change::Value(_) | Change::Restyle(_) | Change::Flat(_) | Change::Custom(_) => false,
        Change::Sheets(_) => true,
    }
}

/// Finds the elements that need new styles after the changes, and the stages that must run for the things that
/// layout and paint read from the tree without a style.
pub(crate) fn invalidate(dom: &Dom, features: &Features, changes: &[Change]) -> Invalidation {
    // With a selector that the analysis does not know, all elements need new styles. The changes still say if
    // layout must run: a full pass of the cascade can keep the fragment tree (`Core::keep_layout`).
    let mut out = Invalidation { full: features.unknown, ..Default::default() };
    // The first change of an attribute or of a state has the value at the time of the last styles.
    let mut attrs_seen = HashSet::new();
    let mut states_seen = HashSet::new();
    for change in changes {
        match change {
            Change::Attr { node, ns, name, old } => {
                let new = dom.element(*node).and_then(|e| e.attr_ns(ns, name));
                if !attrs_seen.insert((*node, ns, name)) || old.as_deref() == new || !dom.is_connected(*node) {
                    continue;
                }
                let (old, new) = (old.as_deref().unwrap_or(""), new.unwrap_or(""));
                let mut reach = Features::of(&features.attrs, name);
                // Only an attribute without a namespace is a class, an id, or a style. The name "" is not one.
                match if ns.is_empty() { &**name } else { "" } {
                    "class" => {
                        let (a, b): (Vec<&str>, Vec<&str>) = (old.split_ascii_whitespace().collect(), new.split_ascii_whitespace().collect());
                        for class in a.iter().filter(|c| !b.contains(c)).chain(b.iter().filter(|c| !a.contains(c))) {
                            reach = reach.max(Features::of(&features.classes, class));
                        }
                    }
                    "id" => {
                        reach = reach.max(Features::of(&features.ids, old)).max(Features::of(&features.ids, new));
                        // The id of a form: a control can name it with its `form` attribute.
                        if features.validity != Reach::None && crate::dom::has_form_refs(dom, dom.document_of(*node)) {
                            out.full = true;
                        }
                    }
                    // The declarations of the element changed.
                    "style" => reach = reach.max(Reach::Element),
                    // Layout and paint read other attributes from the tree (`value`, `src`, `rows`, `colspan`).
                    other => {
                        match other {
                            _ if features.validity == Reach::None => {}
                            // The constraints of one control.
                            "required" | "pattern" | "min" | "max" | "step" | "minlength" | "maxlength" | "multiple" | "value" | "checked" | "selected" => {
                                out.validity(dom, features, *node)
                            }
                            // These attributes change which elements are candidates for constraint validation,
                            // or which elements are in a group.
                            "type" | "name" | "form" | "disabled" | "readonly" | "novalidate" | "size" => out.full = true,
                            _ => {}
                        }
                        out.layout = true;
                        reach = reach.max(hint_reach(other));
                        // The style of an element with effects has the values of these attributes (`fill_geometry`).
                        let geometry = matches!(other, "cx" | "cy" | "x" | "y" | "r" | "rx" | "ry" | "d") && dom.style(*node).is_some_and(|s| s.rarer.svg.has_geometry() || s.has_effects());
                        if geometry && dom.element(*node).is_some_and(|e| e.name.ns == html5ever::ns!(svg)) {
                            reach = reach.max(Reach::Element);
                        }
                        // A `source` element can give the size of the `img` of its `picture`.
                        if dom.is_html(*node, "source") {
                            if let Some(picture) = dom.parent(*node).filter(|p| dom.is_html(*p, "picture")) {
                                out.roots.push((picture, true));
                            }
                        }
                    }
                }
                // `attr()` reads the attribute.
                if super::functions::reads_attribute(name) {
                    reach = reach.max(Reach::Element);
                }
                out.element(dom, features, *node, reach);
            }
            Change::State { node, old } => {
                if !states_seen.insert(*node) || !dom.is_connected(*node) {
                    continue;
                }
                let bits = old.0 ^ dom.state(*node).0;
                if bits == 0 {
                    // The element can have left the top layer and come back to it: then it has another place.
                    out.layout |= old.intersects(ElementState::TOP_LAYER);
                    continue;
                }
                // The box of a check box has the checkedness. The paint of a control reads the focus.
                out.layout |= bits & ElementState::CHECKED.0 != 0;
                if bits & ElementState::TOP_LAYER.0 != 0 {
                    // The element came into the top layer or went out of it: its box has a different place, and
                    // the cascade changes its `position` and its `::backdrop`.
                    out.layout = true;
                    out.roots.push((*node, false));
                }
                if bits & ElementState::LEAVING.0 != 0 {
                    // The cascade changes the `overlay` of the element.
                    out.roots.push((*node, false));
                }
                out.paint |= bits & !(ElementState::HOVER.0 | ElementState::ACTIVE.0) != 0;
                // The look of a control shows these states too.
                out.paint |= ["input", "button", "select", "textarea", "progress", "meter"].iter().any(|name| dom.is_html(*node, name));
                if bits & ElementState::FOCUS.0 != 0 && features.focus_within {
                    out.full = true;
                }
                let reach = (0..ElementState::COUNT).filter(|i| bits & (1 << i) != 0).map(|i| features.states[i]).max().unwrap_or_default();
                out.element(dom, features, *node, reach);
                if bits & ElementState::CHECKED.0 != 0 {
                    out.validity(dom, features, *node);
                }
            }
            Change::Insert { parent, child } => {
                if !dom.is_connected(*parent) {
                    continue;
                }
                out.auto_dir(dom, features, *parent);
                let element = dom.is_element(*child);
                // A child that moved again has a later change.
                if element && dom.parent(*child) == Some(*parent) {
                    out.roots.push((*child, true));
                }
                out.children(dom, features, *parent, element);
            }
            Change::Remove { parent, element } => {
                if dom.is_connected(*parent) {
                    out.children(dom, features, *parent, *element);
                    out.auto_dir(dom, features, *parent);
                }
            }
            Change::Text(node) => {
                if let Some(parent) = dom.parent(*node).filter(|p| dom.is_connected(*p)) {
                    out.children(dom, features, parent, false);
                    out.auto_dir(dom, features, parent);
                }
            }
            Change::Value(node) => {
                if dom.is_connected(*node) {
                    // The page lays out the content of a text control alone if its size does not change
                    // (`Core::relayout_controls`), and it paints the text.
                    out.paint = true;
                    out.element(dom, features, *node, features.value);
                    out.validity(dom, features, *node);
                    out.auto_dir(dom, features, *node);
                }
            }
            Change::Restyle(node) => {
                if dom.is_connected(*node) {
                    out.roots.push((*node, true));
                }
            }
            Change::Custom(node) => {
                if dom.is_connected(*node) {
                    out.element(dom, features, *node, features.custom);
                    out.validity(dom, features, *node);
                }
            }
            Change::Flat(host) => {
                if dom.is_connected(*host) {
                    out.roots.push((*host, true));
                    out.layout = true;
                }
            }
            // The page finds the shadow trees with new rules (`Core::scope_rule_sets`), and new sheets of the
            // document make all styles unknown (`Core::collect`).
            Change::Sheets(_) => {}
        }
        if out.full && out.layout {
            break;
        }
    }
    out
}
