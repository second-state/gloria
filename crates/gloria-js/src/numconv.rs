//! Conversion between numbers and strings, in the format that the specification defines.

/// `Number::toString(10)`: the shortest decimal string that reads back as the same number.
pub fn number_to_string(v: f64) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v == 0.0 {
        return "0".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if v.fract() == 0.0 && v.abs() < 1e15 {
        return format!("{}", v as i64);
    }
    // Rust `{:e}` gives the shortest digit string: d.ddde±x.
    let s = format!("{:e}", v.abs());
    let (mant, exp) = s.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let n = exp + 1;
    let mut out = String::new();
    if v < 0.0 {
        out.push('-');
    }
    if k <= n && n <= 21 {
        out.push_str(&digits);
        out.extend(std::iter::repeat_n('0', (n - k) as usize));
    } else if 0 < n && n <= 21 {
        out.push_str(&digits[..n as usize]);
        out.push('.');
        out.push_str(&digits[n as usize..]);
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', (-n) as usize));
        out.push_str(&digits);
    } else {
        out.push_str(&digits[..1]);
        if k > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        out.push(if n - 1 < 0 { '-' } else { '+' });
        out.push_str(&(n - 1).abs().to_string());
    }
    out
}

pub fn is_js_whitespace(c: u16) -> bool {
    matches!(
        c,
        0x09 | 0x0A | 0x0B | 0x0C | 0x0D | 0x20 | 0xA0 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000 | 0xFEFF
    )
}

pub fn trim(s: &[u16]) -> &[u16] {
    let mut a = 0;
    let mut b = s.len();
    while a < b && is_js_whitespace(s[a]) {
        a += 1;
    }
    while b > a && is_js_whitespace(s[b - 1]) {
        b -= 1;
    }
    &s[a..b]
}

/// Recognize the decimal notation: `[+-] digits [. digits] [e [+-] digits]`. Returns the number of characters matched.
fn decimal_prefix(s: &[u8]) -> usize {
    let mut i = 0;
    if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
        i += 1;
    }
    let int_start = i;
    while i < s.len() && s[i].is_ascii_digit() {
        i += 1;
    }
    let int_digits = i - int_start;
    let mut frac_digits = 0;
    if i < s.len() && s[i] == b'.' {
        let save = i;
        i += 1;
        let fs = i;
        while i < s.len() && s[i].is_ascii_digit() {
            i += 1;
        }
        frac_digits = i - fs;
        if int_digits == 0 && frac_digits == 0 {
            i = save;
        }
    }
    if int_digits == 0 && frac_digits == 0 {
        return 0;
    }
    if i < s.len() && (s[i] == b'e' || s[i] == b'E') {
        let save = i;
        i += 1;
        if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
            i += 1;
        }
        let es = i;
        while i < s.len() && s[i].is_ascii_digit() {
            i += 1;
        }
        if i == es {
            i = save;
        }
    }
    i
}

fn parse_radix(digits: &[u8], radix: u32) -> Option<f64> {
    if digits.is_empty() {
        return None;
    }
    let mut v = 0f64;
    for &d in digits {
        let x = (d as char).to_digit(radix)?;
        v = v * radix as f64 + x as f64;
    }
    Some(v)
}

/// The specification StringToNumber.
pub fn string_to_number(s: &[u16]) -> f64 {
    let t = trim(s);
    if t.is_empty() {
        return 0.0;
    }
    if t.iter().any(|c| *c > 127) {
        return f64::NAN;
    }
    let b: Vec<u8> = t.iter().map(|c| *c as u8).collect();
    if b.len() > 2 && b[0] == b'0' {
        let radix = match b[1] {
            b'x' | b'X' => 16,
            b'o' | b'O' => 8,
            b'b' | b'B' => 2,
            _ => 0,
        };
        if radix != 0 {
            return parse_radix(&b[2..], radix).unwrap_or(f64::NAN);
        }
    }
    match &b[..] {
        b"Infinity" | b"+Infinity" => return f64::INFINITY,
        b"-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    if decimal_prefix(&b) != b.len() {
        return f64::NAN;
    }
    std::str::from_utf8(&b).ok().and_then(|s| s.parse::<f64>().ok()).unwrap_or(f64::NAN)
}

/// `parseFloat`: take the longest valid prefix.
pub fn parse_float(s: &[u16]) -> f64 {
    let mut a = 0;
    while a < s.len() && is_js_whitespace(s[a]) {
        a += 1;
    }
    let b: Vec<u8> = s[a..].iter().take_while(|c| **c < 128).map(|c| *c as u8).collect();
    for (pre, v) in [(&b"Infinity"[..], f64::INFINITY), (b"+Infinity", f64::INFINITY), (b"-Infinity", f64::NEG_INFINITY)] {
        if b.starts_with(pre) {
            return v;
        }
    }
    let n = decimal_prefix(&b);
    if n == 0 {
        return f64::NAN;
    }
    std::str::from_utf8(&b[..n]).ok().and_then(|s| s.parse::<f64>().ok()).unwrap_or(f64::NAN)
}

/// `parseInt`. When `radix` is 0, the function decides the radix itself.
pub fn parse_int(s: &[u16], radix: i32) -> f64 {
    let mut i = 0;
    while i < s.len() && is_js_whitespace(s[i]) {
        i += 1;
    }
    let mut neg = false;
    if i < s.len() && (s[i] == b'+' as u16 || s[i] == b'-' as u16) {
        neg = s[i] == b'-' as u16;
        i += 1;
    }
    let mut radix = radix;
    let mut strip = true;
    if radix != 0 {
        if !(2..=36).contains(&radix) {
            return f64::NAN;
        }
        if radix != 16 {
            strip = false;
        }
    } else {
        radix = 10;
    }
    if strip && i + 1 < s.len() && s[i] == b'0' as u16 && (s[i + 1] == b'x' as u16 || s[i + 1] == b'X' as u16) {
        i += 2;
        radix = 16;
    }
    let mut v = 0f64;
    let mut any = false;
    while i < s.len() {
        let Some(d) = char::from_u32(s[i] as u32).and_then(|c| c.to_digit(radix as u32)) else { break };
        v = v * radix as f64 + d as f64;
        any = true;
        i += 1;
    }
    if !any {
        return f64::NAN;
    }
    if neg {
        -v
    } else {
        v
    }
}

/// `Number.prototype.toString(radix)`, where radix is not 10.
pub fn number_to_radix(v: f64, radix: u32) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if v == 0.0 {
        return "0".into();
    }
    let neg = v < 0.0;
    let v = v.abs();
    let mut int = v.trunc();
    let mut frac = v - int;
    let digit = |d: u32| char::from_digit(d, radix).unwrap();
    let mut int_s = Vec::new();
    if int == 0.0 {
        int_s.push('0');
    }
    while int > 0.0 {
        let d = (int % radix as f64) as u32;
        int_s.push(digit(d));
        int = (int / radix as f64).trunc();
    }
    int_s.reverse();
    let mut out: String = if neg { "-".into() } else { String::new() };
    out.extend(int_s);
    if frac > 0.0 {
        out.push('.');
        // The fraction part has at most 52 digits. This is enough to tell two adjacent numbers apart.
        let mut n = 0;
        while frac > 0.0 && n < 52 {
            frac *= radix as f64;
            let d = frac.trunc();
            out.push(digit(d as u32));
            frac -= d;
            n += 1;
        }
    }
    out
}

pub fn to_int32(f: f64) -> i32 {
    if f.is_finite() && f.abs() < 2147483648.0 {
        return f as i32;
    }
    to_uint32(f) as i32
}

pub fn to_uint32(f: f64) -> u32 {
    if !f.is_finite() {
        return 0;
    }
    let m = f.trunc().rem_euclid(4294967296.0);
    m as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn test_number_to_string() {
        for (v, s) in [
            (1.0, "1"),
            (-1.5, "-1.5"),
            (0.1, "0.1"),
            (1e21, "1e+21"),
            (1e20, "100000000000000000000"),
            (123456789012345680000.0, "123456789012345680000"),
            (1e-7, "1e-7"),
            (0.000001, "0.000001"),
            (1.5e-10, "1.5e-10"),
            (5e-324, "5e-324"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
            (-0.0, "0"),
            (4294967296.0, "4294967296"),
        ] {
            assert_eq!(number_to_string(v), s);
        }
    }

    #[test]
    fn test_string_to_number() {
        assert_eq!(string_to_number(&u("  12  ")), 12.0);
        assert_eq!(string_to_number(&u("")), 0.0);
        assert_eq!(string_to_number(&u("0x10")), 16.0);
        assert_eq!(string_to_number(&u("1e3")), 1000.0);
        assert_eq!(string_to_number(&u(".5")), 0.5);
        assert_eq!(string_to_number(&u("5.")), 5.0);
        assert!(string_to_number(&u("inf")).is_nan());
        assert!(string_to_number(&u("1px")).is_nan());
        assert!(string_to_number(&u("-0x10")).is_nan());
        assert_eq!(string_to_number(&u("-Infinity")), f64::NEG_INFINITY);
        assert_eq!(parse_int(&u("  -0x1F"), 0), -31.0);
        assert_eq!(parse_int(&u("12px"), 10), 12.0);
        assert_eq!(parse_float(&u("3.14abc")), 3.14);
        assert_eq!(to_int32(4294967295.0), -1);
        assert_eq!(to_uint32(-1.0), 4294967295);
        assert_eq!(number_to_radix(255.0, 16), "ff");
        assert_eq!(number_to_radix(0.5, 2), "0.1");
    }
}
