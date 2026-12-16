//! The geometry of the elements of an inline `svg`: the boxes, the matrices, and the lengths that scripts read, and
//! the hit test (docs/browser-design.md, section 6, "SVG").
//!
//! A script asks for one element. The page makes a small document for it (`inline::branch`): the elements around
//! the element without their other children, and the element with its descendants. Thus a loop over the elements
//! of a large drawing does not copy the drawing for each one.

use super::path;
use super::render::{box_of, renderer, Renderer, State, UseSize, Viewport};
use super::style::{parse_len, PaintSpec};
pub(crate) use super::text::Measured;
use super::text::Run;
use super::{Document, Env, Tf};
use crate::canvas::path::contains;

/// The largest number of characters of one text element whose places a script can read. Each one is a measurement of
/// the text before it.
const MAX_CELLS: usize = 4096;

/// The place of an element in its document.
#[derive(Clone)]
pub(super) struct Spot {
    /// From the coordinates of the element to the viewport around it (`getCTM`).
    pub ctm: Tf,
    /// From the coordinates of the element to the box of the outermost element.
    pub full: Tf,
    /// False for an element that shows only through another element (the content of `defs`, for example).
    pub shown: bool,
    st: State,
    vp: Viewport,
}

/// One character of a text element, in the coordinates of that element.
pub(crate) struct Cell {
    /// The number of UTF-16 code units of the character.
    pub units: usize,
    pub start: (f32, f32),
    pub end: (f32, f32),
    pub corners: [(f32, f32); 4],
    /// The turn of the character in degrees.
    pub angle: f32,
    pub advance: f32,
}

/// The geometry of the element `leaf` of a document.
pub(crate) struct Geometry<'a> {
    r: Renderer<'a>,
    leaf: u32,
    spot: Spot,
}

impl<'a> Geometry<'a> {
    /// `outer` is the size of the box of the outermost `svg` element in CSS pixels without the zoom.
    pub fn new(doc: &'a Document, env: Env<'a>, outer: [f32; 2], leaf: u32) -> Geometry<'a> {
        let mut r = renderer(doc, env, (1, 1), Viewport { w: outer[0], h: outer[1] }, Tf::IDENTITY);
        let spot = r.spot(leaf);
        Geometry { r, leaf, spot }
    }

    /// The work in steps of a task: the copy of the elements, and the counters of the renderer.
    pub fn steps(&self) -> u64 {
        let nodes = &self.r.doc.tree.nodes;
        let text: usize = nodes.iter().flat_map(|n| &n.attrs).map(|(_, v)| v.len()).sum();
        (nodes.len() * 16 + text / 4) as u64 + self.r.steps()
    }

    pub fn ctm(&self) -> Tf {
        self.spot.ctm
    }

    pub fn full(&self) -> Tf {
        self.spot.full
    }

    /// False for an element that shows only through another element (the content of `defs`, for example).
    pub fn shown(&self) -> bool {
        self.spot.shown
    }

    /// The width and the height of the viewport of the element, and its font size: the bases of its lengths.
    pub fn bases(&self) -> [f32; 3] {
        [self.spot.vp.w, self.spot.vp.h, self.spot.st.font_size]
    }

    /// The bounding box of the fill of the element in its coordinates (`getBBox`).
    pub fn bbox(&mut self) -> Option<[f32; 4]> {
        let Spot { st, vp, .. } = self.spot.clone();
        let n = &self.r.doc.tree.nodes[self.leaf as usize];
        if let Some(text) = self.text_around() {
            return box_of(self.runs_of(text).iter().flat_map(Run::corners));
        }
        // The content of an element with a viewport is in the coordinates of that viewport.
        let tf = match &*n.name {
            "svg" | "symbol" => self.r.viewport_of(n, &st, vp, None, self.leaf == 0)?.0.invert()?,
            _ => Tf::IDENTITY,
        };
        self.r.bounds(self.leaf, tf, &st, vp)
    }

    /// The lines of a shape element with their length.
    pub fn measured(&mut self) -> Measured {
        let Spot { st, vp, .. } = self.spot.clone();
        let segs = self.r.outline(&self.r.doc.tree.nodes[self.leaf as usize], &st, vp);
        let side = box_of(path::flatten(&segs, f32::MAX, &mut self.r.points).iter().flat_map(|s| s.pts.iter().copied())).map_or(0.0, |b| b[2].max(b[3]));
        Measured::new(&path::flatten(&segs, (side * 3e-6).clamp(1e-6, 1e6), &mut self.r.points))
    }

    /// True if the point is in the fill or in the stroke of a shape element. The paint of the element does not count.
    pub fn inside(&mut self, (x, y): (f32, f32), stroke: bool) -> bool {
        let Spot { st, vp, .. } = self.spot.clone();
        let n = &self.r.doc.tree.nodes[self.leaf as usize];
        let (subs, tolerance) = self.r.lines(n, &Tf::IDENTITY, &st, vp);
        if stroke {
            self.r.stroke_lines(&subs, &st, vp, tolerance).into_iter().any(|pts| contains(&[path::Sub { pts, closed: true }], x, y, false))
        } else {
            contains(&subs, x, y, st.fill_rule)
        }
    }

    /// The `text` element around an element of a text, or the element itself.
    fn text_around(&self) -> Option<u32> {
        let doc = self.r.doc;
        if !matches!(&*doc.tree.nodes[self.leaf as usize].name, "text" | "tspan" | "textPath" | "a") {
            return None;
        }
        let mut at = self.leaf;
        while at != u32::MAX {
            if &*doc.tree.nodes[at as usize].name == "text" {
                return Some(at);
            }
            at = doc.parents[at as usize];
        }
        None
    }

    /// The characters of a text element, in the order of the document.
    pub fn text(&mut self) -> Vec<Cell> {
        let mut out = Vec::new();
        if let Some(text) = self.text_around() {
            for run in self.runs_of(text) {
                self.r.cells(&run, MAX_CELLS, &mut out);
            }
        }
        out
    }

    /// The parts of the element `text` that are in the element of the geometry.
    fn runs_of(&mut self, text: u32) -> Vec<Run> {
        let Spot { st, vp, .. } = if text == self.leaf { self.spot.clone() } else { self.r.spot(text) };
        let mut runs = self.r.layout_text(text, &st, vp);
        let (leaf, parents) = (self.leaf, &self.r.doc.parents);
        runs.retain(|run| std::iter::successors(Some(run.node), |n| parents.get(*n as usize).copied()).any(|n| n == leaf));
        runs
    }
}

impl Renderer<'_> {
    /// Walks from the root to an element. Each element around it has one child in the document, or more.
    fn spot(&mut self, leaf: u32) -> Spot {
        let mut chain = vec![leaf];
        while let Some(&parent) = chain.last().map(|n| &self.doc.parents[*n as usize]).filter(|p| **p != u32::MAX) {
            chain.push(parent);
        }
        let (mut st, mut vp) = (self.base.clone(), self.outer);
        let (mut full, mut ctm) = (Tf::IDENTITY, Tf::IDENTITY);
        let mut shown = true;
        for &id in chain.iter().rev() {
            let n = &self.doc.tree.nodes[id as usize];
            shown &= self.shows(n, None) || matches!(&*n.name, "tspan" | "textPath");
            let root = id == 0;
            let own = if root && &*n.name == "svg" { Tf::IDENTITY } else { self.transform_of(id, &st, vp) };
            st = st.with(&n.spec);
            let mut inner = own;
            let mut inside = vp;
            let frame = matches!(&*n.name, "svg" | "symbol");
            if let Some((fit, _, size)) = frame.then(|| self.viewport_of(n, &st, vp, None, root)).flatten() {
                (inner, inside) = (own.then(&fit), size);
            }
            full = full.then(&inner);
            ctm = if frame && id != leaf { inner } else { ctm.then(&inner) };
            if id != leaf {
                vp = inside;
            }
        }
        Spot { ctm, full, shown, st, vp }
    }

    /// The polygons of the stroke of lines. The pixels of `tolerance` are the ones of the lines.
    fn stroke_lines(&mut self, subs: &[path::Sub], st: &State, vp: Viewport, tolerance: f32) -> Vec<Vec<(f32, f32)>> {
        let style = st.stroke_style(vp);
        if style.width.is_nan() || style.width <= 0.0 {
            return Vec::new();
        }
        super::stroke::stroke(subs, &style, tolerance, &mut self.points)
    }

    /// Finds the elements that a point of the box of the outermost `svg` element shows, from the one that the drawing
    /// paints last. `tf` moves the coordinates of the parent to that box. A `use` element takes the points of what it
    /// shows. The result is true if the search is at its end: without `all`, it ends at the first element.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn hit(&mut self, id: u32, tf: Tf, parent: &State, vp: Viewport, size: Option<UseSize>, at: (f32, f32), all: bool, out: &mut Vec<u32>) -> bool {
        if crate::guard::stack_low() || !self.visit(id) {
            return false;
        }
        let doc = self.doc;
        let n = &doc.tree.nodes[id as usize];
        if !self.shows(n, size) {
            return false;
        }
        let st = parent.with(&n.spec);
        // A `use` element can show the outermost element too.
        let root = id == 0 && size.is_none();
        let tf = if root { tf } else { tf.then(&self.transform_of(id, parent, vp)) };
        if let Some(clip) = n.spec.clip_path.as_deref().and_then(|c| self.target(c, "clipPath")) {
            if !self.in_clip(clip, id, tf, &st, vp, at) {
                return false;
            }
        }
        // The last child is above the other children.
        let among = |r: &mut Self, children: &[u32], tf: Tf, vp: Viewport, out: &mut Vec<u32>| children.iter().rev().any(|&c| r.hit(c, tf, &st, vp, None, at, all, out));
        match &*n.name {
            "svg" | "symbol" => {
                let Some((inner, area, inner_vp)) = self.viewport_of(n, &st, vp, size, root) else { return false };
                if !root && n.spec.overflow != Some(true) && !in_box(&tf, area, at) {
                    return false;
                }
                among(self, &n.children, tf.then(&inner), inner_vp, out)
            }
            "g" => among(self, &n.children, tf, vp, out),
            "a" => {
                let first = out.is_empty();
                let end = among(self, &n.children, tf, vp, out);
                // The innermost link around the first element counts.
                if first && !out.is_empty() && self.link.is_none() && (n.attr("href").is_some() || n.attr("xlink:href").is_some()) {
                    self.link = Some(id);
                }
                end
            }
            "switch" => {
                let Some(child) = self.switched(id) else { return false };
                among(self, &[child], tf, vp, out)
            }
            "use" => {
                let Some((target, size, shift)) = self.used(id, &st, vp) else { return false };
                let start = out.len();
                self.hit(target, tf.then(&shift), &st, vp, Some(size), at, false, out);
                self.open.pop();
                out.truncate(start + 1);
                out[start..].fill(id);
                out.len() > start && !all
            }
            _ => {
                let found = self.hit_shape(id, tf, &st, vp, at);
                out.extend(found.then_some(id));
                found && !all
            }
        }
    }

    fn hit_shape(&mut self, id: u32, tf: Tf, st: &State, vp: Viewport, at: (f32, f32)) -> bool {
        use crate::style::PointerEvents as P;
        let painted = |p: &PaintSpec| !matches!(p, PaintSpec::None);
        let (fill, stroke, visible) = match st.pointer {
            P::None => return false,
            P::Auto | P::VisiblePainted => (painted(&st.fill), painted(&st.stroke), true),
            P::VisibleFill => (true, false, true),
            P::VisibleStroke => (false, true, true),
            P::Visible => (true, true, true),
            P::Painted => (painted(&st.fill), painted(&st.stroke), false),
            P::Fill => (true, false, false),
            P::Stroke => (false, true, false),
            P::All => (true, true, false),
        };
        if visible && !st.visible {
            return false;
        }
        let doc = self.doc;
        let n = &doc.tree.nodes[id as usize];
        match &*n.name {
            // The box of a character or of an image takes the point, also where it has no color.
            "text" => (fill || stroke) && self.layout_text(id, st, vp).iter().any(|run| in_quad(&tf, run.corners(), at)),
            "image" => self.image_box(n, st, vp).is_some_and(|(area, _)| in_box(&tf, area, at)),
            _ => {
                let Some((x, y)) = tf.invert().map(|back| back.apply(at.0, at.1)) else { return false };
                let (subs, tolerance) = self.lines(n, &tf, st, vp);
                if fill && contains(&subs, x, y, st.fill_rule) {
                    return true;
                }
                if !stroke {
                    return false;
                }
                let (subs, (x, y), tolerance) = if n.spec.fixed_stroke == Some(true) {
                    // The stroke has its width in the pixels of the page.
                    let move_all = |s: &path::Sub| path::Sub { pts: s.pts.iter().map(|p| tf.apply(p.0, p.1)).collect(), closed: s.closed };
                    (subs.iter().map(move_all).collect(), at, 0.025)
                } else {
                    (subs, (x, y), tolerance)
                };
                self.stroke_lines(&subs, st, vp, tolerance).into_iter().any(|pts| contains(&[path::Sub { pts, closed: true }], x, y, false))
            }
        }
    }

    /// True if a point is in the region that a `clipPath` element gives to the element `user`.
    fn in_clip(&mut self, clip: u32, user: u32, tf: Tf, st: &State, vp: Viewport, at: (f32, f32)) -> bool {
        // The renderer draws the region into a buffer of one pixel around the point.
        let mut mask = None;
        self.off_screen(1, 1, |r| mask = r.clip_mask(clip, user, Tf::translate(0.5 - at.0, 0.5 - at.1).then(&tf), st, vp));
        mask.is_some_and(|m| m.a.first().is_some_and(|a| *a >= 128))
    }
}

/// `Document::hit`: the indexes of the elements at a point of the box of the root, the index of the link around the
/// first of them, and the work in steps of a task.
pub(super) fn hit<'a>(doc: &'a Document, env: Env<'a>, [w, h]: [f32; 2], at: (f32, f32), all: bool) -> (Vec<u32>, Option<u32>, u64) {
    let mut r = renderer(doc, env, (1, 1), Viewport { w, h }, Tf::IDENTITY);
    let state = r.base.clone();
    let mut out = Vec::new();
    r.hit(0, Tf::IDENTITY, &state, r.outer, None, at, all, &mut out);
    (out, r.link, r.steps())
}

/// True if a point is in a rectangle (x, y, width, height) after the transform.
fn in_box(tf: &Tf, [x, y, w, h]: [f32; 4], at: (f32, f32)) -> bool {
    in_quad(tf, [(x, y), (x + w, y), (x + w, y + h), (x, y + h)], at)
}

fn in_quad(tf: &Tf, corners: [(f32, f32); 4], at: (f32, f32)) -> bool {
    let pts = corners.map(|(x, y)| tf.apply(x, y)).to_vec();
    contains(&[path::Sub { pts, closed: true }], at.0, at.1, false)
}

/// A length of an attribute in user units. `axis`: 0 for a width, 1 for a height, and 2 for another length.
pub(crate) fn length(text: &str, axis: usize, [w, h, font]: [f32; 3]) -> Option<f32> {
    let vp = Viewport { w, h };
    Some(parse_len(text)?.resolve([w, h, vp.diagonal()][axis.min(2)], font))
}
