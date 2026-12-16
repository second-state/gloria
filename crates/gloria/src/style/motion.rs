//! The motion path (CSS Motion Path 1): `offset-path: path()`, `offset-distance`, `offset-rotate`, and `offset-anchor`.
//! The other forms of `offset-path` read the containing block of the box, and they do not parse.

use super::{ComputedStyle, FromSv};
use crate::css::properties::Sv;
use crate::css::values::{limit_px, Ctx, LP};
use crate::geom::Rect;
use crate::svg::path::{self, Seg};
use crate::svg::Measured;
use std::cell::OnceCell;
use std::rc::Rc;

/// The largest number of points of a path.
const MAX_POINTS: usize = 1 << 16;

/// The properties of the motion path. `RarerStyle` shares the group.
#[derive(Clone, Debug, PartialEq)]
pub struct Motion {
    pub path: OffsetPath,
    pub distance: LP,
    pub rotate: OffsetRotate,
    /// `None` is `auto`: the value of `transform-origin`.
    pub anchor: Option<[LP; 2]>,
}

impl Default for Motion {
    fn default() -> Motion {
        Motion { path: OffsetPath(None), distance: LP::ZERO, rotate: OffsetRotate { auto: true, angle: 0.0 }, anchor: None }
    }
}

/// The value of `offset-path`. `None` is `none`. The elements that one rule gives a path share its lines.
#[derive(Clone, Debug, PartialEq)]
pub struct OffsetPath(pub Option<Rc<MotionPath>>);

#[derive(Debug)]
pub struct MotionPath {
    /// `path("...")` with absolute commands.
    pub text: Rc<str>,
    line: OnceCell<Line>,
}

#[derive(Debug)]
struct Line {
    measured: Measured,
    start: (f32, f32),
    /// True if the last contour is closed: a distance after the end starts again.
    closed: bool,
}

impl PartialEq for MotionPath {
    fn eq(&self, other: &MotionPath) -> bool {
        self.text == other.text
    }
}

impl MotionPath {
    pub fn new(text: Rc<str>) -> Rc<MotionPath> {
        Rc::new(MotionPath { text, line: OnceCell::new() })
    }

    /// The bytes that the path owns. The lines have many more bytes than the text, and the paint makes them after the
    /// count of the bytes of the style: this function makes them now.
    pub(crate) fn bytes(&self) -> usize {
        self.text.len() + self.line().measured.bytes()
    }

    fn line(&self) -> &Line {
        self.line.get_or_init(|| {
            let segments = path::parse_path(path::path_string(&self.text).unwrap_or_default(), MAX_POINTS);
            // The direction needs more lines than the point. A path with very many curves gets fewer lines for each
            // curve: it does not end before its last point.
            let mut tolerance = 0.0005;
            let subs = loop {
                let mut budget = MAX_POINTS;
                let subs = path::flatten(&segments, tolerance, &mut budget);
                crate::css::select::use_steps(8 * (MAX_POINTS - budget) as u64);
                if budget > 0 || tolerance > 1e9 {
                    break subs;
                }
                tolerance *= 64.0;
            };
            let start = subs.first().and_then(|s| s.pts.first().copied()).unwrap_or_default();
            Line { measured: Measured::new(&subs), start, closed: matches!(segments.last(), Some(Seg::Close)) }
        })
    }

    /// The point at a distance, and the direction of the path there in degrees. `distance` gets the length of the path.
    fn at(&self, distance: impl Fn(f32) -> f32) -> (f32, f32, f32) {
        let line = self.line();
        let length = line.measured.length;
        let mut at = distance(length).clamp(f32::MIN, f32::MAX);
        if line.closed && length > 0.0 {
            at = at.rem_euclid(length);
        }
        let (x, y, angle) = line.measured.at(at).unwrap_or((line.start.0, line.start.1, 0.0));
        (x, y, angle.to_degrees())
    }
}

/// The value of `offset-rotate`: an angle in degrees, and true if the direction of the path adds to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OffsetRotate {
    pub auto: bool,
    pub angle: f32,
}

impl FromSv for OffsetPath {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<OffsetPath> {
        match sv {
            Sv::Motion(path) => Some(OffsetPath(path.clone())),
            _ => None,
        }
    }
}

impl FromSv for OffsetRotate {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<OffsetRotate> {
        match sv {
            Sv::OffsetRotate(auto, angle) => Some(OffsetRotate { auto: *auto, angle: *angle }),
            _ => None,
        }
    }
}

impl FromSv for Option<[LP; 2]> {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<Option<[LP; 2]>> {
        match sv {
            Sv::Kw(_) => Some(None),
            sv => <[LP; 2]>::from_sv(sv, ctx).map(Some),
        }
    }
}

impl ComputedStyle {
    /// The point of the motion path, and the angle there in degrees. The lengths have the zoom.
    pub(crate) fn offset_place(&self) -> Option<(f32, f32, f32)> {
        let motion = &self.motion;
        let path = motion.path.0.as_ref()?;
        let zoom = self.used_zoom();
        let (x, y, direction) = path.at(|length| motion.distance.resolve(length * zoom) / zoom);
        // The numbers of a path have no limit, and the products of infinite numbers are not numbers.
        let angle = motion.rotate.angle + if motion.rotate.auto { direction } else { 0.0 };
        Some((limit_px(x * zoom), limit_px(y * zoom), if angle.is_finite() { angle } else { 0.0 }))
    }

    /// The transform of the motion path for a box with the size of `rect`: the translation, the angle in degrees, and
    /// the translation before the rotation. The origin is the point of `transform-origin`.
    pub(crate) fn offset_transform(&self, rect: &Rect) -> Option<([f32; 2], f32, [f32; 2])> {
        let (x, y, angle) = self.offset_place()?;
        let point = |p: &[LP]| [p[0].resolve(rect.width), p[1].resolve(rect.height)];
        let origin = point(&self.transform_origin);
        let anchor = self.motion.anchor.as_ref().map_or(origin, |a| point(a));
        Some(([x - origin[0], y - origin[1]], angle, [origin[0] - anchor[0], origin[1] - anchor[1]]))
    }
}
