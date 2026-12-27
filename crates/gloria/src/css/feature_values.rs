//! `@font-feature-values` (CSS Fonts 4, section 6.9): the names that a page gives to the numbers of OpenType features. The
//! functions of `font-variant-alternates` read them.

use crate::count::{shared_text, Deep, Kept, Text};
use crate::layout::meter::BLOCK;
use super::properties::{families_of_rule, is_wide_keyword};
use super::sheet::MediaList;
use super::values::parse_integer;
use crate::style::{Alternate, AlternateNames};
use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserInput, ParserState, QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser, Token,
};
use std::collections::HashMap;
use std::rc::Rc;

/// The largest number of names that the rules of a rule set give. The rules after it have no effect.
const MAX_NAMES: usize = 10_000;
/// The largest number of names in one function of `font-variant-alternates`.
const MAX_USES: usize = 100;

/// The blocks of the rule, in the order of its text: the name, and the largest number of values.
const BLOCKS: [(Alternate, &str, usize); 6] = [
    (Alternate::Annotation, "annotation", 1),
    (Alternate::Ornaments, "ornaments", 1),
    (Alternate::Stylistic, "stylistic", 1),
    (Alternate::Swash, "swash", 1),
    (Alternate::CharacterVariant, "character-variant", 2),
    (Alternate::Styleset, "styleset", usize::MAX),
];

type Values = Rc<[u32]>;

#[derive(Clone, Debug)]
pub(crate) struct FeatureValuesRule {
    families: Vec<String>,
    /// The names of each block of `BLOCKS` in their order.
    blocks: [Vec<(Rc<str>, Values)>; 6],
    pub media: Vec<Kept<MediaList>>,
    pub layer: Option<u32>,
}

impl Deep for FeatureValuesRule {
    fn deep(&self) -> usize {
        let one = |(name, values): &(Rc<str>, Values)| shared_text(name) + 2 * size_of::<usize>() + BLOCK + std::mem::size_of_val(&**values);
        let block = |list: &Vec<(Rc<str>, Values)>| if list.is_empty() { 0 } else { list.capacity() * size_of::<(Rc<str>, Values)>() + BLOCK };
        let blocks: usize = self.blocks.iter().map(|list| block(list) + list.iter().map(one).sum::<usize>()).sum();
        self.families.deep() + self.media.deep() + blocks
    }
}

/// The families in the prelude of the rule. A generic family is not valid.
pub(crate) fn parse_families(input: &mut Parser) -> Option<Vec<String>> {
    families_of_rule(input).filter(|_| input.is_exhausted())
}

impl FeatureValuesRule {
    /// Reads the block of a rule.
    pub(crate) fn parse(families: Vec<String>, media: Vec<Kept<MediaList>>, layer: Option<u32>, input: &mut Parser) -> FeatureValuesRule {
        let mut parser = Blocks { rule: FeatureValuesRule { families, blocks: Default::default(), media, layer } };
        for _ in RuleBodyParser::new(input, &mut parser) {}
        parser.rule
    }

    /// The rule of a text that has only it.
    pub(crate) fn from_text(text: &str) -> Option<FeatureValuesRule> {
        let mut input = ParserInput::new(text);
        let mut input = Parser::new(&mut input);
        let rule = |i: &mut Parser| {
            matches!(i.next().ok()?, Token::AtKeyword(name) if name.eq_ignore_ascii_case("font-feature-values")).then_some(())?;
            let families = i.parse_until_before(cssparser::Delimiter::CurlyBracketBlock, |i| parse_families(i).ok_or_else(|| i.new_custom_error::<(), ()>(()))).ok()?;
            i.expect_curly_bracket_block().ok()?;
            i.parse_nested_block(|i| Ok::<_, ParseError<()>>(FeatureValuesRule::parse(families, Vec::new(), None, i))).ok()
        };
        rule(&mut input)
    }

    pub(crate) fn families_text(&self) -> String {
        super::serialize::families_text(&self.families)
    }

    /// The rule with other families. Each part between two commas is a name.
    pub(crate) fn with_families(mut self, text: &str) -> FeatureValuesRule {
        self.families = text.split(',').map(|f| f.trim_ascii().to_string()).collect();
        self
    }

    /// The names of the block `block` with their values.
    pub(crate) fn names(&self, block: &str) -> &[(Rc<str>, Values)] {
        BLOCKS.iter().position(|b| b.1 == block).map_or(&[], |i| &self.blocks[i])
    }

    /// Gives a name of the block a value. No values: the name goes away. A list that is too long changes nothing.
    pub(crate) fn set(&mut self, block: &str, name: &str, values: &[u32]) {
        let Some(i) = BLOCKS.iter().position(|b| b.1 == block && values.len() <= b.2) else { return };
        let list = &mut self.blocks[i];
        let at = list.iter().position(|(n, _)| **n == *name);
        match at {
            Some(at) if values.is_empty() => _ = list.remove(at),
            Some(at) => list[at].1 = values.into(),
            None if values.is_empty() => {}
            None => list.push((name.into(), values.into())),
        }
    }

    pub(crate) fn clear(&mut self, block: &str) {
        if let Some(i) = BLOCKS.iter().position(|b| b.1 == block) {
            self.blocks[i].clear();
        }
    }

    pub(crate) fn css_text(&self) -> String {
        let mut out = format!("@font-feature-values {} {{ ", self.families_text());
        for ((_, block, _), names) in BLOCKS.iter().zip(&self.blocks).filter(|(_, names)| !names.is_empty()) {
            out.push_str(&format!("@{block} {{ "));
            for (name, values) in names {
                let _ = cssparser::serialize_identifier(name, &mut out);
                out.push(':');
                for v in values.iter() {
                    out.push_str(&format!(" {v}"));
                }
                out.push_str("; ");
            }
            out.push_str("} ");
        }
        out + "}"
    }
}

struct Blocks {
    rule: FeatureValuesRule,
}

/// The names of one block. One entry that is not valid makes the block not valid, as in Chrome.
fn parse_block(most: usize, input: &mut Parser) -> Result<Vec<(Rc<str>, Values)>, ()> {
    let mut out: Vec<(Rc<str>, Values)> = Vec::new();
    let mut places: HashMap<Rc<str>, usize> = HashMap::new();
    loop {
        while input.try_parse(|i| i.expect_semicolon()).is_ok() {}
        if input.is_exhausted() {
            return Ok(out);
        }
        let name: Rc<str> = (&**input.expect_ident().map_err(|_| ())?).into();
        input.expect_colon().map_err(|_| ())?;
        let mut values = Vec::new();
        while !input.is_exhausted() && input.try_parse(|i| i.expect_semicolon()).is_err() {
            values.push(parse_integer(input, 0)? as u32);
        }
        if values.is_empty() || values.len() > most {
            return Err(());
        }
        match places.get(&name) {
            Some(&at) => out[at].1 = values.into(),
            None => {
                places.insert(name.clone(), out.len());
                out.push((name, values.into()));
            }
        }
    }
}

impl<'i> AtRuleParser<'i> for Blocks {
    /// The index of the block in `BLOCKS`.
    type Prelude = usize;
    type AtRule = ();
    type Error = ();

    fn parse_prelude<'t>(&mut self, name: CowRcStr<'i>, input: &mut Parser<'i, 't>) -> Result<usize, ParseError<'i, ()>> {
        input.expect_exhausted()?;
        BLOCKS.iter().position(|b| name.eq_ignore_ascii_case(b.1)).ok_or_else(|| input.new_custom_error(()))
    }

    fn parse_block<'t>(&mut self, block: usize, _start: &ParserState, input: &mut Parser<'i, 't>) -> Result<(), ParseError<'i, ()>> {
        let names = parse_block(BLOCKS[block].2, input).map_err(|()| input.new_custom_error(()))?;
        let list = &mut self.rule.blocks[block];
        if list.is_empty() {
            *list = names;
            return Ok(());
        }
        // Two blocks with one name are one block.
        let places: HashMap<Rc<str>, usize> = list.iter().enumerate().map(|(i, (n, _))| (n.clone(), i)).collect();
        for (name, values) in names {
            match places.get(&name) {
                Some(&at) => list[at].1 = values,
                None => list.push((name, values)),
            }
        }
        Ok(())
    }
}

impl<'i> DeclarationParser<'i> for Blocks {
    type Declaration = ();
    type Error = ();
}

impl<'i> QualifiedRuleParser<'i> for Blocks {
    type Prelude = ();
    type QualifiedRule = ();
    type Error = ();
}

impl<'i> RuleBodyItemParser<'i, (), ()> for Blocks {
    fn parse_declarations(&self) -> bool {
        false
    }
    fn parse_qualified(&self) -> bool {
        false
    }
}

/// The names of a rule set, by the name of the family in lower case.
#[derive(Default)]
pub(crate) struct FeatureValues {
    families: HashMap<String, HashMap<(Alternate, Rc<str>), Values>>,
    count: usize,
}

impl Deep for FeatureValues {
    fn deep(&self) -> usize {
        self.families.deep()
    }
}

impl FeatureValues {
    /// Adds a rule that wins over the rules before it.
    pub(crate) fn add(&mut self, rule: &FeatureValuesRule) {
        for family in &rule.families {
            for ((kind, ..), names) in BLOCKS.iter().zip(&rule.blocks) {
                for (name, values) in names {
                    if self.count == MAX_NAMES {
                        return;
                    }
                    self.count += 1;
                    self.families.entry(key(family)).or_default().insert((*kind, name.clone()), values.clone());
                }
            }
        }
    }

    pub(crate) fn has(&self, family: &str) -> bool {
        !self.families.is_empty() && self.families.contains_key(&key(family))
    }

    /// The features of the names for the text of a family: the tag and the value.
    pub(crate) fn features(&self, family: &str, uses: &AlternateNames) -> Vec<([u8; 4], u32)> {
        let Some(values) = self.families.get(&key(family)) else { return Vec::new() };
        let mut out = Vec::new();
        for (kind, names) in uses.iter() {
            for name in names {
                let Some(found) = values.get(&(*kind, Rc::from(&**name))) else { continue };
                let first = found.first().copied().unwrap_or(0);
                let numbered = |tag: [u8; 2], n: u32| [tag[0], tag[1], b'0' + (n / 10) as u8, b'0' + (n % 10) as u8];
                match kind {
                    Alternate::Stylistic => out.push((*b"salt", first)),
                    Alternate::Swash => out.extend([(*b"swsh", first), (*b"cswh", first)]),
                    Alternate::Ornaments => out.push((*b"ornm", first)),
                    Alternate::Annotation => out.push((*b"nalt", first)),
                    // The numbers of the sets are 1 to 20, and the numbers of the variants are 1 to 99.
                    Alternate::Styleset => out.extend(found.iter().filter(|n| (1..=20).contains(*n)).map(|n| (numbered(*b"ss", *n), 1))),
                    Alternate::CharacterVariant if (1..=99).contains(&first) => out.push((numbered(*b"cv", first), found.get(1).copied().unwrap_or(1))),
                    Alternate::CharacterVariant | Alternate::HistoricalForms => {}
                }
            }
        }
        // A later entry of a tag wins: the list has each tag one time.
        out.sort_by_key(|(tag, _)| *tag);
        let last = out.iter().enumerate().filter(|(i, (tag, _))| out.get(i + 1).is_none_or(|next| next.0 != *tag));
        last.map(|(_, entry)| *entry).collect()
    }
}

fn key(family: &str) -> String {
    family.trim_matches('"').to_ascii_lowercase()
}

/// Parses one part of `font-variant-alternates`: `historical-forms`, or a function with names.
pub(super) fn alternate(input: &mut Parser) -> Result<(Alternate, Vec<Text>), ()> {
    if input.try_parse(|i| i.expect_ident_matching("historical-forms")).is_ok() {
        return Ok((Alternate::HistoricalForms, Vec::new()));
    }
    let function = input.expect_function().map_err(|_| ())?.clone();
    let kind = BLOCKS.iter().find(|b| function.eq_ignore_ascii_case(b.1)).ok_or(())?.0;
    let name = |i: &mut Parser| i.expect_ident().ok().filter(|n| !is_wide_keyword(n) && !n.eq_ignore_ascii_case("default")).map(|n| Text::from(&**n));
    let names = input.parse_nested_block(|i| i.parse_comma_separated(|i| name(i).ok_or_else(|| i.new_custom_error::<(), ()>(())))).map_err(|_| ())?;
    let most = if matches!(kind, Alternate::Styleset | Alternate::CharacterVariant) { MAX_USES } else { 1 };
    if names.len() > most { Err(()) } else { Ok((kind, names)) }
}

/// Adds a part to a list. A function can be there one time.
pub(super) fn add_alternate(list: &mut Vec<(Alternate, Vec<Text>)>, part: (Alternate, Vec<Text>)) -> Result<(), ()> {
    match list.binary_search_by_key(&part.0, |p| p.0) {
        Ok(_) if part.0 == Alternate::HistoricalForms => {}
        Ok(_) => return Err(()),
        Err(at) => list.insert(at, part),
    }
    Ok(())
}
