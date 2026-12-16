//! Path data: the parser of the `d` attribute, the basic shapes as paths, and the conversion of a path to lines.

/// One segment of a path. The coordinates are absolute. The parser converts each curve to a cubic curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    /// The two control points and the end point.
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

pub(crate) struct Scan<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Scan<'a> {
    pub(crate) fn new(text: &'a str) -> Scan<'a> {
        Scan { s: text.as_bytes(), i: 0 }
    }

    /// Reads the letter of a command.
    pub(crate) fn command(&mut self) -> Option<u8> {
        self.skip();
        let letter = self.s.get(self.i).copied().filter(u8::is_ascii_alphabetic)?;
        self.i += 1;
        Some(letter)
    }

    pub(crate) fn at_end(&mut self) -> bool {
        self.skip();
        self.i >= self.s.len()
    }

    fn skip(&mut self) {
        while self.s.get(self.i).is_some_and(|c| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0C | b',')) {
            self.i += 1;
        }
    }

    fn digits(&mut self) -> usize {
        let start = self.i;
        while self.s.get(self.i).is_some_and(u8::is_ascii_digit) {
            self.i += 1;
        }
        self.i - start
    }

    /// Reads a number: a sign, digits, a fraction, and an exponent.
    pub(crate) fn number(&mut self) -> Option<f32> {
        self.skip();
        let start = self.i;
        if matches!(self.s.get(self.i), Some(b'+' | b'-')) {
            self.i += 1;
        }
        let mut count = self.digits();
        if self.s.get(self.i) == Some(&b'.') {
            self.i += 1;
            count += self.digits();
        }
        if count == 0 {
            self.i = start;
            return None;
        }
        if matches!(self.s.get(self.i), Some(b'e' | b'E')) {
            let mark = self.i;
            self.i += 1;
            if matches!(self.s.get(self.i), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if self.digits() == 0 {
                self.i = mark;
            }
        }
        let value: f32 = std::str::from_utf8(&self.s[start..self.i]).ok()?.parse().ok()?;
        value.is_finite().then_some(value)
    }

    /// Reads a flag of an arc: `0` or `1`. A flag needs no separator after it.
    pub(crate) fn flag(&mut self) -> Option<bool> {
        self.skip();
        let flag = match self.s.get(self.i)? {
            b'0' => false,
            b'1' => true,
            _ => return None,
        };
        self.i += 1;
        Some(flag)
    }
}

/// Parses a list of numbers with spaces or commas between them (`points`, `viewBox`, `stroke-dasharray`).
/// The list stops at the first text that is not a number.
pub fn numbers(text: &str, limit: usize) -> Vec<f32> {
    let mut scan = Scan { s: text.as_bytes(), i: 0 };
    let mut out = Vec::new();
    while out.len() < limit {
        match scan.number() {
            Some(v) => out.push(v),
            None => break,
        }
    }
    out
}

/// The place of a number in the text of a `template`.
pub(super) const PLACE: char = '\u{1}';

/// Splits a value into the text around its numbers and the numbers, for an animation between two values. Two values
/// with the same text can have values between them. `path`: the text is path data, and the flags of an arc are a part
/// of the text. `None`: the value has no number, or it has more than `limit`.
pub(super) fn template(text: &str, path: bool, limit: usize) -> Option<(String, Vec<f32>)> {
    let mut scan = Scan::new(text);
    let (mut out, mut numbers) = (String::new(), Vec::new());
    // The number of arguments after the last `A` of path data.
    let mut arc: Option<usize> = None;
    while !scan.at_end() {
        let before = text[..scan.i].chars().next_back();
        // A digit in a name is not a number.
        let in_name = !path && before.is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '#' | '.') || !c.is_ascii());
        if let Some(n) = arc.filter(|n| matches!(n % 7, 3 | 4)) {
            let flag = scan.flag()?;
            out.push(if flag { '1' } else { '0' });
            arc = Some(n + 1);
            continue;
        }
        if let Some(v) = (!in_name).then(|| scan.number()).flatten() {
            if numbers.len() >= limit {
                return None;
            }
            numbers.push(v);
            out.push(PLACE);
            arc = arc.map(|n| n + 1);
            // User units are pixels.
            if !path && text[scan.i..].starts_with("px") {
                scan.i += 2;
            }
            continue;
        }
        let c = text[scan.i..].chars().next()?;
        scan.i += c.len_utf8();
        if path {
            arc = matches!(c, 'A' | 'a').then_some(0);
        } else if before.is_some_and(|b| b.is_ascii_whitespace()) && !out.ends_with(PLACE) {
            out.push(' ');
        }
        out.push(c);
    }
    (!numbers.is_empty()).then_some((out, numbers))
}

/// The text of a `template` with other numbers.
pub(super) fn fill(template: &str, numbers: &[f32]) -> String {
    use std::fmt::Write;
    let mut numbers = numbers.iter();
    let mut out = String::with_capacity(template.len() * 4);
    let mut digit = false;
    for c in template.chars() {
        if c == PLACE {
            let v = numbers.next().copied().unwrap_or(0.0);
            let _ = write!(out, "{}{v}", if digit { " " } else { "" });
            digit = true;
        } else {
            let flag = c.is_ascii_digit();
            if digit && flag {
                out.push(' ');
            }
            out.push(c);
            digit = flag;
        }
    }
    out
}

/// The path data of the text `path("...")`.
pub(crate) fn path_string(text: &str) -> Option<&str> {
    text.strip_prefix("path(\"")?.strip_suffix("\")")
}

/// The text between two values of a property of CSS. `None`: the texts around their numbers are different.
pub(crate) fn text_between(a: &str, b: &str, t: f32) -> Option<String> {
    if let Some((a, b)) = path_string(a).zip(path_string(b)) {
        let ((text, x), (other, y)) = (template(a, true, 8000)?, template(b, true, 8000)?);
        let numbers: Vec<f32> = x.iter().zip(&y).map(|(x, y)| x + (y - x) * t).collect();
        return (text == other).then(|| {
            // A space is around each command, as in the text of a computed value.
            let spaced: String = text.chars().flat_map(|c| [c, ' ']).collect();
            format!("path(\"{}\")", fill(spaced.trim_ascii_end(), &numbers).replace("  ", " "))
        });
    }
    let ((text, x), (other, y)) = (template(a, false, 1000)?, template(b, false, 1000)?);
    let numbers: Vec<f32> = x.iter().zip(&y).map(|(x, y)| x + (y - x) * t).collect();
    // `template` takes the unit `px` away.
    let unit = if a.contains("px") || b.contains("px") { text.replace(PLACE, "\u{1}px ") } else { text.clone() };
    (text == other).then(|| fill(unit.trim_ascii(), &numbers))
}

/// Parses path data. An error ends the path: the result has the segments before the error (SVG 2, section 9.5.4).
/// The result has at most `limit` segments.
pub fn parse_path(d: &str, limit: usize) -> Vec<Seg> {
    parse_path_with(d, limit, &mut |_| {})
}

/// `parse_path` that tells `end` the number of segments after each command. An arc is one command, and it can have
/// more than one segment.
pub fn parse_path_with(d: &str, limit: usize, end: &mut dyn FnMut(usize)) -> Vec<Seg> {
    let mut scan = Scan { s: d.as_bytes(), i: 0 };
    let mut out: Vec<Seg> = Vec::new();
    // The current point, the start of the subpath, and the last control point of a curve.
    let (mut cx, mut cy, mut sx, mut sy) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let mut control: Option<(f32, f32, bool)> = None;
    let mut command = 0u8;
    loop {
        scan.skip();
        let Some(&c) = scan.s.get(scan.i) else { break };
        if c.is_ascii_alphabetic() {
            command = c;
            scan.i += 1;
        } else if command == 0 || matches!(command, b'Z' | b'z') {
            break;
        }
        // The first segment must be a move.
        if out.is_empty() && !matches!(command, b'M' | b'm') {
            break;
        }
        if out.len() >= limit {
            break;
        }
        let relative = command.is_ascii_lowercase();
        let (ox, oy) = if relative { (cx, cy) } else { (0.0, 0.0) };
        macro_rules! num {
            () => {
                match scan.number() {
                    Some(v) => v,
                    None => break,
                }
            };
        }
        let mut next_control = None;
        match command.to_ascii_uppercase() {
            b'M' => {
                let (x, y) = (num!() + ox, num!() + oy);
                out.push(Seg::Move(x, y));
                (cx, cy, sx, sy) = (x, y, x, y);
                // The pairs after the first pair are lines.
                command = if relative { b'l' } else { b'L' };
            }
            b'L' => {
                let (x, y) = (num!() + ox, num!() + oy);
                out.push(Seg::Line(x, y));
                (cx, cy) = (x, y);
            }
            b'H' => {
                cx = num!() + ox;
                out.push(Seg::Line(cx, cy));
            }
            b'V' => {
                cy = num!() + oy;
                out.push(Seg::Line(cx, cy));
            }
            b'C' => {
                let (x1, y1, x2, y2, x, y) = (num!() + ox, num!() + oy, num!() + ox, num!() + oy, num!() + ox, num!() + oy);
                out.push(Seg::Cubic(x1, y1, x2, y2, x, y));
                next_control = Some((x2, y2, true));
                (cx, cy) = (x, y);
            }
            b'S' => {
                let (x2, y2, x, y) = (num!() + ox, num!() + oy, num!() + ox, num!() + oy);
                // The first control point is the reflection of the last control point of a cubic curve.
                let (x1, y1) = match control {
                    Some((px, py, true)) => (2.0 * cx - px, 2.0 * cy - py),
                    _ => (cx, cy),
                };
                out.push(Seg::Cubic(x1, y1, x2, y2, x, y));
                next_control = Some((x2, y2, true));
                (cx, cy) = (x, y);
            }
            b'Q' | b'T' => {
                let (qx, qy) = if command.eq_ignore_ascii_case(&b'Q') {
                    (num!() + ox, num!() + oy)
                } else {
                    match control {
                        Some((px, py, false)) => (2.0 * cx - px, 2.0 * cy - py),
                        _ => (cx, cy),
                    }
                };
                let (x, y) = (num!() + ox, num!() + oy);
                out.push(quadratic(cx, cy, qx, qy, x, y));
                next_control = Some((qx, qy, false));
                (cx, cy) = (x, y);
            }
            b'A' => {
                let (rx, ry, angle) = (num!(), num!(), num!());
                let (Some(large), Some(sweep)) = (scan.flag(), scan.flag()) else { break };
                let (x, y) = (num!() + ox, num!() + oy);
                arc(&mut out, (cx, cy), (rx, ry), angle, large, sweep, (x, y));
                (cx, cy) = (x, y);
            }
            b'Z' => {
                out.push(Seg::Close);
                (cx, cy) = (sx, sy);
            }
            _ => break,
        }
        control = next_control;
        end(out.len());
    }
    out.truncate(limit);
    out
}

/// A quadratic curve as a cubic curve.
pub(crate) fn quadratic(x0: f32, y0: f32, qx: f32, qy: f32, x: f32, y: f32) -> Seg {
    Seg::Cubic(x0 + (qx - x0) * 2.0 / 3.0, y0 + (qy - y0) * 2.0 / 3.0, x + (qx - x) * 2.0 / 3.0, y + (qy - y) * 2.0 / 3.0, x, y)
}

/// Converts an elliptical arc to cubic curves (SVG 2, appendix B.2.4: from the end points to the center).
/// Each curve covers at most a quarter turn.
pub fn arc(out: &mut Vec<Seg>, from: (f32, f32), radii: (f32, f32), angle: f32, large: bool, sweep: bool, to: (f32, f32)) {
    let (x0, y0, x, y) = (from.0 as f64, from.1 as f64, to.0 as f64, to.1 as f64);
    if x0 == x && y0 == y {
        return;
    }
    let (mut rx, mut ry) = (radii.0.abs() as f64, radii.1.abs() as f64);
    if rx == 0.0 || ry == 0.0 {
        out.push(Seg::Line(to.0, to.1));
        return;
    }
    let (sin, cos) = (angle as f64).to_radians().sin_cos();
    let (dx, dy) = ((x0 - x) / 2.0, (y0 - y) / 2.0);
    let (x1, y1) = (cos * dx + sin * dy, -sin * dx + cos * dy);
    // Radii that are too small grow until the arc reaches the end point.
    let lambda = (x1 * x1) / (rx * rx) + (y1 * y1) / (ry * ry);
    if lambda > 1.0 {
        rx *= lambda.sqrt();
        ry *= lambda.sqrt();
    }
    let num = rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1;
    let den = rx * rx * y1 * y1 + ry * ry * x1 * x1;
    let mut k = if den == 0.0 { 0.0 } else { (num / den).max(0.0).sqrt() };
    if large == sweep {
        k = -k;
    }
    let (cxp, cyp) = (k * rx * y1 / ry, -k * ry * x1 / rx);
    let (cx, cy) = (cos * cxp - sin * cyp + (x0 + x) / 2.0, sin * cxp + cos * cyp + (y0 + y) / 2.0);
    let start = ((y1 - cyp) / ry).atan2((x1 - cxp) / rx);
    let end = ((-y1 - cyp) / ry).atan2((-x1 - cxp) / rx);
    let mut delta = end - start;
    if !sweep && delta > 0.0 {
        delta -= std::f64::consts::TAU;
    } else if sweep && delta < 0.0 {
        delta += std::f64::consts::TAU;
    }
    let count = (delta.abs() / std::f64::consts::FRAC_PI_2 - 1e-9).ceil().clamp(1.0, 4.0);
    let step = delta / count;
    let t = 4.0 / 3.0 * (step / 4.0).tan();
    let point = |px: f64, py: f64| ((cx + rx * px * cos - ry * py * sin) as f32, (cy + rx * px * sin + ry * py * cos) as f32);
    for i in 0..count as usize {
        let a1 = start + step * i as f64;
        let a2 = a1 + step;
        let (s1, c1) = a1.sin_cos();
        let (s2, c2) = a2.sin_cos();
        let p1 = point(c1 - t * s1, s1 + t * c1);
        let p2 = point(c2 + t * s2, s2 - t * c2);
        // The last curve ends exactly at the end point of the arc.
        let p = if i + 1 == count as usize { to } else { point(c2, s2) };
        out.push(Seg::Cubic(p1.0, p1.1, p2.0, p2.1, p.0, p.1));
    }
}

/// The path of a rectangle with rounded corners. `rx` and `ry` are the radii after the rules of the `rect` element.
pub fn rect(x: f32, y: f32, w: f32, h: f32, rx: f32, ry: f32) -> Vec<Seg> {
    if !(w > 0.0 && h > 0.0) {
        return Vec::new();
    }
    let (rx, ry) = (rx.clamp(0.0, w / 2.0), ry.clamp(0.0, h / 2.0));
    if rx == 0.0 || ry == 0.0 {
        return vec![Seg::Move(x, y), Seg::Line(x + w, y), Seg::Line(x + w, y + h), Seg::Line(x, y + h), Seg::Close];
    }
    let mut out = vec![Seg::Move(x + rx, y), Seg::Line(x + w - rx, y)];
    arc(&mut out, (x + w - rx, y), (rx, ry), 0.0, false, true, (x + w, y + ry));
    out.push(Seg::Line(x + w, y + h - ry));
    arc(&mut out, (x + w, y + h - ry), (rx, ry), 0.0, false, true, (x + w - rx, y + h));
    out.push(Seg::Line(x + rx, y + h));
    arc(&mut out, (x + rx, y + h), (rx, ry), 0.0, false, true, (x, y + h - ry));
    out.push(Seg::Line(x, y + ry));
    arc(&mut out, (x, y + ry), (rx, ry), 0.0, false, true, (x + rx, y));
    out.push(Seg::Close);
    out
}

/// The path of an ellipse: four arcs, clockwise from the right end.
pub fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> Vec<Seg> {
    if !(rx > 0.0 && ry > 0.0) {
        return Vec::new();
    }
    let mut out = vec![Seg::Move(cx + rx, cy)];
    arc(&mut out, (cx + rx, cy), (rx, ry), 0.0, false, true, (cx, cy + ry));
    arc(&mut out, (cx, cy + ry), (rx, ry), 0.0, false, true, (cx - rx, cy));
    arc(&mut out, (cx - rx, cy), (rx, ry), 0.0, false, true, (cx, cy - ry));
    arc(&mut out, (cx, cy - ry), (rx, ry), 0.0, false, true, (cx + rx, cy));
    out.push(Seg::Close);
    out
}

/// The path of the points of a `polyline` or a `polygon`. An odd number at the end is dropped.
pub fn polyline(points: &[f32], close: bool) -> Vec<Seg> {
    let mut out = Vec::new();
    for (i, p) in points.as_chunks::<2>().0.iter().enumerate() {
        out.push(if i == 0 { Seg::Move(p[0], p[1]) } else { Seg::Line(p[0], p[1]) });
    }
    if close && !out.is_empty() {
        out.push(Seg::Close);
    }
    out
}

/// One subpath as a line through points.
#[derive(Clone, Debug, PartialEq)]
pub struct Sub {
    pub pts: Vec<(f32, f32)>,
    pub closed: bool,
}

/// Converts a path to lines. A curve becomes lines that are not farther than `tolerance` from the curve.
/// `budget` is the number of points that the caller still accepts: the conversion stops when it is zero.
pub fn flatten(segs: &[Seg], tolerance: f32, budget: &mut usize) -> Vec<Sub> {
    let mut out: Vec<Sub> = Vec::new();
    let mut current: Option<Sub> = None;
    let mut start = (0.0, 0.0);
    let mut at = (0.0, 0.0);
    let tolerance = tolerance.max(1e-4);
    for seg in segs {
        if *budget == 0 {
            break;
        }
        match *seg {
            Seg::Move(x, y) => {
                out.extend(current.take());
                current = Some(Sub { pts: vec![(x, y)], closed: false });
                (start, at) = ((x, y), (x, y));
                *budget -= 1;
            }
            Seg::Line(x, y) => {
                let sub = current.get_or_insert_with(|| Sub { pts: vec![at], closed: false });
                sub.pts.push((x, y));
                at = (x, y);
                *budget -= 1;
            }
            Seg::Cubic(x1, y1, x2, y2, x, y) => {
                let sub = current.get_or_insert_with(|| Sub { pts: vec![at], closed: false });
                // The second differences of the control points limit the distance between the curve and its chords.
                let d1 = ((at.0 - 2.0 * x1 + x2).powi(2) + (at.1 - 2.0 * y1 + y2).powi(2)).sqrt();
                let d2 = ((x1 - 2.0 * x2 + x).powi(2) + (y1 - 2.0 * y2 + y).powi(2)).sqrt();
                let count = ((0.75 * d1.max(d2) / tolerance).sqrt().ceil() as usize).clamp(1, 256).min(*budget);
                for i in 1..=count {
                    let t = i as f32 / count as f32;
                    let u = 1.0 - t;
                    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                    sub.pts.push(if i == count { (x, y) } else { (a * at.0 + b * x1 + c * x2 + d * x, a * at.1 + b * y1 + c * y2 + d * y) });
                }
                at = (x, y);
                *budget -= count;
            }
            Seg::Close => {
                if let Some(mut sub) = current.take() {
                    sub.closed = true;
                    out.push(sub);
                }
                // The next segment starts a subpath at the start of this one.
                at = start;
                *budget -= 1;
            }
        }
    }
    out.extend(current);
    for sub in &mut out {
        sub.pts.retain(|p| p.0.is_finite() && p.1.is_finite());
    }
    out.retain(|s| !s.pts.is_empty());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn commands_absolute_and_relative() {
        let p = parse_path("M10 20 L30 40 l5,-5 H0 v10 h1V2z", 100);
        assert_eq!(
            p,
            [Seg::Move(10.0, 20.0), Seg::Line(30.0, 40.0), Seg::Line(35.0, 35.0), Seg::Line(0.0, 35.0), Seg::Line(0.0, 45.0), Seg::Line(1.0, 45.0), Seg::Line(1.0, 2.0), Seg::Close]
        );
        // The pairs after a move are lines, and a relative move after a close starts at the start of the subpath.
        let p = parse_path("m1 1 2 2z m1 1 1 0", 100);
        assert_eq!(p, [Seg::Move(1.0, 1.0), Seg::Line(3.0, 3.0), Seg::Close, Seg::Move(2.0, 2.0), Seg::Line(3.0, 2.0)]);
    }

    #[test]
    fn numbers_without_separators() {
        let p = parse_path("M.5.5-1-1L1e1-2.5E-1", 100);
        assert_eq!(p, [Seg::Move(0.5, 0.5), Seg::Line(-1.0, -1.0), Seg::Line(10.0, -0.25)]);
        // The flags of an arc need no separators.
        let p = parse_path("M0 0a5 5 0 1010 0", 100);
        assert!(matches!(p.last(), Some(Seg::Cubic(_, _, _, _, x, y)) if near(*x, 10.0) && near(*y, 0.0)), "{p:?}");
        assert_eq!(numbers("0,0 10 , 5.5-3", 10), [0.0, 0.0, 10.0, 5.5, -3.0]);
    }

    #[test]
    fn curves_and_smooth_curves() {
        let p = parse_path("M0 0C1 2 3 4 5 6S9 10 11 12", 100);
        assert_eq!(p[1], Seg::Cubic(1.0, 2.0, 3.0, 4.0, 5.0, 6.0));
        // The reflection of (3, 4) at (5, 6) is (7, 8).
        assert_eq!(p[2], Seg::Cubic(7.0, 8.0, 9.0, 10.0, 11.0, 12.0));
        let p = parse_path("M0 0Q3 0 3 3T6 6", 100);
        assert_eq!(p[1], Seg::Cubic(2.0, 0.0, 3.0, 1.0, 3.0, 3.0));
        // The reflected control point is (3, 6).
        assert_eq!(p[2], Seg::Cubic(3.0, 5.0, 4.0, 6.0, 6.0, 6.0));
        // A smooth curve after a line has the current point as its first control point.
        let p = parse_path("M0 0L1 1S2 2 3 3", 100);
        assert_eq!(p[2], Seg::Cubic(1.0, 1.0, 2.0, 2.0, 3.0, 3.0));
    }

    #[test]
    fn an_error_keeps_the_segments_before_it() {
        assert_eq!(parse_path("M0 0L1 1L2 x", 100), [Seg::Move(0.0, 0.0), Seg::Line(1.0, 1.0)]);
        assert_eq!(parse_path("L1 1", 100), []);
        assert_eq!(parse_path("M0 0L1 1 2 2 3 3", 3).len(), 3);
        assert_eq!(parse_path("", 100), []);
        assert_eq!(parse_path("M 1e999 0 L 1 1", 100), []);
    }

    #[test]
    fn a_half_circle_arc() {
        // From (0, 0) to (10, 0) with the radius 5: the top of the arc is (5, -5) with the sweep flag.
        let mut out = Vec::new();
        arc(&mut out, (0.0, 0.0), (5.0, 5.0), 0.0, false, true, (10.0, 0.0));
        assert_eq!(out.len(), 2);
        let Seg::Cubic(_, _, _, _, x, y) = out[0] else { panic!() };
        assert!(near(x, 5.0) && near(y, -5.0), "{x} {y}");
        // Without the sweep flag the arc goes through (5, 5).
        let mut out = Vec::new();
        arc(&mut out, (0.0, 0.0), (5.0, 5.0), 0.0, false, false, (10.0, 0.0));
        let Seg::Cubic(_, _, _, _, x, y) = out[0] else { panic!() };
        assert!(near(x, 5.0) && near(y, 5.0), "{x} {y}");
        // Each point of the flattened arc has the distance 5 from the center (5, 0).
        let mut segs = vec![Seg::Move(0.0, 0.0)];
        segs.extend(out);
        let subs = flatten(&segs, 0.01, &mut 10_000);
        assert!(subs[0].pts.iter().all(|p| (((p.0 - 5.0).powi(2) + p.1.powi(2)).sqrt() - 5.0).abs() < 0.02));
    }

    #[test]
    fn arcs_with_special_radii() {
        // Radii that are too small grow: the arc is a half circle with the radius 5.
        let mut out = Vec::new();
        arc(&mut out, (0.0, 0.0), (1.0, 1.0), 0.0, false, true, (10.0, 0.0));
        let Seg::Cubic(_, _, _, _, x, y) = out[0] else { panic!() };
        assert!(near(x, 5.0) && near(y, -5.0));
        // A radius of zero gives a line, and equal end points give nothing.
        let mut out = Vec::new();
        arc(&mut out, (0.0, 0.0), (0.0, 5.0), 0.0, false, true, (10.0, 0.0));
        assert_eq!(out, [Seg::Line(10.0, 0.0)]);
        out.clear();
        arc(&mut out, (1.0, 1.0), (5.0, 5.0), 0.0, true, true, (1.0, 1.0));
        assert!(out.is_empty());
        // The large arc of a quarter circle has three curves.
        arc(&mut out, (5.0, 0.0), (5.0, 5.0), 0.0, true, true, (0.0, 5.0));
        assert_eq!(out.len(), 3);
        // A rotated ellipse: the arc ends at the end point.
        out.clear();
        arc(&mut out, (0.0, 0.0), (10.0, 4.0), 30.0, false, true, (8.0, 6.0));
        assert!(matches!(out.last(), Some(Seg::Cubic(_, _, _, _, x, y)) if *x == 8.0 && *y == 6.0));
    }

    #[test]
    fn shapes_are_paths() {
        assert_eq!(rect(1.0, 2.0, 3.0, 4.0, 0.0, 0.0), [Seg::Move(1.0, 2.0), Seg::Line(4.0, 2.0), Seg::Line(4.0, 6.0), Seg::Line(1.0, 6.0), Seg::Close]);
        assert!(rect(0.0, 0.0, 0.0, 4.0, 0.0, 0.0).is_empty());
        // The radii are not larger than half of the sides.
        let r = rect(0.0, 0.0, 10.0, 4.0, 50.0, 50.0);
        assert_eq!(r[0], Seg::Move(5.0, 0.0));
        assert!(matches!(r[2], Seg::Cubic(_, _, _, _, x, y) if near(x, 10.0) && near(y, 2.0)), "{r:?}");
        assert_eq!(ellipse(0.0, 0.0, 2.0, 1.0).len(), 6);
        assert!(ellipse(0.0, 0.0, 0.0, 1.0).is_empty());
        assert_eq!(polyline(&[0.0, 0.0, 1.0, 1.0, 2.0], true), [Seg::Move(0.0, 0.0), Seg::Line(1.0, 1.0), Seg::Close]);
    }

    #[test]
    fn flatten_makes_subpaths() {
        let subs = flatten(&parse_path("M0 0L1 0L1 1ZL5 5M9 9", 100), 0.1, &mut 1000);
        assert_eq!(subs.len(), 3);
        assert!(subs[0].closed && subs[0].pts == [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0)]);
        // The segment after a close starts at the start of the closed subpath.
        assert!(!subs[1].closed && subs[1].pts == [(0.0, 0.0), (5.0, 5.0)]);
        assert_eq!(subs[2].pts, [(9.0, 9.0)]);
        // The budget limits the number of points.
        let mut budget = 5;
        let subs = flatten(&parse_path("M0 0C0 100 100 100 100 0C100 -100 0 -100 0 0", 100), 0.001, &mut budget);
        assert!(subs.iter().map(|s| s.pts.len()).sum::<usize>() <= 6);
        assert_eq!(budget, 0);
    }
}
