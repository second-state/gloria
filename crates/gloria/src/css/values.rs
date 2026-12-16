//! CSS values: lengths, percentages, `calc()`, and colors.

use cssparser::{Parser, Token};

/// The result of a value parser. An error has no data: the declaration is dropped.
pub type PR<T> = Result<T, ()>;

/// A computed length with a percentage part: `px + percent * base`. `percent` is a fraction (50% is 0.5).
/// `lo` and `hi` are limits in pixels. They hold a `min()`, a `max()`, or a `clamp()` that compares a percentage
/// with lengths: `min(100%, 600px)` is 100% with `hi` 600.
#[derive(Clone, Copy, Debug)]
pub struct LP {
    pub px: f32,
    pub percent: f32,
    pub lo: f32,
    pub hi: f32,
}

/// `0px` and `0%` are different values: a percentage of an unknown size is `auto`.
impl PartialEq for LP {
    fn eq(&self, other: &LP) -> bool {
        (self.px, self.percent, self.lo, self.hi) == (other.px, other.percent, other.lo, other.hi) && self.has_percent() == other.has_percent()
    }
}

impl Default for LP {
    fn default() -> LP {
        LP::ZERO
    }
}

impl LP {
    pub const ZERO: LP = LP::new(0.0, 0.0);
    /// The value `normal` of `row-gap` and `column-gap`: a length of zero that `is_normal` knows. Its lower
    /// limit is zero, which no other length without a percentage has (see `limited`).
    pub const NORMAL: LP = LP { px: 0.0, percent: 0.0, lo: 0.0, hi: f32::INFINITY };
    /// `0%`. The sign of the percentage shows that the zero is a percentage.
    pub const ZERO_PERCENT: LP = LP { px: 0.0, percent: -0.0, lo: f32::NEG_INFINITY, hi: f32::INFINITY };
    /// True for the value `normal` of a gap.
    pub fn is_normal(&self) -> bool {
        *self == LP::NORMAL
    }
    pub const fn new(px: f32, percent: f32) -> LP {
        // `calc(-1 * 10px)` gives a percentage of -0 here: it is not a percentage.
        let percent = if percent == 0.0 { 0.0 } else { percent };
        LP { px, percent, lo: f32::NEG_INFINITY, hi: f32::INFINITY }
    }
    pub const fn px(px: f32) -> LP {
        LP::new(px, 0.0)
    }
    pub const fn percent(percent: f32) -> LP {
        if percent == 0.0 {
            return LP::ZERO_PERCENT;
        }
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
    /// True for a length with a percentage, also for `0%`.
    pub fn has_percent(&self) -> bool {
        self.percent != 0.0 || self.percent.is_sign_negative()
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
    /// True if the used color scheme of the element is dark: for `light-dark()` and the system colors.
    pub dark: bool,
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
    /// The keyword `size` in the calculation of `calc-size()`. The parser makes it only there.
    Size,
}

thread_local! {
    /// True while the parser reads the calculation of `calc-size()`: the keyword `size` is a value there.
    static SIZE_ALLOWED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The length in pixels of the keyword `size` for `Calc::eval`.
    static SIZE_VALUE: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
}

/// The basis of `calc-size()` (CSS Values 5, section 10).
#[derive(Clone, Debug, PartialEq)]
pub enum CalcBasis {
    Any,
    Auto,
    MinContent,
    MaxContent,
    FitContent,
    Len(Len),
}

/// A specified `calc-size()`: the basis, and the calculation with the keyword `size`.
#[derive(Clone, Debug, PartialEq)]
pub struct CalcSizeSv {
    pub basis: CalcBasis,
    calc: Calc,
}

impl CalcSizeSv {
    /// The calculation as `size * scale + add`. The parser accepts only a calculation of this form.
    pub fn linear(&self, ctx: &Ctx) -> (f32, LP) {
        let at = |size: f32| {
            SIZE_VALUE.with(|v| v.set(size));
            let lp = match self.calc.eval(ctx) {
                CalcValue::Len(lp) => lp,
                CalcValue::Num(n) => LP::px(n),
            };
            SIZE_VALUE.with(|v| v.set(0.0));
            lp
        };
        let add = at(0.0);
        (at(1.0).px - add.px, add)
    }
}

/// Parses the arguments of `calc-size()`: `<basis>, <calculation>`. The basis is `any`, `auto`, a content
/// keyword, or a length. The calculation must be a length of the form `size * a + b`: `size` is not in `min()`,
/// `max()`, or `clamp()`, not in a divisor, and not in the two factors of a product.
pub fn parse_calc_size(input: &mut Parser) -> PR<CalcSizeSv> {
    let basis = match input.try_parse(|i| i.expect_ident().map(|s| s.to_ascii_lowercase())) {
        Ok(ident) => match ident.as_str() {
            "any" => CalcBasis::Any,
            "auto" => CalcBasis::Auto,
            "min-content" => CalcBasis::MinContent,
            "max-content" => CalcBasis::MaxContent,
            "fit-content" => CalcBasis::FitContent,
            _ => return Err(()),
        },
        Err(_) => CalcBasis::Len(parse_len(input, true, false)?),
    };
    input.expect_comma().map_err(|_| ())?;
    SIZE_ALLOWED.with(|a| a.set(true));
    let calc = parse_sum(input);
    SIZE_ALLOWED.with(|a| a.set(false));
    let calc = calc?;
    input.expect_exhausted().map_err(|_| ())?;
    calc.size_use().ok_or(())?;
    // The type of the result is a length.
    let unit = Ctx { em: 16.0, rem: 16.0, vw: 0.0, vh: 0.0, dark: false };
    if !matches!(calc.eval(&unit), CalcValue::Len(_)) {
        return Err(());
    }
    Ok(CalcSizeSv { basis, calc })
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
            Calc::Size => false,
        }
    }

    /// True if the tree has the keyword `size`. `None`: the tree is not of the form `size * a + b`.
    fn size_use(&self) -> Option<bool> {
        if crate::guard::stack_low() {
            return None;
        }
        Some(match self {
            Calc::Size => true,
            Calc::Len(_) | Calc::Num(_) => false,
            Calc::Add(a, b) | Calc::Sub(a, b) => {
                let (a, b) = (a.size_use()?, b.size_use()?);
                a || b
            }
            Calc::Mul(a, b) => match (a.size_use()?, b.size_use()?) {
                (true, true) => return None,
                (a, b) => a || b,
            },
            Calc::Div(a, b) => match (a.size_use()?, b.size_use()?) {
                (_, true) => return None,
                (a, _) => a,
            },
            Calc::Min(v) | Calc::Max(v) => {
                for c in v {
                    if c.size_use()? {
                        return None;
                    }
                }
                false
            }
            Calc::Clamp(a, b, c) => match (a.size_use()?, b.size_use()?, c.size_use()?) {
                (false, false, false) => false,
                _ => return None,
            },
        })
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
            Calc::Size => L(LP::px(SIZE_VALUE.with(|v| v.get()))),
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
        Token::Ident(ref name) if name.eq_ignore_ascii_case("size") && SIZE_ALLOWED.with(|a| a.get()) => Ok(Calc::Size),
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
                dark: false,
            };
            match calc.eval(&ctx) {
                CalcValue::Num(n) => Ok(n),
                CalcValue::Len(_) => Err(()),
            }
        }
        _ => Err(()),
    }
}

pub use super::color::{parse_color, CssColor};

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
