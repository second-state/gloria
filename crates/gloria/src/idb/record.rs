//! The value of a record, and the key paths (Indexed Database API 3.0, section 2.5 and section 7).
//!
//! A value is the text and the buffers of the structured clone for another heap (`packData` of `js/common.js`):
//! `[root, records, []]`. The bindings evaluate no key path on the objects of a script: they make the clone one
//! time, and the functions of this file read the text. Thus no getter runs in an algorithm of the database.
//!
//! The text can come from a host (`Databases::load`). Each function reads it with checks, and none is recursive.

use super::fuel::{Fuel, OVER};
use super::key::{Key, KeyBuilder, MAX_KEY_DEPTH};
use super::store::Failure;
use gloria_js::unicode;
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;

/// A key path: a string, or a list of strings.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum KeyPath {
    One(String),
    Many(Vec<String>),
}

impl KeyPath {
    /// True if the text is a valid key path: the empty string, or identifiers with a `.` between them.
    fn text_ok(path: &str) -> bool {
        path.is_empty()
            || path.split('.').all(|name| {
                let mut chars = name.chars();
                chars.next().is_some_and(|c| c == '$' || c == '_' || unicode::is_id_start(c))
                    && chars.all(|c| matches!(c, '$' | '_' | '\u{200C}' | '\u{200D}') || unicode::is_id_continue(c))
            })
    }

    pub(crate) fn is_valid(&self) -> bool {
        match self {
            KeyPath::One(path) => KeyPath::text_ok(path),
            KeyPath::Many(list) => !list.is_empty() && list.iter().all(|p| KeyPath::text_ok(p)),
        }
    }
}

/// The text of a value with the positions of its records.
pub(crate) struct Clone<'a> {
    text: &'a [u8],
    buffers: &'a [Rc<[u8]>],
    /// Each read of the text counts its bytes here. A key path can read one record again and again (an object that
    /// has itself as a property), so the length of the text is no limit for the work.
    fuel: &'a Fuel,
    records: Vec<usize>,
    /// The position of the `]` after the last record.
    end: usize,
}

/// The place of a value that a key path found.
enum Found {
    /// The value at a position of the text.
    At(usize),
    Number(f64),
    Text(Vec<u16>),
    /// The property is there with the value `undefined`. It is not a key, and a key generator does not replace it.
    Undefined,
}

/// An object of the text: its type, and the position after the name of the type.
struct Object {
    kind: &'static str,
    at: usize,
}

/// The bytes that one value of a key counts in addition to its text.
const VALUE_BYTES: usize = 32;

const KINDS: &[&str] = &["Object", "Array", "Date", "ArrayBuffer", "View", "Blob", "File", "Boxed"];

impl<'a> Clone<'a> {
    pub(crate) fn new(text: &'a str, buffers: &'a [Rc<[u8]>], fuel: &'a Fuel) -> Option<Clone<'a>> {
        let mut out = Clone { text: text.as_bytes(), buffers, fuel, records: Vec::new(), end: 0 };
        let after = out.skip(out.eat(0, b'[')?)?;
        let mut at = out.eat(out.eat(after, b',')?, b'[')?;
        while out.text.get(at) != Some(&b']') {
            out.records.push(at);
            at = out.skip(at)?;
            if out.text.get(at) == Some(&b',') {
                at += 1;
            }
        }
        out.end = at;
        Some(out)
    }

    fn eat(&self, at: usize, c: u8) -> Option<usize> {
        (self.text.get(at) == Some(&c)).then_some(at + 1)
    }

    /// The position after the string at `at`.
    fn skip_string(&self, mut at: usize) -> Option<usize> {
        at = self.eat(at, b'"')?;
        let start = at;
        loop {
            match *self.text.get(at)? {
                b'"' => {
                    self.fuel.bytes(at - start + 1).ok()?;
                    return Some(at + 1);
                }
                b'\\' => at += 2,
                _ => at += 1,
            }
        }
    }

    /// The position after the value of JSON at `at`.
    fn skip(&self, mut at: usize) -> Option<usize> {
        let start = at;
        let mut depth = 0usize;
        loop {
            match *self.text.get(at)? {
                b'"' => at = self.skip_string(at)?,
                b'[' | b'{' => {
                    depth += 1;
                    at += 1;
                }
                b']' | b'}' => {
                    depth = depth.checked_sub(1)?;
                    at += 1;
                }
                _ if depth == 0 => {
                    let part = &self.text[at..];
                    let len = part.iter().position(|b| matches!(b, b',' | b']' | b'}')).unwrap_or(part.len());
                    self.fuel.bytes(len).ok()?;
                    return (len > 0).then_some(at + len);
                }
                _ => at += 1,
            }
            if depth == 0 {
                self.fuel.bytes(at - start).ok()?;
                return Some(at);
            }
        }
    }

    /// The code units of the string at `at`, and the position after it.
    fn string(&self, at: usize) -> Option<(Vec<u16>, usize)> {
        let end = self.skip_string(at)?;
        let mut out = Vec::new();
        let body = std::str::from_utf8(self.text.get(at + 1..end - 1)?).ok()?;
        let mut chars = body.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.extend_from_slice(c.encode_utf16(&mut [0; 2]));
                continue;
            }
            out.push(match chars.next()? {
                'n' => 10,
                't' => 9,
                'r' => 13,
                'b' => 8,
                'f' => 12,
                'u' => {
                    let mut unit = 0;
                    for _ in 0..4 {
                        unit = unit << 4 | chars.next()?.to_digit(16)? as u16;
                    }
                    unit
                }
                c => u16::try_from(c as u32).ok()?,
            });
        }
        Some((out, end))
    }

    fn number(&self, at: usize) -> Option<f64> {
        let part = self.text.get(at..self.skip(at)?)?;
        if !part.first().is_some_and(|b| b.is_ascii_digit() || *b == b'-') {
            return None;
        }
        std::str::from_utf8(part).ok()?.parse().ok()
    }

    /// The number at `at`, also a number that JSON cannot hold: `{"t":"n","v":"Infinity"}`.
    fn any_number(&self, at: usize) -> Option<f64> {
        let part = self.text.get(at..)?;
        for (text, n) in [("-0", 0.0), ("Infinity", f64::INFINITY), ("-Infinity", f64::NEG_INFINITY), ("NaN", f64::NAN)] {
            if part.strip_prefix(b"{\"t\":\"n\",\"v\":\"").and_then(|p| p.strip_prefix(text.as_bytes())).is_some_and(|p| p.starts_with(b"\"}")) {
                return Some(n);
            }
        }
        self.number(at)
    }

    /// The number of the record that the value at `at` names.
    fn record(&self, at: usize) -> Option<usize> {
        let n = self.number(self.eat(at, b'[')?)?;
        let index = n as usize;
        (index as f64 == n && index < self.records.len()).then_some(index)
    }

    /// The object that the value at `at` names, if a key path or a key can read something of it.
    fn object(&self, at: usize) -> Option<Object> {
        let at = self.eat(self.records[self.record(at)?], b'[')?;
        let (name, at) = self.string(at)?;
        let kind = KINDS.iter().find(|k| k.encode_utf16().eq(name.iter().copied()))?;
        Some(Object { kind, at: self.eat(at, b',')? })
    }

    /// The position of the list of the entries of an `Object` or of an `Array`.
    fn entries(&self, o: &Object) -> Option<usize> {
        match o.kind {
            "Object" => Some(o.at),
            "Array" => self.eat(self.skip(o.at)?, b','),
            _ => None,
        }
    }

    /// The own property `name` of an `Object` or of an `Array`.
    fn entry(&self, o: &Object, name: &str) -> Option<usize> {
        let mut at = self.eat(self.entries(o)?, b'[')?;
        loop {
            let key = self.eat(at, b'[')?;
            let after = self.skip_string(key)?;
            let value = self.eat(after, b',')?;
            // A name without an escape is equal to its bytes.
            let raw = self.text.get(key + 1..after - 1)?;
            if raw == name.as_bytes() || (raw.contains(&b'\\') && name.encode_utf16().eq(self.string(key)?.0)) {
                return Some(value);
            }
            at = self.eat(self.eat(self.skip(value)?, b']')?, b',')?;
        }
    }

    /// Reads one name of a key path (the steps of "evaluate a key path on a value").
    fn step(&self, from: usize, name: &str) -> Option<Found> {
        if self.text.get(from) == Some(&b'"') {
            return (name == "length").then(|| self.string(from)).flatten().map(|(s, _)| Found::Number(s.len() as f64));
        }
        let o = self.object(from)?;
        match (o.kind, name) {
            ("Array", "length") => Some(Found::Number(self.number(o.at)?)),
            ("Object" | "Array", _) => {
                let at = self.entry(&o, name)?;
                Some(if self.text[at..].starts_with(b"{\"t\":\"u\"}") { Found::Undefined } else { Found::At(at) })
            }
            // `new String(text)`.
            ("Boxed", "length") => Some(Found::Number(self.string(o.at)?.0.len() as f64)),
            ("Blob" | "File", "size") => Some(Found::Number(self.buffer(o.at)?.len() as f64)),
            ("Blob" | "File", "type") => Some(Found::Text(self.string(self.field(o.at, 2)?)?.0)),
            ("File", "name") => Some(Found::Text(self.string(self.field(o.at, 3)?)?.0)),
            ("File", "lastModified") => Some(Found::Number(self.number(self.field(o.at, 4)?)?)),
            _ => None,
        }
    }

    /// The position of the value `count` places after the value at `at`.
    fn field(&self, mut at: usize, count: usize) -> Option<usize> {
        for _ in 0..count {
            at = self.eat(self.skip(at)?, b',')?;
        }
        Some(at)
    }

    /// The buffer with the number at `at`.
    fn buffer(&self, at: usize) -> Option<&'a [u8]> {
        let n = self.number(at)?;
        let index = n as usize;
        self.buffers.get(index).filter(|_| index as f64 == n).map(|b| &**b)
    }

    /// The bytes of an `ArrayBuffer` or of a view.
    fn binary(&self, o: &Object) -> Option<&'a [u8]> {
        if o.kind == "ArrayBuffer" {
            return self.buffer(o.at);
        }
        let (name, at) = self.string(o.at)?;
        let at = self.eat(at, b',')?;
        let bytes = self.buffer(self.object(at).filter(|b| b.kind == "ArrayBuffer")?.at)?;
        let offset = self.number(self.field(at, 1)?)? as usize;
        let length = self.number(self.field(at, 2)?)? as usize;
        let name = String::from_utf16_lossy(&name);
        let size = ["8", "16", "32", "64"].iter().find(|bits| name.contains(**bits)).map_or(1, |bits| bits.parse::<usize>().unwrap_or(8) / 8);
        bytes.get(offset..offset.checked_add(length.checked_mul(size)?)?)
    }

    /// Evaluates a key path that is a string.
    fn find(&self, path: &str) -> Option<Found> {
        // The root is the first value of the text.
        let mut at = Found::At(1);
        if !path.is_empty() {
            for name in path.split('.') {
                at = match at {
                    Found::At(at) => self.step(at, name)?,
                    Found::Text(s) if name == "length" => Found::Number(s.len() as f64),
                    _ => return None,
                };
            }
        }
        Some(at)
    }

    /// Adds the key of a value to `out` ("convert a value to a key"). `None`: the value is not a valid key.
    fn add_key(&self, found: Found, out: &mut KeyBuilder) -> Option<()> {
        let start = match found {
            Found::Undefined => return None,
            Found::Number(n) => {
                out.number(n);
                return Some(());
            }
            Found::Text(s) => {
                out.string(&s);
                return Some(());
            }
            Found::At(at) => at,
        };
        // The arrays around the value: the number of the record, the position of the next entry, the index, and
        // the length.
        let mut open: Vec<(usize, usize, usize, usize)> = Vec::new();
        let mut around = HashSet::new();
        let mut next = Some(start);
        loop {
            if let Some(at) = next.take() {
                self.fuel.bytes(VALUE_BYTES).ok()?;
                match *self.text.get(at)? {
                    b'"' => {
                        let (s, _) = self.string(at)?;
                        if !out.has_room(s.len()) {
                            return None;
                        }
                        out.string(&s);
                    }
                    b'[' => {
                        let o = self.object(at)?;
                        match o.kind {
                            "Date" => out.date(self.any_number(o.at).filter(|t| !t.is_nan())?),
                            "ArrayBuffer" | "View" => {
                                let bytes = self.binary(&o)?;
                                if !out.has_room(bytes.len()) {
                                    return None;
                                }
                                out.binary(bytes);
                            }
                            "Array" => {
                                let id = self.record(at)?;
                                if open.len() >= MAX_KEY_DEPTH || !around.insert(id) {
                                    return None;
                                }
                                out.open();
                                open.push((id, self.eat(self.entries(&o)?, b'[')?, 0, self.number(o.at)? as usize));
                            }
                            _ => return None,
                        }
                    }
                    _ => out.number(self.any_number(at).filter(|n| !n.is_nan())?),
                }
            }
            if !out.has_room(0) {
                return None;
            }
            let Some((id, at, index, length)) = open.last_mut() else { return Some(()) };
            if index == length {
                out.close();
                around.remove(id);
                open.pop();
                continue;
            }
            // The entries start with the indexes in their order. Another name here is a hole.
            let key = self.eat(*at, b'[')?;
            let after = self.skip_string(key)?;
            if self.text.get(key + 1..after - 1)? != index.to_string().as_bytes() {
                return None;
            }
            let value = self.eat(after, b',')?;
            let end = self.eat(self.skip(value)?, b']')?;
            *at = if self.text.get(end) == Some(&b',') { end + 1 } else { end };
            *index += 1;
            next = Some(value);
        }
    }

    /// The key that a key path gives for the value ("extract a key from a value using a key path").
    /// `None`: there is no value. `Some(None)`: the value is not a valid key.
    pub(crate) fn key(&self, path: &KeyPath) -> Option<Option<Key>> {
        let mut out = KeyBuilder::default();
        match path {
            KeyPath::One(path) => {
                let found = self.find(path)?;
                Some(self.add_key(found, &mut out).and_then(|()| out.finish()))
            }
            KeyPath::Many(list) => {
                out.open();
                for path in list {
                    let found = self.find(path)?;
                    if self.add_key(found, &mut out).is_none() {
                        return Some(None);
                    }
                }
                out.close();
                Some(out.finish())
            }
        }
    }

    /// The keys of the value for an index, in their order. `multi`: each value of an array is a key of its own, and
    /// a value that is not a valid key gives no key. The keys have at most `room` bytes: the values of an array can
    /// share one large array, so a small text can give many large keys.
    pub(crate) fn index_keys(&self, path: &KeyPath, multi: bool, room: usize) -> Result<Vec<Key>, Failure> {
        let out = self.keys_in(path, multi, room);
        if self.fuel.is_empty() { Err(OVER) } else { out }
    }

    fn keys_in(&self, path: &KeyPath, multi: bool, room: usize) -> Result<Vec<Key>, Failure> {
        if let (true, KeyPath::One(text)) = (multi, path) {
            if let Some(Found::At(at)) = self.find(text) {
                if let Some(o) = self.object(at).filter(|o| o.kind == "Array") {
                    let mut out = BTreeSet::new();
                    let mut bytes = 0;
                    // The records that gave their key already.
                    let mut seen = HashSet::new();
                    self.each_element(&o, |at| {
                        if bytes > room || self.record(at).is_some_and(|r| !seen.insert(r)) {
                            return;
                        }
                        let mut key = KeyBuilder::default();
                        if let Some(key) = self.add_key(Found::At(at), &mut key).and_then(|()| key.finish()) {
                            let size = key.bytes().len();
                            bytes += if out.insert(key) { size } else { 0 };
                        }
                    });
                    return if bytes > room { Err("QuotaExceededError") } else { Ok(out.into_iter().collect()) };
                }
            }
        }
        Ok(self.key(path).flatten().into_iter().collect())
    }

    /// Calls `f` with the position of each value of an array that has an index as its name.
    fn each_element(&self, o: &Object, mut f: impl FnMut(usize)) -> Option<()> {
        let mut at = self.eat(self.entries(o)?, b'[')?;
        loop {
            let key = self.eat(at, b'[')?;
            let after = self.skip_string(key)?;
            let value = self.eat(after, b',')?;
            if self.text.get(key + 1..after - 1)?.iter().all(u8::is_ascii_digit) {
                f(value);
            }
            at = self.eat(self.eat(self.skip(value)?, b']')?, b',')?;
        }
    }

    /// The object that gets the key of a key generator, and the names of the path that are not there.
    /// `None`: the key cannot go into the value.
    fn place<'p>(&self, path: &'p str) -> Option<(Object, Vec<&'p str>)> {
        let names: Vec<&str> = path.split('.').collect();
        let mut at = 1;
        for (i, name) in names.iter().enumerate() {
            let o = self.object(at).filter(|o| matches!(o.kind, "Object" | "Array"))?;
            match self.entry(&o, name) {
                Some(value) if i + 1 < names.len() => at = value,
                _ => return Some((o, names[i..].to_vec())),
            }
        }
        None
    }

    /// "Check that a key could be injected into a value".
    pub(crate) fn takes_key(&self, path: &str) -> bool {
        self.place(path).is_some()
    }

    /// The text of the value with the number of a key generator at the key path ("inject a key into a value").
    pub(crate) fn with_key(&self, path: &str, number: f64) -> Option<String> {
        let (o, names) = self.place(path)?;
        let quoted = |name: &str| format!("\"{name}\"");
        let text = std::str::from_utf8(self.text).ok()?;
        // A name of a key path has no character that JSON escapes. The last name gets the number, and each
        // other name gets a new object.
        let around = names.len() - 1;
        let mut records = String::new();
        let mut entry = String::new();
        let first_new = self.records.len();
        for (i, name) in names.iter().enumerate() {
            let value = if i < around { format!("[{}]", first_new + i) } else { number.to_string() };
            let pair = format!("[{},{value}]", quoted(name));
            if i == 0 {
                entry = pair;
            } else {
                records.push_str(&format!(",[\"Object\",[{pair}]]"));
            }
        }
        let list = self.entries(&o)?;
        let end = self.skip(list)? - 1;
        let comma = if end > list + 1 { "," } else { "" };
        Some(format!("{}{comma}{entry}{}{records}{}", &text[..end], &text[end..self.end], &text[self.end..]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(path: &str) -> KeyPath {
        KeyPath::One(path.to_string())
    }

    #[test]
    fn a_key_path_reads_the_text_of_a_clone() {
        let fuel = Fuel::new(u64::MAX);
        // { a: { b: [1, 'x'] }, 'é"': 2, u: undefined, when: Date(5), s: 'four' }
        let text = r#"[[0],[["Object",[["a",[1]],["é\"",2],["u",{"t":"u"}],["when",[3]],["s","four"],["inf",{"t":"n","v":"-Infinity"}]]],["Object",[["b",[2]]]],["Array",2,[["0",1],["1","x"]]],["Date",5]],[]]"#;
        let c = Clone::new(text, &[], &fuel).expect("a text");
        let mut b = KeyBuilder::default();
        b.open();
        b.number(1.0);
        b.string(&[b'x' as u16]);
        b.close();
        assert_eq!(c.key(&one("a.b")), Some(b.finish()));
        assert_eq!(c.key(&one("s.length")), Some(Some(Key::number(4.0))));
        assert_eq!(c.key(&one("a.b.length")), Some(Some(Key::number(2.0))));
        assert_eq!(c.key(&one("inf")), Some(Some(Key::number(f64::NEG_INFINITY))));
        assert_eq!(c.key(&one("u")), Some(None));
        assert_eq!(c.key(&one("none")), None);
        assert_eq!(c.key(&one("a")), Some(None));
        assert_eq!(c.key(&KeyPath::Many(vec!["s.length".into(), "none".into()])), None);
        assert_eq!(c.index_keys(&one("a.b"), true, 1000).expect("keys").len(), 2);
        assert!(c.takes_key("a.c") && c.takes_key("x.y.z") && !c.takes_key("s.x") && !c.takes_key("when.x"));
        let with = c.with_key("x.y.z", 7.0).expect("a place");
        let c = Clone::new(&with, &[], &fuel).expect("a text");
        assert_eq!(c.key(&one("x.y.z")), Some(Some(Key::number(7.0))));
        assert_eq!(c.key(&one("s.length")), Some(Some(Key::number(4.0))));
        let empty = Clone::new(r#"[[0],[["Object",[]]],[]]"#, &[], &fuel).expect("a text").with_key("id", 1.0);
        assert_eq!(empty.as_deref(), Some(r#"[[0],[["Object",[["id",1]]]],[]]"#));
    }

    #[test]
    fn arrays_with_cycles_and_holes_are_not_keys() {
        let fuel = Fuel::new(u64::MAX);
        for (text, ok) in [
            (r#"[[0],[["Array",1,[["0",[0]]]]],[]]"#, false),
            (r#"[[0],[["Array",2,[["0",1]]]],[]]"#, false),
            (r#"[[0],[["Array",2,[["1",1]]]],[]]"#, false),
            (r#"[[0],[["Array",2,[["0",[1]],["1",[1]]]],["Array",0,[]]],[]]"#, true),
            (r#"[[0],[["Array",1,[["0",1],["name",2]]]],[]]"#, true),
        ] {
            let c = Clone::new(text, &[], &fuel).expect("a text");
            assert_eq!(c.key(&one("")).flatten().is_some(), ok, "{text}");
        }
    }

    /// The text can come from a host: no text makes a function panic.
    #[test]
    fn a_damaged_text_gives_no_key() {
        let fuel = Fuel::new(u64::MAX);
        let text = r#"[[0],[["Object",[["a",[1]],["b",[2]],["c",[3]]]],["File",0,null,"t","n",5],["View","Uint16Array",[4],0,2],["Array",1,[["0",1]]],["ArrayBuffer",0]],[]]"#;
        let buffers = [Rc::from([1u8, 2, 3, 4].as_slice())];
        let paths = ["a.size", "a.name", "a.lastModified", "b", "c", "c.length", "a.b.c"];
        let try_all = |text: &str| {
            let Some(c) = Clone::new(text, &buffers, &fuel) else { return 0 };
            let mut keys = 0;
            for p in paths {
                keys += c.index_keys(&one(p), true, 1000).expect("keys").len();
                let _ = c.with_key(p, 1.0);
            }
            keys
        };
        assert_eq!(try_all(text), 6);
        for end in 0..text.len() {
            try_all(&text[..end]);
            for c in ["[", "]", "\"", "\\", "9", ",", "{", "-"] {
                try_all(&format!("{}{c}{}", &text[..end], &text[end + 1..]));
            }
        }
    }
}
