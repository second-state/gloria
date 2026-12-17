//! The properties: the table of longhands, the parsers of their values, and the expansion of shorthands.

use super::color::Interpolation;
use super::grid;
use super::values::*;
use super::vars::VarText;
use crate::shape::{Form, ShapeBox};
use crate::style::*;
use cssparser::{Parser, ParserInput, Token};
use std::rc::Rc;

/// A specified value of a longhand.
#[derive(Clone, Debug, PartialEq)]
pub enum Sv {
    /// The tags of `font-feature-settings` and `font-variation-settings`.
    Tags(Vec<([u8; 4], f32)>),
    Kw(String),
    InitialLetter(InitialLetter),
    Alternates(Rc<AlternateNames>),
    Len(Len),
    Num(f32),
    /// `fit-content(<length-percentage>)` of a size property.
    FitContent(Len),
    /// `calc-size()` of `width` and `height`.
    CalcSize(Box<CalcSizeSv>),
    Color(CssColor),
    Families(Vec<String>),
    Image(BgImage),
    Pair(Len, Len),
    /// `transform-origin`.
    Origin([Len; 3]),
    SizePair(Box<Sv>, Box<Sv>),
    Shadows(Vec<ShadowSv>),
    /// The values for the gaps of a container. A single value is not in a list.
    GapList(Vec<(Times, Vec<Sv>)>),
    /// `-webkit-box-reflect`: the side, the distance, and the five values of the image.
    Reflect(String, Len, Box<[Sv; 5]>),
    Shape(ShapeValue<Len>),
    /// `border-shape`: the outer shape and the inner shape.
    Shapes([ShapeValue<Len>; 2]),
    /// `contain-intrinsic-width` and `contain-intrinsic-height`: `auto`, and a length (`None` is `none`).
    IntrinsicSize(bool, Option<Len>),
    /// `overflow-clip-margin`.
    ClipMargin(BgBox, Len),
    /// `will-change`: the names, in the case of the source. An empty list is `auto`.
    WillChange(Rc<[Rc<str>]>),
    /// `clip`: `auto`, or the four offsets of `rect()`. An offset without a value is `auto`.
    ClipRect(Option<[Option<Len>; 4]>),
    Transform(Vec<TransformOp<Len>>),
    /// A list of filter functions. An empty list is `none`.
    Filters(Vec<FilterFn<Len>>),
    Str(String),
    /// A counter style: the value of `list-style-type`.
    CounterStyle(CounterStyle),
    DecorLines(u8),
    TouchAction(u8),
    Tracks(Rc<TrackList<Len>>),
    AutoTracks(Vec<TrackSize<Len>>),
    Areas(Rc<GridAreas>),
    GridLine(GridLine),
    AutoFlow(GridAutoFlow),
    Content(Vec<ContentItem>),
    Counters(Vec<(String, i32)>),
    /// `container-name`. An empty list is `none`.
    Names(Vec<Rc<str>>),
    Quotes(Vec<(String, String)>),
    /// A property of CSS Anchor Positioning.
    Anchor(AnchorValue),
    Align(Alignment),
    /// `aspect-ratio`: the `auto` keyword, and the width and the height of the ratio.
    Ratio(bool, Option<[f32; 2]>),
    /// `font-style: oblique` with its angle in degrees.
    Oblique(f32),
    /// `background-repeat` of one layer: the modes of the two axes.
    Repeat(RepeatMode, RepeatMode),
    /// The values of a background property for the layers, or the items of a transition or animation property.
    List(Vec<Sv>),
    Easing(Easing),
    /// `offset-path`.
    Motion(Option<Rc<MotionPath>>),
    /// `offset-path` with a route that reads the containing block.
    Route(Rc<(Route<Len>, ShapeBox)>),
    /// `offset-rotate`: true for `auto`, and the angle in degrees.
    OffsetRotate(bool, f32),
}

/// The syntax of one item of a transition or animation property. The value of the property is a list with commas.
#[derive(Clone, Copy)]
pub enum ItemSyn {
    /// A time. The value is `Sv::Num` in milliseconds.
    Time,
    /// A time that is not negative.
    TimeNN,
    /// `auto`, or a time that is not negative.
    Duration,
    Easing,
    /// `all`, `none`, or the name of a property.
    TransitionProperty,
    /// `none`, or the name of an `@keyframes` rule.
    AnimationName,
    /// A number that is not negative, or `infinite`.
    Count,
    Kw(fn(&str) -> bool),
}

/// The syntax of the value of one layer of a background property.
#[derive(Clone, Copy)]
pub enum LayerSyn {
    Image,
    Position,
    /// The position on one axis. True for the vertical axis.
    Axis(bool),
    Size,
    Repeat,
    Box,
    /// A box or `text`.
    Clip,
    Attachment,
    MaskBox,
    /// A box or `no-clip`.
    MaskClip,
    MaskComposite,
    MaskMode,
    Blend,
}

/// The value of a declaration of a longhand.
#[derive(Clone, Debug, PartialEq)]
pub enum PValue {
    Value(Sv),
    Inherit,
    Initial,
    Unset,
    /// `revert`: the cascade rolls back to the origin before the origin of the declaration.
    Revert,
    /// `revert-layer`: the cascade rolls back to the cascade layer before the layer of the declaration.
    RevertLayer,
}

/// One declaration after the expansion of shorthands.
#[derive(Clone, Debug, PartialEq)]
pub enum Decl {
    Longhand(Prop, PValue),
    /// A custom property: the name with `--` and the text of the value.
    Custom(Rc<str>, VarText),
    /// The shorthand `all`: one CSS-wide keyword for each longhand but `direction` and `unicode-bidi`. It is one
    /// declaration and not a list of longhands: the cascade reads what it means for the full list (`Cx::apply_all`).
    All(PValue),
    /// A declaration that contains `var()`: the name of the property (a longhand or a shorthand), the text, and
    /// the URL of the style sheet. A relative URL in the result is relative to the sheet of this declaration, also
    /// if it comes from a custom property of another sheet: a custom property is only text.
    WithVar(String, VarText, Option<Rc<str>>),
}

impl Sv {
    /// Makes the URLs of the images absolute with the URL of the style sheet. A URL that is only a fragment names
    /// an element of the document.
    pub fn resolve_urls(&mut self, base: &str) {
        let resolve = |url: &mut String| {
            if !url.is_empty() && !url.starts_with('#') && !url.starts_with("data:") {
                *url = crate::navigate::resolve(base, url);
            }
        };
        match self {
            Sv::Image(image) => resolve_image(image, &resolve),
            // The items of a list are values of one layer: they have no list in them.
            Sv::List(items) => items.iter_mut().for_each(|v| if let Sv::Image(image) = v { resolve_image(image, &resolve) }),
            Sv::Content(items) => items.iter_mut().for_each(|v| if let ContentItem::Image(url) = v { resolve(url) }),
            Sv::Shape(Some(shape)) if matches!(shape.form, Form::Image(_)) => {
                let area = shape.area;
                if let Form::Image(image) = &shape.form {
                    let mut image = image.clone();
                    resolve_image(&mut image, &resolve);
                    *shape = Rc::new(crate::shape::Shape { form: Form::Image(image), area });
                }
            }
            _ => {}
        }
    }

    /// Gives each URL of an image.
    pub(crate) fn image_urls(&self, f: &mut dyn FnMut(&str)) {
        let mut image = |image: &BgImage| match image {
            BgImage::Url(url) => f(url),
            BgImage::Set(set) => set.options.iter().for_each(|o| if let BgImage::Url(url) = &o.image { f(url) }),
            BgImage::None | BgImage::Gradient(_) => {}
        };
        match self {
            Sv::Image(i) => image(i),
            Sv::List(items) => items.iter().for_each(|v| if let Sv::Image(i) = v { image(i) }),
            Sv::Content(items) => items.iter().for_each(|v| if let ContentItem::Image(url) = v { f(url) }),
            Sv::Shape(Some(shape)) => {
                if let Form::Image(i) = &shape.form {
                    image(i);
                }
            }
            _ => {}
        }
    }
}

fn resolve_image(image: &mut BgImage, resolve: &dyn Fn(&mut String)) {
    match image {
        BgImage::Url(url) => resolve(url),
        // The options have no set in them.
        BgImage::Set(set) => Rc::make_mut(set).options.iter_mut().for_each(|o| if let BgImage::Url(url) = &mut o.image { resolve(url) }),
        BgImage::None | BgImage::Gradient(_) => {}
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Declaration {
    pub decl: Decl,
    pub important: bool,
    /// The name is a flow-relative name (`margin-inline-start`, `block-size`). The parser gives the longhands
    /// for `writing-mode: horizontal-tb` and `direction: ltr`; the cascade puts the longhand of the physical
    /// side in its place for the writing mode and the direction of the element (`Prop::physical`).
    pub logical: bool,
}

/// True for the flow-relative names of properties: the longhands depend on `writing-mode` and on `direction`.
pub fn is_logical(name: &str) -> bool {
    let name = flow_alias(name).unwrap_or(name);
    name.contains("inline")
        || name.contains("block")
        || matches!(
            name,
            "border-start-start-radius"
                | "border-start-end-radius"
                | "border-end-start-radius"
                | "border-end-end-radius"
                | "corner-start-start-shape"
                | "corner-start-end-shape"
                | "corner-end-start-shape"
                | "corner-end-end-shape"
        )
}

/// The standard name of a flow-relative property with the prefix `-webkit-`.
fn flow_alias(name: &str) -> Option<&'static str> {
    Some(match name.strip_prefix("-webkit-")? {
        "margin-start" => "margin-inline-start",
        "margin-end" => "margin-inline-end",
        "margin-before" => "margin-block-start",
        "margin-after" => "margin-block-end",
        "padding-start" => "padding-inline-start",
        "padding-end" => "padding-inline-end",
        "padding-before" => "padding-block-start",
        "padding-after" => "padding-block-end",
        "logical-width" => "inline-size",
        "logical-height" => "block-size",
        "min-logical-width" => "min-inline-size",
        "min-logical-height" => "min-block-size",
        "max-logical-width" => "max-inline-size",
        "max-logical-height" => "max-block-size",
        "border-start" => "border-inline-start",
        "border-end" => "border-inline-end",
        "border-before" => "border-block-start",
        "border-after" => "border-block-end",
        "border-start-width" => "border-inline-start-width",
        "border-end-width" => "border-inline-end-width",
        "border-before-width" => "border-block-start-width",
        "border-after-width" => "border-block-end-width",
        "border-start-style" => "border-inline-start-style",
        "border-end-style" => "border-inline-end-style",
        "border-before-style" => "border-block-start-style",
        "border-after-style" => "border-block-end-style",
        "border-start-color" => "border-inline-start-color",
        "border-end-color" => "border-inline-end-color",
        "border-before-color" => "border-block-start-color",
        "border-after-color" => "border-block-end-color",
        _ => return None,
    })
}

/// The syntax of one value of a list for the gaps of a container.
#[derive(Clone, Copy)]
pub enum RuleSyn {
    Width,
    Style,
    Color,
}

impl RuleSyn {
    pub(super) fn value(self) -> Syn {
        match self {
            RuleSyn::Width => Syn::BorderWidth,
            RuleSyn::Style => Prop::BorderTopStyle.syntax(),
            RuleSyn::Color => Syn::Color,
        }
    }
}

/// The syntax of the value of a longhand.
#[derive(Clone, Copy)]
pub enum Syn {
    Kw(fn(&str) -> bool),
    Len,
    Lp,
    LpNN,
    Size,
    /// The syntax of `SizeLimit`, and `calc-size()`: `width`, `height`, and their minimums.
    BoxSize,
    /// `BoxSize` without `auto` as a basis: the maximums.
    SizeMax,
    /// The syntax of `Size`, and `calc-size()`: `flex-basis`.
    Basis,
    /// The syntax of `Size`, and `anchor-size()`: the limits of `width` and `height`.
    SizeLimit,
    /// `auto` or a length, and `anchor-size()`.
    Margin,
    /// The syntax of `Margin`, and `anchor()`.
    Inset,
    /// A property of CSS Box Alignment.
    Align(AlignUse),
    /// A property of CSS Anchor Positioning.
    Anchor(AnchorSyn),
    Color,
    /// The value of `color-scheme`.
    ColorScheme,
    /// `auto` or a color.
    AutoColor,
    NumNN,
    /// A number or a percentage.
    Alpha,
    Int,
    /// `-webkit-text-stroke-width`: the keywords are parts of the font size.
    StrokeWidth,
    /// An integer of one or more.
    IntFrom1,
    ZIndex,
    LineHeight,
    Families,
    FontSize,
    FontWeight,
    FontStyle,
    Display,
    /// `cursor`: images with commas, and a keyword.
    Cursor,
    BorderWidth,
    Spacing,
    Image,
    /// A list with one value for each background layer.
    Layers(LayerSyn),
    Position2,
    BgSize,
    /// `border-image-slice`: one to four numbers or percentages, and `fill`.
    BorderSlice,
    /// `border-image-width` (true) and `border-image-outset` (false): one to four values.
    BorderEdges(bool),
    /// `border-image-repeat`: one or two keywords.
    BorderRepeat,
    Radius,
    /// One length of `border-spacing`.
    Spacing1,
    /// One axis of `transform-origin` or of `perspective-origin`. True for the vertical one.
    OriginAxis(bool),
    Shadows,
    /// `text-shadow`: shadows without a spread and without `inset`.
    TextShadows,
    /// A basic shape. True for `shape-outside`.
    Shape(bool),
    /// `d`: `none`, or `path()` with one string.
    PathData,
    /// `offset-path`: the syntax of `d`.
    OffsetPath,
    OffsetRotate,
    /// A value for each gap of a container (CSS Gap Decorations 1): one value, or a list with commas and `repeat()`.
    Rule(RuleSyn),
    /// `overlap-join`, or a length with a percentage.
    RuleInset,
    /// `-webkit-box-reflect`.
    Reflect,
    /// `none | block | [block-start || block-end]`.
    MarginTrim,
    /// `offset-anchor`: `auto`, or a position.
    OffsetAnchor,
    /// `auto`, `normal`, or a position.
    OffsetPosition,
    ClipRect,
    /// `object-view-box`.
    ViewBox,
    /// `<corner-shape-value>`: the parameter of the superellipse.
    Corner,
    BorderShape,
    /// `filter` and `backdrop-filter`: `none` or a list of filter functions.
    Filter,
    Transform,
    /// `transform-origin`: a position, and a length for the third axis that the engine drops.
    Origin,
    Translate,
    Rotate,
    Scale,
    /// `perspective`: a length that is not negative, or `none`.
    Perspective,
    Content,
    VAlign,
    DecorLine,
    /// `text-decoration-thickness`: `auto`, `from-font`, or a length.
    DecorThickness,
    /// `font-variant-alternates`.
    Alternates,
    /// `initial-letter`.
    InitialLetter,
    /// `text-decoration-inset`: `auto`, or one or two lengths.
    DecorInset,
    /// `auto` or a length.
    AutoLp,
    /// `tab-size`: a number or a length that is not negative.
    TabSize,
    /// `text-indent`: a length, `hanging`, and `each-line`.
    Indent,
    /// `auto` or a string.
    AutoString,
    /// `clip`, `ellipsis`, or a string.
    TextOverflow,
    /// `scrollbar-color`: `auto` or two colors.
    TwoColors,
    /// `scrollbar-gutter`.
    Gutter,
    /// `none` or an integer that is 1 or more.
    LineClamp,
    /// One word of the first list alone, or words of the groups in each order, at most one of each group. The value
    /// has the words in the order of the groups.
    Words(&'static [&'static str], &'static [&'static [&'static str]]),
    FontStretch,
    /// `normal`, or a list of OpenType tags with their values: features (true), or axes of a variable font.
    Tags(bool),
    SizeAdjust,
    TouchAction,
    /// `scroll-snap-type`: the keywords, without `proximity`.
    SnapType,
    /// `scroll-snap-align`: the value for the block axis and for the inline axis.
    SnapAlign,
    /// `auto`, or a length with a percentage that is not negative.
    ScrollPadding,
    Contain,
    IntrinsicSize,
    ClipMargin,
    WillChange,
    Zoom,
    /// `ruby-position`: `alternate || [over | under]`.
    RubyPosition,
    /// `text-emphasis-style`.
    Emphasis,
    /// `text-emphasis-position`: `[over | under] && [right | left]?`.
    EmphasisPosition,
    /// `text-box-edge`: `auto | text | [text | cap | ex] [text | alphabetic]`.
    BoxEdge,
    /// `hanging-punctuation`: `none | [first || [force-end | allow-end] || last]`.
    Hanging,
    /// `text-underline-position`: `auto | [under || [left | right]]`.
    UnderlinePosition,
    Gap,
    /// `column-count`: `auto` or an integer that is 1 or more.
    ColumnCount,
    /// An integer that is 1 or more.
    Lines,
    /// `column-width`: `auto` or a length that is not negative.
    ColumnWidth,
    Tracks,
    AutoTracks,
    Areas,
    GridLine,
    AutoFlow,
    ListType,
    /// A list of counters. The number is the value of a counter without a number.
    Counters(i32),
    /// `container-name`: `none`, or the names of a container.
    ContainerNames,
    Quotes,
    Ratio,
    /// A list with commas of items of a transition or animation property.
    Items(ItemSyn),
    /// A presentation property of SVG with this name. The value is the text of the declaration.
    Svg(&'static str),
}

macro_rules! kw {
    ($t:ident) => {
        Syn::Kw(|s| $t::from_kw(s).is_some())
    };
}

macro_rules! properties {
    // `field[0]` is one part of a value that another longhand has in full.
    ($( $var:ident, $name:literal, $($field:ident).+ $([$part:literal])?, $inh:literal, $syn:expr; )*) => {
        /// A longhand property.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Prop { $($var),* }

        impl Prop {
            pub const ALL: &'static [Prop] = &[$(Prop::$var),*];

            /// The physical longhand of a flow-relative longhand. `self` is the longhand that the name has
            /// for `horizontal-tb` and `ltr`.
            pub fn physical(self, mode: crate::writing::Mode, direction: crate::style::Direction) -> Prop {
                use crate::writing::physical_side;
                for sides in [MARGIN, PADDING, INSET, BORDER_WIDTH, BORDER_STYLE, BORDER_COLOR, SCROLL_PADDING, SCROLL_MARGIN] {
                    if let Some(i) = sides.iter().position(|p| *p == self) {
                        return sides[physical_side(mode, direction, i)];
                    }
                }
                for corners in [RADIUS, CORNER_SHAPE] {
                    let Some(i) = corners.iter().position(|p| *p == self) else { continue };
                    // The corners in the order of `RADIUS`: the block side and the inline side of each.
                    const CORNERS: [(usize, usize); 4] = [(0, 3), (0, 1), (2, 1), (2, 3)];
                    let (b, i) = (physical_side(mode, direction, CORNERS[i].0), physical_side(mode, direction, CORNERS[i].1));
                    let at = CORNERS.iter().position(|c| (c.0 == b && c.1 == i) || (c.0 == i && c.1 == b));
                    return corners[at.unwrap_or(0)];
                }
                if !mode.is_vertical() {
                    return self;
                }
                match self {
                    Prop::Width => Prop::Height,
                    Prop::Height => Prop::Width,
                    Prop::MinWidth => Prop::MinHeight,
                    Prop::MinHeight => Prop::MinWidth,
                    Prop::MaxWidth => Prop::MaxHeight,
                    Prop::MaxHeight => Prop::MaxWidth,
                    Prop::OverflowX => Prop::OverflowY,
                    Prop::OverflowY => Prop::OverflowX,
                    Prop::OverscrollBehaviorX => Prop::OverscrollBehaviorY,
                    Prop::ContainIntrinsicWidth => Prop::ContainIntrinsicHeight,
                    Prop::ContainIntrinsicHeight => Prop::ContainIntrinsicWidth,
                    Prop::OverscrollBehaviorY => Prop::OverscrollBehaviorX,
                    other => other,
                }
            }

            pub fn from_name(name: &str) -> Option<Prop> {
                match name { $($name => Some(Prop::$var),)* _ => None }
            }
            pub fn name(self) -> &'static str {
                match self { $(Prop::$var => $name,)* }
            }
            pub fn inherited(self) -> bool {
                match self { $(Prop::$var => $inh,)* }
            }
            pub fn syntax(self) -> Syn {
                match self { $(Prop::$var => $syn,)* }
            }
            /// True if the two styles have the same value of this property.
            pub fn same(self, a: &ComputedStyle, b: &ComputedStyle) -> bool {
                match self { $(Prop::$var => a.$($field).+ $([$part])? == b.$($field).+ $([$part])?,)* }
            }
            /// Copies the value of this property from one style to another. A style keeps its shared groups
            /// (`crate::style::Shared`) if it has the value.
            #[allow(clippy::clone_on_copy)]
            pub fn copy(self, to: &mut ComputedStyle, from: &ComputedStyle) {
                match self { $(Prop::$var => if to.$($field).+ $([$part])? != from.$($field).+ $([$part])? { to.$($field).+ $([$part])? = from.$($field).+ $([$part])?.clone(); },)* }
            }
            /// Computes the value and puts it into the style. A value of the wrong type changes nothing.
            /// A shorthand sets most of its longhands to their initial values: the style keeps its shared groups
            /// (`crate::style::Shared`) if it has the value.
            pub fn apply(self, style: &mut ComputedStyle, sv: &Sv, ctx: &Ctx) {
                match self {
                    $(Prop::$var => if let Some(v) = FromSv::from_sv(sv, ctx) { if style.$($field).+ $([$part])? != v { style.$($field).+ $([$part])? = v; } },)*
                }
            }
        }
    };
}

impl Prop {
    /// True for a name that sets one part of another property. A computed style does not have it, and it has no effects.
    pub(crate) fn is_part(self) -> bool {
        matches!(self, Prop::TransformOriginX | Prop::TransformOriginY | Prop::TransformOriginZ | Prop::PerspectiveOriginX | Prop::PerspectiveOriginY)
    }

    /// The bit of an inherited property of a drawing in `ComputedStyle::declared`. The font properties of the group
    /// `inherited.font` have one bit, and the properties of no drawing have 0.
    #[rustfmt::skip]
    pub(crate) const fn drawing_bit(self) -> u32 {
        match self {
            Prop::Fill => 1 << 0, Prop::Stroke => 1 << 1, Prop::FillOpacity => 1 << 2,
            Prop::StrokeOpacity => 1 << 3, Prop::StrokeWidth => 1 << 4, Prop::StrokeLinecap => 1 << 5,
            Prop::StrokeLinejoin => 1 << 6, Prop::StrokeMiterlimit => 1 << 7, Prop::StrokeDasharray => 1 << 8,
            Prop::StrokeDashoffset => 1 << 9, Prop::FillRule => 1 << 10, Prop::ClipRule => 1 << 11,
            Prop::TextAnchor => 1 << 12, Prop::DominantBaseline => 1 << 13, Prop::MarkerStart => 1 << 14,
            Prop::MarkerMid => 1 << 15, Prop::MarkerEnd => 1 << 16, Prop::PaintOrder => 1 << 17,
            Prop::ColorInterpolationFilters | Prop::ColorInterpolation => 1 << 18, Prop::ShapeRendering => 1 << 19, Prop::Color => 1 << 20,
            Prop::Visibility => 1 << 21, Prop::PointerEvents => 1 << 22, Prop::FontSize => 1 << 23,
            Prop::FontFamily => 1 << 24, Prop::FontWeight => 1 << 25, Prop::FontStyle => 1 << 26,
            Prop::LetterSpacing => 1 << 27, Prop::WordSpacing => 1 << 28, Prop::Direction => 1 << 29,
            Prop::WhiteSpaceCollapse => 1 << 30,
            Prop::FontStretch | Prop::FontVariantLigatures | Prop::FontVariantCaps | Prop::FontVariantAlternates | Prop::FontVariantNumeric | Prop::FontVariantEastAsian | Prop::FontVariantPosition
            | Prop::FontKerning | Prop::FontFeatureSettings | Prop::FontVariationSettings | Prop::FontOpticalSizing | Prop::FontSizeAdjust | Prop::FontSynthesisWeight | Prop::FontSynthesisStyle
            | Prop::FontSynthesisSmallCaps => 1 << 31,
            _ => 0,
        }
    }
}

properties! {
    Display, "display", display, false, Syn::Display;
    Position, "position", position, false, kw!(Position);
    Float, "float", float, false, kw!(Float);
    Clear, "clear", clear, false, kw!(Clear);
    BoxSizing, "box-sizing", box_sizing, false, kw!(BoxSizing);
    Top, "top", top, false, Syn::Inset;
    Right, "right", right, false, Syn::Inset;
    Bottom, "bottom", bottom, false, Syn::Inset;
    Left, "left", left, false, Syn::Inset;
    Width, "width", width, false, Syn::BoxSize;
    Height, "height", height, false, Syn::BoxSize;
    MinWidth, "min-width", min_width, false, Syn::BoxSize;
    MinHeight, "min-height", min_height, false, Syn::BoxSize;
    MaxWidth, "max-width", max_width, false, Syn::SizeMax;
    MaxHeight, "max-height", max_height, false, Syn::SizeMax;
    MarginTop, "margin-top", margin_top, false, Syn::Margin;
    MarginRight, "margin-right", margin_right, false, Syn::Margin;
    MarginBottom, "margin-bottom", margin_bottom, false, Syn::Margin;
    MarginLeft, "margin-left", margin_left, false, Syn::Margin;
    PaddingTop, "padding-top", padding_top, false, Syn::LpNN;
    PaddingRight, "padding-right", padding_right, false, Syn::LpNN;
    PaddingBottom, "padding-bottom", padding_bottom, false, Syn::LpNN;
    PaddingLeft, "padding-left", padding_left, false, Syn::LpNN;
    BorderTopWidth, "border-top-width", border_top_width, false, Syn::BorderWidth;
    BorderRightWidth, "border-right-width", border_right_width, false, Syn::BorderWidth;
    BorderBottomWidth, "border-bottom-width", border_bottom_width, false, Syn::BorderWidth;
    BorderLeftWidth, "border-left-width", border_left_width, false, Syn::BorderWidth;
    BorderTopStyle, "border-top-style", border_top_style, false, Syn::Kw(|s| border_style_kw(s).is_some());
    BorderRightStyle, "border-right-style", border_right_style, false, Syn::Kw(|s| border_style_kw(s).is_some());
    BorderBottomStyle, "border-bottom-style", border_bottom_style, false, Syn::Kw(|s| border_style_kw(s).is_some());
    BorderLeftStyle, "border-left-style", border_left_style, false, Syn::Kw(|s| border_style_kw(s).is_some());
    BorderTopColor, "border-top-color", border_top_color, false, Syn::Color;
    BorderRightColor, "border-right-color", border_right_color, false, Syn::Color;
    BorderBottomColor, "border-bottom-color", border_bottom_color, false, Syn::Color;
    BorderLeftColor, "border-left-color", border_left_color, false, Syn::Color;
    BorderTopLeftRadius, "border-top-left-radius", border_top_left_radius, false, Syn::Radius;
    BorderTopRightRadius, "border-top-right-radius", border_top_right_radius, false, Syn::Radius;
    BorderBottomRightRadius, "border-bottom-right-radius", border_bottom_right_radius, false, Syn::Radius;
    BorderBottomLeftRadius, "border-bottom-left-radius", border_bottom_left_radius, false, Syn::Radius;
    OverflowX, "overflow-x", overflow_x, false, kw!(Overflow);
    OverflowY, "overflow-y", overflow_y, false, kw!(Overflow);
    ZIndex, "z-index", z_index, false, Syn::ZIndex;
    Opacity, "opacity", opacity, false, Syn::Alpha;
    BackgroundColor, "background-color", background_color, false, Syn::Color;
    BackgroundImage, "background-image", background_image, false, Syn::Layers(LayerSyn::Image);
    BackgroundPositionX, "background-position-x", background_position_x, false, Syn::Layers(LayerSyn::Axis(false));
    BackgroundPositionY, "background-position-y", background_position_y, false, Syn::Layers(LayerSyn::Axis(true));
    BackgroundSize, "background-size", background_size, false, Syn::Layers(LayerSyn::Size);
    BackgroundRepeat, "background-repeat", background_repeat, false, Syn::Layers(LayerSyn::Repeat);
    BackgroundOrigin, "background-origin", background_origin, false, Syn::Layers(LayerSyn::Box);
    BackgroundClip, "background-clip", background_clip, false, Syn::Layers(LayerSyn::Clip);
    BackgroundAttachment, "background-attachment", background_attachment, false, Syn::Layers(LayerSyn::Attachment);
    BorderImageSource, "border-image-source", border_image_source, false, Syn::Image;
    BorderImageSlice, "border-image-slice", border_image_slice, false, Syn::BorderSlice;
    BorderImageWidth, "border-image-width", border_image_width, false, Syn::BorderEdges(true);
    BorderImageOutset, "border-image-outset", border_image_outset, false, Syn::BorderEdges(false);
    BorderImageRepeat, "border-image-repeat", border_image_repeat, false, Syn::BorderRepeat;
    BackgroundBlendMode, "background-blend-mode", background_blend_mode, false, Syn::Layers(LayerSyn::Blend);
    MaskImage, "mask-image", mask_image, false, Syn::Layers(LayerSyn::Image);
    MaskPositionX, "-webkit-mask-position-x", mask_position_x, false, Syn::Layers(LayerSyn::Axis(false));
    MaskPositionY, "-webkit-mask-position-y", mask_position_y, false, Syn::Layers(LayerSyn::Axis(true));
    MaskSize, "mask-size", mask_size, false, Syn::Layers(LayerSyn::Size);
    MaskRepeat, "mask-repeat", mask_repeat, false, Syn::Layers(LayerSyn::Repeat);
    MaskOrigin, "mask-origin", mask_origin, false, Syn::Layers(LayerSyn::MaskBox);
    MaskClip, "mask-clip", mask_clip, false, Syn::Layers(LayerSyn::MaskClip);
    MaskComposite, "mask-composite", mask_composite, false, Syn::Layers(LayerSyn::MaskComposite);
    MaskMode, "mask-mode", mask_mode, false, Syn::Layers(LayerSyn::MaskMode);
    TextDecorationLine, "text-decoration-line", text_decoration_line, false, Syn::DecorLine;
    TextDecorationColor, "text-decoration-color", text_decoration_color, false, Syn::Color;
    TextDecorationStyle, "text-decoration-style", text_decoration_style, false, kw!(DecorStyle);
    TextDecorationThickness, "text-decoration-thickness", text_decoration_thickness, false, Syn::DecorThickness;
    TextDecorationInset, "text-decoration-inset", text_decoration_inset, false, Syn::DecorInset;
    TextDecorationSkipInk, "text-decoration-skip-ink", inherited.text.skip_ink, true, kw!(SkipInk);
    TextUnderlineOffset, "text-underline-offset", inherited.text.underline_offset, true, Syn::AutoLp;
    LineClamp, "line-clamp", line_clamp, false, Syn::LineClamp;
    WebkitLineClamp, "-webkit-line-clamp", webkit_line_clamp, false, Syn::LineClamp;
    WebkitBoxAlign, "-webkit-box-align", webkit_box_align, false, kw!(BoxAlign);
    WebkitBoxPack, "-webkit-box-pack", webkit_box_pack, false, kw!(BoxPack);
    WebkitBoxDirection, "-webkit-box-direction", inherited.text.webkit_box_direction, true, kw!(BoxDirection);
    WebkitBoxFlex, "-webkit-box-flex", webkit_box_flex, false, Syn::NumNN;
    WebkitBoxOrdinalGroup, "-webkit-box-ordinal-group", webkit_box_ordinal_group, false, Syn::IntFrom1;
    WebkitBoxOrient, "-webkit-box-orient", webkit_box_orient, false, kw!(BoxOrient);
    VerticalAlign, "vertical-align", vertical_align, false, Syn::VAlign;
    InitialLetter, "initial-letter", initial_letter, false, Syn::InitialLetter;
    BaselineSource, "baseline-source", baseline_source, false, kw!(BaselineSource);
    TextOverflow, "text-overflow", text_overflow, false, Syn::TextOverflow;
    ScrollbarWidth, "scrollbar-width", scrollbar_width, false, kw!(ScrollbarWidth);
    ScrollbarGutter, "scrollbar-gutter", scrollbar_gutter, false, Syn::Gutter;
    ScrollbarColor, "scrollbar-color", inherited.text.scrollbar_color, true, Syn::TwoColors;
    TouchCallout, "-webkit-touch-callout", inherited.text.touch_callout, true, kw!(TouchCallout);
    CaretColor, "caret-color", inherited.text.caret_color, true, Syn::AutoColor;
    CaretAnimation, "caret-animation", inherited.text.caret_animation, true, kw!(CaretAnimation);
    CaretShape, "caret-shape", inherited.text.caret_shape, true, kw!(CaretShape);
    UserModify, "-webkit-user-modify", inherited.text.user_modify, true, Syn::Kw(|s| !s.contains(' ') && UserModify::from_kw(s).is_some());
    Overlay, "overlay", overlay, false, kw!(Overlay);
    Resize, "resize", resize, false, kw!(Resize);
    FieldSizing, "field-sizing", field_sizing, false, kw!(FieldSizing);
    FlexDirection, "flex-direction", flex_direction, false, kw!(FlexDirection);
    FlexWrap, "flex-wrap", flex_wrap, false, kw!(FlexWrap);
    FlexGrow, "flex-grow", flex_grow, false, Syn::NumNN;
    FlexShrink, "flex-shrink", flex_shrink, false, Syn::NumNN;
    FlexBasis, "flex-basis", flex_basis, false, Syn::Basis;
    JustifyContent, "justify-content", justify_content, false, Syn::Align(AlignUse::Content { inline: true });
    AlignItems, "align-items", align_items, false, Syn::Align(AlignUse::Items { inline: false });
    AlignSelf, "align-self", align_self, false, Syn::Align(AlignUse::Own { inline: false });
    AlignContent, "align-content", align_content, false, Syn::Align(AlignUse::Content { inline: false });
    RowGap, "row-gap", row_gap, false, Syn::Gap;
    ColumnGap, "column-gap", column_gap, false, Syn::Gap;
    ColumnCount, "column-count", column_count, false, Syn::ColumnCount;
    ColumnWidth, "column-width", column_width, false, Syn::ColumnWidth;
    ColumnRuleWidth, "column-rule-width", rules.column.width, false, Syn::Rule(RuleSyn::Width);
    ColumnRuleStyle, "column-rule-style", rules.column.style, false, Syn::Rule(RuleSyn::Style);
    ColumnRuleColor, "column-rule-color", rules.column.color, false, Syn::Rule(RuleSyn::Color);
    ColumnRuleBreak, "column-rule-break", rules.column.breaks, false, kw!(RuleBreak);
    ColumnRuleVisibilityItems, "column-rule-visibility-items", rules.column.items, false, kw!(RuleItems);
    ColumnRuleInsetCapStart, "column-rule-inset-cap-start", rules.column.cap_start, false, Syn::RuleInset;
    ColumnRuleInsetCapEnd, "column-rule-inset-cap-end", rules.column.cap_end, false, Syn::RuleInset;
    ColumnRuleInsetJunctionStart, "column-rule-inset-junction-start", rules.column.junction_start, false, Syn::RuleInset;
    ColumnRuleInsetJunctionEnd, "column-rule-inset-junction-end", rules.column.junction_end, false, Syn::RuleInset;
    RowRuleWidth, "row-rule-width", rules.row.width, false, Syn::Rule(RuleSyn::Width);
    RowRuleStyle, "row-rule-style", rules.row.style, false, Syn::Rule(RuleSyn::Style);
    RowRuleColor, "row-rule-color", rules.row.color, false, Syn::Rule(RuleSyn::Color);
    RowRuleBreak, "row-rule-break", rules.row.breaks, false, kw!(RuleBreak);
    RowRuleVisibilityItems, "row-rule-visibility-items", rules.row.items, false, kw!(RuleItems);
    RowRuleInsetCapStart, "row-rule-inset-cap-start", rules.row.cap_start, false, Syn::RuleInset;
    RowRuleInsetCapEnd, "row-rule-inset-cap-end", rules.row.cap_end, false, Syn::RuleInset;
    RowRuleInsetJunctionStart, "row-rule-inset-junction-start", rules.row.junction_start, false, Syn::RuleInset;
    RowRuleInsetJunctionEnd, "row-rule-inset-junction-end", rules.row.junction_end, false, Syn::RuleInset;
    RuleOverlap, "rule-overlap", rules.overlap, false, kw!(RuleOverlap);
    ColumnHeight, "column-height", column_height, false, Syn::ColumnWidth;
    ColumnWrap, "column-wrap", column_wrap, false, kw!(ColumnWrap);
    MarginTrim, "margin-trim", margin_trim, false, Syn::MarginTrim;
    WebkitMaskBoxImageSource, "-webkit-mask-box-image-source", mask_box.source, false, Syn::Image;
    WebkitMaskBoxImageSlice, "-webkit-mask-box-image-slice", mask_box.slice, false, Syn::BorderSlice;
    WebkitMaskBoxImageWidth, "-webkit-mask-box-image-width", mask_box.width, false, Syn::BorderEdges(true);
    WebkitMaskBoxImageOutset, "-webkit-mask-box-image-outset", mask_box.outset, false, Syn::BorderEdges(false);
    WebkitMaskBoxImageRepeat, "-webkit-mask-box-image-repeat", mask_box.repeat, false, Syn::BorderRepeat;
    WebkitBoxReflect, "-webkit-box-reflect", box_reflect, false, Syn::Reflect;
    ColumnSpan, "column-span", column_span, false, kw!(ColumnSpan);
    ColumnFill, "column-fill", column_fill, false, kw!(ColumnFill);
    BreakBefore, "break-before", break_before, false, kw!(BreakBetween);
    BreakAfter, "break-after", break_after, false, kw!(BreakBetween);
    BreakInside, "break-inside", break_inside, false, kw!(BreakInside);
    Orphans, "orphans", inherited.text.orphans, true, Syn::Lines;
    Widows, "widows", inherited.text.widows, true, Syn::Lines;
    Order, "order", order, false, Syn::Int;
    ReadingFlow, "reading-flow", reading_flow, false, kw!(ReadingFlow);
    ReadingOrder, "reading-order", reading_order, false, Syn::Int;
    JustifyItems, "justify-items", justify_items, false, Syn::Align(AlignUse::Items { inline: true });
    JustifySelf, "justify-self", justify_self, false, Syn::Align(AlignUse::Own { inline: true });
    GridTemplateColumns, "grid-template-columns", grid_template_columns, false, Syn::Tracks;
    GridTemplateRows, "grid-template-rows", grid_template_rows, false, Syn::Tracks;
    GridTemplateAreas, "grid-template-areas", grid_template_areas, false, Syn::Areas;
    GridAutoColumns, "grid-auto-columns", grid_auto_columns, false, Syn::AutoTracks;
    GridAutoRows, "grid-auto-rows", grid_auto_rows, false, Syn::AutoTracks;
    GridAutoFlow, "grid-auto-flow", grid_auto_flow, false, Syn::AutoFlow;
    GridRowStart, "grid-row-start", grid_row_start, false, Syn::GridLine;
    GridRowEnd, "grid-row-end", grid_row_end, false, Syn::GridLine;
    GridColumnStart, "grid-column-start", grid_column_start, false, Syn::GridLine;
    GridColumnEnd, "grid-column-end", grid_column_end, false, Syn::GridLine;
    TableLayout, "table-layout", table_layout, false, kw!(TableLayout);
    OutlineWidth, "outline-width", outline_width, false, Syn::BorderWidth;
    OutlineStyle, "outline-style", outline_style, false, Syn::Kw(|s| s == "auto" || (s != "hidden" && border_style_kw(s).is_some()));
    OutlineColor, "outline-color", outline_color, false, Syn::Color;
    OutlineOffset, "outline-offset", outline_offset, false, Syn::Len;
    BoxShadow, "box-shadow", box_shadow, false, Syn::Shadows;
    TextShadow, "text-shadow", text_shadow, true, Syn::TextShadows;
    ClipPath, "clip-path", clip_path, false, Syn::Shape(false);
    ShapeOutside, "shape-outside", shape_outside, false, Syn::Shape(true);
    ShapeMargin, "shape-margin", shape_margin, false, Syn::LpNN;
    ShapeImageThreshold, "shape-image-threshold", shape_image_threshold, false, Syn::Alpha;
    Clip, "clip", clip, false, Syn::ClipRect;
    Filter, "filter", filter, false, Syn::Filter;
    BackdropFilter, "backdrop-filter", backdrop_filter, false, Syn::Filter;
    MixBlendMode, "mix-blend-mode", mix_blend_mode, false, Syn::Kw(|s| crate::paint::BlendMode::from_kw(s).is_some());
    Isolation, "isolation", isolation, false, kw!(Isolation);
    InterpolateSize, "interpolate-size", interpolate_size, true, kw!(InterpolateSize);
    Transform, "transform", transform, false, Syn::Transform;
    TransformOrigin, "transform-origin", transform_origin, false, Syn::Origin;
    TransformOriginX, "-webkit-transform-origin-x", transform_origin[0], false, Syn::OriginAxis(false);
    TransformOriginY, "-webkit-transform-origin-y", transform_origin[1], false, Syn::OriginAxis(true);
    TransformOriginZ, "-webkit-transform-origin-z", transform_origin[2], false, Syn::Len;
    Translate, "translate", translate, false, Syn::Translate;
    Rotate, "rotate", rotate, false, Syn::Rotate;
    Scale, "scale", scale, false, Syn::Scale;
    Perspective, "perspective", perspective, false, Syn::Perspective;
    PerspectiveOrigin, "perspective-origin", perspective_origin, false, Syn::Position2;
    PerspectiveOriginX, "-webkit-perspective-origin-x", perspective_origin[0], false, Syn::OriginAxis(false);
    PerspectiveOriginY, "-webkit-perspective-origin-y", perspective_origin[1], false, Syn::OriginAxis(true);
    OffsetPath, "offset-path", motion.path, false, Syn::OffsetPath;
    OffsetDistance, "offset-distance", motion.distance, false, Syn::Lp;
    OffsetRotate, "offset-rotate", motion.rotate, false, Syn::OffsetRotate;
    OffsetAnchor, "offset-anchor", motion.anchor, false, Syn::OffsetAnchor;
    OffsetPosition, "offset-position", motion.position, false, Syn::OffsetPosition;
    TransformStyle, "transform-style", transform_style, false, kw!(TransformStyle);
    BackfaceVisibility, "backface-visibility", backface_visibility, false, kw!(BackfaceVisibility);
    Content, "content", content, false, Syn::Content;
    CounterReset, "counter-reset", counter_reset, false, Syn::Counters(0);
    CounterIncrement, "counter-increment", counter_increment, false, Syn::Counters(1);
    CounterSet, "counter-set", counter_set, false, Syn::Counters(0);
    ContainerType, "container-type", container_type, false, kw!(ContainerType);
    ContainerName, "container-name", container_name, false, Syn::ContainerNames;
    AnchorName, "anchor-name", anchor.names, false, Syn::Anchor(AnchorSyn::Names);
    AnchorScope, "anchor-scope", anchor.scope, false, Syn::Anchor(AnchorSyn::Scope);
    PositionAnchor, "position-anchor", anchor.anchor, false, Syn::Anchor(AnchorSyn::Anchor);
    PositionArea, "position-area", anchor.area, false, Syn::Anchor(AnchorSyn::Area);
    PositionTryFallbacks, "position-try-fallbacks", anchor.tries, false, Syn::Anchor(AnchorSyn::Tries);
    PositionTryOrder, "position-try-order", anchor.order, false, Syn::Anchor(AnchorSyn::Order);
    PositionVisibility, "position-visibility", anchor.visibility, false, Syn::Anchor(AnchorSyn::Visibility);
    BoxDecorationBreak, "box-decoration-break", box_decoration_break, false, kw!(BoxDecorationBreak);
    ObjectFit, "object-fit", object_fit, false, kw!(ObjectFit);
    ImageRendering, "image-rendering", image_rendering, true, kw!(ImageRendering);
    ImageOrientation, "image-orientation", inherited.image_orientation, true, kw!(ImageOrientation);
    ObjectPosition, "object-position", object_position, false, Syn::Position2;
    ObjectViewBox, "object-view-box", object_view_box, false, Syn::ViewBox;
    CornerTopLeftShape, "corner-top-left-shape", edge.top_left, false, Syn::Corner;
    CornerTopRightShape, "corner-top-right-shape", edge.top_right, false, Syn::Corner;
    CornerBottomRightShape, "corner-bottom-right-shape", edge.bottom_right, false, Syn::Corner;
    CornerBottomLeftShape, "corner-bottom-left-shape", edge.bottom_left, false, Syn::Corner;
    BorderShape, "border-shape", edge.border, false, Syn::BorderShape;
    AspectRatio, "aspect-ratio", aspect_ratio, false, Syn::Ratio;
    TransitionProperty, "transition-property", transition_property, false, Syn::Items(ItemSyn::TransitionProperty);
    TransitionDuration, "transition-duration", transition_duration, false, Syn::Items(ItemSyn::TimeNN);
    TransitionDelay, "transition-delay", transition_delay, false, Syn::Items(ItemSyn::Time);
    TransitionTimingFunction, "transition-timing-function", transition_timing_function, false, Syn::Items(ItemSyn::Easing);
    TransitionBehavior, "transition-behavior", transition_behavior, false, Syn::Items(ItemSyn::Kw(behavior));
    AnimationName, "animation-name", animation_name, false, Syn::Items(ItemSyn::AnimationName);
    AnimationDuration, "animation-duration", animation_duration, false, Syn::Items(ItemSyn::Duration);
    AnimationDelay, "animation-delay", animation_delay, false, Syn::Items(ItemSyn::Time);
    AnimationTimingFunction, "animation-timing-function", animation_timing_function, false, Syn::Items(ItemSyn::Easing);
    AnimationIterationCount, "animation-iteration-count", animation_iteration_count, false, Syn::Items(ItemSyn::Count);
    AnimationDirection, "animation-direction", animation_direction, false, Syn::Items(ItemSyn::Kw(|s| AnimationDirection::from_kw(s).is_some()));
    AnimationFillMode, "animation-fill-mode", animation_fill_mode, false, Syn::Items(ItemSyn::Kw(|s| AnimationFillMode::from_kw(s).is_some()));
    AnimationComposition, "animation-composition", animation_composition, false, Syn::Items(ItemSyn::Kw(|s| AnimationComposition::from_kw(s).is_some()));
    AnimationPlayState, "animation-play-state", animation_play_state, false, Syn::Items(ItemSyn::Kw(|s| AnimationPlayState::from_kw(s).is_some()));
    UnicodeBidi, "unicode-bidi", unicode_bidi, false, kw!(UnicodeBidi);
    Color, "color", color, true, Syn::Color;
    FontFamily, "font-family", font_family, true, Syn::Families;
    FontSize, "font-size", font_size, true, Syn::FontSize;
    FontWeight, "font-weight", font_weight, true, Syn::FontWeight;
    FontStyle, "font-style", font_style, true, Syn::FontStyle;
    FontStretch, "font-stretch", inherited.font.stretch, true, Syn::FontStretch;
    FontVariantLigatures, "font-variant-ligatures", inherited.font.ligatures, true, Syn::Words(&["normal", "none"], LIGATURES);
    FontVariantCaps, "font-variant-caps", inherited.font.caps, true, Syn::Words(&["normal"], CAPS);
    FontVariantAlternates, "font-variant-alternates", inherited.font.alternates, true, Syn::Alternates;
    FontVariantNumeric, "font-variant-numeric", inherited.font.numeric, true, Syn::Words(&["normal"], NUMERIC);
    FontVariantEastAsian, "font-variant-east-asian", inherited.font.east_asian, true, Syn::Words(&["normal"], EAST_ASIAN);
    FontVariantPosition, "font-variant-position", inherited.font.position, true, Syn::Words(&["normal"], &[&["sub", "super"]]);
    FontKerning, "font-kerning", inherited.font.kerning, true, kw!(FontKerning);
    FontFeatureSettings, "font-feature-settings", inherited.font.features, true, Syn::Tags(true);
    FontVariationSettings, "font-variation-settings", inherited.font.variations, true, Syn::Tags(false);
    FontOpticalSizing, "font-optical-sizing", inherited.font.optical_sizing, true, kw!(FontSwitch);
    FontSizeAdjust, "font-size-adjust", inherited.font.size_adjust, true, Syn::SizeAdjust;
    FontSynthesisWeight, "font-synthesis-weight", inherited.font.synthesis_weight, true, kw!(FontSwitch);
    FontSynthesisStyle, "font-synthesis-style", inherited.font.synthesis_style, true, kw!(FontSwitch);
    FontSynthesisSmallCaps, "font-synthesis-small-caps", inherited.font.synthesis_small_caps, true, kw!(FontSwitch);
    LineHeight, "line-height", line_height, true, Syn::LineHeight;
    TextAlign, "text-align", text_align, true, kw!(TextAlign);
    Direction, "direction", direction, true, kw!(Direction);
    WritingMode, "writing-mode", writing_mode, true, kw!(WritingMode);
    TextOrientation, "text-orientation", text_orientation, true, kw!(TextOrientation);
    TextCombineUpright, "text-combine-upright", text_combine_upright, true, kw!(TextCombine);
    RubyPosition, "ruby-position", ruby_position, true, Syn::RubyPosition;
    RubyAlign, "ruby-align", ruby_align, true, kw!(RubyAlign);
    RubyOverhang, "ruby-overhang", inherited.text.ruby_overhang, true, kw!(RubyOverhang);
    TextAutospace, "text-autospace", inherited.text.autospace, true, kw!(TextAutospace);
    TextEmphasisStyle, "text-emphasis-style", inherited.text.emphasis_style, true, Syn::Emphasis;
    TextStrokeWidth, "-webkit-text-stroke-width", inherited.text.stroke_width, true, Syn::StrokeWidth;
    TextStrokeColor, "-webkit-text-stroke-color", inherited.text.stroke_color, true, Syn::Color;
    TextSecurity, "-webkit-text-security", inherited.text.security, true, kw!(TextSecurity);
    UserDrag, "-webkit-user-drag", user_drag, false, kw!(UserDrag);
    TextFillColor, "-webkit-text-fill-color", inherited.text_fill_color, true, Syn::Color;
    TextEmphasisColor, "text-emphasis-color", inherited.text.emphasis_color, true, Syn::Color;
    TextBoxTrim, "text-box-trim", text_box_trim, false, kw!(TextBoxTrim);
    TextBoxEdge, "text-box-edge", inherited.text.box_edge, true, Syn::BoxEdge;
    HangingPunctuation, "hanging-punctuation", inherited.text.hanging, true, Syn::Hanging;
    TextEmphasisPosition, "text-emphasis-position", text_emphasis_position, true, Syn::EmphasisPosition;
    TextUnderlinePosition, "text-underline-position", text_underline_position, true, Syn::UnderlinePosition;
    TextTransform, "text-transform", text_transform, true, Syn::Words(&["none"], &[&["capitalize", "uppercase", "lowercase"], &["full-width"], &["full-size-kana"]]);
    WhiteSpaceCollapse, "white-space-collapse", white_space_collapse, true, kw!(WhiteSpaceCollapse);
    TextWrapMode, "text-wrap-mode", text_wrap_mode, true, kw!(TextWrapMode);
    TextWrapStyle, "text-wrap-style", text_wrap_style, true, kw!(TextWrapStyle);
    LetterSpacing, "letter-spacing", letter_spacing, true, Syn::Spacing;
    WordSpacing, "word-spacing", word_spacing, true, Syn::Spacing;
    TextIndent, "text-indent", inherited.text.indent, true, Syn::Indent;
    TabSize, "tab-size", inherited.text.tab_size, true, Syn::TabSize;
    TextAlignLast, "text-align-last", inherited.text.text_align_last, true, kw!(TextAlignLast);
    TextJustify, "text-justify", inherited.text.text_justify, true, kw!(TextJustify);
    HyphenateCharacter, "hyphenate-character", inherited.text.hyphenate_character, true, Syn::AutoString;
    ListStyleType, "list-style-type", list_style_type, true, Syn::ListType;
    ListStylePosition, "list-style-position", list_style_position, true, kw!(ListStylePosition);
    ListStyleImage, "list-style-image", list_style_image, true, Syn::Image;
    Quotes, "quotes", quotes, true, Syn::Quotes;
    Cursor, "cursor", cursor, true, Syn::Cursor;
    Visibility, "visibility", visibility, true, kw!(Visibility);
    EmptyCells, "empty-cells", inherited.text.empty_cells, true, kw!(EmptyCells);
    BorderCollapse, "border-collapse", border_collapse, true, kw!(BorderCollapse);
    BorderSpacingX, "-webkit-border-horizontal-spacing", border_spacing[0], true, Syn::Spacing1;
    BorderSpacingY, "-webkit-border-vertical-spacing", border_spacing[1], true, Syn::Spacing1;
    CaptionSide, "caption-side", caption_side, true, kw!(CaptionSide);
    WordBreak, "word-break", word_break, true, kw!(WordBreak);
    OverflowWrap, "overflow-wrap", overflow_wrap, true, kw!(OverflowWrap);
    LineBreak, "line-break", line_break, true, kw!(LineBreak);
    Hyphens, "hyphens", hyphens, true, kw!(Hyphens);
    PointerEvents, "pointer-events", pointer_events, true, kw!(PointerEvents);
    AccentColor, "accent-color", inherited.accent_color, true, Syn::AutoColor;
    ColorScheme, "color-scheme", inherited.color_scheme, true, Syn::ColorScheme;
    Appearance, "appearance", appearance, false, kw!(Appearance);
    UserSelect, "user-select", user_select, false, kw!(UserSelect);
    TouchAction, "touch-action", touch_action, false, Syn::TouchAction;
    ScrollBehavior, "scroll-behavior", scroll_behavior, false, kw!(ScrollBehavior);
    OverscrollBehaviorX, "overscroll-behavior-x", overscroll_behavior_x, false, kw!(OverscrollBehavior);
    OverscrollBehaviorY, "overscroll-behavior-y", overscroll_behavior_y, false, kw!(OverscrollBehavior);
    ScrollSnapType, "scroll-snap-type", scroll_snap_type, false, Syn::SnapType;
    ScrollSnapAlign, "scroll-snap-align", scroll_snap_align, false, Syn::SnapAlign;
    ScrollSnapStop, "scroll-snap-stop", scroll_snap_stop, false, kw!(ScrollSnapStop);
    ScrollPaddingTop, "scroll-padding-top", scroll_padding_top, false, Syn::ScrollPadding;
    ScrollPaddingRight, "scroll-padding-right", scroll_padding_right, false, Syn::ScrollPadding;
    ScrollPaddingBottom, "scroll-padding-bottom", scroll_padding_bottom, false, Syn::ScrollPadding;
    ScrollPaddingLeft, "scroll-padding-left", scroll_padding_left, false, Syn::ScrollPadding;
    ScrollMarginTop, "scroll-margin-top", scroll_margin_top, false, Syn::Len;
    ScrollMarginRight, "scroll-margin-right", scroll_margin_right, false, Syn::Len;
    ScrollMarginBottom, "scroll-margin-bottom", scroll_margin_bottom, false, Syn::Len;
    ScrollMarginLeft, "scroll-margin-left", scroll_margin_left, false, Syn::Len;
    Contain, "contain", contain, false, Syn::Contain;
    ContentVisibility, "content-visibility", content_visibility, false, kw!(ContentVisibility);
    ContainIntrinsicWidth, "contain-intrinsic-width", contain_intrinsic_width, false, Syn::IntrinsicSize;
    ContainIntrinsicHeight, "contain-intrinsic-height", contain_intrinsic_height, false, Syn::IntrinsicSize;
    WillChange, "will-change", will_change, false, Syn::WillChange;
    OverflowClipMargin, "overflow-clip-margin", overflow_clip_margin, false, Syn::ClipMargin;
    Zoom, "zoom", zoom, false, Syn::Zoom;
    Fill, "fill", inherited.fill, true, Syn::Svg("fill");
    Stroke, "stroke", inherited.stroke, true, Syn::Svg("stroke");
    FillOpacity, "fill-opacity", inherited.fill_opacity, true, Syn::Svg("fill-opacity");
    StrokeOpacity, "stroke-opacity", inherited.stroke_opacity, true, Syn::Svg("stroke-opacity");
    StrokeWidth, "stroke-width", inherited.stroke_width, true, Syn::Svg("stroke-width");
    StrokeLinecap, "stroke-linecap", inherited.stroke_linecap, true, Syn::Svg("stroke-linecap");
    StrokeLinejoin, "stroke-linejoin", inherited.stroke_linejoin, true, Syn::Svg("stroke-linejoin");
    StrokeMiterlimit, "stroke-miterlimit", inherited.stroke_miterlimit, true, Syn::Svg("stroke-miterlimit");
    StrokeDasharray, "stroke-dasharray", inherited.stroke_dasharray, true, Syn::Svg("stroke-dasharray");
    StrokeDashoffset, "stroke-dashoffset", inherited.stroke_dashoffset, true, Syn::Svg("stroke-dashoffset");
    FillRule, "fill-rule", inherited.fill_rule, true, Syn::Svg("fill-rule");
    ClipRule, "clip-rule", inherited.clip_rule, true, Syn::Svg("clip-rule");
    TextAnchor, "text-anchor", inherited.svg.text_anchor, true, Syn::Svg("text-anchor");
    DominantBaseline, "dominant-baseline", inherited.svg.dominant_baseline, true, Syn::Svg("dominant-baseline");
    AlignmentBaseline, "alignment-baseline", rarer.svg.alignment_baseline, false, Syn::Svg("alignment-baseline");
    BaselineShift, "baseline-shift", rarer.svg.baseline_shift, false, Syn::Svg("baseline-shift");
    MarkerStart, "marker-start", inherited.svg.marker_start, true, Syn::Svg("marker-start");
    MarkerMid, "marker-mid", inherited.svg.marker_mid, true, Syn::Svg("marker-mid");
    MarkerEnd, "marker-end", inherited.svg.marker_end, true, Syn::Svg("marker-end");
    PaintOrder, "paint-order", inherited.svg.paint_order, true, Syn::Svg("paint-order");
    ColorInterpolationFilters, "color-interpolation-filters", inherited.svg.color_interpolation_filters, true, Syn::Svg("color-interpolation-filters");
    ColorInterpolation, "color-interpolation", inherited.svg.color_interpolation, true, Syn::Svg("color-interpolation");
    ShapeRendering, "shape-rendering", inherited.svg.shape_rendering, true, Syn::Svg("shape-rendering");
    VectorEffect, "vector-effect", rarer.svg.vector_effect, false, Syn::Svg("vector-effect");
    MaskType, "mask-type", rarer.svg.mask_type, false, Syn::Svg("mask-type");
    TransformBox, "transform-box", rarer.svg.transform_box, false, Syn::Svg("transform-box");
    FloodColor, "flood-color", rarer.svg.flood_color, false, Syn::Svg("flood-color");
    FloodOpacity, "flood-opacity", rarer.svg.flood_opacity, false, Syn::Svg("flood-opacity");
    LightingColor, "lighting-color", rarer.svg.lighting_color, false, Syn::Svg("lighting-color");
    Cx, "cx", rarer.svg.cx, false, Syn::Svg("cx");
    Cy, "cy", rarer.svg.cy, false, Syn::Svg("cy");
    X, "x", rarer.svg.x, false, Syn::Svg("x");
    Y, "y", rarer.svg.y, false, Syn::Svg("y");
    R, "r", rarer.svg.r, false, Syn::Svg("r");
    Rx, "rx", rarer.svg.rx, false, Syn::Svg("rx");
    Ry, "ry", rarer.svg.ry, false, Syn::Svg("ry");
    D, "d", rarer.svg.d, false, Syn::PathData;
    StopColor, "stop-color", stop_color, false, Syn::Svg("stop-color");
    StopOpacity, "stop-opacity", stop_opacity, false, Syn::Svg("stop-opacity");
}

use Prop as P;

const MARGIN: [Prop; 4] = [P::MarginTop, P::MarginRight, P::MarginBottom, P::MarginLeft];
const PADDING: [Prop; 4] = [
    P::PaddingTop,
    P::PaddingRight,
    P::PaddingBottom,
    P::PaddingLeft,
];
const INSET: [Prop; 4] = [P::Top, P::Right, P::Bottom, P::Left];
const SCROLL_PADDING: [Prop; 4] = [P::ScrollPaddingTop, P::ScrollPaddingRight, P::ScrollPaddingBottom, P::ScrollPaddingLeft];
const SCROLL_MARGIN: [Prop; 4] = [P::ScrollMarginTop, P::ScrollMarginRight, P::ScrollMarginBottom, P::ScrollMarginLeft];
/// `border` sets these properties to their initial values.
const BORDER_IMAGE: [Prop; 5] = [P::BorderImageSource, P::BorderImageSlice, P::BorderImageWidth, P::BorderImageOutset, P::BorderImageRepeat];
const BORDER_WIDTH: [Prop; 4] = [
    P::BorderTopWidth,
    P::BorderRightWidth,
    P::BorderBottomWidth,
    P::BorderLeftWidth,
];
const BORDER_STYLE: [Prop; 4] = [
    P::BorderTopStyle,
    P::BorderRightStyle,
    P::BorderBottomStyle,
    P::BorderLeftStyle,
];
const BORDER_COLOR: [Prop; 4] = [
    P::BorderTopColor,
    P::BorderRightColor,
    P::BorderBottomColor,
    P::BorderLeftColor,
];
const RADIUS: [Prop; 4] = [
    P::BorderTopLeftRadius,
    P::BorderTopRightRadius,
    P::BorderBottomRightRadius,
    P::BorderBottomLeftRadius,
];
const CORNER_SHAPE: [Prop; 4] = [
    P::CornerTopLeftShape,
    P::CornerTopRightShape,
    P::CornerBottomRightShape,
    P::CornerBottomLeftShape,
];

const GRID: [Prop; 6] = [
    P::GridTemplateRows,
    P::GridTemplateColumns,
    P::GridTemplateAreas,
    P::GridAutoRows,
    P::GridAutoColumns,
    P::GridAutoFlow,
];

const TRANSITION: [Prop; 5] = [
    P::TransitionProperty,
    P::TransitionDuration,
    P::TransitionTimingFunction,
    P::TransitionDelay,
    P::TransitionBehavior,
];
const ANIMATION: [Prop; 8] = [
    P::AnimationDuration,
    P::AnimationTimingFunction,
    P::AnimationDelay,
    P::AnimationIterationCount,
    P::AnimationDirection,
    P::AnimationFillMode,
    P::AnimationPlayState,
    P::AnimationName,
];

/// The longhands of a shorthand, or `None` if the name is not a shorthand.
pub fn shorthand(name: &str) -> Option<Vec<Prop>> {
    let side = |i: usize| vec![BORDER_WIDTH[i], BORDER_STYLE[i], BORDER_COLOR[i]];
    Some(match name {
        "margin" => MARGIN.to_vec(),
        "padding" => PADDING.to_vec(),
        "inset" => INSET.to_vec(),
        "margin-inline" => vec![P::MarginLeft, P::MarginRight],
        "margin-block" => vec![P::MarginTop, P::MarginBottom],
        "padding-inline" => vec![P::PaddingLeft, P::PaddingRight],
        "padding-block" => vec![P::PaddingTop, P::PaddingBottom],
        "inset-inline" => vec![P::Left, P::Right],
        "inset-block" => vec![P::Top, P::Bottom],
        "scroll-padding" => SCROLL_PADDING.to_vec(),
        "scroll-padding-inline" => vec![P::ScrollPaddingLeft, P::ScrollPaddingRight],
        "scroll-padding-block" => vec![P::ScrollPaddingTop, P::ScrollPaddingBottom],
        "scroll-margin" => SCROLL_MARGIN.to_vec(),
        "scroll-margin-inline" => vec![P::ScrollMarginLeft, P::ScrollMarginRight],
        "scroll-margin-block" => vec![P::ScrollMarginTop, P::ScrollMarginBottom],
        "border-spacing" => vec![P::BorderSpacingX, P::BorderSpacingY],
        "overscroll-behavior" => vec![P::OverscrollBehaviorX, P::OverscrollBehaviorY],
        "contain-intrinsic-size" => vec![P::ContainIntrinsicWidth, P::ContainIntrinsicHeight],
        "border-width" => BORDER_WIDTH.to_vec(),
        "border-style" => BORDER_STYLE.to_vec(),
        "border-color" => BORDER_COLOR.to_vec(),
        "border-radius" => RADIUS.to_vec(),
        "corner-shape" => CORNER_SHAPE.to_vec(),
        // The corners of a side, from left to right and from top to bottom.
        "corner-top-shape" | "corner-block-start-shape" => vec![P::CornerTopLeftShape, P::CornerTopRightShape],
        "corner-right-shape" | "corner-inline-end-shape" => vec![P::CornerTopRightShape, P::CornerBottomRightShape],
        "corner-bottom-shape" | "corner-block-end-shape" => vec![P::CornerBottomLeftShape, P::CornerBottomRightShape],
        "corner-left-shape" | "corner-inline-start-shape" => vec![P::CornerTopLeftShape, P::CornerBottomLeftShape],
        "border" => [&BORDER_WIDTH[..], &BORDER_STYLE, &BORDER_COLOR, &BORDER_IMAGE].concat(),
        "border-image" => BORDER_IMAGE.to_vec(),
        "border-top" | "border-block-start" => side(0),
        "border-right" | "border-inline-end" => side(1),
        "border-bottom" | "border-block-end" => side(2),
        "border-left" | "border-inline-start" => side(3),
        "border-inline" => [side(3), side(1)].concat(),
        "border-block" => [side(0), side(2)].concat(),
        "border-inline-width" => vec![P::BorderLeftWidth, P::BorderRightWidth],
        "border-inline-style" => vec![P::BorderLeftStyle, P::BorderRightStyle],
        "border-inline-color" => vec![P::BorderLeftColor, P::BorderRightColor],
        "border-block-width" => vec![P::BorderTopWidth, P::BorderBottomWidth],
        "border-block-style" => vec![P::BorderTopStyle, P::BorderBottomStyle],
        "border-block-color" => vec![P::BorderTopColor, P::BorderBottomColor],
        "background" => {
            vec![
                P::BackgroundColor,
                P::BackgroundImage,
                P::BackgroundPositionX,
                P::BackgroundPositionY,
                P::BackgroundSize,
                P::BackgroundRepeat,
                P::BackgroundOrigin,
                P::BackgroundClip,
                P::BackgroundAttachment,
            ]
        }
        "background-position" => vec![P::BackgroundPositionX, P::BackgroundPositionY],
        "mask-position" => vec![P::MaskPositionX, P::MaskPositionY],
        "marker" => vec![P::MarkerStart, P::MarkerMid, P::MarkerEnd],
        "mask" => vec![P::MaskImage, P::MaskPositionX, P::MaskPositionY, P::MaskSize, P::MaskRepeat, P::MaskOrigin, P::MaskClip, P::MaskComposite, P::MaskMode],
        "font" => vec![
            P::FontStyle,
            P::FontWeight,
            P::FontSize,
            P::LineHeight,
            P::FontFamily,
            P::FontVariantLigatures,
            P::FontVariantCaps,
            P::FontVariantAlternates,
            P::FontVariantNumeric,
            P::FontVariantEastAsian,
            P::FontVariantPosition,
            P::FontStretch,
            P::FontKerning,
            P::FontFeatureSettings,
            P::FontVariationSettings,
            P::FontOpticalSizing,
            P::FontSizeAdjust,
        ],
        "font-variant" => FONT_VARIANT.to_vec(),
        "font-synthesis" => vec![P::FontSynthesisWeight, P::FontSynthesisStyle, P::FontSynthesisSmallCaps],
        "flex" => vec![P::FlexGrow, P::FlexShrink, P::FlexBasis],
        "flex-flow" => vec![P::FlexDirection, P::FlexWrap],
        "gap" => vec![P::RowGap, P::ColumnGap],
        "place-items" => vec![P::AlignItems, P::JustifyItems],
        "place-self" => vec![P::AlignSelf, P::JustifySelf],
        "position-try" => vec![P::PositionTryOrder, P::PositionTryFallbacks],
        "place-content" => vec![P::AlignContent, P::JustifyContent],
        "grid-row" => vec![P::GridRowStart, P::GridRowEnd],
        "grid-column" => vec![P::GridColumnStart, P::GridColumnEnd],
        "grid-area" => vec![P::GridRowStart, P::GridColumnStart, P::GridRowEnd, P::GridColumnEnd],
        "grid-template" => vec![P::GridTemplateRows, P::GridTemplateColumns, P::GridTemplateAreas],
        "grid" => GRID.to_vec(),
        "overflow" => vec![P::OverflowX, P::OverflowY],
        "white-space" => vec![P::WhiteSpaceCollapse, P::TextWrapMode],
        "text-wrap" => vec![P::TextWrapMode, P::TextWrapStyle],
        "list-style" => vec![P::ListStyleType, P::ListStylePosition, P::ListStyleImage],
        "outline" => vec![P::OutlineWidth, P::OutlineStyle, P::OutlineColor],
        "container" => vec![P::ContainerName, P::ContainerType],
        "offset" => vec![P::OffsetPosition, P::OffsetPath, P::OffsetDistance, P::OffsetRotate, P::OffsetAnchor],
        "columns" => vec![P::ColumnWidth, P::ColumnCount, P::ColumnHeight, P::ColumnWrap],
        // The old names are shorthands (CSS Fragmentation 3, section 3.4). They are not in `SHORTHANDS`: a
        // declaration block shows the longhands.
        "page-break-before" => vec![P::BreakBefore],
        "page-break-after" => vec![P::BreakAfter],
        "-webkit-mask-box-image" => mask_box_initial().map(|(p, _)| p).to_vec(),
        name if name.contains("rule") => return rule_shorthand(name),
        "text-decoration" => vec![P::TextDecorationLine, P::TextDecorationThickness, P::TextDecorationStyle, P::TextDecorationColor],
        "text-box" => vec![P::TextBoxTrim, P::TextBoxEdge],
        "-webkit-text-stroke" => vec![P::TextStrokeWidth, P::TextStrokeColor],
        "text-emphasis" => vec![P::TextEmphasisStyle, P::TextEmphasisColor],
        "transition" => TRANSITION.to_vec(),
        "animation" => ANIMATION.to_vec(),
        _ => return None,
    })
}

/// The shorthands, in lexicographical order. `shorthand` gives the longhands of each.
/// The longhands of `font-variant`, in the order of its serialization.
const FONT_VARIANT: [Prop; 6] = [
    Prop::FontVariantLigatures, Prop::FontVariantCaps, Prop::FontVariantAlternates, Prop::FontVariantNumeric,
    Prop::FontVariantEastAsian, Prop::FontVariantPosition,
];
const LIGATURES: &[&[&str]] = &[
    &["common-ligatures", "no-common-ligatures"], &["discretionary-ligatures", "no-discretionary-ligatures"],
    &["historical-ligatures", "no-historical-ligatures"], &["contextual", "no-contextual"],
];
const CAPS: &[&[&str]] = &[&["small-caps", "all-small-caps", "petite-caps", "all-petite-caps", "unicase", "titling-caps"]];
const NUMERIC: &[&[&str]] =
    &[&["lining-nums", "oldstyle-nums"], &["proportional-nums", "tabular-nums"], &["diagonal-fractions", "stacked-fractions"], &["ordinal"], &["slashed-zero"]];
const EAST_ASIAN: &[&[&str]] = &[&["jis78", "jis83", "jis90", "jis04", "simplified", "traditional"], &["full-width", "proportional-width"], &["ruby"]];

pub const SHORTHANDS: [&str; 107] = [
    "-webkit-mask-box-image", "-webkit-text-stroke", "animation", "background", "background-position", "border", "border-block", "border-block-color",
    "border-block-end", "border-block-start", "border-block-style", "border-block-width", "border-bottom", "border-color", "border-image",
    "border-inline", "border-inline-color", "border-inline-end", "border-inline-start", "border-inline-style", "border-inline-width", "border-left",
    "border-radius", "border-right", "border-spacing", "border-style", "border-top", "border-width", "column-rule", "column-rule-inset", "column-rule-inset-cap",
    "column-rule-inset-end", "column-rule-inset-junction", "column-rule-inset-start", "columns", "contain-intrinsic-size", "container",
    "corner-block-end-shape", "corner-block-start-shape", "corner-bottom-shape", "corner-inline-end-shape", "corner-inline-start-shape",
    "corner-left-shape", "corner-right-shape", "corner-shape", "corner-top-shape", "flex", "flex-flow", "font", "font-synthesis", "font-variant",
    "gap", "grid", "grid-area", "grid-column", "grid-row", "grid-template", "inset", "inset-block", "inset-inline", "list-style", "margin",
    "margin-block", "margin-inline", "marker", "mask", "mask-position", "offset", "outline", "overflow", "overscroll-behavior", "padding",
    "padding-block", "padding-inline", "place-content", "place-items", "place-self", "position-try", "row-rule", "row-rule-inset",
    "row-rule-inset-cap", "row-rule-inset-end", "row-rule-inset-junction", "row-rule-inset-start", "rule", "rule-break", "rule-color", "rule-inset",
    "rule-inset-cap", "rule-inset-end", "rule-inset-junction", "rule-inset-start", "rule-style", "rule-visibility-items", "rule-width",
    "scroll-margin", "scroll-margin-block", "scroll-margin-inline", "scroll-padding", "scroll-padding-block", "scroll-padding-inline", "text-box",
    "text-decoration", "text-emphasis", "text-wrap", "transition", "white-space",
];

/// The flow-relative longhands. `canonical_name` gives the longhand of each for `horizontal-tb` and `ltr`.
pub const LOGICAL_LONGHANDS: [&str; 52] = [
    "block-size", "border-block-end-color", "border-block-end-style", "border-block-end-width", "border-block-start-color",
    "border-block-start-style", "border-block-start-width", "border-end-end-radius", "border-end-start-radius",
    "border-inline-end-color", "border-inline-end-style", "border-inline-end-width", "border-inline-start-color",
    "border-inline-start-style", "border-inline-start-width", "border-start-end-radius", "border-start-start-radius",
    "contain-intrinsic-block-size", "contain-intrinsic-inline-size", "corner-end-end-shape", "corner-end-start-shape", "corner-start-end-shape",
    "corner-start-start-shape", "inline-size", "inset-block-end", "inset-block-start", "inset-inline-end", "inset-inline-start", "margin-block-end",
    "margin-block-start", "margin-inline-end", "margin-inline-start", "max-block-size", "max-inline-size", "min-block-size",
    "min-inline-size", "overflow-block", "overflow-inline", "overscroll-behavior-block", "overscroll-behavior-inline", "padding-block-end", "padding-block-start", "padding-inline-end",
    "padding-inline-start", "scroll-margin-block-end", "scroll-margin-block-start", "scroll-margin-inline-end",
    "scroll-margin-inline-start", "scroll-padding-block-end", "scroll-padding-block-start", "scroll-padding-inline-end",
    "scroll-padding-inline-start",
];

/// The flow-relative name of a longhand, or `None` if the longhand has none.
fn logical_name(prop: Prop) -> Option<&'static str> {
    LOGICAL_LONGHANDS.iter().copied().find(|n| canonical_name(n) == prop.name())
}

/// The names of the longhands of a shorthand, in the order of `shorthand`. The longhands of a flow-relative
/// shorthand have flow-relative names.
pub fn longhand_names(name: &str) -> Option<Vec<&'static str>> {
    let logical = is_logical(name);
    Some(shorthand(name)?.into_iter().map(|p| if logical { logical_name(p).unwrap_or(p.name()) } else { p.name() }).collect())
}

/// The name of a property in a declaration block: an alias has its standard name, and a flow-relative name stays.
/// `None` if the engine does not know the property. `name` is in lower case, unless it is a custom property.
pub fn standard_name(name: &str) -> Option<String> {
    if name.starts_with("--") {
        return Some(name.to_string());
    }
    let name = match flow_alias(name).unwrap_or(name) {
        name if LOGICAL_LONGHANDS.contains(&name) => name,
        name => canonical_name(name),
    };
    let known = name == "all" || LOGICAL_LONGHANDS.contains(&name) || Prop::from_name(name).is_some() || shorthand(name).is_some();
    known.then(|| name.to_string())
}

/// The groups of longhands that have flow-relative forms (CSS Logical 1, "logical property group").
const LOGICAL_GROUPS: [&[Prop]; 15] = [
    &SCROLL_PADDING,
    &SCROLL_MARGIN,
    &[P::OverscrollBehaviorX, P::OverscrollBehaviorY],
    &[P::ContainIntrinsicWidth, P::ContainIntrinsicHeight],
    &MARGIN,
    &PADDING,
    &INSET,
    &BORDER_WIDTH,
    &BORDER_STYLE,
    &BORDER_COLOR,
    &RADIUS,
    &[P::Width, P::Height],
    &[P::MinWidth, P::MinHeight],
    &[P::MaxWidth, P::MaxHeight],
    &[P::OverflowX, P::OverflowY],
];

/// The longhands of the group of a longhand.
pub(super) fn group_of(prop: Prop) -> Option<&'static [Prop]> {
    LOGICAL_GROUPS.iter().copied().find(|g| g.contains(&prop))
}

/// The number of the group of a longhand.
pub fn logical_group(name: &str) -> Option<usize> {
    let prop = Prop::from_name(canonical_name(name))?;
    LOGICAL_GROUPS.iter().position(|g| g.contains(&prop))
}

thread_local! {
    /// The parser found `allow-discrete` in a style of the thread.
    static DISCRETE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// False if no style of the thread has a transition of a property without values between two values: then no element
/// stays in the top layer after it closed (`crate::toplayer::leave`).
pub(crate) fn has_discrete_transitions() -> bool {
    DISCRETE.get()
}

/// True for a value of `transition-behavior`.
fn behavior(s: &str) -> bool {
    let value = TransitionBehavior::from_kw(s);
    DISCRETE.set(DISCRETE.get() || value == Some(TransitionBehavior::AllowDiscrete));
    value.is_some()
}

thread_local! {
    /// The components of a declaration and their text in the source, while `with_sources` runs.
    static SOURCES: std::cell::RefCell<Option<Vec<(Sv, String)>>> = const { std::cell::RefCell::new(None) };
}

thread_local! {
    /// What the Text interface of the last page of the thread does with fonts: its abilities, and if it loads fonts.
    static HOST_FONTS: std::cell::Cell<(crate::host::FontAbilities, bool)> = const { std::cell::Cell::new((crate::host::FontAbilities::NONE, false)) };
}

/// The font properties that have an effect only if the host has the ability.
const FONT_ABILITIES: [(&[Prop], crate::host::FontAbilities); 5] = [
    (&[P::FontStretch], crate::host::FontAbilities::WIDTH),
    (
        &[
            P::FontVariantLigatures, P::FontVariantCaps, P::FontVariantAlternates, P::FontVariantNumeric, P::FontVariantEastAsian,
            P::FontVariantPosition, P::FontKerning, P::FontFeatureSettings,
        ],
        crate::host::FontAbilities::FEATURES,
    ),
    (&[P::FontVariationSettings], crate::host::FontAbilities::VARIATIONS),
    (&[P::FontOpticalSizing], crate::host::FontAbilities::OPTICAL_SIZE),
    (&[P::FontSynthesisWeight, P::FontSynthesisStyle, P::FontSynthesisSmallCaps], crate::host::FontAbilities::SYNTHESIS),
];

/// Tells `has_effect` what the host of a new page does with fonts. The hosts of the pages of one thread usually
/// have one Text interface, so the value belongs to the thread.
pub(crate) fn set_font_abilities(abilities: crate::host::FontAbilities, formats: crate::host::FontFormats) {
    HOST_FONTS.with(|h| h.set((abilities, formats != crate::host::FontFormats::NONE)));
}

/// Runs the parser of a component. In `with_sources`, the component and its text go into the list: the serialization
/// of a specified value keeps the units and the names of colors, and `Sv` does not have them.
pub(super) fn sourced(input: &mut Parser, parse: impl FnOnce(&mut Parser) -> PR<Sv>) -> PR<Sv> {
    if SOURCES.with(|s| s.borrow().is_none()) {
        return parse(input);
    }
    let start = input.position();
    let value = parse(input)?;
    let text = input.slice_from(start).trim_ascii().to_string();
    SOURCES.with(|s| {
        if let Some(list) = s.borrow_mut().as_mut() {
            list.push((value.clone(), text));
        }
    });
    Ok(value)
}

/// The components of a declaration with the text that each has in the source.
pub type Sources = Vec<(Sv, String)>;

/// The longhands of a declaration, with the components that the parser found and their text in the source.
/// `None` if the value is not valid for the property. `text` has no `var()`.
pub fn parse_with_sources(name: &str, text: &str) -> Option<(Vec<(Prop, PValue)>, Sources)> {
    SOURCES.with(|s| *s.borrow_mut() = Some(Vec::new()));
    let mut out = Vec::new();
    let ok = parse_property_text(name, text, &mut out).is_ok();
    let sources = SOURCES.with(|s| s.borrow_mut().take()).unwrap_or_default();
    ok.then_some((out, sources))
}

/// True for a declaration that an `@position-try` rule accepts: insets, margins, sizes, the alignment of the box
/// itself, `position-anchor`, and `position-area` (CSS Anchor Positioning, section 6.4).
pub(crate) fn position_try_takes(decl: &Decl) -> bool {
    match decl {
        Decl::Longhand(prop, _) => position_try_property(prop.name()),
        Decl::WithVar(name, ..) => position_try_property(name),
        Decl::Custom(..) | Decl::All(_) => false,
    }
}

/// True for the name of a longhand or of a shorthand that an `@position-try` rule accepts.
pub(crate) fn position_try_property(name: &str) -> bool {
    use Prop as P;
    let takes = |p: &Prop| {
        INSET.contains(p)
            || MARGIN.contains(p)
            || matches!(p, P::Width | P::Height | P::MinWidth | P::MinHeight | P::MaxWidth | P::MaxHeight | P::AlignSelf | P::JustifySelf | P::PositionAnchor | P::PositionArea)
    };
    Prop::from_name(canonical_name(name)).is_some_and(|p| takes(&p)) || shorthand(name).is_some_and(|l| l.iter().all(takes))
}

/// The other names of properties with the prefix `-webkit-`, as Chrome has them, in lexicographical order.
const WEBKIT_ALIASES: [&str; 111] = [
    "-webkit-align-content", "-webkit-align-items", "-webkit-align-self", "-webkit-animation", "-webkit-animation-delay",
    "-webkit-animation-direction", "-webkit-animation-duration", "-webkit-animation-fill-mode", "-webkit-animation-iteration-count",
    "-webkit-animation-name", "-webkit-animation-play-state", "-webkit-animation-timing-function", "-webkit-appearance",
    "-webkit-backface-visibility", "-webkit-background-clip", "-webkit-background-origin", "-webkit-background-size", "-webkit-border-after",
    "-webkit-border-after-color", "-webkit-border-after-style", "-webkit-border-after-width", "-webkit-border-before", "-webkit-border-before-color",
    "-webkit-border-before-style", "-webkit-border-before-width", "-webkit-border-bottom-left-radius", "-webkit-border-bottom-right-radius",
    "-webkit-border-end", "-webkit-border-end-color", "-webkit-border-end-style", "-webkit-border-end-width", "-webkit-border-image",
    "-webkit-border-radius", "-webkit-border-start", "-webkit-border-start-color", "-webkit-border-start-style", "-webkit-border-start-width",
    "-webkit-border-top-left-radius", "-webkit-border-top-right-radius", "-webkit-box-decoration-break", "-webkit-box-shadow", "-webkit-box-sizing",
    "-webkit-clip-path", "-webkit-column-break-after", "-webkit-column-break-before", "-webkit-column-break-inside", "-webkit-column-count",
    "-webkit-column-gap", "-webkit-column-rule", "-webkit-column-rule-color", "-webkit-column-rule-style", "-webkit-column-rule-width",
    "-webkit-column-span", "-webkit-column-width", "-webkit-columns", "-webkit-filter", "-webkit-flex", "-webkit-flex-basis",
    "-webkit-flex-direction", "-webkit-flex-flow", "-webkit-flex-grow", "-webkit-flex-shrink", "-webkit-flex-wrap", "-webkit-font-feature-settings",
    "-webkit-hyphenate-character", "-webkit-justify-content", "-webkit-line-break", "-webkit-logical-height", "-webkit-logical-width",
    "-webkit-margin-after", "-webkit-margin-before", "-webkit-margin-end", "-webkit-margin-start", "-webkit-mask", "-webkit-mask-clip",
    "-webkit-mask-composite", "-webkit-mask-image", "-webkit-mask-origin", "-webkit-mask-position", "-webkit-mask-repeat", "-webkit-mask-size",
    "-webkit-max-logical-height", "-webkit-max-logical-width", "-webkit-min-logical-height", "-webkit-min-logical-width", "-webkit-opacity",
    "-webkit-order", "-webkit-padding-after", "-webkit-padding-before", "-webkit-padding-end", "-webkit-padding-start", "-webkit-perspective",
    "-webkit-perspective-origin", "-webkit-ruby-position", "-webkit-shape-margin", "-webkit-shape-outside", "-webkit-text-emphasis",
    "-webkit-text-emphasis-color", "-webkit-text-emphasis-position", "-webkit-text-emphasis-style", "-webkit-text-orientation", "-webkit-transform",
    "-webkit-transform-origin", "-webkit-transform-style", "-webkit-transition", "-webkit-transition-delay", "-webkit-transition-duration",
    "-webkit-transition-property", "-webkit-transition-timing-function", "-webkit-user-select", "-webkit-writing-mode",
];

/// The names of all properties in the members of a style object (CSSOM, "camel-cased attribute"), in lexicographical
/// order.
pub(crate) fn member_names() -> &'static [String] {
    static NAMES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        let others = ["all", "word-wrap", "grid-gap", "grid-row-gap", "grid-column-gap", "page-break-after", "page-break-before", "page-break-inside"];
        let names = Prop::ALL.iter().map(|p| p.name()).chain(LOGICAL_LONGHANDS).chain(SHORTHANDS).chain(WEBKIT_ALIASES).chain(others);
        let member = |name: &str| {
            let words = name.trim_start_matches('-').split('-').enumerate();
            words.map(|(i, w)| if i == 0 { w.to_string() } else { w[..1].to_ascii_uppercase() + &w[1..] }).collect::<String>()
        };
        let mut names: Vec<String> = names.map(member).chain(["cssFloat".to_string()]).collect();
        names.sort_unstable();
        names.dedup();
        names
    })
}

/// Changes an alias or a name with a vendor prefix to the standard name.
pub fn canonical_name(name: &str) -> &str {
    let name = match flow_alias(name).unwrap_or(name) {
        "word-wrap" => "overflow-wrap",
        "font-width" => "font-stretch",
        // Not `line-clamp`: the two have different rules (`ComputedStyle::clamp`).
        "-webkit-line-clamp" => return name,
        "-webkit-hyphens" => "hyphens",
        "-webkit-box-decoration-break" => "box-decoration-break",
        "-webkit-line-break" => "line-break",
        "-webkit-text-emphasis" => "text-emphasis",
        "-webkit-text-emphasis-style" => "text-emphasis-style",
        "-webkit-text-emphasis-color" => "text-emphasis-color",
        "-webkit-text-emphasis-position" => "text-emphasis-position",
        "-webkit-user-select" => "user-select",
        "grid-gap" => "gap",
        "grid-row-gap" => "row-gap",
        "grid-column-gap" => "column-gap",
        "page-break-inside" | "-webkit-column-break-inside" => "break-inside",
        "-webkit-column-break-before" => "break-before",
        "-webkit-column-break-after" => "break-after",
        "margin-inline-start" => "margin-left",
        "margin-inline-end" => "margin-right",
        "margin-block-start" => "margin-top",
        "margin-block-end" => "margin-bottom",
        "padding-inline-start" => "padding-left",
        "padding-inline-end" => "padding-right",
        "padding-block-start" => "padding-top",
        "padding-block-end" => "padding-bottom",
        "inset-inline-start" => "left",
        "inset-inline-end" => "right",
        "inset-block-start" => "top",
        "inset-block-end" => "bottom",
        "contain-intrinsic-inline-size" => "contain-intrinsic-width",
        "contain-intrinsic-block-size" => "contain-intrinsic-height",
        "inline-size" => "width",
        "block-size" => "height",
        "min-inline-size" => "min-width",
        "min-block-size" => "min-height",
        "max-inline-size" => "max-width",
        "max-block-size" => "max-height",
        "border-start-start-radius" => "border-top-left-radius",
        "border-start-end-radius" => "border-top-right-radius",
        "border-end-end-radius" => "border-bottom-right-radius",
        "border-end-start-radius" => "border-bottom-left-radius",
        "corner-start-start-shape" => "corner-top-left-shape",
        "corner-start-end-shape" => "corner-top-right-shape",
        "corner-end-end-shape" => "corner-bottom-right-shape",
        "corner-end-start-shape" => "corner-bottom-left-shape",
        "border-inline-start-width" => "border-left-width",
        "border-inline-start-style" => "border-left-style",
        "border-inline-start-color" => "border-left-color",
        "border-inline-end-width" => "border-right-width",
        "border-inline-end-style" => "border-right-style",
        "border-inline-end-color" => "border-right-color",
        "border-block-start-width" => "border-top-width",
        "border-block-start-style" => "border-top-style",
        "border-block-start-color" => "border-top-color",
        "border-block-end-width" => "border-bottom-width",
        "border-block-end-style" => "border-bottom-style",
        "border-block-end-color" => "border-bottom-color",
        "overflow-inline" => "overflow-x",
        "overflow-block" => "overflow-y",
        "overscroll-behavior-inline" => "overscroll-behavior-x",
        "overscroll-behavior-block" => "overscroll-behavior-y",
        "scroll-margin-inline-start" => "scroll-margin-left",
        "scroll-margin-inline-end" => "scroll-margin-right",
        "scroll-margin-block-start" => "scroll-margin-top",
        "scroll-margin-block-end" => "scroll-margin-bottom",
        "scroll-padding-inline-start" => "scroll-padding-left",
        "scroll-padding-inline-end" => "scroll-padding-right",
        "scroll-padding-block-start" => "scroll-padding-top",
        "scroll-padding-block-end" => "scroll-padding-bottom",
        name => name,
    };
    match name.strip_prefix("-webkit-") {
        Some(rest) if WEBKIT_ALIASES.binary_search(&name).is_ok() => rest,
        _ => name,
    }
}

pub(super) fn ident_in(input: &mut Parser, ok: impl Fn(&str) -> bool) -> PR<String> {
    input.try_parse(|i| {
        let s = parse_ident(i)?;
        if ok(&s) {
            Ok(s)
        } else {
            Err(())
        }
    })
}

/// Parses the value of one longhand. The function does not check that the input is at its end.
pub fn parse_longhand(syn: Syn, input: &mut Parser, quirk: bool) -> PR<Sv> {
    sourced(input, |i| parse_longhand_value(syn, i, quirk))
}

/// Parses the numbers and the lengths of a presentation property of SVG that the parser of SVG does not read: the math
/// functions and the units of CSS. A length can be a number without a unit.
fn parse_svg_math(name: &str, input: &mut Parser) -> PR<Sv> {
    let length = |i: &mut Parser, least: f32| {
        let len = i.try_parse(|i| if least == 0.0 { parse_len_nonneg(i, true) } else { parse_len(i, true, false) });
        len.or_else(|_| parse_number_in(i, least, f32::INFINITY).map(Len::Px)).map(Sv::Len)
    };
    match name {
        "stroke-width" => length(input, 0.0),
        "stroke-dashoffset" | "baseline-shift" | "cx" | "cy" | "x" | "y" => length(input, f32::NEG_INFINITY),
        "r" | "rx" | "ry" => length(input, 0.0),
        "stroke-dasharray" => {
            let mut list = Vec::new();
            while !input.is_exhausted() && list.len() < crate::svg::style::MAX_DASHES {
                if !list.is_empty() {
                    let _ = input.try_parse(|i| i.expect_comma());
                }
                list.push(length(input, 0.0)?);
            }
            if list.is_empty() { Err(()) } else { Ok(Sv::List(list)) }
        }
        "fill-opacity" | "stroke-opacity" | "stop-opacity" | "flood-opacity" => parse_number_or_percent(input).map(|n| Sv::Num(n.clamp(0.0, 1.0))),
        "stroke-miterlimit" => parse_number_in(input, 0.0, f32::INFINITY).map(Sv::Num),
        _ => Err(()),
    }
}

/// Parses `display`. A value with more than one word gets the one word of CSS 2 for it, if there is one (CSS Display 3,
/// section 2).
fn parse_display(input: &mut Parser) -> PR<String> {
    let first = parse_ident(input)?;
    let mut words = vec![first];
    while let Ok(word) = input.try_parse(parse_ident) {
        words.push(word);
    }
    if let [word] = &words[..] {
        return match word.as_str() {
            "flow" => Ok("block".to_string()),
            word if Display::from_kw(word).is_some() => Ok(word.to_string()),
            _ => Err(()),
        };
    }
    let mut take = |list: &[&str]| words.iter().position(|w| list.contains(&w.as_str())).map(|i| words.remove(i));
    let item = take(&["list-item"]);
    let outside = take(&["block", "inline"]);
    let inside = take(&["flow", "flow-root", "table", "flex", "grid", "ruby"]);
    if !words.is_empty() {
        return Err(());
    }
    let inline = outside.as_deref() == Some("inline");
    Ok(match (item.is_some(), inline, inside.as_deref().unwrap_or("flow")) {
        (true, false, "flow") => "list-item",
        (true, ..) => return Err(()),
        (_, false, "flow") => "block",
        (_, false, "flow-root") => "flow-root",
        (_, false, "table") => "table",
        (_, false, "flex") => "flex",
        (_, false, "grid") => "grid",
        (_, true, "flow") => "inline",
        (_, true, "flow-root") => "inline-block",
        (_, true, "table") => "inline-table",
        (_, true, "flex") => "inline-flex",
        (_, true, "grid") => "inline-grid",
        (_, false, "ruby") if outside.is_some() => "block ruby",
        _ => "ruby",
    }
    .to_string())
}

fn parse_longhand_value(syn: Syn, input: &mut Parser, quirk: bool) -> PR<Sv> {
    let kw =
        |input: &mut Parser, words: &[&str]| ident_in(input, |s| words.contains(&s)).map(Sv::Kw);
    match syn {
        Syn::Kw(ok) => ident_in(input, ok).map(Sv::Kw),
        Syn::Display => parse_display(input).map(Sv::Kw),
        Syn::Svg(name) => {
            let (start, state) = (input.position(), input.state());
            while input.next().is_ok() {}
            let text = input.slice_from(start).trim_ascii();
            // Each element has a copy of its value.
            if text.len() > 1024 {
                return Err(());
            }
            // The parser of SVG does not know the font size of the root element.
            let root = matches!(name, "stroke-width" | "stroke-dashoffset" | "stroke-dasharray" | "baseline-shift" | "cx" | "cy" | "x" | "y" | "r" | "rx" | "ry") && text.to_ascii_lowercase().contains("rem");
            if !root && crate::svg::style::is_valid(name, text) {
                return Ok(Sv::Str(text.to_string()));
            }
            input.reset(&state);
            parse_svg_math(name, input)
        }
        Syn::Len => parse_len(input, false, quirk).map(Sv::Len),
        Syn::Lp => parse_len(input, true, quirk).map(Sv::Len),
        Syn::LpNN => parse_len_nonneg(input, true)
            .or_else(|_| {
                if quirk {
                    parse_len(input, true, true)
                } else {
                    Err(())
                }
            })
            .map(Sv::Len),
        Syn::BoxSize | Syn::SizeMax | Syn::Basis => input
            .try_parse(|i| {
                i.expect_function_matching("calc-size").map_err(|_| ())?;
                i.parse_nested_block(|i| parse_calc_size(i, !matches!(syn, Syn::SizeMax), matches!(syn, Syn::Basis)).map_err(|_| i.new_custom_error::<(), ()>(())))
                    .map(|c| Sv::CalcSize(Box::new(c)))
                    .map_err(|_| ())
            })
            .or_else(|_| parse_longhand(if matches!(syn, Syn::Basis) { Syn::Size } else { Syn::SizeLimit }, input, quirk)),
        Syn::SizeLimit => {
            let state = input.state();
            parse_longhand(Syn::Size, input, quirk).or_else(|_| {
                input.reset(&state);
                parse_anchor_len(input, AnchorUse::Size, true).map(Sv::Len)
            })
        }
        Syn::Size => kw(
            input,
            &[
                "auto",
                "none",
                "content",
                "min-content",
                "max-content",
                "fit-content",
                "-webkit-min-content",
                "-webkit-max-content",
                "-webkit-fit-content",
                "-webkit-fill-available",
                "stretch",
            ],
        )
        .or_else(|_| {
            input.try_parse(|i| {
                i.expect_function_matching("fit-content").map_err(|_| ())?;
                i.parse_nested_block(|i| {
                    let limit = parse_len_nonneg(i, true).map_err(|_| i.new_custom_error::<(), ()>(()))?;
                    i.expect_exhausted()?;
                    Ok(Sv::FitContent(limit))
                })
                .map_err(|_: cssparser::ParseError<()>| ())
            })
        })
        .or_else(|_| {
            let state = input.state();
            parse_len_nonneg(input, true)
                .or_else(|_| {
                    input.reset(&state);
                    if quirk {
                        parse_len(input, true, true)
                    } else {
                        Err(())
                    }
                })
                .map(Sv::Len)
        }),
        Syn::Margin | Syn::Inset => {
            let state = input.state();
            kw(input, &["auto"]).or_else(|_| parse_len(input, true, quirk).map(Sv::Len)).or_else(|_| {
                input.reset(&state);
                parse_anchor_len(input, if matches!(syn, Syn::Inset) { AnchorUse::Inset } else { AnchorUse::Size }, false).map(Sv::Len)
            })
        }
        Syn::Align(of) => Alignment::parse(of, input).map(Sv::Align),
        Syn::Anchor(syn) => crate::style::parse_anchor(syn, input).map(Sv::Anchor),
        Syn::Color => parse_color(input).map(Sv::Color),
        Syn::ColorScheme => parse_color_scheme(input).map(Sv::Kw),
        Syn::AutoColor => kw(input, &["auto"]).or_else(|_| parse_color(input).map(Sv::Color)),
        Syn::Alpha => parse_number_or_percent(input).map(Sv::Num),
        Syn::NumNN => {
            parse_number_in(input, 0.0, f32::INFINITY).map(Sv::Num)
        }
        Syn::Int => parse_integer(input, i32::MIN).map(|i| Sv::Num(i as f32)),
        Syn::IntFrom1 => parse_integer(input, 1).map(|i| Sv::Num(i as f32)),
        Syn::ZIndex => kw(input, &["auto"]).or_else(|_| parse_integer(input, i32::MIN).map(|i| Sv::Num(i as f32))),
        Syn::LineHeight => kw(input, &["normal"]).or_else(|_| {
            input
                .try_parse(|i| parse_number_in(i, 0.0, f32::INFINITY).map(Sv::Num))
                .or_else(|_| parse_len_nonneg(input, true).map(Sv::Len))
        }),
        Syn::Families => parse_families(input).map(Sv::Families),
        Syn::FontSize => kw(
            input,
            &[
                "xx-small",
                "x-small",
                "small",
                "medium",
                "large",
                "x-large",
                "xx-large",
                "xxx-large",
                "-webkit-xxx-large",
                "smaller",
                "larger",
            ],
        )
        .or_else(|_| {
            let state = input.state();
            parse_len_nonneg(input, true)
                .or_else(|_| {
                    input.reset(&state);
                    if quirk {
                        parse_len(input, true, true)
                    } else {
                        Err(())
                    }
                })
                .map(Sv::Len)
        }),
        Syn::FontStyle => kw(input, &["normal", "italic"]).or_else(|_| {
            ident_in(input, |s| s == "oblique")?;
            let state = input.state();
            let math = matches!(input.next(), Ok(Token::Function(_)));
            input.reset(&state);
            let Ok(angle) = input.try_parse(|i| if i.try_parse(|i| i.expect_number()).is_ok() { Err(()) } else { parse_angle(i) }) else {
                return Ok(Sv::Oblique(FontStyle::OBLIQUE));
            };
            // The result of a calculation moves into the range (CSS Values 4, section 10.12).
            if (-90.0..=90.0).contains(&angle) { Ok(Sv::Oblique(angle)) } else if math { Ok(Sv::Oblique(if angle.is_nan() { 0.0 } else { angle.clamp(-90.0, 90.0) })) } else { Err(()) }
        }),
        Syn::Cursor => {
            // The images come first, each with the point that the user points with. A keyword is at the end.
            let mut list = Vec::new();
            let image = |i: &mut Parser| parse_image(i).and_then(|image| if matches!(image, BgImage::Url(_) | BgImage::Set(_)) { Ok(image) } else { Err(()) });
            while let Ok(image) = input.try_parse(image) {
                list.push(Sv::Image(image));
                if input.try_parse(parse_number).is_ok() {
                    parse_number(input)?;
                }
                input.expect_comma().map_err(|_| ())?;
            }
            let word = ident_in(input, |s| Cursor::from_kw(s).is_some()).map(Sv::Kw)?;
            if list.is_empty() {
                return Ok(word);
            }
            list.push(word);
            Ok(Sv::List(list))
        }
        Syn::FontWeight => kw(input, &["normal", "bold", "bolder", "lighter"]).or_else(|_| {
            parse_number_in(input, 1.0, 1000.0).map(Sv::Num)
        }),
        Syn::StrokeWidth => match kw(input, &["thin", "medium", "thick"]) {
            Ok(Sv::Kw(k)) => Ok(Sv::Len(Len::Em(match k.as_str() { "thin" => 1.0, "medium" => 3.0, _ => 5.0 } / 48.0))),
            _ => parse_len_nonneg(input, false).map(Sv::Len),
        },
        Syn::BorderWidth => kw(input, &["thin", "medium", "thick"]).or_else(|_| {
            parse_len_nonneg(input, false)
                .or_else(|_| {
                    if quirk {
                        parse_len(input, false, true)
                    } else {
                        Err(())
                    }
                })
                .map(Sv::Len)
        }),
        Syn::Spacing => {
            // A percentage is a part of the font size (CSS Text 4, section 10.1).
            kw(input, &["normal"]).or_else(|_| parse_len(input, true, false).map(Sv::Len))
        }
        Syn::Image => parse_image(input).map(Sv::Image),
        Syn::Layers(layer) => {
            let mut list = vec![parse_layer(layer, input)?];
            while input.try_parse(|i| i.expect_comma()).is_ok() {
                list.push(parse_layer(layer, input)?);
            }
            Ok(Sv::List(list))
        }
        Syn::Items(item) => {
            let mut list = vec![parse_item(item, input)?];
            while input.try_parse(|i| i.expect_comma()).is_ok() {
                list.push(parse_item(item, input)?);
            }
            // `none` is a value of `transition-property` only when it is the one item.
            if matches!(item, ItemSyn::TransitionProperty) && list.len() > 1 && list.contains(&kwv("none")) {
                return Err(());
            }
            Ok(Sv::List(list))
        }
        Syn::Position2 => parse_position(input, 4).map(|(x, y)| Sv::Pair(x, y)),
        Syn::BgSize => kw(input, &["cover", "contain"]).or_else(|_| {
            let one = |i: &mut Parser| {
                ident_in(i, |s| s == "auto")
                    .map(Sv::Kw)
                    .or_else(|_| parse_len_nonneg(i, true).map(Sv::Len))
            };
            let a = one(input)?;
            let b = input.try_parse(one).unwrap_or(Sv::Kw("auto".to_string()));
            Ok(Sv::SizePair(Box::new(a), Box::new(b)))
        }),
        Syn::Radius => {
            let a = parse_len_nonneg(input, true)?;
            let b = input
                .try_parse(|i| parse_len_nonneg(i, true))
                .unwrap_or(a.clone());
            Ok(Sv::Pair(a, b))
        }
        Syn::OriginAxis(vertical) => {
            let ends = if vertical { ["top", "bottom"] } else { ["left", "right"] };
            Ok(Sv::Len(match ident_in(input, |s| s == "center" || ends.contains(&s)) {
                Ok(word) if word == "center" => Len::Pct(0.5),
                Ok(word) => Len::Pct(if word == ends[0] { 0.0 } else { 1.0 }),
                Err(()) => parse_len(input, true, false)?,
            }))
        }
        Syn::Spacing1 => {
            let number = |i: &mut Parser| if quirk { parse_len(i, false, true) } else { Err(()) };
            parse_len_nonneg(input, false).or_else(|_| number(input)).map(Sv::Len)
        }
        Syn::Shadows => {
            if ident_in(input, |s| s == "none").is_ok() {
                return Ok(Sv::Shadows(Vec::new()));
            }
            let mut list = vec![parse_shadow(input, false)?];
            while input.try_parse(|i| i.expect_comma()).is_ok() {
                list.push(parse_shadow(input, false)?);
            }
            Ok(Sv::Shadows(list))
        }
        Syn::TextShadows => {
            if ident_in(input, |s| s == "none").is_ok() {
                return Ok(Sv::Shadows(Vec::new()));
            }
            let mut list = vec![parse_shadow(input, true)?];
            while input.try_parse(|i| i.expect_comma()).is_ok() {
                list.push(parse_shadow(input, true)?);
            }
            Ok(Sv::Shadows(list))
        }
        Syn::Shape(outside) => super::shape::parse(input, outside).map(Sv::Shape),
        Syn::ViewBox => super::shape::view_box(input).map(Sv::Shape),
        Syn::Corner => super::shape::corner(input).map(Sv::Num),
        Syn::BorderShape => super::shape::border(input).map(Sv::Shapes),
        // The text has absolute commands. Each element has a copy of its value.
        Syn::PathData => {
            if ident_in(input, |s| s == "none").is_ok() {
                return Ok(Sv::Str("none".to_string()));
            }
            // The two properties have no fill rule: the argument is only a string.
            let start = input.state();
            input.expect_function().map_err(|_| ())?;
            input.parse_nested_block(|i| Ok(i.expect_string().map(|_| ())?)).map_err(|_: cssparser::ParseError<()>| ())?;
            input.reset(&start);
            let text = super::serialize::path_data(&super::shape::form(input)?).ok_or(())?;
            if text.len() > 16 * 1024 { Err(()) } else { Ok(Sv::Str(text)) }
        }
        Syn::OffsetPath => {
            if ident_in(input, |s| s == "none").is_ok() {
                return Ok(Sv::Motion(None));
            }
            let (route, area) = super::shape::route(input)?;
            match route {
                // The text of `path()` is its value: the elements of one rule share its lines.
                Route::Shape(form @ Form::Path(crate::shape::ShapePath { shape: false, .. })) => {
                    let text = super::serialize::path_data(&form).filter(|t| t.len() <= 16 * 1024).ok_or(())?;
                    Ok(Sv::Motion(Some(MotionPath::new(Route::Path(text.into()), area))))
                }
                route => Ok(Sv::Route(Rc::new((route, area)))),
            }
        }
        Syn::OffsetRotate => {
            let direction = |i: &mut Parser| ident_in(i, |s| matches!(s, "auto" | "reverse"));
            let mut word = direction(input).ok();
            let angle = input.try_parse(parse_angle).ok();
            if word.is_none() {
                word = direction(input).ok();
            }
            if word.is_none() && angle.is_none() {
                return Err(());
            }
            let turn = if word.as_deref() == Some("reverse") { 180.0 } else { 0.0 };
            Ok(Sv::OffsetRotate(word.is_some(), angle.unwrap_or(0.0) + turn))
        }
        Syn::OffsetAnchor => kw(input, &["auto"]).or_else(|_| parse_longhand(Syn::Position2, input, quirk)),
        Syn::OffsetPosition => kw(input, &["auto", "normal"]).or_else(|_| parse_longhand(Syn::Position2, input, quirk)),
        Syn::ClipRect => parse_clip_rect(input, quirk).map(Sv::ClipRect),
        Syn::BorderSlice => {
            let fill = |i: &mut Parser| i.try_parse(|i| kw(i, &["fill"])).ok();
            let before = fill(input);
            let one = |i: &mut Parser| {
                i.try_parse(|i| parse_longhand(Syn::NumNN, i, false)).or_else(|_| match parse_len_nonneg(i, true)? {
                    l @ Len::Pct(_) => Ok(Sv::Len(l)),
                    _ => Err(()),
                })
            };
            let mut list = one_to_four(input, one)?;
            list.extend(before.or_else(|| fill(input)));
            Ok(Sv::List(list))
        }
        Syn::BorderEdges(width) => {
            let one = |i: &mut Parser| {
                if width {
                    if let Ok(auto) = i.try_parse(|i| kw(i, &["auto"])) {
                        return Ok(auto);
                    }
                }
                i.try_parse(|i| parse_longhand(Syn::NumNN, i, false)).or_else(|_| parse_len_nonneg(i, width).map(Sv::Len))
            };
            one_to_four(input, one).map(Sv::List)
        }
        Syn::BorderRepeat => {
            let x = parse_longhand(kw!(BorderRepeat), input, false)?;
            let y = input.try_parse(|i| parse_longhand(kw!(BorderRepeat), i, false)).unwrap_or_else(|_| x.clone());
            Ok(Sv::List(vec![x, y]))
        }
        Syn::Filter => parse_filters(input).map(Sv::Filters),
        Syn::Transform => parse_transform(input).map(Sv::Transform),
        Syn::Origin => {
            let (x, y) = parse_position(input, 2)?;
            let z = input.try_parse(|i| parse_len(i, false, false)).unwrap_or(Len::ZERO);
            Ok(Sv::Origin([x, y, z]))
        }
        // `translate`, `rotate`, and `scale` are lists with one function. `none` is an empty list.
        Syn::Translate => {
            if ident_in(input, |s| s == "none").is_ok() {
                return Ok(Sv::Transform(Vec::new()));
            }
            let x = parse_len(input, true, false)?;
            let y = input.try_parse(|i| parse_len(i, true, false)).unwrap_or(Len::ZERO);
            let z = input.try_parse(|i| parse_len(i, false, false)).unwrap_or(Len::ZERO);
            Ok(Sv::Transform(vec![TransformOp::Translate3(x, y, z)]))
        }
        Syn::Rotate => {
            if ident_in(input, |s| s == "none").is_ok() {
                return Ok(Sv::Transform(Vec::new()));
            }
            let axis = |i: &mut Parser| {
                let name = ident_in(i, |s| matches!(s, "x" | "y" | "z"));
                if let Ok(name) = name {
                    return Ok(match name.as_str() {
                        "x" => [1.0, 0.0, 0.0],
                        "y" => [0.0, 1.0, 0.0],
                        _ => [0.0, 0.0, 1.0],
                    });
                }
                i.try_parse(|i| -> PR<[f32; 3]> { Ok([parse_number(i)?, parse_number(i)?, parse_number(i)?]) })
            };
            let before = axis(input);
            // A zero without a unit is not an angle here.
            if input.try_parse(|i| i.expect_number()).is_ok() {
                return Err(());
            }
            let angle = parse_angle(input)?;
            let axis = before.or_else(|_| axis(input)).unwrap_or([0.0, 0.0, 1.0]);
            Ok(Sv::Transform(vec![TransformOp::Rotate3(axis, angle)]))
        }
        Syn::Scale => {
            if ident_in(input, |s| s == "none").is_ok() {
                return Ok(Sv::Transform(Vec::new()));
            }
            let x = parse_number_or_percent(input)?;
            let y = input.try_parse(parse_number_or_percent).unwrap_or(x);
            let z = input.try_parse(parse_number_or_percent).unwrap_or(1.0);
            Ok(Sv::Transform(vec![TransformOp::Scale3([x, y, z])]))
        }
        Syn::Perspective => kw(input, &["none"]).or_else(|_| parse_len_nonneg(input, false).map(Sv::Len)),
        Syn::Content => kw(input, &["normal", "none"]).or_else(|_| parse_content(input).map(Sv::Content)),
        // `none`, a string, the name of a counter style, or `symbols()`. Each name is valid: a name without an
        // `@counter-style` rule is `decimal` (CSS Counter Styles 3, section 2).
        Syn::ListType => ident_in(input, |s| s == "none")
            .map(Sv::Kw)
            .or_else(|_| input.try_parse(|i| i.expect_string_cloned().map(|s| Sv::Str(s.to_string())).map_err(|_| ())))
            .or_else(|_| super::counter::parse_counter_style(input).map(Sv::CounterStyle)),
        Syn::Counters(default) => {
            if ident_in(input, |s| s == "none").is_ok() {
                return Ok(Sv::Counters(Vec::new()));
            }
            let mut list = Vec::new();
            while let Ok(name) = input.try_parse(|i| i.expect_ident_cloned()) {
                let n = input.try_parse(|i| parse_integer(i, i32::MIN)).unwrap_or(default);
                list.push((name.to_string(), n));
            }
            if list.is_empty() {
                return Err(());
            }
            Ok(Sv::Counters(list))
        }
        Syn::ContainerNames => {
            if ident_in(input, |s| s == "none").is_ok() {
                return Ok(Sv::Names(Vec::new()));
            }
            let mut list: Vec<Rc<str>> = Vec::new();
            while let Ok(name) = input.try_parse(|i| i.expect_ident().map_err(|_| ()).and_then(|s| if super::container::is_name(s) { Ok(Rc::from(&**s)) } else { Err(()) })) {
                list.push(name);
            }
            if list.is_empty() { Err(()) } else { Ok(Sv::Names(list)) }
        }
        Syn::Quotes => kw(input, &["auto", "none"]).or_else(|_| {
            let mut pairs = Vec::new();
            while let Ok(open) = input.try_parse(|i| i.expect_string_cloned()) {
                let close = input.expect_string_cloned().map_err(|_| ())?;
                pairs.push((open.to_string(), close.to_string()));
            }
            if pairs.is_empty() {
                return Err(());
            }
            Ok(Sv::Quotes(pairs))
        }),
        Syn::Ratio => {
            let ratio = |i: &mut Parser| -> PR<[f32; 2]> {
                let side = |i: &mut Parser| parse_number_in(i, 0.0, f32::INFINITY);
                let w = side(i)?;
                let h = if i.try_parse(|i| i.expect_delim('/')).is_ok() { side(i)? } else { 1.0 };
                Ok([w, h])
            };
            let mut auto = ident_in(input, |s| s == "auto").is_ok();
            let r = input.try_parse(ratio).ok();
            if !auto && r.is_some() {
                auto = ident_in(input, |s| s == "auto").is_ok();
            }
            match r {
                Some(v) => Ok(Sv::Ratio(auto, Some(v))),
                None if auto => Ok(Sv::Ratio(true, None)),
                None => Err(()),
            }
        }
        Syn::VAlign => kw(
            input,
            &[
                "baseline",
                "sub",
                "super",
                "top",
                "text-top",
                "middle",
                "bottom",
                "text-bottom",
                "-webkit-baseline-middle",
            ],
        )
        .or_else(|_| parse_len(input, true, false).map(Sv::Len)),
        Syn::DecorLine => {
            if ident_in(input, |s| s == "none").is_ok() {
                return Ok(Sv::DecorLines(0));
            }
            let mut bits = 0;
            while let Ok(s) = ident_in(input, |s| {
                matches!(s, "underline" | "overline" | "line-through" | "blink")
            }) {
                let bit = decor_bit(&s);
                if bits & bit != 0 {
                    return Err(());
                }
                bits |= bit;
            }
            if bits == 0 {
                return Err(());
            }
            Ok(Sv::DecorLines(bits))
        }
        Syn::SnapType => {
            let axis = ident_in(input, |s| matches!(s, "none" | "x" | "y" | "block" | "inline" | "both"))?;
            let strict = axis != "none" && ident_in(input, |s| matches!(s, "mandatory" | "proximity")).is_ok_and(|s| s == "mandatory");
            Ok(Sv::Kw(if strict { axis + " mandatory" } else { axis }))
        }
        Syn::SnapAlign => {
            let one = |i: &mut Parser| ident_in(i, |s| SnapAlign::from_kw(s).is_some());
            let block = one(input)?;
            let inline = one(input).unwrap_or_else(|_| block.clone());
            Ok(Sv::Kw(if block == inline { block } else { format!("{block} {inline}") }))
        }
        Syn::ScrollPadding => kw(input, &["auto"]).or_else(|_| parse_len_nonneg(input, true).map(Sv::Len)),
        Syn::Contain => {
            let first = ident_in(input, |s| matches!(s, "none" | "strict" | "content") || Contain::bit(s).is_some())?;
            let Some(mut bits) = Contain::bit(&first) else { return Ok(Sv::Kw(first)) };
            while let Ok(s) = ident_in(input, |s| Contain::bit(s).is_some()) {
                let more = Contain::bit(&s).ok_or(())?;
                let sizes = Contain::SIZE | Contain::INLINE_SIZE;
                if bits & more != 0 || (more & sizes != 0 && bits & sizes != 0) {
                    return Err(());
                }
                bits |= more;
            }
            Ok(Sv::Kw(Contain(bits).words()))
        }
        Syn::IntrinsicSize => {
            let auto = ident_in(input, |s| s == "auto").is_ok();
            let length = match ident_in(input, |s| s == "none") {
                Ok(_) => None,
                Err(_) => Some(parse_len_nonneg(input, false)?),
            };
            Ok(Sv::IntrinsicSize(auto, length))
        }
        Syn::ClipMargin => {
            let edge = |i: &mut Parser| ident_in(i, |s| matches!(s, "content-box" | "padding-box" | "border-box"));
            let before = edge(input).ok();
            let length = input.try_parse(|i| parse_len(i, false, false)).ok();
            let edge = if before.is_none() { edge(input).ok() } else { before };
            if edge.is_none() && length.is_none() {
                return Err(());
            }
            let edge = edge.and_then(|e| BgBox::from_kw(&e)).unwrap_or(BgBox::PaddingBox);
            Ok(Sv::ClipMargin(edge, length.unwrap_or(Len::ZERO)))
        }
        Syn::WillChange => {
            if ident_in(input, |s| s == "auto").is_ok() {
                return Ok(Sv::WillChange(Rc::from(Vec::new())));
            }
            let mut names: Vec<Rc<str>> = Vec::new();
            loop {
                let name = input.expect_ident().map_err(|_| ())?;
                if ["auto", "none", "all", "will-change", "default", "initial", "inherit", "unset", "revert", "revert-layer"].iter().any(|w| name.eq_ignore_ascii_case(w)) {
                    return Err(());
                }
                names.push(Rc::from(&**name));
                if input.try_parse(|i| i.expect_comma()).is_err() {
                    return Ok(Sv::WillChange(Rc::from(names)));
                }
            }
        }
        Syn::Zoom => {
            if let Ok(s) = ident_in(input, |s| s == "normal") {
                return Ok(Sv::Kw(s));
            }
            let percent = input.try_parse(|i| i.expect_percentage()).ok();
            let value = if let Some(p) = percent { p } else { parse_number(input)? };
            if value < 0.0 {
                return Err(());
            }
            Ok(if percent.is_some() { Sv::Len(Len::Pct(value)) } else { Sv::Num(value) })
        }
        Syn::Alternates => kw(input, &["normal"]).or_else(|_| {
            let mut list = Vec::new();
            while !input.is_exhausted() {
                let Ok(part) = input.try_parse(super::feature_values::alternate) else { break };
                super::feature_values::add_alternate(&mut list, part)?;
            }
            if list.is_empty() { Err(()) } else { Ok(Sv::Alternates(list.into())) }
        }),
        Syn::InitialLetter => kw(input, &["normal"]).or_else(|_| {
            let word = |i: &mut Parser| ident_in(i, |s| matches!(s, "drop" | "raise"));
            let before = word(input).ok();
            let size = parse_number_in(input, 1.0, f32::MAX)?;
            let after = if before.is_none() { word(input).ok() } else { None };
            Ok(Sv::InitialLetter(InitialLetter {
                size,
                sink: match before.or(after).as_deref() {
                    Some("raise") => Sink::Raise,
                    Some(_) => Sink::Drop,
                    None => input.try_parse(|i| parse_integer(i, 1)).map_or(Sink::Auto, |n| Sink::Lines(n as u32)),
                },
            }))
        }),
        Syn::DecorInset => kw(input, &["auto"]).or_else(|_| {
            let start = parse_len(input, true, quirk)?;
            let end = input.try_parse(|i| parse_len(i, true, quirk)).unwrap_or_else(|_| start.clone());
            Ok(Sv::Pair(start, end))
        }),
        Syn::DecorThickness => kw(input, &["auto", "from-font"]).or_else(|_| parse_len(input, true, false).map(Sv::Len)),
        Syn::TwoColors => kw(input, &["auto"]).or_else(|_| {
            Ok(Sv::List(vec![parse_longhand(Syn::Color, input, false)?, parse_longhand(Syn::Color, input, false)?]))
        }),
        Syn::Gutter => kw(input, &["auto"]).or_else(|_| {
            let both = ident_in(input, |s| s == "both-edges").is_ok();
            ident_in(input, |s| s == "stable")?;
            let both = both || ident_in(input, |s| s == "both-edges").is_ok();
            Ok(kwv(if both { "stable both-edges" } else { "stable" }))
        }),
        Syn::AutoLp => kw(input, &["auto"]).or_else(|_| parse_len(input, true, false).map(Sv::Len)),
        Syn::TabSize => input
            .try_parse(|i| parse_number(i).and_then(|n| if n >= 0.0 { Ok(Sv::Num(n)) } else { Err(()) }))
            .or_else(|_| parse_len_nonneg(input, false).map(Sv::Len)),
        Syn::Indent => {
            let (mut length, mut words) = (None, Vec::new());
            loop {
                if let Ok(word) = ident_in(input, |s| matches!(s, "hanging" | "each-line")) {
                    let word = Sv::Kw(word);
                    if words.contains(&word) {
                        return Err(());
                    }
                    words.push(word);
                } else if length.is_none() && !input.is_exhausted() {
                    length = Some(Sv::Len(parse_len(input, true, quirk)?));
                } else {
                    break;
                }
            }
            let length = length.ok_or(())?;
            Ok(if words.is_empty() { length } else { Sv::List([vec![length], words].concat()) })
        }
        Syn::TextOverflow => kw(input, &["clip", "ellipsis"]).or_else(|_| input.expect_string_cloned().map(|s| Sv::Str(s.to_string())).map_err(|_| ())),
        Syn::AutoString => kw(input, &["auto"]).or_else(|_| input.expect_string_cloned().map(|s| Sv::Str(s.to_string())).map_err(|_| ())),
        Syn::LineClamp => kw(input, &["none"]).or_else(|_| match input.expect_integer() {
            Ok(i) if i >= 1 => Ok(Sv::Num(i as f32)),
            _ => Err(()),
        }),
        Syn::Words(alone, groups) => kw(input, alone).or_else(|_| {
            let mut found: Vec<Option<String>> = vec![None; groups.len()];
            while let Ok(word) = ident_in(input, |s| groups.iter().any(|g| g.contains(&s))) {
                let group = groups.iter().position(|g| g.contains(&word.as_str())).ok_or(())?;
                if found[group].replace(word).is_some() {
                    return Err(());
                }
            }
            let words: Vec<String> = found.into_iter().flatten().collect();
            if words.is_empty() { Err(()) } else { Ok(Sv::Kw(words.join(" "))) }
        }),
        Syn::FontStretch => super::font_face::parse_stretch(input).map(Sv::Num).ok_or(()),
        Syn::Tags(features) => kw(input, &["normal"]).or_else(|_| {
            let entry = if features { super::font_face::feature_entry } else { super::font_face::variation_entry };
            input.parse_comma_separated(entry).map(Sv::Tags).map_err(|_| ())
        }),
        Syn::SizeAdjust => kw(input, &["none", "from-font"]).or_else(|_| {
            let named = ident_in(input, |s| s == "ex-height").is_ok();
            if named && ident_in(input, |s| s == "from-font").is_ok() {
                return Ok(kwv("from-font"));
            }
            parse_number(input).and_then(|n| if n >= 0.0 { Ok(Sv::Num(n)) } else { Err(()) })
        }),
        Syn::TouchAction => {
            use crate::style::TouchAction as T;
            let first = ident_in(input, |s| T::bits(s).is_some())?;
            let mut bits = T::bits(&first).ok_or(())?;
            if matches!(first.as_str(), "auto" | "none" | "manipulation") {
                return Ok(Sv::TouchAction(bits));
            }
            // One value for each axis, and `pinch-zoom`.
            while let Ok(s) = ident_in(input, |s| s.starts_with("pan-") || s == "pinch-zoom") {
                let more = T::bits(&s).ok_or(())?;
                if [T::X, T::Y, T::PINCH].iter().any(|axis| bits & axis != 0 && more & axis != 0) {
                    return Err(());
                }
                bits |= more;
            }
            Ok(Sv::TouchAction(bits))
        }
        Syn::RubyPosition => {
            let (mut alternate, mut side) = (false, None);
            while let Ok(s) = ident_in(input, |s| matches!(s, "alternate" | "over" | "under")) {
                match s.as_str() {
                    "alternate" if !alternate => alternate = true,
                    "over" | "under" if side.is_none() => side = Some(s),
                    _ => return Err(()),
                }
            }
            match (alternate, side.as_deref()) {
                (false, None) => Err(()),
                (false, Some(side)) => Ok(kwv(side)),
                (true, Some("under")) => Ok(kwv("alternate under")),
                (true, _) => Ok(kwv("alternate")),
            }
        }
        Syn::Emphasis => {
            if let Ok(s) = input.try_parse(|i| i.expect_string().map(|s| s.to_string())) {
                return Ok(Sv::Str(s));
            }
            if ident_in(input, |s| s == "none").is_ok() {
                return Ok(kwv("none"));
            }
            let (mut fill, mut shape) = (None, None);
            while let Ok(s) = ident_in(input, |s| matches!(s, "filled" | "open") || EmphasisShape::from_kw(s).is_some()) {
                let slot = if matches!(s.as_str(), "filled" | "open") { &mut fill } else { &mut shape };
                if slot.replace(s).is_some() {
                    return Err(());
                }
            }
            match (fill, shape) {
                (None, None) => Err(()),
                (None, Some(one)) | (Some(one), None) => Ok(Sv::Kw(one)),
                (Some(fill), Some(shape)) => Ok(Sv::Kw(format!("{fill} {shape}"))),
            }
        }
        Syn::EmphasisPosition => {
            let (mut side, mut vertical) = (None, None);
            while let Ok(s) = ident_in(input, |s| matches!(s, "over" | "under" | "left" | "right")) {
                let slot = if matches!(s.as_str(), "over" | "under") { &mut side } else { &mut vertical };
                if slot.replace(s).is_some() {
                    return Err(());
                }
            }
            let side = side.ok_or(())?;
            Ok(Sv::Kw(if vertical.as_deref() == Some("left") { format!("{side} left") } else { side }))
        }
        Syn::Hanging => {
            if ident_in(input, |s| s == "none").is_ok() {
                return Ok(kwv("none"));
            }
            let mut found = [false; 4];
            while let Ok(s) = ident_in(input, |s| crate::style::HangingPunctuation::WORDS.contains(&s)) {
                let i = crate::style::HangingPunctuation::WORDS.iter().position(|w| *w == s).ok_or(())?;
                if std::mem::replace(&mut found[i], true) {
                    return Err(());
                }
            }
            if found == [false; 4] || (found[1] && found[2]) {
                return Err(());
            }
            let words: Vec<&str> = crate::style::HangingPunctuation::WORDS.iter().zip(found).filter(|(_, f)| *f).map(|(w, _)| *w).collect();
            Ok(Sv::Kw(words.join(" ")))
        }
        Syn::BoxEdge => {
            let over = ident_in(input, |s| matches!(s, "auto" | "text" | "cap" | "ex"))?;
            if over == "auto" {
                return Ok(Sv::Kw(over));
            }
            let under = ident_in(input, |s| matches!(s, "text" | "alphabetic"));
            match under {
                // One word is the value of the two edges, and only `text` is a value of both.
                Err(()) if over != "text" => Err(()),
                Err(()) => Ok(Sv::Kw(over)),
                Ok(under) if over == under => Ok(Sv::Kw(over)),
                Ok(under) => Ok(Sv::Kw(format!("{over} {under}"))),
            }
        }
        Syn::UnderlinePosition => {
            if ident_in(input, |s| s == "auto").is_ok() {
                return Ok(kwv("auto"));
            }
            let (mut under, mut side) = (None, None);
            while let Ok(s) = ident_in(input, |s| matches!(s, "under" | "left" | "right")) {
                let slot = if s == "under" { &mut under } else { &mut side };
                if slot.replace(s).is_some() {
                    return Err(());
                }
            }
            match (under, side) {
                (None, None) => Err(()),
                (None, Some(one)) | (Some(one), None) => Ok(Sv::Kw(one)),
                (Some(under), Some(side)) => Ok(Sv::Kw(format!("{under} {side}"))),
            }
        }
        Syn::Gap => kw(input, &["normal"]).or_else(|_| parse_len_nonneg(input, true).map(Sv::Len)),
        Syn::Lines => parse_integer(input, 1).map(|i| Sv::Num(i as f32)),
        Syn::ColumnCount => kw(input, &["auto"]).or_else(|_| parse_integer(input, 1).map(|i| Sv::Num(i as f32))),
        Syn::Rule(rule) => Ok(gap_values(parse_gap_list(input, |i| parse_longhand(rule.value(), i, quirk))?)),
        Syn::MarginTrim => {
            let first = ident_in(input, |s| MarginTrim::from_kw(s).is_some())?;
            let other = match first.as_str() {
                "block-start" => "block-end",
                "block-end" => "block-start",
                _ => return Ok(Sv::Kw(first)),
            };
            Ok(if ident_in(input, |s| s == other).is_ok() { kwv("block") } else { Sv::Kw(first) })
        }
        Syn::RuleInset => kw(input, &["overlap-join"]).or_else(|_| parse_len(input, true, false).map(Sv::Len)),
        Syn::Reflect => {
            // Chrome does not accept `none`, the initial value.
            let side = ident_in(input, |s| ReflectSide::from_kw(s).is_some())?;
            let mut mask = mask_box_initial().map(|(_, v)| v);
            let offset = input.try_parse(|i| parse_len(i, true, false));
            if let Ok(image) = input.try_parse(|i| if offset.is_ok() { box_image(i) } else { Err(()) }) {
                mask.iter_mut().zip(with_fill(image)).for_each(|(v, new)| if let Some(new) = new { *v = new });
            }
            let offset = offset.unwrap_or(Len::ZERO);
            Ok(Sv::Reflect(side, offset, Box::new(mask)))
        }
        Syn::ColumnWidth => kw(input, &["auto"]).or_else(|_| parse_len_nonneg(input, false).map(Sv::Len)),
        Syn::Tracks => grid::parse_track_list(input).map(|l| Sv::Tracks(Rc::new(l))),
        Syn::AutoTracks => grid::parse_auto_tracks(input).map(Sv::AutoTracks),
        Syn::Areas => grid::parse_areas(input).map(|a| Sv::Areas(Rc::new(a))),
        Syn::GridLine => grid::parse_grid_line(input).map(Sv::GridLine),
        Syn::AutoFlow => grid::parse_auto_flow(input).map(Sv::AutoFlow),
    }
}

/// Parses the list form of `content`: strings, `attr()`, `counter()`, `counters()`, the quote keywords, and images.
fn parse_content(input: &mut Parser) -> PR<Vec<ContentItem>> {
    let mut items = Vec::new();
    loop {
        if let Ok(s) = input.try_parse(|i| i.expect_string_cloned()) {
            items.push(ContentItem::Text(s.to_string()));
            continue;
        }
        if let Ok(url) = input.try_parse(|i| i.expect_url()) {
            items.push(ContentItem::Image(url.to_string()));
            continue;
        }
        if let Ok(k) = ident_in(input, |s| matches!(s, "open-quote" | "close-quote" | "no-open-quote" | "no-close-quote")) {
            items.push(match k.as_str() {
                "open-quote" => ContentItem::OpenQuote,
                "close-quote" => ContentItem::CloseQuote,
                "no-open-quote" => ContentItem::NoOpenQuote,
                _ => ContentItem::NoCloseQuote,
            });
            continue;
        }
        let Ok(name) = input.try_parse(|i| i.expect_function().map(|n| n.to_ascii_lowercase())) else { break };
        let item = input
            .parse_nested_block(|i| {
                let style = |i: &mut Parser| -> PR<CounterStyle> {
                    if i.try_parse(|i| i.expect_comma()).is_err() {
                        return Ok(CounterStyle::named("decimal"));
                    }
                    super::counter::parse_counter_style(i)
                };
                let r: PR<ContentItem> = (|| match name.as_str() {
                    "counter" => {
                        let counter = i.expect_ident_cloned().map_err(|_| ())?.to_string();
                        Ok(ContentItem::Counter(counter, style(i)?))
                    }
                    "counters" => {
                        let counter = i.expect_ident_cloned().map_err(|_| ())?.to_string();
                        i.expect_comma().map_err(|_| ())?;
                        let separator = i.expect_string_cloned().map_err(|_| ())?.to_string();
                        Ok(ContentItem::Counters(counter, separator, style(i)?))
                    }
                    _ => Err(()),
                })();
                let r = r.and_then(|v| i.expect_exhausted().map(|_| v).map_err(|_| ()));
                r.map_err(|_| i.new_custom_error::<(), ()>(()))
            })
            .map_err(|_| ())?;
        items.push(item);
    }
    if items.is_empty() {
        return Err(());
    }
    // The text for speech.
    if input.try_parse(|i| i.expect_delim('/')).is_ok() {
        items.push(ContentItem::Alt(input.expect_string_cloned().map_err(|_| ())?.to_string()));
        while let Ok(text) = input.try_parse(|i| i.expect_string_cloned()) {
            items.push(ContentItem::Alt(text.to_string()));
        }
    }
    Ok(items)
}

fn decor_bit(s: &str) -> u8 {
    match s {
        "underline" => DecorLines::UNDERLINE,
        "overline" => DecorLines::OVERLINE,
        "line-through" => DecorLines::LINE_THROUGH,
        "blink" => DecorLines::BLINK,
        _ => 0,
    }
}

/// True for the name of a generic font family, in each case.
fn is_generic(name: &str) -> bool {
    const NAMES: [&str; 14] = [
        "serif", "sans-serif", "monospace", "cursive", "fantasy", "math", "system-ui", "ui-sans-serif", "ui-serif", "ui-monospace", "ui-rounded",
        "-apple-system", "blinkmacsystemfont", "-webkit-body",
    ];
    NAMES.iter().any(|n| n.eq_ignore_ascii_case(name))
}

/// The families of an `@font-feature-values` rule. A generic family is not valid.
pub(super) fn families_of_rule(input: &mut Parser) -> Option<Vec<String>> {
    let list = parse_families(input).ok()?;
    (!list.iter().any(|f| is_generic(f))).then_some(list)
}

fn parse_families(input: &mut Parser) -> PR<Vec<String>> {
    let mut out = Vec::new();
    loop {
        if let Ok(s) = input.try_parse(|i| i.expect_string_cloned()) {
            // The quotation marks stay at the name of a generic family: it is the name of a font.
            out.push(if is_generic(&s) { format!("\"{s}\"") } else { s.to_string() });
        } else {
            let mut name = input.expect_ident().map_err(|_| ())?.to_string();
            while let Ok(more) = input.try_parse(|i| i.expect_ident_cloned()) {
                name.push(' ');
                name.push_str(&more);
            }
            if is_wide_keyword(&name) {
                return Err(());
            }
            // A generic name is in lower case, so that the host can compare it.
            out.push(match is_generic(&name) {
                true if name.eq_ignore_ascii_case("BlinkMacSystemFont") => "system-ui".to_string(),
                true => name.to_ascii_lowercase(),
                false => name,
            });
        }
        if input.try_parse(|i| i.expect_comma()).is_err() {
            break;
        }
    }
    Ok(out)
}

/// Parses the value of one layer of a background property.
fn parse_layer(layer: LayerSyn, input: &mut Parser) -> PR<Sv> {
    sourced(input, |i| parse_layer_value(layer, i))
}

fn parse_layer_value(layer: LayerSyn, input: &mut Parser) -> PR<Sv> {
    match layer {
        LayerSyn::Image => parse_image(input).map(Sv::Image),
        LayerSyn::Position => {
            let start = input.position();
            let (x, y) = parse_position(input, 4)?;
            SOURCES.with(|s| {
                if let Some(list) = s.borrow_mut().as_mut() {
                    let (a, b) = super::serialize::position_axes(input.slice_from(start));
                    list.extend([(Sv::Len(x.clone()), a), (Sv::Len(y.clone()), b)]);
                }
            });
            Ok(Sv::Pair(x, y))
        }
        LayerSyn::Axis(vertical) => {
            let ends = if vertical { ["top", "bottom"] } else { ["left", "right"] };
            let Ok(word) = ident_in(input, |s| s == "center" || ends.contains(&s)) else { return parse_len(input, true, false).map(Sv::Len) };
            let offset = if word == "center" { None } else { input.try_parse(|i| parse_len(i, true, false)).ok() };
            Ok(Sv::Len(match (word.as_str(), offset) {
                ("center", _) => Len::Pct(0.5),
                (word, offset) if word == ends[0] => offset.unwrap_or(Len::Pct(0.0)),
                (_, Some(offset)) => Len::Calc(Box::new(super::math::Calc::from_end(&[offset]))),
                _ => Len::Pct(1.0),
            }))
        }
        LayerSyn::Size => parse_longhand(Syn::BgSize, input, false),
        LayerSyn::Repeat => {
            if let Ok(s) = ident_in(input, |s| matches!(s, "repeat-x" | "repeat-y")) {
                let (x, y) = if s == "repeat-x" { (RepeatMode::Repeat, RepeatMode::NoRepeat) } else { (RepeatMode::NoRepeat, RepeatMode::Repeat) };
                return Ok(Sv::Repeat(x, y));
            }
            let mode = |i: &mut Parser| ident_in(i, |s| RepeatMode::from_kw(s).is_some()).and_then(|s| RepeatMode::from_kw(&s).ok_or(()));
            let x = mode(input)?;
            let y = input.try_parse(mode).unwrap_or(x);
            Ok(Sv::Repeat(x, y))
        }
        LayerSyn::Box => ident_in(input, |s| !matches!(s, "text" | "no-clip") && BgBox::from_kw(s).is_some()).map(Sv::Kw),
        LayerSyn::Clip => ident_in(input, |s| s != "no-clip" && BgBox::from_kw(s).is_some()).map(Sv::Kw),
        LayerSyn::MaskBox | LayerSyn::MaskClip => {
            let clip = matches!(layer, LayerSyn::MaskClip);
            // The boxes of SVG have a box of CSS for an element of HTML (CSS Masking 1, section 7.5).
            let s = ident_in(input, |s| matches!(s, "border-box" | "padding-box" | "content-box" | "fill-box" | "stroke-box" | "view-box") || (clip && s == "no-clip"))?;
            Ok(Sv::Kw(match s.as_str() {
                "fill-box" => "content-box".to_string(),
                "stroke-box" | "view-box" => "border-box".to_string(),
                _ => s,
            }))
        }
        LayerSyn::MaskComposite => {
            // The old names of `-webkit-mask-composite` are operators for pictures. A mask has only one channel,
            // so four of them are the operators of `mask-composite`.
            let s = ident_in(input, |s| MaskComposite::from_kw(s).is_some() || matches!(s, "source-over" | "source-out" | "source-in" | "xor"))?;
            Ok(Sv::Kw(match s.as_str() {
                "source-over" => "add".to_string(),
                "source-out" => "subtract".to_string(),
                "source-in" => "intersect".to_string(),
                "xor" => "exclude".to_string(),
                _ => s,
            }))
        }
        // The layers of a background have no `plus-lighter`.
        LayerSyn::Blend => ident_in(input, |s| s != "plus-lighter" && crate::paint::BlendMode::from_kw(s).is_some()).map(Sv::Kw),
        LayerSyn::MaskMode => ident_in(input, |s| MaskMode::from_kw(s).is_some()).map(Sv::Kw),
        LayerSyn::Attachment => ident_in(input, |s| BgAttachment::from_kw(s).is_some()).map(Sv::Kw),
    }
}

pub(super) fn parse_image(input: &mut Parser) -> PR<BgImage> {
    if ident_in(input, |s| s == "none").is_ok() {
        return Ok(BgImage::None);
    }
    if let Ok(url) = input.try_parse(|i| i.expect_url()) {
        return Ok(BgImage::Url(url.to_string()));
    }
    let name = input
        .expect_function()
        .map_err(|_| ())?
        .to_ascii_lowercase();
    if matches!(name.as_str(), "image-set" | "-webkit-image-set") {
        return input
            .parse_nested_block(|i| parse_image_set(i).map_err(|_| i.new_custom_error::<(), ()>(())))
            .map_err(|_| ());
    }
    if name == "-webkit-gradient" {
        return input
            .parse_nested_block(|i| parse_point_gradient(i).map_err(|_| i.new_custom_error::<(), ()>(())))
            .map_err(|_| ())
            .map(|g| BgImage::Gradient(Rc::new(g)));
    }
    let (webkit, name) = name.strip_prefix("-webkit-").map_or((false, name.as_str()), |rest| (true, rest));
    let (repeating, base) = name.strip_prefix("repeating-").map_or((false, name), |rest| (true, rest));
    let parse: fn(&mut Parser, &mut Option<Interpolation>) -> PR<GradientKind> = match (base, webkit) {
        ("linear-gradient", false) => |i, m| parse_linear_direction(i, m, false),
        ("linear-gradient", true) => |i, m| parse_linear_direction(i, m, true),
        ("radial-gradient", false) => parse_radial_shape,
        ("radial-gradient", true) => |i, _| parse_webkit_radial(i),
        ("conic-gradient", false) => parse_conic_shape,
        _ => return Err(()),
    };
    let conic = base == "conic-gradient";
    input
        .parse_nested_block(|i| {
            let mut method = None;
            let r = parse(i, &mut method).and_then(|kind| {
                let stops = parse_stops(i, conic, webkit)?;
                i.expect_exhausted().map(|_| Gradient { kind, stops, repeating, method, webkit }).map_err(|_| ())
            });
            r.map_err(|_| i.new_custom_error::<(), ()>(()))
        })
        .map_err(|_| ())
        .map(|g| BgImage::Gradient(Rc::new(g)))
}

/// Parses the arguments of `-webkit-gradient()`: `linear, <point>, <point>` or `radial, <point>, <radius>, <point>, <radius>`,
/// and the stops `from()`, `to()`, and `color-stop()`. A point has numbers of pixels, percentages, or keywords.
fn parse_point_gradient(input: &mut Parser) -> PR<Gradient> {
    let comma = |i: &mut Parser| i.expect_comma().map_err(|_| ());
    let radial = match input.expect_ident().map_err(|_| ())?.as_ref() {
        "linear" => false,
        "radial" => true,
        _ => return Err(()),
    };
    let axis = |i: &mut Parser, first: &str, last: &str| -> PR<Len> {
        if let Ok(word) = ident_in(i, |s| s == first || s == last || s == "center") {
            return Ok(Len::Pct(if word == first { 0.0 } else if word == last { 1.0 } else { 0.5 }));
        }
        i.try_parse(parse_percentage).map(Len::Pct).or_else(|()| parse_number(i).map(Len::Px))
    };
    let point = |i: &mut Parser| -> PR<[Len; 2]> {
        comma(i)?;
        Ok([axis(i, "left", "right")?, axis(i, "top", "bottom")?])
    };
    let radius = |i: &mut Parser| -> PR<f32> {
        comma(i)?;
        parse_number(i).ok().filter(|r| *r >= 0.0).ok_or(())
    };
    let from = point(input)?;
    let first = if radial { Some(radius(input)?) } else { None };
    let to = point(input)?;
    let radii = match first {
        Some(r) => Some([r, radius(input)?]),
        None => None,
    };
    let mut stops = Vec::new();
    while !input.is_exhausted() {
        comma(input)?;
        let name = input.expect_function().map_err(|_| ())?.to_ascii_lowercase();
        let stop = input.parse_nested_block(|i| {
            let stop = (|| {
                let position = match name.as_str() {
                    "from" => None,
                    "to" => Some(Len::Px(1.0)),
                    "color-stop" => {
                        let v = i.try_parse(parse_percentage).or_else(|()| parse_number(i))?;
                        comma(i)?;
                        Some(Len::Pct(v))
                    }
                    _ => return Err(()),
                };
                Ok(GradientStop::Color(parse_color(i)?, position))
            })();
            stop.map_err(|()| i.new_custom_error::<(), ()>(()))
        });
        stops.push(stop.map_err(|_| ())?);
    }
    Ok(Gradient { kind: GradientKind::Points { from, to, radii }, stops, repeating: false, method: None, webkit: true })
}

/// Parses the options of `image-set()`. An option is an image or a string, with a resolution and a type.
fn parse_image_set(input: &mut Parser) -> PR<BgImage> {
    let mut options = Vec::new();
    loop {
        let image = match input.try_parse(|i| i.expect_string_cloned()) {
            Ok(url) => BgImage::Url(url.to_string()),
            Err(_) => match input.try_parse(parse_image)? {
                BgImage::None | BgImage::Set(..) => return Err(()),
                image => image,
            },
        };
        let (mut density, mut kind) = (None, None);
        loop {
            if density.is_none() {
                if let Ok(d) = input.try_parse(parse_resolution) {
                    density = Some(d);
                    continue;
                }
            }
            if kind.is_none() && input.try_parse(|i| i.expect_function_matching("type")).is_ok() {
                let text = input.parse_nested_block(|i| i.expect_string_cloned().map_err(cssparser::ParseError::<()>::from));
                kind = Some(text.map_err(|_| ())?.to_string());
                continue;
            }
            break;
        }
        options.push(SetOption { image, density: density.unwrap_or(1.0), kind });
        if input.is_exhausted() {
            return Ok(BgImage::Set(Rc::new(ImageSet { options, used: 0 })));
        }
        input.expect_comma().map_err(|_| ())?;
    }
}

/// Parses a resolution that is not negative. The result is in `dppx`.
fn parse_resolution(input: &mut Parser) -> PR<f32> {
    let cssparser::Token::Dimension { value, unit, .. } = input.next().map_err(|_| ())? else { return Err(()) };
    let scale = match unit.to_ascii_lowercase().as_str() {
        "x" | "dppx" => 1.0,
        "dpi" => 1.0 / 96.0,
        "dpcm" => 2.54 / 96.0,
        _ => return Err(()),
    };
    if *value >= 0.0 { Ok(value * scale) } else { Err(()) }
}

/// Parses the shape, the size, and the center of a radial gradient, with the comma after them.
fn parse_radial_shape(input: &mut Parser, method: &mut Option<Interpolation>) -> PR<GradientKind> {
    *method = input.try_parse(Interpolation::parse).ok();
    let mut ellipse: Option<bool> = None;
    let mut extent: Option<RadialSize> = None;
    let mut lengths: Vec<Len> = Vec::new();
    loop {
        if ellipse.is_none() {
            if let Ok(s) = ident_in(input, |s| matches!(s, "circle" | "ellipse")) {
                ellipse = Some(s == "ellipse");
                continue;
            }
        }
        if extent.is_none() && lengths.is_empty() {
            if let Ok(s) = ident_in(input, |s| matches!(s, "closest-side" | "farthest-side" | "closest-corner" | "farthest-corner")) {
                extent = Some(match s.as_str() {
                    "closest-side" => RadialSize::ClosestSide,
                    "farthest-side" => RadialSize::FarthestSide,
                    "closest-corner" => RadialSize::ClosestCorner,
                    _ => RadialSize::FarthestCorner,
                });
                continue;
            }
            if let Ok(first) = input.try_parse(|i| parse_len_nonneg(i, true)) {
                lengths.push(first);
                if let Ok(second) = input.try_parse(|i| parse_len_nonneg(i, true)) {
                    lengths.push(second);
                }
                continue;
            }
        }
        break;
    }
    let at = input.try_parse(|i| {
        i.expect_ident_matching("at").map_err(|_| ())?;
        parse_position(i, 4)
    });
    if method.is_none() {
        *method = input.try_parse(Interpolation::parse).ok();
    }
    let any = ellipse.is_some() || extent.is_some() || !lengths.is_empty() || at.is_ok() || method.is_some();
    let size = match (lengths.len(), ellipse) {
        // One length is the radius of a circle. A percentage has no base there.
        (1, Some(true)) => return Err(()),
        (1, _) if lengths[0].has_percent() => return Err(()),
        (1, _) => RadialSize::Circle(lengths.remove(0)),
        (2, Some(false)) => return Err(()),
        (2, _) => {
            let ry = lengths.remove(1);
            RadialSize::Ellipse(lengths.remove(0), ry)
        }
        _ => extent.unwrap_or(RadialSize::FarthestCorner),
    };
    let ellipse = ellipse.unwrap_or(!matches!(size, RadialSize::Circle(_)));
    if any {
        input.expect_comma().map_err(|_| ())?;
    }
    let (x, y) = at.unwrap_or((Len::Pct(0.5), Len::Pct(0.5)));
    Ok(GradientKind::Radial { ellipse, size, at: [x, y] })
}

/// Parses the old syntax of a radial gradient, with the commas: `[<position>,]? [<shape> || <size>,]?`.
fn parse_webkit_radial(input: &mut Parser) -> PR<GradientKind> {
    let at = input.try_parse(|i| {
        let at = parse_position(i, 2)?;
        i.expect_comma().map(|_| at).map_err(|_| ())
    });
    let shape = input.try_parse(|i| -> PR<(bool, RadialSize)> {
        if let Ok(x) = i.try_parse(|i| parse_len_nonneg(i, true)) {
            let y = parse_len_nonneg(i, true)?;
            i.expect_comma().map_err(|_| ())?;
            return Ok((true, RadialSize::Ellipse(x, y)));
        }
        let (mut ellipse, mut size) = (None, None);
        while let Ok(word) = ident_in(i, |_| true) {
            match word.as_str() {
                "circle" | "ellipse" if ellipse.is_none() => ellipse = Some(word == "ellipse"),
                "closest-side" | "contain" if size.is_none() => size = Some(RadialSize::ClosestSide),
                "farthest-side" if size.is_none() => size = Some(RadialSize::FarthestSide),
                "closest-corner" if size.is_none() => size = Some(RadialSize::ClosestCorner),
                "farthest-corner" | "cover" if size.is_none() => size = Some(RadialSize::FarthestCorner),
                _ => return Err(()),
            }
        }
        if ellipse.is_none() && size.is_none() {
            return Err(());
        }
        i.expect_comma().map_err(|_| ())?;
        Ok((ellipse.unwrap_or(true), size.unwrap_or(RadialSize::FarthestCorner)))
    });
    let (x, y) = at.unwrap_or((Len::Pct(0.5), Len::Pct(0.5)));
    let (ellipse, size) = shape.unwrap_or((true, RadialSize::FarthestCorner));
    Ok(GradientKind::Radial { ellipse, size, at: [x, y] })
}

/// Parses an angle. A zero of a gradient has no unit.
fn angle_or_zero(input: &mut Parser) -> PR<f32> {
    input.try_parse(parse_angle).or_else(|()| match input.next() {
        Ok(cssparser::Token::Number { value: 0.0, .. }) => Ok(0.0),
        _ => Err(()),
    })
}

/// Parses the start angle and the center of a conic gradient, with the comma after them.
fn parse_conic_shape(input: &mut Parser, method: &mut Option<Interpolation>) -> PR<GradientKind> {
    *method = input.try_parse(Interpolation::parse).ok();
    let from = input.try_parse(|i| {
        i.expect_ident_matching("from").map_err(|_| ())?;
        angle_or_zero(i)
    });
    let at = input.try_parse(|i| {
        i.expect_ident_matching("at").map_err(|_| ())?;
        parse_position(i, 4)
    });
    if method.is_none() {
        *method = input.try_parse(Interpolation::parse).ok();
    }
    if from.is_ok() || at.is_ok() || method.is_some() {
        input.expect_comma().map_err(|_| ())?;
    }
    let (x, y) = at.unwrap_or((Len::Pct(0.5), Len::Pct(0.5)));
    Ok(GradientKind::Conic { from: from.unwrap_or(0.0), at: [x, y] })
}

/// Parses the list of the stops of a gradient: colors with zero, one, or two positions, and color hints.
/// The position of a stop of a conic gradient is an angle or a percentage; the result is a part of one turn.
fn parse_stops(input: &mut Parser, conic: bool, webkit: bool) -> PR<Vec<GradientStop>> {
    let position = |i: &mut Parser| -> PR<Len> {
        if !conic {
            return parse_len(i, true, false);
        }
        if let Ok(p) = i.try_parse(parse_percentage) {
            return Ok(Len::Pct(p));
        }
        angle_or_zero(i).map(|degrees| Len::Pct(degrees / 360.0))
    };
    let mut stops = Vec::new();
    let mut colors = 0;
    loop {
        match input.try_parse(parse_color) {
            Ok(color) => {
                let pos = input.try_parse(position).ok();
                stops.push(GradientStop::Color(color.clone(), pos));
                colors += 1;
                // A stop can have two positions: that is two stops of the same color.
                if let Ok(second) = input.try_parse(position) {
                    stops.push(GradientStop::Color(color, Some(second)));
                    colors += 1;
                }
            }
            Err(()) => {
                // A hint is between two colors.
                if !matches!(stops.last(), Some(GradientStop::Color(..))) {
                    return Err(());
                }
                stops.push(GradientStop::Hint(position(input)?));
            }
        }
        if input.try_parse(|i| i.expect_comma()).is_err() {
            break;
        }
    }
    if colors < if webkit { 2 } else { 1 } || !matches!(stops.last(), Some(GradientStop::Color(..))) {
        return Err(());
    }
    Ok(stops)
}

/// Parses the direction of a linear gradient, with the comma after it.
fn parse_linear_direction(input: &mut Parser, method: &mut Option<Interpolation>, legacy: bool) -> PR<GradientKind> {
    let interpolation = |i: &mut Parser| if legacy { None } else { i.try_parse(Interpolation::parse).ok() };
    *method = interpolation(input);
    let mut angle = GradientAngle::Degrees(180.0);
    let direction = input.try_parse(|i| -> PR<GradientAngle> {
        if let Ok(a) = i.try_parse(angle_or_zero) {
            // In the old syntax, 0deg is right and the angle grows counter-clockwise.
            let a = if legacy { 90.0 - a } else { a };
            return Ok(GradientAngle::Degrees(a));
        }
        if !legacy {
            i.expect_ident_matching("to").map_err(|_| ())?;
        }
        let (mut x, mut y) = (0.0f32, 0.0f32);
        let mut any = false;
        while let Ok(s) = ident_in(i, |s| matches!(s, "left" | "right" | "top" | "bottom")) {
            any = true;
            match s.as_str() {
                "left" => x = -1.0,
                "right" => x = 1.0,
                "top" => y = -1.0,
                _ => y = 1.0,
            }
        }
        if !any {
            return Err(());
        }
        if legacy {
            // The old syntax names the start side.
            x = -x;
            y = -y;
        }
        Ok(GradientAngle::Corner(x, y))
    });
    if method.is_none() {
        *method = interpolation(input);
    }
    if direction.is_ok() || method.is_some() {
        angle = direction.unwrap_or(angle);
        input.expect_comma().map_err(|_| ())?;
    }
    Ok(GradientKind::Linear(angle))
}

/// Parses a position. With `max` 4 it has one to four values: with three or four values, a length after
/// `left`, `right`, `top`, or `bottom` is the distance from that edge (`right 10px bottom 5px`).
/// With `max` 2 the function reads two values at most.
pub(super) fn parse_position(input: &mut Parser, max: usize) -> PR<(Len, Len)> {
    if max > 2 {
        if let Ok(v) = input.try_parse(parse_position_edges) {
            return Ok(v);
        }
    }
    parse_position_two(input)
}

/// Parses the form of a position with three or four values.
fn parse_position_edges(input: &mut Parser) -> PR<(Len, Len)> {
    let (mut x, mut y): (Option<Len>, Option<Len>) = (None, None);
    let mut centers = 0;
    let mut offsets = 0;
    for _ in 0..2 {
        let word = ident_in(input, |s| matches!(s, "left" | "right" | "top" | "bottom" | "center"))?;
        if word == "center" {
            centers += 1;
            continue;
        }
        let offset = input.try_parse(|i| parse_len(i, true, false)).ok();
        offsets += usize::from(offset.is_some());
        // The distance from the right edge or from the bottom edge is `100% - offset`.
        let from_end = |o: Len| Len::Calc(Box::new(super::math::Calc::from_end(&[o])));
        let value = match (word.as_str(), offset) {
            ("left" | "top", o) => o.unwrap_or(Len::Pct(0.0)),
            (_, Some(o)) => from_end(o),
            (_, None) => Len::Pct(1.0),
        };
        let slot = if matches!(word.as_str(), "left" | "right") { &mut x } else { &mut y };
        if slot.is_some() {
            return Err(());
        }
        *slot = Some(value);
    }
    // The form with two values has no offset: the other function reads it.
    if offsets == 0 || centers == 2 {
        return Err(());
    }
    let center = Len::Pct(0.5);
    Ok((x.unwrap_or(center.clone()), y.unwrap_or(center)))
}

/// Parses a position of one or two values: keywords, lengths, and percentages.
fn parse_position_two(input: &mut Parser) -> PR<(Len, Len)> {
    #[derive(Clone)]
    enum Part {
        X(Len),
        Y(Len),
        Center,
        Any(Len),
    }
    let part = |i: &mut Parser| -> PR<Part> {
        if let Ok(s) = ident_in(i, |s| {
            matches!(s, "left" | "right" | "top" | "bottom" | "center")
        }) {
            return Ok(match s.as_str() {
                "left" => Part::X(Len::Pct(0.0)),
                "right" => Part::X(Len::Pct(1.0)),
                "top" => Part::Y(Len::Pct(0.0)),
                "bottom" => Part::Y(Len::Pct(1.0)),
                _ => Part::Center,
            });
        }
        parse_len(i, true, false).map(Part::Any)
    };
    let a = part(input)?;
    let b = input.try_parse(part).ok();
    let center = Len::Pct(0.5);
    Ok(match (a, b) {
        (Part::X(x), None) => (x, center),
        (Part::Y(y), None) => (center, y),
        (Part::Center, None) => (center.clone(), center),
        (Part::Any(x), None) => (x, center),
        (Part::X(x), Some(Part::Y(y) | Part::Any(y)))
        | (Part::Any(x), Some(Part::Y(y) | Part::Any(y))) => (x, y),
        (Part::Y(y), Some(Part::X(x))) => (x, y),
        (Part::X(x) | Part::Any(x), Some(Part::Center)) => (x, center),
        (Part::Center, Some(Part::Y(y) | Part::Any(y))) => (center, y),
        (Part::Center, Some(Part::X(x))) => (x, center),
        (Part::Y(y), Some(Part::Center)) => (center, y),
        (Part::Center, Some(Part::Center)) => (center.clone(), center),
        _ => return Err(()),
    })
}

/// Parses the value of `clip`: `auto` or `rect()` with four offsets. The commas between the offsets can be absent
/// (CSS Masking 1, section 9).
fn parse_clip_rect(input: &mut Parser, quirk: bool) -> PR<Option<[Option<Len>; 4]>> {
    if ident_in(input, |s| s == "auto").is_ok() {
        return Ok(None);
    }
    input.expect_function_matching("rect").map_err(|_| ())?;
    input
        .parse_nested_block(|i| {
            let r: PR<_> = (|| {
                let mut v = [const { None }; 4];
                let mut commas = false;
                for (k, offset) in v.iter_mut().enumerate() {
                    if k == 1 {
                        commas = i.try_parse(|i| i.expect_comma()).is_ok();
                    } else if k > 1 && commas {
                        i.expect_comma().map_err(|_| ())?;
                    }
                    if ident_in(i, |s| s == "auto").is_err() {
                        *offset = Some(parse_len(i, false, quirk)?);
                    }
                }
                Ok(Some(v))
            })();
            r.map_err(|()| i.new_custom_error::<_, ()>(()))
        })
        .map_err(|_| ())
}

fn parse_shadow(input: &mut Parser, text: bool) -> PR<ShadowSv> {
    let mut color = None;
    let mut inset = false;
    let mut lengths: Vec<Len> = Vec::new();
    loop {
        if !inset && ident_in(input, |s| s == "inset").is_ok() {
            inset = true;
            continue;
        }
        if lengths.is_empty() {
            if let Ok(x) = input.try_parse(|i| parse_len(i, false, false)) {
                lengths.push(x);
                while lengths.len() < 4 {
                    // The third length is the blur radius.
                    let blur = lengths.len() == 2;
                    match input.try_parse(|i| if blur { parse_len_nonneg(i, false) } else { parse_len(i, false, false) }) {
                        Ok(l) => lengths.push(l),
                        Err(()) => break,
                    }
                }
                continue;
            }
        }
        if color.is_none() {
            if let Ok(c) = input.try_parse(parse_color) {
                color = Some(c);
                continue;
            }
        }
        break;
    }
    if lengths.len() < 2 || (text && (inset || lengths.len() > 3)) {
        return Err(());
    }
    let get = |i: usize| lengths.get(i).cloned().unwrap_or(Len::ZERO);
    Ok(ShadowSv {
        x: get(0),
        y: get(1),
        blur: get(2),
        spread: get(3),
        color: color.unwrap_or(CssColor::Current),
        inset,
    })
}

/// Parses `normal`, or a list of color schemes with `only` at one of its ends (CSS Color Adjustment 1, section
/// 2.2). The text of the value has `only` at the end. The content of `<meta name=color-scheme>` has this syntax too.
pub(crate) fn parse_color_scheme(input: &mut Parser) -> PR<String> {
    let mut names = Vec::new();
    while !input.is_exhausted() {
        names.push(parse_ident(input)?);
    }
    if names == ["normal"] {
        return Ok("normal".to_string());
    }
    let only = names.len() > 1 && (names[0] == "only" || names[names.len() - 1] == "only");
    if only && names[0] == "only" {
        names.rotate_left(1);
    }
    let list = &names[..names.len() - usize::from(only)];
    let bad = |name: &String| ["normal", "only", "inherit", "initial", "unset", "revert", "revert-layer", "default"].contains(&name.as_str());
    if list.is_empty() || list.iter().any(bad) {
        return Err(());
    }
    Ok(names.join(" "))
}

/// Parses `none` or a list of filter functions (Filter Effects 1, section 5). `none` is an empty list.
pub fn parse_filters(input: &mut Parser) -> PR<Vec<FilterFn<Len>>> {
    if ident_in(input, |s| s == "none").is_ok() {
        return Ok(Vec::new());
    }
    let mut list = Vec::new();
    while !input.is_exhausted() {
        if let Ok(url) = input.try_parse(|i| i.expect_url().map(|u| u.as_ref().to_string()).map_err(|_| ())) {
            list.push(FilterFn::Url(Rc::from(url)));
            continue;
        }
        let name = input.expect_function().map_err(|_| ())?.to_ascii_lowercase();
        let f = input
            .parse_nested_block(|i| {
                let r: PR<FilterFn<Len>> = (|| {
                    // An amount: a number or a percentage that is not negative. The default is 1.
                    let amount = |i: &mut Parser| -> PR<f32> {
                        if i.is_exhausted() {
                            return Ok(1.0);
                        }
                        let a = parse_number_or_percent(i)?;
                        if a >= 0.0 { Ok(a) } else { Err(()) }
                    };
                    Ok(match name.as_str() {
                        "blur" => {
                            if i.is_exhausted() { FilterFn::Blur(Len::ZERO) } else { FilterFn::Blur(parse_len_nonneg(i, false)?) }
                        }
                        "brightness" => FilterFn::Brightness(amount(i)?),
                        "contrast" => FilterFn::Contrast(amount(i)?),
                        "grayscale" => FilterFn::Grayscale(amount(i)?),
                        "invert" => FilterFn::Invert(amount(i)?),
                        "opacity" => FilterFn::Opacity(amount(i)?),
                        "saturate" => FilterFn::Saturate(amount(i)?),
                        "sepia" => FilterFn::Sepia(amount(i)?),
                        "hue-rotate" => FilterFn::HueRotate(if i.is_exhausted() { 0.0 } else { parse_angle(i)? }),
                        "drop-shadow" => {
                            let s = parse_shadow(i, true)?;
                            FilterFn::DropShadow(s.x, s.y, s.blur, s.color)
                        }
                        _ => return Err(()),
                    })
                })();
                let r = r.and_then(|f| i.expect_exhausted().map(|_| f).map_err(|_| ()));
                r.map_err(|_| i.new_custom_error::<(), ()>(()))
            })
            .map_err(|_: cssparser::ParseError<()>| ())?;
        list.push(f);
    }
    if list.is_empty() {
        return Err(());
    }
    Ok(list)
}

/// Parses a `transform` list. The computed value of a function of three dimensions is the function of two
/// dimensions with the same matrix, if there is one (`TransformOp::simple`).
fn parse_transform(input: &mut Parser) -> PR<Vec<TransformOp<Len>>> {
    if ident_in(input, |s| s == "none").is_ok() {
        return Ok(Vec::new());
    }
    let mut ops = Vec::new();
    while !input.is_exhausted() {
        let name = input
            .expect_function()
            .map_err(|_| ())?
            .to_ascii_lowercase();
        let op = input
            .parse_nested_block(|i| {
                let comma = |i: &mut Parser| i.try_parse(|i| i.expect_comma()).is_ok();
                let r: PR<TransformOp<Len>> = (|| {
                    Ok(match name.as_str() {
                        "translate" => {
                            let x = parse_len(i, true, false)?;
                            let y = if comma(i) {
                                parse_len(i, true, false)?
                            } else {
                                Len::ZERO
                            };
                            TransformOp::Translate(x, y)
                        }
                        "translatex" => {
                            TransformOp::Translate(parse_len(i, true, false)?, Len::ZERO)
                        }
                        "translatey" => {
                            TransformOp::Translate(Len::ZERO, parse_len(i, true, false)?)
                        }
                        "translate3d" => {
                            let x = parse_len(i, true, false)?;
                            i.expect_comma().map_err(|_| ())?;
                            let y = parse_len(i, true, false)?;
                            i.expect_comma().map_err(|_| ())?;
                            TransformOp::Translate3(x, y, parse_len(i, false, false)?)
                        }
                        "translatez" => TransformOp::Translate3(Len::ZERO, Len::ZERO, parse_len(i, false, false)?),
                        "scale" => {
                            let x = parse_number_or_percent(i)?;
                            let y = if comma(i) {
                                parse_number_or_percent(i)?
                            } else {
                                x
                            };
                            TransformOp::Scale(x, y)
                        }
                        "scalex" => TransformOp::Scale(parse_number_or_percent(i)?, 1.0),
                        "scaley" => TransformOp::Scale(1.0, parse_number_or_percent(i)?),
                        "scalez" => TransformOp::Scale3([1.0, 1.0, parse_number_or_percent(i)?]),
                        "scale3d" => {
                            let x = parse_number_or_percent(i)?;
                            i.expect_comma().map_err(|_| ())?;
                            let y = parse_number_or_percent(i)?;
                            i.expect_comma().map_err(|_| ())?;
                            TransformOp::Scale3([x, y, parse_number_or_percent(i)?])
                        }
                        "rotate" | "rotatez" => TransformOp::Rotate(parse_angle(i)?),
                        "rotatex" => TransformOp::Rotate3([1.0, 0.0, 0.0], parse_angle(i)?),
                        "rotatey" => TransformOp::Rotate3([0.0, 1.0, 0.0], parse_angle(i)?),
                        "rotate3d" => {
                            let mut axis = [0.0; 3];
                            for slot in &mut axis {
                                *slot = parse_number(i)?;
                                i.expect_comma().map_err(|_| ())?;
                            }
                            TransformOp::Rotate3(axis, parse_angle(i)?)
                        }
                        "perspective" => match ident_in(i, |s| s == "none") {
                            Ok(_) => TransformOp::Perspective(None),
                            Err(_) => TransformOp::Perspective(Some(parse_len_nonneg(i, false)?)),
                        },
                        "matrix3d" => {
                            let mut m = [0.0; 16];
                            for (k, slot) in m.iter_mut().enumerate() {
                                if k > 0 {
                                    i.expect_comma().map_err(|_| ())?;
                                }
                                *slot = parse_number(i)?;
                            }
                            TransformOp::Matrix3(Box::new(m))
                        }
                        "skew" => {
                            let x = parse_angle(i)?;
                            let y = if comma(i) {
                                parse_angle(i)?
                            } else {
                                0.0
                            };
                            TransformOp::Skew(x, y)
                        }
                        "skewx" => TransformOp::Skew(parse_angle(i)?, 0.0),
                        "skewy" => TransformOp::Skew(0.0, parse_angle(i)?),
                        "matrix" => {
                            let mut m = [0.0; 6];
                            for (k, slot) in m.iter_mut().enumerate() {
                                if k > 0 {
                                    i.expect_comma().map_err(|_| ())?;
                                }
                                *slot = parse_number(i)?;
                            }
                            TransformOp::Matrix(m)
                        }
                        _ => return Err(()),
                    })
                })();
                let r = r.and_then(|v| i.expect_exhausted().map(|_| v).map_err(|_| ()));
                r.map_err(|_| i.new_custom_error::<(), ()>(()))
            })
            .map_err(|_| ())?;
        ops.push(op);
    }
    if ops.is_empty() {
        return Err(());
    }
    Ok(ops)
}

/// Parses one to four values and gives them to the four sides in the order top, right, bottom, left.
fn four_sides(input: &mut Parser, syn: Syn, quirk: bool) -> PR<[Sv; 4]> {
    let a = parse_longhand(syn, input, quirk)?;
    let Ok(b) = input.try_parse(|i| parse_longhand(syn, i, quirk)) else {
        return Ok([a.clone(), a.clone(), a.clone(), a]);
    };
    let Ok(c) = input.try_parse(|i| parse_longhand(syn, i, quirk)) else {
        return Ok([a.clone(), b.clone(), a, b]);
    };
    let Ok(d) = input.try_parse(|i| parse_longhand(syn, i, quirk)) else {
        return Ok([a, b.clone(), c, b]);
    };
    Ok([a, b, c, d])
}

/// Parses one to four values for the top, right, bottom, and left side. The list always has four values.
fn one_to_four(input: &mut Parser, one: impl Fn(&mut Parser) -> PR<Sv>) -> PR<Vec<Sv>> {
    let mut list = vec![one(input)?];
    while list.len() < 4 {
        let next = input.try_parse(&one);
        let Ok(v) = next else { break };
        list.push(v);
    }
    for i in list.len()..4 {
        // The left side is as the right side, and each other side is as the one before the opposite side.
        list.push(list[if i == 1 { 0 } else { i - 2 }].clone());
    }
    Ok(list)
}

/// The longhands of `border-image` with their initial values.
fn border_image_initial() -> [(Prop, Sv); 5] {
    [
        (P::BorderImageSource, Sv::Image(BgImage::None)),
        (P::BorderImageSlice, Sv::List(vec![Sv::Len(Len::Pct(1.0)); 4])),
        (P::BorderImageWidth, Sv::List(vec![Sv::Num(1.0); 4])),
        (P::BorderImageOutset, Sv::List(vec![Sv::Num(0.0); 4])),
        (P::BorderImageRepeat, Sv::List(vec![kwv("stretch"); 2])),
    ]
}

/// The longhands of `-webkit-mask-box-image` with their initial values.
fn mask_box_initial() -> [(Prop, Sv); 5] {
    let mut slice = vec![Sv::Num(0.0); 4];
    slice.push(kwv("fill"));
    [
        (P::WebkitMaskBoxImageSource, Sv::Image(BgImage::None)),
        (P::WebkitMaskBoxImageSlice, Sv::List(slice)),
        (P::WebkitMaskBoxImageWidth, Sv::List(vec![kwv("auto"); 4])),
        (P::WebkitMaskBoxImageOutset, Sv::List(vec![Sv::Num(0.0); 4])),
        (P::WebkitMaskBoxImageRepeat, Sv::List(vec![kwv("stretch"); 2])),
    ]
}

/// The middle of the image is always a part of the mask of a shorthand.
fn with_fill(mut image: [Option<Sv>; 5]) -> [Option<Sv>; 5] {
    if let Some(Sv::List(slice)) = &mut image[1] {
        if slice.len() == 4 {
            let before = Sv::List(slice.clone());
            slice.push(kwv("fill"));
            SOURCES.with(|s| {
                if let Some(list) = s.borrow_mut().as_mut() {
                    if let Some((_, text)) = list.iter().rev().find(|(v, _)| *v == before) {
                        let text = format!("{text} fill");
                        list.push((Sv::List(slice.clone()), text));
                    }
                }
            });
        }
    }
    image
}

type GapParts<T> = Vec<(Times, Vec<T>)>;

/// Parses `[ <value> | repeat( [ <integer> | auto ], <value># ) ]#` with at most one automatic `repeat()`.
fn parse_gap_list<T>(input: &mut Parser, value: impl Fn(&mut Parser) -> PR<T>) -> PR<GapParts<T>> {
    let mut parts: GapParts<T> = Vec::new();
    loop {
        if input.try_parse(|i| i.expect_function_matching("repeat")).is_ok() {
            let part = input.parse_nested_block(|i| {
                let part = |i: &mut Parser| {
                let times = if i.try_parse(|i| i.expect_ident_matching("auto")).is_ok() { Times::Auto } else { Times::Count(parse_integer(i, 1)?.min(MAX_RULE_REPEAT as i32) as u32) };
                let mut list = Vec::new();
                while i.expect_comma().is_ok() {
                    list.push(value(i)?);
                }
                    if list.is_empty() { Err(()) } else { Ok((times, list)) }
                };
                part(i).map_err(|_| i.new_custom_error::<(), ()>(()))
            });
            let part: (Times, Vec<T>) = part.map_err(|_| ())?;
            if part.0 == Times::Auto && parts.iter().any(|p| p.0 == Times::Auto) {
                return Err(());
            }
            parts.push(part);
        } else {
            parts.push((Times::Once, vec![value(input)?]));
        }
        if input.try_parse(|i| i.expect_comma()).is_err() {
            return Ok(parts);
        }
    }
}

/// The value of a property from the parts of its list.
fn gap_values(mut parts: GapParts<Sv>) -> Sv {
    match &mut parts[..] {
        [(Times::Once, list)] if list.len() == 1 => list.remove(0),
        _ => Sv::GapList(parts),
    }
}

/// Parses `<line-width> || <line-style> || <color>`.
fn parse_line(input: &mut Parser, style_syn: Syn, quirk: bool) -> PR<[Sv; 3]> {
    let syntax = [Syn::BorderWidth, style_syn, Syn::Color];
    let mut found: [Option<Sv>; 3] = [const { None }; 3];
    // Each step finds one more component.
    while (0..3).any(|k| {
        let missing = found[k].is_none();
        if missing {
            found[k] = input.try_parse(|i| parse_longhand(syntax[k], i, quirk)).ok();
        }
        missing && found[k].is_some()
    }) {}
    if found.iter().all(Option::is_none) {
        return Err(());
    }
    let [width, style, color] = found;
    Ok([width.unwrap_or(kwv("medium")), style.unwrap_or(kwv("none")), color.unwrap_or(Sv::Color(CssColor::Current))])
}

/// The longhands of a shorthand of the gap decorations, in the order of the shorthand.
fn rule_shorthand(name: &str) -> Option<Vec<Prop>> {
    let column = [
        P::ColumnRuleWidth, P::ColumnRuleStyle, P::ColumnRuleColor, P::ColumnRuleBreak, P::ColumnRuleVisibilityItems,
        P::ColumnRuleInsetCapStart, P::ColumnRuleInsetCapEnd, P::ColumnRuleInsetJunctionStart, P::ColumnRuleInsetJunctionEnd,
    ];
    let row = [
        P::RowRuleWidth, P::RowRuleStyle, P::RowRuleColor, P::RowRuleBreak, P::RowRuleVisibilityItems,
        P::RowRuleInsetCapStart, P::RowRuleInsetCapEnd, P::RowRuleInsetJunctionStart, P::RowRuleInsetJunctionEnd,
    ];
    let (both, rest) = match name.strip_prefix("column-").map(|n| (0, n)).or(name.strip_prefix("row-").map(|n| (1, n))) {
        Some((axis, rest)) => (Some(axis), rest),
        None => (None, name),
    };
    let rest = rest.strip_prefix("rule")?;
    // The places in the lists, and true if the rows come first.
    let (at, rows): (&[usize], bool) = match rest {
        "" => (&[0, 1, 2], false),
        "-inset" => (&[5, 6, 7, 8], true),
        "-inset-cap" => (&[5, 6], true),
        "-inset-junction" => (&[7, 8], true),
        "-inset-start" => (&[5, 7], false),
        "-inset-end" => (&[6, 8], false),
        "-width" if both.is_none() => (&[0], false),
        "-style" if both.is_none() => (&[1], false),
        "-color" if both.is_none() => (&[2], false),
        "-break" if both.is_none() => (&[3], true),
        "-visibility-items" if both.is_none() => (&[4], false),
        _ => return None,
    };
    let of = |list: &[Prop; 9]| at.iter().map(|i| list[*i]).collect::<Vec<_>>();
    Some(match both {
        Some(0) => of(&column),
        Some(_) => of(&row),
        None if rows => [of(&row), of(&column)].concat(),
        None => [of(&column), of(&row)].concat(),
    })
}

fn parse_rule_shorthand(name: &str, input: &mut Parser, quirk: bool, out: &mut Out) -> PR<()> {
    let props = rule_shorthand(name).ok_or(())?;
    let values = if name.ends_with("rule") {
        let parts = parse_gap_list(input, |i| parse_line(i, P::BorderTopStyle.syntax(), quirk))?;
        (0..3).map(|k| gap_values(parts.iter().map(|(t, list)| (*t, list.iter().map(|line| line[k].clone()).collect())).collect())).collect()
    } else {
        let one = |input: &mut Parser| parse_longhand(props[0].syntax(), input, quirk);
        let first = one(input)?;
        let pair = |input: &mut Parser, first: Sv| {
            let second = input.try_parse(one).unwrap_or_else(|_| first.clone());
            vec![first, second]
        };
        if name.ends_with("-cap") || name.ends_with("-junction") {
            pair(input, first)
        } else if name.ends_with("-inset") {
            let caps = pair(input, first);
            let junctions = if input.try_parse(|i| i.expect_delim('/')).is_ok() {
                let first = one(input)?;
                pair(input, first)
            } else {
                caps.clone()
            };
            [caps, junctions].concat()
        } else {
            vec![first]
        }
    };
    out.extend(props.into_iter().zip(values.into_iter().cycle()));
    Ok(())
}

/// Parses `<source> || <slice> [ / <width> | / <width>? / <outset> ]? || <repeat>`: the value of `border-image`.
fn box_image(input: &mut Parser) -> PR<[Option<Sv>; 5]> {
    let mut found: [Option<Sv>; 5] = [const { None }; 5];
    loop {
        if found[0].is_none() {
            if let Ok(v) = input.try_parse(|i| parse_longhand(Syn::Image, i, false)) {
                found[0] = Some(v);
                continue;
            }
        }
        if found[1].is_none() {
            if let Ok(v) = input.try_parse(|i| parse_longhand(Syn::BorderSlice, i, false)) {
                found[1] = Some(v);
                if input.try_parse(|i| i.expect_delim('/')).is_ok() {
                    found[2] = input.try_parse(|i| parse_longhand(Syn::BorderEdges(true), i, false)).ok();
                    if input.try_parse(|i| i.expect_delim('/')).is_ok() {
                        found[3] = Some(parse_longhand(Syn::BorderEdges(false), input, false)?);
                    } else if found[2].is_none() {
                        return Err(());
                    }
                }
                continue;
            }
        }
        if found[4].is_none() {
            if let Ok(v) = input.try_parse(|i| parse_longhand(Syn::BorderRepeat, i, false)) {
                found[4] = Some(v);
                continue;
            }
        }
        break;
    }
    if found.iter().all(|v| v.is_none()) { Err(()) } else { Ok(found) }
}

fn parse_border_image(input: &mut Parser, out: &mut Out) -> PR<()> {
    let found = box_image(input)?;
    out.extend(border_image_initial().into_iter().zip(found).map(|((p, initial), v)| (p, v.unwrap_or(initial))));
    Ok(())
}

/// The timing function of a text, or `None` if the text is not one.
pub fn easing_from_text(text: &str) -> Option<Easing> {
    if super::nests_too_deep(text) {
        return None;
    }
    let mut input = ParserInput::new(text);
    let mut parser = Parser::new(&mut input);
    let easing = parse_easing(&mut parser).ok()?;
    parser.expect_exhausted().ok()?;
    Some(easing)
}

/// Parses a timing function: a keyword, `cubic-bezier()`, `steps()`, or `linear()` with stops (CSS Easing 2).
pub fn parse_easing(input: &mut Parser) -> PR<Easing> {
    /// The largest number of points of `linear()`.
    const MAX_LINEAR_STOPS: usize = 4096;
    if let Ok(word) = input.try_parse(parse_ident) {
        return Ok(match word.as_str() {
            "linear" => Easing::Linear,
            "ease" => Easing::EASE,
            "ease-in" => Easing::CubicBezier(0.42, 0.0, 1.0, 1.0),
            "ease-out" => Easing::CubicBezier(0.0, 0.0, 0.58, 1.0),
            "ease-in-out" => Easing::CubicBezier(0.42, 0.0, 0.58, 1.0),
            "step-start" => Easing::Steps(1, StepPosition::Start),
            "step-end" => Easing::Steps(1, StepPosition::End),
            _ => return Err(()),
        });
    }
    let name = input.expect_function().map_err(|_| ())?.to_ascii_lowercase();
    let function = |i: &mut Parser| -> PR<Easing> {
        match name.as_str() {
            "cubic-bezier" => {
                let mut p = [0.0; 4];
                for (k, v) in p.iter_mut().enumerate() {
                    if k > 0 {
                        i.expect_comma().map_err(|_| ())?;
                    }
                    *v = parse_number(i)?;
                }
                if !(0.0..=1.0).contains(&p[0]) || !(0.0..=1.0).contains(&p[2]) {
                    return Err(());
                }
                Ok(Easing::CubicBezier(p[0], p[1], p[2], p[3]))
            }
            "steps" => {
                let count = parse_integer(i, 1)?;
                let position = if i.try_parse(|i| i.expect_comma()).is_ok() {
                    match parse_ident(i)?.as_str() {
                        "jump-start" | "start" => StepPosition::Start,
                        "jump-end" | "end" => StepPosition::End,
                        "jump-none" => StepPosition::None,
                        "jump-both" => StepPosition::Both,
                        _ => return Err(()),
                    }
                } else {
                    StepPosition::End
                };
                if count < 2 && position == StepPosition::None {
                    return Err(());
                }
                Ok(Easing::Steps(count as u32, position))
            }
            "linear" => {
                // Each stop: a number, and zero to two percentages before or after it.
                let mut stops: Vec<(f32, Option<f32>)> = Vec::new();
                loop {
                    let percent = |i: &mut Parser| i.try_parse(parse_percentage).ok();
                    let mut inputs: Vec<f32> = Vec::new();
                    inputs.extend(percent(i));
                    inputs.extend(percent(i));
                    let output = parse_number(i)?;
                    if inputs.is_empty() {
                        inputs.extend(percent(i));
                        inputs.extend(percent(i));
                    }
                    match inputs.as_slice() {
                        [] => stops.push((output, None)),
                        list => stops.extend(list.iter().map(|x| (output, Some(*x)))),
                    }
                    if stops.len() > MAX_LINEAR_STOPS {
                        return Err(());
                    }
                    if i.try_parse(|i| i.expect_comma()).is_err() {
                        break;
                    }
                }
                if stops.len() < 2 {
                    return Err(());
                }
                // The inputs that the text does not give (CSS Easing 2, section 2.1.1).
                let last = stops.len() - 1;
                stops[0].1.get_or_insert(0.0);
                stops[last].1.get_or_insert(1.0);
                let mut largest = f32::NEG_INFINITY;
                for stop in stops.iter_mut() {
                    if let Some(x) = &mut stop.1 {
                        *x = x.max(largest);
                        largest = *x;
                    }
                }
                let mut at = 0;
                while at < last {
                    let next = (at + 1..=last).find(|k| stops[*k].1.is_some()).unwrap_or(last);
                    let (a, b) = (stops[at].1.unwrap_or(0.0), stops[next].1.unwrap_or(1.0));
                    for (k, stop) in stops.iter_mut().enumerate().take(next).skip(at + 1) {
                        stop.1 = Some(a + (b - a) * (k - at) as f32 / (next - at) as f32);
                    }
                    at = next;
                }
                Ok(Easing::LinearStops(stops.into_iter().map(|(o, x)| (o, x.unwrap_or(0.0))).collect()))
            }
            _ => Err(()),
        }
    };
    input.parse_nested_block(|i| function(i).map_err(|_| i.new_custom_error::<(), ()>(()))).map_err(|_| ())
}

pub(super) fn is_wide_keyword(s: &str) -> bool {
    ["inherit", "initial", "unset", "revert", "revert-layer", "default"].iter().any(|w| s.eq_ignore_ascii_case(w))
}

/// Parses one item of a transition or animation property.
fn parse_item(item: ItemSyn, input: &mut Parser) -> PR<Sv> {
    sourced(input, |i| parse_item_value(item, i))
}

fn parse_item_value(item: ItemSyn, input: &mut Parser) -> PR<Sv> {
    match item {
        ItemSyn::Time => parse_time(input, f32::NEG_INFINITY).map(Sv::Num),
        ItemSyn::TimeNN => parse_time(input, 0.0).map(Sv::Num),
        ItemSyn::Duration => ident_in(input, |s| s == "auto").map(|_| Sv::Num(AUTO_DURATION)).or_else(|_| parse_time(input, 0.0).map(Sv::Num)),
        ItemSyn::Easing => parse_easing(input).map(Sv::Easing),
        ItemSyn::TransitionProperty => {
            let name = input.expect_ident().map_err(|_| ())?.clone();
            // The names of custom properties have a case.
            if name.starts_with("--") {
                return Ok(Sv::Kw(name.to_string()));
            }
            let name = name.to_ascii_lowercase();
            if is_wide_keyword(&name) {
                return Err(());
            }
            Ok(kwv(canonical_name(&name)))
        }
        ItemSyn::AnimationName => {
            if let Ok(name) = input.try_parse(|i| i.expect_string().map(|s| s.to_string()).map_err(|_| ())) {
                return Ok(Sv::Str(name));
            }
            // The name of an animation keeps its case.
            let name = input.expect_ident().map_err(|_| ())?.to_string();
            if name.eq_ignore_ascii_case("none") {
                Ok(kwv("none"))
            } else if is_wide_keyword(&name) {
                Err(())
            } else {
                Ok(Sv::Str(name))
            }
        }
        ItemSyn::Count => ident_in(input, |s| s == "infinite")
            .map(|_| Sv::Num(f32::INFINITY))
            .or_else(|_| parse_number_in(input, 0.0, f32::INFINITY).map(Sv::Num)),
        ItemSyn::Kw(ok) => ident_in(input, ok).map(Sv::Kw),
    }
}

/// Parses the value of `transition`: a list with commas. Each item has a property, a duration, a timing function,
/// a delay, and a behavior (`allow-discrete`), in any order. The first time is the duration.
fn parse_transition(input: &mut Parser, out: &mut Out) -> PR<()> {
    let mut lists: [Vec<Sv>; 5] = Default::default();
    loop {
        let mut item: [Option<Sv>; 5] = Default::default();
        let mut found = false;
        loop {
            if item[2].is_none() {
                if let Ok(e) = input.try_parse(|i| parse_item(ItemSyn::Easing, i)) {
                    item[2] = Some(e);
                    found = true;
                    continue;
                }
            }
            if item[3].is_none() {
                if let Ok(t) = input.try_parse(|i| parse_item(ItemSyn::Time, i)) {
                    let at = if item[1].is_none() { 1 } else { 3 };
                    if at == 1 && matches!(t, Sv::Num(t) if t < 0.0) {
                        return Err(());
                    }
                    item[at] = Some(t);
                    found = true;
                    continue;
                }
            }
            // The behavior comes before the property: `normal` and `allow-discrete` are not names of properties.
            if item[4].is_none() {
                if let Ok(b) = input.try_parse(|i| ident_in(i, behavior)) {
                    item[4] = Some(Sv::Kw(b));
                    found = true;
                    continue;
                }
            }
            if item[0].is_none() {
                if let Ok(p) = input.try_parse(|i| parse_item(ItemSyn::TransitionProperty, i)) {
                    item[0] = Some(p);
                    found = true;
                    continue;
                }
            }
            break;
        }
        if !found {
            return Err(());
        }
        let defaults = [kwv("all"), Sv::Num(0.0), Sv::Easing(Easing::EASE), Sv::Num(0.0), kwv("normal")];
        for ((list, value), default) in lists.iter_mut().zip(item).zip(defaults) {
            list.push(value.unwrap_or(default));
        }
        if input.try_parse(|i| i.expect_comma()).is_err() {
            break;
        }
    }
    if lists[0].len() > 1 && lists[0].contains(&kwv("none")) {
        return Err(());
    }
    out.extend(TRANSITION.into_iter().zip(lists.map(Sv::List)));
    Ok(())
}

/// Parses the value of `animation`: a list with commas. Each item has the parts of the eight longhands in any
/// order. The first time is the duration. A word that is a keyword of another part is not the name.
fn parse_animation(input: &mut Parser, out: &mut Out) -> PR<()> {
    const DURATION: usize = 0;
    const DELAY: usize = 2;
    const NAME: usize = 7;
    let mut lists: [Vec<Sv>; 8] = Default::default();
    loop {
        let mut item: [Option<Sv>; 8] = Default::default();
        let mut found = false;
        'parts: loop {
            if item[DELAY].is_none() {
                if let Ok(t) = input.try_parse(|i| parse_item(ItemSyn::Time, i)) {
                    let at = if item[DURATION].is_none() { DURATION } else { DELAY };
                    if at == DURATION && matches!(t, Sv::Num(t) if t < 0.0) {
                        return Err(());
                    }
                    item[at] = Some(t);
                    found = true;
                    continue;
                }
                if item[DURATION].is_none() && ident_in(input, |s| s == "auto").is_ok() {
                    item[DURATION] = Some(Sv::Num(AUTO_DURATION));
                    found = true;
                    continue;
                }
            }
            for (at, prop) in ANIMATION.iter().enumerate() {
                if at == DURATION || at == DELAY || item[at].is_some() {
                    continue;
                }
                let Syn::Items(syn) = prop.syntax() else { continue };
                if let Ok(v) = input.try_parse(|i| parse_item(syn, i)) {
                    // `none` is the value of the fill mode, which comes first. The name stays `none`.
                    item[at] = Some(v);
                    found = true;
                    continue 'parts;
                }
            }
            break;
        }
        if !found {
            return Err(());
        }
        let defaults = [
            Sv::Num(AUTO_DURATION),
            Sv::Easing(Easing::EASE),
            Sv::Num(0.0),
            Sv::Num(1.0),
            kwv("normal"),
            kwv("none"),
            kwv("running"),
            kwv("none"),
        ];
        debug_assert_eq!(ANIMATION[NAME], P::AnimationName);
        for ((list, value), default) in lists.iter_mut().zip(item).zip(defaults) {
            list.push(value.unwrap_or(default));
        }
        if input.try_parse(|i| i.expect_comma()).is_err() {
            break;
        }
    }
    out.extend(ANIMATION.into_iter().zip(lists.map(Sv::List)));
    Ok(())
}

/// The number of the keyword `auto` of `animation-duration`. It is zero, and only its sign is not the sign of `0s`.
pub(super) const AUTO_DURATION: f32 = -0.0;

type Out = Vec<(Prop, Sv)>;

fn kwv(s: &str) -> Sv {
    Sv::Kw(s.to_string())
}

/// Parses the value of a shorthand and adds the longhands to `out`.
fn parse_shorthand(name: &str, input: &mut Parser, quirk: bool, out: &mut Out) -> PR<()> {
    let sides = |input: &mut Parser, props: &[Prop; 4], out: &mut Out| -> PR<()> {
        let v = four_sides(input, props[0].syntax(), quirk)?;
        out.extend(props.iter().copied().zip(v));
        Ok(())
    };
    let two = |input: &mut Parser, a: Prop, b: Prop, out: &mut Out| -> PR<()> {
        let x = parse_longhand(a.syntax(), input, quirk)?;
        let y = input
            .try_parse(|i| parse_longhand(b.syntax(), i, quirk))
            .unwrap_or(x.clone());
        out.push((a, x));
        out.push((b, y));
        Ok(())
    };
    match name {
        "margin" => sides(input, &MARGIN, out),
        "padding" => sides(input, &PADDING, out),
        "inset" => sides(input, &INSET, out),
        "scroll-padding" => sides(input, &SCROLL_PADDING, out),
        "scroll-margin" => sides(input, &SCROLL_MARGIN, out),
        "border-width" => sides(input, &BORDER_WIDTH, out),
        "border-style" => sides(input, &BORDER_STYLE, out),
        "corner-shape" => sides(input, &CORNER_SHAPE, out),
        "border-color" => sides(input, &BORDER_COLOR, out),
        "margin-inline" => two(input, P::MarginLeft, P::MarginRight, out),
        "margin-block" => two(input, P::MarginTop, P::MarginBottom, out),
        "padding-inline" => two(input, P::PaddingLeft, P::PaddingRight, out),
        "padding-block" => two(input, P::PaddingTop, P::PaddingBottom, out),
        "inset-inline" => two(input, P::Left, P::Right, out),
        "inset-block" => two(input, P::Top, P::Bottom, out),
        "border-inline-width" | "border-inline-style" | "border-inline-color" | "border-block-width"
        | "border-block-style" | "border-block-color" => {
            let props = shorthand(name).ok_or(())?;
            two(input, props[0], props[1], out)
        }
        "transition" => parse_transition(input, out),
        "animation" => parse_animation(input, out),
        "gap" => two(input, P::RowGap, P::ColumnGap, out),
        "position-try" => {
            // `<'position-try-order'>? <'position-try-fallbacks'>`.
            let order = input.try_parse(|i| parse_longhand(Syn::Anchor(AnchorSyn::Order), i, false));
            out.push((P::PositionTryOrder, order.unwrap_or(Sv::Anchor(AnchorValue::Order(TryOrder::Normal)))));
            out.push((P::PositionTryFallbacks, parse_longhand(Syn::Anchor(AnchorSyn::Tries), input, quirk)?));
            Ok(())
        }
        "container" => {
            // `<'container-name'> [ / <'container-type'> ]?`.
            let names = parse_longhand(Syn::ContainerNames, input, quirk)?;
            let ty = if input.try_parse(|i| i.expect_delim('/')).is_ok() { parse_longhand(kw!(ContainerType), input, quirk)? } else { Sv::Kw("normal".to_string()) };
            out.push((P::ContainerName, names));
            out.push((P::ContainerType, ty));
            Ok(())
        }
        "text-box" => {
            if input.try_parse(|i| i.expect_ident_matching("normal")).is_ok() {
                out.extend([(P::TextBoxTrim, kwv("none")), (P::TextBoxEdge, kwv("auto"))]);
                return Ok(());
            }
            let (mut trim, mut edge) = (None, None);
            loop {
                if trim.is_none() {
                    trim = input.try_parse(|i| parse_longhand(P::TextBoxTrim.syntax(), i, false)).ok();
                    if trim.is_some() {
                        continue;
                    }
                }
                if edge.is_none() {
                    edge = input.try_parse(|i| parse_longhand(Syn::BoxEdge, i, false)).ok();
                    if edge.is_some() {
                        continue;
                    }
                }
                break;
            }
            if trim.is_none() && edge.is_none() {
                return Err(());
            }
            out.extend([(P::TextBoxTrim, trim.unwrap_or(kwv("trim-both"))), (P::TextBoxEdge, edge.unwrap_or(kwv("auto")))]);
            Ok(())
        }
        "page-break-before" | "page-break-after" => {
            let word = ident_in(input, |s| matches!(s, "auto" | "always" | "avoid" | "left" | "right"))?;
            let prop = if name == "page-break-before" { P::BreakBefore } else { P::BreakAfter };
            out.push((prop, Sv::Kw(if word == "always" { "page".into() } else { word })));
            Ok(())
        }
        "offset" => {
            let position = input.try_parse(|i| parse_longhand(Syn::OffsetPosition, i, quirk)).ok();
            let path = input.try_parse(|i| parse_longhand(Syn::OffsetPath, i, quirk)).ok();
            if position.is_none() && path.is_none() {
                return Err(());
            }
            let (mut distance, mut rotate) = (None, None);
            for _ in 0..if path.is_some() { 2 } else { 0 } {
                if distance.is_none() {
                    distance = input.try_parse(|i| parse_longhand(Syn::Lp, i, quirk)).ok();
                }
                if rotate.is_none() {
                    rotate = input.try_parse(|i| parse_longhand(Syn::OffsetRotate, i, quirk)).ok();
                }
            }
            let anchor = if input.try_parse(|i| i.expect_delim('/')).is_ok() { parse_longhand(Syn::OffsetAnchor, input, quirk)? } else { Sv::Kw("auto".to_string()) };
            out.push((P::OffsetPosition, position.unwrap_or(kwv("normal"))));
            out.push((P::OffsetPath, path.unwrap_or(Sv::Motion(None))));
            out.push((P::OffsetDistance, distance.unwrap_or(Sv::Len(Len::ZERO))));
            out.push((P::OffsetRotate, rotate.unwrap_or(Sv::OffsetRotate(true, 0.0))));
            out.push((P::OffsetAnchor, anchor));
            Ok(())
        }
        "columns" => {
            // `<'column-width'> || <'column-count'>`. `auto` is a value of each of the two.
            let (mut width, mut count, mut autos) = (None, None, 0);
            for _ in 0..2 {
                if input.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
                    autos += 1;
                    continue;
                }
                if count.is_none() {
                    if let Ok(v) = input.try_parse(|i| parse_longhand(Syn::ColumnCount, i, quirk)) {
                        count = Some(v);
                        continue;
                    }
                }
                if width.is_none() {
                    if let Ok(v) = input.try_parse(|i| parse_longhand(Syn::ColumnWidth, i, quirk)) {
                        width = Some(v);
                        continue;
                    }
                }
                break;
            }
            if autos == 0 && width.is_none() && count.is_none() {
                return Err(());
            }
            out.push((P::ColumnWidth, width.unwrap_or(kwv("auto"))));
            out.push((P::ColumnCount, count.unwrap_or(kwv("auto"))));
            let height = if input.try_parse(|i| i.expect_delim('/')).is_ok() { parse_longhand(Syn::ColumnWidth, input, quirk)? } else { kwv("auto") };
            out.extend([(P::ColumnHeight, height), (P::ColumnWrap, kwv("auto"))]);
            Ok(())
        }
        "place-items" => two(input, P::AlignItems, P::JustifyItems, out),
        "place-self" => two(input, P::AlignSelf, P::JustifySelf, out),
        "place-content" => {
            let align = parse_longhand(P::AlignContent.syntax(), input, quirk)?;
            let justify = input.try_parse(|i| parse_longhand(P::JustifyContent.syntax(), i, quirk));
            // `justify-content` has no baseline.
            let baseline = matches!(&align, Sv::Align(a) if matches!(a.kind, AlignKind::Baseline | AlignKind::LastBaseline));
            let justify = justify.unwrap_or(if baseline { Sv::Align(Alignment::new(AlignKind::Start)) } else { align.clone() });
            out.push((P::AlignContent, align));
            out.push((P::JustifyContent, justify));
            Ok(())
        }
        "grid-row" | "grid-column" | "grid-area" => {
            // An omitted line is the name of the line before it, or `auto`.
            let mut lines = vec![grid::parse_grid_line(input)?];
            let max = if name == "grid-area" { 4 } else { 2 };
            while lines.len() < max && input.try_parse(|i| i.expect_delim('/')).is_ok() {
                lines.push(grid::parse_grid_line(input)?);
            }
            let or_auto = |l: &GridLine| match l {
                GridLine::Ident(_) => l.clone(),
                _ => GridLine::Auto,
            };
            let props: Vec<Prop> = shorthand(name).ok_or(())?;
            if name == "grid-area" {
                let column_start = lines.get(1).cloned().unwrap_or_else(|| or_auto(&lines[0]));
                let row_end = lines.get(2).cloned().unwrap_or_else(|| or_auto(&lines[0]));
                let column_end = lines.get(3).cloned().unwrap_or_else(|| or_auto(&column_start));
                lines = vec![lines[0].clone(), column_start, row_end, column_end];
            } else if lines.len() == 1 {
                let end = or_auto(&lines[0]);
                lines.push(end);
            }
            out.extend(props.into_iter().zip(lines.into_iter().map(Sv::GridLine)));
            Ok(())
        }
        "grid-template" | "grid" => parse_grid(name, input, out),
        "overflow" => two(input, P::OverflowX, P::OverflowY, out),
        // A value with one length and a value with two lengths: `auto` belongs to the length after it.
        "contain-intrinsic-size" => two(input, P::ContainIntrinsicWidth, P::ContainIntrinsicHeight, out),
        "corner-top-shape" | "corner-right-shape" | "corner-bottom-shape" | "corner-left-shape" | "corner-block-start-shape" | "corner-block-end-shape"
        | "corner-inline-start-shape" | "corner-inline-end-shape" | "border-spacing" | "overscroll-behavior" | "scroll-padding-inline" | "scroll-padding-block" | "scroll-margin-inline" | "scroll-margin-block" => {
            let props = shorthand(name).ok_or(())?;
            two(input, props[0], props[1], out)
        }
        "white-space" | "text-wrap" => {
            // `white-space`: `normal | pre | pre-wrap | pre-line`, or `<'white-space-collapse'> || <'text-wrap-mode'>`.
            // `text-wrap`: `<'text-wrap-mode'> || <'text-wrap-style'>`. A longhand without a value gets its initial value.
            let (a, b, initial) = if name == "white-space" {
                (P::WhiteSpaceCollapse, P::TextWrapMode, ["collapse", "wrap"])
            } else {
                (P::TextWrapMode, P::TextWrapStyle, ["wrap", "auto"])
            };
            let kwv = |s: &str| Sv::Kw(s.to_string());
            if name == "white-space" {
                let old = input.try_parse(|i| {
                    let ident = i.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
                    match ident.as_str() {
                        "normal" => Ok(["collapse", "wrap"]),
                        "pre" => Ok(["preserve", "nowrap"]),
                        "pre-wrap" => Ok(["preserve", "wrap"]),
                        "pre-line" => Ok(["preserve-breaks", "wrap"]),
                        _ => Err(()),
                    }
                });
                if let Ok([x, y]) = old {
                    out.push((a, kwv(x)));
                    out.push((b, kwv(y)));
                    return Ok(());
                }
            }
            let (mut x, mut y) = (None, None);
            for _ in 0..2 {
                if x.is_none() {
                    if let Ok(v) = input.try_parse(|i| parse_longhand(a.syntax(), i, false)) {
                        x = Some(v);
                        continue;
                    }
                }
                if y.is_none() {
                    if let Ok(v) = input.try_parse(|i| parse_longhand(b.syntax(), i, false)) {
                        y = Some(v);
                        continue;
                    }
                }
                break;
            }
            if x.is_none() && y.is_none() {
                return Err(());
            }
            out.push((a, x.unwrap_or(kwv(initial[0]))));
            out.push((b, y.unwrap_or(kwv(initial[1]))));
            Ok(())
        }
        "border-radius" => {
            let lens = |v: [Sv; 4]| v.map(|s| if let Sv::Len(l) = s { l } else { Len::ZERO });
            let one = |i: &mut Parser| sourced(i, |i| parse_len_nonneg(i, true).map(Sv::Len));
            let four = |input: &mut Parser| -> PR<[Sv; 4]> {
                let a = one(input)?;
                let Ok(b) = input.try_parse(one) else {
                    return Ok([a.clone(), a.clone(), a.clone(), a]);
                };
                let Ok(c) = input.try_parse(one) else {
                    return Ok([a.clone(), b.clone(), a, b]);
                };
                let Ok(d) = input.try_parse(one) else {
                    return Ok([a, b.clone(), c, b]);
                };
                Ok([a, b, c, d])
            };
            let h = lens(four(input)?);
            let v = if input.try_parse(|i| i.expect_delim('/')).is_ok() {
                lens(four(input)?)
            } else {
                h.clone()
            };
            for (i, (h, v)) in h.into_iter().zip(v).enumerate() {
                out.push((RADIUS[i], Sv::Pair(h, v)));
            }
            Ok(())
        }
        "border"
        | "border-top"
        | "border-right"
        | "border-bottom"
        | "border-left"
        | "outline"
        | "border-block-start"
        | "border-block-end"
        | "border-inline-start"
        | "border-inline-end"
        | "border-inline"
        | "border-block" => {
            let outline = name == "outline";
            let style_syn = if outline { P::OutlineStyle.syntax() } else { P::BorderTopStyle.syntax() };
            let [width, style, color] = parse_line(input, style_syn, quirk)?;
            if outline {
                out.push((P::OutlineWidth, width));
                out.push((P::OutlineStyle, style));
                out.push((P::OutlineColor, color));
            } else {
                let sides: &[usize] = match name {
                    "border" => &[0, 1, 2, 3],
                    "border-top" | "border-block-start" => &[0],
                    "border-right" | "border-inline-end" => &[1],
                    "border-bottom" | "border-block-end" => &[2],
                    "border-inline" => &[3, 1],
                    "border-block" => &[0, 2],
                    _ => &[3],
                };
                for &i in sides {
                    out.push((BORDER_WIDTH[i], width.clone()));
                    out.push((BORDER_STYLE[i], style.clone()));
                    out.push((BORDER_COLOR[i], color.clone()));
                }
                if name == "border" {
                    out.extend(border_image_initial());
                }
            }
            Ok(())
        }
        "background" => parse_background(input, out),
        "background-position" | "mask-position" => {
            let mut list = vec![parse_layer(LayerSyn::Position, input)?];
            while input.try_parse(|i| i.expect_comma()).is_ok() {
                list.push(parse_layer(LayerSyn::Position, input)?);
            }
            push_positions(if name == "mask-position" { P::MaskPositionX } else { P::BackgroundPositionX }, list, out);
            Ok(())
        }
        "border-image" => parse_border_image(input, out),
        "-webkit-mask-box-image" => {
            let found = with_fill(box_image(input)?);
            out.extend(mask_box_initial().into_iter().zip(found).map(|((p, initial), v)| (p, v.unwrap_or(initial))));
            Ok(())
        }
        name if rule_shorthand(name).is_some() => parse_rule_shorthand(name, input, quirk, out),
        "marker" => {
            let value = parse_longhand(P::MarkerStart.syntax(), input, false)?;
            out.extend([P::MarkerStart, P::MarkerMid, P::MarkerEnd].map(|p| (p, value.clone())));
            Ok(())
        }
        "mask" => parse_mask(input, out),
        "font" => {
            let (mut style, mut weight, mut caps, mut width) = (None, None, None, None);
            for _ in 0..4 {
                if ident_in(input, |s| s == "normal").is_ok() {
                    continue;
                }
                if caps.is_none() {
                    caps = ident_in(input, |s| s == "small-caps").ok();
                    if caps.is_some() {
                        continue;
                    }
                }
                if width.is_none() {
                    // Only the keywords: a percentage is the font size.
                    let word = |s: &str| super::font_face::WIDTHS.iter().find(|w| w.0 == s);
                    let state = input.state();
                    width = ident_in(input, |s| word(s).is_some()).ok().and_then(|s| word(&s)).map(|w| w.1);
                    if width.is_some() {
                        input.reset(&state);
                        width = sourced(input, |i| super::font_face::parse_stretch(i).map(Sv::Num).ok_or(())).ok().map(|_| width.unwrap_or(100.0));
                        continue;
                    }
                }
                if style.is_none() {
                    if let Ok(v) =
                        input.try_parse(|i| parse_longhand(P::FontStyle.syntax(), i, false))
                    {
                        style = Some(v);
                        continue;
                    }
                }
                if weight.is_none() {
                    if let Ok(v) = input.try_parse(|i| parse_longhand(Syn::FontWeight, i, false)) {
                        weight = Some(v);
                        continue;
                    }
                }
                break;
            }
            const SYSTEM: [&str; 6] = ["caption", "icon", "menu", "message-box", "small-caption", "status-bar"];
            let none_before = style.is_none() && weight.is_none() && caps.is_none() && width.is_none();
            let system = none_before && ident_in(input, |s| SYSTEM.contains(&s)).is_ok();
            let size = if system { kwv("medium") } else { parse_longhand(Syn::FontSize, input, false)? };
            let line_height = if input.try_parse(|i| i.expect_delim('/')).is_ok() {
                parse_longhand(Syn::LineHeight, input, false)?
            } else {
                kwv("normal")
            };
            let family = if system { Sv::Families(vec!["system-ui".to_string()]) } else { parse_longhand(Syn::Families, input, false)? };
            out.push((P::FontStyle, style.unwrap_or(kwv("normal"))));
            out.push((P::FontWeight, weight.unwrap_or(kwv("normal"))));
            out.push((P::FontSize, size));
            out.push((P::LineHeight, line_height));
            out.push((P::FontFamily, family));
            for p in FONT_VARIANT {
                let caps = caps.take_if(|_| p == P::FontVariantCaps);
                out.push((p, Sv::Kw(caps.unwrap_or_else(|| "normal".to_string()))));
            }
            out.push((P::FontStretch, width.map_or_else(|| kwv("normal"), Sv::Num)));
            for p in [P::FontKerning, P::FontFeatureSettings, P::FontVariationSettings, P::FontOpticalSizing, P::FontSizeAdjust] {
                out.push((p, kwv(match p { P::FontKerning | P::FontOpticalSizing => "auto", P::FontSizeAdjust => "none", _ => "normal" })));
            }
            Ok(())
        }
        "font-variant" => {
            let mut found: [Vec<(usize, String)>; 6] = Default::default();
            let alone = ident_in(input, |s| matches!(s, "normal" | "none")).ok();
            let groups = |p: P| if let Syn::Words(_, groups) = p.syntax() { groups } else { &[] };
            let place = |s: &str| FONT_VARIANT.iter().enumerate().find_map(|(i, p)| groups(*p).iter().position(|g| g.contains(&s)).map(|g| (i, g)));
            let mut alternates = Vec::new();
            loop {
                let Ok(word) = ident_in(input, |s| alone.is_none() && place(s).is_some()) else {
                    if alone.is_some() {
                        break;
                    }
                    let Ok(part) = input.try_parse(super::feature_values::alternate) else { break };
                    super::feature_values::add_alternate(&mut alternates, part)?;
                    continue;
                };
                let (i, group) = place(&word).ok_or(())?;
                if found[i].iter().any(|(g, _)| *g == group) {
                    return Err(());
                }
                found[i].push((group, word));
            }
            if alone.is_none() && alternates.is_empty() && found.iter().all(Vec::is_empty) {
                return Err(());
            }
            for (p, mut words) in FONT_VARIANT.into_iter().zip(found) {
                if p == P::FontVariantAlternates && !alternates.is_empty() {
                    out.push((p, Sv::Alternates(std::mem::take(&mut alternates).into())));
                    continue;
                }
                words.sort();
                let text = words.into_iter().map(|w| w.1).collect::<Vec<_>>().join(" ");
                let none = p == P::FontVariantLigatures && alone.as_deref() == Some("none");
                out.push((p, Sv::Kw(if none { "none".to_string() } else if text.is_empty() { "normal".to_string() } else { text })));
            }
            Ok(())
        }
        "font-synthesis" => {
            const WORDS: [(P, &str); 3] = [(P::FontSynthesisWeight, "weight"), (P::FontSynthesisStyle, "style"), (P::FontSynthesisSmallCaps, "small-caps")];
            let mut on = Vec::new();
            if ident_in(input, |s| s == "none").is_err() {
                while let Ok(word) = ident_in(input, |s| WORDS.iter().any(|w| w.1 == s)) {
                    if on.contains(&word) {
                        return Err(());
                    }
                    on.push(word);
                }
                if on.is_empty() {
                    return Err(());
                }
            }
            for (p, word) in WORDS {
                out.push((p, kwv(if on.iter().any(|w| w == word) { "auto" } else { "none" })));
            }
            Ok(())
        }
        "flex" => {
            if ident_in(input, |s| s == "none").is_ok() {
                out.push((P::FlexGrow, Sv::Num(0.0)));
                out.push((P::FlexShrink, Sv::Num(0.0)));
                out.push((P::FlexBasis, kwv("auto")));
                return Ok(());
            }
            let (mut grow, mut shrink, mut basis) = (None, None, None);
            for _ in 0..2 {
                if grow.is_none() {
                    if let Ok(g) = input.try_parse(|i| parse_longhand(Syn::NumNN, i, false)) {
                        grow = Some(g);
                        if let Ok(s) = input.try_parse(|i| parse_longhand(Syn::NumNN, i, false)) {
                            shrink = Some(s);
                        }
                        continue;
                    }
                }
                if basis.is_none() {
                    // `calc-size()` is valid only in `flex-basis`, as in Chrome.
                    if let Ok(b) = input.try_parse(|i| parse_longhand(Syn::Size, i, false)) {
                        basis = Some(b);
                        continue;
                    }
                }
                break;
            }
            if grow.is_none() && basis.is_none() {
                return Err(());
            }
            // Without a basis, the basis of the shorthand is 0%.
            out.push((P::FlexGrow, grow.unwrap_or(Sv::Num(1.0))));
            out.push((P::FlexShrink, shrink.unwrap_or(Sv::Num(1.0))));
            out.push((P::FlexBasis, basis.unwrap_or(Sv::Len(Len::Pct(0.0)))));
            Ok(())
        }
        "flex-flow" => {
            let (mut dir, mut wrap) = (None, None);
            for _ in 0..2 {
                if dir.is_none() {
                    if let Ok(v) =
                        input.try_parse(|i| parse_longhand(P::FlexDirection.syntax(), i, false))
                    {
                        dir = Some(v);
                        continue;
                    }
                }
                if wrap.is_none() {
                    if let Ok(v) =
                        input.try_parse(|i| parse_longhand(P::FlexWrap.syntax(), i, false))
                    {
                        wrap = Some(v);
                        continue;
                    }
                }
                break;
            }
            if dir.is_none() && wrap.is_none() {
                return Err(());
            }
            out.push((P::FlexDirection, dir.unwrap_or(kwv("row"))));
            out.push((P::FlexWrap, wrap.unwrap_or(kwv("nowrap"))));
            Ok(())
        }
        "list-style" => {
            let (mut ty, mut pos, mut image) = (None, None, None);
            let mut any = false;
            for _ in 0..3 {
                if pos.is_none() {
                    if let Ok(v) =
                        input.try_parse(|i| parse_longhand(P::ListStylePosition.syntax(), i, false))
                    {
                        pos = Some(v);
                        any = true;
                        continue;
                    }
                }
                if ty.is_none() {
                    if let Ok(v) =
                        input.try_parse(|i| parse_longhand(P::ListStyleType.syntax(), i, false))
                    {
                        ty = Some(v);
                        any = true;
                        continue;
                    }
                }
                if image.is_none() {
                    if let Ok(v) = input.try_parse(|i| parse_longhand(Syn::Image, i, false)) {
                        image = Some(v);
                        any = true;
                        continue;
                    }
                }
                break;
            }
            if !any {
                return Err(());
            }
            // One `none` is for the image if another word is the type.
            if matches!(&ty, Some(Sv::Kw(k)) if k == "none") && image.is_none() {
                if let Ok(v) = input.try_parse(|i| parse_longhand(P::ListStyleType.syntax(), i, false)) {
                    ty = Some(v);
                }
            }
            out.push((P::ListStyleType, ty.unwrap_or(kwv("disc"))));
            out.push((P::ListStylePosition, pos.unwrap_or(kwv("outside"))));
            out.push((P::ListStyleImage, image.unwrap_or(Sv::Image(BgImage::None))));
            Ok(())
        }
        "text-emphasis" | "-webkit-text-stroke" => {
            let stroke = name == "-webkit-text-stroke";
            let syn = if stroke { Syn::StrokeWidth } else { Syn::Emphasis };
            let (mut style, mut color) = (None, None);
            loop {
                if style.is_none() {
                    style = input.try_parse(|i| parse_longhand(syn, i, false)).ok();
                    if style.is_some() {
                        continue;
                    }
                }
                if color.is_none() {
                    color = input.try_parse(|i| parse_longhand(Syn::Color, i, false)).ok();
                    if color.is_some() {
                        continue;
                    }
                }
                break;
            }
            if style.is_none() && color.is_none() {
                return Err(());
            }
            let color = color.unwrap_or(Sv::Color(CssColor::Current));
            if stroke {
                out.extend([(P::TextStrokeWidth, style.unwrap_or(Sv::Len(Len::Px(0.0)))), (P::TextStrokeColor, color)]);
            } else {
                out.extend([(P::TextEmphasisStyle, style.unwrap_or(kwv("none"))), (P::TextEmphasisColor, color)]);
            }
            Ok(())
        }
        "text-decoration" => {
            const PARTS: [Prop; 4] = [P::TextDecorationLine, P::TextDecorationThickness, P::TextDecorationStyle, P::TextDecorationColor];
            let mut found = [const { None }; 4];
            while !input.is_exhausted() {
                let next = PARTS.iter().zip(&mut found).find_map(|(p, slot)| {
                    let value = input.try_parse(|i| parse_longhand(p.syntax(), i, false)).ok()?;
                    slot.is_none().then(|| *slot = Some(value))
                });
                next.ok_or(())?;
            }
            if found.iter().all(Option::is_none) {
                return Err(());
            }
            let initial = [Sv::DecorLines(0), kwv("auto"), kwv("solid"), Sv::Color(CssColor::Current)];
            out.extend(PARTS.into_iter().zip(found.into_iter().zip(initial).map(|(v, initial)| v.unwrap_or(initial))));
            Ok(())
        }
        _ => Err(()),
    }
}

/// Parses the `grid-template` shorthand and the `grid` shorthand.
fn parse_grid(name: &str, input: &mut Parser, out: &mut Out) -> PR<()> {
    let none = || Sv::Tracks(Rc::new(Vec::new()));
    let auto = || Sv::AutoTracks(vec![TrackSize::auto()]);
    let flow = |column: bool, dense: bool| Sv::AutoFlow(GridAutoFlow { column, dense });
    // `auto-flow` and `dense` in one of the two orders.
    let auto_flow = |i: &mut Parser| -> PR<bool> {
        let mut dense = i.try_parse(|i| i.expect_ident_matching("dense")).is_ok();
        i.expect_ident_matching("auto-flow").map_err(|_| ())?;
        dense |= i.try_parse(|i| i.expect_ident_matching("dense")).is_ok();
        Ok(dense)
    };
    let mut values: Out = Vec::new();
    if let Ok((rows, columns, areas)) = input.try_parse(grid::parse_template) {
        values.push((P::GridTemplateRows, Sv::Tracks(Rc::new(rows))));
        values.push((P::GridTemplateColumns, Sv::Tracks(Rc::new(columns))));
        values.push((P::GridTemplateAreas, Sv::Areas(Rc::new(areas))));
        if name == "grid" {
            values.push((P::GridAutoRows, auto()));
            values.push((P::GridAutoColumns, auto()));
            values.push((P::GridAutoFlow, flow(false, false)));
        }
    } else if name != "grid" {
        return Err(());
    } else if let Ok(dense) = input.try_parse(auto_flow) {
        // `auto-flow <auto-rows>? / <columns>`.
        let rows = input.try_parse(grid::parse_auto_tracks).map(Sv::AutoTracks).unwrap_or_else(|_| auto());
        input.expect_delim('/').map_err(|_| ())?;
        let columns = grid::parse_track_list(input)?;
        values.push((P::GridTemplateRows, none()));
        values.push((P::GridTemplateColumns, Sv::Tracks(Rc::new(columns))));
        values.push((P::GridTemplateAreas, Sv::Areas(Rc::new(GridAreas::default()))));
        values.push((P::GridAutoRows, rows));
        values.push((P::GridAutoColumns, auto()));
        values.push((P::GridAutoFlow, flow(false, dense)));
    } else {
        // `<rows> / auto-flow <auto-columns>?`.
        let rows = grid::parse_track_list(input)?;
        input.expect_delim('/').map_err(|_| ())?;
        let dense = auto_flow(input)?;
        let columns = input.try_parse(grid::parse_auto_tracks).map(Sv::AutoTracks).unwrap_or_else(|_| auto());
        values.push((P::GridTemplateRows, Sv::Tracks(Rc::new(rows))));
        values.push((P::GridTemplateColumns, none()));
        values.push((P::GridTemplateAreas, Sv::Areas(Rc::new(GridAreas::default()))));
        values.push((P::GridAutoRows, auto()));
        values.push((P::GridAutoColumns, columns));
        values.push((P::GridAutoFlow, flow(true, dense)));
    }
    out.extend(values);
    Ok(())
}

/// Parses the `background` shorthand: one or more layers. Only the last layer can have a color.
fn parse_background(input: &mut Parser, out: &mut Out) -> PR<()> {
    let color = parse_layers(
        input,
        out,
        &[
            (P::BackgroundImage, LayerSyn::Image, Sv::Image(BgImage::None)),
            (P::BackgroundPositionX, LayerSyn::Position, Sv::Pair(Len::Pct(0.0), Len::Pct(0.0))),
            (P::BackgroundSize, LayerSyn::Size, Sv::SizePair(Box::new(kwv("auto")), Box::new(kwv("auto")))),
            (P::BackgroundRepeat, LayerSyn::Repeat, Sv::Repeat(RepeatMode::Repeat, RepeatMode::Repeat)),
            (P::BackgroundOrigin, LayerSyn::Box, kwv("padding-box")),
            (P::BackgroundClip, LayerSyn::Clip, kwv("border-box")),
            (P::BackgroundAttachment, LayerSyn::Attachment, kwv("scroll")),
        ],
        true,
    )?;
    out.push((P::BackgroundColor, color.unwrap_or(Sv::Color(CssColor::Rgba(crate::geom::Color::TRANSPARENT)))));
    Ok(())
}

/// Parses the `mask` shorthand: one or more layers.
fn parse_mask(input: &mut Parser, out: &mut Out) -> PR<()> {
    parse_layers(
        input,
        out,
        &[
            (P::MaskImage, LayerSyn::Image, Sv::Image(BgImage::None)),
            (P::MaskPositionX, LayerSyn::Position, Sv::Pair(Len::Pct(0.0), Len::Pct(0.0))),
            (P::MaskSize, LayerSyn::Size, Sv::SizePair(Box::new(kwv("auto")), Box::new(kwv("auto")))),
            (P::MaskRepeat, LayerSyn::Repeat, Sv::Repeat(RepeatMode::Repeat, RepeatMode::Repeat)),
            (P::MaskOrigin, LayerSyn::MaskBox, kwv("border-box")),
            (P::MaskClip, LayerSyn::MaskClip, kwv("border-box")),
            (P::MaskComposite, LayerSyn::MaskComposite, kwv("add")),
            (P::MaskMode, LayerSyn::MaskMode, kwv("match-source")),
        ],
        false,
    )?;
    Ok(())
}

/// Gives the two longhands of a list of positions their values. `x` is the longhand of the horizontal axis.
fn push_positions(x: Prop, list: Vec<Sv>, out: &mut Out) {
    let y = if x == P::MaskPositionX { P::MaskPositionY } else { P::BackgroundPositionY };
    let split = |v| if let Sv::Pair(x, y) = v { (Sv::Len(x), Sv::Len(y)) } else { (Sv::Len(Len::Pct(0.0)), Sv::Len(Len::Pct(0.0))) };
    let (xs, ys) = list.into_iter().map(split).unzip();
    out.extend([(x, Sv::List(xs)), (y, Sv::List(ys))]);
}

/// Parses the layers of `background` or `mask`. `props` has the longhands with their initial values: the position,
/// the size, the origin, and the clip are at fixed places. If `color` is true, the last layer can have a color: the
/// result has it.
fn parse_layers(input: &mut Parser, out: &mut Out, props: &[(Prop, LayerSyn, Sv)], color: bool) -> PR<Option<Sv>> {
    const POSITION: usize = 1;
    const SIZE: usize = 2;
    const ORIGIN: usize = 4;
    const CLIP: usize = 5;
    let mut lists: Vec<Vec<Sv>> = vec![Vec::new(); props.len()];
    let mut found = None;
    loop {
        // A color is only in the last layer.
        if found.is_some() {
            return Err(());
        }
        let mut values: Vec<Option<Sv>> = vec![None; props.len()];
        let mut any = false;
        'layer: loop {
            for (k, (_, syn, _)) in props.iter().enumerate() {
                // The size comes only after the position. The second box is the clip, and `text` is always the clip.
                if k == SIZE || values[k].is_some() {
                    continue;
                }
                // `none` is an image, and a color name is not a position: the order of the tests has no effect.
                if let Ok(v) = input.try_parse(|i| parse_layer(*syn, i)) {
                    values[k] = Some(v);
                    if k == POSITION && input.try_parse(|i| i.expect_delim('/')).is_ok() {
                        values[SIZE] = Some(parse_layer(LayerSyn::Size, input)?);
                    }
                    any = true;
                    continue 'layer;
                }
            }
            if color && found.is_none() {
                if let Ok(v) = input.try_parse(|i| parse_longhand(Syn::Color, i, false)) {
                    found = Some(v);
                    any = true;
                    continue;
                }
            }
            break;
        }
        if !any {
            return Err(());
        }
        // One box is the origin and the clip.
        if values[CLIP].is_none() {
            values[CLIP] = values[ORIGIN].clone();
        }
        for (k, v) in values.into_iter().enumerate() {
            lists[k].push(v.unwrap_or_else(|| props[k].2.clone()));
        }
        if input.try_parse(|i| i.expect_comma()).is_err() {
            break;
        }
    }
    for (k, ((prop, _, _), list)) in props.iter().zip(lists).enumerate() {
        if k == POSITION {
            push_positions(*prop, list, out);
        } else {
            out.push((*prop, Sv::List(list)));
        }
    }
    Ok(found)
}

/// Parses a CSS-wide keyword that is the full value.
fn parse_wide(input: &mut Parser) -> PR<PValue> {
    let v = match parse_ident(input)?.as_str() {
        "inherit" => PValue::Inherit,
        "initial" => PValue::Initial,
        "unset" => PValue::Unset,
        "revert" => PValue::Revert,
        "revert-layer" => PValue::RevertLayer,
        _ => return Err(()),
    };
    input.expect_exhausted().map_err(|_| ())?;
    Ok(v)
}

/// The value of the shorthand `all`. `None`: the text is not a value of it.
pub fn parse_all(text: &str) -> Option<PValue> {
    let mut input = ParserInput::new(text);
    parse_wide(&mut Parser::new(&mut input)).ok()
}

/// True for a longhand that the shorthand `all` sets (CSS Cascade 5, section 3.2).
pub fn all_sets(prop: Prop) -> bool {
    !matches!(prop, P::Direction | P::UnicodeBidi)
}

/// Parses the value of one property (a longhand or a shorthand) and adds the longhands to `out`.
/// `name` is in lower case. `input` holds only the value, without `!important`.
/// Returns an error for an unknown property and for a value that is not valid.
pub fn parse_property(
    name: &str,
    input: &mut Parser,
    quirk: bool,
    out: &mut Vec<(Prop, PValue)>,
) -> PR<()> {
    let name = canonical_name(name);
    let longhands = shorthand(name);
    let prop = Prop::from_name(name);
    if longhands.is_none() && prop.is_none() {
        return Err(());
    }
    if let Ok(v) = input.try_parse(parse_wide) {
        match (prop, longhands) {
            (Some(p), _) => out.push((p, v)),
            (None, Some(list)) => out.extend(list.into_iter().map(|p| (p, v.clone()))),
            _ => {}
        }
        return Ok(());
    }
    let mut values: Out = Vec::new();
    match prop {
        Some(p) => {
            let v = parse_longhand(p.syntax(), input, quirk)?;
            if matches!(&v, Sv::Kw(k) if !takes_keyword(p, k)) {
                return Err(());
            }
            values.push((p, v));
        }
        None => parse_shorthand(name, input, quirk, &mut values)?,
    }
    input.expect_exhausted().map_err(|_| ())?;
    out.extend(values.into_iter().map(|(p, v)| (p, PValue::Value(v))));
    Ok(())
}

/// False for a keyword of a size that is not a keyword of this property: the properties for sizes share one syntax.
fn takes_keyword(p: Prop, k: &str) -> bool {
    match p {
        P::Width | P::Height | P::MinWidth | P::MinHeight => !matches!(k, "content" | "none"),
        P::MaxWidth | P::MaxHeight => !matches!(k, "content" | "auto"),
        P::FlexBasis => k != "none" && !k.starts_with("-webkit-"),
        P::OutlineStyle => k != "hidden",
        _ => true,
    }
}

/// True if layout or paint reads the value of a declaration that parsed. `decls` is the result of the parser.
///
/// The parser accepts some values that the engine does not implement, so that a page does not lose the other
/// declarations of a fallback. `CSS.supports` and `@supports` must give false for them: a page that gets true
/// takes the branch for a feature that is not there. Add a value here when the parser maps it to another value.
pub fn has_effect(decls: &[Declaration]) -> bool {
    use crate::host::FontAbilities as A;
    decls.iter().all(|d| match &d.decl {
        // `font: initial`: the longhands that the host does not read have no part in the answer.
        Decl::Longhand(_, v) if decls.len() > 1 && !matches!(v, PValue::Value(_)) => true,
        // The initial value is in the shorthands, and it needs no ability of the host.
        Decl::Longhand(p, PValue::Value(Sv::Kw(k))) if FONT_ABILITIES.iter().any(|(list, _)| list.contains(p)) && matches!(k.as_str(), "normal" | "auto") => true,
        // The page itself selects the width of a web font.
        Decl::Longhand(P::FontStretch, _) => HOST_FONTS.with(|h| h.get().0.contains(A::WIDTH) || h.get().1),
        Decl::Longhand(p, _) if FONT_ABILITIES.iter().any(|(list, _)| list.contains(p)) => {
            HOST_FONTS.with(|h| FONT_ABILITIES.iter().all(|(list, ability)| !list.contains(p) || h.get().0.contains(*ability)))
        }
        // Only an element of the document is a filter, a clip path, or a mask element.
        Decl::Longhand(P::Filter | P::BackdropFilter, PValue::Value(Sv::Filters(list))) => !list.iter().any(|f| matches!(f, FilterFn::Url(u) if !u.starts_with('#'))),
        Decl::Longhand(P::ClipPath, PValue::Value(Sv::Shape(Some(shape)))) => !matches!(&shape.form, crate::shape::Form::Url(u) if !u.starts_with('#')),
        // The host shows no image as the cursor: the keyword at the end has the effect.
        Decl::Longhand(P::Cursor, PValue::Value(Sv::List(_))) => false,
        // Only an image from a URL is a list marker.
        Decl::Longhand(P::ListStyleImage, PValue::Value(Sv::Image(BgImage::Gradient(_)))) => false,
        Decl::Longhand(p, PValue::Value(Sv::Kw(k))) => !matches!(
            (p, k.as_str()),
                // The layout of each value of `text-wrap-style` is the layout of `auto`.
                (P::TextWrapStyle, "stable" | "pretty")
                // There is no dictionary for hyphenation.
                | (P::Hyphens, "auto")
                // The breaks have an effect only for columns.
                | (
                    P::BreakBefore | P::BreakAfter,
                    "avoid-page" | "page" | "left" | "right" | "recto" | "verso"
                )
                | (P::BreakInside, "avoid-page")
        ),
        _ => true,
    })
}

/// Parses the text of a value for a property. The cascade uses this function after it substitutes `var()`.
pub fn parse_property_text(name: &str, text: &str, out: &mut Vec<(Prop, PValue)>) -> PR<()> {
    // The text after the substitution of `var()` can nest deeper than each of its parts.
    if super::nests_too_deep(text) {
        return Err(());
    }
    let mut input = ParserInput::new(text);
    let mut parser = Parser::new(&mut input);
    parse_property(name, &mut parser, false, out)
}

/// True if the tokens up to the end of the input contain `var(` or another function that the substitution replaces. The function reads the input to its end.
pub fn has_var(input: &mut Parser) -> bool {
    if crate::guard::stack_low() {
        return false;
    }
    let mut found = false;
    while let Ok(token) = input.next_including_whitespace().cloned() {
        match token {
            Token::Function(ref name) => {
                if super::vars::is_reference(name) {
                    found = true;
                }
                let nested: Result<bool, cssparser::ParseError<()>> =
                    input.parse_nested_block(|i| Ok(has_var(i)));
                found |= nested.unwrap_or(false);
            }
            Token::ParenthesisBlock | Token::SquareBracketBlock | Token::CurlyBracketBlock => {
                let nested: Result<bool, cssparser::ParseError<()>> =
                    input.parse_nested_block(|i| Ok(has_var(i)));
                found |= nested.unwrap_or(false);
            }
            _ => {}
        }
    }
    found
}
