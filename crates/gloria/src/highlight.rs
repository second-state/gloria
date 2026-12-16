//! The highlights of scripts (CSS Custom Highlight API 1): the text of a range gets the style of `::highlight(name)`.
//!
//! `js/highlight.js` has the objects of the script. A document has the list of its registered highlights
//! (`dom::DocumentData::highlights`). Before the paint, `Page::paint_highlights` makes the parts of the text fragments
//! that the highlights cover, with their styles, and the display list builder paints them (`paint::build`). A
//! highlight changes no layout. The cascade has no style slot for a highlight: only the elements with highlighted text
//! need a style, and `RuleSet::highlight` computes it.

use crate::dom::ranges::{self, Mark};
use crate::dom::{Dom, DomTree, NodeId, Pos};
use crate::editing::geom::Map;
use crate::editing::{compare, element_of};
use crate::geom::{Color, Rect};
use crate::host::TextHost;
use crate::style::ComputedStyle;
use gloria_js::Value;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;

/// A registered highlight of a document.
pub(crate) struct Highlight {
    pub name: Rc<str>,
    pub priority: i32,
    /// The index of its ranges in `Highlights::ranges`.
    pub ranges: usize,
}

/// The registered highlights of a document.
#[derive(Default)]
pub(crate) struct Highlights {
    /// The order of the registry.
    pub list: Vec<Highlight>,
    /// The host objects of the ranges (`dom::ranges`) of each highlight. Two names of one highlight have one list.
    pub ranges: Vec<Vec<Value>>,
    /// The registry of the script changed: the page asks the bindings for the highlights (`hooks.syncHighlights`).
    pub changed: bool,
}

/// The style of a highlight for the text of one element. Each property of a highlight inherits from the highlight of
/// the parent element (CSS Pseudo-Elements 4, section 3.6).
pub(crate) struct Highlighted {
    pub style: Rc<ComputedStyle>,
    /// A rule gives the color of the text. Without it, the text keeps the color below the highlight.
    pub color: bool,
}

/// The styles of one highlight that the page asked for.
#[derive(Default)]
pub(crate) struct Known {
    /// For an element: the number of elements around it, and the style.
    pub styles: HashMap<NodeId, (usize, Option<Rc<Highlighted>>)>,
    /// The work that is left (`MAX_WORK`).
    pub work: usize,
}

/// Gives the style of the highlight with a number for the text of an element, and takes the work from the last argument.
pub(crate) type StyleOf<'a> = dyn FnMut(usize, NodeId, &mut usize) -> Option<Rc<Highlighted>> + 'a;

/// A part of a text fragment with the same highlights.
pub(crate) struct Segment {
    /// The distances from the left end of the fragment.
    pub from: f32,
    pub to: f32,
    /// The styles of the highlights, the bottom one first.
    pub layers: Vec<Rc<Highlighted>>,
}

impl Segment {
    /// The color of the text: the color of the top highlight that has one.
    pub fn color(&self) -> Option<Color> {
        self.layers.iter().rev().find(|l| l.color).map(|l| l.style.glyph_color())
    }
}

/// The highlighted parts of the text fragments of a document. The key is the key of `paint::build::SelectionPaint`.
#[derive(Default)]
pub(crate) struct Shown {
    pub text: HashMap<(NodeId, u32, u32), Vec<Segment>>,
    pub bytes: usize,
}

/// The work for the highlights of one paint: each node that a range crosses, each byte of a text fragment, and each
/// layer of a part is one step. The ranges after the limit do not show.
const MAX_WORK: usize = 4 << 20;

/// The places of the code units in the texts of the nodes: the offsets of a range are UTF-16 code units. Each entry has
/// a number of units and its byte offset. An ASCII text has no list.
#[derive(Default)]
struct Units(HashMap<NodeId, Option<Vec<(u32, u32)>>>);

/// The smallest distance between two entries of a list, in code units.
const STEP: u32 = 128;

impl Units {
    /// The byte offset of an offset in code units.
    fn bytes(&mut self, dom: &Dom, node: NodeId, units: usize, work: &mut usize) -> usize {
        let text = dom.text(node).unwrap_or("");
        let list = self.0.entry(node).or_insert_with(|| {
            *work = work.saturating_sub(text.len() / 16);
            if text.is_ascii() {
                return None;
            }
            let (mut list, mut seen) = (vec![(0, 0)], 0);
            for (i, c) in text.char_indices() {
                if seen >= list[list.len() - 1].0 + STEP {
                    list.push((seen, i as u32));
                }
                seen += c.len_utf16() as u32;
            }
            Some(list)
        });
        let Some(list) = list else { return units.min(text.len()) };
        *work = work.saturating_sub(STEP as usize / 16);
        let (seen, byte) = list[list.partition_point(|e| e.0 as usize <= units) - 1];
        let (mut seen, mut byte) = (seen as usize, byte as usize);
        for c in text[byte..].chars() {
            if seen >= units {
                break;
            }
            seen += c.len_utf16();
            byte += c.len_utf8();
        }
        byte
    }
}

/// The node after `n` in tree order, without the descendants of `n` if `skip` is true. Each node of the walk is work.
fn next(dom: &Dom, n: NodeId, skip: bool, work: &mut usize) -> Option<NodeId> {
    if let Some(c) = dom.first_child(n).filter(|_| !skip) {
        return Some(c);
    }
    let mut cur = n;
    while *work > 0 {
        *work -= 1;
        if let Some(s) = dom.next_sibling(cur) {
            return Some(s);
        }
        cur = dom.parent(cur)?;
    }
    None
}

/// One end of a range that shows: a place in the text of a node in bytes, or the first node after the place.
#[derive(Clone, Copy)]
enum Edge {
    Text(NodeId, usize),
    Before(Option<NodeId>),
}

/// Gives the text nodes between two ends in tree order to `visit`, with the part of each text in bytes.
fn texts(dom: &Dom, start: Edge, end: Edge, work: &mut usize, visit: &mut dyn FnMut(NodeId, usize, usize, &mut usize)) {
    let stop = match end {
        Edge::Text(n, _) => next(dom, n, true, work),
        Edge::Before(n) => n,
    };
    let mut cur = match start {
        Edge::Text(n, _) => Some(n),
        Edge::Before(n) => n,
    };
    while let Some(n) = cur.filter(|n| Some(*n) != stop && *work > 0) {
        *work -= 1;
        if let Some(text) = dom.text(n) {
            let place = |edge: Edge| match edge {
                Edge::Text(of, at) if of == n => Some(at),
                _ => None,
            };
            let (from, to) = (place(start).unwrap_or(0), place(end).unwrap_or(text.len()));
            if from < to {
                visit(n, from, to, work);
            }
        }
        cur = next(dom, n, false, work);
    }
}

/// The ends of a range that shows: its nodes are in the document, and its start is before its end.
fn edges(dom: &Dom, range: Value, units: &mut Units, work: &mut usize) -> Option<(Edge, Edge)> {
    let (marks, live) = ranges::marks(dom, range)?;
    if marks.iter().any(|m| !dom.is_connected(m.0)) {
        return None;
    }
    if !live {
        // A `StaticRange` can have an offset after the last child, and an end before its start: such a range does not show.
        let mut at = [Pos::new(marks[0].0, 0); 2];
        for (pos, (node, mark)) in at.iter_mut().zip(&marks) {
            let Mark::Units(offset) = *mark else { return None };
            *work = work.saturating_sub(crate::editing::compare_work(dom, *node) + if dom.text(*node).is_some() { 0 } else { offset as usize });
            *pos = Pos::new(*node, offset as usize);
            if *work == 0 || (dom.text(*node).is_none() && offset > 0 && dom.child_at(*node, offset as usize - 1).is_none()) {
                return None;
            }
        }
        if dom.root_of(at[0].node) != dom.root_of(at[1].node) || compare(dom, at[0], at[1]) != Ordering::Less {
            return None;
        }
    }
    let mut edge = |(node, mark): &(NodeId, Mark)| match *mark {
        Mark::Units(at) if dom.text(*node).is_some() => Edge::Text(*node, units.bytes(dom, *node, at as usize, work)),
        Mark::Units(0) | Mark::After(None) => Edge::Before(next(dom, *node, false, work)),
        Mark::Units(at) => Edge::Before(dom.child_at(*node, at as usize - 1).and_then(|c| next(dom, c, true, work))),
        Mark::After(Some(child)) => Edge::Before(next(dom, child, true, work)),
    };
    Some((edge(&marks[0]), edge(&marks[1])))
}

/// Gives each highlighted part of a text fragment to `add`: the number of the highlight, the number of the range, and
/// the part. The highlights come in the order of their layers: the priority, and then the order of the registry.
fn parts(dom: &Dom, map: &Map, host: &mut dyn TextHost, all: &Highlights, work: &mut usize, add: &mut dyn FnMut(usize, usize, &Covered, &mut usize)) {
    let mut units = Units::default();
    for at in layers(&all.list) {
        *work = work.saturating_sub(1);
        for (i, range) in all.ranges[all.list[at].ranges].iter().enumerate() {
            if *work == 0 {
                return;
            }
            *work -= 1;
            let Some((start, end)) = edges(dom, *range, &mut units, work) else { continue };
            texts(dom, start, end, work, &mut |node, from, to, work| map.covered(dom, host, node, (from, to), work, &mut |c, work| add(at, i, &c, work)));
        }
    }
}

/// The numbers of the highlights, the bottom layer first.
fn layers(list: &[Highlight]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..list.len()).collect();
    order.sort_by_key(|i| list[*i].priority);
    order
}

/// A highlighted part of one text fragment.
pub(crate) struct Covered {
    pub key: (NodeId, u32, u32),
    pub x: (f32, f32),
    /// The rectangle of the part in the viewport.
    pub rect: Rect,
}

/// One end of a part on a line: the place, `1` at the start and `-1` at the end, and the layer.
type Side = (f32, i32, usize);

/// The ends of the parts of one text fragment, and its highlights with their styles.
#[derive(Default)]
struct Layers {
    edges: Vec<Side>,
    layers: Vec<(usize, Rc<Highlighted>)>,
}

/// Makes the parts for the paint. `style` gives the style of a highlight for the text of an element.
pub(crate) fn show(dom: &Dom, map: &Map, host: &mut dyn TextHost, all: &Highlights, style: &mut StyleOf) -> Shown {
    let mut work = MAX_WORK;
    let mut styles: HashMap<(usize, NodeId), Option<Rc<Highlighted>>> = HashMap::new();
    let mut found: HashMap<(NodeId, u32, u32), Layers> = HashMap::new();
    parts(dom, map, host, all, &mut work, &mut |at, _, c, work| {
        let Some(element) = element_of(dom, c.key.0) else { return };
        let style = styles.entry((at, element)).or_insert_with(|| style(at, element, work));
        let Some(style) = style else { return };
        let Layers { edges, layers } = found.entry(c.key).or_default();
        // The highlights come in the order of the layers, so the last layer is the one of this highlight.
        if layers.last().is_none_or(|l| l.0 != at) {
            layers.push((at, style.clone()));
        }
        let layer = layers.len() - 1;
        edges.push((c.x.0.min(c.x.1), 1, layer));
        edges.push((c.x.0.max(c.x.1), -1, layer));
    });
    let mut out = Shown::default();
    for (key, Layers { mut edges, layers }) in found {
        edges.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut active = vec![0; layers.len()];
        let mut segments: Vec<(f32, f32, Vec<usize>)> = Vec::new();
        for (i, (x, change, layer)) in edges.iter().enumerate() {
            active[*layer] += change;
            let Some(next) = edges.get(i + 1).filter(|e| e.0 > *x) else { continue };
            work = work.saturating_sub(layers.len());
            if work == 0 {
                break;
            }
            let on: Vec<usize> = (0..layers.len()).filter(|l| active[*l] > 0).collect();
            match segments.last_mut() {
                Some(last) if last.1 == *x && last.2 == on => last.1 = next.0,
                _ if on.is_empty() => {}
                _ => segments.push((*x, next.0, on)),
            }
        }
        let segments: Vec<Segment> = segments.into_iter().map(|(from, to, on)| Segment { from, to, layers: on.iter().map(|l| layers[*l].1.clone()).collect() }).collect();
        out.bytes += 64 + segments.iter().map(|s| std::mem::size_of::<Segment>() + s.layers.len() * std::mem::size_of::<Rc<Highlighted>>()).sum::<usize>();
        out.text.insert(key, segments);
    }
    out.bytes += styles.len() * (std::mem::size_of::<ComputedStyle>() + 64);
    out
}

/// The highlights at a point of the viewport, the top one first: the number of each, and the numbers of its ranges. The
/// second value is the work.
pub(crate) fn at_point(dom: &Dom, map: &Map, host: &mut dyn TextHost, all: &Highlights, (x, y): (f32, f32), node: &dyn Fn(NodeId) -> bool) -> (Vec<(usize, Vec<usize>)>, usize) {
    let mut out: Vec<(usize, Vec<usize>)> = Vec::new();
    let mut work = MAX_WORK;
    parts(dom, map, host, all, &mut work, &mut |at, range, c, _| {
        let r = &c.rect;
        if x < r.x || x >= r.right() || y < r.y || y >= r.bottom() || !node(c.key.0) {
            return;
        }
        match out.last_mut() {
            Some((last, ranges)) if *last == at => {
                if ranges.last() != Some(&range) {
                    ranges.push(range);
                }
            }
            _ => out.push((at, vec![range])),
        }
    });
    out.reverse();
    (out, MAX_WORK - work)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_places_of_code_units() {
        let mut engine = gloria_js::Engine::new();
        crate::dom::install(engine.vm());
        let dom = engine.vm();
        for text in ["plain".repeat(100), "a\u{1F600}b\u{e9}".repeat(200), "\u{1F600}".repeat(300), format!("a{}", "\u{1F600}".repeat(300))] {
            let node = dom.create_text(&text);
            let mut units = Units::default();
            for at in 0..text.encode_utf16().count() + 3 {
                let expected = crate::js::editing::from_units(dom, node, at).offset;
                assert_eq!(units.bytes(dom, node, at, &mut 100000), expected, "{at}");
            }
        }
    }
}
