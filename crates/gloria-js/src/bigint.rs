//! BigInt arithmetic: an integer of any size. See section 6.1.6.2 of the specification.
//!
//! The representation is a sign and a magnitude. The magnitude is a list of 32-bit limbs, least significant first.
//! The list has no zero limb at its end. Zero is the empty list, and its sign is positive.
//! The bitwise operations convert to two's complement, operate, and convert back.

use std::cmp::Ordering;

/// The largest number of bits in a magnitude. A larger result is an error (the specification permits a RangeError).
/// Known debt: V8 permits 2^30 bits. Multiplication here is quadratic, thus the limit is lower.
pub const MAX_BITS: u64 = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BigErr {
    /// The result has more than `MAX_BITS` bits.
    TooBig,
    DivisionByZero,
    NegativeExponent,
}

pub type R = Result<BigInt, BigErr>;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BigInt {
    neg: bool,
    mag: Vec<u32>,
}

// ---- Magnitude helpers ----

fn trim(v: &mut Vec<u32>) {
    while v.last() == Some(&0) {
        v.pop();
    }
}

fn cmp_mag(a: &[u32], b: &[u32]) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.iter().rev().cmp(b.iter().rev()))
}

fn add_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    let (a, b) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    let mut out = Vec::with_capacity(a.len() + 1);
    let mut carry = 0u64;
    for (i, x) in a.iter().enumerate() {
        let s = *x as u64 + b.get(i).copied().unwrap_or(0) as u64 + carry;
        out.push(s as u32);
        carry = s >> 32;
    }
    if carry != 0 {
        out.push(carry as u32);
    }
    out
}

/// `a - b`. `a` must not be less than `b`.
fn sub_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(a.len());
    let mut borrow = 0i64;
    for (i, x) in a.iter().enumerate() {
        let d = *x as i64 - b.get(i).copied().unwrap_or(0) as i64 - borrow;
        out.push(d as u32);
        borrow = (d < 0) as i64;
    }
    trim(&mut out);
    out
}

fn mul_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    if a.is_empty() || b.is_empty() {
        return Vec::new();
    }
    let mut out = vec![0u32; a.len() + b.len()];
    for (i, x) in a.iter().enumerate() {
        let mut carry = 0u64;
        for (j, y) in b.iter().enumerate() {
            let t = *x as u64 * *y as u64 + out[i + j] as u64 + carry;
            out[i + j] = t as u32;
            carry = t >> 32;
        }
        out[i + b.len()] = carry as u32;
    }
    trim(&mut out);
    out
}

/// `v = v * m + add`.
fn mul_add_small(v: &mut Vec<u32>, m: u32, add: u32) {
    let mut carry = add as u64;
    for x in v.iter_mut() {
        let t = *x as u64 * m as u64 + carry;
        *x = t as u32;
        carry = t >> 32;
    }
    if carry != 0 {
        v.push(carry as u32);
    }
}

/// `v = v / d`. Return the remainder.
fn div_small(v: &mut Vec<u32>, d: u32) -> u32 {
    let mut rem = 0u64;
    for x in v.iter_mut().rev() {
        let t = (rem << 32) | *x as u64;
        *x = (t / d as u64) as u32;
        rem = t % d as u64;
    }
    trim(v);
    rem as u32
}

fn shl_mag(a: &[u32], n: u64) -> Vec<u32> {
    if a.is_empty() {
        return Vec::new();
    }
    let (limbs, bits) = ((n / 32) as usize, (n % 32) as u32);
    let mut out = vec![0u32; limbs];
    if bits == 0 {
        out.extend_from_slice(a);
    } else {
        let mut carry = 0u32;
        for x in a {
            out.push((x << bits) | carry);
            carry = x >> (32 - bits);
        }
        if carry != 0 {
            out.push(carry);
        }
    }
    out
}

fn shr_mag(a: &[u32], n: u64) -> Vec<u32> {
    let limbs = (n / 32) as usize;
    let bits = (n % 32) as u32;
    if limbs >= a.len() {
        return Vec::new();
    }
    let a = &a[limbs..];
    let mut out = Vec::with_capacity(a.len());
    if bits == 0 {
        out.extend_from_slice(a);
    } else {
        for (i, x) in a.iter().enumerate() {
            let hi = a.get(i + 1).copied().unwrap_or(0);
            out.push((x >> bits) | (hi << (32 - bits)));
        }
    }
    trim(&mut out);
    out
}

fn bits_mag(a: &[u32]) -> u64 {
    match a.last() {
        Some(top) => a.len() as u64 * 32 - top.leading_zeros() as u64,
        None => 0,
    }
}

/// Quotient and remainder of magnitudes. `b` must not be zero. This is algorithm D of Knuth.
fn divrem_mag(a: &[u32], b: &[u32]) -> (Vec<u32>, Vec<u32>) {
    if cmp_mag(a, b) == Ordering::Less {
        return (Vec::new(), a.to_vec());
    }
    if b.len() == 1 {
        let mut q = a.to_vec();
        let r = div_small(&mut q, b[0]);
        return (q, if r == 0 { Vec::new() } else { vec![r] });
    }
    const B: u64 = 1 << 32;
    let s = b[b.len() - 1].leading_zeros() as u64;
    let v = shl_mag(b, s);
    let mut u = shl_mag(a, s);
    u.resize(a.len() + 1, 0);
    let n = v.len();
    let m = u.len() - n - 1;
    let mut q = vec![0u32; m + 1];
    for j in (0..=m).rev() {
        let num = ((u[j + n] as u64) << 32) | u[j + n - 1] as u64;
        let mut qhat = num / v[n - 1] as u64;
        let mut rhat = num % v[n - 1] as u64;
        while qhat >= B || qhat * v[n - 2] as u64 > ((rhat << 32) | u[j + n - 2] as u64) {
            qhat -= 1;
            rhat += v[n - 1] as u64;
            if rhat >= B {
                break;
            }
        }
        let mut borrow = 0i64;
        let mut carry = 0u64;
        for i in 0..n {
            let p = qhat * v[i] as u64 + carry;
            carry = p >> 32;
            let t = u[i + j] as i64 - borrow - (p & 0xFFFF_FFFF) as i64;
            u[i + j] = t as u32;
            borrow = (t < 0) as i64;
        }
        let t = u[j + n] as i64 - borrow - carry as i64;
        u[j + n] = t as u32;
        if t < 0 {
            // The estimate was one too large. Add the divisor back.
            qhat -= 1;
            let mut c = 0u64;
            for i in 0..n {
                let s = u[i + j] as u64 + v[i] as u64 + c;
                u[i + j] = s as u32;
                c = s >> 32;
            }
            u[j + n] = (u[j + n] as u64 + c) as u32;
        }
        q[j] = qhat as u32;
    }
    trim(&mut q);
    u.truncate(n);
    trim(&mut u);
    (q, shr_mag(&u, s))
}

/// The two's complement form of a number, in `len` limbs. `len` must be sufficient for the sign bit.
fn to_twos(x: &BigInt, len: usize) -> Vec<u32> {
    let mut v = x.mag.clone();
    v.resize(len, 0);
    if x.neg {
        let mut carry = true;
        for l in v.iter_mut() {
            let (r, c) = (!*l).overflowing_add(carry as u32);
            *l = r;
            carry = c;
        }
    }
    v
}

fn from_twos(mut v: Vec<u32>) -> BigInt {
    let neg = v.last().is_some_and(|t| t >> 31 == 1);
    if neg {
        let mut carry = true;
        for l in v.iter_mut() {
            let (r, c) = (!*l).overflowing_add(carry as u32);
            *l = r;
            carry = c;
        }
    }
    BigInt::new(neg, v)
}

fn digit_value(c: u8) -> u32 {
    match c {
        b'0'..=b'9' => (c - b'0') as u32,
        b'a'..=b'z' => (c - b'a') as u32 + 10,
        b'A'..=b'Z' => (c - b'A') as u32 + 10,
        _ => 99,
    }
}

/// The largest power of `radix` that fits in a limb, and its exponent.
fn chunk(radix: u32) -> (u32, usize) {
    let (mut p, mut k) = (radix, 1);
    while (p as u64) * (radix as u64) <= u32::MAX as u64 {
        p *= radix;
        k += 1;
    }
    (p, k)
}

impl BigInt {
    fn new(neg: bool, mut mag: Vec<u32>) -> BigInt {
        trim(&mut mag);
        BigInt { neg: neg && !mag.is_empty(), mag }
    }

    fn checked(self) -> R {
        if bits_mag(&self.mag) > MAX_BITS {
            Err(BigErr::TooBig)
        } else {
            Ok(self)
        }
    }

    pub fn zero() -> BigInt {
        BigInt { neg: false, mag: Vec::new() }
    }

    pub fn from_u64(v: u64) -> BigInt {
        BigInt::new(false, vec![v as u32, (v >> 32) as u32])
    }

    pub fn from_i64(v: i64) -> BigInt {
        let mut b = BigInt::from_u64(v.unsigned_abs());
        b.neg = v < 0;
        b
    }

    pub fn is_zero(&self) -> bool {
        self.mag.is_empty()
    }

    pub fn is_negative(&self) -> bool {
        self.neg
    }

    /// The number of bits in the magnitude.
    pub fn bit_length(&self) -> u64 {
        bits_mag(&self.mag)
    }

    /// The number of limbs. Callers use it to estimate the cost of an operation.
    pub fn len(&self) -> usize {
        self.mag.len()
    }

    pub fn is_empty(&self) -> bool {
        self.mag.is_empty()
    }

    /// The low 64 bits of the two's complement form.
    pub fn to_u64_wrapping(&self) -> u64 {
        let lo = self.mag.first().copied().unwrap_or(0) as u64 | (self.mag.get(1).copied().unwrap_or(0) as u64) << 32;
        if self.neg {
            lo.wrapping_neg()
        } else {
            lo
        }
    }

    /// The magnitude, if it fits in 64 bits.
    pub fn magnitude_u64(&self) -> Option<u64> {
        if self.mag.len() > 2 {
            return None;
        }
        Some(self.mag.first().copied().unwrap_or(0) as u64 | (self.mag.get(1).copied().unwrap_or(0) as u64) << 32)
    }

    // ---- Number conversion ----

    /// Convert a number that is a finite integer. Other numbers give `None`.
    pub fn from_f64(f: f64) -> Option<BigInt> {
        if !f.is_finite() || f.trunc() != f {
            return None;
        }
        if f == 0.0 {
            return Some(BigInt::zero());
        }
        let bits = f.to_bits();
        let exp = ((bits >> 52) & 0x7FF) as i64;
        let frac = bits & ((1 << 52) - 1);
        // An integer that is not zero is not subnormal.
        let m = frac | (1 << 52);
        let e = exp - 1075;
        let mag = if e >= 0 { shl_mag(&BigInt::from_u64(m).mag, e as u64) } else { BigInt::from_u64(m >> -e).mag };
        Some(BigInt::new(f < 0.0, mag))
    }

    /// The nearest number. A tie goes to the even number. A value that is too large gives an infinity.
    pub fn to_f64(&self) -> f64 {
        let n = self.bit_length();
        let f = if n <= 64 {
            self.magnitude_u64().unwrap() as f64
        } else if n > 1024 {
            f64::INFINITY
        } else {
            let shift = n - 64;
            let mut top = shr_mag(&self.mag, shift);
            top.resize(2, 0);
            let mut t = top[0] as u64 | (top[1] as u64) << 32;
            // A bit that the shift removed makes the value more than a tie.
            let limbs = (shift / 32) as usize;
            let sticky = self.mag[..limbs].iter().any(|l| *l != 0) || (!shift.is_multiple_of(32) && self.mag[limbs] & ((1u32 << (shift % 32)) - 1) != 0);
            if sticky {
                t |= 1;
            }
            t as f64 * 2f64.powi(shift as i32)
        };
        if self.neg {
            -f
        } else {
            f
        }
    }

    /// Compare with a number exactly. `None` if the number is NaN.
    pub fn cmp_f64(&self, f: f64) -> Option<Ordering> {
        if f.is_nan() {
            return None;
        }
        if f == f64::INFINITY {
            return Some(Ordering::Less);
        }
        if f == f64::NEG_INFINITY {
            return Some(Ordering::Greater);
        }
        let t = f.trunc();
        let c = self.cmp(&BigInt::from_f64(t).unwrap());
        if c != Ordering::Equal || t == f {
            return Some(c);
        }
        // `self` is equal to the integer part. The fraction decides.
        Some(if f > t { Ordering::Less } else { Ordering::Greater })
    }

    // ---- Text ----

    /// Parse digits in a radix from 2 to 36. There is no sign and no prefix. An empty text or an incorrect digit gives `None`.
    pub fn parse(digits: &[u8], radix: u32) -> Option<BigInt> {
        if digits.is_empty() {
            return None;
        }
        let (_, k) = chunk(radix);
        let mut mag = Vec::new();
        for part in digits.chunks(k) {
            let (mut v, mut scale) = (0u32, 1u32);
            for c in part {
                let d = digit_value(*c);
                if d >= radix {
                    return None;
                }
                v = v * radix + d;
                scale *= radix;
            }
            // `scale` is `radix^k` at most. For the full chunk this can be 2^32 only if it wraps, and `chunk` prevents that.
            mul_add_small(&mut mag, scale, v);
        }
        Some(BigInt::new(false, mag))
    }

    /// StringToBigInt of the specification. `None` means that the text is not a BigInt (the specification says `undefined`).
    pub fn from_js_string(s: &[u16]) -> Option<BigInt> {
        let s = crate::numconv::trim(s);
        let mut b = Vec::with_capacity(s.len());
        for c in s {
            if *c >= 0x80 {
                return None;
            }
            b.push(*c as u8);
        }
        if b.is_empty() {
            return Some(BigInt::zero());
        }
        if b.len() > 2 && b[0] == b'0' {
            let radix = match b[1] {
                b'x' | b'X' => 16,
                b'o' | b'O' => 8,
                b'b' | b'B' => 2,
                _ => 0,
            };
            if radix != 0 {
                return BigInt::parse(&b[2..], radix);
            }
        }
        let (neg, digits) = match b[0] {
            b'-' => (true, &b[1..]),
            b'+' => (false, &b[1..]),
            _ => (false, &b[..]),
        };
        let v = BigInt::parse(digits, 10)?;
        Some(BigInt::new(neg, v.mag))
    }

    /// The text in a radix from 2 to 36, with lower-case letters.
    pub fn to_string_radix(&self, radix: u32) -> String {
        if self.is_zero() {
            return "0".into();
        }
        let (p, k) = chunk(radix);
        let mut v = self.mag.clone();
        let mut out: Vec<u8> = Vec::new();
        while !v.is_empty() {
            let mut r = div_small(&mut v, p);
            for _ in 0..k {
                out.push(std::char::from_digit(r % radix, radix).unwrap() as u8);
                r /= radix;
                if r == 0 && v.is_empty() {
                    break;
                }
            }
        }
        if self.neg {
            out.push(b'-');
        }
        out.reverse();
        String::from_utf8(out).unwrap()
    }

    // ---- Arithmetic ----

    pub fn neg(&self) -> BigInt {
        BigInt::new(!self.neg, self.mag.clone())
    }

    fn add_signed(&self, other_neg: bool, other: &[u32]) -> BigInt {
        if self.neg == other_neg {
            return BigInt::new(self.neg, add_mag(&self.mag, other));
        }
        match cmp_mag(&self.mag, other) {
            Ordering::Less => BigInt::new(other_neg, sub_mag(other, &self.mag)),
            _ => BigInt::new(self.neg, sub_mag(&self.mag, other)),
        }
    }

    pub fn add(&self, o: &BigInt) -> R {
        self.add_signed(o.neg, &o.mag).checked()
    }

    pub fn sub(&self, o: &BigInt) -> R {
        self.add_signed(!o.neg, &o.mag).checked()
    }

    pub fn mul(&self, o: &BigInt) -> R {
        if self.bit_length() + o.bit_length() > MAX_BITS + 1 {
            return Err(BigErr::TooBig);
        }
        BigInt::new(self.neg != o.neg, mul_mag(&self.mag, &o.mag)).checked()
    }

    /// Division. The quotient rounds toward zero.
    pub fn div(&self, o: &BigInt) -> R {
        if o.is_zero() {
            return Err(BigErr::DivisionByZero);
        }
        Ok(BigInt::new(self.neg != o.neg, divrem_mag(&self.mag, &o.mag).0))
    }

    /// Remainder. The sign is the sign of the dividend.
    pub fn rem(&self, o: &BigInt) -> R {
        if o.is_zero() {
            return Err(BigErr::DivisionByZero);
        }
        Ok(BigInt::new(self.neg, divrem_mag(&self.mag, &o.mag).1))
    }

    pub fn pow(&self, e: &BigInt) -> R {
        if e.neg {
            return Err(BigErr::NegativeExponent);
        }
        if e.is_zero() {
            return Ok(BigInt::from_u64(1));
        }
        if self.is_zero() {
            return Ok(BigInt::zero());
        }
        let odd = e.mag[0] & 1 == 1;
        if self.mag == [1] {
            return Ok(BigInt::new(self.neg && odd, vec![1]));
        }
        // The magnitude is 2 or more. Thus the result has `e` bits or more.
        let e = match e.magnitude_u64() {
            Some(e) if e <= MAX_BITS => e,
            _ => return Err(BigErr::TooBig),
        };
        if (self.bit_length() - 1).saturating_mul(e) > MAX_BITS {
            return Err(BigErr::TooBig);
        }
        let mut result = vec![1u32];
        let mut base = self.mag.clone();
        let mut n = e;
        loop {
            if n & 1 == 1 {
                result = mul_mag(&result, &base);
            }
            n >>= 1;
            if n == 0 {
                break;
            }
            base = mul_mag(&base, &base);
        }
        BigInt::new(self.neg && odd, result).checked()
    }

    /// Shift left by `n` bits.
    pub fn shl_bits(&self, n: u64) -> R {
        if self.is_zero() {
            return Ok(BigInt::zero());
        }
        if n > MAX_BITS || self.bit_length() + n > MAX_BITS {
            return Err(BigErr::TooBig);
        }
        Ok(BigInt::new(self.neg, shl_mag(&self.mag, n)))
    }

    /// Shift right by `n` bits. The result rounds toward negative infinity.
    pub fn shr_bits(&self, n: u64) -> BigInt {
        if !self.neg {
            return BigInt::new(false, shr_mag(&self.mag, n));
        }
        // floor(-m / 2^n) = -(((m - 1) >> n) + 1)
        let m1 = sub_mag(&self.mag, &[1]);
        BigInt::new(true, add_mag(&shr_mag(&m1, n), &[1]))
    }

    /// `self << by`. A negative `by` shifts right.
    pub fn shl(&self, by: &BigInt) -> R {
        match (by.neg, by.magnitude_u64()) {
            (false, Some(n)) => self.shl_bits(n),
            (false, None) if self.is_zero() => Ok(BigInt::zero()),
            (false, None) => Err(BigErr::TooBig),
            (true, Some(n)) => Ok(self.shr_bits(n)),
            (true, None) => Ok(self.shr_bits(u64::MAX)),
        }
    }

    /// `self >> by`. A negative `by` shifts left.
    pub fn shr(&self, by: &BigInt) -> R {
        self.shl(&by.neg())
    }

    fn bitwise(&self, o: &BigInt, f: fn(u32, u32) -> u32) -> BigInt {
        let len = self.mag.len().max(o.mag.len()) + 1;
        let (a, b) = (to_twos(self, len), to_twos(o, len));
        from_twos(a.iter().zip(b.iter()).map(|(x, y)| f(*x, *y)).collect())
    }

    pub fn and(&self, o: &BigInt) -> BigInt {
        self.bitwise(o, |x, y| x & y)
    }

    pub fn or(&self, o: &BigInt) -> BigInt {
        self.bitwise(o, |x, y| x | y)
    }

    pub fn xor(&self, o: &BigInt) -> BigInt {
        self.bitwise(o, |x, y| x ^ y)
    }

    /// Bitwise NOT: `-x - 1`.
    pub fn not(&self) -> BigInt {
        self.add_signed(false, &[1]).neg()
    }

    /// `self` modulo 2^bits, as a number that is not negative.
    pub fn as_uint_n(&self, bits: u64) -> R {
        if !self.neg && self.bit_length() <= bits {
            return Ok(self.clone());
        }
        if bits > MAX_BITS {
            return Err(BigErr::TooBig);
        }
        let len = (bits / 32) as usize + 1;
        let mut v = to_twos(self, len.max(self.mag.len() + 1));
        v.truncate(len);
        v[len - 1] &= ((1u64 << (bits % 32)) - 1) as u32;
        Ok(BigInt::new(false, v))
    }

    /// `self` modulo 2^bits, as a number from -2^(bits-1) to 2^(bits-1) - 1.
    pub fn as_int_n(&self, bits: u64) -> R {
        if bits == 0 {
            return Ok(BigInt::zero());
        }
        if bits > self.bit_length() + 1 {
            return Ok(self.clone());
        }
        let m = self.as_uint_n(bits)?;
        if m.bit_length() == bits {
            // The sign bit is set: subtract 2^bits.
            let two_n = shl_mag(&[1], bits);
            return Ok(BigInt::new(true, sub_mag(&two_n, &m.mag)));
        }
        Ok(m)
    }
}

impl PartialOrd for BigInt {
    fn partial_cmp(&self, o: &BigInt) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for BigInt {
    fn cmp(&self, o: &BigInt) -> Ordering {
        match (self.neg, o.neg) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => cmp_mag(&self.mag, &o.mag),
            (true, true) => cmp_mag(&o.mag, &self.mag),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(s: &str) -> BigInt {
        let u: Vec<u16> = s.encode_utf16().collect();
        BigInt::from_js_string(&u).unwrap()
    }
    fn s(x: BigInt) -> String {
        x.to_string_radix(10)
    }

    #[test]
    fn parse_and_print() {
        assert_eq!(s(b("0")), "0");
        assert_eq!(s(b("-0")), "0");
        assert_eq!(s(b("  12345678901234567890123456789  ")), "12345678901234567890123456789");
        assert_eq!(s(b("-98765432109876543210")), "-98765432109876543210");
        assert_eq!(s(b("0xff")), "255");
        assert_eq!(s(b("0b101")), "5");
        assert_eq!(s(b("0o17")), "15");
        assert_eq!(s(b("")), "0");
        assert_eq!(b("0xFFFFFFFFFFFFFFFFFFFF").to_string_radix(16), "ffffffffffffffffffff");
        assert_eq!(b("-255").to_string_radix(2), "-11111111");
        for radix in 2..=36 {
            let x = b("123456789012345678901234567890123456789");
            assert_eq!(BigInt::parse(x.to_string_radix(radix).as_bytes(), radix), Some(x));
        }
        assert_eq!(b("35").to_string_radix(36), "z");
        assert_eq!(b("100000000000000000000").to_string_radix(10), "100000000000000000000");
        let u = |t: &str| BigInt::from_js_string(&t.encode_utf16().collect::<Vec<u16>>());
        for bad in ["1n", "1.0", "1e3", "-0x1", "0x", "+", "1 2", "1_0", "Infinity"] {
            assert_eq!(u(bad), None, "{bad}");
        }
    }

    #[test]
    fn add_sub_mul() {
        assert_eq!(s(b("4294967295").add(&b("1")).unwrap()), "4294967296");
        assert_eq!(s(b("18446744073709551615").add(&b("1")).unwrap()), "18446744073709551616");
        assert_eq!(s(b("5").sub(&b("7")).unwrap()), "-2");
        assert_eq!(s(b("-5").sub(&b("-5")).unwrap()), "0");
        assert!(!b("-5").sub(&b("-5")).unwrap().is_negative());
        assert_eq!(s(b("18446744073709551616").sub(&b("1")).unwrap()), "18446744073709551615");
        assert_eq!(s(b("123456789012345678901234567890").mul(&b("-987654321098765432109876543210")).unwrap()), "-121932631137021795226185032733622923332237463801111263526900");
        assert_eq!(s(b("0").mul(&b("-5")).unwrap()), "0");
    }

    #[test]
    fn div_rem() {
        assert_eq!(s(b("7").div(&b("2")).unwrap()), "3");
        assert_eq!(s(b("-7").div(&b("2")).unwrap()), "-3");
        assert_eq!(s(b("-7").rem(&b("2")).unwrap()), "-1");
        assert_eq!(s(b("7").rem(&b("-2")).unwrap()), "1");
        assert_eq!(b("1").div(&b("0")), Err(BigErr::DivisionByZero));
        assert_eq!(b("1").rem(&b("0")), Err(BigErr::DivisionByZero));
        let a = b("121932631137021795226185032733622923332237463801111263526900");
        assert_eq!(s(a.div(&b("987654321098765432109876543210")).unwrap()), "123456789012345678901234567890");
        assert_eq!(s(a.add(&b("17")).unwrap().rem(&b("987654321098765432109876543210")).unwrap()), "17");
        // Cases that need the correction step of algorithm D.
        let x = b("0x800000000000000000000000FFFFFFFF00000000");
        let y = b("0x80000000FFFFFFFF00000001");
        let (q, r) = (x.div(&y).unwrap(), x.rem(&y).unwrap());
        assert_eq!(q.mul(&y).unwrap().add(&r).unwrap(), x);
        assert!(r < y);
        // A check by multiplication for many sizes.
        let mut p = b("0xFEDCBA9876543210FEDCBA9876543211");
        let d = b("0xFFFFFFFF00000000FFFFFFFF");
        for _ in 0..20 {
            let (q, r) = (p.div(&d).unwrap(), p.rem(&d).unwrap());
            assert_eq!(q.mul(&d).unwrap().add(&r).unwrap(), p);
            assert!(r < d);
            p = p.mul(&b("0xFFFFFFFFFFFFFFF1")).unwrap().add(&b("12345")).unwrap();
        }
    }

    #[test]
    fn pow_and_limits() {
        assert_eq!(s(b("2").pow(&b("100")).unwrap()), "1267650600228229401496703205376");
        assert_eq!(s(b("-3").pow(&b("3")).unwrap()), "-27");
        assert_eq!(s(b("-3").pow(&b("2")).unwrap()), "9");
        assert_eq!(s(b("0").pow(&b("0")).unwrap()), "1");
        assert_eq!(s(b("-1").pow(&b("99999999999999999999999")).unwrap()), "-1");
        assert_eq!(b("2").pow(&b("-1")), Err(BigErr::NegativeExponent));
        assert_eq!(b("2").pow(&b("99999999999999999999999")), Err(BigErr::TooBig));
        assert_eq!(b("1").shl(&b("99999999999999999999999")), Err(BigErr::TooBig));
        assert_eq!(s(b("0").shl(&b("99999999999999999999999")).unwrap()), "0");
    }

    #[test]
    fn shifts() {
        assert_eq!(s(b("1").shl(&b("70")).unwrap()), "1180591620717411303424");
        assert_eq!(s(b("1180591620717411303424").shr(&b("70")).unwrap()), "1");
        assert_eq!(s(b("-5").shr(&b("1")).unwrap()), "-3");
        assert_eq!(s(b("-1").shr(&b("100")).unwrap()), "-1");
        assert_eq!(s(b("-4").shr(&b("2")).unwrap()), "-1");
        assert_eq!(s(b("5").shl(&b("-1")).unwrap()), "2");
        assert_eq!(s(b("-5").shl(&b("32")).unwrap()), "-21474836480");
        assert_eq!(s(b("-1").shr(&b("99999999999999999999999")).unwrap()), "-1");
        assert_eq!(s(b("1").shr(&b("99999999999999999999999")).unwrap()), "0");
    }

    #[test]
    fn bitwise_twos_complement() {
        assert_eq!(s(b("-1").and(&b("0xFFFFFFFFFFFFFFFFFF"))), "4722366482869645213695");
        assert_eq!(s(b("-2").and(&b("-3"))), "-4");
        assert_eq!(s(b("-2").or(&b("1"))), "-1");
        assert_eq!(s(b("5").xor(&b("-1"))), "-6");
        assert_eq!(s(b("-4294967296").or(&b("4294967295"))), "-1");
        assert_eq!(s(b("-4294967296").xor(&b("-4294967296"))), "0");
        assert_eq!(s(b("0").not()), "-1");
        assert_eq!(s(b("-1").not()), "0");
        assert_eq!(s(b("4294967295").not()), "-4294967296");
    }

    #[test]
    fn compare() {
        assert!(b("-1") < b("0"));
        assert!(b("-10") < b("-9"));
        assert!(b("18446744073709551616") > b("18446744073709551615"));
        assert_eq!(b("3").cmp(&b("3")), Ordering::Equal);
        assert_eq!(b("1").cmp_f64(1.5), Some(Ordering::Less));
        assert_eq!(b("2").cmp_f64(1.5), Some(Ordering::Greater));
        assert_eq!(b("-1").cmp_f64(-1.5), Some(Ordering::Greater));
        assert_eq!(b("-2").cmp_f64(-1.5), Some(Ordering::Less));
        assert_eq!(b("0").cmp_f64(-0.0), Some(Ordering::Equal));
        assert_eq!(b("0").cmp_f64(0.5), Some(Ordering::Less));
        assert_eq!(b("0").cmp_f64(-0.5), Some(Ordering::Greater));
        assert_eq!(b("0").cmp_f64(f64::NAN), None);
        assert_eq!(b("9007199254740993").cmp_f64(9007199254740992.0), Some(Ordering::Greater));
        assert_eq!(b("1").shl_bits(2000).unwrap().cmp_f64(f64::INFINITY), Some(Ordering::Less));
        assert_eq!(b("1").shl_bits(2000).unwrap().cmp_f64(f64::MAX), Some(Ordering::Greater));
    }

    #[test]
    fn number_conversion() {
        assert_eq!(BigInt::from_f64(1.5), None);
        assert_eq!(BigInt::from_f64(f64::NAN), None);
        assert_eq!(s(BigInt::from_f64(-0.0).unwrap()), "0");
        assert_eq!(s(BigInt::from_f64(1e21).unwrap()), "1000000000000000000000");
        assert_eq!(s(BigInt::from_f64(-9007199254740992.0).unwrap()), "-9007199254740992");
        assert_eq!(s(BigInt::from_f64(f64::MAX).unwrap()).len(), 309);
        assert_eq!(b("9007199254740993").to_f64(), 9007199254740992.0);
        assert_eq!(b("9007199254740995").to_f64(), 9007199254740996.0);
        // Ties and sticky bits above 64 bits.
        assert_eq!(b("0x20000000000001000").to_f64(), 36893488147419103232.0);
        assert_eq!(b("0x20000000000001001").to_f64(), 36893488147419111424.0);
        assert_eq!(b("0x20000000000003000").to_f64(), 36893488147419119616.0);
        assert_eq!(b("0x20000000000001001").neg().to_f64(), -36893488147419111424.0);
        assert_eq!(BigInt::from_f64(f64::MAX).unwrap().to_f64(), f64::MAX);
        assert_eq!(b("1").shl_bits(1024).unwrap().to_f64(), f64::INFINITY);
        assert_eq!(b("1").shl_bits(1024).unwrap().sub(&b("1")).unwrap().to_f64(), f64::INFINITY);
        assert_eq!(b("-1").shl_bits(1023).unwrap().to_f64(), -8.98846567431158e307);
    }

    #[test]
    fn as_int_and_uint() {
        assert_eq!(s(b("-1").as_uint_n(64).unwrap()), "18446744073709551615");
        assert_eq!(s(b("18446744073709551616").as_uint_n(64).unwrap()), "0");
        assert_eq!(s(b("255").as_uint_n(8).unwrap()), "255");
        assert_eq!(s(b("256").as_uint_n(8).unwrap()), "0");
        assert_eq!(s(b("-1").as_uint_n(0).unwrap()), "0");
        assert_eq!(s(b("-1").as_uint_n(32).unwrap()), "4294967295");
        assert_eq!(s(b("5").as_uint_n(9007199254740991).unwrap()), "5");
        assert_eq!(b("-5").as_uint_n(9007199254740991), Err(BigErr::TooBig));
        assert_eq!(s(b("255").as_int_n(8).unwrap()), "-1");
        assert_eq!(s(b("127").as_int_n(8).unwrap()), "127");
        assert_eq!(s(b("128").as_int_n(8).unwrap()), "-128");
        assert_eq!(s(b("-129").as_int_n(8).unwrap()), "127");
        assert_eq!(s(b("-128").as_int_n(8).unwrap()), "-128");
        assert_eq!(s(b("9223372036854775808").as_int_n(64).unwrap()), "-9223372036854775808");
        assert_eq!(s(b("-9223372036854775809").as_int_n(64).unwrap()), "9223372036854775807");
        assert_eq!(s(b("1").as_int_n(1).unwrap()), "-1");
        assert_eq!(s(b("3").as_int_n(0).unwrap()), "0");
        assert_eq!(s(b("-5").as_int_n(9007199254740991).unwrap()), "-5");
        assert_eq!(s(b("4294967295").as_int_n(32).unwrap()), "-1");
        assert_eq!(s(b("2147483648").as_int_n(32).unwrap()), "-2147483648");
    }
}
