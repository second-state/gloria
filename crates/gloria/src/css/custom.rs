//! The computed values of the custom properties of one element (CSS Custom Properties 1, and CSS Properties and
//! Values API 1 for the registered ones).

use super::cascade::substitute;
use super::registered::Registry;
use super::values::Ctx;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The values that the animations and the transitions give to custom properties. `None`: the property has no value.
pub(crate) type Effects = [(Rc<str>, Option<String>)];

/// The declarations of one element, and the values that they read.
pub(super) struct Customs<'a> {
    pub declared: HashMap<&'a str, &'a str>,
    /// The values of the properties that no declaration sets.
    pub others: &'a HashMap<String, String>,
    pub parent: &'a HashMap<String, String>,
    pub registry: &'a Registry,
    /// The units of the element, for the registered properties.
    pub ctx: Ctx,
    /// The registered properties that have no value for `var()`: the cascade does not know the units yet, or the
    /// property is in a cycle with the font size or with the line height.
    pub held: HashSet<&'a str>,
    /// The values that win over the declarations.
    pub effects: &'a Effects,
}

impl Customs<'_> {
    /// The value of a property without a declaration: the inherited value or the initial value.
    fn unset(&self, name: &str) -> Option<String> {
        match self.registry.get(name).filter(|r| !r.def.inherits) {
            Some(r) => r.initial.clone(),
            None => self.parent.get(name).cloned(),
        }
    }

    /// The computed value of a property that a declaration or an effect sets.
    pub(super) fn value(&self, name: &str) -> Option<String> {
        if self.held.contains(name) {
            return self.unset(name);
        }
        self.resolve(name, &mut Vec::new())
    }

    /// Resolves the `var()` references in the value of a custom property. Returns `None` for a cycle, a missing name,
    /// or the guaranteed-invalid value.
    fn resolve(&self, name: &str, visiting: &mut Vec<String>) -> Option<String> {
        if let Some((_, value)) = self.effects.iter().find(|(n, _)| **n == *name) {
            return value.clone();
        }
        let Some(raw) = self.declared.get(name) else {
            return self.others.get(name).cloned();
        };
        if self.held.contains(name) {
            return None;
        }
        // A CSS-wide keyword is the full value (CSS Custom Properties, section 2.3). The initial value of a custom
        // property without a registration is the guaranteed-invalid value, so `var()` uses its fallback. No style sheet
        // of the user agent sets one, so `revert` and `revert-layer` are `unset`.
        let keyword = raw.trim_ascii();
        if keyword.eq_ignore_ascii_case("initial") {
            return self.registry.get(name).and_then(|r| r.initial.clone());
        }
        if keyword.eq_ignore_ascii_case("inherit") {
            return self.parent.get(name).cloned();
        }
        if ["unset", "revert", "revert-layer"].iter().any(|k| keyword.eq_ignore_ascii_case(k)) {
            return self.unset(name);
        }
        // A chain of `var()` that is too long for the stack (`gloria_js::guard`) has no value, as a cycle.
        if visiting.iter().any(|v| v == name) || crate::guard::stack_low() {
            return None;
        }
        visiting.push(name.to_string());
        let lookup = |n: &str| -> Option<String> {
            // The closure cannot borrow `visiting` two times, so it uses a copy.
            let mut inner = visiting.clone();
            self.resolve(n, &mut inner)
        };
        let result = substitute(raw, &lookup);
        visiting.pop();
        match self.registry.get(name) {
            // A value that is not valid for the syntax is `unset` (CSS Properties and Values API, section 2.4).
            Some(r) => result.and_then(|text| r.def.compute(&text, &self.ctx)).or_else(|| self.unset(name)),
            None => result,
        }
    }

    /// True if `f` is true for the text, or for the declaration of a property that a `var()` of it names. `f` gets
    /// the name of the property (empty for `text`) and its text.
    pub(super) fn reaches(&self, text: &str, f: &dyn Fn(&str, &str) -> bool) -> bool {
        if f("", text) {
            return true;
        }
        let mut seen: HashSet<&str> = HashSet::new();
        let mut todo = var_names(text);
        while let Some(name) = todo.pop() {
            let Some((name, text)) = self.declared.get_key_value(name) else { continue };
            if seen.insert(name) {
                if f(name, text) {
                    return true;
                }
                todo.extend(var_names(text));
            }
        }
        false
    }
}

/// The names in the `var()` functions of a text.
fn var_names(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find('(').map(|i| i + from) {
        if at >= 3 && text.as_bytes()[at - 3..at].eq_ignore_ascii_case(b"var") {
            let rest = &text[at + 1..];
            out.push(rest[..rest.find([',', ')']).unwrap_or(rest.len())].trim_ascii());
        }
        from = at + 1;
    }
    out
}
