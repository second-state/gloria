//! The regular expression engine: ES2025 22.2, and Annex B.1.2 for patterns without the u and v flags.
//!
//! This module does not use the interpreter. The `RegExp` built-in and the JS parser call it.
//!
//! # Interface
//!
//! ```text
//! Flags::parse(&[u16]) -> Result<Flags, String>        // rejects unknown flags, repeated flags, and u with v
//! Regex::new(pattern: &[u16], flags: Flags) -> Result<Regex, RegexError>
//! Regex::flags(&self) -> &Flags
//! Regex::capture_count(&self) -> usize                 // without group 0
//! Regex::group_names(&self) -> &[(String, usize)]      // name and group index, in source order
//! Regex::exec_at(&self, input, start, &mut budget) -> Result<Option<Vec<Option<(usize, usize)>>>, StepLimit>
//! Regex::find_from(&self, input, start, &mut budget)   // the same result; tries each position from `start`
//! ```
//!
//! - `RegexError::Syntax` is a JS `SyntaxError`. `RegexError::Unsupported` is a limit of this engine. It is not a JS error.
//! - `exec_at` matches at exactly `start`. It does not look at the flags g and y. The caller does the loop of
//!   RegExpBuiltinExec, or it calls `find_from`.
//! - A capture is a range of UTF-16 code unit indexes `(start, end)`. Index 0 of the result is the full match.
//! - With the u or v flag, a character is a code point. If `start` is between the two halves of a surrogate pair,
//!   the match starts at the first half (22.2.7.2 step 9: the input is a list of code points).
//! - `budget` counts steps. Each instruction and each character of a scan loop uses one step.
//!   When the budget is 0, the result is `Err(StepLimit)`. The budget also limits the memory of the backtrack stack.
//!
//! # Structure
//!
//! - `parser`: pattern text to a tree, with all early errors.
//! - `compiler`: tree to a flat program.
//! - `matcher`: runs the program with backtracking. It does not use recursion.
//! - `charset`: sets of characters, simple case folding and Canonicalize.
//! - `tables`, `strings_tables`: Unicode property data. `scripts/gen-regexp-tables.py` generates them.

mod charset;
mod compiler;
mod matcher;
mod parser;
mod strings_tables;
mod tables;

#[cfg(test)]
mod tests;

/// Whether a code point has a Unicode property. `name` is a text that `\p{...}` accepts. An unknown name gives `false`.
/// The case conversion of strings uses this for `Cased` and `Case_Ignorable`.
pub(crate) fn has_property(name: &str, c: u32) -> bool {
    let Ok(i) = tables::PROPERTIES.binary_search_by_key(&name, |(n, _)| n) else { return false };
    let ranges = tables::PROPERTIES[i].1;
    ranges.binary_search_by(|&(lo, hi)| {
        if c < lo {
            std::cmp::Ordering::Greater
        } else if c > hi {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Equal
        }
    }).is_ok()
}

/// The flags of a regular expression.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Flags {
    pub global: bool,
    pub ignore_case: bool,
    pub multiline: bool,
    pub dot_all: bool,
    pub unicode: bool,
    pub unicode_sets: bool,
    pub sticky: bool,
    pub has_indices: bool,
}

impl Flags {
    /// Read a flags string. An unknown flag, a repeated flag, and u together with v are errors.
    pub fn parse(s: &[u16]) -> Result<Flags, String> {
        let mut f = Flags::default();
        for &u in s {
            let slot = match char::from_u32(u as u32) {
                Some('d') => &mut f.has_indices,
                Some('g') => &mut f.global,
                Some('i') => &mut f.ignore_case,
                Some('m') => &mut f.multiline,
                Some('s') => &mut f.dot_all,
                Some('u') => &mut f.unicode,
                Some('v') => &mut f.unicode_sets,
                Some('y') => &mut f.sticky,
                _ => return Err("unknown regular expression flag".into()),
            };
            if *slot {
                return Err("repeated regular expression flag".into());
            }
            *slot = true;
        }
        if f.unicode && f.unicode_sets {
            return Err("the regular expression flags u and v are not permitted together".into());
        }
        Ok(f)
    }
}

/// The reason a pattern was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegexError {
    /// The pattern is not valid. This is a JS `SyntaxError`.
    Syntax(String),
    /// The pattern is valid, but the engine cannot run it. This is not a JS error.
    Unsupported(String),
}

/// The step budget reached 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepLimit;

/// The result of a match: one range for each group, in UTF-16 code unit indexes. Group 0 is the full match.
pub type Captures = Vec<Option<(usize, usize)>>;

/// A compiled regular expression.
#[derive(Debug)]
pub struct Regex {
    /// The bytes of the program and of the names.
    bytes: usize,
    program: compiler::Program,
    names: Vec<(String, usize)>,
    flags: Flags,
}

impl Regex {
    /// The bytes of the program.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn new(pattern: &[u16], flags: Flags) -> Result<Regex, RegexError> {
        if flags.unicode && flags.unicode_sets {
            return Err(RegexError::Syntax("the flags u and v are not permitted together".into()));
        }
        let parsed = parser::parse(pattern, &flags)?;
        let Some(program) = compiler::compile(&parsed, flags.unicode || flags.unicode_sets) else {
            return Err(RegexError::Unsupported(parser::TOO_DEEP.into()));
        };
        let bytes = program.bytes() + parsed.names.iter().map(|n| n.0.len() + 32).sum::<usize>() + std::mem::size_of::<Regex>();
        Ok(Regex { bytes, program, names: parsed.names, flags })
    }

    pub fn flags(&self) -> &Flags {
        &self.flags
    }

    /// The number of capture groups, without group 0.
    pub fn capture_count(&self) -> usize {
        self.program.groups - 1
    }

    /// The names of the named groups and their group indexes, in source order.
    /// A name can occur more than one time, if the groups are in different alternatives.
    pub fn group_names(&self) -> &[(String, usize)] {
        &self.names
    }

    /// Match at exactly `start`. There is no scan.
    pub fn exec_at(&self, input: &[u16], start: usize, budget: &mut u64) -> Result<Option<Captures>, StepLimit> {
        if start > input.len() {
            return Ok(None);
        }
        let mut m = matcher::Matcher::new(&self.program, input);
        let start = m.align(start);
        Ok(if m.run(start, budget)? { Some(m.captures()) } else { None })
    }

    /// Match at `start` or at the first later position that matches. The match state is allocated one time.
    pub fn find_from(&self, input: &[u16], start: usize, budget: &mut u64) -> Result<Option<Captures>, StepLimit> {
        if start > input.len() {
            return Ok(None);
        }
        let mut m = matcher::Matcher::new(&self.program, input);
        let mut pos = m.align(start);
        loop {
            if m.run(pos, budget)? {
                return Ok(Some(m.captures()));
            }
            if pos >= input.len() {
                return Ok(None);
            }
            pos = m.advance(pos);
        }
    }
}
