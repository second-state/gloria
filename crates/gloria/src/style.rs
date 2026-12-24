//! Computed style: the values of all properties of one box after the cascade.

pub use crate::css::grid::{Breadth, GridAreas, GridAutoFlow, GridLine, TrackEntry, TrackList, TrackSize};
use crate::css::properties::{Prop, Sv};
use crate::css::values::{CalcBasis, CssColor, Ctx, Len, LP};
use crate::css::vars::CustomMap;
use crate::geom::{Color, Edges};
pub use crate::shape::ShapeValue;
pub use crate::paint::BorderStyle;
use std::rc::{Rc, Weak};

mod align;
mod anchor;
mod font;
mod edge;
mod mask_box;
mod motion;
mod rules;
mod text;
mod ui;

pub use align::*;
pub use anchor::*;
pub use font::*;
pub use edge::*;
pub use mask_box::*;
pub use motion::*;
pub use rules::*;
pub use text::*;
pub use ui::*;

/// Changes a specified value to the computed value of one property type.
pub trait FromSv: Sized {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<Self>;
}

macro_rules! keywords {
    ($name:ident { $($var:ident = $($css:literal)|+),* $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name { $($var),* }
        impl $name {
            pub fn from_kw(s: &str) -> Option<$name> {
                match s { $($($css)|+ => Some($name::$var),)* _ => None }
            }
        }
        impl FromSv for $name {
            fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<$name> {
                match sv { Sv::Kw(s) => $name::from_kw(s), _ => None }
            }
        }
    };
}
use keywords;

keywords!(Display {
    None = "none", Block = "block", Inline = "inline", InlineBlock = "inline-block",
    Flex = "flex" | "-webkit-flex", InlineFlex = "inline-flex" | "-webkit-inline-flex", Grid = "grid", InlineGrid = "inline-grid",
    ListItem = "list-item", FlowRoot = "flow-root", Contents = "contents",
    Table = "table", InlineTable = "inline-table", TableRowGroup = "table-row-group",
    TableHeaderGroup = "table-header-group", TableFooterGroup = "table-footer-group", TableRow = "table-row",
    TableCell = "table-cell", TableColumn = "table-column", TableColumnGroup = "table-column-group",
    TableCaption = "table-caption", Ruby = "ruby", RubyBase = "ruby-base", RubyText = "ruby-text",
    RubyBaseContainer = "ruby-base-container", RubyTextContainer = "ruby-text-container",
    // The block container of a `ruby` box that is a float, an item of a flex container, and so on.
    BlockRuby = "block ruby",
    // The old flexible boxes. They are specified values only: the cascade replaces them (`Cx::compute`).
    WebkitBox = "-webkit-box", WebkitInlineBox = "-webkit-inline-box",
});

impl Display {
    /// True for a ruby box that is in a `ruby` container: a base, an annotation, and their containers.
    pub fn is_ruby_internal(self) -> bool {
        matches!(self, Display::RubyBase | Display::RubyText | Display::RubyBaseContainer | Display::RubyTextContainer)
    }

    /// True for a row and a row group of a table: they have no margin and no padding.
    pub fn is_table_row_or_group(self) -> bool {
        matches!(self, Display::TableRow | Display::TableRowGroup | Display::TableHeaderGroup | Display::TableFooterGroup)
    }

    /// True for `inline`, `ruby`, and the boxes in a `ruby` container.
    pub fn is_inline_box(self) -> bool {
        matches!(self, Display::Inline | Display::Ruby) || self.is_ruby_internal()
    }
}
keywords!(Position { Static = "static", Relative = "relative", Sticky = "sticky", Absolute = "absolute", Fixed = "fixed" });
// `ComputedStyle::float_side` and `clear_side` give the physical side of a flow-relative one.
keywords!(Float { None = "none", Left = "left", Right = "right", InlineStart = "inline-start", InlineEnd = "inline-end" });
keywords!(Clear { None = "none", Left = "left", Right = "right", Both = "both", InlineStart = "inline-start", InlineEnd = "inline-end" });
// The types of a container for the size queries. `scroll-state` is not implemented.
keywords!(ContainerType { Normal = "normal", InlineSize = "inline-size", Size = "size" });
keywords!(BoxSizing { ContentBox = "content-box", BorderBox = "border-box" });
keywords!(Visibility { Visible = "visible", Hidden = "hidden", Collapse = "collapse" });
keywords!(Overflow { Visible = "visible", Hidden = "hidden", Clip = "clip", Scroll = "scroll", Auto = "auto" | "overlay" });
keywords!(TextAlign {
    Start = "start" | "-webkit-auto", Left = "left", Right = "right", Center = "center", WebkitCenter = "-webkit-center",
    WebkitLeft = "-webkit-left", WebkitRight = "-webkit-right",
    Justify = "justify", End = "end",
});
keywords!(Direction { Ltr = "ltr", Rtl = "rtl" });
keywords!(WritingMode {
    HorizontalTb = "horizontal-tb" | "lr" | "lr-tb" | "rl" | "rl-tb", VerticalRl = "vertical-rl" | "tb" | "tb-rl",
    VerticalLr = "vertical-lr" | "tb-lr", SidewaysRl = "sideways-rl", SidewaysLr = "sideways-lr",
});
keywords!(TextOrientation { Mixed = "mixed", Upright = "upright", Sideways = "sideways" | "sideways-right" });
keywords!(TextCombine { None = "none", All = "all" });
// The parser gives the text of these values in the order of the keywords that the names have here.
keywords!(RubyPosition { Alternate = "alternate", AlternateUnder = "alternate under", Over = "over", Under = "under" });
keywords!(RubyAlign { SpaceAround = "space-around", SpaceBetween = "space-between", Center = "center", Start = "start" });
keywords!(TextEmphasisPosition { OverRight = "over", OverLeft = "over left", UnderRight = "under", UnderLeft = "under left" });
keywords!(TextUnderlinePosition {
    Auto = "auto", Under = "under", Left = "left", Right = "right", UnderLeft = "under left", UnderRight = "under right",
});
keywords!(EmphasisShape { Dot = "dot", Circle = "circle", DoubleCircle = "double-circle", Triangle = "triangle", Sesame = "sesame" });

/// The value of `text-emphasis-style` (CSS Text Decoration 3, section 3.1).
#[derive(Clone, Debug, PartialEq)]
pub enum TextEmphasisStyle {
    None,
    /// The shape is `None` if the value has only `filled` or `open`: the writing mode gives it.
    Shape { open: bool, shape: Option<EmphasisShape> },
    /// The first typographic character unit of the string is the mark.
    Str(Rc<str>),
}

impl FromSv for TextEmphasisStyle {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<TextEmphasisStyle> {
        match sv {
            Sv::Kw(s) if s == "none" => Some(TextEmphasisStyle::None),
            Sv::Kw(s) => {
                let mut open = false;
                let mut shape = None;
                for word in s.split(' ') {
                    match word {
                        "filled" => {}
                        "open" => open = true,
                        word => shape = Some(EmphasisShape::from_kw(word)?),
                    }
                }
                Some(TextEmphasisStyle::Shape { open, shape })
            }
            Sv::Str(s) => Some(TextEmphasisStyle::Str(Rc::from(s.as_str()))),
            _ => None,
        }
    }
}

impl TextEmphasisStyle {
    /// The shape that the style shows in a writing mode.
    pub fn used_shape(shape: Option<EmphasisShape>, writing_mode: WritingMode) -> EmphasisShape {
        let vertical = matches!(writing_mode, WritingMode::VerticalRl | WritingMode::VerticalLr);
        shape.unwrap_or(if vertical { EmphasisShape::Sesame } else { EmphasisShape::Dot })
    }
}

keywords!(UnicodeBidi {
    Normal = "normal", Embed = "embed", Isolate = "isolate" | "-webkit-isolate", BidiOverride = "bidi-override",
    IsolateOverride = "isolate-override" | "-webkit-isolate-override", Plaintext = "plaintext" | "-webkit-plaintext",
});
// The two longhands of `white-space` (CSS Text 4, section 3), and `text-wrap-style`.
keywords!(WhiteSpaceCollapse {
    Collapse = "collapse", Preserve = "preserve", PreserveBreaks = "preserve-breaks", PreserveSpaces = "preserve-spaces",
    BreakSpaces = "break-spaces",
});
keywords!(TextWrapMode { Wrap = "wrap", Nowrap = "nowrap" });
// The layout reads only `auto`: each other value lays out as `auto`.
keywords!(TextWrapStyle { Auto = "auto", Balance = "balance", Stable = "stable", Pretty = "pretty" });
// The marker of a list item that the paint draws as a shape. An `@counter-style` rule cannot define these names.
keywords!(Bullet {
    Disc = "disc", Circle = "circle", Square = "square", Open = "disclosure-open", Closed = "disclosure-closed"
});

impl Bullet {
    pub fn is_disclosure(self) -> bool {
        matches!(self, Bullet::Open | Bullet::Closed)
    }
}

/// A counter style in a value: the name of a style (a predefined one, or one of an `@counter-style` rule), or
/// the style of `symbols()`. `crate::css::counter` makes the text of a counter value.
#[derive(Clone, Debug, PartialEq)]
pub enum CounterStyle {
    Name(Rc<str>),
    Symbols(Rc<crate::css::counter::Descriptors>),
}

impl CounterStyle {
    /// The style with a name. The names of the initial values are made one time for each thread.
    pub fn named(name: &'static str) -> CounterStyle {
        thread_local! {
            static NAMES: [Rc<str>; 2] = [Rc::from("disc"), Rc::from("decimal")];
        }
        NAMES.with(|names| match names.iter().find(|n| &***n == name) {
            Some(n) => CounterStyle::Name(n.clone()),
            None => CounterStyle::Name(Rc::from(name)),
        })
    }

    /// The bytes that the value holds.
    fn bytes(&self) -> usize {
        match self {
            CounterStyle::Name(name) => part(name, name.len()),
            CounterStyle::Symbols(d) => part(d, d.bytes()),
        }
    }
}

/// The value of `list-style-type`: a counter style, a string, or `none`.
#[derive(Clone, Debug, PartialEq)]
pub enum ListStyleType {
    None,
    Style(CounterStyle),
    /// The text of the marker.
    Str(Rc<str>),
}

impl FromSv for ListStyleType {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<ListStyleType> {
        match sv {
            Sv::Kw(s) if s == "none" => Some(ListStyleType::None),
            Sv::CounterStyle(style) => Some(ListStyleType::Style(style.clone())),
            Sv::Str(s) => Some(ListStyleType::Str(Rc::from(s.as_str()))),
            _ => None,
        }
    }
}
keywords!(ListStylePosition { Outside = "outside", Inside = "inside" });
keywords!(FlexDirection { Row = "row", RowReverse = "row-reverse", Column = "column", ColumnReverse = "column-reverse" });
keywords!(FlexWrap { Nowrap = "nowrap", Wrap = "wrap", WrapReverse = "wrap-reverse" });

/// `font-style`. The text interface of the host has one slanted form for `Italic` and `Oblique`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FontStyle {
    Normal,
    Italic,
    /// The angle in degrees.
    Oblique(f32),
}

impl FontStyle {
    /// The angle of `oblique` without an angle.
    pub const OBLIQUE: f32 = 14.0;

    pub fn is_slanted(self) -> bool {
        self != FontStyle::Normal
    }

    /// The computed value as text.
    pub fn text(self) -> String {
        match self {
            FontStyle::Normal | FontStyle::Oblique(0.0) => "normal".to_string(),
            FontStyle::Italic => "italic".to_string(),
            FontStyle::Oblique(Self::OBLIQUE) => "oblique".to_string(),
            FontStyle::Oblique(angle) => format!("oblique {}deg", crate::css::serialize::number(angle)),
        }
    }
}

impl FromSv for FontStyle {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<FontStyle> {
        match sv {
            Sv::Kw(s) => Some(if s == "italic" { FontStyle::Italic } else { FontStyle::Normal }),
            Sv::Oblique(angle) => Some(FontStyle::Oblique(*angle)),
            _ => None,
        }
    }
}

keywords!(BorderCollapse { Separate = "separate", Collapse = "collapse" });
keywords!(TableLayout { Auto = "auto", Fixed = "fixed" });
keywords!(CaptionSide { Top = "top", Bottom = "bottom" });
keywords!(WordBreak { Normal = "normal", KeepAll = "keep-all", BreakAll = "break-all", BreakWord = "break-word" });
keywords!(OverflowWrap { Normal = "normal", BreakWord = "break-word", Anywhere = "anywhere" });
keywords!(LineBreak { Auto = "auto", Loose = "loose", Normal = "normal", Strict = "strict", Anywhere = "anywhere" });
// There is no dictionary for hyphenation: `auto` has the effect of `manual`.
keywords!(Hyphens { None = "none", Manual = "manual", Auto = "auto" });
// The decoder turns a JPEG file by its Exif orientation. The value `none` is not implemented.
keywords!(ImageOrientation { FromImage = "from-image" });
keywords!(ImageRendering {
    Auto = "auto", Smooth = "smooth", HighQuality = "high-quality", Pixelated = "pixelated",
    CrispEdges = "crisp-edges", WebkitOptimizeContrast = "-webkit-optimize-contrast",
});

keywords!(BoxDecorationBreak { Slice = "slice", Clone = "clone" });

impl ImageRendering {
    /// The sampling that the host uses when it draws an image with a scale.
    pub fn sampling(self) -> crate::paint::Sampling {
        match self {
            ImageRendering::Pixelated | ImageRendering::CrispEdges | ImageRendering::WebkitOptimizeContrast => crate::paint::Sampling::Nearest,
            _ => crate::paint::Sampling::Smooth,
        }
    }
}
keywords!(ObjectFit { Fill = "fill", Contain = "contain", Cover = "cover", None = "none", ScaleDown = "scale-down" });
// CSS UI 4, section 7.2. Each keyword except `none` gives a control the look of the engine.
keywords!(Appearance {
    None = "none", Auto = "auto", Textfield = "textfield", MenulistButton = "menulist-button", Button = "button",
    Checkbox = "checkbox", Listbox = "listbox", Menulist = "menulist", Meter = "meter", ProgressBar = "progress-bar",
    Radio = "radio", Searchfield = "searchfield", Textarea = "textarea",
});
keywords!(UserSelect { Auto = "auto", Text = "text", None = "none", All = "all", Contain = "contain" });
keywords!(Overlay { None = "none", Auto = "auto" });
keywords!(ReadingFlow {
    Normal = "normal", SourceOrder = "source-order", FlexVisual = "flex-visual", FlexFlow = "flex-flow",
    GridRows = "grid-rows", GridColumns = "grid-columns", GridOrder = "grid-order",
});
keywords!(TouchCallout { Default = "default", None = "none" });
keywords!(PointerEvents {
    Auto = "auto", VisiblePainted = "visiblepainted", VisibleFill = "visiblefill", VisibleStroke = "visiblestroke", Visible = "visible",
    Painted = "painted", Fill = "fill", Stroke = "stroke", All = "all", None = "none",
});

/// `text-overflow`: the text at the end of a line that is cut.
#[derive(Clone, Debug, PartialEq)]
pub enum TextOverflow {
    Clip,
    Ellipsis,
    Text(Rc<str>),
}

impl TextOverflow {
    /// The text that shows, without its end if it is very long: each line has a copy.
    pub fn text(&self) -> &str {
        match self {
            TextOverflow::Clip => "",
            TextOverflow::Ellipsis => "\u{2026}",
            TextOverflow::Text(s) => s.char_indices().nth(512).map_or(s, |(end, _)| &s[..end]),
        }
    }
}

impl FromSv for TextOverflow {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<TextOverflow> {
        match sv {
            Sv::Kw(s) if s == "clip" => Some(TextOverflow::Clip),
            Sv::Kw(_) => Some(TextOverflow::Ellipsis),
            Sv::Str(s) => Some(TextOverflow::Text(Rc::from(s.as_str()))),
            _ => None,
        }
    }
}

keywords!(ScrollbarWidth { Auto = "auto", Thin = "thin", None = "none" });
keywords!(ColumnSpan { None = "none", All = "all" });
keywords!(ColumnWrap {
    Auto = "auto", NoWrap = "nowrap", Wrap = "wrap",
});

keywords!(MarginTrim {
    None = "none", Block = "block", BlockStart = "block-start", BlockEnd = "block-end",
});

impl MarginTrim {
    /// True if the box trims the margins of its first children.
    pub(crate) fn start(self) -> bool {
        matches!(self, MarginTrim::Block | MarginTrim::BlockStart)
    }

    /// True if the box trims the margins of its last children.
    pub(crate) fn end(self) -> bool {
        matches!(self, MarginTrim::Block | MarginTrim::BlockEnd)
    }
}

keywords!(ColumnFill { Balance = "balance", Auto = "auto" });
// `break-before` and `break-after`. Only the values for columns have an effect: there are no pages.
keywords!(BreakBetween {
    Auto = "auto", Avoid = "avoid", AvoidPage = "avoid-page", AvoidColumn = "avoid-column", Column = "column", Page = "page", Left = "left",
    Right = "right", Recto = "recto", Verso = "verso",
});
keywords!(BreakInside { Auto = "auto", Avoid = "avoid", AvoidPage = "avoid-page", AvoidColumn = "avoid-column" });

impl BreakBetween {
    /// True if a break between columns at this place is not wanted.
    pub fn avoids_column(self) -> bool {
        matches!(self, BreakBetween::Avoid | BreakBetween::AvoidColumn)
    }
}

impl BreakInside {
    pub fn avoids_column(self) -> bool {
        matches!(self, BreakInside::Avoid | BreakInside::AvoidColumn)
    }
}

keywords!(RepeatMode { Repeat = "repeat", Space = "space", Round = "round", NoRepeat = "no-repeat" });
keywords!(BorderRepeat { Stretch = "stretch", Repeat = "repeat", Round = "round", Space = "space" });
// `Text` is only a value of `background-clip`.
// `Text` is for `background-clip`, and `NoClip` is for `mask-clip`.
keywords!(BgBox { BorderBox = "border-box", PaddingBox = "padding-box", ContentBox = "content-box", Text = "text", NoClip = "no-clip" });
keywords!(MaskMode { MatchSource = "match-source", Alpha = "alpha", Luminance = "luminance" });
keywords!(MaskComposite { Add = "add", Subtract = "subtract", Intersect = "intersect", Exclude = "exclude" });
keywords!(BgAttachment { Scroll = "scroll", Fixed = "fixed", Local = "local" });
keywords!(AnimationComposition { Replace = "replace", Add = "add", Accumulate = "accumulate" });
keywords!(AnimationDirection { Normal = "normal", Reverse = "reverse", Alternate = "alternate", AlternateReverse = "alternate-reverse" });
keywords!(AnimationFillMode { None = "none", Forwards = "forwards", Backwards = "backwards", Both = "both" });
keywords!(AnimationPlayState { Running = "running", Paused = "paused" });
keywords!(TransitionBehavior { Normal = "normal", AllowDiscrete = "allow-discrete" });

/// Where a `steps()` timing function changes its value in each step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepPosition {
    Start,
    End,
    None,
    Both,
}

/// A timing function of a transition or of an animation. `crate::animate` evaluates it.
#[derive(Clone, Debug, PartialEq)]
pub enum Easing {
    Linear,
    /// `linear()` with stops (CSS Easing 2): the points of the function, each with its output and its input.
    /// The inputs do not decrease. The list has two points or more.
    LinearStops(Rc<[(f32, f32)]>),
    /// The two control points of the curve: x1, y1, x2, y2.
    CubicBezier(f32, f32, f32, f32),
    Steps(u32, StepPosition),
}

impl Easing {
    pub const EASE: Easing = Easing::CubicBezier(0.25, 0.1, 0.25, 1.0);

    /// The serialization of the function.
    pub fn text(&self) -> String {
        match self {
            Easing::Linear => "linear".to_string(),
            Easing::LinearStops(points) => {
                // An `f32` has about 7 digits: the text has 4 digits after the point of a percentage.
                let percent = |i: f32| (f64::from(i) * 1_000_000.0).round() / 10_000.0;
                let list: Vec<String> = points.iter().map(|(o, i)| format!("{} {}%", o, percent(*i))).collect();
                format!("linear({})", list.join(", "))
            }
            Easing::CubicBezier(0.25, 0.1, 0.25, 1.0) => "ease".to_string(),
            Easing::CubicBezier(0.42, 0.0, 1.0, 1.0) => "ease-in".to_string(),
            Easing::CubicBezier(0.0, 0.0, 0.58, 1.0) => "ease-out".to_string(),
            Easing::CubicBezier(0.42, 0.0, 0.58, 1.0) => "ease-in-out".to_string(),
            Easing::CubicBezier(a, b, c, d) => format!("cubic-bezier({a}, {b}, {c}, {d})"),
            Easing::Steps(n, StepPosition::End) => format!("steps({n})"),
            Easing::Steps(n, p) => {
                let p = match p {
                    StepPosition::Start => "start",
                    StepPosition::None => "jump-none",
                    StepPosition::Both => "jump-both",
                    StepPosition::End => "end",
                };
                format!("steps({n}, {p})")
            }
        }
    }
}

impl FromSv for Easing {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<Easing> {
        match sv {
            Sv::Easing(e) => Some(e.clone()),
            _ => None,
        }
    }
}

/// One item of `transition-property`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransitionProperty {
    All,
    None,
    /// The name of a longhand or of a shorthand, in lower case. A name that the engine does not know matches nothing.
    Name(Rc<str>),
}

impl FromSv for TransitionProperty {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<TransitionProperty> {
        match sv {
            Sv::Kw(s) if s == "all" => Some(TransitionProperty::All),
            Sv::Kw(s) if s == "none" => Some(TransitionProperty::None),
            Sv::Kw(s) => Some(TransitionProperty::Name(Rc::from(s.as_str()))),
            _ => None,
        }
    }
}

/// The value of `color-scheme` (CSS Color Adjustment 1, section 2.2), and the value of `<meta name=color-scheme>`.
/// The default value is `normal`. The engine knows `light` and `dark`; it keeps no other name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ColorSchemes(u8);

impl ColorSchemes {
    const LIGHT: u8 = 1;
    const DARK: u8 = 2;
    /// `dark` comes before `light`.
    const DARK_FIRST: u8 = 4;
    const ONLY: u8 = 8;
    /// The list has no name that the engine knows.
    const OTHER: u8 = 16;

    /// The value of a list of names in lowercase that the parser accepted.
    pub fn from_text(text: &str) -> ColorSchemes {
        let mut bits = 0;
        for name in text.split_ascii_whitespace() {
            bits |= match name {
                "normal" => 0,
                "light" => ColorSchemes::LIGHT,
                "dark" if bits & ColorSchemes::LIGHT == 0 => ColorSchemes::DARK | ColorSchemes::DARK_FIRST,
                "dark" => ColorSchemes::DARK,
                "only" => ColorSchemes::ONLY,
                _ => ColorSchemes::OTHER,
            };
        }
        if bits & (ColorSchemes::LIGHT | ColorSchemes::DARK) != 0 {
            bits &= !ColorSchemes::OTHER;
        }
        ColorSchemes(bits)
    }

    pub fn text(self) -> String {
        let has = |bit: u8| self.0 & bit != 0;
        let mut names = match (has(ColorSchemes::LIGHT), has(ColorSchemes::DARK)) {
            (true, true) if has(ColorSchemes::DARK_FIRST) => "dark light",
            (true, true) => "light dark",
            (_, true) => "dark",
            // A list of unknown names has the used color scheme `light`.
            (true, _) | (_, false) if self.0 != 0 => "light",
            _ => "normal",
        }
        .to_string();
        if has(ColorSchemes::ONLY) {
            names.push_str(" only");
        }
        names
    }

    /// True if the used color scheme is dark. `page` has the color schemes of the document, and `prefers` is true
    /// if the user prefers the dark one.
    pub fn is_dark(self, page: ColorSchemes, prefers: bool) -> bool {
        let list = if self.0 == 0 { page.0 } else { self.0 };
        match (list & ColorSchemes::LIGHT != 0, list & ColorSchemes::DARK != 0) {
            (true, true) => prefers,
            (_, dark) => dark,
        }
    }

    /// True if `prefers-color-scheme` is `dark` in an SVG file that an element with this value shows as an image. The
    /// file gets the used color scheme of the element. Without a list of the element and of the page, it gets the
    /// scheme that the user prefers (as in Chrome).
    pub fn image_is_dark(self, page: ColorSchemes, prefers: bool) -> bool {
        if self.0 == 0 && page.0 == 0 { prefers } else { self.is_dark(page, prefers) }
    }
}

impl FromSv for ColorSchemes {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<ColorSchemes> {
        match sv {
            Sv::Kw(text) => Some(ColorSchemes::from_text(text)),
            _ => None,
        }
    }
}

/// The value of a presentation property of SVG (`fill`, `stroke-width`, and the others): the text of the
/// declaration, or `None` if no declaration gives a value. The SVG renderer parses the text (`crate::svg::style`).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SvgValue(pub Option<Rc<str>>);

/// The text of a length for the parser of SVG. `None`: the length has a function of a percentage.
fn svg_length(sv: &Sv, ctx: &Ctx) -> Option<String> {
    let Sv::Len(len) = sv else { return None };
    let len = len.to_lp(ctx);
    let percent = (len.percent * 100.0).clamp(-1.0e30, 1.0e30);
    Some(match (len.is_linear(), len.has_percent(), len.px) {
        (false, ..) => return None,
        (_, false, px) => format!("{px}px"),
        (_, true, 0.0) => format!("{percent}%"),
        (_, true, px) => format!("calc({percent}% {} {}px)", if px < 0.0 { '-' } else { '+' }, px.abs()),
    })
}

impl FromSv for SvgValue {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<SvgValue> {
        let value = |text: String| Some(SvgValue(Some(text.into())));
        match sv {
            Sv::Len(_) => svg_length(sv, ctx).and_then(value),
            Sv::Num(n) => value(n.to_string()),
            Sv::List(list) if !crate::css::select::use_steps(256 * list.len() as u64) => None,
            Sv::List(list) => list.iter().map(|item| svg_length(item, ctx)).collect::<Option<Vec<_>>>().and_then(|l| value(l.join(", "))),
            Sv::Str(s) => Some(SvgValue(Some(match crate::css::color::scheme_text(s, ctx.dark) {
                Some(color) => color.into(),
                None => Rc::from(s.as_str()),
            }))),
            _ => None,
        }
    }
}

/// One item of `animation-name`: the name of an `@keyframes` rule, or `None` for `none`.
impl FromSv for Option<Rc<str>> {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<Option<Rc<str>>> {
        match sv {
            Sv::Kw(s) if s == "none" => Some(None),
            Sv::Str(s) => Some(Some(Rc::from(s.as_str()))),
            _ => None,
        }
    }
}

/// The value of `background-repeat` for one layer: one mode for each axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BgRepeat {
    pub x: RepeatMode,
    pub y: RepeatMode,
}

impl BgRepeat {
    pub const REPEAT: BgRepeat = BgRepeat { x: RepeatMode::Repeat, y: RepeatMode::Repeat };
    pub const NO_REPEAT: BgRepeat = BgRepeat { x: RepeatMode::NoRepeat, y: RepeatMode::NoRepeat };
}

impl FromSv for BgRepeat {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<BgRepeat> {
        match sv {
            Sv::Repeat(x, y) => Some(BgRepeat { x: *x, y: *y }),
            _ => None,
        }
    }
}

/// The values of one background property, one for each layer. The list is not empty.
/// A list that is shorter than the list of the images repeats (`get`).
#[derive(Clone, Debug, PartialEq)]
pub struct Layers<T>(pub Rc<[T]>);

impl<T> Layers<T> {
    pub fn one(value: T) -> Layers<T> {
        Layers(Rc::from(vec![value]))
    }
    /// The value for the layer `i`.
    pub fn get(&self, i: usize) -> &T {
        &self.0[i % self.0.len()]
    }
}

impl<T: FromSv> FromSv for Layers<T> {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<Layers<T>> {
        match sv {
            Sv::List(items) if !items.is_empty() => {
                let values: Option<Vec<T>> = items.iter().map(|i| T::from_sv(i, ctx)).collect();
                values.map(|v| Layers(Rc::from(v)))
            }
            _ => None,
        }
    }
}
keywords!(Cursor {
    Auto = "auto", Default = "default", Pointer = "pointer", Text = "text", Move = "move", NotAllowed = "not-allowed",
    Wait = "wait", Progress = "progress", Crosshair = "crosshair", Help = "help", Grab = "grab" | "-webkit-grab", Grabbing = "grabbing" | "-webkit-grabbing",
    None = "none", ColResize = "col-resize", RowResize = "row-resize", ZoomIn = "zoom-in" | "-webkit-zoom-in", ZoomOut = "zoom-out" | "-webkit-zoom-out",
    ContextMenu = "context-menu", Cell = "cell", VerticalText = "vertical-text", Alias = "alias", Copy = "copy", NoDrop = "no-drop",
    AllScroll = "all-scroll", EResize = "e-resize", NResize = "n-resize", NeResize = "ne-resize", NwResize = "nw-resize", SResize = "s-resize",
    SeResize = "se-resize", SwResize = "sw-resize", WResize = "w-resize", EwResize = "ew-resize", NsResize = "ns-resize",
    NeswResize = "nesw-resize", NwseResize = "nwse-resize",
});

impl FromSv for BorderStyle {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<BorderStyle> {
        match sv {
            Sv::Kw(s) => border_style_kw(s),
            _ => None,
        }
    }
}

/// `outline-style`. The engine draws `auto` as a solid line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutlineStyle {
    pub auto: bool,
    pub line: BorderStyle,
}

impl FromSv for OutlineStyle {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<OutlineStyle> {
        let Sv::Kw(s) = sv else { return None };
        let auto = s == "auto";
        Some(OutlineStyle { auto, line: if auto { BorderStyle::Solid } else { border_style_kw(s)? } })
    }
}

pub fn border_style_kw(s: &str) -> Option<BorderStyle> {
    Some(match s {
        "none" => BorderStyle::None,
        "hidden" => BorderStyle::Hidden,
        "solid" => BorderStyle::Solid,
        "dashed" => BorderStyle::Dashed,
        "dotted" => BorderStyle::Dotted,
        "double" => BorderStyle::Double,
        "groove" => BorderStyle::Groove,
        "ridge" => BorderStyle::Ridge,
        "inset" => BorderStyle::Inset,
        "outset" => BorderStyle::Outset,
        _ => return None,
    })
}

/// A size: `auto` (or `none` for a maximum), a length with a percentage, or a content keyword.
#[derive(Clone, Debug, PartialEq)]
pub enum Size {
    Auto,
    Lp(LP),
    MinContent,
    MaxContent,
    FitContent,
    /// `stretch`: the margin box has the size of the containing block (CSS Sizing 4). If that size is not
    /// definite, it is the initial value of the property. `LayoutCx::stretch_width` and `stretch_height` give the size.
    Stretch,
    /// `fit-content(L)`: the `fit-content` width with the limit `L` in the place of the available width.
    FitContentFn(LP),
    /// `calc-size()` with a basis that is not a length.
    Calc(CalcSize),
}

/// The basis of a `calc-size()` value: the keyword that gives the size `size`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeBasis {
    Auto,
    MinContent,
    MaxContent,
    FitContent,
    Stretch,
    /// Only for `flex-basis`.
    Content,
}

/// `calc-size(basis, size * scale + add)` (CSS Values 5, section 10). The calculation has only this form, so
/// two values with one basis have values between them.
#[derive(Clone, Debug, PartialEq)]
pub struct CalcSize {
    pub basis: SizeBasis,
    pub scale: f32,
    pub add: LP,
}

impl CalcSize {
    /// `calc-size(auto, size)`: the size of `auto`.
    pub const AUTO: CalcSize = CalcSize { basis: SizeBasis::Auto, scale: 1.0, add: LP::ZERO };

    /// The basis as a value of a size property.
    pub fn keyword(&self) -> Size {
        match self.basis {
            SizeBasis::Auto => Size::Auto,
            SizeBasis::MinContent => Size::MinContent,
            SizeBasis::MaxContent | SizeBasis::Content => Size::MaxContent,
            SizeBasis::FitContent => Size::FitContent,
            SizeBasis::Stretch => Size::Stretch,
        }
    }

    /// The content-box size for the content-box size `base` that the basis gives. `size` is the size of the box
    /// that `box-sizing` names; `bp` is the border and the padding on the axis. A percentage without a base has
    /// no value: the result is `base`.
    pub fn used(&self, base: f32, percent_base: Option<f32>, bp: f32, box_sizing: BoxSizing) -> f32 {
        let Some(add) = self.add.resolve_opt(percent_base) else { return base };
        let extra = if box_sizing == BoxSizing::BorderBox { bp } else { 0.0 };
        (self.scale * (base + extra) + add - extra).max(0.0)
    }

    /// The same value as a simpler value, if there is one: the keyword of the basis for `size`.
    pub fn simple(self) -> Size {
        if self.scale == 1.0 && self.add == LP::ZERO {
            self.keyword()
        } else {
            Size::Calc(self)
        }
    }
}

impl Size {
    pub const ZERO: Size = Size::Lp(LP::ZERO);
    pub fn is_auto(&self) -> bool {
        matches!(self, Size::Auto)
    }
    /// The calculation for a size that is `auto` or that has `auto` as its basis: `calc-size(auto, size)` for
    /// `auto`. A box whose size stretches gives the size of the stretch to this calculation.
    pub fn of_auto(&self) -> Option<CalcSize> {
        match self {
            Size::Auto => Some(CalcSize::AUTO),
            Size::Calc(c) if c.basis == SizeBasis::Auto => Some(c.clone()),
            _ => None,
        }
    }
    /// The calculation from the height of the content, for a value whose height is that height: a content keyword, and
    /// `calc-size()` with a content keyword or with `auto`.
    pub fn of_content(&self) -> Option<CalcSize> {
        match self {
            Size::MinContent | Size::MaxContent | Size::FitContent => Some(CalcSize { basis: SizeBasis::MinContent, ..CalcSize::AUTO }),
            Size::Calc(c) if c.basis != SizeBasis::Stretch => Some(c.clone()),
            _ => None,
        }
    }
    /// True for a size that the content does not change: a length, a percentage, or `stretch`.
    pub fn is_given(&self) -> bool {
        matches!(self, Size::Lp(_) | Size::Stretch | Size::Calc(CalcSize { basis: SizeBasis::Stretch, .. }))
    }
    /// True for a size that needs the size of the containing block: a percentage, or `stretch`.
    pub fn needs_base(&self) -> bool {
        match self {
            Size::Lp(lp) => lp.has_percent(),
            Size::Stretch => true,
            Size::Calc(c) => c.basis == SizeBasis::Stretch,
            _ => false,
        }
    }
    /// The length in pixels, or `None` for `auto`, for a content keyword, and for a percentage of an unknown base.
    pub fn resolve(&self, base: Option<f32>) -> Option<f32> {
        match self {
            Size::Lp(lp) => lp.resolve_opt(base),
            _ => None,
        }
    }
    /// The length in pixels. `auto` is zero.
    pub fn or_zero(&self, base: f32) -> f32 {
        self.resolve(Some(base)).unwrap_or(0.0)
    }
}

impl FromSv for Size {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<Size> {
        match sv {
            Sv::Kw(s) => match s.as_str() {
                "auto" | "none" => Some(Size::Auto),
                // The content gives the base size of a flex item, not its `width`.
                "content" => Some(Size::MaxContent),
                "min-content" | "-webkit-min-content" => Some(Size::MinContent),
                "max-content" | "-webkit-max-content" => Some(Size::MaxContent),
                "fit-content"
                | "-webkit-fit-content"
                | "-moz-fit-content" => Some(Size::FitContent),
                "stretch" | "-webkit-fill-available" => Some(Size::Stretch),
                _ => None,
            },
            Sv::Len(l) => Some(Size::Lp(l.to_lp(ctx))),
            Sv::FitContent(l) => Some(Size::FitContentFn(l.to_lp(ctx))),
            Sv::CalcSize(c) => {
                let (scale, add) = c.linear(ctx);
                let basis = match &c.basis {
                    CalcBasis::Auto => SizeBasis::Auto,
                    CalcBasis::MinContent => SizeBasis::MinContent,
                    CalcBasis::MaxContent => SizeBasis::MaxContent,
                    CalcBasis::FitContent => SizeBasis::FitContent,
                    CalcBasis::Stretch => SizeBasis::Stretch,
                    CalcBasis::Content => SizeBasis::Content,
                    // Without a basis, `size` is zero.
                    CalcBasis::Any => return Some(Size::Lp(add)),
                    // A basis that is a length gives a length. The limits of a `min()` or a `max()` in the basis
                    // stay only if the calculation is `size`.
                    CalcBasis::Len(l) => {
                        let b = l.to_lp(ctx);
                        return Some(Size::Lp(if scale == 1.0 && add == LP::ZERO { b } else { LP::new(scale * b.px + add.px, scale * b.percent + add.percent) }));
                    }
                };
                Some(Size::Calc(CalcSize { basis, scale, add }))
            }
            _ => None,
        }
    }
}

impl FromSv for LP {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<LP> {
        match sv {
            Sv::Len(l) => Some(l.to_lp(ctx)),
            Sv::Kw(s) if s == "normal" => Some(LP::NORMAL),
            _ => None,
        }
    }
}

impl FromSv for f32 {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<f32> {
        match sv {
            // Only `letter-spacing` and `word-spacing` accept a percentage here.
            Sv::Len(l) => Some(l.to_lp(ctx).resolve(ctx.em)),
            Sv::Num(n) => Some(*n),
            Sv::Kw(s) => match s.as_str() {
                "thin" => Some(1.0),
                "medium" => Some(3.0),
                "thick" => Some(5.0),
                "normal" => Some(0.0),
                _ => None,
            },
            _ => None,
        }
    }
}

impl FromSv for i32 {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<i32> {
        match sv {
            Sv::Num(n) => Some(*n as i32),
            _ => None,
        }
    }
}

impl FromSv for Option<i32> {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<Option<i32>> {
        match sv {
            Sv::Num(n) => Some(Some(*n as i32)),
            Sv::Kw(s) if s == "auto" => Some(None),
            _ => None,
        }
    }
}

impl FromSv for u16 {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<u16> {
        match sv {
            Sv::Num(n) => Some(n.clamp(1.0, 1000.0) as u16),
            Sv::Kw(s) => match s.as_str() {
                "normal" => Some(400),
                "bold" => Some(700),
                _ => None,
            },
            _ => None,
        }
    }
}

impl FromSv for Color {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<Color> {
        match sv {
            // `currentColor` for the `color` property is the inherited value: the field keeps it.
            Sv::Color(CssColor::Rgba(c)) => Some(*c),
            _ => None,
        }
    }
}

impl FromSv for CssColor {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<CssColor> {
        match sv {
            Sv::Color(c) => Some(c.in_scheme(ctx.dark)),
            _ => None,
        }
    }
}

/// `auto` is `None`.
impl FromSv for Option<CssColor> {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<Option<CssColor>> {
        match sv {
            Sv::Color(c) => Some(Some(c.in_scheme(ctx.dark))),
            Sv::Kw(_) => Some(None),
            _ => None,
        }
    }
}

impl FromSv for Rc<[String]> {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<Rc<[String]>> {
        match sv {
            Sv::Families(f) => Some(f.clone().into()),
            _ => None,
        }
    }
}

impl FromSv for [LP; 2] {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<[LP; 2]> {
        match sv {
            Sv::Pair(a, b) => Some([a.to_lp(ctx), b.to_lp(ctx)]),
            _ => None,
        }
    }
}

impl FromSv for [LP; 3] {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<[LP; 3]> {
        match sv {
            Sv::Origin(p) => Some([p[0].to_lp(ctx), p[1].to_lp(ctx), p[2].to_lp(ctx)]),
            _ => None,
        }
    }
}

/// `perspective`: a length, or `none`.
impl FromSv for Option<f32> {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<Option<f32>> {
        match sv {
            Sv::Len(l) => Some(Some(l.to_lp(ctx).px)),
            Sv::Kw(_) => Some(None),
            _ => None,
        }
    }
}

impl FromSv for [f32; 2] {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<[f32; 2]> {
        match sv {
            Sv::Pair(a, b) => Some([a.to_lp(ctx).px, b.to_lp(ctx).px]),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineHeight {
    Normal,
    /// A factor of the font size.
    Number(f32),
    Px(f32),
}

impl FromSv for LineHeight {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<LineHeight> {
        match sv {
            Sv::Kw(s) if s == "normal" => Some(LineHeight::Normal),
            Sv::Num(n) => Some(LineHeight::Number(*n)),
            Sv::Len(l) => Some(LineHeight::Px(l.to_px(ctx, ctx.em))),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum VerticalAlign {
    Baseline,
    Sub,
    Super,
    Top,
    TextTop,
    Middle,
    Bottom,
    TextBottom,
    /// A distance above the baseline. The percentage is a fraction of the line height.
    Length(LP),
}

impl FromSv for VerticalAlign {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<VerticalAlign> {
        match sv {
            Sv::Kw(s) => Some(match s.as_str() {
                "baseline" => VerticalAlign::Baseline,
                "sub" => VerticalAlign::Sub,
                "super" => VerticalAlign::Super,
                "top" => VerticalAlign::Top,
                "text-top" => VerticalAlign::TextTop,
                "middle" | "-webkit-baseline-middle" => VerticalAlign::Middle,
                "bottom" => VerticalAlign::Bottom,
                "text-bottom" => VerticalAlign::TextBottom,
                _ => return None,
            }),
            Sv::Len(l) => Some(VerticalAlign::Length(l.to_lp(ctx))),
            _ => None,
        }
    }
}

/// A gradient as the style sheet gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    pub kind: GradientKind,
    pub stops: Vec<GradientStop>,
    pub repeating: bool,
    /// The interpolation that the gradient names. Without one it is sRGB, or Oklab if a color has not an old form.
    pub method: Option<crate::css::color::Interpolation>,
    /// The old syntax: `-webkit-linear-gradient()` and `-webkit-radial-gradient()`.
    pub webkit: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum GradientKind {
    Linear(GradientAngle),
    /// `at` is the position of the center.
    Radial { ellipse: bool, size: RadialSize, at: [Len; 2] },
    /// `from` is the angle of position 0 in degrees; 0 is up and 90 is right.
    Conic { from: f32, at: [Len; 2] },
    /// `-webkit-gradient()`: the line between two points, or the two circles around them with these radii. In the stops,
    /// `from()` has no position, `to()` has the position `Len::Px(1.0)`, and `color-stop()` has a percentage.
    Points { from: [Len; 2], to: [Len; 2], radii: Option<[f32; 2]> },
}

/// The size of the shape of a radial gradient.
#[derive(Clone, Debug, PartialEq)]
pub enum RadialSize {
    ClosestSide,
    FarthestSide,
    ClosestCorner,
    FarthestCorner,
    /// The radius of a circle.
    Circle(Len),
    /// The two radii of an ellipse. A percentage is a part of the width and of the height of the image.
    Ellipse(Len, Len),
}

/// One item of the list of stops of a gradient.
#[derive(Clone, Debug, PartialEq)]
pub enum GradientStop {
    /// A color and its position. A stop without a position gets one at paint time. For a conic gradient the
    /// position is a percentage: a part of one turn.
    Color(CssColor, Option<Len>),
    /// A color hint: the position between two stops where the color is the middle of their colors.
    Hint(Len),
}

/// The direction of a linear gradient.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradientAngle {
    /// Degrees; 0 is up and 90 is right.
    Degrees(f32),
    /// `to right top` and the other corners: the two numbers are -1, 0, or 1 for x and y.
    Corner(f32, f32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum BgImage {
    None,
    Url(String),
    Gradient(Rc<Gradient>),
    Set(Rc<ImageSet>),
}

/// `image-set()`. `BgImage` has only a pointer to it: each style has a `BgImage`.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageSet {
    pub options: Vec<SetOption>,
    /// The index of the option that the device uses.
    pub used: usize,
}

/// One option of `image-set()`.
#[derive(Clone, Debug, PartialEq)]
pub struct SetOption {
    /// An image that is not a set and not `none`.
    pub image: BgImage,
    /// The pixels of the image for each CSS pixel.
    pub density: f32,
    /// The MIME type of `type()`.
    pub kind: Option<String>,
}

impl BgImage {
    /// The image that the device shows, and its pixel density.
    pub fn used(&self) -> (&BgImage, f32) {
        match self {
            BgImage::Set(set) => set.options.get(set.used).filter(|o| o.density > 0.0).map_or((&BgImage::None, 1.0), |o| (&o.image, o.density)),
            image => (image, 1.0),
        }
    }

    /// True if the image is a gradient with a color that depends on the color scheme.
    fn has_scheme(&self) -> bool {
        matches!(self, BgImage::Gradient(g) if g.stops.iter().any(|s| matches!(s, GradientStop::Color(c, _) if c.has_scheme())))
    }

    /// The image with the colors of a color scheme (`CssColor::in_scheme`).
    fn in_scheme(&self, dark: bool) -> BgImage {
        let BgImage::Gradient(g) = self else { return self.clone() };
        if !self.has_scheme() {
            return self.clone();
        }
        let mut g = (**g).clone();
        for stop in &mut g.stops {
            if let GradientStop::Color(c, _) = stop {
                *c = c.in_scheme(dark);
            }
        }
        BgImage::Gradient(Rc::new(g))
    }

    /// The URL of the image that the device shows, if it is an image of a URL. A URL that is only a fragment names
    /// an element of the document, not an image.
    pub fn url(&self) -> Option<&str> {
        match self.used().0 {
            BgImage::Url(u) if !u.starts_with('#') => Some(u),
            _ => None,
        }
    }
}

/// The index of the option of `image-set()` for a device (CSS Images 4, section 2.5): the option with the smallest
/// density that is not less than the density of the device, or the option with the largest density. An option with a
/// type that the engine does not decode does not count. An index after the end: there is no option.
fn select_option(options: &[SetOption], dppx: f32) -> usize {
    let known = |o: &SetOption| {
        o.kind.as_deref().is_none_or(|k| matches!(k.to_ascii_lowercase().as_str(), "image/png" | "image/apng" | "image/jpeg" | "image/gif" | "image/bmp" | "image/webp" | "image/svg+xml"))
    };
    let mut best: Option<(usize, f32)> = None;
    for (i, o) in options.iter().enumerate().filter(|(_, o)| known(o)) {
        let better = best.is_none_or(|(_, d)| if d < dppx { o.density > d } else { o.density < d && o.density >= dppx });
        if better {
            best = Some((i, o.density));
        }
    }
    best.map_or(options.len(), |(i, _)| i)
}

impl FromSv for BgImage {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<BgImage> {
        match sv {
            Sv::Image(BgImage::Set(set)) => {
                let mut set = ImageSet { used: select_option(&set.options, ctx.dppx), ..(**set).clone() };
                set.options.iter_mut().for_each(|o| o.image = o.image.in_scheme(ctx.dark));
                Some(BgImage::Set(Rc::new(set)))
            }
            Sv::Image(i) => Some(i.in_scheme(ctx.dark)),
            _ => None,
        }
    }
}

/// A value of `border-image-slice`, `border-image-width`, or `border-image-outset` for one side.
#[derive(Clone, Debug, PartialEq)]
pub enum BorderImageEdge {
    Auto,
    /// Pixels of the image for a slice, and a multiple of the width of the border for the others.
    Number(f32),
    Lp(LP),
}

/// The values for the top, right, bottom, and left side.
impl FromSv for [BorderImageEdge; 4] {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<[BorderImageEdge; 4]> {
        let Sv::List(list) = sv else { return None };
        let mut out = [const { BorderImageEdge::Auto }; 4];
        for (edge, v) in out.iter_mut().zip(list) {
            *edge = match v {
                Sv::Num(n) => BorderImageEdge::Number(*n),
                Sv::Len(l) => BorderImageEdge::Lp(l.to_lp(ctx)),
                _ => BorderImageEdge::Auto,
            };
        }
        Some(out)
    }
}

/// `border-image-slice`.
#[derive(Clone, Debug, PartialEq)]
pub struct BorderSlice {
    pub edges: [BorderImageEdge; 4],
    pub fill: bool,
}

impl FromSv for BorderSlice {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<BorderSlice> {
        let fill = matches!(sv, Sv::List(list) if list.len() > 4);
        Some(BorderSlice { edges: FromSv::from_sv(sv, ctx)?, fill })
    }
}

/// The modes of the horizontal sides and of the vertical sides.
impl FromSv for (BorderRepeat, BorderRepeat) {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<(BorderRepeat, BorderRepeat)> {
        match sv {
            Sv::List(list) => Some((BorderRepeat::from_sv(list.first()?, ctx)?, BorderRepeat::from_sv(list.get(1)?, ctx)?)),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum BgSize {
    Cover,
    Contain,
    Explicit(Size, Size),
}

impl FromSv for BgSize {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<BgSize> {
        match sv {
            Sv::Kw(s) if s == "cover" => Some(BgSize::Cover),
            Sv::Kw(s) if s == "contain" => Some(BgSize::Contain),
            Sv::SizePair(a, b) => Some(BgSize::Explicit(
                Size::from_sv(a, ctx)?,
                Size::from_sv(b, ctx)?,
            )),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: CssColor,
    pub inset: bool,
}

/// A shadow in a style sheet: the lengths are not resolved.
#[derive(Clone, Debug, PartialEq)]
pub struct ShadowSv {
    pub x: Len,
    pub y: Len,
    pub blur: Len,
    pub spread: Len,
    pub color: CssColor,
    pub inset: bool,
}

impl FromSv for Rc<[Shadow]> {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<Rc<[Shadow]>> {
        match sv {
            Sv::Shadows(list) => Some(
                list.iter()
                    .map(|s| Shadow {
                        x: s.x.to_lp(ctx).px,
                        y: s.y.to_lp(ctx).px,
                        blur: s.blur.to_lp(ctx).px.max(0.0),
                        spread: s.spread.to_lp(ctx).px,
                        color: s.color.in_scheme(ctx.dark),
                        inset: s.inset,
                    })
                    .collect(),
            ),
            _ => None,
        }
    }
}

/// The value of `clip`: `None` is `auto`. The offsets of the top, right, bottom, and left edges of the clip are from
/// the top left corner of the border box, and an offset without a value is the edge of the border box.
pub type ClipRect = Option<[Option<f32>; 4]>;

impl FromSv for ClipRect {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<ClipRect> {
        let Sv::ClipRect(rect) = sv else { return None };
        Some(rect.as_ref().map(|edges| edges.each_ref().map(|e| e.as_ref().map(|l| l.to_lp(ctx).px))))
    }
}

/// One function of a `transform` list.
#[derive(Clone, Debug, PartialEq)]
pub enum TransformOp<L> {
    Translate(L, L),
    Scale(f32, f32),
    /// Degrees.
    Rotate(f32),
    /// Degrees.
    Skew(f32, f32),
    Matrix([f32; 6]),
    /// The functions of three dimensions. A computed value has one of them only if the function does not stay in
    /// the plane of the page (`TransformOp::simple`).
    Translate3(L, L, L),
    Scale3([f32; 3]),
    /// The axis, and degrees.
    Rotate3([f32; 3], f32),
    /// The order of `matrix3d()`.
    Matrix3(Box<[f32; 16]>),
    /// The distance. `None` is `none`.
    Perspective(Option<L>),
}

impl TransformOp<LP> {
    /// The function of two dimensions with the same matrix, if there is one.
    pub(crate) fn simple(self) -> TransformOp<LP> {
        use TransformOp as T;
        match self {
            T::Translate3(x, y, z) if z == LP::ZERO => T::Translate(x, y),
            T::Scale3([x, y, 1.0]) => T::Scale(x, y),
            T::Rotate3([x, y, z], a) if x == 0.0 && y == 0.0 && z != 0.0 => T::Rotate(if z < 0.0 { -a } else { a }),
            T::Matrix3(m) => {
                let flat = [2, 3, 6, 7, 8, 9, 11, 14].iter().all(|k| m[*k] == 0.0) && m[10] == 1.0 && m[15] == 1.0;
                if flat { T::Matrix([m[0], m[1], m[4], m[5], m[12], m[13]]) } else { T::Matrix3(m) }
            }
            other => other,
        }
    }

    /// True for a function that does not stay in the plane of the page.
    pub(crate) fn is_3d(&self) -> bool {
        use TransformOp as T;
        matches!(self, T::Translate3(..) | T::Scale3(_) | T::Rotate3(..) | T::Matrix3(_) | T::Perspective(_))
    }
}

fn transform_bytes(list: &Rc<[TransformOp<LP>]>) -> usize {
    let matrices = list.iter().filter(|op| matches!(op, TransformOp::Matrix3(_))).count() * std::mem::size_of::<[f32; 16]>();
    part(list, std::mem::size_of_val(&**list) + matrices)
}

impl FromSv for Rc<[TransformOp<LP>]> {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<Rc<[TransformOp<LP>]>> {
        match sv {
            Sv::Transform(list) => Some(
                list.iter()
                    .map(|op| match op {
                        TransformOp::Translate(x, y) => {
                            TransformOp::Translate(x.to_lp(ctx), y.to_lp(ctx))
                        }
                        TransformOp::Scale(x, y) => TransformOp::Scale(*x, *y),
                        TransformOp::Rotate(a) => TransformOp::Rotate(*a),
                        TransformOp::Skew(x, y) => TransformOp::Skew(*x, *y),
                        TransformOp::Matrix(m) => TransformOp::Matrix(*m),
                        TransformOp::Translate3(x, y, z) => TransformOp::Translate3(x.to_lp(ctx), y.to_lp(ctx), z.to_lp(ctx)).simple(),
                        TransformOp::Scale3(s) => TransformOp::Scale3(*s).simple(),
                        TransformOp::Rotate3(axis, a) => TransformOp::Rotate3(*axis, *a).simple(),
                        TransformOp::Matrix3(m) => TransformOp::Matrix3(m.clone()).simple(),
                        TransformOp::Perspective(d) => TransformOp::Perspective(d.as_ref().map(|d| d.to_lp(ctx))),
                    })
                    .collect(),
            ),
            _ => None,
        }
    }
}

/// One function of a `filter` or `backdrop-filter` list (Filter Effects 1, section 5). `L` is the type of a
/// length. The amounts of the computed value are numbers (50% is 0.5); `grayscale`, `invert`, `opacity`, and
/// `sepia` are clamped to 1.
#[derive(Clone, Debug, PartialEq)]
pub enum FilterFn<L> {
    Blur(L),
    Brightness(f32),
    Contrast(f32),
    Grayscale(f32),
    /// Degrees.
    HueRotate(f32),
    Invert(f32),
    Opacity(f32),
    Saturate(f32),
    Sepia(f32),
    /// The offsets, the blur, and the color (`currentColor` if the value has no color).
    DropShadow(L, L, L, CssColor),
    /// A reference to an SVG `filter` element.
    Url(Rc<str>),
}

impl FromSv for Rc<[FilterFn<f32>]> {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<Rc<[FilterFn<f32>]>> {
        let Sv::Filters(list) = sv else { return None };
        let px = |l: &Len| l.to_lp(ctx).px;
        Some(
            list.iter()
                .map(|f| match f {
                    FilterFn::Blur(l) => FilterFn::Blur(px(l).max(0.0)),
                    FilterFn::Brightness(a) => FilterFn::Brightness(*a),
                    FilterFn::Contrast(a) => FilterFn::Contrast(*a),
                    FilterFn::Grayscale(a) => FilterFn::Grayscale(a.min(1.0)),
                    FilterFn::HueRotate(a) => FilterFn::HueRotate(*a),
                    FilterFn::Invert(a) => FilterFn::Invert(a.min(1.0)),
                    FilterFn::Opacity(a) => FilterFn::Opacity(a.min(1.0)),
                    FilterFn::Saturate(a) => FilterFn::Saturate(*a),
                    FilterFn::Sepia(a) => FilterFn::Sepia(a.min(1.0)),
                    FilterFn::DropShadow(x, y, b, c) => FilterFn::DropShadow(px(x), px(y), px(b).max(0.0), c.in_scheme(ctx.dark)),
                    FilterFn::Url(u) => FilterFn::Url(u.clone()),
                })
                .collect(),
        )
    }
}

/// The filter functions of a computed list for the display list, with the colors resolved. `svg` gives the filter of
/// a `url()`. `None` if it gives `None`: the box shows without the filter. The list has at most
/// `filter::MAX_FILTERS` functions.
pub fn paint_filters(list: &[FilterFn<f32>], current: Color, svg: &mut dyn FnMut(&str) -> Option<crate::paint::Filter>) -> Option<Vec<crate::paint::Filter>> {
    use crate::paint::Filter;
    list.iter()
        .take(crate::filter::MAX_FILTERS)
        .map(|f| {
            Some(match f {
                // The value of `blur()` is the standard deviation. The blur of `drop-shadow()` is two times it
                // (Filter Effects 1, section 13).
                FilterFn::Blur(s) => Filter::Blur(*s),
                FilterFn::Brightness(a) => Filter::Brightness(*a),
                FilterFn::Contrast(a) => Filter::Contrast(*a),
                FilterFn::Grayscale(a) => Filter::Grayscale(*a),
                FilterFn::HueRotate(a) => Filter::HueRotate(*a),
                FilterFn::Invert(a) => Filter::Invert(*a),
                FilterFn::Opacity(a) => Filter::Opacity(*a),
                FilterFn::Saturate(a) => Filter::Saturate(*a),
                FilterFn::Sepia(a) => Filter::Sepia(*a),
                FilterFn::DropShadow(x, y, b, c) => {
                    Filter::DropShadow { offset: crate::geom::Point::new(*x, *y), std_dev: b / 2.0, color: c.resolve(current) }
                }
                FilterFn::Url(url) => return svg(url),
            })
        })
        .collect()
}

/// What the layout of a document in quirks mode reads of a style (`crate::layout::quirks`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QuirkBits(u8);

impl QuirkBits {
    /// The element is the body of the document.
    const BODY: u8 = 1 << 4;
    /// The element is a cell with the attribute `nowrap`.
    const NOWRAP: u8 = 1 << 5;

    /// The bit of a margin: the top, the right, the bottom, and the left margin have the numbers 0 to 3.
    fn margin_bit(p: Prop) -> Option<u8> {
        match p {
            Prop::MarginTop => Some(1),
            Prop::MarginRight => Some(1 << 1),
            Prop::MarginBottom => Some(1 << 2),
            Prop::MarginLeft => Some(1 << 3),
            _ => None,
        }
    }

    /// A declaration gives the property `p` a value. `quirk`: the value is a margin of the engine sheet with the unit `__qem`.
    pub(crate) fn declare(&mut self, p: Prop, quirk: bool) {
        if let Some(bit) = Self::margin_bit(p) {
            self.0 = if quirk { self.0 | bit } else { self.0 & !bit };
        }
    }

    /// True if the margin `p` is a margin of the engine sheet that can go away.
    pub(crate) fn has(self, p: Prop) -> bool {
        Self::margin_bit(p).is_some_and(|bit| self.0 & bit != 0)
    }

    pub(crate) fn set_body(&mut self) {
        self.0 |= Self::BODY;
    }

    pub(crate) fn is_body(self) -> bool {
        self.0 & Self::BODY != 0
    }

    pub(crate) fn set_nowrap(&mut self) {
        self.0 |= Self::NOWRAP;
    }

    pub(crate) fn has_nowrap(self) -> bool {
        self.0 & Self::NOWRAP != 0
    }

    /// The bits with the margins of the logical sides of `mode` (`crate::writing::logical_style`).
    pub(crate) fn logical(self, mode: crate::writing::Mode) -> QuirkBits {
        let sides = mode.sides_in([0, 1, 2, 3].map(|i| self.0 >> i & 1));
        QuirkBits(sides.iter().enumerate().fold(self.0 & (Self::BODY | Self::NOWRAP), |bits, (i, bit)| bits | bit << i))
    }
}

keywords!(Isolation { Auto = "auto", Isolate = "isolate" });
keywords!(TransformStyle { Flat = "flat", Preserve3d = "preserve-3d" });
/// `contain`: the kinds of containment (CSS Containment 2, section 2; CSS Conditional 5 for `inline-size`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contain(pub u8);

impl Contain {
    pub const SIZE: u8 = 1;
    pub const INLINE_SIZE: u8 = 2;
    pub const LAYOUT: u8 = 4;
    pub const STYLE: u8 = 8;
    pub const PAINT: u8 = 16;
    const CONTENT: u8 = Contain::LAYOUT | Contain::STYLE | Contain::PAINT;
    const STRICT: u8 = Contain::CONTENT | Contain::SIZE;

    /// The words in the order of the serialization.
    const WORDS: [(&'static str, u8); 5] =
        [("size", Contain::SIZE), ("inline-size", Contain::INLINE_SIZE), ("layout", Contain::LAYOUT), ("style", Contain::STYLE), ("paint", Contain::PAINT)];

    pub(crate) fn bit(word: &str) -> Option<u8> {
        Contain::WORDS.iter().find(|(w, _)| *w == word).map(|(_, b)| *b)
    }

    /// True if one of the kinds is there.
    pub fn has(self, bits: u8) -> bool {
        self.0 & bits != 0
    }

    /// The kinds as words.
    pub(crate) fn words(self) -> String {
        Contain::WORDS.iter().filter(|(_, b)| self.has(*b)).map(|(w, _)| *w).collect::<Vec<_>>().join(" ")
    }

    /// The computed value as text.
    pub fn text(self) -> String {
        match self.0 {
            0 => "none".to_string(),
            Contain::STRICT => "strict".to_string(),
            Contain::CONTENT => "content".to_string(),
            _ => self.words(),
        }
    }
}

impl FromSv for Contain {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<Contain> {
        let Sv::Kw(s) = sv else { return None };
        Some(Contain(match s.as_str() {
            "none" => 0,
            "strict" => Contain::STRICT,
            "content" => Contain::CONTENT,
            words => words.split(' ').filter_map(Contain::bit).sum(),
        }))
    }
}

keywords!(ContentVisibility { Visible = "visible", Auto = "auto", Hidden = "hidden" });

/// `contain-intrinsic-width` and `contain-intrinsic-height`. The engine does not keep the last size of an element,
/// so `auto` has no effect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IntrinsicSize {
    pub auto: bool,
    pub length: Option<f32>,
}

impl FromSv for IntrinsicSize {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<IntrinsicSize> {
        let Sv::IntrinsicSize(auto, length) = sv else { return None };
        Some(IntrinsicSize { auto: *auto, length: length.as_ref().map(|l| l.to_lp(ctx).px.max(0.0)) })
    }
}

/// `overflow-clip-margin`: the box that the clip starts at, and the distance from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipMargin {
    pub edge: BgBox,
    pub distance: f32,
}

impl FromSv for ClipMargin {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<ClipMargin> {
        let Sv::ClipMargin(edge, distance) = sv else { return None };
        Some(ClipMargin { edge: *edge, distance: distance.to_lp(ctx).px })
    }
}

/// `will-change`: the names, and what they do to the box (CSS Will Change 1, section 3). The list is empty for
/// `auto`.
#[derive(Clone, Debug, PartialEq)]
pub struct WillChange {
    pub names: Rc<[Rc<str>]>,
    effects: u8,
}

impl WillChange {
    /// The box is a stacking context.
    const STACKS: u8 = 1;
    /// The box contains its descendants with `position: absolute`.
    const ABSOLUTE: u8 = 2;
    /// The same, and also the ones with `position: fixed`. The box is a stacking context, but an inline box not.
    const FIXED: u8 = 4;
    /// The box draws its descendants as one picture: it has no 3D space.
    const FLAT: u8 = 8;

    fn new(names: Rc<[Rc<str>]>) -> WillChange {
        let effect = |name: &str| {
            let name = name.to_ascii_lowercase();
            match name.strip_prefix("-webkit-").unwrap_or(&name) {
                "transform" | "translate" | "rotate" | "scale" | "perspective" | "transform-style" | "offset-path" | "contain" => WillChange::FIXED,
                "filter" | "backdrop-filter" => WillChange::FIXED | WillChange::FLAT,
                "opacity" | "mix-blend-mode" | "clip-path" | "mask" | "mask-image" | "isolation" | "view-transition-name" => WillChange::STACKS | WillChange::FLAT,
                "position" => WillChange::STACKS | WillChange::ABSOLUTE,
                _ => 0,
            }
        };
        let effects = names.iter().fold(0, |all, n| all | effect(n));
        WillChange { names, effects }
    }

    fn has(&self, effect: u8) -> bool {
        self.effects & effect != 0
    }
}

impl FromSv for WillChange {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<WillChange> {
        let Sv::WillChange(names) = sv else { return None };
        Some(WillChange::new(names.clone()))
    }
}

keywords!(ScrollBehavior { Auto = "auto", Smooth = "smooth" });
keywords!(OverscrollBehavior { Auto = "auto", Contain = "contain", None = "none" });
keywords!(ScrollSnapStop { Normal = "normal", Always = "always" });
keywords!(SnapAlign { None = "none", Start = "start", End = "end", Center = "center" });
keywords!(SnapAxis { None = "none", X = "x", Y = "y", Block = "block", Inline = "inline", Both = "both" });

/// `scroll-snap-type`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnapType {
    pub axis: SnapAxis,
    pub mandatory: bool,
}

impl FromSv for SnapType {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<SnapType> {
        let Sv::Kw(s) = sv else { return None };
        let axis = s.strip_suffix(" mandatory");
        Some(SnapType { axis: SnapAxis::from_kw(axis.unwrap_or(s))?, mandatory: axis.is_some() })
    }
}

/// `scroll-snap-align`: the block axis and the inline axis.
impl FromSv for [SnapAlign; 2] {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<[SnapAlign; 2]> {
        let Sv::Kw(s) = sv else { return None };
        let (block, inline) = s.split_once(' ').unwrap_or((s, s));
        Some([SnapAlign::from_kw(block)?, SnapAlign::from_kw(inline)?])
    }
}

keywords!(BackfaceVisibility { Visible = "visible", Hidden = "hidden" });
// `allow-keywords`: `auto` and a content keyword of `width` or `height` interpolate with a length (`crate::animate`).
keywords!(InterpolateSize { NumericOnly = "numeric-only", AllowKeywords = "allow-keywords" });

impl FromSv for crate::paint::BlendMode {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<crate::paint::BlendMode> {
        match sv {
            Sv::Kw(s) => crate::paint::BlendMode::from_kw(s),
            _ => None,
        }
    }
}

/// One part of the value of `content`.
#[derive(Clone, Debug, PartialEq)]
pub enum ContentItem {
    Text(String),
    /// `counter(name, style)`: the value of the innermost counter with the name.
    Counter(String, CounterStyle),
    /// `counters(name, separator, style)`: the values of all counters with the name, from the outermost one.
    Counters(String, String, CounterStyle),
    OpenQuote,
    CloseQuote,
    NoOpenQuote,
    NoCloseQuote,
    /// `url()`: an image.
    Image(String),
    /// A text for speech, after the `/`. The page does not show it.
    Alt(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Normal,
    None,
    Items(Rc<[ContentItem]>),
}

impl Content {
    /// The value for one string.
    pub fn text(s: &str) -> Content {
        Content::Items(Rc::from(vec![ContentItem::Text(s.to_string())]))
    }
}

impl FromSv for Content {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<Content> {
        match sv {
            Sv::Kw(s) if s == "normal" => Some(Content::Normal),
            Sv::Kw(s) if s == "none" => Some(Content::None),
            Sv::Content(items) => Some(Content::Items(items.clone().into())),
            _ => None,
        }
    }
}

/// The value of `counter-reset`, `counter-increment`, or `counter-set`: the names and the numbers.
pub type CounterList = Rc<[(String, i32)]>;

impl FromSv for CounterList {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<CounterList> {
        match sv {
            Sv::Counters(list) => Some(list.clone().into()),
            _ => None,
        }
    }
}

impl FromSv for Rc<[Rc<str>]> {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<Rc<[Rc<str>]>> {
        match sv {
            Sv::Names(list) => Some(list.clone().into()),
            _ => None,
        }
    }
}

/// The value of `quotes`.
#[derive(Clone, Debug, PartialEq)]
pub enum Quotes {
    Auto,
    None,
    /// The opening and the closing quotation mark of each level.
    Pairs(Rc<[(String, String)]>),
}

impl Quotes {
    /// The quotation mark for a level of nesting. Level 0 is the outermost quotation.
    pub fn mark(&self, level: usize, open: bool) -> &str {
        const AUTO: [(&str, &str); 2] = [("\u{201C}", "\u{201D}"), ("\u{2018}", "\u{2019}")];
        match self {
            Quotes::None => "",
            Quotes::Auto => {
                let p = AUTO[level.min(1)];
                if open { p.0 } else { p.1 }
            }
            Quotes::Pairs(pairs) => match pairs.get(level.min(pairs.len().saturating_sub(1))) {
                Some(p) if open => &p.0,
                Some(p) => &p.1,
                None => "",
            },
        }
    }
}

impl FromSv for Quotes {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<Quotes> {
        match sv {
            Sv::Kw(s) if s == "auto" => Some(Quotes::Auto),
            Sv::Kw(s) if s == "none" => Some(Quotes::None),
            Sv::Quotes(pairs) => Some(Quotes::Pairs(pairs.clone().into())),
            _ => None,
        }
    }
}

/// The value of `aspect-ratio`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AspectRatio {
    /// True for `auto`: a replaced element with a natural ratio uses that ratio.
    pub auto: bool,
    /// The width and the height of the ratio.
    pub sides: Option<[f32; 2]>,
}

impl AspectRatio {
    /// The width divided by the height. A ratio with a zero or with an infinite value behaves as `auto`.
    pub fn ratio(&self) -> Option<f32> {
        self.sides.map(|[w, h]| w / h).filter(|v| v.is_finite() && *v > 0.0)
    }
}

impl FromSv for AspectRatio {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<AspectRatio> {
        match sv {
            Sv::Ratio(auto, ratio) => Some(AspectRatio { auto: *auto, sides: *ratio }),
            _ => None,
        }
    }
}

impl FromSv for Rc<TrackList<LP>> {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<Rc<TrackList<LP>>> {
        match sv {
            Sv::Tracks(list) => Some(Rc::new(crate::css::grid::compute_list(list, ctx))),
            _ => None,
        }
    }
}

impl FromSv for Rc<[TrackSize<LP>]> {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<Rc<[TrackSize<LP>]>> {
        match sv {
            Sv::AutoTracks(list) => Some(list.iter().map(|t| crate::css::grid::compute_track(t, ctx)).collect()),
            _ => None,
        }
    }
}

impl FromSv for Rc<GridAreas> {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<Rc<GridAreas>> {
        match sv {
            Sv::Areas(a) => Some(a.clone()),
            _ => None,
        }
    }
}

impl FromSv for GridLine {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<GridLine> {
        match sv {
            Sv::GridLine(l) => Some(l.clone()),
            _ => None,
        }
    }
}

impl FromSv for GridAutoFlow {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<GridAutoFlow> {
        match sv {
            Sv::AutoFlow(f) => Some(*f),
            _ => None,
        }
    }
}

/// The lines of `text-decoration-line`, as bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct DecorLines(pub u8);

impl DecorLines {
    pub const UNDERLINE: u8 = 1;
    pub const OVERLINE: u8 = 2;
    pub const LINE_THROUGH: u8 = 4;
    /// It has no effect, as in each browser.
    pub const BLINK: u8 = 8;
}

/// `touch-action`: the actions that the page can do for a finger on the element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TouchAction(pub u8);

impl TouchAction {
    /// The finger shows more of the content at the left, at the right, at the top, or at the bottom.
    pub const LEFT: u8 = 1;
    pub const RIGHT: u8 = 2;
    pub const UP: u8 = 4;
    pub const DOWN: u8 = 8;
    pub const PINCH: u8 = 16;
    /// The zoom of a double tap.
    pub const DOUBLE_TAP: u8 = 32;
    pub const X: u8 = Self::LEFT | Self::RIGHT;
    pub const Y: u8 = Self::UP | Self::DOWN;
    pub const AUTO: TouchAction = TouchAction(Self::X | Self::Y | Self::PINCH | Self::DOUBLE_TAP);

    /// The actions of one keyword.
    pub fn bits(keyword: &str) -> Option<u8> {
        Some(match keyword {
            "auto" => Self::AUTO.0,
            "manipulation" => Self::X | Self::Y | Self::PINCH,
            "none" => 0,
            "pan-x" => Self::X,
            "pan-y" => Self::Y,
            "pan-left" => Self::LEFT,
            "pan-right" => Self::RIGHT,
            "pan-up" => Self::UP,
            "pan-down" => Self::DOWN,
            "pinch-zoom" => Self::PINCH,
            _ => return None,
        })
    }

    /// The computed value as text.
    pub fn text(self) -> String {
        for word in ["auto", "manipulation", "none"] {
            if Self::bits(word) == Some(self.0) {
                return word.to_string();
            }
        }
        self.words()
    }

    /// The text of a value that has no keyword for all its actions.
    pub(crate) fn words(self) -> String {
        if self.0 == 0 || self == Self::AUTO {
            return self.text();
        }
        let axis = |all: u8, words: [&'static str; 3]| words.into_iter().find(|w| Self::bits(w) == Some(self.0 & all));
        let words = [axis(Self::X, ["pan-x", "pan-left", "pan-right"]), axis(Self::Y, ["pan-y", "pan-up", "pan-down"]), axis(Self::PINCH, ["pinch-zoom"; 3])];
        words.into_iter().flatten().collect::<Vec<_>>().join(" ")
    }
}

impl FromSv for TouchAction {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<TouchAction> {
        match sv {
            Sv::TouchAction(bits) => Some(TouchAction(*bits)),
            _ => None,
        }
    }
}

impl FromSv for DecorLines {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<DecorLines> {
        match sv {
            Sv::DecorLines(bits) => Some(DecorLines(*bits)),
            _ => None,
        }
    }
}

/// A group of properties that more than one style can own. The styles share the group until one of them changes
/// a property of it: that style gets its own copy then. A read costs one step more than the read of a field.
///
/// An assignment makes the copy also if the new value is the old one. A place that can assign the same value for
/// many elements compares the two first (`Prop::apply`, `Prop::copy`).
#[derive(Debug)]
pub struct Shared<T>(Rc<T>);

impl<T> Shared<T> {
    fn new(value: T) -> Shared<T> {
        Shared(Rc::new(value))
    }

    /// The address of the group: a key for a table of one pass. Two styles with one address have the same values.
    pub(crate) fn address(&self) -> usize {
        Rc::as_ptr(&self.0) as *const u8 as usize
    }

    /// The part of the group that one owner counts (`ComputedStyle::list_bytes`). `lists` gives the bytes that
    /// the group owns outside of the structure.
    fn bytes(&self, initial: &Shared<T>, lists: impl FnOnce(&T) -> usize) -> usize {
        if Rc::ptr_eq(&self.0, &initial.0) {
            return 0;
        }
        part(&self.0, std::mem::size_of::<T>() + crate::layout::meter::BLOCK + lists(&self.0))
    }

    /// The same for a group in a group. A style with a copy of the outer group has this group from the first outer
    /// group: the group counts nothing if `other`, the style that the count compares with, has it too. A kept style
    /// (`ComputedStyle::kept_bytes`) counts the structure only while no other group has it; the lists count as in `part`.
    fn inner_bytes(&self, initial: &Shared<T>, other: Option<&Shared<T>>, lists: impl FnOnce(&T) -> usize) -> usize {
        if Rc::ptr_eq(&self.0, &initial.0) || other.is_some_and(|other| Rc::ptr_eq(&self.0, &other.0)) {
            return 0;
        }
        let structure = if KEPT.get() && Rc::strong_count(&self.0) > 1 { 0 } else { std::mem::size_of::<T>() + crate::layout::meter::BLOCK };
        structure + lists(&self.0)
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Shared<T> {
        Shared(self.0.clone())
    }
}

impl<T: PartialEq> PartialEq for Shared<T> {
    fn eq(&self, other: &Shared<T>) -> bool {
        Rc::ptr_eq(&self.0, &other.0) || *self.0 == *other.0
    }
}

impl<T> std::ops::Deref for Shared<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Clone> std::ops::DerefMut for Shared<T> {
    fn deref_mut(&mut self) -> &mut T {
        Rc::make_mut(&mut self.0)
    }
}

/// A bit of `ComputedStyle::authored`: the author declared a property of the background or of the border.
pub(crate) const AUTHORED_BOX: u8 = 1;
/// A bit of `ComputedStyle::authored`: the author declared `box-shadow`.
pub(crate) const AUTHORED_SHADOW: u8 = 2;

/// The computed values of all properties.
///
/// The cascade makes one style for each element, and the box tree makes more, so the fields of this structure are
/// the properties that most elements set or that the layout reads for each box. The other properties are in
/// groups that the styles share (`Shared`): a page has the copies of a group only for the elements that set a
/// property of the group. `style.name` reads and writes the properties of `RareStyle` and `RarerStyle` too
/// (`Deref`). A new property belongs in a group, unless it is a byte or most elements set it: the test
/// `a_style_is_small` has the limit.
#[derive(Clone, Debug, PartialEq)]
pub struct ComputedStyle {
    pub display: Display,
    /// True if `display` was inline-level before the box became a block (CSS 2.2 section 9.7).
    /// The static position of such a box is in the line.
    pub was_inline: bool,
    /// True if a declaration with `inherit` gave a property that is not inherited the value of the parent: the style can
    /// change with each property of the parent (`RuleSet::restyle`).
    pub reads_parent: bool,
    pub position: Position,
    pub float: Float,
    pub clear: Clear,
    pub box_sizing: BoxSizing,
    pub top: Size,
    pub right: Size,
    pub bottom: Size,
    pub left: Size,
    pub width: Size,
    pub height: Size,
    pub min_width: Size,
    pub min_height: Size,
    pub max_width: Size,
    pub max_height: Size,
    pub margin_top: Size,
    pub margin_right: Size,
    pub margin_bottom: Size,
    pub margin_left: Size,
    pub padding_top: LP,
    pub padding_right: LP,
    pub padding_bottom: LP,
    pub padding_left: LP,
    pub border_top_width: f32,
    pub border_right_width: f32,
    pub border_bottom_width: f32,
    pub border_left_width: f32,
    pub border_top_style: BorderStyle,
    pub border_right_style: BorderStyle,
    pub border_bottom_style: BorderStyle,
    pub border_left_style: BorderStyle,
    pub border_top_color: CssColor,
    pub border_right_color: CssColor,
    pub border_bottom_color: CssColor,
    pub border_left_color: CssColor,
    /// The computed values. The layout and the paint read `used_overflow`, `scrolls`, and `clips_overflow`.
    pub overflow_x: Overflow,
    pub overflow_y: Overflow,
    /// The viewport has the `overflow` of this element, the root element or the body (CSS Overflow 3, section 3.3). The box
    /// of the element has `visible`.
    pub(crate) overflow_of_viewport: bool,
    /// The style of the root element.
    pub(crate) is_root: bool,
    /// The bytes that the page counted for this style (`ComputedStyle::count_in`).
    pub(crate) counted: Counted,
    pub(crate) quirk: QuirkBits,
    pub z_index: Option<i32>,
    pub opacity: f32,
    pub background_color: CssColor,
    pub text_decoration_line: DecorLines,
    pub text_decoration_color: CssColor,
    pub vertical_align: VerticalAlign,
    pub scrollbar_width: ScrollbarWidth,
    pub column_span: ColumnSpan,
    pub break_before: BreakBetween,
    pub break_after: BreakBetween,
    pub break_inside: BreakInside,
    pub table_layout: TableLayout,
    /// The shadows of the text. The spread is 0 and `inset` is false.
    pub text_shadow: Rc<[Shadow]>,
    pub interpolate_size: InterpolateSize,
    pub image_rendering: ImageRendering,
    pub aspect_ratio: AspectRatio,
    pub unicode_bidi: UnicodeBidi,

    // Inherited properties.
    pub color: Color,
    pub font_family: Rc<[String]>,
    pub font_size: f32,
    pub font_weight: u16,
    pub font_style: FontStyle,
    pub line_height: LineHeight,
    pub text_align: TextAlign,
    /// The inline base direction (CSS Writing Modes 3, section 2.1).
    pub direction: Direction,
    pub writing_mode: WritingMode,
    pub text_orientation: TextOrientation,
    pub text_combine_upright: TextCombine,
    pub ruby_position: RubyPosition,
    pub ruby_align: RubyAlign,
    pub appearance: Appearance,
    /// For a box with an `appearance`: the parts of its look that the author declared (`AUTHORED_BOX`, `AUTHORED_SHADOW`).
    pub(crate) authored: u8,
    pub text_emphasis_position: TextEmphasisPosition,
    pub text_underline_position: TextUnderlinePosition,
    pub text_transform: TextTransform,
    pub white_space_collapse: WhiteSpaceCollapse,
    pub text_wrap_mode: TextWrapMode,
    pub text_wrap_style: TextWrapStyle,
    pub letter_spacing: f32,
    pub word_spacing: f32,
    pub list_style_type: ListStyleType,
    pub list_style_position: ListStylePosition,
    pub list_style_image: BgImage,
    pub quotes: Quotes,
    pub cursor: Cursor,
    pub visibility: Visibility,
    pub border_collapse: BorderCollapse,
    pub border_spacing: [f32; 2],
    pub caption_side: CaptionSide,
    pub word_break: WordBreak,
    pub overflow_wrap: OverflowWrap,
    pub line_break: LineBreak,
    pub hyphens: Hyphens,
    pub pointer_events: PointerEvents,
    /// `user-select`. The used value is `crate::editing::user_select`.
    pub user_select: UserSelect,
    pub touch_action: TouchAction,

    /// The custom properties (`--name`), inherited.
    pub custom: Rc<CustomMap>,
    /// The text decorations of the text of this box: the ones of its ancestors, then its own.
    pub decorations: Rc<[Decoration]>,
    /// The space of the physical properties of this style. A style of the cascade has `Htb`: its properties
    /// are physical. The layout of a vertical formatting context reads a copy of the style in which the
    /// physical properties have the values of the logical sides (`crate::writing::logical_style`).
    pub space: crate::writing::Mode,
    /// For a copy that `crate::writing::logical_style` made: the style of the cascade.
    pub physical: Option<Rc<ComputedStyle>>,
    /// The inherited properties that few pages set.
    pub inherited: Shared<InheritedStyle>,
    /// The properties that are not inherited and that few elements set.
    pub rare: Shared<RareStyle>,
}

impl std::ops::Deref for ComputedStyle {
    type Target = RareStyle;
    fn deref(&self) -> &RareStyle {
        &self.rare
    }
}

impl std::ops::DerefMut for ComputedStyle {
    fn deref_mut(&mut self) -> &mut RareStyle {
        &mut self.rare
    }
}

/// The inherited presentation properties of SVG that few drawings set. `InheritedStyle` shares the group.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SvgInherited {
    pub text_anchor: SvgValue,
    pub dominant_baseline: SvgValue,
    pub marker_start: SvgValue,
    pub marker_mid: SvgValue,
    pub marker_end: SvgValue,
    pub paint_order: SvgValue,
    pub color_interpolation_filters: SvgValue,
    pub color_interpolation: SvgValue,
    pub shape_rendering: SvgValue,
}

/// The presentation properties of SVG that few drawings set and that are not inherited. `RarerStyle` shares the group.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SvgRare {
    pub alignment_baseline: SvgValue,
    pub baseline_shift: SvgValue,
    pub vector_effect: SvgValue,
    pub mask_type: SvgValue,
    pub transform_box: SvgValue,
    pub flood_color: SvgValue,
    pub flood_opacity: SvgValue,
    pub lighting_color: SvgValue,
    /// The geometry properties. Without a declaration, the attribute of the element gives the value
    /// (`svg::inline::fill_geometry`).
    pub cx: SvgValue,
    pub cy: SvgValue,
    pub x: SvgValue,
    pub y: SvgValue,
    pub r: SvgValue,
    pub rx: SvgValue,
    pub ry: SvgValue,
    /// The text `path("...")` with absolute commands, or `none`.
    pub d: SvgValue,
}

impl SvgRare {
    /// True if a geometry property has a value.
    pub fn has_geometry(&self) -> bool {
        [&self.cx, &self.cy, &self.x, &self.y, &self.r, &self.rx, &self.ry, &self.d].iter().any(|v| v.0.is_some())
    }
}

/// The inherited properties of `ComputedStyle` that few pages set. Each property of this group is inherited: a
/// style shares the group of its parent.
#[derive(Clone, Debug, PartialEq)]
pub struct InheritedStyle {
    /// The value of `color` with its color space, if the value is not an sRGB color of the old forms
    /// (`color: oklch(...)`). `color` is this color in sRGB. Only the serialization reads this field.
    pub color_wide: Option<crate::css::color::AbsColor>,
    /// `-webkit-text-fill-color`: the color of the glyphs.
    pub text_fill_color: CssColor,
    /// `accent-color`. `auto` is `None`.
    pub accent_color: Option<CssColor>,
    pub color_scheme: ColorSchemes,
    /// True if the used color scheme of the element is dark. The cascade calculates it from `color_scheme`, from
    /// the color schemes of the document, and from the preference of the user (`ColorSchemes::is_dark`).
    pub dark: bool,
    /// The device pixels for each CSS pixel. The cascade gives it to the root element.
    pub pixels: f32,
    pub image_orientation: ImageOrientation,
    pub text: Shared<TextStyle>,
    pub font: Shared<FontProps>,
    // The presentation properties of SVG elements (`crate::svg::inline`).
    pub fill: SvgValue,
    pub stroke: SvgValue,
    pub fill_opacity: SvgValue,
    pub stroke_opacity: SvgValue,
    pub stroke_width: SvgValue,
    pub stroke_linecap: SvgValue,
    pub stroke_linejoin: SvgValue,
    pub stroke_miterlimit: SvgValue,
    pub stroke_dasharray: SvgValue,
    pub stroke_dashoffset: SvgValue,
    pub fill_rule: SvgValue,
    pub clip_rule: SvgValue,
    pub svg: Shared<SvgInherited>,
    /// Not a property: the product of the `zoom` of the element and of the elements around it. The lengths of the
    /// style have this factor (`crate::zoom`).
    pub used_zoom: f32,
    /// Not a property: the inherited properties of a drawing (`Prop::drawing_bit`) that the SVG element declares with the value
    /// that its parent has. The copy of the element in a `use` element does not inherit them. An SVG element sets this
    /// field; an element of HTML does not read it.
    pub declared: u32,
    /// Not a property: the elements with `anchor-scope`.
    pub anchor_scopes: Option<Rc<ScopeLink>>,
}

/// The properties of `ComputedStyle` that few elements set. No property of this group is inherited.
#[derive(Clone, Debug, PartialEq)]
pub struct RareStyle {
    pub border_top_left_radius: [LP; 2],
    pub border_top_right_radius: [LP; 2],
    pub border_bottom_right_radius: [LP; 2],
    pub border_bottom_left_radius: [LP; 2],
    /// The background layers. The first image is the top layer. The other lists repeat to the number of images.
    pub background_image: Layers<BgImage>,
    pub background_position_x: Layers<LP>,
    pub background_position_y: Layers<LP>,
    pub background_size: Layers<BgSize>,
    pub background_repeat: Layers<BgRepeat>,
    pub background_origin: Layers<BgBox>,
    pub background_clip: Layers<BgBox>,
    pub background_attachment: Layers<BgAttachment>,
    pub flex_direction: FlexDirection,
    pub flex_wrap: FlexWrap,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_basis: Size,
    pub justify_content: Alignment,
    pub align_items: Alignment,
    pub align_self: Alignment,
    pub row_gap: LP,
    pub column_gap: LP,
    pub order: i32,
    pub outline_width: f32,
    pub outline_style: OutlineStyle,
    pub outline_color: CssColor,
    pub outline_offset: f32,
    pub box_shadow: Rc<[Shadow]>,
    /// The lists of `filter` and `backdrop-filter`. An empty list is `none`.
    pub filter: Rc<[FilterFn<f32>]>,
    pub backdrop_filter: Rc<[FilterFn<f32>]>,
    pub mix_blend_mode: crate::paint::BlendMode,
    pub isolation: Isolation,
    pub transform: Rc<[TransformOp<LP>]>,
    pub transform_origin: [LP; 3],
    /// The properties `translate`, `rotate`, and `scale`: a list with one function, or an empty list for `none`.
    pub translate: Rc<[TransformOp<LP>]>,
    pub rotate: Rc<[TransformOp<LP>]>,
    pub scale: Rc<[TransformOp<LP>]>,
    pub content: Content,
    /// The properties that still fewer elements set.
    pub rarer: Shared<RarerStyle>,
}

impl std::ops::Deref for RareStyle {
    type Target = RarerStyle;
    fn deref(&self) -> &RarerStyle {
        &self.rarer
    }
}

impl std::ops::DerefMut for RareStyle {
    fn deref_mut(&mut self) -> &mut RarerStyle {
        &mut self.rarer
    }
}

/// The properties of `RareStyle` that fewer elements set. No property of this group is inherited.
#[derive(Clone, Debug, PartialEq)]
pub struct RarerStyle {
    /// The alignment properties that few containers have.
    pub align_content: Alignment,
    pub justify_items: Alignment,
    pub justify_self: Alignment,
    pub border_image_source: BgImage,
    pub border_image_slice: BorderSlice,
    pub border_image_width: [BorderImageEdge; 4],
    pub border_image_outset: [BorderImageEdge; 4],
    pub border_image_repeat: (BorderRepeat, BorderRepeat),
    /// The mask layers (`paint::build`, `Builder::group_mask`). The first layer is the top layer.
    pub mask_image: Layers<BgImage>,
    pub mask_position_x: Layers<LP>,
    pub mask_position_y: Layers<LP>,
    pub mask_size: Layers<BgSize>,
    pub mask_repeat: Layers<BgRepeat>,
    pub mask_origin: Layers<BgBox>,
    pub mask_clip: Layers<BgBox>,
    pub mask_composite: Layers<MaskComposite>,
    pub mask_mode: Layers<MaskMode>,
    pub background_blend_mode: Layers<crate::paint::BlendMode>,
    pub user_drag: UserDrag,
    pub text_overflow: TextOverflow,
    pub animation_composition: Layers<AnimationComposition>,
    /// `column-count`. `None` is `auto`.
    pub column_count: Option<i32>,
    /// `column-width`: `auto` or a length.
    pub column_width: Size,
    pub column_fill: ColumnFill,
    /// `column-height`: `auto` or a length.
    pub column_height: Size,
    pub column_wrap: ColumnWrap,
    pub rules: Shared<GapRules>,
    pub margin_trim: MarginTrim,
    /// `-webkit-mask-box-image`.
    pub mask_box: Shared<BoxImage>,
    pub box_reflect: Option<Rc<Reflect>>,
    pub grid_template_columns: Rc<TrackList<LP>>,
    pub grid_template_rows: Rc<TrackList<LP>>,
    pub grid_template_areas: Rc<GridAreas>,
    pub grid_auto_columns: Rc<[TrackSize<LP>]>,
    pub grid_auto_rows: Rc<[TrackSize<LP>]>,
    pub grid_auto_flow: GridAutoFlow,
    pub grid_row_start: GridLine,
    pub grid_row_end: GridLine,
    pub grid_column_start: GridLine,
    pub grid_column_end: GridLine,
    pub clip_path: ShapeValue<LP>,
    pub shape_outside: ShapeValue<LP>,
    pub shape_margin: LP,
    pub shape_image_threshold: f32,
    pub clip: ClipRect,
    pub counter_reset: CounterList,
    pub counter_increment: CounterList,
    pub counter_set: CounterList,
    pub container_type: ContainerType,
    /// `container-name`. An empty list is `none`.
    pub container_name: Rc<[Rc<str>]>,
    pub anchor: Shared<AnchorStyle>,
    /// The lists of the transition properties. A list that is shorter than `transition_property` repeats (`get`).
    /// The times are in milliseconds.
    pub transition_property: Layers<TransitionProperty>,
    pub transition_duration: Layers<f32>,
    pub transition_delay: Layers<f32>,
    pub transition_timing_function: Layers<Easing>,
    pub transition_behavior: Layers<TransitionBehavior>,
    /// The lists of the animation properties. A list that is shorter than `animation_name` repeats (`get`).
    pub animation_name: Layers<Option<Rc<str>>>,
    pub animation_duration: Layers<f32>,
    pub animation_delay: Layers<f32>,
    pub animation_timing_function: Layers<Easing>,
    /// The number of iterations. `infinite` is `f32::INFINITY`.
    pub animation_iteration_count: Layers<f32>,
    pub animation_direction: Layers<AnimationDirection>,
    pub animation_fill_mode: Layers<AnimationFillMode>,
    pub animation_play_state: Layers<AnimationPlayState>,
    pub stop_color: SvgValue,
    pub stop_opacity: SvgValue,
    pub svg: Shared<SvgRare>,
    pub motion: Shared<Motion>,
    pub edge: Shared<EdgeStyle>,
    /// `perspective` in pixels. `None` is `none`.
    pub perspective: Option<f32>,
    pub perspective_origin: [LP; 2],
    pub transform_style: TransformStyle,
    pub backface_visibility: BackfaceVisibility,
    /// Not a property: the box above this one in the flat tree has a `perspective`, or `transform-style:
    /// preserve-3d` (`ComputedStyle::note_parent`).
    pub in_space: bool,
    /// The parent of a box with a flow-relative `float` or `clear` is from right to left (`ComputedStyle::note_parent`).
    pub(crate) float_rtl: bool,
    pub scroll_behavior: ScrollBehavior,
    pub overscroll_behavior_x: OverscrollBehavior,
    pub overscroll_behavior_y: OverscrollBehavior,
    pub scroll_snap_type: SnapType,
    pub scroll_snap_align: [SnapAlign; 2],
    pub scroll_snap_stop: ScrollSnapStop,
    pub scroll_padding_top: Size,
    pub scroll_padding_right: Size,
    pub scroll_padding_bottom: Size,
    pub scroll_padding_left: Size,
    pub scroll_margin_top: f32,
    pub scroll_margin_right: f32,
    pub scroll_margin_bottom: f32,
    pub scroll_margin_left: f32,
    /// The value of the property. The layout and the paint read `ComputedStyle::containment`.
    pub contain: Contain,
    pub content_visibility: ContentVisibility,
    pub contain_intrinsic_width: IntrinsicSize,
    pub contain_intrinsic_height: IntrinsicSize,
    pub will_change: WillChange,
    pub overflow_clip_margin: ClipMargin,
    pub text_box_trim: TextBoxTrim,
    pub zoom: crate::zoom::Zoom,
    pub text_decoration_style: DecorStyle,
    pub text_decoration_thickness: DecorThickness,
    pub text_decoration_inset: DecorInset,
    pub baseline_source: BaselineSource,
    /// `auto` for an element of the top layer. The cascade sets it.
    pub overlay: Overlay,
    /// The order in which the Tab key visits the children (`input::focus`).
    pub reading_flow: ReadingFlow,
    pub reading_order: i32,
    pub initial_letter: InitialLetter,
    /// For a `::first-letter` with `initial-letter`: the sizes of its box.
    pub initial_box: Option<InitialBox>,
    pub line_clamp: LineClamp,
    pub webkit_line_clamp: LineClamp,
    pub webkit_box_orient: BoxOrient,
    /// The properties of the old flexible box. They have an effect only with `legacy_box`.
    pub webkit_box_align: BoxAlign,
    pub webkit_box_pack: BoxPack,
    pub webkit_box_flex: f32,
    pub webkit_box_ordinal_group: i32,
    pub box_decoration_break: BoxDecorationBreak,
    pub object_fit: ObjectFit,
    pub object_position: [LP; 2],
    /// `object-view-box`: the form is `Form::Inset`.
    pub object_view_box: ShapeValue<LP>,
    /// The specified `display` was `-webkit-box` or `-webkit-inline-box`, and `display` is `flex` or `inline-flex`.
    pub legacy_box: bool,
    /// The same, but `-webkit-line-clamp` made `display` `flow-root` or `inline-block`.
    pub legacy_clamp: bool,
    pub resize: Resize,
    pub scrollbar_gutter: ScrollbarGutter,
    pub field_sizing: FieldSizing,
    /// The space of the scroll bars that the page styles (`crate::bars`). It is not a property: only the style that the
    /// box tree makes for the box has it (`tree::DerivedPart::Bars`).
    pub bars: Edges,
}

thread_local! {
    /// True while `ComputedStyle::kept_bytes` counts a style.
    static KEPT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The bytes that the page counted for a style of a style slot, and true if a layout pass counted them
/// (`ComputedStyle::count_in`). The number is not a property: two styles with different numbers are equal, and a copy of
/// a style has no number.
#[derive(Debug, Default)]
pub(crate) struct Counted(std::cell::Cell<usize>);

impl Clone for Counted {
    fn clone(&self) -> Counted {
        Counted::default()
    }
}

impl PartialEq for Counted {
    fn eq(&self, _: &Counted) -> bool {
        true
    }
}

/// The bytes of a shared value that a style counts. A style counts a value in full: the count does not read the number of
/// the owners, which changes when a style that no pass counts comes or goes. A style of an element does not count the
/// values that it has from the style of its parent (`ComputedStyle::count_in`).
pub(crate) fn part<T: ?Sized>(owner: &Rc<T>, bytes: usize) -> usize {
    if KEPT.get() {
        // A style that the animator keeps is no owner of a value that it has a weak pointer to: it counts the value only
        // while no owner has it. A value in a group without such a pointer counts as one part for each owner: the kept
        // styles of an element have copies of a group with the same lists.
        return match Rc::weak_count(owner) {
            0 => bytes / Rc::strong_count(owner),
            weak if Rc::strong_count(owner) > weak => 0,
            _ => bytes,
        };
    }
    bytes
}

/// The part of `bytes` that one value of a transition counts for a list that it shares (`animate::Value`): one part
/// for each owner that is not a kept style.
pub(crate) fn shared_part<T: ?Sized>(owner: &Rc<T>, bytes: usize) -> usize {
    bytes / Rc::strong_count(owner).saturating_sub(Rc::weak_count(owner)).max(1)
}

/// The lists and the groups that a style of the tree builder has from the style that it is made from
/// (`ComputedStyle::borrowed`). The style of the element counts them. A style that the animator keeps has such a value
/// for all its lists and groups: it counts a list only while no style without such a value has the list
/// (`ComputedStyle::kept_bytes`).
///
/// A weak pointer is the mark: no other code makes a weak pointer to a list or to a group of a style. No code reads the
/// fields.
#[allow(dead_code)]
pub(crate) struct Borrowed {
    text_shadow: Option<Weak<[Shadow]>>,
    font_family: Option<Weak<[String]>>,
    decorations: Option<Weak<[Decoration]>>,
    custom: Option<Weak<CustomMap>>,
    quotes: Option<Weak<[(String, String)]>>,
    list_text: Option<Weak<str>>,
    list_image: Option<Weak<ImageSet>>,
    inherited: Option<Weak<InheritedStyle>>,
    rare: Option<Weak<RareStyle>>,
}

/// Most elements share the map of an ancestor, and each of them calls this function: it must not read the entries
/// (`CustomMap::bytes`).
fn custom_bytes(map: &Rc<CustomMap>) -> usize {
    part(map, map.bytes())
}

fn layers_bytes<T>(layers: &Layers<T>) -> usize {
    part(&layers.0, std::mem::size_of_val(&*layers.0))
}

fn images_bytes(layers: &Layers<BgImage>) -> usize {
    let urls: usize = layers.0.iter().map(image_bytes).sum();
    part(&layers.0, std::mem::size_of_val(&*layers.0) + urls)
}

pub(crate) fn image_bytes(image: &BgImage) -> usize {
    match image {
        BgImage::Url(url) => url.capacity(),
        BgImage::Set(set) => part(set, set.options.iter().map(|o| std::mem::size_of::<SetOption>() + image_bytes(&o.image) + o.kind.as_ref().map_or(0, String::capacity)).sum()),
        // The style sheet owns the gradient.
        _ => 0,
    }
}

fn filters_bytes(list: &Rc<[FilterFn<f32>]>) -> usize {
    let urls: usize = list.iter().map(|f| if let FilterFn::Url(u) = f { u.len() } else { 0 }).sum();
    part(list, std::mem::size_of_val(&**list) + urls)
}

fn tracks_bytes(list: &[crate::css::grid::TrackEntry<LP>]) -> usize {
    use crate::css::grid::TrackEntry;
    let names = |names: &Vec<String>| names.iter().map(|n| std::mem::size_of::<String>() + n.capacity()).sum::<usize>();
    let inner: usize = list
        .iter()
        .map(|entry| match entry {
            TrackEntry::Names(n) => names(n),
            // The parser does not accept a `repeat()` in a `repeat()`, so this call does not recurse again.
            TrackEntry::Repeat { entries, .. } => tracks_bytes(entries),
            TrackEntry::NameRepeat(sets) => sets.iter().map(|n| std::mem::size_of::<Vec<String>>() + names(n)).sum(),
            _ => 0,
        })
        .sum();
    std::mem::size_of_val(list) + inner
}

thread_local! {
    static INITIAL: ComputedStyle = ComputedStyle::new_initial();
    /// The rare properties of an SVG element without declarations of the page (`ComputedStyle::share_svg`).
    static SVG_RARE: Shared<RareStyle> = {
        let mut style = ComputedStyle::initial();
        style.transform_origin = [LP::ZERO; 3];
        style.rare.clone()
    };
}

impl InheritedStyle {
    /// The bytes of the lists and of the groups of this group. A group that `other` has too counts nothing.
    fn list_bytes(&self, other: Option<&InheritedStyle>) -> usize {
        let svg = |v: &SvgValue| v.0.as_ref().map_or(0, |s| part(s, s.len()));
        // The group with the initial values counts nothing (`group_bytes`).
        let text = INITIAL.with(|initial| self.text.inner_bytes(&initial.inherited.text, other.map(|o| &o.text), TextStyle::list_bytes));
        let font = INITIAL.with(|initial| self.font.inner_bytes(&initial.inherited.font, other.map(|o| &o.font), FontProps::list_bytes));
        let group = INITIAL.with(|initial| self.svg.inner_bytes(&initial.inherited.svg, other.map(|o| &o.svg), |_| 0));
        svg(&self.fill) + svg(&self.stroke) + svg(&self.stroke_dasharray) + text + font + group
    }
}

impl RareStyle {
    /// The bytes of the lists of this group, without the group `rarer`.
    fn list_bytes(&self) -> usize {
        let content = match &self.content {
            Content::Items(items) => {
                let text: usize = items
                    .iter()
                    .map(|i| match i {
                        ContentItem::Text(a) | ContentItem::Image(a) => a.capacity(),
                        ContentItem::Counter(a, style) => a.capacity() + style.bytes(),
                        ContentItem::Counters(a, b, style) => a.capacity() + b.capacity() + style.bytes(),
                        _ => 0,
                    })
                    .sum();
                part(items, std::mem::size_of_val(&**items) + text)
            }
            _ => 0,
        };
        content
            + self.length_bytes()
            + images_bytes(&self.background_image)
            + layers_bytes(&self.background_position_x)
            + layers_bytes(&self.background_position_y)
            + layers_bytes(&self.background_size)
            + layers_bytes(&self.background_repeat)
            + layers_bytes(&self.background_origin)
            + layers_bytes(&self.background_clip)
            + layers_bytes(&self.background_attachment)
            + part(&self.box_shadow, std::mem::size_of_val(&*self.box_shadow))
            + filters_bytes(&self.filter)
            + filters_bytes(&self.backdrop_filter)
            + [&self.transform, &self.translate, &self.rotate, &self.scale].map(transform_bytes).iter().sum::<usize>()
    }
}

impl RarerStyle {
    fn list_bytes(&self) -> usize {
        let line = |l: &GridLine| match l {
            GridLine::Ident(s) | GridLine::Line(_, Some(s)) | GridLine::Span(_, Some(s)) => s.capacity(),
            _ => 0,
        };
        let counters = |l: &CounterList| part(l, l.iter().map(|(n, _)| std::mem::size_of::<(String, i32)>() + n.capacity()).sum());
        let areas = &self.grid_template_areas;
        self.length_bytes()
            + crate::shape::bytes(&self.clip_path)
            + crate::shape::bytes(&self.shape_outside)
            + crate::shape::bytes(&self.object_view_box)
            + images_bytes(&self.mask_image)
            + layers_bytes(&self.mask_position_x)
            + layers_bytes(&self.mask_position_y)
            + layers_bytes(&self.mask_size)
            + layers_bytes(&self.mask_repeat)
            + layers_bytes(&self.mask_origin)
            + layers_bytes(&self.mask_clip)
            + layers_bytes(&self.mask_composite)
            + layers_bytes(&self.mask_mode)
            + layers_bytes(&self.background_blend_mode)
            + layers_bytes(&self.animation_composition)
            + if let TextOverflow::Text(s) = &self.text_overflow { part(s, s.len()) } else { 0 }
            + image_bytes(&self.border_image_source)
            + part(&self.grid_template_columns, tracks_bytes(&self.grid_template_columns))
            + part(&self.grid_template_rows, tracks_bytes(&self.grid_template_rows))
            + part(areas, areas.areas.iter().map(|a| std::mem::size_of::<crate::css::grid::Area>() + a.name.capacity()).sum())
            + part(&self.grid_auto_columns, std::mem::size_of_val(&*self.grid_auto_columns))
            + part(&self.grid_auto_rows, std::mem::size_of_val(&*self.grid_auto_rows))
            + line(&self.grid_row_start)
            + line(&self.grid_row_end)
            + line(&self.grid_column_start)
            + line(&self.grid_column_end)
            + counters(&self.counter_reset)
            + counters(&self.counter_increment)
            + counters(&self.counter_set)
            + part(&self.container_name, self.container_name.iter().map(|n| std::mem::size_of::<Rc<str>>() + n.len()).sum())
            + layers_bytes(&self.transition_property)
            + layers_bytes(&self.transition_duration)
            + layers_bytes(&self.transition_delay)
            + layers_bytes(&self.transition_timing_function)
            + layers_bytes(&self.transition_behavior)
            + layers_bytes(&self.animation_name)
            + layers_bytes(&self.animation_duration)
            + layers_bytes(&self.animation_delay)
            + layers_bytes(&self.animation_timing_function)
            + layers_bytes(&self.animation_iteration_count)
            + layers_bytes(&self.animation_direction)
            + layers_bytes(&self.animation_fill_mode)
            + layers_bytes(&self.animation_play_state)
            + INITIAL.with(|initial| self.anchor.bytes(&initial.anchor, AnchorStyle::list_bytes))
            + part(&self.will_change.names, self.will_change.names.iter().map(|n| std::mem::size_of::<Rc<str>>() + n.len()).sum())
            + INITIAL.with(|initial| self.svg.bytes(&initial.rarer.svg, |svg| svg.d.0.as_ref().map_or(0, |d| d.len())))
            + INITIAL.with(|initial| self.rules.bytes(&initial.rarer.rules, GapRules::bytes))
            + INITIAL.with(|initial| self.mask_box.bytes(&initial.rarer.mask_box, |m| image_bytes(&m.source)))
            + self.box_reflect.as_ref().map_or(0, |r| part(r, std::mem::size_of::<Reflect>() + r.offset.bytes() + image_bytes(&r.mask.source)))
            + INITIAL.with(|initial| self.edge.bytes(&initial.rarer.edge, |e| e.border.iter().map(crate::shape::bytes).sum()))
            + INITIAL.with(|initial| self.motion.bytes(&initial.rarer.motion, |m| m.path.0.as_ref().map_or(0, |p| part(p, p.bytes()))))
    }
}

impl ComputedStyle {
    /// The bytes of one copy of each shared group.
    pub(crate) const GROUPS: usize =
        std::mem::size_of::<InheritedStyle>() + std::mem::size_of::<RareStyle>() + std::mem::size_of::<RarerStyle>() + 3 * crate::layout::meter::BLOCK;

    /// The bytes of the lists, of the strings, and of the shared groups that this style owns, as an estimate. The
    /// layout limit of the page counts them (`layout::meter`). Each value counts in full; a group with the initial
    /// values counts nothing. The count of a style of a style slot is `count_in`, which leaves out the values of the
    /// parent. A style sheet controls the size of each list, and the cascade makes a copy of most lists for each
    /// element.
    pub fn list_bytes(&self) -> usize {
        self.lists(None) + self.length_bytes() + self.group_bytes()
    }

    /// Counts the style of a style slot for the layout limit, and records the number in the style. `parent` is the style
    /// that the style inherits from: the style of the parent in the flat tree, or the style of the element for the style
    /// of a pseudo-element. `None` is the root element. A list or a group that the style has from `parent` counts
    /// nothing, because `parent` counts it. Each other list counts in full. Thus the sum over the style slots does not
    /// change when a style without a slot comes or goes. `boxed` is true in a layout pass.
    pub(crate) fn count_in(&self, parent: Option<&ComputedStyle>, boxed: bool) -> usize {
        let lists = match parent {
            Some(parent) => self.own_list_bytes(parent),
            None => INITIAL.with(|initial| self.own_list_bytes(initial)),
        };
        let bytes = (crate::layout::meter::STYLE + lists).min(usize::MAX >> 1);
        self.counted.0.set(bytes << 1 | boxed as usize);
        bytes
    }

    /// The bytes that the last call of `count_in` counted.
    pub(crate) fn counted(&self) -> usize {
        self.counted.0.get() >> 1
    }

    /// True if a layout pass counted the style last: a box of the kept box tree can hold the style.
    pub(crate) fn boxed(&self) -> bool {
        self.counted.0.get() & 1 != 0
    }

    /// Gives the style the lists and the groups of `old` that have the same values: `old` is the style before this one in
    /// the same style slot. The styles of the children have these values from `old`, and they do not count them
    /// (`count_in`). So an equal value must stay the same object, or the children hold an object that no style counts.
    /// A value that the style has from `parent` stays. A new list of `ComputedStyle` outside of the groups that the
    /// children inherit must be here.
    pub(crate) fn keep_lists(&mut self, old: &ComputedStyle, parent: &ComputedStyle) {
        fn keep<T: ?Sized + PartialEq>(new: &mut Rc<T>, old: &Rc<T>, parent: Option<&Rc<T>>) {
            if !Rc::ptr_eq(new, old) && !parent.is_some_and(|p| Rc::ptr_eq(new, p)) && **new == **old {
                *new = old.clone();
            }
        }
        keep(&mut self.text_shadow, &old.text_shadow, Some(&parent.text_shadow));
        keep(&mut self.font_family, &old.font_family, Some(&parent.font_family));
        keep(&mut self.decorations, &old.decorations, Some(&parent.decorations));
        if !parent.custom.gives(&self.custom) {
            keep(&mut self.custom, &old.custom, Some(&parent.custom));
        }
        if let (Quotes::Pairs(new), Quotes::Pairs(old)) = (&mut self.quotes, &old.quotes) {
            keep(new, old, if let Quotes::Pairs(p) = &parent.quotes { Some(p) } else { None });
        }
        if let (ListStyleType::Str(new), ListStyleType::Str(old)) = (&mut self.list_style_type, &old.list_style_type) {
            keep(new, old, if let ListStyleType::Str(p) = &parent.list_style_type { Some(p) } else { None });
        }
        if let (BgImage::Set(new), BgImage::Set(old)) = (&mut self.list_style_image, &old.list_style_image) {
            keep(new, old, if let BgImage::Set(p) = &parent.list_style_image { Some(p) } else { None });
        }
        keep(&mut self.inherited.0, &old.inherited.0, Some(&parent.inherited.0));
        keep(&mut self.rare.0, &old.rare.0, None);
    }

    /// The bytes of `list_bytes` without the lists and the groups that `other` has too.
    pub(crate) fn own_list_bytes(&self, other: &ComputedStyle) -> usize {
        self.lists(Some(other)) + self.length_bytes() + self.own_group_bytes(other)
    }

    /// The lists of `list_bytes` outside of the groups. With `other`, a list that `other` has too counts nothing.
    fn lists(&self, other: Option<&ComputedStyle>) -> usize {
        fn own<T: ?Sized>(list: &Rc<T>, other: Option<&Rc<T>>) -> bool {
            !other.is_some_and(|other| Rc::ptr_eq(list, other))
        }
        let quotes = match &self.quotes {
            Quotes::Pairs(p) if !matches!(other.map(|o| &o.quotes), Some(Quotes::Pairs(o)) if Rc::ptr_eq(p, o)) => {
                part(p, p.iter().map(|(a, b)| std::mem::size_of::<(String, String)>() + a.capacity() + b.capacity()).sum())
            }
            _ => 0,
        };
        let list_type = match &self.list_style_type {
            ListStyleType::None => 0,
            ListStyleType::Style(style) => style.bytes(),
            ListStyleType::Str(s) if matches!(other.map(|o| &o.list_style_type), Some(ListStyleType::Str(o)) if Rc::ptr_eq(s, o)) => 0,
            ListStyleType::Str(s) => part(s, s.len()),
        };
        let image = match (&self.list_style_image, other.map(|o| &o.list_style_image)) {
            (BgImage::Set(set), Some(BgImage::Set(o))) if Rc::ptr_eq(set, o) => 0,
            (image, _) => image_bytes(image),
        };
        let mut bytes = list_type + quotes + image;
        if own(&self.decorations, other.map(|o| &o.decorations)) {
            bytes += part(&self.decorations, std::mem::size_of_val(&*self.decorations));
        }
        if own(&self.text_shadow, other.map(|o| &o.text_shadow)) {
            bytes += part(&self.text_shadow, std::mem::size_of_val(&*self.text_shadow));
        }
        if own(&self.font_family, other.map(|o| &o.font_family)) {
            bytes += part(&self.font_family, self.font_family.iter().map(|f| std::mem::size_of::<String>() + f.capacity()).sum());
        }
        // The map of an element counts the map that its children get from it (`CustomMap::bytes`).
        if own(&self.custom, other.map(|o| &o.custom)) && !other.is_some_and(|o| o.custom.gives(&self.custom)) {
            bytes += custom_bytes(&self.custom);
        }
        bytes
    }

    /// The bytes of `list_bytes` that a style of the animator counts (`animate::Animator::settle`). The style has a
    /// `Borrowed` of each of its lists and groups (`self.borrowed(self, None)`), so it is no owner in `part` and takes
    /// nothing away from the style of its element. A list or a group that the style of an element has counts nothing
    /// here. A value that only the styles of the animator have counts in full: the caller counts only one of them.
    pub(crate) fn kept_bytes(&self) -> usize {
        KEPT.set(true);
        let bytes = self.list_bytes();
        KEPT.set(false);
        bytes
    }

    /// The part of the shared groups in `list_bytes`. The groups with the initial values count nothing: each style
    /// of the thread has them.
    pub(crate) fn group_bytes(&self) -> usize {
        INITIAL.with(|initial| {
            let rare = |rare: &RareStyle| rare.list_bytes() + rare.rarer.inner_bytes(&initial.rarer, None, RarerStyle::list_bytes);
            self.inherited.bytes(&initial.inherited, |i| i.list_bytes(None)) + if self.shares_svg_rare() { 0 } else { self.rare.bytes(&initial.rare, rare) }
        })
    }

    /// The lists and the groups that this style of the tree builder has from `from`, the style that it is made from, and
    /// the font families that it has from `marker`. A new list of `ComputedStyle` outside of the groups must be here.
    pub(crate) fn borrowed(&self, from: &ComputedStyle, marker: Option<&ComputedStyle>) -> Borrowed {
        fn same<T: ?Sized>(a: &Rc<T>, b: &Rc<T>) -> Option<Weak<T>> {
            Rc::ptr_eq(a, b).then(|| Rc::downgrade(a))
        }
        Borrowed {
            text_shadow: same(&self.text_shadow, &from.text_shadow),
            font_family: same(&self.font_family, &from.font_family).or_else(|| same(&self.font_family, &marker?.font_family)),
            decorations: same(&self.decorations, &from.decorations),
            custom: same(&self.custom, &from.custom),
            quotes: match (&self.quotes, &from.quotes) {
                (Quotes::Pairs(a), Quotes::Pairs(b)) => same(a, b),
                _ => None,
            },
            list_text: match (&self.list_style_type, &from.list_style_type) {
                (ListStyleType::Str(a), ListStyleType::Str(b)) => same(a, b),
                _ => None,
            },
            list_image: match (&self.list_style_image, &from.list_style_image) {
                (BgImage::Set(a), BgImage::Set(b)) => same(a, b),
                _ => None,
            },
            inherited: same(&self.inherited.0, &from.inherited.0),
            rare: same(&self.rare.0, &from.rare.0),
        }
    }

    /// The part of the shared groups that a style of the tree builder counts: the groups that it does not have from
    /// `from` (`borrowed`).
    pub(crate) fn own_group_bytes(&self, from: &ComputedStyle) -> usize {
        INITIAL.with(|initial| {
            let inherited = if Rc::ptr_eq(&self.inherited.0, &from.inherited.0) { 0 } else { self.inherited.bytes(&initial.inherited, |i| i.list_bytes(Some(&from.inherited))) };
            let rare = |rare: &RareStyle| rare.list_bytes() + rare.rarer.inner_bytes(&initial.rarer, Some(&from.rare.rarer), RarerStyle::list_bytes);
            inherited + if Rc::ptr_eq(&self.rare.0, &from.rare.0) || self.shares_svg_rare() { 0 } else { self.rare.bytes(&initial.rare, rare) }
        })
    }

    /// True if the style has the one group of the shapes of SVG (`share_svg`): the group counts nothing, as the groups
    /// with the initial values.
    fn shares_svg_rare(&self) -> bool {
        SVG_RARE.with(|shared| Rc::ptr_eq(&self.rare.0, &shared.0))
    }

    /// The initial value of each property. The lists of the result are shared with each other result on the
    /// thread: the function allocates nothing after the first call.
    pub fn initial() -> ComputedStyle {
        INITIAL.with(ComputedStyle::clone)
    }

    /// The user agent style sheet gives each shape of SVG a `transform-origin`. The shapes share one group for it.
    pub(crate) fn share_svg(&mut self) {
        if !self.has_initial_rare() && self.transform_origin == [LP::ZERO; 3] {
            SVG_RARE.with(|shared| {
                if self.rare == *shared {
                    self.rare = shared.clone();
                }
            });
        }
    }

    /// True if the style shares the initial group of the rare properties.
    pub(crate) fn has_initial_rare(&self) -> bool {
        INITIAL.with(|i| Rc::ptr_eq(&self.rare.0, &i.rare.0))
    }

    /// True if the style shares the initial group `RarerStyle`.
    pub(crate) fn has_initial_rarer(&self) -> bool {
        INITIAL.with(|i| Rc::ptr_eq(&self.rarer.0, &i.rarer.0))
    }

    fn new_initial() -> ComputedStyle {
        let rarer = RarerStyle {
            align_content: Alignment::NORMAL,
            justify_items: Alignment::NORMAL,
            justify_self: Alignment::AUTO,
            border_image_source: BgImage::None,
            border_image_slice: BorderSlice { edges: [const { BorderImageEdge::Lp(LP::percent(1.0)) }; 4], fill: false },
            border_image_width: [const { BorderImageEdge::Number(1.0) }; 4],
            border_image_outset: [const { BorderImageEdge::Number(0.0) }; 4],
            border_image_repeat: (BorderRepeat::Stretch, BorderRepeat::Stretch),
            mask_image: Layers::one(BgImage::None),
            mask_position_x: Layers::one(LP::ZERO_PERCENT),
            mask_position_y: Layers::one(LP::ZERO_PERCENT),
            mask_size: Layers::one(BgSize::Explicit(Size::Auto, Size::Auto)),
            mask_repeat: Layers::one(BgRepeat::REPEAT),
            mask_origin: Layers::one(BgBox::BorderBox),
            mask_clip: Layers::one(BgBox::BorderBox),
            mask_composite: Layers::one(MaskComposite::Add),
            mask_mode: Layers::one(MaskMode::MatchSource),
            background_blend_mode: Layers::one(crate::paint::BlendMode::Normal),
            text_overflow: TextOverflow::Clip,
            user_drag: UserDrag::Auto,
            animation_composition: Layers::one(AnimationComposition::Replace),
            column_count: None,
            column_width: Size::Auto,
            column_fill: ColumnFill::Balance,
            column_height: Size::Auto,
            column_wrap: ColumnWrap::Auto,
            rules: Shared::new(GapRules::default()),
            margin_trim: MarginTrim::None,
            mask_box: Shared::new(BoxImage::default()),
            box_reflect: None,
            grid_template_columns: Rc::new(Vec::new()),
            grid_template_rows: Rc::new(Vec::new()),
            grid_template_areas: Rc::new(GridAreas::default()),
            grid_auto_columns: Rc::from(vec![TrackSize::auto()]),
            grid_auto_rows: Rc::from(vec![TrackSize::auto()]),
            grid_auto_flow: GridAutoFlow { column: false, dense: false },
            grid_row_start: GridLine::Auto,
            grid_row_end: GridLine::Auto,
            grid_column_start: GridLine::Auto,
            grid_column_end: GridLine::Auto,
            clip_path: None,
            shape_outside: None,
            shape_margin: LP::ZERO,
            shape_image_threshold: 0.0,
            clip: None,
            counter_reset: Rc::from(Vec::new()),
            counter_increment: Rc::from(Vec::new()),
            counter_set: Rc::from(Vec::new()),
            container_type: ContainerType::Normal,
            container_name: Rc::from(Vec::new()),
            anchor: Shared::new(AnchorStyle::initial()),
            transition_property: Layers::one(TransitionProperty::All),
            transition_duration: Layers::one(0.0),
            transition_delay: Layers::one(0.0),
            transition_timing_function: Layers::one(Easing::EASE),
            transition_behavior: Layers::one(TransitionBehavior::Normal),
            animation_name: Layers::one(None),
            // `auto` (`AUTO_DURATION` of the parser).
            animation_duration: Layers::one(-0.0),
            animation_delay: Layers::one(0.0),
            animation_timing_function: Layers::one(Easing::EASE),
            animation_iteration_count: Layers::one(1.0),
            animation_direction: Layers::one(AnimationDirection::Normal),
            animation_fill_mode: Layers::one(AnimationFillMode::None),
            animation_play_state: Layers::one(AnimationPlayState::Running),
            stop_color: SvgValue::default(),
            stop_opacity: SvgValue::default(),
            svg: Shared::new(SvgRare::default()),
            motion: Shared::new(Motion::default()),
            edge: Shared::new(EdgeStyle::default()),
            perspective: None,
            perspective_origin: [const { LP::percent(0.5) }; 2],
            transform_style: TransformStyle::Flat,
            backface_visibility: BackfaceVisibility::Visible,
            in_space: false,
            float_rtl: false,
            scroll_behavior: ScrollBehavior::Auto,
            overscroll_behavior_x: OverscrollBehavior::Auto,
            overscroll_behavior_y: OverscrollBehavior::Auto,
            scroll_snap_type: SnapType { axis: SnapAxis::None, mandatory: false },
            scroll_snap_align: [SnapAlign::None; 2],
            scroll_snap_stop: ScrollSnapStop::Normal,
            scroll_padding_top: Size::Auto,
            scroll_padding_right: Size::Auto,
            scroll_padding_bottom: Size::Auto,
            scroll_padding_left: Size::Auto,
            scroll_margin_top: 0.0,
            scroll_margin_right: 0.0,
            scroll_margin_bottom: 0.0,
            scroll_margin_left: 0.0,
            contain: Contain(0),
            content_visibility: ContentVisibility::Visible,
            contain_intrinsic_width: IntrinsicSize { auto: false, length: None },
            contain_intrinsic_height: IntrinsicSize { auto: false, length: None },
            will_change: WillChange::new(Rc::from(Vec::new())),
            overflow_clip_margin: ClipMargin { edge: BgBox::PaddingBox, distance: 0.0 },
            text_box_trim: TextBoxTrim::None,
            zoom: crate::zoom::Zoom(1.0),
            text_decoration_style: DecorStyle::Solid,
            text_decoration_thickness: DecorThickness::Auto,
            text_decoration_inset: DecorInset::Sides(LP::ZERO, LP::ZERO),
            baseline_source: BaselineSource::Auto,
            overlay: Overlay::None,
            reading_flow: ReadingFlow::Normal,
            reading_order: 0,
            initial_letter: InitialLetter::NORMAL,
            initial_box: None,
            line_clamp: LineClamp(0),
            webkit_line_clamp: LineClamp(0),
            webkit_box_orient: BoxOrient::Horizontal,
            webkit_box_align: BoxAlign::Stretch,
            webkit_box_pack: BoxPack::Start,
            webkit_box_flex: 0.0,
            webkit_box_ordinal_group: 1,
            box_decoration_break: BoxDecorationBreak::Slice,
            object_fit: ObjectFit::Fill,
            object_position: [const { LP::percent(0.5) }; 2],
            object_view_box: None,
            legacy_box: false,
            legacy_clamp: false,
            resize: Resize::None,
            scrollbar_gutter: ScrollbarGutter::Auto,
            bars: Edges::default(),
            field_sizing: FieldSizing::Fixed,
        };
        let rare = RareStyle {
            border_top_left_radius: [LP::ZERO; 2],
            border_top_right_radius: [LP::ZERO; 2],
            border_bottom_right_radius: [LP::ZERO; 2],
            border_bottom_left_radius: [LP::ZERO; 2],
            background_image: Layers::one(BgImage::None),
            background_position_x: Layers::one(LP::ZERO_PERCENT),
            background_position_y: Layers::one(LP::ZERO_PERCENT),
            background_size: Layers::one(BgSize::Explicit(Size::Auto, Size::Auto)),
            background_repeat: Layers::one(BgRepeat::REPEAT),
            background_origin: Layers::one(BgBox::PaddingBox),
            background_clip: Layers::one(BgBox::BorderBox),
            background_attachment: Layers::one(BgAttachment::Scroll),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Nowrap,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: Size::Auto,
            justify_content: Alignment::NORMAL,
            align_items: Alignment::NORMAL,
            align_self: Alignment::AUTO,
            row_gap: LP::NORMAL,
            column_gap: LP::NORMAL,
            order: 0,
            outline_width: 3.0,
            outline_style: OutlineStyle { auto: false, line: BorderStyle::None },
            outline_color: CssColor::Current,
            outline_offset: 0.0,
            box_shadow: Rc::from(Vec::new()),
            filter: Rc::from(Vec::new()),
            backdrop_filter: Rc::from(Vec::new()),
            mix_blend_mode: crate::paint::BlendMode::Normal,
            isolation: Isolation::Auto,
            transform: Rc::from(Vec::new()),
            transform_origin: [LP::percent(0.5), LP::percent(0.5), LP::ZERO],
            translate: Rc::from(Vec::new()),
            rotate: Rc::from(Vec::new()),
            scale: Rc::from(Vec::new()),
            content: Content::Normal,
            rarer: Shared::new(rarer),
        };
        let inherited = InheritedStyle {
            color_wide: None,
            used_zoom: 1.0,
            declared: 0,
            anchor_scopes: None,
            text_fill_color: CssColor::Current,
            accent_color: None,
            image_orientation: ImageOrientation::FromImage,
            color_scheme: ColorSchemes::default(),
            dark: false,
            pixels: 1.0,
            text: Shared::new(TextStyle::new_initial()),
            font: Shared::new(FontProps::new_initial()),
            fill: SvgValue::default(),
            stroke: SvgValue::default(),
            fill_opacity: SvgValue::default(),
            stroke_opacity: SvgValue::default(),
            stroke_width: SvgValue::default(),
            stroke_linecap: SvgValue::default(),
            stroke_linejoin: SvgValue::default(),
            stroke_miterlimit: SvgValue::default(),
            stroke_dasharray: SvgValue::default(),
            stroke_dashoffset: SvgValue::default(),
            fill_rule: SvgValue::default(),
            clip_rule: SvgValue::default(),
            svg: Shared::new(SvgInherited::default()),
        };
        ComputedStyle {
            display: Display::Inline,
            was_inline: false,
            reads_parent: false,
            position: Position::Static,
            float: Float::None,
            clear: Clear::None,
            box_sizing: BoxSizing::ContentBox,
            top: Size::Auto,
            right: Size::Auto,
            bottom: Size::Auto,
            left: Size::Auto,
            width: Size::Auto,
            height: Size::Auto,
            min_width: Size::Auto,
            min_height: Size::Auto,
            max_width: Size::Auto,
            max_height: Size::Auto,
            margin_top: Size::ZERO,
            margin_right: Size::ZERO,
            margin_bottom: Size::ZERO,
            margin_left: Size::ZERO,
            padding_top: LP::ZERO,
            padding_right: LP::ZERO,
            padding_bottom: LP::ZERO,
            padding_left: LP::ZERO,
            border_top_width: 3.0,
            border_right_width: 3.0,
            border_bottom_width: 3.0,
            border_left_width: 3.0,
            border_top_style: BorderStyle::None,
            border_right_style: BorderStyle::None,
            border_bottom_style: BorderStyle::None,
            border_left_style: BorderStyle::None,
            border_top_color: CssColor::Current,
            border_right_color: CssColor::Current,
            border_bottom_color: CssColor::Current,
            border_left_color: CssColor::Current,
            overflow_x: Overflow::Visible,
            overflow_y: Overflow::Visible,
            overflow_of_viewport: false,
            is_root: false,
            counted: Counted::default(),
            quirk: QuirkBits::default(),
            z_index: None,
            opacity: 1.0,
            background_color: CssColor::Rgba(Color::TRANSPARENT),
            text_decoration_line: DecorLines(0),
            text_decoration_color: CssColor::Current,
            vertical_align: VerticalAlign::Baseline,
            scrollbar_width: ScrollbarWidth::Auto,
            column_span: ColumnSpan::None,
            break_before: BreakBetween::Auto,
            break_after: BreakBetween::Auto,
            break_inside: BreakInside::Auto,
            table_layout: TableLayout::Auto,
            text_shadow: Rc::from(Vec::new()),
            interpolate_size: InterpolateSize::NumericOnly,
            image_rendering: ImageRendering::Auto,
            aspect_ratio: AspectRatio { auto: true, sides: None },
            unicode_bidi: UnicodeBidi::Normal,
            color: Color::BLACK,
            font_family: Rc::from(vec!["serif".to_string()]),
            font_size: 16.0,
            font_weight: 400,
            font_style: FontStyle::Normal,
            line_height: LineHeight::Normal,
            text_align: TextAlign::Start,
            direction: Direction::Ltr,
            writing_mode: WritingMode::HorizontalTb,
            text_orientation: TextOrientation::Mixed,
            text_combine_upright: TextCombine::None,
            ruby_position: RubyPosition::Alternate,
            ruby_align: RubyAlign::SpaceAround,
            appearance: Appearance::None,
            authored: 0,
            text_emphasis_position: TextEmphasisPosition::OverRight,
            text_underline_position: TextUnderlinePosition::Auto,
            text_transform: TextTransform::NONE,
            white_space_collapse: WhiteSpaceCollapse::Collapse,
            text_wrap_mode: TextWrapMode::Wrap,
            text_wrap_style: TextWrapStyle::Auto,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            list_style_type: ListStyleType::Style(CounterStyle::named("disc")),
            list_style_position: ListStylePosition::Outside,
            list_style_image: BgImage::None,
            quotes: Quotes::Auto,
            cursor: Cursor::Auto,
            visibility: Visibility::Visible,
            border_collapse: BorderCollapse::Separate,
            border_spacing: [0.0; 2],
            caption_side: CaptionSide::Top,
            word_break: WordBreak::Normal,
            overflow_wrap: OverflowWrap::Normal,
            line_break: LineBreak::Auto,
            hyphens: Hyphens::Manual,
            pointer_events: PointerEvents::Auto,
            user_select: UserSelect::Auto,
            touch_action: TouchAction::AUTO,
            custom: Rc::default(),
            decorations: Rc::from([]),
            space: crate::writing::Mode::Htb,
            physical: None,
            inherited: Shared::new(inherited),
            rare: Shared::new(rare),
        }
    }

    /// The style of a box before the cascade applies declarations: the inherited properties of the parent
    /// and the initial values of the other properties.
    pub fn inherit(parent: &ComputedStyle) -> ComputedStyle {
        ComputedStyle {
            color: parent.color,
            text_shadow: parent.text_shadow.clone(),
            image_rendering: parent.image_rendering,
            font_family: parent.font_family.clone(),
            font_size: parent.font_size,
            font_weight: parent.font_weight,
            font_style: parent.font_style,
            line_height: parent.line_height,
            text_align: parent.text_align,
            direction: parent.direction,
            writing_mode: parent.writing_mode,
            text_orientation: parent.text_orientation,
            text_combine_upright: parent.text_combine_upright,
            ruby_position: parent.ruby_position,
            ruby_align: parent.ruby_align,
            text_emphasis_position: parent.text_emphasis_position,
            text_underline_position: parent.text_underline_position,
            text_transform: parent.text_transform,
            white_space_collapse: parent.white_space_collapse,
            text_wrap_mode: parent.text_wrap_mode,
            text_wrap_style: parent.text_wrap_style,
            interpolate_size: parent.interpolate_size,
            letter_spacing: parent.letter_spacing,
            word_spacing: parent.word_spacing,
            list_style_type: parent.list_style_type.clone(),
            list_style_position: parent.list_style_position,
            list_style_image: parent.list_style_image.clone(),
            quotes: parent.quotes.clone(),
            cursor: parent.cursor,
            visibility: parent.visibility,
            border_collapse: parent.border_collapse,
            border_spacing: parent.border_spacing,
            caption_side: parent.caption_side,
            word_break: parent.word_break,
            overflow_wrap: parent.overflow_wrap,
            line_break: parent.line_break,
            hyphens: parent.hyphens,
            pointer_events: parent.pointer_events,
            user_select: UserSelect::Auto,
            touch_action: TouchAction::AUTO,
            custom: parent.custom.clone(),
            decorations: parent.decorations.clone(),
            inherited: parent.inherited.clone(),
            ..ComputedStyle::initial()
        }
    }

    /// True if this style and the style `new` give the same styles to children that do not read a property with `inherit`
    /// (`reads_parent`): the inherited properties, and the properties of the parent that `note_parent` and the change of
    /// `display` of a child read, are the same.
    pub(crate) fn same_for_children(&self, new: &ComputedStyle) -> bool {
        let same = self.display == new.display && self.in_space == new.in_space && self.makes_space() == new.makes_space() && self.inherited == new.inherited;
        same && ComputedStyle::inherit(self) == ComputedStyle::inherit(new)
    }

    /// The properties of the mask `declared` (`Prop::drawing_bit`) that have the same value in the two styles.
    pub(crate) fn same_drawing(&self, other: &ComputedStyle, declared: u32) -> u32 {
        let mut same = 0;
        macro_rules! same {
            ($($prop:ident $($field:ident).+,)*) => {
                $(if declared & Prop::$prop.drawing_bit() != 0 && self.$($field).+ == other.$($field).+ {
                    same |= Prop::$prop.drawing_bit();
                })*
            };
        }
        same!(
            Fill inherited.fill, Stroke inherited.stroke, FillOpacity inherited.fill_opacity, StrokeOpacity inherited.stroke_opacity,
            StrokeWidth inherited.stroke_width, StrokeLinecap inherited.stroke_linecap, StrokeLinejoin inherited.stroke_linejoin,
            StrokeMiterlimit inherited.stroke_miterlimit, StrokeDasharray inherited.stroke_dasharray,
            StrokeDashoffset inherited.stroke_dashoffset, FillRule inherited.fill_rule, ClipRule inherited.clip_rule,
            TextAnchor inherited.svg.text_anchor, DominantBaseline inherited.svg.dominant_baseline,
            MarkerStart inherited.svg.marker_start, MarkerMid inherited.svg.marker_mid, MarkerEnd inherited.svg.marker_end,
            PaintOrder inherited.svg.paint_order, ShapeRendering inherited.svg.shape_rendering,
            ColorInterpolationFilters inherited.svg.color_interpolation_filters, Color color, Visibility visibility,
            PointerEvents pointer_events, FontSize font_size, FontFamily font_family, FontWeight font_weight, FontStyle font_style,
            LetterSpacing letter_spacing, WordSpacing word_spacing, Direction direction, WhiteSpaceCollapse white_space_collapse,
            FontStretch inherited.font,
        );
        // The two properties have one bit.
        if self.inherited.svg.color_interpolation != other.inherited.svg.color_interpolation {
            same &= !Prop::ColorInterpolation.drawing_bit();
        }
        same
    }

    /// True if a box with the style `new` has the same layout as a box with this style: the two styles are equal,
    /// or they are different only in properties that paint reads and layout does not read. A property that is not
    /// in the list of this function counts as a property that layout reads.
    pub(crate) fn same_layout(&self, new: &ComputedStyle) -> bool {
        // The box tree has a copy of the style for the cell of `text-combine-upright` (`layout::tree::modes`),
        // and no fragment has the style of the element for its text.
        if self.text_combine_upright == TextCombine::All && self != new {
            return false;
        }
        // The layout makes the style of the emphasis marks from the style of the text (`layout::ruby::Mark`).
        if self.inherited.text.emphasis_style != TextEmphasisStyle::None && self != new {
            return false;
        }
        // The layout gives the colors of the collapsed borders to the table (`layout::table::Line`).
        let table_part = |s: &ComputedStyle| s.display.is_table_row_or_group() || matches!(s.display, Display::Table | Display::InlineTable | Display::TableCell | Display::TableColumn | Display::TableColumnGroup);
        let colors = |s: &ComputedStyle| {
            let sides = [(s.border_top_style, &s.border_top_color), (s.border_right_style, &s.border_right_color), (s.border_bottom_style, &s.border_bottom_color), (s.border_left_style, &s.border_left_color)];
            sides.map(|(style, color)| style.is_visible().then(|| color.resolve(s.color)))
        };
        if self.border_collapse == BorderCollapse::Collapse && table_part(self) && colors(self) != colors(new) {
            return false;
        }
        // The fragments of an inline box with an image have their place in the full box (`Slice`).
        let image = |s: &ComputedStyle| {
            let images = s.background_image.0.iter().chain(s.mask_image.0.iter()).chain([&s.border_image_source]);
            s.display == Display::Inline && images.into_iter().any(|i| *i != BgImage::None)
        };
        if image(self) != image(new) {
            return false;
        }
        // The fragments have the insets of the decorations (`layout::inline::insets`).
        if self.decorations != new.decorations && self.decorations.iter().chain(&*new.decorations).any(Decoration::has_inset) {
            return false;
        }
        // A collapsed row or column takes no space.
        if table_part(self) && (self.visibility == Visibility::Collapse) != (new.visibility == Visibility::Collapse) {
            return false;
        }
        let mut s = self.clone();
        macro_rules! copy {
            ($to:ident $from:ident $($field:ident)*) => { $($to.$field = $from.$field.clone();)* };
        }
        copy!(s new
            color visibility cursor pointer_events user_select touch_action opacity z_index
            border_top_color border_right_color border_bottom_color border_left_color background_color
            text_decoration_line text_decoration_color decorations text_underline_position
            authored text_shadow interpolate_size image_rendering reads_parent
        );
        // The layout reads the groups `font` and `text`. The other properties of this group are properties of paint.
        // The zoom is in the lengths, and it gives the natural size of an image too.
        if s.inherited.font != new.inherited.font || s.inherited.used_zoom != new.inherited.used_zoom {
            return false;
        }
        if s.inherited.text != new.inherited.text && !s.inherited.text.same_layout(&new.inherited.text) {
            return false;
        }
        s.inherited = new.inherited.clone();
        // The copy of a group is not necessary if the two styles share it.
        if s.rare != new.rare {
            let (to, from) = (&mut *s.rare, &*new.rare);
            copy!(to from
                border_top_left_radius border_top_right_radius border_bottom_right_radius border_bottom_left_radius
                background_image background_position_x background_position_y background_size background_repeat background_origin
                background_clip background_attachment
                outline_width outline_style outline_color outline_offset box_shadow
                mix_blend_mode isolation transform transform_origin translate rotate scale
            );
            // A filter is a paint property, but `none` and a list give different containing blocks. The same is true
            // for a transform, but the change of a transform is frequent: `layout::transform_moves_boxes` looks for
            // the boxes.
            if to.filter.is_empty() == from.filter.is_empty() {
                to.filter = from.filter.clone();
            }
            if to.backdrop_filter.is_empty() == from.backdrop_filter.is_empty() {
                to.backdrop_filter = from.backdrop_filter.clone();
            }
        }
        if s.rarer != new.rarer {
            let (to, from) = (&mut *s.rare.rarer, &*new.rarer);
            copy!(to from
                mask_image mask_position_x mask_position_y mask_size mask_repeat mask_origin mask_clip mask_composite mask_mode clip_path clip
                background_blend_mode user_drag animation_composition
                border_image_slice border_image_width border_image_outset border_image_repeat
                mask_box box_reflect
                transition_property transition_duration transition_delay transition_timing_function transition_behavior
                animation_name animation_duration animation_delay animation_timing_function animation_iteration_count
                animation_direction animation_fill_mode animation_play_state stop_color stop_opacity svg motion edge
                perspective_origin backface_visibility in_space scroll_behavior overscroll_behavior_x overscroll_behavior_y
                overflow_clip_margin reading_order overlay
                container_name
                text_decoration_style text_decoration_thickness resize scrollbar_gutter object_position
            );
            // These two make a containing block too, and they change seldom.
            if to.perspective.is_some() == from.perspective.is_some() {
                to.perspective = from.perspective;
            }
            to.border_image_source = from.border_image_source.clone();
            // The layout makes the gaps only for a container whose rules show, and the gaps of columns without content
            // only for some values of `column-rule-visibility-items`.
            if to.rules.shows() == from.rules.shows() && to.rules.column.items == from.rules.column.items {
                to.rules = from.rules.clone();
            }
        }
        s == *new
    }

    /// The style of an anonymous box that has `parent` as its parent.
    pub fn anonymous(parent: &ComputedStyle, display: Display) -> ComputedStyle {
        let mut s = ComputedStyle::inherit(parent);
        s.display = display;
        if display == Display::RubyBase {
            s.unicode_bidi = UnicodeBidi::Isolate;
        }
        s
    }

    /// The style of the anonymous box for the content of a `fieldset` with a rendered legend: it has the properties
    /// that lay out the content (HTML Standard, section 15.3.13). The box of the `fieldset` keeps the padding and
    /// the overflow.
    pub fn fieldset_content(parent: &ComputedStyle, display: Display) -> ComputedStyle {
        let mut s = ComputedStyle::anonymous(parent, display);
        macro_rules! copy {
            ($($field:ident)*) => { $(s.$field = parent.$field.clone();)* };
        }
        copy!(
            align_content align_items justify_content justify_items flex_direction flex_wrap legacy_box row_gap column_gap
            grid_template_columns grid_template_rows grid_template_areas grid_auto_columns grid_auto_rows grid_auto_flow
            column_count column_width column_fill column_height column_wrap rules
            text_overflow unicode_bidi
        );
        s
    }

    /// The image of `shape-outside`.
    pub(crate) fn shape_image(&self) -> Option<&str> {
        match self.shape_outside.as_deref() {
            Some(crate::shape::Shape { form: crate::shape::Form::Image(image), .. }) => image.url(),
            _ => None,
        }
    }

    /// Calls `f` with the URL of each image that the style shows: the background, the border, the list marker, and
    /// the images of `content`.
    pub fn image_urls(&self, f: &mut dyn FnMut(&str)) {
        for image in self.background_image.0.iter().chain(self.mask_image.0.iter()).chain([&self.list_style_image, &self.border_image_source, &self.mask_box.source]).chain(self.box_reflect.iter().map(|r| &r.mask.source)) {
            if let Some(u) = image.url() {
                f(u);
            }
        }
        if let Content::Items(items) = &self.content {
            for item in items.iter() {
                if let ContentItem::Image(u) = item {
                    f(u);
                }
            }
        }
    }

    /// The color of the caret (`caret-color`).
    pub fn caret_color(&self) -> Color {
        self.inherited.text.caret_color.as_ref().map_or(self.color, |c| c.resolve(self.color))
    }

    /// The color of the glyphs of the text.
    pub fn glyph_color(&self) -> Color {
        self.inherited.text_fill_color.resolve(self.color)
    }

    /// The used border widths, with the space of the scroll bars (`bars`). A border with style `none` or `hidden` has no
    /// width.
    pub fn border_widths(&self) -> Edges {
        let w = |style: BorderStyle, width: f32| if style.is_visible() { width } else { 0.0 };
        let border = Edges::new(
            w(self.border_top_style, self.border_top_width),
            w(self.border_right_style, self.border_right_width),
            w(self.border_bottom_style, self.border_bottom_width),
            w(self.border_left_style, self.border_left_width),
        );
        border.add(&self.bars)
    }

    /// The paddings. A percentage is a fraction of the width of the containing block.
    pub fn padding(&self, cb_width: f32) -> Edges {
        Edges::new(
            self.padding_top.resolve(cb_width).max(0.0),
            self.padding_right.resolve(cb_width).max(0.0),
            self.padding_bottom.resolve(cb_width).max(0.0),
            self.padding_left.resolve(cb_width).max(0.0),
        )
    }

    /// The margins. `auto` is zero. A percentage is a fraction of the width of the containing block.
    pub fn margin(&self, cb_width: f32) -> Edges {
        Edges::new(
            self.margin_top.or_zero(cb_width),
            self.margin_right.or_zero(cb_width),
            self.margin_bottom.or_zero(cb_width),
            self.margin_left.or_zero(cb_width),
        )
    }

    /// The metrics of a font for the lines of a text: the ascent, the descent, and the gap are whole device pixels, as
    /// in Chrome.
    pub(crate) fn line_metrics(&self, m: crate::host::FontMetrics) -> crate::host::FontMetrics {
        let whole = |v: f32| (v * self.inherited.pixels).round() / self.inherited.pixels;
        crate::host::FontMetrics { ascent: whole(m.ascent), descent: whole(m.descent), line_gap: whole(m.line_gap), x_height: m.x_height }
    }

    /// The space that `line-height` puts above the text of a line. It is a number of whole device pixels, as in Chrome: the
    /// space below the text has the rest.
    pub(crate) fn leading_above(&self, m: &crate::host::FontMetrics, line_height: f32) -> f32 {
        // The small part is for the error of the numbers.
        ((line_height - m.ascent - m.descent) / 2.0 * self.inherited.pixels + 0.001).floor() / self.inherited.pixels
    }

    /// The used line height in pixels. `normal` comes from the font metrics, so the caller gives it.
    pub fn line_height_px(&self, normal: f32) -> f32 {
        match self.line_height {
            LineHeight::Normal => normal,
            LineHeight::Number(n) => crate::css::values::limit_px(n * self.font_size),
            LineHeight::Px(px) => px,
        }
    }

    pub fn is_positioned(&self) -> bool {
        self.position != Position::Static
    }

    pub fn is_out_of_flow(&self) -> bool {
        matches!(self.position, Position::Absolute | Position::Fixed)
    }

    pub fn is_floating(&self) -> bool {
        self.float != Float::None && !self.is_out_of_flow()
    }

    /// True if the box is a multi-column container: `column-count` or `column-width` is not `auto`.
    pub fn is_multicol(&self) -> bool {
        self.column_count.is_some() || self.column_width != Size::Auto || self.column_height != Size::Auto
    }

    /// True if `white-space-collapse` keeps the spaces of the text.
    pub fn keeps_spaces(&self) -> bool {
        !matches!(self.white_space_collapse, WhiteSpaceCollapse::Collapse | WhiteSpaceCollapse::PreserveBreaks)
    }

    /// True if `overflow` clips the content on one of the two axes.
    pub fn clips_overflow(&self) -> bool {
        self.used_overflow() != (Overflow::Visible, Overflow::Visible)
    }

    /// The `overflow` of the box on the two axes.
    pub fn used_overflow(&self) -> (Overflow, Overflow) {
        if self.overflow_of_viewport { (Overflow::Visible, Overflow::Visible) } else { (self.overflow_x, self.overflow_y) }
    }

    /// True for a scroll container: the value of `overflow` is `hidden`, `scroll`, or `auto`. `clip` makes no scroll
    /// container and no formatting context.
    pub fn scrolls(&self) -> bool {
        let scrolls = |o: Overflow| !matches!(o, Overflow::Visible | Overflow::Clip);
        let (x, y) = self.used_overflow();
        scrolls(x) || scrolls(y)
    }

    /// Gives a border, an outline, and a column rule a width of whole device pixels, and at least one (CSS Backgrounds 3,
    /// section 4.3, "snap a length as a border width").
    pub(crate) fn snap_lines(&mut self, ratio: f32) {
        let snap = |w: f32| {
            let pixels = w * ratio;
            if pixels <= 0.0 || pixels.fract() == 0.0 { w } else { pixels.floor().max(1.0) / ratio }
        };
        for width in [&mut self.border_top_width, &mut self.border_right_width, &mut self.border_bottom_width, &mut self.border_left_width] {
            *width = snap(*width);
        }
        // A write to a group copies it.
        if snap(self.outline_width) != self.outline_width {
            self.outline_width = snap(self.outline_width);
        }
        // The offset can be negative: its amount snaps in the same way.
        let offset = snap(self.outline_offset.abs()).copysign(self.outline_offset);
        if offset != self.outline_offset {
            self.outline_offset = offset;
        }
        let rules = &self.rules;
        if rules.column.width.iter().chain(rules.row.width.iter()).any(|w| snap(*w) != *w) {
            self.rules.map_widths(snap);
        }
    }

    /// `overflow: visible` is `auto` if the other axis scrolls (CSS Overflow 3, section 3.1).
    pub(crate) fn fix_overflow(&mut self) {
        if self.scrolls() {
            if self.overflow_x == Overflow::Visible {
                self.overflow_x = Overflow::Auto;
            }
            if self.overflow_y == Overflow::Visible {
                self.overflow_y = Overflow::Auto;
            }
        }
    }

    /// The containment of a box with this style: `contain` and `content-visibility`, for the kind of the box (CSS
    /// Containment 2, section 3), and `container-type` (CSS Conditional 5, section 4). `inline` is true for an inline box that is not atomic. This is the one function that
    /// the layout and the paint read: a new property that contains a box goes here.
    pub(crate) fn containment(&self, inline: bool) -> Contain {
        let mut bits = self.contain.0;
        match self.content_visibility {
            ContentVisibility::Visible => {}
            ContentVisibility::Auto => bits |= Contain::CONTENT,
            ContentVisibility::Hidden => bits |= Contain::STRICT,
        }
        bits |= match self.container_type {
            ContainerType::Normal => 0,
            ContainerType::InlineSize => Contain::INLINE_SIZE | Contain::STYLE,
            ContainerType::Size => Contain::SIZE | Contain::STYLE,
        };
        if bits == 0 {
            return Contain(0);
        }
        let sizes = Contain::SIZE | Contain::INLINE_SIZE;
        let without = match self.display {
            _ if inline => Contain::STRICT | sizes,
            Display::None | Display::Contents | Display::TableColumn | Display::TableColumnGroup => Contain::STRICT | sizes,
            d if d.is_table_row_or_group() || d.is_ruby_internal() => Contain::STRICT | sizes,
            Display::Table | Display::InlineTable | Display::TableCell => sizes,
            _ => return Contain(bits),
        };
        // Style containment has an effect on each element.
        Contain(bits & (!without | Contain::STYLE))
    }

    /// The width and the height that size containment gives to the content of a box, in the space of this style.
    /// `None`: the content gives the size on this axis. The layout reads it through `LayoutCx::contained`.
    pub(crate) fn contained_size(&self, inline: bool) -> (Option<f32>, Option<f32>) {
        let c = self.containment(inline);
        if !c.has(Contain::SIZE | Contain::INLINE_SIZE) {
            return (None, None);
        }
        let of = |s: IntrinsicSize| s.length.unwrap_or(0.0);
        (Some(of(self.contain_intrinsic_width)), c.has(Contain::SIZE).then(|| of(self.contain_intrinsic_height)))
    }

    /// True if the box does not show its content: `content-visibility: hidden`.
    pub(crate) fn skips_content(&self, inline: bool) -> bool {
        self.content_visibility == ContentVisibility::Hidden && self.containment(inline).has(Contain::SIZE)
    }

    /// True if the two styles give a box the same transforms. The transforms move an anchor.
    pub(crate) fn same_transforms(&self, other: &ComputedStyle) -> bool {
        self.transform == other.transform
            && self.translate == other.translate
            && self.rotate == other.rotate
            && self.scale == other.scale
            && self.motion == other.motion
            && self.transform_origin == other.transform_origin
    }

    /// True if `transform`, `translate`, `rotate`, `scale`, or `offset-path` changes the box.
    pub fn has_transform(&self) -> bool {
        !self.transform.is_empty() || !self.translate.is_empty() || !self.rotate.is_empty() || !self.scale.is_empty() || self.motion.path.0.is_some()
    }

    /// True if one of the transform functions does not stay in the plane of the page.
    pub(crate) fn has_3d_transform(&self) -> bool {
        [&self.translate, &self.rotate, &self.scale, &self.transform].iter().any(|list| list.iter().any(TransformOp::is_3d))
    }

    /// True if the children of the box are in the space of the box: `perspective`, or `transform-style: preserve-3d`.
    pub(crate) fn makes_space(&self) -> bool {
        self.perspective.is_some() || self.transform_style == TransformStyle::Preserve3d
    }

    /// The used value of `transform-style` is `preserve-3d`. A property that draws the box and its descendants as
    /// one picture makes the used value `flat` (CSS Transforms 2, section 5.1).
    pub(crate) fn preserves_3d(&self) -> bool {
        self.transform_style == TransformStyle::Preserve3d
            && self.opacity >= 1.0
            && !self.has_filter()
            && self.mix_blend_mode == crate::paint::BlendMode::Normal
            && self.isolation == Isolation::Auto
            && self.clip_path.is_none()
            && self.clip.is_none()
            && !self.clips_overflow()
            && !self.has_mask()
            && self.box_reflect.is_none()
            && !self.containment(false).has(Contain::PAINT)
            && !self.will_change.has(WillChange::FLAT)
    }

    /// Records if the parent in the flat tree makes a space for its children. An element with `display: contents`
    /// has no box: its children are the children of the box above it.
    pub(crate) fn note_parent(&mut self, parent: &ComputedStyle) {
        let in_space = if parent.display == Display::Contents { parent.in_space } else { parent.makes_space() };
        if in_space != self.in_space {
            self.in_space = in_space;
        }
        let logical = matches!(self.float, Float::InlineStart | Float::InlineEnd) || matches!(self.clear, Clear::InlineStart | Clear::InlineEnd);
        if (logical && parent.direction == Direction::Rtl) != self.float_rtl {
            self.float_rtl = !self.float_rtl;
        }
    }

    /// The physical side of the float: the direction of the parent gives the side of `inline-start`.
    pub fn float_side(&self) -> Float {
        match self.float {
            Float::InlineStart | Float::InlineEnd if (self.float == Float::InlineEnd) != self.float_rtl => Float::Right,
            Float::InlineStart | Float::InlineEnd => Float::Left,
            side => side,
        }
    }

    /// The physical sides of `clear`.
    pub fn clear_side(&self) -> Clear {
        match self.clear {
            Clear::InlineStart | Clear::InlineEnd if (self.clear == Clear::InlineEnd) != self.float_rtl => Clear::Right,
            Clear::InlineStart | Clear::InlineEnd => Clear::Left,
            side => side,
        }
    }

    /// True if the style asks for a transition or for an animation: a transition with a time, or the name of an
    /// animation. The cascade gives only such an element to `crate::animate`.
    pub fn has_effects(&self) -> bool {
        self.animation_name.0.iter().any(|n| n.is_some())
            || self.transition_duration.0.iter().any(|d| *d > 0.0)
            || self.transition_delay.0.iter().any(|d| *d > 0.0)
    }

    /// True if the style asks for a transition with a time.
    pub fn has_transitions(&self) -> bool {
        self.transition_duration.0.iter().any(|d| *d > 0.0) || self.transition_delay.0.iter().any(|d| *d > 0.0)
    }

    /// `flex-wrap`. An old flexible box has one line.
    pub(crate) fn wrap(&self) -> FlexWrap {
        if self.legacy_box { FlexWrap::Nowrap } else { self.flex_wrap }
    }

    /// The flex factors and the order of an item of the flex container `container`. The items of an old flexible box
    /// (`display: -webkit-box`) have properties of their own.
    pub(crate) fn flex_in(&self, container: &ComputedStyle) -> (f32, f32, i32) {
        if container.legacy_box {
            return (self.webkit_box_flex, self.webkit_box_flex, self.webkit_box_ordinal_group);
        }
        (self.flex_grow, self.flex_shrink, self.order)
    }

    /// True if the box makes a stacking context.
    pub fn is_stacking_context(&self) -> bool {
        self.stacks(false)
    }

    /// `is_stacking_context` for a box. `inline` is true for an inline box: a transform has no effect on it.
    pub(crate) fn stacks(&self, inline: bool) -> bool {
        (self.is_positioned() && self.z_index.is_some())
            || self.opacity < 1.0
            || self.clip_path.is_some()
            || ((self.has_transform() || self.makes_space() || (self.in_space && self.backface_visibility == BackfaceVisibility::Hidden)) && !inline)
            || self.position == Position::Fixed
            || self.has_filter()
            || self.mix_blend_mode != crate::paint::BlendMode::Normal
            || self.isolation == Isolation::Isolate
            || self.has_mask()
            || self.box_reflect.is_some()
            || self.containment(inline).has(Contain::LAYOUT | Contain::PAINT)
            || self.will_change.has(WillChange::STACKS)
            || (self.will_change.has(WillChange::FIXED) && !inline)
    }

    /// True if a layer of `mask-image` is not `none`, or if the box has a `-webkit-mask-box-image`.
    pub fn has_mask(&self) -> bool {
        self.mask_box.source != BgImage::None || self.mask_image.0.iter().any(|i| !matches!(i, BgImage::None))
    }

    /// True if a box with this style is the containing block of its descendants with `position: absolute` and
    /// `fixed` that no box between them contains. `root` is true for the box of the root element: a filter of the
    /// root element does not make a containing block, and a transform does (CSS Transforms 1, section 2).
    /// `inline` is true for an inline box: a transform has no effect on it.
    pub(crate) fn contains_fixed(&self, root: bool, inline: bool) -> bool {
        ((self.has_transform() || self.makes_space() || self.will_change.has(WillChange::FIXED)) && !inline)
            || (self.has_filter() && !root)
            || self.containment(inline).has(Contain::LAYOUT | Contain::PAINT)
    }

    /// True if a box with this style is the containing block of its descendants with `position: absolute`.
    pub(crate) fn contains_absolute(&self, root: bool, inline: bool) -> bool {
        self.is_positioned() || self.will_change.has(WillChange::ABSOLUTE) || self.contains_fixed(root, inline)
    }

    /// True if `filter` or `backdrop-filter` is not `none`. Such a box is the containing block of its
    /// descendants with `position: absolute` and `fixed`, unless it is the root element (Filter Effects 1,
    /// section 6; Filter Effects 2, section 2).
    pub fn has_filter(&self) -> bool {
        !self.filter.is_empty() || !self.backdrop_filter.is_empty()
    }
}

#[cfg(test)]
mod size_tests {
    use super::*;

    #[test]
    fn a_style_is_small() {
        use std::mem::size_of;
        // Each element, each text box, and each anonymous box makes a style. A new property that most elements do not
        // set goes into a group (`InheritedStyle`, `RareStyle`, `RarerStyle`): it costs nothing there.
        // 8 of the bytes are the count of the style for the layout limit (`Counted`).
        assert!(size_of::<ComputedStyle>() <= 872, "{}", size_of::<ComputedStyle>());
        assert!(size_of::<InheritedStyle>() <= 320, "{}", size_of::<InheritedStyle>());
        assert!(size_of::<RareStyle>() <= 576, "{}", size_of::<RareStyle>());
    }

    /// Each property with a bit is in the list of `same_drawing`.
    #[test]
    fn each_property_of_a_drawing_has_a_comparison() {
        let s = ComputedStyle::initial();
        let bits = Prop::ALL.iter().fold(0, |bits, p| bits | p.drawing_bit());
        assert_eq!((bits, s.same_drawing(&s, bits)), (u32::MAX, u32::MAX));
    }

    #[test]
    fn a_child_shares_the_groups() {
        let mut parent = ComputedStyle::initial();
        parent.inherited.accent_color = Some(CssColor::Current);
        parent.order = 1;
        let child = ComputedStyle::inherit(&parent);
        // The inherited group is the one of the parent, and the other groups are the ones of the initial values.
        assert!(Rc::ptr_eq(&child.inherited.0, &parent.inherited.0));
        assert!(Rc::ptr_eq(&child.rare.0, &ComputedStyle::initial().rare.0));
        // A change makes a copy of one group, and not of the group below it.
        let mut changed = child.clone();
        changed.order = 2;
        assert!(!Rc::ptr_eq(&changed.rare.0, &child.rare.0) && Rc::ptr_eq(&changed.rarer.0, &child.rarer.0));
        assert_eq!(child.order, 0);
    }
}
