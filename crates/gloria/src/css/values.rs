//! CSS values: lengths, percentages, `calc()`, and colors.

use crate::geom::Color;
use cssparser::{Parser, Token};

/// The result of a value parser. An error has no data: the declaration is dropped.
pub type PR<T> = Result<T, ()>;

/// A computed length with a percentage part: `px + percent * base`. `percent` is a fraction (50% is 0.5).
/// `lo` and `hi` are limits in pixels. They hold a `min()`, a `max()`, or a `clamp()` that compares a percentage
/// with lengths: `min(100%, 600px)` is 100% with `hi` 600.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LP {
    pub px: f32,
    pub percent: f32,
    pub lo: f32,
    pub hi: f32,
}

impl Default for LP {
    fn default() -> LP {
        LP::ZERO
    }
}

impl LP {
    pub const ZERO: LP = LP::new(0.0, 0.0);
    pub const fn new(px: f32, percent: f32) -> LP {
        LP { px, percent, lo: f32::NEG_INFINITY, hi: f32::INFINITY }
    }
    pub const fn px(px: f32) -> LP {
        LP::new(px, 0.0)
    }
    pub const fn percent(percent: f32) -> LP {
        LP::new(0.0, percent)
    }
    pub fn resolve(&self, base: f32) -> f32 {
        (self.px + self.percent * base).min(self.hi).max(self.lo)
    }
    /// The same length with other limits. A length without a percentage has no limits: it is one number.
    fn limited(self, lo: f32, hi: f32) -> LP {
        if self.percent == 0.0 {
            LP::px(self.px.min(hi).max(lo))
        } else {
            LP { lo, hi, ..self }
        }
    }
    pub fn has_percent(&self) -> bool {
        self.percent != 0.0
    }
    /// The value, or `None` if it has a percentage and the base is not known.
    pub fn resolve_opt(&self, base: Option<f32>) -> Option<f32> {
        match base {
            Some(b) => Some(self.resolve(b)),
            None if self.has_percent() => None,
            None => Some(self.px),
        }
    }
}

/// The numbers that relative units need.
#[derive(Clone, Copy, Debug)]
pub struct Ctx {
    /// The font size of the element, in pixels. For the `font-size` property it is the font size of the parent.
    pub em: f32,
    /// The font size of the root element.
    pub rem: f32,
    pub vw: f32,
    pub vh: f32,
}

/// A specified length.
#[derive(Clone, Debug, PartialEq)]
pub enum Len {
    Px(f32),
    Em(f32),
    Rem(f32),
    Vw(f32),
    Vh(f32),
    Vmin(f32),
    Vmax(f32),
    /// A fraction: 50% is 0.5.
    Pct(f32),
    Calc(Box<Calc>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Calc {
    Len(Len),
    Num(f32),
    Add(Box<Calc>, Box<Calc>),
    Sub(Box<Calc>, Box<Calc>),
    Mul(Box<Calc>, Box<Calc>),
    Div(Box<Calc>, Box<Calc>),
    Min(Vec<Calc>),
    Max(Vec<Calc>),
    Clamp(Box<Calc>, Box<Calc>, Box<Calc>),
}

/// The value of a `calc()` node: a number, or a length with a percentage.
#[derive(Clone, Copy)]
enum CalcValue {
    Num(f32),
    Len(LP),
}

impl Len {
    pub const ZERO: Len = Len::Px(0.0);

    pub fn to_lp(&self, ctx: &Ctx) -> LP {
        match self {
            Len::Px(v) => LP::px(*v),
            Len::Em(v) => LP::px(v * ctx.em),
            Len::Rem(v) => LP::px(v * ctx.rem),
            Len::Vw(v) => LP::px(v * ctx.vw / 100.0),
            Len::Vh(v) => LP::px(v * ctx.vh / 100.0),
            Len::Vmin(v) => LP::px(v * ctx.vw.min(ctx.vh) / 100.0),
            Len::Vmax(v) => LP::px(v * ctx.vw.max(ctx.vh) / 100.0),
            Len::Pct(v) => LP::percent(*v),
            Len::Calc(c) => match c.eval(ctx) {
                CalcValue::Len(lp) => lp,
                CalcValue::Num(n) => LP::px(n),
            },
        }
    }

    /// The length in pixels. A percentage is a fraction of `percent_base`.
    pub fn to_px(&self, ctx: &Ctx, percent_base: f32) -> f32 {
        self.to_lp(ctx).resolve(percent_base)
    }

    pub fn has_percent(&self) -> bool {
        match self {
            Len::Pct(_) => true,
            Len::Calc(c) => c.has_percent(),
            _ => false,
        }
    }
}

impl Calc {
    fn has_percent(&self) -> bool {
        match self {
            Calc::Len(l) => l.has_percent(),
            Calc::Num(_) => false,
            Calc::Add(a, b) | Calc::Sub(a, b) | Calc::Mul(a, b) | Calc::Div(a, b) => {
                a.has_percent() || b.has_percent()
            }
            Calc::Min(v) | Calc::Max(v) => v.iter().any(Calc::has_percent),
            Calc::Clamp(a, b, c) => a.has_percent() || b.has_percent() || c.has_percent(),
        }
    }

    fn eval(&self, ctx: &Ctx) -> CalcValue {
        use CalcValue::{Len as L, Num as N};
        let lp = |v: CalcValue| match v {
            L(lp) => lp,
            N(n) => LP::px(n),
        };
        match self {
            Calc::Len(l) => L(l.to_lp(ctx)),
            Calc::Num(n) => N(*n),
            Calc::Add(a, b) => match (a.eval(ctx), b.eval(ctx)) {
                (N(a), N(b)) => N(a + b),
                (a, b) => {
                    let (a, b) = (lp(a), lp(b));
                    // The limits of the two parts are not kept, but for a limited value plus a length.
                    let sum = LP::new(a.px + b.px, a.percent + b.percent);
                    L(match (a.percent == 0.0, b.percent == 0.0) {
                        (false, true) => sum.limited(a.lo + b.px, a.hi + b.px),
                        (true, false) => sum.limited(b.lo + a.px, b.hi + a.px),
                        _ => sum,
                    })
                }
            },
            Calc::Sub(a, b) => match (a.eval(ctx), b.eval(ctx)) {
                (N(a), N(b)) => N(a - b),
                (a, b) => {
                    let (a, b) = (lp(a), lp(b));
                    let diff = LP::new(a.px - b.px, a.percent - b.percent);
                    L(if b.percent == 0.0 { diff.limited(a.lo - b.px, a.hi - b.px) } else { diff })
                }
            },
            Calc::Mul(a, b) => match (a.eval(ctx), b.eval(ctx)) {
                (N(a), N(b)) => N(a * b),
                (L(l), N(n)) | (N(n), L(l)) => {
                    let v = LP::new(l.px * n, l.percent * n);
                    L(if n > 0.0 { v.limited(l.lo * n, l.hi * n) } else { v })
                }
                (L(a), L(_)) => L(a),
            },
            Calc::Div(a, b) => match (a.eval(ctx), b.eval(ctx)) {
                (N(a), N(b)) => N(a / b),
                (L(l), N(n)) if n != 0.0 => {
                    let v = LP::new(l.px / n, l.percent / n);
                    L(if n > 0.0 { v.limited(l.lo / n, l.hi / n) } else { v })
                }
                (a, _) => a,
            },
            Calc::Min(v) => pick(v.iter().map(|c| c.eval(ctx)).collect(), true),
            Calc::Max(v) => pick(v.iter().map(|c| c.eval(ctx)).collect(), false),
            Calc::Clamp(lo, val, hi) => {
                let upper = pick(vec![val.eval(ctx), hi.eval(ctx)], true);
                pick(vec![lo.eval(ctx), upper], false)
            }
        }
    }
}

/// The least or the largest of the values of `min()` or `max()`.
/// One value can have a percentage: the lengths become its limits, and the layout compares them when it knows the
/// base. With two percentages or more, the function compares only the pixel parts.
fn pick(values: Vec<CalcValue>, least: bool) -> CalcValue {
    let better = |a: f32, b: f32| if least { a < b } else { a > b };
    let key = |v: &CalcValue| match v {
        CalcValue::Num(n) => *n,
        CalcValue::Len(l) => l.px,
    };
    let percent = |v: &CalcValue| matches!(v, CalcValue::Len(l) if l.percent != 0.0);
    if values.iter().filter(|v| percent(v)).count() == 1 {
        let mut limit: Option<f32> = None;
        let mut with_percent = LP::ZERO;
        for v in &values {
            match v {
                CalcValue::Len(l) if l.percent != 0.0 => with_percent = *l,
                v => limit = Some(limit.map_or(key(v), |m| if better(key(v), m) { key(v) } else { m })),
            }
        }
        let l = with_percent;
        return CalcValue::Len(match limit {
            Some(m) if least => l.limited(l.lo.min(m), l.hi.min(m)),
            Some(m) => l.limited(l.lo.max(m), l.hi),
            None => l,
        });
    }
    let mut best: Option<CalcValue> = None;
    for v in values {
        if best.as_ref().is_none_or(|b| better(key(&v), key(b))) {
            best = Some(v);
        }
    }
    best.unwrap_or(CalcValue::Num(0.0))
}

/// Changes a number with a unit to a length. Returns `None` for an unknown unit.
pub fn dimension(value: f32, unit: &str) -> Option<Len> {
    let unit = unit.to_ascii_lowercase();
    Some(match unit.as_str() {
        "px" => Len::Px(value),
        "em" => Len::Em(value),
        "rem" => Len::Rem(value),
        "ex" | "ch" => Len::Em(value * 0.5),
        "vw" | "svw" | "lvw" | "dvw" | "vi" => Len::Vw(value),
        "vh" | "svh" | "lvh" | "dvh" | "vb" => Len::Vh(value),
        "vmin" => Len::Vmin(value),
        "vmax" => Len::Vmax(value),
        "pt" => Len::Px(value * 96.0 / 72.0),
        "pc" => Len::Px(value * 16.0),
        "in" => Len::Px(value * 96.0),
        "cm" => Len::Px(value * 96.0 / 2.54),
        "mm" => Len::Px(value * 96.0 / 25.4),
        "q" => Len::Px(value * 96.0 / 101.6),
        _ => return None,
    })
}

/// Parses a length. `percent` permits a percentage. A number without a unit is a length only if it is zero
/// (or if `quirk` is true: HTML attributes and quirks mode).
pub fn parse_len(input: &mut Parser, percent: bool, quirk: bool) -> PR<Len> {
    let token = input.next().map_err(|_| ())?.clone();
    match token {
        Token::Dimension {
            value, ref unit, ..
        } => dimension(value, unit).ok_or(()),
        Token::Percentage { unit_value, .. } if percent => Ok(Len::Pct(unit_value)),
        Token::Number { value, .. } if value == 0.0 || quirk => Ok(Len::Px(value)),
        Token::Function(ref name) => {
            let name = name.to_ascii_lowercase();
            let calc = input
                .parse_nested_block(|i| {
                    parse_math_function(&name, i).map_err(|_| i.new_custom_error::<(), ()>(()))
                })
                .map_err(|_| ())?;
            let len = Len::Calc(Box::new(calc));
            if !percent && len.has_percent() {
                return Err(());
            }
            Ok(len)
        }
        _ => Err(()),
    }
}

/// Parses a length that is not negative.
pub fn parse_len_nonneg(input: &mut Parser, percent: bool) -> PR<Len> {
    let len = parse_len(input, percent, false)?;
    match len {
        Len::Px(v)
        | Len::Em(v)
        | Len::Rem(v)
        | Len::Vw(v)
        | Len::Vh(v)
        | Len::Vmin(v)
        | Len::Vmax(v)
        | Len::Pct(v)
            if v < 0.0 =>
        {
            Err(())
        }
        _ => Ok(len),
    }
}

fn parse_math_function(name: &str, input: &mut Parser) -> PR<Calc> {
    match name {
        "calc" | "-webkit-calc" | "-moz-calc" => parse_sum(input),
        "min" | "max" => {
            let mut items = vec![parse_sum(input)?];
            while input.try_parse(|i| i.expect_comma()).is_ok() {
                items.push(parse_sum(input)?);
            }
            Ok(if name == "min" {
                Calc::Min(items)
            } else {
                Calc::Max(items)
            })
        }
        "clamp" => {
            let a = parse_sum(input)?;
            input.expect_comma().map_err(|_| ())?;
            let b = parse_sum(input)?;
            input.expect_comma().map_err(|_| ())?;
            let c = parse_sum(input)?;
            Ok(Calc::Clamp(Box::new(a), Box::new(b), Box::new(c)))
        }
        _ => Err(()),
    }
}

fn parse_sum(input: &mut Parser) -> PR<Calc> {
    let mut left = parse_product(input)?;
    loop {
        let state = input.state();
        // The operators `+` and `-` need white space on the two sides.
        match input.next_including_whitespace() {
            Ok(Token::WhiteSpace(_)) => {}
            _ => {
                input.reset(&state);
                return Ok(left);
            }
        }
        let op = match input.next() {
            Ok(Token::Delim('+')) => '+',
            Ok(Token::Delim('-')) => '-',
            _ => {
                input.reset(&state);
                return Ok(left);
            }
        };
        let right = parse_product(input)?;
        left = if op == '+' {
            Calc::Add(Box::new(left), Box::new(right))
        } else {
            Calc::Sub(Box::new(left), Box::new(right))
        };
    }
}

fn parse_product(input: &mut Parser) -> PR<Calc> {
    let mut left = parse_calc_value(input)?;
    loop {
        let state = input.state();
        match input.next() {
            Ok(Token::Delim('*')) => {
                let right = parse_calc_value(input)?;
                left = Calc::Mul(Box::new(left), Box::new(right));
            }
            Ok(Token::Delim('/')) => {
                let right = parse_calc_value(input)?;
                left = Calc::Div(Box::new(left), Box::new(right));
            }
            _ => {
                input.reset(&state);
                return Ok(left);
            }
        }
    }
}

fn parse_calc_value(input: &mut Parser) -> PR<Calc> {
    if crate::guard::stack_low() {
        return Err(());
    }
    let token = input.next().map_err(|_| ())?.clone();
    match token {
        Token::Number { value, .. } => Ok(Calc::Num(value)),
        Token::Dimension {
            value, ref unit, ..
        } => dimension(value, unit).map(Calc::Len).ok_or(()),
        Token::Percentage { unit_value, .. } => Ok(Calc::Len(Len::Pct(unit_value))),
        Token::ParenthesisBlock => input
            .parse_nested_block(|i| parse_sum(i).map_err(|_| i.new_custom_error::<(), ()>(())))
            .map_err(|_| ()),
        Token::Function(ref name) => {
            let name = name.to_ascii_lowercase();
            input
                .parse_nested_block(|i| {
                    parse_math_function(&name, i).map_err(|_| i.new_custom_error::<(), ()>(()))
                })
                .map_err(|_| ())
        }
        _ => Err(()),
    }
}

/// Parses a number. It accepts `calc()` that has only numbers.
pub fn parse_number(input: &mut Parser) -> PR<f32> {
    let token = input.next().map_err(|_| ())?.clone();
    match token {
        Token::Number { value, .. } => Ok(value),
        Token::Function(ref name) => {
            let name = name.to_ascii_lowercase();
            let calc = input
                .parse_nested_block(|i| {
                    parse_math_function(&name, i).map_err(|_| i.new_custom_error::<(), ()>(()))
                })
                .map_err(|_| ())?;
            let ctx = Ctx {
                em: 16.0,
                rem: 16.0,
                vw: 0.0,
                vh: 0.0,
            };
            match calc.eval(&ctx) {
                CalcValue::Num(n) => Ok(n),
                CalcValue::Len(_) => Err(()),
            }
        }
        _ => Err(()),
    }
}

/// A specified color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CssColor {
    Current,
    Rgba(Color),
}

impl CssColor {
    pub fn resolve(&self, current: Color) -> Color {
        match self {
            CssColor::Current => current,
            CssColor::Rgba(c) => *c,
        }
    }
}

fn channel(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

/// Parses a color: a name, a hex number, `rgb()`, `rgba()`, `hsl()`, `hsla()`, `transparent`, `currentColor`.
pub fn parse_color(input: &mut Parser) -> PR<CssColor> {
    let token = input.next().map_err(|_| ())?.clone();
    match token {
        Token::Hash(ref v) | Token::IDHash(ref v) => {
            let (r, g, b, a) = cssparser::color::parse_hash_color(v.as_bytes())?;
            Ok(CssColor::Rgba(Color::rgba(r, g, b, channel(a * 255.0))))
        }
        Token::Ident(ref name) => {
            let lower = name.to_ascii_lowercase();
            match lower.as_str() {
                "currentcolor" => Ok(CssColor::Current),
                "transparent" => Ok(CssColor::Rgba(Color::TRANSPARENT)),
                _ => {
                    let (r, g, b) = cssparser::color::parse_named_color(&lower)
                        .or_else(|_| system_color(&lower))?;
                    Ok(CssColor::Rgba(Color::rgb(r, g, b)))
                }
            }
        }
        Token::Function(ref name) => {
            let name = name.to_ascii_lowercase();
            input
                .parse_nested_block(|i| {
                    parse_color_function(&name, i).map_err(|_| i.new_custom_error::<(), ()>(()))
                })
                .map_err(|_| ())
                .map(CssColor::Rgba)
        }
        _ => Err(()),
    }
}

fn system_color(name: &str) -> Result<(u8, u8, u8), ()> {
    Ok(match name {
        "canvas" | "field" | "buttonhighlight" | "window" => (255, 255, 255),
        "canvastext" | "fieldtext" | "buttontext" | "windowtext" | "text" => (0, 0, 0),
        "buttonface" | "threedface" => (240, 240, 240),
        "buttonborder" | "buttonshadow" | "graytext" => (118, 118, 118),
        "linktext" => (0, 0, 238),
        "visitedtext" => (85, 26, 139),
        "highlight" => (0, 120, 215),
        "highlighttext" => (255, 255, 255),
        _ => return Err(()),
    })
}

/// A number or a percentage of a color function. Returns the value and a flag that is true for a percentage.
fn component(input: &mut Parser) -> PR<(f32, bool)> {
    match input.next().map_err(|_| ())?.clone() {
        Token::Number { value, .. } => Ok((value, false)),
        Token::Percentage { unit_value, .. } => Ok((unit_value, true)),
        Token::Ident(ref s) if s.eq_ignore_ascii_case("none") => Ok((0.0, false)),
        _ => Err(()),
    }
}

fn separator(input: &mut Parser, legacy: &mut Option<bool>) -> PR<()> {
    let comma = input.try_parse(|i| i.expect_comma()).is_ok();
    match legacy {
        None => *legacy = Some(comma),
        Some(l) if *l != comma => return Err(()),
        _ => {}
    }
    Ok(())
}

fn alpha(input: &mut Parser, legacy: bool) -> PR<f32> {
    if input.is_exhausted() {
        return Ok(1.0);
    }
    if legacy {
        input.expect_comma().map_err(|_| ())?;
    } else {
        input.expect_delim('/').map_err(|_| ())?;
    }
    let (v, _) = component(input)?;
    Ok(v.clamp(0.0, 1.0))
}

fn parse_color_function(name: &str, input: &mut Parser) -> PR<Color> {
    let mut legacy = None;
    match name {
        "rgb" | "rgba" => {
            let mut c = [0.0f32; 3];
            for (i, slot) in c.iter_mut().enumerate() {
                if i > 0 {
                    separator(input, &mut legacy)?;
                }
                let (v, pct) = component(input)?;
                *slot = if pct { v * 255.0 } else { v };
            }
            let a = alpha(input, legacy == Some(true))?;
            Ok(Color::rgba(
                channel(c[0]),
                channel(c[1]),
                channel(c[2]),
                channel(a * 255.0),
            ))
        }
        "hsl" | "hsla" => {
            let hue = match input.next().map_err(|_| ())?.clone() {
                Token::Number { value, .. } => value,
                Token::Dimension {
                    value, ref unit, ..
                } => match unit.to_ascii_lowercase().as_str() {
                    "deg" => value,
                    "grad" => value * 0.9,
                    "rad" => value.to_degrees(),
                    "turn" => value * 360.0,
                    _ => return Err(()),
                },
                _ => return Err(()),
            };
            separator(input, &mut legacy)?;
            let (s, s_pct) = component(input)?;
            separator(input, &mut legacy)?;
            let (l, l_pct) = component(input)?;
            let s = if s_pct { s } else { s / 100.0 }.clamp(0.0, 1.0);
            let l = if l_pct { l } else { l / 100.0 }.clamp(0.0, 1.0);
            let a = alpha(input, legacy == Some(true))?;
            let (r, g, b) = hsl_to_rgb(hue, s, l);
            Ok(Color::rgba(
                channel(r * 255.0),
                channel(g * 255.0),
                channel(b * 255.0),
                channel(a * 255.0),
            ))
        }
        _ => Err(()),
    }
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    let h = h.rem_euclid(360.0) / 360.0;
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let f = |mut t: f32| {
        t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    (f(h + 1.0 / 3.0), f(h), f(h - 1.0 / 3.0))
}

/// Parses an angle in degrees.
pub fn parse_angle(input: &mut Parser) -> PR<f32> {
    match input.next().map_err(|_| ())?.clone() {
        Token::Dimension {
            value, ref unit, ..
        } => match unit.to_ascii_lowercase().as_str() {
            "deg" => Ok(value),
            "grad" => Ok(value * 0.9),
            "rad" => Ok(value.to_degrees()),
            "turn" => Ok(value * 360.0),
            _ => Err(()),
        },
        Token::Number { value: 0.0, .. } => Ok(0.0),
        _ => Err(()),
    }
}

/// Parses an identifier and returns it in lower case.
pub fn parse_ident(input: &mut Parser) -> PR<String> {
    input
        .expect_ident()
        .map(|s| s.to_ascii_lowercase())
        .map_err(|_| ())
}
