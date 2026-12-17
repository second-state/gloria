//! The reader of the binary format: numbers, names, and the types.

use super::types::*;

/// An error in a module: the message and the place in the bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct WasmError {
    pub message: String,
    pub at: usize,
}

impl std::fmt::Display for WasmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} @+{}", self.message, self.at)
    }
}

pub type WasmResult<T> = Result<T, WasmError>;

/// A position in the bytes of a module. No read goes past `end`.
#[derive(Clone)]
pub struct Reader<'a> {
    bytes: &'a [u8],
    pub pos: usize,
    pub end: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { bytes, pos: 0, end: bytes.len() }
    }

    /// A reader for a part of the bytes. A part that is not in the bytes is empty.
    pub fn part(bytes: &'a [u8], start: usize, end: usize) -> Reader<'a> {
        let end = end.min(bytes.len());
        Reader { bytes, pos: start.min(end), end }
    }

    #[cold]
    pub fn err<T>(&self, message: impl Into<String>) -> WasmResult<T> {
        Err(WasmError { message: message.into(), at: self.pos })
    }

    pub fn is_empty(&self) -> bool {
        self.pos >= self.end
    }

    pub fn remaining(&self) -> usize {
        self.end - self.pos
    }

    #[inline]
    pub fn u8(&mut self) -> WasmResult<u8> {
        if self.pos < self.end {
            let b = self.bytes[self.pos];
            self.pos += 1;
            return Ok(b);
        }
        self.err("unexpected end")
    }

    /// The next byte. The position does not change.
    pub fn peek(&self) -> Option<u8> {
        (self.pos < self.end).then(|| self.bytes[self.pos])
    }

    pub fn take(&mut self, n: usize) -> WasmResult<&'a [u8]> {
        if n > self.remaining() {
            return self.err(format!("expected {n} bytes, but only {} bytes remain", self.remaining()));
        }
        let s = &self.bytes[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    /// An unsigned LEB128 number of 32 bits. A number that is too long, or that has bits above bit 31, is an error.
    #[inline]
    pub fn u32(&mut self) -> WasmResult<u32> {
        let b = self.u8()?;
        if b < 0x80 {
            return Ok(b as u32);
        }
        let mut v = (b & 0x7f) as u32;
        for shift in [7, 14, 21, 28] {
            let b = self.u8()?;
            v |= ((b & 0x7f) as u32) << shift;
            if shift == 28 && b > 0x0f {
                return self.err("invalid LEB128: the number does not fit in 32 bits");
            }
            if b < 0x80 {
                return Ok(v);
            }
        }
        self.err("invalid LEB128: the number is too long")
    }

    /// A signed LEB128 number of `bits` bits.
    pub fn signed(&mut self, bits: u32) -> WasmResult<i64> {
        let mut v = 0i64;
        let mut shift = 0;
        loop {
            let b = self.u8()?;
            v |= ((b & 0x7f) as i64) << shift;
            let used = shift + 7;
            if used >= bits {
                // The last byte: the bits above the number must be copies of the sign bit.
                let keep = bits - shift;
                let rest = ((b << 1) as i8 >> 1) >> (keep - 1);
                if b >= 0x80 || (rest != 0 && rest != -1) {
                    return self.err(format!("invalid LEB128: the number does not fit in {bits} bits"));
                }
                return Ok(if bits < 64 { v << (64 - bits) >> (64 - bits) } else { v });
            }
            if b < 0x80 {
                return Ok(v << (64 - used) >> (64 - used));
            }
            shift = used;
        }
    }

    pub fn i32(&mut self) -> WasmResult<i32> {
        Ok(self.signed(32)? as i32)
    }

    pub fn i64(&mut self) -> WasmResult<i64> {
        self.signed(64)
    }

    pub fn fixed32(&mut self) -> WasmResult<u32> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn fixed64(&mut self) -> WasmResult<u64> {
        let lo = self.fixed32()? as u64;
        Ok(lo | (self.fixed32()? as u64) << 32)
    }

    pub fn name(&mut self) -> WasmResult<Box<str>> {
        let n = self.u32()? as usize;
        let at = self.pos;
        let b = self.take(n)?;
        match std::str::from_utf8(b) {
            Ok(s) => Ok(s.into()),
            Err(_) => Err(WasmError { message: "invalid UTF-8 in a name".into(), at }),
        }
    }

    /// The number of items of a list. `most` is the limit, and `what` names the items.
    pub fn count(&mut self, most: u32, what: &str) -> WasmResult<u32> {
        let n = self.u32()?;
        if n > most {
            return self.err(format!("{what} count of {n} exceeds internal limit of {most}"));
        }
        Ok(n)
    }

    pub fn val_type(&mut self) -> WasmResult<ValType> {
        let b = self.u8()?;
        match b {
            0x7f => Ok(ValType::I32),
            0x7e => Ok(ValType::I64),
            0x7d => Ok(ValType::F32),
            0x7c => Ok(ValType::F64),
            0x7b => Ok(ValType::V128),
            0x63 => self.heap_type(),
            0x70 | 0x6f | 0x69 => {
                self.pos -= 1;
                self.heap_type()
            }
            0x64 | 0x65..=0x68 | 0x6a..=0x6e | 0x71..=0x74 => {
                self.pos -= 1;
                self.err(format!("invalid value type 0x{b:02x}: the typed references of the GC proposal are not implemented"))
            }
            _ => {
                self.pos -= 1;
                self.err(format!("invalid value type 0x{b:02x}"))
            }
        }
    }

    /// The type of the references to an abstract heap type.
    pub fn heap_type(&mut self) -> WasmResult<ValType> {
        match self.u8()? {
            0x70 => Ok(ValType::FuncRef),
            0x6f => Ok(ValType::ExternRef),
            0x69 => Ok(ValType::ExnRef),
            b => {
                self.pos -= 1;
                self.err(format!("invalid heap type 0x{b:02x}: the typed references of the GC proposal are not implemented"))
            }
        }
    }

    pub fn ref_type(&mut self) -> WasmResult<ValType> {
        let t = self.val_type()?;
        if !t.is_ref() {
            return self.err(format!("the type {} is not a reference type", t.name()));
        }
        Ok(t)
    }

    fn limits(&mut self, most: u32, what: &str) -> WasmResult<Limits> {
        let flags = self.u8()?;
        match flags {
            0 | 1 => {}
            2 | 3 if what == "memory" => return self.err("shared memories are not implemented (the threads proposal)"),
            4..=7 => return self.err(format!("a {what} with 64-bit addresses is not implemented (the memory64 proposal)")),
            8..=15 if what == "memory" => return self.err("custom page sizes are not implemented"),
            _ => return self.err(format!("invalid {what} limits flags 0x{flags:02x}")),
        }
        let min = self.u32()?;
        let max = if flags & 1 != 0 { Some(self.u32()?) } else { None };
        if min > most {
            return self.err(format!("initial {what} size ({min}) is larger than implementation limit ({most})"));
        }
        if max.is_some_and(|m| m < min) {
            return self.err(format!("maximum {what} size is lower than the initial size"));
        }
        Ok(Limits { min, max })
    }

    pub fn table_type(&mut self) -> WasmResult<TableType> {
        let elem = self.ref_type()?;
        Ok(TableType { elem, limits: self.limits(MAX_TABLE_SIZE, "table")? })
    }

    pub fn memory_type(&mut self) -> WasmResult<Limits> {
        let l = self.limits(MAX_PAGES, "memory")?;
        if l.max.is_some_and(|m| m > MAX_PAGES) {
            return self.err(format!("maximum memory size is larger than implementation limit ({MAX_PAGES} pages)"));
        }
        Ok(l)
    }

    pub fn global_type(&mut self) -> WasmResult<GlobalType> {
        let ty = self.val_type()?;
        let mutable = match self.u8()? {
            0 => false,
            1 => true,
            2 | 3 => return self.err("shared globals are not implemented"),
            b => return self.err(format!("invalid mutability bit 0x{b:02x}")),
        };
        Ok(GlobalType { ty, mutable })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leb128_numbers_have_a_strict_form() {
        let u = |b: &[u8]| Reader::new(b).u32();
        assert_eq!(u(&[0xff, 0xff, 0xff, 0xff, 0x0f]), Ok(u32::MAX));
        assert!(u(&[0xff, 0xff, 0xff, 0xff, 0x1f]).is_err());
        assert!(u(&[0x80, 0x80, 0x80, 0x80, 0x80, 0x00]).is_err());
        assert!(u(&[0x80, 0x80]).is_err());
        let i = |b: &[u8]| Reader::new(b).i32();
        assert_eq!(i(&[0x7f]), Ok(-1));
        assert_eq!(i(&[0x80, 0x80, 0x80, 0x80, 0x78]), Ok(i32::MIN));
        assert_eq!(i(&[0xff, 0xff, 0xff, 0xff, 0x07]), Ok(i32::MAX));
        assert!(i(&[0xff, 0xff, 0xff, 0xff, 0x0f]).is_err());
        assert!(i(&[0x80, 0x80, 0x80, 0x80, 0x70]).is_err());
        let l = |b: &[u8]| Reader::new(b).i64();
        assert_eq!(l(&[0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x7f]), Ok(i64::MIN));
        assert_eq!(l(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]), Ok(i64::MAX));
        assert!(l(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01]).is_err());
        assert_eq!(l(&[0x80, 0x7f]), Ok(-128));
    }
}
