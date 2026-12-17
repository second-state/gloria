//! Value representation: 64 bits, NaN boxing. See docs/js-engine-design.md, section 1.

use std::fmt;

const TAG_INT: u64 = 0xFFF9;
const TAG_BOOL: u64 = 0xFFFA;
const TAG_SPECIAL: u64 = 0xFFFB;
const TAG_OBJ: u64 = 0xFFFC;
const TAG_STR: u64 = 0xFFFD;
const TAG_SYM: u64 = 0xFFFE;
const TAG_BIG: u64 = 0xFFFF;
const CANON_NAN: u64 = 0x7FF8_0000_0000_0000;
/// Below `TAG_SPECIAL`, a value with bit 32 set is a reference to a box (used only inside the engine).
const CELL_BIT: u64 = 1 << 32;
/// Below `TAG_SPECIAL`, a value with this bit set is the value of a property that the engine makes at the first
/// read (`later.rs`). `CELL_BIT` is not set. The low 32 bits are a number, and the bits above them are an index.
const LATER_BIT: u64 = 1 << 47;
const LATER_INDEX: u32 = 33;
/// The index of a later value is smaller than this number.
pub(crate) const LATER_MAX: usize = 1 << 14;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ObjId(pub u32);
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct StrId(pub u32);
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct SymId(pub u32);
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct CellId(pub u32);
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct BigId(pub u32);

/// A JS value. `==` compares the bits, not JS equality.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Value(u64);

impl Value {
    pub const UNDEFINED: Value = Value(TAG_SPECIAL << 48);
    pub const NULL: Value = Value((TAG_SPECIAL << 48) | 1);
    /// Empty slot: an array hole, or a `let` that is not initialized. JS code cannot see it.
    pub const EMPTY: Value = Value((TAG_SPECIAL << 48) | 2);
    pub const TRUE: Value = Value((TAG_BOOL << 48) | 1);
    pub const FALSE: Value = Value(TAG_BOOL << 48);
    pub const NAN: Value = Value(CANON_NAN);
    pub const ZERO: Value = Value(TAG_INT << 48);

    #[inline]
    fn tag(self) -> u64 {
        self.0 >> 48
    }
    #[inline]
    pub fn bits(self) -> u64 {
        self.0
    }
    /// The value with these bits. The bits come from `bits`, or the caller treats the value as one that can refer to
    /// an item that is not there (`Heap::is_item`).
    #[inline]
    pub(crate) fn from_bits(bits: u64) -> Value {
        Value(bits)
    }
    #[inline]
    pub fn int(i: i32) -> Value {
        Value((TAG_INT << 48) | (i as u32 as u64))
    }
    /// Number. A number that fits in a 32-bit integer (except -0) is stored as an integer. So one number has only one bit pattern.
    #[inline]
    pub fn num(f: f64) -> Value {
        let i = f as i32;
        if i as f64 == f && (i != 0 || f.is_sign_positive()) {
            return Value::int(i);
        }
        if f.is_nan() {
            return Value::NAN;
        }
        Value(f.to_bits())
    }
    #[inline]
    pub fn bool(b: bool) -> Value {
        if b {
            Value::TRUE
        } else {
            Value::FALSE
        }
    }
    #[inline]
    pub fn obj(id: ObjId) -> Value {
        Value((TAG_OBJ << 48) | id.0 as u64)
    }
    #[inline]
    pub fn str(id: StrId) -> Value {
        Value((TAG_STR << 48) | id.0 as u64)
    }
    #[inline]
    pub fn sym(id: SymId) -> Value {
        Value((TAG_SYM << 48) | id.0 as u64)
    }
    #[inline]
    pub fn big(id: BigId) -> Value {
        Value((TAG_BIG << 48) | id.0 as u64)
    }
    #[inline]
    pub fn cell(id: CellId) -> Value {
        Value((TAG_SPECIAL << 48) | CELL_BIT | id.0 as u64)
    }

    /// A value that only the slot of a property can hold (`later.rs`).
    #[inline]
    pub(crate) fn later(source: u32, index: usize) -> Value {
        debug_assert!(index < LATER_MAX);
        Value((TAG_SPECIAL << 48) | LATER_BIT | (index as u64) << LATER_INDEX | source as u64)
    }
    #[inline(always)]
    pub(crate) fn is_later(self) -> bool {
        const MASK: u64 = 0xFFFF << 48 | LATER_BIT;
        self.0 & MASK == TAG_SPECIAL << 48 | LATER_BIT
    }
    /// The object that is the source of a later value. A native function without data has no such object.
    #[inline]
    pub(crate) fn later_source(self) -> Option<ObjId> {
        self.as_later().filter(|l| l.0 != u32::MAX).map(|l| ObjId(l.0))
    }
    #[inline]
    pub(crate) fn as_later(self) -> Option<(u32, usize)> {
        self.is_later().then_some((self.0 as u32, (self.0 >> LATER_INDEX) as usize & (LATER_MAX - 1)))
    }

    #[inline]
    pub fn is_undefined(self) -> bool {
        self == Value::UNDEFINED
    }
    #[inline]
    pub fn is_null(self) -> bool {
        self == Value::NULL
    }
    #[inline]
    pub fn is_nullish(self) -> bool {
        self == Value::UNDEFINED || self == Value::NULL
    }
    #[inline]
    pub fn is_empty(self) -> bool {
        self == Value::EMPTY
    }
    #[inline]
    pub fn is_int(self) -> bool {
        self.tag() == TAG_INT
    }
    #[inline]
    pub fn is_double(self) -> bool {
        self.tag() < TAG_INT
    }
    #[inline]
    pub fn is_number(self) -> bool {
        self.tag() <= TAG_INT
    }
    #[inline]
    pub fn is_bool(self) -> bool {
        self.tag() == TAG_BOOL
    }
    #[inline]
    pub fn is_object(self) -> bool {
        self.tag() == TAG_OBJ
    }
    #[inline]
    pub fn is_string(self) -> bool {
        self.tag() == TAG_STR
    }
    #[inline]
    pub fn is_symbol(self) -> bool {
        self.tag() == TAG_SYM
    }
    #[inline]
    pub fn is_bigint(self) -> bool {
        self.tag() == TAG_BIG
    }

    #[inline]
    pub fn as_int(self) -> Option<i32> {
        if self.is_int() {
            Some(self.0 as u32 as i32)
        } else {
            None
        }
    }
    #[inline]
    pub fn as_num(self) -> Option<f64> {
        if self.is_int() {
            Some(self.0 as u32 as i32 as f64)
        } else if self.is_double() {
            Some(f64::from_bits(self.0))
        } else {
            None
        }
    }
    #[inline]
    pub fn as_bool(self) -> Option<bool> {
        if self.is_bool() {
            Some(self.0 & 1 == 1)
        } else {
            None
        }
    }
    /// The value refers to an item of the heap: an object, a string, a symbol, a BigInt, a box, or the source of
    /// a later value.
    #[inline]
    pub fn is_heap(self) -> bool {
        let tag = self.tag();
        tag >= TAG_OBJ || (tag == TAG_SPECIAL && self.0 & (CELL_BIT | LATER_BIT) != 0)
    }
    #[inline]
    pub fn as_obj(self) -> Option<ObjId> {
        if self.is_object() {
            Some(ObjId(self.0 as u32))
        } else {
            None
        }
    }
    #[inline]
    pub fn as_str(self) -> Option<StrId> {
        if self.is_string() {
            Some(StrId(self.0 as u32))
        } else {
            None
        }
    }
    #[inline]
    pub fn as_sym(self) -> Option<SymId> {
        if self.is_symbol() {
            Some(SymId(self.0 as u32))
        } else {
            None
        }
    }
    #[inline]
    pub fn as_big(self) -> Option<BigId> {
        if self.is_bigint() {
            Some(BigId(self.0 as u32))
        } else {
            None
        }
    }
    #[inline]
    pub fn as_cell(self) -> Option<CellId> {
        if self.tag() == TAG_SPECIAL && self.0 & CELL_BIT != 0 {
            Some(CellId(self.0 as u32))
        } else {
            None
        }
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(n) = self.as_num() {
            write!(f, "{n}")
        } else if let Some(b) = self.as_bool() {
            write!(f, "{b}")
        } else if self.is_undefined() {
            write!(f, "undefined")
        } else if self.is_null() {
            write!(f, "null")
        } else if self.is_empty() {
            write!(f, "<empty>")
        } else if let Some(o) = self.as_obj() {
            write!(f, "obj#{}", o.0)
        } else if let Some(s) = self.as_str() {
            write!(f, "str#{}", s.0)
        } else if let Some(s) = self.as_sym() {
            write!(f, "sym#{}", s.0)
        } else if let Some(b) = self.as_big() {
            write!(f, "bigint#{}", b.0)
        } else if let Some(c) = self.as_cell() {
            write!(f, "cell#{}", c.0)
        } else if let Some((source, i)) = self.as_later() {
            write!(f, "later#{source}.{i}")
        } else {
            write!(f, "<value {:#x}>", self.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_number_encodings() {
        assert_eq!(Value::num(1.0), Value::int(1));
        assert!(Value::num(-0.0).is_double());
        assert!(Value::num(1.5).is_double());
        assert_eq!(Value::num(f64::NAN), Value::NAN);
        assert_eq!(Value::num(-5.0).as_int(), Some(-5));
        assert_eq!(Value::num(4294967296.0).as_num(), Some(4294967296.0));
        assert!(Value::num(f64::INFINITY).is_double());
    }

    #[test]
    fn tags_do_not_mix() {
        assert!(Value::UNDEFINED.is_undefined() && !Value::UNDEFINED.is_number());
        assert_eq!(Value::obj(ObjId(7)).as_obj(), Some(ObjId(7)));
        assert_eq!(Value::cell(CellId(3)).as_cell(), Some(CellId(3)));
        assert_eq!(Value::UNDEFINED.as_cell(), None);
        let later = Value::later(u32::MAX, LATER_MAX - 1);
        assert_eq!(later.as_later(), Some((u32::MAX, LATER_MAX - 1)));
        assert!(later.is_heap() && !later.is_empty() && !later.is_undefined() && later.as_cell().is_none());
        assert!(![Value::UNDEFINED, Value::NULL, Value::EMPTY, Value::cell(CellId(3)), Value::obj(ObjId(1)), Value::NAN].iter().any(|v| v.is_later()));
        assert_eq!(Value::TRUE.as_bool(), Some(true));
    }
}
