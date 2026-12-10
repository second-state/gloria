//! Number and Math.

use super::arg;
use crate::bigint::BigInt;
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::numconv;
use crate::value::*;

fn number_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    let n = if args.is_empty() {
        0.0
    } else {
        let prim = vm.to_numeric(args[0])?;
        match prim.as_num() {
            Some(n) => n,
            None => vm.big(prim).to_f64(),
        }
    };
    if nt.is_undefined() {
        return Ok(Value::num(n));
    }
    Ok(Value::obj(vm.create_from_ctor(nt, vm.realm.number_proto, ObjectKind::Number(n))?))
}

fn this_number(vm: &mut Vm, this: Value) -> JsResult<f64> {
    if let Some(n) = this.as_num() {
        return Ok(n);
    }
    if let Some(ObjectKind::Number(n)) = this.as_obj().map(|o| &vm.heap.obj(o).kind) {
        return Ok(*n);
    }
    vm.type_err("Number.prototype method called on incompatible receiver")
}

fn number_to_string(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let n = this_number(vm, this)?;
    let radix = if arg(args, 0).is_undefined() { 10.0 } else { vm.to_integer(arg(args, 0))? };
    if !(2.0..=36.0).contains(&radix) {
        return vm.range_err("toString() radix must be between 2 and 36");
    }
    let s = if radix == 10.0 { numconv::number_to_string(n) } else { numconv::number_to_radix(n, radix as u32) };
    Ok(vm.str(&s))
}

fn number_to_locale_string(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let n = this_number(vm, this)?;
    crate::builtins::intl::numberformat::to_locale_string(vm, Value::num(n), args)
}

fn number_value_of(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::num(this_number(vm, this)?))
}

/// The exact decimal digits of a finite number `x >= 0`. The value is `0.d1d2d3... * 10^exp`. The first digit is not zero.
/// Zero gives no digits.
fn exact_digits(x: f64) -> (Vec<u8>, i32) {
    // A binary64 number has at most 1074 digits after the decimal point. Rust prints them all exactly.
    let s = format!("{x:.1074}");
    let (int, frac) = s.split_once('.').unwrap_or((&s, ""));
    let mut digits: Vec<u8> = int.bytes().chain(frac.bytes()).map(|b| b - b'0').collect();
    let lead = digits.iter().take_while(|d| **d == 0).count();
    digits.drain(..lead);
    while digits.last() == Some(&0) {
        digits.pop();
    }
    (digits, int.len() as i32 - lead as i32)
}

/// Keep the first `n` digits. A tie rounds away from zero: the specification selects the larger of the two candidates.
fn round_digits(mut digits: Vec<u8>, exp: &mut i32, n: usize) -> Vec<u8> {
    let up = digits.get(n).is_some_and(|d| *d >= 5);
    digits.resize(n, 0);
    if up {
        for i in (0..n).rev() {
            if digits[i] < 9 {
                digits[i] += 1;
                return digits;
            }
            digits[i] = 0;
        }
        // All digits were 9: the value is now a 1 with one more digit before the point.
        digits.insert(0, 1);
        digits.truncate(n.max(1));
        *exp += 1;
    }
    digits
}

fn digit_text(digits: &[u8]) -> String {
    digits.iter().map(|d| (b'0' + d) as char).collect()
}

/// Exponential notation: `d.ddde+N`. `exp` is the exponent of the `0.ddd` form.
fn exponential(digits: &[u8], exp: i32) -> String {
    let e = exp - 1;
    let mut s = digit_text(&digits[..1]);
    if digits.len() > 1 {
        s.push('.');
        s.push_str(&digit_text(&digits[1..]));
    }
    format!("{s}e{}{}", if e < 0 { '-' } else { '+' }, e.abs())
}

/// Fixed notation of `0.ddd * 10^exp` with all the digits.
fn fixed(digits: &[u8], exp: i32) -> String {
    let text = digit_text(digits);
    if exp <= 0 {
        return format!("0.{}{text}", "0".repeat(-exp as usize));
    }
    let exp = exp as usize;
    if exp >= text.len() {
        return format!("{text}{}", "0".repeat(exp - text.len()));
    }
    format!("{}.{}", &text[..exp], &text[exp..])
}

fn number_to_fixed(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let n = this_number(vm, this)?;
    let f = vm.to_integer(arg(args, 0))?;
    if !(0.0..=100.0).contains(&f) {
        return vm.range_err("toFixed() digits argument must be between 0 and 100");
    }
    if !n.is_finite() || n.abs() >= 1e21 {
        return Ok(vm.str(&numconv::number_to_string(n)));
    }
    let f = f as i32;
    let (digits, mut exp) = exact_digits(n.abs());
    // Keep the digits before the point and `f` digits after it.
    let keep = exp + f;
    let digits = if keep < 0 { Vec::new() } else { round_digits(digits, &mut exp, keep as usize) };
    let mut s = if digits.iter().all(|d| *d == 0) {
        "0".to_string()
    } else {
        // After a carry the list can have one more digit than `keep`. The point stays at `exp`.
        let int_len = exp.max(0) as usize;
        let mut all = vec![0u8; (-exp).max(0) as usize];
        all.extend_from_slice(&digits);
        all.resize(int_len + f as usize, 0);
        let int = if int_len == 0 { "0".to_string() } else { digit_text(&all[..int_len]) };
        let frac = digit_text(&all[int_len..]);
        if frac.is_empty() {
            int
        } else {
            format!("{int}.{frac}")
        }
    };
    if s == "0" && f > 0 {
        s = format!("0.{}", "0".repeat(f as usize));
    }
    if n < 0.0 {
        s.insert(0, '-');
    }
    Ok(vm.str(&s))
}

fn number_to_exponential(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let n = this_number(vm, this)?;
    let f = vm.to_integer(arg(args, 0))?;
    if !n.is_finite() {
        return Ok(vm.str(&numconv::number_to_string(n)));
    }
    if !(0.0..=100.0).contains(&f) {
        return vm.range_err("toExponential() argument must be between 0 and 100");
    }
    let x = n.abs();
    let (digits, exp) = if x == 0.0 {
        (vec![0u8; if arg(args, 0).is_undefined() { 1 } else { f as usize + 1 }], 1)
    } else if arg(args, 0).is_undefined() {
        // As many digits as necessary: the shortest digits that read back as the same number.
        let s = format!("{x:e}");
        let (mantissa, e) = s.split_once('e').unwrap_or((&s, "0"));
        let digits: Vec<u8> = mantissa.bytes().filter(|b| b.is_ascii_digit()).map(|b| b - b'0').collect();
        (digits, e.parse::<i32>().unwrap_or(0) + 1)
    } else {
        let (digits, mut exp) = exact_digits(x);
        let digits = round_digits(digits, &mut exp, f as usize + 1);
        (digits, exp)
    };
    let s = exponential(&digits, exp);
    Ok(vm.str(&if n < 0.0 { format!("-{s}") } else { s }))
}

fn number_to_precision(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let n = this_number(vm, this)?;
    if arg(args, 0).is_undefined() {
        return Ok(vm.str(&numconv::number_to_string(n)));
    }
    let p = vm.to_integer(arg(args, 0))?;
    if !n.is_finite() {
        return Ok(vm.str(&numconv::number_to_string(n)));
    }
    if !(1.0..=100.0).contains(&p) {
        return vm.range_err("toPrecision() argument must be between 1 and 100");
    }
    let p = p as usize;
    let x = n.abs();
    let (digits, exp) = if x == 0.0 {
        (vec![0u8; p], 1)
    } else {
        let (digits, mut exp) = exact_digits(x);
        let digits = round_digits(digits, &mut exp, p);
        (digits, exp)
    };
    // `e` is the exponent of the first digit.
    let e = exp - 1;
    let s = if e < -6 || e >= p as i32 { exponential(&digits, exp) } else { fixed(&digits, exp) };
    Ok(vm.str(&if n < 0.0 { format!("-{s}") } else { s }))
}

fn number_is_nan(_vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    Ok(Value::bool(arg(args, 0).as_num().is_some_and(|n| n.is_nan())))
}
fn number_is_finite(_vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    Ok(Value::bool(arg(args, 0).as_num().is_some_and(|n| n.is_finite())))
}
fn number_is_integer(_vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    Ok(Value::bool(arg(args, 0).as_num().is_some_and(|n| n.is_finite() && n.fract() == 0.0)))
}
fn number_is_safe_integer(_vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    Ok(Value::bool(arg(args, 0).as_num().is_some_and(|n| n.is_finite() && n.fract() == 0.0 && n.abs() <= 9007199254740991.0)))
}

// ---- Math ----

macro_rules! math1 {
    ($name:ident, $f:expr) => {
        fn $name(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
            let x = vm.to_number(arg(args, 0))?;
            let f: fn(f64) -> f64 = $f;
            Ok(Value::num(f(x)))
        }
    };
}

math1!(math_abs, f64::abs);
math1!(math_acos, f64::acos);
math1!(math_acosh, f64::acosh);
math1!(math_asin, f64::asin);
math1!(math_asinh, |x| if x == 0.0 { x } else { x.asinh() });
math1!(math_atan, f64::atan);
math1!(math_atanh, f64::atanh);
math1!(math_cbrt, f64::cbrt);
math1!(math_ceil, f64::ceil);
math1!(math_cos, f64::cos);
math1!(math_cosh, f64::cosh);
math1!(math_exp, f64::exp);
math1!(math_expm1, f64::exp_m1);
math1!(math_floor, f64::floor);
math1!(math_fround, |x| x as f32 as f64);
math1!(math_log, f64::ln);
math1!(math_log1p, f64::ln_1p);
math1!(math_log10, f64::log10);
math1!(math_log2, f64::log2);
math1!(math_sign, |x| if x.is_nan() || x == 0.0 { x } else { x.signum() });
math1!(math_sin, f64::sin);
math1!(math_sinh, f64::sinh);
math1!(math_sqrt, f64::sqrt);
math1!(math_tan, f64::tan);
math1!(math_tanh, f64::tanh);
math1!(math_trunc, f64::trunc);
math1!(math_round, |x| {
    if !x.is_finite() || x.fract() == 0.0 {
        x
    } else if (-0.5..0.0).contains(&x) {
        -0.0
    } else {
        // `x + 0.5` is not exact for a large `x`. The difference from the floor is exact.
        let f = x.floor();
        if x - f >= 0.5 {
            f + 1.0
        } else {
            f
        }
    }
});
math1!(math_f16round, |x| super::arraybuffer::f16_bits_to_f64(super::arraybuffer::f64_to_f16_bits(x)));
math1!(math_clz32, |x| numconv::to_uint32(x).leading_zeros() as f64);

fn math_atan2(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let y = vm.to_number(arg(args, 0))?;
    let x = vm.to_number(arg(args, 1))?;
    Ok(Value::num(y.atan2(x)))
}

fn math_pow(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let x = vm.to_number(arg(args, 0))?;
    let y = vm.to_number(arg(args, 1))?;
    Ok(Value::num(crate::ops::js_pow(x, y)))
}

fn math_imul(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let x = vm.to_int32(arg(args, 0))?;
    let y = vm.to_int32(arg(args, 1))?;
    Ok(Value::int(x.wrapping_mul(y)))
}

fn math_max(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let mut nums = Vec::with_capacity(args.len());
    for a in args {
        nums.push(vm.to_number(*a)?);
    }
    let mut r = f64::NEG_INFINITY;
    for n in nums {
        if n.is_nan() {
            return Ok(Value::NAN);
        }
        if n > r || (n == 0.0 && r == 0.0 && r.is_sign_negative()) {
            r = n;
        }
    }
    Ok(Value::num(r))
}

fn math_min(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let mut nums = Vec::with_capacity(args.len());
    for a in args {
        nums.push(vm.to_number(*a)?);
    }
    let mut r = f64::INFINITY;
    for n in nums {
        if n.is_nan() {
            return Ok(Value::NAN);
        }
        if n < r || (n == 0.0 && r == 0.0 && n.is_sign_negative()) {
            r = n;
        }
    }
    Ok(Value::num(r))
}

fn math_hypot(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let mut nums = Vec::with_capacity(args.len());
    for a in args {
        nums.push(vm.to_number(*a)?);
    }
    if nums.iter().any(|n| n.is_infinite()) {
        return Ok(Value::num(f64::INFINITY));
    }
    if nums.iter().any(|n| n.is_nan()) {
        return Ok(Value::NAN);
    }
    let max = nums.iter().fold(0.0f64, |m, n| m.max(n.abs()));
    if max == 0.0 {
        return Ok(Value::ZERO);
    }
    let sum: f64 = nums.iter().map(|n| (n / max) * (n / max)).sum();
    Ok(Value::num(sum.sqrt() * max))
}

/// The correctly rounded number for `mag * 2^-1074`, where `mag` is not negative.
fn scaled_to_f64(mag: &BigInt) -> f64 {
    let pow2 = |e: i64| f64::from_bits(((e + 1023) as u64) << 52);
    let bits = mag.bit_length();
    if bits <= 53 {
        // An integer below 2^53 times the smallest number is exact.
        return mag.magnitude_u64().unwrap_or(0) as f64 * f64::from_bits(1);
    }
    // Keep 54 bits: 53 bits of the result and one bit for the rounding. The bits below them only say "not zero".
    let k = BigInt::from_u64(bits - 54);
    let top = mag.shr(&k).unwrap_or_else(|_| BigInt::zero());
    let sticky = top.shl(&k).map_or(true, |back| back != *mag);
    let t = top.magnitude_u64().unwrap_or(0);
    let mut m = t >> 1;
    if t & 1 == 1 && (sticky || m & 1 == 1) {
        m += 1;
    }
    // The result is `m * 2^e`. It is a normal number or infinity. Two exact steps keep each factor in range.
    let e = bits as i64 - 54 + 1 - 1074;
    if e < -1022 {
        m as f64 * pow2(e + 100) * pow2(-100)
    } else {
        m as f64 * pow2(e)
    }
}

/// Math.sumPrecise: the sum of the numbers as if the arithmetic had no rounding, then one rounding at the end.
/// Each number is an integer times 2^-1074. A BigInt holds the exact sum of these integers.
fn math_sum_precise(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let items = arg(args, 0);
    if items.is_nullish() {
        return vm.type_err("Math.sumPrecise called on null or undefined");
    }
    let mut sum = BigInt::zero();
    let (mut nan, mut pos_inf, mut neg_inf, mut only_minus_zero) = (false, false, false, true);
    vm.iterate(items, &mut |vm, v| {
        let Some(x) = v.as_num() else { return vm.type_err("Math.sumPrecise: the value is not a number") };
        if x != 0.0 || x.is_sign_positive() {
            only_minus_zero = false;
        }
        if x.is_nan() {
            nan = true;
        } else if x.is_infinite() {
            if x > 0.0 {
                pos_inf = true;
            } else {
                neg_inf = true;
            }
        } else if x != 0.0 {
            let bits = x.to_bits();
            let exp = (bits >> 52) & 0x7ff;
            let frac = bits & ((1 << 52) - 1);
            // A subnormal number has the exponent field 0 and no hidden bit.
            let (mant, shift) = if exp == 0 { (frac, 0) } else { (frac | (1 << 52), exp - 1) };
            let mut term = BigInt::from_u64(mant).shl(&BigInt::from_u64(shift)).unwrap_or_else(|_| BigInt::zero());
            if x < 0.0 {
                term = term.neg();
            }
            if let Ok(s) = sum.add(&term) {
                sum = s;
            }
        }
        Ok(())
    })?;
    Ok(Value::num(if nan || (pos_inf && neg_inf) {
        f64::NAN
    } else if pos_inf {
        f64::INFINITY
    } else if neg_inf {
        f64::NEG_INFINITY
    } else if only_minus_zero {
        -0.0
    } else if sum.is_negative() {
        -scaled_to_f64(&sum.neg())
    } else {
        scaled_to_f64(&sum)
    }))
}

fn math_random(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    // xorshift. The seed comes from the step count. This is enough for tests. It is not for security use.
    let mut x = vm.steps.wrapping_mul(0x9E3779B97F4A7C15) ^ 0x2545F4914F6CDD1D;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    vm.steps += 1;
    Ok(Value::num((x >> 11) as f64 / (1u64 << 53) as f64))
}

pub fn install(vm: &mut Vm) {
    let g = vm.realm.global;
    let proto = vm.realm.number_proto;
    let c = vm.make_ctor("Number", 1, number_ctor, proto);
    for (name, v) in [
        ("MAX_SAFE_INTEGER", 9007199254740991.0),
        ("MIN_SAFE_INTEGER", -9007199254740991.0),
        ("MAX_VALUE", f64::MAX),
        ("MIN_VALUE", 5e-324),
        ("EPSILON", f64::EPSILON),
        ("POSITIVE_INFINITY", f64::INFINITY),
        ("NEGATIVE_INFINITY", f64::NEG_INFINITY),
        ("NaN", f64::NAN),
    ] {
        vm.data(c, name, Value::num(v), 0);
    }
    vm.method(c, "isNaN", 1, number_is_nan);
    vm.method(c, "isFinite", 1, number_is_finite);
    vm.method(c, "isInteger", 1, number_is_integer);
    vm.method(c, "isSafeInteger", 1, number_is_safe_integer);
    for name in ["parseInt", "parseFloat"] {
        let k = vm.key(name);
        let f = vm.get(g, k, Value::UNDEFINED).unwrap_or(Value::UNDEFINED);
        vm.data(c, name, f, WC);
    }
    vm.method(proto, "toString", 1, number_to_string);
    vm.method(proto, "toLocaleString", 0, number_to_locale_string);
    vm.method(proto, "valueOf", 0, number_value_of);
    vm.method(proto, "toFixed", 1, number_to_fixed);
    vm.method(proto, "toExponential", 1, number_to_exponential);
    vm.method(proto, "toPrecision", 1, number_to_precision);

    let m = vm.new_object();
    for (name, v) in [
        ("E", std::f64::consts::E),
        ("LN10", std::f64::consts::LN_10),
        ("LN2", std::f64::consts::LN_2),
        ("LOG10E", std::f64::consts::LOG10_E),
        ("LOG2E", std::f64::consts::LOG2_E),
        ("PI", std::f64::consts::PI),
        ("SQRT1_2", std::f64::consts::FRAC_1_SQRT_2),
        ("SQRT2", std::f64::consts::SQRT_2),
    ] {
        vm.data(m, name, Value::num(v), 0);
    }
    for (name, len, f) in [
        ("abs", 1, math_abs as NativeFn),
        ("acos", 1, math_acos),
        ("acosh", 1, math_acosh),
        ("asin", 1, math_asin),
        ("asinh", 1, math_asinh),
        ("atan", 1, math_atan),
        ("atanh", 1, math_atanh),
        ("atan2", 2, math_atan2),
        ("cbrt", 1, math_cbrt),
        ("ceil", 1, math_ceil),
        ("clz32", 1, math_clz32),
        ("cos", 1, math_cos),
        ("cosh", 1, math_cosh),
        ("exp", 1, math_exp),
        ("expm1", 1, math_expm1),
        ("floor", 1, math_floor),
        ("fround", 1, math_fround),
        ("f16round", 1, math_f16round),
        ("sumPrecise", 1, math_sum_precise),
        ("hypot", 2, math_hypot),
        ("imul", 2, math_imul),
        ("log", 1, math_log),
        ("log1p", 1, math_log1p),
        ("log10", 1, math_log10),
        ("log2", 1, math_log2),
        ("max", 2, math_max),
        ("min", 2, math_min),
        ("pow", 2, math_pow),
        ("random", 0, math_random),
        ("round", 1, math_round),
        ("sign", 1, math_sign),
        ("sin", 1, math_sin),
        ("sinh", 1, math_sinh),
        ("sqrt", 1, math_sqrt),
        ("tan", 1, math_tan),
        ("tanh", 1, math_tanh),
        ("trunc", 1, math_trunc),
    ] {
        vm.method(m, name, len, f);
    }
    let tag = vm.str("Math");
    vm.heap.add_prop(m, PropKey::Symbol(vm.realm.sym_to_string_tag), CONFIGURABLE, tag, Value::UNDEFINED);
    vm.data(g, "Math", Value::obj(m), WC);
}
