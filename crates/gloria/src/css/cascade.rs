//! The cascade: from the style sheets and the DOM tree to one `ComputedStyle` for each element.

use crate::layout::meter::BLOCK;
use crate::count::{self, Deep, Kept, Tally};
use super::container::{ContainerRule, Containers, Query};
use super::custom::{Customs, Effects};
use super::properties::{all_sets, parse_property_text, Decl, Declaration, PValue, Prop, Sv};
use super::invalidate::Features;
use super::registered::{self, Registration, Registry};
use super::select::{self, Impl, Matcher};
use super::sheet::{parse_declaration, parse_style_attribute, ColorScheme, Device, Keyframes, LayerPrefix, MediaList, Scope, Stylesheet};
use super::values::{take_font_read, CssColor, Ctx, FontParts, Len, LP, NORMAL_LINE_HEIGHT};
use super::functions::{Env, Facts};
use super::vars::{substitute_for_parser, CustomMap, VarText};
use crate::bars::{state, Piece};
use crate::animate::{longhands_of, Animator, CustomValue, Important, KeyframeSource, Part, Who};
use crate::dom::{Dom, DomTree, ElementState, NodeId, NodeKind, Pseudo, QuirksMode};
use crate::geom::Color;
use crate::highlight::{Highlighted, Known};
use crate::host::TextHost;
use crate::style::*;
use selectors::parser::{AncestorHashes, Combinator, Component, Selector, SelectorList};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    UserAgent,
    Author,
}

/// One selector of an active rule, with the data of the rule.
struct Rule {
    selector: Selector<Impl>,
    /// The hashes of the ancestors that the selector needs.
    hashes: AncestorHashes,
    /// The style slot of the pseudo-element of the selector.
    pseudo: Option<Pseudo>,
    /// The name of `::highlight(name)`.
    highlight: Option<select::Ident>,
    /// The part of a scroll bar.
    piece: Option<Piece>,
    specificity: u32,
    /// The number of the rule in cascade order. All selectors of one rule have the same number.
    order: u32,
    /// The place of the cascade layer of the rule in the layer order of its origin (`LayerTree::ranks`).
    layer: u32,
    origin: Origin,
    declarations: Kept<Vec<Declaration>>,
    /// The rule is in an `@starting-style` rule.
    starting: bool,
    /// The `@scope` rule around the rule, and the owner of the sheet (`Sheets`).
    scope: Option<(Kept<Scope>, Option<NodeId>)>,
    /// The `@container` rule around the rule.
    container: Option<Kept<ContainerRule>>,
}

/// Style sheets in cascade order. The node is the scoping root of the `@scope` rules without a start in the sheet
/// (`Stylesheet::implicit_scope`).
pub(crate) type Sheets = Vec<(Origin, Rc<Stylesheet>, Option<NodeId>)>;

/// The style sheets of a page, in cascade order.
pub struct Stylist {
    pub sheets: Vec<(Origin, Rc<Stylesheet>)>,
    pub device: Device,
}

/// The cascade levels, from low to high.
const UA: u8 = 0;
const HINT: u8 = 1;
const AUTHOR: u8 = 2;
const AUTHOR_IMPORTANT: u8 = 4;
const UA_IMPORTANT: u8 = 6;

/// The place of a declaration in the cascade: the level, the rank of the tree of its rule, 1 for a declaration of
/// the `style` attribute, the cascade layer, the specificity, the scoping proximity, and the order of the rule. The
/// declaration with the largest key wins. The proximity is larger for a nearer scoping root, and it is 0 for a rule
/// without a scope.
///
/// The rank orders the trees of the rules that can match one element (CSS Scoping, section 3.3). The tree of the
/// element has the rank 0. A tree outside of it (a rule with `::part()`) has a larger rank, and a tree inside of
/// it (`::slotted()`, then `:host`) has a smaller rank. For a declaration with `!important` the key has the
/// rank times -1: there the inner tree wins.
///
/// The layer is the place of the layer of the rule in the layer order of its origin and its tree
/// (`LayerTree::ranks`): the unlayered rules have the largest number. For a declaration with `!important` the
/// key has the bitwise complement of the number: there the first layer wins, and the unlayered rules lose.
type Key = (u8, i32, u8, u32, u32, u32, u32);

/// The part of a key that names a cascade layer of one origin and one tree: the level, the rank, the flag of the
/// `style` attribute, and the layer.
type LayerKey = (u8, i32, u8, u32);

fn layer_key(key: &Key) -> LayerKey {
    (key.0, key.1, key.2, key.3)
}

/// The declarations below the first layer key remain when a declaration with this key rolls back the cascade,
/// except the declarations with the second layer key (CSS Cascade 5, sections 7.3.4 and 7.3.5). `revert` rolls
/// back to the origin before its origin: for the author origin, also before the presentational hints.
/// `revert-layer` rolls back to the layers before the normal declarations of its layer; in an important
/// declaration, this also removes the declarations between the normal and the important declarations of the
/// layer. The important declarations of the `style` attribute are the exception: they remove only the
/// declarations of the attribute.
fn rollback_bound(key: &Key, layer: bool) -> (LayerKey, Option<LayerKey>) {
    let (level, rank, attr, layer_rank, ..) = *key;
    let normal = |level| (level, -rank, attr, !layer_rank);
    match (layer, level) {
        (false, UA | UA_IMPORTANT) => ((UA, i32::MIN, 0, 0), None),
        (false, _) => ((HINT, i32::MIN, 0, 0), None),
        (true, AUTHOR_IMPORTANT) if attr == 1 => (layer_key(key), Some(normal(AUTHOR))),
        (true, AUTHOR_IMPORTANT) => (normal(AUTHOR), None),
        (true, UA_IMPORTANT) => (normal(UA), None),
        (true, _) => (layer_key(key), None),
    }
}

/// A value that a style sheet has, or a value that the cascade made. The lists of the cascade have one of these
/// for each declaration that applies to an element: a place in a list is small, and most values are references.
#[derive(Clone)]
enum Found<'a, T> {
    Sheet(&'a T),
    Made(Box<T>),
}

impl<T> std::ops::Deref for Found<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        match self {
            Found::Sheet(value) => value,
            Found::Made(value) => value,
        }
    }
}

/// The declarations that apply to an element, with their keys.
type Matched<'a> = Vec<(Key, Found<'a, Declaration>)>;

/// The properties of the font that are in a cycle with a registered custom property: their declarations with `var()`
/// are not valid.
#[derive(Clone, Copy, Default)]
struct Cycle {
    size: bool,
    line: bool,
}

/// A longhand that a declaration sets (`Cx::apply_declarations`).
struct Longhand<'a> {
    prop: Prop,
    /// The name of the declaration is flow-relative.
    logical: bool,
    /// The index of the declaration.
    from: u32,
    value: Found<'a, PValue>,
}

/// The last declaration of `all` in one layer, for `roll_back_longhands`. A list of them is in cascade order.
struct LowerAll {
    from: u32,
    layer: LayerKey,
    value: PValue,
    /// The index of the next item, from this one down, that is not a `revert-layer` of the author origin, or else 0.
    solid: usize,
}

/// A declaration of the shorthand `all` (`Cx::apply_all`).
struct AllAt {
    /// The number of the longhands before it.
    at: usize,
    /// The index of the declaration.
    from: u32,
    value: PValue,
}

/// A declaration of the cascade, with its key. A declaration of a keyframe has no key.
trait Cascaded {
    fn declaration(&self) -> &Declaration;
    fn key(&self) -> Option<&Key>;
}

impl Cascaded for Declaration {
    fn declaration(&self) -> &Declaration {
        self
    }
    fn key(&self) -> Option<&Key> {
        None
    }
}

impl Cascaded for (Key, Found<'_, Declaration>) {
    fn declaration(&self) -> &Declaration {
        &self.1
    }
    fn key(&self) -> Option<&Key> {
        Some(&self.0)
    }
}

/// Finds the value that a `revert` or a `revert-layer` at `from` rolls back to. `keys` gives the key of each
/// item, and `revert` tells if an item is `revert` (`Some(false)`) or `revert-layer` (`Some(true)`). The function
/// takes the last item before `from` that has the same property (`same`) and whose layer key is below the
/// bound; if that item rolls back too, it continues from there. `None`: no declaration remains, and the property
/// takes its inherited or initial value. Each step goes back, so the work is linear in the number of items.
fn roll_back(from: usize, key: impl Fn(usize) -> Option<Key>, revert: impl Fn(usize) -> Option<bool>, same: impl Fn(usize) -> bool) -> Option<usize> {
    let mut at = from;
    while let Some(layer) = revert(at) {
        let (bound, skip) = rollback_bound(&key(at)?, layer);
        at = (0..at).rev().find(|&i| same(i) && key(i).is_some_and(|k| layer_key(&k) < bound && Some(layer_key(&k)) != skip))?;
    }
    Some(at)
}

/// The cascade layers of one origin in one tree, in the order of their first declaration (CSS Cascade 5,
/// section 6.4.3). Node 0 is the root: the rules without a layer.
struct LayerTree {
    children: Vec<Vec<u32>>,
    /// The node of each segment below a node.
    index: HashMap<(u32, Rc<str>), u32>,
}

impl LayerTree {
    fn new() -> LayerTree {
        LayerTree { children: vec![Vec::new()], index: HashMap::new() }
    }

    /// The node of a name below the node `from`. With `create`, the function adds the missing nodes.
    fn node(&mut self, from: u32, name: &[Rc<str>], create: bool) -> Option<u32> {
        let mut node = from;
        for segment in name {
            let key = (node, segment.clone());
            node = match self.index.get(&key) {
                Some(n) => *n,
                None if create => {
                    let next = self.children.len() as u32;
                    self.children[node as usize].push(next);
                    self.children.push(Vec::new());
                    self.index.insert(key, next);
                    next
                }
                None => return None,
            };
        }
        Some(node)
    }

    /// The node of the layer prefix of a sheet. `cache` has the node of each prefix that the function found.
    fn prefix_node(&mut self, prefix: Option<&Rc<LayerPrefix>>, create: bool, cache: &mut HashMap<*const LayerPrefix, u32>) -> Option<u32> {
        let mut chain = Vec::new();
        let mut at = prefix;
        let mut node = 0;
        while let Some(p) = at {
            if let Some(n) = cache.get(&Rc::as_ptr(p)) {
                node = *n;
                break;
            }
            chain.push(p);
            at = p.outer.as_ref();
        }
        for p in chain.into_iter().rev() {
            node = self.node(node, &p.segments, create)?;
            cache.insert(Rc::as_ptr(p), node);
        }
        Some(node)
    }

    /// The place of each node in the layer order: the sub-layers of a layer come before the layer, in the order of
    /// their declarations, and the root is last. The walk has its own stack: a long name makes a deep tree.
    fn ranks(&self) -> Vec<u32> {
        let mut ranks = vec![0; self.children.len()];
        let mut next = 0;
        let mut stack = vec![(0u32, 0usize)];
        while let Some((node, child)) = stack.pop() {
            match self.children[node as usize].get(child) {
                Some(&c) => {
                    stack.push((node, child + 1));
                    stack.push((c, 0));
                }
                None => {
                    ranks[node as usize] = next;
                    next += 1;
                }
            }
        }
        ranks
    }
}

/// The rank of the rules with `:host` of the shadow tree of the element.
const HOST_RANK: i32 = i32::MIN / 2;

/// The largest number of trees that the cascade examines in one direction from an element: the slots of slots,
/// and the hosts that export a part. A page with more levels gets no rules from the trees after this number.
const MAX_SCOPES: i32 = 64;

/// The rule sets of the shadow trees of a document.
#[derive(Default)]
pub(crate) struct Scopes {
    /// The rule set of the style sheets of each shadow tree that has one, by its shadow root.
    pub(crate) sets: HashMap<NodeId, Rc<RuleSet>>,
    /// What the selectors of the document and of all shadow trees read. `None` while no shadow tree has a sheet.
    pub(crate) features: Option<Kept<Features>>,
}

impl Scopes {
    /// The `@counter-style` rule for a name in a style of an element. The name is in the scope of a tree
    /// (CSS Scoping, section 3.5), with the order of the `@keyframes` rules: the rules of the tree of the element
    /// come first, then the rules of its shadow tree (for a name in a rule with `:host`), then the rules of the
    /// document (`doc`).
    pub(crate) fn counter_style(&self, doc: &RuleSet, dom: &Dom, node: NodeId, name: &str) -> Option<Kept<super::counter::CounterStyleRule>> {
        if !self.sets.is_empty() {
            for root in [dom.containing_shadow_root(node), dom.shadow_root(node)].into_iter().flatten() {
                if let Some(rule) = self.sets.get(&root).and_then(|set| set.counter_style(name)) {
                    return Some(rule);
                }
            }
        }
        doc.counter_style(name)
    }
}

/// How the cascade matches the selectors of a rule set against an element.
#[derive(Clone, Copy)]
enum How {
    /// The selectors are selectors of the document, and the matcher has the ancestors of the element.
    Document,
    /// The selectors are selectors of a shadow tree with this host, or of the document (no host). The node is the
    /// element of that tree: the element, the slot of a slotted element, or the host of a part.
    Tree(Option<NodeId>, NodeId),
    /// The element is the host of the shadow tree of the selectors.
    Host,
}

/// What the subject of a selector is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Subject {
    /// An element of the tree of the style sheet.
    Tree,
    /// The host of the shadow tree of the style sheet (`:host`).
    Host,
    /// A node in a slot of the shadow tree of the style sheet (`::slotted()`).
    Slotted,
    /// A part of a shadow tree below the tree of the style sheet (`::part()`).
    Part,
}

fn subject(selector: &Selector<Impl>) -> Subject {
    let mut iter = selector.iter();
    loop {
        let mut pseudo = false;
        for component in &mut iter {
            match component {
                Component::Host(_) => return Subject::Host,
                Component::Slotted(_) => return Subject::Slotted,
                Component::Part(_) => return Subject::Part,
                Component::PseudoElement(_) => pseudo = true,
                _ => {}
            }
        }
        // The compound selector of a pseudo-element is at the right of the compound selector of its element.
        if !pseudo || iter.next_sequence() != Some(Combinator::PseudoElement) {
            return Subject::Tree;
        }
    }
}

/// True if the host of the shadow tree of the style sheet can match the selector through a list: `:is(:host)`, and `&` in a
/// rule of `:host`. `subject` finds `:host` itself.
fn lists_host(selector: &Selector<Impl>) -> bool {
    let mut iter = selector.iter();
    loop {
        if iter.any(|c| matches!(c, Component::Is(list) | Component::Where(list) if list.slice().iter().any(|s| s.matches_featureless_host(false).may_match()))) {
            return true;
        }
        if iter.next_sequence() != Some(Combinator::PseudoElement) {
            return false;
        }
    }
}

/// True if a scoping root can match the compound selector of the subject.
fn names_scope(selector: &Selector<Impl>) -> bool {
    let mut iter = selector.iter();
    loop {
        if iter.any(|c| matches!(c, Component::Scope | Component::ImplicitScope | Component::ParentSelector | Component::Is(_) | Component::Where(_))) {
            return true;
        }
        if iter.next_sequence() != Some(Combinator::PseudoElement) {
            return false;
        }
    }
}

impl Stylist {
    pub fn new(device: Device) -> Stylist {
        Stylist {
            sheets: Vec::new(),
            device,
        }
    }

    pub fn add(&mut self, origin: Origin, sheet: Rc<Stylesheet>) {
        self.sheets.push((origin, sheet));
    }

    /// The rule set of the style sheets for the device.
    pub(crate) fn rule_set(&self) -> RuleSet {
        let sheets: Sheets = self.sheets.iter().map(|(origin, sheet)| (*origin, sheet.clone(), None)).collect();
        RuleSet::new(&sheets, self.device, &[])
    }

    /// Computes the style of each element of the document and puts it into the style slot.
    pub fn style_document(&self, dom: &mut Dom) {
        self.rule_set().style_document(dom, &Scopes::default(), None, None, &mut Containers::default());
    }
}

/// The name of a class, of an id, or of an element as the key of an index. The key has no upper case letters:
/// a document in quirks mode compares classes and ids without case, and an HTML element compares its name without case.
/// Thus the index can give a selector that does not match, and it does not lose a selector that matches.
fn index_key(name: &str) -> Cow<'_, str> {
    if name.bytes().any(|b| b.is_ascii_uppercase()) {
        Cow::Owned(name.to_ascii_lowercase())
    } else {
        Cow::Borrowed(name)
    }
}

/// What an element must have to match a selector: the key of the selector in the index of the rule set.
#[derive(Clone, Copy)]
enum IndexKey<'a> {
    Id(&'a str),
    Class(&'a str),
    Name(&'a str),
    Attr(&'a str),
}

/// The better key of the two: the key that a compound selector has until now, and the key that one more component
/// gives. The elements with an id are few, and the elements with a name are many.
fn better_key<'a>(key: Option<IndexKey<'a>>, component: &'a Component<Impl>) -> Option<IndexKey<'a>> {
    let new = match component {
        Component::ID(i) => IndexKey::Id(&i.0),
        Component::Class(c) => IndexKey::Class(&c.0),
        Component::LocalName(n) => IndexKey::Name(&n.lower_name.0),
        Component::AttributeInNoNamespaceExists { local_name_lower: a, .. } | Component::AttributeInNoNamespace { local_name: a, .. } => IndexKey::Attr(&a.0),
        Component::AttributeOther(a) => IndexKey::Attr(&a.local_name_lower.0),
        _ => return key,
    };
    let rank = |k: &IndexKey| match k {
        IndexKey::Id(_) => 0,
        IndexKey::Class(_) => 1,
        IndexKey::Name(_) => 2,
        IndexKey::Attr(_) => 3,
    };
    match key {
        Some(old) if rank(&old) <= rank(&new) => Some(old),
        _ => Some(new),
    }
}

/// The largest number of alternatives of lists that the index reads for one selector.
const MAX_KEYS: usize = 64;

/// The keys of a selector: the key of the compound selector that matches the element, or else the keys of each
/// alternative of its `:is()` (`&` of a nested rule is such a list). Returns false if an alternative has no key: the
/// selector can match each element. `room` is the number of alternatives that the function can still read.
fn index_keys<'a>(selector: &'a Selector<Impl>, out: &mut Vec<IndexKey<'a>>, room: &mut usize) -> bool {
    if *room == 0 || crate::guard::stack_low() {
        return false;
    }
    *room -= 1;
    let mut iter = selector.iter();
    let (mut key, mut lists) = (None, None);
    loop {
        for component in &mut iter {
            key = better_key(key, component);
            match component {
                Component::Is(list) | Component::Where(list) => lists = lists.or(Some(list)),
                Component::NonTSPseudoClass(super::select::PseudoClass::Nested(list)) => lists = lists.or(Some(&*list.0)),
                _ => {}
            }
        }
        // The compound selector of a pseudo-element is at the right of the compound selector of its element.
        if key.is_some() || lists.is_some() || iter.next_sequence() != Some(Combinator::PseudoElement) {
            break;
        }
    }
    // An alternative can be a complex selector: its rightmost compound selector matches the element.
    match (key, lists) {
        (Some(key), _) => {
            out.push(key);
            true
        }
        (None, Some(list)) => list.len() > 0 && list.slice().iter().all(|s| index_keys(s, out, room)),
        (None, None) => false,
    }
}

/// The selectors of the active rules of a set of style sheets, with an index.
///
/// The index has each selector in one list. The list comes from the compound selector that matches the element
/// itself (the rightmost one): the list of its id, or else of its first class, or else of its element name, or else
/// the list `other`. An element can match only the selectors in the lists of its id, of its classes, and of its
/// name, and the selectors in `other`. A compound selector without a name has the list of an attribute that it
/// needs, or a place in the list of each alternative of its `:is()`: without this, each element would match the
/// rules of the user agent for `[hidden]` and for the lists in lists.
pub(crate) struct RuleSet {
    rules: Vec<Rule>,
    ids: HashMap<String, Vec<u32>>,
    classes: HashMap<String, Vec<u32>>,
    names: HashMap<String, Vec<u32>>,
    attrs: HashMap<String, Vec<u32>>,
    other: Vec<u32>,
    /// The selectors whose subject is not in the tree of the style sheet. They are not in the index.
    host_rules: Vec<u32>,
    slotted_rules: Vec<u32>,
    part_rules: Vec<u32>,
    /// True for each pseudo-element that a selector has.
    has_pseudo: [bool; Pseudo::COUNT],
    /// True if a rule is in an `@starting-style` rule.
    has_starting: bool,
    /// True if a rule is in an `@container` rule, and true if one of these has `style()`.
    has_container: bool,
    has_style_query: bool,
    /// The `@keyframes` rules whose media queries match, with the place of their layer. The rule of the last
    /// layer wins, and in one layer the last rule wins.
    keyframes: HashMap<String, (u32, Kept<Keyframes>)>,
    /// The `@position-try` rules whose media queries match, with the place of their layer.
    position_tries: HashMap<Rc<str>, (u32, Kept<super::sheet::PositionTryRule>)>,
    /// The names of the `@font-feature-values` rules whose media queries match.
    feature_values: super::feature_values::FeatureValues,
    /// The `@counter-style` rules whose media queries match, by their names, with the place of their layer.
    /// The rule of the last layer wins, and in one layer the last rule wins.
    counter_styles: HashMap<Rc<str>, (u32, Kept<super::counter::CounterStyleRule>)>,
    /// The `@function` rules, with their layers.
    functions: super::functions::Functions,
    /// The number of the document for `random()`.
    pub(crate) seed: u64,
    /// The `@font-face` rules whose media queries match, in the order of the sheets.
    pub(crate) font_faces: Vec<Kept<super::font_face::FontFaceRule>>,
    /// The registrations of custom properties: the `@property` rules whose media queries match, and then the ones of
    /// the scripts. The last one for a name wins.
    registrations: Vec<Kept<Registration>>,
    /// The number of registrations of the scripts. A script cannot remove one.
    scripts: usize,
    registry: Registry,
    sheets: Sheets,
    device: Device,
    /// What the selectors read, for `invalidate`.
    pub(crate) features: Features,
    /// The bytes of the set without its sheets and without the values that count themselves (`crate::count`).
    count: Tally,
}

/// An element whose style changed in `RuleSet::restyle`.
pub(crate) struct Restyled {
    pub node: NodeId,
    /// The style slot before and after. `None` is an element without a style: a part of a tree without boxes.
    pub old: Option<Rc<ComputedStyle>>,
    pub new: Option<Rc<ComputedStyle>>,
    /// True if the style of a pseudo-element changed in a property that layout reads.
    pub pseudo: bool,
    /// The old and the new style of each `::before` and `::after` that changed only in properties of paint.
    pub pseudo_paint: Vec<(Rc<ComputedStyle>, Rc<ComputedStyle>)>,
}

/// The state of a pass that computes the styles of a part of the document.
struct Partial {
    /// The roots of `RuleSet::restyle`.
    roots: HashMap<NodeId, bool>,
    /// The elements that the pass computed.
    done: HashSet<NodeId>,
    changed: Vec<Restyled>,
}

/// The bytes of a layer in a `LayerTree`.
const LAYER_NODE: usize = 128;

/// The sheets of the set have their own count.
impl Deep for RuleSet {
    fn deep(&self) -> usize {
        let index: usize = [&self.ids, &self.classes, &self.names, &self.attrs].into_iter().map(Deep::deep).sum();
        let lists: usize = [&self.other, &self.host_rules, &self.slotted_rules, &self.part_rules].into_iter().map(Deep::deep).sum();
        let named = self.keyframes.deep() + self.position_tries.deep() + self.counter_styles.deep() + self.functions.deep() + self.feature_values.deep();
        let properties = self.registrations.deep() + self.registry.deep();
        self.rules.capacity() * std::mem::size_of::<Rule>() + BLOCK + index + lists + named + properties + self.font_faces.deep() + self.features.deep()
    }
}

impl RuleSet {
    /// `scripts` has the custom properties that the scripts of the document registered: they win over the rules.
    pub(crate) fn new(sheets: &Sheets, device: Device, scripts: &[Kept<Registration>]) -> RuleSet {
        let mut set = RuleSet {
            rules: Vec::new(),
            ids: HashMap::new(),
            classes: HashMap::new(),
            names: HashMap::new(),
            attrs: HashMap::new(),
            other: Vec::new(),
            host_rules: Vec::new(),
            slotted_rules: Vec::new(),
            part_rules: Vec::new(),
            has_pseudo: [false; Pseudo::COUNT],
            has_starting: false,
            has_container: false,
            has_style_query: false,
            keyframes: HashMap::new(),
            position_tries: HashMap::new(),
            counter_styles: HashMap::new(),
            feature_values: Default::default(),
            functions: HashMap::new(),
            seed: 0,
            font_faces: Vec::new(),
            registrations: Vec::new(),
            scripts: scripts.len(),
            registry: Registry::default(),
            sheets: sheets.clone(),
            device,
            features: Features::default(),
            count: Tally::default(),
        };
        // The layer order of each origin, from the layer declarations in the order of the text. A sheet that an
        // `@import` rule loaded comes before the importing sheet in `sheets`: it belongs to the next sheet that no
        // `@import` rule loaded, and its `import_path` gives its place in the text of that sheet. A declaration
        // in an `@media` rule that does not match declares nothing.
        let mut properties: Vec<(u32, Kept<Registration>)> = Vec::new();
        let mut feature_values: Vec<(u32, Kept<super::feature_values::FeatureValuesRule>)> = Vec::new();
        let mut trees = [LayerTree::new(), LayerTree::new()];
        let mut decls: Vec<(usize, u32)> = Vec::new();
        for (i, (_, sheet, _)) in sheets.iter().enumerate() {
            let matching = sheet.layer_decls.iter().enumerate().filter(|(_, d)| d.media.iter().all(|m| m.matches(&device)));
            decls.extend(matching.map(|(j, _)| (i, j as u32)));
        }
        if !decls.is_empty() {
            let mut top = vec![0; sheets.len()];
            let mut next = sheets.len();
            for i in (0..sheets.len()).rev() {
                if sheets[i].1.import_path.is_empty() {
                    next = i;
                }
                top[i] = next;
            }
            let place = |(i, j): (usize, u32)| (top[i], sheets[i].1.import_path.iter().copied().chain([2 * j + 1]));
            decls.sort_by(|a, b| {
                let ((ta, pa), (tb, pb)) = (place(*a), place(*b));
                ta.cmp(&tb).then_with(|| pa.cmp(pb))
            });
            let mut cache = [HashMap::new(), HashMap::new()];
            for (i, j) in decls {
                let (origin, sheet, _) = &sheets[i];
                let (tree, cache) = (&mut trees[*origin as usize], &mut cache[*origin as usize]);
                let name = &sheet.layer_names[sheet.layer_decls[j as usize].name as usize];
                let before = tree.children.len();
                if let Some(base) = tree.prefix_node(sheet.layer_prefix.as_ref(), true, cache) {
                    tree.node(base, name, true);
                }
                set.count.add((tree.children.len() - before) * LAYER_NODE);
                if count::full() {
                    break;
                }
            }
        }
        let ranks = trees.each_ref().map(LayerTree::ranks);
        let mut cache = [HashMap::new(), HashMap::new()];
        let mut seen = HashSet::new();
        let mut order = 0;
        // The set stops at the layout limit, and the page refuses the document (`Core::update_pass`).
        let mut grown = 0;
        for (origin, sheet, owner) in sheets {
            if count::full() {
                break;
            }
            let (tree, ranks, cache) = (&mut trees[*origin as usize], &ranks[*origin as usize], &mut cache[*origin as usize]);
            // A layer that has no declaration that matches has no rule that matches.
            let base = tree.prefix_node(sheet.layer_prefix.as_ref(), false, cache).unwrap_or(0);
            let layers: Vec<u32> = sheet.layer_names.iter().map(|n| tree.node(base, n, false).map_or(ranks[0], |node| ranks[node as usize])).collect();
            let unlayered = ranks[base as usize];
            let layer_of = |l: Option<u32>| l.map_or(unlayered, |l| layers[l as usize]);
            for rule in &sheet.rules {
                if count::full() {
                    break;
                }
                order += 1;
                if !rule.media.iter().all(|m| m.matches(&device)) {
                    continue;
                }
                let mut scope = rule.scope.as_ref();
                while let Some(s) = scope.filter(|s| seen.insert(s.address())) {
                    s.start.iter().chain(&s.end).flat_map(|list| list.slice()).for_each(|selector| set.features.add_scope(selector));
                    scope = s.outer.as_ref();
                }
                for (i, selector) in rule.selectors.slice().iter().enumerate() {
                    let pseudo = match selector.pseudo_element() {
                        None => None,
                        Some(p) => match super::select::pseudo_slot(p) {
                            Some(slot) => Some(slot),
                            // A pseudo-element without a style slot: the selector matches nothing.
                            None => continue,
                        },
                    };
                    if let Some(slot) = pseudo {
                        set.has_pseudo[slot as usize] = true;
                    }
                    let index = set.rules.len() as u32;
                    match subject(selector) {
                        Subject::Tree => {
                            // The host of a shadow tree can be the scoping root.
                            if (rule.scope.is_some() && names_scope(selector)) || lists_host(selector) {
                                set.host_rules.push(index);
                            }
                            set.add_to_index(selector, index)
                        }
                        Subject::Host => set.host_rules.push(index),
                        Subject::Slotted => set.slotted_rules.push(index),
                        Subject::Part => set.part_rules.push(index),
                    }
                    set.features.add(selector);
                    set.rules.push(Rule {
                        selector: selector.clone(),
                        hashes: super::select::ancestor_hashes(selector),
                        pseudo,
                        highlight: match selector.pseudo_element() {
                            Some(select::PseudoElement::Highlight(name)) => Some(name.clone()),
                            _ => None,
                        },
                        piece: match selector.pseudo_element() {
                            Some(select::PseudoElement::Bar(piece)) => Some(*piece),
                            _ => None,
                        },
                        specificity: rule.weights.as_ref().map_or_else(|| selector.specificity(), |w| w[i]),
                        order,
                        layer: layer_of(rule.layer),
                        origin: *origin,
                        declarations: rule.declarations.clone(),
                        starting: rule.starting,
                        scope: rule.scope.clone().map(|s| (s, *owner)),
                        container: rule.container.clone(),
                    });
                    let features = set.features.grown();
                    set.count.add(std::mem::size_of::<Rule>() + features - std::mem::replace(&mut grown, features));
                    if count::full() {
                        break;
                    }
                    set.has_starting |= rule.starting;
                    set.has_container |= rule.container.is_some();
                    let mut around = rule.container.as_deref();
                    while let Some(c) = around {
                        set.has_style_query |= c.queries.iter().any(Query::reads_style);
                        around = c.outer.as_deref();
                    }
                }
            }
            for k in &sheet.keyframes {
                if k.media.iter().all(|m| m.matches(&device)) {
                    let layer = layer_of(k.layer);
                    if set.keyframes.get(&k.name).is_none_or(|(l, _)| *l <= layer) {
                        set.keyframes.insert(k.name.clone(), (layer, k.clone()));
                    }
                }
            }
            for r in &sheet.position_tries {
                if r.media.iter().all(|m| m.matches(&device)) {
                    let layer = layer_of(r.layer);
                    if set.position_tries.get(&r.name).is_none_or(|(l, _)| *l <= layer) {
                        set.position_tries.insert(r.name.clone(), (layer, r.clone()));
                    }
                }
            }
            for c in &sheet.counter_styles {
                if c.media.iter().all(|m| m.matches(&device)) {
                    let layer = layer_of(c.layer);
                    if set.counter_styles.get(&c.name).is_none_or(|(l, _)| *l <= layer) {
                        set.counter_styles.insert(c.name.clone(), (layer, c.clone()));
                    }
                }
            }
            for f in sheet.functions.iter().filter(|f| f.media.iter().all(|m| m.matches(&device))) {
                let layer = layer_of(f.layer);
                if set.functions.get(&f.signature.name).is_none_or(|(l, _)| *l <= layer) {
                    set.functions.insert(f.signature.name.clone(), (layer, f.clone()));
                }
            }
            feature_values.extend(sheet.feature_values.iter().filter(|f| f.media.iter().all(|m| m.matches(&device))).map(|f| (layer_of(f.layer), f.clone())));
            set.font_faces.extend(sheet.font_faces.iter().filter(|f| f.media.iter().all(|m| m.matches(&device))).cloned());
            properties.extend(sheet.properties.iter().filter(|p| p.media.iter().all(|m| m.matches(&device))).map(|p| (layer_of(p.layer), p.registration.clone())));
        }
        // A stable sort: the rule of the last layer wins, and in one layer the last rule wins.
        properties.sort_by_key(|(layer, _)| *layer);
        feature_values.sort_by_key(|(layer, _)| *layer);
        for (_, rule) in &feature_values {
            set.feature_values.add(rule);
        }
        set.registrations = properties.into_iter().map(|(_, r)| r).chain(scripts.iter().cloned()).collect();
        set.register();
        set.rules.shrink_to_fit();
        let bytes = set.deep();
        set.count.resize(bytes);
        // The counter records that the last part of the set went above the limit.
        count::full();
        set
    }

    /// Calculates the registry from the registrations. An initial value can read the size of the viewport.
    fn register(&mut self) {
        if !self.registrations.is_empty() {
            let ctx = Ctx::new(16.0, 16.0, self.device.width, self.device.height);
            self.registry = Registry::new(self.registrations.iter().cloned(), &ctx);
        }
    }

    /// The `@counter-style` rule of the set for a name.
    pub(crate) fn counter_style(&self, name: &str) -> Option<Kept<super::counter::CounterStyleRule>> {
        self.counter_styles.get(name).map(|(_, rule)| rule.clone())
    }

    /// Puts the number of a selector into the index.
    fn add_to_index(&mut self, selector: &Selector<Impl>, index: u32) {
        let mut keys = Vec::new();
        let mut room = MAX_KEYS;
        let complete = index_keys(selector, &mut keys, &mut room);
        let mut added = std::mem::size_of::<u32>() * keys.len().max(1);
        let put = |key: IndexKey| {
            let (map, name) = match key {
                IndexKey::Id(i) => (&mut self.ids, i),
                IndexKey::Class(c) => (&mut self.classes, c),
                IndexKey::Name(n) => (&mut self.names, n),
                IndexKey::Attr(a) => (&mut self.attrs, a),
            };
            let name = index_key(name);
            match map.get_mut(&*name) {
                Some(list) if list.last() == Some(&index) => {}
                Some(list) => list.push(index),
                None => {
                    added += std::mem::size_of::<(String, Vec<u32>)>() + name.len() + 2 * BLOCK;
                    map.insert(name.into_owned(), vec![index]);
                }
            }
        };
        if complete {
            keys.into_iter().for_each(put);
        } else {
            self.other.push(index);
        }
        self.count.add(added);
    }

    /// Puts the numbers of the selectors that can match an element into `out`. The list has no order, and a number
    /// can be in it two times: the cascade sorts the declarations by their keys (`Cx::collect`), and a declaration
    /// that applies two times has the same effect.
    fn candidates(&self, dom: &Dom, node: NodeId, out: &mut Vec<u32>) {
        out.clear();
        let Some(e) = dom.element(node) else { return };
        if let Some(list) = e.id().and_then(|id| self.ids.get(&*index_key(id))) {
            out.extend_from_slice(list);
        }
        if !self.classes.is_empty() {
            for c in e.classes() {
                if let Some(list) = self.classes.get(&*index_key(c)) {
                    out.extend_from_slice(list);
                }
            }
        }
        if let Some(list) = self.names.get(&*index_key(&e.name.local)) {
            out.extend_from_slice(list);
        }
        if !self.attrs.is_empty() {
            for a in &e.attrs {
                if let Some(list) = self.attrs.get(&*index_key(&a.name.local)) {
                    out.extend_from_slice(list);
                }
            }
        }
        out.extend_from_slice(&self.other);
        // The same class many times gives its list many times.
        if e.classes().len() > 8 {
            out.sort_unstable();
            out.dedup();
        }
    }

    /// True if the rule set comes from these style sheets (the same objects) and this device.
    pub(crate) fn is_for(&self, sheets: &Sheets, device: Device, scripts: &[Kept<Registration>]) -> bool {
        self.device == device && self.scripts == scripts.len() && self.has_sheets(sheets)
    }

    /// True if the rule set comes from this style sheet (the same object) and thus keeps it.
    pub(crate) fn has_sheet(&self, sheet: &Rc<Stylesheet>) -> bool {
        self.sheets.iter().any(|s| Rc::ptr_eq(&s.1, sheet))
    }

    fn has_sheets(&self, sheets: &Sheets) -> bool {
        self.sheets.len() == sheets.len() && self.sheets.iter().zip(sheets).all(|(a, b)| a.0 == b.0 && Rc::ptr_eq(&a.1, &b.1) && a.2 == b.2)
    }

    /// Gives the rule set a new device, if the set comes from these style sheets and each media query has the same
    /// answer for the two devices: the rules and the index are the same then. Returns false if the caller must make
    /// a new rule set.
    pub(crate) fn set_device(&mut self, sheets: &Sheets, device: Device, scripts: &[Kept<Registration>]) -> bool {
        let old = self.device;
        let same = |media: &[Kept<MediaList>]| media.iter().all(|m| m.matches(&old) == m.matches(&device));
        let same_rules = |s: &Stylesheet| {
            s.rules.iter().all(|r| same(&r.media))
                && s.keyframes.iter().all(|k| same(&k.media))
                && s.position_tries.iter().all(|r| same(&r.media))
                && s.font_faces.iter().all(|f| same(&f.media))
                && s.counter_styles.iter().all(|c| same(&c.media))
                && s.feature_values.iter().all(|f| same(&f.media))
                && s.functions.iter().all(|f| f.same_media(&same))
                && s.properties.iter().all(|p| same(&p.media))
                && s.layer_decls.iter().all(|d| same(&d.media))
        };
        let keep = self.scripts == scripts.len() && self.has_sheets(sheets) && sheets.iter().all(|(_, s, _)| same_rules(s));
        if keep {
            self.device = device;
            self.register();
        }
        keep
    }

    #[allow(clippy::too_many_arguments)]
    fn context<'a>(&'a self, dom: &Dom, scopes: &'a Scopes, fonts: Fonts<'a>, animator: Option<&'a mut Animator>, containers: &'a mut Containers, partial: Option<Partial>) -> Cx<'a> {
        // Each style that the cascade makes counts for the document (`crate::count`).
        let count = crate::count::enter_document(dom);
        let mut has_pseudo = self.has_pseudo;
        let mut has_starting = self.has_starting;
        let mut levels = Levels { on: self.has_container || !containers.is_empty(), styles: self.has_style_query, stack: Vec::new() };
        for set in scopes.sets.values() {
            for (to, from) in has_pseudo.iter_mut().zip(set.has_pseudo) {
                *to |= from;
            }
            has_starting |= set.has_starting;
            levels.on |= set.has_container;
            levels.styles |= set.has_style_query;
        }
        let quirks = dom.quirks_mode() == QuirksMode::Quirks;
        let body = if quirks { dom.root_element().and_then(|r| dom.children(r).find(|c| dom.is_html(*c, "body"))).and_then(|b| dom.style(b).cloned()) } else { None };
        let mut initial = ComputedStyle::initial();
        if !self.registry.is_empty() {
            initial.custom = self.registry.initial.clone();
        }
        Cx {
            _count: count,
            containers,
            fonts,
            root: None,
            levels,
            has_starting,
            starting: false,
            highlight: None,
            piece: Piece::Bar,
            animator,
            scopes: &scopes.sets,
            shadow: dom.has_shadow_trees(),
            tree: None,
            has_pseudo,
            scope: None,
            rules: self,
            matcher: Matcher::new(),
            ctx: Ctx { dppx: self.device.device_pixel_ratio, ..Ctx::new(16.0, 16.0, self.device.width, self.device.height) },
            initial,
            quirks,
            body,
            candidates: Candidates::default(),
            scratch: Vec::new(),
            matched: Vec::new(),
            partial,
            scope_roots: ScopeRoots::default(),
            reads_parent: Cell::new(false),
            declared: Cell::new(0),
            facts: None,
            siblings: HashMap::new(),
        }
    }

    /// Computes the style of each element, as `Stylist::style_document` does. For an element with a transition or
    /// an animation, `animator` gets the style of the cascade and gives the style with the effects: that style goes
    /// into the style slot, and the children inherit from it.
    pub(crate) fn style_document(&self, dom: &mut Dom, scopes: &Scopes, fonts: Fonts, mut animator: Option<&mut Animator>, containers: &mut Containers) {
        containers.begin_full();
        if let Some(a) = animator.as_deref_mut() {
            a.begin_pass();
        }
        let mut cx = self.context(dom, scopes, fonts, animator, containers, None);
        let Some(root) = dom.root_element() else {
            return;
        };
        let initial = Rc::new(cx.initial.clone());
        cx.style_element(dom, root, &initial, None, true);
        if let Some(a) = cx.animator {
            a.end_pass();
        }
    }

    /// The styles of an element and its descendants without a style, because an element around them has
    /// `display: none`. A drawing of SVG can show such an element (`svg::inline`). The styles do not go into the
    /// style slots, and they have no transitions, no animations, and no containers. At most `room` elements.
    pub(crate) fn hidden_styles(&self, dom: &Dom, scopes: &Scopes, target: NodeId, out: &mut HashMap<NodeId, Rc<ComputedStyle>>, room: usize) {
        // The elements around the target without a style, from the outer one.
        let mut todo: Vec<NodeId> = std::iter::successors(Some(target), |n| dom.flat_parent_element(*n)).take_while(|n| dom.style(*n).is_none() && !out.contains_key(n)).collect();
        let Some(root) = dom.root_element() else { return };
        todo.reverse();
        todo.extend(dom.descendants(target).into_iter().filter(|n| *n != target && dom.is_element(*n)));
        let mut containers = Containers::default();
        let mut cx = self.context(dom, scopes, None, None, &mut containers, None);
        cx.set_root(dom.style(root));
        (cx.ctx.cqw, cx.ctx.cqh) = (cx.ctx.vw, cx.ctx.vh);
        for node in todo.into_iter().take(room) {
            if crate::layout::meter::over() {
                break;
            }
            if out.contains_key(&node) {
                continue;
            }
            cx.matcher.set_ancestors(dom, node);
            cx.set_levels_with(dom, node, Some(out));
            cx.hidden_style(dom, node, out, None);
        }
    }

    /// The style of one element without a style slot, for a script: an element around it has `display: none`. `known`
    /// has the styles of such elements, and this function adds the ones that it makes. An element that is not in the
    /// flat tree of the document has no style. The second value is the number of elements of the walk.
    /// The function computes the style of the target also if it has a slot: an element with `display: none` has no
    /// effects in its slot, and `animator` gives the effects of the animations of scripts (`Animator::sample`).
    pub(crate) fn hidden_style(&self, dom: &Dom, scopes: &Scopes, fonts: Fonts, animator: Option<&Animator>, target: NodeId, known: &mut HashMap<NodeId, Rc<ComputedStyle>>) -> (Option<Rc<ComputedStyle>>, usize) {
        let around = std::iter::successors(Some(target), |n| dom.flat_parent_element(*n));
        // An element with `display: none` and an animation of a script needs its effects too: its descendants inherit them.
        let animated = |n: NodeId| animator.is_some_and(|a| dom.style(n).is_some_and(|s| s.display == Display::None) && a.has_script_effects(Who::element(n)));
        let todo: Vec<NodeId> = around.take_while(|n| (*n == target || dom.style(*n).is_none() || animated(*n)) && !known.contains_key(n)).collect();
        if let Some(root) = dom.root_element() {
            let mut containers = Containers::default();
            let mut cx = self.context(dom, scopes, fonts, None, &mut containers, None);
            cx.set_root(dom.style(root));
            (cx.ctx.cqw, cx.ctx.cqh) = (cx.ctx.vw, cx.ctx.vh);
            if let Some(top) = todo.last() {
                cx.matcher.set_ancestors(dom, *top);
                cx.set_levels(dom, *top);
            }
            for node in todo.iter().rev() {
                if !cx.hidden_style(dom, *node, known, animator) {
                    break;
                }
                // The element is a container for the queries of its descendants.
                if cx.levels.on {
                    let style = known[node].clone();
                    cx.push_level(*node, &style);
                }
                cx.matcher.enter(dom, *node);
            }
        }
        (known.get(&target).cloned(), todo.len() + 1)
    }

    /// The style of a pseudo-element without a style slot, for a script: the pseudo-element has no box, or no rule
    /// matches it. The styles of the document are current.
    /// `parent` is the style of the element.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn pseudo_style(&self, dom: &Dom, scopes: &Scopes, fonts: Fonts, containers: &mut Containers, node: NodeId, parent: Rc<ComputedStyle>, pseudo: Option<Pseudo>) -> ComputedStyle {
        let mut cx = self.context(dom, scopes, fonts, None, containers, None);
        cx.set_root(dom.root_element().and_then(|r| dom.style(r)));
        cx.matcher.set_ancestors(dom, node);
        cx.set_levels(dom, node);
        if cx.levels.on {
            cx.push_level(node, &parent);
        }
        let mut decls = if pseudo.is_some() { cx.collect(dom, node, pseudo) } else { Vec::new() };
        let mut around = &parent;
        if pseudo == Some(Pseudo::FirstLine) {
            decls.retain(|(_, d)| first_line_takes(&d.decl));
            // A block inherits the style of the first line of the block around it.
            if decls.is_empty() && is_block_container(parent.display) {
                around = dom.pseudo_style(node, Pseudo::FirstLine).unwrap_or(around);
            }
        }
        let mut style = cx.compute(&decls, around, false);
        match pseudo {
            // Only an element of the top layer has a backdrop that is `fixed`.
            Some(Pseudo::Backdrop) => {
                style.position = Position::Absolute;
                (style.top, style.right, style.bottom, style.left) = (Size::Auto, Size::Auto, Size::Auto, Size::Auto);
                style.display = Display::Block;
            }
            Some(Pseudo::Marker) if style.display == Display::Inline => style.display = Display::InlineBlock,
            Some(Pseudo::Before | Pseudo::After) if style.content == Content::Normal => style.content = Content::None,
            _ => {}
        }
        if style.display != Display::None && !matches!(pseudo, Some(Pseudo::Selection | Pseudo::FirstLetter | Pseudo::FirstLine)) {
            fix_display(&mut style, false, Some(parent.display));
        }
        style
    }

    /// Calls `f` with a function that gives the style of a part of the scroll bars of an element in a state, or `None` if
    /// no rule matches (`crate::bars`). The styles of the document are current, and `parent` is the style of the element.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn bar_styles<R>(
        &self,
        dom: &Dom,
        scopes: &Scopes,
        fonts: Fonts,
        containers: &mut Containers,
        node: NodeId,
        parent: &Rc<ComputedStyle>,
        f: impl FnOnce(&mut dyn FnMut(Piece, u16) -> Option<Rc<ComputedStyle>>) -> R,
    ) -> R {
        let mut cx = self.context(dom, scopes, fonts, None, containers, None);
        cx.set_root(dom.root_element().and_then(|r| dom.style(r)));
        cx.matcher.set_ancestors(dom, node);
        cx.set_levels(dom, node);
        if cx.levels.on {
            cx.push_level(node, parent);
        }
        f(&mut |piece, states| {
            (cx.piece, cx.matcher.part) = (piece, states);
            let decls = cx.collect(dom, node, Some(Pseudo::Scrollbar));
            let style = (!decls.is_empty()).then(|| Rc::new(cx.compute(&decls, parent, false)));
            cx.recycle(decls);
            style
        })
    }

    /// True if a rule of the document or of a shadow tree has `::-webkit-scrollbar` or a part of it.
    pub(crate) fn has_bars(&self, scopes: &Scopes) -> bool {
        let at = Pseudo::Scrollbar as usize;
        self.has_pseudo[at] || scopes.sets.values().any(|s| s.has_pseudo[at])
    }

    /// True if a rule of the document or of a shadow tree has `::highlight()`.
    pub(crate) fn has_highlight(&self, scopes: &Scopes) -> bool {
        let at = Pseudo::Highlight as usize;
        self.has_pseudo[at] || scopes.sets.values().any(|s| s.has_pseudo[at])
    }

    /// The style of `::highlight(name)` for the text of an element, or `None` if no rule gives it one. `known` has the
    /// answers for the elements that the caller asked for, and this function adds the elements around them.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn highlight(
        &self,
        dom: &Dom,
        scopes: &Scopes,
        fonts: Fonts,
        containers: &mut Containers,
        node: NodeId,
        name: &str,
        known: &mut Known,
    ) -> Option<Rc<Highlighted>> {
        let mut chain = Vec::new();
        let (mut above, mut depth) = (None, 0);
        let mut at = Some(node);
        while let Some(n) = at {
            if let Some(k) = known.styles.get(&n) {
                (above, depth) = (k.1.clone(), k.0 + 1);
                break;
            }
            chain.push(n);
            at = dom.flat_parent_element(n);
        }
        let Some(top) = chain.last() else { return above };
        // The walk to the ancestors, and the selectors of each element.
        known.work = known.work.saturating_sub(32 + chain.len() * 16 + depth / 4);
        if known.work == 0 {
            return None;
        }
        let name = select::Ident::from(name);
        let mut cx = self.context(dom, scopes, fonts, None, containers, None);
        if !cx.has_pseudo[Pseudo::Highlight as usize] {
            return None;
        }
        cx.highlight = Some(&name);
        cx.set_root(dom.root_element().and_then(|r| dom.style(r)));
        cx.matcher.set_ancestors(dom, *top);
        cx.set_levels(dom, *top);
        for n in chain.into_iter().rev() {
            if let Some(style) = dom.style(n).cloned() {
                if cx.levels.on {
                    cx.push_level(n, &style);
                }
                let mut decls = cx.collect(dom, n, Some(Pseudo::Highlight));
                decls.retain(|(_, d)| highlight_takes(&d.decl));
                above = match above {
                    None if decls.is_empty() => None,
                    // The text of the two elements gives the same values.
                    Some(h) if decls.is_empty() && h.style.color == style.color && h.style.font_size == style.font_size => Some(h),
                    parent => Some(Rc::new(cx.highlighted(&decls, &style, parent.as_deref()))),
                };
                cx.recycle(decls);
            }
            known.styles.insert(n, (depth, above.clone()));
            depth += 1;
            cx.matcher.enter(dom, n);
        }
        above
    }

    /// Computes the styles of a part of the document. The other elements have current styles in their style slots.
    /// For a root with `true`, the function computes the style of the root and of all its descendants. For a root
    /// with `false`, it computes the style of the root, and the styles of the children of each element whose style
    /// changed. Returns the elements whose style changed.
    pub(crate) fn restyle(
        &self,
        dom: &mut Dom,
        scopes: &Scopes,
        fonts: Fonts,
        roots: &[(NodeId, bool)],
        mut animator: Option<&mut Animator>,
        containers: &mut Containers,
    ) -> Vec<Restyled> {
        let Some(root) = dom.root_element() else {
            return Vec::new();
        };
        if let Some(a) = animator.as_deref_mut() {
            a.begin_pass();
        }
        let mut map: HashMap<NodeId, bool> = HashMap::new();
        for (node, all) in roots {
            *map.entry(*node).or_default() |= *all;
        }
        // An ancestor in the flat tree comes before its descendants: the style of the parent of a root is current.
        let depth = |n: NodeId| std::iter::successors(dom.flat_parent(n), |p| dom.flat_parent(*p)).count();
        let mut order: Vec<(usize, NodeId)> = map.keys().map(|n| (depth(*n), *n)).collect();
        order.sort_unstable();
        let mut cx = self.context(dom, scopes, fonts, animator, containers, Some(Partial { roots: map, done: HashSet::new(), changed: Vec::new() }));
        cx.set_root(dom.style(root));
        let initial = Rc::new(cx.initial.clone());
        for (_, node) in order {
            if cx.partial.as_ref().is_some_and(|p| p.done.contains(&node)) {
                continue;
            }
            let parent = match dom.flat_parent_element(node) {
                Some(p) => dom.style(p).filter(|s| s.display != Display::None).cloned().map(|s| {
                    // The box above the element: an ancestor with `display: contents` has no box.
                    let mut display = s.display;
                    let mut above = dom.flat_parent_element(p);
                    while display == Display::Contents {
                        let Some(a) = above else { break };
                        display = dom.style(a).map_or(Display::Block, |s| s.display);
                        above = dom.flat_parent_element(a);
                    }
                    (display, s)
                }),
                None if node == root => None,
                // The element is in the document and not in the flat tree: a child of a shadow host without a
                // slot, or the fallback content of a slot that has assigned nodes.
                None if cx.shadow && dom.is_connected(node) => {
                    cx.clear(dom, node, true);
                    continue;
                }
                // The element is not in the document.
                None => continue,
            };
            cx.matcher.set_ancestors(dom, node);
            cx.set_levels(dom, node);
            match parent {
                Some((display, style)) => match dom.details_content(node).cloned() {
                    Some(content) => cx.style_element(dom, node, &content, Some(if content.display == Display::Contents { display } else { content.display }), false),
                    None => cx.style_element(dom, node, &style, Some(display), false),
                },
                None if node == root => cx.style_element(dom, node, &initial, None, false),
                // The parent has no box.
                None => cx.clear(dom, node, true),
            }
        }
        cx.partial.map(|p| p.changed).unwrap_or_default()
    }
}

/// The children of an element that need a new style after the element.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Children {
    /// All descendants.
    All,
    /// All children: an inherited property changed.
    Direct,
    /// The children that read a property that is not inherited (`Cx::reads_all`).
    Readers,
}

/// The selectors of the rule set of the document that can match one element (`RuleSet::candidates`). The element and
/// its pseudo-elements use the same list.
#[derive(Default)]
struct Candidates {
    node: Option<NodeId>,
    list: Vec<u32>,
    /// A bit for each pseudo-element that a selector of the list has.
    pseudos: u32,
}

/// An ancestor of an element in the flat tree, for the container queries of the element and for the units of its
/// containers.
struct Level {
    node: NodeId,
    style: Rc<ComputedStyle>,
    /// The width and the height of the containers for the children of the element.
    cq: (f32, f32),
    /// True if the element or one of its ancestors has a `container-type`.
    sized: bool,
    /// The answers of the queries for the children of the element: the answer, and true if it reads a size. All
    /// children have one answer, so deep containers do not multiply the work.
    answers: HashMap<*const Query, (bool, bool)>,
}

/// The estimate of the bytes of one answer in `Level::answers`: a list of many rules in deep containers has many.
const ANSWER: usize = 32;

/// The ancestors of the element that the pass computes now, from the root element. For a pseudo-element, the element is
/// the last one.
struct Levels {
    /// False while no rule has a container query and no element is a container: the list is empty then, and the
    /// cascade does no work for it.
    on: bool,
    /// True if a rule has a `style()` query.
    styles: bool,
    stack: Vec<Level>,
}

/// The Text interface, for the units that read the metrics of a font. `None`: `FontParts::DEFAULT`.
pub(crate) type Fonts<'a> = Option<&'a RefCell<crate::font::PageText>>;

struct Cx<'a> {
    /// The counter of the styles of the document is the current counter while the context lives.
    _count: crate::count::Scope,
    containers: &'a mut Containers,
    fonts: Fonts<'a>,
    /// The style of the root element, for `rex` and `rcap`.
    root: Option<Rc<ComputedStyle>>,
    levels: Levels,
    /// The transitions and the animations of the document, if the caller has them.
    animator: Option<&'a mut Animator>,
    /// The rule sets of the shadow trees.
    scopes: &'a HashMap<NodeId, Rc<RuleSet>>,
    /// True if the heap has a shadow tree.
    shadow: bool,
    /// The shadow root of the tree of the element.
    tree: Option<NodeId>,
    /// True for each pseudo-element that a selector of a rule set has.
    has_pseudo: [bool; Pseudo::COUNT],
    /// True if a rule set has a rule in an `@starting-style` rule.
    has_starting: bool,
    /// The name of the highlight whose style the pass computes.
    highlight: Option<&'a select::Ident>,
    /// The part of a scroll bar whose rules the pass looks for. Its states are in `Matcher::part`.
    piece: Piece,
    /// The cascade collects the declarations of the starting style now: the rules in `@starting-style` apply.
    starting: bool,
    /// The shadow root of the tree of the element that the pass computes now, and the shadow root of the element.
    /// `@keyframes` rules of these trees come before the rules of the document.
    scope: Option<(Option<NodeId>, Option<NodeId>)>,
    /// The rule set of the document.
    rules: &'a RuleSet,
    matcher: Matcher,
    ctx: Ctx,
    initial: ComputedStyle,
    quirks: bool,
    /// The style of the body, if the document is in quirks mode: a table has its color (`properties::BODY_COLOR`).
    body: Option<Rc<ComputedStyle>>,
    /// The candidates of the rule set of the document for one element.
    candidates: Candidates,
    /// The list of `RuleSet::candidates` for the rule set of a shadow tree. The context keeps it, so that each
    /// element does not allocate it.
    scratch: Vec<u32>,
    /// An empty list of `collect`, for the next element.
    matched: Matched<'a>,
    /// `None` in a pass for the full document.
    partial: Option<Partial>,
    scope_roots: ScopeRoots,
    /// `ComputedStyle::reads_parent` of the style that `compute_with` makes now.
    reads_parent: Cell<bool>,
    /// The properties of `Prop::drawing_bit` that have a declaration in the style that `compute_with` makes now.
    declared: Cell<u32>,
    /// What the functions in values read from the element of the last `collect` (`super::functions`).
    facts: Option<(NodeId, Facts<'a>)>,
    /// For each parent: a child, its index, and the number of the children (`Cx::sibling_place`).
    siblings: HashMap<NodeId, (NodeId, u32, u32)>,
}

/// True for the first `body` child of the `html` root element.
fn is_document_body(dom: &Dom, node: NodeId) -> bool {
    let html = dom.root_element().filter(|r| dom.is_html(*r, "html") && dom.parent(node) == Some(*r));
    html.and_then(|r| dom.children(r).find(|c| dom.is_html(*c, "body"))) == Some(node)
}

/// True if the viewport has the `overflow` of the element: the root element, or the body if the root element has `visible`
/// (CSS Overflow 3, section 3.3). The body keeps its own if one of the two has containment (CSS Containment 2, section 3).
fn gives_overflow(dom: &Dom, node: NodeId, style: &ComputedStyle, root: &ComputedStyle, is_root: bool) -> bool {
    let visible = |s: &ComputedStyle| (s.overflow_x, s.overflow_y) == (Overflow::Visible, Overflow::Visible);
    if visible(style) || style.display == Display::None {
        return false;
    }
    let contained = |s: &ComputedStyle| s.containment(false) != Contain(0);
    is_root || {
        is_document_body(dom, node) && style.display != Display::Contents && visible(root) && !contained(root) && !contained(style)
    }
}

/// The element whose `overflow` the viewport has (`ComputedStyle::overflow_of_viewport`), with its style.
pub(crate) fn viewport_overflow(dom: &Dom) -> Option<(NodeId, &Rc<ComputedStyle>)> {
    let root = dom.root_element()?;
    let body = dom.children(root).find(|c| dom.is_html(*c, "body"));
    [Some(root), body].into_iter().flatten().find_map(|n| Some((n, dom.style(n).filter(|s| s.overflow_of_viewport)?)))
}

/// True if the selector of a rule matches the element.
fn matches(matcher: &mut Matcher, rule: &Rule, dom: &Dom, node: NodeId, pseudo: Option<Pseudo>, how: How) -> bool {
    match how {
        How::Document => matcher.matches_fast(&rule.selector, &rule.hashes, dom, node, pseudo),
        How::Tree(host, _) => matcher.matches_scoped(&rule.selector, dom, node, pseudo, host),
        How::Host => matcher.matches_host(&rule.selector, dom, node, pseudo),
    }
}

/// The largest number of scoping roots of one `@scope` rule for an element. An element with more ancestors that are
/// roots has the nearest ones.
const MAX_SCOPE_ROOTS: usize = 64;

/// The largest number of items in `ScopeRoots`.
const MAX_SCOPE_ITEMS: usize = 1 << 18;

/// The `@scope` rule, the owner of its sheet, the host of the tree of the sheet, and the element. Two shadow trees
/// with the same rule set can have one element: the host of the one is an element of the other.
type RootsKey = (usize, Option<NodeId>, Option<NodeId>, NodeId);

/// The scoping roots of the elements that the pass examined, for each `@scope` rule. The roots of an element come from
/// the roots of its parent, so nested roots and nested `@scope` rules do not multiply the work.
#[derive(Default)]
struct ScopeRoots {
    /// The roots whose scope has the element, from the nearest root, with their depths. An element whose roots are the
    /// roots of its parent has the same list.
    known: HashMap<RootsKey, (Roots, u32)>,
    /// The number of items in `known`.
    items: usize,
}

/// True if a selector of the list can have a different result for each scoping root.
fn reads_root(list: &SelectorList<Impl>) -> bool {
    list.slice().iter().any(|s| {
        s.iter_raw_match_order().any(|c| {
            !matches!(
                c,
                Component::Combinator(_)
                    | Component::LocalName(_)
                    | Component::ID(_)
                    | Component::Class(_)
                    | Component::ExplicitUniversalType
                    | Component::DefaultNamespace(_)
                    | Component::AttributeInNoNamespaceExists { .. }
                    | Component::AttributeInNoNamespace { .. }
            )
        })
    })
}

/// A list of scoping roots, from the nearest root. An element that is a root adds itself to the list of its parent, and it
/// shares the rest: a copy for each element makes the time and the memory quadratic in the depth of the tree.
type Roots = Option<Rc<Root>>;

struct Root {
    node: NodeId,
    depth: u32,
    /// The number of roots from this one. It is not more than two times `MAX_SCOPE_ROOTS`, so the `Drop` of a list
    /// does not recurse deep.
    len: usize,
    next: Roots,
}

fn roots_of(list: &Roots) -> impl Iterator<Item = (NodeId, u32)> + '_ {
    std::iter::successors(list.as_deref(), |r| r.next.as_deref()).map(|r| (r.node, r.depth)).take(MAX_SCOPE_ROOTS)
}

fn add_root((node, depth): (NodeId, u32), next: Roots) -> Roots {
    let next = if next.as_ref().is_some_and(|r| r.len >= 2 * MAX_SCOPE_ROOTS) { list_of(&roots_of(&next).collect::<Vec<_>>()) } else { next };
    let len = next.as_ref().map_or(0, |r| r.len) + 1;
    Some(Rc::new(Root { node, depth, len, next }))
}

fn list_of(roots: &[(NodeId, u32)]) -> Roots {
    roots.iter().rev().fold(None, |next, root| {
        let len = next.as_ref().map_or(0, |r: &Rc<Root>| r.len) + 1;
        Some(Rc::new(Root { node: root.0, depth: root.1, len, next }))
    })
}

impl ScopeRoots {
    /// The scoping roots of the element `node` of the tree of the sheet. `host` is the host of that tree, if it is a
    /// shadow tree: the host can be a root, but it has no name and no class there (`Matcher::matches_host`).
    fn find(&mut self, matcher: &mut Matcher, dom: &Dom, scope: &Kept<Scope>, owner: Option<NodeId>, node: NodeId, host: Option<NodeId>) -> (Roots, u32) {
        // The function calls itself for the `@scope` rule around the rule.
        if crate::guard::stack_low() {
            return (None, 0);
        }
        let mut roots: Roots = None;
        let mut todo = Vec::new();
        let mut depth = 0;
        let mut cur = Some(node);
        while let Some(n) = cur {
            if let Some(known) = self.known.get(&(scope.address(), owner, host, n)) {
                (roots, depth) = known.clone();
                break;
            }
            todo.push(n);
            cur = if Some(n) == host { None } else { dom.parent_element(n).or(host) };
        }
        let same_end = scope.end.as_ref().is_some_and(|end| !reads_root(end));
        while let Some(n) = todo.pop() {
            depth += 1;
            // The selectors of the rule match against each root.
            if !select::use_steps(32 + 32 * roots_of(&roots).count() as u64) {
                return (None, 0);
            }
            // `@scope` around the rule: a root must be in its scope, and the start can name its root.
            let outer = scope.outer.as_ref().map(|outer| self.find(matcher, dom, outer, owner, n, host).0);
            let mut hit = |list: &SelectorList<Impl>, root: Option<NodeId>| {
                matcher.set_scope(root);
                let hit = list.slice().iter().any(|s| if Some(n) == host { matcher.matches_host(s, dom, n, None) } else { matcher.matches_scoped(s, dom, n, None, host) });
                matcher.set_scope(None);
                hit
            };
            let starts = match (&scope.start, &outer) {
                (None, outer) => owner == Some(n) && outer.as_ref().is_none_or(Option::is_some),
                (Some(start), None) => hit(start, None),
                (Some(start), Some(outer)) => roots_of(outer).any(|(root, _)| hit(start, Some(root))),
            };
            // A limit without `:scope` is a limit for each root.
            let closed = same_end && (starts || roots.is_some()) && scope.end.as_ref().is_some_and(|end| hit(end, None));
            self.items += 1;
            if closed {
                roots = None;
            } else {
                if starts {
                    self.items += 1;
                    roots = add_root((n, depth), roots);
                }
                if let Some(end) = scope.end.as_ref().filter(|_| !same_end) {
                    let all: Vec<_> = roots_of(&roots).collect();
                    let inside: Vec<_> = all.iter().copied().filter(|(root, _)| !hit(end, Some(*root))).collect();
                    if inside.len() != all.len() {
                        self.items += inside.len();
                        roots = list_of(&inside);
                    }
                }
            }
            if self.items > MAX_SCOPE_ITEMS {
                // The pass makes the lists again. Their bytes stay in the meter, so the pass does not do this for ever.
                crate::layout::meter::add(self.items * std::mem::size_of::<Root>());
                self.known.clear();
                self.items = 1;
            }
            self.known.insert((scope.address(), owner, host, n), (roots.clone(), depth));
        }
        (roots, depth)
    }
}

impl Levels {
    /// True if the change of the style of an element can change the styles of descendants whose parent has no change.
    fn changed(&self, old: &ComputedStyle, new: &ComputedStyle) -> bool {
        use super::container::contains;
        if old.container_type != new.container_type || old.container_name != new.container_name {
            return true;
        }
        let container = new.container_type != ContainerType::Normal || !new.container_name.is_empty();
        (container && (old.font_size != new.font_size || old.line_height != new.line_height || old.writing_mode != new.writing_mode || contains(old) != contains(new)))
            || (self.styles && old.custom != new.custom)
    }
}

impl<'a> Cx<'a> {
    /// Gives the units of the root element their values.
    fn set_root(&mut self, style: Option<&Rc<ComputedStyle>>) {
        (self.ctx.rem, self.ctx.rlh) = style.map_or((16.0, 16.0 * NORMAL_LINE_HEIGHT), |s| root_units(s));
        self.root = style.cloned();
    }

    /// The sizes of the first font of a style, for `ex` and `cap`.
    fn font_parts(&self, style: &ComputedStyle) -> FontParts {
        const SIZE: f32 = 100.0;
        let Some(text) = self.fonts else { return FontParts::DEFAULT };
        self.containers.reads_fonts.set(true);
        let text = &mut *text.borrow_mut();
        let font = crate::font::font_of(text, style);
        let part = |v: f32, default: f32| if v.is_finite() && v > 0.0 { v / SIZE } else { default };
        let default = FontParts::DEFAULT;
        FontParts { ex: part(text.metrics(font, SIZE).x_height, default.ex), cap: part(text.cap_height(font, SIZE), default.cap) }
    }

    /// The sizes of the box of the first letter of a block with the style `block` (`initial-letter`).
    fn initial_box(&self, letter: &ComputedStyle, block: &ComputedStyle) -> Option<InitialBox> {
        self.containers.reads_fonts.set(true);
        let text = &mut *self.fonts?.borrow_mut();
        // The sizes of the font of the letter are not rounded: the font size of the letter comes from them.
        const SIZE: f32 = 100.0;
        let mut sizes = |style: &ComputedStyle, size: f32| {
            let font = crate::font::font_of(text, style);
            let m = text.metrics(font, size);
            let m = if size == SIZE { m } else { style.line_metrics(m) };
            (LetterFont { ascent: m.ascent, descent: m.descent, cap: text.cap_height(font, size) }, m.line_gap)
        };
        let (font, gap) = sizes(block, block.font_size);
        let (mut own, _) = sizes(letter, SIZE);
        if !(own.cap > 0.0 && own.cap.is_finite()) {
            return None;
        }
        for v in [&mut own.ascent, &mut own.descent, &mut own.cap] {
            *v /= SIZE;
        }
        let line = block.line_height_px(font.ascent + font.descent + gap);
        Some(InitialBox::new(letter.initial_letter, &font, line, &own, block))
    }

    /// `font_parts` for the root element.
    fn root_parts(&self) -> FontParts {
        self.root.as_ref().map_or(FontParts::DEFAULT, |s| self.font_parts(s))
    }

    /// Adds the style of an element whose parent has a style in `known` or in its slot. The matcher has the
    /// ancestors. False: the parent has no style.
    fn hidden_style(&mut self, dom: &Dom, node: NodeId, known: &mut HashMap<NodeId, Rc<ComputedStyle>>, animator: Option<&Animator>) -> bool {
        let parent = dom.flat_parent_element(node).and_then(|p| known.get(&p).or_else(|| dom.details_content(node)).or_else(|| dom.style(p)).cloned());
        let Some(parent) = parent else { return false };
        let decls = self.collect(dom, node, None);
        let mut style = match dom.style(node) {
            // An element with `display: none` has the style of the cascade in its slot, without effects.
            Some(slot) => (**slot).clone(),
            None => {
                let mut style = self.compute(&decls, &parent, false);
                self.note_declared(dom, node, &mut style, &parent);
                style.note_parent(&parent);
                style.fix_overflow();
                style
            }
        };
        if let Some(animated) = animator.and_then(|a| a.sample(Who::element(node), &style, &parent, &*self, important(&decls, &style).as_deref())) {
            style = animated;
        }
        self.recycle(decls);
        known.insert(node, Rc::new(style));
        true
    }

    fn style_element(
        &mut self,
        dom: &mut Dom,
        node: NodeId,
        parent: &Rc<ComputedStyle>,
        parent_display: Option<Display>,
        all: bool,
    ) {
        // The styles of this pass need more memory than the layout limit (`crate::layout::meter`): the pass
        // stops, and the page does not use its result.
        if crate::layout::meter::over() {
            return;
        }
        let depth = self.levels.stack.len();
        self.style_tree(dom, node, parent, parent_display, all);
        for level in self.levels.stack.drain(depth..) {
            crate::layout::meter::sub(level.answers.len() * ANSWER);
        }
    }

    fn style_tree(&mut self, dom: &mut Dom, node: NodeId, parent: &Rc<ComputedStyle>, parent_display: Option<Display>, all: bool) {
        let Some((style, children)) = self.style_self(dom, node, parent, parent_display, all) else {
            return;
        };
        // The stack is low (`gloria_js::guard`): the descendants get no style, and thus no box.
        if crate::guard::stack_low() {
            self.clear(dom, node, false);
            return;
        }
        let all = children == Children::All;
        let children: Vec<NodeId> = dom
            .flat_children(node)
            .filter(|c| dom.kind(*c) == NodeKind::Element && (children != Children::Readers || self.reads_all(dom, *c)))
            .collect();
        if self.shadow {
            self.clear_outside(dom, node);
        }
        // An element with `display: contents` has no box: its children are the children of the box above it
        // (a child of such an element in a flex or grid container is a flex item or a grid item).
        let display_in = |s: &ComputedStyle, above| if s.display == Display::Contents { above } else { Some(s.display) };
        let display = display_in(&style, parent_display);
        let content = dom.pseudo_style(node, Pseudo::DetailsContent).cloned();
        self.matcher.enter(dom, node);
        for c in children {
            match content.as_ref().filter(|_| !crate::input::focus::is_details_summary(dom, c)) {
                Some(content) => self.style_element(dom, c, content, display_in(content, display), all),
                None => self.style_element(dom, c, &style, display, all),
            }
        }
        self.matcher.leave(dom, node);
    }

    /// True if an element needs a new style after a change of a property of its parent that is not inherited.
    fn reads_all(&self, dom: &Dom, node: NodeId) -> bool {
        // A root gets its style here: the search for the rules around it has no second start.
        if self.partial.as_ref().is_some_and(|p| p.roots.contains_key(&node)) {
            return true;
        }
        // The keyframes and the `@position-try` rules have declarations of their own.
        dom.style(node).is_none_or(|s| s.reads_parent || s.has_effects() || !s.anchor.tries.0.is_empty()) || self.animator.as_ref().is_some_and(|a| a.has(Who::element(node)))
    }

    /// Computes the style of one element and of its pseudo-elements. Returns the style and the children that need a new
    /// style if the pass must continue with the children.
    /// This is a separate function, not inlined: it has large local values, and `style_element` calls itself
    /// for each level of the tree. Thus one level of the tree uses little stack.
    #[inline(never)]
    fn style_self(
        &mut self,
        dom: &mut Dom,
        node: NodeId,
        parent: &Rc<ComputedStyle>,
        parent_display: Option<Display>,
        all: bool,
    ) -> Option<(Rc<ComputedStyle>, Children)> {
        crate::work::style();
        let is_root = parent_display.is_none();
        // `all`: the pass computes the styles of all descendants.
        let mut all = all;
        if let Some(p) = &mut self.partial {
            all |= p.roots.get(&node) == Some(&true);
            p.done.insert(node);
        }
        if self.levels.on {
            super::container::take_read();
            (self.ctx.cqw, self.ctx.cqh) = self.levels.stack.last().map_or((self.ctx.vw, self.ctx.vh), |l| l.cq);
        }
        let sized = self.levels.stack.last().is_some_and(|l| l.sized);
        let decls = self.collect(dom, node, None);
        let mut style = self.compute(&decls, parent, is_root);
        self.note_declared(dom, node, &mut style, parent);
        if is_root {
            self.set_root(Some(&Rc::new(style.clone())));
        }
        // An element of the top layer is out of flow (CSS Positioned Layout 4, section 3.1).
        let top = dom.state(node).intersects(ElementState::TOP_LAYER);
        // The values that depend on the place of the element.
        let placed = |s: &mut ComputedStyle| {
            if top {
                top_position(s);
            }
            fix_display(s, is_root, parent_display);
            // A box of the top layer is not in the space of its parent.
            if !top {
                s.note_parent(parent);
            }
            s.fix_overflow();
            // Only the page sets `overlay` (CSS Positioned Layout 4, section 3.3). An element that leaves has `none`:
            // a transition keeps it in the top layer.
            let overlay = if top && !dom.state(node).contains(ElementState::LEAVING) { Overlay::Auto } else { Overlay::None };
            if s.overlay != overlay {
                s.overlay = overlay;
            }
            // A `textarea` is always a scroll container, as in Chrome.
            if s.overflow_x == Overflow::Visible && s.overflow_y == Overflow::Visible && dom.is_html(node, "textarea") {
                (s.overflow_x, s.overflow_y) = (Overflow::Auto, Overflow::Auto);
            }
            if s.appearance != Appearance::None {
                fix_control(dom, node, s);
            }
        };
        placed(&mut style);
        // An equal list stays the same object (`ComputedStyle::keep_lists`). A pass for all elements gives each element
        // a new style from the values of the sheets of now, and a child takes the lists of its parent from the new
        // style of the parent. Such a pass keeps no list of an old style: an old list has the values of the sheet that
        // made it, and a sheet with a new text would have each value that the styles use a second time.
        if let Some(old) = dom.style(node).filter(|_| self.partial.is_some()) {
            style.keep_lists(old);
        }
        // ==== The hook of the transitions and the animations ====
        // `style` is the result of the cascade. The style slot holds the style of the last pass, with its effects.
        if let Some(animator) = self.animator.take() {
            self.scope = self.shadow.then(|| (dom.containing_shadow_root(node), dom.shadow_root(node)));
            let slot = dom.style(node);
            let who = Who::element(node);
            if sized {
                animator.note_before(who, slot);
            }
            let again = animator.before_update(who).map(|s| s.is_some());
            let had_box = again.unwrap_or_else(|| slot.is_some_and(|s| s.display != Display::None));
            if style.display == Display::None && !((had_box || animator.has(who)) && animator.keeps_box(who, &style)) {
                // An element without a box has no effects.
                animator.drop_effects(node);
            } else if style.has_effects() || animator.has(who) {
                let fill = |s: &mut ComputedStyle| {
                    if let Some(el) = dom.element(node).filter(|el| el.name.ns == html5ever::ns!(svg)) {
                        crate::svg::inline::fill_geometry(el, s);
                    }
                };
                fill(&mut style);
                // An element that had no style, or no box, starts its transitions from its starting style. An element
                // that has no box now either starts no transition: an animation of a script that it still has, also a
                // finished one, brings it here.
                let starting = (self.has_starting && !had_box && style.display != Display::None && style.has_transitions() && (again.is_some() || !animator.has_base(who))).then(|| {
                    self.starting = true;
                    let decls = self.collect(dom, node, None);
                    self.starting = false;
                    let mut s = self.compute(&decls, parent, is_root);
                    self.recycle(decls);
                    placed(&mut s);
                    fill(&mut s);
                    s
                });
                let again = |effects: &Effects| {
                    let mut s = self.compute_with(&decls, parent, is_root, effects);
                    self.note_declared(dom, node, &mut s, parent);
                    placed(&mut s);
                    fill(&mut s);
                    s
                };
                let important = important(&decls, &style);
                style = animator.restyle(who, style, slot, starting, parent, &*self, &again, important);
                // An animation does not put an element into the top layer.
                if !top && style.overlay == Overlay::Auto {
                    style.overlay = Overlay::None;
                }
            } else if style.rarer.svg.has_geometry() || slot.is_some_and(|s| s.rarer.svg.has_geometry()) {
                // The slot keeps the values of the attributes after the effects end.
                if let Some(el) = dom.element(node).filter(|el| el.name.ns == html5ever::ns!(svg)) {
                    crate::svg::inline::fill_geometry(el, &mut style);
                }
            }
            self.animator = Some(animator);
            if is_root {
                self.set_root(Some(&Rc::new(style.clone())));
            }
        }
        if super::math::has_anchor_functions() {
            self.finish_anchors(dom, node, &mut style, parent);
        }
        if is_root || dom.is_html(node, "body") {
            style.overflow_of_viewport = gives_overflow(dom, node, &style, parent, is_root);
            style.is_root = is_root;
            if is_document_body(dom, node) {
                style.quirk.set_body();
            }
        }
        if self.quirks && style.display == Display::TableCell && dom.attr(node, "nowrap").is_some() {
            style.quirk.set_nowrap();
        }
        let old = dom.style(node).cloned();
        // A partial pass keeps the object of a style that did not change: the fragment tree has the same object.
        let style = match &old {
            Some(o) if self.partial.is_some() && **o == style => o.clone(),
            _ => Rc::new(style),
        };
        let changed = !old.as_ref().is_some_and(|o| Rc::ptr_eq(o, &style));
        if changed {
            dom.set_style(node, Some(style.clone()));
            // All lengths in `rem` and `rlh` read the font size and the line height of the root element.
            if is_root && old.as_ref().is_none_or(|o| o.font_size != style.font_size || o.line_height != style.line_height) {
                all = true;
            }
            // The lengths in `rex` and `rcap` read its font.
            if is_root && self.containers.reads_fonts.get() {
                all = true;
            }
        }
        if self.quirks && style.quirk.is_body() {
            // The tables have the color of the body, also if an element between the two has another color.
            all |= self.body.as_ref().is_none_or(|b| b.color != style.color || b.inherited.color_wide != style.inherited.color_wide);
            self.body = Some(style.clone());
        }
        // A new container for the descendants, or another value for their queries and for their units.
        if style.container_type != ContainerType::Normal || !style.container_name.is_empty() {
            self.levels.on = true;
        }
        if self.levels.on {
            if changed {
                all |= old.as_ref().is_some_and(|o| self.levels.changed(o, &style));
            }
            self.push_level(node, &style);
        }
        let mut pseudo_changed = false;
        let mut pseudo_paint = Vec::new();
        // The style of the first line, and true if the children must read it, or the style of `::details-content`, again.
        let mut line = None;
        let mut line_changed = false;
        if self.has_pseudo[Pseudo::FirstLine as usize] || dom.pseudo_style(node, Pseudo::FirstLine).is_some() {
            line = self.first_line(dom, node, parent_display, &decls, &style);
            line_changed = self.set_line_style(dom, node, Pseudo::FirstLine, line.clone(), &mut pseudo_changed, &mut pseudo_paint);
        }
        self.recycle(decls);

        let text_control = dom.is_html(node, "input") || dom.is_html(node, "textarea");
        let block_container = is_block_container(style.display);
        let scrolls = style.scrolls() || is_root || dom.is_html(node, "body");
        for pseudo in [
            Pseudo::Before,
            Pseudo::After,
            Pseudo::Marker,
            Pseudo::Placeholder,
            Pseudo::Selection,
            Pseudo::FirstLetter,
            Pseudo::Scrollbar,
            Pseudo::ScrollbarH,
            Pseudo::Backdrop,
            Pseudo::FileButton,
            Pseudo::DetailsContent,
        ] {
            // The rules of the two scroll bars are the same: the state is different.
            let rules_of = if pseudo == Pseudo::ScrollbarH { Pseudo::Scrollbar } else { pseudo };
            // Each pseudo-element has a style only on the boxes that use it.
            let wanted = self.has_pseudo[rules_of as usize]
                && match pseudo {
                    Pseudo::Before | Pseudo::After => style.display != Display::None,
                    Pseudo::Marker => style.display == Display::ListItem,
                    Pseudo::Placeholder => text_control,
                    // The selected text of each element can have the style.
                    Pseudo::Selection => true,
                    Pseudo::FirstLetter => block_container,
                    Pseudo::Scrollbar | Pseudo::ScrollbarH => scrolls,
                    Pseudo::DetailsContent => style.display != Display::None && dom.is_html(node, "details"),
                    Pseudo::Backdrop => top && style.display != Display::None,
                    Pseudo::FileButton => text_control && dom.attr(node, "type").is_some_and(|t| t.eq_ignore_ascii_case("file")),
                    // `first_line` makes these styles.
                    Pseudo::FirstLine | Pseudo::LineBefore | Pseudo::LineAfter | Pseudo::LineLetter => false,
                    // `RuleSet::highlight` makes this style.
                    Pseudo::Highlight => false,
                };
            let mut slot = None;
            let mut on_line = None;
            let mut decls = Vec::new();
            if wanted {
                self.matcher.part = 0;
                decls = self.collect(dom, node, Some(rules_of));
                // As in Chrome, a rule for `::-webkit-scrollbar` without a state must match.
                if rules_of == Pseudo::Scrollbar && !decls.is_empty() {
                    self.recycle(decls);
                    self.matcher.part = if pseudo == Pseudo::ScrollbarH { state::HORIZONTAL } else { state::VERTICAL };
                    decls = self.collect(dom, node, Some(rules_of));
                }
                if !decls.is_empty() {
                    let mut ps = self.compute(&decls, &style, false);
                    match pseudo {
                        Pseudo::Before | Pseudo::After => {
                            if matches!(ps.content, Content::Items(_)) && ps.display != Display::None {
                                fix_display(&mut ps, false, Some(style.display));
                                ps.note_parent(&style);
                                ps.fix_overflow();
                                slot = Some(Rc::new(ps));
                            }
                        }
                        Pseudo::DetailsContent => {
                            fix_display(&mut ps, false, Some(style.display));
                            ps.note_parent(&style);
                            ps.fix_overflow();
                            slot = Some(Rc::new(ps));
                        }
                        Pseudo::FirstLetter => {
                            // The box of the first letter is an inline box or a float.
                            ps.position = Position::Static;
                            if ps.float == Float::None {
                                ps.display = Display::Inline;
                            } else {
                                fix_display(&mut ps, false, Some(style.display));
                            }
                            if ps.initial_letter != InitialLetter::NORMAL {
                                ps.initial_box = self.initial_box(&ps, &style);
                            }
                            slot = Some(Rc::new(ps));
                        }
                        Pseudo::Backdrop => {
                            top_position(&mut ps);
                            fix_display(&mut ps, false, None);
                            if dom.state(node).contains(ElementState::LEAVING) {
                                ps.pointer_events = PointerEvents::None;
                            }
                            slot = Some(Rc::new(ps));
                        }
                        Pseudo::FileButton => {
                            // The button is never an inline box.
                            if ps.display == Display::Inline {
                                ps.display = Display::InlineBlock;
                            }
                            if ps.display != Display::None {
                                fix_display(&mut ps, false, Some(style.display));
                                ps.note_parent(&style);
                                ps.fix_overflow();
                                slot = Some(Rc::new(ps));
                            }
                        }
                        _ => slot = Some(Rc::new(ps)),
                    }
                }
            }
            // ==== The hook of the transitions and the animations of a pseudo-element ====
            // A pseudo-element without a box has no effects. A pseudo-element has no starting style.
            let who = Who { node, part: Part::of(pseudo) };
            if let Some(animator) = self.animator.take_if(|_| who.part != Part::Other) {
                if sized && slot.is_some() {
                    animator.note_before(who, dom.pseudo_style(node, pseudo));
                }
                slot = match slot {
                    Some(ps) if ps.has_effects() || animator.has(who) => {
                        let ps = Rc::try_unwrap(ps).unwrap_or_else(|shared| (*shared).clone());
                        let again = |effects: &Effects| {
                            let mut s = self.compute_with(&decls, &style, false, effects);
                            if pseudo != Pseudo::Marker {
                                fix_display(&mut s, false, Some(style.display));
                                s.note_parent(&style);
                                s.fix_overflow();
                            }
                            s
                        };
                        let important = important(&decls, &ps);
                        Some(Rc::new(animator.restyle(who, ps, dom.pseudo_style(node, pseudo), None, &style, &*self, &again, important)))
                    }
                    Some(ps) => Some(ps),
                    None => {
                        animator.drop_part(who);
                        None
                    }
                };
                self.animator = Some(animator);
            }
            if let Some(ps) = slot.as_mut().filter(|_| super::math::has_anchor_functions()) {
                self.finish_anchors(dom, node, Rc::make_mut(ps), &style);
            }
            let line_slot = match pseudo {
                Pseudo::Before => Some(Pseudo::LineBefore),
                Pseudo::After => Some(Pseudo::LineAfter),
                Pseudo::FirstLetter => Some(Pseudo::LineLetter),
                _ => None,
            };
            if let Some(line_slot) = line_slot.filter(|_| line.is_some() || line_changed) {
                if let (Some(line), Some(ps)) = (&line, &slot) {
                    if ps.display == Display::Inline || pseudo == Pseudo::FirstLetter {
                        let mut s = self.compute(&decls, line, false);
                        s.position = Position::Static;
                        fix_display(&mut s, false, Some(style.display));
                        s.display = ps.display;
                        s.fix_overflow();
                        on_line = Some(Rc::new(s));
                    }
                }
                self.set_line_style(dom, node, line_slot, on_line, &mut pseudo_changed, &mut pseudo_paint);
            }
            self.recycle(decls);
            if pseudo == Pseudo::DetailsContent {
                line_changed |= dom.pseudo_style(node, pseudo).map(|s| &**s) != slot.as_deref();
            }
            if self.partial.is_none() {
                dom.set_pseudo_style(node, pseudo, slot);
            } else if dom.pseudo_style(node, pseudo).map(|s| &**s) != slot.as_deref() {
                // The box of `::before` or `::after` has the style object of the slot, so the fragment tree can
                // get a new style without a layout. The other pseudo-elements have styles that the tree builder
                // made from the slot.
                match (dom.pseudo_style(node, pseudo), &slot) {
                    (Some(old), Some(new)) if matches!(pseudo, Pseudo::Before | Pseudo::After | Pseudo::Backdrop | Pseudo::DetailsContent) && old.same_layout(new) => pseudo_paint.push((old.clone(), new.clone())),
                    _ => pseudo_changed = true,
                }
                dom.set_pseudo_style(node, pseudo, slot);
            }
        }
        if self.levels.on {
            self.containers.note(node, style.container_type != ContainerType::Normal, super::container::take_read());
        }
        if let Some(p) = &mut self.partial {
            if changed || pseudo_changed || !pseudo_paint.is_empty() {
                p.changed.push(Restyled { node, old: old.clone(), new: Some(style.clone()), pseudo: pseudo_changed, pseudo_paint });
            }
        }

        if style.display == Display::None {
            // The descendants of a box without display have no style.
            self.clear(dom, node, false);
            return None;
        }
        if !all && !changed && !line_changed && style.display != Display::Contents {
            // The children read only the style of their parent, and their selectors match as before.
            // The children of an element with `display: contents` also read the `display` of the box above it.
            return None;
        }
        // The body reads the `overflow` and the containment of the root element (`gives_overflow`).
        let narrow = !all && !line_changed && !is_root && style.display != Display::Contents && old.is_some_and(|o| o.same_for_children(&style));
        Some((style, if all { Children::All } else if narrow { Children::Readers } else { Children::Direct }))
    }

    /// The end of the style of a box on a thread that has anchors (CSS Anchor Positioning): the values that do not come
    /// from a declaration, and the styles of the `@position-try` rules. Only an absolutely positioned box has an anchor:
    /// another box has the fallbacks of its anchor functions.
    #[inline(never)]
    fn finish_anchors(&self, dom: &Dom, node: NodeId, style: &mut ComputedStyle, parent: &ComputedStyle) {
        let placed = style.is_out_of_flow();
        if !placed {
            style.place_anchors(&mut |_, _| None);
        }
        let own = style.has_anchor_properties();
        if own && style.anchor.scope != AnchorScope::None {
            style.inherited.anchor_scopes = ScopeLink::push(&style.inherited.anchor_scopes, &style.anchor.scope.clone(), node);
        }
        if self.shadow && (own || (placed && style.has_anchor_lengths())) {
            style.anchor.trees = [dom.containing_shadow_root(node), dom.shadow_root(node)];
        }
        if !placed || !own || !style.anchor.tries.0.iter().any(|t| matches!(t, TryItem::Rule(Some(_), _))) {
            return;
        }
        let find = |name: &str| {
            let trees = self.shadow.then(|| [dom.containing_shadow_root(node), dom.shadow_root(node)]).into_iter().flatten().flatten();
            let mut sets = trees.filter_map(|root| self.scopes.get(&root)).map(|set| &set.position_tries).chain([&self.rules.position_tries]);
            sets.find_map(|rules| rules.get(name)).map(|(_, rule)| rule.clone())
        };
        let tries = style.anchor.tries.clone();
        let styles = tries.0.iter().take(MAX_TRIES).map(|item| match item {
            TryItem::Rule(Some(name), _) => find(name).map(|rule| Rc::new(self.keyframe_style(&rule.declarations, style, parent).0)),
            _ => None,
        });
        let styles: List<Option<Rc<ComputedStyle>>> = styles.collect();
        style.anchor.styles = styles;
    }

    /// The style that the content of an element inherits on the first formatted line (CSS Pseudo-Elements 4, section
    /// 2.1): the style of `::first-line` of a block container, or the style of an inline element whose parent has the
    /// style of that line. A block in normal flow gives the style of its parent to its content: the tree builder finds
    /// the block container that has the first line (`Builder::mark_first_line`).
    #[inline(never)]
    fn first_line(&mut self, dom: &Dom, node: NodeId, parent_display: Option<Display>, decls: &Matched<'a>, style: &Rc<ComputedStyle>) -> Option<Rc<ComputedStyle>> {
        if is_block_container(style.display) {
            let mut own = self.collect(dom, node, Some(Pseudo::FirstLine));
            own.retain(|(_, d)| first_line_takes(&d.decl));
            let line = (!own.is_empty()).then(|| {
                let mut s = self.compute(&own, style, false);
                // The box of the line has only a background.
                s.opacity = 1.0;
                s.box_shadow = List::from([]);
                Rc::new(s)
            });
            self.recycle(own);
            if line.is_some() {
                return line;
            }
        }
        let parent = dom.flat_parent_element(node)?;
        let around = dom.pseudo_style(parent, Pseudo::FirstLine)?;
        if style.is_floating() || style.is_out_of_flow() {
            return None;
        }
        if style.display.is_inline_box() || style.display == Display::Contents {
            let mut s = self.compute(decls, around, false);
            fix_display(&mut s, false, parent_display);
            s.note_parent(around);
            s.fix_overflow();
            return Some(Rc::new(s));
        }
        matches!(style.display, Display::Block | Display::ListItem | Display::FlowRoot).then(|| around.clone())
    }

    /// The style of a highlight on an element. `parent` is the same highlight on the parent.
    fn highlighted(&self, decls: &[(Key, Found<Declaration>)], element: &ComputedStyle, parent: Option<&Highlighted>) -> Highlighted {
        let names = |p: Prop, name: &str| {
            decls.iter().any(|(_, d)| match &d.decl {
                Decl::Longhand(q, _) => *q == p,
                Decl::WithVar(n, ..) => n == name || n == p.name(),
                // `highlight_takes` drops `all`.
                Decl::Custom(..) | Decl::All(_) => false,
            })
        };
        let mut style = self.compute(decls, element, false);
        let own_color = names(Prop::Color, "color");
        let own_fill = names(Prop::TextFillColor, "-webkit-text-fill-color");
        if !own_fill && style.inherited.text_fill_color != CssColor::Current {
            style.inherited.text_fill_color = CssColor::Current;
        }
        if let Some(Highlighted { style: from, color }) = parent {
            if !own_color && *color {
                style.color = from.color;
            }
            if !own_fill && from.inherited.text_fill_color != CssColor::Current {
                style.inherited.text_fill_color = from.inherited.text_fill_color.clone();
            }
            if !names(Prop::BackgroundColor, "background") {
                style.background_color = from.background_color.clone();
            }
            if !names(Prop::TextShadow, "text-shadow") {
                style.text_shadow = from.text_shadow.clone();
            }
            if !names(Prop::TextDecorationLine, "text-decoration") {
                style.text_decoration_line = from.text_decoration_line;
            }
            if !names(Prop::TextDecorationStyle, "text-decoration") {
                style.text_decoration_style = from.text_decoration_style;
            }
            if !names(Prop::TextDecorationColor, "text-decoration") {
                style.text_decoration_color = from.text_decoration_color.clone();
            }
            if !names(Prop::TextDecorationThickness, "text-decoration") {
                style.text_decoration_thickness = from.text_decoration_thickness.clone();
            }
            if !names(Prop::TextUnderlineOffset, "text-underline-offset") {
                style.inherited.text.underline_offset = from.inherited.text.underline_offset.clone();
            }
        }
        style.opacity = 1.0;
        style.decorate(false);
        Highlighted { style: Rc::new(style), color: own_color || own_fill || parent.is_some_and(|p| p.color) }
    }

    /// Puts a style of the first line into its slot. Returns true if the style changed.
    fn set_line_style(
        &mut self,
        dom: &mut Dom,
        node: NodeId,
        pseudo: Pseudo,
        new: Option<Rc<ComputedStyle>>,
        changed: &mut bool,
        paint: &mut Vec<(Rc<ComputedStyle>, Rc<ComputedStyle>)>,
    ) -> bool {
        let old = dom.pseudo_style(node, pseudo).cloned();
        // A block in a block with a line style has that style, or one of its own. The box tree reads from the address
        // which of the two it is (`Builder::mark_first_line`), so equal values are not enough.
        let nested = pseudo == Pseudo::FirstLine
            && new.is_some()
            && dom.style(node).is_some_and(|s| is_block_container(s.display))
            && dom.flat_parent_element(node).is_some_and(|p| dom.pseudo_style(p, Pseudo::FirstLine).is_some());
        match (&old, &new) {
            (None, None) => return false,
            (Some(old), Some(new)) if Rc::ptr_eq(old, new) || (self.partial.is_some() && !nested && old == new) => return false,
            _ => {}
        }
        match (old, &new) {
            (Some(old), Some(new)) if !nested && old.same_layout(new) => paint.push((old, new.clone())),
            _ => *changed = true,
        }
        dom.set_pseudo_style(node, pseudo, new);
        true
    }

    /// Removes the styles of the children of an element that are not in the flat tree: the children of a shadow
    /// host that have no slot, and the fallback content of a slot that has assigned nodes.
    #[inline(never)]
    fn clear_outside(&mut self, dom: &mut Dom, node: NodeId) {
        let host = dom.shadow_root(node).is_some();
        if !host && dom.assigned_nodes(node).is_empty() {
            return;
        }
        let out: Vec<NodeId> = dom.children(node).filter(|c| dom.is_element(*c) && !(host && dom.assigned_slot(*c).is_some())).collect();
        for c in out {
            if dom.style(c).is_some() || self.partial.is_none() {
                self.clear(dom, c, true);
            }
        }
    }

    /// Removes the styles and the effects of the descendants of an element without a box, and of the element
    /// itself with `this`. The descendants include the elements of shadow trees.
    fn clear(&mut self, dom: &mut Dom, node: NodeId, this: bool) {
        let mut nodes = dom.composed_descendants(node);
        if this {
            nodes.push(node);
        }
        for d in nodes {
            if !dom.is_element(d) {
                continue;
            }
            if let Some(a) = self.animator.as_deref_mut() {
                a.drop_effects(d);
            }
            if self.levels.on {
                self.containers.note(d, false, false);
            }
            let old = dom.style(d).cloned();
            dom.set_style(d, None);
            // A pseudo-element of an element without a style has no box.
            for pseudo in Pseudo::ALL {
                if dom.pseudo_style(d, pseudo).is_some() {
                    dom.set_pseudo_style(d, pseudo, None);
                }
            }
            if let Some(p) = &mut self.partial {
                p.done.insert(d);
                if old.is_some() {
                    p.changed.push(Restyled { node: d, old, new: None, pseudo: false, pseudo_paint: Vec::new() });
                }
            }
        }
    }

    /// Adds the declarations of the selectors `list` of a rule set that match the element. `author` is false if
    /// the rules of the origin `Author` do not apply.
    #[allow(clippy::too_many_arguments)]
    fn add_matches(
        &mut self,
        set: &'a RuleSet,
        list: &[u32],
        dom: &Dom,
        node: NodeId,
        pseudo: Option<Pseudo>,
        author: bool,
        how: How,
        rank: i32,
        matched: &mut Matched<'a>,
    ) {
        for &i in list {
            if !select::use_steps(1) {
                break;
            }
            let rule = &set.rules[i as usize];
            if rule.pseudo != pseudo || (!author && rule.origin == Origin::Author) || (rule.starting && !self.starting) {
                continue;
            }
            if rule.highlight.is_some() && rule.highlight.as_ref() != self.highlight {
                continue;
            }
            if rule.piece.is_some_and(|p| p != self.piece) {
                continue;
            }
            let proximity = match &rule.scope {
                None if matches(&mut self.matcher, rule, dom, node, pseudo, how) => 0,
                None => continue,
                Some((scope, owner)) => match self.scoped_match(rule, scope, *owner, dom, node, pseudo, how) {
                    Some(hops) => u32::MAX - hops,
                    None => continue,
                },
            };
            if rule.container.as_deref().is_some_and(|c| !self.container_matches(c)) {
                continue;
            }
            select::use_steps(8 + 16 * rule.declarations.len() as u64);
            for d in rule.declarations.iter() {
                let key = match (rule.origin, d.important) {
                    (Origin::UserAgent, false) => (UA, 0, 0, rule.layer, rule.specificity, 0, rule.order),
                    (Origin::UserAgent, true) => (UA_IMPORTANT, 0, 0, !rule.layer, rule.specificity, 0, rule.order),
                    (Origin::Author, false) => (AUTHOR, rank, 0, rule.layer, rule.specificity, proximity, rule.order),
                    (Origin::Author, true) => (AUTHOR_IMPORTANT, -rank, 0, !rule.layer, rule.specificity, proximity, rule.order),
                };
                matched.push((key, Found::Sheet(d)));
            }
        }
    }

    /// True if an `@container` rule and the ones around it match for the element that the pass computes now.
    #[inline(never)]
    fn container_matches(&mut self, rule: &ContainerRule) -> bool {
        let mut at = Some(rule);
        while let Some(r) = at {
            // Each condition that the cascade reads can be the one that another size changes.
            if !r.queries.iter().any(|q| self.query_matches(q)) {
                return false;
            }
            at = r.outer.as_deref();
        }
        true
    }

    fn query_matches(&mut self, q: &Query) -> bool {
        let key: *const Query = q;
        let stack = &self.levels.stack;
        // The nearest ancestor that is a container for the query, or that has the answer.
        let mut found = (false, false);
        let mut from = 0;
        for (i, level) in stack.iter().enumerate().rev() {
            if let Some(answer) = level.answers.get(&key) {
                (found, from) = (*answer, i + 1);
                break;
            }
            let named = q.name.as_ref().is_none_or(|n| level.style.container_name.iter().any(|c| c == n));
            if named && q.needs.accepts(&level.style) {
                let around = i.checked_sub(1).map(|i| &stack[i]);
                let mut ctx = self.ctx;
                (ctx.em, ctx.lh) = root_units(&level.style);
                (ctx.cqw, ctx.cqh) = around.map_or((ctx.vw, ctx.vh), |l| l.cq);
                ctx.vertical = crate::writing::Mode::of(level.style.writing_mode).is_vertical();
                let before = super::container::take_read();
                let subject = super::container::Subject {
                    facts: None,
                    texts: None,
                    size: self.containers.size(level.node),
                    vertical: ctx.vertical,
                    custom: &level.style.custom,
                    parent: around.map(|l| &*l.style.custom),
                    ctx,
                    registry: &self.rules.registry,
                };
                super::values::take_font_read();
                let mut hit = q.matches(&subject);
                if super::values::take_font_read() && self.fonts.is_some() {
                    let ctx = Ctx { font: self.font_parts(&level.style), root_font: self.root_parts(), ..ctx };
                    hit = q.matches(&super::container::Subject { ctx, ..subject });
                }
                found = (hit, super::container::take_read() || q.needs.any());
                if before {
                    super::container::note_read();
                }
                from = i;
                break;
            }
        }
        if found.1 {
            super::container::note_read();
        }
        for level in &mut self.levels.stack[from..] {
            if level.answers.insert(key, found).is_none() {
                crate::layout::meter::add(ANSWER);
            }
        }
        found.0
    }

    /// Puts an element with its style on the list of the ancestors.
    fn push_level(&mut self, node: NodeId, style: &Rc<ComputedStyle>) {
        let (mut cq, around) = self.levels.stack.last().map_or(((self.ctx.vw, self.ctx.vh), false), |l| (l.cq, l.sized));
        if let Some(size) = (style.container_type != ContainerType::Normal).then(|| self.containers.size(node)).flatten() {
            let vertical = crate::writing::Mode::of(style.writing_mode).is_vertical();
            let both = style.container_type == ContainerType::Size;
            if both || !vertical {
                cq.0 = size.width;
            }
            if both || vertical {
                cq.1 = size.height;
            }
        }
        (self.ctx.cqw, self.ctx.cqh) = cq;
        let sized = around || style.container_type != ContainerType::Normal;
        self.levels.stack.push(Level { node, style: style.clone(), cq, sized, answers: HashMap::new() });
    }

    /// Makes the list of the ancestors for a root of a partial pass.
    fn set_levels(&mut self, dom: &Dom, node: NodeId) {
        self.set_levels_with(dom, node, None);
    }

    /// The same, with the styles of the elements without a style slot (`hidden_style`) in `known`.
    fn set_levels_with(&mut self, dom: &Dom, node: NodeId, known: Option<&HashMap<NodeId, Rc<ComputedStyle>>>) {
        if !self.levels.on {
            return;
        }
        let parent = dom.flat_parent_element(node);
        if parent.is_some() && self.levels.stack.last().map(|l| l.node) == parent {
            return;
        }
        self.levels.stack.clear();
        let mut path: Vec<(NodeId, Rc<ComputedStyle>)> = Vec::new();
        let mut at = parent;
        while let Some(n) = at {
            path.extend(known.and_then(|k| k.get(&n)).or_else(|| dom.style(n)).map(|s| (n, s.clone())));
            at = dom.flat_parent_element(n);
        }
        for (n, style) in path.into_iter().rev() {
            self.push_level(n, &style);
        }
    }

    /// Matches a rule in an `@scope` rule. `None`: the rule does not match. Else the result is the number of steps
    /// from the element up to the nearest scoping root with which the selector matches.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn scoped_match(&mut self, rule: &Rule, scope: &Kept<Scope>, owner: Option<NodeId>, dom: &Dom, node: NodeId, pseudo: Option<Pseudo>, how: How) -> Option<u32> {
        // The element of the tree of the sheet that the rule is about.
        let (at, host) = match how {
            How::Document => (node, None),
            How::Tree(host, at) => (at, host),
            How::Host => (node, Some(node)),
        };
        let (roots, depth) = self.scope_roots.find(&mut self.matcher, dom, scope, owner, at, host);
        let hit = roots_of(&roots).find(|(root, _)| {
            self.matcher.set_scope(Some(*root));
            matches(&mut self.matcher, rule, dom, node, pseudo, how)
        });
        self.matcher.set_scope(None);
        hit.map(|(_, root)| depth - root)
    }

    /// Adds the declarations of the rules of other trees that match an element: `:host` of its shadow tree,
    /// `::slotted()` of the trees of its slots, and `::part()` of the trees around its tree. Also the rules of the
    /// shadow tree of the element.
    #[inline(never)]
    fn collect_scoped(&mut self, dom: &Dom, node: NodeId, pseudo: Option<Pseudo>, root: Option<NodeId>, matched: &mut Matched<'a>) {
        let scopes: &'a HashMap<NodeId, Rc<RuleSet>> = self.scopes;
        let doc: &'a RuleSet = self.rules;
        let host_of = |r: NodeId| dom.shadow_host(r);
        // The rules of the tree of the element.
        if let Some(set) = root.and_then(|r| scopes.get(&r)) {
            let mut candidates = std::mem::take(&mut self.scratch);
            set.candidates(dom, node, &mut candidates);
            self.add_matches(set, &candidates, dom, node, pseudo, true, How::Tree(root.and_then(host_of), node), 0, matched);
            self.scratch = candidates;
        }
        // `:host` in the shadow tree of the element.
        if let Some(set) = dom.shadow_root(node).and_then(|r| scopes.get(&r)) {
            self.add_matches(set, &set.host_rules, dom, node, pseudo, true, How::Host, HOST_RANK, matched);
        }
        // `::slotted()` in the tree of the slot of the element, and in the tree of the slot of that slot.
        let mut slot = dom.assigned_slot(node);
        let mut rank = -1;
        while let Some(s) = slot.filter(|_| rank >= -MAX_SCOPES) {
            let slot_root = dom.containing_shadow_root(s);
            if let Some(set) = slot_root.and_then(|r| scopes.get(&r)) {
                self.add_matches(set, &set.slotted_rules, dom, node, pseudo, true, How::Tree(slot_root.and_then(host_of), s), rank, matched);
            }
            slot = dom.assigned_slot(s);
            rank -= 1;
        }
        // `::part()` in the tree of the host, and in the trees further out while each host exports parts.
        if root.is_some() && dom.has_attr(node, "part") {
            let mut inner = root;
            let mut rank = 1;
            while let Some(host) = inner.and_then(host_of).filter(|_| rank <= MAX_SCOPES) {
                let outer = dom.containing_shadow_root(host);
                let set = match outer {
                    Some(o) => scopes.get(&o).map(|s| &**s),
                    None => Some(doc),
                };
                if let Some(set) = set {
                    self.add_matches(set, &set.part_rules, dom, node, pseudo, true, How::Tree(outer.and_then(host_of), host), rank, matched);
                }
                if !dom.has_attr(host, "exportparts") {
                    break;
                }
                inner = outer;
                rank += 1;
            }
        }
    }

    /// The declarations that apply to the element (or to its pseudo-element), in cascade order, with their keys.
    /// A declaration of a rule is a reference: the function does not copy it.
    fn collect(&mut self, dom: &Dom, node: NodeId, pseudo: Option<Pseudo>) -> Matched<'a> {
        let rules: &'a RuleSet = self.rules;
        // No pass changes the tree, so the list stays correct while the pass computes one element.
        let mut candidates = std::mem::take(&mut self.candidates);
        if candidates.node != Some(node) {
            // An SVG file has a limit for the work of its styles: no rule of a sheet matches after it.
            candidates.list.clear();
            if select::use_steps(1) {
                rules.candidates(dom, node, &mut candidates.list);
            }
            candidates.node = Some(node);
            candidates.pseudos = candidates.list.iter().filter_map(|&i| rules.rules[i as usize].pseudo).fold(0, |bits, p| bits | 1 << p as u32);
        }
        // Most pseudo-elements of most elements have no rule.
        if !self.shadow && pseudo.is_some_and(|p| candidates.pseudos & 1 << p as u32 == 0) {
            self.candidates = candidates;
            return Vec::new();
        }
        let mut matched = std::mem::take(&mut self.matched);
        // The shadow root of the tree of the element. The author rules of the document match only the elements
        // of the document tree.
        let root = if self.shadow { dom.containing_shadow_root(node) } else { None };
        self.tree = root;
        self.add_matches(rules, &candidates.list, dom, node, pseudo, root.is_none(), How::Document, 0, &mut matched);
        self.candidates = candidates;
        if self.shadow {
            self.collect_scoped(dom, node, pseudo, root, &mut matched);
        }
        if pseudo.is_none() {
            for d in presentational_hints(dom, node, &rules.device) {
                matched.push(((HINT, 0, 0, 0, 0, 0, 0), Found::Made(Box::new(d))));
            }
            if let Some(text) = crate::policy::style_text(dom, node) {
                select::use_steps(text.len() as u64 / 4);
                // The declarations of the attribute have no layer.
                for d in parse_style_attribute(text, self.quirks) {
                    let key = if d.important { (AUTHOR_IMPORTANT, 0, 1, 0, 0, 0, 0) } else { (AUTHOR, 0, 1, u32::MAX, 0, 0, 0) };
                    matched.push((key, Found::Made(Box::new(d))));
                }
            }
        }
        matched.sort_by_key(|(key, _)| *key);
        // Most documents have no function in their values.
        if super::functions::in_use() && (pseudo.is_none() || self.facts.as_ref().is_none_or(|f| f.0 != node)) {
            self.facts = Some((node, self.read_facts(dom, node)));
        }
        matched
    }

    /// What the functions in the values of an element read.
    #[inline(never)]
    fn read_facts(&mut self, dom: &Dom, node: NodeId) -> Facts<'a> {
        let (rules, scopes) = (self.rules, self.scopes);
        // The scope of the name of a function is a tree, as for the name of a counter style.
        let roots = if self.shadow { [dom.containing_shadow_root(node), dom.shadow_root(node)] } else { [None, None] };
        let functions = roots.into_iter().flatten().filter_map(|r| scopes.get(&r)).map(|s| &**s).chain([rules]).map(|s| &s.functions).filter(|f| !f.is_empty()).collect();
        let (index, count) = if super::math::has_sibling_functions() { self.sibling_place(dom, node) } else { (1, 1) };
        let place = super::math::Place { index, count, seed: rules.seed, node: u64::from(node.0) };
        let html = dom.element(node).is_some_and(|e| e.name.ns == html5ever::ns!(html));
        let mut facts = Facts::new(rules.device, functions, place, html);
        if let Some(e) = dom.element(node) {
            facts.read_attributes(&mut || e.attrs.iter().filter(|a| a.name.ns.is_empty()).map(|a| (&*a.name.local, &*a.value)));
        }
        facts
    }

    /// The index of an element in its parent, from 1, and the number of the elements there (CSS Values 5, section 8). The
    /// elements of a parent come in their order, so the walk to the last element of the parent is short.
    fn sibling_place(&mut self, dom: &Dom, node: NodeId) -> (u32, u32) {
        let Some(parent) = dom.parent(node) else { return (1, 1) };
        let known = self.siblings.get(&parent).copied();
        let (mut back, mut at) = (0, Some(node));
        let before = loop {
            match at {
                None => break 0,
                Some(n) if known.is_some_and(|k| k.0 == n) => break known.map_or(0, |k| k.1),
                Some(n) => {
                    back += u32::from(dom.is_element(n));
                    at = dom.prev_sibling(n);
                }
            }
        };
        let count = known.map_or_else(|| dom.children(parent).filter(|c| dom.is_element(*c)).count() as u32, |k| k.2);
        select::use_steps(u64::from(back) + if known.is_none() { u64::from(count) } else { 0 });
        self.siblings.insert(parent, (node, before + back, count));
        (before + back, count)
    }

    /// The last result of `read_facts`.
    fn facts(&self) -> Option<&Facts<'a>> {
        self.facts.as_ref().map(|f| &f.1)
    }

    /// Keeps the memory of a list of `collect` for the next element.
    fn recycle(&mut self, mut decls: Matched<'a>) {
        decls.clear();
        if decls.capacity() > self.matched.capacity() {
            self.matched = decls;
        }
    }

    /// Records the properties of a drawing that the last call of `compute` found (`InheritedStyle::declared`).
    fn note_declared(&self, dom: &Dom, node: NodeId, style: &mut ComputedStyle, parent: &ComputedStyle) {
        if self.declared.get() == 0 && style.inherited.declared == 0 || dom.element(node).is_none_or(|e| e.name.ns != html5ever::ns!(svg)) {
            return;
        }
        let declared = style.same_drawing(parent, self.declared.get());
        if style.inherited.declared != declared {
            style.inherited.declared = declared;
        }
    }

    /// The style of an element or of a pseudo-element from its declarations.
    fn compute(&self, decls: &[(Key, Found<Declaration>)], parent: &ComputedStyle, is_root: bool) -> ComputedStyle {
        self.compute_with(decls, parent, is_root, &[])
    }

    /// The style with the values that the effects of the element give to custom properties. In a `zoom`, the style comes
    /// from the style of the parent without the zoom, and then it gets its own zoom (`crate::zoom`).
    fn compute_with(&self, decls: &[(Key, Found<Declaration>)], parent: &ComputedStyle, is_root: bool, effects: &Effects) -> ComputedStyle {
        let around = parent.used_zoom();
        let bare;
        let plain = if around == 1.0 {
            parent
        } else {
            bare = parent.without_zoom();
            &bare
        };
        let mut style = ComputedStyle::inherit(plain);
        self.reads_parent.set(false);
        let propagates = self.compute_plain(&mut style, decls, plain, is_root, effects);
        style.reads_parent = self.reads_parent.get();
        style.share_svg();
        let zoom = style.zoom.used(around);
        if zoom != 1.0 {
            style.apply_zoom(zoom);
            if style.inherited == parent.inherited {
                // The styles share the group, as the styles without a zoom do.
                style.inherited = parent.inherited.clone();
            }
        }
        style.snap_lines(self.rules.device.device_pixel_ratio);
        // A decoration has the lengths of the box that made it, with the zoom of that box.
        style.decorate(propagates);
        style
    }

    /// Puts the declarations into a style that has only the inherited properties (`ComputedStyle::inherit`): without a
    /// zoom, and without the decorations. Returns true if the decorations of the parent apply to it.
    #[inline(never)]
    fn compute_plain(&self, style: &mut ComputedStyle, decls: &[(Key, Found<Declaration>)], parent: &ComputedStyle, is_root: bool, effects: &Effects) -> bool {
        // Step 1: the custom properties.
        let mut declared: HashMap<&str, &VarText> = HashMap::new();
        let mut names: Vec<&Text> = Vec::new();
        let custom = |i: usize| match &decls[i].1.decl {
            Decl::Custom(name, value) => Some((name, value)),
            _ => None,
        };
        let revert = |i: usize| {
            let value = custom(i)?.1.trim_ascii();
            if value.eq_ignore_ascii_case("revert") {
                Some(false)
            } else if value.eq_ignore_ascii_case("revert-layer") {
                Some(true)
            } else {
                None
            }
        };
        let mut rolls_back: Vec<usize> = Vec::new();
        for i in 0..decls.len() {
            let Some((name, value)) = custom(i) else { continue };
            if declared.insert(name, value).is_none() {
                names.push(name);
            }
            if revert(i).is_some() {
                rolls_back.push(i);
            }
        }
        if !rolls_back.is_empty() {
            // The indices of the declarations of each property: each rollback reads only the ones of its property.
            let mut places: HashMap<&str, Vec<usize>> = HashMap::new();
            for i in 0..decls.len() {
                if let Some((name, _)) = custom(i) {
                    places.entry(name).or_default().push(i);
                }
            }
            for list in places.values() {
                let Some((last, &i)) = list.iter().enumerate().next_back().filter(|(_, &i)| revert(i).is_some()) else { continue };
                // `revert` and `revert-layer` roll back to a declaration before; without one, the value inherits.
                let from = roll_back(last, |k| Some(decls[list[k]].0), |k| revert(list[k]), |_| true);
                let Some((name, _)) = custom(i) else { continue };
                match from.and_then(|k| custom(list[k])) {
                    Some((_, value)) => declared.insert(name, value),
                    None => declared.remove(&**name),
                };
            }
            names.retain(|name| declared.contains_key(&***name));
        }
        self.rules.registry.reset_own(&mut style.custom);
        let mut cycle = Cycle::default();
        if !declared.is_empty() || !effects.is_empty() {
            let others = style.custom.clone();
            let mut customs = Customs {
                declared,
                others: &others,
                parent: &parent.custom,
                registry: &self.rules.registry,
                ctx: self.ctx,
                held: HashSet::new(),
                effects,
                facts: self.facts(),
                units: false,
            };
            let functions = customs.has_functions();
            let values = |customs: &Customs| -> Kept<CustomMap> {
                let mut map = (*others).clone();
                let mut values = customs.values();
                for name in names.iter().copied().chain(effects.iter().map(|e| &e.0)) {
                    match values.remove(&**name) {
                        Some(Some(v)) => _ = map.insert(name.clone(), v),
                        Some(None) => _ = map.remove(&**name),
                        // The name is in the declarations and in the effects.
                        None => {}
                    }
                }
                let resets = names.iter().copied().chain(effects.iter().map(|e| &e.0)).any(|name| self.rules.registry.resets(name, map.get(&**name)));
                map.set_resets(resets);
                Kept::new(map)
            };
            if !self.rules.registry.is_empty() || functions {
                customs.ctx.dark = self.early_scheme(&customs, decls, parent, is_root, &values);
                if !is_root && !customs.with_units(registered::ROOT_FONT).is_empty() {
                    customs.ctx.root_font = self.root_parts();
                }
                cycle = self.font_units(&mut customs, decls, parent, is_root, functions, &values);
                customs.units = functions;
            }
            style.custom = values(&customs);
        }

        self.apply_declarations(style, decls, parent, is_root, None, cycle);

        // Step 5: the values that depend on other properties.
        match style.display {
            Display::WebkitBox | Display::WebkitInlineBox => old_flexible_box(style),
            _ => {}
        }
        let propagates = !(style.is_floating()
            || style.is_out_of_flow()
            || matches!(
                style.display,
                // The decorations of the base do not go to its annotation (CSS Ruby 1, section 4.4).
                Display::InlineBlock | Display::InlineTable | Display::InlineFlex | Display::InlineGrid | Display::RubyText | Display::RubyTextContainer
            ));
        // Each ruby box is isolated (CSS Ruby 1, section 3.5).
        if style.display == Display::Ruby || style.display.is_ruby_internal() {
            style.unicode_bidi = match style.unicode_bidi {
                UnicodeBidi::Normal | UnicodeBidi::Embed => UnicodeBidi::Isolate,
                UnicodeBidi::BidiOverride => UnicodeBidi::IsolateOverride,
                other => other,
            };
        }
        if style.is_out_of_flow() {
            style.float = Float::None;
        }
        if style.inherited.font.alternates.has_functions() {
            self.find_alternates(style, parent);
        }
        style.opacity = style.opacity.clamp(0.0, 1.0);
        propagates
    }

    /// Gives the functions of `font-variant-alternates` the features of the `@font-feature-values` rules. The first family
    /// of the list that has a rule gives them: the page does not know the font that the host selects.
    #[inline(never)]
    fn find_alternates(&self, style: &mut ComputedStyle, parent: &ComputedStyle) {
        let alternates = &style.inherited.font.alternates;
        if alternates.features.is_some() && style.font_family == parent.font_family {
            return;
        }
        let Some(names) = alternates.names.clone() else { return };
        let sets = self.tree.and_then(|r| self.scopes.get(&r)).map(|s| &**s).into_iter().chain([self.rules]);
        let found = sets.flat_map(|set| style.font_family.iter().map(move |f| (&set.feature_values, f))).find(|(values, family)| values.has(family));
        let features = found.map_or(Vec::new(), |(values, family)| values.features(family, &names));
        if alternates.features.as_deref() != Some(&*features) {
            style.inherited.font.alternates.features = Some(features.into());
        }
    }

    /// The used color scheme of the element is dark: a registered custom property with a color needs it before the
    /// other properties.
    #[inline(never)]
    fn early_scheme(
        &self,
        customs: &Customs,
        decls: &[(Key, Found<Declaration>)],
        parent: &ComputedStyle,
        is_root: bool,
        values: &dyn Fn(&Customs) -> Kept<CustomMap>,
    ) -> bool {
        let schemes: Vec<(Key, Found<Declaration>)> = decls
            .iter()
            .filter(|(_, d)| match &d.decl {
                Decl::Longhand(p, _) => *p == Prop::ColorScheme,
                Decl::WithVar(n, ..) => n == "color-scheme" || n == "all",
                Decl::All(_) => true,
                Decl::Custom(..) => false,
            })
            .cloned()
            .collect();
        if schemes.is_empty() && !is_root {
            return parent.inherited.dark;
        }
        let mut style = ComputedStyle::inherit(parent);
        if schemes.iter().any(|(_, d)| matches!(d.decl, Decl::WithVar(..))) {
            style.custom = values(customs);
        }
        self.apply_declarations(&mut style, &schemes, parent, is_root, None, Cycle::default());
        style.inherited.dark
    }

    /// Gives the custom properties the units of the font of the element. A registered property with a length in `em` needs
    /// the font size, which can need other custom properties. The two in a cycle are not valid
    /// (CSS Properties and Values API, section 2.5). `values` makes the map of the values.
    #[inline(never)]
    fn font_units<'d>(
        &self,
        customs: &mut Customs<'d>,
        decls: &[(Key, Found<Declaration>)],
        parent: &ComputedStyle,
        is_root: bool,
        functions: bool,
        values: &dyn Fn(&Customs) -> Kept<CustomMap>,
    ) -> Cycle {
        // The registered properties with a text that has a unit of the font, also through `var()`.
        let all = customs.with_units(registered::FONT | if is_root { registered::ROOT_FONT } else { 0 });
        // A function can give a unit that its text does not have.
        if all.is_empty() && !functions {
            return Cycle::default();
        }
        // The text with `var()` that gives a property its value, and the properties of `list` that it reads.
        let reads = |customs: &Customs<'d>, prop: Prop, name: &str, list: &HashSet<&'d str>| -> HashSet<&'d str> {
            let last = decls.iter().rev().find(|(_, d)| match &d.decl {
                Decl::Longhand(p, _) => *p == prop,
                Decl::WithVar(n, ..) => n == name || n == "font" || n == "all",
                Decl::All(_) => true,
                Decl::Custom(..) => false,
            });
            match last.map(|(_, d)| &d.decl) {
                Some(Decl::WithVar(_, text, _)) => customs.read_by(text).intersection(list).copied().collect(),
                _ => HashSet::new(),
            }
        };
        let fonts: Vec<(Key, Found<Declaration>)> = decls
            .iter()
            .filter(|(_, d)| match &d.decl {
                Decl::Longhand(p, _) => matches!(p, Prop::FontSize | Prop::LineHeight | Prop::FontFamily | Prop::FontWeight | Prop::FontStyle),
                Decl::WithVar(n, ..) => matches!(&**n, "font" | "font-size" | "line-height" | "font-family" | "font-weight" | "font-style" | "all"),
                Decl::All(_) => true,
                Decl::Custom(..) => false,
            })
            .cloned()
            .collect();
        let font_style = |customs: &Customs, cycle: Cycle| {
            let mut style = ComputedStyle::inherit(parent);
            style.custom = values(customs);
            self.apply_declarations(&mut style, &fonts, parent, is_root, None, cycle);
            style
        };
        // First the font size, without the properties that need it. Then the line height, without the properties that
        // need that.
        let mut cycle = Cycle::default();
        customs.held = all.clone();
        let mut stuck = reads(customs, Prop::FontSize, "font-size", &all);
        cycle.size = !stuck.is_empty();
        let size = font_style(customs, cycle).font_size;
        customs.ctx.em = size;
        if is_root {
            customs.ctx.rem = size;
        }
        customs.held = customs.with_units(registered::LINE);
        let lines = reads(customs, Prop::LineHeight, "line-height", &customs.held);
        cycle.line = !lines.is_empty();
        customs.held.extend(&stuck);
        let style = font_style(customs, cycle);
        customs.ctx.lh = line_height(&style);
        customs.ctx.font = self.font_parts(&style);
        if is_root {
            customs.ctx.rlh = customs.ctx.lh;
            customs.ctx.root_font = customs.ctx.font;
        }
        stuck.extend(lines);
        customs.held = stuck;
        cycle
    }

    /// Applies the declarations that are not custom properties to a style, in order. `style` has its custom
    /// properties. `props` gets the longhands that the declarations set.
    fn apply_declarations<D: Cascaded>(&self, style: &mut ComputedStyle, decls: &[D], parent: &ComputedStyle, is_root: bool, props: Option<&mut Vec<Prop>>, cycle: Cycle) {
        // Step 2: the declarations with `var()` become longhands. Each longhand has the index of its declaration.
        // A longhand of a flow-relative name (`margin-inline-start`) is the longhand for `horizontal-tb` and
        // `ltr`: step 4 puts the physical longhand in its place.
        let mut longhands: Vec<Longhand> = Vec::with_capacity(decls.len());
        // The font size of the element is not known here: a typed value keeps its relative units.
        let env_ctx = Ctx { em: parent.font_size, lh: line_height(parent), dark: parent.inherited.dark, ..self.ctx };
        let env = Env { facts: self.facts(), registry: &self.rules.registry, ctx: &env_ctx, parent: &parent.custom, units: false, calls: Cell::new(0), locals: Cell::new(0) };
        let place = env.facts.map(|f| f.place).unwrap_or_default();
        let mut alls: Vec<AllAt> = Vec::new();
        for (i, d) in decls.iter().enumerate() {
            let (from, logical) = (i as u32, d.declaration().logical);
            let made = |prop: Prop, value: PValue| Longhand { prop, logical, from, value: Found::Made(Box::new(value)) };
            match &d.declaration().decl {
                Decl::Longhand(p, v) => longhands.push(Longhand { prop: *p, logical, from, value: Found::Sheet(v) }),
                Decl::All(value) => alls.push(AllAt { at: longhands.len(), from, value: value.clone() }),
                Decl::WithVar(name, text, _) if name == "all" => {
                    let value = substitute_for_parser(text, &style.custom, &env).and_then(|t| super::properties::parse_all(&t));
                    alls.push(AllAt { at: longhands.len(), from, value: value.unwrap_or(PValue::Unset) });
                }
                Decl::WithVar(name, text, base) => {
                    let mut out = Vec::new();
                    let stuck = match &**name {
                        "font" => cycle.size || cycle.line,
                        "font-size" => cycle.size,
                        "line-height" => cycle.line,
                        _ => false,
                    };
                    let ok = !stuck && substitute_for_parser(text, &style.custom, &env)
                        .is_some_and(|t| super::math::with_element(name, Some(place), || parse_property_text(name, &t, &mut out).is_ok()).0);
                    if ok {
                        if let Some(base) = base {
                            for (_, value) in &mut out {
                                if let PValue::Value(v) = value {
                                    v.resolve_urls(base);
                                }
                            }
                        }
                        longhands.extend(out.into_iter().map(|(p, v)| made(p, v)));
                    } else {
                        // The declaration is not valid at computed-value time: the properties behave as `unset`.
                        let props = super::properties::shorthand(name)
                            .unwrap_or_else(|| Prop::from_name(name).into_iter().collect());
                        longhands.extend(props.into_iter().map(|p| made(p, PValue::Unset)));
                    }
                }
                Decl::Custom(..) => {}
            }
        }
        // The rollback of the properties that step 3 reads. The rollback of the other properties is after the
        // change of the flow-relative longhands: a `revert` of `margin-left` finds a declaration of
        // `margin-inline-start` only if that is the left side for the element.
        let first = |p: Prop| matches!(p, Prop::FontSize | Prop::FontWeight | Prop::Direction | Prop::WritingMode | Prop::ColorScheme);
        let mut lower = Vec::new();
        let by_all = alls.last().is_some_and(|a| by_author(decls[a.from as usize].key()) && !matches!(a.value, PValue::Revert | PValue::RevertLayer));
        let initial = !alls.is_empty() && self.apply_all(style, &mut longhands, alls, &mut lower, parent, |i| decls[i as usize].key().copied());
        // Most elements have none of these declarations, and then the steps for them have no work.
        let (mut reverts, mut some_first, mut some_line) = (false, false, false);
        for l in &longhands {
            reverts |= matches!(*l.value, PValue::Revert | PValue::RevertLayer);
            some_first |= first(l.prop);
            some_line |= l.prop == Prop::LineHeight;
        }
        let key = |l: &Longhand| decls.get(l.from as usize).and_then(|d| d.key().copied());
        if reverts {
            roll_back_longhands(&mut longhands, &lower, key, first);
        }

        // Step 3: the font size, the font weight, the direction, the writing mode, and the color scheme first.
        // Other lengths in `em` need the font size, the flow-relative longhands need the direction and the writing
        // mode, and the colors need the color scheme.
        let mut ctx = self.ctx;
        (ctx.em, ctx.lh) = (parent.font_size, line_height(parent));
        ctx.vertical = crate::writing::Mode::of(style.writing_mode).is_vertical();
        if is_root {
            ctx.rem = self.initial.font_size;
            ctx.rlh = ctx.rem * NORMAL_LINE_HEIGHT;
        }
        let early = |style: &mut ComputedStyle, ctx: &Ctx| {
            for l in if some_first { &longhands[..] } else { &[] } {
                match (&l.prop, &*l.value) {
                    (Prop::FontSize, PValue::Value(sv)) => {
                        style.font_size = font_size(sv, parent.font_size, ctx)
                    }
                    (Prop::FontWeight, PValue::Value(Sv::Kw(k))) if k == "bolder" => {
                        style.font_weight = bolder(parent.font_weight)
                    }
                    (Prop::FontWeight, PValue::Value(Sv::Kw(k))) if k == "lighter" => {
                        style.font_weight = lighter(parent.font_weight)
                    }
                    (Prop::FontSize | Prop::FontWeight | Prop::Direction | Prop::WritingMode | Prop::ColorScheme, v) => {
                        self.apply(style, l.prop, v, parent, ctx)
                    }
                    _ => {}
                }
            }
        };
        take_font_read();
        early(style, &ctx);
        // A value reads the metrics of a font: the properties get their values again, with the metrics. Most elements
        // have no such value, and then nothing asks the host.
        if take_font_read() && self.fonts.is_some() {
            let font = self.font_parts(parent);
            early(style, &Ctx { font, root_font: if is_root { font } else { self.root_parts() }, ..ctx });
        }
        // Most elements have the color scheme of their parent, and they share its group.
        if is_root || style.inherited.color_scheme != parent.inherited.color_scheme {
            let device = &self.rules.device;
            let dark = style.inherited.color_scheme.is_dark(device.schemes, device.color_scheme == ColorScheme::Dark);
            if style.inherited.dark != dark {
                style.inherited.dark = dark;
                if is_root {
                    style.color = canvas_text(dark);
                }
            }
        }
        ctx.dark = style.inherited.dark;
        // A ratio of the host out of this range has no sense, and the layout multiplies and divides by this number.
        let pixels = self.rules.device.device_pixel_ratio.clamp(0.1, 100.0);
        if is_root && style.inherited.pixels != pixels {
            style.inherited.pixels = pixels;
        }
        // The flow-relative longhands, for the writing mode and the direction of the element.
        let mode = crate::writing::Mode::of(style.writing_mode);
        ctx.vertical = mode.is_vertical();
        if style.direction == crate::style::Direction::Rtl || mode.is_vertical() {
            for l in longhands.iter_mut().filter(|l| l.logical) {
                l.prop = l.prop.physical(mode, style.direction);
            }
        }

        if reverts {
            roll_back_longhands(&mut longhands, &lower, key, |p| !first(p));
        }
        // `all: initial` is a declaration of each property of a drawing.
        let mut declared = if initial { Prop::ALL.iter().fold(0, |bits, p| bits | if all_sets(*p) { p.drawing_bit() } else { 0 }) } else { 0 };
        for l in &longhands {
            let bit = l.prop.drawing_bit();
            declared = if matches!(*l.value, PValue::Value(_) | PValue::Initial) { declared | bit } else { declared & !bit };
        }
        self.declared.set(declared);

        // Step 4: the other properties in cascade order.
        ctx.em = style.font_size;
        if is_root {
            ctx.rem = style.font_size;
        }
        let late = |style: &mut ComputedStyle, mut ctx: Ctx| {
            // The line height is before the lengths in `lh`.
            if some_line {
                for l in longhands.iter().filter(|l| l.prop == Prop::LineHeight) {
                    self.apply(style, l.prop, &l.value, parent, &ctx);
                }
            }
            ctx.lh = line_height(style);
            if is_root {
                ctx.rlh = ctx.lh;
            }
            for l in &longhands {
                if !matches!(l.prop, Prop::FontSize | Prop::FontWeight | Prop::LineHeight) {
                    self.apply(style, l.prop, &l.value, parent, &ctx);
                }
            }
        };
        late(style, ctx);
        if take_font_read() && self.fonts.is_some() {
            // The style has its font now.
            let font = self.font_parts(style);
            late(style, Ctx { font, root_font: if is_root { font } else { self.root_parts() }, ..ctx });
        }
        // An inline box with another writing mode than its parent is an inline-block (CSS Writing Modes 4,
        // section 3.2).
        if style.display == Display::Inline && crate::writing::Mode::of(parent.writing_mode) != mode {
            style.display = Display::InlineBlock;
        }
        if style.appearance != Appearance::None && decls.first().is_some_and(|d| d.key().is_some()) {
            style.authored = authored(&longhands, by_all, key);
        }
        if let Some(props) = props {
            props.extend(longhands.iter().map(|l| l.prop));
        }
    }

    /// Applies the shorthand `all` (CSS Cascade 5, section 3.2) without a longhand for each property. The last `all`
    /// sets the start values in `style`, which has the values of `unset` now, and the longhands before it go away. A
    /// `revert` or a `revert-layer` keeps the longhands below its bound (`rollback_bound`). A longhand that rolls back
    /// needs the full list of its property, so the last `all` becomes a longhand for that property only, and `lower` gets
    /// the last `all` of each layer.
    /// Returns true if the start values are the initial ones.
    #[inline(never)]
    fn apply_all(&self, style: &mut ComputedStyle, longhands: &mut Vec<Longhand>, mut alls: Vec<AllAt>, lower: &mut Vec<LowerAll>, parent: &ComputedStyle, key: impl Fn(u32) -> Option<Key>) -> bool {
        let mut rolls: Vec<Prop> = Vec::new();
        for l in longhands.iter().filter(|l| matches!(*l.value, PValue::Revert | PValue::RevertLayer) && all_sets(l.prop)) {
            if !rolls.contains(&l.prop) {
                // A flow-relative name is the name of each side until the writing mode is known.
                rolls.extend(super::properties::group_of(l.prop).unwrap_or(&[l.prop]));
            }
        }
        if !rolls.is_empty() {
            for all in &alls {
                let Some(layer) = key(all.from).map(|k| layer_key(&k)) else { continue };
                lower.pop_if(|l| l.layer == layer);
                let solid = if all.value == PValue::RevertLayer && layer.0 == AUTHOR { lower.last().map_or(0, |l| l.solid) } else { lower.len() };
                lower.push(LowerAll { from: all.from, layer, value: all.value.clone(), solid });
            }
        }
        let mut last = true;
        // The start values, and the bound of the last `revert`.
        let mut start = None;
        let mut bound: Option<(LayerKey, Option<LayerKey>)> = None;
        let mut kept: Vec<Longhand> = Vec::new();
        let applies = |start: &Option<PValue>, bound: &Option<(LayerKey, Option<LayerKey>)>, from: u32| {
            start.is_none() && bound.is_none_or(|(below, skip)| key(from).is_some_and(|k| layer_key(&k) < below && Some(layer_key(&k)) != skip))
        };
        for (i, l) in std::mem::take(longhands).into_iter().enumerate().rev().map(|(i, l)| (i, Some(l))).chain([(0, None)]) {
            // The `all` declarations after this longhand. The last item of the loop is for the ones before all longhands.
            while let Some(all) = alls.pop_if(|a| a.at > i || l.is_none()) {
                if std::mem::replace(&mut last, false) {
                    kept.extend(rolls.iter().map(|p| Longhand { prop: *p, logical: false, from: all.from, value: Found::Made(Box::new(all.value.clone())) }));
                }
                if applies(&start, &bound, all.from) {
                    match (&all.value, key(all.from)) {
                        (PValue::Revert | PValue::RevertLayer, Some(k)) => bound = Some(rollback_bound(&k, all.value == PValue::RevertLayer)),
                        _ => start = Some(all.value),
                    }
                }
            }
            if let Some(l) = l.filter(|l| !all_sets(l.prop) || rolls.contains(&l.prop) || applies(&start, &bound, l.from)) {
                kept.push(l);
            }
        }
        let ctx = self.ctx;
        let initial = start == Some(PValue::Initial);
        match start {
            Some(PValue::Initial) => {
                // The used color scheme gives the initial color, so `color` is a longhand. A `color` that rolls back
                // has the longhand of the last `all`: this one is not in a layer.
                if !rolls.contains(&Prop::Color) {
                    kept.push(Longhand { prop: Prop::Color, logical: false, from: 0, value: Found::Sheet(&PValue::Initial) });
                }
                for p in Prop::ALL.iter().filter(|p| p.inherited() && all_sets(**p) && **p != Prop::Color) {
                    self.apply(style, *p, &PValue::Initial, parent, &ctx);
                }
            }
            Some(PValue::Inherit) => {
                for p in Prop::ALL.iter().filter(|p| !p.inherited() && all_sets(**p)) {
                    self.apply(style, *p, &PValue::Inherit, parent, &ctx);
                }
            }
            // The style has these values.
            _ => {}
        }
        kept.reverse();
        *longhands = kept;
        initial
    }

    fn apply(
        &self,
        style: &mut ComputedStyle,
        p: Prop,
        v: &PValue,
        parent: &ComputedStyle,
        ctx: &Ctx,
    ) {
        if p == Prop::Color {
            // `color` has two fields: the sRGB color, and the color with its color space. Most colors have no
            // color space: the style shares the group of its parent then.
            let set_wide = |style: &mut ComputedStyle, wide| {
                if style.inherited.color_wide != wide {
                    style.inherited.color_wide = wide;
                }
            };
            let from = match v {
                PValue::Value(Sv::Color(c)) => {
                    // `currentColor` in the value of `color` is the inherited color.
                    let c = c.in_scheme(ctx.dark);
                    let wide = match &c {
                        CssColor::Current => parent.inherited.color_wide,
                        CssColor::Rgba(_) => None,
                        CssColor::Abs(c) => Some(*c),
                        CssColor::Expr(node) => Some(node.eval(parent.inherited.color_wide.unwrap_or(parent.color.into()))),
                    };
                    style.color = c.resolve(parent.color);
                    set_wide(style, wide);
                    return;
                }
                // `BODY_COLOR`.
                PValue::Value(_) => self.body.as_deref().unwrap_or(parent),
                PValue::Initial => {
                    style.color = canvas_text(ctx.dark);
                    return set_wide(style, None);
                }
                PValue::Inherit | PValue::Unset | PValue::Revert | PValue::RevertLayer => parent,
            };
            style.color = from.color;
            set_wide(style, from.inherited.color_wide);
            return;
        }
        // `vertical-align` sets `baseline-source` too, as in Chrome.
        if p == Prop::VerticalAlign && style.baseline_source != BaselineSource::Auto {
            style.baseline_source = BaselineSource::Auto;
        }
        style.quirk.declare(p, match v {
            PValue::Value(sv) => matches!(sv, Sv::Len(Len::Qem(_))),
            PValue::Inherit => parent.quirk.has(p),
            _ => false,
        });
        match v {
            PValue::Value(sv) => p.apply(style, sv, ctx),
            PValue::Inherit => {
                self.reads_parent.set(self.reads_parent.get() || !p.inherited());
                p.copy(style, parent)
            }
            PValue::Initial => p.copy(style, &self.initial),
            // `revert` and `revert-layer` remain only where the cascade has nothing to roll back to, and in a
            // keyframe: there they act as `unset`.
            PValue::Unset | PValue::Revert | PValue::RevertLayer => {
                if p.inherited() {
                    p.copy(style, parent)
                } else {
                    p.copy(style, &self.initial)
                }
            }
        }
    }
}

/// The properties with an `!important` declaration, for the effects of the element with this style.
fn important(decls: &[(Key, Found<Declaration>)], style: &ComputedStyle) -> Option<Box<Important>> {
    let mut list = decls.iter().map(|(_, d)| &**d).filter(|d| d.important).peekable();
    list.peek()?;
    let mut out = Important::default();
    for d in list {
        match &d.decl {
            Decl::Custom(name, _) => out.customs.push(name.clone()),
            Decl::All(_) => out.all = true,
            Decl::WithVar(name, ..) if name == "all" => out.all = true,
            _ => out.props.extend(longhands_of(d, style)),
        }
    }
    Some(Box::new(out))
}

/// The system color `CanvasText`: the initial value of `color`.
fn canvas_text(dark: bool) -> Color {
    if dark { Color::WHITE } else { Color::BLACK }
}

impl KeyframeSource for Cx<'_> {
    fn keyframes(&self, name: &str) -> Option<&Keyframes> {
        // The rules of the tree of the element come first, then the rules of its shadow tree (for a name in a
        // rule with `:host`), then the rules of the document.
        if let Some((tree, own)) = self.scope {
            for root in [tree, own].into_iter().flatten() {
                if let Some((_, k)) = self.scopes.get(&root).and_then(|set| set.keyframes.get(name)) {
                    return Some(k);
                }
            }
        }
        self.rules.keyframes.get(name).map(|(_, k)| &**k)
    }

    fn keyframe_style(&self, decls: &[Declaration], base: &ComputedStyle, parent: &ComputedStyle) -> (ComputedStyle, Vec<Prop>) {
        let mut props = Vec::new();
        let zoom = base.used_zoom();
        if zoom == 1.0 && parent.used_zoom() == 1.0 {
            let mut style = base.clone();
            self.apply_declarations(&mut style, decls, parent, false, Some(&mut props), Cycle::default());
            return (style, props);
        }
        let mut style = base.without_zoom();
        self.apply_declarations(&mut style, decls, &parent.without_zoom(), false, Some(&mut props), Cycle::default());
        style.apply_zoom(zoom);
        (style, props)
    }

    fn keyframe_custom(&self, decls: &[Declaration], base: &ComputedStyle, parent: &ComputedStyle) -> Vec<(Text, CustomValue)> {
        let declared = decls.iter().filter_map(|d| match &d.decl {
            Decl::Custom(name, value) => Some((&**name, value)),
            _ => None,
        });
        let mut ctx = self.ctx;
        // A computed value of a custom property has no zoom.
        (ctx.em, ctx.lh) = root_units(base);
        ctx.dark = base.inherited.dark;
        if !self.rules.registry.is_empty() {
            (ctx.font, ctx.root_font) = (self.font_parts(base), self.root_parts());
        }
        let customs = Customs { declared: declared.collect(), others: &base.custom, parent: &parent.custom, registry: &self.rules.registry, ctx, held: HashSet::new(), effects: &[], facts: self.facts(), units: true };
        let mut values: Vec<(&str, Option<Text>)> = customs.values().into_iter().collect();
        values.sort_unstable_by_key(|(name, _)| *name);
        values.into_iter().map(|(name, text)| (Text::from(name), self.custom_value(name, text))).collect()
    }

    fn custom_value(&self, name: &str, text: Option<Text>) -> CustomValue {
        // An animation holds the value, so the size of the text has the limit of the text that a pass makes.
        let value = text.as_ref().filter(|t| t.len() <= crate::layout::meter::text_room()).and_then(|text| self.rules.registry.get(name)?.def.syntax.value(&super::functions::without_marks(text), &self.ctx));
        CustomValue { text, value: value.map(Kept::new) }
    }

    fn is_registered(&self, name: &str) -> bool {
        self.rules.registry.get(name).is_some()
    }
}

/// Replaces each `revert` and `revert-layer` that is the last value of its longhand with the value that the
/// cascade rolls back to (`roll_back`), or with `unset` if no value remains, for the longhands that `wanted`
/// names. `alls` has the declarations of `all`: each of them has a value for each property. `key` gives the key of the
/// declaration of a longhand; a declaration of a keyframe has none, and there the keyword stays (`Cx::apply`).
fn roll_back_longhands(longhands: &mut [Longhand], alls: &[LowerAll], key_of: impl Fn(&Longhand) -> Option<Key>, wanted: impl Fn(Prop) -> bool) {
    // The places of each property: each rollback reads only the ones of its property.
    let mut places: HashMap<Prop, Vec<usize>> = HashMap::new();
    for (i, l) in longhands.iter().enumerate() {
        if wanted(l.prop) {
            places.entry(l.prop).or_default().push(i);
        }
    }
    for (p, mut list) in places {
        let Some(i) = list.pop() else { continue };
        let Some(key) = key_of(&longhands[i]).filter(|_| matches!(*longhands[i].value, PValue::Revert | PValue::RevertLayer)) else { continue };
        let alls = if super::properties::all_sets(p) { alls } else { &[] };
        // Each step goes back: to a longhand before, or to an `all` before.
        let mut at = Some((layer_key(&key), longhands[i].value.clone()));
        // The declaration of the value. Without a value, no declaration.
        let mut source = u32::MAX;
        while let Some((layer, value)) = at.take_if(|(_, v)| matches!(**v, PValue::Revert | PValue::RevertLayer)) {
            source = u32::MAX;
            let (bound, skip) = rollback_bound(&(layer.0, layer.1, layer.2, layer.3, 0, 0, 0), *value == PValue::RevertLayer);
            let below = |layer: LayerKey| layer < bound && Some(layer) != skip;
            let layer_of = |i: usize| key_of(&longhands[i]).map(|k| layer_key(&k));
            while list.pop_if(|i| !layer_of(*i).is_some_and(below)).is_some() {}
            let own = list.last().map(|i| longhands[*i].from);
            // The last `all` below the bound.
            let mut all = alls.partition_point(|a| a.layer < bound).checked_sub(1);
            if all.is_some_and(|k| !below(alls[k].layer)) {
                all = all.and_then(|k| k.checked_sub(1));
            }
            if let Some(k) = all.filter(|k| own.is_none_or(|from| alls[*k].from > from)) {
                // The items of `alls` with `revert-layer` after the longhand go down one by one: only the last one has an effect.
                let first = own.map_or(0, |from| alls.partition_point(|a| a.from < from));
                let a = &alls[alls[k].solid.max(first)];
                at = Some((a.layer, Found::Made(Box::new(a.value.clone()))));
                source = a.from;
            } else if let Some(i) = list.pop() {
                source = longhands[i].from;
                at = layer_of(i).map(|layer| (layer, longhands[i].value.clone()));
            }
        }
        longhands[i].value = at.map_or(Found::Sheet(&PValue::Unset), |(_, value)| value);
        longhands[i].from = source;
    }
}

/// The properties that take the look of the engine away from a control if the author sets them, as in Chrome, and
/// the bit of `ComputedStyle::authored` for each. `background-repeat` is not one of them.
const LOOK: [(Prop, u8); 28] = {
    use Prop::*;
    const B: u8 = AUTHORED_BOX;
    [
        (BackgroundColor, B), (BackgroundImage, B), (BackgroundSize, B), (BackgroundPositionX, B), (BackgroundPositionY, B),
        (BackgroundOrigin, B), (BackgroundClip, B), (BackgroundAttachment, B),
        (BorderTopColor, B), (BorderRightColor, B), (BorderBottomColor, B), (BorderLeftColor, B),
        (BorderTopStyle, B), (BorderRightStyle, B), (BorderBottomStyle, B), (BorderLeftStyle, B),
        (BorderTopWidth, B), (BorderRightWidth, B), (BorderBottomWidth, B), (BorderLeftWidth, B),
        (BorderTopLeftRadius, B), (BorderTopRightRadius, B), (BorderBottomRightRadius, B), (BorderBottomLeftRadius, B),
        (BorderImageSource, B), (BorderImageSlice, B), (BorderImageWidth, B), (BoxShadow, AUTHORED_SHADOW),
    ]
};

fn by_author(key: Option<&Key>) -> bool {
    key.is_some_and(|k| (AUTHOR..UA_IMPORTANT).contains(&k.0))
}

/// The value of `ComputedStyle::authored`: which parts of the look of a control come from the author. `by_all`: an `all`
/// of the author set the properties that have no longhand.
fn authored(longhands: &[Longhand], by_all: bool, key: impl Fn(&Longhand) -> Option<Key>) -> u8 {
    let (mut seen, mut bits) = (0u32, 0);
    for l in longhands.iter().rev() {
        let Some(i) = LOOK.iter().position(|(p, _)| *p == l.prop) else { continue };
        if seen & (1 << i) == 0 {
            seen |= 1 << i;
            if by_author(key(l).as_ref()) {
                bits |= LOOK[i].1;
            }
        }
    }
    if by_all && seen.count_ones() < LOOK.len() as u32 { bits | AUTHORED_BOX } else { bits }
}

/// The properties that the look of a control decides, also against the author. The line of a drop-down list has the normal
/// height. A check box and a radio button have no padding and no border.
fn fix_control(dom: &Dom, node: NodeId, s: &mut ComputedStyle) {
    if dom.is_html(node, "select") {
        if !crate::forms::is_list_box(dom, node) {
            s.line_height = LineHeight::Normal;
        }
        return;
    }
    if !dom.is_html(node, "input") {
        return;
    }
    let is = |name: &str| dom.attr(node, "type").is_some_and(|t| t.eq_ignore_ascii_case(name));
    let radio = is("radio");
    if !radio && !is("checkbox") {
        return;
    }
    let zero = LP::px(0.0);
    (s.padding_top, s.padding_right, s.padding_bottom, s.padding_left) = (zero.clone(), zero.clone(), zero.clone(), zero);
    for side in [&mut s.border_top_style, &mut s.border_right_style, &mut s.border_bottom_style, &mut s.border_left_style] {
        *side = crate::style::BorderStyle::None;
    }
    let radius = if radio { LP::percent(0.5) } else { LP::px(0.0) };
    let radius = [radius.clone(), radius];
    if [&s.border_top_left_radius, &s.border_top_right_radius, &s.border_bottom_right_radius, &s.border_bottom_left_radius].into_iter().any(|r| *r != radius) {
        let rare = &mut *s.rare;
        for corner in [&mut rare.border_top_left_radius, &mut rare.border_top_right_radius, &mut rare.border_bottom_right_radius, &mut rare.border_bottom_left_radius] {
            *corner = radius.clone();
        }
    }
}

/// The values of the `font` attribute of the 2D context of a canvas: the style of `parent` with the font
/// properties of the text. `None`: the text is not a value of the `font` property, or it has a keyword that all
/// properties have (`inherit`, for example). The line height does not apply to a canvas.
pub(crate) fn canvas_font(text: &str, parent: &ComputedStyle, mut ctx: Ctx) -> Option<ComputedStyle> {
    // A keyword that all properties have is not a value of the attribute, also in the place of a family.
    let mut input = cssparser::ParserInput::new(text);
    let mut parser = cssparser::Parser::new(&mut input);
    while let Ok(token) = parser.next() {
        if let cssparser::Token::Ident(word) = token {
            if ["inherit", "initial", "unset", "revert", "revert-layer", "default"].iter().any(|k| word.eq_ignore_ascii_case(k)) {
                return None;
            }
        }
    }
    let decls = super::sheet::parse_declaration("font", text, false)?;
    let mut style = ComputedStyle::inherit(parent);
    ctx.em = parent.font_size;
    for d in &decls {
        let Decl::Longhand(p, PValue::Value(sv)) = &d.decl else { return None };
        if d.important {
            return None;
        }
        match (p, sv) {
            (Prop::FontSize, sv) => style.font_size = font_size(sv, parent.font_size, &ctx),
            (Prop::FontWeight, Sv::Kw(k)) if k == "bolder" => style.font_weight = bolder(parent.font_weight),
            (Prop::FontWeight, Sv::Kw(k)) if k == "lighter" => style.font_weight = lighter(parent.font_weight),
            (Prop::LineHeight, _) => {}
            _ => p.apply(&mut style, sv, &ctx),
        }
    }
    Some(style)
}

/// A length of the 2D context of a canvas (`letterSpacing`, `wordSpacing`) in pixels.
pub(crate) fn canvas_length(text: &str, ctx: &Ctx) -> Option<f32> {
    let mut input = cssparser::ParserInput::new(text);
    let mut parser = cssparser::Parser::new(&mut input);
    let len = super::values::parse_len(&mut parser, false).ok()?;
    parser.expect_exhausted().ok()?;
    Some(len.to_px(ctx, 0.0)).filter(|v| v.is_finite())
}

/// The font size and the line height of a style without its zoom, for the units `rem` and `rlh`.
fn root_units(style: &ComputedStyle) -> (f32, f32) {
    (style.rem(), line_height(style) / style.used_zoom())
}

/// The line height for the unit `lh`.
fn line_height(style: &ComputedStyle) -> f32 {
    style.line_height_px(style.font_size * NORMAL_LINE_HEIGHT)
}

pub(crate) fn bolder(parent: u16) -> u16 {
    match parent {
        0..=349 => 400,
        350..=549 => 700,
        _ => 900,
    }
}

pub(crate) fn lighter(parent: u16) -> u16 {
    match parent {
        0..=549 => 100,
        550..=749 => 400,
        _ => 700,
    }
}

fn font_size(sv: &Sv, parent: f32, ctx: &Ctx) -> f32 {
    match sv {
        Sv::Kw(k) => match k.as_str() {
            "xx-small" => 9.0,
            "x-small" => 10.0,
            "small" => 13.0,
            "medium" => 16.0,
            "large" => 18.0,
            "x-large" => 24.0,
            "xx-large" => 32.0,
            "xxx-large" | "-webkit-xxx-large" => 48.0,
            "smaller" => parent / 1.2,
            "larger" => parent * 1.2,
            _ => parent,
        },
        // Chrome has this limit too.
        Sv::Len(l) => l.to_px(ctx, parent).clamp(0.0, 10_000.0),
        _ => parent,
    }
}

/// The changes of the style of a box in the top layer: `absolute` is the `position` of a box that is in the flow,
/// and `block` is the `display` of an element with `display: contents`.
fn top_position(style: &mut ComputedStyle) {
    if !style.is_out_of_flow() {
        style.position = Position::Absolute;
    }
    if style.display == Display::Contents {
        style.display = Display::Block;
    }
}

/// Replaces `display: -webkit-box` and `-webkit-inline-box`. With a vertical axis and `-webkit-line-clamp`, the box is
/// a block container that ends after the lines. Else it is a flex container with the axis of the box.
fn old_flexible_box(style: &mut ComputedStyle) {
    let inline = style.display == Display::WebkitInlineBox;
    let vertical = style.webkit_box_orient == BoxOrient::Vertical;
    if vertical && style.webkit_line_clamp.0 > 0 {
        style.display = if inline { Display::InlineBlock } else { Display::FlowRoot };
        style.legacy_clamp = true;
    } else {
        style.display = if inline { Display::InlineFlex } else { Display::Flex };
        style.legacy_box = true;
        style.flex_direction = match (vertical, style.inherited.text.webkit_box_direction == BoxDirection::Reverse) {
            (false, false) => FlexDirection::Row,
            (false, true) => FlexDirection::RowReverse,
            (true, false) => FlexDirection::Column,
            (true, true) => FlexDirection::ColumnReverse,
        };
        style.align_items = Alignment::new(match style.webkit_box_align {
            BoxAlign::Stretch => AlignKind::Stretch,
            BoxAlign::Start => AlignKind::FlowStart,
            BoxAlign::End => AlignKind::FlowEnd,
            BoxAlign::Center => AlignKind::Center,
            BoxAlign::Baseline => AlignKind::Baseline,
        });
        style.justify_content = Alignment::new(match style.webkit_box_pack {
            BoxPack::Start => AlignKind::FlowStart,
            BoxPack::End => AlignKind::FlowEnd,
            BoxPack::Center => AlignKind::Center,
            BoxPack::Justify => AlignKind::SpaceBetween,
        });
    }
}

fn is_block_container(display: Display) -> bool {
    matches!(
        display,
        Display::Block | Display::ListItem | Display::InlineBlock | Display::FlowRoot | Display::TableCell | Display::TableCaption | Display::BlockRuby
    )
}

/// True if a declaration applies to `::highlight()` (CSS Pseudo-Elements 4, section 3.5).
fn highlight_takes(decl: &Decl) -> bool {
    let name = match decl {
        Decl::Custom(..) | Decl::All(_) => return false,
        Decl::Longhand(p, _) => p.name(),
        Decl::WithVar(name, ..) => name,
    };
    matches!(name, "color" | "-webkit-text-fill-color" | "background" | "background-color" | "text-shadow" | "text-underline-offset") || name.starts_with("text-decoration")
}

/// True if a declaration applies to `::first-line` (CSS Pseudo-Elements 4, section 2.1.1). The list is the list of
/// Chrome.
fn first_line_takes(decl: &Decl) -> bool {
    let name = match decl {
        Decl::Custom(..) => return true,
        // The other keywords change properties that do not apply to the line.
        Decl::All(v) => return matches!(v, PValue::Unset | PValue::Revert | PValue::RevertLayer),
        Decl::Longhand(p, _) => p.name(),
        Decl::WithVar(name, ..) => name,
    };
    let group = ["background", "font", "text-decoration", "text-underline", "-webkit-text-fill"].iter().any(|g| {
        name.strip_prefix(g).is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
    });
    group || matches!(name, "color" | "box-shadow" | "letter-spacing" | "line-height" | "opacity" | "ruby-position" | "text-justify" | "text-shadow" | "text-transform" | "vertical-align" | "visibility" | "word-spacing")
}

/// Changes `display` as CSS 2.2 section 9.7 and Flexbox section 4 require.
fn fix_display(style: &mut ComputedStyle, is_root: bool, parent_display: Option<Display>) {
    if style.display == Display::None {
        return;
    }
    let flex_item = matches!(
        parent_display,
        Some(Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid)
    );
    if is_root || style.is_out_of_flow() || style.float != Float::None || flex_item {
        style.was_inline =
            style.display.is_inline_box()
                || matches!(style.display, Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::InlineTable);
        style.display = match style.display {
            Display::Inline | Display::InlineBlock | Display::Contents if is_root => Display::Block,
            Display::Inline | Display::InlineBlock => Display::Block,
            Display::InlineFlex => Display::Flex,
            Display::Ruby => Display::BlockRuby,
            d if d.is_ruby_internal() => Display::Block,
            Display::InlineGrid => Display::Grid,
            Display::InlineTable => Display::Table,
            Display::TableRowGroup
            | Display::TableHeaderGroup
            | Display::TableFooterGroup
            | Display::TableRow
            | Display::TableCell
            | Display::TableColumn
            | Display::TableColumnGroup
            | Display::TableCaption => Display::Block,
            d => d,
        };
    } else if parent_display.is_some_and(|d| d == Display::Ruby || d == Display::BlockRuby || d.is_ruby_internal()) {
        // The content of a ruby box is inline-level (CSS Ruby 1, section 2.1.2).
        style.display = match style.display {
            Display::Block | Display::ListItem | Display::FlowRoot => Display::InlineBlock,
            Display::BlockRuby => Display::Ruby,
            Display::Flex => Display::InlineFlex,
            Display::Grid => Display::InlineGrid,
            Display::Table => Display::InlineTable,
            d => d,
        };
    }
}

/// The declarations that come from the presentational attributes of HTML.
/// The presentation attributes of an SVG element as declarations (SVG 2, section 6.6), and the `width` and the
/// `height` of an `svg` element.
fn svg_hints(el: &crate::dom::ElementData) -> Vec<Declaration> {
    use crate::svg::style::{parse_len, parse_transform, Len, PRESENTATION};
    let mut out = Vec::new();
    for a in el.attrs.iter().filter(|a| a.name.ns.is_empty()) {
        let (name, value) = (&*a.name.local, a.value.as_str());
        if matches!(name, "width" | "height") && &*el.name.local == "svg" {
            // A number without a unit is a number of pixels.
            let value = match parse_len(value) {
                Some(Len::Px(v)) if v >= 0.0 => format!("{v}px"),
                Some(Len::Percent(v)) if v >= 0.0 => format!("{v}%"),
                Some(Len::Em(v)) if v >= 0.0 => format!("{v}em"),
                _ => continue,
            };
            out.extend(parse_declaration(name, &value, false).unwrap_or_default());
        } else if matches!(name, "font-size" | "letter-spacing" | "word-spacing") && value.trim_ascii().parse::<f32>().is_ok_and(f32::is_finite) {
            // A length of an attribute needs no unit.
            out.extend(parse_declaration(name, &format!("{}px", value.trim_ascii()), false).unwrap_or_default());
        } else if name == "transform" {
            select::use_steps(value.len() as u64 / 4);
            // The attribute has a syntax of its own. `svg::inline::spec_of` finds out if the value comes from it.
            let t = parse_transform(value);
            if t != crate::svg::Tf::IDENTITY {
                out.extend(parse_declaration(name, &format!("matrix({}, {}, {}, {}, {}, {})", t.a, t.b, t.c, t.d, t.e, t.f), false).unwrap_or_default());
            }
        } else if PRESENTATION.contains(&name) {
            select::use_steps(value.len() as u64 / 4);
            out.extend(parse_declaration(name, value, false).unwrap_or_default());
        }
    }
    out
}

fn presentational_hints(dom: &Dom, node: NodeId, device: &Device) -> Vec<Declaration> {
    let Some(el) = dom.element(node) else {
        return Vec::new();
    };
    if el.name.ns == html5ever::ns!(svg) {
        return svg_hints(el);
    }
    // A cell without attributes gets the `cellpadding` of its table.
    if el.name.ns != html5ever::ns!(html) {
        return Vec::new();
    }
    let name: &str = &el.name.local;
    let mut out = Vec::new();
    let mut add = |prop: &str, value: &str| {
        if let Some(d) = parse_declaration(prop, value, true) {
            out.extend(d);
        }
    };
    // HTML, section 15.2: "maps to the dimension property", and "(ignoring zero)" for the cells and for the
    // width of a table. A pixel length is a non-negative integer.
    use crate::microsyntax::{parse_dimension, parse_integer, parse_non_negative_integer, parse_nonzero_dimension, Dimension};
    let css = |d: Dimension| match d {
        Dimension::Length(v) => format!("{v}px"),
        Dimension::Percentage(v) => format!("{v}%"),
    };
    let ignore_zero = |attr: &str| matches!(name, "td" | "th") || (name == "table" && attr == "width");
    let dimension = |attr: &str, v: &str| -> Option<String> {
        if ignore_zero(attr) { parse_nonzero_dimension(v) } else { parse_dimension(v) }.map(css)
    };
    let sized = matches!(
        name,
        "img"
            | "table"
            | "td"
            | "th"
            | "col"
            | "colgroup"
            | "video"
            | "iframe"
            | "embed"
            | "object"
            | "hr"
    );
    // The `source` element of a `picture` that gives the image can give the size in the place of the `img`.
    let sizer = if name == "img" { crate::srcset::dimension_source(dom, node, device) } else { node };
    if name == "img" {
        // The `width` and `height` attributes of an image give the ratio of its box before the image loads, so
        // that the content after it does not move when the image arrives.
        // "Map to the aspect-ratio property (using dimension rules)": a percentage gives no ratio.
        let number = |attr: &str| match dom.attr(sizer, attr).and_then(parse_dimension) {
            Some(Dimension::Length(v)) if v > 0.0 => Some(v),
            _ => None,
        };
        if let (Some(w), Some(h)) = (number("width"), number("height")) {
            add("aspect-ratio", &format!("auto {w} / {h}"));
        }
        if sizer != node {
            for prop in ["width", "height"] {
                if let Some(v) = dom.attr(sizer, prop).and_then(|v| dimension(prop, v)) {
                    add(prop, &v);
                }
            }
        }
    }
    let editable = crate::editing::editable_attr(dom, node);
    // The presentational hints of HTML are attributes without a namespace.
    for a in el.attrs.iter().filter(|a| a.name.ns.is_empty()) {
        let value = a.value.as_str();
        match (&*a.name.local, name) {
            ("width" | "height", "img") if sizer != node => {}
            ("width", _) if sized => {
                if let Some(v) = dimension("width", value) {
                    add("width", &v);
                }
            }
            ("height", _) if sized && name != "hr" => {
                if let Some(v) = dimension("height", value) {
                    add("height", &v);
                }
            }
            ("height", "tr" | "thead" | "tbody" | "tfoot") => {
                if let Some(v) = dimension("height", value) {
                    add("height", &v);
                }
            }
            ("bgcolor", "body" | "table" | "tr" | "td" | "th" | "thead" | "tbody" | "tfoot") => {
                add("background-color", &legacy_color(value))
            }
            // HTML, section 15.4.3: the border goes away if the value is zero or is not an integer.
            ("frameborder", "iframe") if parse_integer(value).is_none_or(|n| n == 0) => add("border-width", "0"),
            ("text", "body") => add("color", &legacy_color(value)),
            ("color", "font") => add("color", &legacy_color(value)),
            ("face", "font") => add("font-family", value),
            // The rules for parsing a legacy font size. A value without digits gives no hint.
            ("size", "font") => {
                let Some(size) = crate::microsyntax::parse_legacy_font_size(value) else { continue };
                let size = match size {
                    1 => "x-small",
                    2 => "small",
                    3 => "medium",
                    4 => "large",
                    5 => "x-large",
                    6 => "xx-large",
                    _ => "xxx-large",
                };
                add("font-size", size);
            }
            ("align", "img" | "table") => match value.to_ascii_lowercase().as_str() {
                "left" => add("float", "left"),
                "right" => add("float", "right"),
                "center" if name == "table" => {
                    add("margin-left", "auto");
                    add("margin-right", "auto");
                }
                "middle" => add("vertical-align", "middle"),
                "top" => add("vertical-align", "top"),
                _ => {}
            },
            (
                "align",
                "div" | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "td" | "th" | "tr"
                | "thead" | "tbody" | "tfoot",
            ) => match value.to_ascii_lowercase().as_str() {
                v @ ("left" | "right") if !matches!(name, "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6") => add("text-align", if v == "left" { "-webkit-left" } else { "-webkit-right" }),
                v @ ("left" | "right" | "justify") => add("text-align", v),
                "center" | "middle" => add("text-align", "-webkit-center"),
                _ => {}
            },
            ("valign", "td" | "th" | "tr" | "thead" | "tbody" | "tfoot") => {
                add("vertical-align", &value.to_ascii_lowercase())
            }
            ("nowrap", "td" | "th") => add("white-space", "nowrap"),
            ("clear", "br") => match value.to_ascii_lowercase().as_str() {
                v @ ("left" | "right") => add("clear", v),
                "all" | "both" => add("clear", "both"),
                _ => {}
            },
            // An error gives 1px. Zero gives no border.
            ("border", "table") => {
                let width = parse_non_negative_integer(value).unwrap_or(1);
                if width > 0 {
                    add("border", &format!("{width}px outset gray"));
                }
            }
            ("border", "img") => {
                if let Some(width) = parse_non_negative_integer(value).filter(|w| *w > 0) {
                    add("border", &format!("{width}px solid"));
                }
            }
            ("cellspacing", "table") => {
                if let Some(v) = parse_non_negative_integer(value) {
                    add("border-spacing", &format!("{v}px"));
                }
            }
            ("hspace", "img") => {
                if let Some(v) = parse_dimension(value).map(css) {
                    add("margin-left", &v);
                    add("margin-right", &v);
                }
            }
            ("vspace", "img") => {
                if let Some(v) = parse_dimension(value).map(css) {
                    add("margin-top", &v);
                    add("margin-bottom", &v);
                }
            }
            _ => {}
        }
    }
    if matches!(name, "td" | "th") {
        // `cellpadding` of the table sets the padding of each cell.
        let mut p = dom.parent_element(node);
        while let Some(n) = p {
            if dom.is_html(n, "table") {
                if let Some(v) = dom.attr(n, "cellpadding").and_then(parse_non_negative_integer) {
                    add("padding", &format!("{v}px"));
                }
                break;
            }
            p = dom.parent_element(n);
        }
    }
    if let Some(state) = editable {
        // The value is not one that a page can write (`UserModify`).
        let value = match state {
            crate::editing::Editable::True => "attr true",
            crate::editing::Editable::PlaintextOnly => "attr plaintext-only",
            crate::editing::Editable::False => "attr none",
        };
        out.push(Declaration { decl: Decl::Longhand(Prop::UserModify, PValue::Value(Sv::Kw(value.to_string()))), important: false, logical: false });
    }
    out
}

/// Changes a color attribute of HTML to CSS text. A value of six hex digits without `#` gets the `#`.
fn legacy_color(value: &str) -> String {
    let v = value.trim_ascii();
    if (v.len() == 6 || v.len() == 3) && v.chars().all(|c| c.is_ascii_hexdigit()) {
        format!("#{v}")
    } else {
        v.to_string()
    }
}
