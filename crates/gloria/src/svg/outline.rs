//! The outlines of the elements of a drawing (CSS Basic User Interface 4, "Outlines"). The focus ring of a link is one.
//!
//! As in Chrome, the outline is around the bounding box with the strokes, in the coordinates of the element. The clip path
//! of the element makes the box smaller, and no effect of the element applies to its outline.

use super::path::Sub;
use super::raster::{add_polygon, Edge, Paint};
use super::render::{box_of, Renderer, State, UseSize, Viewport};
use super::stroke::{stroke, Cap, Join, StrokeStyle};
use super::Tf;
use crate::geom::Color;
use crate::paint::BorderStyle;

/// The outline that an element specifies, in its user units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    pub width: f32,
    pub offset: f32,
    pub color: Color,
    pub style: BorderStyle,
}

fn round_corners([x, y, w, h]: [f32; 4]) -> [f32; 4] {
    // The sides go to whole units. A very large value stays.
    let round = |v: f32| (v + 0.5).floor();
    [round(x), round(y), round(x + w), round(y + h)]
}

impl Renderer<'_> {
    /// Draws the outline of an element after the element. `tf` has the transform of the element.
    #[inline(never)]
    pub(super) fn element_outline(&mut self, id: u32, tf: Tf, st: &State, vp: Viewport, size: Option<UseSize>) {
        let n = &self.doc.tree.nodes[id as usize];
        let Some(outline) = n.spec.outline.as_deref().filter(|_| st.visible && self.work > 0) else { return };
        self.strokes = true;
        let bounds = self.bounds_within(id, Tf::IDENTITY, st, vp, size);
        self.strokes = false;
        let Some([x, y, w, h]) = bounds else { return };
        let mut area = [x, y, x + w, y + h];
        if let Some(clip) = n.spec.clip_path.as_deref().and_then(|c| self.target(c, "clipPath")) {
            let Some([x, y, w, h]) = self.clip_bounds(clip, id, st, vp) else { return };
            area = [area[0].max(x), area[1].max(y), area[2].min(x + w), area[3].min(y + h)];
        }
        let [x0, y0, x1, y1] = area;
        if x1 >= x0 && y1 >= y0 {
            self.draw_outline(outline, [x0, y0, x1 - x0, y1 - y0], tf);
        }
    }

    /// The outlines of the elements in a `text` element. `boxes` has the element and the corners of each run.
    #[inline(never)]
    pub(super) fn text_outlines(&mut self, text: u32, boxes: &[(u32, [(f32, f32); 4])], tf: Tf, st: &State) {
        let doc = self.doc;
        let mut found: Vec<(u32, [f32; 4])> = Vec::new();
        for &(node, corners) in boxes {
            let mut at = node;
            while at != text && at != u32::MAX && self.work > 0 {
                self.spend(1 + found.len());
                if doc.tree.nodes[at as usize].spec.outline.is_some() {
                    let old = found.iter().position(|f| f.0 == at);
                    let points = old.map(|i| found[i].1).into_iter().flat_map(|[x, y, w, h]| [(x, y), (x + w, y + h)]);
                    let Some(area) = box_of(points.chain(corners)) else { break };
                    match old {
                        Some(i) => found[i].1 = area,
                        None => found.push((at, area)),
                    }
                }
                at = doc.parents.get(at as usize).copied().unwrap_or(u32::MAX);
            }
        }
        for (node, area) in found {
            let spec = &doc.tree.nodes[node as usize].spec;
            if let Some(outline) = spec.outline.as_deref().filter(|_| spec.visible.unwrap_or(st.visible)) {
                self.draw_outline(outline, area, tf);
            }
        }
    }

    fn draw_outline(&mut self, o: &Outline, area: [f32; 4], tf: Tf) {
        let [x0, y0, x1, y1] = round_corners(area);
        // A rectangle around the box at this distance.
        let around = |d: f32| [(x0 - d, y0 - d), (x1 + d, y0 - d), (x1 + d, y1 + d), (x0 - d, y1 + d)];
        let (near, far) = (o.offset, o.offset + o.width);
        if x1 - x0 + 2.0 * far <= 0.0 || y1 - y0 + 2.0 * far <= 0.0 {
            return;
        }
        // An outline with a large negative offset has no hole.
        let near = near.max((x0 - x1).max(y0 - y1) / 2.0);
        let mut edges: Vec<Edge> = Vec::new();
        match o.style {
            BorderStyle::Dashed | BorderStyle::Dotted => {
                let w = o.width;
                let (cap, dashes) = if o.style == BorderStyle::Dotted { (Cap::Round, vec![0.0, 2.0 * w]) } else { (Cap::Butt, vec![2.0 * w, w]) };
                let line = Sub { pts: around((near + far) / 2.0).to_vec(), closed: true };
                let style = StrokeStyle { width: w, cap, join: Join::Miter, miter_limit: 4.0, dashes, dash_offset: 0.0 };
                for polygon in stroke(&[line], &style, 0.025 / tf.mean_scale().max(1e-6), &mut self.points) {
                    add_polygon(&mut edges, &polygon, &tf);
                }
            }
            style => {
                let third = (far - near) / 3.0;
                let distances = if style == BorderStyle::Double && o.width >= 3.0 { vec![far, far - third, near + third, near] } else { vec![far, near] };
                for d in distances {
                    add_polygon(&mut edges, &around(d), &tf);
                }
            }
        }
        let c = o.color;
        let paint = Paint::Solid([c.r, c.g, c.b, c.a].map(|v| f32::from(v) / 255.0));
        let solid = !matches!(o.style, BorderStyle::Dashed | BorderStyle::Dotted);
        if let Some(layer) = self.layers.last_mut() {
            layer.fill(&mut edges, solid, &paint, 1.0, &mut self.work);
        }
    }
}
