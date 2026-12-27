//! The math functions of CSS Values 4, section 10: `calc()`, `min()`, `max()`, `clamp()`, the stepped functions, the
//! trigonometric functions, the exponential functions, and the functions for the sign.
//!
//! The parser makes a tree and checks its type. `Calc` has only types that a property can use: a number, a length
//! (with a percentage part if the property accepts one), an angle, a time, or a percentage.
//! The parser calculates nothing: the specified value needs the units. `Calc::text` simplifies the tree.
//!
//! A computed length is `LP`. It can hold a linear function of the percentage base, one lower and one upper limit, or
//! one step. Each other function of the base is a formula: a tree that the length owns (`Formula`).

use crate::count::Deep;
use crate::layout::meter::BLOCK;
use super::values::{Cq, Ctx, FontUnit, Len, LP, PR};
use cssparser::{Parser, Token};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// The step of `round()`, `mod()`, and `rem()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Nearest,
    Up,
    Down,
    ToZero,
    Mod,
    Rem,
}

impl Step {
    /// The start of the text of the function, up to its first calculation.
    pub fn text(self) -> &'static str {
        match self {
            Step::Nearest => "round(",
            Step::Up => "round(up, ",
            Step::Down => "round(down, ",
            Step::ToZero => "round(to-zero, ",
            Step::Mod => "mod(",
            Step::Rem => "rem(",
        }
    }

    /// CSS Values 4, sections 10.3 and 10.3.1.
    pub fn apply(self, a: f64, b: f64) -> f64 {
        if self == Step::Rem {
            return a % b;
        }
        if b == 0.0 || a.is_nan() || b.is_nan() {
            return f64::NAN;
        }
        if self == Step::Mod {
            return match (a.is_finite(), b.is_finite()) {
                (false, _) => f64::NAN,
                (true, false) if a == 0.0 || (a < 0.0) == (b < 0.0) => a,
                (true, false) => f64::NAN,
                _ => a - b * (a / b).floor(),
            };
        }
        if b.is_infinite() {
            return match self {
                _ if a.is_infinite() => f64::NAN,
                Step::Up if a > 0.0 => f64::INFINITY,
                Step::Down if a < 0.0 => f64::NEG_INFINITY,
                _ => 0.0,
            };
        }
        if a.is_infinite() {
            return a;
        }
        let b = b.abs();
        let n = a / b;
        b * match self {
            Step::Up => n.ceil(),
            Step::Down => n.floor(),
            Step::ToZero => n.trunc(),
            // A number in the middle goes up.
            _ => (n + 0.5).floor(),
        }
    }
}

/// A math function. `calc()` has no node: it is a pair of parentheses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fun {
    Min,
    Max,
    Clamp,
    Step(Step),
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Atan2,
    Pow,
    Sqrt,
    Hypot,
    Log,
    Exp,
    Abs,
    Sign,
    Progress,
    /// `random()` with its base value before the other arguments (CSS Values 5, section 9).
    Random,
    /// `sibling-index()` and `sibling-count()` without an element (CSS Values 5, section 8).
    Index,
    Count,
}

/// The math functions without `calc()`, and the number of their arguments. The first argument of `round()` can be a
/// keyword: `rounding` reads it.
const FUNCTIONS: [(&str, Fun, usize, usize); 21] = [
    ("min", Fun::Min, 1, usize::MAX),
    ("max", Fun::Max, 1, usize::MAX),
    ("clamp", Fun::Clamp, 3, 3),
    ("round", Fun::Step(Step::Nearest), 1, 2),
    ("mod", Fun::Step(Step::Mod), 2, 2),
    ("rem", Fun::Step(Step::Rem), 2, 2),
    ("sin", Fun::Sin, 1, 1),
    ("cos", Fun::Cos, 1, 1),
    ("tan", Fun::Tan, 1, 1),
    ("asin", Fun::Asin, 1, 1),
    ("acos", Fun::Acos, 1, 1),
    ("atan", Fun::Atan, 1, 1),
    ("atan2", Fun::Atan2, 2, 2),
    ("pow", Fun::Pow, 2, 2),
    ("sqrt", Fun::Sqrt, 1, 1),
    ("hypot", Fun::Hypot, 1, usize::MAX),
    ("log", Fun::Log, 1, 2),
    ("exp", Fun::Exp, 1, 1),
    ("abs", Fun::Abs, 1, 1),
    ("sign", Fun::Sign, 1, 1),
    ("progress", Fun::Progress, 3, 3),
];

// ---- The functions that read the element ----

/// What `sibling-index()`, `sibling-count()`, and `random()` read.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Place {
    pub index: u32,
    pub count: u32,
    /// The number of the document and the number of the element for `random()`.
    pub seed: u64,
    pub node: u64,
}

/// The declaration that the parser reads now. `None` for `place`: the parser reads a sheet, and the functions have no value.
struct Owner {
    property: String,
    place: Option<Place>,
    /// The places of the `random()` functions that the parser read, with the number of each function from 1. The parser can read one function more than one time.
    randoms: HashMap<usize, usize>,
    /// The declaration has one of the functions.
    found: bool,
}

thread_local! {
    /// `None`: the functions are not valid, for example in a media query.
    static OWNER: RefCell<Option<Owner>> = const { RefCell::new(None) };
    /// A text of CSS of the thread had the name of one of the functions for the siblings.
    static SIBLINGS: Cell<bool> = const { Cell::new(false) };
}

/// True if a text can have one of the functions. The cascade then finds the place of each element.
pub(crate) fn reads_element(text: &str) -> bool {
    let has = |name: &str| text.contains('(') && text.as_bytes().windows(name.len()).any(|w| w.eq_ignore_ascii_case(name.as_bytes()));
    let siblings = has("sibling-index(") || has("sibling-count(");
    if siblings {
        SIBLINGS.set(true);
    }
    siblings || has("random(")
}

/// False if no text of CSS of the thread reads the siblings of an element.
pub(crate) fn has_sibling_functions() -> bool {
    SIBLINGS.get()
}

/// Runs a parser of the value of `property`, in which the functions are valid. The second result is true if the value has
/// one of them.
pub(crate) fn with_element<T>(property: &str, place: Option<Place>, f: impl FnOnce() -> T) -> (T, bool) {
    // Each `random()` copies the name: a very long name of a custom property becomes a number.
    let property = if property.len() > 256 { format!("{:x}", super::functions::hash(property)) } else { property.to_string() };
    let outer = OWNER.replace(Some(Owner { property, place, randoms: HashMap::new(), found: false }));
    let out = f();
    (out, OWNER.replace(outer).is_some_and(|o| o.found))
}

/// The parser reads the texts of the parts of the same declaration now.
pub(crate) fn restart() {
    OWNER.with_borrow_mut(|o| if let Some(o) = o { o.randoms.clear() });
}

/// A number from 0 up to 1 for a key: the same key has the same number in one document.
fn random_base(place: Place, key: &str) -> f64 {
    let node = if key.split(' ').any(|w| w == "element-scoped") { place.node } else { u64::MAX };
    let mut h = place.seed ^ 0x9E37_79B9_7F4A_7C15;
    for part in node.to_le_bytes().iter().chain(key.as_bytes()) {
        h = (h ^ u64::from(*part)).wrapping_mul(0x0000_0100_0000_01B3);
    }
    // The last step of SplitMix64 mixes all bits.
    h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((h ^ (h >> 31)) >> 11) as f64 / (1u64 << 53) as f64
}

/// The result of `random()` for a base value.
fn random(base: f64, min: f64, max: f64, step: Option<f64>) -> f64 {
    let range = max - min;
    if range.is_nan() || range.is_infinite() {
        return f64::NAN;
    }
    let range = range.max(0.0);
    match step.filter(|s| *s > 0.0 && s.is_finite()) {
        Some(step) => {
            // A small error of the division does not take the last step away.
            let last = (range / step + 1e-9).floor();
            min + (base * (last + 1.0)).floor().min(last) * step
        }
        None => min + base * range,
    }
}

fn is_calc(name: &str) -> bool {
    ["calc", "-webkit-calc", "-moz-calc"].iter().any(|n| name.eq_ignore_ascii_case(n))
}

/// The function with a name, and the limits of the number of its arguments.
pub fn function(name: &str) -> Option<(Fun, usize, usize)> {
    FUNCTIONS.iter().find(|f| name.eq_ignore_ascii_case(f.0)).map(|f| (f.1, f.2, f.3))
}

/// True for the name of a math function.
pub fn is_math(name: &str) -> bool {
    is_calc(name) || function(name).is_some() || (is_element_function(name) && OWNER.with_borrow(Option::is_some))
}

pub(super) fn is_element_function(name: &str) -> bool {
    ["sibling-index", "sibling-count", "random"].iter().any(|n| name.eq_ignore_ascii_case(n))
}

/// The keyword of the first argument of `round()`, with the comma after it.
pub fn rounding(input: &mut Parser) -> Option<Step> {
    input
        .try_parse(|i| {
            let step = match_step(i.expect_ident().map_err(|_| ())?).ok_or(())?;
            i.expect_comma().map_err(|_| ())?;
            Ok::<_, ()>(step)
        })
        .ok()
}

fn match_step(word: &str) -> Option<Step> {
    [("nearest", Step::Nearest), ("up", Step::Up), ("down", Step::Down), ("to-zero", Step::ToZero)].iter().find(|s| word.eq_ignore_ascii_case(s.0)).map(|s| s.1)
}

/// The value of a numeric constant (CSS Values 4, section 10.7).
pub fn constant(name: &str) -> Option<f64> {
    use std::f64::consts::{E, PI};
    [("e", E), ("pi", PI), ("infinity", f64::INFINITY), ("-infinity", f64::NEG_INFINITY), ("nan", f64::NAN)].iter().find(|c| name.eq_ignore_ascii_case(c.0)).map(|c| c.1)
}

/// The number with the decimal text that the style sheet has: the tokenizer gives `0.1` as an `f32`, and that is not
/// the nearest `f64`. `round(up, 0.6, 0.2)` needs the difference.
pub fn exact(v: f32) -> f64 {
    if v.fract() == 0.0 {
        return f64::from(v);
    }
    v.to_string().parse().unwrap_or_else(|_| f64::from(v))
}

/// A trigonometric function of an angle in degrees. The multiples of 90 degrees have exact results.
fn turn(fun: Fun, degrees: f64) -> f64 {
    let quarter = (degrees % 90.0 == 0.0).then(|| (degrees / 90.0).rem_euclid(4.0) as usize);
    match (fun, quarter) {
        (Fun::Sin, Some(q)) => [0.0, 1.0, 0.0, -1.0][q],
        (Fun::Cos, Some(q)) => [1.0, 0.0, -1.0, 0.0][q],
        (Fun::Tan, Some(q)) => [0.0, f64::INFINITY, 0.0, f64::NEG_INFINITY][q],
        (Fun::Sin, _) => degrees.to_radians().sin(),
        (Fun::Cos, _) => degrees.to_radians().cos(),
        _ => degrees.to_radians().tan(),
    }
}

/// The result of a function. Each angle is in degrees.
pub fn calculate(fun: Fun, args: &[f64]) -> f64 {
    let nan = || args.iter().any(|a| a.is_nan());
    let (a, b) = (args.first().copied().unwrap_or(0.0), args.get(1).copied());
    match fun {
        Fun::Min | Fun::Max | Fun::Clamp if nan() => f64::NAN,
        Fun::Min => args.iter().copied().fold(f64::INFINITY, f64::min),
        Fun::Max => args.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        Fun::Clamp => b.unwrap_or(0.0).min(args.get(2).copied().unwrap_or(0.0)).max(a),
        Fun::Step(step) => step.apply(a, b.unwrap_or(1.0)),
        Fun::Sin | Fun::Cos | Fun::Tan => turn(fun, a),
        Fun::Asin => a.asin().to_degrees(),
        Fun::Acos => a.acos().to_degrees(),
        Fun::Atan => a.atan().to_degrees(),
        Fun::Atan2 => a.atan2(b.unwrap_or(0.0)).to_degrees(),
        Fun::Pow => a.powf(b.unwrap_or(1.0)),
        Fun::Sqrt => a.sqrt(),
        Fun::Hypot if args.iter().any(|a| a.is_infinite()) => f64::INFINITY,
        Fun::Hypot => args.iter().fold(0.0, |sum: f64, a| sum.hypot(*a)),
        Fun::Log => match b {
            Some(2.0) => a.log2(),
            Some(10.0) => a.log10(),
            Some(b) => a.ln() / b.ln(),
            None => a.ln(),
        },
        Fun::Exp => a.exp(),
        Fun::Abs => a.abs(),
        Fun::Sign if a == 0.0 || a.is_nan() => a,
        Fun::Sign => a.signum(),
        Fun::Progress => {
            let (from, to) = (b.unwrap_or(0.0), args.get(2).copied().unwrap_or(1.0));
            let v = (a - from) / (to - from);
            if v.is_nan() { v } else { v.clamp(0.0, 1.0) }
        }
        Fun::Random => random(a, b.unwrap_or(0.0), args.get(2).copied().unwrap_or(0.0), args.get(3).copied()),
        Fun::Index | Fun::Count => 1.0,
    }
}

/// What one unit is a multiple of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Base {
    Number,
    /// A percentage of a length that the layout knows.
    Percent,
    /// A percentage that is the value itself (`opacity: 50%`). The value is a fraction.
    Fraction,
    Px,
    Em,
    Rem,
    Lh,
    Rlh,
    Vw,
    Vh,
    Vmin,
    Vmax,
    /// A part of the size of a container.
    Cq(Cq),
    /// A part of the metrics of a font.
    Font(FontUnit),
    Deg,
    Second,
}

#[derive(Debug)]
pub struct Unit {
    name: &'static str,
    base: Base,
    /// The number of base units.
    factor: f64,
}

impl PartialEq for Unit {
    fn eq(&self, other: &Unit) -> bool {
        self.name == other.name
    }
}

impl Unit {
    /// True if the value of a unit does not depend on the element.
    fn absolute(&self) -> bool {
        matches!(self.base, Base::Number | Base::Px | Base::Deg | Base::Second)
    }
}

const fn unit(name: &'static str, base: Base, factor: f64) -> Unit {
    Unit { name, base, factor }
}

static NUMBER: Unit = unit("", Base::Number, 1.0);
static PERCENT: Unit = unit("%", Base::Percent, 1.0);
static FRACTION: Unit = unit("%", Base::Fraction, 1.0);
static PX: Unit = unit("px", Base::Px, 1.0);
static DEG: Unit = unit("deg", Base::Deg, 1.0);
static SECOND: Unit = unit("s", Base::Second, 1.0);

/// The units of the dimensions. The engine does not measure characters in the cascade: `ch` is 0.5em, and `ic` is 1em.
static UNITS: [Unit; 54] = [
    unit("px", Base::Px, 1.0),
    unit("em", Base::Em, 1.0),
    unit("rem", Base::Rem, 1.0),
    unit("ex", Base::Font(FontUnit::Ex), 1.0),
    unit("ch", Base::Em, 0.5),
    unit("cap", Base::Font(FontUnit::Cap), 1.0),
    unit("ic", Base::Em, 1.0),
    unit("rex", Base::Font(FontUnit::Rex), 1.0),
    unit("rch", Base::Rem, 0.5),
    unit("rcap", Base::Font(FontUnit::Rcap), 1.0),
    unit("ric", Base::Rem, 1.0),
    unit("lh", Base::Lh, 1.0),
    unit("rlh", Base::Rlh, 1.0),
    unit("vw", Base::Vw, 1.0),
    unit("svw", Base::Vw, 1.0),
    unit("lvw", Base::Vw, 1.0),
    unit("dvw", Base::Vw, 1.0),
    unit("vi", Base::Vw, 1.0),
    unit("svi", Base::Vw, 1.0),
    unit("lvi", Base::Vw, 1.0),
    unit("dvi", Base::Vw, 1.0),
    unit("vh", Base::Vh, 1.0),
    unit("svh", Base::Vh, 1.0),
    unit("lvh", Base::Vh, 1.0),
    unit("dvh", Base::Vh, 1.0),
    unit("vb", Base::Vh, 1.0),
    unit("svb", Base::Vh, 1.0),
    unit("lvb", Base::Vh, 1.0),
    unit("dvb", Base::Vh, 1.0),
    unit("vmin", Base::Vmin, 1.0),
    unit("vmax", Base::Vmax, 1.0),
    unit("pt", Base::Px, 96.0 / 72.0),
    unit("pc", Base::Px, 16.0),
    unit("in", Base::Px, 96.0),
    unit("cm", Base::Px, 96.0 / 2.54),
    unit("mm", Base::Px, 96.0 / 25.4),
    unit("q", Base::Px, 96.0 / 101.6),
    unit("deg", Base::Deg, 1.0),
    unit("grad", Base::Deg, 0.9),
    unit("rad", Base::Deg, 180.0 / std::f64::consts::PI),
    unit("turn", Base::Deg, 360.0),
    unit("s", Base::Second, 1.0),
    // `Calc::from_end` finds these six by the order of `Cq`.
    unit("cqw", Base::Cq(Cq::Width), 1.0),
    unit("cqh", Base::Cq(Cq::Height), 1.0),
    unit("cqi", Base::Cq(Cq::Inline), 1.0),
    unit("cqb", Base::Cq(Cq::Block), 1.0),
    unit("cqmin", Base::Cq(Cq::Min), 1.0),
    unit("cqmax", Base::Cq(Cq::Max), 1.0),
    unit("svmin", Base::Vmin, 1.0),
    unit("lvmin", Base::Vmin, 1.0),
    unit("dvmin", Base::Vmin, 1.0),
    unit("svmax", Base::Vmax, 1.0),
    unit("lvmax", Base::Vmax, 1.0),
    unit("dvmax", Base::Vmax, 1.0),
];
static MILLISECOND: Unit = unit("ms", Base::Second, 0.001);

fn find_unit(name: &str) -> Option<&'static Unit> {
    UNITS.iter().find(|u| name.eq_ignore_ascii_case(u.name)).or_else(|| name.eq_ignore_ascii_case("ms").then_some(&MILLISECOND))
}

/// True for the name of a unit that `attr()` can give to a number.
pub(super) fn is_unit(name: &str) -> bool {
    find_unit(name).is_some() || ["fr", "dpi", "dpcm", "dppx", "x"].iter().any(|u| name.eq_ignore_ascii_case(u))
}

/// Changes a number with a unit to a length. Returns `None` for a unit that is not the unit of a length.
pub fn dimension(value: f32, name: &str) -> Option<Len> {
    let unit = find_unit(name)?;
    let v = if unit.factor == 1.0 { value } else { (f64::from(value) * unit.factor) as f32 };
    Some(match unit.base {
        Base::Px => Len::Px(v),
        Base::Em => Len::Em(v),
        Base::Rem => Len::Rem(v),
        Base::Lh => Len::Lh(v),
        Base::Rlh => Len::Rlh(v),
        Base::Vw => Len::Vw(v),
        Base::Vh => Len::Vh(v),
        Base::Vmin => Len::Vmin(v),
        Base::Vmax => Len::Vmax(v),
        Base::Cq(c) => Len::Cq(c, v),
        Base::Font(u) => Len::Font(u, v),
        _ => return None,
    })
}

/// A part of a calculation.
#[derive(Clone, Debug)]
enum Node {
    /// A number with a unit. An absolute unit is `px`, `deg`, or `s`.
    Leaf(f64, &'static Unit),
    /// The keyword `size` in the calculation of `calc-size()`.
    Size,
    Sum(Vec<Node>),
    Product(Vec<Node>),
    Negate(Box<Node>),
    Invert(Box<Node>),
    Call(Fun, Vec<Node>),
    /// `random()` in a sheet: the text of its key, and its calculation.
    Random(String, Box<Node>),
    /// `anchor()` or `anchor-size()`: a length that the layout finds.
    Anchor(Box<AnchorFn>),
}

/// `anchor()` or `anchor-size()` (CSS Anchor Positioning, sections 4 and 5).
#[derive(Clone, Debug, PartialEq)]
pub struct AnchorFn {
    /// The name of the anchor. Without it, the function uses the default anchor of the box.
    pub name: Option<crate::style::Text>,
    pub part: AnchorPart,
    fallback: Option<Node>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AnchorPart {
    Side(AnchorSide),
    /// The distance from the start side to the end side: 1 is the end side.
    Percent(f32),
    /// The keyword of `anchor-size()`. Without it, the axis is the axis of the property.
    Size(Option<AnchorDim>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnchorSide {
    Inside,
    Outside,
    Top,
    Right,
    Bottom,
    Left,
    Start,
    End,
    SelfStart,
    SelfEnd,
    Center,
}

const SIDES: [(&str, AnchorSide); 11] = [
    ("inside", AnchorSide::Inside),
    ("outside", AnchorSide::Outside),
    ("top", AnchorSide::Top),
    ("right", AnchorSide::Right),
    ("bottom", AnchorSide::Bottom),
    ("left", AnchorSide::Left),
    ("start", AnchorSide::Start),
    ("end", AnchorSide::End),
    ("self-start", AnchorSide::SelfStart),
    ("self-end", AnchorSide::SelfEnd),
    ("center", AnchorSide::Center),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnchorDim {
    Width,
    Height,
    Block,
    Inline,
    SelfBlock,
    SelfInline,
}

const DIMS: [(&str, AnchorDim); 6] = [
    ("width", AnchorDim::Width),
    ("height", AnchorDim::Height),
    ("block", AnchorDim::Block),
    ("inline", AnchorDim::Inline),
    ("self-block", AnchorDim::SelfBlock),
    ("self-inline", AnchorDim::SelfInline),
];

/// The anchor functions that a property accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnchorUse {
    No,
    /// `anchor-size()`.
    Size,
    /// `anchor()` and `anchor-size()`.
    Inset,
}

thread_local! {
    /// True after the parser found the first anchor function or the first property for anchors.
    static ANCHORS: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn note_anchors() {
    ANCHORS.set(true);
}

/// False if no style sheet of the thread has an anchor function or a property for anchors: then the cascade and the layout do not look for one.
pub(crate) fn has_anchor_functions() -> bool {
    ANCHORS.get()
}

/// Runs the parser or the cascade for an SVG file: the anchors in it do not change the state of the page.
pub(crate) fn without_anchors<T>(f: impl FnOnce() -> T) -> T {
    let before = ANCHORS.get();
    let out = f();
    ANCHORS.set(before);
    out
}

fn anchor_function(name: &str) -> Option<AnchorUse> {
    match name {
        n if n.eq_ignore_ascii_case("anchor") => Some(AnchorUse::Inset),
        n if n.eq_ignore_ascii_case("anchor-size") => Some(AnchorUse::Size),
        _ => None,
    }
}

impl AnchorFn {
    /// Parses the arguments of the function.
    fn parse(used: AnchorUse, reader: &Reader, input: &mut Parser) -> PR<AnchorFn> {
        let mut name = input.try_parse(crate::style::parse_dashed).ok();
        let word = |input: &mut Parser, words: &dyn Fn(&str) -> Option<AnchorPart>| input.try_parse(|i| i.expect_ident().map_err(|_| ()).and_then(|w| words(w).ok_or(())));
        let part = if used == AnchorUse::Size {
            let dim = |w: &str| DIMS.iter().find(|d| w.eq_ignore_ascii_case(d.0)).map(|d| AnchorPart::Size(Some(d.1)));
            word(input, &dim).unwrap_or(AnchorPart::Size(None))
        } else {
            let side = |w: &str| SIDES.iter().find(|s| w.eq_ignore_ascii_case(s.0)).map(|s| AnchorPart::Side(s.1));
            word(input, &side).or_else(|_| super::values::parse_percentage(input).map(AnchorPart::Percent))?
        };
        if name.is_none() && part != AnchorPart::Size(None) {
            name = input.try_parse(crate::style::parse_dashed).ok();
        }
        let fallback = if input.is_exhausted() {
            None
        } else {
            if name.is_some() || part != AnchorPart::Size(None) {
                input.expect_comma().map_err(|_| ())?;
            }
            let (node, ty) = reader.value(input)?;
            if Kind::of(ty) != Some(Kind::Length) || matches!(node, Node::Leaf(_, unit) if unit.base == Base::Number) {
                return Err(());
            }
            Some(node)
        };
        note_anchors();
        Ok(AnchorFn { name, part, fallback })
    }

    fn text(&self) -> String {
        let part = match self.part {
            AnchorPart::Side(side) => SIDES.iter().find(|s| s.1 == side).map(|s| s.0.to_string()),
            AnchorPart::Percent(p) => Some(format!("{}%", super::serialize::number(p * 100.0))),
            AnchorPart::Size(dim) => dim.and_then(|d| DIMS.iter().find(|s| s.1 == d)).map(|s| s.0.to_string()),
        };
        let name = self.name.as_ref().map(|n| {
            let mut out = String::new();
            let _ = cssparser::serialize_identifier(n, &mut out);
            out
        });
        let first: Vec<String> = name.into_iter().chain(part).collect();
        let fallback = self.fallback.as_ref().map(|f| if matches!(f, Node::Leaf(..)) { f.text() } else { function_text(f) });
        let args: Vec<String> = Some(first.join(" ")).filter(|t| !t.is_empty()).into_iter().chain(fallback).collect();
        format!("{}({})", if matches!(self.part, AnchorPart::Size(_)) { "anchor-size" } else { "anchor" }, args.join(", "))
    }
}

/// Two parts with NaN at the same place are equal: a declaration is equal to itself.
impl PartialEq for Node {
    fn eq(&self, other: &Node) -> bool {
        match (self, other) {
            (Node::Leaf(a, u), Node::Leaf(b, v)) => u == v && a.to_bits() == b.to_bits(),
            (Node::Size, Node::Size) => true,
            (Node::Sum(a), Node::Sum(b)) | (Node::Product(a), Node::Product(b)) => a == b,
            (Node::Negate(a), Node::Negate(b)) | (Node::Invert(a), Node::Invert(b)) => a == b,
            (Node::Call(f, a), Node::Call(g, b)) => f == g && a == b,
            (Node::Random(f, a), Node::Random(g, b)) => f == g && a == b,
            (Node::Anchor(a), Node::Anchor(b)) => a == b,
            _ => false,
        }
    }
}

/// The type of a calculation: the exponents of the length, the angle, the time, and the percentage.
/// A percentage of a length has the type of a length.
type Type = [i8; 4];

/// The type of a result that a property can use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Number,
    Length,
    Angle,
    Time,
    Percent,
}

impl Kind {
    fn of(ty: Type) -> Option<Kind> {
        Some(match ty {
            [0, 0, 0, 0] => Kind::Number,
            [1, 0, 0, 0] => Kind::Length,
            [0, 1, 0, 0] => Kind::Angle,
            [0, 0, 1, 0] => Kind::Time,
            [0, 0, 0, 1] => Kind::Percent,
            _ => return None,
        })
    }
}

/// What a percentage is in a calculation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Percent {
    /// The property accepts no percentage.
    No,
    /// A part of a length.
    OfLength,
    /// A value of its own type.
    Own,
}

struct Reader {
    percent: Percent,
    /// The keyword `size` is a value.
    size: bool,
    anchor: AnchorUse,
}

impl Reader {
    /// Parses the arguments of a math function. The parser is in the block of the function.
    fn call(&self, name: &str, input: &mut Parser) -> PR<(Node, Type)> {
        if is_calc(name) {
            return self.sum(input);
        }
        if let Some(used) = anchor_function(name) {
            if self.anchor == AnchorUse::No || (used == AnchorUse::Inset && self.anchor != AnchorUse::Inset) {
                return Err(());
            }
            let f = AnchorFn::parse(used, self, input)?;
            input.expect_exhausted().map_err(|_| ())?;
            return Ok((Node::Anchor(Box::new(f)), [1, 0, 0, 0]));
        }
        if is_element_function(name) {
            return self.element_function(name, input);
        }
        let (mut fun, least, most) = function(name).ok_or(())?;
        if fun == Fun::Step(Step::Nearest) {
            fun = rounding(input).map_or(fun, Fun::Step);
        }
        let (mut args, mut types): (Vec<Node>, Vec<Type>) = (Vec::new(), Vec::new());
        // `none` as a limit of `clamp()`: the function is a `min()` or a `max()`.
        let (mut no_low, mut no_high) = (false, false);
        loop {
            let at = args.len() + usize::from(no_low);
            if fun == Fun::Clamp && at != 1 && input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
                (no_low, no_high) = (no_low || at == 0, no_high || at == 2);
            } else {
                let (node, ty) = self.sum(input)?;
                args.push(node);
                types.push(ty);
            }
            if input.try_parse(|i| i.expect_comma()).is_err() {
                break;
            }
        }
        let count = args.len() + usize::from(no_low) + usize::from(no_high);
        if count < least || count > most {
            return Err(());
        }
        let ty = types[0];
        let (number, angle) = ([0; 4], [0, 1, 0, 0]);
        let same = types.iter().all(|t| *t == ty) && Kind::of(ty).is_some();
        let numbers = types.iter().all(|t| *t == number);
        let ty = match fun {
            Fun::Min | Fun::Max | Fun::Clamp | Fun::Hypot | Fun::Abs if same => ty,
            // Without a step, the step is the number 1.
            Fun::Step(_) if same && (types.len() == 2 || numbers) => ty,
            Fun::Sin | Fun::Cos | Fun::Tan if numbers => {
                args = vec![Node::Product(vec![args.remove(0), Node::Leaf(180.0 / std::f64::consts::PI, &DEG)])];
                number
            }
            Fun::Sin | Fun::Cos | Fun::Tan if ty == angle => number,
            Fun::Asin | Fun::Acos | Fun::Atan if numbers => angle,
            // The type of the two sides must be the type of a length without a percentage.
            Fun::Atan2 if same && !args.iter().any(Node::has_percent) => angle,
            Fun::Pow | Fun::Sqrt | Fun::Log | Fun::Exp if numbers => number,
            Fun::Sign | Fun::Progress if same => number,
            _ => return Err(()),
        };
        Ok(match (no_low, no_high) {
            (false, false) => (Node::Call(fun, args), ty),
            (true, false) => (Node::Call(Fun::Min, args), ty),
            (false, true) => (Node::Call(Fun::Max, args), ty),
            (true, true) => (args.remove(0), ty),
        })
    }

    /// `sibling-index()`, `sibling-count()`, and `random()`.
    fn element_function(&self, name: &str, input: &mut Parser) -> PR<(Node, Type)> {
        let place = OWNER.with_borrow_mut(|o| {
            let o = o.as_mut().ok_or(())?;
            o.found = true;
            Ok::<_, ()>(o.place)
        })?;
        if !name.eq_ignore_ascii_case("random") {
            input.expect_exhausted().map_err(|_| ())?;
            let index = name.eq_ignore_ascii_case("sibling-index");
            let node = match place {
                Some(p) => Node::Leaf(f64::from(if index { p.index } else { p.count }), &NUMBER),
                None => Node::Call(if index { Fun::Index } else { Fun::Count }, Vec::new()),
            };
            return Ok((node, [0; 4]));
        }
        let (key, fixed) = self.random_key(input)?;
        let base = match (place, fixed) {
            (Some(_), Some(node)) => node,
            (Some(p), None) => Node::Leaf(random_base(p, &key), &NUMBER),
            (None, _) => Node::Leaf(0.0, &NUMBER),
        };
        let mut args = vec![base];
        let mut ty = None;
        loop {
            let (node, t) = self.sum(input)?;
            if ty.is_some_and(|ty| ty != t) || Kind::of(t).is_none() || args.len() > 3 {
                return Err(());
            }
            ty = Some(t);
            args.push(node);
            if input.is_exhausted() {
                break;
            }
            input.expect_comma().map_err(|_| ())?;
        }
        let ty = ty.filter(|_| args.len() > 2).ok_or(())?;
        let call = Node::Call(Fun::Random, args);
        Ok((if place.is_some() { call } else { Node::Random(key, Box::new(call)) }, ty))
    }

    /// The `<random-key>` of `random()` with the comma after it: its text, and the number of `fixed`.
    fn random_key(&self, input: &mut Parser) -> PR<(String, Option<Node>)> {
        if input.try_parse(|i| i.expect_ident_matching("fixed")).is_ok() {
            let literal = input.try_parse(|i| i.expect_number());
            let (node, text) = match literal {
                Ok(v) if (0.0..=1.0).contains(&v) => (Node::Leaf(exact(v), &NUMBER), super::serialize::number(v)),
                Ok(_) => return Err(()),
                Err(_) => {
                    let (node, ty) = self.value(input)?;
                    let text = function_text(&node.simplify());
                    (Node::Call(Fun::Clamp, vec![Node::Leaf(0.0, &NUMBER), node, Node::Leaf(1.0, &NUMBER)]), (ty == [0; 4]).then_some(text).ok_or(())?)
                }
            };
            input.expect_comma().map_err(|_| ())?;
            return Ok((format!("fixed {text}"), Some(node)));
        }
        let start = input.position().byte_index();
        let (property, number) = OWNER.with_borrow_mut(|o| o.as_mut().map(|o| {
            let next = o.randoms.len() + 1;
            (o.property.clone(), *o.randoms.entry(start).or_insert(next))
        })).ok_or(())?;
        let whole = format!("element-scoped ua-{property}-{number}");
        let words = input.try_parse(|i| {
            let (mut name, mut element, mut scope) = (None, false, None);
            while let Ok(word) = i.try_parse(|i| i.expect_ident_cloned()) {
                let is = |w: &str| word.eq_ignore_ascii_case(w);
                if is("auto") && name.is_none() && !element && scope.is_none() {
                    i.expect_comma().map_err(|_| ())?;
                    return Ok(whole.clone());
                }
                if word.starts_with("--") && word.len() > 2 && name.is_none() {
                    let mut text = String::new();
                    let _ = cssparser::serialize_identifier(&word, &mut text);
                    name = Some(text);
                } else if is("element-scoped") && !element {
                    element = true;
                } else if is("property-scoped") && scope.is_none() {
                    scope = Some(format!("ua-{property}"));
                } else if is("property-index-scoped") && scope.is_none() {
                    scope = Some(format!("ua-{property}-{number}"));
                } else if word.starts_with("ua-") && scope.is_none() {
                    // The text of a declaration has such a name.
                    scope = Some(word.to_string());
                } else {
                    return Err(());
                }
            }
            let parts: Vec<String> = name.into_iter().chain(element.then(|| "element-scoped".to_string())).chain(scope).collect();
            i.expect_comma().map_err(|_| ())?;
            if parts.is_empty() { Err(()) } else { Ok(parts.join(" ")) }
        });
        Ok((words.unwrap_or(whole), None))
    }

    fn sum(&self, input: &mut Parser) -> PR<(Node, Type)> {
        let (first, ty) = self.product(input)?;
        let mut items = vec![first];
        loop {
            let state = input.state();
            // The operators `+` and `-` need white space on the two sides.
            let op = match (input.next_including_whitespace().cloned(), input.next().cloned()) {
                (Ok(Token::WhiteSpace(_)), Ok(Token::Delim(c @ ('+' | '-')))) => c,
                _ => {
                    input.reset(&state);
                    return Ok((if items.len() == 1 { items.remove(0) } else { Node::Sum(items) }, ty));
                }
            };
            if !matches!(input.next_including_whitespace(), Ok(Token::WhiteSpace(_))) {
                return Err(());
            }
            let (node, other) = self.product(input)?;
            if other != ty {
                return Err(());
            }
            items.push(if op == '+' { node } else { Node::Negate(Box::new(node)) });
        }
    }

    fn product(&self, input: &mut Parser) -> PR<(Node, Type)> {
        let (first, mut ty) = self.value(input)?;
        let mut items = vec![first];
        loop {
            let state = input.state();
            let divide = match input.next() {
                Ok(Token::Delim('*')) => false,
                Ok(Token::Delim('/')) => true,
                _ => {
                    input.reset(&state);
                    return Ok((if items.len() == 1 { items.remove(0) } else { Node::Product(items) }, ty));
                }
            };
            let (node, other) = self.value(input)?;
            for (a, b) in ty.iter_mut().zip(other) {
                *a = a.checked_add(if divide { b.checked_neg().ok_or(())? } else { b }).ok_or(())?;
            }
            items.push(if divide { Node::Invert(Box::new(node)) } else { node });
        }
    }

    fn value(&self, input: &mut Parser) -> PR<(Node, Type)> {
        if crate::guard::stack_low() {
            return Err(());
        }
        let nested = |input: &mut Parser, name: &str| input.parse_nested_block(|i| self.call(name, i).map_err(|_| i.new_custom_error::<(), ()>(()))).map_err(|_| ());
        match input.next().map_err(|_| ())?.clone() {
            Token::Number { value, .. } => Ok((Node::Leaf(exact(value), &NUMBER), [0; 4])),
            Token::Percentage { unit_value, .. } => match self.percent {
                Percent::No => Err(()),
                Percent::OfLength => Ok((Node::Leaf(exact(unit_value), &PERCENT), [1, 0, 0, 0])),
                Percent::Own => Ok((Node::Leaf(exact(unit_value), &FRACTION), [0, 0, 0, 1])),
            },
            Token::Dimension { value, ref unit, .. } => {
                let unit = find_unit(unit).ok_or(())?;
                let value = exact(value);
                Ok(match unit.base {
                    Base::Px => (Node::Leaf(value * unit.factor, &PX), [1, 0, 0, 0]),
                    Base::Deg => (Node::Leaf(value * unit.factor, &DEG), [0, 1, 0, 0]),
                    Base::Second => (Node::Leaf(value * unit.factor, &SECOND), [0, 0, 1, 0]),
                    _ => (Node::Leaf(value, unit), [1, 0, 0, 0]),
                })
            }
            Token::Ident(ref name) if self.size && name.eq_ignore_ascii_case("size") => Ok((Node::Size, [1, 0, 0, 0])),
            Token::Ident(ref name) => Ok((Node::Leaf(constant(name).ok_or(())?, &NUMBER), [0; 4])),
            Token::ParenthesisBlock => nested(input, "calc"),
            Token::Function(ref name) => nested(input, name),
            _ => Err(()),
        }
    }
}

/// The limits of a value with a percentage.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Limit {
    None,
    Range(f64, f64),
    Step(Step, f64),
}

/// The value of a part: `v + percent * base`, then the limit.
#[derive(Clone, Copy, Debug)]
struct Val {
    v: f64,
    percent: f64,
    /// True if the value depends on a percentage, also if `percent` is zero.
    based: bool,
    limit: Limit,
}

impl Val {
    fn plain(v: f64) -> Val {
        Val { v, percent: 0.0, based: false, limit: Limit::None }
    }

    /// The limits of a `min()` or a `max()`.
    fn range(&self) -> (f64, f64) {
        match self.limit {
            Limit::Range(lo, hi) => (lo, hi),
            _ => (f64::NEG_INFINITY, f64::INFINITY),
        }
    }

    fn scale(self, n: f64) -> Option<Val> {
        let limit = match self.limit {
            Limit::None => Limit::None,
            Limit::Range(lo, hi) if n >= 0.0 => Limit::Range(lo * n, hi * n),
            Limit::Range(lo, hi) => Limit::Range(hi * n, lo * n),
            Limit::Step(step, by) if n > 0.0 => Limit::Step(step, by * n),
            Limit::Step(step, by) => Limit::Step(
                match step {
                    Step::Up => Step::Down,
                    Step::Down => Step::Up,
                    Step::ToZero | Step::Mod | Step::Rem => step,
                    // A number in the middle goes up, so the negative function is not a `round()`.
                    Step::Nearest => return None,
                },
                by * n,
            ),
        };
        if self.based && n == 0.0 {
            return Some(Val { v: 0.0, percent: 0.0, based: true, limit: Limit::None });
        }
        Some(Val { v: self.v * n, percent: self.percent * n, based: self.based, limit })
    }

    fn add(self, other: Val) -> Option<Val> {
        let limit = match (self.limit, other.limit) {
            (Limit::None, Limit::None) => Limit::None,
            (Limit::Range(lo, hi), _) if !other.based => Limit::Range(lo + other.v, hi + other.v),
            (_, Limit::Range(lo, hi)) if !self.based => Limit::Range(lo + self.v, hi + self.v),
            (Limit::Step(..), _) if !other.based && other.v == 0.0 => self.limit,
            (_, Limit::Step(..)) if !self.based && self.v == 0.0 => other.limit,
            _ => return None,
        };
        Some(Val { v: self.v + other.v, percent: self.percent + other.percent, based: self.based || other.based, limit })
    }
}

/// The least or the largest of some values. One value can have a percentage: the lengths become its limits, and the
/// layout compares them when it knows the base. With two percentages or more, the function compares the percentages if
/// the values have no other part. If not, the result is a formula.
fn pick(values: &[Val], least: bool) -> Option<Val> {
    let better = |a: f64, b: f64| if least { a < b } else { a > b };
    if values.len() > 1 && values.iter().any(|v| matches!(v.limit, Limit::Step(..))) {
        return None;
    }
    if values.iter().filter(|v| v.based).count() == 1 {
        let based = *values.iter().find(|v| v.based)?;
        let mut limit: Option<f64> = None;
        for v in values.iter().filter(|v| !v.based) {
            limit = Some(limit.map_or(v.v, |m| if better(v.v, m) { v.v } else { m }));
        }
        let (lo, hi) = based.range();
        return Some(match limit {
            Some(m) if least => Val { limit: Limit::Range(lo.min(m), hi.min(m)), ..based },
            Some(m) => Val { limit: Limit::Range(lo.max(m), hi.max(m)), ..based },
            None => based,
        });
    }
    let percents = values.iter().all(|v| v.based && v.v == 0.0 && v.limit == Limit::None);
    if !percents && values.len() > 1 && values.iter().any(|v| v.based) {
        return None;
    }
    let key = |v: &Val| if percents { v.percent } else { v.v };
    let mut best = *values.first()?;
    for v in values {
        if better(key(v), key(&best)) || key(v).is_nan() {
            best = *v;
        }
    }
    Some(best)
}

impl Node {
    /// The value, or `None` if a computed length cannot hold it. `size` is the value of the keyword `size`.
    fn value(&self, ctx: &Ctx, size: f64) -> Option<Val> {
        Some(match self {
            Node::Leaf(v, unit) => match unit.base {
                Base::Percent => Val { v: 0.0, percent: *v, based: true, limit: Limit::None },
                base => {
                    let one = match base {
                        Base::Em => ctx.em,
                        Base::Rem => ctx.rem,
                        Base::Lh => ctx.lh,
                        Base::Rlh => ctx.rlh,
                        Base::Vw => ctx.vw / 100.0,
                        Base::Vh => ctx.vh / 100.0,
                        Base::Vmin => ctx.vw.min(ctx.vh) / 100.0,
                        Base::Vmax => ctx.vw.max(ctx.vh) / 100.0,
                        Base::Cq(c) => c.one(ctx),
                        Base::Font(u) => u.one(ctx),
                        _ => return Some(Val::plain(*v)),
                    };
                    Val::plain(v * unit.factor * f64::from(one))
                }
            },
            Node::Size => Val::plain(size),
            Node::Random(_, call) => return call.value(ctx, size),
            Node::Anchor(_) => return None,
            Node::Sum(items) => {
                let mut sum = items.first()?.value(ctx, size)?;
                for i in &items[1..] {
                    sum = sum.add(i.value(ctx, size)?)?;
                }
                sum
            }
            Node::Product(items) => {
                let mut product = items.first()?.value(ctx, size)?;
                for i in &items[1..] {
                    let other = i.value(ctx, size)?;
                    product = match (product.based, other.based) {
                        (_, false) => product.scale(other.v)?,
                        (false, true) => other.scale(product.v)?,
                        _ => return None,
                    };
                }
                product
            }
            Node::Negate(a) => a.value(ctx, size)?.scale(-1.0)?,
            Node::Invert(a) => match a.value(ctx, size)? {
                v if v.based => return None,
                v => Val::plain(1.0 / v.v),
            },
            Node::Call(fun, args) => {
                let values = args.iter().map(|a| a.value(ctx, size)).collect::<Option<Vec<Val>>>()?;
                if !values.iter().any(|v| v.based) {
                    return Some(Val::plain(calculate(*fun, &values.iter().map(|v| v.v).collect::<Vec<_>>())));
                }
                match (fun, values.as_slice()) {
                    (Fun::Min | Fun::Max, _) => return pick(&values, *fun == Fun::Min),
                    (Fun::Clamp, [lo, v, hi]) => return pick(&[*lo, pick(&[*v, *hi], true)?], false),
                    (Fun::Step(step), [a, b]) if !b.based && a.limit == Limit::None => return Some(Val { limit: Limit::Step(*step, b.v), ..*a }),
                    _ => {}
                }
                // The base is not negative, so a function of percentages only is a percentage or a number.
                if values.iter().any(|v| !v.based || v.v != 0.0 || v.limit != Limit::None) {
                    return None;
                }
                let v = calculate(*fun, &values.iter().map(|v| v.percent).collect::<Vec<_>>());
                match fun {
                    Fun::Step(_) | Fun::Hypot | Fun::Abs => Val { v: 0.0, percent: v, based: true, limit: Limit::None },
                    _ => Val::plain(v),
                }
            }
        })
    }

    /// The number of parts.
    fn count(&self) -> usize {
        1 + match self {
            Node::Leaf(..) | Node::Size => 0,
            Node::Sum(items) | Node::Product(items) | Node::Call(_, items) => items.iter().map(Node::count).sum(),
            Node::Negate(a) | Node::Invert(a) | Node::Random(_, a) => a.count(),
            Node::Anchor(a) => a.fallback.as_ref().map_or(0, Node::count),
        }
    }

    /// The number of levels.
    fn depth(&self) -> usize {
        1 + match self {
            Node::Leaf(..) | Node::Size => 0,
            Node::Sum(items) | Node::Product(items) | Node::Call(_, items) => items.iter().map(Node::depth).max().unwrap_or(0),
            Node::Negate(a) | Node::Invert(a) | Node::Random(_, a) => a.depth(),
            Node::Anchor(a) => a.fallback.as_ref().map_or(0, Node::depth),
        }
    }

    /// The same calculation with only pixels, percentages, and numbers. `scale` multiplies each length.
    fn resolved(&self, ctx: &Ctx, scale: f64) -> Node {
        let all = |items: &[Node]| items.iter().map(|i| i.resolved(ctx, scale)).collect();
        match self {
            Node::Leaf(_, unit) => match unit.base {
                Base::Percent | Base::Number | Base::Deg | Base::Second | Base::Fraction => self.clone(),
                _ => Node::Leaf(self.value(ctx, 0.0).map_or(0.0, |v| v.v) * scale, &PX),
            },
            Node::Size => Node::Leaf(0.0, &PX),
            Node::Sum(items) => Node::Sum(all(items)),
            Node::Product(items) => Node::Product(all(items)),
            Node::Call(fun, items) => Node::Call(*fun, all(items)),
            Node::Negate(a) => Node::Negate(Box::new(a.resolved(ctx, scale))),
            Node::Invert(a) => Node::Invert(Box::new(a.resolved(ctx, scale))),
            Node::Random(_, a) => a.resolved(ctx, scale),
            Node::Anchor(a) => Node::Anchor(Box::new(AnchorFn { name: a.name.clone(), part: a.part, fallback: a.fallback.as_ref().map(|f| f.resolved(ctx, scale)) })),
        }
    }

    /// The result of a calculation that `resolved` gave.
    fn at(&self, base: f64) -> f64 {
        match self {
            Node::Leaf(v, unit) if unit.base == Base::Percent => v * base,
            Node::Leaf(v, _) => *v,
            Node::Size => 0.0,
            Node::Sum(items) => items.iter().map(|i| i.at(base)).sum(),
            Node::Product(items) => items.iter().map(|i| i.at(base)).product(),
            Node::Negate(a) => -a.at(base),
            Node::Invert(a) => 1.0 / a.at(base),
            Node::Random(_, a) => a.at(base),
            Node::Anchor(a) => a.fallback.as_ref().map_or(0.0, |f| f.at(base)),
            Node::Call(fun, items) => calculate(*fun, &items.iter().map(|i| i.at(base)).collect::<Vec<_>>()),
        }
    }

    /// True if the tree has the keyword `size`. `None`: the tree is not of the form `size * a + b`.
    fn size_use(&self) -> Option<bool> {
        let count = |items: &[Node]| items.iter().map(Node::size_use).try_fold(0, |n, s| Some(n + usize::from(s?)));
        Some(match self {
            Node::Size => true,
            Node::Leaf(..) | Node::Anchor(_) => false,
            Node::Sum(items) => count(items)? > 0,
            Node::Product(items) => match count(items)? {
                0 => false,
                1 => true,
                _ => return None,
            },
            Node::Negate(a) => a.size_use()?,
            Node::Invert(a) => return a.size_use().filter(|s| !s),
            Node::Random(_, a) => a.size_use()?,
            Node::Call(_, args) => return count(args).filter(|n| *n == 0).map(|_| false),
        })
    }

    fn has_percent(&self) -> bool {
        match self {
            Node::Leaf(_, unit) => unit.base == Base::Percent,
            Node::Size => false,
            Node::Sum(items) | Node::Product(items) | Node::Call(_, items) => items.iter().any(Node::has_percent),
            Node::Negate(a) | Node::Invert(a) | Node::Random(_, a) => a.has_percent(),
            // The layout finds the value, as it does for a percentage.
            Node::Anchor(_) => true,
        }
    }

    fn has_anchor(&self) -> bool {
        match self {
            Node::Leaf(..) | Node::Size => false,
            Node::Sum(items) | Node::Product(items) | Node::Call(_, items) => items.iter().any(Node::has_anchor),
            Node::Negate(a) | Node::Invert(a) | Node::Random(_, a) => a.has_anchor(),
            Node::Anchor(_) => true,
        }
    }

    /// The calculation with a length in the place of each anchor function. `None`: a function has no anchor and no
    /// fallback.
    fn place_anchors(&self, find: &mut dyn FnMut(&AnchorFn) -> Option<f32>) -> Option<Node> {
        let mut all = |items: &[Node]| items.iter().map(|i| i.place_anchors(find)).collect::<Option<Vec<_>>>();
        Some(match self {
            Node::Leaf(..) | Node::Size => self.clone(),
            Node::Sum(items) => Node::Sum(all(items)?),
            Node::Product(items) => Node::Product(all(items)?),
            Node::Call(fun, items) => Node::Call(*fun, all(items)?),
            Node::Negate(a) => Node::Negate(Box::new(a.place_anchors(find)?)),
            Node::Invert(a) => Node::Invert(Box::new(a.place_anchors(find)?)),
            Node::Random(_, a) => a.place_anchors(find)?,
            Node::Anchor(a) => match (find(a), &a.fallback) {
                (Some(v), _) => Node::Leaf(f64::from(v), &PX),
                (None, Some(f)) => f.place_anchors(find)?,
                (None, None) => return None,
            },
        })
    }

    /// The simplification of a calculation (CSS Values 4, section 10.12).
    fn simplify(&self) -> Node {
        match self {
            Node::Leaf(..) | Node::Size => self.clone(),
            Node::Anchor(a) => Node::Anchor(Box::new(AnchorFn { name: a.name.clone(), part: a.part, fallback: a.fallback.as_ref().map(Node::simplify_fallback) })),
            Node::Negate(a) => match a.simplify() {
                Node::Leaf(v, unit) => Node::Leaf(-v, unit),
                Node::Negate(a) => *a,
                a => Node::Negate(Box::new(a)),
            },
            Node::Invert(a) => match a.simplify() {
                Node::Leaf(v, unit) if unit.base == Base::Number => Node::Leaf(1.0 / v, unit),
                Node::Invert(a) => *a,
                a => Node::Invert(Box::new(a)),
            },
            Node::Random(key, call) => match &**call {
                Node::Call(fun, args) => Node::Random(key.clone(), Box::new(Node::Call(*fun, args.iter().map(Node::simplify).collect()))),
                _ => self.clone(),
            },
            Node::Call(fun, args) => {
                let args: Vec<Node> = args.iter().map(Node::simplify).collect();
                let Some(Node::Leaf(_, unit)) = args.first() else { return Node::Call(*fun, args) };
                let values: Option<Vec<f64>> = args.iter().map(|a| matches!(a, Node::Leaf(_, u) if u == unit && u.absolute()).then(|| a.number())).collect();
                // The progress of three values with one unit does not read the unit.
                let values = values.or_else(|| (*fun == Fun::Progress && args.iter().all(|a| matches!(a, Node::Leaf(_, u) if u == unit))).then(|| args.iter().map(Node::number).collect()));
                let Some(values) = values else { return Node::Call(*fun, args) };
                let unit = match fun {
                    Fun::Asin | Fun::Acos | Fun::Atan | Fun::Atan2 => &DEG,
                    Fun::Sin | Fun::Cos | Fun::Tan | Fun::Sign | Fun::Progress => &NUMBER,
                    _ => *unit,
                };
                Node::Leaf(calculate(*fun, &values), unit)
            }
            Node::Product(items) => simplify_product(items),
            Node::Sum(items) => {
                // One leaf for each unit, and the other parts. A search in the other parts makes the time quadratic.
                let mut out: Vec<Node> = Vec::new();
                let mut rest: Vec<Node> = Vec::new();
                let mut add = |node: Node| match node {
                    Node::Leaf(v, unit) => match out.iter_mut().find_map(|n| match n {
                        Node::Leaf(w, u) if *u == unit => Some(w),
                        _ => None,
                    }) {
                        Some(w) => *w += v,
                        None => out.push(Node::Leaf(v, unit)),
                    },
                    node => rest.push(node),
                };
                for i in items {
                    match i.simplify() {
                        Node::Sum(inner) => inner.into_iter().for_each(&mut add),
                        node => add(node),
                    }
                }
                out.append(&mut rest);
                if out.len() == 1 {
                    return out.remove(0);
                }
                // The numbers, the percentages, the dimensions in the order of their units, and the other parts.
                out.sort_by_key(|n| match n {
                    Node::Leaf(_, unit) => (usize::from(!unit.name.is_empty()) + usize::from(unit.name.len() > 1 || unit.base == Base::Second), unit.name),
                    _ => (3, ""),
                });
                Node::Sum(out)
            }
        }
    }

    /// `simplify` for a fallback: `calc(1px + 2px)` stays a `calc()`.
    fn simplify_fallback(&self) -> Node {
        match (self, self.simplify()) {
            (Node::Leaf(..), node) => node,
            (_, leaf @ Node::Leaf(..)) => Node::Sum(vec![leaf]),
            (_, node) => node,
        }
    }

    fn number(&self) -> f64 {
        match self {
            Node::Leaf(v, _) => *v,
            _ => 0.0,
        }
    }

    /// The text of a part. The caller adds the parentheses that a sum or a product needs.
    fn text(&self) -> String {
        match self {
            Node::Size => "size".to_string(),
            Node::Anchor(a) => a.text(),
            Node::Leaf(v, unit) => {
                let v = if unit.name == "%" { v * 100.0 } else { *v };
                match (v.is_finite(), unit.name) {
                    (true, name) => super::serialize::number(v as f32) + name,
                    (false, name) => {
                        let word = if v.is_nan() { "NaN" } else { ["infinity", "-infinity"][usize::from(v < 0.0)] };
                        if name.is_empty() { word.to_string() } else { format!("{word} * 1{name}") }
                    }
                }
            }
            Node::Negate(a) => format!("-1 * {}", a.inner()),
            Node::Invert(a) => format!("1 / {}", a.inner()),
            Node::Call(fun, args) => {
                call_text(*fun, &args.iter().map(Node::text).collect::<Vec<_>>())
            }
            Node::Random(key, call) => {
                let args = if let Node::Call(_, args) = &**call { &args[1..] } else { &[] };
                format!("random({})", std::iter::once(key.clone()).chain(args.iter().map(Node::text)).collect::<Vec<_>>().join(", "))
            }
            Node::Sum(items) | Node::Product(items) => {
                let mut out = String::new();
                for (i, item) in items.iter().enumerate() {
                    let (op, item) = match item {
                        _ if i == 0 => ("", item.inner()),
                        Node::Negate(a) => (" - ", a.inner()),
                        Node::Invert(a) => (" / ", a.inner()),
                        Node::Leaf(v, unit) if matches!(self, Node::Sum(_)) && *v < 0.0 => (" - ", Node::Leaf(-v, unit).inner()),
                        item if matches!(self, Node::Sum(_)) => (" + ", item.inner()),
                        item => (" * ", item.inner()),
                    };
                    out.push_str(op);
                    out.push_str(&item);
                }
                out
            }
        }
    }

    /// The text of a part of another part.
    fn inner(&self) -> String {
        match self {
            Node::Leaf(v, unit) if !v.is_finite() && !unit.name.is_empty() => format!("({})", self.text()),
            Node::Leaf(..) | Node::Size | Node::Call(..) | Node::Random(..) | Node::Anchor(_) => self.text(),
            _ => format!("({})", self.text()),
        }
    }
}

fn simplify_product(items: &[Node]) -> Node {
    let mut factor = 1.0;
    let mut out: Vec<Node> = Vec::new();
    let mut add = |node: Node| match node {
        Node::Leaf(v, unit) if unit.base == Base::Number => factor *= v,
        node => out.push(node),
    };
    for i in items {
        match i.simplify() {
            Node::Product(inner) => inner.into_iter().for_each(&mut add),
            node => add(node),
        }
    }
    // Absolute lengths, angles, and times: the units of the divisors and of the factors can cancel out.
    let absolute = |n: &Node| match n {
        Node::Leaf(v, unit) if unit.absolute() => Some((*v, *unit, 1)),
        Node::Invert(a) => match &**a {
            Node::Leaf(v, unit) if unit.absolute() => Some((1.0 / v, *unit, -1)),
            _ => None,
        },
        _ => None,
    };
    if let Some(parts) = out.iter().map(absolute).collect::<Option<Vec<_>>>() {
        let power = |unit: &Unit| parts.iter().filter(|p| p.1 == unit).map(|p| p.2).sum::<i32>();
        let value = parts.iter().fold(factor, |v, p| v * p.0);
        match [&PX, &DEG, &SECOND].map(power) {
            [0, 0, 0] => return Node::Leaf(value, &NUMBER),
            [1, 0, 0] => return Node::Leaf(value, &PX),
            [0, 1, 0] => return Node::Leaf(value, &DEG),
            [0, 0, 1] => return Node::Leaf(value, &SECOND),
            _ => {}
        }
    }
    match out.as_slice() {
        [Node::Leaf(v, unit)] => return Node::Leaf(v * factor, unit),
        [Node::Sum(parts)] if parts.iter().all(|p| matches!(p, Node::Leaf(..))) => {
            let scaled = parts.iter().map(|p| match p {
                Node::Leaf(v, unit) => Node::Leaf(v * factor, unit),
                other => other.clone(),
            });
            return Node::Sum(scaled.collect());
        }
        [_] if factor == 1.0 => return out.remove(0),
        _ => {}
    }
    if factor != 1.0 {
        out.insert(0, Node::Leaf(factor, &NUMBER));
    }
    // The numbers and the units come before the functions.
    out.sort_by_key(|n| !matches!(n, Node::Leaf(..) | Node::Invert(_)));
    Node::Product(out)
}

/// A number that a computed value can hold: NaN is zero, and an infinite number is the largest number.
fn finite(v: f64, most: f64) -> f32 {
    if v.is_nan() { 0.0 } else { v.clamp(-most, most) as f32 }
}

/// The largest number of parts of a formula.
const FORMULA_PARTS: usize = 256;

/// The largest number of levels of a formula. Each function that reads a formula calls itself for each level, and it can
/// run when the stack has only its reserve.
const FORMULA_DEPTH: usize = 48;

/// True for a calculation that a formula can have.
fn fits(node: &Node) -> bool {
    node.count() <= FORMULA_PARTS && node.depth() <= FORMULA_DEPTH
}

/// A function of the percentage base that `LP` cannot hold in its numbers. Each length owns its formula: there is no
/// table that the documents share.
#[derive(Debug, PartialEq)]
pub(crate) struct Formula {
    node: Node,
    parts: usize,
    /// The formula has `anchor()` or `anchor-size()`.
    anchor: bool,
}

/// The length with a formula. `None`: the formula has too many parts or too many levels.
fn formula(node: Node) -> Option<LP> {
    let parts = node.count();
    let anchor = node.has_anchor();
    fits(&node).then(|| LP::formula(Formula { node, parts, anchor }))
}

impl Formula {
    /// The value in pixels.
    pub(super) fn at(&self, base: f32) -> f32 {
        finite(self.node.at(f64::from(base)), MAX_LENGTH)
    }

    pub(super) fn text(&self) -> String {
        function_text(&self.node)
    }

    /// The length with each length of the formula multiplied by a factor.
    pub(super) fn scaled(&self, factor: f32) -> LP {
        formula(self.node.resolved(&Ctx::new(16.0, 16.0, 0.0, 0.0), f64::from(factor))).unwrap_or(LP::ZERO_PERCENT)
    }

    /// An estimate of the bytes outside of the formula itself.
    pub(super) fn bytes(&self) -> usize {
        let part = std::mem::size_of::<Node>() + std::mem::size_of::<usize>() + if self.anchor { std::mem::size_of::<AnchorFn>() } else { 0 };
        self.parts * part
    }
}

/// `a * x + b * y`, for two lengths that have limits, steps, or formulas. `None`: the formula of the result has too many
/// parts. A transition that starts again and again makes such a formula.
pub(crate) fn combine(a: &LP, x: f32, b: &LP, y: f32) -> Option<LP> {
    let part = |l: &LP, n: f32| Node::Product(vec![l.node(), Node::Leaf(f64::from(n), &NUMBER)]);
    let node = match (part(a, x), part(b, y)) {
        (a, _) if y == 0.0 || *b == LP::ZERO => a,
        (_, b) if x == 0.0 || *a == LP::ZERO => b,
        (a, b) => Node::Sum(vec![a, b]),
    };
    let calc = Calc { node: node.simplify(), non_negative: false };
    calc.checked_length(&Ctx::new(16.0, 16.0, 0.0, 0.0), 0.0)
}

impl LP {
    /// True for a length with `anchor()` or `anchor-size()`.
    pub fn has_anchor(&self) -> bool {
        self.as_formula().is_some_and(|f| f.anchor)
    }

    /// The length with a number of pixels in the place of each anchor function. `None`: a function has no anchor and no
    /// fallback.
    pub fn place_anchors(&self, find: &mut dyn FnMut(&AnchorFn) -> Option<f32>) -> Option<LP> {
        let node = self.as_formula()?.node.place_anchors(find)?;
        Some(Calc { node: node.simplify(), non_negative: false }.length(&Ctx::new(16.0, 16.0, 0.0, 0.0), 0.0))
    }

    /// The calculation of the length.
    fn node(&self) -> Node {
        if let Some(f) = self.as_formula() {
            return f.node.clone();
        }
        let px = |v: f32| Node::Leaf(f64::from(v), &PX);
        let linear = match (self.has_percent(), self.px) {
            (false, v) => return px(v),
            (true, 0.0) => Node::Leaf(f64::from(self.percent), &PERCENT),
            (true, v) => Node::Sum(vec![Node::Leaf(f64::from(self.percent), &PERCENT), px(v)]),
        };
        if let Some((step, by)) = self.step() {
            return Node::Call(Fun::Step(step), vec![linear, px(by)]);
        }
        let (lo, hi) = self.limits();
        match (lo.is_finite(), hi.is_finite()) {
            (false, false) => linear,
            (true, false) => Node::Call(Fun::Max, vec![linear, px(lo)]),
            (false, true) => Node::Call(Fun::Min, vec![linear, px(hi)]),
            (true, true) => Node::Call(Fun::Clamp, vec![px(lo), linear, px(hi)]),
        }
    }
}

/// The largest length of a math function, in pixels. Larger lengths make the sums of the layout infinite.
pub(super) const MAX_LENGTH: f64 = 33_554_432.0;

/// The steps of the styles of an SVG file for one part of a calculation (`select::use_steps`).
const STEPS_PER_PART: u64 = 16;

/// A calculation with a type.
#[derive(Clone, Debug, PartialEq)]
pub struct Calc {
    node: Node,
    /// The property accepts no negative length: a negative result is zero.
    pub non_negative: bool,
}

impl Deep for Calc {
    fn deep(&self) -> usize {
        self.node.deep()
    }
}

/// The depth of a calculation has the limit of the depth of a value.
impl Deep for Node {
    fn deep(&self) -> usize {
        match self {
            Node::Leaf(..) | Node::Size => 0,
            Node::Sum(list) | Node::Product(list) | Node::Call(_, list) => list.deep(),
            Node::Negate(node) | Node::Invert(node) => node.deep(),
            Node::Random(key, node) => key.deep() + node.deep(),
            Node::Anchor(f) => std::mem::size_of::<AnchorFn>() + BLOCK + f.fallback.deep(),
        }
    }
}

impl Calc {
    /// Parses a math function after its name. The result has one of the types in `kinds`. An error also for a formula
    /// with too many parts.
    pub fn parse(name: &str, input: &mut Parser, percent: Percent, kinds: &[Kind]) -> PR<(Calc, Kind)> {
        Calc::parse_with(name, input, percent, kinds, AnchorUse::No)
    }

    /// The same for a property that accepts anchor functions.
    pub fn parse_with(name: &str, input: &mut Parser, percent: Percent, kinds: &[Kind], anchor: AnchorUse) -> PR<(Calc, Kind)> {
        let (node, ty) = input.parse_nested_block(|i| Reader { percent, size: false, anchor }.call(name, i).map_err(|_| i.new_custom_error::<(), ()>(()))).map_err(|_| ())?;
        let kind = Kind::of(ty).filter(|k| kinds.contains(k)).ok_or(())?;
        if node.has_percent() {
            // The form of a value does not depend on the element, if no unit is zero.
            let value = node.value(&Ctx { lh: 18.0, rlh: 19.0, cqw: 1100.0, cqh: 900.0, ..Ctx::new(16.0, 17.0, 1700.0, 1300.0) }, 0.0);
            if value.is_none() && (kind != Kind::Length || !fits(&node)) {
                return Err(());
            }
        }
        Ok((Calc { node, non_negative: false }, kind))
    }

    /// Parses the calculation of `calc-size()`: a length of the form `size * a + b`.
    pub fn parse_size(input: &mut Parser) -> PR<Calc> {
        let (node, ty) = Reader { percent: Percent::OfLength, size: true, anchor: AnchorUse::No }.sum(input)?;
        input.expect_exhausted().map_err(|_| ())?;
        node.size_use().ok_or(())?;
        let calc = Calc { node, non_negative: false };
        calc.node.value(&Ctx::new(16.0, 16.0, 100.0, 100.0), 1.0).ok_or(())?;
        Kind::of(ty).filter(|k| *k == Kind::Length).map(|_| calc).ok_or(())
    }

    /// True if the calculation of a `calc-size()` has the keyword `size`.
    pub fn uses_size(&self) -> bool {
        self.node.size_use() == Some(true)
    }

    /// `100%` minus the lengths.
    pub fn from_end(lengths: &[Len]) -> Calc {
        let node = |length: &Len| match length.clone() {
            Len::Px(v) => Node::Leaf(f64::from(v), &PX),
            Len::Em(v) | Len::Qem(v) => Node::Leaf(f64::from(v), &UNITS[1]),
            Len::Rem(v) => Node::Leaf(f64::from(v), &UNITS[2]),
            Len::Lh(v) => Node::Leaf(f64::from(v), &UNITS[11]),
            Len::Rlh(v) => Node::Leaf(f64::from(v), &UNITS[12]),
            Len::Vw(v) => Node::Leaf(f64::from(v), &UNITS[13]),
            Len::Vh(v) => Node::Leaf(f64::from(v), &UNITS[21]),
            Len::Vmin(v) => Node::Leaf(f64::from(v), &UNITS[29]),
            Len::Vmax(v) => Node::Leaf(f64::from(v), &UNITS[30]),
            Len::Cq(c, v) => Node::Leaf(f64::from(v), &UNITS[42 + c as usize]),
            Len::Font(u, v) => Node::Leaf(f64::from(v), &UNITS[[3, 5, 7, 9][u as usize]]),
            Len::Pct(v) => Node::Leaf(f64::from(v), &PERCENT),
            Len::Calc(c) => c.node,
        };
        let parts = lengths.iter().map(|l| Node::Negate(Box::new(node(l))));
        Calc { node: Node::Sum(std::iter::once(Node::Leaf(1.0, &PERCENT)).chain(parts).collect()), non_negative: false }
    }

    pub fn has_percent(&self) -> bool {
        self.node.has_percent()
    }

    /// Each element of an SVG file calculates the value again.
    fn count_work(&self) {
        super::select::use_steps(STEPS_PER_PART * self.node.count() as u64);
    }

    /// A number, an angle in degrees, a time in seconds, or a percentage as a fraction.
    pub fn number(&self) -> f32 {
        self.count_work();
        finite(self.node.value(&Ctx::new(16.0, 16.0, 0.0, 0.0), 0.0).map_or(0.0, |v| v.v), f64::from(f32::MAX))
    }

    /// The length with the keyword `size` as `size` pixels.
    pub fn length(&self, ctx: &Ctx, size: f32) -> LP {
        // The parser rejects a formula with too many parts.
        self.checked_length(ctx, size).unwrap_or(LP::ZERO_PERCENT)
    }

    /// The same, or `None` if the formula has too many parts.
    fn checked_length(&self, ctx: &Ctx, size: f32) -> Option<LP> {
        self.count_work();
        let Some(val) = self.node.value(ctx, f64::from(size)) else {
            return formula(self.node.resolved(ctx, 1.0).simplify());
        };
        let px = finite(val.v, MAX_LENGTH);
        if !val.based {
            return Some(LP::px(if self.non_negative { px.max(0.0) } else { px }));
        }
        let percent = finite(val.percent, f64::from(f32::MAX));
        let lp = LP::based(px, percent);
        Some(match val.limit {
            Limit::None => lp,
            Limit::Range(lo, hi) => lp.limited(lo as f32, hi as f32),
            Limit::Step(step, by) => lp.stepped(step, by as f32),
        })
    }
}

/// The text of the math function at the position of the parser in a specified value. `None`: the next component is not
/// a math function.
pub fn text(input: &mut Parser) -> Option<String> {
    input
        .try_parse(|i| {
            let name = match i.next_including_whitespace() {
                Ok(Token::Function(name)) if is_math(name) || anchor_function(name).is_some() => name.clone(),
                _ => return Err(()),
            };
            i.parse_nested_block(|i| Reader { percent: Percent::OfLength, size: true, anchor: AnchorUse::Inset }.call(&name, i).map_err(|_| i.new_custom_error::<(), ()>(()))).map_err(|_| ())
        })
        .ok()
        .map(|(node, _)| function_text(&node.simplify()))
}

/// The text of a math function.
pub(super) fn call_text(fun: Fun, args: &[String]) -> String {
    let start = match fun {
        Fun::Step(step) => step.text().to_string(),
        Fun::Index => "sibling-index(".to_string(),
        Fun::Count => "sibling-count(".to_string(),
        fun => FUNCTIONS.iter().find(|f| f.1 == fun).map_or("", |f| f.0).to_string() + "(",
    };
    start + &args.join(", ") + ")"
}

/// The text of the calculation of `calc-size()` up to the end of the input.
pub(super) fn size_text(input: &mut Parser) -> PR<String> {
    Ok(Calc::parse_size(input)?.node.simplify().text())
}

/// The text of a calculation with its function.
fn function_text(node: &Node) -> String {
    match node {
        Node::Call(..) | Node::Random(..) | Node::Anchor(_) => node.text(),
        node => format!("calc({})", node.text()),
    }
}
