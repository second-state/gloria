//! CSS Nesting 1: the parent rules of a nested style rule, and what `&` is in a nested selector.
//!
//! `&` is `:is()` with the list of the parent rule. A nested rule keeps its own selectors, and each `&` in them shares the
//! list of the parent (`Arc`), so the number of the selectors does not multiply with the depth. The time of the matching
//! could multiply: `& &` at each level reads the lists of the parents two times for each level, and `& a` walks to the
//! ancestors at each level. Thus `&` is a pseudo-class (`PseudoClass::Nested`) when the list of the parent is large or has a
//! combinator. The matcher keeps the answer of this pseudo-class for an element, so one element reads each
//! list one time.

use super::select::{Impl, Nested, PseudoClass};
use selectors::parser::{Combinator, Component, Selector};
use selectors::SelectorList;
use std::cell::OnceCell;
use std::rc::Rc;

/// The largest number of style rules around a style rule. A deeper rule is dropped.
pub const MAX_STYLE_NESTING: usize = 64;

/// The largest number of simple selectors in a list that takes the place of `&`.
const MAX_EXPANSION: usize = 256;

/// The largest number of parent lists in parent lists that the crate `selectors` reads by recursion.
const MAX_DIRECT_LEVELS: usize = 8;

/// The numbers of the simple selectors in a specificity: ids, classes, types.
type Weight = [u32; 3];

/// The selectors of a rule.
#[derive(Clone)]
pub(crate) struct RuleSelectors {
    pub list: SelectorList<Impl>,
    /// The specificity of each selector of a nested rule.
    pub weights: Option<Rc<[u32]>>,
    /// The bytes of the selectors and of their specificity (`super::bytes`), without the list of the parent.
    pub bytes: usize,
}

impl From<SelectorList<Impl>> for RuleSelectors {
    fn from(list: SelectorList<Impl>) -> RuleSelectors {
        RuleSelectors { list, weights: None, bytes: 0 }
    }
}

/// A style rule around other rules.
pub(super) struct Nest {
    pub selectors: RuleSelectors,
    /// The number of style rules around this rule.
    pub depth: usize,
    /// The lists of parents in lists that the selectors of the rule have.
    levels: usize,
    /// What `&` is in a rule in this rule. Most style rules have no nested rule.
    parent: OnceCell<Parent>,
}

struct Parent {
    list: SelectorList<Impl>,
    weight: Weight,
    levels: usize,
    /// The bytes of the allocations of `list` that the rule does not have.
    bytes: usize,
}

/// The bytes of a list with only `PseudoClass::Nested`: a selector with one component, and the shared list.
const NESTED_LIST: usize = 4 * std::mem::size_of::<usize>() + std::mem::size_of::<Component<Impl>>() + 3 * std::mem::size_of::<usize>() + 2 * crate::layout::meter::BLOCK;

impl Nest {
    pub fn new(selectors: RuleSelectors, outer: Option<&Nest>) -> Nest {
        let (depth, levels) = outer.map_or((0, 0), |o| (o.depth + 1, o.parent().levels + 1));
        Nest { selectors, depth, levels, parent: OnceCell::new() }
    }

    fn parent(&self) -> &Parent {
        self.parent.get_or_init(|| {
            // `&` does not match a pseudo-element (CSS Nesting 1, section 3.1), and a selector with one does not count for
            // the specificity of `&`.
            let all = self.selectors.list.slice();
            let elements = || all.iter().enumerate().filter(|(_, s)| !(s.has_pseudo_element() || s.is_slotted() || s.is_part()));
            let weight = elements().map(|(i, s)| unpack(self.selectors.weights.as_ref().map_or_else(|| s.specificity(), |w| w[i]))).max();
            let list = match elements().count() {
                n if n == all.len() => self.selectors.list.clone(),
                // A selector that matches nothing.
                0 => SelectorList::from_one(Selector::new_invalid("")),
                _ => SelectorList::from_iter(elements().map(|(_, s)| s.clone()).collect::<Vec<_>>().into_iter()),
            };
            let weight = weight.unwrap_or_default();
            let bytes = if list.slice().len() == all.len() { 0 } else { std::mem::size_of_val(list.slice()) };
            if self.levels <= MAX_DIRECT_LEVELS && !list.slice().iter().any(walks) && total(list.slice()) <= MAX_EXPANSION {
                return Parent { list, weight, levels: self.levels, bytes };
            }
            Parent { list: super::select::nested_list(Nested(Rc::new(list))), weight, levels: 0, bytes: bytes + NESTED_LIST }
        })
    }

    /// The bytes that the list for `&` has besides the selectors of the rule. 0 if no nested rule asked for it.
    pub fn parent_bytes(&self) -> usize {
        self.parent.get().map_or(0, |p| p.bytes)
    }

    /// Puts the list of this rule into the place of each `&`.
    pub fn resolve(&self, nested: &SelectorList<Impl>) -> RuleSelectors {
        let parent = self.parent();
        let weights = nested.slice().iter().map(|s| pack(weight(s, parent.weight))).collect();
        RuleSelectors { list: nested.replace_parent_selector(&parent.list), weights: Some(weights), bytes: 0 }
    }
}

/// The crate `selectors` keeps a specificity in three parts with 10 bits.
const PART: u32 = (1 << 10) - 1;

fn pack(weight: Weight) -> u32 {
    let [ids, classes, types] = weight.map(|n| n.min(PART));
    ids << 20 | classes << 10 | types
}

fn unpack(specificity: u32) -> Weight {
    [specificity >> 20 & PART, specificity >> 10 & PART, specificity & PART]
}

/// The specificity of a selector in which `&` has the specificity `parent`. (The function of the crate,
/// `replace_parent_selector`, is wrong for a list that has `&`: it subtracts the packed numbers.)
fn weight(selector: &Selector<Impl>, parent: Weight) -> Weight {
    let largest = |list: &[Selector<Impl>]| list.iter().map(|s| weight(s, parent)).max().unwrap_or_default();
    let mut sum = Weight::default();
    for component in selector.iter_raw_match_order() {
        let part = match component {
            Component::ParentSelector => parent,
            Component::ID(_) => [1, 0, 0],
            Component::LocalName(_) | Component::PseudoElement(_) | Component::Part(_) => [0, 0, 1],
            Component::Slotted(s) => add(weight(s, parent), [0, 0, 1]),
            Component::Host(Some(s)) => add(weight(s, parent), [0, 1, 0]),
            Component::NthOf(nth) => add(largest(nth.selectors()), [0, 1, 0]),
            Component::Negation(list) | Component::Is(list) => largest(list.slice()),
            Component::Has(list) => list.iter().map(|r| weight(&r.selector, parent)).max().unwrap_or_default(),
            Component::Class(_)
            | Component::AttributeInNoNamespaceExists { .. }
            | Component::AttributeInNoNamespace { .. }
            | Component::AttributeOther(_)
            | Component::Root
            | Component::Empty
            | Component::Scope
            | Component::Nth(_)
            | Component::Host(None)
            | Component::NonTSPseudoClass(_) => [0, 1, 0],
            Component::Where(_)
            | Component::Combinator(_)
            | Component::ExplicitAnyNamespace
            | Component::ExplicitNoNamespace
            | Component::DefaultNamespace(_)
            | Component::Namespace(..)
            | Component::ExplicitUniversalType
            | Component::ImplicitScope
            | Component::RelativeSelectorAnchor
            | Component::Invalid(_) => [0, 0, 0],
        };
        sum = add(sum, part);
    }
    sum
}

fn add(a: Weight, b: Weight) -> Weight {
    std::array::from_fn(|i| a[i].saturating_add(b[i]))
}

/// True if the matcher goes from the element to other elements for the selector.
fn walks(selector: &Selector<Impl>) -> bool {
    selector.iter_raw_match_order().any(|component| matches!(component, Component::Combinator(c) if *c != Combinator::PseudoElement))
}

/// The number of the simple selectors in the selectors, also in their lists. Each list of a parent in them has at most
/// `MAX_EXPANSION`.
fn total(list: &[Selector<Impl>]) -> usize {
    if crate::guard::stack_low() {
        return usize::MAX;
    }
    let one = |component: &Component<Impl>| match component {
        Component::Is(list) | Component::Where(list) | Component::Negation(list) => total(list.slice()).saturating_add(1),
        Component::Has(list) => list.iter().fold(1, |sum: usize, r| sum.saturating_add(total(std::slice::from_ref(&r.selector)))),
        Component::NthOf(nth) => total(nth.selectors()).saturating_add(1),
        Component::Host(Some(s)) | Component::Slotted(s) => total(std::slice::from_ref(s)).saturating_add(1),
        Component::NonTSPseudoClass(PseudoClass::HostContext(list)) => total(list.0.slice()).saturating_add(1),
        _ => 1,
    };
    list.iter().flat_map(|s| s.iter_raw_match_order()).fold(0, |sum: usize, c| sum.saturating_add(one(c)))
}
