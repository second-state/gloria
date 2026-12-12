//! JSON: `JSON.parse` and `JSON.stringify`.
//! `JSON.parse` gives the reviver a third argument with the `source` text (the "JSON.parse source text access" proposal).
//! Not implemented: `JSON.rawJSON` and `JSON.isRawJSON`.

use super::arg;
use super::array::is_array;
use crate::heap::*;
use crate::interp::{ErrorType, JsResult, Vm};
use crate::numconv;
use crate::ops::PropDesc;
use crate::value::*;

/// The largest nesting depth. A deeper value throws a RangeError. On a small stack, the stack guard gives the
/// same error at a smaller depth.
const MAX_DEPTH: usize = 512;

// ---- JSON.parse ----

/// The record of one parsed value: the value, its source text, and the records of its parts.
struct Record {
    value: Value,
    start: usize,
    end: usize,
    elements: Vec<Record>,
    entries: Vec<(PropKey, Record)>,
}

struct Parser<'a> {
    src: &'a [u16],
    pos: usize,
    depth: usize,
    /// A reviver function reads the records of the parts of each value. Without a reviver, the parser does
    /// not keep them: a record is larger than the value that it describes.
    records: bool,
}

fn is_digit(c: Option<u16>) -> bool {
    matches!(c, Some(c) if (0x30..=0x39).contains(&c))
}

impl Parser<'_> {
    fn peek(&self) -> Option<u16> {
        self.src.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(0x09 | 0x0A | 0x0D | 0x20)) {
            self.pos += 1;
        }
    }

    fn fail<T>(&self, vm: &mut Vm) -> JsResult<T> {
        let msg = match self.peek() {
            Some(c) => {
                let ch = String::from_utf16_lossy(&[c]);
                format!("Unexpected token '{ch}' in JSON at position {}", self.pos)
            }
            None => "Unexpected end of JSON input".to_string(),
        };
        vm.throw(ErrorType::Syntax, &msg)
    }

    fn literal(&mut self, vm: &mut Vm, word: &str, value: Value) -> JsResult<Value> {
        for b in word.bytes() {
            if self.peek() != Some(b as u16) {
                return self.fail(vm);
            }
            self.pos += 1;
        }
        Ok(value)
    }

    fn number(&mut self, vm: &mut Vm) -> JsResult<Value> {
        let start = self.pos;
        if self.peek() == Some(0x2D) {
            self.pos += 1;
        }
        if self.peek() == Some(0x30) {
            self.pos += 1;
        } else if is_digit(self.peek()) {
            while is_digit(self.peek()) {
                self.pos += 1;
            }
        } else {
            return self.fail(vm);
        }
        if self.peek() == Some(0x2E) {
            self.pos += 1;
            if !is_digit(self.peek()) {
                return self.fail(vm);
            }
            while is_digit(self.peek()) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(0x45 | 0x65)) {
            self.pos += 1;
            if matches!(self.peek(), Some(0x2B | 0x2D)) {
                self.pos += 1;
            }
            if !is_digit(self.peek()) {
                return self.fail(vm);
            }
            while is_digit(self.peek()) {
                self.pos += 1;
            }
        }
        Ok(Value::num(numconv::string_to_number(&self.src[start..self.pos])))
    }

    fn string(&mut self, vm: &mut Vm) -> JsResult<Vec<u16>> {
        self.pos += 1;
        let mut out = Vec::new();
        loop {
            let Some(c) = self.peek() else { return self.fail(vm) };
            if c < 0x20 {
                return self.fail(vm);
            }
            self.pos += 1;
            match c {
                0x22 => return Ok(out),
                0x5C => {
                    let Some(e) = self.peek() else { return self.fail(vm) };
                    let unit = match e {
                        0x22 | 0x2F | 0x5C => e,
                        0x62 => 0x08,
                        0x66 => 0x0C,
                        0x6E => 0x0A,
                        0x72 => 0x0D,
                        0x74 => 0x09,
                        0x75 => {
                            let mut v = 0u16;
                            for _ in 0..4 {
                                self.pos += 1;
                                let d = self.peek().and_then(|c| char::from_u32(c as u32)).and_then(|c| c.to_digit(16));
                                let Some(d) = d else { return self.fail(vm) };
                                v = v * 16 + d as u16;
                            }
                            v
                        }
                        _ => return self.fail(vm),
                    };
                    self.pos += 1;
                    out.push(unit);
                }
                _ => out.push(c),
            }
        }
    }

    fn value(&mut self, vm: &mut Vm) -> JsResult<Record> {
        vm.tick(1)?;
        self.skip_ws();
        let start = self.pos;
        let mut elements = Vec::new();
        let mut entries: Vec<(PropKey, Record)> = Vec::new();
        if self.records {
            // The records are not in the heap. The heap limit counts them until the next collection.
            vm.heap.charge(std::mem::size_of::<Record>() + 16);
        }
        let value = match self.peek() {
            Some(0x6E) => self.literal(vm, "null", Value::NULL)?,
            Some(0x74) => self.literal(vm, "true", Value::TRUE)?,
            Some(0x66) => self.literal(vm, "false", Value::FALSE)?,
            Some(0x22) => {
                let s = self.string(vm)?;
                vm.heap.str_from_u16(&s)
            }
            Some(0x5B) => {
                self.enter(vm)?;
                self.pos += 1;
                self.skip_ws();
                let mut values = Vec::new();
                if self.peek() == Some(0x5D) {
                    self.pos += 1;
                } else {
                    loop {
                        let rec = self.value(vm)?;
                        values.push(rec.value);
                        if self.records {
                            elements.push(rec);
                        }
                        self.skip_ws();
                        match self.peek() {
                            Some(0x2C) => self.pos += 1,
                            Some(0x5D) => {
                                self.pos += 1;
                                break;
                            }
                            _ => return self.fail(vm),
                        }
                    }
                }
                self.depth -= 1;
                Value::obj(vm.new_array(values))
            }
            Some(0x7B) => {
                self.enter(vm)?;
                self.pos += 1;
                self.skip_ws();
                let o = vm.new_object();
                if self.peek() == Some(0x7D) {
                    self.pos += 1;
                } else {
                    loop {
                        self.skip_ws();
                        if self.peek() != Some(0x22) {
                            return self.fail(vm);
                        }
                        let name = self.string(vm)?;
                        let key = vm.heap.key_from_u16(&name);
                        self.skip_ws();
                        if self.peek() != Some(0x3A) {
                            return self.fail(vm);
                        }
                        self.pos += 1;
                        let rec = self.value(vm)?;
                        // A name that occurs again replaces the value. The property keeps its first position.
                        vm.define_data(o, key, rec.value, WEC)?;
                        if self.records {
                            entries.retain(|(k, _)| *k != key);
                            entries.push((key, rec));
                        }
                        self.skip_ws();
                        match self.peek() {
                            Some(0x2C) => self.pos += 1,
                            Some(0x7D) => {
                                self.pos += 1;
                                break;
                            }
                            _ => return self.fail(vm),
                        }
                    }
                }
                self.depth -= 1;
                Value::obj(o)
            }
            _ => self.number(vm)?,
        };
        Ok(Record { value, start, end: self.pos, elements, entries })
    }

    fn enter(&mut self, vm: &mut Vm) -> JsResult<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH || crate::guard::stack_low() {
            return vm.range_err("JSON text is nested too deeply");
        }
        Ok(())
    }
}

/// CreateDataProperty. The result of the definition is not used.
fn create_data_property(vm: &mut Vm, o: ObjId, key: PropKey, v: Value) -> JsResult<()> {
    vm.define_own(o, key, &PropDesc::data(v, WEC))?;
    Ok(())
}

/// The own string keys that are enumerable now.
fn enumerable_keys(vm: &mut Vm, o: ObjId) -> JsResult<Vec<PropKey>> {
    let mut out = Vec::new();
    for k in vm.own_property_keys(o)? {
        if matches!(k, PropKey::Symbol(_)) {
            continue;
        }
        if vm.get_own_property(o, k)?.is_some_and(|p| p.flags() & ENUMERABLE != 0) {
            out.push(k);
        }
    }
    Ok(out)
}

fn length_of(vm: &mut Vm, o: ObjId) -> JsResult<f64> {
    let len = vm.get(o, PropKey::Atom(vm.names.length), Value::obj(o))?;
    vm.to_length(len)
}

/// InternalizeJSONProperty.
fn internalize(vm: &mut Vm, src: &[u16], holder: ObjId, key: PropKey, reviver: Value, rec: Option<&Record>, depth: usize) -> JsResult<Value> {
    vm.tick(1)?;
    if depth > MAX_DEPTH || crate::guard::stack_low() {
        return vm.range_err("JSON value is nested too deeply");
    }
    let val = vm.get(holder, key, Value::obj(holder))?;
    let context = vm.new_object();
    // The record applies only while the value is the value that the parser made.
    let rec = rec.filter(|r| vm.same_value(r.value, val));
    if let Some(o) = val.as_obj() {
        if is_array(vm, val)? {
            let len = length_of(vm, o)?;
            let mut i = 0.0;
            while i < len {
                let k = vm.key_from_f64(i);
                let sub = rec.and_then(|r| r.elements.get(i as usize));
                let v = internalize(vm, src, o, k, reviver, sub, depth + 1)?;
                if v.is_undefined() {
                    vm.delete(o, k)?;
                } else {
                    create_data_property(vm, o, k, v)?;
                }
                i += 1.0;
            }
        } else {
            for k in enumerable_keys(vm, o)? {
                let sub = rec.and_then(|r| r.entries.iter().find(|(ek, _)| *ek == k).map(|(_, r)| r));
                let v = internalize(vm, src, o, k, reviver, sub, depth + 1)?;
                if v.is_undefined() {
                    vm.delete(o, k)?;
                } else {
                    create_data_property(vm, o, k, v)?;
                }
            }
        }
    } else if let Some(r) = rec {
        let s = vm.heap.str_from_u16(&src[r.start..r.end]);
        vm.data(context, "source", s, WEC);
    }
    let name = vm.heap.key_to_value(key);
    vm.call(reviver, Value::obj(holder), &[name, val, Value::obj(context)])
}

/// Parse a JSON text. A JSON module uses this.
pub(crate) fn parse_text(vm: &mut Vm, src: &[u16]) -> JsResult<Value> {
    let mut p = Parser { src, pos: 0, depth: 0, records: false };
    let rec = p.value(vm)?;
    p.skip_ws();
    if p.pos != src.len() {
        return p.fail(vm);
    }
    Ok(rec.value)
}

fn json_parse(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let src = vm.to_u16(arg(args, 0))?;
    let reviver = arg(args, 1);
    let mut p = Parser { src: &src, pos: 0, depth: 0, records: vm.is_callable(reviver) };
    let rec = p.value(vm)?;
    p.skip_ws();
    if p.pos != src.len() {
        return p.fail(vm);
    }
    if !p.records {
        return Ok(rec.value);
    }
    let root = vm.new_object();
    let key = PropKey::Atom(vm.names.empty);
    vm.define_data(root, key, rec.value, WEC)?;
    internalize(vm, &src, root, key, reviver, Some(&rec), 0)
}

// ---- JSON.stringify ----

struct State {
    replacer: Value,
    list: Option<Vec<PropKey>>,
    gap: Vec<u16>,
    indent: Vec<u16>,
    stack: Vec<ObjId>,
    out: Vec<u16>,
}

fn push_str(out: &mut Vec<u16>, s: &str) {
    out.extend(s.encode_utf16());
}

/// QuoteJSONString. A surrogate that has no partner becomes a `\u` escape.
fn quote(out: &mut Vec<u16>, s: &[u16]) {
    out.push(0x22);
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        match c {
            0x08 => push_str(out, "\\b"),
            0x09 => push_str(out, "\\t"),
            0x0A => push_str(out, "\\n"),
            0x0C => push_str(out, "\\f"),
            0x0D => push_str(out, "\\r"),
            0x22 => push_str(out, "\\\""),
            0x5C => push_str(out, "\\\\"),
            0xD800..=0xDBFF if matches!(s.get(i + 1), Some(0xDC00..=0xDFFF)) => {
                out.push(c);
                out.push(s[i + 1]);
                i += 1;
            }
            0..=0x1F | 0xD800..=0xDFFF => push_str(out, &format!("\\u{c:04x}")),
            _ => out.push(c),
        }
        i += 1;
    }
    out.push(0x22);
}

fn key_units(vm: &mut Vm, key: PropKey) -> Vec<u16> {
    match key {
        PropKey::Atom(a) => vm.heap.atom_data(a).to_vec(),
        PropKey::Index(i) => i.to_string().encode_utf16().collect(),
        PropKey::Symbol(_) => Vec::new(),
    }
}

/// SerializeJSONProperty. It appends the text to `st.out`. It returns false when the value has no JSON text.
fn serialize_property(vm: &mut Vm, st: &mut State, holder: ObjId, key: PropKey) -> JsResult<bool> {
    vm.tick(1)?;
    // The text grows with each value. A text that is longer than a string can be stops here.
    vm.check_str_len(st.out.len())?;
    let mut value = vm.get(holder, key, Value::obj(holder))?;
    if value.is_object() || value.is_bigint() {
        let k = PropKey::Atom(vm.names.to_json);
        let to_json = vm.get_v(value, k)?;
        if vm.is_callable(to_json) {
            let name = vm.heap.key_to_value(key);
            value = vm.call(to_json, value, &[name])?;
        }
    }
    if !st.replacer.is_undefined() {
        let name = vm.heap.key_to_value(key);
        value = vm.call(st.replacer, Value::obj(holder), &[name, value])?;
    }
    if let Some(o) = value.as_obj() {
        match vm.heap.obj(o).kind {
            ObjectKind::Number(_) => value = Value::num(vm.to_number(value)?),
            ObjectKind::String(_) => value = vm.to_str(value)?,
            ObjectKind::Boolean(b) => value = Value::bool(b),
            ObjectKind::BigInt(b) => value = Value::big(b),
            ObjectKind::RawJson => {
                let k = vm.key("rawJSON");
                let text = vm.get(o, k, value)?;
                st.out.extend_from_slice(&vm.to_u16(text)?);
                return Ok(true);
            }
            _ => {}
        }
    }
    if value.is_null() {
        push_str(&mut st.out, "null");
    } else if let Some(b) = value.as_bool() {
        push_str(&mut st.out, if b { "true" } else { "false" });
    } else if let Some(s) = value.as_str() {
        let d = vm.heap.str_data(s).clone();
        quote(&mut st.out, &d);
    } else if let Some(n) = value.as_num() {
        if n.is_finite() {
            push_str(&mut st.out, &numconv::number_to_string(n));
        } else {
            push_str(&mut st.out, "null");
        }
    } else if value.is_bigint() {
        return vm.type_err("Do not know how to serialize a BigInt");
    } else if let Some(o) = value.as_obj() {
        if vm.is_callable(value) {
            return Ok(false);
        }
        if st.stack.contains(&o) {
            return vm.type_err("Converting circular structure to JSON");
        }
        if st.stack.len() >= MAX_DEPTH || crate::guard::stack_low() {
            return vm.range_err("JSON value is nested too deeply");
        }
        st.stack.push(o);
        let stepback = st.indent.clone();
        st.indent.extend_from_slice(&st.gap);
        if is_array(vm, value)? {
            serialize_array(vm, st, o, &stepback)?;
        } else {
            serialize_object(vm, st, o, &stepback)?;
        }
        st.indent = stepback;
        st.stack.pop();
    } else {
        return Ok(false);
    }
    Ok(true)
}

/// Write the separator before a member: a comma after the first member, then the line break and the indent.
fn separator(st: &mut State, first: bool) {
    if !first {
        st.out.push(0x2C);
    }
    if !st.gap.is_empty() {
        st.out.push(0x0A);
        let indent = st.indent.clone();
        st.out.extend_from_slice(&indent);
    }
}

fn close(st: &mut State, empty: bool, stepback: &[u16], bracket: u16) {
    if !empty && !st.gap.is_empty() {
        st.out.push(0x0A);
        st.out.extend_from_slice(stepback);
    }
    st.out.push(bracket);
}

fn serialize_object(vm: &mut Vm, st: &mut State, o: ObjId, stepback: &[u16]) -> JsResult<()> {
    let keys = match &st.list {
        Some(l) => l.clone(),
        None => enumerable_keys(vm, o)?,
    };
    st.out.push(0x7B);
    let mut first = true;
    for k in keys {
        let mark = st.out.len();
        separator(st, first);
        let name = key_units(vm, k);
        quote(&mut st.out, &name);
        st.out.push(0x3A);
        if !st.gap.is_empty() {
            st.out.push(0x20);
        }
        if serialize_property(vm, st, o, k)? {
            first = false;
        } else {
            st.out.truncate(mark);
        }
    }
    close(st, first, stepback, 0x7D);
    Ok(())
}

fn serialize_array(vm: &mut Vm, st: &mut State, o: ObjId, stepback: &[u16]) -> JsResult<()> {
    let len = length_of(vm, o)?;
    st.out.push(0x5B);
    let mut i = 0.0;
    while i < len {
        separator(st, i == 0.0);
        let k = vm.key_from_f64(i);
        if !serialize_property(vm, st, o, k)? {
            push_str(&mut st.out, "null");
        }
        i += 1.0;
    }
    close(st, len == 0.0, stepback, 0x5D);
    Ok(())
}

fn json_stringify(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let (value, replacer, mut space) = (arg(args, 0), arg(args, 1), arg(args, 2));
    let mut st = State { replacer: Value::UNDEFINED, list: None, gap: Vec::new(), indent: Vec::new(), stack: Vec::new(), out: Vec::new() };
    if let Some(r) = replacer.as_obj() {
        if vm.is_callable(replacer) {
            st.replacer = replacer;
        } else if is_array(vm, replacer)? {
            let mut list: Vec<PropKey> = Vec::new();
            let len = length_of(vm, r)?;
            let mut i = 0.0;
            while i < len {
                vm.tick(1)?;
                let k = vm.key_from_f64(i);
                let v = vm.get(r, k, replacer)?;
                let is_item = v.is_string()
                    || v.is_number()
                    || v.as_obj().is_some_and(|o| matches!(vm.heap.obj(o).kind, ObjectKind::String(_) | ObjectKind::Number(_)));
                if is_item {
                    let s = vm.to_u16(v)?;
                    let key = vm.heap.key_from_u16(&s);
                    if !list.contains(&key) {
                        list.push(key);
                    }
                }
                i += 1.0;
            }
            st.list = Some(list);
        }
    }
    if let Some(o) = space.as_obj() {
        match vm.heap.obj(o).kind {
            ObjectKind::Number(_) => space = Value::num(vm.to_number(space)?),
            ObjectKind::String(_) => space = vm.to_str(space)?,
            _ => {}
        }
    }
    if space.is_number() {
        let n = vm.to_integer(space)?.clamp(0.0, 10.0) as usize;
        st.gap = vec![0x20; n];
    } else if let Some(s) = space.as_str() {
        let d = vm.heap.str_data(s);
        st.gap = d[..d.len().min(10)].to_vec();
    }
    let wrapper = vm.new_object();
    let key = PropKey::Atom(vm.names.empty);
    vm.define_data(wrapper, key, value, WEC)?;
    if !serialize_property(vm, &mut st, wrapper, key)? {
        return Ok(Value::UNDEFINED);
    }
    Ok(vm.heap.str_from_u16(&st.out))
}

// ---- JSON.rawJSON and JSON.isRawJSON ----

fn json_raw_json(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let text = vm.to_str(arg(args, 0))?;
    let src = vm.to_u16(text)?;
    let is_space = |c: u16| matches!(c, 0x09 | 0x0A | 0x0D | 0x20);
    let (Some(&first), Some(&last)) = (src.first(), src.last()) else {
        return vm.throw(ErrorType::Syntax, "JSON.rawJSON: the text is empty");
    };
    if is_space(first) || is_space(last) {
        return vm.throw(ErrorType::Syntax, "JSON.rawJSON: the text starts or ends with white space");
    }
    // The text must be the JSON text of a primitive value.
    if first == b'{' as u16 || first == b'[' as u16 {
        return vm.throw(ErrorType::Syntax, "JSON.rawJSON: the text is an object or an array");
    }
    parse_text(vm, &src)?;
    let o = vm.heap.alloc_object(Value::NULL, ObjectKind::RawJson);
    let k = vm.key("rawJSON");
    vm.heap.add_prop(o, k, ENUMERABLE, text, Value::UNDEFINED);
    vm.heap.obj_mut(o).extensible = false;
    Ok(Value::obj(o))
}

fn json_is_raw_json(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    Ok(Value::bool(arg(args, 0).as_obj().is_some_and(|o| matches!(vm.heap.obj(o).kind, ObjectKind::RawJson))))
}

pub fn install(vm: &mut Vm) {
    let g = vm.realm.global;
    let j = vm.new_object();
    vm.method(j, "parse", 2, json_parse);
    vm.method(j, "stringify", 3, json_stringify);
    vm.method(j, "rawJSON", 1, json_raw_json);
    vm.method(j, "isRawJSON", 1, json_is_raw_json);
    let tag = vm.str("JSON");
    vm.heap.add_prop(j, PropKey::Symbol(vm.realm.sym_to_string_tag), CONFIGURABLE, tag, Value::UNDEFINED);
    vm.data(g, "JSON", Value::obj(j), WC);
}
