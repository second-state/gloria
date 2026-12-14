//! The number format without JavaScript objects: the resolved options, the rounding, and the output parts.
//!
//! A formatted number has three layers around the digits, as in ICU. A range uses the layers to find the text
//! that the two ends share:
//! - inner: the compact symbol or the exponent,
//! - middle: the sign, the currency symbol, and the percent sign (from the number pattern),
//! - outer: the unit or the currency name.

use super::super::data::*;
use super::super::decimal::{Decimal, RoundingMode};
use super::super::pluralrules::{select, Operands};

/// One part of the output: the type and the text.
pub type Part = (&'static str, String);

/// A value to format (an Intl mathematical value).
#[derive(Clone, Debug, PartialEq)]
pub enum Num {
    NaN,
    /// The flag is true for negative infinity.
    Infinity(bool),
    Finite(Decimal),
}

impl Num {
    pub fn from_f64(x: f64) -> Num {
        if x.is_nan() {
            Num::NaN
        } else if x.is_infinite() {
            Num::Infinity(x < 0.0)
        } else {
            Num::Finite(Decimal::from_f64(x))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoundingType {
    FractionDigits,
    SignificantDigits,
    MorePrecision,
    LessPrecision,
}

/// The digit options of a number format (ECMA-402, SetNumberFormatDigitOptions).
#[derive(Clone, Debug, PartialEq)]
pub struct DigitOptions {
    pub min_int: u32,
    pub min_frac: u32,
    pub max_frac: u32,
    pub min_sig: u32,
    pub max_sig: u32,
    pub rounding_type: RoundingType,
    pub increment: u32,
    pub mode: RoundingMode,
    /// `trailingZeroDisplay: "stripIfInteger"`.
    pub strip_if_integer: bool,
}

impl DigitOptions {
    /// Fraction digits only, with the defaults of the other options.
    pub fn fraction(min_frac: u32, max_frac: u32) -> DigitOptions {
        DigitOptions { min_int: 1, min_frac, max_frac, min_sig: 1, max_sig: 21, rounding_type: RoundingType::FractionDigits, increment: 1, mode: RoundingMode::HalfExpand, strip_if_integer: false }
    }

    /// FormatNumericToString without the sign: round the value and give its digits.
    pub fn round(&self, x: &Decimal) -> Rounded {
        // ToRawFixed: the value, the least number of fraction digits, and the rounding magnitude.
        let fixed = || (x.round(-(self.max_frac as i32), self.increment, self.mode), self.min_frac as i64, -(self.max_frac as i64));
        // ToRawPrecision.
        let precision = || {
            if x.is_zero() {
                return (x.clone(), self.min_sig as i64 - 1, 1 - self.max_sig as i64);
            }
            let v = x.round(x.magnitude() - self.max_sig as i32 + 1, 1, self.mode);
            let e = v.magnitude() as i64;
            (v, self.min_sig as i64 - 1 - e, e - self.max_sig as i64 + 1)
        };
        let (value, min_frac, _) = match self.rounding_type {
            RoundingType::FractionDigits => fixed(),
            RoundingType::SignificantDigits => precision(),
            RoundingType::MorePrecision | RoundingType::LessPrecision => {
                let (s, f) = (precision(), fixed());
                if (s.2 <= f.2) == (self.rounding_type == RoundingType::MorePrecision) {
                    s
                } else {
                    f
                }
            }
        };
        let (mut int, mut frac) = value.to_digit_strings(min_frac.max(0) as usize);
        if self.strip_if_integer && frac.bytes().all(|b| b == b'0') {
            frac.clear();
        }
        while (int.len() as u32) < self.min_int {
            int.insert(0, '0');
        }
        Rounded { value, int, frac }
    }
}

/// A rounded value and its ASCII digits before and after the decimal point.
pub struct Rounded {
    pub value: Decimal,
    pub int: String,
    pub frac: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Decimal,
    Percent,
    Currency,
    Unit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notation {
    Standard,
    Scientific,
    Engineering,
    Compact,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignDisplay {
    Auto,
    Never,
    Always,
    ExceptZero,
    Negative,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grouping {
    Never,
    Min2,
    Auto,
    Always,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurrencyDisplay {
    Code,
    Symbol,
    NarrowSymbol,
    Name,
}

/// The internal slots of an `Intl.NumberFormat` object, and the locale data that it uses.
#[derive(Clone, Debug)]
pub struct Formatter {
    pub locale: String,
    pub data_locale: String,
    pub numbering_system: String,
    pub style: Style,
    /// The currency code in upper case.
    pub currency: Option<String>,
    pub currency_display: CurrencyDisplay,
    /// `currencySign: "accounting"`.
    pub accounting: bool,
    pub unit: Option<String>,
    pub unit_display: Width,
    pub digits: DigitOptions,
    pub notation: Notation,
    /// `compactDisplay: "long"`.
    pub compact_long: bool,
    pub grouping: Grouping,
    pub sign_display: SignDisplay,
    /// The symbols and patterns of the locale.
    pub numbers: NumberData,
    /// The digits of the numbering system, from 0 to 9.
    pub digit_chars: [char; 10],
    pub currency_data: Option<CurrencyData>,
    /// The patterns of the unit by plural category. Each has one `{0}`.
    pub unit_patterns: Vec<(PluralCategory, String)>,
    pub plural: PluralData,
}

/// One item of the text before or after the digits in a number pattern.
#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Currency,
    Percent,
    PerMille,
    Minus,
    Plus,
    Approximately,
    Text(String),
}

/// A parsed number pattern.
struct Pattern {
    prefix: Vec<Tok>,
    suffix: Vec<Tok>,
    /// The prefix and the suffix of the negative subpattern, if the pattern has one.
    negative: Option<(Vec<Tok>, Vec<Tok>)>,
    /// The size of the group next to the decimal point. 0 means no groups.
    primary: usize,
    /// The size of the other groups.
    secondary: usize,
    /// The number of `0` in the integer part.
    zeros: usize,
}

/// Split one subpattern into the text before the digits, the digit part, and the text after the digits.
fn parse_subpattern(text: &str) -> (Vec<Tok>, String, Vec<Tok>) {
    let mut prefix = Vec::new();
    let mut suffix = Vec::new();
    let mut number = String::new();
    let mut chars = text.chars().peekable();
    let push_text = |list: &mut Vec<Tok>, c: char| match list.last_mut() {
        Some(Tok::Text(t)) => t.push(c),
        _ => list.push(Tok::Text(c.to_string())),
    };
    while let Some(c) = chars.next() {
        let in_number = !number.is_empty() && suffix.is_empty();
        if matches!(c, '#' | '0' | ',' | '.' | '@') || (in_number && c == 'E') {
            if suffix.is_empty() {
                number.push(c);
            }
            continue;
        }
        let list = if number.is_empty() { &mut prefix } else { &mut suffix };
        match c {
            '\'' => {
                if chars.peek() == Some(&'\'') {
                    chars.next();
                    push_text(list, '\'');
                } else {
                    for q in chars.by_ref() {
                        if q == '\'' {
                            break;
                        }
                        push_text(list, q);
                    }
                }
            }
            '\u{a4}' => {
                if list.last() != Some(&Tok::Currency) {
                    list.push(Tok::Currency);
                }
            }
            '%' => list.push(Tok::Percent),
            '\u{2030}' => list.push(Tok::PerMille),
            '-' => list.push(Tok::Minus),
            '+' => list.push(Tok::Plus),
            _ => push_text(list, c),
        }
    }
    (prefix, number, suffix)
}

fn parse_pattern(text: &str) -> Pattern {
    let (positive, negative) = match text.split_once(';') {
        Some((p, n)) => (p, Some(n)),
        None => (text, None),
    };
    let (prefix, number, suffix) = parse_subpattern(positive);
    let integer = number.split(['.', 'E']).next().unwrap_or("");
    let groups: Vec<&str> = integer.split(',').collect();
    let (primary, secondary) = match groups.len() {
        0 | 1 => (0, 0),
        2 => (groups[1].len(), groups[1].len()),
        n => (groups[n - 1].len(), groups[n - 2].len()),
    };
    let zeros = integer.bytes().filter(|b| *b == b'0').count();
    let negative = negative.map(|n| {
        let (p, _, s) = parse_subpattern(n);
        (p, s)
    });
    Pattern { prefix, suffix, negative, primary, secondary, zeros }
}

/// True for a character that is a symbol or a space: the currency spacing does not apply next to it.
fn is_symbol_or_space(c: char) -> bool {
    crate::unicode::is_white_space(c) || ('\u{20a0}'..='\u{20cf}').contains(&c) || ('\u{ffe0}'..='\u{ffe6}').contains(&c) || "$\u{a2}\u{a3}\u{a4}\u{a5}+<=>^`|~\u{ac}\u{b1}\u{d7}\u{f7}\u{ff04}\u{60b}\u{9f2}\u{9f3}\u{af1}\u{e3f}\u{17db}\u{fdfc}".contains(c)
}

/// Split text into parts: white space at the two ends is `literal`, the other text has the type `ty`.
fn text_parts(text: &str, ty: &'static str, out: &mut Vec<Part>) {
    let trimmed = text.trim_start_matches(crate::unicode::is_white_space);
    let lead = &text[..text.len() - trimmed.len()];
    let body = trimmed.trim_end_matches(crate::unicode::is_white_space);
    let tail = &trimmed[body.len()..];
    for (t, s) in [("literal", lead), (ty, body), ("literal", tail)] {
        if !s.is_empty() {
            out.push((t, s.to_string()));
        }
    }
}

/// The formatted value in layers. Each layer has the parts before and the parts after the digits.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layers {
    pub outer: (Vec<Part>, Vec<Part>),
    pub middle: (Vec<Part>, Vec<Part>),
    pub inner: (Vec<Part>, Vec<Part>),
    pub core: Vec<Part>,
}

impl Layers {
    pub fn flatten(self) -> Vec<Part> {
        let mut out = self.outer.0;
        out.extend(self.middle.0);
        out.extend(self.inner.0);
        out.extend(self.core);
        out.extend(self.inner.1);
        out.extend(self.middle.1);
        out.extend(self.outer.1);
        out
    }
}

fn code_points(layer: &(Vec<Part>, Vec<Part>)) -> usize {
    layer.0.iter().chain(layer.1.iter()).map(|(_, s)| s.chars().count()).sum()
}

/// Find the entry of a category in a list by plural category. `other` is the fallback.
pub fn by_plural(list: &[(PluralCategory, String)], category: PluralCategory) -> Option<&str> {
    let find = |c: PluralCategory| list.iter().find(|(k, _)| *k == c).map(|(_, v)| v.as_str());
    find(category).or_else(|| find(PluralCategory::Other)).or_else(|| list.first().map(|(_, v)| v.as_str()))
}

/// The join of the text of parts.
pub fn parts_text(parts: &[Part]) -> String {
    parts.iter().map(|(_, s)| s.as_str()).collect()
}

impl Formatter {
    fn digits_text(&self, ascii: &str) -> String {
        ascii.bytes().map(|b| self.digit_chars[(b - b'0') as usize]).collect()
    }

    fn compact_list(&self) -> &[CompactPattern] {
        if self.compact_long && self.style != Style::Currency {
            &self.numbers.compact_long
        } else {
            &self.numbers.compact_short
        }
    }

    /// The compact pattern for a magnitude and a plural category. A magnitude above the last entry uses the last entry.
    fn compact_pattern(&self, magnitude: i32, category: PluralCategory) -> Option<(i32, &str)> {
        let list = self.compact_list();
        let max = list.iter().map(|p| p.magnitude as i32).max()?;
        let m = magnitude.min(max);
        let find = |c: PluralCategory| list.iter().find(|p| p.magnitude as i32 == m && p.plural == c);
        let entry = find(category).or_else(|| find(PluralCategory::Other)).or_else(|| list.iter().find(|p| p.magnitude as i32 == m))?;
        Some((m, entry.pattern.as_str()))
    }

    /// ComputeExponentForMagnitude.
    fn exponent_for(&self, magnitude: i32) -> i32 {
        match self.notation {
            Notation::Standard => 0,
            Notation::Scientific => magnitude,
            Notation::Engineering => magnitude.div_euclid(3) * 3,
            Notation::Compact => match self.compact_pattern(magnitude, PluralCategory::Other) {
                Some((m, pattern)) => {
                    let zeros = parse_pattern(pattern).zeros as i32;
                    if pattern == "0" || zeros == 0 {
                        0
                    } else {
                        m - (zeros - 1)
                    }
                }
                None => 0,
            },
        }
    }

    /// ComputeExponent and FormatNumericToString: the exponent of the notation, and the rounded value divided by ten to this exponent.
    pub fn round_with_exponent(&self, x: &Decimal) -> (i32, Rounded) {
        if x.is_zero() {
            return (0, self.digits.round(x));
        }
        let magnitude = x.magnitude();
        let e = self.exponent_for(magnitude);
        let r = self.digits.round(&x.scale(-e));
        if r.value.is_zero() || r.value.magnitude() == magnitude - e {
            return (e, r);
        }
        let e2 = self.exponent_for(magnitude + 1);
        if e2 == e {
            return (e, r);
        }
        (e2, self.digits.round(&x.scale(-e2)))
    }

    /// The plural operands of a value as this format shows it.
    pub fn plural_operands(&self, x: &Decimal) -> Operands {
        let (e, r) = self.round_with_exponent(x);
        Operands::from_digits(&r.int, &r.frac, if self.notation == Notation::Compact { e } else { 0 })
    }

    /// The plural category of a value as this format shows it. A value that is not finite gives `other`.
    pub fn plural_category(&self, x: &Num, ordinal: bool) -> PluralCategory {
        match x {
            Num::Finite(d) => select(if ordinal { &self.plural.ordinal } else { &self.plural.cardinal }, &self.plural_operands(&self.scaled(d))),
            _ => PluralCategory::Other,
        }
    }

    fn scaled(&self, d: &Decimal) -> Decimal {
        if self.style == Style::Percent {
            d.scale(2)
        } else {
            d.clone()
        }
    }

    fn style_pattern(&self) -> Pattern {
        let n = &self.numbers;
        parse_pattern(match self.style {
            Style::Percent => &n.percent_pattern,
            Style::Currency if self.currency_display != CurrencyDisplay::Name => {
                if self.accounting {
                    &n.accounting_pattern
                } else {
                    &n.currency_pattern
                }
            }
            _ => &n.decimal_pattern,
        })
    }

    fn currency_symbol(&self) -> String {
        let code = self.currency.clone().unwrap_or_default();
        match (&self.currency_data, self.currency_display) {
            (Some(d), CurrencyDisplay::Symbol) => d.symbol.clone(),
            (Some(d), CurrencyDisplay::NarrowSymbol) => d.narrow_symbol.clone(),
            _ => code,
        }
    }

    fn tokens_to_parts(&self, tokens: &[Tok]) -> Vec<Part> {
        let n = &self.numbers;
        let mut out = Vec::new();
        for t in tokens {
            match t {
                Tok::Currency => out.push(("currency", self.currency_symbol())),
                Tok::Percent => out.push(("percentSign", n.percent_sign.clone())),
                Tok::PerMille => out.push(("perMille", n.per_mille.clone())),
                Tok::Minus => out.push(("minusSign", n.minus_sign.clone())),
                Tok::Plus => out.push(("plusSign", n.plus_sign.clone())),
                Tok::Approximately => out.push(("approximatelySign", n.approximately_sign.clone())),
                Tok::Text(s) => out.push(("literal", s.clone())),
            }
        }
        out
    }

    /// Format a value into layers. `approximately` adds the sign for "approximately" (a range with two equal ends).
    pub fn format_layers(&self, x: &Num, approximately: bool) -> Layers {
        let n = &self.numbers;
        let mut layers = Layers::default();
        let pattern = self.style_pattern();
        let mut category = PluralCategory::Other;
        // `zero` is true for a value that shows as zero, and for NaN: `exceptZero` gives them no sign.
        let (negative, zero) = match x {
            Num::NaN => {
                layers.core.push(("nan", n.nan.clone()));
                (false, true)
            }
            Num::Infinity(neg) => {
                layers.core.push(("infinity", n.infinity.clone()));
                (*neg, false)
            }
            Num::Finite(d) => {
                let d = self.scaled(d);
                let (exponent, r) = self.round_with_exponent(&d);
                let compact_exponent = if self.notation == Notation::Compact { exponent } else { 0 };
                category = select(&self.plural.cardinal, &Operands::from_digits(&r.int, &r.frac, compact_exponent));
                self.push_digits(&r, &pattern, &mut layers.core);
                match self.notation {
                    Notation::Scientific | Notation::Engineering => {
                        layers.inner.1.push(("exponentSeparator", n.exponential.clone()));
                        if exponent < 0 {
                            layers.inner.1.push(("exponentMinusSign", n.minus_sign.clone()));
                        }
                        layers.inner.1.push(("exponentInteger", self.digits_text(&exponent.unsigned_abs().to_string())));
                    }
                    Notation::Compact if exponent != 0 && !r.value.is_zero() => {
                        if let Some((_, text)) = self.compact_pattern(r.value.magnitude() + exponent, category) {
                            let (prefix, _, suffix) = parse_subpattern(text);
                            for (tokens, out) in [(prefix, &mut layers.inner.0), (suffix, &mut layers.inner.1)] {
                                for t in tokens {
                                    if let Tok::Text(s) = t {
                                        text_parts(&s, "compact", out);
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
                (d.negative, r.value.is_zero())
            }
        };

        // The sign.
        let sign = match self.sign_display {
            SignDisplay::Auto => negative.then_some(Tok::Minus),
            SignDisplay::Never => None,
            SignDisplay::Always => Some(if negative { Tok::Minus } else { Tok::Plus }),
            SignDisplay::ExceptZero => (!zero).then_some(if negative { Tok::Minus } else { Tok::Plus }),
            SignDisplay::Negative => (negative && !zero).then_some(Tok::Minus),
        };
        let (mut prefix, mut suffix) = (pattern.prefix.clone(), pattern.suffix.clone());
        match (&sign, &pattern.negative) {
            (None, _) => {}
            (Some(Tok::Minus), Some((p, s))) => (prefix, suffix) = (p.clone(), s.clone()),
            (Some(Tok::Plus), Some((p, s))) if p.iter().chain(s.iter()).any(|t| *t == Tok::Minus) => {
                let swap = |list: &[Tok]| list.iter().map(|t| if *t == Tok::Minus { Tok::Plus } else { t.clone() }).collect();
                (prefix, suffix) = (swap(p), swap(s));
            }
            (Some(s), _) => prefix.insert(0, s.clone()),
        }
        if approximately {
            let at = prefix.iter().position(|t| matches!(t, Tok::Minus | Tok::Plus)).unwrap_or(0);
            prefix.insert(at, Tok::Approximately);
        }
        layers.middle = (self.tokens_to_parts(&prefix), self.tokens_to_parts(&suffix));

        // The currency spacing: text between a currency symbol that ends with a letter and a digit next to it.
        let is_digits = |p: Option<&Part>| p.is_some_and(|(t, _)| matches!(*t, "integer" | "fraction"));
        let spacing = ("literal", n.currency_spacing.clone());
        if let Some(("currency", symbol)) = layers.middle.0.last() {
            let next = layers.inner.0.first().or(layers.core.first());
            if is_digits(next) && symbol.chars().last().is_some_and(|c| !is_symbol_or_space(c)) {
                layers.middle.0.push(spacing.clone());
            }
        }
        if let Some(("currency", symbol)) = layers.middle.1.first() {
            let previous = layers.inner.1.last().or(layers.core.last());
            if is_digits(previous) && symbol.chars().next().is_some_and(|c| !is_symbol_or_space(c)) {
                layers.middle.1.insert(0, spacing);
            }
        }

        // The unit or the currency name.
        let outer = match self.style {
            Style::Unit => by_plural(&self.unit_patterns, category).map(|p| (p.to_string(), None)),
            Style::Currency if self.currency_display == CurrencyDisplay::Name => {
                let code = self.currency.clone().unwrap_or_default();
                let name = self.currency_data.as_ref().and_then(|d| by_plural(&d.names, category)).map_or(code, str::to_string);
                Some((by_plural(&n.currency_name_patterns, category).unwrap_or("{0} {1}").to_string(), Some(name)))
            }
            _ => None,
        };
        if let Some((pattern, name)) = outer {
            let (before, after) = pattern.split_once("{0}").unwrap_or(("", &pattern));
            for (text, out) in [(before, &mut layers.outer.0), (after, &mut layers.outer.1)] {
                match (&name, text.split_once("{1}")) {
                    (Some(name), Some((a, b))) => {
                        text_parts(a, "literal", out);
                        out.push(("currency", name.clone()));
                        text_parts(b, "literal", out);
                    }
                    (Some(_), None) => text_parts(text, "literal", out),
                    (None, _) => text_parts(text, "unit", out),
                }
            }
        }
        layers
    }

    /// The integer digits with group separators, the decimal separator, and the fraction digits.
    fn push_digits(&self, r: &Rounded, pattern: &Pattern, out: &mut Vec<Part>) {
        let n = &self.numbers;
        let min = match self.grouping {
            Grouping::Never => usize::MAX,
            Grouping::Min2 => 2,
            Grouping::Auto => n.minimum_grouping_digits.max(1) as usize,
            Grouping::Always => 1,
        };
        let len = r.int.len();
        if pattern.primary > 0 && min != usize::MAX && len >= pattern.primary + min {
            // The ends of the groups, from the right.
            let mut cuts = vec![len - pattern.primary];
            let secondary = pattern.secondary.max(1);
            while cuts[cuts.len() - 1] > secondary {
                cuts.push(cuts[cuts.len() - 1] - secondary);
            }
            let mut start = 0;
            for cut in cuts.iter().rev() {
                out.push(("integer", self.digits_text(&r.int[start..*cut])));
                out.push(("group", n.group.clone()));
                start = *cut;
            }
            out.push(("integer", self.digits_text(&r.int[start..])));
        } else {
            out.push(("integer", self.digits_text(&r.int)));
        }
        if !r.frac.is_empty() {
            out.push(("decimal", n.decimal.clone()));
            out.push(("fraction", self.digits_text(&r.frac)));
        }
    }

    pub fn format_to_parts(&self, x: &Num) -> Vec<Part> {
        self.format_layers(x, false).flatten()
    }

    pub fn format(&self, x: &Num) -> String {
        parts_text(&self.format_to_parts(x))
    }

    /// PartitionNumberRangePattern: the parts and the source of each part (`startRange`, `endRange`, or `shared`).
    /// The text that the two ends share appears one time, as in ICU.
    pub fn format_range_to_parts(&self, x: &Num, y: &Num) -> Vec<(Part, &'static str)> {
        let a = self.format_layers(x, false);
        let b = self.format_layers(y, false);
        if parts_text(&a.clone().flatten()) == parts_text(&b.clone().flatten()) {
            return self.format_layers(x, true).flatten().into_iter().map(|p| (p, "shared")).collect();
        }
        let collapse_outer = a.outer == b.outer;
        let collapse_middle = collapse_outer && a.middle == b.middle && code_points(&a.middle) > 1;
        let pattern = &self.numbers.range_pattern;
        let mut separator = match (pattern.find("{0}"), pattern.find("{1}")) {
            (Some(i), Some(j)) if i + 3 <= j => pattern[i + 3..j].to_string(),
            _ => "\u{2013}".to_string(),
        };
        let repeated = code_points(&a.inner) > 0 || (!collapse_middle && code_points(&a.middle) > 0) || (!collapse_outer && code_points(&a.outer) > 0);
        if repeated {
            if !separator.starts_with(crate::unicode::is_white_space) {
                separator.insert(0, ' ');
            }
            if !separator.ends_with(crate::unicode::is_white_space) {
                separator.push(' ');
            }
        }
        let mut out: Vec<(Part, &'static str)> = Vec::new();
        let mut add = |parts: &[Part], source: &'static str| out.extend(parts.iter().cloned().map(|p| (p, source)));
        let side = |l: &Layers| {
            let mut parts = Vec::new();
            if !collapse_outer {
                parts.extend(l.outer.0.iter().cloned());
            }
            if !collapse_middle {
                parts.extend(l.middle.0.iter().cloned());
            }
            parts.extend(l.inner.0.iter().chain(l.core.iter()).chain(l.inner.1.iter()).cloned());
            if !collapse_middle {
                parts.extend(l.middle.1.iter().cloned());
            }
            if !collapse_outer {
                parts.extend(l.outer.1.iter().cloned());
            }
            parts
        };
        if collapse_outer {
            add(&a.outer.0, "shared");
        }
        if collapse_middle {
            add(&a.middle.0, "shared");
        }
        add(&side(&a), "startRange");
        add(&[("literal", separator)], "shared");
        add(&side(&b), "endRange");
        if collapse_middle {
            add(&b.middle.1, "shared");
        }
        if collapse_outer {
            add(&b.outer.1, "shared");
        }
        out
    }
}
