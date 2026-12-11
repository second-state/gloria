//! The pattern parser: the text of a pattern becomes a tree of `Node`.
//!
//! The grammar is ES2025 22.2.1. Without the u and v flags, the grammar of Annex B.1.2 applies.
//! The parser does all early error checks (22.2.1.1).
//! The parser also applies the flags i, m and s, because modifiers `(?i:...)` can change them in a part of the pattern.
//! Thus the tree has no flags: a character that ignores case is already a set.

use super::charset::{case_table, scf, CharSet, MAX_CP};
use super::strings_tables::STRING_PROPERTIES;
use super::tables::PROPERTIES;
use super::{Flags, RegexError};
use crate::unicode::{is_id_continue, is_id_start};

/// The value of `max` for a quantifier without an upper limit.
pub(super) const INF: u32 = u32::MAX;

/// The limit of nested groups and nested classes. It keeps the recursion of the parser and the compiler small.
const MAX_DEPTH: usize = 250;
/// The error of a pattern that is nested too deep for the stack of the thread (`guard`).
pub(super) const TOO_DEEP: &str = "groups nested too deep for the stack";

/// The limit of capture groups.
const MAX_GROUPS: usize = 0xFFFF;

#[derive(Debug)]
pub(super) enum Node {
    Empty,
    /// One character: a code point with the u or v flag, a code unit without them.
    Char(u32),
    Set { set: CharSet, invert: bool },
    /// `.` without the s flag: all characters but line terminators.
    Dot,
    /// `.` with the s flag.
    Any,
    Seq(Vec<Node>),
    Alt(Vec<Node>),
    /// A capture group. `index` starts at 1.
    Group { index: usize, node: Box<Node> },
    BackRef { groups: Vec<usize>, icase: bool },
    /// `\k<name>`. `id` is an index into `Parsed::named_refs`.
    NamedRef { id: usize, icase: bool },
    LineStart { multiline: bool },
    LineEnd { multiline: bool },
    /// `\b` and `\B`. `extra` adds U+017F and U+212A to the word characters (the flags u and i together).
    WordB { negate: bool, extra: bool },
    Look { behind: bool, negate: bool, node: Box<Node> },
    /// `first_group` and `group_count` give the capture groups in `node`.
    Repeat { min: u32, max: u32, greedy: bool, node: Box<Node>, first_group: usize, group_count: usize },
}

pub(super) struct Parsed {
    pub node: Node,
    /// The number of capture groups, without group 0.
    pub group_count: usize,
    /// The names of groups and their indexes, in source order.
    pub names: Vec<(String, usize)>,
    /// For each `\k<name>`: the groups that have this name.
    pub named_refs: Vec<Vec<usize>>,
}

type R<T> = Result<T, RegexError>;

fn syn<T>(msg: &str) -> R<T> {
    Err(RegexError::Syntax(msg.to_string()))
}

/// A set of characters and strings: the value of a class with the v flag.
#[derive(Clone, Default)]
struct ClassSet {
    chars: CharSet,
    /// Strings that do not have exactly one character.
    strings: Vec<Vec<u32>>,
}

enum ClassAtom {
    Char(u32),
    Set(CharSet),
}

enum Operand {
    Char(u32),
    /// The flag tells if the operand can contain strings (MayContainStrings in the specification).
    Set(ClassSet, bool),
}

struct Parser {
    s: Vec<u32>,
    i: usize,
    /// The u flag or the v flag.
    u: bool,
    v: bool,
    /// Named groups are active: `\k` is a named reference.
    n: bool,
    total_groups: usize,
    groups: usize,
    names: Vec<(String, usize)>,
    /// For each name: the alternatives that contain the group, as `(disjunction, alternative)`.
    name_paths: Vec<Vec<(u32, u32)>>,
    path: Vec<(u32, u32)>,
    next_disjunction: u32,
    ref_names: Vec<String>,
    icase: bool,
    multiline: bool,
    dot_all: bool,
    depth: usize,
}

fn is_lead(c: u32) -> bool {
    (0xD800..0xDC00).contains(&c)
}

fn is_trail(c: u32) -> bool {
    (0xDC00..0xE000).contains(&c)
}

fn pair(lead: u32, trail: u32) -> u32 {
    0x10000 + ((lead - 0xD800) << 10) + (trail - 0xDC00)
}

fn is_syntax_char(c: char) -> bool {
    matches!(c, '^' | '$' | '\\' | '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|')
}

fn hex(c: u32) -> Option<u32> {
    char::from_u32(c)?.to_digit(16)
}

fn digit(c: u32) -> Option<u32> {
    char::from_u32(c)?.to_digit(10)
}

/// Count the capture groups and look for a named group. This must be known before the parse, because
/// `\1` and `\k` change their meaning with it (Annex B.1.2).
fn prescan(s: &[u32], v: bool) -> (usize, bool) {
    let mut count = 0;
    let mut named = false;
    let mut class_depth = 0usize;
    let mut i = 0;
    let at = |k: usize| s.get(k).and_then(|&c| char::from_u32(c));
    while i < s.len() {
        match at(i) {
            Some('\\') => i += 1,
            Some('[') if class_depth == 0 || v => class_depth += 1,
            Some(']') => class_depth = class_depth.saturating_sub(1),
            Some('(') if class_depth == 0 => {
                if at(i + 1) != Some('?') {
                    count += 1;
                } else if at(i + 2) == Some('<') && !matches!(at(i + 3), Some('=') | Some('!')) {
                    count += 1;
                    named = true;
                }
            }
            _ => {}
        }
        i += 1;
    }
    (count, named)
}

pub(super) fn parse(pattern: &[u16], flags: &Flags) -> R<Parsed> {
    let u = flags.unicode || flags.unicode_sets;
    let mut s: Vec<u32> = Vec::with_capacity(pattern.len());
    let mut k = 0;
    while k < pattern.len() {
        let c = pattern[k] as u32;
        if u && is_lead(c) && k + 1 < pattern.len() && is_trail(pattern[k + 1] as u32) {
            s.push(pair(c, pattern[k + 1] as u32));
            k += 2;
        } else {
            s.push(c);
            k += 1;
        }
    }
    let (total_groups, named) = prescan(&s, flags.unicode_sets);
    if total_groups > MAX_GROUPS {
        return Err(RegexError::Unsupported("more than 65535 capture groups".into()));
    }
    let mut p = Parser {
        s,
        i: 0,
        u,
        v: flags.unicode_sets,
        n: u || named,
        total_groups,
        groups: 0,
        names: Vec::new(),
        name_paths: Vec::new(),
        path: Vec::new(),
        next_disjunction: 0,
        ref_names: Vec::new(),
        icase: flags.ignore_case,
        multiline: flags.multiline,
        dot_all: flags.dot_all,
        depth: 0,
    };
    let node = p.disjunction()?;
    if p.i < p.s.len() {
        return syn("unmatched ')'");
    }
    if p.groups != total_groups {
        return Err(RegexError::Unsupported("the group count of the pattern is not consistent".into()));
    }
    let mut named_refs = Vec::new();
    for name in &p.ref_names {
        let groups: Vec<usize> = p.names.iter().filter(|(n, _)| n == name).map(|&(_, i)| i).collect();
        if groups.is_empty() {
            return syn("a named reference to a group that does not exist");
        }
        named_refs.push(groups);
    }
    Ok(Parsed { node, group_count: total_groups, names: p.names, named_refs })
}

impl Parser {
    fn peek(&self) -> Option<u32> {
        self.s.get(self.i).copied()
    }

    /// The next character, for comparison with syntax characters. A lone surrogate becomes U+FFFD.
    fn peek_ch(&self) -> Option<char> {
        self.ch_at(self.i)
    }

    fn ch_at(&self, k: usize) -> Option<char> {
        self.s.get(k).map(|&c| char::from_u32(c).unwrap_or('\u{FFFD}'))
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c as u32) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn at2(&self, a: char, b: char) -> bool {
        self.ch_at(self.i) == Some(a) && self.ch_at(self.i + 1) == Some(b)
    }

    fn enter(&mut self) -> R<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(RegexError::Unsupported("groups nested more than 250 levels".into()));
        }
        if crate::guard::stack_low() {
            return Err(RegexError::Unsupported(TOO_DEEP.into()));
        }
        Ok(())
    }

    fn max_char(&self) -> u32 {
        if self.u {
            MAX_CP
        } else {
            0xFFFF
        }
    }

    // ---- Case ----

    /// MaybeSimpleCaseFolding: with the flags v and i, replace each character with its folded form.
    fn maybe_fold(&self, set: CharSet) -> CharSet {
        if self.v && self.icase {
            case_table(true).fold(&set)
        } else {
            set
        }
    }

    fn maybe_fold_char(&self, c: u32) -> u32 {
        if self.v && self.icase {
            scf(c)
        } else {
            c
        }
    }

    /// CharacterComplement: all characters that are not in the set.
    fn complement(&self, set: &CharSet) -> CharSet {
        let out = set.complement(self.max_char());
        if self.v && self.icase {
            out.subtract(&case_table(true).not_canonical())
        } else {
            out
        }
    }

    fn char_node(&self, c: u32) -> Node {
        if self.icase {
            let closed = case_table(self.u).close(&CharSet::single(c));
            if closed.as_single().is_none() {
                return Node::Set { set: closed, invert: false };
            }
        }
        Node::Char(c)
    }

    fn set_node(&self, set: CharSet, invert: bool) -> Node {
        let set = if self.icase { case_table(self.u).close(&set) } else { set };
        Node::Set { set, invert }
    }

    /// A class that can contain strings. The longest strings come first.
    fn class_node(&self, cs: ClassSet) -> Node {
        if cs.strings.is_empty() {
            return self.set_node(cs.chars, false);
        }
        let mut strings = cs.strings;
        strings.sort_by_key(|s| std::cmp::Reverse(s.len()));
        let mut alts = Vec::new();
        let mut has_empty = false;
        for s in &strings {
            if s.is_empty() {
                has_empty = true;
            } else {
                alts.push(Node::Seq(s.iter().map(|&c| self.char_node(c)).collect()));
            }
        }
        if !cs.chars.is_empty() {
            alts.push(self.set_node(cs.chars, false));
        }
        if has_empty {
            alts.push(Node::Empty);
        }
        Node::Alt(alts)
    }

    // ---- Disjunction, Alternative, Term ----

    fn disjunction(&mut self) -> R<Node> {
        let id = self.next_disjunction;
        self.next_disjunction += 1;
        let mut alts = Vec::new();
        let mut index = 0;
        loop {
            self.path.push((id, index));
            let a = self.alternative()?;
            self.path.pop();
            alts.push(a);
            if !self.eat('|') {
                break;
            }
            index += 1;
        }
        Ok(if alts.len() == 1 { alts.remove(0) } else { Node::Alt(alts) })
    }

    fn alternative(&mut self) -> R<Node> {
        let mut items = Vec::new();
        while let Some(c) = self.peek_ch() {
            if c == '|' || c == ')' {
                break;
            }
            items.push(self.term()?);
        }
        Ok(match items.len() {
            0 => Node::Empty,
            1 => items.remove(0),
            _ => Node::Seq(items),
        })
    }

    fn term(&mut self) -> R<Node> {
        let groups_before = self.groups;
        let c = self.s[self.i];
        let ch = self.peek_ch().unwrap_or('\u{FFFD}');
        let (atom, quantifiable) = match ch {
            '^' => {
                self.i += 1;
                (Node::LineStart { multiline: self.multiline }, false)
            }
            '$' => {
                self.i += 1;
                (Node::LineEnd { multiline: self.multiline }, false)
            }
            '(' => {
                self.i += 1;
                self.group()?
            }
            '\\' => {
                self.i += 1;
                self.atom_escape()?
            }
            '.' => {
                self.i += 1;
                (if self.dot_all { Node::Any } else { Node::Dot }, true)
            }
            '[' => {
                self.i += 1;
                if self.v {
                    let (cs, _) = self.class_v()?;
                    (self.class_node(cs), true)
                } else {
                    (self.class()?, true)
                }
            }
            '*' | '+' | '?' => return syn("nothing to repeat"),
            '{' => {
                if self.u {
                    return syn("a lone '{' is not permitted with the u flag");
                }
                if self.braces().is_some() {
                    return syn("nothing to repeat");
                }
                self.i += 1;
                (self.char_node(c), true)
            }
            '}' | ']' if self.u => return syn("a lone '}' or ']' is not permitted with the u flag"),
            _ => {
                self.i += 1;
                (self.char_node(c), true)
            }
        };
        if !quantifiable {
            return Ok(atom);
        }
        let (min, max) = match self.peek_ch() {
            Some('*') => {
                self.i += 1;
                (0, u64::MAX)
            }
            Some('+') => {
                self.i += 1;
                (1, u64::MAX)
            }
            Some('?') => {
                self.i += 1;
                (0, 1)
            }
            Some('{') => match self.braces() {
                Some(mm) => mm,
                None if self.u => return syn("incomplete quantifier"),
                None => return Ok(atom),
            },
            _ => return Ok(atom),
        };
        let greedy = !self.eat('?');
        if min > max {
            return syn("the numbers of the quantifier are out of order");
        }
        let clamp = |n: u64| if n >= INF as u64 { INF } else { n as u32 };
        Ok(Node::Repeat {
            // A minimum this large cannot match an input that fits in memory, unless the atom is empty.
            min: clamp(min).min(INF - 1),
            max: clamp(max),
            greedy,
            node: Box::new(atom),
            first_group: groups_before + 1,
            group_count: self.groups - groups_before,
        })
    }

    /// Try to read `{n}`, `{n,}` or `{n,m}` at the current position. If the text is not a quantifier, do not move.
    fn braces(&mut self) -> Option<(u64, u64)> {
        let start = self.i;
        let r = self.braces_inner();
        if r.is_none() {
            self.i = start;
        }
        r
    }

    fn braces_inner(&mut self) -> Option<(u64, u64)> {
        if !self.eat('{') {
            return None;
        }
        let min = self.decimal()?;
        let mut max = min;
        if self.eat(',') {
            max = if self.peek_ch() == Some('}') { u64::MAX } else { self.decimal()? };
        }
        if !self.eat('}') {
            return None;
        }
        Some((min, max))
    }

    /// Read decimal digits. The value saturates below `u64::MAX`.
    fn decimal(&mut self) -> Option<u64> {
        let mut n: Option<u64> = None;
        while let Some(d) = self.peek().and_then(digit) {
            n = Some(n.unwrap_or(0).saturating_mul(10).saturating_add(d as u64).min(u64::MAX - 1));
            self.i += 1;
        }
        n
    }

    /// The text after `(`. Return the node, and tell if a quantifier can follow.
    fn group(&mut self) -> R<(Node, bool)> {
        self.enter()?;
        let result = if self.eat('?') {
            match self.peek_ch() {
                Some(':') => {
                    self.i += 1;
                    (self.disjunction()?, true)
                }
                Some(c @ ('=' | '!')) => {
                    self.i += 1;
                    let node = Box::new(self.disjunction()?);
                    // Annex B: without the u flag, a quantifier can follow a lookahead.
                    (Node::Look { behind: false, negate: c == '!', node }, !self.u)
                }
                Some('<') if matches!(self.ch_at(self.i + 1), Some('=') | Some('!')) => {
                    let negate = self.ch_at(self.i + 1) == Some('!');
                    self.i += 2;
                    let node = Box::new(self.disjunction()?);
                    (Node::Look { behind: true, negate, node }, false)
                }
                Some('<') => {
                    self.i += 1;
                    let name = self.group_name()?;
                    for (k, (other, _)) in self.names.iter().enumerate() {
                        if *other == name && self.both_can_match(&self.name_paths[k]) {
                            return syn("two groups have the same name");
                        }
                    }
                    self.groups += 1;
                    let index = self.groups;
                    self.names.push((name, index));
                    self.name_paths.push(self.path.clone());
                    (Node::Group { index, node: Box::new(self.disjunction()?) }, true)
                }
                Some('i' | 'm' | 's' | '-') => (self.modifiers()?, true),
                _ => return syn("invalid group"),
            }
        } else {
            self.groups += 1;
            let index = self.groups;
            (Node::Group { index, node: Box::new(self.disjunction()?) }, true)
        };
        if !self.eat(')') {
            return syn("unterminated group");
        }
        self.depth -= 1;
        Ok(result)
    }

    /// MightBothParticipate: the group at the current position and a group with the path `other` can both
    /// match in one match. They cannot if they are in different alternatives of one disjunction.
    fn both_can_match(&self, other: &[(u32, u32)]) -> bool {
        for (a, b) in self.path.iter().zip(other) {
            if a.0 != b.0 {
                return true;
            }
            if a.1 != b.1 {
                return false;
            }
        }
        true
    }

    /// `(?ims-ims:...)`. The position is after `(?`.
    fn modifiers(&mut self) -> R<Node> {
        let mut add = [false; 3];
        let mut remove = [false; 3];
        let mut removing = false;
        loop {
            let k = match self.peek_ch() {
                Some('i') => 0,
                Some('m') => 1,
                Some('s') => 2,
                Some('-') if !removing => {
                    removing = true;
                    self.i += 1;
                    continue;
                }
                Some(':') => break,
                _ => return syn("invalid modifiers"),
            };
            if add[k] || remove[k] {
                return syn("a modifier flag occurs two times");
            }
            if removing {
                remove[k] = true;
            } else {
                add[k] = true;
            }
            self.i += 1;
        }
        self.i += 1;
        if removing && add == [false; 3] && remove == [false; 3] {
            return syn("modifiers without flags");
        }
        let saved = (self.icase, self.multiline, self.dot_all);
        let set = |flag: &mut bool, k: usize| {
            if add[k] {
                *flag = true;
            }
            if remove[k] {
                *flag = false;
            }
        };
        set(&mut self.icase, 0);
        set(&mut self.multiline, 1);
        set(&mut self.dot_all, 2);
        let node = self.disjunction();
        (self.icase, self.multiline, self.dot_all) = saved;
        node
    }

    /// A group name. The position is after `<`. The function consumes the final `>`.
    fn group_name(&mut self) -> R<String> {
        let mut name = String::new();
        loop {
            let Some(c) = self.peek() else {
                return syn("unterminated group name");
            };
            self.i += 1;
            if c == '>' as u32 {
                break;
            }
            let mut cp = c;
            if c == '\\' as u32 {
                if !self.eat('u') {
                    return syn("invalid escape in a group name");
                }
                match self.unicode_escape(true) {
                    Some(v) => cp = v,
                    None => return syn("invalid Unicode escape in a group name"),
                }
            } else if is_lead(c) && self.peek().is_some_and(is_trail) {
                cp = pair(c, self.s[self.i]);
                self.i += 1;
            }
            let ok = match char::from_u32(cp) {
                Some(ch) if name.is_empty() => ch == '$' || ch == '_' || is_id_start(ch),
                Some(ch) => ch == '$' || ch == '\u{200C}' || ch == '\u{200D}' || is_id_continue(ch),
                None => false,
            };
            if !ok {
                return syn("invalid character in a group name");
            }
            name.extend(char::from_u32(cp));
        }
        if name.is_empty() {
            return syn("empty group name");
        }
        Ok(name)
    }

    // ---- Escapes ----

    /// The text after `\u`. With `unicode`, `\u{...}` and a pair of surrogate escapes are permitted.
    /// If the text is not an escape, do not move.
    fn unicode_escape(&mut self, unicode: bool) -> Option<u32> {
        let start = self.i;
        let r = self.unicode_escape_inner(unicode);
        if r.is_none() {
            self.i = start;
        }
        r
    }

    fn hex4(&mut self) -> Option<u32> {
        let mut v = 0;
        for k in 0..4 {
            v = v * 16 + self.s.get(self.i + k).copied().and_then(hex)?;
        }
        self.i += 4;
        Some(v)
    }

    fn unicode_escape_inner(&mut self, unicode: bool) -> Option<u32> {
        if unicode && self.eat('{') {
            let mut v: u32 = 0;
            let mut digits = 0;
            while let Some(d) = self.peek().and_then(hex) {
                v = v * 16 + d;
                if v > MAX_CP {
                    return None;
                }
                digits += 1;
                self.i += 1;
            }
            if digits == 0 || !self.eat('}') {
                return None;
            }
            return Some(v);
        }
        let v = self.hex4()?;
        if unicode && is_lead(v) && self.at2('\\', 'u') {
            let save = self.i;
            self.i += 2;
            match self.hex4() {
                Some(t) if is_trail(t) => return Some(pair(v, t)),
                _ => self.i = save,
            }
        }
        Some(v)
    }

    /// A legacy octal escape (Annex B). The position is at the first octal digit.
    fn legacy_octal(&mut self) -> u32 {
        let oct = |c: Option<u32>| c.and_then(char::from_u32).and_then(|c| c.to_digit(8));
        let first = oct(self.peek()).unwrap_or(0);
        self.i += 1;
        let mut v = first;
        if let Some(d) = oct(self.peek()) {
            v = v * 8 + d;
            self.i += 1;
            if first <= 3 {
                if let Some(d) = oct(self.peek()) {
                    v = v * 8 + d;
                    self.i += 1;
                }
            }
        }
        v
    }

    /// CharacterEscape. The position is after `\`, and a character is there.
    /// `None` means: the `\` is a literal character and the function did not move (Annex B, `\c`).
    fn char_escape(&mut self, in_class: bool) -> R<Option<u32>> {
        let c = self.s[self.i];
        let ch = self.peek_ch().unwrap_or('\u{FFFD}');
        let v = match ch {
            't' => 9,
            'n' => 10,
            'v' => 11,
            'f' => 12,
            'r' => 13,
            'c' => {
                let next = self.ch_at(self.i + 1).unwrap_or('\u{FFFD}');
                if next.is_ascii_alphabetic() || (!self.u && in_class && (next.is_ascii_digit() || next == '_')) {
                    self.i += 2;
                    return Ok(Some(next as u32 % 32));
                }
                if self.u {
                    return syn("invalid control escape");
                }
                return Ok(None);
            }
            'x' => {
                let hi = self.s.get(self.i + 1).copied().and_then(hex);
                let lo = self.s.get(self.i + 2).copied().and_then(hex);
                match (hi, lo) {
                    (Some(hi), Some(lo)) => {
                        self.i += 3;
                        return Ok(Some(hi * 16 + lo));
                    }
                    _ if self.u => return syn("invalid hexadecimal escape"),
                    _ => c,
                }
            }
            'u' => {
                self.i += 1;
                match self.unicode_escape(self.u) {
                    Some(v) => return Ok(Some(v)),
                    None if self.u => return syn("invalid Unicode escape"),
                    None => return Ok(Some(c)),
                }
            }
            _ if self.u => {
                if is_syntax_char(ch) || ch == '/' || (in_class && ch == '-') {
                    c
                } else {
                    return syn("invalid escape");
                }
            }
            'k' if self.n => return syn("invalid named reference"),
            _ => c,
        };
        self.i += 1;
        Ok(Some(v))
    }

    /// `\d`, `\s`, `\w` and their complements.
    fn class_escape(&self, ch: char) -> CharSet {
        let base = match ch.to_ascii_lowercase() {
            'd' => CharSet::from_ranges(&[(0x30, 0x39)]),
            's' => CharSet::from_ranges(&[
                (0x9, 0xD),
                (0x20, 0x20),
                (0xA0, 0xA0),
                (0x1680, 0x1680),
                (0x2000, 0x200A),
                (0x2028, 0x2029),
                (0x202F, 0x202F),
                (0x205F, 0x205F),
                (0x3000, 0x3000),
                (0xFEFF, 0xFEFF),
            ]),
            _ => {
                let mut w = CharSet::from_ranges(&[(0x30, 0x39), (0x41, 0x5A), (0x5F, 0x5F), (0x61, 0x7A)]);
                if self.u && self.icase {
                    w.add(0x17F, 0x17F);
                    w.add(0x212A, 0x212A);
                }
                w
            }
        };
        let base = self.maybe_fold(base);
        if ch.is_ascii_uppercase() {
            self.complement(&base)
        } else {
            base
        }
    }

    /// `\p{...}` and `\P{...}`. The position is after `p`.
    fn property(&mut self, negate: bool) -> R<ClassSet> {
        if !self.eat('{') {
            return syn("invalid property escape");
        }
        let mut text = String::new();
        loop {
            match self.peek_ch() {
                Some('}') => break,
                Some(c) if c.is_ascii_alphanumeric() || c == '_' || c == '=' => text.push(c),
                _ => return syn("invalid property escape"),
            }
            self.i += 1;
        }
        self.i += 1;
        if let Ok(k) = PROPERTIES.binary_search_by(|e| e.0.cmp(text.as_str())) {
            let mut set = self.maybe_fold(CharSet::from_ranges(PROPERTIES[k].1));
            if negate {
                set = self.complement(&set);
            }
            return Ok(ClassSet { chars: set, strings: Vec::new() });
        }
        if let Ok(k) = STRING_PROPERTIES.binary_search_by(|e| e.0.cmp(text.as_str())) {
            if !self.v {
                return syn("a property of strings needs the v flag");
            }
            if negate {
                return syn("a property of strings cannot be negated");
            }
            let mut cs = ClassSet::default();
            for s in STRING_PROPERTIES[k].1 {
                let chars: Vec<u32> = s.chars().map(|c| self.maybe_fold_char(c as u32)).collect();
                self.add_string(&mut cs, chars);
            }
            return Ok(cs);
        }
        syn("unknown property name or value")
    }

    fn add_string(&self, cs: &mut ClassSet, s: Vec<u32>) {
        if s.len() == 1 {
            cs.chars.add(s[0], s[0]);
        } else if !cs.strings.contains(&s) {
            cs.strings.push(s);
        }
    }

    /// The text after `\`, not in a class. Return the node, and tell if a quantifier can follow.
    fn atom_escape(&mut self) -> R<(Node, bool)> {
        let Some(ch) = self.peek_ch() else {
            return syn("'\\' at the end of the pattern");
        };
        let c = self.s[self.i];
        let node = match ch {
            'b' | 'B' => {
                self.i += 1;
                return Ok((Node::WordB { negate: ch == 'B', extra: self.u && self.icase }, false));
            }
            '1'..='9' => {
                let start = self.i;
                let n = self.decimal().unwrap_or(0);
                if n <= self.total_groups as u64 {
                    Node::BackRef { groups: vec![n as usize], icase: self.icase }
                } else if self.u {
                    return syn("a reference to a group that does not exist");
                } else {
                    // Annex B: the text is a legacy octal escape or an identity escape.
                    self.i = start;
                    if ch >= '8' {
                        self.i += 1;
                        self.char_node(c)
                    } else {
                        let v = self.legacy_octal();
                        self.char_node(v)
                    }
                }
            }
            '0' => {
                if self.u {
                    self.i += 1;
                    if self.peek().and_then(digit).is_some() {
                        return syn("invalid decimal escape");
                    }
                    self.char_node(0)
                } else {
                    let v = self.legacy_octal();
                    self.char_node(v)
                }
            }
            'd' | 'D' | 's' | 'S' | 'w' | 'W' => {
                self.i += 1;
                self.set_node(self.class_escape(ch), false)
            }
            'p' | 'P' if self.u => {
                self.i += 1;
                let cs = self.property(ch == 'P')?;
                self.class_node(cs)
            }
            'k' if self.n => {
                self.i += 1;
                if !self.eat('<') {
                    return syn("invalid named reference");
                }
                let name = self.group_name()?;
                self.ref_names.push(name);
                Node::NamedRef { id: self.ref_names.len() - 1, icase: self.icase }
            }
            _ => match self.char_escape(false)? {
                Some(v) => self.char_node(v),
                None => self.char_node('\\' as u32),
            },
        };
        Ok((node, true))
    }

    // ---- Classes without the v flag ----

    /// A class. The position is after `[`.
    fn class(&mut self) -> R<Node> {
        let invert = self.eat('^');
        let mut set = CharSet::new();
        let add = |set: &mut CharSet, a: ClassAtom| match a {
            ClassAtom::Char(c) => set.add(c, c),
            ClassAtom::Set(s) => set.add_set(&s),
        };
        loop {
            match self.peek_ch() {
                None => return syn("unterminated character class"),
                Some(']') => break,
                _ => {}
            }
            let a = self.class_atom()?;
            if self.peek_ch() == Some('-') && !matches!(self.ch_at(self.i + 1), None | Some(']')) {
                self.i += 1;
                let b = self.class_atom()?;
                match (a, b) {
                    (ClassAtom::Char(x), ClassAtom::Char(y)) => {
                        if x > y {
                            return syn("the range of the character class is out of order");
                        }
                        set.add(x, y);
                    }
                    (a, b) => {
                        if self.u {
                            return syn("a character class escape cannot be the end of a range");
                        }
                        // Annex B: the `-` is a literal character.
                        add(&mut set, a);
                        set.add('-' as u32, '-' as u32);
                        add(&mut set, b);
                    }
                }
            } else {
                add(&mut set, a);
            }
        }
        self.i += 1;
        Ok(self.set_node(set, invert))
    }

    fn class_atom(&mut self) -> R<ClassAtom> {
        let c = self.s[self.i];
        self.i += 1;
        if c != '\\' as u32 {
            return Ok(ClassAtom::Char(c));
        }
        let Some(ch) = self.peek_ch() else {
            return syn("'\\' at the end of the pattern");
        };
        let c = self.s[self.i];
        Ok(match ch {
            'b' => {
                self.i += 1;
                ClassAtom::Char(8)
            }
            'd' | 'D' | 's' | 'S' | 'w' | 'W' => {
                self.i += 1;
                ClassAtom::Set(self.class_escape(ch))
            }
            'p' | 'P' if self.u => {
                self.i += 1;
                ClassAtom::Set(self.property(ch == 'P')?.chars)
            }
            '0'..='9' => {
                if self.u {
                    self.i += 1;
                    if ch != '0' || self.peek().and_then(digit).is_some() {
                        return syn("invalid decimal escape in a character class");
                    }
                    ClassAtom::Char(0)
                } else if ch >= '8' {
                    self.i += 1;
                    ClassAtom::Char(c)
                } else {
                    ClassAtom::Char(self.legacy_octal())
                }
            }
            _ => match self.char_escape(true)? {
                Some(v) => ClassAtom::Char(v),
                None => ClassAtom::Char('\\' as u32),
            },
        })
    }

    // ---- Classes with the v flag ----

    /// A class with the v flag. The position is after `[`.
    /// Return the set, and tell if it can contain strings (MayContainStrings).
    fn class_v(&mut self) -> R<(ClassSet, bool)> {
        self.enter()?;
        let invert = self.eat('^');
        let mut acc = ClassSet::default();
        let mut strings = false;
        if !self.eat(']') {
            let (first, first_strings, is_range) = self.class_v_item()?;
            acc = first;
            strings = first_strings;
            if self.at2('&', '&') || self.at2('-', '-') {
                let intersection = self.at2('&', '&');
                if is_range {
                    return syn("a range cannot be an operand of a set operation");
                }
                while !self.eat(']') {
                    let op_ok = if intersection { self.at2('&', '&') } else { self.at2('-', '-') };
                    if !op_ok {
                        return syn("invalid set operation in a character class");
                    }
                    self.i += 2;
                    if intersection && self.peek_ch() == Some('&') {
                        return syn("invalid set operation in a character class");
                    }
                    let (op, op_strings) = match self.class_v_operand()? {
                        Operand::Char(c) => {
                            let c = self.maybe_fold_char(c);
                            (ClassSet { chars: CharSet::single(c), strings: Vec::new() }, false)
                        }
                        Operand::Set(cs, m) => (cs, m),
                    };
                    if intersection {
                        acc.chars = acc.chars.intersect(&op.chars);
                        acc.strings.retain(|s| op.strings.contains(s));
                        strings = strings && op_strings;
                    } else {
                        acc.chars = acc.chars.subtract(&op.chars);
                        acc.strings.retain(|s| !op.strings.contains(s));
                    }
                }
            } else {
                loop {
                    match self.peek_ch() {
                        None => return syn("unterminated character class"),
                        Some(']') => break,
                        _ => {}
                    }
                    if self.at2('&', '&') || self.at2('-', '-') {
                        return syn("a set operation cannot follow a union in a character class");
                    }
                    let (item, item_strings, _) = self.class_v_item()?;
                    acc.chars.add_set(&item.chars);
                    for s in item.strings {
                        self.add_string(&mut acc, s);
                    }
                    strings |= item_strings;
                }
                self.i += 1;
            }
        }
        if invert {
            if strings {
                return syn("a negated character class cannot contain strings");
            }
            acc = ClassSet { chars: self.complement(&acc.chars), strings: Vec::new() };
        }
        self.depth -= 1;
        Ok((acc, strings))
    }

    /// One operand or one range. The last value tells if the item is a range.
    fn class_v_item(&mut self) -> R<(ClassSet, bool, bool)> {
        match self.class_v_operand()? {
            Operand::Set(cs, m) => Ok((cs, m, false)),
            Operand::Char(a) => {
                let mut set = CharSet::single(a);
                let mut is_range = false;
                if self.peek_ch() == Some('-') && !self.at2('-', '-') {
                    self.i += 1;
                    let Operand::Char(b) = self.class_v_operand()? else {
                        return syn("invalid range in a character class");
                    };
                    if a > b {
                        return syn("the range of the character class is out of order");
                    }
                    set = CharSet::from_ranges(&[(a, b)]);
                    is_range = true;
                }
                Ok((ClassSet { chars: self.maybe_fold(set), strings: Vec::new() }, false, is_range))
            }
        }
    }

    fn class_v_operand(&mut self) -> R<Operand> {
        let Some(ch) = self.peek_ch() else {
            return syn("unterminated character class");
        };
        if ch == '[' {
            self.i += 1;
            let (cs, m) = self.class_v()?;
            return Ok(Operand::Set(cs, m));
        }
        if ch != '\\' {
            return Ok(Operand::Char(self.class_set_char()?));
        }
        let plain = |chars: CharSet| Operand::Set(ClassSet { chars, strings: Vec::new() }, false);
        match self.ch_at(self.i + 1) {
            Some(e @ ('d' | 'D' | 's' | 'S' | 'w' | 'W')) => {
                self.i += 2;
                Ok(plain(self.class_escape(e)))
            }
            Some(e @ ('p' | 'P')) => {
                self.i += 2;
                let cs = self.property(e == 'P')?;
                let m = !cs.strings.is_empty();
                Ok(Operand::Set(cs, m))
            }
            Some('q') => {
                self.i += 2;
                if !self.eat('{') {
                    return syn("invalid '\\q' in a character class");
                }
                let mut cs = ClassSet::default();
                let mut strings = false;
                let mut current = Vec::new();
                loop {
                    match self.peek_ch() {
                        None => return syn("unterminated '\\q{' in a character class"),
                        Some(c @ ('|' | '}')) => {
                            self.i += 1;
                            strings |= current.len() != 1;
                            self.add_string(&mut cs, std::mem::take(&mut current));
                            if c == '}' {
                                break;
                            }
                        }
                        _ => {
                            let c = self.class_set_char()?;
                            current.push(self.maybe_fold_char(c));
                        }
                    }
                }
                Ok(Operand::Set(cs, strings))
            }
            _ => Ok(Operand::Char(self.class_set_char()?)),
        }
    }

    /// ClassSetCharacter.
    fn class_set_char(&mut self) -> R<u32> {
        let Some(ch) = self.peek_ch() else {
            return syn("unterminated character class");
        };
        let c = self.s[self.i];
        if ch != '\\' {
            if matches!(ch, '(' | ')' | '[' | ']' | '{' | '}' | '/' | '-' | '|') {
                return syn("a syntax character in a character class needs an escape");
            }
            let double = matches!(
                ch,
                '&' | '!' | '#' | '$' | '%' | '*' | '+' | ',' | '.' | ':' | ';' | '<' | '=' | '>' | '?' | '@' | '^' | '`' | '~'
            );
            if double && self.ch_at(self.i + 1) == Some(ch) {
                return syn("a reserved double punctuator in a character class");
            }
            self.i += 1;
            return Ok(c);
        }
        self.i += 1;
        let Some(e) = self.peek_ch() else {
            return syn("'\\' at the end of the pattern");
        };
        let c = self.s[self.i];
        match e {
            'b' => {
                self.i += 1;
                Ok(8)
            }
            '&' | '-' | '!' | '#' | '%' | ',' | ':' | ';' | '<' | '=' | '>' | '@' | '`' | '~' => {
                self.i += 1;
                Ok(c)
            }
            '0' => {
                self.i += 1;
                if self.peek().and_then(digit).is_some() {
                    return syn("invalid decimal escape in a character class");
                }
                Ok(0)
            }
            _ => match self.char_escape(true)? {
                Some(v) => Ok(v),
                None => syn("invalid escape in a character class"),
            },
        }
    }
}
