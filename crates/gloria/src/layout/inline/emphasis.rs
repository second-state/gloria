//! The emphasis marks (CSS Text Decoration 3, section 3). A mark is a text fragment with one half of the font
//! size of its text. It is a child of the fragment of the text.

use super::ruby::Extent;
use super::*;
use gloria_js::unicode::in_category;

/// The mark of the characters of a run.
pub(super) struct Mark {
    text: String,
    style: Rc<ComputedStyle>,
    font: FontId,
    metrics: FontMetrics,
    width: f32,
    /// The marks are at the under side of the line.
    pub under: bool,
    flow: TextFlow,
}

/// True if a character gets a mark: each character but the spaces, the punctuation, and the characters without a
/// glyph. Some characters with the category punctuation are symbols.
fn has_mark(c: char) -> bool {
    if matches!(
        c,
        '#' | '%' | '&' | '@' | '\u{A7}' | '\u{B6}' | '\u{2030}' | '\u{2031}' | '\u{204A}' | '\u{204B}' | '\u{2053}' | '\u{303D}'
            | '\u{0609}' | '\u{060A}' | '\u{066A}'
            // The compatibility forms of `#`, `%`, `&`, and `@`.
            | '\u{FF03}' | '\u{FF05}' | '\u{FF06}' | '\u{FF20}' | '\u{FE5F}' | '\u{FE60}' | '\u{FE6A}' | '\u{FE6B}'
    ) {
        return true;
    }
    !["Z", "P", "Cc", "Cf", "Cn"].iter().any(|category| in_category(category, c))
}

/// The mark of an atomic inline: the cell of `text-combine-upright` is one typographic character.
pub(super) fn cell_mark(cx: &mut LayoutCx, b: &LayoutBox) -> Option<Mark> {
    let cell = b.kind == BoxKind::Orthogonal && b.node.is_none() && b.style.text_combine_upright == TextCombine::All;
    if cell { mark(cx, &b.style) } else { None }
}

/// The mark that a style asks for.
pub(super) fn mark(cx: &mut LayoutCx, style: &Rc<ComputedStyle>) -> Option<Mark> {
    let text = match &style.inherited.text.emphasis_style {
        TextEmphasisStyle::None => return None,
        TextEmphasisStyle::Shape { open, shape } => {
            let c = match (TextEmphasisStyle::used_shape(*shape, style.writing_mode), *open) {
                (EmphasisShape::Dot, false) => '\u{2022}',
                (EmphasisShape::Dot, true) => '\u{25E6}',
                (EmphasisShape::Circle, false) => '\u{25CF}',
                (EmphasisShape::Circle, true) => '\u{25CB}',
                (EmphasisShape::DoubleCircle, false) => '\u{25C9}',
                (EmphasisShape::DoubleCircle, true) => '\u{25CE}',
                (EmphasisShape::Triangle, false) => '\u{25B2}',
                (EmphasisShape::Triangle, true) => '\u{25B3}',
                (EmphasisShape::Sesame, false) => '\u{FE45}',
                (EmphasisShape::Sesame, true) => '\u{FE46}',
            };
            c.to_string()
        }
        TextEmphasisStyle::Str(s) => {
            let mut last = None;
            let end = s.char_indices().find(|(_, c)| last.replace(*c).is_some_and(|l| cluster_start(l, *c))).map_or(s.len(), |c| c.0);
            s[..end].to_string()
        }
    };
    if text.is_empty() {
        return None;
    }
    let physical = style.physical.as_ref().unwrap_or(style);
    let mut s = ComputedStyle::anonymous(physical, Display::Inline);
    s.font_size = physical.font_size / 2.0;
    s.color = physical.inherited.text.emphasis_color.resolve(physical.color);
    s.inherited.color_wide = None;
    s.inherited.text_fill_color = crate::css::values::CssColor::Current;
    s.inherited.text.emphasis_style = TextEmphasisStyle::None;
    if !s.decorations.is_empty() {
        s.decorations = Rc::from([]);
    }
    s.letter_spacing = 0.0;
    s.word_spacing = 0.0;
    let s = crate::writing::logical_style(&Rc::new(s), style.space);
    crate::layout::meter::add(2 * crate::layout::meter::STYLE + s.group_bytes());
    // The marks of vertical text are upright. The text of the `sideways` modes is horizontal text that is rotated.
    let vertical = matches!(style.writing_mode, WritingMode::VerticalRl | WritingMode::VerticalLr) && style.space.is_vertical();
    let flow = if vertical { TextFlow::Upright } else { crate::writing::text_flow(style, 'x') };
    use TextEmphasisPosition as P;
    let under = match style.text_emphasis_position {
        // The right side of a vertical line is its over side.
        p if vertical => matches!(p, P::OverLeft | P::UnderLeft),
        p => matches!(p, P::UnderRight | P::UnderLeft),
    };
    let width = if vertical {
        crate::writing::cells(&text) as f32 * s.font_size
    } else {
        cx.measure(&s, &text)
    };
    Some(Mark { text, font: cx.font(&s), metrics: cx.metrics(&s), width, style: s, under, flow })
}

impl Mark {
    pub fn height(&self) -> f32 {
        self.metrics.ascent + self.metrics.descent
    }

    /// The fragment of one mark. `center` is its middle along the line.
    pub fn fragment(&self, center: f32, y: f32) -> Fragment {
        Fragment::new(
            Rect::new(center - self.width / 2.0, y, self.width, self.height()),
            FragKind::Text(Box::new(TextFrag {
                text: self.text.clone(),
                style: self.style.clone(),
                node: None,
                font: self.font,
                ascent: self.metrics.ascent,
                justify: 0.0,
                spread: 0.0,
                rtl: false,
                flow: self.flow,
                src: (0, 0),
                insets: None,
            })),
            Vec::new(),
        )
    }

    /// The distance from the top of a fragment down to the marks. `extent` is the content that is nearer to the
    /// base than the marks. `top` is the distance from the baseline of the line up to the top of the fragment.
    pub fn y(&self, extent: Extent, top: f32) -> f32 {
        if self.under {
            top + extent.bottom
        } else {
            top - extent.top - self.height()
        }
    }

    /// The marks of a text fragment. `extent` is the content that is nearer to the base than the marks: the text,
    /// and the annotations of its ruby pair. `top` is the distance from the baseline of the line up to the top
    /// of the text fragment.
    #[allow(clippy::too_many_arguments)]
    pub fn fragments(&self, cx: &mut LayoutCx, style: &ComputedStyle, text: &str, width: f32, justify: (f32, f32), rtl: bool, extent: Extent, top: f32) -> Vec<Fragment> {
        let y = self.y(extent, top);
        // The clusters of the text with their widths.
        let mut parts: Vec<(usize, usize, f32)> = Vec::new();
        let mut last = None;
        for (at, c) in text.char_indices() {
            let end = at + c.len_utf8();
            match parts.last_mut() {
                Some(part) if last.is_some_and(|l| !cluster_start(l, c)) => part.1 = end,
                _ => parts.push((at, end, 0.0)),
            }
            last = Some(c);
        }
        let mut sum = 0.0;
        for part in &mut parts {
            let cluster = &text[part.0..part.1];
            part.2 = cx.measure(style, cluster) + if cluster == " " { justify.0 } else { justify.1 };
            sum += part.2;
        }
        // The shaping of the full text can give another width than its clusters.
        let scale = if sum > 0.0 { width / sum } else { 1.0 };
        let mut out = Vec::new();
        let mut x = 0.0;
        for (from, _, w) in parts {
            if crate::layout::meter::over() {
                break;
            }
            let w = w * scale;
            if text[from..].chars().next().is_some_and(has_mark) {
                let center = x + (w - style.letter_spacing - justify.1) / 2.0;
                let center = if rtl { width - center } else { center };
                out.push(self.fragment(center, y));
            }
            x += w;
        }
        out
    }
}
