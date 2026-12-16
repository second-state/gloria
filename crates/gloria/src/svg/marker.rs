//! Markers: small drawings at the vertices of a path (SVG 2, section 11.6).

use super::path::{self, Seg};
use super::render::{Renderer, State, Viewport, MAX_SEGMENTS};
use super::style::{parse_angle, Len};
use super::{parse_view_box, Tf};

/// A vertex of a path: the point, and the direction of the path there in degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Vertex {
    x: f32,
    y: f32,
    angle: f32,
}

type P = (f32, f32);

/// The end of a segment while `vertices` reads a path.
struct Joint {
    at: P,
    /// The direction in which the path arrives, and the one in which it leaves.
    arrives: Option<P>,
    leaves: Option<P>,
    /// False between two curves of one arc.
    shown: bool,
}

/// The vertices of a path. `ends` has the number of segments after each command: the curves of one arc have no
/// vertex between them. `None`: each segment is a command.
fn vertices(segs: &[Seg], ends: Option<&[usize]>) -> Vec<Vertex> {
    let mut all: Vec<Joint> = Vec::new();
    let mut start = 0;
    for (i, seg) in segs.iter().enumerate() {
        let shown = ends.is_none_or(|e| e.binary_search(&(i + 1)).is_ok());
        if let Seg::Move(x, y) = *seg {
            start = all.len();
            all.push(Joint { at: (x, y), arrives: None, leaves: None, shown });
            continue;
        }
        let Some(last) = all.last() else { continue };
        let (from, before) = (last.at, last.arrives);
        // The control points and the end of the segment.
        let points = match *seg {
            Seg::Line(x, y) => [(x, y); 3],
            Seg::Cubic(x1, y1, x2, y2, x, y) => [(x1, y1), (x2, y2), (x, y)],
            _ => [all[start].at; 3],
        };
        let to = points[2];
        let direction = |a: P, b: P| (a != b).then_some((b.0 - a.0, b.1 - a.1));
        let leaves = points.iter().find_map(|p| direction(from, *p));
        let arrives = [points[1], points[0], from].iter().find_map(|p| direction(*p, to)).or(before);
        if let Some(last) = all.last_mut() {
            last.leaves = last.leaves.or(leaves);
        }
        let closes = matches!(seg, Seg::Close);
        if closes {
            // The two vertices at the closed end have one direction.
            all[start].arrives = arrives;
        }
        let leaves = if closes { all[start].leaves } else { None };
        all.push(Joint { at: to, arrives, leaves, shown });
        if closes {
            start = all.len() - 1;
        }
    }
    let vertex = |j: Joint| {
        let angle = |d: P| d.1.atan2(d.0).to_degrees();
        let angle = match (j.arrives.map(angle), j.leaves.map(angle)) {
            // The direction in the middle of the two.
            (Some(a), Some(b)) => a + ((b - a + 540.0).rem_euclid(360.0) - 180.0) / 2.0,
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => 0.0,
        };
        Vertex { x: j.at.0, y: j.at.1, angle }
    };
    all.into_iter().filter(|j| j.shown && j.at.0.is_finite() && j.at.1.is_finite()).map(vertex).collect()
}

impl Renderer<'_> {
    /// Draws the markers of a `path`, `line`, `polyline`, or `polygon` element.
    pub(super) fn markers(&mut self, shape: u32, tf: Tf, st: &State, vp: Viewport) {
        let doc = self.doc;
        let n = &doc.tree.nodes[shape as usize];
        if st.markers.iter().all(|m| m.is_empty()) || !matches!(&*n.name, "path" | "line" | "polyline" | "polygon") {
            return;
        }
        let ids = [0, 1, 2].map(|i| self.target(&st.markers[i], "marker"));
        if ids == [None; 3] {
            return;
        }
        self.read(shape);
        let found = if &*n.name == "path" {
            let mut ends = Vec::new();
            let segs = path::parse_path_with(n.attr("d").unwrap_or(""), MAX_SEGMENTS, &mut |end| ends.push(end));
            vertices(&segs, Some(&ends))
        } else {
            vertices(&self.outline(n, st, vp), None)
        };
        let last = found.len().saturating_sub(1);
        for (i, v) in found.into_iter().enumerate() {
            if let Some(id) = ids[0].filter(|_| i == 0) {
                self.marker(id, v, true, tf, st, vp);
            }
            if let Some(id) = ids[1].filter(|_| i > 0 && i < last) {
                self.marker(id, v, false, tf, st, vp);
            }
            if let Some(id) = ids[2].filter(|_| i == last) {
                self.marker(id, v, false, tf, st, vp);
            }
        }
    }

    /// Draws one marker. The content inherits from the `marker` element, not from the path.
    fn marker(&mut self, id: u32, v: Vertex, start: bool, tf: Tf, st: &State, vp: Viewport) {
        if !self.visit(id) || !self.enter(id) {
            return;
        }
        let doc = self.doc;
        let n = &doc.tree.nodes[id as usize];
        let inner = self.inherited(id);
        let (w, h) = (self.len(n, "markerWidth", vp.w, &inner).unwrap_or(3.0), self.len(n, "markerHeight", vp.h, &inner).unwrap_or(3.0));
        let scale = if n.attr("markerUnits").map(str::trim_ascii) == Some("userSpaceOnUse") { 1.0 } else { st.stroke_width(vp) };
        let angle = match n.attr("orient").map(str::trim_ascii) {
            Some("auto") => v.angle,
            Some("auto-start-reverse") => v.angle + if start { 180.0 } else { 0.0 },
            other => other.and_then(parse_angle).unwrap_or(0.0),
        };
        if w > 0.0 && h > 0.0 && scale > 0.0 {
            let view_box = n.attr("viewBox").and_then(parse_view_box);
            let (fit, size) = super::render::fit(view_box, n.attr("preserveAspectRatio"), [0.0, 0.0, w, h]);
            let reference = |name: &str, base: f32| match n.attr(name).map(str::trim_ascii) {
                Some("left" | "top") => 0.0,
                Some("center") => base / 2.0,
                Some("right" | "bottom") => base,
                other => other.and_then(super::style::parse_len).unwrap_or(Len::Px(0.0)).resolve(base, inner.font_size),
            };
            let (rx, ry) = fit.apply(reference("refX", size.w), reference("refY", size.h));
            let place = tf.then(&Tf::translate(v.x, v.y)).then(&Tf::rotate(angle)).then(&Tf::scale(scale, scale)).then(&Tf::translate(-rx, -ry));
            let clips = n.spec.overflow != Some(true);
            self.frame(&n.children, place, fit, [0.0, 0.0, w, h], clips, &inner, size);
        }
        self.open.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(d: &str) -> Vec<(f32, f32, i32)> {
        let mut ends = Vec::new();
        let segs = path::parse_path_with(d, 100, &mut |e| ends.push(e));
        vertices(&segs, Some(&ends)).iter().map(|v| (v.x.round(), v.y.round(), v.angle.round() as i32)).collect()
    }

    #[test]
    fn the_directions_at_the_vertices() {
        assert_eq!(found("M0 0 H10 V10"), [(0.0, 0.0, 0), (10.0, 0.0, 45), (10.0, 10.0, 90)]);
        // The shorter way between 170 and -170 degrees.
        assert_eq!(found("M10 0 L0 0 L10 0")[1].2.abs() % 180, 90);
        // The first and the last vertex of a closed path have the same direction.
        assert_eq!(found("M0 0 H10 V10 H0 Z").iter().map(|v| v.2).collect::<Vec<_>>(), [-45, 45, 135, 225, -45]);
        // An arc of more than one curve has only its two ends.
        assert_eq!(found("M0 0 A10 10 0 1 1 0 20"), [(0.0, 0.0, 0), (0.0, 20.0, 180)]);
        // A segment without a length takes the direction of the segment before it.
        assert_eq!(found("M0 0 V10 L0 10"), [(0.0, 0.0, 90), (0.0, 10.0, 90), (0.0, 10.0, 90)]);
        assert_eq!(found("M5 5"), [(5.0, 5.0, 0)]);
        assert_eq!(found("M0 0 C0 5 5 10 10 10"), [(0.0, 0.0, 90), (10.0, 10.0, 0)]);
    }
}
