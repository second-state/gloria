//! The format of a range (PartitionDateTimeRangePattern) with the interval patterns of the locale.
//!
//! The largest field that is different between the two values selects the pattern (UTS 35, part 4, section 2.6.3).
//! An interval pattern has its fields two times, for example `MMM d – d, y`. The fields that the pattern has two
//! times are the start and the end of the range. The other parts are shared.

use super::fields::{exact_fields, width, Fields};
use super::pattern::{self, field_type, Skeleton, Token, DAY, DAY_PERIOD, ERA, FRACTION, HOUR, MINUTE, MONTH, SECOND, WEEKDAY, YEAR, ZONE};
use super::DateTimeFormat;
use crate::interp::Vm;

type Part = (&'static str, String, &'static str);

/// The fields of a skeleton as letters with their lengths, with one letter for each kind of field.
fn letters(s: &Skeleton) -> Vec<(char, u8)> {
    let mut out = Vec::new();
    for field in 0..16 {
        if !s.has(field) {
            continue;
        }
        let letter = match (field, s.chars[field]) {
            (YEAR, 'U') => 'U',
            (YEAR, _) => 'y',
            (MONTH, _) => 'M',
            (WEEKDAY, _) => 'E',
            (DAY_PERIOD, 'B') => 'B',
            (DAY_PERIOD, _) => continue,
            (HOUR, 'h' | 'K') => 'h',
            (HOUR, _) => 'H',
            (ZONE, _) => 'v',
            (_, c) => c,
        };
        out.push((letter, s.lens[field]));
    }
    out
}

fn is_text(letter: char, len: u8) -> bool {
    field_type(letter, len).is_some_and(|(_, ty)| ty < 0)
}

impl DateTimeFormat {
    /// The interval pattern of the locale for the fields of a skeleton and the largest different field.
    /// CLDR has no interval pattern with seconds. Thus a skeleton with seconds uses the pattern without them, and
    /// the seconds go after each minute field, with the text that is before the minute field.
    fn interval_pattern(&self, s: &Skeleton, different: usize) -> Option<Vec<Token>> {
        if let Some(tokens) = self.interval_lookup(s, different) {
            return Some(tokens);
        }
        if !s.has(SECOND) || !s.has(MINUTE) {
            return None;
        }
        let mut short = s.clone();
        short.clear(SECOND);
        short.clear(FRACTION);
        let tokens = self.interval_lookup(&short, different)?;
        let mut out = Vec::new();
        for (i, t) in tokens.iter().enumerate() {
            out.push(t.clone());
            if matches!(t, Token::Field('m', _)) {
                let separator = match i.checked_sub(1).map(|p| &tokens[p]) {
                    Some(Token::Literal(text)) => text.clone(),
                    _ => ":".to_string(),
                };
                out.push(Token::Literal(separator));
                out.push(Token::Field('s', s.lens[SECOND]));
                if s.has(FRACTION) {
                    out.push(Token::Literal(self.generator.decimal.clone()));
                    out.push(Token::Field('S', s.lens[FRACTION]));
                }
            }
        }
        Some(out)
    }

    fn interval_lookup(&self, s: &Skeleton, different: usize) -> Option<Vec<Token>> {
        let wanted = letters(s);
        let letter = match different {
            ERA => 'G',
            YEAR => 'y',
            MONTH => 'M',
            DAY => 'd',
            DAY_PERIOD if s.chars[DAY_PERIOD] == 'B' => 'B',
            DAY_PERIOD => 'a',
            HOUR if matches!(s.chars[HOUR], 'h' | 'K') => 'h',
            HOUR => 'H',
            MINUTE => 'm',
            _ => return None,
        };
        let mut best: Option<(u32, &str)> = None;
        for (key, field, text) in &self.data.interval_formats {
            if *field != letter {
                continue;
            }
            let have = letters(&Skeleton::of(&pattern::parse(key)));
            if have.len() != wanted.len() || have.iter().zip(&wanted).any(|(a, b)| a.0 != b.0) {
                continue;
            }
            let distance: u32 = have.iter().zip(&wanted).map(|(a, b)| a.1.abs_diff(b.1) as u32 + if is_text(a.0, a.1) != is_text(b.0, b.1) { 0x100 } else { 0 }).sum();
            if best.is_none_or(|(d, _)| distance < d) {
                best = Some((distance, text));
            }
        }
        let mut tokens = pattern::parse(best?.1);
        // Give the fields the lengths of the request.
        for t in tokens.iter_mut() {
            let Token::Field(l, len) = t else { continue };
            let Some((field, ty)) = field_type(*l, *len) else { continue };
            if !s.has(field) || field == MINUTE || field == SECOND {
                continue;
            }
            if matches!(field, ERA | ZONE) || (field == DAY_PERIOD && s.chars[field] == 'B') {
                *l = s.chars[field];
                *len = s.lens[field];
            } else if (ty > 0) == (s.types[field] > 0) && field != DAY_PERIOD {
                *len = s.lens[field];
            }
        }
        Some(self.fix_hours(tokens))
    }

    fn sourced(&self, vm: &Vm, tokens: &[Token], x: &Fields, source: &'static str, out: &mut Vec<Part>) {
        out.extend(self.parts(vm, tokens, x).into_iter().map(|(ty, text)| (ty, text, source)));
    }

    /// The parts of a range. `tokens` is the pattern of the format for one value.
    pub(super) fn range(&self, vm: &Vm, tokens: &[Token], a: &Fields, b: &Fields) -> Vec<Part> {
        let mut out = Vec::new();
        let s = Skeleton::of(tokens);
        let exact = exact_fields(tokens);
        let order = [ERA, YEAR, MONTH, DAY, DAY_PERIOD, HOUR, MINUTE, SECOND, FRACTION];
        let smallest = order.iter().rposition(|f| s.has(*f) || (*f == DAY && s.has(WEEKDAY)));
        let differ = |field: usize| match field {
            ERA => a.era != b.era,
            YEAR => a.year != b.year,
            MONTH => (a.month_number, a.leap_month) != (b.month_number, b.leap_month),
            DAY => a.day != b.day,
            DAY_PERIOD if !s.has(DAY_PERIOD) => false,
            DAY_PERIOD if s.chars[DAY_PERIOD] == 'B' => {
                let w = width(s.lens[DAY_PERIOD]);
                self.day_period(a, w, exact) != self.day_period(b, w, exact)
            }
            DAY_PERIOD => (a.hour < 12) != (b.hour < 12),
            HOUR => a.hour != b.hour,
            MINUTE => a.minute != b.minute,
            SECOND => a.second != b.second,
            _ => {
                let unit = 10i64.pow(3 - s.lens[FRACTION].clamp(1, 3) as u32);
                a.ms / unit != b.ms / unit
            }
        };
        let different = smallest.and_then(|last| order[..=last].iter().copied().find(|f| differ(*f)));
        let Some(different) = different else {
            // The two values are equal in all fields that the format shows.
            self.sourced(vm, tokens, a, "shared", &mut out);
            return out;
        };

        // The pattern of the locale. A format with a date and a time has an interval pattern only for the time.
        let mut date = s.clone();
        let mut time = s.clone();
        for field in 0..16 {
            if field < DAY_PERIOD {
                time.clear(field);
            } else {
                date.clear(field);
            }
        }
        let has_date = (0..DAY_PERIOD).any(|f| s.has(f));
        let has_time = (DAY_PERIOD..16).any(|f| s.has(f));
        let interval = match (different < DAY_PERIOD, has_date, has_time) {
            (true, true, false) => self.interval_pattern(&date, different),
            (false, false, true) => self.interval_pattern(&time, different),
            (false, true, true) => self.interval_pattern(&time, different).map(|t| self.generator.glue(&s, &self.generator.best_pattern(&date), &t)),
            _ => None,
        };
        let repeat = interval.as_ref().and_then(|t| {
            let mut seen = Vec::new();
            t.iter().position(|token| {
                let Token::Field(l, len) = token else { return false };
                let field = field_type(*l, *len).map(|f| f.0);
                let again = seen.contains(&field);
                seen.push(field);
                again
            })
        });
        let (Some(interval), Some(repeat)) = (interval, repeat) else {
            // The pattern of the locale for a range without an interval pattern: the two values with all fields.
            let fallback = if self.data.interval_fallback.is_empty() { "{0} \u{2013} {1}" } else { &self.data.interval_fallback };
            let mut rest = fallback;
            while !rest.is_empty() {
                let next = rest.find("{0}").into_iter().chain(rest.find("{1}")).min();
                match next {
                    Some(0) => {
                        let (x, source) = if rest.starts_with("{0}") { (a, "startRange") } else { (b, "endRange") };
                        self.sourced(vm, tokens, x, source, &mut out);
                        rest = &rest[3..];
                    }
                    Some(i) => {
                        out.push(("literal", rest[..i].to_string(), "shared"));
                        rest = &rest[i..];
                    }
                    None => {
                        out.push(("literal", rest.to_string(), "shared"));
                        rest = "";
                    }
                }
            }
            return out;
        };

        // The fields that the pattern has two times.
        let field_of = |t: &Token| match t {
            Token::Field(l, len) => field_type(*l, *len).map(|f| f.0),
            Token::Literal(_) => None,
        };
        let twice = |t: &Token| field_of(t).is_some_and(|f| interval[..repeat].iter().any(|x| field_of(x) == Some(f)) && interval[repeat..].iter().any(|x| field_of(x) == Some(f)));
        let mut halves = [(0, repeat, a, "startRange"), (repeat, interval.len(), b, "endRange")];
        // The text before the second half is the separator.
        if repeat > 0 && matches!(interval[repeat - 1], Token::Literal(_)) {
            halves[0].1 = repeat - 1;
        }
        for (i, (from, to, x, source)) in halves.into_iter().enumerate() {
            let half = &interval[from..to];
            let first = half.iter().position(twice).unwrap_or(0);
            let last = half.iter().rposition(twice).map_or(half.len(), |p| p + 1);
            self.sourced(vm, &half[..first], x, "shared", &mut out);
            self.sourced(vm, &half[first..last], x, source, &mut out);
            self.sourced(vm, &half[last..], x, "shared", &mut out);
            if i == 0 && to < repeat {
                self.sourced(vm, &interval[to..repeat], x, "shared", &mut out);
            }
        }
        out
    }
}
