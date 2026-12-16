//! The box tree of ruby (CSS Ruby Annotation Layout 1, section 2): the anonymous boxes, and the pairs of a base
//! and its annotations.
//!
//! The tree builder gives the children of a `ruby` box to [`pairs`]. The result has one `BoxKind::RubyPair` box
//! for each base with annotations. Its first child is the base, an inline box. The other children are the
//! annotations of the base, one for each level; each one is a block container. The content between two pairs (white
//! space) and a base without an annotation are usual inline content. An annotation that spans the bases of its
//! segment is in a pair whose base has the pairs of those bases. `layout::inline` lays out a pair.

use super::tree::{BoxKind, LayoutBox};
use crate::style::{ComputedStyle, Display, RubyPosition};
use std::rc::Rc;

/// Makes the style of an anonymous box from the style of its parent.
type Anonymous<'f> = dyn Fn(&Rc<ComputedStyle>, Display) -> Rc<ComputedStyle> + 'f;

/// True for a box that does not take part in the pairing: a float, or a box out of flow.
fn is_neutral(b: &LayoutBox) -> bool {
    b.is_out_of_flow() || b.is_floating()
}

fn is_space(b: &LayoutBox) -> bool {
    b.is_collapsible_space() || is_neutral(b)
}

/// True for a ruby box that must be in a `ruby` container. A replaced element or a form control with such a
/// display is usual inline content.
fn is_internal(b: &LayoutBox) -> bool {
    match b.style.display {
        Display::RubyBase | Display::RubyBaseContainer => matches!(b.kind, BoxKind::Inline),
        Display::RubyText | Display::RubyTextContainer => matches!(b.kind, BoxKind::Block) && b.control.is_none(),
        _ => false,
    }
}

/// Puts each run of ruby boxes that are not in a `ruby` container into an anonymous one.
pub(super) fn wrap_parts(style: &Rc<ComputedStyle>, children: Vec<LayoutBox>, anonymous: &Anonymous) -> Vec<LayoutBox> {
    if !children.iter().any(is_internal) {
        return children;
    }
    let mut out: Vec<LayoutBox> = Vec::new();
    let mut run: Vec<LayoutBox> = Vec::new();
    let flush = |run: &mut Vec<LayoutBox>, out: &mut Vec<LayoutBox>| {
        // The white space after the last ruby box is not a part of the ruby.
        let end = run.iter().rposition(is_internal).map_or(0, |i| i + 1);
        let rest = run.split_off(end);
        if !run.is_empty() {
            let ruby = anonymous(style, Display::Ruby);
            let mut b = LayoutBox::new(ruby.clone(), None, BoxKind::Inline);
            b.children = pairs(&ruby, std::mem::take(run), anonymous).into();
            out.push(b);
        }
        out.extend(rest);
    };
    for c in children {
        if is_internal(&c) || (!run.is_empty() && is_space(&c)) {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// The annotations of one level of a segment.
struct Level {
    annotations: Vec<LayoutBox>,
    position: RubyPosition,
    /// The level has one anonymous annotation in an annotation container: it spans all bases of the segment.
    spans: bool,
    /// The annotations are children of the `ruby` box: the next one is in this level too.
    open: bool,
}

/// The bases that the annotations after them belong to.
#[derive(Default)]
struct Segment {
    /// The bases, and the content between them that is not a base (`false`).
    bases: Vec<(LayoutBox, bool)>,
    levels: Vec<Level>,
}

fn anonymous_box(style: &Rc<ComputedStyle>, display: Display, children: Vec<LayoutBox>, anonymous: &Anonymous) -> LayoutBox {
    let kind = if display == Display::RubyBase { BoxKind::Inline } else { BoxKind::Block };
    let mut b = LayoutBox::new(anonymous(style, display), None, kind);
    b.children = children.into();
    b
}

/// The content of a base container or of an annotation container as ruby boxes with the display `part`. Other
/// content gets an anonymous box. The second value is true if the content is one anonymous box. White space
/// stays in a base container only.
fn container_parts(mut b: LayoutBox, part: Display, anonymous: &Anonymous) -> (Vec<LayoutBox>, bool) {
    let style = b.style.clone();
    let mut out: Vec<LayoutBox> = Vec::new();
    let mut run: Vec<LayoutBox> = Vec::new();
    let mut made = 0;
    let mut flush = |run: &mut Vec<LayoutBox>, out: &mut Vec<LayoutBox>, last: bool| {
        if run.iter().any(|c| !is_space(c)) {
            made += 1;
            let content = std::mem::take(run);
            out.push(anonymous_box(&style, part, content, anonymous));
        } else if part == Display::RubyBase && !last && !out.is_empty() {
            out.append(run);
        } else {
            out.extend(run.drain(..).filter(is_neutral));
        }
    };
    for c in b.children.take() {
        if c.style.display == part && is_internal(&c) {
            flush(&mut run, &mut out, false);
            out.push(c);
        } else {
            run.push(c);
        }
    }
    flush(&mut run, &mut out, true);
    let single = made == 1 && out.iter().filter(|c| is_internal(c)).count() == 1;
    (out, single)
}

/// Makes the content of a `ruby` box from the boxes of its children. `style` is the style of the `ruby` box.
pub(super) fn pairs(style: &Rc<ComputedStyle>, children: Vec<LayoutBox>, anonymous: &Anonymous) -> Vec<LayoutBox> {
    let mut out: Vec<LayoutBox> = Vec::new();
    if !children.iter().any(|c| is_internal(c) && matches!(c.style.display, Display::RubyText | Display::RubyTextContainer)) {
        // No annotation: the bases are usual inline content.
        return children;
    }
    let mut segment = Segment::default();
    let mut run: Vec<LayoutBox> = Vec::new();
    // Ends the run of content that is in no ruby box. `base` is true if a base comes after it.
    let flush = |run: &mut Vec<LayoutBox>, segment: &mut Segment, out: &mut Vec<LayoutBox>, base: bool| {
        if run.iter().any(|c| !is_space(c)) {
            if !segment.levels.is_empty() {
                finish(style, std::mem::take(segment), out, anonymous);
            }
            segment.bases.push((anonymous_box(style, Display::RubyBase, std::mem::take(run), anonymous), true));
            return;
        }
        // The white space at the two ends of the `ruby` box and the white space before an annotation go away.
        let keep = base && !(out.is_empty() && segment.bases.is_empty() && segment.levels.is_empty());
        let rest = run.drain(..).filter(|c| keep || is_neutral(c));
        if segment.levels.is_empty() {
            segment.bases.extend(rest.map(|c| (c, false)));
        } else {
            let rest: Vec<LayoutBox> = rest.collect();
            if !rest.is_empty() {
                finish(style, std::mem::take(segment), out, anonymous);
                out.extend(rest);
            }
        }
    };
    for c in children {
        // The pass is above its limit: the page does not use the result.
        if super::meter::over() {
            break;
        }
        match c.style.display {
            Display::RubyBase | Display::RubyBaseContainer if is_internal(&c) => {
                flush(&mut run, &mut segment, &mut out, true);
                if !segment.levels.is_empty() {
                    finish(style, std::mem::take(&mut segment), &mut out, anonymous);
                }
                if c.style.display == Display::RubyBase {
                    segment.bases.push((c, true));
                } else {
                    let (parts, _) = container_parts(c, Display::RubyBase, anonymous);
                    segment.bases.extend(parts.into_iter().map(|p| {
                        let base = is_internal(&p);
                        (p, base)
                    }));
                }
            }
            Display::RubyText if is_internal(&c) => {
                flush(&mut run, &mut segment, &mut out, false);
                match segment.levels.last_mut().filter(|l| l.open) {
                    Some(level) => level.annotations.push(c),
                    None => segment.levels.push(Level { position: c.style.ruby_position, annotations: vec![c], spans: false, open: true }),
                }
            }
            Display::RubyTextContainer if is_internal(&c) => {
                flush(&mut run, &mut segment, &mut out, false);
                let position = c.style.ruby_position;
                let (mut annotations, spans) = container_parts(c, Display::RubyText, anonymous);
                annotations.retain(is_internal);
                segment.levels.push(Level { annotations, position, spans, open: false });
            }
            _ => run.push(c),
        }
    }
    flush(&mut run, &mut segment, &mut out, false);
    finish(style, segment, &mut out, anonymous);
    out
}

/// Adds the pairs of one segment to `out`.
fn finish(style: &Rc<ComputedStyle>, segment: Segment, out: &mut Vec<LayoutBox>, anonymous: &Anonymous) {
    let Segment { mut bases, levels } = segment;
    // The side of each level: `alternate` takes the side opposite to the level before it.
    let mut under: Option<bool> = None;
    let mut paired: Vec<(std::vec::IntoIter<LayoutBox>, bool)> = Vec::new();
    let mut spanning: Vec<(LayoutBox, bool)> = Vec::new();
    let columns = levels.iter().filter(|l| !l.spans).map(|l| l.annotations.len()).max().unwrap_or(0);
    let columns = columns.max(bases.iter().filter(|b| b.1).count()).max(usize::from(!levels.is_empty()));
    for level in levels {
        let side = match (level.position, under) {
            (RubyPosition::Over, _) => false,
            (RubyPosition::Under, _) => true,
            (_, Some(before)) => !before,
            (p, None) => p == RubyPosition::AlternateUnder,
        };
        under = Some(side);
        let mut annotations = level.annotations;
        match annotations.pop() {
            Some(only) if level.spans && columns > 1 => spanning.push((only, side)),
            last => {
                annotations.extend(last);
                paired.push((annotations.into_iter(), side));
            }
        }
    }
    // An annotation without a base gets an empty base.
    for _ in bases.iter().filter(|b| b.1).count()..columns {
        bases.push((anonymous_box(style, Display::RubyBase, Vec::new(), anonymous), true));
    }
    let mut content: Vec<LayoutBox> = Vec::new();
    for (base, is_base) in bases {
        if !is_base {
            content.push(base);
            continue;
        }
        let mut annotations: Vec<(LayoutBox, bool)> = Vec::new();
        for (level, side) in &mut paired {
            annotations.extend(level.next().map(|a| (a, *side)));
        }
        content.push(pair(style, base, annotations));
    }
    if spanning.is_empty() {
        out.append(&mut content);
    } else {
        let base = anonymous_box(style, Display::RubyBase, content, anonymous);
        out.push(pair(style, base, spanning));
    }
}

/// The box of a base and its annotations. A base without an annotation stays as it is.
fn pair(style: &Rc<ComputedStyle>, base: LayoutBox, annotations: Vec<(LayoutBox, bool)>) -> LayoutBox {
    if annotations.is_empty() {
        return base;
    }
    let mut b = LayoutBox::new(style.clone(), None, BoxKind::RubyPair(annotations.iter().map(|a| a.1).collect()));
    b.children.push(base);
    b.children.extend(annotations.into_iter().map(|a| a.0));
    b
}
