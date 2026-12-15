//! The shape of text for `background-clip: text`: the outlines of the glyphs as one polygon for a
//! `PushClipPolygon` item. The host gives the outlines (`TextHost::outline`), as it does for a canvas.

use super::{DisplayItem, TextFlow};
use crate::geom::Point;
use crate::host::{FontId, OutlineCommand, TextHost};
use crate::svg::path::{flatten, quadratic, Seg};
use crate::writing::{cell_starts, orientation, Orientation};

/// The largest distance between a curve and the lines of the polygon, in CSS pixels.
const TOLERANCE: f32 = 0.05;

/// Closed lines through points.
pub type Contours = Vec<Vec<Point>>;

/// The contours of a text item or of a line item in page coordinates. A point that is in the text has a positive
/// winding number. `None`: the host gives no outlines, or the contours have more than `budget` points.
pub(crate) fn contours(host: &mut dyn TextHost, item: &DisplayItem, budget: &mut usize) -> Option<Contours> {
    let mut out = Vec::new();
    match item {
        DisplayItem::Line { from, to, width, .. } => {
            let (dx, dy) = (to.x - from.x, to.y - from.y);
            let length = dx.hypot(dy);
            if length > 0.0 {
                let (nx, ny) = (-dy / length * width / 2.0, dx / length * width / 2.0);
                out.push(vec![Point::new(from.x + nx, from.y + ny), Point::new(from.x - nx, from.y - ny), Point::new(to.x - nx, to.y - ny), Point::new(to.x + nx, to.y + ny)]);
            }
        }
        DisplayItem::Text { origin: o, text, font, size, letter_spacing, word_spacing, rtl, flow, .. } => {
            let (o, font, size) = (*o, *font, *size);
            // The host runs the bidirectional algorithm on the text. The control makes it draw each character from
            // right to left.
            let marked = if *rtl { format!("\u{202E}{text}") } else { String::new() };
            let line: &str = if *rtl { &marked } else { text };
            let mut add = |font: FontId, text: &str, spacing: (f32, f32), place: &dyn Fn(f32, f32) -> Point| -> Option<()> {
                let commands = host.outline(font, size, text, spacing.0, spacing.1)?;
                for sub in flatten(&segments(&commands), TOLERANCE, budget) {
                    out.push(sub.pts.into_iter().map(|(x, y)| place(x, y)).collect());
                }
                (*budget > 0).then_some(())
            };
            let spacing = (*letter_spacing, *word_spacing);
            match flow {
                TextFlow::Horizontal => add(font, line, spacing, &|x, y| Point::new(o.x + x, o.y + y))?,
                TextFlow::Sideways => add(font, line, spacing, &|x, y| Point::new(o.x - y, o.y + x))?,
                TextFlow::SidewaysLeft => add(font, line, spacing, &|x, y| Point::new(o.x + y, o.y - x))?,
                TextFlow::Upright => {
                    // The places of the cells are the places that `docs/embedding.md` gives for the item.
                    let starts = cell_starts(text);
                    let mut cells = Vec::with_capacity(starts.len());
                    for (i, start) in starts.iter().enumerate() {
                        let cell = &text[*start..starts.get(i + 1).copied().unwrap_or(text.len())];
                        let Some(first) = cell.chars().next() else { continue };
                        let place = if *rtl { starts.len() - 1 - i } else { i };
                        cells.push((cell, first, o.y + place as f32 * (size + letter_spacing)));
                    }
                    drop(add);
                    let metrics = host.metrics(font, size);
                    for (cell, first, top) in cells {
                        let width = host.measure(font, size, cell);
                        let commands = host.outline(font, size, cell, 0.0, 0.0)?;
                        let turned = orientation(first) == Orientation::Tr;
                        let shift = if matches!(first, '\u{3001}' | '\u{3002}' | '\u{FF0C}' | '\u{FF0E}') { size * 0.55 } else { 0.0 };
                        let across = (metrics.ascent - metrics.descent) / 2.0;
                        let place = |x: f32, y: f32| {
                            if turned {
                                Point::new(o.x - across - y, top + (size - width) / 2.0 + x)
                            } else {
                                Point::new(o.x - width / 2.0 + shift + x, top + size / 2.0 + across - shift + y)
                            }
                        };
                        for sub in flatten(&segments(&commands), TOLERANCE, budget) {
                            out.push(sub.pts.into_iter().map(|(x, y)| place(x, y)).collect());
                        }
                        if *budget == 0 {
                            return None;
                        }
                    }
                }
            }
        }
        _ => {}
    }
    // The contours of a font can go in each direction. A line through a glyph must not make a hole.
    let area: f32 = out.iter().flat_map(|c| c.iter().zip(c.iter().cycle().skip(1))).map(|(a, b)| a.x * b.y - b.x * a.y).sum();
    if area < 0.0 {
        out.iter_mut().for_each(|c| c.reverse());
    }
    Some(out)
}

fn segments(commands: &[OutlineCommand]) -> Vec<Seg> {
    let mut at = (0.0, 0.0);
    commands
        .iter()
        .map(|c| match *c {
            OutlineCommand::MoveTo(x, y) => {
                at = (x, y);
                Seg::Move(x, y)
            }
            OutlineCommand::LineTo(x, y) => {
                at = (x, y);
                Seg::Line(x, y)
            }
            OutlineCommand::QuadTo(cx, cy, x, y) => {
                let seg = quadratic(at.0, at.1, cx, cy, x, y);
                at = (x, y);
                seg
            }
            OutlineCommand::CurveTo(x1, y1, x2, y2, x, y) => {
                at = (x, y);
                Seg::Cubic(x1, y1, x2, y2, x, y)
            }
            OutlineCommand::Close => Seg::Close,
        })
        .collect()
}

/// Adds contours to a polygon. A line goes from the first point of the polygon to each contour and back: the two
/// ways cancel each other, so the polygon has the shape of all contours with the rule `nonzero`.
pub(super) fn join(polygon: &mut Vec<Point>, contours: &[Vec<Point>]) {
    for c in contours {
        let Some(&first) = c.first() else { continue };
        let base = polygon.first().copied();
        polygon.extend(c);
        polygon.push(first);
        polygon.extend(base);
    }
}
