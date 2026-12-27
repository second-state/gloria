//! CSS: values, properties, style sheets, selector matching, and the cascade.

// A value parser returns no data in its error: CSS drops a declaration that does not parse.
#![allow(clippy::result_unit_err)]

pub(crate) mod bytes;
pub mod cascade;
pub mod color;
pub mod container;
pub mod counter;
pub(crate) mod custom;
pub mod declarations;
pub(crate) mod feature_values;
pub mod font_face;
pub mod grid;
pub(crate) mod invalidate;
pub mod math;
pub(crate) mod nest;
pub mod properties;
mod quirks;
pub mod registered;
pub(crate) mod rule_text;
pub mod select;
pub mod serialize;
mod shape;
pub mod sheet;
pub mod ua;
pub mod values;
pub mod functions;
pub mod vars;

/// The largest nesting of functions, parentheses, brackets, and braces in one declaration value or in one list
/// of selectors. A deeper item is not valid: the parser drops it.
///
/// It is a count, not the stack guard, for two reasons. The crate `selectors` parses and matches a nested
/// selector recursively, and Gloria cannot put the guard into that crate. A nested value makes a tree that
/// stays in the style sheet, and later code reads that tree when the stack has only its reserve.
pub const MAX_NESTING: usize = 32;

/// The stack that one level of nesting needs in the code that has no guard, in bytes. The parser of the
/// `selectors` crate uses 3.2 KB for each level of a selector (measured: its two recursive frames).
const NESTING_LEVEL_STACK: usize = 4096;

/// The levels of nesting that fit into the reserve of the stack guard.
const NESTING_IN_RESERVE: usize = 4;

/// True if the text nests blocks deeper than `MAX_NESTING`, or deeper than the free stack permits.
pub fn nests_too_deep(text: &str) -> bool {
    // Most texts have few brackets: they need no parser.
    if text.bytes().filter(|b| matches!(b, b'(' | b'[' | b'{')).count() <= NESTING_IN_RESERVE {
        return false;
    }
    // The largest depth below `depth`. The result is more than `MAX_NESTING` if the text is too deep.
    fn walk(input: &mut cssparser::Parser, depth: usize) -> usize {
        use cssparser::Token;
        let mut max = depth;
        while let Ok(token) = input.next_including_whitespace_and_comments() {
            if matches!(token, Token::Function(_) | Token::ParenthesisBlock | Token::SquareBracketBlock | Token::CurlyBracketBlock) {
                if depth == MAX_NESTING || gloria_js::guard::stack_low() {
                    return MAX_NESTING + 1;
                }
                let inner: Result<usize, cssparser::ParseError<()>> = input.parse_nested_block(|i| Ok(walk(i, depth + 1)));
                max = max.max(inner.unwrap_or(MAX_NESTING + 1));
                if max > MAX_NESTING {
                    return max;
                }
            }
        }
        max
    }
    let mut input = cssparser::ParserInput::new(text);
    let depth = walk(&mut cssparser::Parser::new(&mut input), 0);
    depth > MAX_NESTING || (depth > NESTING_IN_RESERVE && depth * NESTING_LEVEL_STACK > gloria_js::guard::stack_remaining())
}
