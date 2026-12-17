//! The properties of text that few pages set: `TextStyle`, the group of the inherited ones, and the types of the
//! text decorations.

use super::{keywords, DecorLines, FromSv, ScrollbarColor, Size, TextEmphasisStyle};
use crate::css::color::CssColor;
use crate::css::properties::Sv;
use crate::css::values::{Ctx, LP};
use crate::geom::Color;
use std::rc::Rc;

/// The inherited properties of text, of the caret, and of the scroll bars that few pages set. `InheritedStyle` shares the group.
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub tab_size: TabSize,
    pub text_align_last: TextAlignLast,
    pub text_justify: TextJustify,
    /// `hyphenate-character`. `auto` is `None`.
    pub hyphenate_character: Hyphen,
    /// `text-underline-offset`: `auto` or a length. A percentage is a part of the font size.
    pub underline_offset: Size,
    /// `text-indent`.
    pub indent: TextIndent,
    pub skip_ink: SkipInk,
    pub emphasis_style: TextEmphasisStyle,
    pub emphasis_color: CssColor,
    /// `caret-color`. `auto` is `None`.
    pub caret_color: Option<CssColor>,
    pub caret_animation: CaretAnimation,
    pub caret_shape: CaretShape,
    pub user_modify: UserModify,
    pub scrollbar_color: ScrollbarColor,
    /// `orphans` and `widows`: the smallest number of lines of a block before a break and after it.
    pub orphans: Lines,
    pub widows: Lines,
    pub box_edge: TextBoxEdge,
    pub empty_cells: EmptyCells,
    pub security: TextSecurity,
    pub stroke_width: f32,
    pub stroke_color: CssColor,
    pub webkit_box_direction: BoxDirection,
    pub hanging: HangingPunctuation,
    pub autospace: TextAutospace,
    pub ruby_overhang: RubyOverhang,
    /// `-webkit-touch-callout`: if a long press on a link or on an image gives a menu.
    pub touch_callout: super::TouchCallout,
}

impl TextStyle {
    pub(super) fn new_initial() -> TextStyle {
        TextStyle {
            tab_size: TabSize::Number(8.0),
            text_align_last: TextAlignLast::Auto,
            text_justify: TextJustify::Auto,
            hyphenate_character: Hyphen(None),
            underline_offset: Size::Auto,
            indent: TextIndent::ZERO,
            skip_ink: SkipInk::Auto,
            emphasis_style: TextEmphasisStyle::None,
            emphasis_color: CssColor::Current,
            caret_color: None,
            caret_animation: CaretAnimation::Auto,
            caret_shape: CaretShape::Auto,
            user_modify: UserModify::None,
            scrollbar_color: ScrollbarColor(None),
            orphans: Lines(2),
            widows: Lines(2),
            box_edge: TextBoxEdge::Auto,
            empty_cells: EmptyCells::Show,
            security: TextSecurity::None,
            stroke_width: 0.0,
            stroke_color: CssColor::Current,
            webkit_box_direction: BoxDirection::Normal,
            hanging: HangingPunctuation::NONE,
            autospace: TextAutospace::NoAutospace,
            ruby_overhang: RubyOverhang::Auto,
            touch_callout: super::TouchCallout::Default,
        }
    }

    pub(super) fn list_bytes(&self) -> usize {
        let emphasis = match &self.emphasis_style {
            TextEmphasisStyle::Str(s) => super::part(s, s.len()),
            _ => 0,
        };
        crate::zoom::Scale::bytes(&self.underline_offset) + self.indent.length.bytes() + emphasis + self.hyphenate_character.0.as_ref().map_or(0, |s| super::part(s, s.len()))
    }

    /// True if the layout is the same with the two groups.
    pub(super) fn same_layout(&self, new: &TextStyle) -> bool {
        let mut s = self.clone();
        s.underline_offset = new.underline_offset.clone();
        s.skip_ink = new.skip_ink;
        s.emphasis_color = new.emphasis_color.clone();
        s.caret_color = new.caret_color.clone();
        s.caret_animation = new.caret_animation;
        s.caret_shape = new.caret_shape;
        s.user_modify = new.user_modify;
        s.scrollbar_color = new.scrollbar_color.clone();
        s.touch_callout = new.touch_callout;
        s.empty_cells = new.empty_cells;
        s.stroke_width = new.stroke_width;
        s.stroke_color = new.stroke_color.clone();
        s == *new
    }
}

keywords!(TextAlignLast {
    Auto = "auto", Start = "start", End = "end", Left = "left", Right = "right", Center = "center", Justify = "justify",
});
keywords!(TextJustify { Auto = "auto", None = "none", InterWord = "inter-word", InterCharacter = "inter-character" | "distribute" });
keywords!(TextAutospace { NoAutospace = "no-autospace", Normal = "normal" });
// `none` is an old name of `spaces`, as in Chrome.
keywords!(RubyOverhang { Auto = "auto", Spaces = "spaces" | "none" });
// `auto` is a bar, as in Chrome.
keywords!(CaretShape { Auto = "auto", Bar = "bar", Block = "block", Underscore = "underscore" });
keywords!(CaretAnimation { Auto = "auto", Manual = "manual" });
// A page cannot write the names with a space: they are the values that the attribute `contenteditable` gives, and the
// initial value. Then the attribute decides (`editing::is_editable`).
keywords!(UserModify {
    ReadOnly = "read-only", ReadWrite = "read-write", Plain = "read-write-plaintext-only",
    None = "attr none", AttrReadWrite = "attr true", AttrPlain = "attr plaintext-only",
});

impl UserModify {
    pub(crate) fn text(self) -> &'static str {
        match self {
            UserModify::ReadOnly | UserModify::None => "read-only",
            UserModify::ReadWrite | UserModify::AttrReadWrite => "read-write",
            UserModify::Plain | UserModify::AttrPlain => "read-write-plaintext-only",
        }
    }
}

keywords!(BaselineSource { Auto = "auto", First = "first", Last = "last" });
keywords!(SkipInk { Auto = "auto", None = "none", All = "all" });
keywords!(DecorStyle { Solid = "solid", Double = "double", Dotted = "dotted", Dashed = "dashed", Wavy = "wavy" });
keywords!(EmptyCells { Show = "show", Hide = "hide" });
keywords!(TextSecurity { None = "none", Disc = "disc", Circle = "circle", Square = "square" });
keywords!(UserDrag { Auto = "auto", None = "none", Element = "element" });

impl TextSecurity {
    /// The character that shows in the place of each character.
    pub(crate) fn mark(self) -> Option<char> {
        match self {
            TextSecurity::None => None,
            TextSecurity::Disc => Some('\u{2022}'),
            TextSecurity::Circle => Some('\u{25E6}'),
            TextSecurity::Square => Some('\u{25A0}'),
        }
    }
}

keywords!(BoxAlign { Stretch = "stretch", Start = "start", End = "end", Center = "center", Baseline = "baseline" });
keywords!(BoxPack { Start = "start", End = "end", Center = "center", Justify = "justify" });
keywords!(BoxDirection { Normal = "normal", Reverse = "reverse" });
keywords!(BoxOrient { Horizontal = "horizontal" | "inline-axis", Vertical = "vertical" | "block-axis" });

// `text-box-trim` and `text-box-edge` (CSS Inline 3, section 5). The second word of an edge is the one at the end.
keywords!(TextBoxTrim { None = "none", TrimStart = "trim-start", TrimEnd = "trim-end", TrimBoth = "trim-both" });
keywords!(TextBoxEdge {
    Auto = "auto", Text = "text", TextAlphabetic = "text alphabetic", Cap = "cap text", CapAlphabetic = "cap alphabetic",
    Ex = "ex text", ExAlphabetic = "ex alphabetic",
});

impl TextBoxTrim {
    pub fn start(self) -> bool {
        matches!(self, TextBoxTrim::TrimStart | TextBoxTrim::TrimBoth)
    }

    pub fn end(self) -> bool {
        matches!(self, TextBoxTrim::TrimEnd | TextBoxTrim::TrimBoth)
    }
}

/// `hanging-punctuation`: one bit for each word of `WORDS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HangingPunctuation(u8);

impl HangingPunctuation {
    pub const NONE: HangingPunctuation = HangingPunctuation(0);
    /// The words in the order of the computed value.
    pub const WORDS: [&str; 4] = ["first", "force-end", "allow-end", "last"];

    pub fn first(self) -> bool {
        self.0 & 1 != 0
    }

    pub fn force_end(self) -> bool {
        self.0 & 2 != 0
    }

    pub fn allow_end(self) -> bool {
        self.0 & 4 != 0
    }

    pub fn last(self) -> bool {
        self.0 & 8 != 0
    }

    pub fn text(self) -> String {
        let words: Vec<&str> = Self::WORDS.iter().enumerate().filter(|(i, _)| self.0 & 1 << i != 0).map(|(_, w)| *w).collect();
        if words.is_empty() { "none".to_string() } else { words.join(" ") }
    }
}

impl FromSv for HangingPunctuation {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<HangingPunctuation> {
        let Sv::Kw(words) = sv else { return None };
        Some(HangingPunctuation(Self::WORDS.iter().enumerate().map(|(i, w)| u8::from(words.split(' ').any(|k| k == *w)) << i).sum()))
    }
}

/// A number of lines that is 1 or more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lines(pub u32);

impl FromSv for Lines {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<Lines> {
        match sv {
            Sv::Num(n) => Some(Lines(*n as u32)),
            _ => None,
        }
    }
}

/// `tab-size`: the distance between two tab stops, as a number of spaces or as a length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TabSize {
    Number(f32),
    Px(f32),
}

impl FromSv for TabSize {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<TabSize> {
        match sv {
            Sv::Num(n) => Some(TabSize::Number(*n)),
            Sv::Len(l) => Some(TabSize::Px(l.to_px(ctx, 0.0).max(0.0))),
            _ => None,
        }
    }
}

/// The characters that a line shows at the place of a hyphenation.
#[derive(Clone, Debug, PartialEq)]
pub struct Hyphen(pub Option<Rc<str>>);

impl Hyphen {
    pub fn text(&self) -> &str {
        self.0.as_deref().unwrap_or("-")
    }
}

impl FromSv for Hyphen {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<Hyphen> {
        match sv {
            Sv::Kw(_) => Some(Hyphen(None)),
            Sv::Str(s) => Some(Hyphen(Some(Rc::from(s.as_str())))),
            _ => None,
        }
    }
}

/// `text-indent`: a length, and the lines that have it.
#[derive(Clone, Debug, PartialEq)]
pub struct TextIndent {
    pub length: LP,
    /// The indent is on each line that has none without this keyword.
    pub hanging: bool,
    /// The indent is also on a line after a forced line break.
    pub each_line: bool,
}

impl TextIndent {
    pub const ZERO: TextIndent = TextIndent { length: LP::ZERO, hanging: false, each_line: false };
}

impl FromSv for TextIndent {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<TextIndent> {
        let list = match sv {
            Sv::List(list) => list.as_slice(),
            one => std::slice::from_ref(one),
        };
        let has = |word: &str| list.iter().any(|v| matches!(v, Sv::Kw(k) if k == word));
        let length = list.iter().find_map(|v| if let Sv::Len(l) = v { Some(l.to_lp(ctx)) } else { None })?;
        Some(TextIndent { length, hanging: has("hanging"), each_line: has("each-line") })
    }
}

keywords!(TextCase { None = "none", Uppercase = "uppercase", Lowercase = "lowercase", Capitalize = "capitalize" });

/// `text-transform`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextTransform {
    pub case: TextCase,
    pub full_width: bool,
    pub full_size_kana: bool,
}

impl TextTransform {
    pub const NONE: TextTransform = TextTransform { case: TextCase::None, full_width: false, full_size_kana: false };

    pub fn text(self) -> String {
        let case = match self.case {
            TextCase::None => "",
            TextCase::Uppercase => "uppercase",
            TextCase::Lowercase => "lowercase",
            TextCase::Capitalize => "capitalize",
        };
        let words = [case, if self.full_width { "full-width" } else { "" }, if self.full_size_kana { "full-size-kana" } else { "" }];
        let text = words.into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
        if text.is_empty() { "none".to_string() } else { text }
    }
}

impl FromSv for TextTransform {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<TextTransform> {
        let Sv::Kw(words) = sv else { return None };
        let mut t = TextTransform::NONE;
        for word in words.split(' ') {
            match word {
                "full-width" => t.full_width = true,
                "full-size-kana" => t.full_size_kana = true,
                word => t.case = TextCase::from_kw(word)?,
            }
        }
        Some(t)
    }
}

/// `line-clamp` and `-webkit-line-clamp`: the number of lines. Zero is `none`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineClamp(pub u32);

impl FromSv for LineClamp {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<LineClamp> {
        match sv {
            Sv::Kw(_) => Some(LineClamp(0)),
            Sv::Num(n) => Some(LineClamp(*n as u32)),
            _ => None,
        }
    }
}

/// `text-decoration-thickness`. A percentage is a part of the font size.
#[derive(Clone, Debug, PartialEq)]
pub enum DecorThickness {
    Auto,
    /// The Text interface has no thickness for a font: the used value is the one of `auto`.
    FromFont,
    Lp(LP),
}

impl FromSv for DecorThickness {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<DecorThickness> {
        match sv {
            Sv::Kw(k) if k == "from-font" => Some(DecorThickness::FromFont),
            Sv::Kw(_) => Some(DecorThickness::Auto),
            Sv::Len(l) => Some(DecorThickness::Lp(l.to_lp(ctx))),
            _ => None,
        }
    }
}

/// `initial-letter` (CSS Inline 3, section 7). The size 0 is `normal`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InitialLetter {
    /// The height of the letter in lines.
    pub size: f32,
    pub sink: Sink,
}

/// The number of lines next to the letter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sink {
    Auto,
    Drop,
    Raise,
    Lines(u32),
}

impl InitialLetter {
    pub const NORMAL: InitialLetter = InitialLetter { size: 0.0, sink: Sink::Auto };

    pub fn text(self) -> String {
        match self.sink {
            _ if self.size == 0.0 => "normal".to_string(),
            Sink::Auto => self.size.to_string(),
            Sink::Drop => format!("{} drop", self.size),
            Sink::Raise => format!("{} raise", self.size),
            Sink::Lines(n) => format!("{} {n}", self.size),
        }
    }

    /// The lines next to the letter.
    fn sink(self) -> f32 {
        match self.sink {
            Sink::Auto | Sink::Drop => self.size.floor(),
            Sink::Raise => 1.0,
            Sink::Lines(n) => n as f32,
        }
    }
}

impl FromSv for InitialLetter {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<InitialLetter> {
        match sv {
            Sv::Kw(_) => Some(InitialLetter::NORMAL),
            Sv::InitialLetter(v) => Some(*v),
            _ => None,
        }
    }
}

/// The sizes of the box of a `::first-letter` with `initial-letter`. The cascade calculates them from the fonts. The box is
/// a float: its content has a line whose baseline is the baseline of a line of the block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InitialBox {
    pub font_size: f32,
    pub line_height: f32,
    pub height: f32,
    /// The first line of the block moves down by this distance.
    pub raise: f32,
}

/// The sizes of a font that `InitialBox::new` reads.
pub(crate) struct LetterFont {
    pub ascent: f32,
    pub descent: f32,
    pub cap: f32,
}

impl InitialBox {
    /// `block` is the font of the block with its font size, `line` is the line height of the block, and `letter` has the
    /// sizes of the font of the letter for a font size of 1. `style` is the style of the block.
    pub(crate) fn new(v: InitialLetter, block: &LetterFont, line: f32, letter: &LetterFont, style: &super::ComputedStyle) -> InitialBox {
        let font_size = (((v.size - 1.0) * line + block.cap) / letter.cap).clamp(0.0, MAX_LETTER);
        let lines = v.size.max(v.sink());
        let metrics = |ascent: f32, descent: f32| crate::host::FontMetrics { ascent, descent, line_gap: 0.0, x_height: 0.0 };
        let baseline = (lines - 1.0) * line + block.ascent + style.leading_above(&metrics(block.ascent, block.descent), line);
        // The half-leading puts the baseline of the one line of the box at its place.
        let m = style.line_metrics(metrics(letter.ascent * font_size, letter.descent * font_size));
        let of = |v: f32| crate::css::values::limit_px(v.max(0.0));
        InitialBox { font_size, line_height: of(2.0 * baseline - m.ascent + m.descent), height: of(lines * line), raise: of((v.size - v.sink()) * line) }
    }
}

/// The largest font size of an initial letter.
const MAX_LETTER: f32 = 10000.0;

/// `text-decoration-inset`. A percentage is a part of the length of the line of the decoration.
#[derive(Clone, Debug, PartialEq)]
pub enum DecorInset {
    Auto,
    /// The insets at the start and at the end.
    Sides(LP, LP),
}

impl FromSv for DecorInset {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<DecorInset> {
        match sv {
            Sv::Kw(_) => Some(DecorInset::Auto),
            Sv::Pair(a, b) => Some(DecorInset::Sides(a.to_lp(ctx), b.to_lp(ctx))),
            _ => None,
        }
    }
}

/// The text decoration of one box. The text of its descendants has it too (CSS Text Decoration 3, section 2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Decoration {
    pub lines: DecorLines,
    pub style: DecorStyle,
    pub color: Color,
    /// The thickness of a line in pixels.
    pub thickness: f32,
    /// The distance from the baseline to the underline. `None` is `auto`.
    pub offset: Option<f32>,
    /// The font size of the box.
    pub size: f32,
    /// The insets at the start and at the end of the line: the pixels, and the part of the length of the line.
    pub inset: [(f32, f32); 2],
}

impl Decoration {
    pub(crate) fn has_inset(&self) -> bool {
        self.inset != [(0.0, 0.0); 2]
    }
}

/// The largest number of decorations that a text has. A page that nests more boxes with a decoration shows the
/// innermost ones.
const MAX_DECORATIONS: usize = 8;

impl super::ComputedStyle {
    /// The decoration that the box itself has.
    fn own_decoration(&self) -> Option<Decoration> {
        if self.text_decoration_line.0 == 0 {
            return None;
        }
        let size = self.font_size;
        // The thickness that Chrome uses: a part of the font size without its fraction, or a length that is rounded.
        let thickness = match &self.text_decoration_thickness {
            DecorThickness::Auto | DecorThickness::FromFont => (size / 10.0).floor(),
            DecorThickness::Lp(l) => l.resolve(size).round(),
        };
        let thickness = thickness.max(1.0);
        let inset = match &self.text_decoration_inset {
            // Measured in Chrome: one half of the thickness from 1 px to 2 px.
            DecorInset::Auto => [((thickness / 2.0).clamp(1.0, 2.0), 0.0); 2],
            DecorInset::Sides(start, end) => [start, end].map(|l| if l.is_linear() { (l.px, l.percent) } else { (l.resolve(0.0), 0.0) }),
        };
        Some(Decoration {
            lines: self.text_decoration_line,
            style: self.text_decoration_style,
            color: self.text_decoration_color.resolve(self.color),
            thickness,
            offset: match &self.inherited.text.underline_offset {
                Size::Lp(l) => Some(l.resolve(size)),
                _ => None,
            },
            size,
            inset,
        })
    }

    /// Calculates the decorations of the text of the box. `decorations` has the ones of the parent, and `propagates`
    /// is false for a box that does not take them.
    pub(crate) fn decorate(&mut self, propagates: bool) {
        let own = self.own_decoration();
        if own.is_none() && (propagates || self.decorations.is_empty()) {
            return;
        }
        let parent = if propagates { &self.decorations[..] } else { &[] };
        let skip = (parent.len() + 1).saturating_sub(MAX_DECORATIONS);
        self.decorations = parent.iter().skip(skip).copied().chain(own).collect();
    }

    /// Calculates the decoration of the box again after an effect changed a property of the style.
    pub(crate) fn decorate_again(&mut self) {
        if let Some(own) = self.own_decoration().filter(|own| self.decorations.last() != Some(own)) {
            let kept = self.decorations.len().saturating_sub(1);
            self.decorations = self.decorations[..kept].iter().copied().chain([own]).collect();
        }
    }

    /// The lines that the text of the box has.
    pub fn decoration_lines(&self) -> DecorLines {
        DecorLines(self.decorations.iter().fold(0, |bits, d| bits | d.lines.0))
    }

    /// The number of lines after which a block container ends, and true if the content after them does not show
    /// (`line-clamp`). `display: -webkit-box` with `-webkit-line-clamp` shows it, if the box does not clip.
    pub fn clamp(&self) -> Option<(usize, bool)> {
        match (self.line_clamp.0, self.webkit_line_clamp.0) {
            (0, 0) => None,
            (0, n) => self.legacy_clamp.then_some((n as usize, false)),
            (n, _) => Some((n as usize, true)),
        }
    }
}
