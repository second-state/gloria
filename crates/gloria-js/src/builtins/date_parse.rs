//! The parser of `Date.parse`.
//!
//! ECMA-262 defines one format, the Date Time String Format. The result for each other text is free, but pages use many
//! other texts: `2026/01/02`, `2026-1-2 3:04`, `Jan 2, 2026`. This parser does what V8 does with them, because
//! pages are written for it: it reads the standard format as far as it goes, and the loose parser reads the rest.
//! The rules of the loose parser:
//!
//! - A word before the first number, and text in parentheses, have no meaning. Only the first three letters of the
//!   name of a month count.
//! - A number before `:` belongs to the time. Each other number belongs to the date.
//! - Without the name of a month, three numbers are the month, the day, and the year, or the year, the month, and the day if
//!   the first one cannot be a day.
//! - The years 0 to 49 are 2000 to 2049, and the years 50 to 99 are 1950 to 1999.
//! - A text without an offset is a local time.

use crate::unicode::is_white_space;

/// The parts of a date. The month starts at 0. `offset` is in minutes; a local time has none.
#[derive(Debug, PartialEq)]
pub(super) struct Parts {
    pub date: [i32; 3],
    /// The hour, the minute, the second, and the millisecond.
    pub time: [i32; 4],
    pub offset: Option<i32>,
}

#[derive(Clone, Copy, PartialEq)]
enum Token {
    /// The value and the number of digits.
    Number(i32, usize),
    /// One of `: - + . )`.
    Symbol(char),
    Month(i32),
    /// The hours that `AM` or `PM` adds.
    HalfDay(i32),
    /// The offset in hours.
    Zone(i32),
    /// The letter `T`.
    TimeMark,
    Word,
    Space,
    Other,
    End,
}

const ZULU: Token = Token::Zone(0);

/// The first three letters of a word and its token. Only the name of a month can be longer.
const WORDS: [(&str, Token); 27] = [
    ("jan", Token::Month(0)),
    ("feb", Token::Month(1)),
    ("mar", Token::Month(2)),
    ("apr", Token::Month(3)),
    ("may", Token::Month(4)),
    ("jun", Token::Month(5)),
    ("jul", Token::Month(6)),
    ("aug", Token::Month(7)),
    ("sep", Token::Month(8)),
    ("oct", Token::Month(9)),
    ("nov", Token::Month(10)),
    ("dec", Token::Month(11)),
    ("am", Token::HalfDay(0)),
    ("pm", Token::HalfDay(12)),
    ("ut", ZULU),
    ("utc", ZULU),
    ("z", ZULU),
    ("gmt", ZULU),
    ("cdt", Token::Zone(-5)),
    ("cst", Token::Zone(-6)),
    ("edt", Token::Zone(-4)),
    ("est", Token::Zone(-5)),
    ("mdt", Token::Zone(-6)),
    ("mst", Token::Zone(-7)),
    ("pdt", Token::Zone(-7)),
    ("pst", Token::Zone(-8)),
    ("t", Token::TimeMark),
];

struct Scanner<'a> {
    text: &'a [u16],
    at: usize,
    token: Token,
    /// The token is the letter `Z`.
    zulu: bool,
}

impl Scanner<'_> {
    fn char(&self) -> Option<char> {
        self.text.get(self.at).map(|c| char::from_u32(*c as u32).unwrap_or('\u{fffd}'))
    }

    fn skip(&mut self, test: impl Fn(char) -> bool) -> usize {
        let start = self.at;
        while self.char().is_some_and(&test) {
            self.at += 1;
        }
        self.at - start
    }

    fn scan(&mut self) -> Token {
        let start = self.at;
        self.zulu = false;
        let Some(c) = self.char() else { return Token::End };
        if c.is_ascii_digit() {
            self.skip(|c| c == '0');
            let mut value = 0;
            let from = self.at;
            while let Some(digit) = self.char().and_then(|c| c.to_digit(10)) {
                // More digits than the largest date has do not change the value.
                if self.at - from < 9 {
                    value = value * 10 + digit as i32;
                }
                self.at += 1;
            }
            return Token::Number(value, self.at - start);
        }
        if is_white_space(c) {
            self.skip(is_white_space);
            return Token::Space;
        }
        if c >= 'A' {
            let len = self.skip(|c| c >= 'A' && !is_white_space(c));
            let first: String = self.text[start..start + len.min(3)].iter().map(|c| char::from_u32(*c as u32).unwrap_or('\u{fffd}').to_ascii_lowercase()).collect();
            self.zulu = first == "z";
            let found = WORDS.iter().find(|(name, token)| *name == first && (len <= 3 || matches!(token, Token::Month(_))));
            return found.map_or(Token::Word, |w| w.1);
        }
        self.at += 1;
        match c {
            ':' | '-' | '+' | '.' | ')' => Token::Symbol(c),
            '(' => {
                let mut open = 1;
                while let Some(c) = self.char().filter(|_| open > 0) {
                    self.at += 1;
                    open += (c == '(') as i32 - (c == ')') as i32;
                }
                Token::Other
            }
            _ => Token::Other,
        }
    }

    /// Takes the token.
    fn next(&mut self) -> Token {
        let token = self.token;
        self.token = self.scan();
        token
    }

    /// Takes the token if it is the symbol.
    fn eat(&mut self, symbol: char) -> bool {
        let found = self.token == Token::Symbol(symbol);
        if found {
            self.next();
        }
        found
    }

    /// Takes a number with exactly `len` digits from `low` to `high`.
    fn fixed(&mut self, len: usize, low: i32, high: i32) -> Option<i32> {
        let Token::Number(n, digits) = self.token else { return None };
        let ok = digits == len && (low..=high).contains(&n);
        ok.then(|| {
            self.next();
            n
        })
    }

    fn sign(&self) -> Option<i32> {
        match self.token {
            Token::Symbol('+') => Some(1),
            Token::Symbol('-') => Some(-1),
            _ => None,
        }
    }
}

/// The milliseconds of the digits after the point of the seconds.
fn fraction(n: i32, digits: usize) -> i32 {
    match digits {
        1 => n * 100,
        2 => n * 10,
        // The value has at most nine digits.
        _ => n / 10i32.pow(digits.min(9) as u32 - 3),
    }
}

#[derive(Default)]
struct State {
    date: Vec<i32>,
    month: Option<i32>,
    time: Vec<i32>,
    half_day: Option<i32>,
    sign: Option<i32>,
    hour: Option<i32>,
    minute: Option<i32>,
    iso: bool,
}

impl State {
    /// True if the next part of the time can be `n`.
    fn expects(&self, n: i32) -> bool {
        match self.time.len() {
            1 | 2 => (0..60).contains(&n),
            3 => (0..1000).contains(&n),
            _ => false,
        }
    }

    /// Puts the last part of the time.
    fn end_time(&mut self, n: i32) {
        self.time.push(n);
        self.time.resize(4, 0);
    }

    fn parts(mut self) -> Option<Parts> {
        if self.date.is_empty() {
            return None;
        }
        // A missing number is 1. Thus `Jan 2` is in 2001, as in V8.
        self.date.resize(3, 1);
        let is_day = |n: i32| (1..=31).contains(&n);
        let (a, b, c) = (self.date[0], self.date[1], self.date[2]);
        let (mut year, month, day) = match self.month {
            None if self.iso || !is_day(a) => (a, b, c),
            None => (c, a, b),
            Some(month) if !is_day(a) => (a, month + 1, b),
            Some(month) => (b, month + 1, a),
        };
        if !self.iso {
            year += match year {
                0..=49 => 2000,
                50..=99 => 1900,
                _ => 0,
            };
        }
        if !(1..=12).contains(&month) || !is_day(day) {
            return None;
        }
        self.time.resize(4, 0);
        if let Some(add) = self.half_day {
            if !(0..=12).contains(&self.time[0]) {
                return None;
            }
            self.time[0] = self.time[0] % 12 + add;
        }
        let time = [self.time[0], self.time[1], self.time[2], self.time[3]];
        let [h, m, s, ms] = time;
        if !(h < 24 && m < 60 && s < 60 && ms < 1000 || time == [24, 0, 0, 0]) {
            return None;
        }
        let offset = self.sign.map(|sign| sign * (self.hour.unwrap_or(0) * 60 + self.minute.unwrap_or(0)));
        Some(Parts { date: [year, month - 1, day], time, offset })
    }
}

/// Reads the Date Time String Format as far as it goes. The result is the first token that does not belong to it, and
/// `End` for a full date. `None`: the text has the time of the format with an error, and no other parser reads it.
fn iso(sc: &mut Scanner, st: &mut State) -> Option<Token> {
    if let Some(sign) = sc.sign() {
        let symbol = sc.next();
        // The year 0 has no negative form.
        let Some(year) = sc.fixed(6, 0, 999_999).filter(|y| sign > 0 || *y > 0) else { return Some(symbol) };
        st.date.push(sign * year);
    } else if let Some(year) = sc.fixed(4, 0, 9999) {
        st.date.push(year);
    } else {
        return Some(sc.next());
    }
    if sc.eat('-') {
        let Some(month) = sc.fixed(2, 1, 12) else { return Some(sc.next()) };
        st.date.push(month);
        if sc.eat('-') {
            let Some(day) = sc.fixed(2, 1, 31) else { return Some(sc.next()) };
            st.date.push(day);
        }
    }
    if sc.token != Token::TimeMark {
        if sc.token != Token::End {
            return Some(sc.next());
        }
        st.sign = Some(1);
    } else {
        sc.next();
        let hour = sc.fixed(2, 0, 24)?;
        let most = if hour == 24 { 0 } else { 59 };
        st.time.push(hour);
        if !sc.eat(':') {
            return None;
        }
        st.time.push(sc.fixed(2, 0, most)?);
        if sc.eat(':') {
            st.time.push(sc.fixed(2, 0, most)?);
            if sc.eat('.') {
                let Token::Number(n, digits) = sc.next() else { return None };
                if hour == 24 && n > 0 {
                    return None;
                }
                st.time.push(fraction(n, digits));
            }
        }
        if sc.zulu {
            sc.next();
            st.sign = Some(1);
        } else if let Some(sign) = sc.sign() {
            sc.next();
            st.sign = Some(sign);
            if let Token::Number(n, 4) = sc.token {
                sc.next();
                (st.hour, st.minute) = (Some(n / 100), Some(n % 100));
                if n / 100 > 23 || n % 100 > 59 {
                    return None;
                }
            } else {
                st.hour = Some(sc.fixed(2, 0, 23)?);
                if !sc.eat(':') {
                    return None;
                }
                st.minute = Some(sc.fixed(2, 0, 59)?);
            }
        }
        if sc.token != Token::End {
            return None;
        }
    }
    st.iso = true;
    Some(Token::End)
}

/// Reads the rest of a text that is not in the standard format.
fn loose(sc: &mut Scanner, st: &mut State, first: Token) -> Option<()> {
    let mut number_read = !st.date.is_empty();
    let mut token = first;
    while token != Token::End {
        match token {
            Token::Number(n, _) => {
                number_read = true;
                if sc.eat(':') {
                    if sc.eat(':') {
                        // `n::` has the minute 0.
                        if !st.time.is_empty() {
                            return None;
                        }
                        st.time.extend([n, 0]);
                    } else {
                        if st.time.len() == 4 {
                            return None;
                        }
                        st.time.push(n);
                        sc.eat('.');
                    }
                } else if sc.token == Token::Symbol('.') && {
                    sc.next();
                    st.expects(n)
                } {
                    st.time.push(n);
                    let Token::Number(n, digits) = sc.next() else { return None };
                    st.end_time(fraction(n, digits));
                } else if st.hour.is_some() && st.minute.is_none() && n < 60 {
                    st.minute = Some(n);
                } else if st.expects(n) {
                    st.end_time(n);
                    if !(matches!(sc.token, Token::End | Token::Space) || sc.zulu || sc.sign().is_some()) {
                        return None;
                    }
                } else {
                    if st.date.len() == 3 {
                        return None;
                    }
                    st.date.push(n);
                    sc.eat('-');
                }
            }
            Token::HalfDay(hours) if !st.time.is_empty() => st.half_day = Some(hours),
            Token::Month(month) => {
                st.month = Some(month);
                sc.eat('-');
            }
            Token::Zone(hours) if number_read => {
                st.sign = Some(if hours < 0 { -1 } else { 1 });
                (st.hour, st.minute) = (Some(hours.abs()), Some(0));
            }
            Token::HalfDay(_) | Token::Zone(_) | Token::TimeMark | Token::Word => {
                // A word after a number, and a word directly before a number, are errors.
                if number_read || matches!(sc.token, Token::Number(..)) {
                    return None;
                }
            }
            Token::Symbol(sign @ ('+' | '-')) if !st.time.is_empty() || (st.hour, st.minute) == (Some(0), Some(0)) => {
                st.sign = Some(if sign == '+' { 1 } else { -1 });
                let (mut n, mut digits) = (0, 0);
                if let Token::Number(value, len) = sc.token {
                    sc.next();
                    (n, digits) = (value, len);
                }
                number_read = true;
                (st.hour, st.minute) = if sc.token == Token::Symbol(':') {
                    (Some(n), None)
                } else {
                    match digits {
                        1 | 2 => (Some(n), Some(0)),
                        3 | 4 => (Some(n / 100), Some(n % 100)),
                        _ => return None,
                    }
                };
            }
            Token::Symbol('+' | '-' | ')') if number_read => return None,
            _ => {}
        }
        token = sc.next();
    }
    Some(())
}

pub(super) fn parse(text: &[u16]) -> Option<Parts> {
    let mut sc = Scanner { text, at: 0, token: Token::End, zulu: false };
    sc.next();
    let mut st = State::default();
    let first = iso(&mut sc, &mut st)?;
    loose(&mut sc, &mut st, first)?;
    st.parts()
}
