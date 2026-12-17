//! The instructions of the fixed-width vectors (`v128`) and the relaxed ones.
//!
//! A vector is a `u128`: lane 0 is in the low bits. The numbers of the operations are the opcodes after the byte
//! `0xfd`. A relaxed instruction gives the result of the instruction that is not relaxed, if there is one.

use super::interp::{max32, max64, min32, min64, quiet32, quiet64};

macro_rules! lanes {
    ($($get:ident $put:ident $t:ty, $u:ty, $n:literal;)*) => {$(
        #[inline(always)]
        fn $get(v: u128) -> [$t; $n] {
            std::array::from_fn(|i| (v >> (i * 128 / $n)) as $u as $t)
        }
        #[inline(always)]
        fn $put(v: [$t; $n]) -> u128 {
            v.iter().rev().fold(0, |all, x| all.wrapping_shl(128 / $n) | *x as $u as u128)
        }
    )*};
}

lanes! {
    i8s from_i8s i8, u8, 16;
    u8s from_u8s u8, u8, 16;
    i16s from_i16s i16, u16, 8;
    u16s from_u16s u16, u16, 8;
    i32s from_i32s i32, u32, 4;
    u32s from_u32s u32, u32, 4;
    i64s from_i64s i64, u64, 2;
    u64s from_u64s u64, u64, 2;
}

fn f32s(v: u128) -> [f32; 4] {
    u32s(v).map(f32::from_bits)
}

fn from_f32s(v: [f32; 4]) -> u128 {
    from_u32s(v.map(f32::to_bits))
}

fn f64s(v: u128) -> [f64; 2] {
    u64s(v).map(f64::from_bits)
}

fn from_f64s(v: [f64; 2]) -> u128 {
    from_u64s(v.map(f64::to_bits))
}

fn zip<T: Copy, U, const N: usize>(a: [T; N], b: [T; N], f: impl Fn(T, T) -> U) -> [U; N] {
    std::array::from_fn(|i| f(a[i], b[i]))
}

/// `N` lanes of `v`, from the lane `from`.
fn part<T: Copy, const M: usize, const N: usize>(v: [T; M], from: usize) -> [T; N] {
    std::array::from_fn(|i| v[(from + i) % M])
}

/// The sums of two neighbors.
fn pairs<T: Copy, const M: usize, const N: usize>(v: [T; M], add: impl Fn(T, T) -> T) -> [T; N] {
    std::array::from_fn(|i| add(v[2 * i % M], v[(2 * i + 1) % M]))
}

/// Two vectors of `N` lanes as one list.
fn join<T: Copy, const N: usize, const M: usize>(a: [T; N], b: [T; N]) -> [T; M] {
    std::array::from_fn(|i| if i < N { a[i] } else { b[(i - N) % N] })
}

/// A vector whose lane `lane` of `bits` bits has the low bits of `x`.
fn replace(v: u128, bits: u32, lane: u8, x: u128) -> u128 {
    let at = (bits * lane as u32) & 127;
    let mask = ((1u128 << bits) - 1) << at;
    v & !mask | x << at & mask
}

fn splat(bits: u32, x: u128) -> u128 {
    (0..128 / bits).fold(0, |v, lane| replace(v, bits, lane as u8, x))
}

/// The low `N` bytes at an address.
fn read<const N: usize>(mem: &[u8], at: u64) -> Option<u128> {
    let bytes = mem.get(usize::try_from(at).ok()?..)?.first_chunk::<N>()?;
    Some(bytes.iter().rev().fold(0, |v, b| v << 8 | *b as u128))
}

fn write<const N: usize>(mem: &mut [u8], at: u64, v: u128) -> Option<()> {
    *mem.get_mut(usize::try_from(at).ok()?..)?.first_chunk_mut::<N>()? = *v.to_le_bytes().first_chunk::<N>()?;
    Some(())
}

/// The vector that a load gives. `old` is the vector for the load of one lane. `None` if the bytes are not in `mem`.
pub fn load(op: u8, lane: u8, mem: &[u8], at: u64, old: impl Fn() -> u128) -> Option<u128> {
    Some(match op {
        0 => read::<16>(mem, at)?,
        1 => from_i16s(part(i8s(read::<8>(mem, at)?).map(i16::from), 0)),
        2 => from_u16s(part(u8s(read::<8>(mem, at)?).map(u16::from), 0)),
        3 => from_i32s(part(i16s(read::<8>(mem, at)?).map(i32::from), 0)),
        4 => from_u32s(part(u16s(read::<8>(mem, at)?).map(u32::from), 0)),
        5 => from_i64s(part(i32s(read::<8>(mem, at)?).map(i64::from), 0)),
        6 => from_u64s(part(u32s(read::<8>(mem, at)?).map(u64::from), 0)),
        7 => splat(8, read::<1>(mem, at)?),
        8 => splat(16, read::<2>(mem, at)?),
        9 => splat(32, read::<4>(mem, at)?),
        10 => splat(64, read::<8>(mem, at)?),
        84 => replace(old(), 8, lane, read::<1>(mem, at)?),
        85 => replace(old(), 16, lane, read::<2>(mem, at)?),
        86 => replace(old(), 32, lane, read::<4>(mem, at)?),
        87 => replace(old(), 64, lane, read::<8>(mem, at)?),
        92 => read::<4>(mem, at)?,
        93 => read::<8>(mem, at)?,
        _ => return None,
    })
}

/// Store a vector or one lane. `None` if the bytes are not in `mem`.
pub fn store(op: u8, lane: u8, mem: &mut [u8], at: u64, v: u128) -> Option<()> {
    let lane = |bits: u32| v >> ((bits * lane as u32) & 127);
    match op {
        11 => write::<16>(mem, at, v),
        88 => write::<1>(mem, at, lane(8)),
        89 => write::<2>(mem, at, lane(16)),
        90 => write::<4>(mem, at, lane(32)),
        91 => write::<8>(mem, at, lane(64)),
        _ => None,
    }
}

/// `i8x16.shuffle`.
pub fn shuffle(a: u128, b: u128, lanes: u128) -> u128 {
    let all: [u8; 32] = join(u8s(a), u8s(b));
    from_u8s(u8s(lanes).map(|l| all[l as usize & 31]))
}

/// The operations that give a number: one lane, `any_true`, `all_true`, and `bitmask`.
pub fn scalar(op: u16, lane: u8, a: u128) -> u64 {
    let lane = lane as usize;
    // The highest bit of each lane.
    let mask = |bits: usize| (0..128 / bits).fold(0, |m, i| m | (a >> (i * bits + bits - 1) & 1) << i) as u64;
    match op {
        21 => i8s(a)[lane & 15] as i32 as u32 as u64,
        22 => u8s(a)[lane & 15] as u64,
        24 => i16s(a)[lane & 7] as i32 as u32 as u64,
        25 => u16s(a)[lane & 7] as u64,
        27 | 31 => u32s(a)[lane & 3] as u64,
        29 | 33 => u64s(a)[lane & 1],
        83 => (a != 0) as u64,
        99 => u8s(a).iter().all(|x| *x != 0) as u64,
        131 => u16s(a).iter().all(|x| *x != 0) as u64,
        163 => u32s(a).iter().all(|x| *x != 0) as u64,
        195 => u64s(a).iter().all(|x| *x != 0) as u64,
        100 => mask(8),
        132 => mask(16),
        164 => mask(32),
        196 => mask(64),
        _ => 0,
    }
}

fn q15(a: i16, b: i16) -> i16 {
    ((a as i32 * b as i32 + 0x4000) >> 15).min(i16::MAX as i32) as i16
}

/// The sums of two products of the signed bytes, in 16 bits.
fn dot8(a: u128, b: u128) -> [i16; 8] {
    pairs(zip(i8s(a), i8s(b), |x, y| x as i16 * y as i16), i16::wrapping_add)
}

/// The operations that give a vector. A number operand is in the low bits of `a` (a splat) or of `b` (a new lane, the
/// count of a shift).
pub fn vector(op: u16, lane: u8, a: u128, b: u128, c: u128) -> u128 {
    // A comparison gives a lane of ones or of zeros.
    macro_rules! test {
        ($get:ident, $put:ident, $t:ty, $op:tt) => {
            $put(zip($get(a), $get(b), |x, y| if x $op y { -1 } else { 0 as $t }))
        };
    }
    macro_rules! each {
        ($get:ident, $put:ident, $f:expr) => {
            $put($get(a).map($f))
        };
    }
    macro_rules! both {
        ($get:ident, $put:ident, $f:expr) => {
            $put(zip($get(a), $get(b), $f))
        };
    }
    // The lanes from `$from` with a larger type.
    macro_rules! wide {
        ($v:expr, $get:ident, $t:ty, $from:literal) => {
            part($get($v).map(<$t>::from), $from)
        };
    }
    macro_rules! product {
        ($get:ident, $put:ident, $t:ty, $from:literal) => {
            $put(zip(wide!(a, $get, $t, $from), wide!(b, $get, $t, $from), <$t>::wrapping_mul))
        };
    }
    let n = b as u32;
    match op {
        14 | 0x100 => {
            let from = u8s(a);
            from_u8s(u8s(b).map(|i| if i < 16 { from[i as usize] } else { 0 }))
        }
        15 => splat(8, a),
        16 => splat(16, a),
        17 | 19 => splat(32, a),
        18 | 20 => splat(64, a),
        23 => replace(a, 8, lane, b),
        26 => replace(a, 16, lane, b),
        28 | 32 => replace(a, 32, lane, b),
        30 | 34 => replace(a, 64, lane, b),

        35 => test!(i8s, from_i8s, i8, ==),
        36 => test!(i8s, from_i8s, i8, !=),
        37 => test!(i8s, from_i8s, i8, <),
        38 => test!(u8s, from_i8s, i8, <),
        39 => test!(i8s, from_i8s, i8, >),
        40 => test!(u8s, from_i8s, i8, >),
        41 => test!(i8s, from_i8s, i8, <=),
        42 => test!(u8s, from_i8s, i8, <=),
        43 => test!(i8s, from_i8s, i8, >=),
        44 => test!(u8s, from_i8s, i8, >=),
        45 => test!(i16s, from_i16s, i16, ==),
        46 => test!(i16s, from_i16s, i16, !=),
        47 => test!(i16s, from_i16s, i16, <),
        48 => test!(u16s, from_i16s, i16, <),
        49 => test!(i16s, from_i16s, i16, >),
        50 => test!(u16s, from_i16s, i16, >),
        51 => test!(i16s, from_i16s, i16, <=),
        52 => test!(u16s, from_i16s, i16, <=),
        53 => test!(i16s, from_i16s, i16, >=),
        54 => test!(u16s, from_i16s, i16, >=),
        55 => test!(i32s, from_i32s, i32, ==),
        56 => test!(i32s, from_i32s, i32, !=),
        57 => test!(i32s, from_i32s, i32, <),
        58 => test!(u32s, from_i32s, i32, <),
        59 => test!(i32s, from_i32s, i32, >),
        60 => test!(u32s, from_i32s, i32, >),
        61 => test!(i32s, from_i32s, i32, <=),
        62 => test!(u32s, from_i32s, i32, <=),
        63 => test!(i32s, from_i32s, i32, >=),
        64 => test!(u32s, from_i32s, i32, >=),
        65 => test!(f32s, from_i32s, i32, ==),
        66 => test!(f32s, from_i32s, i32, !=),
        67 => test!(f32s, from_i32s, i32, <),
        68 => test!(f32s, from_i32s, i32, >),
        69 => test!(f32s, from_i32s, i32, <=),
        70 => test!(f32s, from_i32s, i32, >=),
        71 => test!(f64s, from_i64s, i64, ==),
        72 => test!(f64s, from_i64s, i64, !=),
        73 => test!(f64s, from_i64s, i64, <),
        74 => test!(f64s, from_i64s, i64, >),
        75 => test!(f64s, from_i64s, i64, <=),
        76 => test!(f64s, from_i64s, i64, >=),
        214 => test!(i64s, from_i64s, i64, ==),
        215 => test!(i64s, from_i64s, i64, !=),
        216 => test!(i64s, from_i64s, i64, <),
        217 => test!(i64s, from_i64s, i64, >),
        218 => test!(i64s, from_i64s, i64, <=),
        219 => test!(i64s, from_i64s, i64, >=),

        77 => !a,
        78 => a & b,
        79 => a & !b,
        80 => a | b,
        81 => a ^ b,
        82 | 0x109..=0x10c => a & c | b & !c,

        94 => {
            let v = f64s(a).map(|x| x as f32);
            from_f32s([v[0], v[1], 0.0, 0.0])
        }
        95 => from_f64s(wide!(a, f32s, f64, 0)),

        96 => each!(i8s, from_i8s, i8::wrapping_abs),
        97 => each!(i8s, from_i8s, i8::wrapping_neg),
        98 => each!(u8s, from_u8s, |x| x.count_ones() as u8),
        101 => from_i8s(join::<i16, 8, 16>(i16s(a), i16s(b)).map(|x| x.clamp(-128, 127) as i8)),
        102 => from_u8s(join::<i16, 8, 16>(i16s(a), i16s(b)).map(|x| x.clamp(0, 255) as u8)),
        107 => each!(u8s, from_u8s, |x| x << (n & 7)),
        108 => each!(i8s, from_i8s, |x| x >> (n & 7)),
        109 => each!(u8s, from_u8s, |x| x >> (n & 7)),
        110 => both!(u8s, from_u8s, u8::wrapping_add),
        111 => both!(i8s, from_i8s, i8::saturating_add),
        112 => both!(u8s, from_u8s, u8::saturating_add),
        113 => both!(u8s, from_u8s, u8::wrapping_sub),
        114 => both!(i8s, from_i8s, i8::saturating_sub),
        115 => both!(u8s, from_u8s, u8::saturating_sub),
        118 => both!(i8s, from_i8s, i8::min),
        119 => both!(u8s, from_u8s, u8::min),
        120 => both!(i8s, from_i8s, i8::max),
        121 => both!(u8s, from_u8s, u8::max),
        123 => both!(u8s, from_u8s, |x, y| (x as u16 + y as u16).div_ceil(2) as u8),

        124 => from_i16s(pairs(i8s(a).map(i16::from), i16::wrapping_add)),
        125 => from_u16s(pairs(u8s(a).map(u16::from), u16::wrapping_add)),
        126 => from_i32s(pairs(i16s(a).map(i32::from), i32::wrapping_add)),
        127 => from_u32s(pairs(u16s(a).map(u32::from), u32::wrapping_add)),

        128 => each!(i16s, from_i16s, i16::wrapping_abs),
        129 => each!(i16s, from_i16s, i16::wrapping_neg),
        130 | 0x111 => both!(i16s, from_i16s, q15),
        133 => from_i16s(join::<i32, 4, 8>(i32s(a), i32s(b)).map(|x| x.clamp(-32768, 32767) as i16)),
        134 => from_u16s(join::<i32, 4, 8>(i32s(a), i32s(b)).map(|x| x.clamp(0, 65535) as u16)),
        135 => from_i16s(wide!(a, i8s, i16, 0)),
        136 => from_i16s(wide!(a, i8s, i16, 8)),
        137 => from_u16s(wide!(a, u8s, u16, 0)),
        138 => from_u16s(wide!(a, u8s, u16, 8)),
        139 => each!(u16s, from_u16s, |x| x << (n & 15)),
        140 => each!(i16s, from_i16s, |x| x >> (n & 15)),
        141 => each!(u16s, from_u16s, |x| x >> (n & 15)),
        142 => both!(u16s, from_u16s, u16::wrapping_add),
        143 => both!(i16s, from_i16s, i16::saturating_add),
        144 => both!(u16s, from_u16s, u16::saturating_add),
        145 => both!(u16s, from_u16s, u16::wrapping_sub),
        146 => both!(i16s, from_i16s, i16::saturating_sub),
        147 => both!(u16s, from_u16s, u16::saturating_sub),
        149 => both!(u16s, from_u16s, u16::wrapping_mul),
        150 => both!(i16s, from_i16s, i16::min),
        151 => both!(u16s, from_u16s, u16::min),
        152 => both!(i16s, from_i16s, i16::max),
        153 => both!(u16s, from_u16s, u16::max),
        155 => both!(u16s, from_u16s, |x, y| (x as u32 + y as u32).div_ceil(2) as u16),
        156 => product!(i8s, from_i16s, i16, 0),
        157 => product!(i8s, from_i16s, i16, 8),
        158 => product!(u8s, from_u16s, u16, 0),
        159 => product!(u8s, from_u16s, u16, 8),

        160 => each!(i32s, from_i32s, i32::wrapping_abs),
        161 => each!(i32s, from_i32s, i32::wrapping_neg),
        167 => from_i32s(wide!(a, i16s, i32, 0)),
        168 => from_i32s(wide!(a, i16s, i32, 4)),
        169 => from_u32s(wide!(a, u16s, u32, 0)),
        170 => from_u32s(wide!(a, u16s, u32, 4)),
        171 => each!(u32s, from_u32s, |x| x << (n & 31)),
        172 => each!(i32s, from_i32s, |x| x >> (n & 31)),
        173 => each!(u32s, from_u32s, |x| x >> (n & 31)),
        174 => both!(u32s, from_u32s, u32::wrapping_add),
        177 => both!(u32s, from_u32s, u32::wrapping_sub),
        181 => both!(u32s, from_u32s, u32::wrapping_mul),
        182 => both!(i32s, from_i32s, i32::min),
        183 => both!(u32s, from_u32s, u32::min),
        184 => both!(i32s, from_i32s, i32::max),
        185 => both!(u32s, from_u32s, u32::max),
        186 => from_i32s(pairs(zip(i16s(a), i16s(b), |x, y| x as i32 * y as i32), i32::wrapping_add)),
        188 => product!(i16s, from_i32s, i32, 0),
        189 => product!(i16s, from_i32s, i32, 4),
        190 => product!(u16s, from_u32s, u32, 0),
        191 => product!(u16s, from_u32s, u32, 4),

        192 => each!(i64s, from_i64s, i64::wrapping_abs),
        193 => each!(i64s, from_i64s, i64::wrapping_neg),
        199 => from_i64s(wide!(a, i32s, i64, 0)),
        200 => from_i64s(wide!(a, i32s, i64, 2)),
        201 => from_u64s(wide!(a, u32s, u64, 0)),
        202 => from_u64s(wide!(a, u32s, u64, 2)),
        203 => each!(u64s, from_u64s, |x| x << (n & 63)),
        204 => each!(i64s, from_i64s, |x| x >> (n & 63)),
        205 => each!(u64s, from_u64s, |x| x >> (n & 63)),
        206 => both!(u64s, from_u64s, u64::wrapping_add),
        209 => both!(u64s, from_u64s, u64::wrapping_sub),
        213 => both!(u64s, from_u64s, u64::wrapping_mul),
        220 => product!(i32s, from_i64s, i64, 0),
        221 => product!(i32s, from_i64s, i64, 2),
        222 => product!(u32s, from_u64s, u64, 0),
        223 => product!(u32s, from_u64s, u64, 2),

        103 => each!(f32s, from_f32s, |x| quiet32(x, f32::ceil)),
        104 => each!(f32s, from_f32s, |x| quiet32(x, f32::floor)),
        105 => each!(f32s, from_f32s, |x| quiet32(x, f32::trunc)),
        106 => each!(f32s, from_f32s, |x| quiet32(x, f32::round_ties_even)),
        // The operations on the sign do not change a NaN.
        224 => each!(u32s, from_u32s, |x| x & 0x7fff_ffff),
        225 => each!(u32s, from_u32s, |x| x ^ 0x8000_0000),
        227 => each!(f32s, from_f32s, f32::sqrt),
        228 => both!(f32s, from_f32s, |x, y| x + y),
        229 => both!(f32s, from_f32s, |x, y| x - y),
        230 => both!(f32s, from_f32s, |x, y| x * y),
        231 => both!(f32s, from_f32s, |x, y| x / y),
        232 | 0x10d => both!(f32s, from_f32s, min32),
        233 | 0x10e => both!(f32s, from_f32s, max32),
        234 => both!(f32s, from_f32s, |x, y| if y < x { y } else { x }),
        235 => both!(f32s, from_f32s, |x, y| if x < y { y } else { x }),

        116 => each!(f64s, from_f64s, |x| quiet64(x, f64::ceil)),
        117 => each!(f64s, from_f64s, |x| quiet64(x, f64::floor)),
        122 => each!(f64s, from_f64s, |x| quiet64(x, f64::trunc)),
        148 => each!(f64s, from_f64s, |x| quiet64(x, f64::round_ties_even)),
        236 => each!(u64s, from_u64s, |x| x & (u64::MAX >> 1)),
        237 => each!(u64s, from_u64s, |x| x ^ 1 << 63),
        239 => each!(f64s, from_f64s, f64::sqrt),
        240 => both!(f64s, from_f64s, |x, y| x + y),
        241 => both!(f64s, from_f64s, |x, y| x - y),
        242 => both!(f64s, from_f64s, |x, y| x * y),
        243 => both!(f64s, from_f64s, |x, y| x / y),
        244 | 0x10f => both!(f64s, from_f64s, min64),
        245 | 0x110 => both!(f64s, from_f64s, max64),
        246 => both!(f64s, from_f64s, |x, y| if y < x { y } else { x }),
        247 => both!(f64s, from_f64s, |x, y| if x < y { y } else { x }),

        248 | 0x101 => from_i32s(f32s(a).map(|x| x as i32)),
        249 | 0x102 => from_u32s(f32s(a).map(|x| x as u32)),
        250 => from_f32s(i32s(a).map(|x| x as f32)),
        251 => from_f32s(u32s(a).map(|x| x as f32)),
        252 | 0x103 => from_i32s(join(f64s(a).map(|x| x as i32), [0; 2])),
        253 | 0x104 => from_u32s(join(f64s(a).map(|x| x as u32), [0; 2])),
        254 => from_f64s(wide!(a, i32s, f64, 0)),
        255 => from_f64s(wide!(a, u32s, f64, 0)),

        // Two roundings, as a processor without a fused operation does it.
        0x105 => from_f32s(std::array::from_fn(|i| f32s(a)[i] * f32s(b)[i] + f32s(c)[i])),
        0x106 => from_f32s(std::array::from_fn(|i| -(f32s(a)[i] * f32s(b)[i]) + f32s(c)[i])),
        0x107 => from_f64s(std::array::from_fn(|i| f64s(a)[i] * f64s(b)[i] + f64s(c)[i])),
        0x108 => from_f64s(std::array::from_fn(|i| -(f64s(a)[i] * f64s(b)[i]) + f64s(c)[i])),
        0x112 => from_i16s(dot8(a, b)),
        0x113 => {
            let sums: [i32; 4] = pairs(dot8(a, b).map(i32::from), i32::wrapping_add);
            from_i32s(zip(sums, i32s(c), i32::wrapping_add))
        }
        _ => 0,
    }
}
