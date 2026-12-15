//! The pieces of a border image (CSS Backgrounds 3, section 6): which part of the image goes to which place.
//!
//! The image is cut into nine regions with four lines. The four corners have one piece each. The four edges and
//! the middle have one piece for each tile. `paint::build` makes the display items.

use crate::geom::Rect;
use crate::style::BorderRepeat;

/// A part of the image, in the coordinates of the image, and its place on the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Piece {
    pub source: Rect,
    pub dest: Rect,
}

/// The largest number of tiles of an edge, and of the middle on one axis. A page cannot make a list without a limit
/// with a very small tile: with more tiles, the tiles are larger.
const MAX_EDGE: f32 = 1000.0;
const MAX_MIDDLE: f32 = 64.0;

/// One tile on one axis: its place, and the part of the image region that it shows.
#[derive(Clone, Copy)]
struct Span {
    at: f32,
    length: f32,
    from: f32,
    to: f32,
}

/// The tiles of a region on one axis. `tile` is the length of one tile, and `[from, to]` is the region of the image.
fn spans(mode: BorderRepeat, start: f32, length: f32, tile: f32, [from, to]: [f32; 2], most: f32) -> Vec<Span> {
    if !(length > 0.0 && to > from) {
        return Vec::new();
    }
    let equal = |count: f32| {
        let size = length / count;
        (0..count as usize).map(|i| Span { at: start + i as f32 * size, length: size, from, to }).collect()
    };
    if mode == BorderRepeat::Stretch || !(tile > 0.0 && tile.is_finite()) {
        return equal(1.0);
    }
    let count = length / tile;
    if count > most {
        return equal(most);
    }
    // A small number keeps the tile that fits apart from an error of the division.
    const NEAR: f32 = 1e-3;
    match mode {
        BorderRepeat::Stretch => Vec::new(),
        BorderRepeat::Round => equal(count.round().max(1.0)),
        BorderRepeat::Space => {
            // Only whole tiles, with the same space before, between, and after them.
            let whole = (count + NEAR).floor();
            let gap = ((length - whole * tile) / (whole + 1.0)).max(0.0);
            (0..whole as usize).map(|i| Span { at: start + gap + i as f32 * (tile + gap), length: tile, from, to }).collect()
        }
        BorderRepeat::Repeat => {
            // One tile is in the middle. The tiles at the two ends show only a part.
            let before = ((length - tile) / 2.0 / tile - NEAR).ceil().max(0.0);
            let first = start + (length - tile) / 2.0 - before * tile;
            (0..(2.0 * before) as usize + 1)
                .map(|i| {
                    let at = first + i as f32 * tile;
                    let (low, high) = (at.max(start), (at + tile).min(start + length));
                    let part = |x: f32| from + (x - at) / tile * (to - from);
                    Span { at: low, length: high - low, from: part(low), to: part(high) }
                })
                .filter(|s| s.length > 0.0)
                .collect()
        }
    }
}

/// The pieces of the border image. `area` is the border image area, and `size` is the size of the image. `slices` and
/// `widths` are the distances of the lines from the sides of the image and of the area: top, right, bottom, left.
/// The middle shows only if `fill` is true. `repeat` has the modes of the horizontal and of the vertical axis.
pub(super) fn pieces(area: Rect, size: (f32, f32), slices: [f32; 4], widths: [f32; 4], fill: bool, repeat: (BorderRepeat, BorderRepeat)) -> Vec<Piece> {
    let (iw, ih) = size;
    if !(iw > 0.0 && ih > 0.0) || area.is_empty() {
        return Vec::new();
    }
    let [top, right, bottom, left] = slices;
    let slices = [top.clamp(0.0, ih), right.clamp(0.0, iw), bottom.clamp(0.0, ih), left.clamp(0.0, iw)];
    // Widths that overlap become smaller by one factor.
    let factor = (area.width / (widths[3] + widths[1])).min(area.height / (widths[0] + widths[2])).min(1.0);
    let widths = widths.map(|w| w.max(0.0) * factor);
    // The regions of the image and of the area on each axis: the start, the middle, and the end.
    let regions = |length: f32, before: f32, after: f32| [[0.0, before], [before, length - after], [length - after, length]];
    let (from_x, from_y) = (regions(iw, slices[3], slices[1]), regions(ih, slices[0], slices[2]));
    let (to_x, to_y) = (regions(area.width, widths[3], widths[1]), regions(area.height, widths[0], widths[2]));
    let scale = |i: usize| if slices[i] > 0.0 && widths[i] > 0.0 { Some(widths[i] / slices[i]) } else { None };
    let mut out = Vec::new();
    for row in 0..3 {
        for column in 0..3 {
            if row == 1 && column == 1 && !fill {
                continue;
            }
            // An edge keeps the ratio of its region: the scale along the edge is the scale across it. The middle
            // has the scale of the top edge and of the left edge, or of the other edges.
            let scale_x = match row {
                0 => scale(0),
                1 => scale(0).or(scale(2)),
                _ => scale(2),
            };
            let scale_y = match column {
                0 => scale(3),
                1 => scale(3).or(scale(1)),
                _ => scale(1),
            };
            let most = if row == 1 && column == 1 { MAX_MIDDLE } else { MAX_EDGE };
            let axis = |middle: bool, mode: BorderRepeat, start: f32, to: [f32; 2], from: [f32; 2], scale: Option<f32>| {
                let mode = if middle { mode } else { BorderRepeat::Stretch };
                spans(mode, start + to[0], to[1] - to[0], (from[1] - from[0]) * scale.unwrap_or(1.0), from, most)
            };
            let xs = axis(column == 1, repeat.0, area.x, to_x[column], from_x[column], scale_x);
            let ys = axis(row == 1, repeat.1, area.y, to_y[row], from_y[row], scale_y);
            for y in &ys {
                for x in &xs {
                    out.push(Piece {
                        source: Rect::new(x.from, y.from, x.to - x.from, y.to - y.from),
                        dest: Rect::new(x.at, y.at, x.length, y.length),
                    });
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::BorderRepeat::*;
    use super::*;

    const AREA: Rect = Rect { x: 10.0, y: 20.0, width: 100.0, height: 60.0 };

    /// An image of 30 by 30 pixels with slices of 10 pixels.
    fn cut(widths: [f32; 4], fill: bool, repeat: (BorderRepeat, BorderRepeat)) -> Vec<Piece> {
        pieces(AREA, (30.0, 30.0), [10.0; 4], widths, fill, repeat)
    }

    fn piece(source: [f32; 4], dest: [f32; 4]) -> Piece {
        let rect = |[x, y, w, h]: [f32; 4]| Rect::new(x, y, w, h);
        Piece { source: rect(source), dest: rect(dest) }
    }

    /// The tiles of the top edge: the place and the length of each.
    fn top(all: &[Piece]) -> Vec<(f32, f32)> {
        all.iter().filter(|p| p.source.y == 0.0 && p.source.x >= 10.0 && p.source.right() <= 20.0).map(|p| (p.dest.x, p.dest.width)).collect()
    }

    #[test]
    fn nine_regions() {
        let all = cut([5.0, 10.0, 20.0, 15.0], true, (Stretch, Stretch));
        assert_eq!(
            all,
            [
                piece([0.0, 0.0, 10.0, 10.0], [10.0, 20.0, 15.0, 5.0]),
                piece([10.0, 0.0, 10.0, 10.0], [25.0, 20.0, 75.0, 5.0]),
                piece([20.0, 0.0, 10.0, 10.0], [100.0, 20.0, 10.0, 5.0]),
                piece([0.0, 10.0, 10.0, 10.0], [10.0, 25.0, 15.0, 35.0]),
                piece([10.0, 10.0, 10.0, 10.0], [25.0, 25.0, 75.0, 35.0]),
                piece([20.0, 10.0, 10.0, 10.0], [100.0, 25.0, 10.0, 35.0]),
                piece([0.0, 20.0, 10.0, 10.0], [10.0, 60.0, 15.0, 20.0]),
                piece([10.0, 20.0, 10.0, 10.0], [25.0, 60.0, 75.0, 20.0]),
                piece([20.0, 20.0, 10.0, 10.0], [100.0, 60.0, 10.0, 20.0]),
            ]
        );
        assert_eq!(cut([5.0; 4], false, (Stretch, Stretch)).len(), 8);
    }

    #[test]
    fn the_tiles_of_an_edge() {
        // The edge is 80 pixels long, and a tile is as wide as the edge is high.
        assert_eq!(top(&cut([10.0; 4], false, (Round, Stretch))).len(), 8);
        let w = [12.0, 10.0, 10.0, 10.0];
        assert_eq!(top(&cut(w, false, (Round, Stretch))), (0..7).map(|i| (20.0 + i as f32 * (80.0 / 7.0), 80.0 / 7.0)).collect::<Vec<_>>());
        // 6 tiles of 12 pixels fit. 8 pixels go into 7 spaces.
        let space = top(&cut(w, false, (Space, Stretch)));
        assert_eq!((space.len(), space[0].1), (6, 12.0));
        assert!((space[0].0 - 20.0 - 8.0 / 7.0).abs() < 1e-3);
        // One tile is in the middle, and the ends have a part of a tile.
        let all = cut([30.0, 10.0, 10.0, 10.0], false, (Repeat, Stretch));
        assert_eq!(top(&all), [(20.0, 25.0), (45.0, 30.0), (75.0, 25.0)]);
        let first = all.iter().find(|p| p.dest.x == 20.0 && p.dest.y == 20.0).expect("the first tile");
        assert!((first.source.x - 10.0 - 10.0 / 6.0).abs() < 1e-3 && (first.source.right() - 20.0).abs() < 1e-3);
        // No tile fits.
        assert_eq!(top(&cut([50.0, 45.0, 10.0, 45.0], false, (Space, Stretch))), []);
    }

    #[test]
    fn the_middle_has_the_scale_of_the_edges() {
        let all = cut([20.0, 10.0, 10.0, 10.0], true, (Repeat, Round));
        let middle: Vec<_> = all.iter().filter(|p| p.source.x >= 10.0 && p.source.right() <= 20.0 && p.source.y == 10.0).collect();
        // 80 by 30 pixels with tiles of 20 by 10 pixels: 5 columns (two are cut) and 3 rows.
        assert_eq!(middle.len(), 15);
    }

    #[test]
    fn the_limits() {
        // Widths that overlap get one factor.
        let all = cut([120.0, 10.0, 0.0, 10.0], false, (Stretch, Stretch));
        assert_eq!(all[0].dest, Rect::new(10.0, 20.0, 5.0, 60.0));
        // A slice that is larger than the image is the full image, and the other regions are empty.
        let all = pieces(AREA, (30.0, 30.0), [100.0; 4], [10.0; 4], true, (Stretch, Stretch));
        assert_eq!(all.len(), 4);
        assert_eq!(all[0].source, Rect::new(0.0, 0.0, 30.0, 30.0));
        // No slice: only the middle.
        assert_eq!(pieces(AREA, (30.0, 30.0), [0.0; 4], [10.0; 4], true, (Repeat, Repeat)).len(), 9);
        // Very small tiles.
        for mode in [Repeat, Round, Space] {
            let all = pieces(Rect::new(0.0, 0.0, 1e6, 1e6), (30.0, 30.0), [10.0, 10.0, 10.0, 10.0], [0.01; 4], true, (mode, mode));
            assert!(all.len() <= 4 + 4 * MAX_EDGE as usize + (MAX_MIDDLE * MAX_MIDDLE) as usize, "{}", all.len());
        }
        for bad in [f32::NAN, f32::INFINITY, -5.0] {
            pieces(AREA, (30.0, 30.0), [bad; 4], [bad; 4], true, (Repeat, Space));
            pieces(AREA, (bad, 30.0), [1.0; 4], [1.0; 4], true, (Round, Space));
        }
    }
}
