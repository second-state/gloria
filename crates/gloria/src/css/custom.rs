//! The computed values of the custom properties of one element (CSS Custom Properties 1, and CSS Properties and
//! Values API 1 for the registered ones).

use super::functions::{has_tainted_url, mark, without_marks, Env, Facts};
use super::registered::{self, Registry};
use super::values::Ctx;
use super::vars::{CustomMap, Found, Substitution, VarText};
use crate::layout::meter;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The values that the animations and the transitions give to custom properties. `None`: the property has no value.
pub(crate) type Effects = [(Rc<str>, Option<Rc<str>>)];

/// The declarations of one element, and the values that they read.
pub(super) struct Customs<'a> {
    pub declared: HashMap<&'a str, &'a VarText>,
    /// The values of the properties that no declaration sets.
    pub others: &'a CustomMap,
    pub parent: &'a CustomMap,
    pub registry: &'a Registry,
    /// The units of the element, for the registered properties.
    pub ctx: Ctx,
    /// The registered properties that have no value for `var()`: the cascade does not know the units yet, or the
    /// property is in a cycle with the font size or with the line height.
    pub held: HashSet<&'a str>,
    /// The values that win over the declarations.
    pub effects: &'a Effects,
    /// The bytes of the new texts. The meter has them until `drop`: the style that gets the texts counts them then.
    pub made: Cell<usize>,
    /// What the functions in the values read from the element.
    pub facts: Option<&'a Facts<'a>>,
    /// `ctx` has the font size of the element.
    pub units: bool,
}

impl Drop for Customs<'_> {
    fn drop(&mut self) {
        meter::sub(self.made.get());
    }
}

/// A property whose value waits for the values that it reads.
struct Frame<'a> {
    name: &'a str,
    text: &'a VarText,
    work: Substitution,
    /// The lowest place in the stack that the property reaches through a reference to a property that is in the stack. The
    /// property is in a cycle if the place is not above its own place. A property gives the place to the property
    /// that reads it when it goes away: a walk over the stack for each cycle makes the time quadratic.
    low: usize,
}

type Values<'a> = HashMap<&'a str, Option<Rc<str>>>;

impl<'a> Customs<'a> {
    /// The value of a property without a declaration: the inherited value or the initial value.
    fn unset(&self, name: &str) -> Option<Rc<str>> {
        match self.registry.get(name).filter(|r| !r.def.inherits) {
            Some(r) => r.initial.clone(),
            None => self.parent.get(name).cloned(),
        }
    }

    /// The computed values of the properties that the declarations and the effects set.
    pub(super) fn values(&self) -> Values<'a> {
        let mut done: Values<'a> = HashMap::with_capacity(self.declared.len() + self.effects.len());
        done.extend(self.effects.iter().map(|(name, value)| (&**name, value.clone())));
        for (&name, &text) in &self.declared {
            if !done.contains_key(name) {
                self.resolve(name, text, &mut done);
            }
        }
        for &name in &self.held {
            if self.declared.contains_key(name) {
                done.insert(name, self.unset(name));
            }
        }
        done
    }

    /// The value of a declaration that has no `var()`.
    fn plain(&self, name: &str, text: &VarText) -> Option<Rc<str>> {
        // A CSS-wide keyword is the full value (CSS Custom Properties, section 2.3). The initial value of a custom
        // property without a registration is the guaranteed-invalid value, so `var()` uses its fallback. No style sheet
        // of the user agent sets one, so `revert` and `revert-layer` are `unset`.
        let keyword = text.trim_ascii();
        if keyword.eq_ignore_ascii_case("initial") {
            return self.registry.get(name).and_then(|r| r.initial.clone());
        }
        if keyword.eq_ignore_ascii_case("inherit") {
            return self.parent.get(name).cloned();
        }
        if ["unset", "revert", "revert-layer"].iter().any(|k| keyword.eq_ignore_ascii_case(k)) {
            return self.unset(name);
        }
        self.computed(name, text.shared())
    }

    /// The computed value of a text in which each `var()` has its value.
    fn computed(&self, name: &str, text: Option<Rc<str>>) -> Option<Rc<str>> {
        let Some(r) = self.registry.get(name) else { return text };
        // The parser of the syntax reads each byte. A value that is not valid for the syntax is `unset` (CSS Properties
        // and Values API, section 2.4).
        let text = text.filter(|t| t.len() <= meter::text_room() && !has_tainted_url(t));
        let place = self.facts.map(|f| f.place).unwrap_or_default();
        let compute = |t: Rc<str>| super::math::with_element(name, Some(place), || r.def.compute(&without_marks(&t), &self.ctx)).0.map(|v| mark(v, &t));
        match text.and_then(compute).filter(|t| t.len() <= super::vars::MAX_VALUE_BYTES) {
            Some(value) => {
                self.count(value.len());
                Some(value.into())
            }
            None => self.unset(name),
        }
    }

    fn count(&self, bytes: usize) {
        meter::add(bytes);
        self.made.set(self.made.get() + bytes);
    }

    /// Finds the value of a property and of each property that it reads. A property in a cycle has no value. The chain of
    /// the properties is a list, not calls, so its length has no limit. Each property gets its value one time, so the
    /// time does not grow with the number of the paths.
    fn resolve(&self, name: &'a str, text: &'a VarText, done: &mut Values<'a>) {
        let frame = |name: &'a str, text: &'a VarText| Frame { name, text, work: Substitution::default(), low: usize::MAX };
        let mut stack = vec![frame(name, text)];
        let mut places: HashMap<&'a str, usize> = HashMap::from([(name, 0)]);
        let env = Env { facts: self.facts, registry: self.registry, ctx: &self.ctx, parent: self.parent, units: self.units, calls: Cell::new(0), locals: Cell::new(0) };
        while let Some(at) = stack.len().checked_sub(1) {
            let top = &mut stack[at];
            let mut next = None;
            let mut cycle = None;
            let in_cycle = top.low <= at;
            let end = !top.text.has_references() || top.work.run(top.text, &mut |name| {
                // `done` can have the value of such a property already: the order of the properties must not matter.
                if self.held.contains(name) {
                    return Found::Value(None);
                }
                match done.get(name) {
                    // The fallback of a property in a cycle does not run, so it makes no other cycle (as in Chrome).
                    Some(None) if in_cycle => return Found::Cycle,
                    Some(value) => return Found::Value(value.clone()),
                    None => {}
                }
                if let Some(&place) = places.get(name) {
                    cycle = Some(cycle.map_or(place, |c: usize| c.min(place)));
                    return Found::Cycle;
                }
                let Some((&name, &text)) = self.declared.get_key_value(name) else {
                    return Found::Value(self.others.get(name).cloned());
                };
                next = Some((name, text));
                Found::Later
            }, &env, None);
            if let Some(from) = cycle {
                top.low = top.low.min(from);
            }
            if let Some((name, text)) = next.filter(|_| !end) {
                places.insert(name, stack.len());
                stack.push(frame(name, text));
                continue;
            }
            let Some(Frame { name, text, work, low }) = stack.pop() else { break };
            places.remove(name);
            if let Some(reader) = stack.last_mut().filter(|_| low < at) {
                reader.low = reader.low.min(low);
            }
            let value = if low <= at {
                self.registry.get(name).and_then(|_| self.unset(name))
            } else if text.has_references() {
                let (value, new) = work.end(text);
                self.count(new);
                self.computed(name, value)
            } else {
                self.plain(name, text)
            };
            done.insert(name, value);
        }
    }

    /// True if a declaration has a function whose result can depend on the font of the element.
    pub(super) fn has_functions(&self) -> bool {
        self.declared.values().any(|t| t.has_functions())
    }

    /// The registered properties with a syntax whose text has a unit of `kinds`, also through `var()`.
    pub(super) fn with_units(&self, kinds: u8) -> HashSet<&'a str> {
        let mut readers: HashMap<&str, Vec<&'a str>> = HashMap::new();
        let mut todo: Vec<&'a str> = Vec::new();
        for (&name, &text) in &self.declared {
            for read in text.names() {
                readers.entry(read).or_default().push(name);
            }
            if text.units() & kinds != 0 {
                todo.push(name);
            }
        }
        let mut found: HashSet<&'a str> = HashSet::new();
        while let Some(name) = todo.pop() {
            if found.insert(name) {
                todo.extend(readers.get(name).into_iter().flatten().copied());
            }
        }
        found.retain(|name| self.registry.has_syntax(name));
        found
    }

    /// The properties with a declaration that a text reads, also through other properties.
    pub(super) fn read_by(&self, text: &VarText) -> HashSet<&'a str> {
        let mut seen: HashSet<&'a str> = HashSet::new();
        let mut todo: Vec<&str> = text.names().collect();
        while let Some(name) = todo.pop() {
            if let Some((&name, &text)) = self.declared.get_key_value(name) {
                if seen.insert(name) {
                    todo.extend(text.names());
                }
            }
        }
        seen
    }
}

impl VarText {
    /// The kinds of the units in the text (`registered::unit_kinds`).
    fn units(&self) -> u8 {
        self.units.get().unwrap_or_else(|| {
            let units = registered::unit_kinds(self);
            self.units.set(Some(units));
            units
        })
    }
}
