//! The stroke of a path as polygons.
//!
//! The stroke is the union of simple polygons: one rectangle for each line, one polygon for each join, and one
//! polygon for each cap. Each polygon has the same direction, so the fill rule `nonzero` gives the union.

use super::path::Sub;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Cap {
    #[default]
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Join {
    #[default]
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StrokeStyle {
    pub width: f32,
    pub cap: Cap,
    pub join: Join,
    pub miter_limit: f32,
    /// The lengths of the dashes and of the gaps. An empty list is a line without gaps.
    pub dashes: Vec<f32>,
    pub dash_offset: f32,
}

type P = (f32, f32);

fn area(poly: &[P]) -> f32 {
    let mut sum = 0.0;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        sum += a.0 * b.1 - b.0 * a.1;
    }
    sum
}

struct Out<'a> {
    polys: Vec<Vec<P>>,
    budget: &'a mut usize,
}

impl Out<'_> {
    /// Adds a polygon with a positive area. A polygon without an area is dropped.
    fn push(&mut self, mut poly: Vec<P>) {
        if *self.budget < poly.len() {
            *self.budget = 0;
            return;
        }
        // A polygon that is dropped is work too.
        *self.budget -= poly.len();
        let a = area(&poly);
        if a == 0.0 || !a.is_finite() {
            return;
        }
        if a < 0.0 {
            poly.reverse();
        }
        self.polys.push(poly);
    }

    fn circle(&mut self, c: P, r: f32, sides: usize) {
        let poly = (0..sides)
            .map(|i| {
                let (s, co) = (i as f32 / sides as f32 * std::f32::consts::TAU).sin_cos();
                (c.0 + r * co, c.1 + r * s)
            })
            .collect();
        self.push(poly);
    }
}

/// Cuts subpaths into dashes. Each dash is an open subpath. The sum of `dashes` must be a finite number that is more
/// than zero.
pub fn dash(subs: &[Sub], dashes: &[f32], offset: f32, budget: &mut usize) -> Vec<Sub> {
    let total: f32 = dashes.iter().sum();
    let mut out = Vec::new();
    if !(total > 0.0 && total.is_finite()) {
        return out;
    }
    // The place in the pattern at the start of each subpath.
    let mut phase = offset.rem_euclid(total);
    let mut first = 0;
    // A dash without a length at the start is a dot.
    while phase > 0.0 && phase >= dashes[first] {
        phase -= dashes[first];
        first = (first + 1) % dashes.len();
    }
    for sub in subs {
        let mut pts = sub.pts.clone();
        if sub.closed {
            pts.push(sub.pts[0]);
        }
        let mut index = first;
        let mut left = dashes[index] - phase;
        let mut on = index % 2 == 0;
        let mut current: Vec<P> = if on { vec![pts[0]] } else { Vec::new() };
        for w in pts.windows(2) {
            let (mut a, b) = (w[0], w[1]);
            let mut length = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
            while length > left {
                if *budget == 0 {
                    return out;
                }
                *budget -= 1;
                let t = left / length;
                a = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                length -= left;
                if on {
                    current.push(a);
                    out.push(Sub { pts: std::mem::take(&mut current), closed: false });
                } else {
                    current = vec![a];
                }
                on = !on;
                index = (index + 1) % dashes.len();
                left = dashes[index];
            }
            left -= length;
            if on {
                current.push(b);
            }
        }
        if on && current.len() > 1 {
            out.push(Sub { pts: current, closed: false });
        }
    }
    out
}

/// Makes the polygons of the stroke of the subpaths. `tolerance` is the largest distance between a round join
/// and its polygon. `budget` is the number of points that the caller still accepts.
pub fn stroke(subs: &[Sub], style: &StrokeStyle, tolerance: f32, budget: &mut usize) -> Vec<Vec<P>> {
    let hw = style.width / 2.0;
    let mut out = Out { polys: Vec::new(), budget };
    if hw <= 0.0 || !hw.is_finite() {
        return out.polys;
    }
    // The pattern is valid if no value is negative, and the sum is more than zero and finite. An odd list counts two times.
    let mut dashes = style.dashes.clone();
    if dashes.len() % 2 == 1 {
        dashes.extend(style.dashes.iter().copied());
    }
    let dashed;
    let total: f32 = dashes.iter().sum();
    let subs = if dashes.iter().all(|d| *d >= 0.0) && total > 0.0 && total.is_finite() {
        dashed = dash(subs, &dashes, style.dash_offset, out.budget);
        &dashed
    } else {
        subs
    };
    // The number of sides of a circle with the radius of the stroke.
    let sides = ((std::f32::consts::PI / (1.0 - (tolerance / hw).min(0.5)).acos()).ceil() as usize).clamp(8, 96);
    for sub in subs {
        if *out.budget == 0 {
            break;
        }
        let mut pts: Vec<P> = Vec::with_capacity(sub.pts.len());
        for p in &sub.pts {
            if pts.last() != Some(p) {
                pts.push(*p);
            }
        }
        let mut closed = sub.closed;
        if closed && pts.len() > 1 && pts.first() == pts.last() {
            pts.pop();
        }
        if pts.len() < 2 {
            // A subpath without a length has a cap that shows: a dot or a square.
            let p = pts[0];
            match style.cap {
                Cap::Round => out.circle(p, hw, sides),
                Cap::Square => out.push(vec![(p.0 - hw, p.1 - hw), (p.0 + hw, p.1 - hw), (p.0 + hw, p.1 + hw), (p.0 - hw, p.1 + hw)]),
                Cap::Butt => {}
            }
            continue;
        }
        if pts.len() == 2 {
            closed = false;
        }
        let count = pts.len();
        let lines = if closed { count } else { count - 1 };
        // The direction of each line.
        let dirs: Vec<P> = (0..lines)
            .map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % count]);
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let length = (dx * dx + dy * dy).sqrt();
                (dx / length, dy / length)
            })
            .collect();
        for i in 0..lines {
            let (mut a, mut b, d) = (pts[i], pts[(i + 1) % count], dirs[i]);
            let n = (-d.1 * hw, d.0 * hw);
            if style.cap == Cap::Square && !closed {
                if i == 0 {
                    a = (a.0 - d.0 * hw, a.1 - d.1 * hw);
                }
                if i + 1 == lines {
                    b = (b.0 + d.0 * hw, b.1 + d.1 * hw);
                }
            }
            out.push(vec![(a.0 + n.0, a.1 + n.1), (b.0 + n.0, b.1 + n.1), (b.0 - n.0, b.1 - n.1), (a.0 - n.0, a.1 - n.1)]);
        }
        // The joins: at each point between two lines.
        let joins = if closed { 0..count } else { 1..count - 1 };
        for i in joins {
            let (d1, d2) = (dirs[(i + lines - 1) % lines], dirs[i % lines]);
            let v = pts[i];
            let cross = d1.0 * d2.1 - d1.1 * d2.0;
            let dot = d1.0 * d2.0 + d1.1 * d2.1;
            if cross.abs() < 1e-4 && dot > 0.0 {
                continue;
            }
            let (n1, n2) = ((-d1.1 * hw, d1.0 * hw), (-d2.1 * hw, d2.0 * hw));
            // The join is on the side that is away from the turn.
            let s = if n1.0 * d2.0 + n1.1 * d2.1 > 0.0 { -1.0 } else { 1.0 };
            let (p1, p2) = ((v.0 + s * n1.0, v.1 + s * n1.1), (v.0 + s * n2.0, v.1 + s * n2.1));
            match style.join {
                // A small turn between the lines of a curve: a triangle is near enough to the arc.
                Join::Round if dot < 0.9 => out.circle(v, hw, sides),
                Join::Miter if dot > -0.9999 && (2.0 / (1.0 + dot)).sqrt() <= style.miter_limit => {
                    let k = s / (1.0 + dot);
                    let tip = (v.0 + (n1.0 + n2.0) * k, v.1 + (n1.1 + n2.1) * k);
                    out.push(vec![v, p1, tip, p2]);
                }
                _ => out.push(vec![v, p1, p2]),
            }
        }
        if !closed && style.cap == Cap::Round {
            out.circle(pts[0], hw, sides);
            out.circle(pts[count - 1], hw, sides);
        }
    }
    out.polys
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style(width: f32) -> StrokeStyle {
        StrokeStyle { width, cap: Cap::Butt, join: Join::Miter, miter_limit: 4.0, dashes: Vec::new(), dash_offset: 0.0 }
    }

    fn line(points: &[P], closed: bool) -> Vec<Sub> {
        vec![Sub { pts: points.to_vec(), closed }]
    }

    fn bounds(polys: &[Vec<P>]) -> (f32, f32, f32, f32) {
        let all = polys.iter().flatten();
        let x0 = all.clone().map(|p| p.0).fold(f32::INFINITY, f32::min);
        let y0 = all.clone().map(|p| p.1).fold(f32::INFINITY, f32::min);
        let x1 = all.clone().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
        let y1 = all.map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
        (x0, y0, x1, y1)
    }

    #[test]
    fn a_line_is_a_rectangle() {
        let polys = stroke(&line(&[(0.0, 0.0), (10.0, 0.0)], false), &style(2.0), 0.1, &mut 1000);
        assert_eq!(polys.len(), 1);
        assert_eq!(bounds(&polys), (0.0, -1.0, 10.0, 1.0));
        assert!(area(&polys[0]) > 0.0);
        // A square cap makes the line longer by half of the width at each end.
        let polys = stroke(&line(&[(0.0, 0.0), (10.0, 0.0)], false), &StrokeStyle { cap: Cap::Square, ..style(2.0) }, 0.1, &mut 1000);
        assert_eq!(bounds(&polys), (-1.0, -1.0, 11.0, 1.0));
        // A round cap is a circle at each end.
        let polys = stroke(&line(&[(0.0, 0.0), (10.0, 0.0)], false), &StrokeStyle { cap: Cap::Round, ..style(2.0) }, 0.01, &mut 1000);
        assert_eq!(polys.len(), 3);
        let b = bounds(&polys);
        assert!((b.0 + 1.0).abs() < 0.01 && (b.2 - 11.0).abs() < 0.01, "{b:?}");
        assert!(polys.iter().all(|p| area(p) > 0.0));
    }

    #[test]
    fn joins() {
        // A right angle. The miter tip is the corner of the outer square.
        let corner = line(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)], false);
        let polys = stroke(&corner, &style(2.0), 0.1, &mut 1000);
        assert_eq!(polys.len(), 3);
        assert_eq!(bounds(&polys), (0.0, -1.0, 11.0, 10.0));
        // A bevel does not reach the corner.
        let polys = stroke(&corner, &StrokeStyle { join: Join::Bevel, ..style(2.0) }, 0.1, &mut 1000);
        assert!(!polys.iter().flatten().any(|p| p.0 > 10.9 && p.1 < -0.9));
        // A miter that is longer than the limit becomes a bevel: the ratio of a right angle is 1.414.
        let polys = stroke(&corner, &StrokeStyle { miter_limit: 1.2, ..style(2.0) }, 0.1, &mut 1000);
        assert!(!polys.iter().flatten().any(|p| p.0 > 10.9 && p.1 < -0.9));
        // A closed path has a join at each point.
        let polys = stroke(&line(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)], true), &style(2.0), 0.1, &mut 1000);
        assert_eq!(polys.len(), 8);
        assert_eq!(bounds(&polys), (-1.0, -1.0, 11.0, 11.0));
    }

    #[test]
    fn dashes_cut_the_line() {
        let dashes = dash(&line(&[(0.0, 0.0), (10.0, 0.0)], false), &[3.0, 2.0], 0.0, &mut 1000);
        let spans: Vec<(f32, f32)> = dashes.iter().map(|s| (s.pts[0].0, s.pts.last().unwrap().0)).collect();
        assert_eq!(spans, [(0.0, 3.0), (5.0, 8.0)]);
        // The offset moves the pattern to the start of the line.
        let dashes = dash(&line(&[(0.0, 0.0), (10.0, 0.0)], false), &[3.0, 2.0], 4.0, &mut 1000);
        let spans: Vec<(f32, f32)> = dashes.iter().map(|s| (s.pts[0].0, s.pts.last().unwrap().0)).collect();
        assert_eq!(spans, [(1.0, 4.0), (6.0, 9.0)]);
        // A dash without a length at the start of the line, also after an offset.
        for offset in [0.0, 4.0, 8.0] {
            let dashes = dash(&line(&[(0.0, 0.0), (10.0, 0.0)], false), &[0.0, 4.0], offset, &mut 1000);
            assert_eq!(dashes.iter().map(|s| s.pts[0].0).collect::<Vec<_>>(), [0.0, 4.0, 8.0]);
        }
        // A dash goes around a corner.
        let dashes = dash(&line(&[(0.0, 0.0), (2.0, 0.0), (2.0, 2.0)], false), &[3.0, 10.0], 0.0, &mut 1000);
        assert_eq!(dashes[0].pts, [(0.0, 0.0), (2.0, 0.0), (2.0, 1.0)]);
        // An odd list counts two times: 2 on, 2 off.
        let polys = stroke(&line(&[(0.0, 0.0), (8.0, 0.0)], false), &StrokeStyle { dashes: vec![2.0], ..style(2.0) }, 0.1, &mut 1000);
        assert_eq!(polys.len(), 2);
        // A pattern that is not valid gives a line without gaps.
        let polys = stroke(&line(&[(0.0, 0.0), (8.0, 0.0)], false), &StrokeStyle { dashes: vec![0.0, 0.0], ..style(2.0) }, 0.1, &mut 1000);
        assert_eq!(polys.len(), 1);
        // The budget limits the number of dashes.
        let mut budget = 10;
        let dashes = dash(&line(&[(0.0, 0.0), (1000.0, 0.0)], false), &[0.5, 0.5], 0.0, &mut budget);
        assert!(dashes.len() <= 10);
    }

    #[test]
    fn a_point_has_a_cap() {
        let dot = line(&[(5.0, 5.0)], false);
        assert!(stroke(&dot, &style(2.0), 0.1, &mut 1000).is_empty());
        let polys = stroke(&dot, &StrokeStyle { cap: Cap::Square, ..style(2.0) }, 0.1, &mut 1000);
        assert_eq!(bounds(&polys), (4.0, 4.0, 6.0, 6.0));
        assert_eq!(stroke(&dot, &StrokeStyle { cap: Cap::Round, ..style(2.0) }, 0.1, &mut 1000).len(), 1);
        assert!(stroke(&line(&[(0.0, 0.0), (1.0, 0.0)], false), &style(0.0), 0.1, &mut 1000).is_empty());
    }
}
