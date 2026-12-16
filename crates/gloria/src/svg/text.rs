//! The text of SVG: `text`, `tspan`, `textPath`, and the links in them (SVG 2, chapter 11).
//!
//! The layout makes a list of runs. A run is a piece of text that the host shapes as one, with a transform to the
//! coordinates of the `text` element. A character with a position of its own, with a rotation, or on a path is a run
//! of its own. The shapes of the glyphs come from `TextHost::outline`: a host without outlines shows no text.
//!
//! The text is horizontal. `writing-mode`, `unicode-bidi`, `text-decoration`, and color glyphs are not implemented.

use super::path::{self, Seg, Sub};
use super::render::{Renderer, State, Viewport};
use super::style::{parse_len, Anchor, Baseline, Len, Shift, TextSpec, Weight};
use super::geometry::Cell;
use super::{Node, Tf};
use crate::bidi::{self, Bracket, Class};
use crate::host::{FontId, TextHost};
use crate::style::{ComputedStyle, FontProps};
use std::rc::Rc;

/// The largest number of characters and of positions of characters that one drawing lays out. The text of a `use`
/// element counts each time.
pub(super) const MAX_CHARS: usize = 200_000;
/// The font sizes at which the host makes outlines. The engine scales the outlines for another size.
const HOST_SIZES: std::ops::RangeInclusive<f32> = 4.0..=1000.0;

/// The inherited text properties.
#[derive(Clone)]
pub(super) struct TextState {
    families: Rc<[String]>,
    weight: u16,
    italic: bool,
    font: Rc<FontProps>,
    letter_spacing: f32,
    word_spacing: f32,
    anchor: Anchor,
    baseline: Baseline,
    rtl: bool,
    preserve: bool,
}

impl TextState {
    pub(super) fn initial() -> TextState {
        let style = ComputedStyle::initial();
        TextState {
            families: style.font_family.clone(),
            weight: 400,
            italic: false,
            font: Rc::new((*style.inherited.font).clone()),
            letter_spacing: 0.0,
            word_spacing: 0.0,
            anchor: Anchor::Start,
            baseline: Baseline::Alphabetic,
            rtl: false,
            preserve: false,
        }
    }

    /// The properties of an element with the font size `size`.
    pub(super) fn with(&self, spec: &TextSpec, size: f32) -> TextState {
        TextState {
            families: spec.families.clone().unwrap_or_else(|| self.families.clone()),
            weight: match spec.weight {
                Some(Weight::Number(w)) => w,
                Some(Weight::Bolder) => crate::css::cascade::bolder(self.weight),
                Some(Weight::Lighter) => crate::css::cascade::lighter(self.weight),
                None => self.weight,
            },
            italic: spec.italic.unwrap_or(self.italic),
            font: spec.font.clone().unwrap_or_else(|| self.font.clone()),
            letter_spacing: spec.letter_spacing.map_or(self.letter_spacing, |l| l.resolve(size, size)),
            word_spacing: spec.word_spacing.map_or(self.word_spacing, |l| l.resolve(size, size)),
            anchor: spec.anchor.unwrap_or(self.anchor),
            baseline: spec.baseline.unwrap_or(self.baseline),
            rtl: spec.rtl.unwrap_or(self.rtl),
            preserve: spec.preserve.unwrap_or(self.preserve),
        }
    }
}

/// A piece of text that the host shapes as one.
pub(super) struct Run {
    /// The element that has the text.
    pub node: u32,
    /// The properties of the element that has the text.
    pub state: Rc<State>,
    pub text: String,
    font: FontId,
    letter_spacing: f32,
    word_spacing: f32,
    rtl: bool,
    /// The advance width, and the metrics of the font at the font size.
    pub width: f32,
    ascent: f32,
    descent: f32,
    /// The factor of the width of the glyphs (`lengthAdjust="spacingAndGlyphs"`).
    stretch: f32,
    /// From the start of the run on its baseline to the coordinates of the `text` element.
    pub tf: Tf,
}

impl Run {
    /// The corners of the em boxes of the run, in the coordinates of the `text` element.
    pub fn corners(&self) -> [(f32, f32); 4] {
        let (w, a, d) = (self.width, -self.ascent, self.descent);
        [(0.0, a), (w, a), (w, d), (0.0, d)].map(|(x, y)| self.tf.apply(x, y))
    }
}

/// One character that shows, after the white space rules.
struct Ch {
    c: char,
    leaf: u32,
    x: Option<f32>,
    y: Option<f32>,
    dx: f32,
    dy: f32,
    rotate: f32,
}

/// The properties of the characters of one text node.
struct Leaf {
    node: u32,
    state: Rc<State>,
    /// The index of the `textPath` element in `Collector::paths`.
    path: Option<usize>,
    /// How far the baseline moves up.
    shift: f32,
}

/// The position attributes of a `text` or a `tspan` element, in user units.
struct Lists {
    start: usize,
    x: Vec<f32>,
    y: Vec<f32>,
    dx: Vec<f32>,
    dy: Vec<f32>,
    rotate: Vec<f32>,
}

/// `textLength` of an element: the characters from `from` to `to` have the width `length`.
struct Fixed {
    from: usize,
    to: usize,
    length: f32,
    glyphs: bool,
}

#[derive(Default)]
struct Collector {
    chars: Vec<Ch>,
    leaves: Vec<Leaf>,
    lists: Vec<Lists>,
    fixed: Vec<Fixed>,
    paths: Vec<u32>,
    /// The number of UTF-16 code units of `chars`.
    units: usize,
    /// True if a space at this place collapses.
    after_space: bool,
}

/// The start of a line, its end, and the length of the path at its start.
type Stretch = ((f32, f32), (f32, f32), f32);

/// The lines of a path with the length at each point.
#[derive(Debug)]
pub(crate) struct Measured {
    lines: Vec<Stretch>,
    pub length: f32,
}

impl Measured {
    pub fn new(subs: &[Sub]) -> Measured {
        let mut out = Measured { lines: Vec::new(), length: 0.0 };
        for sub in subs {
            let close = sub.closed.then(|| sub.pts[0]);
            for (a, b) in sub.pts.iter().copied().zip(sub.pts[1..].iter().copied().chain(close)) {
                let length = (b.0 - a.0).hypot(b.1 - a.1);
                if length > 0.0 {
                    out.lines.push((a, b, out.length));
                    out.length += length;
                }
            }
        }
        out
    }

    pub fn bytes(&self) -> usize {
        std::mem::size_of_val(self.lines.as_slice())
    }

    /// The number of lines.
    pub fn points(&self) -> usize {
        self.lines.len()
    }

    /// The point at a length, and the direction of the path there as an angle. A length outside of the path gives
    /// the nearest end. A corner belongs to the line that ends there, as in Chrome.
    pub fn at(&self, length: f32) -> Option<(f32, f32, f32)> {
        let i = self.lines.partition_point(|l| l.2 < length).saturating_sub(1);
        let &((x0, y0), (x1, y1), start) = self.lines.get(i)?;
        let total = (x1 - x0).hypot(y1 - y0);
        let t = ((length - start) / total).clamp(0.0, 1.0);
        Some((x0 + (x1 - x0) * t, y0 + (y1 - y0) * t, (y1 - y0).atan2(x1 - x0)))
    }
}

/// The part of a text run that has a place of its own.
struct Piece {
    run: Run,
    first: usize,
    level: u8,
}

impl Renderer<'_> {
    /// The positions of a list attribute in user units. Each value counts as a character of the drawing.
    fn positions(&mut self, n: &Node, name: &str, base: f32, size: f32) -> Vec<f32> {
        let Some(text) = n.attr(name) else { return Vec::new() };
        let separators = [' ', '\t', '\n', '\r', '\x0c', ','];
        let values = text.split(separators).filter(|v| !v.is_empty()).take(self.chars);
        let out: Vec<f32> = values.map_while(parse_len).map(|l| l.resolve(base, size)).collect();
        self.chars -= out.len();
        out
    }

    /// Reads the characters of a text element and of the elements in it.
    fn collect(&mut self, id: u32, st: Rc<State>, vp: Viewport, path: Option<usize>, shift: f32, out: &mut Collector) {
        if crate::guard::stack_low() || self.chars == 0 || !self.visit(id) {
            return;
        }
        let doc = self.doc;
        let n = &doc.tree.nodes[id as usize];
        let size = st.font_size;
        let placed = matches!(&*n.name, "text" | "tspan");
        if placed {
            let list = Lists {
                start: out.units,
                x: self.positions(n, "x", vp.w, size),
                y: self.positions(n, "y", vp.h, size),
                dx: self.positions(n, "dx", vp.w, size),
                dy: self.positions(n, "dy", vp.h, size),
                rotate: path::numbers(n.attr("rotate").unwrap_or(""), self.chars),
            };
            self.chars -= list.rotate.len().min(self.chars);
            out.lists.push(list);
        }
        let from = out.chars.len();
        let mut leaf = None;
        for &child in &n.children {
            let c = &doc.tree.nodes[child as usize];
            if c.is_text() {
                let leaf = *leaf.get_or_insert_with(|| {
                    let metrics = self.metrics(&st);
                    let (ascent, descent, x_height) = (metrics.ascent, metrics.descent, metrics.x_height);
                    let base = match n.spec.text.as_ref().and_then(|t| t.align).unwrap_or(st.text.baseline) {
                        Baseline::Alphabetic => 0.0,
                        Baseline::Middle => x_height / 2.0,
                        Baseline::Central => (ascent - descent) / 2.0,
                        Baseline::Hanging => ascent * 0.8,
                        Baseline::Mathematical => ascent / 2.0,
                        Baseline::Top => ascent,
                        Baseline::Bottom => -descent,
                    };
                    out.leaves.push(Leaf { node: id, state: st.clone(), path, shift: shift - base });
                    out.leaves.len() as u32 - 1
                });
                self.read_text(&c.text, leaf, out);
                continue;
            }
            let path = match &*c.name {
                "tspan" | "a" => path,
                "textPath" if path.is_none() => {
                    out.paths.push(child);
                    Some(out.paths.len() - 1)
                }
                _ => continue,
            };
            if c.spec.hidden != Some(true) {
                let inner = st.with(&c.spec);
                // The distances of `sub` and `super` are the ones of CSS inline layout in Chrome: parts of the font
                // size of the element around the text.
                let up = match c.spec.text.as_ref().and_then(|t| t.shift) {
                    Some(Shift::Sub) => -(size / 5.0 + 1.0),
                    Some(Shift::Super) => size / 3.0 + 1.0,
                    Some(Shift::Len(l)) => l.resolve(inner.font_size, inner.font_size),
                    None => 0.0,
                };
                self.collect(child, Rc::new(inner), vp, path, shift + up, out);
            }
        }
        if placed {
            out.lists.pop();
        }
        if out.chars.len() > from {
            if let Some(length) = self.len(n, "textLength", vp.w, &st).filter(|l| *l > 0.0) {
                let glyphs = n.attr("lengthAdjust").map(str::trim_ascii) == Some("spacingAndGlyphs");
                out.fixed.push(Fixed { from, to: out.chars.len(), length, glyphs });
            }
        }
    }

    /// Adds the characters of a text node. White space characters become one space, or each one becomes a space if
    /// the element keeps its spaces.
    fn read_text(&mut self, text: &str, leaf: u32, out: &mut Collector) {
        let preserve = out.leaves[leaf as usize].state.text.preserve;
        self.spend(2 * text.len());
        for c in text.chars() {
            if self.chars == 0 || self.work == 0 {
                return;
            }
            let space = matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c');
            if space && !preserve && out.after_space {
                continue;
            }
            out.after_space = space && !preserve;
            self.chars -= 1;
            // Each element around the character can have a position for it.
            self.spend(4 * out.lists.len());
            let index = out.units;
            out.units += c.len_utf16();
            // The innermost element that has a value for this character.
            let find = |list: fn(&Lists) -> &Vec<f32>| out.lists.iter().rev().find_map(|l| list(l).get(index - l.start).copied());
            let turn = out.lists.iter().rev().find(|l| !l.rotate.is_empty());
            let ch = Ch {
                c: if space { ' ' } else { c },
                leaf,
                x: find(|l| &l.x),
                y: find(|l| &l.y),
                dx: find(|l| &l.dx).unwrap_or(0.0),
                dy: find(|l| &l.dy).unwrap_or(0.0),
                rotate: turn.map_or(0.0, |l| l.rotate[(index - l.start).min(l.rotate.len() - 1)]),
            };
            out.chars.push(ch);
        }
    }

    fn metrics(&mut self, st: &State) -> crate::host::FontMetrics {
        let font = font_id(self.host(), &st.text);
        let (size, k) = host_size(st.font_size);
        let m = self.host().metrics(font, size);
        crate::host::FontMetrics { ascent: m.ascent * k, descent: m.descent * k, line_gap: 0.0, x_height: m.x_height * k }
    }

    /// Lays out a `text` element with the properties `st`.
    pub(super) fn layout_text(&mut self, id: u32, st: &State, vp: Viewport) -> Vec<Run> {
        let mut all = Collector { after_space: true, ..Collector::default() };
        self.collect(id, Rc::new(st.clone()), vp, None, 0.0, &mut all);
        if all.after_space {
            all.chars.pop();
        }
        let levels = levels(&all.chars, st.text.rtl);
        let mut pieces = self.pieces(&all, &levels);
        self.fix_lengths(&mut pieces, &all.fixed);
        self.place(&mut pieces, &all, st, vp);
        pieces.into_iter().filter(|p| p.run.width.is_finite()).map(|p| p.run).collect()
    }

    /// Cuts the characters into runs and measures them.
    fn pieces(&mut self, all: &Collector, levels: &[u8]) -> Vec<Piece> {
        let mut out: Vec<Piece> = Vec::new();
        let chars = &all.chars;
        let mut joined = false;
        for (i, ch) in chars.iter().enumerate() {
            let leaf = &all.leaves[ch.leaf as usize];
            let level = levels.get(i).copied().unwrap_or(0);
            let starts = match i.checked_sub(1).map(|p| &chars[p]) {
                None => true,
                // A character that is a part of the cluster before it has no position of its own.
                Some(last) if last.leaf == ch.leaf && (joined || crate::writing::is_mark(ch.c)) => false,
                Some(last) => {
                    let own = ch.x.is_some() || ch.y.is_some() || ch.dx != 0.0 || ch.dy != 0.0 || ch.rotate != 0.0;
                    own || last.leaf != ch.leaf || last.rotate != 0.0 || leaf.path.is_some() || level != levels.get(i - 1).copied().unwrap_or(0)
                }
            };
            joined = ch.c == '\u{200D}';
            if starts {
                let font = font_id(self.host(), &leaf.state.text);
                let metrics = self.metrics(&leaf.state);
                out.push(Piece {
                    run: Run {
                        node: leaf.node,
                        state: leaf.state.clone(),
                        text: String::new(),
                        font,
                        letter_spacing: leaf.state.text.letter_spacing,
                        word_spacing: leaf.state.text.word_spacing,
                        rtl: level % 2 == 1,
                        width: 0.0,
                        ascent: metrics.ascent,
                        descent: metrics.descent,
                        stretch: 1.0,
                        tf: Tf::IDENTITY,
                    },
                    first: i,
                    level,
                });
            }
            if let Some(p) = out.last_mut() {
                p.run.text.push(ch.c);
            }
        }
        for p in &mut out {
            let run = &mut p.run;
            let (size, k) = host_size(run.state.font_size);
            let spaces = run.text.chars().filter(|c| matches!(c, ' ' | '\u{a0}')).count();
            run.width = self.host().measure(run.font, size, &run.text) * k + run.letter_spacing * run.text.chars().count() as f32 + run.word_spacing * spaces as f32;
        }
        out
    }

    /// Gives each run its transform. A run that is not on its path gets a width that is not a number: it does not show.
    fn place(&mut self, pieces: &mut [Piece], all: &Collector, st: &State, vp: Viewport) {
        let path_of = |p: &Piece| all.leaves[all.chars[p.first].leaf as usize].path;
        let (mut x, mut y) = (0.0f32, 0.0f32);
        let mut i = 0;
        while i < pieces.len() {
            let path = path_of(&pieces[i]);
            // A chunk goes to the next character with a position, or to the next start or end of a path.
            let mut end = i + 1;
            while end < pieces.len() && path_of(&pieces[end]) == path {
                let ch = &all.chars[pieces[end].first];
                if ch.x.is_some() || ch.y.is_some() {
                    break;
                }
                end += 1;
            }
            let first = &all.chars[pieces[i].first];
            if path.is_some() && (i == 0 || path_of(&pieces[i - 1]) != path) {
                (x, y) = (0.0, 0.0);
            }
            x = first.x.unwrap_or(x);
            // A position on a path has no `y` of its own: the path gives it.
            y = if path.is_some() { y } else { first.y.unwrap_or(y) };
            let start = x;
            let mut order: Vec<usize> = (i..end).collect();
            bidi::reorder(&mut order, |k| pieces[k].level);
            let mut places: Vec<(usize, f32, f32)> = Vec::with_capacity(order.len());
            for k in order {
                let ch = &all.chars[pieces[k].first];
                x += ch.dx;
                y += ch.dy;
                places.push((k, x, y - all.leaves[ch.leaf as usize].shift));
                x += pieces[k].run.width * pieces[k].run.stretch;
            }
            let text = &all.leaves[first.leaf as usize].state.text;
            let shift = match (text.anchor, text.rtl) {
                (Anchor::Start, false) | (Anchor::End, true) => 0.0,
                (Anchor::Middle, _) => (start - x) / 2.0,
                _ => start - x,
            };
            let measured = path.map(|p| self.text_path(all.paths[p], st, vp));
            for (k, x, y) in places {
                let turn = all.chars[pieces[k].first].rotate.to_radians();
                let run = &mut pieces[k].run;
                let (sin, cos) = turn.sin_cos();
                let own = Tf { a: cos * run.stretch, b: sin * run.stretch, c: -sin, d: cos, e: 0.0, f: 0.0 };
                run.tf = match &measured {
                    None => Tf::translate(x + shift, y).then(&own),
                    Some(path) => {
                        let half = run.width * run.stretch / 2.0;
                        let at = path.as_ref().map(|(m, offset)| (m, offset + x + shift + half)).filter(|(m, at)| (0.0..=m.length).contains(at));
                        match at.and_then(|(m, at)| m.at(at)) {
                            Some((px, py, angle)) => {
                                let (sin, cos) = angle.sin_cos();
                                Tf { a: cos, b: sin, c: -sin, d: cos, e: px, f: py }.then(&Tf::translate(-half, y)).then(&own)
                            }
                            None => {
                                run.width = f32::NAN;
                                Tf::IDENTITY
                            }
                        }
                    }
                };
            }
            // The text after a path starts at the end of the path.
            if let Some(Some((m, _))) = &measured {
                if end < pieces.len() && path_of(&pieces[end]) != path {
                    (x, y) = m.at(m.length).map_or((0.0, 0.0), |p| (p.0, p.1));
                }
            }
            i = end;
        }
    }

    /// The path of a `textPath` element and the place of the start of the text on it.
    fn text_path(&mut self, id: u32, st: &State, vp: Viewport) -> Option<(Measured, f32)> {
        let doc = self.doc;
        let n = &doc.tree.nodes[id as usize];
        let &target = n.href().and_then(|h| doc.ids.get(h))?;
        self.read(target);
        let tf = self.transform_of(target, st, vp);
        let target = &doc.tree.nodes[target as usize];
        let (subs, _) = self.lines(target, &tf, st, vp);
        let subs: Vec<Sub> = subs.into_iter().map(|s| Sub { pts: s.pts.into_iter().map(|(x, y)| tf.apply(x, y)).collect(), closed: s.closed }).collect();
        let measured = Measured::new(&subs);
        // `pathLength` is the length that the author calculated: the offset uses its scale.
        let own = target.attr("pathLength").and_then(|v| v.trim_ascii().parse::<f32>().ok()).filter(|v| *v > 0.0);
        let offset = match n.attr("startOffset").and_then(parse_len) {
            Some(Len::Percent(p)) => p / 100.0 * measured.length,
            Some(l) => l.resolve(measured.length, st.font_size) * own.map_or(1.0, |own| measured.length / own),
            None => 0.0,
        };
        Some((measured, offset))
    }

    /// The places of the characters of a run for a script, at most `room`. A host gives the width of a text only, so the
    /// place of a character is the width of the characters before it.
    pub(super) fn cells(&mut self, run: &Run, room: usize, out: &mut Vec<Cell>) {
        let (size, k) = host_size(run.state.font_size);
        let mut before = 0.0;
        let mut chars = run.text.char_indices().peekable();
        while let Some((i, c)) = chars.next().filter(|_| out.len() < room) {
            let end = i + c.len_utf8();
            let after = if chars.peek().is_none() {
                run.width
            } else {
                let text = &run.text[..end];
                self.points = self.points.saturating_sub(end / 4);
                let spaces = text.chars().filter(|c| matches!(c, ' ' | '\u{a0}')).count();
                self.host().measure(run.font, size, text) * k + run.letter_spacing * text.chars().count() as f32 + run.word_spacing * spaces as f32
            };
            let (from, to) = if run.rtl { (run.width - before, run.width - after) } else { (before, after) };
            let (a, d) = (-run.ascent, run.descent);
            out.push(Cell {
                units: c.len_utf16(),
                start: run.tf.apply(from, 0.0),
                end: run.tf.apply(to, 0.0),
                corners: [(from, a), (to, a), (to, d), (from, d)].map(|(x, y)| run.tf.apply(x, y)),
                angle: run.tf.b.atan2(run.tf.a).to_degrees(),
                advance: (after - before) * run.stretch,
            });
            before = after;
        }
    }

    /// The outlines of the glyphs of a run in the coordinates of the `text` element.
    pub(super) fn glyphs(&mut self, run: &Run) -> Vec<Seg> {
        let (size, k) = host_size(run.state.font_size);
        if size <= 0.0 || self.points == 0 {
            return Vec::new();
        }
        // The host runs the bidirectional algorithm on the text. The control character makes the characters go
        // from right to left.
        let marked = if run.rtl { format!("\u{202E}{}", run.text) } else { String::new() };
        let text = if run.rtl { &marked } else { &run.text };
        let Some(commands) = self.host().outline(run.font, size, text, run.letter_spacing / k, run.word_spacing / k) else { return Vec::new() };
        let tf = run.tf.then(&Tf::scale(k, k));
        let at = |x: f32, y: f32| tf.apply(x, y);
        crate::paint::text_clip::segments(&commands)
            .into_iter()
            .map(|seg| match seg {
                Seg::Move(x, y) => {
                    let (x, y) = at(x, y);
                    Seg::Move(x, y)
                }
                Seg::Line(x, y) => {
                    let (x, y) = at(x, y);
                    Seg::Line(x, y)
                }
                Seg::Cubic(x1, y1, x2, y2, x, y) => {
                    let ((x1, y1), (x2, y2), (x, y)) = (at(x1, y1), at(x2, y2), at(x, y));
                    Seg::Cubic(x1, y1, x2, y2, x, y)
                }
                Seg::Close => Seg::Close,
            })
            .collect()
    }

    /// Applies `textLength`: the space after each character changes, or the width of the glyphs.
    fn fix_lengths(&mut self, pieces: &mut [Piece], fixed: &[Fixed]) {
        for f in fixed {
            let from = pieces.partition_point(|p| p.first < f.from);
            let to = pieces.partition_point(|p| p.first < f.to);
            let pieces = &mut pieces[from..to];
            self.spend(16 * pieces.len());
            if self.work == 0 {
                return;
            }
            let width: f32 = pieces.iter().map(|p| p.run.width * p.run.stretch).sum();
            if f.glyphs {
                if width > 0.0 {
                    pieces.iter_mut().for_each(|p| p.run.stretch *= f.length / width);
                }
                continue;
            }
            let count: usize = pieces.iter().map(|p| p.run.text.chars().count()).sum();
            if count < 2 {
                continue;
            }
            let more = (f.length - width) / (count - 1) as f32;
            for p in pieces.iter_mut() {
                p.run.letter_spacing += more;
                p.run.width += more * p.run.text.chars().count() as f32;
            }
            // There is no space after the last character.
            if let Some(last) = pieces.last_mut() {
                last.run.width -= more;
            }
        }
    }
}

/// The font size for the host, and the factor from its results to the font size of the text.
fn host_size(size: f32) -> (f32, f32) {
    if HOST_SIZES.contains(&size) {
        (size, 1.0)
    } else if size > 0.0 && size.is_finite() {
        (64.0, size / 64.0)
    } else {
        (0.0, 1.0)
    }
}

fn font_id(host: &mut dyn TextHost, text: &TextState) -> FontId {
    crate::font::select(host, &text.families, text.weight, text.italic, &text.font)
}

/// The embedding levels of the characters, or an empty list if all of them go from left to right.
fn levels(chars: &[Ch], rtl: bool) -> Vec<u8> {
    let right = |c: char| c as u32 >= 0x0590 && matches!(bidi::class(c), Class::R | Class::AL | Class::RLE | Class::RLO | Class::RLI);
    if !rtl && !chars.iter().any(|c| right(c.c)) {
        return Vec::new();
    }
    let classes: Vec<Class> = chars.iter().map(|c| bidi::class(c.c)).collect();
    let brackets: Vec<Bracket> = chars.iter().map(|c| bidi::bracket(c.c)).collect();
    bidi::resolve(&classes, &brackets, Some(u8::from(rtl))).levels
}
