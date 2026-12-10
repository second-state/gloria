//! Date patterns and skeletons, and the selection of the best pattern for a skeleton.
//!
//! The selection is the algorithm of UTS 35, part 4, section 2.6.2 (Matching Skeletons), in the form that the
//! ICU library has (`DateTimePatternGenerator`): the distance between two skeletons is the sum of the differences
//! of their fields, a pattern is adjusted to the field lengths of the request, and a field that no pattern has
//! is appended with the append patterns of the locale.

use super::super::data::DateTimeData;

/// One item of a pattern: text, or a field (the pattern letter and the number of letters).
#[derive(Clone, Debug, PartialEq)]
pub enum Token {
    Literal(String),
    Field(char, u8),
}

/// Split a pattern into its items. Text in apostrophes is literal. Two apostrophes are one apostrophe.
pub fn parse(pattern: &str) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    let literal = |out: &mut Vec<Token>, c: char| match out.last_mut() {
        Some(Token::Literal(s)) => s.push(c),
        _ => out.push(Token::Literal(c.to_string())),
    };
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    let mut quoted = false;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            if chars.get(i + 1) == Some(&'\'') {
                literal(&mut out, '\'');
                i += 2;
                continue;
            }
            quoted = !quoted;
            i += 1;
        } else if quoted || !c.is_ascii_alphabetic() {
            literal(&mut out, c);
            i += 1;
        } else {
            let mut n = 1;
            while chars.get(i + n) == Some(&c) {
                n += 1;
            }
            out.push(Token::Field(c, n.min(255) as u8));
            i += n;
        }
    }
    out
}

// The fields of a skeleton, in the canonical order.
pub const ERA: usize = 0;
pub const YEAR: usize = 1;
pub const MONTH: usize = 3;
pub const WEEKDAY: usize = 6;
pub const DAY: usize = 9;
pub const DAY_PERIOD: usize = 10;
pub const HOUR: usize = 11;
pub const MINUTE: usize = 12;
pub const SECOND: usize = 13;
pub const FRACTION: usize = 14;
pub const ZONE: usize = 15;
const FIELDS: usize = 16;
/// The fields of a date. The other fields are the fields of a time.
const DATE_MASK: u16 = (1 << DAY_PERIOD) - 1;

// The types of a field. A numeric type is positive, and the number of letters is added to it. A text type is negative.
const DELTA: i16 = 0x10;
const NUMERIC: i16 = 0x100;
const NARROW: i16 = -0x101;
const SHORTER: i16 = -0x102;
const SHORT: i16 = -0x103;
const LONG: i16 = -0x104;

fn text_type(len: u8, numeric_to: u8) -> Option<i16> {
    Some(match len {
        l if l <= numeric_to => return None,
        1..=3 => SHORT,
        4 => LONG,
        5 => NARROW,
        _ => SHORTER,
    })
}

/// The field of a pattern letter, and the type of the field for a number of letters.
pub fn field_type(c: char, len: u8) -> Option<(usize, i16)> {
    let numeric = |delta: i16| NUMERIC + delta * DELTA + len as i16;
    // A letter whose first lengths are numbers and whose other lengths are text.
    let mixed = |delta: i16| text_type(len, 2).map_or(numeric(delta), |t| t - delta * DELTA);
    Some(match c {
        'G' => (ERA, text_type(len, 0)?),
        'y' => (YEAR, numeric(0)),
        'Y' => (YEAR, numeric(1)),
        'u' => (YEAR, numeric(2)),
        'r' => (YEAR, numeric(3)),
        'U' => (YEAR, text_type(len, 0)?),
        'Q' => (2, mixed(0)),
        'q' => (2, mixed(1)),
        'M' => (MONTH, mixed(0)),
        'L' => (MONTH, mixed(1)),
        'w' => (4, numeric(0)),
        'W' => (5, numeric(0)),
        'E' => (WEEKDAY, text_type(len, 0)?),
        'c' => (WEEKDAY, mixed(2)),
        'e' => (WEEKDAY, mixed(1)),
        'D' => (7, numeric(0)),
        'F' => (8, numeric(0)),
        'd' => (DAY, numeric(0)),
        'a' => (DAY_PERIOD, text_type(len, 0)?),
        'b' => (DAY_PERIOD, text_type(len, 0)? - DELTA),
        'B' => (DAY_PERIOD, text_type(len, 0)? - 3 * DELTA),
        'h' => (HOUR, numeric(0)),
        'K' => (HOUR, numeric(1)),
        'H' => (HOUR, numeric(10)),
        'k' => (HOUR, numeric(11)),
        'm' => (MINUTE, numeric(0)),
        's' => (SECOND, numeric(0)),
        'S' => (FRACTION, numeric(0)),
        'z' => (ZONE, text_type(len, 0)?),
        'O' | 'Z' | 'X' | 'x' | 'V' => (ZONE, text_type(len, 0)? - DELTA),
        'v' => (ZONE, text_type(len, 0)? - 2 * DELTA),
        _ => return None,
    })
}

/// The fields of a pattern: the type, the letter, and the number of letters of each field.
#[derive(Clone, Debug, PartialEq)]
pub struct Skeleton {
    pub types: [i16; FIELDS],
    pub chars: [char; FIELDS],
    pub lens: [u8; FIELDS],
}

impl Default for Skeleton {
    fn default() -> Skeleton {
        Skeleton { types: [0; FIELDS], chars: ['\0'; FIELDS], lens: [0; FIELDS] }
    }
}

impl Skeleton {
    pub fn set(&mut self, c: char, len: u8) {
        if let Some((field, ty)) = field_type(c, len) {
            self.types[field] = ty;
            self.chars[field] = c;
            self.lens[field] = len;
        }
    }

    pub fn clear(&mut self, field: usize) {
        self.types[field] = 0;
        self.chars[field] = '\0';
        self.lens[field] = 0;
    }

    pub fn has(&self, field: usize) -> bool {
        self.types[field] != 0
    }

    /// The skeleton of a pattern or of a skeleton text.
    pub fn of(tokens: &[Token]) -> Skeleton {
        let mut s = Skeleton::default();
        for t in tokens {
            if let Token::Field(c, len) = t {
                s.set(*c, *len);
            }
        }
        s.fix_day_period();
        s
    }

    /// A 12-hour field needs a day period. A 24-hour field has none.
    pub fn fix_day_period(&mut self) {
        match self.chars[HOUR] {
            'h' | 'K' if !self.has(DAY_PERIOD) => self.set('a', 1),
            'H' | 'k' => self.clear(DAY_PERIOD),
            _ => {}
        }
    }

    fn mask(&self) -> u16 {
        (0..FIELDS).filter(|i| self.has(*i)).fold(0, |m, i| m | 1 << i)
    }

    /// The skeleton without the lengths of the number fields: two patterns with the same base are two forms of one pattern.
    fn base(&self) -> [i16; FIELDS] {
        let mut out = self.types;
        for (i, t) in out.iter_mut().enumerate() {
            if *t > 0 {
                *t -= self.lens[i] as i16;
            }
        }
        out
    }
}

struct Candidate {
    skeleton: Skeleton,
    pattern: Vec<Token>,
    /// True when the locale gave the skeleton. False when the skeleton comes from the pattern.
    specified: bool,
}

/// The patterns of one locale and one calendar, ready for a search.
pub struct Generator {
    candidates: Vec<Candidate>,
    append: Vec<(String, String)>,
    glue: [String; 4],
    /// The decimal separator, for the fraction of a second.
    pub(super) decimal: String,
}

const EXTRA_FIELD: u32 = 0x10000;
const MISSING_FIELD: u32 = 0x1000;

impl Generator {
    pub fn new(data: &DateTimeData, decimal: &str) -> Generator {
        let mut candidates: Vec<Candidate> = Vec::new();
        for (skeleton, pattern) in &data.available_formats {
            candidates.push(Candidate { skeleton: Skeleton::of(&parse(skeleton)), pattern: parse(pattern), specified: true });
        }
        // The patterns of the styles, and one pattern for each field. A pattern of the locale has priority.
        let singles = ["G", "y", "Q", "M", "w", "W", "E", "D", "F", "d", "a", "H", "m", "s", "S", "v"];
        for pattern in data.date_formats.iter().chain(&data.time_formats).map(String::as_str).chain(singles) {
            let pattern = parse(pattern);
            let skeleton = Skeleton::of(&pattern);
            if skeleton.mask() != 0 && !candidates.iter().any(|c| c.skeleton.base() == skeleton.base()) {
                candidates.push(Candidate { skeleton, pattern, specified: false });
            }
        }
        Generator { candidates, append: data.append_items.clone(), glue: data.date_time_formats.clone(), decimal: decimal.to_string() }
    }

    /// The candidate with the smallest distance to the fields of `mask` in the request, and the fields that it does not have.
    fn best_raw(&self, request: &Skeleton, mask: u16) -> Option<(&Candidate, u16, u16)> {
        let mut best: Option<(&Candidate, u16, u16)> = None;
        let mut best_distance = u32::MAX;
        for c in &self.candidates {
            let (mut distance, mut missing, mut extra) = (0u32, 0u16, 0u16);
            for i in 0..FIELDS {
                let mine = if mask & (1 << i) == 0 { 0 } else { request.types[i] };
                let other = c.skeleton.types[i];
                if mine == other {
                    continue;
                }
                if mine == 0 {
                    distance += EXTRA_FIELD;
                    extra |= 1 << i;
                } else if other == 0 {
                    distance += MISSING_FIELD;
                    missing |= 1 << i;
                } else {
                    distance += (mine - other).unsigned_abs() as u32;
                }
            }
            if distance < best_distance || (distance == best_distance && best.is_some_and(|b| b.1 > missing)) {
                best_distance = distance;
                best = Some((c, missing, extra));
            }
        }
        best
    }

    /// Change the fields of a pattern to the letters and the lengths of the request.
    fn adjust(&self, c: &Candidate, request: &Skeleton) -> Vec<Token> {
        let mut out = Vec::new();
        for token in &c.pattern {
            let Token::Field(ch, len) = token else {
                out.push(token.clone());
                continue;
            };
            let Some((field, ty)) = field_type(*ch, *len) else {
                out.push(token.clone());
                continue;
            };
            if !request.has(field) {
                out.push(token.clone());
                continue;
            }
            let request_char = request.chars[field];
            let request_len = request.lens[field];
            let mut new_len = request_len;
            if field == MINUTE || field == SECOND {
                new_len = *len;
            } else if c.specified {
                let skeleton_len = c.skeleton.lens[field];
                if skeleton_len == request_len || ((ty > 0) != (c.skeleton.types[field] > 0)) {
                    new_len = *len;
                }
            }
            let keep_letter = matches!(field, HOUR | MONTH | WEEKDAY | DAY_PERIOD) || (field == YEAR && request_char != 'Y');
            // A day period of the request that is not the one of the pattern (`B` for `a`) replaces it.
            let letter = if keep_letter && !(field == DAY_PERIOD && request_char != 'a') { *ch } else { request_char };
            out.push(Token::Field(letter, new_len));
        }
        out
    }

    /// The pattern for the fields of `mask`. A field that no pattern has together with the others is appended.
    fn best_appending(&self, request: &Skeleton, mask: u16) -> Vec<Token> {
        if mask == 0 {
            return Vec::new();
        }
        let Some((c, mut missing, _)) = self.best_raw(request, mask) else { return Vec::new() };
        let mut result = self.adjust(c, request);
        let mut last = 0;
        let seconds = 1u16 << SECOND | 1 << FRACTION;
        while missing != 0 && missing != last {
            if missing & seconds == 1 << FRACTION && mask & seconds == seconds {
                // The fraction goes after the seconds, with the decimal separator of the locale.
                if let Some(i) = result.iter().position(|t| matches!(t, Token::Field('s', _))) {
                    result.insert(i + 1, Token::Literal(self.decimal.clone()));
                    result.insert(i + 2, Token::Field('S', request.lens[FRACTION]));
                }
                missing &= !(1 << FRACTION);
                continue;
            }
            let start = missing;
            let Some((c, now_missing, _)) = self.best_raw(request, missing) else { break };
            let part = self.adjust(c, request);
            let found = start & !now_missing;
            let top = (0..FIELDS).rev().find(|i| found & (1 << i) != 0).unwrap_or(0);
            let name = ["Era", "Year", "Quarter", "Month", "Week", "", "Day-Of-Week", "", "", "Day", "", "Hour", "Minute", "Second", "", "Timezone"][top];
            let format = self.append.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str()).filter(|v| !v.contains("{2}")).unwrap_or("{0} {1}");
            result = join(format, &result, &part);
            last = start;
            missing = now_missing;
        }
        result
    }

    /// The best pattern for a skeleton.
    pub fn best_pattern(&self, request: &Skeleton) -> Vec<Token> {
        let mask = request.mask();
        if let Some((c, 0, 0)) = self.best_raw(request, mask) {
            return self.adjust(c, request);
        }
        let date = self.best_appending(request, mask & DATE_MASK);
        let time = self.best_appending(request, mask & !DATE_MASK);
        if date.is_empty() {
            return time;
        }
        if time.is_empty() {
            return date;
        }
        self.glue(request, &date, &time)
    }

    /// Join the pattern of a date and the pattern of a time. The month of the request selects the pattern that joins them.
    pub fn glue(&self, request: &Skeleton, date: &[Token], time: &[Token]) -> Vec<Token> {
        let style = match (request.chars[MONTH], request.lens[MONTH]) {
            ('M' | 'L', 4) if request.has(WEEKDAY) => 0,
            ('M' | 'L', 4) => 1,
            ('M' | 'L', 3) => 2,
            _ => 3,
        };
        let glue = if self.glue[style].is_empty() { "{1}, {0}" } else { &self.glue[style] };
        join(glue, time, date)
    }
}

/// Put two patterns into a pattern with `{0}` and `{1}`.
pub fn join(format: &str, zero: &[Token], one: &[Token]) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    let push = |out: &mut Vec<Token>, t: Token| match (out.last_mut(), t) {
        (Some(Token::Literal(a)), Token::Literal(b)) => a.push_str(&b),
        (_, t) => out.push(t),
    };
    for token in parse_message(format) {
        match token {
            Token::Literal(text) => {
                let mut rest = text.as_str();
                while let Some(i) = rest.find(['{']) {
                    let (before, after) = rest.split_at(i);
                    let arg = if after.starts_with("{0}") {
                        Some(zero)
                    } else if after.starts_with("{1}") {
                        Some(one)
                    } else {
                        None
                    };
                    match arg {
                        Some(tokens) => {
                            if !before.is_empty() {
                                push(&mut out, Token::Literal(before.to_string()));
                            }
                            for t in tokens {
                                push(&mut out, t.clone());
                            }
                            rest = &after[3..];
                        }
                        None => {
                            push(&mut out, Token::Literal(format!("{before}{{")));
                            rest = &after[1..];
                        }
                    }
                }
                if !rest.is_empty() {
                    push(&mut out, Token::Literal(rest.to_string()));
                }
            }
            other => push(&mut out, other),
        }
    }
    out
}

/// The items of a pattern that joins other patterns: all of it is text, and apostrophes quote text.
fn parse_message(format: &str) -> Vec<Token> {
    let mut text = String::new();
    let chars: Vec<char> = format.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\'' {
            if chars.get(i + 1) == Some(&'\'') {
                text.push('\'');
                i += 1;
            }
        } else {
            text.push(chars[i]);
        }
        i += 1;
    }
    vec![Token::Literal(text)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(tokens: &[Token]) -> String {
        tokens.iter().map(|t| match t {
            Token::Literal(s) => s.clone(),
            Token::Field(c, n) => std::iter::repeat_n(*c, *n as usize).collect(),
        }).collect()
    }

    fn generator() -> Generator {
        let mut data = DateTimeData::default();
        let formats = [("yMd", "M/d/y"), ("yMMMd", "MMM d, y"), ("hm", "h:mm a"), ("Hm", "HH:mm"), ("hms", "h:mm:ss a"), ("Bh", "h B"), ("yMMMEd", "E, MMM d, y"), ("Gy", "y G")];
        data.available_formats = formats.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        data.date_formats = ["EEEE, MMMM d, y", "MMMM d, y", "MMM d, y", "M/d/yy"].map(String::from);
        data.date_time_formats = ["{1} 'at' {0}", "{1} 'at' {0}", "{1}, {0}", "{1}, {0}"].map(String::from);
        Generator::new(&data, ".")
    }

    fn best(skeleton: &str) -> String {
        text(&generator().best_pattern(&Skeleton::of(&parse(skeleton))))
    }

    #[test]
    fn patterns() {
        assert_eq!(parse("h 'o''clock' a"), vec![Token::Field('h', 1), Token::Literal(" o'clock ".into()), Token::Field('a', 1)]);
        assert_eq!(best("yMd"), "M/d/y");
        assert_eq!(best("yyMMdd"), "MM/dd/yy");
        assert_eq!(best("yMMMMd"), "MMMM d, y");
        assert_eq!(best("yMMMMEEEEd"), "EEEE, MMMM d, y");
        assert_eq!(best("hhmm"), "hh:mm a");
        assert_eq!(best("Hm"), "HH:mm");
        assert_eq!(best("hmsSSS"), "h:mm:ss.SSS a");
        assert_eq!(best("BBBBh"), "h BBBB");
        assert_eq!(best("yMdhm"), "M/d/y, h:mm a");
        assert_eq!(best("yMMMMdhm"), "MMMM d, y at h:mm a");
        assert_eq!(best("hmz"), "h:mm a z");
        assert_eq!(best("GGGGGyMd"), "M/d/y GGGGG");
    }
}
