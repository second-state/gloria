//! The URL Pattern Standard (https://urlpattern.spec.whatwg.org/): the parser of a pattern, its regular expressions,
//! and the match. `js/url_pattern.rs` gives them to scripts.
//!
//! The regular expression engine of `gloria-js` runs the expressions directly: no object of a script takes part. The
//! steps of each match come from the budget of the caller.

use super::url::{self, percent_encode, EncodeSet, ParseError, Url};
use gloria_js::regexp::{Flags, Regex, RegexError};
use std::collections::HashSet;

/// The components, in the order of the fields of a pattern.
pub const COMPONENTS: [&str; 8] = ["protocol", "username", "password", "hostname", "port", "pathname", "search", "hash"];
const PROTOCOL: usize = 0;
const USERNAME: usize = 1;
const PASSWORD: usize = 2;
const HOSTNAME: usize = 3;
const PORT: usize = 4;
const PATHNAME: usize = 5;
const SEARCH: usize = 6;
const HASH: usize = 7;
const SPECIAL_SCHEMES: [&str; 6] = ["ftp", "file", "http", "https", "ws", "wss"];

/// The reason that a pattern is not valid, or that an input does not match.
#[derive(Debug)]
pub enum Error {
    /// A `TypeError` with this text.
    Type(String),
    /// The regular expression engine cannot run the expression.
    Unsupported(String),
    /// The budget has no steps.
    Steps,
}

type Res<T> = Result<T, Error>;
/// The place of each group of a match in the input.
type Groups = Vec<Option<(usize, usize)>>;

fn fail<T>(text: String) -> Res<T> {
    Err(Error::Type(text))
}

/// A `URLPatternInit`.
#[derive(Clone, Debug, Default)]
pub struct Init {
    pub parts: [Option<String>; 8],
    pub base: Option<String>,
}

/// A part of the parsed pattern.
struct Part {
    kind: PartKind,
    /// The text of a fixed part, or the expression of a group.
    value: String,
    modifier: Modifier,
    name: String,
    prefix: String,
    suffix: String,
}

#[derive(Clone, Copy, PartialEq)]
enum PartKind {
    Fixed,
    Regexp,
    Segment,
    Full,
}

#[derive(Clone, Copy, PartialEq)]
enum Modifier {
    None,
    Optional,
    ZeroOrMore,
    OneOrMore,
}

impl Modifier {
    fn text(self) -> &'static str {
        match self {
            Modifier::None => "",
            Modifier::Optional => "?",
            Modifier::ZeroOrMore => "*",
            Modifier::OneOrMore => "+",
        }
    }
}

/// The options of the compiler for one component. `None`: the component has no such character.
#[derive(Clone, Copy, Default)]
struct Options {
    delimiter: Option<char>,
    prefix: Option<char>,
    ignore_case: bool,
}

/// A compiled component.
#[derive(Debug)]
pub struct Component {
    /// The text that a script reads.
    pub pattern: String,
    /// The name of each group.
    pub names: Vec<String>,
    regex: Regex,
    has_groups: bool,
}

/// A URL pattern.
#[derive(Debug)]
pub struct UrlPattern {
    pub components: [Component; 8],
}

/// The match of one component: the input, and the ranges of the groups in UTF-16 code units.
pub struct Match {
    pub input: String,
    pub groups: Vec<Option<(usize, usize)>>,
}

impl UrlPattern {
    /// A pattern from a constructor string.
    pub fn from_text(input: &str, base: Option<String>, ignore_case: bool, steps: &mut u64) -> Res<UrlPattern> {
        let mut init = parse_constructor_string(input, steps)?;
        if base.is_none() && init.parts[PROTOCOL].is_none() {
            return fail(format!("The pattern '{input}' has no protocol, and there is no base URL"));
        }
        init.base = base;
        UrlPattern::from_init(&init, ignore_case, steps)
    }

    pub fn from_init(init: &Init, ignore_case: bool, steps: &mut u64) -> Res<UrlPattern> {
        let mut parts = process_init(init, true)?.map(|p| p.unwrap_or_else(|| "*".to_string()));
        if url::default_port(&parts[PROTOCOL]).is_some_and(|p| p.to_string() == parts[PORT]) {
            parts[PORT].clear();
        }
        let plain = Options::default();
        let cased = Options { ignore_case, ..plain };
        let protocol = compile(&parts[PROTOCOL], &canonical_protocol, plain)?;
        let special = matches_special_scheme(&protocol, steps)?;
        let host = Options { delimiter: Some('.'), ..plain };
        let hostname = if is_ipv6_pattern(&parts[HOSTNAME]) { compile(&parts[HOSTNAME], &canonical_ipv6, host)? } else { compile(&parts[HOSTNAME], &canonical_hostname, host)? };
        let pathname = if special {
            compile(&parts[PATHNAME], &canonical_pathname, Options { delimiter: Some('/'), prefix: Some('/'), ignore_case })?
        } else {
            compile(&parts[PATHNAME], &|t| Ok(canonical_opaque_path(t)), cased)?
        };
        let userinfo = |t: &str| Ok(percent_encode(t, EncodeSet::Userinfo));
        Ok(UrlPattern {
            components: [
                protocol,
                compile(&parts[USERNAME], &userinfo, plain)?,
                compile(&parts[PASSWORD], &userinfo, plain)?,
                hostname,
                compile(&parts[PORT], &|t| canonical_port(t, ""), plain)?,
                pathname,
                compile(&parts[SEARCH], &|t| Ok(canonical_search(t)), cased)?,
                compile(&parts[HASH], &|t| Ok(canonical_hash(t)), cased)?,
            ],
        })
    }

    pub fn has_regexp_groups(&self) -> bool {
        self.components.iter().any(|c| c.has_groups)
    }

    /// The bytes that the pattern holds.
    pub fn bytes(&self) -> usize {
        self.components.iter().map(|c| c.regex.bytes() + c.pattern.len() + c.names.iter().map(|n| n.len() + 24).sum::<usize>()).sum()
    }

    /// The match with a URL: `None` if the URL is not valid, or if a component does not match.
    pub fn match_text(&self, input: &str, base: Option<&str>, steps: &mut u64) -> Res<Option<Vec<Match>>> {
        let base = match base.map(|b| Url::parse(b, None)) {
            Some(Err(_)) => return Ok(None),
            Some(Ok(b)) => Some(b),
            None => None,
        };
        let Ok(u) = Url::parse(input, base.as_ref()) else { return Ok(None) };
        let query = u.query().unwrap_or_default().to_string();
        let fragment = u.fragment().unwrap_or_default().to_string();
        self.run([u.scheme().to_string(), u.username().to_string(), u.password().to_string(), u.hostname(), u.port(), u.pathname(), query, fragment], steps)
    }

    pub fn match_init(&self, init: &Init, steps: &mut u64) -> Res<Option<Vec<Match>>> {
        match process_init(init, false) {
            Ok(parts) => self.run(parts.map(Option::unwrap_or_default), steps),
            Err(Error::Type(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn run(&self, parts: [String; 8], steps: &mut u64) -> Res<Option<Vec<Match>>> {
        let mut out = Vec::with_capacity(8);
        for (component, input) in self.components.iter().zip(parts) {
            let Some(groups) = component.exec(&input, steps)? else { return Ok(None) };
            out.push(Match { input, groups });
        }
        Ok(Some(out))
    }
}

impl Component {
    /// The ranges of the groups, or `None` if the input does not match.
    fn exec(&self, input: &str, steps: &mut u64) -> Res<Option<Groups>> {
        let units: Vec<u16> = input.encode_utf16().collect();
        *steps = steps.saturating_sub(units.len() as u64 / 8 + 1);
        let found = self.regex.exec_at(&units, 0, steps).map_err(|_| Error::Steps)?;
        Ok(found.map(|groups| groups.into_iter().skip(1).take(self.names.len()).collect()))
    }
}

fn matches_special_scheme(protocol: &Component, steps: &mut u64) -> Res<bool> {
    for scheme in SPECIAL_SCHEMES {
        if protocol.exec(scheme, steps)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

// ---- The canonicalization of a component ----

fn not_valid<T>(what: &str, text: &str) -> Res<T> {
    fail(format!("'{text}' is not a valid {what}"))
}

fn canonical_protocol(text: &str) -> Res<String> {
    if text.is_empty() {
        return Ok(String::new());
    }
    match Url::parse(&format!("{text}://dummy.invalid/"), None) {
        Ok(u) => Ok(u.scheme().to_string()),
        Err(_) => not_valid("protocol", text),
    }
}

fn canonical_hostname(text: &str) -> Res<String> {
    if text.is_empty() {
        return Ok(String::new());
    }
    url::canonical_hostname(text).or_else(|_: ParseError| not_valid("hostname", text))
}

fn canonical_ipv6(text: &str) -> Res<String> {
    if text.chars().all(|c| c.is_ascii_hexdigit() || matches!(c, '[' | ']' | ':')) {
        return Ok(text.to_ascii_lowercase());
    }
    not_valid("IPv6 address", text)
}

fn canonical_port(text: &str, protocol: &str) -> Res<String> {
    if text.is_empty() {
        return Ok(String::new());
    }
    url::canonical_port(text, protocol).or_else(|_: ParseError| not_valid("port", text))
}

fn canonical_pathname(text: &str) -> Res<String> {
    if text.is_empty() {
        return Ok(String::new());
    }
    // A path without a slash at its start gets one for the parser, and a character that keeps the first segment.
    let path = |t: &str| {
        let mut u = Url::parse("https://dummy.invalid/", None).expect("the URL is valid");
        u.set_pathname(t);
        u.pathname()
    };
    if text.starts_with('/') {
        return Ok(path(text));
    }
    let found = path(&format!("/-{text}"));
    Ok(found.get(2..).unwrap_or_default().to_string())
}

fn canonical_opaque_path(text: &str) -> String {
    let text: String = text.chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
    percent_encode(&text, EncodeSet::C0Control)
}

fn canonical_search(text: &str) -> String {
    let text: String = text.chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
    percent_encode(&text, EncodeSet::SpecialQuery)
}

fn canonical_hash(text: &str) -> String {
    let text: String = text.chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
    percent_encode(&text, EncodeSet::Fragment)
}

// ---- The processing of an init ----

/// The components of an init. `pattern`: the values are patterns, and not the parts of a URL.
fn process_init(init: &Init, pattern: bool) -> Res<[Option<String>; 8]> {
    let mut out: [Option<String>; 8] = Default::default();
    let has = |list: &[usize]| list.iter().any(|i| init.parts[*i].is_some());
    let mut base = None;
    if let Some(text) = &init.base {
        let Ok(u) = Url::parse(text, None) else { return not_valid("base URL", text) };
        let of = |t: &str| Some(if pattern { escape_pattern(t) } else { t.to_string() });
        if !has(&[PROTOCOL]) {
            out[PROTOCOL] = of(u.scheme());
        }
        if !pattern && !has(&[PROTOCOL, HOSTNAME, PORT, USERNAME]) {
            out[USERNAME] = of(u.username());
        }
        if !pattern && !has(&[PROTOCOL, HOSTNAME, PORT, USERNAME, PASSWORD]) {
            out[PASSWORD] = of(u.password());
        }
        if !has(&[PROTOCOL, HOSTNAME]) {
            out[HOSTNAME] = of(&u.hostname());
        }
        if !has(&[PROTOCOL, HOSTNAME, PORT]) {
            out[PORT] = of(&u.port());
        }
        if !has(&[PROTOCOL, HOSTNAME, PORT, PATHNAME]) {
            out[PATHNAME] = of(&u.pathname());
        }
        if !has(&[PROTOCOL, HOSTNAME, PORT, PATHNAME, SEARCH]) {
            out[SEARCH] = of(u.query().unwrap_or_default());
        }
        if !has(&[PROTOCOL, HOSTNAME, PORT, PATHNAME, SEARCH, HASH]) {
            out[HASH] = of(u.fragment().unwrap_or_default());
        }
        base = Some(u);
    }
    let value = |i: usize| init.parts[i].as_deref();
    let either = |text: &str, f: &dyn Fn(&str) -> Res<String>| if pattern { Ok(text.to_string()) } else { f(text) };
    if let Some(t) = value(PROTOCOL) {
        out[PROTOCOL] = Some(either(t.strip_suffix(':').unwrap_or(t), &canonical_protocol)?);
    }
    for i in [USERNAME, PASSWORD] {
        if let Some(t) = value(i) {
            out[i] = Some(either(t, &|t| Ok(percent_encode(t, EncodeSet::Userinfo)))?);
        }
    }
    if let Some(t) = value(HOSTNAME) {
        out[HOSTNAME] = Some(either(t, &canonical_hostname)?);
    }
    let protocol = out[PROTOCOL].clone().unwrap_or_default();
    if let Some(t) = value(PORT) {
        out[PORT] = Some(either(t, &|t| canonical_port(t, &protocol))?);
    }
    if let Some(t) = value(PATHNAME) {
        let mut path = t.to_string();
        if let Some(base) = base.filter(|b| !b.has_opaque_path() && !is_absolute(t, pattern)) {
            let around = base.pathname();
            let around = if pattern { escape_pattern(&around) } else { around };
            if let Some(end) = around.rfind('/') {
                path = format!("{}{path}", &around[..=end]);
            }
        }
        let special = protocol.is_empty() || SPECIAL_SCHEMES.contains(&protocol.as_str());
        out[PATHNAME] = Some(either(&path, &|t| if special { canonical_pathname(t) } else { Ok(canonical_opaque_path(t)) })?);
    }
    if let Some(t) = value(SEARCH) {
        out[SEARCH] = Some(either(t.strip_prefix('?').unwrap_or(t), &|t| Ok(canonical_search(t)))?);
    }
    if let Some(t) = value(HASH) {
        out[HASH] = Some(either(t.strip_prefix('#').unwrap_or(t), &|t| Ok(canonical_hash(t)))?);
    }
    Ok(out)
}

fn is_absolute(path: &str, pattern: bool) -> bool {
    path.starts_with('/') || (pattern && (path.starts_with("\\/") || path.starts_with("{/")))
}

fn is_ipv6_pattern(text: &str) -> bool {
    text.len() >= 2 && ["[", "{[", "\\["].iter().any(|s| text.starts_with(s))
}

// ---- The tokenizer ----

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Open,
    Close,
    Regexp,
    Name,
    Char,
    EscapedChar,
    OtherModifier,
    Asterisk,
    End,
    InvalidChar,
}

/// A token: its place in the input, and the range of its value.
#[derive(Clone, Copy)]
struct Token {
    kind: Kind,
    index: usize,
    from: usize,
    to: usize,
}

/// True if the character can be in a name.
fn is_name_char(c: char, first: bool) -> bool {
    use gloria_js::unicode::{is_id_continue, is_id_start};
    if first {
        return is_id_start(c) || matches!(c, '$' | '_');
    }
    is_id_continue(c) || matches!(c, '$' | '\u{200c}' | '\u{200d}')
}

/// The tokens of a pattern. `lenient`: a character that is not valid is a token.
fn tokenize(input: &[char], lenient: bool) -> Res<Vec<Token>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < input.len() {
        let simple = |kind| (Token { kind, index: at, from: at, to: at + 1 }, at + 1);
        let found = match input[at] {
            '*' => Ok(simple(Kind::Asterisk)),
            '+' | '?' => Ok(simple(Kind::OtherModifier)),
            '{' => Ok(simple(Kind::Open)),
            '}' => Ok(simple(Kind::Close)),
            '\\' if at + 1 == input.len() => Err("The pattern ends with '\\'"),
            '\\' => Ok((Token { kind: Kind::EscapedChar, index: at, from: at + 1, to: at + 2 }, at + 2)),
            ':' => {
                let mut end = at + 1;
                while end < input.len() && is_name_char(input[end], end == at + 1) {
                    end += 1;
                }
                if end == at + 1 {
                    Err("A ':' has no name")
                } else {
                    Ok((Token { kind: Kind::Name, index: at, from: at + 1, to: end }, end))
                }
            }
            '(' => regexp_end(input, at).map(|end| (Token { kind: Kind::Regexp, index: at, from: at + 1, to: end - 1 }, end)),
            _ => Ok(simple(Kind::Char)),
        };
        let (token, next) = match found {
            Ok(found) => found,
            Err(_) if lenient => simple(Kind::InvalidChar),
            Err(text) => return fail(format!("{text}, at character {}", at + 1)),
        };
        out.push(token);
        at = next;
    }
    out.push(Token { kind: Kind::End, index: at, from: at, to: at });
    Ok(out)
}

/// The place after the group `(...)` that starts at `start`.
fn regexp_end(input: &[char], start: usize) -> Result<usize, &'static str> {
    let mut depth = 1;
    let mut at = start + 1;
    while at < input.len() {
        match input[at] {
            c if !c.is_ascii() => return Err("A regular expression has a character that is not ASCII"),
            '?' if at == start + 1 => return Err("A regular expression starts with '?'"),
            '\\' => {
                match input.get(at + 1) {
                    None => return Err("The pattern ends with '\\'"),
                    Some(c) if !c.is_ascii() => return Err("A regular expression has a character that is not ASCII"),
                    Some(_) => at += 2,
                }
                continue;
            }
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return if at == start + 1 { Err("A regular expression is empty") } else { Ok(at + 1) };
                }
            }
            '(' => {
                depth += 1;
                if input.get(at + 1) != Some(&'?') {
                    return Err("A regular expression has a capture group");
                }
            }
            _ => {}
        }
        at += 1;
    }
    Err("A regular expression has no ')'")
}

// ---- The parser of a pattern ----

type Encode<'a> = &'a dyn Fn(&str) -> Res<String>;

struct Parser<'a> {
    input: &'a [char],
    tokens: Vec<Token>,
    at: usize,
    encode: Encode<'a>,
    segment: String,
    parts: Vec<Part>,
    pending: String,
    next_name: usize,
    names: HashSet<String>,
}

impl Parser<'_> {
    fn eat(&mut self, kind: Kind) -> Option<Token> {
        let token = self.tokens[self.at];
        (token.kind == kind).then(|| {
            self.at += 1;
            token
        })
    }

    fn text(&self, t: Token) -> String {
        self.input[t.from..t.to].iter().collect()
    }

    fn eat_group(&mut self, name: Option<Token>) -> Option<Token> {
        self.eat(Kind::Regexp).or_else(|| if name.is_none() { self.eat(Kind::Asterisk) } else { None })
    }

    fn eat_modifier(&mut self) -> Modifier {
        match self.eat(Kind::OtherModifier).or_else(|| self.eat(Kind::Asterisk)).map(|t| self.input[t.from]) {
            Some('?') => Modifier::Optional,
            Some('*') => Modifier::ZeroOrMore,
            Some(_) => Modifier::OneOrMore,
            None => Modifier::None,
        }
    }

    fn eat_text(&mut self) -> String {
        let mut out = String::new();
        while let Some(t) = self.eat(Kind::Char).or_else(|| self.eat(Kind::EscapedChar)) {
            out.push(self.input[t.from]);
        }
        out
    }

    fn need(&mut self, kind: Kind, what: &str) -> Res<()> {
        if self.eat(kind).is_some() {
            return Ok(());
        }
        fail(format!("The pattern needs {what} at character {}", self.tokens[self.at].index + 1))
    }

    fn add_pending(&mut self) -> Res<()> {
        if !self.pending.is_empty() {
            let value = (self.encode)(&std::mem::take(&mut self.pending))?;
            self.parts.push(Part { kind: PartKind::Fixed, value, modifier: Modifier::None, name: String::new(), prefix: String::new(), suffix: String::new() });
        }
        Ok(())
    }

    fn add(&mut self, prefix: String, name: Option<Token>, group: Option<Token>, suffix: String, modifier: Modifier) -> Res<()> {
        if name.is_none() && group.is_none() && modifier == Modifier::None {
            self.pending.push_str(&prefix);
            return Ok(());
        }
        self.add_pending()?;
        if name.is_none() && group.is_none() {
            if !prefix.is_empty() {
                let value = (self.encode)(&prefix)?;
                self.parts.push(Part { kind: PartKind::Fixed, value, modifier, name: String::new(), prefix: String::new(), suffix: String::new() });
            }
            return Ok(());
        }
        let (kind, value) = match group {
            None => (PartKind::Segment, String::new()),
            Some(t) if t.kind == Kind::Asterisk => (PartKind::Full, String::new()),
            Some(t) => match self.text(t) {
                v if v == self.segment => (PartKind::Segment, String::new()),
                v if v == ".*" => (PartKind::Full, String::new()),
                v => (PartKind::Regexp, v),
            },
        };
        let name = match name {
            Some(t) => self.text(t),
            None => {
                self.next_name += 1;
                (self.next_name - 1).to_string()
            }
        };
        if !self.names.insert(name.clone()) {
            return fail(format!("The name '{name}' is there more than one time"));
        }
        let (prefix, suffix) = ((self.encode)(&prefix)?, (self.encode)(&suffix)?);
        self.parts.push(Part { kind, value, modifier, name, prefix, suffix });
        Ok(())
    }
}

/// The expression of a segment wildcard.
fn segment_regexp(options: Options) -> String {
    let mut out = "[^".to_string();
    if let Some(c) = options.delimiter {
        push_escaped(&mut out, c, REGEXP_CHARS);
    }
    out + "]+?"
}

fn parse_pattern(text: &str, encode: Encode, options: Options) -> Res<Vec<Part>> {
    let input: Vec<char> = text.chars().collect();
    let tokens = tokenize(&input, false)?;
    let mut p = Parser { input: &input, tokens, at: 0, encode, segment: segment_regexp(options), parts: Vec::new(), pending: String::new(), next_name: 0, names: HashSet::new() };
    while p.at < p.tokens.len() {
        let char_token = p.eat(Kind::Char);
        let name = p.eat(Kind::Name);
        let group = p.eat_group(name);
        if name.is_some() || group.is_some() {
            let mut prefix = String::new();
            if let Some(t) = char_token {
                let c = input[t.from];
                if options.prefix == Some(c) { &mut prefix } else { &mut p.pending }.push(c);
            }
            p.add_pending()?;
            let modifier = p.eat_modifier();
            p.add(prefix, name, group, String::new(), modifier)?;
            continue;
        }
        if let Some(t) = char_token.or_else(|| p.eat(Kind::EscapedChar)) {
            p.pending.push(input[t.from]);
            continue;
        }
        if p.eat(Kind::Open).is_some() {
            let prefix = p.eat_text();
            let name = p.eat(Kind::Name);
            let group = p.eat_group(name);
            let suffix = p.eat_text();
            p.need(Kind::Close, "a '}'")?;
            let modifier = p.eat_modifier();
            p.add(prefix, name, group, suffix, modifier)?;
            continue;
        }
        p.add_pending()?;
        p.need(Kind::End, "its end")?;
    }
    Ok(p.parts)
}

// ---- The compiler of a component ----

const PATTERN_CHARS: &str = "+*?:{}()\\";
const REGEXP_CHARS: &str = ".+*?^${}()[]|/\\";

fn push_escaped(out: &mut String, c: char, chars: &str) {
    if chars.contains(c) {
        out.push('\\');
    }
    out.push(c);
}

fn escape_pattern(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    text.chars().for_each(|c| push_escaped(&mut out, c, PATTERN_CHARS));
    out
}

fn escape_regexp(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    text.chars().for_each(|c| push_escaped(&mut out, c, REGEXP_CHARS));
    out
}

fn compile(text: &str, encode: Encode, options: Options) -> Res<Component> {
    let parts = parse_pattern(text, encode, options)?;
    let mut source = "^".to_string();
    let mut names = Vec::new();
    for part in &parts {
        let modifier = part.modifier.text();
        if part.kind == PartKind::Fixed {
            let value = escape_regexp(&part.value);
            source += &if part.modifier == Modifier::None { value } else { format!("(?:{value}){modifier}") };
            continue;
        }
        names.push(part.name.clone());
        let value = match part.kind {
            PartKind::Segment => segment_regexp(options),
            PartKind::Full => ".*".to_string(),
            _ => part.value.clone(),
        };
        let once = matches!(part.modifier, Modifier::None | Modifier::Optional);
        let (prefix, suffix) = (escape_regexp(&part.prefix), escape_regexp(&part.suffix));
        source += &if part.prefix.is_empty() && part.suffix.is_empty() {
            if once { format!("({value}){modifier}") } else { format!("((?:{value}){modifier})") }
        } else if once {
            format!("(?:{prefix}({value}){suffix}){modifier}")
        } else {
            let end = if part.modifier == Modifier::ZeroOrMore { "?" } else { "" };
            format!("(?:{prefix}((?:{value})(?:{suffix}{prefix}(?:{value}))*){suffix}){end}")
        };
    }
    source.push('$');
    let units: Vec<u16> = source.encode_utf16().collect();
    let regex = Regex::new(&units, Flags { unicode_sets: true, ignore_case: options.ignore_case, ..Flags::default() }).map_err(|e| match e {
        RegexError::Syntax(text) => Error::Type(format!("A regular expression of the pattern is not valid: {text}")),
        RegexError::Unsupported(text) => Error::Unsupported(text),
    })?;
    Ok(Component { pattern: pattern_text(&parts, options), names, regex, has_groups: parts.iter().any(|p| p.kind == PartKind::Regexp) })
}

/// The text of a component that gives the same parts.
fn pattern_text(parts: &[Part], options: Options) -> String {
    let mut out = String::new();
    for (i, part) in parts.iter().enumerate() {
        if part.kind == PartKind::Fixed {
            let value = escape_pattern(&part.value);
            out += &if part.modifier == Modifier::None { value } else { format!("{{{value}}}{}", part.modifier.text()) };
            continue;
        }
        let (before, after) = (i.checked_sub(1).map(|i| &parts[i]), parts.get(i + 1));
        let starts_with_digit = |name: &str| name.starts_with(|c: char| c.is_ascii_digit());
        let custom = !starts_with_digit(&part.name);
        let is_prefix = |c: Option<char>| c.is_some() && c == options.prefix;
        let only_prefix = part.prefix.chars().count() == 1 && is_prefix(part.prefix.chars().next());
        let mut grouped = !part.suffix.is_empty() || (!part.prefix.is_empty() && !only_prefix);
        if let Some(next) = after.filter(|n| !grouped && custom && part.kind == PartKind::Segment && part.modifier == Modifier::None && n.prefix.is_empty() && n.suffix.is_empty()) {
            grouped = match next.kind {
                PartKind::Fixed => next.value.chars().next().is_some_and(|c| is_name_char(c, false)),
                _ => starts_with_digit(&next.name),
            };
        }
        let after_prefix = before.is_some_and(|b| b.kind == PartKind::Fixed && is_prefix(b.value.chars().next_back()));
        grouped = grouped || (part.prefix.is_empty() && after_prefix);
        if grouped {
            out.push('{');
        }
        out += &escape_pattern(&part.prefix);
        if custom {
            out.push(':');
            out += &part.name;
        }
        match part.kind {
            PartKind::Regexp => out += &format!("({})", part.value),
            PartKind::Segment if !custom => out += &format!("({})", segment_regexp(options)),
            PartKind::Full if !custom && (before.is_none_or(|b| b.kind == PartKind::Fixed || b.modifier != Modifier::None) || grouped || !part.prefix.is_empty()) => out.push('*'),
            PartKind::Full => out += "(.*)",
            _ => {}
        }
        if part.kind == PartKind::Segment && custom && part.suffix.chars().next().is_some_and(|c| is_name_char(c, false)) {
            out.push('\\');
        }
        out += &escape_pattern(&part.suffix);
        if grouped {
            out.push('}');
        }
        out += part.modifier.text();
    }
    out
}

// ---- The parser of a constructor string ----

#[derive(Clone, Copy, PartialEq)]
enum State {
    Init,
    Protocol,
    Authority,
    Username,
    Password,
    Hostname,
    Port,
    Pathname,
    Search,
    Hash,
}

impl State {
    fn component(self) -> Option<usize> {
        Some(match self {
            State::Init | State::Authority => return None,
            State::Protocol => PROTOCOL,
            State::Username => USERNAME,
            State::Password => PASSWORD,
            State::Hostname => HOSTNAME,
            State::Port => PORT,
            State::Pathname => PATHNAME,
            State::Search => SEARCH,
            State::Hash => HASH,
        })
    }
}

struct Strings<'a> {
    input: &'a [char],
    tokens: Vec<Token>,
    at: usize,
    start: usize,
    state: State,
    special: bool,
    out: Init,
}

impl Strings<'_> {
    fn token(&self, at: usize) -> Token {
        self.tokens[at.min(self.tokens.len() - 1)]
    }

    fn is(&self, at: usize, c: char) -> bool {
        let t = self.token(at);
        matches!(t.kind, Kind::Char | Kind::EscapedChar | Kind::InvalidChar) && self.input[t.from] == c
    }

    /// A `?` starts the search, except where it is the modifier of a group.
    fn is_search(&self) -> bool {
        if self.is(self.at, '?') {
            return true;
        }
        let t = self.token(self.at);
        t.kind == Kind::OtherModifier && self.input[t.from] == '?' && (self.at == 0 || !matches!(self.token(self.at - 1).kind, Kind::Name | Kind::Regexp | Kind::Close | Kind::Asterisk))
    }

    fn component_text(&self) -> String {
        self.input[self.token(self.start).index..self.tokens[self.at].index].iter().collect()
    }

    /// Ends the component of the state. `skip` is the number of tokens between it and the next one.
    fn change(&mut self, next: Option<State>, skip: usize) {
        use State::*;
        if let Some(i) = self.state.component() {
            self.out.parts[i] = Some(self.component_text());
        }
        if let Some(next) = next.filter(|_| self.state != Init) {
            let rank = |s: State| s as usize;
            let mut fill = |i: usize, text: &str| {
                self.out.parts[i].get_or_insert_with(|| text.to_string());
            };
            if rank(self.state) <= rank(Password) && rank(next) >= rank(Port) {
                fill(HOSTNAME, "");
            }
            if rank(self.state) <= rank(Port) && rank(next) >= rank(Search) {
                fill(PATHNAME, if self.special { "/" } else { "" });
            }
            if rank(self.state) <= rank(Pathname) && next == Hash {
                fill(SEARCH, "");
            }
        }
        if let Some(next) = next {
            self.state = next;
        }
        self.at += skip;
        self.start = self.at;
    }

    /// Goes back to the start of the component with another state.
    fn rewind(&mut self, state: State) {
        self.at = self.start;
        self.state = state;
    }

    /// Goes to the path, the search, or the hash if it starts here and if it comes after the state.
    fn change_at_prefix(&mut self) -> bool {
        let before = |s: State| (self.state as usize) < s as usize;
        if before(State::Pathname) && self.is(self.at, '/') {
            self.change(Some(State::Pathname), 0);
        } else if before(State::Search) && self.is_search() {
            self.change(Some(State::Search), 1);
        } else if before(State::Hash) && self.is(self.at, '#') {
            self.change(Some(State::Hash), 1);
        } else {
            return false;
        }
        true
    }
}

fn parse_constructor_string(text: &str, steps: &mut u64) -> Res<Init> {
    let input: Vec<char> = text.chars().collect();
    let tokens = tokenize(&input, true)?;
    let mut p = Strings { input: &input, tokens, at: 0, start: 0, state: State::Init, special: false, out: Init::default() };
    let (mut groups, mut brackets) = (0usize, 0isize);
    // Each turn reads one token. A turn that changed the state reads the token at the new place.
    while p.at < p.tokens.len() {
        let kind = p.tokens[p.at].kind;
        if kind == Kind::End {
            match p.state {
                State::Init => {
                    p.rewind(State::Init);
                    if p.is(p.at, '#') {
                        p.change(Some(State::Hash), 1);
                    } else if p.is_search() {
                        p.change(Some(State::Search), 1);
                    } else {
                        p.change(Some(State::Pathname), 0);
                    }
                }
                State::Authority => p.rewind(State::Hostname),
                _ => {
                    p.change(None, 0);
                    break;
                }
            }
            continue;
        }
        if kind == Kind::Open {
            groups += 1;
        } else if groups > 0 {
            groups -= usize::from(kind == Kind::Close);
        } else {
            let at = p.at;
            let moved = match p.state {
                State::Init => p.is(at, ':') && {
                    p.rewind(State::Protocol);
                    true
                },
                State::Protocol => p.is(at, ':') && {
                    let protocol = compile(&p.component_text(), &canonical_protocol, Options::default())?;
                    p.special = matches_special_scheme(&protocol, steps)?;
                    let slashes = p.is(at + 1, '/') && p.is(at + 2, '/');
                    p.change(Some(if slashes || p.special { State::Authority } else { State::Pathname }), if slashes { 3 } else { 1 });
                    true
                },
                State::Authority => {
                    let user = p.is(at, '@');
                    (user || p.is(at, '/') || p.is_search() || p.is(at, '#')) && {
                        p.rewind(if user { State::Username } else { State::Hostname });
                        true
                    }
                }
                State::Username if p.is(at, ':') => {
                    p.change(Some(State::Password), 1);
                    true
                }
                State::Username | State::Password => p.is(at, '@') && {
                    p.change(Some(State::Hostname), 1);
                    true
                },
                State::Hostname if p.is(at, '[') => {
                    brackets += 1;
                    false
                }
                State::Hostname if p.is(at, ']') => {
                    brackets -= 1;
                    false
                }
                State::Hostname if p.is(at, ':') && brackets == 0 => {
                    p.change(Some(State::Port), 1);
                    true
                }
                _ => p.change_at_prefix(),
            };
            if moved {
                continue;
            }
        }
        p.at += 1;
    }
    if p.out.parts[HOSTNAME].is_some() {
        p.out.parts[PORT].get_or_insert_with(String::new);
    }
    Ok(p.out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A long text with many groups, names, and parentheses needs a time that grows with its length only.
    #[test]
    fn a_long_pattern_has_a_result() {
        for unit in ["(a", "(", ":", ":a", "{", "{a}?", "\\", "*", "(a(?:", "a:", "/", "?", "[", "@"] {
            let text = unit.repeat(100_000 / unit.len());
            let mut steps = 100_000_000;
            let _ = UrlPattern::from_text(&text, Some("https://a.test".to_string()), false, &mut steps);
            let _ = UrlPattern::from_text(&format!("https://{text}"), None, false, &mut steps);
        }
    }

    #[test]
    fn a_match_takes_its_steps_from_the_budget() {
        let init = Init { parts: [None, None, None, None, None, Some("/((?:a*)*b)".to_string()), None, None], base: None };
        let pattern = UrlPattern::from_init(&init, false, &mut 10_000).unwrap();
        let text = format!("https://a.test/{}", "a".repeat(40));
        assert!(matches!(pattern.match_text(&text, None, &mut 10_000), Err(Error::Steps)));
    }
}
