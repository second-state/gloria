//! Geometry and color types. All lengths are CSS pixels.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Point {
        Point { x, y }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

impl Size {
    pub const fn new(width: f32, height: f32) -> Size {
        Size { width, height }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }
    pub fn right(&self) -> f32 {
        self.x + self.width
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }
    pub fn translate(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.width, self.height)
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn is_empty(&self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }
    /// The smallest rectangle that contains the two rectangles.
    pub fn union(&self, other: &Rect) -> Rect {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Rect::new(
            x,
            y,
            self.right().max(other.right()) - x,
            self.bottom().max(other.bottom()) - y,
        )
    }
    pub fn intersect(&self, other: &Rect) -> Rect {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        Rect::new(
            x,
            y,
            (self.right().min(other.right()) - x).max(0.0),
            (self.bottom().min(other.bottom()) - y).max(0.0),
        )
    }
    /// Makes the rectangle smaller by the edges. Negative edges make it larger.
    pub fn inset(&self, e: &Edges) -> Rect {
        Rect::new(
            self.x + e.left,
            self.y + e.top,
            (self.width - e.left - e.right).max(0.0),
            (self.height - e.top - e.bottom).max(0.0),
        )
    }
}

/// Four lengths: one for each side of a box.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Edges {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Edges {
    pub const fn new(top: f32, right: f32, bottom: f32, left: f32) -> Edges {
        Edges {
            top,
            right,
            bottom,
            left,
        }
    }
    pub fn horizontal(&self) -> f32 {
        self.left + self.right
    }
    pub fn vertical(&self) -> f32 {
        self.top + self.bottom
    }
    pub fn add(&self, o: &Edges) -> Edges {
        Edges::new(
            self.top + o.top,
            self.right + o.right,
            self.bottom + o.bottom,
            self.left + o.left,
        )
    }
    pub fn is_zero(&self) -> bool {
        self.top == 0.0 && self.right == 0.0 && self.bottom == 0.0 && self.left == 0.0
    }
}

/// The radii of the four corners: top-left, top-right, bottom-right, bottom-left. Each corner has a horizontal and a vertical radius.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Radii(pub [(f32, f32); 4]);

impl Radii {
    pub const ZERO: Radii = Radii([(0.0, 0.0); 4]);
    pub fn is_zero(&self) -> bool {
        self.0.iter().all(|r| r.0 <= 0.0 || r.1 <= 0.0)
    }
    /// The radii with a common factor, so that the corners of `rect` do not overlap (CSS Backgrounds 3, section 4.5).
    pub fn fit(&self, rect: &Rect) -> Radii {
        let r = &self.0;
        let mut f = 1.0f32;
        for (sum, side) in [(r[0].0 + r[1].0, rect.width), (r[3].0 + r[2].0, rect.width), (r[0].1 + r[3].1, rect.height), (r[1].1 + r[2].1, rect.height)] {
            if sum > side && sum > 0.0 {
                f = f.min(side / sum);
            }
        }
        if f < 1.0 { Radii(r.map(|(x, y)| (x * f, y * f))) } else { *self }
    }
    /// The radii of a rectangle that is larger by `d` on each side. A sharp corner stays sharp.
    pub fn grow(&self, d: f32) -> Radii {
        let f = |r: f32| if r > 0.0 { (r + d).max(0.0) } else { 0.0 };
        Radii(self.0.map(|(x, y)| (f(x), f(y))))
    }
    /// The radii of a rectangle that is inside this one by the edges.
    pub fn shrink(&self, e: &Edges) -> Radii {
        let f = |r: (f32, f32), dx: f32, dy: f32| ((r.0 - dx).max(0.0), (r.1 - dy).max(0.0));
        Radii([
            f(self.0[0], e.left, e.top),
            f(self.0[1], e.right, e.top),
            f(self.0[2], e.right, e.bottom),
            f(self.0[3], e.left, e.bottom),
        ])
    }
}

/// A color with 8 bits for each channel. The alpha is not premultiplied.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const TRANSPARENT: Color = Color {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };
    pub const BLACK: Color = Color {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };
    pub const WHITE: Color = Color {
        r: 255,
        g: 255,
        b: 255,
        a: 255,
    };
    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color { r, g, b, a: 255 }
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
        Color { r, g, b, a }
    }
    pub fn is_transparent(&self) -> bool {
        self.a == 0
    }
}
