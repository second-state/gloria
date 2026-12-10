//! BigInt: the conversions and operators that use a BigInt, and the `BigInt` built-in.
//! The arithmetic is in `crate::bigint`.
//! Not implemented: `BigInt64Array`, `BigUint64Array`, and the BigInt methods of `DataView`.

use std::cmp::Ordering;
use std::rc::Rc;

use super::arg;
use crate::ast::BinaryOp;
use crate::bigint::{BigErr, BigInt};
use crate::heap::*;
use crate::interp::{ErrorType, JsResult, Vm};
use crate::value::*;

/// The unary operators that have a slow path for a value that is not a number.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum UnaryKind {
    Neg,
    BitNot,
    Inc,
    Dec,
}

const MIX: &str = "Cannot mix BigInt and other types, use explicit conversions";

impl Vm {
    pub fn new_bigint(&mut self, b: BigInt) -> Value {
        self.heap.alloc_bigint(Rc::new(b))
    }

    /// The content of a BigInt value. `v` must be a BigInt.
    pub fn big(&self, v: Value) -> Rc<BigInt> {
        self.heap.bigint(v.as_big().expect("not a BigInt")).clone()
    }

    fn big_result(&mut self, r: Result<BigInt, BigErr>) -> JsResult<Value> {
        match r {
            Ok(b) => Ok(self.new_bigint(b)),
            Err(BigErr::TooBig) => self.range_err("Maximum BigInt size exceeded"),
            Err(BigErr::DivisionByZero) => self.range_err("Division by zero"),
            Err(BigErr::NegativeExponent) => self.range_err("Exponent must be non-negative"),
        }
    }

    /// ToNumeric. The result is a number or a BigInt.
    pub fn to_numeric(&mut self, v: Value) -> JsResult<Value> {
        if v.is_number() {
            return Ok(v);
        }
        let p = self.to_primitive(v, "number")?;
        if p.is_bigint() {
            return Ok(p);
        }
        Ok(Value::num(self.to_number(p)?))
    }

    /// ToBigInt. The result is a BigInt value.
    pub fn to_bigint(&mut self, v: Value) -> JsResult<Value> {
        let p = self.to_primitive(v, "number")?;
        if p.is_bigint() {
            return Ok(p);
        }
        if let Some(b) = p.as_bool() {
            return Ok(self.new_bigint(BigInt::from_u64(b as u64)));
        }
        if let Some(s) = p.as_str() {
            return match BigInt::from_js_string(self.heap.str_data(s)) {
                Some(b) => Ok(self.new_bigint(b)),
                None => {
                    let text = self.heap.str_to_rust(s);
                    self.throw(ErrorType::Syntax, &format!("Cannot convert {text} to a BigInt"))
                }
            };
        }
        let what = self.describe(p);
        self.type_err(&format!("Cannot convert {what} to a BigInt"))
    }

    /// Whether two BigInt values have the same content. False if one of them is not a BigInt.
    pub fn bigint_same(&self, a: Value, b: Value) -> bool {
        match (a.as_big(), b.as_big()) {
            (Some(x), Some(y)) => x == y || self.heap.bigint(x) == self.heap.bigint(y),
            _ => false,
        }
    }

    /// `a == b` when one side or the two sides are a BigInt, and no side is `undefined` or `null`.
    pub fn bigint_loose_equals(&mut self, a: Value, b: Value) -> JsResult<bool> {
        if a.is_bigint() && b.is_bigint() {
            return Ok(self.bigint_same(a, b));
        }
        let (big, other) = if a.is_bigint() { (a, b) } else { (b, a) };
        if other.is_object() {
            let p = self.to_primitive(other, "default")?;
            return if a.is_bigint() { self.loose_equals(a, p) } else { self.loose_equals(p, b) };
        }
        let x = self.big(big);
        if let Some(n) = other.as_num() {
            return Ok(x.cmp_f64(n) == Some(Ordering::Equal));
        }
        if let Some(t) = other.as_bool() {
            return Ok(*x == BigInt::from_u64(t as u64));
        }
        if let Some(s) = other.as_str() {
            return Ok(BigInt::from_js_string(self.heap.str_data(s)).is_some_and(|y| *x == y));
        }
        Ok(false)
    }

    /// The abstract less-than comparison of two primitive values, when one of them or the two are a BigInt.
    /// `None` means "undefined".
    pub fn bigint_less_than(&mut self, pa: Value, pb: Value) -> JsResult<Option<bool>> {
        if let (true, Some(s)) = (pa.is_bigint(), pb.as_str()) {
            let y = BigInt::from_js_string(self.heap.str_data(s));
            return Ok(y.map(|y| *self.big(pa) < y));
        }
        if let (Some(s), true) = (pa.as_str(), pb.is_bigint()) {
            let x = BigInt::from_js_string(self.heap.str_data(s));
            return Ok(x.map(|x| x < *self.big(pb)));
        }
        let na = self.to_numeric(pa)?;
        let nb = self.to_numeric(pb)?;
        Ok(match (na.as_num(), nb.as_num()) {
            (None, None) => Some(self.big(na) < self.big(nb)),
            (None, Some(y)) => self.big(na).cmp_f64(y).map(|o| o == Ordering::Less),
            (Some(x), None) => self.big(nb).cmp_f64(x).map(|o| o == Ordering::Greater),
            (Some(x), Some(y)) => {
                if x.is_nan() || y.is_nan() {
                    None
                } else {
                    Some(x < y)
                }
            }
        })
    }

    /// An arithmetic or bitwise operator. `a` and `b` are results of ToNumeric, and one of them or the two are a BigInt.
    pub fn bigint_binary(&mut self, op: BinaryOp, a: Value, b: Value) -> JsResult<Value> {
        use BinaryOp::*;
        if !a.is_bigint() || !b.is_bigint() {
            return self.type_err(MIX);
        }
        let (x, y) = (self.big(a), self.big(b));
        // The cost of these operations is the product of the sizes. The step limit must see it.
        match op {
            Mul | Div | Mod => self.tick((x.len() * y.len() / 256) as u64)?,
            Exp => {
                let limbs = x.bit_length().saturating_mul(y.magnitude_u64().unwrap_or(u64::MAX)).min(crate::bigint::MAX_BITS) / 32;
                self.tick(limbs * limbs / 256)?
            }
            _ => {}
        }
        let r = match op {
            Add => x.add(&y),
            Sub => x.sub(&y),
            Mul => x.mul(&y),
            Div => x.div(&y),
            Mod => x.rem(&y),
            Exp => x.pow(&y),
            Shl => x.shl(&y),
            Shr => x.shr(&y),
            BitAnd => Ok(x.and(&y)),
            BitOr => Ok(x.or(&y)),
            BitXor => Ok(x.xor(&y)),
            UShr => return self.type_err("BigInts have no unsigned right shift, use >> instead"),
            _ => unreachable!("not an arithmetic operator"),
        };
        self.big_result(r)
    }

    /// A unary operator on a value that is not a number.
    pub fn unary_slow(&mut self, kind: UnaryKind, v: Value) -> JsResult<Value> {
        let n = self.to_numeric(v)?;
        if let Some(f) = n.as_num() {
            return Ok(match kind {
                UnaryKind::Neg => Value::num(-f),
                UnaryKind::BitNot => Value::int(!crate::numconv::to_int32(f)),
                UnaryKind::Inc => Value::num(f + 1.0),
                UnaryKind::Dec => Value::num(f - 1.0),
            });
        }
        let x = self.big(n);
        let one = BigInt::from_u64(1);
        let r = match kind {
            UnaryKind::Neg => Ok(x.neg()),
            UnaryKind::BitNot => Ok(x.not()),
            UnaryKind::Inc => x.add(&one),
            UnaryKind::Dec => x.sub(&one),
        };
        self.big_result(r)
    }
}

// ---- The built-in ----

fn bigint_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    if !vm.new_target.is_undefined() {
        return vm.type_err("BigInt is not a constructor");
    }
    let prim = vm.to_primitive(arg(args, 0), "number")?;
    if let Some(n) = prim.as_num() {
        return match BigInt::from_f64(n) {
            Some(b) => Ok(vm.new_bigint(b)),
            None => {
                let text = crate::numconv::number_to_string(n);
                vm.range_err(&format!("The number {text} cannot be converted to a BigInt because it is not an integer"))
            }
        };
    }
    vm.to_bigint(prim)
}

/// ToIndex.
fn to_index(vm: &mut Vm, v: Value) -> JsResult<u64> {
    if v.is_undefined() {
        return Ok(0);
    }
    let n = vm.to_integer(v)?;
    if !(0.0..=9007199254740991.0).contains(&n) {
        return vm.range_err("Invalid value: not (convertible to) a safe integer");
    }
    Ok(n as u64)
}

fn bigint_as_int_n(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let bits = to_index(vm, arg(args, 0))?;
    let b = vm.to_bigint(arg(args, 1))?;
    let r = vm.big(b).as_int_n(bits);
    vm.big_result(r)
}

fn bigint_as_uint_n(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let bits = to_index(vm, arg(args, 0))?;
    let b = vm.to_bigint(arg(args, 1))?;
    let r = vm.big(b).as_uint_n(bits);
    vm.big_result(r)
}

/// ThisBigIntValue.
fn this_bigint(vm: &mut Vm, this: Value) -> JsResult<Value> {
    if this.is_bigint() {
        return Ok(this);
    }
    if let Some(ObjectKind::BigInt(b)) = this.as_obj().map(|o| &vm.heap.obj(o).kind) {
        return Ok(Value::big(*b));
    }
    vm.type_err("BigInt.prototype method called on incompatible receiver")
}

fn bigint_to_string(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let b = this_bigint(vm, this)?;
    let radix = if arg(args, 0).is_undefined() { 10.0 } else { vm.to_integer(arg(args, 0))? };
    if !(2.0..=36.0).contains(&radix) {
        return vm.range_err("toString() radix must be between 2 and 36");
    }
    let s = vm.big(b).to_string_radix(radix as u32);
    Ok(vm.str(&s))
}

fn bigint_to_locale_string(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let b = this_bigint(vm, this)?;
    let s = vm.big(b).to_string_radix(10);
    Ok(vm.str(&s))
}

fn bigint_value_of(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    this_bigint(vm, this)
}

pub fn install(vm: &mut Vm) {
    let proto = vm.new_object();
    vm.realm.intrinsics.insert("BigIntPrototype", proto);
    let c = vm.make_ctor("BigInt", 1, bigint_ctor, proto);
    vm.method(c, "asIntN", 2, bigint_as_int_n);
    vm.method(c, "asUintN", 2, bigint_as_uint_n);
    vm.method(proto, "toString", 0, bigint_to_string);
    vm.method(proto, "toLocaleString", 0, bigint_to_locale_string);
    vm.method(proto, "valueOf", 0, bigint_value_of);
    let tag = vm.str("BigInt");
    vm.heap.add_prop(proto, PropKey::Symbol(vm.realm.sym_to_string_tag), CONFIGURABLE, tag, Value::UNDEFINED);
}
