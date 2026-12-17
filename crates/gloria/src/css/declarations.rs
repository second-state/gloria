//! A CSS declaration block (CSSOM, section 6.6): the longhands of a `style` attribute or of a style rule with
//! their specified values as text. `CSSStyleDeclaration` reads and changes it.
//!
//! The block is for scripts only. The cascade parses the text of the attribute or of the sheet (`css::sheet`).

use super::properties::{all_sets, canonical_name, has_var, is_logical, logical_group, longhand_names, parse_all, shorthand, standard_name, Prop, SHORTHANDS};
use super::serialize::{declared, shorthand_text};
use cssparser::{AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserInput, ParserState, QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq)]
enum Value {
    /// The normal form of the value.
    Text(String),
    /// The longhand of a shorthand whose value has `var()`: the name and the text of the shorthand. The longhand
    /// itself has no text (CSS Variables 1, section 3.2).
    Pending(Rc<(String, String)>),
}

#[derive(Clone, Debug, PartialEq)]
struct Item {
    name: String,
    value: Value,
    important: bool,
}

/// What a declaration block can have.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BlockKind {
    /// Properties: a `style` attribute, a style rule, and the other rules.
    #[default]
    Style,
    /// The descriptors of an `@font-face` rule.
    FontFace,
    /// The properties of a keyframe: no `!important`, and no property of an animation but its timing function
    /// (CSS Animations 1, section 4).
    Keyframe,
    /// The properties of an `@position-try` rule.
    PositionTry,
    /// `result` and the custom properties of an `@function` rule.
    Function,
}

impl BlockKind {
    /// The kind of the block of a rule (`RuleText::kind`).
    pub(crate) fn of_rule(kind: &str) -> BlockKind {
        match kind {
            "font-face" => BlockKind::FontFace,
            "keyframe" => BlockKind::Keyframe,
            "position-try" => BlockKind::PositionTry,
            "function-declarations" => BlockKind::Function,
            _ => BlockKind::Style,
        }
    }
}

/// The longhands of a declaration block in the order of the block.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Block {
    items: Vec<Item>,
    kind: BlockKind,
    /// True in a document in quirks mode (`super::quirks`).
    quirk: bool,
}

/// The shorthands with their longhands in the preferred order of the serialization (CSSOM, "preferred order"): a
/// shorthand with more longhands is first.
fn preferred() -> &'static [(&'static str, Vec<&'static str>)] {
    static LIST: OnceLock<Vec<(&'static str, Vec<&'static str>)>> = OnceLock::new();
    LIST.get_or_init(|| {
        let mut list: Vec<_> = SHORTHANDS.iter().filter_map(|s| Some((*s, longhand_names(s)?))).collect();
        list.sort_by_key(|(_, longhands)| std::cmp::Reverse(longhands.len()));
        list
    })
}

/// True if the text is one value in a block: it has no `;` of its own, and each bracket and each string has its
/// end. The parser of a property finds this for the other values.
fn is_one_value(text: &str) -> bool {
    if !text.contains([';', '(', ')', '[', ']', '{', '}', '"', '\'', '\\', '/']) {
        return true;
    }
    let text = format!("--a:{text};--b:c");
    let mut input = ParserInput::new(&text);
    let mut parser = Parser::new(&mut input);
    let list: Vec<(String, String)> = RuleBodyParser::new(&mut parser, &mut Texts).flatten().collect();
    list.len() == 2 && list[1].0 == "--b" && list[1].1 == "c"
}

/// The longhands that a declaration sets. `None` if the property is not known or the value is not valid.
/// `name` is a standard name.
fn expand(name: &str, value: &str, quirk: bool) -> Option<Vec<(String, Value)>> {
    let value = value.trim_ascii();
    if name.starts_with("--") {
        let valid = is_one_value(value) && !super::sheet::has_bang(value) && super::vars::VarText::new(value).is_some();
        return valid.then(|| vec![(name.to_string(), Value::Text(value.to_string()))]);
    }
    if value.is_empty() || super::nests_too_deep(value) {
        return None;
    }
    if name == "all" && parse_all(value).is_some() {
        return Some(vec![(name.to_string(), Value::Text(value.to_ascii_lowercase()))]);
    }
    let mut input = ParserInput::new(value);
    if has_var(&mut Parser::new(&mut input)) {
        if !is_one_value(value) || super::vars::VarText::new(value).is_none() {
            return None;
        }
        return Some(match longhand_names(name) {
            Some(names) => {
                let pending = Rc::new((name.to_string(), value.to_string()));
                names.into_iter().map(|n| (n.to_string(), Value::Pending(pending.clone()))).collect()
            }
            None => vec![(name.to_string(), Value::Text(value.to_string()))],
        });
    }
    let value = if quirk { super::quirks::value(name, value) } else { value.into() };
    let list = declared(name, &value)?;
    let Some(names) = longhand_names(name) else {
        return Some(list.into_iter().map(|(_, text)| (name.to_string(), Value::Text(text))).collect());
    };
    // The parser gives the physical longhands; the block has the names of the shorthand.
    let physical = shorthand(canonical_name(name))?;
    Some(
        list.into_iter()
            .map(|(prop, text)| {
                let at = physical.iter().position(|p| *p == prop);
                let name = at.and_then(|i| names.get(i)).map_or(prop.name(), |n| n);
                (name.to_string(), Value::Text(text))
            })
            .collect(),
    )
}

/// True if the text is the name of a descriptor of `@font-face`.
pub(crate) fn is_descriptor(name: &str) -> bool {
    super::rule_text::FONT_DESCRIPTORS.contains(&name)
}

/// True if the shorthand `all` sets the longhand with this name.
fn is_in_all(name: &str) -> bool {
    !name.starts_with("--") && Prop::from_name(canonical_name(name)).is_some_and(all_sets)
}

struct Texts;

impl<'i> DeclarationParser<'i> for Texts {
    type Declaration = (String, String);
    type Error = ();

    fn parse_value<'t>(&mut self, name: CowRcStr<'i>, input: &mut Parser<'i, 't>, _start: &ParserState) -> Result<(String, String), ParseError<'i, ()>> {
        let start = input.position();
        while input.next_including_whitespace_and_comments().is_ok() {}
        Ok((name.to_string(), input.slice_from(start).trim_ascii().to_string()))
    }
}

/// An at-rule in the block is not a declaration.
impl<'i> AtRuleParser<'i> for Texts {
    type Prelude = ();
    type AtRule = (String, String);
    type Error = ();
}

impl<'i> QualifiedRuleParser<'i> for Texts {
    type Prelude = ();
    type QualifiedRule = (String, String);
    type Error = ();
}

impl<'i> RuleBodyItemParser<'i, (String, String), ()> for Texts {
    fn parse_declarations(&self) -> bool {
        true
    }
    fn parse_qualified(&self) -> bool {
        false
    }
}

impl Block {
    /// Parses the text of a declaration block. A declaration that is not valid is not in the result.
    pub fn parse(text: &str, quirk: bool) -> Block {
        Block::parse_as(text, BlockKind::Style, quirk)
    }

    /// The longhands of a declaration. `None`: the declaration is not valid in this block.
    fn expand(&self, name: &str, value: &str, important: bool) -> Option<Vec<(String, Value)>> {
        if important && self.kind != BlockKind::Style {
            return None;
        }
        if self.kind == BlockKind::FontFace {
            return Some(vec![(name.to_string(), Value::Text(super::rule_text::descriptor_value(name, value)?))]);
        }
        if self.kind == BlockKind::Function {
            let valid = super::functions::is_local(name, value) && is_one_value(value);
            return valid.then(|| vec![(name.to_string(), Value::Text(value.trim_ascii().to_string()))]);
        }
        if self.kind == BlockKind::PositionTry && !super::properties::position_try_property(name) {
            return None;
        }
        let mut list = expand(name, value, self.quirk)?;
        if self.kind == BlockKind::Keyframe {
            list.retain(|(name, _)| !name.starts_with("animation-") || name == "animation-timing-function");
        }
        Some(list)
    }

    fn longhands(&self, name: &str) -> Option<Vec<&'static str>> {
        if matches!(self.kind, BlockKind::FontFace | BlockKind::Function) { None } else { longhand_names(name) }
    }

    pub fn parse_as(text: &str, kind: BlockKind, quirk: bool) -> Block {
        let mut block = Block { items: Vec::new(), kind, quirk };
        let mut input = ParserInput::new(text);
        let mut parser = Parser::new(&mut input);
        // A later declaration of a longhand takes the place of the earlier one. A style can have thousands of
        // custom properties: the table finds the earlier declaration.
        let mut slots: Vec<Option<Item>> = Vec::new();
        let mut places: HashMap<String, usize> = HashMap::new();
        for (name, text) in RuleBodyParser::new(&mut parser, &mut Texts).flatten() {
            let name = if name.starts_with("--") { name } else { name.to_ascii_lowercase() };
            let (value, important) = super::sheet::split_priority(&text);
            let name = if matches!(kind, BlockKind::FontFace | BlockKind::Function) { Some(name) } else { standard_name(&name) };
            let Some(list) = name.and_then(|name| block.expand(&name, value, important)) else { continue };
            for (name, value) in list {
                if name == "all" {
                    // The shorthand takes the place of the longhands before it. It is one item of the block.
                    let removed = |i: &Item| (is_in_all(&i.name) || i.name == "all") && (important || !i.important);
                    for slot in slots.iter_mut().filter(|s| s.as_ref().is_some_and(removed)) {
                        places.remove(&slot.take().map_or(String::new(), |i| i.name));
                    }
                    if places.contains_key("all") {
                        continue;
                    }
                } else if !important && is_in_all(&name) && places.get("all").is_some_and(|at| slots[*at].as_ref().is_some_and(|i| i.important)) {
                    continue;
                }
                if let Some(old) = places.get(&name).copied() {
                    if !important && slots[old].as_ref().is_some_and(|i| i.important) {
                        continue;
                    }
                    slots[old] = None;
                }
                places.insert(name.clone(), slots.len());
                slots.push(Some(Item { name, value, important }));
            }
        }
        block.items = slots.into_iter().flatten().collect();
        block
    }

    /// The number of the longhands.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The name of the longhand with a number.
    pub fn name(&self, i: usize) -> Option<&str> {
        self.items.get(i).map(|i| i.name.as_str())
    }

    fn find(&self, name: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.name == name)
    }

    /// The declaration that gives a longhand its value: its own one, or `all`.
    fn source(&self, name: &str) -> Option<&Item> {
        self.find(name).or_else(|| if is_in_all(name) { self.find("all") } else { None })
    }

    /// The value of a property, or an empty text. `name` is a standard name (`standard_name`).
    pub fn value(&self, name: &str) -> String {
        // `all` is not the value of the block if a longhand has a declaration of its own.
        if name == "all" && self.items.iter().any(|i| is_in_all(&i.name)) {
            return String::new();
        }
        let Some(names) = self.longhands(name) else {
            return match self.source(name) {
                // The value of a longhand of `all: var(--a)` is not known.
                Some(Item { value: Value::Text(text), name: from, .. }) if from == name || parse_all(text).is_some() => text.clone(),
                _ => String::new(),
            };
        };
        let items: Option<Vec<&Item>> = names.iter().map(|n| self.source(n)).collect();
        let Some(items) = items.filter(|l| l.iter().all(|i| i.important == l[0].important)) else { return String::new() };
        if let Value::Pending(p) = &items[0].value {
            return if p.0 == name && items.iter().all(|i| i.value == items[0].value) { p.1.clone() } else { String::new() };
        }
        let texts: Option<Vec<&str>> = items
            .iter()
            .map(|i| match &i.value {
                Value::Text(text) if i.name != "all" || parse_all(text).is_some() => Some(text.as_str()),
                _ => None,
            })
            .collect();
        texts.and_then(|t| shorthand_text(name, &t, None)).unwrap_or_default()
    }

    /// True if each longhand of the property is in the block with `!important`.
    pub fn important(&self, name: &str) -> bool {
        match self.longhands(name) {
            Some(names) => names.iter().all(|n| self.source(n).is_some_and(|i| i.important)),
            None => self.source(name).is_some_and(|i| i.important),
        }
    }

    /// Sets a property. An empty value removes it. The result is true if the block changed.
    pub fn set(&mut self, name: &str, value: &str, important: bool) -> bool {
        if value.trim_ascii().is_empty() {
            return self.remove(name);
        }
        let Some(list) = self.expand(name, value, important) else { return false };
        let mut changed = false;
        if name == "all" {
            let before = self.items.len();
            self.items.retain(|i| !is_in_all(&i.name));
            changed = self.items.len() != before;
        }
        for (name, value) in list {
            let item = Item { name, value, important };
            let at = self.items.iter().position(|i| i.name == item.name);
            if at.is_some_and(|at| self.items[at] == item) {
                continue;
            }
            changed = true;
            let Some(at) = at else {
                self.items.push(item);
                continue;
            };
            // The declaration stays at its place, if no later declaration sets the same side with a name of the
            // other mapping (CSSOM, "set a CSS declaration"). A longhand goes out of a shorthand with `var()`
            // to the end: the text of the block has the shorthand before it.
            let group = logical_group(&item.name);
            let logical = is_logical(&item.name);
            let later = group.is_some() && self.items[at + 1..].iter().any(|i| is_logical(&i.name) != logical && logical_group(&i.name) == group);
            if later || matches!(self.items[at].value, Value::Pending(_)) {
                self.items.remove(at);
                self.items.push(item);
            } else {
                self.items[at] = item;
            }
        }
        changed
    }

    /// Removes a property. The result is true if the block had a part of it.
    pub fn remove(&mut self, name: &str) -> bool {
        let names = self.longhands(name);
        let before = self.items.len();
        self.items.retain(|i| match &names {
            _ if name == "all" => i.name != "all" && !is_in_all(&i.name),
            Some(names) => !names.contains(&i.name.as_str()),
            None => i.name != name,
        });
        self.items.len() != before
    }

    /// The text of the block (CSSOM, "serialize a CSS declaration block").
    pub fn text(&self) -> String {
        let mut out = String::new();
        let mut emit = |name: &str, value: &str, important: bool| {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(name);
            out.push_str(": ");
            out.push_str(value);
            out.push_str(if important { " !important;" } else { ";" });
        };
        let places: HashMap<&str, usize> = self.items.iter().enumerate().filter(|(_, i)| !i.name.starts_with("--")).map(|(k, i)| (i.name.as_str(), k)).collect();
        let mut done = vec![false; self.items.len()];
        for (k, item) in self.items.iter().enumerate() {
            if done[k] {
                continue;
            }
            let text = match &item.value {
                Value::Text(text) => text,
                Value::Pending(p) => {
                    // The longhands that another declaration set are after this one: they win over the shorthand.
                    for (i, done) in self.items.iter().zip(&mut done) {
                        *done |= i.value == item.value && i.important == item.important;
                    }
                    emit(&p.0, &p.1, item.important);
                    continue;
                }
            };
            let short = preferred().iter().filter(|(_, longhands)| longhands.contains(&item.name.as_str())).find_map(|(name, longhands)| {
                let at: Vec<usize> = longhands.iter().map(|n| places.get(n).copied()).collect::<Option<_>>()?;
                if at.iter().any(|i| done[*i] || self.items[*i].important != item.important) {
                    return None;
                }
                let texts: Vec<&str> = at
                    .iter()
                    .map(|i| match &self.items[*i].value {
                        Value::Text(text) => Some(text.as_str()),
                        Value::Pending(_) => None,
                    })
                    .collect::<Option<_>>()?;
                // A declaration between the longhands that sets the same side with a name of the other mapping.
                let last = at.iter().max().copied().unwrap_or(k);
                let logical = is_logical(name);
                let between = self.items[k..=last].iter().any(|i| {
                    !longhands.contains(&i.name.as_str())
                        && is_logical(&i.name) != logical
                        && logical_group(&i.name).is_some_and(|g| longhands.iter().any(|n| logical_group(n) == Some(g)))
                });
                if between {
                    return None;
                }
                Some((*name, shorthand_text(name, &texts, None)?, at))
            });
            match short {
                Some((name, value, at)) => {
                    at.into_iter().for_each(|i| done[i] = true);
                    emit(name, &value, item.important);
                }
                None => {
                    done[k] = true;
                    emit(&item.name, text, item.important);
                }
            }
        }
        out
    }
}
