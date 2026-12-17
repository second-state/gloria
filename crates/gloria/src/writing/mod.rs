//! Writing modes (CSS Writing Modes 4) and the orientation of the characters of vertical text (UAX 50).
//!
//! Layout works in the logical space of a formatting context: the x axis is the inline axis, and the y axis is
//! the block axis. For `horizontal-tb`, the logical space is the physical space. For a vertical writing mode,
//! the layout uses a copy of each style in which the physical properties are in the places of the logical ones
//! (`logical_style`), and the fragments go from the logical space to the physical space after the layout
//! (`crate::layout::flip`). [`Mode`] has the functions that map the sides and the rectangles.

mod tables;

use crate::geom::{Edges, Point, Rect, Size};
use crate::style::{ComputedStyle, Direction, TextOrientation, WritingMode};
use std::rc::Rc;

pub use tables::UNICODE_VERSION;

/// The property Vertical_Orientation of a character (UAX 50).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
    /// The character is rotated by 90 degrees clockwise.
    R,
    /// The character is upright.
    U,
    /// The character has a different glyph in vertical text. Without that glyph, it is rotated.
    Tr,
    /// The character has a different glyph in vertical text. Without that glyph, it is upright.
    Tu,
}

/// The Vertical_Orientation of a character.
pub fn orientation(c: char) -> Orientation {
    let cp = c as u32;
    if cp < 0xA7 {
        return Orientation::R;
    }
    let i = tables::ORIENTATIONS.partition_point(|r| r.1 < cp);
    match tables::ORIENTATIONS.get(i) {
        Some(r) if r.0 <= cp => r.2,
        _ => Orientation::R,
    }
}

/// True for a character that is in the cell of the character before it in upright text: a mark that has no
/// advance, a zero width joiner, an emoji modifier.
pub fn is_mark(c: char) -> bool {
    let cp = c as u32;
    if cp < 0x300 {
        return false;
    }
    let i = tables::MARKS.partition_point(|r| r.1 < cp);
    tables::MARKS.get(i).is_some_and(|r| r.0 <= cp)
}

/// The number of cells of upright text: each character that is not a mark has one cell, and a character
/// after a zero width joiner is in the cell of the joiner.
pub fn cells(text: &str) -> usize {
    let mut n = 0;
    let mut joined = false;
    for c in text.chars() {
        if !is_mark(c) && !joined {
            n += 1;
        }
        joined = c == '\u{200D}';
    }
    n
}

/// The byte offsets of the starts of the cells of upright text.
pub fn cell_starts(text: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let mut joined = false;
    for (i, c) in text.char_indices() {
        if (!is_mark(c) && !joined) || i == 0 {
            out.push(i);
        }
        joined = c == '\u{200D}';
    }
    out
}

/// How a host draws the text of one text item (`crate::paint::DisplayItem::Text`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextFlow {
    /// Horizontal text.
    #[default]
    Horizontal,
    /// Vertical text with upright characters. Each cell has the height of the font size and the letter spacing.
    Upright,
    /// A line of horizontal text that is rotated by 90 degrees clockwise: the text goes down.
    Sideways,
    /// A line of horizontal text that is rotated by 90 degrees counterclockwise: the text goes up.
    SidewaysLeft,
}

impl TextFlow {
    pub fn is_vertical(self) -> bool {
        self != TextFlow::Horizontal
    }
}

/// The writing mode of a formatting context: the physical directions of its inline axis and of its block axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Mode {
    /// `horizontal-tb`: lines from left to right (for `direction: ltr`), blocks from top to bottom.
    #[default]
    Htb,
    /// `vertical-rl` and `sideways-rl`: lines from top to bottom, blocks from right to left.
    Vrl,
    /// `vertical-lr`: lines from top to bottom, blocks from left to right.
    Vlr,
    /// `sideways-lr`: lines from bottom to top, blocks from left to right.
    Slr,
}

impl Mode {
    pub fn of(wm: WritingMode) -> Mode {
        match wm {
            WritingMode::HorizontalTb => Mode::Htb,
            WritingMode::VerticalRl | WritingMode::SidewaysRl => Mode::Vrl,
            WritingMode::VerticalLr => Mode::Vlr,
            WritingMode::SidewaysLr => Mode::Slr,
        }
    }

    pub fn is_vertical(self) -> bool {
        self != Mode::Htb
    }

    /// The logical sides from the physical sides. The order is top, right, bottom, left; the logical top is
    /// the block start, and the logical left is the start of a line from left to right.
    pub fn sides_in<T>(self, [top, right, bottom, left]: [T; 4]) -> [T; 4] {
        match self {
            Mode::Htb => [top, right, bottom, left],
            Mode::Vrl => [right, bottom, left, top],
            Mode::Vlr => [left, bottom, right, top],
            Mode::Slr => [left, top, right, bottom],
        }
    }

    /// The physical sides from the logical sides.
    pub fn sides_out<T: Copy>(self, l: [T; 4]) -> [T; 4] {
        match self {
            Mode::Htb => l,
            Mode::Vrl => [l[3], l[0], l[1], l[2]],
            Mode::Vlr => [l[3], l[2], l[1], l[0]],
            Mode::Slr => [l[1], l[2], l[3], l[0]],
        }
    }

    pub fn edges_in(self, e: Edges) -> Edges {
        let [t, r, b, l] = self.sides_in([e.top, e.right, e.bottom, e.left]);
        Edges::new(t, r, b, l)
    }

    pub fn edges_out(self, e: Edges) -> Edges {
        let [t, r, b, l] = self.sides_out([e.top, e.right, e.bottom, e.left]);
        Edges::new(t, r, b, l)
    }

    /// A size in the other space: the two spaces of a vertical mode have the axes exchanged.
    pub fn size(self, s: Size) -> Size {
        if self.is_vertical() {
            Size::new(s.height, s.width)
        } else {
            s
        }
    }

    /// The physical rectangle of a logical rectangle. The two are relative to a box whose logical size is
    /// `outer`. `over_right` is true for the content of a line of `vertical-lr`: the top of the line (the side
    /// of the ascenders) is at the right, as in `vertical-rl`.
    pub fn rect_out(self, r: Rect, outer: Size, over_right: bool) -> Rect {
        match self {
            Mode::Htb => r,
            Mode::Vlr if !over_right => Rect::new(r.y, r.x, r.height, r.width),
            Mode::Vrl | Mode::Vlr => Rect::new(outer.height - r.y - r.height, r.x, r.height, r.width),
            Mode::Slr => Rect::new(r.y, outer.width - r.x - r.width, r.height, r.width),
        }
    }

    /// The logical rectangle of a physical rectangle. The two are relative to a box whose physical size is
    /// `outer`. This is the inverse of `rect_out`.
    pub fn rect_in(self, r: Rect, outer: Size, over_right: bool) -> Rect {
        match self {
            Mode::Htb => r,
            Mode::Vlr if !over_right => Rect::new(r.y, r.x, r.height, r.width),
            Mode::Vrl | Mode::Vlr => Rect::new(r.y, outer.width - r.x - r.width, r.height, r.width),
            Mode::Slr => Rect::new(outer.height - r.y - r.height, r.x, r.height, r.width),
        }
    }

    pub fn point_out(self, p: Point, outer: Size) -> Point {
        let r = self.rect_out(Rect::new(p.x, p.y, 0.0, 0.0), outer, false);
        Point::new(r.x, r.y)
    }

    pub fn point_in(self, p: Point, outer: Size) -> Point {
        let r = self.rect_in(Rect::new(p.x, p.y, 0.0, 0.0), outer, false);
        Point::new(r.x, r.y)
    }

    /// A rectangle of the screen in the plane in which the lines of this mode are horizontal and go down. The
    /// map keeps the distances. `crate::editing::geom` works in that plane.
    pub fn plane_in(self, r: Rect) -> Rect {
        match self {
            Mode::Htb => r,
            Mode::Vrl => Rect::new(r.y, -(r.x + r.width), r.height, r.width),
            Mode::Vlr => Rect::new(r.y, r.x, r.height, r.width),
            Mode::Slr => Rect::new(-(r.y + r.height), r.x, r.height, r.width),
        }
    }

    /// The inverse of `plane_in`.
    pub fn plane_out(self, r: Rect) -> Rect {
        match self {
            Mode::Htb => r,
            Mode::Vrl => Rect::new(-(r.y + r.height), r.x, r.height, r.width),
            Mode::Vlr => Rect::new(r.y, r.x, r.height, r.width),
            Mode::Slr => Rect::new(r.y, -(r.x + r.width), r.height, r.width),
        }
    }
}

/// The index of the physical side (top, right, bottom, left) of a flow-relative side. `side` is the index of
/// the side that has this place for `horizontal-tb` and `ltr`: the block start is 0, the inline end is 1, the
/// block end is 2, and the inline start is 3.
pub fn physical_side(mode: Mode, direction: Direction, side: usize) -> usize {
    // The logical space has the inline start at the left only for `ltr`.
    let side = match (direction, side) {
        (Direction::Rtl, 1) => 3,
        (Direction::Rtl, 3) => 1,
        _ => side,
    };
    let from = mode.sides_out([0usize, 1, 2, 3]);
    from.iter().position(|l| *l == side).unwrap_or(side)
}

/// How the text of a box with this style of the layout goes, for a character.
pub fn text_flow(style: &ComputedStyle, c: char) -> TextFlow {
    match style.space {
        Mode::Htb => TextFlow::Horizontal,
        Mode::Slr => TextFlow::SidewaysLeft,
        _ if style.writing_mode == WritingMode::SidewaysRl => TextFlow::Sideways,
        _ => match style.text_orientation {
            TextOrientation::Sideways => TextFlow::Sideways,
            TextOrientation::Upright => TextFlow::Upright,
            TextOrientation::Mixed => match orientation(c) {
                Orientation::R => TextFlow::Sideways,
                _ => TextFlow::Upright,
            },
        },
    }
}

/// The runs of a text that have one flow: the byte range and the flow. A mark has the flow of the character
/// before it. A text of a horizontal style is one run.
pub fn flow_runs(style: &ComputedStyle, text: &str) -> Vec<(usize, usize, TextFlow)> {
    let mut out: Vec<(usize, usize, TextFlow)> = Vec::new();
    if !style.space.is_vertical() {
        if !text.is_empty() {
            out.push((0, text.len(), TextFlow::Horizontal));
        }
        return out;
    }
    let mut joined = false;
    for (i, c) in text.char_indices() {
        let end = i + c.len_utf8();
        match out.last_mut() {
            Some(last) if is_mark(c) || joined || last.2 == text_flow(style, c) => last.1 = end,
            _ => out.push((i, end, text_flow(style, c))),
        }
        joined = c == '\u{200D}';
    }
    out
}

/// The style that the layout reads for a box in a formatting context with the writing mode `mode`: a copy of
/// the style with each physical property in the place of the property of the same logical side. The copy
/// knows the style that it comes from (`ComputedStyle::physical`). For `horizontal-tb` it is the style itself.
pub fn logical_style(style: &Rc<ComputedStyle>, mode: Mode) -> Rc<ComputedStyle> {
    if mode == Mode::Htb {
        return style.clone();
    }
    let p = &**style;
    let mut s = p.clone();
    [s.top, s.right, s.bottom, s.left] = mode.sides_in([&p.top, &p.right, &p.bottom, &p.left].map(Clone::clone));
    [s.margin_top, s.margin_right, s.margin_bottom, s.margin_left] =
        mode.sides_in([&p.margin_top, &p.margin_right, &p.margin_bottom, &p.margin_left].map(Clone::clone));
    s.quirk = p.quirk.logical(mode);
    [s.padding_top, s.padding_right, s.padding_bottom, s.padding_left] =
        mode.sides_in([&p.padding_top, &p.padding_right, &p.padding_bottom, &p.padding_left].map(Clone::clone));
    [s.border_top_width, s.border_right_width, s.border_bottom_width, s.border_left_width] =
        mode.sides_in([p.border_top_width, p.border_right_width, p.border_bottom_width, p.border_left_width]);
    [s.border_top_style, s.border_right_style, s.border_bottom_style, s.border_left_style] =
        mode.sides_in([p.border_top_style, p.border_right_style, p.border_bottom_style, p.border_left_style]);
    (s.width, s.height) = (p.height.clone(), p.width.clone());
    (s.min_width, s.min_height) = (p.min_height.clone(), p.min_width.clone());
    (s.max_width, s.max_height) = (p.max_height.clone(), p.max_width.clone());
    (s.overflow_x, s.overflow_y) = (p.overflow_y, p.overflow_x);
    // Most boxes have the initial values: a change would copy the group.
    if p.contain_intrinsic_width != p.contain_intrinsic_height {
        (s.contain_intrinsic_width, s.contain_intrinsic_height) = (p.contain_intrinsic_height, p.contain_intrinsic_width);
    }
    if !p.bars.is_zero() {
        let [top, right, bottom, left] = mode.sides_in([p.bars.top, p.bars.right, p.bars.bottom, p.bars.left]);
        s.bars = Edges::new(top, right, bottom, left);
    }
    s.aspect_ratio.sides = p.aspect_ratio.sides.map(|[w, h]| [h, w]);
    // The first length of `border-spacing` is the horizontal distance.
    s.border_spacing = [p.border_spacing[1], p.border_spacing[0]];
    // Upright text has no direction from right to left (CSS Writing Modes 4, section 5.1).
    if p.text_orientation == TextOrientation::Upright && !matches!(p.writing_mode, WritingMode::SidewaysRl | WritingMode::SidewaysLr) {
        s.direction = Direction::Ltr;
    }
    s.space = mode;
    s.physical = Some(style.clone());
    Rc::new(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_orientation_of_some_characters() {
        assert_eq!(orientation('A'), Orientation::R);
        assert_eq!(orientation('\u{65E5}'), Orientation::U);
        assert_eq!(orientation('\u{3042}'), Orientation::U);
        assert_eq!(orientation('\u{3001}'), Orientation::Tu);
        assert_eq!(orientation('\u{300C}'), Orientation::Tr);
        assert_eq!(orientation('\u{30FC}'), Orientation::Tr);
        assert_eq!(orientation('\u{05D0}'), Orientation::R);
        assert_eq!(orientation('\u{1F600}'), Orientation::U);
    }

    #[test]
    fn the_maps_of_a_mode_are_inverses() {
        let r = Rect::new(3.0, 5.0, 7.0, 11.0);
        let outer = Size::new(100.0, 40.0);
        for mode in [Mode::Htb, Mode::Vrl, Mode::Vlr, Mode::Slr] {
            for flip in [false, true] {
                let p = mode.rect_out(r, outer, flip);
                assert_eq!(mode.rect_in(p, mode.size(outer), flip), r, "{mode:?}");
            }
            assert_eq!(mode.sides_out(mode.sides_in([0, 1, 2, 3])), [0, 1, 2, 3]);
            assert_eq!(mode.plane_out(mode.plane_in(r)), r);
        }
        // `vertical-rl`: the block start is at the right, and the inline start is at the top.
        assert_eq!(Mode::Vrl.rect_out(Rect::new(0.0, 0.0, 10.0, 2.0), outer, false), Rect::new(38.0, 0.0, 2.0, 10.0));
        assert_eq!(physical_side(Mode::Vrl, Direction::Ltr, 0), 1);
        assert_eq!(physical_side(Mode::Vrl, Direction::Ltr, 3), 0);
        assert_eq!(physical_side(Mode::Vrl, Direction::Rtl, 3), 2);
        assert_eq!(physical_side(Mode::Vlr, Direction::Ltr, 0), 3);
        assert_eq!(physical_side(Mode::Slr, Direction::Ltr, 3), 2);
        assert_eq!(physical_side(Mode::Htb, Direction::Rtl, 3), 1);
    }

    #[test]
    fn the_cells_of_upright_text() {
        assert_eq!(cells("\u{65E5}\u{672C}"), 2);
        assert_eq!(cells("e\u{301}a"), 2);
        assert_eq!(cells("\u{1F468}\u{200D}\u{1F469}"), 1);
        assert_eq!(cell_starts("e\u{301}a"), vec![0, 3]);
    }
}
