//! An exact decimal number for `Intl.NumberFormat`: a sign, decimal digits, and a power of ten.
//!
//! The rounding operations of ECMA-402 work on mathematical values. A `f64` cannot hold the value of a
//! decimal string or of a BigInt, thus the number format uses this type for all values.

use std::cmp::Ordering;

/// The value is `digits` (an integer, most significant digit first) times ten to the power `exp`.
/// The digits have no leading zero and no trailing zero. Zero has no digits. `negative` with no digits is negative zero.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decimal {
    pub negative: bool,
    pub digits: Vec<u8>,
    pub exp: i32,
}

/// The rounding modes of the `roundingMode` option.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoundingMode {
    Ceil,
    Floor,
    Expand,
    Trunc,
    HalfCeil,
    HalfFloor,
    HalfExpand,
    HalfTrunc,
    HalfEven,
}

impl RoundingMode {
    pub const NAMES: [&'static str; 9] = ["ceil", "floor", "expand", "trunc", "halfCeil", "halfFloor", "halfExpand", "halfTrunc", "halfEven"];
    const ALL: [RoundingMode; 9] = [
        RoundingMode::Ceil,
        RoundingMode::Floor,
        RoundingMode::Expand,
        RoundingMode::Trunc,
        RoundingMode::HalfCeil,
        RoundingMode::HalfFloor,
        RoundingMode::HalfExpand,
        RoundingMode::HalfTrunc,
        RoundingMode::HalfEven,
    ];

    pub fn from_name(name: &str) -> Option<RoundingMode> {
        RoundingMode::NAMES.iter().position(|n| *n == name).map(|i| RoundingMode::ALL[i])
    }

    pub fn name(self) -> &'static str {
        RoundingMode::NAMES[RoundingMode::ALL.iter().position(|m| *m == self).unwrap_or(6)]
    }
}

/// The rounding mode for the absolute value (ECMA-402, GetUnsignedRoundingMode).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unsigned {
    Zero,
    Infinity,
    HalfZero,
    HalfInfinity,
    HalfEven,
}

fn unsigned_mode(mode: RoundingMode, negative: bool) -> Unsigned {
    use RoundingMode::*;
    match (mode, negative) {
        (Ceil, false) | (Floor, true) | (Expand, _) => Unsigned::Infinity,
        (Ceil, true) | (Floor, false) | (Trunc, _) => Unsigned::Zero,
        (HalfCeil, false) | (HalfFloor, true) | (HalfExpand, _) => Unsigned::HalfInfinity,
        (HalfCeil, true) | (HalfFloor, false) | (HalfTrunc, _) => Unsigned::HalfZero,
        (HalfEven, _) => Unsigned::HalfEven,
    }
}

impl Decimal {
    pub fn zero(negative: bool) -> Decimal {
        Decimal { negative, digits: Vec::new(), exp: 0 }
    }

    fn normalize(mut self) -> Decimal {
        let lead = self.digits.iter().take_while(|d| **d == 0).count();
        self.digits.drain(..lead);
        while self.digits.last() == Some(&0) {
            self.digits.pop();
            self.exp += 1;
        }
        if self.digits.is_empty() {
            self.exp = 0;
        }
        self
    }

    /// The value of a finite `f64`: the shortest decimal that reads back as the same number.
    pub fn from_f64(x: f64) -> Decimal {
        let text = format!("{:e}", x.abs());
        let (mantissa, exp) = text.split_once('e').unwrap_or((&text, "0"));
        let exp: i32 = exp.parse().unwrap_or(0);
        let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let digits: Vec<u8> = int.bytes().chain(frac.bytes()).map(|b| b - b'0').collect();
        Decimal { negative: x.is_sign_negative(), digits, exp: exp - frac.len() as i32 }.normalize()
    }

    /// The value of a decimal literal: digits, an optional `.`, and an optional exponent. No sign.
    /// `None` when the text is not a decimal literal.
    pub fn from_decimal_text(text: &str) -> Option<Decimal> {
        let (mantissa, exp) = match text.find(['e', 'E']) {
            Some(i) => (&text[..i], Some(&text[i + 1..])),
            None => (text, None),
        };
        let exp: i64 = match exp {
            Some(e) => {
                let body = e.strip_prefix(['+', '-']).unwrap_or(e);
                if body.is_empty() || !body.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                // A very large exponent is clamped. The result is then zero or beyond all digit limits.
                let v: i64 = body.parse().unwrap_or(1_000_000_000).min(1_000_000_000);
                if e.starts_with('-') {
                    -v
                } else {
                    v
                }
            }
            None => 0,
        };
        let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        if (int.is_empty() && frac.is_empty()) || !int.bytes().chain(frac.bytes()).all(|b| b.is_ascii_digit()) {
            return None;
        }
        let digits: Vec<u8> = int.bytes().chain(frac.bytes()).map(|b| b - b'0').collect();
        let exp = (exp - frac.len() as i64).clamp(-2_000_000_000, 2_000_000_000) as i32;
        Some(Decimal { negative: false, digits, exp }.normalize())
    }

    /// The value of an integer in the given radix (2, 8, or 16).
    pub fn from_radix_text(text: &str, radix: u32) -> Option<Decimal> {
        if text.is_empty() {
            return None;
        }
        // The digits of the result, least significant first.
        let mut out: Vec<u8> = Vec::new();
        for c in text.chars() {
            let mut carry = c.to_digit(radix)?;
            for d in out.iter_mut() {
                let v = *d as u32 * radix + carry;
                *d = (v % 10) as u8;
                carry = v / 10;
            }
            while carry > 0 {
                out.push((carry % 10) as u8);
                carry /= 10;
            }
        }
        out.reverse();
        Some(Decimal { negative: false, digits: out, exp: 0 }.normalize())
    }

    pub fn is_zero(&self) -> bool {
        self.digits.is_empty()
    }

    /// The exponent of the first digit: `floor(log10(abs(value)))`. Zero gives 0.
    pub fn magnitude(&self) -> i32 {
        if self.is_zero() {
            0
        } else {
            self.digits.len() as i32 - 1 + self.exp
        }
    }

    /// Multiply by ten to the power `n`.
    pub fn scale(&self, n: i32) -> Decimal {
        let mut d = self.clone();
        if !d.is_zero() {
            d.exp = d.exp.saturating_add(n);
        }
        d
    }

    pub fn abs(&self) -> Decimal {
        Decimal { negative: false, ..self.clone() }
    }

    /// Compare the mathematical values. Negative zero is equal to zero.
    pub fn cmp_value(&self, other: &Decimal) -> Ordering {
        let sign = |d: &Decimal| if d.is_zero() { 0 } else if d.negative { -1 } else { 1 };
        let (a, b) = (sign(self), sign(other));
        if a != b {
            return a.cmp(&b);
        }
        if a == 0 {
            return Ordering::Equal;
        }
        let abs = match self.magnitude().cmp(&other.magnitude()) {
            Ordering::Equal => {
                let n = self.digits.len().max(other.digits.len());
                let digit = |d: &Decimal, i: usize| d.digits.get(i).copied().unwrap_or(0);
                (0..n).map(|i| digit(self, i).cmp(&digit(other, i))).find(|o| *o != Ordering::Equal).unwrap_or(Ordering::Equal)
            }
            o => o,
        };
        if a < 0 {
            abs.reverse()
        } else {
            abs
        }
    }

    /// Round to a multiple of `increment` times ten to the power `exp`. The sign stays, thus a negative value can become negative zero.
    pub fn round(&self, exp: i32, increment: u32, mode: RoundingMode) -> Decimal {
        if self.is_zero() {
            return self.clone();
        }
        let mode = unsigned_mode(mode, self.negative);
        // Split the digits into the integer part of `value / 10^exp` and the rest.
        let shift = exp as i64 - self.exp as i64;
        let (int, rest): (Vec<u8>, Vec<u8>) = if shift <= 0 {
            if increment == 1 {
                return self.clone();
            }
            let mut int = self.digits.clone();
            if -shift > 4000 {
                return self.clone();
            }
            int.extend(std::iter::repeat_n(0, (-shift) as usize));
            (int, Vec::new())
        } else if shift as usize >= self.digits.len() {
            // All digits are below the rounding position. Keep the leading zeros that the position needs.
            let zeros = (shift as usize - self.digits.len()).min(2);
            let mut rest = vec![0; zeros];
            rest.extend_from_slice(&self.digits);
            (Vec::new(), rest)
        } else {
            let at = self.digits.len() - shift as usize;
            (self.digits[..at].to_vec(), self.digits[at..].to_vec())
        };
        // Divide the integer part by the increment.
        let mut quotient = Vec::with_capacity(int.len());
        let mut rem: u32 = 0;
        for d in &int {
            let v = rem * 10 + *d as u32;
            quotient.push((v / increment) as u8);
            rem = v % increment;
        }
        // Compare the part below the quotient with one half of the increment.
        let rest_nonzero = rest.iter().any(|d| *d != 0);
        let exact = rem == 0 && !rest_nonzero;
        let half = if increment == 1 {
            match rest.first().copied().unwrap_or(0).cmp(&5) {
                Ordering::Equal if rest[1..].iter().any(|d| *d != 0) => Ordering::Greater,
                o => o,
            }
        } else {
            // The part below the quotient is `rem + 0.rest`. Compare two times this part with the increment.
            let first = rest.first().copied().unwrap_or(0);
            let tail_nonzero = rest.iter().skip(1).any(|d| *d != 0);
            let twice = rem * 2 + u32::from(first >= 5);
            match twice.cmp(&increment) {
                Ordering::Equal if (first != 5 && first != 0) || tail_nonzero => Ordering::Greater,
                o => o,
            }
        };
        let even = quotient.last().is_none_or(|d| d % 2 == 0);
        let up = !exact
            && match mode {
                Unsigned::Zero => false,
                Unsigned::Infinity => true,
                Unsigned::HalfZero => half == Ordering::Greater,
                Unsigned::HalfInfinity => half != Ordering::Less,
                Unsigned::HalfEven => half == Ordering::Greater || (half == Ordering::Equal && !even),
            };
        if up {
            let mut i = quotient.len();
            loop {
                if i == 0 {
                    quotient.insert(0, 1);
                    break;
                }
                i -= 1;
                if quotient[i] == 9 {
                    quotient[i] = 0;
                } else {
                    quotient[i] += 1;
                    break;
                }
            }
        }
        // Multiply by the increment.
        let mut digits = Vec::with_capacity(quotient.len() + 4);
        let mut carry: u32 = 0;
        for d in quotient.iter().rev() {
            let v = *d as u32 * increment + carry;
            digits.push((v % 10) as u8);
            carry = v / 10;
        }
        while carry > 0 {
            digits.push((carry % 10) as u8);
            carry /= 10;
        }
        digits.reverse();
        Decimal { negative: self.negative, digits, exp }.normalize()
    }

    /// The digits before and after the decimal point, with `min_fraction` fraction digits at least.
    /// The integer part is `0` at least.
    pub fn to_digit_strings(&self, min_fraction: usize) -> (String, String) {
        let mut int = String::new();
        let mut frac = String::new();
        let n = self.digits.len() as i64;
        let point = n + self.exp as i64; // The number of digits before the decimal point.
        if point <= 0 {
            int.push('0');
            for _ in 0..(-point) {
                frac.push('0');
            }
            frac.extend(self.digits.iter().map(|d| (b'0' + d) as char));
        } else {
            for i in 0..point {
                int.push(if i < n { (b'0' + self.digits[i as usize]) as char } else { '0' });
            }
            if point < n {
                frac.extend(self.digits[point as usize..].iter().map(|d| (b'0' + d) as char));
            }
        }
        if self.is_zero() {
            frac.clear();
        }
        while frac.len() < min_fraction {
            frac.push('0');
        }
        (int, frac)
    }

    /// The nearest `f64`.
    pub fn to_f64(&self) -> f64 {
        if self.is_zero() {
            return if self.negative { -0.0 } else { 0.0 };
        }
        let digits: String = self.digits.iter().map(|d| (b'0' + d) as char).collect();
        let v: f64 = format!("{digits}e{}", self.exp).parse().unwrap_or(f64::INFINITY);
        if self.negative {
            -v
        } else {
            v
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dec(text: &str) -> Decimal {
        let (neg, body) = match text.strip_prefix('-') {
            Some(b) => (true, b),
            None => (false, text),
        };
        let mut d = Decimal::from_decimal_text(body).unwrap();
        d.negative = neg;
        d
    }

    fn show(d: &Decimal, min: usize) -> String {
        let (i, f) = d.to_digit_strings(min);
        let sign = if d.negative { "-" } else { "" };
        if f.is_empty() {
            format!("{sign}{i}")
        } else {
            format!("{sign}{i}.{f}")
        }
    }

    #[test]
    fn parse_and_print() {
        assert_eq!(show(&dec("123.450"), 0), "123.45");
        assert_eq!(show(&dec("0.00120"), 0), "0.0012");
        assert_eq!(show(&dec("12e3"), 2), "12000.00");
        assert_eq!(show(&Decimal::from_f64(1.2344501e34), 1), "12344501000000000000000000000000000.0");
        assert_eq!(show(&Decimal::from_f64(-0.1), 0), "-0.1");
        assert_eq!(show(&Decimal::from_radix_text("ff", 16).unwrap(), 0), "255");
        assert_eq!(dec("987.6").magnitude(), 2);
        assert_eq!(dec("0.01").magnitude(), -2);
    }

    #[test]
    fn rounding() {
        let r = |text: &str, exp: i32, inc: u32, mode: RoundingMode| show(&dec(text).round(exp, inc, mode), 0);
        assert_eq!(r("1.005", -2, 1, RoundingMode::HalfExpand), "1.01");
        assert_eq!(r("1.005", -2, 1, RoundingMode::HalfEven), "1");
        assert_eq!(r("1.015", -2, 1, RoundingMode::HalfEven), "1.02");
        assert_eq!(r("-1.5", 0, 1, RoundingMode::HalfCeil), "-1");
        assert_eq!(r("-1.5", 0, 1, RoundingMode::HalfFloor), "-2");
        assert_eq!(r("999.99", -1, 1, RoundingMode::HalfExpand), "1000");
        assert_eq!(r("0.0004", -2, 1, RoundingMode::Expand), "0.01");
        assert_eq!(r("0.0004", -2, 1, RoundingMode::HalfExpand), "0");
        assert_eq!(r("-0.0004", -2, 1, RoundingMode::HalfExpand), "-0");
        assert_eq!(r("1.23", -2, 5, RoundingMode::HalfExpand), "1.25");
        assert_eq!(r("1.22", -2, 5, RoundingMode::HalfExpand), "1.2");
        assert_eq!(r("1.225", -2, 5, RoundingMode::HalfExpand), "1.25");
        assert_eq!(r("7", 0, 5, RoundingMode::Trunc), "5");
        assert_eq!(r("1234", -2, 2500, RoundingMode::HalfExpand), "1225");
        assert_eq!(r("5", 1, 1, RoundingMode::HalfEven), "0");
        assert_eq!(r("15", 1, 1, RoundingMode::HalfEven), "20");
        assert_eq!(r("0.5", 2, 1, RoundingMode::Ceil), "100");
    }

    #[test]
    fn compare() {
        assert_eq!(dec("1.5").cmp_value(&dec("1.50")), Ordering::Equal);
        assert_eq!(dec("-2").cmp_value(&dec("1")), Ordering::Less);
        assert_eq!(dec("10").cmp_value(&dec("9.99")), Ordering::Greater);
        assert_eq!(dec("-0").cmp_value(&dec("0")), Ordering::Equal);
    }
}
