//! Number and Math.
//! Not implemented: `toExponential` and `toPrecision`.

use super::arg;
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

fn number_to_locale_string(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let n = this_number(vm, this)?;
    Ok(vm.str(&numconv::number_to_string(n)))
}

fn number_value_of(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::num(this_number(vm, this)?))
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
    // Rust `{:.N}` uses the exact decimal expansion and then rounds. This matches the "closest n" that the specification requires.
    let mut s = format!("{:.*}", f as usize, n);
    if s.starts_with('-') && s[1..].chars().all(|c| c == '0' || c == '.') {
        s.remove(0);
    }
    Ok(vm.str(&s))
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
        (x + 0.5).floor()
    }
});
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
