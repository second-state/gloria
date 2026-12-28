//! Counter styles (CSS Counter Styles Level 3): the `@counter-style` rule, the `symbols()` function, the
//! predefined counter styles, and the text of a counter value.
//!
//! A counter style is a set of descriptors (`Descriptors`). An `@counter-style` rule gives a name to one
//! (`CounterStyleRule`), and `symbols()` makes one without a name. The predefined counter styles are rules too:
//! `predefined` parses them from text one time for each thread. The styles that the standard defines with an
//! algorithm (section 7.2 and 7.3) have a system that only that text can name.
//!
//! A style names other styles (`extends`, `fallback`). The caller gives the function that finds a rule for a
//! name; a name without a rule is `decimal`.

use crate::count::{shared_text, Deep, Kept, Text};
use crate::layout::meter::BLOCK;
use super::sheet::MediaList;
use super::values::parse_ident;
use crate::style::CounterStyle;
use cssparser::{Parser, ParserInput, ToCss, Token};
use std::collections::HashMap;
use std::rc::Rc;

/// The largest number of `@counter-style` rules of one style sheet. A sheet with more rules keeps the first ones.
pub const MAX_COUNTER_STYLE_RULES: usize = 1024;
/// The largest number of symbols of `symbols`, of `additive-symbols`, and of `symbols()`. A descriptor with more
/// symbols is not valid.
pub const MAX_SYMBOLS: usize = 4096;
/// The largest number of characters of the representation of a counter value, without the prefix and the suffix.
/// A style that needs more characters for a value uses its fallback style for that value (the standard permits
/// a limit of 120 characters or more).
pub const MAX_REPRESENTATION: usize = 120;
/// The largest number of characters of one symbol, of a prefix, and of a suffix. A descriptor with a longer
/// symbol is not valid: one marker has the text many times, and a document has many markers.
pub const MAX_SYMBOL_CHARS: usize = 120;
/// The largest number of `extends` steps from a style to its algorithm, and the largest number of fallback
/// steps for one value. After that number the style is `decimal`.
pub const MAX_CHAIN: usize = 32;

/// The algorithm of a counter style.
#[derive(Clone, Debug, PartialEq)]
pub enum System {
    Cyclic,
    Numeric,
    Alphabetic,
    Symbolic,
    Additive,
    /// `fixed` with the first symbol value.
    Fixed(i32),
    /// `extends` with the name of the other style.
    Extends(Rc<str>),
    /// A Chinese style of section 7.2: an index in `CHINESE`. Only a predefined style has it.
    Chinese(u8),
    /// `ethiopic-numeric` (section 7.3). Only a predefined style has it.
    Ethiopic,
}

/// One limit of a range. `None` is `infinite`.
type Bound = Option<i32>;

/// The descriptors of a counter style. `None`: the rule does not have the descriptor.
#[derive(Clone, Debug, PartialEq)]
pub struct Descriptors {
    pub system: System,
    pub symbols: Vec<Rc<str>>,
    /// The weights and the symbols of `additive-symbols`. The weights go down.
    pub additive: Vec<(u32, Rc<str>)>,
    /// The text before and after the representation of a negative value.
    pub negative: Option<(Rc<str>, Rc<str>)>,
    pub prefix: Option<Rc<str>>,
    pub suffix: Option<Rc<str>>,
    /// The ranges with their two limits. `Some` of an empty list is `auto`.
    pub range: Option<Vec<(Bound, Bound)>>,
    pub pad: Option<(u32, Rc<str>)>,
    pub fallback: Option<Rc<str>>,
    /// The text of `speak-as`. The engine has no speech: it only keeps the value.
    pub speak_as: Option<Rc<str>>,
}

impl Default for Descriptors {
    fn default() -> Descriptors {
        Descriptors {
            system: System::Symbolic,
            symbols: Vec::new(),
            additive: Vec::new(),
            negative: None,
            prefix: None,
            suffix: None,
            range: None,
            pad: None,
            fallback: None,
            speak_as: None,
        }
    }
}

impl Descriptors {
    /// An estimate of the bytes that the descriptors hold.
    pub fn bytes(&self) -> usize {
        let symbols: usize = self.symbols.iter().map(|s| s.len() + 16).sum();
        let additive: usize = self.additive.iter().map(|(_, s)| s.len() + 24).sum();
        std::mem::size_of::<Descriptors>() + symbols + additive
    }
}

/// An `@counter-style` rule.
pub struct CounterStyleRule {
    pub name: Rc<str>,
    pub descriptors: Rc<Descriptors>,
    /// The text of each descriptor that is valid, by its name. The last valid declaration of a name is there.
    pub text: Vec<(&'static str, String)>,
    /// The media lists of the `@media` rules around this rule. All of them must match.
    pub media: Vec<Kept<MediaList>>,
    /// The cascade layer of the rule, as `StyleRule::layer`.
    pub layer: Option<u32>,
}

impl Deep for CounterStyleRule {
    fn deep(&self) -> usize {
        let descriptors = 2 * std::mem::size_of::<usize>() + BLOCK + std::mem::size_of::<Descriptors>() + Descriptors::deep(&self.descriptors);
        shared_text(&self.name) + descriptors + self.text.deep() + self.media.deep()
    }
}

/// The names of the descriptors, in the order of the attributes of `CSSCounterStyleRule`.
pub const DESCRIPTORS: [&str; 10] = ["system", "symbols", "additive-symbols", "negative", "prefix", "suffix", "pad", "range", "fallback", "speak-as"];

/// The names that an `@counter-style` rule of a page cannot define.
const RESERVED: [&str; 6] = ["decimal", "disc", "square", "circle", "disclosure-open", "disclosure-closed"];

fn is_wide_keyword(s: &str) -> bool {
    ["inherit", "initial", "unset", "revert", "revert-layer", "default"].iter().any(|w| s.eq_ignore_ascii_case(w))
}

/// The name of a counter style as the engine keeps it, or `None` if the identifier is not a name. The name of a
/// predefined style has lower case letters (the standard, section 3: such a name is lowercased where it is used).
pub fn style_name(ident: &str) -> Option<Rc<str>> {
    if ident.eq_ignore_ascii_case("none") || is_wide_keyword(ident) {
        return None;
    }
    if ident.bytes().any(|b| b.is_ascii_uppercase()) {
        let lower = ident.to_ascii_lowercase();
        if let Some(rule) = predefined(&lower) {
            return Some(rule.name.clone());
        }
    }
    Some(Rc::from(ident))
}

/// Who wrote an `@counter-style` rule.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Source {
    /// A style sheet of a page.
    Page,
    /// The text of the predefined styles: each name and each system is valid.
    Predefined,
    /// The text of a `CSSCounterStyleRule`: a rule that defines no counter style is a rule too.
    Cssom,
}

/// The text of the value of a descriptor with one space between its parts and with each string in double
/// quotes. The value has only identifiers, strings, integers, and commas.
fn normalize(value: &str) -> String {
    let mut input = ParserInput::new(value);
    let mut input = Parser::new(&mut input);
    let mut out = String::new();
    while let Ok(token) = input.next() {
        if !out.is_empty() && !matches!(token, Token::Comma) {
            out.push(' ');
        }
        let _ = token.to_css(&mut out);
    }
    out
}

/// Parses the name in the prelude of an `@counter-style` rule. `ua`: the rule is a predefined style.
pub fn parse_rule_name(input: &mut Parser, ua: bool) -> Result<Rc<str>, ()> {
    let ident = input.expect_ident().map_err(|_| ())?.to_string();
    input.expect_exhausted().map_err(|_| ())?;
    if ua {
        return Ok(Rc::from(ident));
    }
    let name = style_name(&ident).ok_or(())?;
    if RESERVED.contains(&&*name) {
        return Err(());
    }
    Ok(name)
}

/// A symbol: a string or an identifier. An image is not implemented, so a descriptor with an image is not valid.
fn parse_symbol(input: &mut Parser) -> Result<Rc<str>, ()> {
    let text: Rc<str> = match input.next().map_err(|_| ())? {
        Token::QuotedString(s) => Rc::from(&**s),
        Token::Ident(s) if !is_wide_keyword(s) => Rc::from(&**s),
        _ => return Err(()),
    };
    if text.chars().count() > MAX_SYMBOL_CHARS {
        return Err(());
    }
    Ok(text)
}

/// The name of a counter style in a value. The name of a rule of a page has case.
fn parse_name(input: &mut Parser) -> Result<Rc<str>, ()> {
    let ident = input.expect_ident().map_err(|_| ())?.to_string();
    style_name(&ident).ok_or(())
}

fn integer(input: &mut Parser) -> Result<i32, ()> {
    input.expect_integer().map_err(|_| ())
}

/// Parses the value of one descriptor into `d`. Returns false, and changes nothing, if the value is not valid.
/// `ua` permits the systems of the predefined styles.
fn parse_descriptor(d: &mut Descriptors, name: &str, value: &str, ua: bool) -> bool {
    if super::nests_too_deep(value) {
        return false;
    }
    let mut input = ParserInput::new(value);
    let mut input = Parser::new(&mut input);
    let i = &mut input;
    let mut next = d.clone();
    let done: Result<(), ()> = (|| {
        match name {
            "system" => {
                let word = parse_ident(i)?;
                next.system = match word.as_str() {
                    "cyclic" => System::Cyclic,
                    "numeric" => System::Numeric,
                    "alphabetic" => System::Alphabetic,
                    "symbolic" => System::Symbolic,
                    "additive" => System::Additive,
                    "fixed" => System::Fixed(i.try_parse(integer).unwrap_or(1)),
                    "extends" => System::Extends(parse_name(i)?),
                    "-gloria-chinese" if ua => System::Chinese(u8::try_from(integer(i)?).ok().filter(|k| (*k as usize) < CHINESE.len()).ok_or(())?),
                    "-gloria-ethiopic" if ua => System::Ethiopic,
                    _ => return Err(()),
                };
            }
            "symbols" => {
                let mut list = Vec::new();
                while !i.is_exhausted() {
                    list.push(parse_symbol(i)?);
                    if list.len() > MAX_SYMBOLS {
                        return Err(());
                    }
                }
                if list.is_empty() {
                    return Err(());
                }
                next.symbols = list;
            }
            "additive-symbols" => {
                let list = i
                    .parse_comma_separated(|i| {
                        // The weight and the symbol, in any order.
                        let first = i.try_parse(integer).ok();
                        let symbol = parse_symbol(i).map_err(|_| i.new_custom_error::<(), ()>(()))?;
                        let weight = match first {
                            Some(w) => w,
                            None => integer(i).map_err(|_| i.new_custom_error::<(), ()>(()))?,
                        };
                        u32::try_from(weight).map(|w| (w, symbol)).map_err(|_| i.new_custom_error::<(), ()>(()))
                    })
                    .map_err(|_| ())?;
                // Each weight is smaller than the weight before it.
                if list.len() > MAX_SYMBOLS || list.windows(2).any(|w| w[1].0 >= w[0].0) {
                    return Err(());
                }
                next.additive = list;
            }
            "negative" => {
                let before = parse_symbol(i)?;
                let after = if i.is_exhausted() { Rc::from("") } else { parse_symbol(i)? };
                next.negative = Some((before, after));
            }
            "prefix" => next.prefix = Some(parse_symbol(i)?),
            "suffix" => next.suffix = Some(parse_symbol(i)?),
            "range" => {
                if i.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
                    next.range = Some(Vec::new());
                } else {
                    let bound = |i: &mut Parser| -> Result<Bound, ()> {
                        if i.try_parse(|i| i.expect_ident_matching("infinite")).is_ok() {
                            return Ok(None);
                        }
                        integer(i).map(Some)
                    };
                    let list = i
                        .parse_comma_separated(|i| {
                            let low = bound(i).map_err(|_| i.new_custom_error::<(), ()>(()))?;
                            let high = bound(i).map_err(|_| i.new_custom_error::<(), ()>(()))?;
                            // A range whose lower limit is above its upper limit is not valid.
                            if matches!((low, high), (Some(a), Some(b)) if a > b) {
                                return Err(i.new_custom_error::<(), ()>(()));
                            }
                            Ok((low, high))
                        })
                        .map_err(|_| ())?;
                    if list.len() > MAX_SYMBOLS {
                        return Err(());
                    }
                    next.range = Some(list);
                }
            }
            "pad" => {
                // The length and the symbol, in any order.
                let first = i.try_parse(integer).ok();
                let symbol = parse_symbol(i)?;
                let length = match first {
                    Some(n) => n,
                    None => integer(i)?,
                };
                next.pad = Some((u32::try_from(length).map_err(|_| ())?, symbol));
            }
            "fallback" => next.fallback = Some(parse_name(i)?),
            "speak-as" => {
                let word = parse_ident(i)?;
                if !matches!(word.as_str(), "auto" | "bullets" | "numbers" | "words" | "spell-out") && style_name(&word).is_none() {
                    return Err(());
                }
                next.speak_as = Some(Rc::from(word.as_str()));
            }
            _ => return Err(()),
        }
        i.expect_exhausted().map_err(|_| ())
    })();
    if done.is_ok() {
        *d = next;
    }
    done.is_ok()
}

/// True if the descriptors make a rule that defines a counter style (the standard, section 3.1 to 3.7): a system
/// with symbols has its symbols, and `extends` has none.
fn complete(d: &Descriptors) -> bool {
    match d.system {
        System::Cyclic | System::Symbolic | System::Fixed(_) => !d.symbols.is_empty(),
        System::Numeric | System::Alphabetic => d.symbols.len() >= 2,
        System::Additive => !d.additive.is_empty(),
        System::Extends(_) => d.symbols.is_empty() && d.additive.is_empty(),
        System::Chinese(_) | System::Ethiopic => true,
    }
}

impl CounterStyleRule {
    /// Makes a rule from the descriptors of its block: the names in lower case and the texts of the values.
    /// `None`: the rule defines no counter style.
    pub(crate) fn from_descriptors(name: Rc<str>, list: &[(String, String)], media: Vec<Kept<MediaList>>, layer: Option<u32>, source: Source) -> Option<CounterStyleRule> {
        let mut d = Descriptors::default();
        let mut text: Vec<(&'static str, String)> = Vec::new();
        for (key, value) in list {
            let Some(key) = DESCRIPTORS.iter().find(|k| **k == key) else { continue };
            if parse_descriptor(&mut d, key, value, source == Source::Predefined) {
                text.retain(|(k, _)| k != key);
                text.push((key, normalize(value)));
            }
        }
        (source == Source::Cssom || complete(&d)).then(|| CounterStyleRule { name, descriptors: Rc::new(d), text, media, layer })
    }

    /// The text of a descriptor, or the empty string if the rule does not have it.
    pub fn descriptor_text(&self, name: &str) -> &str {
        self.text.iter().find(|(k, _)| *k == name).map_or("", |(_, v)| v)
    }

    /// The rule with a new name, as the setter of `CSSCounterStyleRule` makes it. `None`: the text is not a name
    /// for a rule of a page.
    pub fn with_name(&self, name: &str) -> Option<CounterStyleRule> {
        let mut input = ParserInput::new(name);
        let name = parse_rule_name(&mut Parser::new(&mut input), false).ok()?;
        Some(CounterStyleRule { name, descriptors: self.descriptors.clone(), text: self.text.clone(), media: self.media.clone(), layer: self.layer })
    }

    /// The rule with a new value of one descriptor, as a setter of `CSSCounterStyleRule` makes it. `None`: the
    /// value is not valid, or it changes the algorithm of the system, or a rule that defines a counter style
    /// defines none with it; then the setter changes nothing.
    pub fn with_descriptor(&self, name: &str, value: &str) -> Option<CounterStyleRule> {
        let key = *DESCRIPTORS.iter().find(|k| **k == name)?;
        let mut d = (*self.descriptors).clone();
        if !parse_descriptor(&mut d, key, value, false) {
            return None;
        }
        if key == "system" && std::mem::discriminant(&d.system) != std::mem::discriminant(&self.descriptors.system) {
            return None;
        }
        if !complete(&d) && complete(&self.descriptors) {
            return None;
        }
        let mut text = self.text.clone();
        text.retain(|(k, _)| *k != key);
        text.push((key, normalize(value)));
        Some(CounterStyleRule { name: self.name.clone(), descriptors: Rc::new(d), text, media: self.media.clone(), layer: self.layer })
    }

    /// The text of the rule.
    pub fn css_text(&self) -> String {
        let mut out = format!("@counter-style {} {{", self.name);
        for key in DESCRIPTORS {
            let value = self.descriptor_text(key);
            if !value.is_empty() {
                out.push_str(&format!(" {key}: {value};"));
            }
        }
        out.push_str(" }");
        out
    }
}

/// Parses the arguments of `symbols()`: a system (`cyclic`, `numeric`, `alphabetic`, `symbolic`, or `fixed`; the
/// default is `symbolic`) and one or more strings. The style has no prefix, and its suffix is a space.
pub fn parse_symbols_function(input: &mut Parser) -> Result<Rc<Descriptors>, ()> {
    let system = match input.try_parse(parse_ident).ok().as_deref() {
        None | Some("symbolic") => System::Symbolic,
        Some("cyclic") => System::Cyclic,
        Some("numeric") => System::Numeric,
        Some("alphabetic") => System::Alphabetic,
        Some("fixed") => System::Fixed(1),
        Some(_) => return Err(()),
    };
    let mut symbols = Vec::new();
    while !input.is_exhausted() {
        let text: Rc<str> = Rc::from(&**input.expect_string().map_err(|_| ())?);
        if text.chars().count() > MAX_SYMBOL_CHARS || symbols.len() >= MAX_SYMBOLS {
            return Err(());
        }
        symbols.push(text);
    }
    let d = Descriptors { system, symbols, prefix: Some(Rc::from("")), suffix: Some(Rc::from(" ")), ..Descriptors::default() };
    complete(&d).then(|| Rc::new(d)).ok_or(())
}

/// Parses a counter style in a value: a name, or `symbols()`.
pub fn parse_counter_style(input: &mut Parser) -> Result<CounterStyle, ()> {
    if let Ok(d) = input.try_parse(|i| {
        i.expect_function_matching("symbols").map_err(|_| ())?;
        i.parse_nested_block(|i| parse_symbols_function(i).map_err(|_| i.new_custom_error::<(), ()>(()))).map_err(|_| ())
    }) {
        return Ok(CounterStyle::Symbols(Kept::new((*d).clone())));
    }
    parse_name(input).map(|name| CounterStyle::Name(Text::from(&*name)))
}

/// The text of a string in a style sheet.
pub(super) fn quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\n' => out.push_str("\\a "),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The text of a counter style in a value.
pub fn style_text(style: &CounterStyle) -> String {
    match style {
        CounterStyle::Name(name) => name.to_string(),
        CounterStyle::Symbols(d) => {
            let system = match d.system {
                System::Cyclic => "cyclic ",
                System::Numeric => "numeric ",
                System::Alphabetic => "alphabetic ",
                System::Fixed(_) => "fixed ",
                _ => "",
            };
            format!("symbols({system}{})", d.symbols.iter().map(|s| quoted(s)).collect::<Vec<_>>().join(" "))
        }
    }
}

// ---- The predefined counter styles ----

/// The tables of the Chinese styles of section 7.2: the ten digits, and the markers of the tens, the hundreds,
/// and the thousands. The last item is true for an informal style.
const CHINESE: [([char; 10], [char; 3], bool); 4] = [
    (['零', '一', '二', '三', '四', '五', '六', '七', '八', '九'], ['十', '百', '千'], true),
    (['零', '壹', '贰', '叁', '肆', '伍', '陆', '柒', '捌', '玖'], ['拾', '佰', '仟'], false),
    (['零', '一', '二', '三', '四', '五', '六', '七', '八', '九'], ['十', '百', '千'], true),
    (['零', '壹', '貳', '參', '肆', '伍', '陸', '柒', '捌', '玖'], ['拾', '佰', '仟'], false),
];

/// The predefined styles with their symbols (the standard, section 6).
const PREDEFINED: &str = r#"
@counter-style decimal { system: numeric; symbols: '0' '1' '2' '3' '4' '5' '6' '7' '8' '9' }
@counter-style decimal-leading-zero { system: extends decimal; pad: 2 '0' }
@counter-style arabic-indic { system: numeric; symbols: '٠' '١' '٢' '٣' '٤' '٥' '٦' '٧' '٨' '٩' }
@counter-style armenian { system: additive; range: 1 9999; additive-symbols: 9000 'Ք', 8000 'Փ', 7000 'Ւ', 6000 'Ց', 5000 'Ր', 4000 'Տ', 3000 'Վ', 2000 'Ս', 1000 'Ռ', 900 'Ջ', 800 'Պ', 700 'Չ', 600 'Ո', 500 'Շ', 400 'Ն', 300 'Յ', 200 'Մ', 100 'Ճ', 90 'Ղ', 80 'Ձ', 70 'Հ', 60 'Կ', 50 'Ծ', 40 'Խ', 30 'Լ', 20 'Ի', 10 'Ժ', 9 'Թ', 8 'Ը', 7 'Է', 6 'Զ', 5 'Ե', 4 'Դ', 3 'Գ', 2 'Բ', 1 'Ա' }
@counter-style upper-armenian { system: extends armenian }
@counter-style lower-armenian { system: additive; range: 1 9999; additive-symbols: 9000 'ք', 8000 'փ', 7000 'ւ', 6000 'ց', 5000 'ր', 4000 'տ', 3000 'վ', 2000 'ս', 1000 'ռ', 900 'ջ', 800 'պ', 700 'չ', 600 'ո', 500 'շ', 400 'ն', 300 'յ', 200 'մ', 100 'ճ', 90 'ղ', 80 'ձ', 70 'հ', 60 'կ', 50 'ծ', 40 'խ', 30 'լ', 20 'ի', 10 'ժ', 9 'թ', 8 'ը', 7 'է', 6 'զ', 5 'ե', 4 'դ', 3 'գ', 2 'բ', 1 'ա' }
@counter-style bengali { system: numeric; symbols: '০' '১' '২' '৩' '৪' '৫' '৬' '৭' '৮' '৯' }
@counter-style cambodian { system: numeric; symbols: '០' '១' '២' '៣' '៤' '៥' '៦' '៧' '៨' '៩' }
@counter-style khmer { system: extends cambodian }
@counter-style cjk-decimal { system: numeric; range: 0 infinite; symbols: '〇' '一' '二' '三' '四' '五' '六' '七' '八' '九'; suffix: '、' }
@counter-style devanagari { system: numeric; symbols: '०' '१' '२' '३' '४' '५' '६' '७' '८' '९' }
@counter-style georgian { system: additive; range: 1 19999; additive-symbols: 10000 'ჵ', 9000 'ჰ', 8000 'ჯ', 7000 'ჴ', 6000 'ხ', 5000 'ჭ', 4000 'წ', 3000 'ძ', 2000 'ც', 1000 'ჩ', 900 'შ', 800 'ყ', 700 'ღ', 600 'ქ', 500 'ფ', 400 'ჳ', 300 'ტ', 200 'ს', 100 'რ', 90 'ჟ', 80 'პ', 70 'ო', 60 'ჲ', 50 'ნ', 40 'მ', 30 'ლ', 20 'კ', 10 'ი', 9 'თ', 8 'ჱ', 7 'ზ', 6 'ვ', 5 'ე', 4 'დ', 3 'გ', 2 'ბ', 1 'ა' }
@counter-style gujarati { system: numeric; symbols: '૦' '૧' '૨' '૩' '૪' '૫' '૬' '૭' '૮' '૯' }
@counter-style gurmukhi { system: numeric; symbols: '੦' '੧' '੨' '੩' '੪' '੫' '੬' '੭' '੮' '੯' }
@counter-style hebrew { system: additive; range: 1 10999; additive-symbols: 10000 'י׳', 9000 'ט׳', 8000 'ח׳', 7000 'ז׳', 6000 'ו׳', 5000 'ה׳', 4000 'ד׳', 3000 'ג׳', 2000 'ב׳', 1000 'א׳', 400 'ת', 300 'ש', 200 'ר', 100 'ק', 90 'צ', 80 'פ', 70 'ע', 60 'ס', 50 'נ', 40 'מ', 30 'ל', 20 'כ', 19 'יט', 18 'יח', 17 'יז', 16 'טז', 15 'טו', 10 'י', 9 'ט', 8 'ח', 7 'ז', 6 'ו', 5 'ה', 4 'ד', 3 'ג', 2 'ב', 1 'א' }
@counter-style kannada { system: numeric; symbols: '೦' '೧' '೨' '೩' '೪' '೫' '೬' '೭' '೮' '೯' }
@counter-style lao { system: numeric; symbols: '໐' '໑' '໒' '໓' '໔' '໕' '໖' '໗' '໘' '໙' }
@counter-style malayalam { system: numeric; symbols: '൦' '൧' '൨' '൩' '൪' '൫' '൬' '൭' '൮' '൯' }
@counter-style mongolian { system: numeric; symbols: '᠐' '᠑' '᠒' '᠓' '᠔' '᠕' '᠖' '᠗' '᠘' '᠙' }
@counter-style myanmar { system: numeric; symbols: '၀' '၁' '၂' '၃' '၄' '၅' '၆' '၇' '၈' '၉' }
@counter-style oriya { system: numeric; symbols: '୦' '୧' '୨' '୩' '୪' '୫' '୬' '୭' '୮' '୯' }
@counter-style persian { system: numeric; symbols: '۰' '۱' '۲' '۳' '۴' '۵' '۶' '۷' '۸' '۹' }
@counter-style lower-roman { system: additive; range: 1 3999; additive-symbols: 1000 m, 900 cm, 500 d, 400 cd, 100 c, 90 xc, 50 l, 40 xl, 10 x, 9 ix, 5 v, 4 iv, 1 i }
@counter-style upper-roman { system: additive; range: 1 3999; additive-symbols: 1000 M, 900 CM, 500 D, 400 CD, 100 C, 90 XC, 50 L, 40 XL, 10 X, 9 IX, 5 V, 4 IV, 1 I }
@counter-style tamil { system: numeric; symbols: '௦' '௧' '௨' '௩' '௪' '௫' '௬' '௭' '௮' '௯' }
@counter-style telugu { system: numeric; symbols: '౦' '౧' '౨' '౩' '౪' '౫' '౬' '౭' '౮' '౯' }
@counter-style thai { system: numeric; symbols: '๐' '๑' '๒' '๓' '๔' '๕' '๖' '๗' '๘' '๙' }
@counter-style tibetan { system: numeric; symbols: '༠' '༡' '༢' '༣' '༤' '༥' '༦' '༧' '༨' '༩' }
@counter-style lower-alpha { system: alphabetic; symbols: a b c d e f g h i j k l m n o p q r s t u v w x y z }
@counter-style lower-latin { system: extends lower-alpha }
@counter-style upper-alpha { system: alphabetic; symbols: A B C D E F G H I J K L M N O P Q R S T U V W X Y Z }
@counter-style upper-latin { system: extends upper-alpha }
@counter-style lower-greek { system: alphabetic; symbols: 'α' 'β' 'γ' 'δ' 'ε' 'ζ' 'η' 'θ' 'ι' 'κ' 'λ' 'μ' 'ν' 'ξ' 'ο' 'π' 'ρ' 'σ' 'τ' 'υ' 'φ' 'χ' 'ψ' 'ω' }
@counter-style hiragana { system: alphabetic; symbols: 'あ' 'い' 'う' 'え' 'お' 'か' 'き' 'く' 'け' 'こ' 'さ' 'し' 'す' 'せ' 'そ' 'た' 'ち' 'つ' 'て' 'と' 'な' 'に' 'ぬ' 'ね' 'の' 'は' 'ひ' 'ふ' 'へ' 'ほ' 'ま' 'み' 'む' 'め' 'も' 'や' 'ゆ' 'よ' 'ら' 'り' 'る' 'れ' 'ろ' 'わ' 'ゐ' 'ゑ' 'を' 'ん'; suffix: '、' }
@counter-style hiragana-iroha { system: alphabetic; symbols: 'い' 'ろ' 'は' 'に' 'ほ' 'へ' 'と' 'ち' 'り' 'ぬ' 'る' 'を' 'わ' 'か' 'よ' 'た' 'れ' 'そ' 'つ' 'ね' 'な' 'ら' 'む' 'う' 'ゐ' 'の' 'お' 'く' 'や' 'ま' 'け' 'ふ' 'こ' 'え' 'て' 'あ' 'さ' 'き' 'ゆ' 'め' 'み' 'し' 'ゑ' 'ひ' 'も' 'せ' 'す'; suffix: '、' }
@counter-style katakana { system: alphabetic; symbols: 'ア' 'イ' 'ウ' 'エ' 'オ' 'カ' 'キ' 'ク' 'ケ' 'コ' 'サ' 'シ' 'ス' 'セ' 'ソ' 'タ' 'チ' 'ツ' 'テ' 'ト' 'ナ' 'ニ' 'ヌ' 'ネ' 'ノ' 'ハ' 'ヒ' 'フ' 'ヘ' 'ホ' 'マ' 'ミ' 'ム' 'メ' 'モ' 'ヤ' 'ユ' 'ヨ' 'ラ' 'リ' 'ル' 'レ' 'ロ' 'ワ' 'ヰ' 'ヱ' 'ヲ' 'ン'; suffix: '、' }
@counter-style katakana-iroha { system: alphabetic; symbols: 'イ' 'ロ' 'ハ' 'ニ' 'ホ' 'ヘ' 'ト' 'チ' 'リ' 'ヌ' 'ル' 'ヲ' 'ワ' 'カ' 'ヨ' 'タ' 'レ' 'ソ' 'ツ' 'ネ' 'ナ' 'ラ' 'ム' 'ウ' 'ヰ' 'ノ' 'オ' 'ク' 'ヤ' 'マ' 'ケ' 'フ' 'コ' 'エ' 'テ' 'ア' 'サ' 'キ' 'ユ' 'メ' 'ミ' 'シ' 'ヱ' 'ヒ' 'モ' 'セ' 'ス'; suffix: '、' }
@counter-style disc { system: cyclic; symbols: '\2022'; suffix: ' ' }
@counter-style circle { system: cyclic; symbols: '\25E6'; suffix: ' ' }
@counter-style square { system: cyclic; symbols: '\25AA'; suffix: ' ' }
@counter-style disclosure-open { system: cyclic; symbols: '\25BE'; suffix: ' ' }
@counter-style disclosure-closed { system: cyclic; symbols: '\25B8'; suffix: ' ' }
@counter-style cjk-earthly-branch { system: fixed; symbols: '子' '丑' '寅' '卯' '辰' '巳' '午' '未' '申' '酉' '戌' '亥'; suffix: '、'; fallback: cjk-decimal }
@counter-style cjk-heavenly-stem { system: fixed; symbols: '甲' '乙' '丙' '丁' '戊' '己' '庚' '辛' '壬' '癸'; suffix: '、'; fallback: cjk-decimal }
@counter-style simp-chinese-informal { system: -gloria-chinese 0; range: -9999 9999; negative: '负'; suffix: '、'; fallback: cjk-decimal }
@counter-style simp-chinese-formal { system: -gloria-chinese 1; range: -9999 9999; negative: '负'; suffix: '、'; fallback: cjk-decimal }
@counter-style trad-chinese-informal { system: -gloria-chinese 2; range: -9999 9999; negative: '負'; suffix: '、'; fallback: cjk-decimal }
@counter-style trad-chinese-formal { system: -gloria-chinese 3; range: -9999 9999; negative: '負'; suffix: '、'; fallback: cjk-decimal }
@counter-style cjk-ideographic { system: extends trad-chinese-informal }
@counter-style ethiopic-numeric { system: -gloria-ethiopic; range: 1 infinite; suffix: '/ ' }
"#;

/// The text of the Japanese and Korean styles of section 7.1. Each one is an additive style: a symbol for each
/// digit at each place. `digits` has the digits 1 to 9, `places` has the markers of the tens, the hundreds, and
/// the thousands, and `one` says if a place with the digit 1 has the digit before its marker.
fn longhand(name: &str, digits: &str, places: [char; 3], one: bool, zero: char, rest: &str) -> String {
    let digits: Vec<char> = digits.chars().collect();
    let mut symbols = Vec::new();
    for (place, weight) in [(Some(places[2]), 1000), (Some(places[1]), 100), (Some(places[0]), 10), (None, 1)] {
        for d in (1..=9).rev() {
            let mut text = String::new();
            if d > 1 || one || place.is_none() {
                text.push(digits[d - 1]);
            }
            text.extend(place);
            symbols.push(format!("{} '{text}'", d * weight));
        }
    }
    symbols.push(format!("0 '{zero}'"));
    format!("@counter-style {name} {{ system: additive; range: -9999 9999; additive-symbols: {}; fallback: cjk-decimal; {rest} }}\n", symbols.join(", "))
}

fn predefined_text() -> String {
    let japanese = "suffix: '、'; negative: 'マイナス'";
    let korean = "suffix: ', '; negative: '마이너스 '";
    let mut text = PREDEFINED.to_string();
    text.push_str(&longhand("japanese-informal", "一二三四五六七八九", ['十', '百', '千'], false, '〇', japanese));
    text.push_str(&longhand("japanese-formal", "壱弐参四伍六七八九", ['拾', '百', '阡'], true, '零', japanese));
    text.push_str(&longhand("korean-hangul-formal", "일이삼사오육칠팔구", ['십', '백', '천'], true, '영', korean));
    text.push_str(&longhand("korean-hanja-informal", "一二三四五六七八九", ['十', '百', '千'], false, '零', korean));
    text.push_str(&longhand("korean-hanja-formal", "壹貳參四五六七八九", ['拾', '百', '仟'], true, '零', korean));
    text
}

thread_local! {
    static RULES: HashMap<Rc<str>, Kept<CounterStyleRule>> = super::sheet::parse_predefined_counter_styles(&predefined_text())
        .into_iter()
        .map(|rule| (rule.name.clone(), rule))
        .collect();
}

/// The predefined counter style with a name.
pub fn predefined(name: &str) -> Option<Kept<CounterStyleRule>> {
    RULES.with(|rules| rules.get(name).cloned())
}

/// The names of the predefined counter styles, in the order of the text.
pub fn predefined_names() -> Vec<Rc<str>> {
    let mut names: Vec<Rc<str>> = RULES.with(|rules| rules.keys().cloned().collect());
    names.sort();
    names
}

// ---- The text of a counter value ----

/// The function that finds the `@counter-style` rule of a page for a name.
pub type Find<'a> = &'a dyn Fn(&str) -> Option<Kept<CounterStyleRule>>;

/// A function that finds no rule: only the predefined styles are there.
pub fn no_rules(_name: &str) -> Option<Kept<CounterStyleRule>> {
    None
}

fn decimal() -> Rc<Descriptors> {
    predefined("decimal").map(|r| r.descriptors.clone()).unwrap_or_default()
}

/// A counter style with the descriptors of the styles that it extends.
struct Resolved {
    /// The descriptors with the algorithm and the symbols.
    base: Rc<Descriptors>,
    negative: (Rc<str>, Rc<str>),
    prefix: Rc<str>,
    suffix: Rc<str>,
    /// An empty list is `auto`.
    range: Vec<(Bound, Bound)>,
    pad: (u32, Rc<str>),
    fallback: Rc<str>,
}

fn resolve(find: Find, style: &CounterStyle) -> Resolved {
    let lookup = |name: &str| find(name).or_else(|| predefined(name)).map(|r| r.descriptors.clone());
    let mut names: Vec<Rc<str>> = Vec::new();
    let first = match style {
        CounterStyle::Name(name) => {
            names.push(Rc::from(&**name));
            lookup(name).unwrap_or_else(decimal)
        }
        CounterStyle::Symbols(d) => Rc::new((**d).clone()),
    };
    // The chain from the style to the style with the algorithm. A style in a cycle of `extends`, and a style
    // that extends a name without a rule, extends `decimal`.
    let mut chain = vec![first];
    while let System::Extends(target) = &chain[chain.len() - 1].system {
        let next = if names.contains(target) || chain.len() > MAX_CHAIN { decimal() } else { lookup(target).unwrap_or_else(decimal) };
        names.push(target.clone());
        chain.push(next);
    }
    // A descriptor that a style does not have comes from the style that it extends.
    fn pick<T: Clone>(chain: &[Rc<Descriptors>], get: impl Fn(&Descriptors) -> Option<T>) -> Option<T> {
        chain.iter().find_map(|d| get(d))
    }
    let empty = || Rc::<str>::from("");
    Resolved {
        negative: pick(&chain, |d| d.negative.clone()).unwrap_or_else(|| (Rc::from("-"), empty())),
        prefix: pick(&chain, |d| d.prefix.clone()).unwrap_or_else(empty),
        suffix: pick(&chain, |d| d.suffix.clone()).unwrap_or_else(|| Rc::from(". ")),
        range: pick(&chain, |d| d.range.clone()).unwrap_or_default(),
        pad: pick(&chain, |d| d.pad.clone()).unwrap_or_else(|| (0, empty())),
        fallback: pick(&chain, |d| d.fallback.clone()).unwrap_or_else(|| Rc::from("decimal")),
        base: chain.pop().unwrap_or_default(),
    }
}

fn chars(s: &str) -> usize {
    s.chars().count()
}

impl Resolved {
    /// True for a system whose algorithm gets the absolute value: the style writes the sign.
    fn uses_negative(&self) -> bool {
        matches!(self.base.system, System::Symbolic | System::Alphabetic | System::Numeric | System::Additive | System::Chinese(_))
    }

    fn in_range(&self, value: i32) -> bool {
        if self.range.is_empty() {
            // `auto`: the range of the system.
            return match self.base.system {
                System::Alphabetic | System::Symbolic | System::Ethiopic => value >= 1,
                System::Additive => value >= 0,
                _ => true,
            };
        }
        self.range.iter().any(|(low, high)| low.is_none_or(|l| value >= l) && high.is_none_or(|h| value <= h))
    }

    /// The representation of the value without the sign and the padding, or `None` if the system has none for
    /// the value or if it is longer than the limit. `n` is the absolute value for a system with a sign.
    fn initial(&self, value: i32) -> Option<String> {
        let d = &*self.base;
        let n = if self.uses_negative() { value.unsigned_abs() as u64 } else { 0 };
        let count = d.symbols.len() as u64;
        match d.system {
            System::Cyclic => Some(d.symbols[(value as i64 - 1).rem_euclid(count as i64) as usize].to_string()),
            System::Fixed(first) => {
                let at = value as i64 - first as i64;
                (0..count as i64).contains(&at).then(|| d.symbols[at as usize].to_string())
            }
            System::Symbolic => {
                if n == 0 {
                    return None;
                }
                let symbol = &d.symbols[((n - 1) % count) as usize];
                let times = n.div_ceil(count);
                (times.saturating_mul(chars(symbol) as u64) <= MAX_REPRESENTATION as u64).then(|| symbol.repeat(times as usize))
            }
            System::Alphabetic => {
                if n == 0 {
                    return None;
                }
                let mut parts = Vec::new();
                let mut n = n;
                while n > 0 {
                    n -= 1;
                    parts.push(&*d.symbols[(n % count) as usize]);
                    n /= count;
                }
                Some(parts.into_iter().rev().collect())
            }
            System::Numeric => {
                if n == 0 {
                    return Some(d.symbols[0].to_string());
                }
                let mut parts = Vec::new();
                let mut n = n;
                while n > 0 {
                    parts.push(&*d.symbols[(n % count) as usize]);
                    n /= count;
                }
                Some(parts.into_iter().rev().collect())
            }
            System::Additive => {
                if n == 0 {
                    return d.additive.iter().find(|(w, _)| *w == 0).map(|(_, s)| s.to_string());
                }
                let mut out = String::new();
                let mut length = 0u64;
                let mut n = n;
                for (weight, symbol) in &d.additive {
                    let weight = *weight as u64;
                    if weight == 0 || weight > n {
                        continue;
                    }
                    let times = n / weight;
                    length = length.saturating_add(times.saturating_mul(chars(symbol) as u64));
                    if length > MAX_REPRESENTATION as u64 {
                        return None;
                    }
                    out.push_str(&symbol.repeat(times as usize));
                    n -= times * weight;
                    if n == 0 {
                        break;
                    }
                }
                (n == 0).then_some(out)
            }
            System::Chinese(kind) => {
                let (digits, markers, informal) = CHINESE.get(kind as usize)?;
                (n <= 9999).then(|| chinese(n as u32, digits, markers, *informal))
            }
            System::Ethiopic => (value >= 1).then(|| ethiopic(value as u32)),
            System::Extends(_) => None,
        }
    }

    /// The representation of the value with the sign and the padding (the standard, section 2, "generate a
    /// counter representation"), or `None` if the style has none: then the fallback style gives it.
    fn represent(&self, value: i32) -> Option<String> {
        if !self.in_range(value) {
            return None;
        }
        let initial = self.initial(value)?;
        let negative = value < 0 && self.uses_negative();
        let mut length = chars(&initial);
        if negative {
            length += chars(&self.negative.0) + chars(&self.negative.1);
        }
        let padding = (self.pad.0 as usize).saturating_sub(length);
        if length.saturating_add(padding.saturating_mul(chars(&self.pad.1).max(1))) > MAX_REPRESENTATION {
            return None;
        }
        let mut out = String::new();
        if negative {
            out.push_str(&self.negative.0);
        }
        out.push_str(&self.pad.1.repeat(padding));
        out.push_str(&initial);
        if negative {
            out.push_str(&self.negative.1);
        }
        Some(out)
    }
}

/// The Chinese styles of section 7.2 for a number from 0 to 9999.
fn chinese(n: u32, digits: &[char; 10], markers: &[char; 3], informal: bool) -> String {
    if n == 0 {
        return digits[0].to_string();
    }
    let mut out = String::new();
    let parts = [n / 1000 % 10, n / 100 % 10, n / 10 % 10, n % 10];
    // A run of zeros between two digits is one zero. The zeros at the start and at the end go away.
    let mut started = false;
    let mut zero = false;
    for (i, d) in parts.iter().enumerate() {
        if *d == 0 {
            zero = started;
            continue;
        }
        if zero {
            out.push(digits[0]);
            zero = false;
        }
        // In the informal styles, the numbers 10 to 19 do not have the digit for the tens.
        if !(informal && i == 2 && *d == 1 && (10..20).contains(&n)) {
            out.push(digits[*d as usize]);
        }
        if i < 3 {
            out.push(markers[2 - i]);
        }
        started = true;
    }
    out
}

/// `ethiopic-numeric` (section 7.3) for a number that is 1 or more.
fn ethiopic(n: u32) -> String {
    const ONES: [char; 9] = ['፩', '፪', '፫', '፬', '፭', '፮', '፯', '፰', '፱'];
    const TENS: [char; 9] = ['፲', '፳', '፴', '፵', '፶', '፷', '፸', '፹', '፺'];
    if n == 1 {
        return ONES[0].to_string();
    }
    // The groups of two digits, from the least significant one.
    let mut groups = Vec::new();
    let mut rest = n;
    while rest > 0 {
        groups.push(rest % 100);
        rest /= 100;
    }
    let mut out = String::new();
    for (index, group) in groups.iter().copied().enumerate().rev() {
        let last = index == groups.len() - 1;
        let odd = index % 2 == 1;
        // A group with the value 1 has no digit if it is the most significant group or if its index is odd.
        if group != 0 && !(group == 1 && (last || odd)) {
            if group / 10 > 0 {
                out.push(TENS[(group / 10 - 1) as usize]);
            }
            if group % 10 > 0 {
                out.push(ONES[(group % 10 - 1) as usize]);
            }
        }
        if odd {
            if group != 0 {
                out.push('፻');
            }
        } else if index != 0 {
            out.push('፼');
        }
    }
    out
}

/// The style that represents the value, and the representation: the style, or the first style of its fallback
/// chain that has a representation.
fn generate(find: Find, style: &CounterStyle, value: i32) -> (Resolved, String) {
    let mut style = style.clone();
    let mut seen: Vec<Rc<str>> = Vec::new();
    for _ in 0..MAX_CHAIN {
        let resolved = resolve(find, &style);
        if let Some(text) = resolved.represent(value) {
            return (resolved, text);
        }
        // A fallback that comes back to a style that had no representation ends at `decimal`.
        if seen.contains(&resolved.fallback) {
            break;
        }
        seen.push(resolved.fallback.clone());
        style = CounterStyle::Name(Text::from(&*resolved.fallback));
    }
    (resolve(find, &CounterStyle::Name(Text::from("decimal"))), value.to_string())
}

/// The text of a counter value in a counter style, as `counter()` and `counters()` give it: without the prefix
/// and the suffix.
pub fn counter_text(find: Find, style: &CounterStyle, value: i32) -> String {
    generate(find, style, value).1
}

/// The text of the marker of a list item: the prefix, the representation, and the suffix. The prefix and the
/// suffix are those of the style of the list item, also when a fallback style gives the representation.
pub fn marker_text(find: Find, style: &CounterStyle, value: i32) -> String {
    let own = resolve(find, style);
    format!("{}{}{}", own.prefix, generate(find, style, value).1, own.suffix)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(name: &str, n: i32) -> String {
        counter_text(&no_rules, &CounterStyle::Name(Text::from(name)), n)
    }

    #[test]
    fn the_predefined_styles() {
        let t = text;
        assert_eq!(t("decimal", -3), "-3");
        assert_eq!(t("decimal-leading-zero", 7), "07");
        assert_eq!(t("decimal-leading-zero", 123), "123");
        assert_eq!(t("decimal-leading-zero", -7), "-7");
        assert_eq!(t("decimal-leading-zero", -17), "-17");
        assert_eq!(t("lower-alpha", 1), "a");
        assert_eq!(t("lower-alpha", 26), "z");
        assert_eq!(t("lower-alpha", 27), "aa");
        assert_eq!(t("upper-latin", 28), "AB");
        assert_eq!(t("upper-alpha", 0), "0");
        assert_eq!(t("lower-roman", 1994), "mcmxciv");
        assert_eq!(t("upper-roman", 14), "XIV");
        assert_eq!(t("upper-roman", 4000), "4000");
        assert_eq!(t("lower-greek", 18), "σ");
        assert_eq!(t("lower-greek", 25), "αα");
        assert_eq!(t("hiragana", 48), "ん");
        assert_eq!(t("hiragana", 49), "ああ");
        assert_eq!(t("katakana", 6), "カ");
        assert_eq!(t("hiragana-iroha", 47), "す");
        assert_eq!(t("katakana-iroha", 3), "ハ");
        assert_eq!(t("arabic-indic", 12), "١٢");
        assert_eq!(t("persian", 90), "۹۰");
        assert_eq!(t("devanagari", 5), "५");
        assert_eq!(t("thai", 10), "๑๐");
        assert_eq!(t("cjk-decimal", 105), "一〇五");
        assert_eq!(t("disc", 4), "•");
        assert_eq!(t("no-such-style", 4), "4");
    }

    #[test]
    fn the_chinese_styles() {
        let cases = [
            (0, "零"),
            (1, "一"),
            (10, "十"),
            (11, "十一"),
            (19, "十九"),
            (20, "二十"),
            (21, "二十一"),
            (100, "一百"),
            (101, "一百零一"),
            (110, "一百一十"),
            (111, "一百一十一"),
            (1000, "一千"),
            (1001, "一千零一"),
            (1010, "一千零一十"),
            (1100, "一千一百"),
            (9999, "九千九百九十九"),
            (-12, "负十二"),
        ];
        for (n, want) in cases {
            assert_eq!(text("simp-chinese-informal", n), want, "{n}");
        }
        assert_eq!(text("trad-chinese-informal", -12), "負十二");
        assert_eq!(text("cjk-ideographic", 21), "二十一");
        assert_eq!(text("simp-chinese-formal", 10), "壹拾");
        assert_eq!(text("simp-chinese-formal", 1234), "壹仟贰佰叁拾肆");
        assert_eq!(text("trad-chinese-formal", 2036), "貳仟零參拾陸");
        // A number outside of the range of the style uses `cjk-decimal`.
        assert_eq!(text("simp-chinese-informal", 10000), "一〇〇〇〇");
        // `cjk-decimal` has no negative numbers: its fallback is `decimal`.
        assert_eq!(text("simp-chinese-informal", -10000), "-10000");
    }

    #[test]
    fn the_text_of_the_predefined_styles_is_valid() {
        // Each rule of the text defines a style.
        assert_eq!(predefined_names().len(), predefined_text().matches("@counter-style").count());
        assert_eq!(predefined_names().len(), 55);
    }
}
