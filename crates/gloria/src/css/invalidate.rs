//! Style invalidation: from the changes of the document to the elements that need new styles.
//!
//! `Features` says what the selectors of a rule set read. `invalidate` reads the changes that the DOM tree recorded
//! (`crate::dom::Change`) and gives the roots for `RuleSet::restyle`. The analysis is conservative: when it does not
//! know the effect of a change, the result asks for new styles for the full document.
//!
//! The anchors of `:has()`: `HasFeatures` says what the arguments of `:has()` read. A change that can change the match
//! of an argument at an element gives new styles to the elements whose search reaches that element: its ancestors, its
//! previous siblings, or the previous siblings of its ancestors, after the relations of the arguments. Of these, only
//! the elements that the matcher marked as anchors (`SUBJECT_ANCHOR`, `OTHER_ANCHOR`) get new styles. The matcher
//! marks an element when it evaluates `:has()` on it. If it did not evaluate `:has()` on an element, another part of
//! the selector did not match, and a change of that part has its own invalidation.
//!
//! The spread of a state: a state (`:hover`, `:focus-within`) at the left of a combinator, and a `:has()` at the left
//! of a combinator, record two keys (`Key`): a simple selector of their compound selector, and a simple selector of the
//! subject of the selector. A change at an element reaches its subtree only through the selectors whose first key the
//! element matches, and in the subtree only the elements that match the second key (`Spread`). A key is a necessary
//! condition: an element without it cannot match the compound selector. Without a key, each element matches.
//!
//! The runs of sibling combinators: a run is a sequence of compound selectors with `+` or `~` between them (`Run`). A
//! change at an element, or a child that comes or goes, changes the match of a run only at the later siblings that the
//! run reaches: the number of its `+` combinators, or all with a `~`. Of these, only the siblings that match the key of
//! the compound selector at the right end of the run get new styles, and their descendants only if a combinator follows
//! the run. A run at the right end of a selector of a list (`:is(.a + li) + li`, a parent rule) makes the run around the
//! list longer by its reach. This is the sibling invalidation set of Blink. A structural pseudo-class reads the siblings on one side
//! (`Side`): a child that comes or goes changes its match only at the children on the other side of the place, and of
//! these only at the children that match the key of its compound selector.
//! A child whose match of a structural pseudo-class at the left of a combinator changes is a change at that child: the
//! runs start again at it.
//!
//! The form owners: when an element comes or goes in a document with a `form` attribute, only a control whose `form`
//! attribute names an id of the subtree of the element, and a form whose id is such a name or the value of a `form`
//! attribute of the subtree, can get another form owner or other controls (`dom::form_names`). A control without a
//! `form` attribute has its form owner among its ancestors. A subtree with more names than a change keeps gives new
//! styles to all elements.

use crate::count::Deep;
use crate::layout::meter::BLOCK;
use super::select::{Impl, PseudoClass};
use crate::dom::{Change, Dom, DomTree, ElementState, FormName, NodeId};
use selectors::parser::{Combinator, Component, RelativeSelector, Selector};
use html5ever::LocalName;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;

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
    /// The runs of sibling combinators.
    runs: HashSet<Run>,
    /// The largest reach of a run.
    run_reach: u32,
    /// The names of classes, ids, and attributes, without upper case letters.
    classes: HashMap<String, Reach>,
    ids: HashMap<String, Reach>,
    attrs: HashMap<String, Reach>,
    /// One entry for each bit of `ElementState`.
    states: [Reach; ElementState::COUNT],
    /// For each state at the left of a combinator: the bit, the key of its compound selector, and the key of the
    /// subject of the selector (the spread of a state).
    spread: HashSet<(u8, Option<Key>, Option<Key>)>,
    /// The pseudo-classes that read the position of an element in its parent (`:first-child`, `:nth-of-type()`), for
    /// each key of their compound selectors and each kind of the siblings that they read. An element that matches no
    /// key keeps its match when a sibling comes or goes.
    structural: HashMap<(Option<Key>, Side), Reach>,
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
    /// The second number is the result of `scan` for the list.
    nested: HashMap<*const selectors::SelectorList<Impl>, (Reach, u32)>,
    /// A selector has `:dir()`: a text or a value can change the directionality of an element with `dir=auto`.
    dir: bool,
    /// What the arguments of `:has()` read. `None` if no selector has `:has()`.
    has: Option<Box<HasFeatures>>,
    /// The scan is in a list that the matcher reads as a selector of its own (`PseudoClass::Nested`,
    /// `:host-context()`, the prelude of `@scope`).
    own_list: u32,
    /// These features are the features of the arguments of `:has()`: a `:has()` in them is not known.
    in_has: bool,
    /// While `scan` runs: the key of the compound selector of the current component, or of the compound selector
    /// around it that matches the same element.
    here: Option<Key>,
    /// While `scan` runs: the key of the subject of the selector. `None` inside a list that can match elements that
    /// are not the subject (`:host-context()`, the parent rules, the prelude of `@scope`).
    subject: Option<Key>,
    /// While `scan` runs: the selector can have a state or a `:has()` at the left of a combinator (`needs_keys`).
    keys: bool,
    /// While `scan` runs: the key of the current compound selector, if it has a structural pseudo-class or a list. The
    /// rightmost compound selector of a list matches the same element, so it gets this key if it has none.
    nth: Option<Key>,
    /// While `scan` runs: the largest result of `scan` for a selector of a list of the current compound selector.
    lists: u32,
    /// The bytes of the entries that the scans added to the tables above (`Features::grown`).
    added: usize,
}

/// True if a selector can have a state or a `:has()` at the left of a combinator. The test looks one level into
/// the lists of `:is()`, `:where()`, and `:not()`, and it is true for a list in such a list.
fn needs_keys(selector: &Selector<Impl>) -> bool {
    fn class(c: &Component<Impl>) -> bool {
        matches!(c, Component::NonTSPseudoClass(_) | Component::Has(_) | Component::Is(_) | Component::Where(_) | Component::Negation(_))
    }
    fn combinator(c: &Component<Impl>) -> bool {
        matches!(c, Component::Combinator(c) if *c != Combinator::PseudoElement)
    }
    let mut left = false;
    for component in selector.iter_raw_match_order() {
        match component {
            c if combinator(c) => left = true,
            Component::NonTSPseudoClass(_) | Component::Has(_) if left => return true,
            Component::Is(list) | Component::Where(list) | Component::Negation(list) => {
                for inner in list.slice() {
                    let (mut classes, mut combinators) = (false, false);
                    for c in inner.iter_raw_match_order() {
                        classes |= class(c) || matches!(c, Component::Host(Some(_)) | Component::Slotted(_));
                        combinators |= combinator(c);
                    }
                    if classes && (left || combinators) {
                        return true;
                    }
                }
            }
            Component::Host(Some(_)) | Component::Slotted(_) => return true,
            _ => {}
        }
    }
    false
}

/// The children whose match of a structural pseudo-class a child that comes or goes can change, after the siblings
/// that the pseudo-class reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Side {
    /// The first element after the place (`:first-child`: no element before it).
    Next,
    /// The elements after the place (`:nth-child()`, `:first-of-type`, `:nth-of-type()`).
    Later,
    /// The last element before the place (`:last-child`).
    Previous,
    /// The elements before the place (`:nth-last-child()`, `:last-of-type`, `:nth-last-of-type()`).
    Earlier,
    /// The elements next to the place on both sides (`:only-child`).
    Around,
    /// All children (`:only-of-type`).
    All,
}

impl Side {
    fn of(nth: &selectors::parser::NthSelectorData) -> Side {
        use selectors::parser::NthType as T;
        let first = (nth.an_plus_b.0, nth.an_plus_b.1) == (0, 1);
        match nth.ty {
            T::Child if first => Side::Next,
            T::LastChild if first => Side::Previous,
            T::Child | T::OfType => Side::Later,
            T::LastChild | T::LastOfType => Side::Earlier,
            T::OnlyChild => Side::Around,
            T::OnlyOfType => Side::All,
        }
    }
}

/// A run of sibling combinators: the later siblings whose match it can change when an element at its left changes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Run {
    /// The number of later siblings that the run reaches: the number of its `+` combinators, with the runs at the
    /// right end of the lists of its compound selectors (`:is(.a + li) + li` reaches 2). `u32::MAX` if one has `~`.
    reach: u32,
    /// The key of the compound selector at the right end of the run.
    key: Option<Key>,
    /// A combinator follows the run: the descendants of a sibling that the run reaches can match differently.
    down: bool,
}

/// A simple selector that an element must match to match a compound selector. The comparison ignores the case of
/// ASCII letters, so it is a necessary condition in each mode of the document.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    Id(LocalName),
    Class(LocalName),
    Tag(LocalName),
    /// `:host`: the element is a shadow host.
    Host,
    /// `:is()` or `:where()` with one compound selector with a key in each item: the element matches one of the
    /// keys. The keys are not `AnyOf`.
    AnyOf(Vec<Key>),
}

impl Key {
    /// The most selective key of a compound selector.
    fn of(compound: &[&Component<Impl>]) -> Option<Key> {
        let rank = |k: &Key| match k {
            Key::Id(_) => 4,
            Key::Class(_) => 3,
            Key::Tag(_) => 2,
            Key::AnyOf(_) => 1,
            Key::Host => 0,
        };
        let mut best: Option<Key> = None;
        for component in compound {
            let k = match component {
                Component::Is(list) | Component::Where(list) => {
                    let mut keys = Vec::new();
                    for s in list.slice() {
                        let mut iter = s.iter();
                        let inner: Vec<&Component<Impl>> = (&mut iter).collect();
                        match Key::simple(&inner).filter(|_| iter.next_sequence().is_none()) {
                            Some(k) => keys.push(k),
                            None => break,
                        }
                    }
                    if keys.len() != list.slice().len() {
                        continue;
                    }
                    Key::AnyOf(keys)
                }
                _ => match Key::simple(std::slice::from_ref(component)) {
                    Some(k) => k,
                    None => continue,
                },
            };
            if best.as_ref().is_none_or(|b| rank(&k) > rank(b)) {
                best = Some(k);
            }
        }
        best
    }

    /// The most selective key of a compound selector from its ids, classes, names, and `:host`.
    fn simple(compound: &[&Component<Impl>]) -> Option<Key> {
        let mut best: Option<Key> = None;
        for component in compound {
            let k = match component {
                Component::ID(id) => return Some(Key::Id(id.0.clone())),
                Component::Class(class) => Key::Class(class.0.clone()),
                Component::LocalName(name) if !matches!(best, Some(Key::Class(_))) => Key::Tag(name.lower_name.0.clone()),
                Component::Host(_) if best.is_none() => Key::Host,
                _ => continue,
            };
            best = Some(k);
        }
        best
    }

    /// The key of the subject of a selector: its rightmost compound selector and the compound selectors at the left
    /// of its pseudo-elements.
    fn subject(selector: &Selector<Impl>) -> Option<Key> {
        let mut iter = selector.iter();
        let mut parts = Vec::new();
        loop {
            parts.extend(&mut iter);
            if iter.next_sequence() != Some(Combinator::PseudoElement) {
                break;
            }
        }
        Key::of(&parts)
    }

    fn matches(&self, dom: &Dom, n: NodeId) -> bool {
        match self {
            Key::AnyOf(keys) => keys.iter().any(|k| k.matches_simple(dom, n)),
            k => k.matches_simple(dom, n),
        }
    }

    fn matches_simple(&self, dom: &Dom, n: NodeId) -> bool {
        let Some(e) = dom.element(n) else { return false };
        match self {
            Key::Id(id) => e.attr("id").is_some_and(|v| v.eq_ignore_ascii_case(id)),
            Key::Class(class) => e.attr("class").is_some_and(|v| v.split_ascii_whitespace().any(|c| c.eq_ignore_ascii_case(class))),
            Key::Tag(name) => e.name.local.eq_ignore_ascii_case(name),
            Key::Host => dom.shadow_root(n).is_some(),
            Key::AnyOf(_) => false,
        }
    }
}

/// The elements that a change at an element reaches through the selectors that read the thing at the left of a
/// combinator.
enum Spread {
    /// Only the element.
    Element,
    /// The element, and the elements of its subtree (and of the subtrees of its later siblings) that match a key.
    Keys(Vec<Key>),
    /// The element and its subtree (`Reach::Subtree`).
    All,
}

impl Spread {
    /// The spread of a change at `n` for the pairs of keys of the selectors that read the thing that changed.
    fn of<'a>(dom: &Dom, n: NodeId, pairs: impl Iterator<Item = (&'a Option<Key>, &'a Option<Key>)>) -> Spread {
        let mut keys: Vec<Key> = Vec::new();
        for (here, subject) in pairs {
            if here.as_ref().is_some_and(|k| !k.matches(dom, n)) {
                continue;
            }
            match subject {
                None => return Spread::All,
                Some(k) if !keys.contains(k) => keys.push(k.clone()),
                Some(_) => {}
            }
        }
        if keys.is_empty() {
            Spread::Element
        } else {
            Spread::Keys(keys)
        }
    }
}

/// The bit of `ElementData::has_anchor` for an element on which the matcher evaluated `:has()` in the compound
/// selector of the subject.
pub(crate) const SUBJECT_ANCHOR: u8 = 1;
/// The bit for an element on which the matcher evaluated `:has()` in a compound selector at the left of a combinator.
pub(crate) const OTHER_ANCHOR: u8 = 2;

/// What the arguments of the `:has()` pseudo-classes of a rule set read.
#[derive(Default, Clone)]
struct HasFeatures {
    /// The things that the arguments read. Each compound selector of an argument has the reach `Element`: the
    /// element that it matches is below the anchor or after it, so a change at that element reaches the anchor
    /// through the relations. A selector list in an argument (`:is()`, `:not()`) has its usual reach.
    inner: Features,
    /// An argument searches the descendants of the anchor (`:has(a)`, `:has(> a)`).
    down: bool,
    /// An argument searches the later siblings of the anchor (`:has(+ a)`, `:has(~ a)`).
    side: bool,
    /// An argument searches the later siblings of the anchor and their descendants (`:has(+ a b)`, `:has(~ a > b)`).
    side_down: bool,
    /// A `:has()` is in a list that the matcher reads as a selector of its own, at the left of a combinator. The
    /// matcher then marks its anchor with `SUBJECT_ANCHOR`, but the descendants of the anchor read the result.
    own_list: bool,
    /// For each `:has()` at the left of a combinator: the key of its compound selector and the key of the subject of
    /// the selector (the spread of an anchor with `OTHER_ANCHOR`).
    other: HashSet<(Option<Key>, Option<Key>)>,
}

fn key(name: &str) -> String {
    name.to_ascii_lowercase()
}

fn raise(slot: &mut Reach, reach: Reach) {
    *slot = (*slot).max(reach);
}

/// The bytes of an entry of a hash table that grows: the table has room for up to two times its entries.
fn entry_bytes<T: Deep>(entry: &T) -> usize {
    3 * std::mem::size_of::<T>() / 2 + entry.deep()
}

/// Adds a value to a table. `added` gets the bytes of a new entry.
fn put<T: Deep + Eq + Hash>(table: &mut HashSet<T>, value: T, added: &mut usize) {
    let bytes = entry_bytes(&value);
    if table.insert(value) {
        *added += bytes;
    }
}

/// Raises the reach of a key in a table. `added` gets the bytes of a new entry.
fn raise_in<K: Deep + Eq + Hash>(table: &mut HashMap<K, Reach>, key: K, reach: Reach, added: &mut usize) {
    match table.entry(key) {
        Entry::Occupied(mut slot) => raise(slot.get_mut(), reach),
        Entry::Vacant(slot) => {
            *added += entry_bytes(slot.key());
            slot.insert(reach);
        }
    }
}

crate::count::plain!(Reach, Side);

/// The names of the selectors count in the selectors: a copy of a name is a number.
impl Deep for Key {
    fn deep(&self) -> usize {
        if let Key::AnyOf(keys) = self { keys.capacity() * std::mem::size_of::<Key>() + BLOCK } else { 0 }
    }
}

impl Deep for Run {
    fn deep(&self) -> usize {
        self.key.deep()
    }
}

impl Deep for Features {
    fn deep(&self) -> usize {
        let has = self.has.as_ref().map_or(0, |has| std::mem::size_of::<HasFeatures>() + BLOCK + has.inner.deep() + has.other.deep());
        let names = self.classes.deep() + self.ids.deep() + self.attrs.deep();
        let nested = self.nested.capacity() * std::mem::size_of::<(usize, (Reach, u32))>();
        self.runs.deep() + self.spread.deep() + self.structural.deep() + names + nested + has
    }
}

impl Features {
    /// The bytes that the selectors added, for a caller that adds many of them: `Deep` reads all entries.
    pub(crate) fn grown(&self) -> usize {
        self.added + self.has.as_ref().map_or(0, |has| has.inner.added)
    }

    /// Adds the things that a selector of a rule reads.
    pub(crate) fn add(&mut self, selector: &Selector<Impl>) {
        // Most selectors have no state at the left of a combinator: they need no keys. Without keys, the spread of a
        // state is `Spread::All`.
        self.keys = needs_keys(selector);
        if self.keys {
            self.subject = Key::subject(selector);
        }
        self.scan(selector, Reach::Element);
        self.subject = None;
        self.keys = false;
    }

    /// Adds the things that a selector of the prelude of an `@scope` rule reads. It decides for the element that it
    /// matches and for the descendants of the element if the rules of the scope apply.
    pub(crate) fn add_scope(&mut self, selector: &Selector<Impl>) {
        self.keys = true;
        self.own_list += 1;
        self.scan(selector, Reach::Subtree);
        self.own_list -= 1;
        self.keys = false;
    }

    /// Adds the things that the selectors of another rule set read.
    pub(crate) fn merge(&mut self, other: &Features) {
        self.unknown |= other.unknown;
        self.sibling |= other.sibling;
        self.runs.extend(other.runs.iter().cloned());
        self.run_reach = self.run_reach.max(other.run_reach);
        self.dir |= other.dir;
        self.spread.extend(other.spread.iter().cloned());
        for (to, from) in [(&mut self.classes, &other.classes), (&mut self.ids, &other.ids), (&mut self.attrs, &other.attrs)] {
            for (name, reach) in from {
                raise(to.entry(name.clone()).or_default(), *reach);
            }
        }
        for (to, from) in self.states.iter_mut().zip(other.states) {
            raise(to, from);
        }
        for (k, reach) in &other.structural {
            raise(self.structural.entry(k.clone()).or_default(), *reach);
        }
        raise(&mut self.empty, other.empty);
        raise(&mut self.value, other.value);
        raise(&mut self.custom, other.custom);
        raise(&mut self.validity, other.validity);
        if let Some(from) = &other.has {
            let to = self.has.get_or_insert_with(|| Box::new(HasFeatures::new()));
            to.inner.merge(&from.inner);
            to.down |= from.down;
            to.side |= from.side;
            to.side_down |= from.side_down;
            to.own_list |= from.own_list;
            to.other.extend(from.other.iter().cloned());
        }
    }

    /// `reach` is the reach of the rightmost compound selector: `Element` if it matches the subject of the rule.
    /// The result is the number of earlier siblings of an element that its match of the selector reads: the reach of
    /// the run of sibling combinators at the right end of the selector. `component` keeps the largest one in `lists`.
    fn scan(&mut self, selector: &Selector<Impl>, mut reach: Reach) -> u32 {
        let outer_lists = self.lists;
        // The result, and true while the current compound selector is in the run at the right end of the selector.
        let (mut tail, mut leading) = (0u32, true);
        // The number of siblings from the right end of the current run to the current compound selector.
        let mut at = 0u32;
        // The rightmost compound selector matches the element of the compound selector around the list.
        let outer = self.here.clone();
        let outer_nth = self.nth.take();
        let mut nth_carry = outer_nth.clone();
        let mut carry = outer.clone();
        let mut iter = selector.iter();
        // The run of sibling combinators at the left of the current compound selector, and the start of the compound
        // selector at the right end of the next run.
        let mut run: Option<Run> = None;
        let mut start = iter.clone();
        loop {
            if self.keys {
                let compound: Vec<&Component<Impl>> = iter.clone().collect();
                self.here = Key::of(&compound).or(carry.take());
            }
            // The key of a compound selector with a structural pseudo-class, also in a list (`li:not(:last-child)`).
            // Most compound selectors have neither: their key is not necessary.
            let lists = |c: &Component<Impl>| matches!(c, Component::Nth(_) | Component::Is(_) | Component::Where(_) | Component::Negation(_));
            self.nth = if iter.clone().any(lists) {
                let compound: Vec<&Component<Impl>> = iter.clone().collect();
                Key::of(&compound).or(nth_carry.take())
            } else {
                None
            };
            nth_carry = None;
            let mut bar = false;
            self.lists = 0;
            for component in &mut iter {
                bar |= matches!(component, Component::PseudoElement(super::select::PseudoElement::Bar(_)));
                // The states after a part of a scroll bar are not the states of an element (`crate::bars`).
                if !bar {
                    self.component(component, reach);
                }
            }
            // A run in a list of this compound selector continues the current run: a change at the left end of the
            // inner run changes the match of the list, and thus the match of the current run at its right end.
            let far = at.saturating_add(self.lists);
            if let Some(run) = &mut run {
                run.reach = run.reach.max(far);
            }
            if leading {
                tail = tail.max(far);
            }
            let combinator = iter.next_sequence();
            match combinator {
                Some(c @ (Combinator::NextSibling | Combinator::LaterSibling)) => {
                    self.sibling = true;
                    let run = run.get_or_insert_with(|| {
                        let compound: Vec<&Component<Impl>> = start.clone().collect();
                        Run { reach: 0, key: Key::of(&compound), down: reach == Reach::Subtree }
                    });
                    at = if c == Combinator::NextSibling { at.saturating_add(1) } else { u32::MAX };
                    run.reach = run.reach.max(at);
                }
                // The compound selector at the left of a pseudo-element matches the same element.
                Some(Combinator::PseudoElement) => {}
                _ => {
                    if let Some(run) = run.take() {
                        self.run_reach = self.run_reach.max(run.reach);
                        put(&mut self.runs, run, &mut self.added);
                    }
                    at = 0;
                    leading = false;
                }
            }
            match combinator {
                None => break,
                Some(Combinator::PseudoElement) => carry = self.here.clone(),
                // The element at the left of `::slotted()` is the slot, and the element at the left of `::part()` is a
                // shadow host. The subject is below them in the flat tree.
                Some(_) => reach = Reach::Subtree,
            }
            if run.is_none() {
                start = iter.clone();
            }
        }
        self.here = outer;
        self.nth = outer_nth;
        self.lists = outer_lists;
        tail
    }

    /// Scans a list whose selectors can match elements that are not the subject and not the element of the current
    /// compound selector: its states have no keys.
    fn scan_own(&mut self, list: &[Selector<Impl>], reach: Reach) -> u32 {
        let (here, subject) = (self.here.take(), self.subject.take());
        self.own_list += 1;
        let mut tail = 0;
        for s in list {
            tail = tail.max(self.scan(s, reach));
        }
        self.own_list -= 1;
        (self.here, self.subject) = (here, subject);
        tail
    }

    fn attr(&mut self, name: &str, reach: Reach) {
        raise_in(&mut self.attrs, key(name), reach, &mut self.added);
    }

    fn state(&mut self, state: ElementState, reach: Reach) {
        let bit = state.0.trailing_zeros() as usize;
        raise(&mut self.states[bit], reach);
        if reach == Reach::Subtree {
            put(&mut self.spread, (bit as u8, self.here.clone(), self.subject.clone()), &mut self.added);
        }
    }

    fn component(&mut self, component: &Component<Impl>, reach: Reach) {
        match component {
            Component::ID(id) => raise_in(&mut self.ids, key(&id.0), reach, &mut self.added),
            Component::Class(class) => raise_in(&mut self.classes, key(&class.0), reach, &mut self.added),
            Component::AttributeInNoNamespaceExists { local_name, .. } => self.attr(&local_name.0, reach),
            Component::AttributeInNoNamespace { local_name, .. } => self.attr(&local_name.0, reach),
            Component::AttributeOther(a) => self.attr(&a.local_name.0, reach),
            Component::Negation(list) | Component::Is(list) | Component::Where(list) => {
                for s in list.slice() {
                    self.lists = self.lists.max(self.scan(s, reach));
                }
            }
            // `:host(S)` and `::slotted(S)`: the compound selector `S` matches the element that the outer
            // compound selector matches.
            Component::Host(None) => {}
            Component::Host(Some(s)) => self.lists = self.lists.max(self.scan(s, reach)),
            // The compound selector of `::slotted()` has no key of its own: `here` is the key of the slot.
            Component::Slotted(s) => {
                let here = self.here.take();
                self.lists = self.lists.max(self.scan(s, reach));
                self.here = here;
            }
            Component::Part(_) => {
                self.attr("part", reach);
                // A host gives the names of the parts of its shadow tree to the tree outside.
                self.attr("exportparts", Reach::Subtree);
            }
            Component::Nth(nth) => raise_in(&mut self.structural, (self.nth.clone(), Side::of(nth)), reach, &mut self.added),
            Component::Empty => raise(&mut self.empty, reach),
            // An ancestor of the host changes: the host and its shadow tree are below that ancestor.
            Component::NonTSPseudoClass(PseudoClass::HostContext(list)) => {
                self.scan_own(list.0.slice(), Reach::Subtree);
            }
            Component::NonTSPseudoClass(PseudoClass::Nested(list)) => {
                let id = std::rc::Rc::as_ptr(&list.0);
                let seen = self.nested.entry(id).or_default();
                if seen.0 < reach {
                    seen.0 = reach;
                    if crate::guard::stack_low() {
                        self.unknown = true;
                        return;
                    }
                    // The list is scanned one time for each reach, so its states have no keys.
                    let tail = self.scan_own(list.0.slice(), reach);
                    self.nested.insert(id, (reach, tail));
                }
                self.lists = self.lists.max(self.nested[&id].1);
            }
            Component::NonTSPseudoClass(pc) => self.pseudo_class(pc, reach),
            Component::Has(list) => self.has(list, reach),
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
            | Component::RelativeSelectorAnchor
            | Component::Invalid(_)
            | Component::PseudoElement(_)
            | Component::Combinator(_) => {}
            // `:nth-child(... of S)`.
            _ => self.unknown = true,
        }
    }

    /// Adds the things that the arguments of a `:has()` read. `reach` is the reach of its compound selector.
    fn has(&mut self, list: &[RelativeSelector<Impl>], reach: Reach) {
        // The parser does not accept `:has()` in `:has()`.
        if self.in_has {
            self.unknown = true;
            return;
        }
        let own_list = reach == Reach::Subtree && self.own_list > 0;
        let has = self.has.get_or_insert_with(|| Box::new(HasFeatures::new()));
        has.own_list |= own_list;
        if reach == Reach::Subtree {
            put(&mut has.other, (self.here.clone(), self.subject.clone()), &mut self.added);
        }
        for relative in list {
            let hint = relative.match_hint;
            if hint.is_descendant_direction() {
                has.down = true;
            } else if hint.is_subtree() {
                has.side_down = true;
            } else {
                has.side = true;
            }
            let mut iter = relative.selector.iter();
            loop {
                for component in &mut iter {
                    has.inner.component(component, Reach::Element);
                }
                if iter.next_sequence().is_none() {
                    break;
                }
            }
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
            P::FocusWithin => self.state(ElementState::FOCUS_WITHIN, reach),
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

/// The elements that the walks of `HasFeatures::anchors` saw.
#[derive(Default)]
struct Seen {
    /// The element and each of its ancestors were candidates.
    up: HashSet<NodeId>,
    /// The element and each of its previous siblings were candidates.
    side: HashSet<NodeId>,
    /// The previous siblings of the element and of each of its ancestors were candidates.
    chain: HashSet<NodeId>,
    /// The anchors that got a root.
    done: HashSet<NodeId>,
}

impl HasFeatures {
    fn new() -> HasFeatures {
        HasFeatures { inner: Features { in_has: true, ..Features::default() }, ..HasFeatures::default() }
    }

    /// Adds the roots for the anchors that the changes can reach. `inner` is the invalidation of the changes with the
    /// features of the arguments: its roots are the elements whose match of an argument can be different.
    fn anchors(&self, dom: &Dom, features: &Features, inner: &Invalidation, out: &mut Invalidation) {
        let mut seen = Seen::default();
        for &(n, subtree) in &inner.roots {
            self.walk(dom, features, n, &mut seen, out);
            // `n` and the elements below it are the ancestors of the elements whose match can be different.
            if subtree {
                self.candidate(dom, features, n, &mut seen, out);
                for d in dom.descendants(n) {
                    self.candidate(dom, features, d, &mut seen, out);
                }
            }
        }
        // A child of `p` came or went: the search of `p`, of its ancestors, and of the siblings of the child reached it.
        for &p in &inner.parents {
            if self.down {
                self.candidate(dom, features, p, &mut seen, out);
            }
            self.walk(dom, features, p, &mut seen, out);
            if self.side || self.side_down {
                for c in dom.children(p) {
                    self.candidate(dom, features, c, &mut seen, out);
                }
            }
        }
    }

    /// Adds the roots for the anchors whose search reaches the element `n`.
    fn walk(&self, dom: &Dom, features: &Features, n: NodeId, seen: &mut Seen, out: &mut Invalidation) {
        if self.down {
            let mut cur = dom.parent_element(n);
            while let Some(a) = cur.filter(|a| seen.up.insert(*a)) {
                self.candidate(dom, features, a, seen, out);
                cur = dom.parent_element(a);
            }
        }
        if self.side {
            self.previous(dom, features, n, seen, out);
        }
        if self.side_down {
            let mut cur = Some(n);
            while let Some(e) = cur.filter(|e| seen.chain.insert(*e)) {
                self.previous(dom, features, e, seen, out);
                cur = dom.parent_element(e);
            }
        }
    }

    /// Adds the roots for the anchors among the previous siblings of `n`.
    fn previous(&self, dom: &Dom, features: &Features, n: NodeId, seen: &mut Seen, out: &mut Invalidation) {
        let mut cur = dom.prev_sibling(n);
        while let Some(s) = cur {
            if dom.is_element(s) {
                if !seen.side.insert(s) {
                    break;
                }
                self.candidate(dom, features, s, seen, out);
            }
            cur = dom.prev_sibling(s);
        }
    }

    /// Adds the root for `n` if the matcher evaluated `:has()` on it.
    fn candidate(&self, dom: &Dom, features: &Features, n: NodeId, seen: &mut Seen, out: &mut Invalidation) {
        let bits = dom.element(n).map_or(0, |e| e.has_anchor.get());
        if bits == 0 || !seen.done.insert(n) {
            return;
        }
        if self.own_list {
            out.element(dom, features, n, Reach::Subtree);
        } else if bits & OTHER_ANCHOR != 0 {
            out.spread(dom, features, n, Spread::of(dom, n, self.other.iter().map(|(a, b)| (a, b))));
        } else {
            out.element(dom, features, n, Reach::Element);
        }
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

/// The place in the children of a parent where a child came or went.
#[derive(Clone, Copy)]
struct Place {
    /// The child that came: it gets a new style without the rules of the place.
    child: Option<NodeId>,
    /// The node before the place and the node after it.
    before: Option<NodeId>,
    after: Option<NodeId>,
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
    /// For the features of the arguments of `:has()`: the elements whose list of element children changed.
    parents: Vec<NodeId>,
}

impl Invalidation {
    /// Adds the roots for a change of one element with a reach.
    fn element(&mut self, dom: &Dom, features: &Features, node: NodeId, reach: Reach) {
        match reach {
            Reach::None => {}
            Reach::Element => self.roots.push((node, false)),
            Reach::Subtree => {
                self.roots.push((node, true));
                self.siblings(dom, features, dom.next_sibling(node));
            }
        }
    }

    /// Adds the roots for the later siblings that the runs of sibling combinators reach after a change before `first`.
    /// `first` is the first node after the change: its element is the first later sibling.
    fn siblings(&mut self, dom: &Dom, features: &Features, first: Option<NodeId>) {
        let mut next = first;
        let mut distance = 1;
        while let Some(n) = next {
            next = dom.next_sibling(n);
            if !dom.is_element(n) {
                continue;
            }
            if distance > features.run_reach {
                break;
            }
            self.sibling(dom, features, n, distance);
            distance += 1;
        }
    }

    /// Adds the root for the sibling `n` if a run of sibling combinators reaches it. `distance` is the number of
    /// siblings from the change to `n`: 1 for the first later sibling.
    fn sibling(&mut self, dom: &Dom, features: &Features, n: NodeId, distance: u32) {
        // `Some(true)`: a run reaches the descendants of the sibling too.
        let mut hit = None;
        for run in &features.runs {
            if run.reach >= distance && hit != Some(true) && (run.down || hit.is_none()) && run.key.as_ref().is_none_or(|k| k.matches(dom, n)) {
                hit = Some(run.down);
            }
        }
        if let Some(down) = hit {
            self.roots.push((n, down));
        }
    }

    /// Adds the roots for a change at `node` with a spread.
    fn spread(&mut self, dom: &Dom, features: &Features, node: NodeId, spread: Spread) {
        let keys = match spread {
            Spread::Element => return self.roots.push((node, false)),
            Spread::All => return self.element(dom, features, node, Reach::Subtree),
            Spread::Keys(keys) => keys,
        };
        self.roots.push((node, false));
        let mut tops = vec![node];
        if features.sibling {
            let mut next = dom.next_sibling(node);
            while let Some(n) = next {
                if dom.is_element(n) {
                    tops.push(n);
                }
                next = dom.next_sibling(n);
            }
        }
        for (i, top) in tops.into_iter().enumerate() {
            // The style of a later sibling can change too.
            if i > 0 && keys.iter().any(|k| k.matches(dom, top)) {
                self.roots.push((top, false));
            }
            for d in dom.flat_descendants(top) {
                if keys.iter().any(|k| k.matches(dom, d)) {
                    self.roots.push((d, false));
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
            // Each button of the group has the validity of the group, and a button can be in another `fieldset`.
            for r in crate::forms::radio_group(dom, node) {
                self.element(dom, features, r, reach);
                if r != node {
                    self.groups(dom, features, dom.parent_element(r));
                }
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

    /// Adds the roots for a change of the children of `parent`. `place` has the node before and the node after the
    /// place of the child (`None`: a later change records the place). `forms` is `None` if the child that came or went
    /// is not an element; else it gives the names of the child that can change a form owner (`dom::form_names`).
    fn children(&mut self, dom: &Dom, features: &Features, parent: NodeId, place: Option<Place>, forms: Option<impl FnOnce() -> Vec<FormName>>, has: bool) {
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
        // The parent: `:empty`, the value of a `textarea` is its text, and the options of a `select` give its value.
        let value = dom.is_html(parent, "textarea") || dom.is_html(parent, "select") || dom.is_html(parent, "optgroup");
        self.element(dom, features, parent, if value { features.empty.max(features.value) } else { features.empty });
        // The text of an `option` is its value: the text of each node below it, also in an element.
        if features.validity != Reach::None {
            let mut cur = Some(parent);
            while let Some(p) = cur.filter(|p| !dom.is_html(*p, "select")) {
                if dom.is_html(p, "option") {
                    self.validity(dom, features, p);
                    break;
                }
                cur = dom.parent_element(p);
            }
        }
        let Some(forms) = forms else {
            // The text of the child text nodes of a `textarea` is its default value.
            if dom.is_html(parent, "textarea") {
                self.validity(dom, features, parent);
            }
            return;
        };
        if features.validity != Reach::None {
            if dom.is_html(parent, "select") || dom.is_html(parent, "optgroup") || dom.is_html(parent, "datalist") {
                self.full = true;
                return;
            }
            // A control that came or went changes the validity of the groups around it. A control with a `form`
            // attribute can have a form at another place of the document.
            self.groups(dom, features, Some(parent));
            let document = dom.document_of(parent);
            for name in forms() {
                match name {
                    FormName::Owner(name) => self.form_name(dom, features, document, &name),
                    FormName::Radio(name) => self.radios(dom, features, document, &name),
                    FormName::Many => {
                        self.full = true;
                        return;
                    }
                }
            }
        }
        // The other children: `:nth-child()`, for the children that match a key. The first `legend` of a `fieldset`
        // that is disabled is not disabled. The `source` elements of a `picture` can give the size of its `img`
        // (`srcset::dimension_source`). The arguments of `:has()` read neither the boxes nor the values.
        let subtree = !has && (dom.is_html(parent, "fieldset") || dom.is_html(parent, "picture"));
        // `sibling-index()` and `sibling-count()` read the place of the element. The first `body` child of the root
        // element can give its `overflow` to the viewport (`cascade::gives_overflow`).
        let index = if !has && (super::math::has_sibling_functions() || dom.root_element() == Some(parent)) { Reach::Element } else { Reach::None };
        let all = if subtree { Reach::Subtree } else { index };
        if all != Reach::None || (place.is_some() && !features.structural.is_empty()) {
            // The elements next to the place.
            let element_at = |mut n: Option<NodeId>, back: bool| {
                while let Some(x) = n.filter(|x| !dom.is_element(*x)) {
                    n = if back { dom.prev_sibling(x) } else { dom.next_sibling(x) };
                }
                n
            };
            let (previous, next) = place.map_or((None, None), |p| (element_at(p.before, true), element_at(p.after, false)));
            let mut after = false;
            // The number of siblings from the last change to the child: the place, or a child whose match of a
            // structural pseudo-class at the left of a combinator changed. A run of sibling combinators starts there.
            let mut distance: Option<u32> = None;
            for c in dom.children(parent).filter(|c| dom.is_element(*c)) {
                if Some(c) == next {
                    after = true;
                    distance = Some(1);
                }
                let mut reach = all;
                // The child that came has a new style without the rules of the place.
                let came = place.is_some_and(|p| p.child == Some(c));
                for ((key, side), r) in features.structural.iter().filter(|_| place.is_some() && !came) {
                    let reached = match side {
                        Side::Next => Some(c) == next,
                        Side::Later => after,
                        Side::Previous => Some(c) == previous,
                        Side::Earlier => !after,
                        Side::Around => Some(c) == next || Some(c) == previous,
                        Side::All => true,
                    };
                    if *r > reach && reached && key.as_ref().is_none_or(|k| k.matches(dom, c)) {
                        reach = *r;
                    }
                }
                if reach != Reach::None && !came {
                    self.roots.push((c, reach == Reach::Subtree));
                }
                // With `all`, each child has a root for its subtree.
                if all == Reach::Subtree {
                    continue;
                }
                if let Some(d) = distance.filter(|d| *d <= features.run_reach && !came) {
                    self.sibling(dom, features, c, d);
                }
                distance = if reach == Reach::Subtree { Some(1) } else { distance.map(|d| d.saturating_add(1)) };
            }
        } else if let Some(p) = place {
            // Sibling combinators: the later siblings of the place.
            self.siblings(dom, features, p.after);
        }
    }

    /// Adds the roots for the controls and forms whose form owner or controls can change when an element with the id
    /// `name`, or a control whose `form` attribute is `name`, comes or goes: the controls whose `form` attribute is
    /// `name`, the buttons of their radio button groups, and the forms whose id is `name`.
    fn form_name(&mut self, dom: &Dom, features: &Features, document: NodeId, name: &str) {
        use crate::dom::{in_doc, indexed, Table};
        for f in indexed(dom, document, Table::Id, name) {
            if in_doc(dom, f) && dom.is_html(f, "form") {
                self.element(dom, features, f, features.validity);
            }
        }
        for c in indexed(dom, document, Table::Form, name) {
            if in_doc(dom, c) {
                self.new_owner(dom, features, document, c);
            }
        }
    }

    /// Adds the roots for a control whose form owner can be another form: the control, its form, and the buttons of
    /// its old and its new radio button group (all buttons with its name).
    fn new_owner(&mut self, dom: &Dom, features: &Features, document: NodeId, c: NodeId) {
        self.validity(dom, features, c);
        if let Some(group) = dom.attr(c, "name").filter(|_| crate::forms::is_radio(dom, c)) {
            self.radios(dom, features, document, group);
        }
    }

    /// Adds the roots for the radio buttons of the document with the name `name`, for their forms, and for the
    /// `fieldset` elements around them: a button came into a group or went out of it, so the validity of each
    /// group with this name can be different.
    fn radios(&mut self, dom: &Dom, features: &Features, document: NodeId, name: &str) {
        use crate::dom::{in_doc, indexed, Table};
        for r in indexed(dom, document, Table::Name, name) {
            if in_doc(dom, r) && crate::forms::is_radio(dom, r) {
                self.element(dom, features, r, features.validity);
                if let Some(form) = crate::forms::form_owner(dom, r) {
                    self.element(dom, features, form, features.validity);
                }
                self.groups(dom, features, dom.parent_element(r));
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
    let mut out = collect(dom, features, changes, false);
    if let Some(has) = features.has.as_ref().filter(|_| !out.full) {
        let inner = collect(dom, &has.inner, changes, true);
        if inner.full {
            out.full = true;
        } else {
            has.anchors(dom, features, &inner, &mut out);
        }
    }
    out
}

/// The same as `invalidate`, without the anchors of `:has()`. With `has`, `features` are the features of the
/// arguments of `:has()`, and the result has only the elements whose match of an argument can be different: no root
/// for the declarations, the presentational hints, and the boxes of an element.
fn collect(dom: &Dom, features: &Features, changes: &[Change], has: bool) -> Invalidation {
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
                        if features.validity != Reach::None {
                            // A form without its old id is not in the table of the ids, and it lost its controls.
                            if dom.is_html(*node, "form") {
                                out.element(dom, features, *node, features.validity);
                            }
                            for id in [old, new].into_iter().filter(|id| !id.is_empty()) {
                                out.form_name(dom, features, dom.document_of(*node), id);
                            }
                        }
                    }
                    // The declarations of the element changed.
                    "style" if !has => reach = reach.max(Reach::Element),
                    "style" => {}
                    // Layout and paint read other attributes from the tree (`value`, `src`, `rows`, `colspan`).
                    other => {
                        match other {
                            _ if features.validity == Reach::None => {}
                            // The constraints of one control.
                            "required" | "pattern" | "min" | "max" | "step" | "minlength" | "maxlength" | "multiple" | "value" | "checked" | "selected" => {
                                out.validity(dom, features, *node)
                            }
                            // The form owner of the control, and the controls of its old and its new form.
                            "form" => {
                                let document = dom.document_of(*node);
                                out.new_owner(dom, features, document, *node);
                                for id in [old, new].into_iter().filter(|id| !id.is_empty()) {
                                    out.form_name(dom, features, document, id);
                                }
                            }
                            // These attributes change which elements are candidates for constraint validation,
                            // or which elements are in a group.
                            "type" | "name" | "disabled" | "readonly" | "novalidate" | "size" => out.full = true,
                            _ => {}
                        }
                        out.layout = true;
                        if has {
                            out.element(dom, features, *node, reach);
                            continue;
                        }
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
                if !has && super::functions::reads_attribute(name) {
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
                if bits & ElementState::TOP_LAYER.0 != 0 && !has {
                    // The element came into the top layer or went out of it: its box has a different place, and
                    // the cascade changes its `position` and its `::backdrop`.
                    out.layout = true;
                    out.roots.push((*node, false));
                }
                if bits & ElementState::LEAVING.0 != 0 && !has {
                    // The cascade changes the `overlay` of the element.
                    out.roots.push((*node, false));
                }
                out.paint |= bits & !(ElementState::HOVER.0 | ElementState::ACTIVE.0) != 0;
                // The look of a control shows these states too.
                out.paint |= ["input", "button", "select", "textarea", "progress", "meter"].iter().any(|name| dom.is_html(*node, name));
                let reach = (0..ElementState::COUNT).filter(|i| bits & (1 << i) != 0).map(|i| features.states[i]).max().unwrap_or_default();
                if reach == Reach::Subtree && !has {
                    let pairs = features.spread.iter().filter(|(bit, ..)| bits & (1 << bit) != 0).map(|(_, a, b)| (a, b));
                    out.spread(dom, features, *node, Spread::of(dom, *node, pairs));
                } else {
                    out.element(dom, features, *node, reach);
                }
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
                // A child that moved again has a later change: the removal records the place.
                let here = dom.parent(*child) == Some(*parent);
                if element && here {
                    out.roots.push((*child, true));
                }
                if element && has {
                    out.parents.push(*parent);
                }
                let place = here.then(|| Place { child: Some(*child), before: dom.prev_sibling(*child), after: dom.next_sibling(*child) });
                out.children(dom, features, *parent, place, element.then_some(|| crate::dom::form_names(dom, *child)), has);
            }
            Change::Remove { parent, next, element, forms } => {
                if dom.is_connected(*parent) {
                    if *element && has {
                        out.parents.push(*parent);
                    }
                    // A next sibling that went too has a later change: its removal records the place.
                    let place = match *next {
                        None => Some(Place { child: None, before: dom.children(*parent).last(), after: None }),
                        Some(n) if dom.parent(n) == Some(*parent) => Some(Place { child: None, before: dom.prev_sibling(n), after: Some(n) }),
                        Some(_) => None,
                    };
                    out.children(dom, features, *parent, place, element.then_some(|| forms.to_vec()), has);
                    out.auto_dir(dom, features, *parent);
                }
            }
            Change::Text(node) => {
                if let Some(parent) = dom.parent(*node).filter(|p| dom.is_connected(*p)) {
                    out.children(dom, features, parent, None, None::<fn() -> Vec<FormName>>, has);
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
            // The arguments of `:has()` read neither the styles nor the flat tree.
            Change::Restyle(_) | Change::Flat(_) if has => {}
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
