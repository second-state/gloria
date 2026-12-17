//! `text-decoration-inset` (CSS Text Decoration 4, section 2.6): the parts of the lines of a decoration that do not show at
//! the two ends of the decorating box.
//!
//! The line breaks give the fragments that a decoration has, so this pass runs after the lines. The start inset is at the
//! start of the first line of the box, and the end inset is at the end of its last line. Each block container counts alone.

use super::*;

/// The text fragments of one decoration.
struct Line {
    /// The place of the decoration in the list of the style of each text.
    at: usize,
    of: Decoration,
    rtl: bool,
    /// Each fragment of the box has the two insets (`box-decoration-break: clone`).
    each: bool,
    /// The indexes of the texts, in visual order on each line.
    texts: Vec<usize>,
}

struct Text<'f> {
    text: &'f mut TextFrag,
    width: f32,
}

pub(super) fn place(flow: &mut Flow, b: &LayoutBox, boxes: &[IBox]) {
    let mut lines: Vec<Line> = Vec::new();
    let line = |at: usize, of: &Decoration, style: &ComputedStyle, each: bool| Line { at, of: *of, rtl: style.direction == Direction::Rtl, each, texts: Vec::new() };
    lines.extend(b.style.decorations.iter().enumerate().filter(|(_, d)| d.has_inset()).map(|(i, d)| line(i, d, &b.style, false)));
    let of_block = lines.len();
    // The place in `lines` of the decoration of each inline box with its own one.
    let mut of_box: HashMap<u32, usize> = HashMap::new();
    for ib in boxes.iter().filter(|ib| ib.style.text_decoration_line.0 != 0) {
        if let Some(d) = ib.style.decorations.last().filter(|d| d.has_inset()) {
            of_box.insert(ib.b.order, lines.len());
            lines.push(line(ib.style.decorations.len() - 1, d, ib.style, ib.clones()));
        }
    }
    if lines.is_empty() {
        return;
    }
    let in_flow = |f: &Fragment| !matches!(&f.kind, FragKind::Box(b) if !b.inline);
    let mut texts: Vec<Text> = Vec::new();
    // The line of each text.
    let mut of_line: Vec<usize> = Vec::new();
    // The inline boxes with an inset around a fragment: the place in `lines`, and the next box outside of it.
    let mut around: Vec<(usize, Option<usize>)> = Vec::new();
    let mut work: Vec<(&mut Fragment, usize, Option<usize>)> = Vec::new();
    work.extend(flow.fragments.iter_mut().filter(|f| matches!(f.kind, FragKind::Line)).enumerate().map(|(i, f)| (f, i, None)));
    work.reverse();
    while let Some((f, line, mut owner)) = work.pop().filter(|_| !crate::layout::meter::over()) {
        let width = f.rect.width;
        match &mut f.kind {
            FragKind::Text(text) => {
                let index = texts.len();
                let known = |l: &Line| text.style.decorations.get(l.at) == Some(&l.of);
                lines[..of_block].iter_mut().filter(|l| known(l)).for_each(|l| l.texts.push(index));
                let mut next = owner;
                while let Some(k) = next {
                    let l = &mut lines[around[k].0];
                    if !known(l) {
                        // The text has the innermost decorations only.
                        break;
                    }
                    l.texts.push(index);
                    next = around[k].1;
                }
                texts.push(Text { text, width });
                of_line.push(line);
                continue;
            }
            FragKind::Box(b) => {
                if let Some(at) = of_box.get(&b.order) {
                    around.push((*at, owner));
                    owner = Some(around.len() - 1);
                }
            }
            _ => {}
        }
        work.extend(f.children.iter_mut().rev().filter(|c| in_flow(c)).map(|c| (c, line, owner)));
    }
    for l in &lines {
        let (Some(first), Some(last)) = (l.texts.first(), l.texts.last()) else { continue };
        let (first, last) = (of_line[*first], of_line[*last]);
        let full: f32 = l.texts.iter().map(|t| texts[*t].width).sum();
        for on_line in l.texts.chunk_by(|a, b| of_line[*a] == of_line[*b]) {
            let at = of_line[on_line[0]];
            let full = if l.each { on_line.iter().map(|t| texts[*t].width).sum() } else { full };
            for (end, (px, part)) in l.of.inset.into_iter().enumerate() {
                if !l.each && at != if end == 0 { first } else { last } {
                    continue;
                }
                // The right end of the line has the end inset, or the start inset for a box from right to left.
                let right = (end == 1) != l.rtl;
                cut(&mut texts, on_line, l.at, right, px + part * full);
            }
        }
    }
}

/// Takes `inset` from one end of the decoration `at` of the texts of a line. A negative inset makes the line longer.
fn cut(texts: &mut [Text], on_line: &[usize], at: usize, right: bool, mut inset: f32) {
    let count = on_line.len();
    for i in 0..count {
        let t = &mut texts[on_line[if right { count - 1 - i } else { i }]];
        if inset == 0.0 {
            return;
        }
        let part = inset.min(t.width);
        inset = if inset < 0.0 { 0.0 } else { inset - part };
        let n = t.text.style.decorations.len();
        let insets = t.text.insets.get_or_insert_with(|| {
            crate::layout::meter::add(n * std::mem::size_of::<[f32; 2]>() + crate::layout::meter::BLOCK);
            vec![[0.0; 2]; n].into()
        });
        if let Some(Some(d)) = Rc::get_mut(insets).map(|l| l.get_mut(at)) {
            d[usize::from(right)] += part;
        }
    }
}
