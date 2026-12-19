//! CSS values: lengths, percentages, `calc()`, and colors.

use super::math::{is_math, Calc, Formula, Kind, Percent, Step};
use cssparser::{Parser, Token};
use std::cell::Cell;
use std::rc::Rc;

pub use super::math::{dimension, AnchorUse};

/// The result of a value parser. An error has no data: the declaration is dropped.
pub type PR<T> = Result<T, ()>;

/// A computed length with a percentage part: `px + percent * base`. `percent` is a fraction (50% is 0.5).
/// A `min()`, a `max()`, or a `clamp()` of a percentage and lengths has limits (`min(100%, 600px)`), a `round()` has a
/// step, and each other function of the base is a formula (`math::Formula`). These parts are in `more`. The length owns
/// them, so no other style and no other document can change or remove them, and most lengths have none.
#[derive(Clone, Debug)]
pub struct LP {
    pub px: f32,
    pub percent: f32,
    more: Option<Rc<More>>,
}

/// The part of a length that two numbers cannot hold.
#[derive(Debug, PartialEq)]
enum More {
    /// The limits in pixels.
    Range(f32, f32),
    /// The function and the size of its step in pixels.
    Step(Step, f32),
    Formula(Formula),
}

/// `0px` and `0%` are different values: a percentage of an unknown size is `auto`.
impl PartialEq for LP {
    fn eq(&self, other: &LP) -> bool {
        let same = match (&self.more, &other.more) {
            (None, None) => true,
            (Some(a), Some(b)) => Rc::ptr_eq(a, b) || a == b,
            _ => false,
        };
        (self.px, self.percent) == (other.px, other.percent) && same && self.has_percent() == other.has_percent() && self.is_normal() == other.is_normal()
    }
}

impl Default for LP {
    fn default() -> LP {
        LP::ZERO
    }
}

/// A length that the layout can add: the sums of larger lengths are infinite or not a number.
pub(crate) fn limit_px(v: f32) -> f32 {
    const MOST: f32 = super::math::MAX_LENGTH as f32;
    if v.is_nan() { 0.0 } else { v.clamp(-MOST, MOST) }
}

impl LP {
    pub const ZERO: LP = LP::new(0.0, 0.0);
    /// The value `normal` of `row-gap` and `column-gap`: a length of zero that `is_normal` knows. The sign of the zero
    /// shows it: no other length has this number (see `new`).
    pub const NORMAL: LP = LP { px: -0.0, percent: 0.0, more: None };
    /// `0%`. The sign of the percentage shows that the zero is a percentage.
    pub const ZERO_PERCENT: LP = LP { px: 0.0, percent: -0.0, more: None };
    /// True for the value `normal` of a gap.
    pub fn is_normal(&self) -> bool {
        self.px == 0.0 && self.px.is_sign_negative() && !self.has_percent()
    }
    pub const fn new(px: f32, percent: f32) -> LP {
        // `calc(-1 * 10px)` gives a percentage of -0 here: it is not a percentage.
        let percent = if percent == 0.0 { 0.0 } else { percent };
        LP { px: if px == 0.0 { 0.0 } else { px }, percent, more: None }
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
    /// A length that depends on the base, also if the percentage is zero.
    pub(crate) fn based(px: f32, percent: f32) -> LP {
        if percent == 0.0 { LP { px, ..LP::ZERO_PERCENT } } else { LP::new(px, percent) }
    }
    pub fn resolve(&self, base: f32) -> f32 {
        // A length without a percentage does not read the base: 0 times an infinite base is not a number.
        let v = if self.percent == 0.0 { self.px } else { self.px + self.percent * base };
        // A large percentage makes a length that is not finite, and the layout then has sums without a value.
        let v = if base.is_finite() { limit_px(v) } else { v };
        match &self.more {
            None => v,
            Some(more) => more.apply(v, base),
        }
    }
    /// The value for a property without negative lengths: a calculation with a percentage can give one.
    pub fn resolve_positive(&self, base: f32) -> f32 {
        self.resolve(base).max(0.0)
    }
    /// A length with a formula.
    pub(super) fn formula(formula: Formula) -> LP {
        LP { px: 0.0, percent: 1.0, more: Some(Rc::new(More::Formula(formula))) }
    }
    /// The formula of the length, if it has one.
    pub(crate) fn as_formula(&self) -> Option<&Formula> {
        match self.more.as_deref() {
            Some(More::Formula(f)) => Some(f),
            _ => None,
        }
    }
    /// The length with a step: `round()`, `mod()`, or `rem()` of a percentage.
    pub fn stepped(self, step: Step, by: f32) -> LP {
        LP { more: Some(Rc::new(More::Step(step, by))), ..self }
    }
    /// The function and the size of the step.
    pub fn step(&self) -> Option<(Step, f32)> {
        match self.more.as_deref() {
            Some(More::Step(step, by)) => Some((*step, *by)),
            _ => None,
        }
    }
    /// The same length with other limits. A length without a percentage has no limits: it is one number.
    pub fn limited(self, lo: f32, hi: f32) -> LP {
        if self.percent == 0.0 && !matches!(self.more.as_deref(), Some(More::Step(..) | More::Formula(_))) {
            LP::px(self.px.min(hi).max(lo))
        } else {
            LP { more: (lo > f32::NEG_INFINITY || hi < f32::INFINITY).then(|| Rc::new(More::Range(lo, hi))), ..self }
        }
    }
    /// The limits in pixels. A length without limits has infinite ones.
    pub fn limits(&self) -> (f32, f32) {
        match self.more.as_deref() {
            Some(More::Range(lo, hi)) => (*lo, *hi),
            _ => (f32::NEG_INFINITY, f32::INFINITY),
        }
    }
    /// True for a length that is only `px + percent * base`.
    pub fn is_linear(&self) -> bool {
        self.more.is_none() && !self.is_normal()
    }
    /// True for a length that resolves to 0 (or -0) for each base: `0px` or `0%`, without a formula.
    pub fn is_zero(&self) -> bool {
        self.px == 0.0 && self.percent == 0.0 && self.more.is_none()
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
    /// The length with each number of pixels multiplied by a factor.
    pub(crate) fn scaled(&self, f: f32) -> LP {
        let more = match self.more.as_deref() {
            Some(More::Formula(formula)) => return formula.scaled(f),
            Some(More::Range(lo, hi)) => Some(Rc::new(More::Range(lo * f, hi * f))),
            Some(More::Step(step, by)) => Some(Rc::new(More::Step(*step, by * f))),
            None => None,
        };
        LP { px: self.px * f, percent: self.percent, more }
    }
    /// The bytes of the limits, of the step, or of the formula that this length owns. Lengths that share them have one
    /// part each (`ComputedStyle::list_bytes`).
    pub(crate) fn bytes(&self) -> usize {
        let Some(more) = &self.more else { return 0 };
        let formula = if let More::Formula(f) = &**more { f.bytes() } else { 0 };
        (std::mem::size_of::<More>() + 2 * std::mem::size_of::<usize>() + formula) / Rc::strong_count(more)
    }
}

impl More {
    #[cold]
    fn apply(&self, v: f32, base: f32) -> f32 {
        match self {
            More::Range(lo, hi) => v.min(*hi).max(*lo),
            More::Step(step, by) => {
                let v = step.apply(f64::from(v), f64::from(*by)) as f32;
                if v.is_finite() { v } else { 0.0 }
            }
            More::Formula(f) => f.at(base),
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
    /// The line height of the element. For `font-size` and `line-height` it is the line height of the parent.
    pub lh: f32,
    /// The line height of the root element.
    pub rlh: f32,
    pub vw: f32,
    pub vh: f32,
    /// The device pixels for each CSS pixel: `image-set()` selects an image with it.
    pub dppx: f32,
    /// The width and the height of the containers of the element, for the units `cqw` and the others: the size of the
    /// viewport if the element has no container.
    pub cqw: f32,
    pub cqh: f32,
    /// The writing mode of the element is vertical: `cqi` is a part of the height.
    pub vertical: bool,
    /// True if the used color scheme of the element is dark: for `light-dark()` and the system colors.
    pub dark: bool,
    /// The sizes of the first font of the element, and the ones of the root element, as parts of the font size.
    /// The cascade finds them only when a value reads them (`take_font_read`).
    pub font: FontParts,
    pub root_font: FontParts,
}

/// The x-height and the height of the capital letters of a font, as parts of the font size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontParts {
    pub ex: f32,
    pub cap: f32,
}

impl FontParts {
    /// The parts where the engine does not ask the host for the metrics.
    pub const DEFAULT: FontParts = FontParts { ex: 0.5, cap: 0.7 };
}

/// A unit that reads the metrics of a font (CSS Values 4, section 6.1.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontUnit {
    Ex,
    Cap,
    Rex,
    Rcap,
}

thread_local! {
    static FONT_READ: Cell<bool> = const { Cell::new(false) };
}

/// True if a value read `Ctx::font` or `Ctx::root_font` since the last call.
pub(super) fn take_font_read() -> bool {
    FONT_READ.with(|r| r.replace(false))
}

impl FontUnit {
    /// The length of one unit. The cascade then knows that the element reads the metrics of a font.
    pub fn one(self, ctx: &Ctx) -> f32 {
        FONT_READ.with(|r| r.set(true));
        match self {
            FontUnit::Ex => ctx.em * ctx.font.ex,
            FontUnit::Cap => ctx.em * ctx.font.cap,
            FontUnit::Rex => ctx.rem * ctx.root_font.ex,
            FontUnit::Rcap => ctx.rem * ctx.root_font.cap,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            FontUnit::Ex => "ex",
            FontUnit::Cap => "cap",
            FontUnit::Rex => "rex",
            FontUnit::Rcap => "rcap",
        }
    }
}

/// A unit of the size of a container (CSS Conditional 5, section 5.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cq {
    Width,
    Height,
    Inline,
    Block,
    Min,
    Max,
}

impl Cq {
    /// The length of one unit. The cascade then knows that the element reads the size of its containers.
    pub fn one(self, ctx: &Ctx) -> f32 {
        super::container::note_read();
        let size = match (self, ctx.vertical) {
            (Cq::Width, _) | (Cq::Inline, false) | (Cq::Block, true) => ctx.cqw,
            (Cq::Height, _) | (Cq::Inline, true) | (Cq::Block, false) => ctx.cqh,
            (Cq::Min, _) => ctx.cqw.min(ctx.cqh),
            (Cq::Max, _) => ctx.cqw.max(ctx.cqh),
        };
        size / 100.0
    }

    pub fn name(self) -> &'static str {
        match self {
            Cq::Width => "cqw",
            Cq::Height => "cqh",
            Cq::Inline => "cqi",
            Cq::Block => "cqb",
            Cq::Min => "cqmin",
            Cq::Max => "cqmax",
        }
    }
}

/// The line height `normal` as a part of the font size, for the units `lh` and `rlh`. The cascade does not know the
/// metrics of the font.
pub const NORMAL_LINE_HEIGHT: f32 = 1.2;

impl Ctx {
    /// The numbers without an element: the line height is `normal`.
    pub const fn new(em: f32, rem: f32, vw: f32, vh: f32) -> Ctx {
        Ctx { em, rem, lh: em * NORMAL_LINE_HEIGHT, rlh: rem * NORMAL_LINE_HEIGHT, vw, vh, dppx: 1.0, cqw: vw, cqh: vh, vertical: false, dark: false, font: FontParts::DEFAULT, root_font: FontParts::DEFAULT }
    }
}

/// A specified length.
#[derive(Clone, Debug, PartialEq)]
pub enum Len {
    Px(f32),
    Em(f32),
    /// `em` in a margin of the engine sheet that a page in quirks mode can drop (`QuirkBits`). The unit is `__qem`.
    Qem(f32),
    Rem(f32),
    Lh(f32),
    Rlh(f32),
    Vw(f32),
    Vh(f32),
    Vmin(f32),
    Vmax(f32),
    Cq(Cq, f32),
    Font(FontUnit, f32),
    /// A fraction: 50% is 0.5.
    Pct(f32),
    Calc(Box<Calc>),
}

/// The basis of `calc-size()` (CSS Values 5, section 10).
#[derive(Clone, Debug, PartialEq)]
pub enum CalcBasis {
    Any,
    Auto,
    MinContent,
    MaxContent,
    FitContent,
    Stretch,
    /// Only for `flex-basis`.
    Content,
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
        let add = self.calc.length(ctx, 0.0);
        (self.calc.length(ctx, 1.0).px - add.px, add)
    }
}

/// Parses the arguments of `calc-size()`: `<basis>, <calculation>`. The basis is `any`, `auto`, a content
/// keyword, `stretch`, or a length. `auto` and `content` say if these two are valid. The calculation must be a length of the form `size * a + b`: `size` is not in `min()`,
/// `max()`, or `clamp()`, not in a divisor, and not in the two factors of a product.
pub fn parse_calc_size(input: &mut Parser, auto: bool, content: bool) -> PR<CalcSizeSv> {
    let basis = match input.try_parse(|i| i.expect_ident().map(|s| s.to_ascii_lowercase())) {
        Ok(ident) => match ident.as_str() {
            "any" => CalcBasis::Any,
            "auto" if auto => CalcBasis::Auto,
            "content" if content => CalcBasis::Content,
            "stretch" | "-webkit-fill-available" => CalcBasis::Stretch,
            "min-content" => CalcBasis::MinContent,
            "max-content" => CalcBasis::MaxContent,
            "fit-content" => CalcBasis::FitContent,
            _ => return Err(()),
        },
        Err(_) => CalcBasis::Len(parse_len(input, true)?),
    };
    input.expect_comma().map_err(|_| ())?;
    let calc = Calc::parse_size(input)?;
    // `any` is no size.
    if basis == CalcBasis::Any && calc.uses_size() {
        return Err(());
    }
    Ok(CalcSizeSv { basis, calc })
}

impl Len {
    pub const ZERO: Len = Len::Px(0.0);

    pub fn to_lp(&self, ctx: &Ctx) -> LP {
        let px = match self {
            Len::Px(v) => *v,
            Len::Em(v) | Len::Qem(v) => v * ctx.em,
            Len::Rem(v) => v * ctx.rem,
            Len::Lh(v) => v * ctx.lh,
            Len::Rlh(v) => v * ctx.rlh,
            Len::Vw(v) => v * ctx.vw / 100.0,
            Len::Vh(v) => v * ctx.vh / 100.0,
            Len::Vmin(v) => v * ctx.vw.min(ctx.vh) / 100.0,
            Len::Vmax(v) => v * ctx.vw.max(ctx.vh) / 100.0,
            Len::Cq(c, v) => v * c.one(ctx),
            Len::Font(u, v) => v * u.one(ctx),
            Len::Pct(v) => return LP::percent(*v),
            Len::Calc(c) => return c.length(ctx, 0.0),
        };
        LP::px(limit_px(px))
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

/// Parses a length. `percent` permits a percentage. A number without a unit is a length only if it is zero
/// (`super::quirks` gives a unit to the numbers of quirks mode).
pub fn parse_len(input: &mut Parser, percent: bool) -> PR<Len> {
    let token = input.next().map_err(|_| ())?.clone();
    match token {
        Token::Dimension {
            value, ref unit, ..
        } if &**unit == "__qem" && super::select::in_engine_sheet() => Ok(Len::Qem(value)),
        Token::Dimension {
            value, ref unit, ..
        } => dimension(value, unit).ok_or(()),
        Token::Percentage { unit_value, .. } if percent => Ok(Len::Pct(unit_value)),
        Token::Number { value, .. } if value == 0.0 => Ok(Len::Px(value)),
        Token::Function(ref name) => {
            let percent = if percent { Percent::OfLength } else { Percent::No };
            Calc::parse(name, input, percent, &[Kind::Length]).map(|(c, _)| Len::Calc(Box::new(c)))
        }
        _ => Err(()),
    }
}

/// Parses a length with `anchor()` or `anchor-size()`.
pub fn parse_anchor_len(input: &mut Parser, anchor: AnchorUse, non_negative: bool) -> PR<Len> {
    let name = input.expect_function().map_err(|_| ())?.clone();
    let (mut calc, _) = Calc::parse_with(&name, input, Percent::OfLength, &[Kind::Length], anchor)?;
    calc.non_negative = non_negative;
    Ok(Len::Calc(Box::new(calc)))
}

/// Parses a length that is not negative. A negative result of a math function is zero.
pub fn parse_len_nonneg(input: &mut Parser, percent: bool) -> PR<Len> {
    let len = parse_len(input, percent)?;
    match len {
        Len::Px(v)
        | Len::Em(v)
        | Len::Rem(v)
        | Len::Lh(v)
        | Len::Rlh(v)
        | Len::Vw(v)
        | Len::Vh(v)
        | Len::Vmin(v)
        | Len::Vmax(v)
        | Len::Cq(_, v)
        | Len::Font(_, v)
        | Len::Pct(v)
            if v < 0.0 =>
        {
            Err(())
        }
        Len::Calc(mut c) => {
            c.non_negative = true;
            Ok(Len::Calc(c))
        }
        _ => Ok(len),
    }
}

/// Parses a math function with a result of one of the types, if the next component is one.
fn parse_math(input: &mut Parser, percent: Percent, kinds: &[Kind]) -> PR<(f32, Kind)> {
    let name = input.expect_function().map_err(|_| ())?.clone();
    if !is_math(&name) {
        return Err(());
    }
    Calc::parse(&name, input, percent, kinds).map(|(c, kind)| (c.number(), kind))
}

/// Parses a number, also as a math function.
pub fn parse_number(input: &mut Parser) -> PR<f32> {
    parse_number_in(input, f32::NEG_INFINITY, f32::INFINITY)
}

/// Parses a number in a range. The result of a math function moves into the range (CSS Values 4, section 10.12).
pub fn parse_number_in(input: &mut Parser, least: f32, most: f32) -> PR<f32> {
    if let Ok(n) = input.try_parse(|i| i.expect_number()) {
        return if (least..=most).contains(&n) { Ok(n) } else { Err(()) };
    }
    parse_math(input, Percent::No, &[Kind::Number]).map(|(n, _)| n.clamp(least, most))
}

/// Parses an integer that is not less than `least`. The result of a math function is rounded: 1.5 gives 2.
pub fn parse_integer(input: &mut Parser, least: i32) -> PR<i32> {
    if let Ok(n) = input.try_parse(|i| i.expect_integer()) {
        return if n >= least { Ok(n) } else { Err(()) };
    }
    parse_math(input, Percent::No, &[Kind::Number]).map(|(n, _)| ((f64::from(n) + 0.5).floor() as i32).max(least))
}

/// Parses a percentage. 50% is 0.5.
pub fn parse_percentage(input: &mut Parser) -> PR<f32> {
    input.try_parse(|i| i.expect_percentage()).map_err(|_| ()).or_else(|_| parse_math(input, Percent::Own, &[Kind::Percent]).map(|(n, _)| n))
}

/// Parses a number or a percentage. 50% is 0.5.
pub fn parse_number_or_percent(input: &mut Parser) -> PR<f32> {
    if let Ok(n) = input.try_parse(|i| i.expect_percentage()).or_else(|_| input.try_parse(|i| i.expect_number())) {
        return Ok(n);
    }
    parse_math(input, Percent::Own, &[Kind::Number, Kind::Percent]).map(|(n, _)| n)
}

/// Parses a time. The result is in milliseconds.
pub fn parse_time(input: &mut Parser, least: f32) -> PR<f32> {
    let state = input.state();
    if let Token::Dimension { value, ref unit, .. } = *input.next().map_err(|_| ())? {
        let v = match unit {
            u if u.eq_ignore_ascii_case("s") => value * 1000.0,
            u if u.eq_ignore_ascii_case("ms") => value,
            _ => return Err(()),
        };
        return if v >= least { Ok(v) } else { Err(()) };
    }
    input.reset(&state);
    parse_math(input, Percent::No, &[Kind::Time]).map(|(n, _)| (n * 1000.0).clamp(least, f32::MAX))
}

pub use super::color::{parse_color, CssColor};

/// Parses an angle in degrees.
pub fn parse_angle(input: &mut Parser) -> PR<f32> {
    if let Ok((degrees, _)) = input.try_parse(|i| parse_math(i, Percent::No, &[Kind::Angle])) {
        return Ok(degrees);
    }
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

/// The degrees of a text that is one angle with a unit.
pub(super) fn angle_of_text(text: &str) -> Option<f32> {
    let mut input = cssparser::ParserInput::new(text);
    let mut parser = Parser::new(&mut input);
    let angle = parse_angle(&mut parser).ok()?;
    (parser.is_exhausted() && text != "0").then_some(angle)
}

/// Parses an identifier and returns it in lower case.
pub fn parse_ident(input: &mut Parser) -> PR<String> {
    input
        .expect_ident()
        .map(|s| s.to_ascii_lowercase())
        .map_err(|_| ())
}
