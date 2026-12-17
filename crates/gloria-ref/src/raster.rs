//! The rasterizer: it draws a display list into a tiny-skia pixmap.

use gloria::geom::{Color, Edges, Point, Radii, Rect};
use gloria::filter::Edge;
use gloria::host::TextHost;
use gloria::paint::{Backdrop, BlendMode, BorderStyle, DisplayItem, DisplayList, Filter, Gradient, GradientShape, GroupMask, Image, ImageId, MaskComposite, Sampling, TextFlow};
use tiny_skia::{
    FillRule, FilterQuality, GradientStop, Mask, MaskType, Paint, Path, PathBuilder, Pattern, Pixmap, PixmapPaint, Shader,
    SpreadMode, Stroke, StrokeDash, Transform,
};

use crate::projection::Plane;
use crate::text::{CosmicText, TextRun};

/// Draws a display list. The size is in CSS pixels. `scale` is the device pixel ratio.
///
/// `images` returns the pixels of an image of the page. The function draws nothing for an image that is not there.
pub fn render<'a>(
    list: &DisplayList,
    images: &dyn Fn(ImageId) -> Option<&'a Image>,
    text: &mut CosmicText,
    width_css: f32,
    height_css: f32,
    scale: f32,
) -> Pixmap {
    let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let width = ((width_css * scale).ceil() as u32).max(1);
    let height = ((height_css * scale).ceil() as u32).max(1);
    let mut base = Pixmap::new(width, height).expect("the size of the picture is too large");
    base.fill(tiny_skia::Color::WHITE);
    let mut renderer = Renderer {
        layers: vec![base],
        opacities: Vec::new(),
        blurs: Vec::new(),
        effects: Vec::new(),
        clips: Vec::new(),
        transforms: vec![Transform::from_scale(scale, scale)],
        projections: Vec::new(),
        images,
        text,
    };
    if !list.background.is_transparent() {
        let all = Rect::new(0.0, 0.0, width as f32 / scale, height as f32 / scale);
        renderer.fill(path_of(|p| push_rect(p, &all)), &solid(list.background), FillRule::Winding);
    }
    for item in &list.items {
        renderer.draw(item);
    }
    while !renderer.projections.is_empty() {
        renderer.pop_projection();
    }
    while renderer.layers.len() > 1 {
        renderer.pop_opacity();
    }
    renderer.layers.pop().expect("the base layer")
}

struct Renderer<'r, 'a> {
    /// The base picture and one picture for each open opacity group.
    layers: Vec<Pixmap>,
    opacities: Vec<f32>,
    /// The radius and the bounds of each open blur group.
    blurs: Vec<(f32, Rect)>,
    /// The state of each open group with effects.
    effects: Vec<Effect>,
    /// One mask for each open clip. Each mask is the intersection of all open clips.
    clips: Vec<Mask>,
    /// The last one maps CSS pixels to device pixels.
    transforms: Vec<Transform>,
    /// The state of each open projection: the items of a projection draw into a picture of their own.
    projections: Vec<Projection>,
    images: &'r dyn Fn(ImageId) -> Option<&'a Image>,
    text: &'r mut CosmicText,
}

/// An open group of a `PushProjection` item, and the state of the renderer at the push.
struct Projection {
    /// `None`: nothing of the plane shows.
    plane: Option<Plane>,
    layers: Vec<Pixmap>,
    opacities: Vec<f32>,
    blurs: Vec<(f32, Rect)>,
    effects: Vec<Effect>,
    clips: Vec<Mask>,
    transforms: Vec<Transform>,
}

/// An open group of a `PushEffect` item.
struct Effect {
    opacity: f32,
    filters: Vec<Filter>,
    blend: BlendMode,
    /// The coverage of the mask of the group.
    mask: Option<Mask>,
    /// The transform at the push: the lengths of the filters are in its coordinates.
    transform: Transform,
    /// The clips that are open at the push. They apply to the result of the group, not to its items.
    clips: Vec<Mask>,
    /// The pixels that the items of the group can change: `None` if each pixel can change, `Some(None)` if none can.
    part: Option<Option<(u32, u32, u32, u32)>>,
}

const TOP: usize = 0;
const RIGHT: usize = 1;
const BOTTOM: usize = 2;
const LEFT: usize = 3;

impl Renderer<'_, '_> {
    fn transform(&self) -> Transform {
        *self.transforms.last().expect("the base transform")
    }

    /// Adds the pixels of an item to the part of the group that is open.
    fn touch(&mut self, item: &DisplayItem) {
        let (transform, (width, height)) = (self.transform(), self.size());
        let Some(effect) = self.effects.last_mut() else { return };
        match item {
            DisplayItem::Rect { rect, .. } | DisplayItem::Border { rect, .. } | DisplayItem::Gradient { rect, .. } | DisplayItem::Image { rect, .. } => {
                let finite = [rect.x, rect.y, rect.right(), rect.bottom()].iter().all(|v| v.is_finite());
                effect.part = effect.part.filter(|_| finite).map(|part| union(part, device_box(rect, transform, 2.0, width, height)));
            }
            DisplayItem::PushClip { .. } | DisplayItem::PushClipPolygon { .. } | DisplayItem::PopClip | DisplayItem::PushTransform { .. } | DisplayItem::PopTransform => {}
            // `pop_effect` adds the part of an inner group.
            DisplayItem::PushEffect { .. } | DisplayItem::PopEffect => {}
            _ => effect.part = None,
        }
    }

    fn draw(&mut self, item: &DisplayItem) {
        self.touch(item);
        match item {
            DisplayItem::Rect { rect, color, radii } => {
                if !color.is_transparent() {
                    let rect = self.snap(*rect);
                    self.fill(path_of(|p| push_rounded(p, &rect, radii)), &solid(*color), FillRule::Winding);
                }
            }
            DisplayItem::Border { rect, widths, colors, styles, radii } => {
                self.border(*rect, *widths, colors, styles, radii)
            }
            DisplayItem::Gradient { rect, radii, gradient } => self.gradient(rect, radii, gradient),
            DisplayItem::Shadow { rect, radii, offset, blur, spread, color, inset } => {
                self.shadow(*rect, radii, *offset, *blur, *spread, *color, *inset)
            }
            DisplayItem::Text { origin, text, font, size, color, letter_spacing, word_spacing, width: _, rtl, flow } => {
                let run = TextRun {
                    origin: *origin,
                    text,
                    font: *font,
                    size: *size,
                    color: *color,
                    letter_spacing: *letter_spacing,
                    word_spacing: *word_spacing,
                    rtl: *rtl,
                };
                let transform = self.transform();
                match flow {
                    TextFlow::Horizontal => {
                        let layer = self.layers.last_mut().expect("a layer");
                        self.text.draw_text(layer, self.clips.last(), transform, &run);
                    }
                    // A line of horizontal text, turned around the start of its baseline.
                    TextFlow::Sideways | TextFlow::SidewaysLeft => {
                        let turn = if *flow == TextFlow::Sideways { Transform::from_row(0.0, 1.0, -1.0, 0.0, origin.x, origin.y) } else { Transform::from_row(0.0, -1.0, 1.0, 0.0, origin.x, origin.y) };
                        let run = TextRun { origin: Point::new(0.0, 0.0), ..run };
                        let layer = self.layers.last_mut().expect("a layer");
                        self.text.draw_text(layer, self.clips.last(), transform.pre_concat(turn), &run);
                    }
                    TextFlow::Upright => self.upright(&run, transform),
                }
            }
            DisplayItem::Line { from, to, width, color, style } => self.line(*from, *to, *width, *color, *style),
            DisplayItem::Image { rect, image, source, radii, sampling } => self.image(rect, *image, source, radii, *sampling),
            DisplayItem::PushClip { rect, radii } => {
                let mask = self.clip_with(path_of(|p| push_rounded(p, rect, radii)).as_ref(), FillRule::Winding);
                self.clips.push(mask);
            }
            DisplayItem::PushClipPolygon { points, even_odd } => {
                let path = path_of(|p| {
                    for (i, point) in points.iter().enumerate() {
                        if i == 0 { p.move_to(point.x, point.y) } else { p.line_to(point.x, point.y) }
                    }
                    p.close();
                });
                let rule = if *even_odd { FillRule::EvenOdd } else { FillRule::Winding };
                self.clips.push(self.clip_with(path.as_ref(), rule));
            }
            DisplayItem::PopClip => {
                self.clips.pop();
            }
            DisplayItem::PushTransform { matrix: [a, b, c, d, e, f] } => {
                let transform = self.transform().pre_concat(Transform::from_row(*a, *b, *c, *d, *e, *f));
                self.transforms.push(transform);
            }
            DisplayItem::PopTransform => {
                if self.transforms.len() > 1 {
                    self.transforms.pop();
                }
            }
            DisplayItem::PushProjection { matrix, bounds, affine: _ } => {
                let plane = Plane::new(matrix, bounds, self.transform(), self.size());
                let (width, height) = plane.as_ref().map_or((1, 1), |p| p.size);
                let picture = Pixmap::new(width, height).expect("the size of the picture of a plane has a limit");
                let transform = plane.as_ref().map_or(Transform::identity(), Plane::transform);
                self.projections.push(Projection {
                    plane,
                    layers: std::mem::replace(&mut self.layers, vec![picture]),
                    opacities: std::mem::take(&mut self.opacities),
                    blurs: std::mem::take(&mut self.blurs),
                    effects: std::mem::take(&mut self.effects),
                    clips: std::mem::take(&mut self.clips),
                    transforms: std::mem::replace(&mut self.transforms, vec![transform]),
                });
            }
            DisplayItem::PopProjection => self.pop_projection(),
            DisplayItem::PushOpacity { opacity, bounds: _ } => {
                let (width, height) = self.size();
                self.layers.push(Pixmap::new(width, height).expect("the size of the base layer is valid"));
                self.opacities.push(if opacity.is_nan() { 1.0 } else { opacity.clamp(0.0, 1.0) });
            }
            DisplayItem::PopOpacity => self.pop_opacity(),
            DisplayItem::PushBlur { radius, bounds } => {
                let (width, height) = self.size();
                self.layers.push(Pixmap::new(width, height).expect("the size of the base layer is valid"));
                self.blurs.push((*radius, *bounds));
            }
            DisplayItem::PopBlur => self.pop_blur(),
            DisplayItem::PushEffect { bounds: _, opacity, filters, blend, backdrop, mask } => {
                let (width, height) = self.size();
                let mut layer = Pixmap::new(width, height).expect("the size of the base layer is valid");
                if let Some(backdrop) = backdrop {
                    self.backdrop(&mut layer, backdrop);
                }
                self.layers.push(layer);
                let clips = std::mem::take(&mut self.clips);
                let opacity = if opacity.is_nan() { 1.0 } else { opacity.clamp(0.0, 1.0) };
                let mask = mask.as_ref().map(|m| self.coverage(m));
                let part = (filters.is_empty() && backdrop.is_none()).then_some(None);
                self.effects.push(Effect { opacity, filters: filters.clone(), blend: *blend, mask, transform: self.transform(), clips, part });
            }
            DisplayItem::PopEffect => self.pop_effect(),
            _ => {}
        }
    }

    fn size(&self) -> (u32, u32) {
        (self.layers[0].width(), self.layers[0].height())
    }

    /// Draws the picture of a plane through its projection and through the clips that were open at the push.
    fn pop_projection(&mut self) {
        let Some(state) = self.projections.pop() else { return };
        let picture = std::mem::replace(&mut self.layers, state.layers).swap_remove(0);
        self.opacities = state.opacities;
        self.blurs = state.blurs;
        self.effects = state.effects;
        self.clips = state.clips;
        self.transforms = state.transforms;
        let size = self.size();
        let Some((x, y, pixels)) = state.plane.and_then(|p| p.project(&picture, size)) else { return };
        let below = self.layers.last_mut().expect("a layer");
        below.draw_pixmap(x, y, pixels.as_ref(), &PixmapPaint::default(), Transform::identity(), self.clips.last());
    }

    /// Blends the top layer into the layer below it.
    fn pop_opacity(&mut self) {
        if self.layers.len() < 2 {
            return;
        }
        let group = self.layers.pop().expect("a group layer");
        let opacity = self.opacities.pop().unwrap_or(1.0);
        let paint = PixmapPaint { opacity, ..PixmapPaint::default() };
        let below = self.layers.last_mut().expect("a layer");
        below.draw_pixmap(0, 0, group.as_ref(), &paint, Transform::identity(), None);
    }

    /// Blurs the top layer and draws it on the layer below it. Three box blurs are an approximation of the
    /// Gaussian function.
    fn pop_blur(&mut self) {
        if self.layers.len() < 2 {
            return;
        }
        let mut group = self.layers.pop().expect("a group layer");
        let Some((radius, bounds)) = self.blurs.pop() else { return };
        let transform = self.transform();
        let resolution = (transform.sx * transform.sy - transform.kx * transform.ky).abs().sqrt();
        let sigma = radius.max(0.0) / 2.0 * resolution;
        if sigma.is_finite() && sigma >= 0.05 {
            let sizes = box_sizes(sigma);
            let pad = sizes.iter().map(|s| s / 2).sum::<usize>() as f32 + 2.0;
            // The part of the layer that the blur can change: the bounds in device pixels, and the reach of the blur.
            let corners = [(bounds.x, bounds.y), (bounds.right(), bounds.y), (bounds.x, bounds.bottom()), (bounds.right(), bounds.bottom())];
            let device = corners.map(|(x, y)| {
                let mut p = tiny_skia::Point::from_xy(x, y);
                transform.map_point(&mut p);
                p
            });
            let (width, height) = (group.width() as usize, group.height() as usize);
            let low = |v: [f32; 4], max: usize| (v.iter().fold(f32::MAX, |a, b| a.min(*b)) - pad).floor().clamp(0.0, max as f32) as usize;
            let high = |v: [f32; 4], max: usize| (v.iter().fold(f32::MIN, |a, b| a.max(*b)) + pad).ceil().clamp(0.0, max as f32) as usize;
            let (x0, x1) = (low(device.map(|p| p.x), width), high(device.map(|p| p.x), width));
            let (y0, y1) = (low(device.map(|p| p.y), height), high(device.map(|p| p.y), height));
            let (columns, rows) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
            if columns > 0 && rows > 0 {
                let mut scratch = vec![0.0f32; columns * rows];
                let mut plane = vec![0.0f32; columns * rows];
                for channel in 0..4 {
                    let data = group.data();
                    for row in 0..rows {
                        for column in 0..columns {
                            plane[row * columns + column] = f32::from(data[((y0 + row) * width + x0 + column) * 4 + channel]);
                        }
                    }
                    for size in sizes {
                        box_pass(&plane, &mut scratch, columns, rows, size / 2, true);
                        box_pass(&scratch, &mut plane, columns, rows, size / 2, false);
                    }
                    let data = group.data_mut();
                    for row in 0..rows {
                        for column in 0..columns {
                            data[((y0 + row) * width + x0 + column) * 4 + channel] = (plane[row * columns + column] + 0.5).clamp(0.0, 255.0) as u8;
                        }
                    }
                }
            }
        }
        let below = self.layers.last_mut().expect("a layer");
        below.draw_pixmap(0, 0, group.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    }

    /// Draws the backdrop of a group into its new layer: the pixels of the layer below inside the box, with the
    /// filters of the backdrop. A blur mirrors the pixels at the edge of the box (Filter Effects 2, section 2).
    fn backdrop(&self, layer: &mut Pixmap, backdrop: &Backdrop) {
        let transform = self.transform();
        let below = self.layers.last().expect("a layer");
        let Some((x0, y0, x1, y1)) = device_box(&backdrop.rect, transform, 0.0, below.width(), below.height()) else { return };
        let Some(mut part) = copy_part(below, x0, y0, x1, y1) else { return };
        let matrix = matrix_at(transform, x0, y0);
        let (w, h) = (part.width() as usize, part.height() as usize);
        gloria::filter::apply(&backdrop.filters, part.data_mut(), w, h, true, matrix, Edge::Mirror);
        let shape = path_of(|p| push_rounded(p, &backdrop.rect, &backdrop.radii));
        let Some(shape) = shape else { return };
        let Some(mut mask) = Mask::new(layer.width(), layer.height()) else { return };
        mask.fill_path(&shape, FillRule::Winding, true, transform);
        layer.draw_pixmap(x0 as i32, y0 as i32, part.as_ref(), &PixmapPaint::default(), Transform::identity(), Some(&mask));
    }

    /// Applies the filters of the top layer and composites it into the layer below with its opacity and its
    /// blend mode, through the clips that were open at the push.
    fn pop_effect(&mut self) {
        let (Some(effect), true) = (self.effects.pop(), self.layers.len() >= 2) else { return };
        let mut group = self.layers.pop().expect("a group layer");
        self.clips = effect.clips;
        if !effect.filters.is_empty() {
            filter_layer(&mut group, &effect.filters, effect.transform);
        }
        if let Some(mask) = &effect.mask {
            group.apply_mask(mask);
        }
        let paint = PixmapPaint { opacity: effect.opacity, blend_mode: skia_blend(effect.blend), ..PixmapPaint::default() };
        let below = self.layers.last_mut().expect("a layer");
        if let Some(outer) = self.effects.last_mut() {
            outer.part = outer.part.zip(effect.part).map(|(a, b)| union(a, b));
        }
        // A page can have very many groups: the blend reads only the pixels of the group.
        let (x, y, group) = match effect.part {
            Some(None) => return,
            Some(Some((x0, y0, x1, y1))) => (x0, y0, copy_part(&group, x0, y0, x1, y1).unwrap_or(group)),
            None => (0, 0, group),
        };
        below.draw_pixmap(x as i32, y as i32, group.as_ref(), &paint, Transform::identity(), self.clips.last());
    }

    /// The coverage of a mask: each layer draws into a picture of its own, without a clip.
    fn coverage(&mut self, mask: &GroupMask) -> Mask {
        let (width, height) = self.size();
        let mut all = Mask::new(width, height).expect("the size of the base layer is valid");
        for (i, layer) in mask.layers.iter().enumerate() {
            self.layers.push(Pixmap::new(width, height).expect("the size of the base layer is valid"));
            for item in &layer.items {
                self.draw(item);
            }
            let picture = self.layers.pop().expect("the layer of the mask");
            let kind = if layer.luminance { MaskType::Luminance } else { MaskType::Alpha };
            let top = Mask::from_pixmap(picture.as_ref(), kind);
            for (d, s) in all.data_mut().iter_mut().zip(top.data()) {
                let (below, above) = (f32::from(*d) / 255.0, f32::from(*s) / 255.0);
                let value = match layer.composite {
                    _ if i == 0 => above,
                    MaskComposite::Add => above + below - above * below,
                    MaskComposite::Subtract => above * (1.0 - below),
                    MaskComposite::Intersect => above * below,
                    MaskComposite::Exclude => above * (1.0 - below) + below * (1.0 - above),
                };
                *d = (value * 255.0).round() as u8;
            }
        }
        all
    }

    fn fill(&mut self, path: Option<Path>, paint: &Paint, rule: FillRule) {
        self.fill_masked(path, paint, rule, None);
    }

    /// Fills a path. If `mask` is `None`, the function uses the current clip.
    fn fill_masked(&mut self, path: Option<Path>, paint: &Paint, rule: FillRule, mask: Option<&Mask>) {
        let Some(path) = path else { return };
        let transform = self.transform();
        let mask = mask.or(self.clips.last());
        self.layers.last_mut().expect("a layer").fill_path(&path, paint, rule, transform, mask);
    }

    /// Returns the intersection of the current clip and a path. The path is in CSS pixels. No path gives an empty clip.
    fn clip_with(&self, path: Option<&Path>, rule: FillRule) -> Mask {
        self.clip_with_device(path, rule, self.transform())
    }

    fn clip_with_device(&self, path: Option<&Path>, rule: FillRule, transform: Transform) -> Mask {
        let (width, height) = self.size();
        match (self.clips.last(), path) {
            (Some(clip), Some(path)) => {
                let mut mask = clip.clone();
                mask.intersect_path(path, rule, true, transform);
                mask
            }
            (None, Some(path)) => {
                let mut mask = Mask::new(width, height).expect("the size of the base layer is valid");
                mask.fill_path(path, rule, true, transform);
                mask
            }
            (_, None) => Mask::new(width, height).expect("the size of the base layer is valid"),
        }
    }

    /// True if the transform has only a translation and a scale. Then a rectangle stays a rectangle on the pixel grid.
    fn is_aligned(&self) -> bool {
        let t = self.transform();
        t.kx == 0.0 && t.ky == 0.0 && t.sx > 0.0 && t.sy > 0.0
    }

    /// Moves the edges of a rectangle to device pixels. Thus the edges of boxes are sharp and adjacent boxes have no gap.
    fn snap(&self, r: Rect) -> Rect {
        if !self.is_aligned() || r.is_empty() {
            return r;
        }
        let t = self.transform();
        let edge = |low: f32, high: f32, scale: f32, translate: f32| {
            let a = (low * scale + translate).round();
            let b = (high * scale + translate).round().max(a + 1.0);
            ((a - translate) / scale, (b - translate) / scale)
        };
        let (x0, x1) = edge(r.x, r.right(), t.sx, t.tx);
        let (y0, y1) = edge(r.y, r.bottom(), t.sy, t.ty);
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }

    /// Makes the widths of borders a whole number of device pixels. A width that is not zero is one pixel or more.
    fn snap_widths(&self, w: Edges) -> Edges {
        if !self.is_aligned() {
            return w;
        }
        let t = self.transform();
        let one = |v: f32, scale: f32| if v > 0.0 { (v * scale).round().max(1.0) / scale } else { 0.0 };
        Edges::new(one(w.top, t.sy), one(w.right, t.sx), one(w.bottom, t.sy), one(w.left, t.sx))
    }

    fn border(&mut self, rect: Rect, widths: Edges, colors: &[Color; 4], styles: &[BorderStyle; 4], radii: &Radii) {
        let outer = self.snap(rect);
        let widths = self.snap_widths(widths);
        let width = [widths.top, widths.right, widths.bottom, widths.left];
        let device_scale = self.transform().sx.abs().max(self.transform().ky.abs());
        let visible: Vec<bool> =
            (0..4).map(|i| styles[i].is_visible() && !colors[i].is_transparent() && width[i] > 0.0).collect();
        let bands: Vec<Vec<Band>> =
            (0..4).map(|i| bands_of(styles[i], colors[i], i, width[i] * device_scale)).collect();
        let at = |t: f32| outer.inset(&scaled(&widths, t));
        let rounded = !radii.is_zero();
        let inner = at(1.0);

        // The sides that have the same bands are drawn as one path. Thus there is no seam at their corners.
        let mut done = [false; 4];
        for first in 0..4 {
            if done[first] || !visible[first] || bands[first].is_empty() {
                continue;
            }
            let group: Vec<usize> = (first..4).filter(|&i| !done[i] && visible[i] && bands[i] == bands[first]).collect();
            for &side in &group {
                done[side] = true;
            }
            let wedges = if rounded && group.len() < 4 {
                let wedge_path = path_of(|p| group.iter().for_each(|&side| push_wedge(p, &outer, &inner, radii, side)));
                Some(self.clip_with(wedge_path.as_ref(), FillRule::Winding))
            } else {
                None
            };
            for band in &bands[first] {
                let (from, to) = (at(band.from), at(band.to));
                if rounded {
                    let ring = path_of(|p| {
                        push_rounded(p, &from, &radii.shrink(&scaled(&widths, band.from)));
                        push_rounded(p, &to, &radii.shrink(&scaled(&widths, band.to)));
                    });
                    self.fill_masked(ring, &solid(band.color), FillRule::EvenOdd, wedges.as_ref());
                } else {
                    let sides = path_of(|p| group.iter().for_each(|&side| push_side(p, &from, &to, side)));
                    self.fill(sides, &solid(band.color), FillRule::Winding);
                }
            }
        }

        // Dashed and dotted sides.
        for side in 0..4 {
            if !visible[side] || !matches!(styles[side], BorderStyle::Dashed | BorderStyle::Dotted) {
                continue;
            }
            let dotted = styles[side] == BorderStyle::Dotted;
            let thickness = width[side];
            let middle = at(0.5);
            if rounded {
                let center = path_of(|p| push_rounded(p, &middle, &radii.shrink(&scaled(&widths, 0.5))));
                let wedge = path_of(|p| push_wedge(p, &outer, &inner, radii, side));
                let mask = self.clip_with(wedge.as_ref(), FillRule::Winding);
                self.stroke_dashed(center, thickness, colors[side], dotted, &mask);
            } else {
                let (from, to) = match side {
                    TOP => (Point::new(outer.x, middle.y), Point::new(outer.right(), middle.y)),
                    RIGHT => (Point::new(middle.right(), outer.y), Point::new(middle.right(), outer.bottom())),
                    BOTTOM => (Point::new(outer.x, middle.bottom()), Point::new(outer.right(), middle.bottom())),
                    _ => (Point::new(middle.x, outer.y), Point::new(middle.x, outer.bottom())),
                };
                let path = path_of(|p| push_dashes(p, from, to, thickness, dotted));
                // A side ends at the diagonals of its corners, as a solid side does. Thus a box without a size
                // and with transparent sides at the left and at the right shows a triangle.
                let area = path_of(|p| push_side(p, &outer, &inner, side));
                let mask = self.clip_with(area.as_ref(), FillRule::Winding);
                self.fill_masked(path, &solid(colors[side]), FillRule::Winding, Some(&mask));
            }
        }
    }

    /// Strokes a closed path with dashes or dots. The pattern starts at the start of the path.
    fn stroke_dashed(&mut self, path: Option<Path>, thickness: f32, color: Color, dotted: bool, mask: &Mask) {
        let Some(path) = path else { return };
        let mut stroke = Stroke { width: thickness, ..Stroke::default() };
        if dotted {
            stroke.line_cap = tiny_skia::LineCap::Round;
            stroke.dash = StrokeDash::new(vec![thickness * 0.01, thickness * 1.99], 0.0);
        } else {
            stroke.dash = StrokeDash::new(vec![thickness * 2.0, thickness], 0.0);
        }
        let transform = self.transform();
        self.layers.last_mut().expect("a layer").stroke_path(&path, &solid(color), &stroke, transform, Some(mask));
    }

    fn gradient(&mut self, rect: &Rect, radii: &Radii, gradient: &Gradient) {
        let (Some(&(first, _)), Some(&(last, end_color))) = (gradient.stops.first(), gradient.stops.last()) else { return };
        if !first.is_finite() || !last.is_finite() {
            return;
        }
        // The shader has positions from 0 to 1. The first stop becomes 0 and the last stop becomes 1: the shape
        // of the shader is the part of the shape between these two stops.
        let (mut first, last) = (first, last.max(first + 1e-4));
        let mut list = gradient.stops.clone();
        if first < 0.0 && !matches!(gradient.shape, GradientShape::Linear { .. }) {
            if gradient.repeating {
                // A move by a whole number of periods does not change a gradient that repeats.
                let period = last - first;
                let shift = (-first / period).ceil() * period;
                list.iter_mut().for_each(|s| s.0 += shift);
                first += shift;
            } else {
                // A radius is not negative, and an angle starts at 0: the stops before 0 go away.
                list = cut_before_zero(&list);
                first = 0.0;
            }
        }
        let last = list.last().map_or(last, |s| s.0).max(first + 1e-4);
        let span = last - first;
        let shader_stops = |list: &[(f32, Color)], first: f32, span: f32| -> Vec<GradientStop> {
            let steps = premultiplied_steps(list).into_iter();
            steps.map(|(p, c)| GradientStop::new(((p - first) / span).clamp(0.0, 1.0), skia_color(c))).collect()
        };
        let stops = shader_stops(&list, first, span);
        let mode = if gradient.repeating { SpreadMode::Repeat } else { SpreadMode::Pad };
        let shader = match gradient.shape {
            GradientShape::Linear { start, end } => {
                let at = |t: f32| tiny_skia::Point::from_xy(start.x + (end.x - start.x) * t, start.y + (end.y - start.y) * t);
                tiny_skia::LinearGradient::new(at(first), at(last), stops, mode, Transform::identity())
            }
            GradientShape::Radial { center, radius_x, radius_y } => {
                // The shader is a circle with the horizontal radius. The transform makes the ellipse.
                let c = tiny_skia::Point::from_xy(center.x, center.y);
                let ellipse = Transform::from_translate(-center.x, -center.y)
                    .post_scale(1.0, radius_y / radius_x)
                    .post_translate(center.x, center.y);
                tiny_skia::RadialGradient::new(c, first * radius_x, c, last * radius_x, stops, mode, ellipse)
            }
            GradientShape::Conic { center, angle } => {
                // The shader has its angle 0 at the right. Position 0 of the gradient is `angle` degrees from the top.
                // The shader of tiny-skia 0.12 drops its scale if its start angle is 0. Thus the shader gets the
                // stops of the full turn, and a gradient that repeats becomes a list with all its periods.
                let mut turn_stops = list.clone();
                if gradient.repeating && span >= 1.0 / 2048.0 {
                    turn_stops.clear();
                    let from = (-first / span).floor() as i32;
                    let to = ((1.0 - last) / span).ceil() as i32;
                    for k in from..=to {
                        turn_stops.extend(list.iter().map(|s| (s.0 + k as f32 * span, s.1)));
                    }
                }
                let c = tiny_skia::Point::from_xy(center.x, center.y);
                let turn = Transform::from_rotate_at(angle - 90.0, center.x, center.y);
                let stops = shader_stops(&unit_window(&turn_stops), 0.0, 1.0);
                tiny_skia::SweepGradient::new(c, 0.0, 360.0, stops, SpreadMode::Pad, turn)
            }
        };
        let shader = shader.unwrap_or(Shader::SolidColor(skia_color(end_color)));
        let paint = Paint { shader, anti_alias: true, ..Paint::default() };
        let rect = self.snap(*rect);
        self.fill(path_of(|p| push_rounded(p, &rect, radii)), &paint, FillRule::Winding);
    }

    #[allow(clippy::too_many_arguments)]
    fn shadow(&mut self, rect: Rect, radii: &Radii, offset: Point, blur: f32, spread: f32, color: Color, inset: bool) {
        if color.is_transparent() || rect.is_empty() {
            return;
        }
        let transform = self.transform();
        let (width, height) = self.size();
        // The box goes to the pixels where its background is. If not, the shadow shows at an edge of the box.
        let rect = self.snap(rect);
        let box_path = path_of(|p| push_rounded(p, &rect, radii));
        // The shape that makes the shadow: the box for an outer shadow, the hole for an inset shadow.
        let grow = if inset { -spread } else { spread };
        let shape_rect = rect.translate(offset.x, offset.y).inset(&Edges::new(-grow, -grow, -grow, -grow));
        let shape_radii = grow_radii(radii, grow);
        let shape = path_of(|p| push_rounded(p, &shape_rect, &shape_radii));

        // An outer shadow is not drawn in the box. An inset shadow is drawn only in the box.
        let mask = if inset {
            self.clip_with(box_path.as_ref(), FillRule::Winding)
        } else {
            let outside = path_of(|p| {
                push_rect(p, &Rect::new(0.0, 0.0, width as f32, height as f32));
                if let Some(device_box) = box_path.clone().and_then(|b| b.transform(transform)) {
                    p.push_path(&device_box);
                }
            });
            self.clip_with_device(outside.as_ref(), FillRule::EvenOdd, Transform::identity())
        };

        // The resolution of the temporary picture: device pixels for each CSS pixel.
        let resolution = (transform.sx * transform.sy - transform.kx * transform.ky).abs().sqrt();
        if !resolution.is_finite() || resolution <= 0.0 {
            return;
        }
        // The blur radius of CSS is two times the standard deviation.
        let sigma = blur.max(0.0) / 2.0 * resolution;
        if sigma < 0.05 {
            if inset {
                let far = offset.x.abs().max(offset.y.abs()) + spread.abs() + 1.0;
                let around = rect.inset(&Edges::new(-far, -far, -far, -far));
                let path = path_of(|p| {
                    push_rect(p, &around);
                    push_rounded(p, &shape_rect, &shape_radii);
                });
                self.fill_masked(path, &solid(color), FillRule::EvenOdd, Some(&mask));
            } else {
                self.fill_masked(shape, &solid(color), FillRule::Winding, Some(&mask));
            }
            return;
        }

        let sizes = box_sizes(sigma);
        let pad_pixels = sizes.iter().map(|s| s / 2).sum::<usize>() as f32 + 2.0;
        let pad = pad_pixels / resolution;
        let mut area = if inset { rect } else { shape_rect };
        area = area.inset(&Edges::new(-pad, -pad, -pad, -pad));
        let aligned = self.is_aligned();
        if aligned {
            // The parts that are farther from the picture than the blur do not change the picture.
            let view = Rect::new(
                -transform.tx / transform.sx - pad,
                -transform.ty / transform.sy - pad,
                width as f32 / transform.sx + 2.0 * pad,
                height as f32 / transform.sy + 2.0 * pad,
            );
            area = area.intersect(&view);
        }
        if area.is_empty() {
            return;
        }
        let (mut x, mut y) = (area.x, area.y);
        if aligned {
            // The pixels of the temporary picture are on the device pixels.
            x = ((x * resolution + transform.tx).floor() - transform.tx) / resolution;
            y = ((y * resolution + transform.ty).floor() - transform.ty) / resolution;
        }
        let columns = ((area.right() - x) * resolution).ceil() as usize + 1;
        let rows = ((area.bottom() - y) * resolution).ceil() as usize + 1;
        if columns.saturating_mul(rows) > 64_000_000 {
            return;
        }
        let Some(mut coverage) = Mask::new(columns as u32, rows as u32) else { return };
        if let Some(shape) = &shape {
            let to_pixels = Transform::from_translate(-x, -y).post_scale(resolution, resolution);
            coverage.fill_path(shape, FillRule::Winding, true, to_pixels);
        }
        if inset {
            coverage.invert();
        }
        let mut alpha: Vec<f32> = coverage.data().iter().map(|a| f32::from(*a) / 255.0).collect();
        let mut scratch = vec![0.0f32; alpha.len()];
        for size in sizes {
            box_pass(&alpha, &mut scratch, columns, rows, size / 2, true);
            box_pass(&scratch, &mut alpha, columns, rows, size / 2, false);
        }
        let Some(mut picture) = Pixmap::new(columns as u32, rows as u32) else { return };
        let premultiplied = skia_color(color).premultiply();
        for (pixel, a) in picture.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(&alpha) {
            pixel[0] = (premultiplied.red() * a * 255.0 + 0.5) as u8;
            pixel[1] = (premultiplied.green() * a * 255.0 + 0.5) as u8;
            pixel[2] = (premultiplied.blue() * a * 255.0 + 0.5) as u8;
            pixel[3] = (premultiplied.alpha() * a * 255.0 + 0.5) as u8;
        }
        let paint = PixmapPaint { quality: FilterQuality::Bilinear, ..PixmapPaint::default() };
        let place = transform.pre_translate(x, y).pre_scale(1.0 / resolution, 1.0 / resolution);
        self.layers.last_mut().expect("a layer").draw_pixmap(0, 0, picture.as_ref(), &paint, place, Some(&mask));
    }

    /// Draws vertical text with upright characters. Each cell has the height of the font size and the letter
    /// spacing, and `origin` is the middle of the top side of the first cell. A character is in the middle of
    /// its cell. This backend does not read the vertical glyphs of a font: a character that needs one (a
    /// bracket, a long vowel mark) is rotated, and a comma or a full stop moves to the top right of its cell.
    fn upright(&mut self, run: &TextRun, transform: Transform) {
        use gloria::writing::{cell_starts, orientation, Orientation};
        let metrics = self.text.metrics(run.font, run.size);
        let starts = cell_starts(run.text);
        let step = run.size + run.letter_spacing;
        let count = starts.len();
        for (i, start) in starts.iter().enumerate() {
            let end = starts.get(i + 1).copied().unwrap_or(run.text.len());
            let cell = &run.text[*start..end];
            let Some(first) = cell.chars().next() else { continue };
            // The first cell of text from right to left is the last cell of the line.
            let place = if run.rtl { count - 1 - i } else { i };
            let top = run.origin.y + place as f32 * step;
            let width = self.text.measure(run.font, run.size, cell);
            let part = TextRun { text: cell, letter_spacing: 0.0, word_spacing: 0.0, rtl: false, origin: Point::new(0.0, 0.0), ..*run };
            let layer = self.layers.last_mut().expect("a layer");
            if orientation(first) == Orientation::Tr {
                let x = run.origin.x - (metrics.ascent - metrics.descent) / 2.0;
                let turn = Transform::from_row(0.0, 1.0, -1.0, 0.0, x, top + (run.size - width) / 2.0);
                self.text.draw_text(layer, self.clips.last(), transform.pre_concat(turn), &part);
                continue;
            }
            let shift = if matches!(first, '\u{3001}' | '\u{3002}' | '\u{FF0C}' | '\u{FF0E}') { run.size * 0.55 } else { 0.0 };
            let x = run.origin.x - width / 2.0 + shift;
            let y = top + (run.size + metrics.ascent - metrics.descent) / 2.0 - shift;
            self.text.draw_text(layer, self.clips.last(), transform, &TextRun { origin: Point::new(x, y), ..part });
        }
    }

    fn line(&mut self, from: Point, to: Point, width: f32, color: Color, style: BorderStyle) {
        if !style.is_visible() || color.is_transparent() || width <= 0.0 {
            return;
        }
        let (dx, dy) = (to.x - from.x, to.y - from.y);
        let length = dx.hypot(dy);
        if length <= 0.0 {
            return;
        }
        // The unit vector across the line.
        let (nx, ny) = (-dy / length, dx / length);
        let path = match style {
            BorderStyle::Dashed | BorderStyle::Dotted => {
                path_of(|p| push_dashes(p, from, to, width, style == BorderStyle::Dotted))
            }
            BorderStyle::Double => {
                let third = width / 3.0;
                let shift = |p: Point, k: f32| Point::new(p.x + nx * third * k, p.y + ny * third * k);
                path_of(|p| {
                    self.push_segment(p, shift(from, -1.0), shift(to, -1.0), third);
                    self.push_segment(p, shift(from, 1.0), shift(to, 1.0), third);
                })
            }
            _ => path_of(|p| self.push_segment(p, from, to, width)),
        };
        self.fill(path, &solid(color), FillRule::Winding);
    }

    /// Adds a line with a thickness to the path. A horizontal or vertical line is moved to device pixels.
    fn push_segment(&self, path: &mut PathBuilder, from: Point, to: Point, thickness: f32) {
        let half = thickness / 2.0;
        if from.y == to.y {
            let rect = Rect::new(from.x.min(to.x), from.y - half, (to.x - from.x).abs(), thickness);
            push_rect(path, &self.snap(rect));
        } else if from.x == to.x {
            let rect = Rect::new(from.x - half, from.y.min(to.y), thickness, (to.y - from.y).abs());
            push_rect(path, &self.snap(rect));
        } else {
            push_quad_line(path, from, to, thickness);
        }
    }

    fn image(&mut self, rect: &Rect, id: ImageId, source: &Rect, radii: &Radii, sampling: Sampling) {
        let Some(image) = (self.images)(id) else { return };
        if rect.is_empty() || image.rgba.len() < image.width as usize * image.height as usize * 4 {
            return;
        }
        let source = source.intersect(&Rect::new(0.0, 0.0, image.width as f32, image.height as f32));
        if source.is_empty() {
            return;
        }
        // Copy only the part that is drawn. Thus the filter does not read the pixels around the part.
        let x0 = source.x.floor() as usize;
        let y0 = source.y.floor() as usize;
        let x1 = (source.right().ceil() as usize).min(image.width as usize);
        let y1 = (source.bottom().ceil() as usize).min(image.height as usize);
        let Some(mut part) = Pixmap::new((x1 - x0) as u32, (y1 - y0) as u32) else { return };
        let row_length = (x1 - x0) * 4;
        for (row, target) in part.data_mut().chunks_exact_mut(row_length).enumerate() {
            let start = ((y0 + row) * image.width as usize + x0) * 4;
            let pixels = image.rgba[start..start + row_length].as_chunks::<4>().0;
            for (out, pixel) in target.as_chunks_mut::<4>().0.iter_mut().zip(pixels) {
                let c = tiny_skia::ColorU8::from_rgba(pixel[0], pixel[1], pixel[2], pixel[3]).premultiply();
                *out = [c.red(), c.green(), c.blue(), c.alpha()];
            }
        }
        let to_rect = Transform::from_translate(x0 as f32 - source.x, y0 as f32 - source.y)
            .post_scale(rect.width / source.width, rect.height / source.height)
            .post_translate(rect.x, rect.y);
        let quality = match sampling {
            Sampling::Nearest => FilterQuality::Nearest,
            Sampling::Smooth => FilterQuality::Bilinear,
        };
        let shader = Pattern::new(part.as_ref(), SpreadMode::Pad, quality, 1.0, to_rect);
        let paint = Paint { shader, anti_alias: true, ..Paint::default() };
        self.fill(path_of(|p| push_rounded(p, rect, radii)), &paint, FillRule::Winding);
    }
}

/// The box of the pixels of a rectangle after a transform, with a margin, inside a picture of `width` by
/// `height` pixels: x0, y0, x1, y1. `None` if no pixel is in it.
fn device_box(rect: &Rect, transform: Transform, margin: f32, width: u32, height: u32) -> Option<(u32, u32, u32, u32)> {
    let corners = [(rect.x, rect.y), (rect.right(), rect.y), (rect.x, rect.bottom()), (rect.right(), rect.bottom())];
    let (mut lo_x, mut lo_y, mut hi_x, mut hi_y) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for (x, y) in corners {
        let mut p = tiny_skia::Point::from_xy(x, y);
        transform.map_point(&mut p);
        (lo_x, lo_y, hi_x, hi_y) = (lo_x.min(p.x), lo_y.min(p.y), hi_x.max(p.x), hi_y.max(p.y));
    }
    let clamp = |v: f32, max: u32| if v.is_finite() { v.clamp(0.0, max as f32) as u32 } else { 0 };
    let (x0, y0) = (clamp((lo_x - margin).floor(), width), clamp((lo_y - margin).floor(), height));
    let (x1, y1) = (clamp((hi_x + margin).ceil(), width), clamp((hi_y + margin).ceil(), height));
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1, y1))
}

/// The part that contains two parts.
fn union(a: Option<(u32, u32, u32, u32)>, b: Option<(u32, u32, u32, u32)>) -> Option<(u32, u32, u32, u32)> {
    let (Some(p), Some(q)) = (a, b) else { return a.or(b) };
    Some((p.0.min(q.0), p.1.min(q.1), p.2.max(q.2), p.3.max(q.3)))
}

/// A copy of the pixels x0..x1 by y0..y1 of a picture.
fn copy_part(from: &Pixmap, x0: u32, y0: u32, x1: u32, y1: u32) -> Option<Pixmap> {
    let mut part = Pixmap::new(x1 - x0, y1 - y0)?;
    let (stride, row) = (from.width() as usize * 4, (x1 - x0) as usize * 4);
    for (y, target) in (y0..y1).zip(part.data_mut().chunks_exact_mut(row)) {
        let start = y as usize * stride + x0 as usize * 4;
        target.copy_from_slice(&from.data()[start..start + row]);
    }
    Some(part)
}

/// The matrix from the coordinates of the items to the pixels of a part of a layer that starts at (`x0`, `y0`).
fn matrix_at(t: Transform, x0: u32, y0: u32) -> [f32; 6] {
    [t.sx, t.ky, t.kx, t.sy, t.tx - x0 as f32, t.ty - y0 as f32]
}

/// Applies filters to a layer: only to the part with pixels that are not transparent, and the reach of the
/// filters around it. A filter function does not change a transparent pixel by itself.
fn filter_layer(layer: &mut Pixmap, filters: &[Filter], transform: Transform) {
    let (width, height) = (layer.width() as usize, layer.height() as usize);
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for (y, row) in layer.data().chunks_exact(width * 4).enumerate() {
        for (x, p) in row.as_chunks::<4>().0.iter().enumerate() {
            if p[3] != 0 {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    let linear = [transform.sx, transform.ky, transform.kx, transform.sy];
    let reach = gloria::filter::reach(filters, linear);
    if x0 >= x1 {
        if reach < gloria::filter::EVERYWHERE {
            return;
        }
        // An SVG filter can draw in a group without a pixel.
        (x0, y0) = (0, 0);
    }
    let reach = reach as usize;
    let (x0, y0) = (x0.saturating_sub(reach) as u32, y0.saturating_sub(reach) as u32);
    let (x1, y1) = ((x1 + reach).min(width) as u32, (y1 + reach).min(height) as u32);
    let Some(mut part) = copy_part(layer, x0, y0, x1, y1) else { return };
    let (w, h) = (part.width() as usize, part.height() as usize);
    if !gloria::filter::apply(filters, part.data_mut(), w, h, true, matrix_at(transform, x0, y0), Edge::Transparent) {
        return;
    }
    let row = w * 4;
    for (y, source) in (y0 as usize..y1 as usize).zip(part.data().chunks_exact(row)) {
        let start = (y * width + x0 as usize) * 4;
        layer.data_mut()[start..start + row].copy_from_slice(source);
    }
}

fn skia_blend(mode: BlendMode) -> tiny_skia::BlendMode {
    use tiny_skia::BlendMode as B;
    match mode {
        BlendMode::Normal => B::SourceOver,
        BlendMode::Multiply => B::Multiply,
        BlendMode::Screen => B::Screen,
        BlendMode::Overlay => B::Overlay,
        BlendMode::Darken => B::Darken,
        BlendMode::Lighten => B::Lighten,
        BlendMode::ColorDodge => B::ColorDodge,
        BlendMode::ColorBurn => B::ColorBurn,
        BlendMode::HardLight => B::HardLight,
        BlendMode::SoftLight => B::SoftLight,
        BlendMode::Difference => B::Difference,
        BlendMode::Exclusion => B::Exclusion,
        BlendMode::Hue => B::Hue,
        BlendMode::Saturation => B::Saturation,
        BlendMode::Color => B::Color,
        BlendMode::Luminosity => B::Luminosity,
        BlendMode::PlusLighter => B::Plus,
    }
}

/// One part of a border side. `from` and `to` are positions across the border: 0 is the outer edge, 1 is the inner edge.
#[derive(Clone, Copy, PartialEq)]
struct Band {
    from: f32,
    to: f32,
    color: Color,
}

/// The colors of the dark sides and of the light sides of `inset`, `outset`, `groove`, and `ridge`: the shades of Chrome.
/// The largest channel of the color changes by 0.33, and the other channels keep their ratio to it.
fn shades(color: Color) -> (Color, Color) {
    let max = |c: Color| f32::from(c.r.max(c.g).max(c.b)) / 255.0;
    let shade = |c: Color, by: f32| {
        let v = max(c);
        if v == 0.0 {
            return Color::rgba(0x54, 0x54, 0x54, c.a);
        }
        let k = (v + by).clamp(0.0, 1.0) / v;
        let part = |x: u8| (f32::from(x) * k).round().min(255.0) as u8;
        Color::rgba(part(c.r), part(c.g), part(c.b), c.a)
    };
    let v = max(color);
    if v < 0.14 {
        // A color that is almost black has no darker shade.
        let dark = shade(color, 0.33);
        (dark, shade(dark, 0.33))
    } else {
        (shade(color, -0.33), if v > 0.92 { color } else { shade(color, 0.33) })
    }
}

/// The parts of one border side. A dashed or dotted side has no bands. `device_width` is in device pixels.
fn bands_of(style: BorderStyle, color: Color, side: usize, device_width: f32) -> Vec<Band> {
    let (dark, light) = shades(color);
    let top_or_left = side == TOP || side == LEFT;
    // The color of a side for `inset`. `outset` has the opposite colors.
    let inset = if top_or_left { dark } else { light };
    let outset = if top_or_left { light } else { dark };
    let full = |color| vec![Band { from: 0.0, to: 1.0, color }];
    let halves = |a, b| vec![Band { from: 0.0, to: 0.5, color: a }, Band { from: 0.5, to: 1.0, color: b }];
    match style {
        BorderStyle::None | BorderStyle::Hidden | BorderStyle::Dashed | BorderStyle::Dotted => Vec::new(),
        BorderStyle::Solid => full(color),
        BorderStyle::Double if device_width < 3.0 => full(color),
        BorderStyle::Double => {
            vec![Band { from: 0.0, to: 1.0 / 3.0, color }, Band { from: 2.0 / 3.0, to: 1.0, color }]
        }
        BorderStyle::Inset => full(inset),
        BorderStyle::Outset => full(outset),
        BorderStyle::Groove if device_width < 2.0 => full(inset),
        BorderStyle::Ridge if device_width < 2.0 => full(outset),
        BorderStyle::Groove => halves(inset, outset),
        BorderStyle::Ridge => halves(outset, inset),
    }
}

fn scaled(e: &Edges, t: f32) -> Edges {
    Edges::new(e.top * t, e.right * t, e.bottom * t, e.left * t)
}

/// Makes each radius larger by `d`. A corner that is not round stays not round.
fn grow_radii(radii: &Radii, d: f32) -> Radii {
    Radii(radii.0.map(|(rx, ry)| if rx > 0.0 && ry > 0.0 { ((rx + d).max(0.0), (ry + d).max(0.0)) } else { (0.0, 0.0) }))
}

/// The color at a position between two stops, with premultiplied alpha.
fn color_between(a: (f32, Color), b: (f32, Color), position: f32) -> Color {
    let t = if b.0 > a.0 { ((position - a.0) / (b.0 - a.0)).clamp(0.0, 1.0) } else { 1.0 };
    let (alpha_a, alpha_b) = (f32::from(a.1.a) / 255.0, f32::from(b.1.a) / 255.0);
    let alpha = alpha_a + (alpha_b - alpha_a) * t;
    if alpha <= 0.0 {
        return Color::TRANSPARENT;
    }
    let channel = |x: u8, y: u8| {
        let v = f32::from(x) * alpha_a * (1.0 - t) + f32::from(y) * alpha_b * t;
        (v / alpha).round().clamp(0.0, 255.0) as u8
    };
    Color::rgba(channel(a.1.r, b.1.r), channel(a.1.g, b.1.g), channel(a.1.b, b.1.b), (alpha * 255.0).round() as u8)
}

/// Removes the part of a list of stops before position 0. The new first stop is at 0 with the color of that place.
fn cut_before_zero(stops: &[(f32, Color)]) -> Vec<(f32, Color)> {
    let Some(next) = stops.iter().position(|s| s.0 > 0.0) else {
        return stops.last().map(|s| vec![(0.0, s.1)]).unwrap_or_default();
    };
    if next == 0 {
        return stops.to_vec();
    }
    let mut out = vec![(0.0, color_between(stops[next - 1], stops[next], 0.0))];
    out.extend_from_slice(&stops[next..]);
    out
}

/// The shaders of tiny-skia mix colors without premultiplied alpha. A gradient of CSS mixes with premultiplied
/// alpha: red to transparent stays red. This function adds stops between two stops with different alpha, so that
/// the result is near the curve of CSS.
/// The part of a list of stops from position 0 to position 1, with a stop at each of the two ends.
fn unit_window(stops: &[(f32, Color)]) -> Vec<(f32, Color)> {
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else { return Vec::new() };
    // The color at 0 is the color after a sharp change at 0. The color at 1 is the color before a sharp change at 1.
    let start = match stops.iter().position(|s| s.0 > 0.0) {
        None => last.1,
        Some(0) => first.1,
        Some(i) => color_between(stops[i - 1], stops[i], 0.0),
    };
    let end = match stops.iter().position(|s| s.0 >= 1.0) {
        None => last.1,
        Some(0) => first.1,
        Some(i) => color_between(stops[i - 1], stops[i], 1.0),
    };
    let mut out = vec![(0.0, start)];
    out.extend(stops.iter().filter(|s| s.0 > 0.0 && s.0 < 1.0));
    out.push((1.0, end));
    out
}

fn premultiplied_steps(stops: &[(f32, Color)]) -> Vec<(f32, Color)> {
    let mut out = Vec::with_capacity(stops.len());
    for (i, stop) in stops.iter().enumerate() {
        if let Some(before) = i.checked_sub(1).map(|k| stops[k]) {
            let same_color = (before.1.r, before.1.g, before.1.b) == (stop.1.r, stop.1.g, stop.1.b);
            if before.1.a != stop.1.a && !same_color && stop.0 > before.0 {
                for k in 1..8 {
                    let position = before.0 + (stop.0 - before.0) * k as f32 / 8.0;
                    out.push((position, color_between(before, *stop, position)));
                }
            }
        }
        out.push(*stop);
    }
    out
}

fn skia_color(c: Color) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(c.r, c.g, c.b, c.a)
}

fn solid(color: Color) -> Paint<'static> {
    Paint { shader: Shader::SolidColor(skia_color(color)), anti_alias: true, ..Paint::default() }
}

fn path_of(build: impl FnOnce(&mut PathBuilder)) -> Option<Path> {
    let mut builder = PathBuilder::new();
    build(&mut builder);
    builder.finish()
}

fn push_polygon(path: &mut PathBuilder, points: &[(f32, f32)]) {
    for (i, (x, y)) in points.iter().enumerate() {
        if i == 0 {
            path.move_to(*x, *y);
        } else {
            path.line_to(*x, *y);
        }
    }
    path.close();
}

fn push_rect(path: &mut PathBuilder, r: &Rect) {
    if !r.is_empty() {
        push_polygon(path, &[(r.x, r.y), (r.right(), r.y), (r.right(), r.bottom()), (r.x, r.bottom())]);
    }
}

/// The radii of the corners of a rectangle. Radii that are too large for the rectangle are made smaller, as in CSS.
/// A corner that has one radius of zero is not round.
fn fit_radii(r: &Rect, radii: &Radii) -> [(f32, f32); 4] {
    let mut c = radii.0.map(|(rx, ry)| if rx > 0.0 && ry > 0.0 { (rx, ry) } else { (0.0, 0.0) });
    let fit = |length: f32, sum: f32| if sum > length { length / sum } else { 1.0 };
    let factor = fit(r.width, c[0].0 + c[1].0)
        .min(fit(r.width, c[3].0 + c[2].0))
        .min(fit(r.height, c[0].1 + c[3].1))
        .min(fit(r.height, c[1].1 + c[2].1));
    for corner in &mut c {
        *corner = (corner.0 * factor, corner.1 * factor);
    }
    c
}

/// Adds a rectangle with round corners. The direction is clockwise. Radii that are too large are made smaller, as in CSS.
fn push_rounded(path: &mut PathBuilder, r: &Rect, radii: &Radii) {
    if r.is_empty() {
        return;
    }
    let c = fit_radii(r, radii);
    if c.iter().all(|corner| corner.0 == 0.0) {
        push_rect(path, r);
        return;
    }
    // The distance of the control points of a quarter of an ellipse, as a part of the radius.
    const K: f32 = 0.552_284_8;
    let (x0, y0, x1, y1) = (r.x, r.y, r.right(), r.bottom());
    let [tl, tr, br, bl] = c;
    path.move_to(x0 + tl.0, y0);
    path.line_to(x1 - tr.0, y0);
    path.cubic_to(x1 - tr.0 + K * tr.0, y0, x1, y0 + tr.1 - K * tr.1, x1, y0 + tr.1);
    path.line_to(x1, y1 - br.1);
    path.cubic_to(x1, y1 - br.1 + K * br.1, x1 - br.0 + K * br.0, y1, x1 - br.0, y1);
    path.line_to(x0 + bl.0, y1);
    path.cubic_to(x0 + bl.0 - K * bl.0, y1, x0, y1 - bl.1 + K * bl.1, x0, y1 - bl.1);
    path.line_to(x0, y0 + tl.1);
    path.cubic_to(x0, y0 + tl.1 - K * tl.1, x0 + tl.0 - K * tl.0, y0, x0 + tl.0, y0);
    path.close();
}

/// Adds the part of one side between two rectangles: `a` is outside, `b` is inside. The corners are mitred.
fn push_side(path: &mut PathBuilder, a: &Rect, b: &Rect, side: usize) {
    let corners = |r: &Rect| [(r.x, r.y), (r.right(), r.y), (r.right(), r.bottom()), (r.x, r.bottom())];
    let (a, b) = (corners(a), corners(b));
    let (first, second) = (side, (side + 1) % 4);
    push_polygon(path, &[a[first], a[second], b[second], b[first]]);
}

/// Adds the area of one side of a border that has round corners. The areas of the four sides do not overlap.
///
/// The line from an outer corner to the inner corner divides two sides. At a round corner the border is also
/// on the inner side of the inner corner. Thus the line continues to the edge of the box of the corner radii.
fn push_wedge(path: &mut PathBuilder, outer: &Rect, inner: &Rect, radii: &Radii, side: usize) {
    let corners = |r: &Rect| [(r.x, r.y), (r.right(), r.y), (r.right(), r.bottom()), (r.x, r.bottom())];
    let (a, b) = (corners(outer), corners(inner));
    let fitted = fit_radii(outer, radii);
    // The points of one corner that are inside the border: the end of the dividing line, then the corner of the box
    // of the radii if the line continues to that box.
    let inside = |c: usize| -> Vec<(f32, f32)> {
        let (dx, dy) = (b[c].0 - a[c].0, b[c].1 - a[c].1);
        let (rx, ry) = fitted[c];
        let exit = |d: f32, r: f32| if d.abs() > 0.0 { r / d.abs() } else { f32::INFINITY };
        let t = exit(dx, rx).min(exit(dy, ry));
        if !t.is_finite() || t <= 1.0 {
            return vec![b[c]];
        }
        let sign = [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)][c];
        vec![(a[c].0 + dx * t, a[c].1 + dy * t), (a[c].0 + sign.0 * rx, a[c].1 + sign.1 * ry)]
    };
    let (first, second) = (side, (side + 1) % 4);
    let mut points = vec![a[first], a[second]];
    points.extend(inside(second));
    points.extend(inside(first).into_iter().rev());
    push_polygon(path, &points);
}

/// Adds a line with a thickness and square ends.
fn push_quad_line(path: &mut PathBuilder, from: Point, to: Point, thickness: f32) {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let length = dx.hypot(dy);
    if length <= 0.0 {
        return;
    }
    let (nx, ny) = (-dy / length * thickness / 2.0, dx / length * thickness / 2.0);
    push_polygon(
        path,
        &[(from.x - nx, from.y - ny), (to.x - nx, to.y - ny), (to.x + nx, to.y + ny), (from.x + nx, from.y + ny)],
    );
}

/// Adds dashes or dots along a line. The first and the last dash touch the ends of the line.
fn push_dashes(path: &mut PathBuilder, from: Point, to: Point, thickness: f32, dotted: bool) {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let length = dx.hypot(dy);
    if length <= 0.0 || thickness <= 0.0 {
        return;
    }
    let at = |d: f32| Point::new(from.x + dx * d / length, from.y + dy * d / length);
    // The length of one mark and the gap that is the target.
    let (mark, gap) = if dotted { (thickness, thickness) } else { (thickness * 2.0, thickness) };
    let count = (((length + gap) / (mark + gap)).round() as usize).max(1);
    if count == 1 {
        if dotted {
            let center = at(length / 2.0);
            path.push_circle(center.x, center.y, thickness / 2.0);
        } else {
            push_quad_line(path, from, to, thickness);
        }
        return;
    }
    let step = (length - mark) / (count - 1) as f32;
    for i in 0..count {
        let start = step * i as f32;
        if dotted {
            let center = at(start + mark / 2.0);
            path.push_circle(center.x, center.y, thickness / 2.0);
        } else {
            push_quad_line(path, at(start), at(start + mark), thickness);
        }
    }
}

/// The sizes of three box filters that together are near a Gaussian filter with this standard deviation.
/// Each size is an odd number of pixels.
fn box_sizes(sigma: f32) -> [usize; 3] {
    let ideal = (12.0 * sigma * sigma / 3.0 + 1.0).sqrt();
    let mut low = ideal.floor() as i64;
    if low % 2 == 0 {
        low -= 1;
    }
    let low = low.max(1);
    let low_f = low as f32;
    let count = ((12.0 * sigma * sigma - 3.0 * low_f * low_f - 12.0 * low_f - 9.0) / (-4.0 * low_f - 4.0)).round();
    let mut sizes = [0usize; 3];
    for (i, size) in sizes.iter_mut().enumerate() {
        *size = if (i as f32) < count { low as usize } else { low as usize + 2 };
    }
    sizes
}

/// One pass of a box filter with `2 * radius + 1` pixels, along the rows or along the columns.
/// The pixels outside of the picture are zero.
fn box_pass(source: &[f32], target: &mut [f32], width: usize, height: usize, radius: usize, horizontal: bool) {
    let (lines, length) = if horizontal { (height, width) } else { (width, height) };
    let index = |line: usize, i: usize| if horizontal { line * width + i } else { i * width + line };
    let norm = 1.0 / (2 * radius + 1) as f32;
    for line in 0..lines {
        let mut sum: f32 = (0..=radius.min(length - 1)).map(|i| source[index(line, i)]).sum();
        for i in 0..length {
            target[index(line, i)] = sum * norm;
            if i + radius + 1 < length {
                sum += source[index(line, i + radius + 1)];
            }
            if i >= radius {
                sum -= source[index(line, i - radius)];
            }
        }
    }
}
