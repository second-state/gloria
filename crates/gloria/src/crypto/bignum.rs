//! The arithmetic modulo an odd number, in Montgomery form. A number is a list of 64-bit limbs, the least
//! significant limb first, with the length of the modulus.
//!
//! The arithmetic is for public values: `pow` branches on the bits of its exponent. Do not use it with the private
//! key of an asymmetric algorithm.

pub(crate) type Num = Vec<u64>;

/// The limbs of a big-endian number. `None` if it does not fit in `limbs` limbs.
pub(crate) fn from_bytes(bytes: &[u8], limbs: usize) -> Option<Num> {
    let bytes = strip(bytes);
    if bytes.len() > limbs * 8 {
        return None;
    }
    let mut out = vec![0; limbs];
    for (i, b) in bytes.iter().rev().enumerate() {
        out[i / 8] |= u64::from(*b) << (8 * (i % 8));
    }
    Some(out)
}

/// The big-endian bytes of a number that fits in `len` bytes.
pub(crate) fn to_bytes(x: &[u64], len: usize) -> Vec<u8> {
    (0..len).rev().map(|i| x.get(i / 8).map_or(0, |limb| (limb >> (8 * (i % 8))) as u8)).collect()
}

/// A big-endian number without its leading zero bytes.
pub(crate) fn strip(bytes: &[u8]) -> &[u8] {
    let zeros = bytes.iter().take_while(|b| **b == 0).count();
    &bytes[zeros..]
}

/// The number of bits of a big-endian number.
pub(crate) fn bit_len(bytes: &[u8]) -> usize {
    let bytes = strip(bytes);
    bytes.first().map_or(0, |b| bytes.len() * 8 - b.leading_zeros() as usize)
}

pub(crate) fn is_zero(x: &[u64]) -> bool {
    x.iter().all(|limb| *limb == 0)
}

/// `a < b`, for two numbers of one length.
pub(crate) fn less(a: &[u64], b: &[u64]) -> bool {
    a.iter().rev().lt(b.iter().rev())
}

/// Subtracts `n` from the number `x` with the extra high limb `high`, if the result is not negative. The number is
/// less than `2 * n`.
fn reduce(x: &mut [u64], high: u64, n: &[u64]) {
    let mut borrow = 0;
    for (a, b) in x.iter().zip(n) {
        borrow = u128::from(*a).wrapping_sub(u128::from(*b) + borrow) >> 127;
    }
    let take = u64::from(u128::from(high) >= borrow).wrapping_neg();
    let mut borrow = 0;
    for (a, b) in x.iter_mut().zip(n) {
        let t = u128::from(*a).wrapping_sub(u128::from(*b & take) + borrow);
        *a = t as u64;
        borrow = t >> 127;
    }
}

/// An odd modulus `n` with the values of the Montgomery form: a number `x` is `x * R mod n`, and `R` is 2 to the
/// power of 64 for each limb.
pub(crate) struct Modulus {
    pub(crate) n: Num,
    /// `-1 / n` modulo 2^64.
    inverse: u64,
    /// 1 in Montgomery form, and `R` in Montgomery form.
    pub(crate) one: Num,
    r: Num,
}

impl Modulus {
    /// `n` is odd, its highest limb is not 0, and it is more than 1.
    pub(crate) fn new(n: Num) -> Modulus {
        // The inverse modulo 2^64 with the method of Newton. Each step doubles the number of correct bits.
        let mut inverse = 1u64;
        for _ in 0..6 {
            inverse = inverse.wrapping_mul(2u64.wrapping_sub(n[0].wrapping_mul(inverse)));
        }
        let mut m = Modulus { inverse: inverse.wrapping_neg(), one: Vec::new(), r: Vec::new(), n };
        let limbs = m.n.len();
        // 2 to the power `bits - 1` is less than n. Double it until it is R.
        let top = m.n[limbs - 1].leading_zeros() as usize;
        let mut x = vec![0; limbs];
        x[limbs - 1] = 1 << (63 - top);
        for _ in 0..=top {
            x = m.add(&x, &x);
        }
        m.one = x;
        // 2 to the power `64 * limbs` in Montgomery form is R in Montgomery form.
        let mut r = m.one.clone();
        let exponent = 64 * limbs;
        for bit in (0..usize::BITS - exponent.leading_zeros()).rev() {
            r = m.mul(&r, &r);
            if exponent >> bit & 1 == 1 {
                r = m.add(&r, &r);
            }
        }
        m.r = r;
        m
    }

    /// `a * b / R mod n`.
    pub(crate) fn mul(&self, a: &[u64], b: &[u64]) -> Num {
        let limbs = self.n.len();
        let mut t = vec![0u64; limbs + 1];
        for y in b {
            let mut carry = 0u128;
            for (limb, x) in t.iter_mut().zip(a) {
                carry += u128::from(*limb) + u128::from(*x) * u128::from(*y);
                *limb = carry as u64;
                carry >>= 64;
            }
            let high = u128::from(t[limbs]) + carry;
            // Add the multiple of n that makes the lowest limb 0, and remove this limb.
            let q = t[0].wrapping_mul(self.inverse);
            let mut carry = (u128::from(t[0]) + u128::from(q) * u128::from(self.n[0])) >> 64;
            for i in 1..limbs {
                carry += u128::from(t[i]) + u128::from(q) * u128::from(self.n[i]);
                t[i - 1] = carry as u64;
                carry >>= 64;
            }
            carry += high;
            t[limbs - 1] = carry as u64;
            t[limbs] = (carry >> 64) as u64;
        }
        let high = t.pop().unwrap_or(0);
        reduce(&mut t, high, &self.n);
        t
    }

    pub(crate) fn add(&self, a: &[u64], b: &[u64]) -> Num {
        let mut carry = 0u128;
        let mut out: Num = a.iter().zip(b).map(|(x, y)| {
            carry += u128::from(*x) + u128::from(*y);
            let limb = carry as u64;
            carry >>= 64;
            limb
        }).collect();
        reduce(&mut out, carry as u64, &self.n);
        out
    }

    pub(crate) fn sub(&self, a: &[u64], b: &[u64]) -> Num {
        // n - b is in the range 1 to n, and the sum is less than 2 * n.
        let mut borrow = 0u128;
        let minus: Num = self.n.iter().zip(b).map(|(x, y)| {
            let t = u128::from(*x).wrapping_sub(u128::from(*y) + borrow);
            borrow = t >> 127;
            t as u64
        }).collect();
        self.add(a, &minus)
    }

    /// `x` in Montgomery form. `x` is less than n.
    pub(crate) fn enter(&self, x: &[u64]) -> Num {
        self.mul(x, &self.r)
    }

    pub(crate) fn leave(&self, x: &[u64]) -> Num {
        let mut one = vec![0; self.n.len()];
        one[0] = 1;
        self.mul(x, &one)
    }

    /// `x` to the power `exponent`. `x` and the result are in Montgomery form. The exponent is public.
    pub(crate) fn pow(&self, x: &[u64], exponent: &[u64]) -> Num {
        let mut out = self.one.clone();
        let mut started = false;
        for bit in (0..exponent.len() * 64).rev() {
            if started {
                out = self.mul(&out, &out);
            }
            if exponent[bit / 64] >> (bit % 64) & 1 == 1 {
                out = self.mul(&out, x);
                started = true;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arithmetic_is_correct_for_small_numbers() {
        // One limb: compare with the arithmetic of 128 bits.
        for n in [3u64, 5, 255, 65537, 0xFFFF_FFFF_FFFF_FFC5, 0x8000_0000_0000_0001] {
            let m = Modulus::new(vec![n]);
            for a in [0, 1, 2, n / 2, n - 1].map(|a| a % n) {
                for b in [0, 1, 2, n / 3, n - 1].map(|b| b % n) {
                    let (x, y) = (m.enter(&[a]), m.enter(&[b]));
                    let wide = |v: u128| vec![(v % u128::from(n)) as u64];
                    assert_eq!(m.leave(&m.mul(&x, &y)), wide(u128::from(a) * u128::from(b)), "{a} * {b} mod {n}");
                    assert_eq!(m.leave(&m.add(&x, &y)), wide(u128::from(a) + u128::from(b)));
                    assert_eq!(m.leave(&m.sub(&x, &y)), wide(u128::from(a) + u128::from(n) - u128::from(b)));
                }
            }
        }
    }

    #[test]
    fn the_theorem_of_fermat_is_true_for_a_prime_of_many_limbs() {
        // 2^521 - 1 is a prime: the highest limb has only 9 bits.
        let mut p = vec![u64::MAX; 9];
        p[8] = (1 << 9) - 1;
        let m = Modulus::new(p.clone());
        let x = m.enter(&from_bytes(&[0x5A; 60], 9).unwrap());
        let mut exponent = p;
        exponent[0] -= 1;
        assert_eq!(m.pow(&x, &exponent), m.one);
        exponent[0] -= 1;
        assert_eq!(m.mul(&m.pow(&x, &exponent), &x), m.one);
    }

    #[test]
    fn the_bytes_of_a_number_come_back() {
        let bytes: Vec<u8> = (0..20).collect();
        let x = from_bytes(&bytes, 3).unwrap();
        assert_eq!(to_bytes(&x, 20), bytes);
        assert_eq!(to_bytes(&x, 30)[10..], bytes);
        assert_eq!(bit_len(&bytes), 18 * 8 + 1);
        assert_eq!(bit_len(&[0, 0]), 0);
        assert!(from_bytes(&bytes, 2).is_none());
        assert!(less(&[5, 1], &[0, 2]) && !less(&[5, 1], &[5, 1]) && !less(&[0, 2], &[5, 1]));
    }
}
