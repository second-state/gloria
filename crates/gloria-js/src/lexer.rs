//! The lexer.
//!
//! The lexer gives one token at a time. It does not know strict mode. It only marks legacy octal. The parser decides if that is an error.
//! The parser decides if `/` is division or a regular expression, and if `}` continues a template. Then the parser calls `rescan_regex` or `rescan_template`.

use crate::ast::{JsStr, Name};
use crate::parser::ParseError;
use crate::unicode::{is_id_continue, is_id_start, is_line_terminator, is_whitespace};
use std::rc::Rc;

type R<T> = Result<T, ParseError>;

fn err<T>(pos: usize, message: &str) -> R<T> {
    Err(ParseError::Syntax {
        name: "SyntaxError",
        message: message.into(),
        pos: pos as u32,
    })
}

/// The kind of a token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tk {
    Eof,
    /// Identifiers and all keywords. See `Token::kw` for the keyword.
    Ident,
    /// `#x`.
    Private,
    Num,
    BigInt,
    Str,
    /// One part of a template.
    Template,
    Regex,
    LBrace,
    RBrace,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Semi,
    Comma,
    Dot,
    Ellipsis,
    Question,
    QDot,
    Colon,
    Arrow,
    At,
    Lt,
    Gt,
    Le,
    Ge,
    EqEq,
    Ne,
    EqEqEq,
    NeEq,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    StarStar,
    PlusPlus,
    MinusMinus,
    Shl,
    Shr,
    UShr,
    Amp,
    Pipe,
    Caret,
    Bang,
    Tilde,
    AmpAmp,
    PipePipe,
    QQ,
    Assign,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,
    StarStarEq,
    ShlEq,
    ShrEq,
    UShrEq,
    AmpEq,
    PipeEq,
    CaretEq,
    AmpAmpEq,
    PipePipeEq,
    QQEq,
}

/// Keywords and words with a special meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kw {
    None,
    // Words that are always reserved.
    Break,
    Case,
    Catch,
    Class,
    Const,
    Continue,
    Debugger,
    Default,
    Delete,
    Do,
    Else,
    Enum,
    Export,
    Extends,
    False,
    Finally,
    For,
    Function,
    If,
    Import,
    In,
    Instanceof,
    New,
    Null,
    Return,
    Super,
    Switch,
    This,
    Throw,
    True,
    Try,
    Typeof,
    Var,
    Void,
    While,
    With,
    // Words that are reserved only in strict mode.
    Implements,
    Interface,
    Let,
    Package,
    Private,
    Protected,
    Public,
    Static,
    Yield,
    // Words that depend on the context.
    Await,
    Async,
    Of,
    Get,
    Set,
    Target,
    Meta,
    Accessor,
    Using,
    Eval,
    Arguments,
}

impl Kw {
    pub fn of(s: &str) -> Kw {
        match s {
            "break" => Kw::Break,
            "case" => Kw::Case,
            "catch" => Kw::Catch,
            "class" => Kw::Class,
            "const" => Kw::Const,
            "continue" => Kw::Continue,
            "debugger" => Kw::Debugger,
            "default" => Kw::Default,
            "delete" => Kw::Delete,
            "do" => Kw::Do,
            "else" => Kw::Else,
            "enum" => Kw::Enum,
            "export" => Kw::Export,
            "extends" => Kw::Extends,
            "false" => Kw::False,
            "finally" => Kw::Finally,
            "for" => Kw::For,
            "function" => Kw::Function,
            "if" => Kw::If,
            "import" => Kw::Import,
            "in" => Kw::In,
            "instanceof" => Kw::Instanceof,
            "new" => Kw::New,
            "null" => Kw::Null,
            "return" => Kw::Return,
            "super" => Kw::Super,
            "switch" => Kw::Switch,
            "this" => Kw::This,
            "throw" => Kw::Throw,
            "true" => Kw::True,
            "try" => Kw::Try,
            "typeof" => Kw::Typeof,
            "var" => Kw::Var,
            "void" => Kw::Void,
            "while" => Kw::While,
            "with" => Kw::With,
            "implements" => Kw::Implements,
            "interface" => Kw::Interface,
            "let" => Kw::Let,
            "package" => Kw::Package,
            "private" => Kw::Private,
            "protected" => Kw::Protected,
            "public" => Kw::Public,
            "static" => Kw::Static,
            "yield" => Kw::Yield,
            "await" => Kw::Await,
            "async" => Kw::Async,
            "of" => Kw::Of,
            "get" => Kw::Get,
            "set" => Kw::Set,
            "target" => Kw::Target,
            "meta" => Kw::Meta,
            "accessor" => Kw::Accessor,
            "using" => Kw::Using,
            "eval" => Kw::Eval,
            "arguments" => Kw::Arguments,
            _ => Kw::None,
        }
    }

    /// Words that are always reserved.
    pub fn is_reserved(self) -> bool {
        (self as u8) >= (Kw::Break as u8) && (self as u8) <= (Kw::With as u8)
    }

    /// Words that are reserved only in strict mode.
    pub fn is_strict_reserved(self) -> bool {
        (self as u8) >= (Kw::Implements as u8) && (self as u8) <= (Kw::Yield as u8)
    }
}

/// The value of a token.
#[derive(Debug, Clone)]
pub enum Val {
    None,
    Name(Name),
    Num(f64),
    Str(JsStr),
    /// Decimal digits.
    Big(Rc<str>),
    Tpl {
        cooked: Option<JsStr>,
        raw: JsStr,
        tail: bool,
    },
    Regex {
        pattern: JsStr,
        flags: JsStr,
    },
}

#[derive(Debug, Clone)]
pub struct Token {
    pub kind: Tk,
    pub kw: Kw,
    pub start: u32,
    pub end: u32,
    /// There is a line terminator before the token.
    pub nl_before: bool,
    /// The identifier contains a `\u` escape.
    pub escaped: bool,
    /// The number is legacy octal (`017`, `089`), or the string contains a legacy octal escape.
    pub octal: bool,
    pub val: Val,
}

impl Token {
    /// The token is this keyword, and it has no escape.
    pub fn is_kw(&self, kw: Kw) -> bool {
        self.kind == Tk::Ident && self.kw == kw && !self.escaped
    }

    /// The name of an identifier or a private name.
    pub fn name(&self) -> Name {
        match &self.val {
            Val::Name(n) => n.clone(),
            _ => Rc::from(""),
        }
    }
}

/// The lone surrogates of a source text: the byte position of each `U+FFFD` that replaces one, and the code unit.
/// The positions are in increasing order.
pub type LoneSurrogates = [(u32, u16)];

/// Convert a JavaScript string to source text. A Rust string cannot hold a lone surrogate.
/// Thus `U+FFFD` replaces each one, and the second result records the code unit.
/// The lexer puts the code unit back in a string literal, a template, and a regular expression literal.
/// At all other locations a lone surrogate and `U+FFFD` have the same effect.
pub fn source_from_utf16(units: &[u16]) -> (String, Vec<(u32, u16)>) {
    let mut out = String::with_capacity(units.len());
    let mut lone = Vec::new();
    for r in char::decode_utf16(units.iter().copied()) {
        match r {
            Ok(c) => out.push(c),
            Err(e) => {
                lone.push((out.len() as u32, e.unpaired_surrogate()));
                out.push('\u{FFFD}');
            }
        }
    }
    (out, lone)
}

#[derive(Clone)]
pub struct Lexer<'a> {
    src: &'a str,
    /// See `source_from_utf16`. This is empty for source text that the host gives.
    lone: &'a LoneSurrogates,
    pos: usize,
    /// Accept HTML comments (only in scripts).
    html: bool,
    /// This line has only white space and comments until now. `-->` is a comment only in this state.
    line_start: bool,
    /// An identifier or a private name without escapes and with only ASCII characters has no value (`Val::None`):
    /// the reader takes its text from the source. This saves an allocation for each name (`parser/skip.rs`).
    pub(crate) bare: bool,
}

fn hex_val(b: u8) -> Option<u32> {
    match b {
        b'0'..=b'9' => Some((b - b'0') as u32),
        b'a'..=b'f' => Some((b - b'a') as u32 + 10),
        b'A'..=b'F' => Some((b - b'A') as u32 + 10),
        _ => None,
    }
}

fn push_cp(out: &mut Vec<u16>, cp: u32) {
    if cp < 0x10000 {
        // Keep a lone surrogate as it is.
        out.push(cp as u16);
    } else {
        let c = cp - 0x10000;
        out.push(0xD800 + (c >> 10) as u16);
        out.push(0xDC00 + (c & 0x3FF) as u16);
    }
}

fn push_char(out: &mut Vec<u16>, c: char) {
    let mut buf = [0u16; 2];
    out.extend_from_slice(c.encode_utf16(&mut buf));
}

pub fn utf16(s: &str) -> JsStr {
    s.encode_utf16().collect::<Vec<u16>>().into()
}

fn is_ident_start_char(c: char) -> bool {
    c == '$' || c == '_' || is_id_start(c)
}

fn is_ident_part_char(c: char) -> bool {
    c == '$' || c == '\u{200C}' || c == '\u{200D}' || is_id_continue(c)
}

/// Convert a digit string in a given radix to a decimal digit string.
fn radix_to_decimal(digits: &str, radix: u32) -> String {
    // Little-endian. Each limb holds 9 decimal digits.
    const BASE: u64 = 1_000_000_000;
    let mut limbs: Vec<u32> = vec![0];
    for b in digits.bytes() {
        let mut carry = hex_val(b).unwrap_or(0) as u64;
        for limb in limbs.iter_mut() {
            let v = *limb as u64 * radix as u64 + carry;
            *limb = (v % BASE) as u32;
            carry = v / BASE;
        }
        if carry > 0 {
            limbs.push(carry as u32);
        }
    }
    let mut s = String::new();
    for (i, limb) in limbs.iter().rev().enumerate() {
        if i == 0 {
            s.push_str(&limb.to_string());
        } else {
            s.push_str(&format!("{limb:09}"));
        }
    }
    s
}

impl<'a> Lexer<'a> {
    pub fn new(src: &'a str, lone: &'a LoneSurrogates, html_comments: bool) -> Lexer<'a> {
        let mut lx = Lexer {
            src,
            lone,
            pos: 0,
            html: html_comments,
            line_start: true,
            bare: false,
        };
        // A first line that starts with `#!` is a comment.
        if src.starts_with("#!") {
            lx.skip_line();
        }
        lx
    }

    /// Continue at the byte `at` of the text. A token starts there.
    pub(crate) fn go_to(&mut self, at: u32) {
        self.pos = at as usize;
        self.line_start = false;
    }

    #[inline]
    fn b(&self, off: usize) -> u8 {
        *self.src.as_bytes().get(self.pos + off).unwrap_or(&0)
    }

    /// Add to `out` the character `c` that is at the byte position `at` of the source.
    fn push_src(&self, out: &mut Vec<u16>, c: char, at: usize) {
        if c == '\u{FFFD}' && !self.lone.is_empty() {
            if let Ok(i) = self.lone.binary_search_by_key(&(at as u32), |l| l.0) {
                out.push(self.lone[i].1);
                return;
            }
        }
        push_char(out, c);
    }

    /// The code units of the source from `start` to `end`.
    fn src_utf16(&self, start: usize, end: usize) -> JsStr {
        if self.lone.is_empty() {
            return utf16(&self.src[start..end]);
        }
        let mut out = Vec::new();
        for (i, c) in self.src[start..end].char_indices() {
            self.push_src(&mut out, c, start + i);
        }
        out.into()
    }

    #[inline]
    fn eof(&self) -> bool {
        self.pos >= self.src.len()
    }

    #[inline]
    fn ch(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn skip_line(&mut self) {
        while let Some(c) = self.ch() {
            if is_line_terminator(c) {
                break;
            }
            self.pos += c.len_utf8();
        }
    }

    /// Skip white space and comments. Return true if the skipped text contains a line terminator.
    fn skip_trivia(&mut self) -> R<bool> {
        let mut nl = false;
        loop {
            match self.b(0) {
                b' ' | b'\t' | 0x0B | 0x0C => self.pos += 1,
                b'\n' | b'\r' => {
                    nl = true;
                    self.line_start = true;
                    self.pos += 1;
                }
                b'/' if self.b(1) == b'/' => self.skip_line(),
                b'/' if self.b(1) == b'*' => {
                    let start = self.pos;
                    self.pos += 2;
                    loop {
                        if self.eof() {
                            return err(start, "unterminated comment");
                        }
                        if self.b(0) == b'*' && self.b(1) == b'/' {
                            self.pos += 2;
                            break;
                        }
                        let c = self.ch().unwrap_or('\0');
                        if is_line_terminator(c) {
                            nl = true;
                            self.line_start = true;
                        }
                        self.pos += c.len_utf8();
                    }
                }
                b'<' if self.html && self.src[self.pos..].starts_with("<!--") => self.skip_line(),
                b'-' if self.html && self.line_start && self.src[self.pos..].starts_with("-->") => {
                    self.skip_line()
                }
                c if c >= 0x80 => {
                    let c = self.ch().unwrap_or('\0');
                    if is_whitespace(c) {
                        self.pos += c.len_utf8();
                    } else if is_line_terminator(c) {
                        nl = true;
                        self.line_start = true;
                        self.pos += c.len_utf8();
                    } else {
                        break;
                    }
                }
                _ => break,
            }
        }
        Ok(nl)
    }

    fn tok(&self, kind: Tk, start: usize, nl: bool, val: Val) -> Token {
        Token {
            kind,
            kw: Kw::None,
            start: start as u32,
            end: self.pos as u32,
            nl_before: nl,
            escaped: false,
            octal: false,
            val,
        }
    }

    /// Give the next token. `/` is division.
    pub fn next_token(&mut self) -> R<Token> {
        let nl = self.skip_trivia()?;
        let start = self.pos;
        if self.eof() {
            return Ok(self.tok(Tk::Eof, start, nl, Val::None));
        }
        self.line_start = false;
        let c = self.b(0);
        let (kind, len) = match c {
            b'a'..=b'z' | b'A'..=b'Z' | b'$' | b'_' | b'\\' => {
                return self.ident(start, nl, Tk::Ident)
            }
            b'0'..=b'9' => return self.number(start, nl),
            b'"' | b'\'' => return self.string(start, nl),
            b'`' => {
                self.pos += 1;
                return self.template(start, nl);
            }
            b'#' => {
                self.pos += 1;
                return self.ident(start, nl, Tk::Private);
            }
            b'.' => {
                if self.b(1).is_ascii_digit() {
                    return self.number(start, nl);
                }
                if self.b(1) == b'.' && self.b(2) == b'.' {
                    (Tk::Ellipsis, 3)
                } else {
                    (Tk::Dot, 1)
                }
            }
            b'{' => (Tk::LBrace, 1),
            b'}' => (Tk::RBrace, 1),
            b'(' => (Tk::LParen, 1),
            b')' => (Tk::RParen, 1),
            b'[' => (Tk::LBracket, 1),
            b']' => (Tk::RBracket, 1),
            b';' => (Tk::Semi, 1),
            b',' => (Tk::Comma, 1),
            b':' => (Tk::Colon, 1),
            b'~' => (Tk::Tilde, 1),
            b'@' => (Tk::At, 1),
            b'?' => match (self.b(1), self.b(2)) {
                (b'?', b'=') => (Tk::QQEq, 3),
                (b'?', _) => (Tk::QQ, 2),
                // The `?.` in `a?.5:1` is not an optional chain.
                (b'.', d) if !d.is_ascii_digit() => (Tk::QDot, 2),
                _ => (Tk::Question, 1),
            },
            b'<' => match (self.b(1), self.b(2)) {
                (b'<', b'=') => (Tk::ShlEq, 3),
                (b'<', _) => (Tk::Shl, 2),
                (b'=', _) => (Tk::Le, 2),
                _ => (Tk::Lt, 1),
            },
            b'>' => match (self.b(1), self.b(2), self.b(3)) {
                (b'>', b'>', b'=') => (Tk::UShrEq, 4),
                (b'>', b'>', _) => (Tk::UShr, 3),
                (b'>', b'=', _) => (Tk::ShrEq, 3),
                (b'>', _, _) => (Tk::Shr, 2),
                (b'=', _, _) => (Tk::Ge, 2),
                _ => (Tk::Gt, 1),
            },
            b'=' => match (self.b(1), self.b(2)) {
                (b'=', b'=') => (Tk::EqEqEq, 3),
                (b'=', _) => (Tk::EqEq, 2),
                (b'>', _) => (Tk::Arrow, 2),
                _ => (Tk::Assign, 1),
            },
            b'!' => match (self.b(1), self.b(2)) {
                (b'=', b'=') => (Tk::NeEq, 3),
                (b'=', _) => (Tk::Ne, 2),
                _ => (Tk::Bang, 1),
            },
            b'+' => match self.b(1) {
                b'+' => (Tk::PlusPlus, 2),
                b'=' => (Tk::PlusEq, 2),
                _ => (Tk::Plus, 1),
            },
            b'-' => match self.b(1) {
                b'-' => (Tk::MinusMinus, 2),
                b'=' => (Tk::MinusEq, 2),
                _ => (Tk::Minus, 1),
            },
            b'*' => match (self.b(1), self.b(2)) {
                (b'*', b'=') => (Tk::StarStarEq, 3),
                (b'*', _) => (Tk::StarStar, 2),
                (b'=', _) => (Tk::StarEq, 2),
                _ => (Tk::Star, 1),
            },
            b'/' => match self.b(1) {
                b'=' => (Tk::SlashEq, 2),
                _ => (Tk::Slash, 1),
            },
            b'%' => match self.b(1) {
                b'=' => (Tk::PercentEq, 2),
                _ => (Tk::Percent, 1),
            },
            b'&' => match (self.b(1), self.b(2)) {
                (b'&', b'=') => (Tk::AmpAmpEq, 3),
                (b'&', _) => (Tk::AmpAmp, 2),
                (b'=', _) => (Tk::AmpEq, 2),
                _ => (Tk::Amp, 1),
            },
            b'|' => match (self.b(1), self.b(2)) {
                (b'|', b'=') => (Tk::PipePipeEq, 3),
                (b'|', _) => (Tk::PipePipe, 2),
                (b'=', _) => (Tk::PipeEq, 2),
                _ => (Tk::Pipe, 1),
            },
            b'^' => match self.b(1) {
                b'=' => (Tk::CaretEq, 2),
                _ => (Tk::Caret, 1),
            },
            _ => {
                if c >= 0x80 && self.ch().is_some_and(is_ident_start_char) {
                    return self.ident(start, nl, Tk::Ident);
                }
                return err(start, "unknown character");
            }
        };
        self.pos += len;
        Ok(self.tok(kind, start, nl, Val::None))
    }

    /// The part after `\u`: `XXXX` or `{X...}`. Return `None` if the format is incorrect. The position is then not defined.
    fn unicode_escape(&mut self) -> Option<u32> {
        if self.b(0) == b'{' {
            self.pos += 1;
            let mut v = 0u32;
            let mut n = 0;
            while let Some(d) = hex_val(self.b(0)) {
                v = v * 16 + d;
                if v > 0x10FFFF {
                    return None;
                }
                n += 1;
                self.pos += 1;
            }
            if n == 0 || self.b(0) != b'}' {
                return None;
            }
            self.pos += 1;
            Some(v)
        } else {
            let mut v = 0u32;
            for i in 0..4 {
                v = v * 16 + hex_val(self.b(i))?;
            }
            self.pos += 4;
            Some(v)
        }
    }

    /// An identifier or a private name. For a private name, the `#` is already skipped.
    fn ident(&mut self, start: usize, nl: bool, kind: Tk) -> R<Token> {
        let name_start = self.pos;
        // Fast path: only ASCII, no escapes.
        while matches!(self.b(0), b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'$' | b'_') {
            self.pos += 1;
        }
        let mut escaped = false;
        let name: Name = if self.b(0) != b'\\' && self.b(0) < 0x80 && self.pos > name_start {
            if self.src.as_bytes()[name_start].is_ascii_digit() {
                return err(start, "invalid identifier");
            }
            if self.bare {
                let mut t = self.tok(kind, start, nl, Val::None);
                if kind == Tk::Ident {
                    t.kw = Kw::of(&self.src[name_start..self.pos]);
                }
                return Ok(t);
            }
            Rc::from(&self.src[name_start..self.pos])
        } else {
            // Slow path: read again from the start.
            self.pos = name_start;
            let mut s = String::new();
            while let Some(c) = self.ch() {
                let first = s.is_empty();
                let c = if c == '\\' {
                    let at = self.pos;
                    self.pos += 1;
                    if self.b(0) != b'u' {
                        return err(at, "invalid escape");
                    }
                    self.pos += 1;
                    let Some(c) = self.unicode_escape().and_then(char::from_u32) else {
                        return err(at, "invalid Unicode escape");
                    };
                    let ok = if first {
                        is_ident_start_char(c)
                    } else {
                        is_ident_part_char(c)
                    };
                    if !ok {
                        return err(
                            at,
                            "the escaped character is not permitted in an identifier",
                        );
                    }
                    escaped = true;
                    c
                } else {
                    let ok = if first {
                        is_ident_start_char(c)
                    } else {
                        is_ident_part_char(c)
                    };
                    if !ok {
                        break;
                    }
                    self.pos += c.len_utf8();
                    c
                };
                s.push(c);
            }
            if s.is_empty() {
                return err(start, "invalid identifier");
            }
            Rc::from(s.as_str())
        };
        let mut t = self.tok(kind, start, nl, Val::None);
        if kind == Tk::Ident {
            t.kw = Kw::of(&name);
        }
        t.escaped = escaped;
        t.val = Val::Name(name);
        Ok(t)
    }

    /// Read a sequence of digits. `_` is permitted only between two digits.
    fn digits(&mut self, radix: u32, out: &mut String) -> R<()> {
        let mut last_sep = false;
        let mut any = false;
        loop {
            let c = self.b(0);
            if hex_val(c).is_some_and(|d| d < radix) {
                out.push(c as char);
                any = true;
                last_sep = false;
                self.pos += 1;
            } else if c == b'_' {
                if !any || last_sep {
                    return err(self.pos, "incorrect position of a numeric separator");
                }
                last_sep = true;
                self.pos += 1;
            } else {
                break;
            }
        }
        if last_sep {
            return err(self.pos, "incorrect position of a numeric separator");
        }
        Ok(())
    }

    fn number(&mut self, start: usize, nl: bool) -> R<Token> {
        let mut octal = false;
        let mut big: Option<String> = None;
        let value: f64;
        let c0 = self.b(0);
        let c1 = self.b(1);
        if c0 == b'0' && matches!(c1, b'x' | b'X' | b'o' | b'O' | b'b' | b'B') {
            let radix = match c1 {
                b'x' | b'X' => 16,
                b'o' | b'O' => 8,
                _ => 2,
            };
            self.pos += 2;
            let mut s = String::new();
            self.digits(radix, &mut s)?;
            if s.is_empty() {
                return err(start, "incomplete number");
            }
            let dec = radix_to_decimal(&s, radix);
            value = dec.parse().unwrap_or(f64::NAN);
            if self.b(0) == b'n' {
                self.pos += 1;
                big = Some(dec);
            }
        } else if c0 == b'0' && c1.is_ascii_digit() {
            // Legacy: `017` is octal, `089` is decimal. Strict mode permits neither.
            octal = true;
            let mut s = String::new();
            while self.b(0).is_ascii_digit() {
                s.push(self.b(0) as char);
                self.pos += 1;
            }
            if s.bytes().all(|b| b < b'8') {
                value = radix_to_decimal(&s, 8).parse().unwrap_or(f64::NAN);
            } else {
                value = self.decimal_tail(start, s)?;
            }
        } else {
            let mut int = String::new();
            if c0 != b'.' {
                self.digits(10, &mut int)?;
                if int.len() > 1 && int.starts_with('0') {
                    return err(start, "incorrect position of a numeric separator");
                }
                if self.b(0) == b'n' {
                    self.pos += 1;
                    big = Some(int.clone());
                }
            }
            if big.is_some() {
                value = 0.0;
            } else {
                value = self.decimal_tail(start, int)?;
            }
        }
        // An identifier start or a digit must not follow a number immediately.
        let next = self.b(0);
        if next.is_ascii_digit()
            || next == b'\\'
            || (next < 0x80 && is_ident_start_char(next as char))
            || (next >= 0x80 && self.ch().is_some_and(is_ident_start_char))
        {
            return err(
                self.pos,
                "an identifier must not follow a number immediately",
            );
        }
        let mut t = match big {
            Some(d) => {
                let d = d.trim_start_matches('0');
                let d = if d.is_empty() { "0" } else { d };
                self.tok(Tk::BigInt, start, nl, Val::Big(Rc::from(d)))
            }
            None => self.tok(Tk::Num, start, nl, Val::Num(value)),
        };
        t.octal = octal;
        Ok(t)
    }

    /// The fraction and the exponent of a decimal number. `int` is the integer part that is already read.
    fn decimal_tail(&mut self, start: usize, int: String) -> R<f64> {
        let mut frac = String::new();
        let mut exp = String::new();
        if self.b(0) == b'.' {
            self.pos += 1;
            if self.b(0) == b'_' {
                return err(self.pos, "incorrect position of a numeric separator");
            }
            self.digits(10, &mut frac)?;
        }
        if matches!(self.b(0), b'e' | b'E') {
            self.pos += 1;
            if matches!(self.b(0), b'+' | b'-') {
                if self.b(0) == b'-' {
                    exp.push('-');
                }
                self.pos += 1;
            }
            let before = exp.len();
            self.digits(10, &mut exp)?;
            if exp.len() == before {
                return err(start, "incomplete exponent");
            }
        }
        if int.is_empty() && frac.is_empty() {
            return err(start, "incomplete number");
        }
        let text = format!(
            "{}.{}e{}",
            if int.is_empty() { "0" } else { &int },
            if frac.is_empty() { "0" } else { &frac },
            if exp.is_empty() { "0" } else { &exp }
        );
        Ok(text.parse().unwrap_or(f64::NAN))
    }

    fn string(&mut self, start: usize, nl: bool) -> R<Token> {
        let quote = self.b(0);
        self.pos += 1;
        let mut out: Vec<u16> = Vec::new();
        let mut octal = false;
        loop {
            if self.eof() {
                return err(start, "unterminated string");
            }
            let c = self.b(0);
            if c == quote {
                self.pos += 1;
                break;
            }
            match c {
                b'\\' => {
                    self.pos += 1;
                    self.string_escape(start, &mut out, &mut octal)?;
                }
                b'\n' | b'\r' => return err(start, "unterminated string"),
                _ if c < 0x80 => {
                    out.push(c as u16);
                    self.pos += 1;
                }
                _ => {
                    let ch = self.ch().unwrap_or('\0');
                    self.push_src(&mut out, ch, self.pos);
                    self.pos += ch.len_utf8();
                }
            }
        }
        let mut t = self.tok(Tk::Str, start, nl, Val::Str(out.into()));
        t.octal = octal;
        Ok(t)
    }

    /// The part after `\` in a string.
    fn string_escape(&mut self, start: usize, out: &mut Vec<u16>, octal: &mut bool) -> R<()> {
        let Some(ch) = self.ch() else {
            return err(start, "unterminated string");
        };
        let at = self.pos;
        self.pos += ch.len_utf8();
        match ch {
            'n' => out.push(10),
            't' => out.push(9),
            'b' => out.push(8),
            'v' => out.push(11),
            'f' => out.push(12),
            'r' => out.push(13),
            // Line continuation.
            '\r' => {
                if self.b(0) == b'\n' {
                    self.pos += 1;
                }
            }
            '\n' | '\u{2028}' | '\u{2029}' => {}
            'x' => match (hex_val(self.b(0)), hex_val(self.b(1))) {
                (Some(a), Some(b)) => {
                    out.push((a * 16 + b) as u16);
                    self.pos += 2;
                }
                _ => return err(at, "invalid hexadecimal escape"),
            },
            'u' => match self.unicode_escape() {
                Some(cp) => push_cp(out, cp),
                None => return err(at, "invalid Unicode escape"),
            },
            '0'..='7' => {
                if ch == '0' && !self.b(0).is_ascii_digit() {
                    out.push(0);
                } else {
                    // Legacy octal escape: three digits at most, and the value is 0o377 at most.
                    *octal = true;
                    let mut v = ch as u32 - '0' as u32;
                    let max = if ch <= '3' { 2 } else { 1 };
                    for _ in 0..max {
                        let d = self.b(0);
                        if !(b'0'..=b'7').contains(&d) {
                            break;
                        }
                        v = v * 8 + (d - b'0') as u32;
                        self.pos += 1;
                    }
                    out.push(v as u16);
                }
            }
            '8' | '9' => {
                *octal = true;
                out.push(ch as u16);
            }
            _ => self.push_src(out, ch, at),
        }
        Ok(())
    }

    /// One part of a template. The position is after `` ` `` or `}`. Read until `` ` `` or `${`.
    fn template(&mut self, start: usize, nl: bool) -> R<Token> {
        let mut cooked: Vec<u16> = Vec::new();
        let mut raw: Vec<u16> = Vec::new();
        let mut ok = true;
        let tail;
        loop {
            if self.eof() {
                return err(start, "unterminated template");
            }
            let c = self.b(0);
            match c {
                b'`' => {
                    self.pos += 1;
                    tail = true;
                    break;
                }
                b'$' if self.b(1) == b'{' => {
                    self.pos += 2;
                    tail = false;
                    break;
                }
                b'\\' => {
                    raw.push(b'\\' as u16);
                    self.pos += 1;
                    let Some(ch) = self.ch() else {
                        return err(start, "unterminated template");
                    };
                    match ch {
                        '\r' => {
                            self.pos += 1;
                            if self.b(0) == b'\n' {
                                self.pos += 1;
                            }
                            raw.push(10);
                        }
                        '\n' | '\u{2028}' | '\u{2029}' => {
                            self.pos += ch.len_utf8();
                            push_char(&mut raw, ch);
                        }
                        'x' => {
                            self.pos += 1;
                            raw.push(b'x' as u16);
                            match (hex_val(self.b(0)), hex_val(self.b(1))) {
                                (Some(a), Some(b)) => {
                                    raw.push(self.b(0) as u16);
                                    raw.push(self.b(1) as u16);
                                    cooked.push((a * 16 + b) as u16);
                                    self.pos += 2;
                                }
                                _ => ok = false,
                            }
                        }
                        'u' => {
                            self.pos += 1;
                            raw.push(b'u' as u16);
                            let save = self.pos;
                            match self.unicode_escape() {
                                Some(cp) => {
                                    raw.extend(self.src[save..self.pos].encode_utf16());
                                    push_cp(&mut cooked, cp);
                                }
                                None => {
                                    // Read the next characters as usual characters.
                                    self.pos = save;
                                    ok = false;
                                }
                            }
                        }
                        '0'..='9' => {
                            self.pos += 1;
                            raw.push(ch as u16);
                            if ch == '0' && !self.b(0).is_ascii_digit() {
                                cooked.push(0);
                            } else {
                                ok = false;
                            }
                        }
                        _ => {
                            let at = self.pos;
                            self.pos += ch.len_utf8();
                            self.push_src(&mut raw, ch, at);
                            match ch {
                                'n' => cooked.push(10),
                                't' => cooked.push(9),
                                'b' => cooked.push(8),
                                'v' => cooked.push(11),
                                'f' => cooked.push(12),
                                'r' => cooked.push(13),
                                _ => self.push_src(&mut cooked, ch, at),
                            }
                        }
                    }
                }
                b'\r' => {
                    // CR and CRLF become LF.
                    self.pos += 1;
                    if self.b(0) == b'\n' {
                        self.pos += 1;
                    }
                    raw.push(10);
                    cooked.push(10);
                }
                _ if c < 0x80 => {
                    raw.push(c as u16);
                    cooked.push(c as u16);
                    self.pos += 1;
                }
                _ => {
                    let ch = self.ch().unwrap_or('\0');
                    self.push_src(&mut raw, ch, self.pos);
                    self.push_src(&mut cooked, ch, self.pos);
                    self.pos += ch.len_utf8();
                }
            }
        }
        let cooked = if ok { Some(cooked.into()) } else { None };
        Ok(self.tok(
            Tk::Template,
            start,
            nl,
            Val::Tpl {
                cooked,
                raw: raw.into(),
                tail,
            },
        ))
    }

    /// Scan again from `}`: it starts the next part of a template. `start` is the position of `}`.
    pub fn rescan_template(&mut self, start: u32, nl: bool) -> R<Token> {
        self.pos = start as usize + 1;
        self.template(start as usize, nl)
    }

    /// Scan again from `/`: it starts a regular expression literal. `start` is the position of `/`.
    pub fn rescan_regex(&mut self, start: u32, nl: bool) -> R<Token> {
        let start = start as usize;
        self.pos = start + 1;
        let mut in_class = false;
        loop {
            let Some(c) = self.ch() else {
                return err(start, "unterminated regular expression");
            };
            if is_line_terminator(c) {
                return err(start, "unterminated regular expression");
            }
            self.pos += c.len_utf8();
            match c {
                '\\' => {
                    let Some(c2) = self.ch() else {
                        return err(start, "unterminated regular expression");
                    };
                    if is_line_terminator(c2) {
                        return err(start, "unterminated regular expression");
                    }
                    self.pos += c2.len_utf8();
                }
                '[' => in_class = true,
                ']' => in_class = false,
                '/' if !in_class => break,
                _ => {}
            }
        }
        let pattern = self.src_utf16(start + 1, self.pos - 1);
        let flags_start = self.pos;
        let mut seen = 0u32;
        while let Some(c) = self.ch() {
            if c == '\\' {
                return err(
                    self.pos,
                    "an escape is not permitted in regular expression flags",
                );
            }
            if !is_ident_part_char(c) {
                break;
            }
            let bit = match c {
                'd' => 1,
                'g' => 2,
                'i' => 4,
                'm' => 8,
                's' => 16,
                'u' => 32,
                'v' => 64,
                'y' => 128,
                _ => return err(self.pos, "unknown regular expression flag"),
            };
            if seen & bit != 0 {
                return err(self.pos, "duplicate regular expression flag");
            }
            seen |= bit;
            self.pos += c.len_utf8();
        }
        if seen & 32 != 0 && seen & 64 != 0 {
            return err(
                flags_start,
                "the regular expression flags u and v are not permitted together",
            );
        }
        // The lexer only finds the end of the literal. The parser validates the pattern (`parse_primary`).
        let flags = &self.src[flags_start..self.pos];
        Ok(self.tok(
            Tk::Regex,
            start,
            nl,
            Val::Regex {
                pattern,
                flags: utf16(flags),
            },
        ))
    }
}
