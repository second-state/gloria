//! The planes of a 3D rendering context (CSS Transforms 2, section 5): the boxes that `transform-style:
//! preserve-3d` puts into one space. The order of the planes is their depth.

use super::DisplayItem;
use crate::geom::{Point, Rect};
use crate::layout::fragment::Fragment;
use crate::matrix::Matrix4;

/// With more planes than this, the order is the depth of the centers: the time to compare each pair grows with
/// the square of the number.
const MAX_PAIRS: usize = 64;
/// Two planes with a smaller distance, in pixels, have the same depth: they keep the paint order.
const SAME_DEPTH: f64 = 0.01;

/// A picture in the space: the box of an element, or a part of it that paints between two other planes.
pub(super) struct Plane {
    pub items: Vec<DisplayItem>,
    /// The way from the plane to the plane of the box that started the space.
    pub matrix: Matrix4,
    /// The border box, and the rectangle that contains the items.
    pub rect: Rect,
    pub bounds: Rect,
    /// The result of the hit test in this plane.
    pub found: Option<*const Fragment>,
    /// The scroll bar or the resize handle that `find_parts` found in this plane.
    pub parts: Option<super::build::parts::Parts>,
}

/// The order in which the planes paint: from the back to the front. Two planes that cross each other are not cut:
/// the depth at the center of their common area decides.
pub(super) fn order(planes: &[Plane]) -> Vec<usize> {
    let n = planes.len();
    if n < 2 {
        return (0..n).collect();
    }
    let center = |p: &Plane| {
        let z = p.matrix.depth((f64::from(p.rect.x + p.rect.width / 2.0), f64::from(p.rect.y + p.rect.height / 2.0)));
        if z.is_finite() { z } else { 0.0 }
    };
    let centers: Vec<f64> = planes.iter().map(center).collect();
    if n > MAX_PAIRS {
        let mut out: Vec<usize> = (0..n).collect();
        out.sort_by(|a, b| centers[*a].total_cmp(&centers[*b]));
        return out;
    }
    let quads: Vec<Vec<(f64, f64)>> = planes.iter().map(|p| p.matrix.homography().quad(&p.rect)).collect();
    // `after[i]` has one bit for each plane that must paint before the plane `i`.
    let mut after = vec![0u64; n];
    for j in 1..n {
        for i in 0..j {
            if planes[i].matrix == planes[j].matrix {
                after[j] |= 1 << i;
                continue;
            }
            let Some(p) = common_center(&quads[i], &quads[j]) else { continue };
            let depth = |plane: &Plane| plane.matrix.homography().unproject(p).map(|l| plane.matrix.depth((l.x.into(), l.y.into())));
            let (Some(a), Some(b)) = (depth(&planes[i]), depth(&planes[j])) else { continue };
            if a > b + SAME_DEPTH {
                after[i] |= 1 << j;
            } else {
                after[j] |= 1 << i;
            }
        }
    }
    let mut out = Vec::with_capacity(n);
    let mut left: Vec<usize> = (0..n).collect();
    let mut done = 0u64;
    while !left.is_empty() {
        let free = left.iter().position(|i| after[*i] & !done == 0);
        // The planes are in a circle: the one with the center that is farthest away goes first.
        let next = free.unwrap_or_else(|| (0..left.len()).min_by(|a, b| centers[left[*a]].total_cmp(&centers[left[*b]])).unwrap_or(0));
        let i = left.remove(next);
        done |= 1 << i;
        out.push(i);
    }
    out
}

/// The center of the area that two convex polygons have in common, or `None` if the area is empty.
fn common_center(a: &[(f64, f64)], b: &[(f64, f64)]) -> Option<Point> {
    let area = |p: &[(f64, f64)]| (0..p.len()).map(|i| (p[i], p[(i + 1) % p.len()])).map(|(p, q)| p.0 * q.1 - q.0 * p.1).sum::<f64>() / 2.0;
    let side = area(b).signum();
    let mut poly = a.to_vec();
    for i in 0..b.len() {
        let (p, q) = (b[i], b[(i + 1) % b.len()]);
        let distance = |r: (f64, f64)| ((q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0)) * side;
        let mut cut = Vec::with_capacity(poly.len() + 1);
        for k in 0..poly.len() {
            let (r, s) = (poly[k], poly[(k + 1) % poly.len()]);
            let (dr, ds) = (distance(r), distance(s));
            if dr >= 0.0 {
                cut.push(r);
            }
            if (dr >= 0.0) != (ds >= 0.0) {
                let t = dr / (dr - ds);
                cut.push((r.0 + (s.0 - r.0) * t, r.1 + (s.1 - r.1) * t));
            }
        }
        poly = cut;
    }
    // Planes that touch at an edge have no common area.
    if poly.len() < 3 || area(&poly).abs() < 0.5 {
        return None;
    }
    let sum = poly.iter().fold((0.0, 0.0), |s, p| (s.0 + p.0, s.1 + p.1));
    let count = poly.len() as f64;
    Some(Point::new((sum.0 / count) as f32, (sum.1 / count) as f32))
}

/// The rectangle that contains `rect` and the items that can show outside of it: shadows and outlines.
pub(super) fn bounds(rect: Rect, items: &[DisplayItem]) -> Rect {
    let mut all = rect;
    let mut inner = 0usize;
    for item in items {
        match item {
            DisplayItem::PushTransform { .. } | DisplayItem::PushProjection { .. } | DisplayItem::PushClip { .. } | DisplayItem::PushClipPolygon { .. } => inner += 1,
            DisplayItem::PopTransform | DisplayItem::PopProjection | DisplayItem::PopClip => inner = inner.saturating_sub(1),
            _ if inner > 0 => {}
            DisplayItem::Shadow { rect, offset, blur, spread, inset: false, .. } => {
                let grow = blur.max(0.0) + spread.max(0.0);
                let r = rect.translate(offset.x, offset.y);
                all = all.union(&Rect::new(r.x - grow, r.y - grow, r.width + 2.0 * grow, r.height + 2.0 * grow));
            }
            DisplayItem::Rect { rect, .. } | DisplayItem::Border { rect, .. } => all = all.union(rect),
            _ => {}
        }
    }
    all
}
