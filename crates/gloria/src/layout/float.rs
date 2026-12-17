//! Floats: the float context of one block formatting context.

use crate::geom::{Point, Rect};
use crate::shape::FloatShape;
use crate::style::{Clear, Float};
use std::collections::BTreeMap;

/// The floats of one block formatting context. A rectangle is the margin box of a float.
/// The coordinates are relative to the content box of the box that makes the context.
#[derive(Default)]
pub struct FloatCtx {
    left: Vec<Rect>,
    right: Vec<Rect>,
    /// The top of the float that was placed last: a later float cannot be higher.
    last_top: f32,
    /// The shapes of the floats with `shape-outside`: true for a float at the right, and its index in the list of its
    /// side. Only lines go around a shape. For a box and for another float, a float is its margin box.
    shapes: BTreeMap<(bool, usize), FloatShape>,
}

/// The widths of the floats in a row, for a max-content width.
#[derive(Default)]
pub struct FloatRun {
    pub left: f32,
    pub right: f32,
}

impl FloatRun {
    pub fn add(&mut self, side: Float, width: f32) {
        let sum = if side == Float::Right { &mut self.right } else { &mut self.left };
        *sum = (*sum + width).max(0.0);
    }

    /// A box with `clear` is below the floats of these sides: they take no space next to it.
    pub fn clear(&mut self, clear: Clear) {
        if matches!(clear, Clear::Left | Clear::Both) {
            self.left = 0.0;
        }
        if matches!(clear, Clear::Right | Clear::Both) {
            self.right = 0.0;
        }
    }

    pub fn width(&self) -> f32 {
        self.left + self.right
    }
}

impl FloatCtx {
    pub fn new() -> FloatCtx {
        FloatCtx::default()
    }

    pub fn is_empty(&self) -> bool {
        self.left.is_empty() && self.right.is_empty()
    }

    /// The sides that have a float, as bits: 1 is the left side, and 2 is the right side.
    pub fn sides(&self) -> u8 {
        !self.left.is_empty() as u8 | (!self.right.is_empty() as u8) << 1
    }

    /// The left and right limits of the space between the floats, for the band from `y` to `y + height`,
    /// inside the range from `x0` to `x1`.
    pub fn band(&self, y: f32, height: f32, x0: f32, x1: f32) -> (f32, f32) {
        let h = height.max(0.01);
        let overlaps = |r: &&Rect| r.y < y + h && r.bottom() > y && r.width > 0.0;
        let mut left = x0;
        for r in self.left.iter().filter(overlaps) {
            left = left.max(r.right());
        }
        let mut right = x1;
        for r in self.right.iter().filter(overlaps) {
            right = right.min(r.x);
        }
        (left, right.max(left))
    }

    /// `band` for a line: the lines go around the shapes of the floats.
    pub fn line_band(&self, y: f32, height: f32, x0: f32, x1: f32) -> (f32, f32) {
        if self.shapes.is_empty() {
            return self.band(y, height, x0, x1);
        }
        let h = height.max(0.01);
        let edges = |side: bool, list: &[Rect]| -> Vec<(f32, f32)> {
            let near = list.iter().enumerate().filter(|(_, r)| r.y < y + h && r.bottom() > y && r.width > 0.0);
            near.filter_map(|(i, r)| match self.shapes.get(&(side, i)) {
                Some(shape) => shape.extent(y, y + h),
                None => Some((r.x, r.right())),
            })
            .collect()
        };
        let left = edges(false, &self.left).iter().fold(x0, |a, e| a.max(e.1));
        let right = edges(true, &self.right).iter().fold(x1, |a, e| a.min(e.0));
        (left, right.max(left))
    }

    /// The next position for a line that does not fit at `y`: below a float, or higher if the shape of a float has
    /// room for `width` there.
    pub fn next_line(&self, y: f32, height: f32, width: f32, x0: f32, x1: f32) -> Option<f32> {
        let bottom = self.next_bottom(y)?;
        if !self.shapes.is_empty() {
            let step = ((bottom - y) / 1000.0).max(1.0);
            let mut at = y + step;
            while at < bottom {
                let (l, r) = self.line_band(at, height, x0, x1);
                if r - l >= width {
                    return Some(at);
                }
                // A step that is smaller than the precision of the place moves nothing.
                at = (at + step).max(at.next_up());
            }
        }
        Some(bottom)
    }

    /// Gives the float that was placed last on a side its shape.
    pub fn set_shape(&mut self, side: Float, shape: FloatShape) {
        let right = side == Float::Right;
        let count = if right { self.right.len() } else { self.left.len() };
        self.shapes.insert((right, count - 1), shape);
    }

    /// The lowest bottom edge of a float that is below `y`, or `None`.
    pub fn next_bottom(&self, y: f32) -> Option<f32> {
        self.left
            .iter()
            .chain(&self.right)
            .map(Rect::bottom)
            .filter(|b| *b > y)
            .min_by(|a, b| a.total_cmp(b))
    }

    /// The position below the floats that `clear` names.
    pub fn clear_y(&self, clear: Clear) -> f32 {
        let bottom = |v: &Vec<Rect>| v.iter().map(Rect::bottom).fold(f32::NEG_INFINITY, f32::max);
        match clear {
            Clear::None => f32::NEG_INFINITY,
            Clear::Left => bottom(&self.left),
            Clear::Right => bottom(&self.right),
            Clear::Both => bottom(&self.left).max(bottom(&self.right)),
            Clear::InlineStart | Clear::InlineEnd => f32::NEG_INFINITY,
        }
    }

    /// The bottom of the lowest float.
    pub fn bottom(&self) -> f32 {
        self.clear_y(Clear::Both).max(0.0)
    }

    /// Finds the highest position at or below `y` where a box of this size fits between the floats.
    /// Returns the position of its left edge and its top.
    pub fn fit(&self, y: f32, width: f32, height: f32, x0: f32, x1: f32) -> (f32, f32, f32) {
        let mut y = y;
        loop {
            let (l, r) = self.band(y, height, x0, x1);
            if r - l >= width - 0.01 || (l <= x0 && r >= x1) {
                return (l, r, y);
            }
            match self.next_bottom(y) {
                Some(b) => y = b,
                None => return (l, r, y),
            }
        }
    }

    /// Places a float with this margin box size. `y` is the highest position that the flow permits.
    /// Returns the position of the margin box.
    pub fn place(&mut self, side: Float, width: f32, height: f32, y: f32, x0: f32, x1: f32) -> Point {
        let start = y.max(self.last_top);
        let (l, r, y) = self.fit(start, width, height, x0, x1);
        let x = if side == Float::Right { r - width } else { l };
        let rect = Rect::new(x, y, width, height);
        if side == Float::Right {
            self.right.push(rect);
        } else {
            self.left.push(rect);
        }
        self.last_top = y;
        Point::new(x, y)
    }
}
