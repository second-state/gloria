//! Draws the tree of an SVG document to pixels.
//!
//! The renderer walks the tree with recursion. Each recursive function checks the stack (`crate::guard`), and
//! the counters of `Renderer` limit the work: a document cannot make the renderer run without an end.

use super::path::{self, Seg, Sub};
use super::filter::{Space, SvgFilter};
use super::raster::{add_polygon, Edge, Gradient, GradientKind, Layer, Mask, Paint, Spread, Texture};
use super::stroke::{stroke, Cap, Join, StrokeStyle};
use super::style::{parse_len, parse_transform, Len, PaintSpec, Part, Spec, TransformSpec};
use super::text::TextState;
use super::{parse_view_box, Document, Env, Fonts, Node, Shared, Tf};
use crate::canvas::paint::Op;
use crate::geom::{Color, Point};
use crate::host::TextHost;
use crate::matrix::Matrix4;
use crate::paint::{Filter, Image, ImageId};
use crate::css::values::LP;
use crate::style::{FilterFn, PointerEvents, TransformOp};
use std::rc::Rc;

/// The largest number of elements that one drawing visits. An element that `use` shows counts each time.
const MAX_VISITS: u32 = 200_000;
/// The largest number of points of the lines of all shapes of one drawing.
const MAX_POINTS: usize = 4_000_000;
/// The largest number of segments of one path.
pub(super) const MAX_SEGMENTS: usize = 500_000;
/// The largest number of steps for one drawing: one side on one scan line, two pixels of one color, or two bytes of an
/// attribute that the drawing reads are about one step. A drawing with all steps needs a few seconds at most.
pub(super) const MAX_WORK: u64 = 400_000_000;
/// The largest number of references (`use`, a clip path, a mask, a pattern, a marker, a filter) that are open at one time.
pub(super) const MAX_REFERENCES: usize = 24;
/// The largest number of pixels of all layers at one time. A group with opacity, a clip path, or a mask is one
/// layer, and the tile of a pattern is one.
const MAX_LAYER_PIXELS: usize = 8 * super::MAX_PIXELS;
/// The largest number of layers at one time.
const MAX_LAYERS: usize = 64;
const MAX_STOPS: usize = 256;
/// The index of the HTML element that uses a `filter`, a `mask`, or a `clipPath` element. It is not in the tree.
const USER: u32 = u32::MAX;
/// The largest number of `href` steps from a gradient to the gradient that has its stops.
pub(super) const MAX_HREF: usize = 8;

/// The inherited properties of an element.
#[derive(Clone)]
pub(super) struct State {
    pub(super) fill: PaintSpec,
    pub(super) stroke: PaintSpec,
    pub(super) color: Color,
    fill_opacity: f32,
    stroke_opacity: f32,
    stroke_width: Len,
    cap: Cap,
    join: Join,
    miter_limit: f32,
    dashes: Shared<Len>,
    dash_offset: Len,
    pub(super) fill_rule: bool,
    clip_rule: bool,
    pub(super) visible: bool,
    pub(super) font_size: f32,
    pub(super) text: Rc<TextState>,
    /// The ids of the markers. An empty id: no marker.
    pub(super) markers: [Rc<str>; 3],
    order: [Part; 3],
    pub(super) pointer: PointerEvents,
    crisp: bool,
}

impl State {
    /// The properties at the root of a document, before the properties of the root element.
    pub(super) fn initial(doc: &Document) -> State {
        State {
            fill: PaintSpec::Color(Color::BLACK),
            stroke: PaintSpec::None,
            color: doc.color,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            stroke_width: Len::Px(1.0),
            cap: Cap::Butt,
            join: Join::Miter,
            miter_limit: 4.0,
            dashes: Rc::from([]),
            dash_offset: Len::Px(0.0),
            fill_rule: false,
            clip_rule: false,
            visible: true,
            font_size: doc.font_size,
            text: Rc::new(TextState::initial()),
            markers: [Rc::from(""), Rc::from(""), Rc::from("")],
            order: [Part::Fill, Part::Stroke, Part::Markers],
            pointer: PointerEvents::Auto,
            crisp: false,
        }
    }

    pub(super) fn stroke_width(&self, vp: Viewport) -> f32 {
        self.stroke_width.resolve(vp.diagonal(), self.font_size)
    }

    /// The style of the strokes of an element in user units.
    pub(super) fn stroke_style(&self, vp: Viewport) -> StrokeStyle {
        StrokeStyle {
            width: self.stroke_width(vp),
            cap: self.cap,
            join: self.join,
            miter_limit: self.miter_limit,
            dashes: self.dashes.iter().map(|d| d.resolve(vp.diagonal(), self.font_size)).collect(),
            dash_offset: self.dash_offset.resolve(vp.diagonal(), self.font_size),
        }
    }

    pub(super) fn with(&self, spec: &Spec) -> State {
        let font_size = spec.font_size.map_or(self.font_size, |l| l.resolve(self.font_size, self.font_size));
        State {
            fill: spec.fill.clone().unwrap_or_else(|| self.fill.clone()),
            stroke: spec.stroke.clone().unwrap_or_else(|| self.stroke.clone()),
            color: spec.color.unwrap_or(self.color),
            fill_opacity: spec.fill_opacity.unwrap_or(self.fill_opacity),
            stroke_opacity: spec.stroke_opacity.unwrap_or(self.stroke_opacity),
            stroke_width: spec.stroke_width.unwrap_or(self.stroke_width),
            cap: spec.cap.unwrap_or(self.cap),
            join: spec.join.unwrap_or(self.join),
            miter_limit: spec.miter_limit.unwrap_or(self.miter_limit),
            dashes: spec.dashes.clone().unwrap_or_else(|| self.dashes.clone()),
            dash_offset: spec.dash_offset.unwrap_or(self.dash_offset),
            fill_rule: spec.fill_rule.unwrap_or(self.fill_rule),
            clip_rule: spec.clip_rule.unwrap_or(self.clip_rule),
            visible: spec.visible.unwrap_or(self.visible),
            font_size,
            text: spec.text.as_ref().map_or_else(|| self.text.clone(), |t| Rc::new(self.text.with(t, font_size))),
            markers: std::array::from_fn(|i| spec.markers[i].clone().unwrap_or_else(|| self.markers[i].clone())),
            order: spec.paint_order.unwrap_or(self.order),
            pointer: spec.pointer.unwrap_or(self.pointer),
            crisp: spec.crisp.unwrap_or(self.crisp),
        }
    }
}

/// The size of the viewport that percentages of an element use.
#[derive(Clone, Copy)]
pub(super) struct Viewport {
    pub(super) w: f32,
    pub(super) h: f32,
}

impl Viewport {
    /// The base of a percentage that is not a width and not a height.
    pub(super) fn diagonal(&self) -> f32 {
        ((self.w * self.w + self.h * self.h) / 2.0).sqrt()
    }
}

/// The size that a `use` element gives to the `svg` or `symbol` element that it shows.
pub(super) type UseSize = (Option<Len>, Option<Len>);

pub(super) struct Renderer<'a> {
    pub(super) doc: &'a Document,
    fonts: Fonts<'a>,
    pub(super) images: &'a dyn Fn(ImageId) -> Option<Rc<Image>>,
    pub(super) languages: &'a str,
    /// The layers of the buffer of now. A pattern has a buffer of its own.
    pub(super) layers: Vec<Layer>,
    /// The size of the buffer in pixels.
    pub(super) size: (usize, usize),
    /// The number of pixels of all layers, also of the ones of the buffers that wait.
    pub(super) held: usize,
    /// The size of the outermost viewport in CSS pixels.
    pub(super) outer: Viewport,
    /// The transform from CSS pixels to the pixels of the image.
    scale: Tf,
    pub(super) visits: u32,
    pub(super) points: usize,
    /// The number of characters that the drawing can still lay out.
    pub(super) chars: usize,
    pub(super) work: u64,
    /// The link around the shape that the hit test found, also in the copy of a `use` element.
    pub(super) link: Option<u32>,
    /// True if a bounding box has the strokes of the shapes.
    pub(super) strokes: bool,
    /// The targets of the references that are open. A target that is in the list is not opened again, so a
    /// reference cycle ends.
    pub(super) open: Vec<u32>,
    /// The number of SVG files around the document of now.
    pub(super) files: usize,
    /// The inherited properties at the root, before the properties of the root element.
    pub(super) base: State,
    /// The box of the HTML element `USER`.
    user: Option<[f32; 4]>,
}

/// The lines of a shape that the renderer fills and strokes.
struct Lines {
    subs: Vec<Sub>,
    tolerance: f32,
    /// The bounding box for a paint server: x, y, width, height.
    bounds: [f32; 4],
    even_odd: bool,
    /// True if the transform does not change the width of the stroke.
    fixed_stroke: bool,
    /// True if the sides are not soft (`shape-rendering`).
    crisp: bool,
}

/// A renderer for an image of `w` by `h` pixels. `tf` moves CSS pixels to the pixels of the image.
pub(super) fn renderer<'a>(doc: &'a Document, env: Env<'a>, (w, h): (usize, usize), outer: Viewport, tf: Tf) -> Renderer<'a> {
    Renderer {
        doc,
        fonts: env.fonts,
        images: env.images,
        languages: env.languages,
        layers: vec![Layer::new(w, h)],
        size: (w, h),
        held: w * h,
        outer,
        scale: tf,
        visits: MAX_VISITS,
        points: MAX_POINTS,
        chars: super::text::MAX_CHARS,
        work: MAX_WORK,
        link: None,
        strokes: false,
        open: Vec::new(),
        files: 0,
        base: State::initial(doc),
        user: None,
    }
}

impl Renderer<'_> {
    /// The work of the geometry code in steps of a task: the elements, the characters, and the points that it read.
    pub(super) fn steps(&self) -> u64 {
        let used = |n: usize, max: usize| (max - n) as u64;
        u64::from(MAX_VISITS - self.visits) * 16 + used(self.chars, super::text::MAX_CHARS) * 8 + used(self.points, MAX_POINTS) + (MAX_WORK - self.work) / 4
    }

    /// The work of a drawing: the steps, the characters, and the points.
    fn spent(&self) -> u64 {
        (MAX_WORK - self.work) + (super::text::MAX_CHARS - self.chars) as u64 * 1000 + (MAX_POINTS - self.points) as u64 * 8
    }

    /// Takes steps from the work that is left.
    pub(super) fn spend(&mut self, steps: usize) {
        self.work = self.work.saturating_sub(steps as u64);
    }

    /// Counts one read of an element. Each place that reads the attributes or the children of an element calls it or
    /// `visit`: an attribute can have megabytes of text, and a reference reads it again.
    pub(super) fn read(&mut self, id: u32) {
        self.spend(self.doc.costs[id as usize] as usize);
    }

    /// Counts one use of an element. `false`: the drawing used all of its work.
    pub(super) fn visit(&mut self, id: u32) -> bool {
        if self.visits == 0 {
            return false;
        }
        self.visits -= 1;
        self.read(id);
        self.work > 0
    }
}

pub fn render<'a>(doc: &'a Document, env: Env<'a>, width: f32, height: f32, px_width: u32, px_height: u32) -> (Image, u64) {
    let (w, h) = (px_width.clamp(1, super::MAX_SIDE) as usize, px_height.clamp(1, super::MAX_SIDE) as usize);
    let empty = |w: usize, h: usize| Image { width: w as u32, height: h as u32, rgba: vec![0; w * h * 4] };
    if w * h > super::MAX_PIXELS || !(width > 0.0 && height > 0.0) {
        return (empty(1, 1), 0);
    }
    let tf = Tf::scale(w as f32 / width, h as f32 / height);
    let mut r = renderer(doc, env, (w, h), Viewport { w: width, h: height }, tf);
    r.file(tf);
    let image = match r.layers.pop() {
        Some(layer) => Image { width: w as u32, height: h as u32, rgba: layer.into_rgba() },
        None => empty(w, h),
    };
    (image, r.spent())
}

/// `Document::filter`.
pub(super) fn filter<'a>(doc: &'a Document, env: Env<'a>, w: f32, h: f32) -> Option<SvgFilter> {
    let mut r = renderer(doc, env, (1, 1), Viewport { w, h }, Tf::IDENTITY);
    r.user = Some([0.0, 0.0, w, h]);
    let state = r.base.clone();
    r.graph(0, USER, &state, r.outer, (1.0, 1.0))
}

/// `Document::cover`.
pub(super) fn cover<'a>(doc: &'a Document, env: Env<'a>, [bw, bh]: [f32; 2], part: [f32; 4], alpha: Option<bool>, w: u32, h: u32) -> (Image, u64) {
    let (pw, ph) = (w as usize, h as usize);
    let tf = Tf::scale(w as f32 / part[2], h as f32 / part[3]).then(&Tf::translate(-part[0], -part[1]));
    let mut r = renderer(doc, env, (pw, ph), Viewport { w: bw, h: bh }, tf);
    r.user = Some([0.0, 0.0, bw, bh]);
    let state = r.base.clone();
    let vp = r.outer;
    let mask = match &*doc.tree.nodes[0].name {
        "clipPath" => r.clip_mask(0, USER, tf, &state, vp),
        _ => r.mask_mask(0, USER, tf, &state, vp, alpha),
    };
    let mut rgba = vec![0; pw * ph * 4];
    if let Some(mask) = mask {
        rgba.as_chunks_mut::<4>().0.iter_mut().zip(&mask.a).for_each(|(p, a)| *p = [255, 255, 255, *a]);
    }
    (Image { width: w, height: h, rgba }, r.spent())
}

/// The transform of a view box into a rectangle (x, y, width, height), and the size of the viewport for the
/// content. Without a view box, the transform moves the origin to the rectangle.
pub(super) fn fit(view_box: Option<[f32; 4]>, aspect: Option<&str>, [x, y, w, h]: [f32; 4]) -> (Tf, Viewport) {
    let Some([bx, by, bw, bh]) = view_box else { return (Tf::translate(x, y), Viewport { w, h }) };
    let (align, slice) = parse_aspect(aspect);
    let (mut sx, mut sy) = (w / bw, h / bh);
    let (ax, ay) = align.unwrap_or((0.0, 0.0));
    if align.is_some() {
        let s = if slice { sx.max(sy) } else { sx.min(sy) };
        (sx, sy) = (s, s);
    }
    (Tf { a: sx, b: 0.0, c: 0.0, d: sy, e: x + (w - bw * sx) * ax - bx * sx, f: y + (h - bh * sy) * ay - by * sy }, Viewport { w: bw, h: bh })
}

/// Reads `preserveAspectRatio`: the alignment on the two axes (0, 0.5, or 1), or `None` for `none`, and true
/// for `slice`.
fn parse_aspect(text: Option<&str>) -> (Option<(f32, f32)>, bool) {
    let mut words = text.unwrap_or("").split_ascii_whitespace().filter(|w| *w != "defer");
    let align = words.next().unwrap_or("xMidYMid");
    let slice = words.next() == Some("slice");
    let axis = |part: Option<&str>| match part {
        Some("Min") => Some(0.0),
        Some("Mid") => Some(0.5),
        Some("Max") => Some(1.0),
        _ => None,
    };
    if align == "none" {
        return (None, slice);
    }
    match (axis(align.get(1..4)), axis(align.get(5..8))) {
        (Some(x), Some(y)) if align.len() == 8 => (Some((x, y)), slice),
        _ => (Some((0.5, 0.5)), false),
    }
}

impl<'a> Renderer<'a> {
    /// The text interface of the host, with the web fonts of the page only for the text of an `svg` element.
    pub(super) fn host(&mut self) -> &mut dyn TextHost {
        let file = self.doc.image;
        match &mut self.fonts {
            Fonts::Host(host) => &mut **host,
            Fonts::Page(page) => {
                if file {
                    page.plain()
                } else {
                    page.as_mut()
                }
            }
        }
    }

    /// A new transparent layer. `None`: the layers need too much memory. `release` ends it.
    pub(super) fn new_layer(&mut self, w: usize, h: usize) -> Option<Layer> {
        if self.held + w * h > MAX_LAYER_PIXELS || self.layers.len() >= MAX_LAYERS {
            return None;
        }
        self.held += w * h;
        self.work = self.work.saturating_sub((w * h) as u64 / 64);
        Some(Layer::new(w, h))
    }

    /// A new mask for the buffer of now. It counts in `held` while its maker fills it.
    fn new_mask(&mut self) -> Option<Mask> {
        let (w, h) = self.size;
        if self.held + w * h / 4 > MAX_LAYER_PIXELS {
            return None;
        }
        self.held += w * h / 4;
        self.spend(w * h / 64);
        Some(Mask::new(w, h))
    }

    /// Runs `draw` with a new layer on top, and takes the layer away. `None`: there is no room for it.
    pub(super) fn layered(&mut self, draw: impl FnOnce(&mut Self)) -> Option<Layer> {
        let layer = self.new_layer(self.size.0, self.size.1)?;
        self.layers.push(layer);
        draw(self);
        self.held -= self.size.0 * self.size.1;
        self.layers.pop()
    }

    fn put(&mut self, top: &Layer, opacity: f32, mask: Option<&Mask>, mode: Option<Op>) {
        if let Some(below) = self.layers.last_mut() {
            below.composite(top, opacity, mask, mode, &mut self.work);
        }
    }

    /// Runs `draw`, and shows its result only in a rectangle.
    pub(super) fn clipped(&mut self, tf: Tf, [x, y, w, h]: [f32; 4], draw: impl FnOnce(&mut Self)) {
        if self.covers_buffer(&tf, x, y, w, h) {
            return draw(self);
        }
        let Some(top) = self.layered(draw) else { return };
        let mut mask = Mask::new(self.size.0, self.size.1);
        let mut edges = Vec::new();
        add_polygon(&mut edges, &[(x, y), (x + w, y), (x + w, y + h), (x, y + h)], &tf);
        mask.add(&mut edges, false, &mut self.work);
        self.put(&top, 1.0, Some(&mask), None);
    }

    /// Draws the children of an element that makes a viewport at the rectangle `area` of the coordinates of `tf`.
    /// `fit` is the transform of the content into these coordinates.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn frame(&mut self, children: &[u32], tf: Tf, fit: Tf, area: [f32; 4], clips: bool, st: &State, vp: Viewport) {
        let inner = tf.then(&fit);
        let draw = |r: &mut Self| {
            for &child in children {
                r.node(child, inner, st, vp, None, false);
            }
        };
        if clips {
            self.clipped(tf, area, draw);
        } else {
            draw(self);
        }
    }

    fn nodes(&self) -> &[Node] {
        &self.doc.tree.nodes
    }

    pub(super) fn len(&self, n: &Node, name: &str, base: f32, st: &State) -> Option<f32> {
        // The last declaration has the value.
        let len = match n.spec.geometry.iter().rev().find(|(property, _)| *property == name) {
            Some((_, len)) => *len,
            None => parse_len(n.attr(name)?),
        };
        Some(len?.resolve(base, st.font_size))
    }

    /// The inherited properties of an element as its place in the document gives them. The content of a
    /// `clipPath` or a `mask` element inherits from that element, not from the element that uses it.
    pub(super) fn inherited(&mut self, id: u32) -> State {
        let mut chain = vec![id];
        while let Some(&parent) = chain.last().and_then(|n| self.doc.parents.get(*n as usize)).filter(|p| **p != u32::MAX) {
            chain.push(parent);
        }
        self.spend(64 * chain.len());
        chain.iter().rev().fold(self.base.clone(), |st, &n| st.with(&self.nodes()[n as usize].spec))
    }

    /// The target of a reference by id, if it is an element with this name.
    pub(super) fn target(&self, id: &str, name: &str) -> Option<u32> {
        let node = *self.doc.ids.get(id)?;
        (&*self.nodes()[node as usize].name == name).then_some(node)
    }

    /// True if the renderer draws an element at all. `size`: a `use` element shows it.
    pub(super) fn shows(&self, n: &Node, size: Option<UseSize>) -> bool {
        let shown = match &*n.name {
            "svg" | "g" | "a" | "switch" | "use" | "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" | "text" | "image" => true,
            // A `symbol` shows only as the target of a `use` element.
            "symbol" => size.is_some(),
            _ => false,
        };
        shown && n.spec.hidden != Some(true) && self.permitted(n)
    }

    /// The transform of an element: the attribute, or the properties of CSS. `parent` and `vp` are the ones of the
    /// element around it.
    pub(super) fn transform_of(&mut self, id: u32, parent: &State, vp: Viewport) -> Tf {
        let n = &self.doc.tree.nodes[id as usize];
        let attribute = || n.attr("transform").map_or(Tf::IDENTITY, parse_transform);
        match &n.spec.transform {
            None => attribute(),
            Some(css) => self.css_transform(id, css, attribute, parent, vp),
        }
    }

    #[inline(never)]
    fn css_transform(&mut self, id: u32, css: &TransformSpec, attribute: impl Fn() -> Tf, parent: &State, vp: Viewport) -> Tf {
        let [x, y, w, h] = match css.fill_box {
            Some(true) => {
                let st = parent.with(&self.doc.tree.nodes[id as usize].spec);
                self.bounds(id, Tf::IDENTITY, &st, vp).unwrap_or_default()
            }
            _ => [0.0, 0.0, vp.w, vp.h],
        };
        let matrix = |list: &[TransformOp<LP>]| {
            // The picture is flat: the depth of a function of three dimensions has no effect.
            let m = Matrix4::of_list(list, (w, h)).0.map(|v| v as f32);
            Tf { a: m[0], b: m[1], c: m[4], d: m[5], e: m[12], f: m[13] }
        };
        let mut own = css.list.as_ref().map_or_else(attribute, |list| matrix(list));
        let point = |p: &[LP; 2]| [x + p[0].resolve(w), y + p[1].resolve(h)];
        let [ox, oy] = css.origin.as_ref().map_or([0.0, 0.0], point);
        if let Some(motion) = &css.motion {
            let (px, py, angle) = motion.place;
            let [ax, ay] = motion.anchor.as_ref().map_or([ox, oy], point);
            let (s, c) = angle.to_radians().sin_cos();
            let turn = Tf { a: c, b: s, c: -s, d: c, e: px - ox, f: py - oy };
            own = own.then(&turn).then(&Tf::translate(ox - ax, oy - ay)).then(&matrix(&motion.after));
        }
        Tf::translate(ox, oy).then(&own).then(&Tf::translate(-ox, -oy))
    }

    /// Draws the document from its root. `tf` moves the box of the document to pixels.
    pub(super) fn file(&mut self, tf: Tf) {
        let (doc, state, vp) = (self.doc, self.base.clone(), self.outer);
        if doc.background.a > 0 {
            // The background of the root covers the full box, with no effect of the other properties of the root.
            let mut edges = Vec::new();
            add_polygon(&mut edges, &[(0.0, 0.0), (vp.w, 0.0), (vp.w, vp.h), (0.0, vp.h)], &tf);
            let Color { r, g, b, a } = doc.background;
            if let Some(layer) = self.layers.last_mut() {
                layer.fill(&mut edges, false, &Paint::Solid([r, g, b, a].map(|v| v as f32 / 255.0)), 1.0, &mut self.work);
            }
        }
        // The box of the page has the transform of an `svg` element of a page.
        let own = if doc.image { self.root_transform(vp) } else { Tf::IDENTITY };
        self.node(0, tf.then(&own), &state, vp, None, true);
    }

    /// The transform of the root element of a file. Without CSS, the origin is the middle of the box.
    fn root_transform(&mut self, vp: Viewport) -> Tf {
        let root = &self.doc.tree.nodes[0];
        let Some(text) = root.attr("transform").filter(|_| root.spec.transform.is_none()) else {
            let base = self.base.clone();
            return self.transform_of(0, &base, vp);
        };
        let (x, y) = (vp.w / 2.0, vp.h / 2.0);
        Tf::translate(x, y).then(&parse_transform(text)).then(&Tf::translate(-x, -y))
    }

    /// Draws one element and its descendants. `tf` moves the coordinates of the parent to pixels.
    pub(super) fn node(&mut self, id: u32, tf: Tf, parent: &State, vp: Viewport, size: Option<UseSize>, root: bool) {
        if crate::guard::stack_low() || !self.visit(id) {
            return;
        }
        let doc = self.doc;
        let n = &doc.tree.nodes[id as usize];
        if !self.shows(n, size) {
            return;
        }
        let st = parent.with(&n.spec);
        // `file` applies the transform of the outermost `svg` element.
        let tf = if root { tf } else { tf.then(&self.transform_of(id, parent, vp)) };
        let opacity = n.spec.opacity.unwrap_or(1.0);
        if opacity <= 0.0 {
            return;
        }
        let clip = n.spec.clip_path.as_deref().and_then(|c| self.target(c, "clipPath"));
        let mask = n.spec.mask.as_deref().and_then(|m| self.target(m, "mask"));
        let filters = n.spec.filter.as_ref().filter(|f| !f.is_empty());
        let alone = n.spec.blend.is_some() || n.spec.isolate == Some(true);
        if opacity >= 1.0 && clip.is_none() && mask.is_none() && !alone {
            match filters {
                Some(filters) => self.filtered(id, tf, &st, vp, size, root, filters),
                None => self.content(id, tf, &st, vp, size, root),
            }
            if n.spec.outline.is_some() {
                self.element_outline(id, tf, &st, vp, size);
            }
            return;
        }
        // A group: the element goes to its own layer, and the layer goes to the layer below with the opacity,
        // the clip path, the mask, and the blend mode.
        let mut shape = None;
        if let Some(clip) = clip {
            match self.clip_mask(clip, id, tf, &st, vp) {
                Some(m) => shape = Some(m),
                None => return,
            }
        }
        if let Some(mask) = mask {
            match (self.mask_mask(mask, id, tf, &st, vp, None), &mut shape) {
                (Some(m), Some(s)) => {
                    s.intersect(&m);
                    self.spend(m.a.len() / 4);
                }
                (Some(m), None) => shape = Some(m),
                (None, _) => return,
            }
        }
        let draw = |r: &mut Self| match filters {
            Some(filters) => r.filtered(id, tf, &st, vp, size, root, filters),
            None => r.content(id, tf, &st, vp, size, root),
        };
        let Some(top) = self.layered(draw) else { return };
        self.put(&top, opacity.min(1.0), shape.as_ref(), n.spec.blend);
        if n.spec.outline.is_some() {
            self.element_outline(id, tf, &st, vp, size);
        }
    }

    /// Draws an element with its filters. The element goes into a buffer with the axes of its user space, the filters
    /// apply to the buffer, and the buffer goes to the layer.
    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    fn filtered(&mut self, id: u32, tf: Tf, st: &State, vp: Viewport, size: Option<UseSize>, root: bool, filters: &[FilterFn<f32>]) {
        let flat = tf.b.abs() < 1e-4 && tf.c.abs() < 1e-4 && tf.a > 0.0 && tf.d > 0.0;
        let (mut sx, mut sy) = if flat { (tf.a, tf.d) } else { (tf.a.hypot(tf.b), tf.c.hypot(tf.d)) };
        let Some(back) = tf.invert().filter(|_| sx > 0.0 && sy > 0.0 && sx.is_finite() && sy.is_finite()) else { return };
        let mut missing = false;
        let list = crate::style::paint_filters(filters, st.color, &mut |url| {
            let target = url.strip_prefix('#').and_then(|id| self.target(id, "filter"));
            missing |= target.is_none();
            let filter = match target {
                Some(target) if self.enter(target) => {
                    let filter = self.graph(target, id, st, vp, (sx, sy));
                    self.open.pop();
                    filter
                }
                _ => None,
            };
            Some(Filter::Svg { filter: Rc::new(filter.unwrap_or_else(SvgFilter::nothing)), origin: Point::default(), zoom: 1.0 })
        });
        // A list that names an element that is not there has no effect.
        let Some(list) = list.filter(|_| !missing) else { return self.content(id, tf, st, vp, size, root) };
        // The part of the user space that can show, with the reach of the filters around it.
        let (bw, bh) = (self.size.0 as f32, self.size.1 as f32);
        let Some([vx, vy, vw, vh]) = box_of([(0.0, 0.0), (bw, 0.0), (0.0, bh), (bw, bh)].map(|(x, y)| back.apply(x, y)).into_iter()) else { return };
        let mut reach = Some(0.0);
        for f in &list {
            let own = match f {
                Filter::Svg { filter, .. } => filter.reach(),
                f => Some(crate::filter::reach(std::slice::from_ref(f), [sx, 0.0, 0.0, sy]) / sx.min(sy)),
            };
            reach = reach.zip(own).map(|(a, b)| a + b);
        }
        let r = reach.unwrap_or(0.0);
        let mut area = [vx - r, vy - r, vx + vw + r, vy + vh + r];
        if let Some(Filter::Svg { filter, .. }) = list.first() {
            let [x, y, w, h] = filter.region();
            let region = [x, y, x + w, y + h];
            let cut = |f: fn(f32, f32) -> f32, g: fn(f32, f32) -> f32| [f(area[0], region[0]), f(area[1], region[1]), g(area[2], region[2]), g(area[3], region[3])];
            area = match reach {
                // Only the filter region shows.
                Some(_) if list.len() == 1 => cut(f32::max, f32::min),
                None if list.len() == 1 => region,
                None => cut(f32::min, f32::max),
                Some(_) => area,
            };
        }
        let [x0, y0, x1, y1] = area;
        if !(x1 > x0 && y1 > y0 && (x1 - x0).is_finite() && (y1 - y0).is_finite()) {
            return;
        }
        // A buffer that is too large has fewer pixels.
        let k = (crate::filter::MAX_PIXELS as f32 * 0.98 / ((x1 - x0) * sx * ((y1 - y0) * sy))).sqrt();
        let k = k.min(super::MAX_SIDE as f32 / ((x1 - x0) * sx).max((y1 - y0) * sy)).min(1.0);
        let flat = flat && k >= 1.0;
        (sx, sy) = (sx * k, sy * k);
        // The buffer of an element without a turn has the pixels of the layer.
        let (left, top) = if flat { ((x0 * sx + tf.e).floor(), (y0 * sy + tf.f).floor()) } else { (0.0, 0.0) };
        let space = if flat { Space { sx, sy, ox: tf.e - left, oy: tf.f - top } } else { Space { sx, sy, ox: -x0 * sx, oy: -y0 * sy } };
        let (w, h) = ((x1 * sx + space.ox).ceil().max(1.0) as usize, (y1 * sy + space.oy).ceil().max(1.0) as usize);
        let inner = Tf { a: sx, b: 0.0, c: 0.0, d: sy, e: space.ox, f: space.oy };
        let Some(layer) = self.off_screen(w, h, |r| r.content(id, inner, st, vp, size, root)) else { return };
        let mut px = layer.px;
        for f in &list {
            let room = MAX_LAYER_PIXELS.saturating_sub(self.held);
            let cost = crate::filter::cost(std::slice::from_ref(f), w * h) / 4;
            if let Filter::Svg { filter, .. } = f {
                match filter.run(px, w, h, space, &mut self.work, room) {
                    Some(out) => px = out,
                    None => return,
                }
            } else if cost < self.work && 8 * w * h <= room {
                self.work -= cost;
                crate::filter::apply(std::slice::from_ref(f), &mut px, w, h, true, [sx, 0.0, 0.0, sy, space.ox, space.oy], crate::filter::Edge::Transparent);
            } else {
                self.work = 0;
                return;
            }
        }
        let Some(below) = self.layers.last_mut() else { return };
        if flat {
            below.place(&px, w, h, left as i64, top as i64, &mut self.work);
            return;
        }
        let Some(texture) = inner.invert().and_then(|user| Texture::new(px, w, h, tf.then(&user), false)) else { return };
        let mut edges = Vec::new();
        add_polygon(&mut edges, &[(x0, y0), (x1, y0), (x1, y1), (x0, y1)], &tf);
        below.fill(&mut edges, false, &Paint::Texture(Box::new(texture)), 1.0, &mut self.work);
    }

    fn content(&mut self, id: u32, tf: Tf, st: &State, vp: Viewport, size: Option<UseSize>, root: bool) {
        let doc = self.doc;
        let n = &doc.tree.nodes[id as usize];
        match &*n.name {
            "svg" | "symbol" => self.viewport(id, tf, st, vp, size, root),
            "g" | "a" => {
                for &child in &n.children {
                    self.node(child, tf, st, vp, None, false);
                }
            }
            "switch" => {
                if let Some(child) = self.switched(id) {
                    self.node(child, tf, st, vp, None, false);
                }
            }
            "image" => self.image(id, tf, st, vp),
            "use" => self.use_element(id, tf, st, vp),
            "text" => self.text(id, tf, st, vp),
            _ => self.shape(id, tf, st, vp),
        }
    }

    /// The child that a `switch` element shows: the first one that the engine can draw and whose conditions permit it.
    pub(super) fn switched(&mut self, id: u32) -> Option<u32> {
        let doc = self.doc;
        let shows = |c: &&u32| {
            self.read(**c);
            let child = &doc.tree.nodes[**c as usize];
            !child.name.contains(':') && !matches!(&*child.name, "foreignObject" | "title" | "desc" | "metadata") && self.permitted(child)
        };
        doc.tree.nodes[id as usize].children.iter().find(shows).copied()
    }

    /// The viewport that an `svg` element, or a `symbol` element of a `use` element, makes: the transform of its
    /// content, its rectangle, and the size for the percentages in it. `None`: it has no area.
    pub(super) fn viewport_of(&self, n: &Node, st: &State, vp: Viewport, size: Option<UseSize>, root: bool) -> Option<(Tf, [f32; 4], Viewport)> {
        let doc = self.doc;
        let symbol = &*n.name == "symbol";
        let own = |name: &str, base: f32| self.len(n, name, base, st).filter(|_| !symbol);
        let from_use = |len: Option<Len>, base: f32| len.map(|l| l.resolve(base, st.font_size));
        let (x, y, w, h) = if root {
            (0.0, 0.0, self.outer.w, self.outer.h)
        } else {
            let (use_w, use_h) = size.unwrap_or((None, None));
            let w = from_use(use_w, vp.w).or(own("width", vp.w)).unwrap_or(vp.w);
            let h = from_use(use_h, vp.h).or(own("height", vp.h)).unwrap_or(vp.h);
            (own("x", vp.w).unwrap_or(0.0), own("y", vp.h).unwrap_or(0.0), w, h)
        };
        if !(w > 0.0 && h > 0.0) {
            return None;
        }
        let view_box = if root {
            // The box of an SVG file scales the drawing. Without a `viewBox`, the natural size is the view box.
            doc.view_box.or(match (doc.image, doc.width, doc.height) {
                (true, Some(w), Some(h)) if w > 0.0 && h > 0.0 => Some([0.0, 0.0, w, h]),
                _ => None,
            })
        } else {
            n.attr("viewBox").and_then(parse_view_box)
        };
        let (inner, inner_vp) = fit(view_box, n.attr("preserveAspectRatio"), [x, y, w, h]);
        Some((inner, [x, y, w, h], inner_vp))
    }

    /// Draws the children of an element that makes a viewport.
    fn viewport(&mut self, id: u32, tf: Tf, st: &State, vp: Viewport, size: Option<UseSize>, root: bool) {
        let doc = self.doc;
        let n = &doc.tree.nodes[id as usize];
        let Some((inner, area, inner_vp)) = self.viewport_of(n, st, vp, size, root) else { return };
        // The viewport clips its content, unless `overflow` is `visible`. The buffer clips the outermost one, but a transform
        // of the root of a file moves its clip too.
        let clip = if root { doc.image && (n.spec.transform.is_some() || n.attr("transform").is_some()) } else { n.spec.overflow != Some(true) };
        self.frame(&n.children, tf, inner, area, clip, st, inner_vp);
    }

    /// True if the rectangle, after the transform, contains all pixels of the buffer. Only a transform without
    /// a turn can say yes.
    fn covers_buffer(&self, tf: &Tf, x: f32, y: f32, w: f32, h: f32) -> bool {
        if tf.b != 0.0 || tf.c != 0.0 {
            return false;
        }
        let (x0, y0) = tf.apply(x, y);
        let (x1, y1) = tf.apply(x + w, y + h);
        x0.min(x1) <= 0.0 && y0.min(y1) <= 0.0 && x0.max(x1) >= self.size.0 as f32 && y0.max(y1) >= self.size.1 as f32
    }

    fn use_element(&mut self, id: u32, tf: Tf, st: &State, vp: Viewport) {
        let Some((target, size, shift)) = self.used(id, st, vp) else { return };
        self.node(target, tf.then(&shift), st, vp, Some(size), false);
        self.open.pop();
    }

    /// Opens the element that a `use` element shows: the element, the size for it, and its place. The caller closes it
    /// (`open`). `None`: there is none, or it is around the `use` element.
    pub(super) fn used(&mut self, id: u32, st: &State, vp: Viewport) -> Option<(u32, UseSize, Tf)> {
        let doc = self.doc;
        let n = &doc.tree.nodes[id as usize];
        let &target = n.href().and_then(|h| doc.ids.get(h))?;
        let mut around = id;
        self.spend(doc.parents.len().min(super::xml::MAX_DEPTH));
        while let Some(&parent) = doc.parents.get(around as usize).filter(|p| **p != u32::MAX) {
            if parent == target {
                return None;
            }
            around = parent;
        }
        let x = self.len(n, "x", vp.w, st).unwrap_or(0.0);
        let y = self.len(n, "y", vp.h, st).unwrap_or(0.0);
        let size = (n.attr("width").and_then(parse_len), n.attr("height").and_then(parse_len));
        self.enter(target).then_some((target, size, Tf::translate(x, y)))
    }

    /// The path of a shape element in the coordinates of the element.
    pub(super) fn outline(&self, n: &Node, st: &State, vp: Viewport) -> Vec<Seg> {
        let x = |name: &str| self.len(n, name, vp.w, st);
        let y = |name: &str| self.len(n, name, vp.h, st);
        let other = |name: &str| self.len(n, name, vp.diagonal(), st);
        match &*n.name {
            "path" => path::parse_path(n.path_data(), MAX_SEGMENTS),
            "rect" => {
                // One radius that is not there has the value of the other radius.
                let (rx, ry) = (x("rx").filter(|v| *v >= 0.0), y("ry").filter(|v| *v >= 0.0));
                let (rx, ry) = (rx.or(ry).unwrap_or(0.0), ry.or(rx).unwrap_or(0.0));
                path::rect(x("x").unwrap_or(0.0), y("y").unwrap_or(0.0), x("width").unwrap_or(0.0), y("height").unwrap_or(0.0), rx, ry)
            }
            "circle" => {
                let r = other("r").unwrap_or(0.0);
                path::ellipse(x("cx").unwrap_or(0.0), y("cy").unwrap_or(0.0), r, r)
            }
            "ellipse" => {
                let (rx, ry) = (x("rx"), y("ry"));
                path::ellipse(x("cx").unwrap_or(0.0), y("cy").unwrap_or(0.0), rx.or(ry).unwrap_or(0.0), ry.or(rx).unwrap_or(0.0))
            }
            "line" => vec![Seg::Move(x("x1").unwrap_or(0.0), y("y1").unwrap_or(0.0)), Seg::Line(x("x2").unwrap_or(0.0), y("y2").unwrap_or(0.0))],
            "polyline" | "polygon" => path::polyline(&path::numbers(n.attr("points").unwrap_or(""), MAX_SEGMENTS * 2), &*n.name == "polygon"),
            _ => Vec::new(),
        }
    }

    /// The lines of a shape element. The tolerance of the curves is a part of a pixel after the transform.
    pub(super) fn lines(&mut self, n: &Node, tf: &Tf, st: &State, vp: Viewport) -> (Vec<Sub>, f32) {
        if self.work == 0 {
            return (Vec::new(), 1.0);
        }
        let segs = self.outline(n, st, vp);
        self.flatten(&segs, tf)
    }

    fn flatten(&mut self, segs: &[Seg], tf: &Tf) -> (Vec<Sub>, f32) {
        let tolerance = 0.025 / tf.mean_scale().max(1e-6);
        (path::flatten(segs, tolerance, &mut self.points), tolerance)
    }

    fn shape(&mut self, id: u32, tf: Tf, st: &State, vp: Viewport) {
        if !st.visible {
            return;
        }
        let doc = self.doc;
        let n = &doc.tree.nodes[id as usize];
        let (subs, tolerance) = self.lines(n, &tf, st, vp);
        if subs.is_empty() {
            return;
        }
        let lines = Lines { bounds: bounds_of(&subs), subs, tolerance, even_odd: st.fill_rule, fixed_stroke: n.spec.fixed_stroke == Some(true), crisp: st.crisp };
        for part in st.order {
            match part {
                Part::Fill => self.fill(&lines, tf, st, vp),
                Part::Stroke => self.stroke(&lines, tf, st, vp),
                Part::Markers => self.markers(id, tf, st, vp),
            }
        }
    }

    /// Draws a `text` element. The bounding box for a gradient is the box of the full text.
    fn text(&mut self, id: u32, tf: Tf, st: &State, vp: Viewport) {
        let runs = self.layout_text(id, st, vp);
        let Some(bounds) = box_of(runs.iter().flat_map(|r| r.corners())) else { return };
        let fixed_stroke = self.doc.tree.nodes[id as usize].spec.fixed_stroke == Some(true);
        for run in runs.iter().filter(|r| r.state.visible) {
            let segs = self.glyphs(run);
            let (subs, tolerance) = self.flatten(&segs, &tf);
            if subs.is_empty() {
                continue;
            }
            // `shape-rendering` has no effect on text.
            let lines = Lines { subs, tolerance, bounds, even_odd: false, fixed_stroke, crisp: false };
            for part in run.state.order {
                match part {
                    Part::Fill => self.fill(&lines, tf, &run.state, vp),
                    Part::Stroke => self.stroke(&lines, tf, &run.state, vp),
                    Part::Markers => {}
                }
            }
        }
        if runs.iter().any(|r| r.node != id) {
            let boxes: Vec<_> = runs.iter().map(|r| (r.node, r.corners())).collect();
            self.text_outlines(id, &boxes, tf, st);
        }
    }

    fn fill(&mut self, lines: &Lines, tf: Tf, st: &State, vp: Viewport) {
        let Some(paint) = self.paint(&st.fill, st, lines.bounds, &tf, vp) else { return };
        let mut edges: Vec<Edge> = Vec::new();
        for sub in &lines.subs {
            add_polygon(&mut edges, &sub.pts, &tf);
        }
        if let Some(layer) = self.layers.last_mut() {
            layer.fill_edges(&mut edges, lines.even_odd, lines.crisp, &paint, st.fill_opacity, &mut self.work);
        }
    }

    fn stroke(&mut self, lines: &Lines, tf: Tf, st: &State, vp: Viewport) {
        let mut style = st.stroke_style(vp);
        if style.width.is_nan() || style.width <= 0.0 {
            return;
        }
        let Some(paint) = self.paint(&st.stroke, st, lines.bounds, &tf, vp) else { return };
        // A crisp line that is thinner than one pixel gets the width of one pixel and less opacity, as in Skia.
        let mut thin = 1.0;
        let pixels = style.width * if lines.fixed_stroke { self.scale } else { tf }.mean_scale();
        if lines.crisp && pixels > 0.0 && pixels < 1.0 {
            thin = pixels;
            style.width /= pixels;
        }
        // A stroke that does not scale: the lines go to CSS pixels first, and the stroke has its width there.
        let polygons;
        let mut to_pixels = tf;
        match self.scale.invert().filter(|_| lines.fixed_stroke) {
            Some(back) => {
                let to_css = back.then(&tf);
                let subs: Vec<Sub> = lines.subs.iter().map(|s| Sub { pts: s.pts.iter().map(|p| to_css.apply(p.0, p.1)).collect(), closed: s.closed }).collect();
                to_pixels = self.scale;
                polygons = stroke(&subs, &style, 0.025 / self.scale.mean_scale().max(1e-6), &mut self.points);
            }
            None => polygons = stroke(&lines.subs, &style, lines.tolerance, &mut self.points),
        }
        let mut edges: Vec<Edge> = Vec::new();
        for polygon in polygons {
            add_polygon(&mut edges, &polygon, &to_pixels);
        }
        if let Some(layer) = self.layers.last_mut() {
            layer.fill_edges(&mut edges, false, lines.crisp, &paint, st.stroke_opacity * thin, &mut self.work);
        }
    }

    /// The paint for a value of `fill` or `stroke`. `bounds` is the bounding box of the shape.
    fn paint(&mut self, spec: &PaintSpec, st: &State, bounds: [f32; 4], tf: &Tf, vp: Viewport) -> Option<Paint> {
        let solid = |c: Color| (c.a > 0).then(|| Paint::Solid([c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0, c.a as f32 / 255.0]));
        match spec {
            PaintSpec::None => None,
            PaintSpec::Color(c) => solid(*c),
            PaintSpec::Current => solid(st.color),
            PaintSpec::Server(id, fallback) => match self.doc.ids.get(&**id) {
                Some(&server) if &*self.nodes()[server as usize].name == "pattern" => self.pattern(server, st, bounds, tf, vp),
                Some(&server) => self.gradient(server, st, bounds, tf, vp),
                None => fallback.and_then(solid),
            },
        }
    }

    /// A paint server and the elements from which it takes the attributes that it does not have: its `href` names the
    /// next one. `same` is true for the name of an element of the same kind.
    pub(super) fn chain(&mut self, server: u32, same: fn(&str) -> bool) -> Vec<u32> {
        let doc = self.doc;
        let mut chain = vec![server];
        let mut last = server;
        loop {
            self.read(last);
            let next = doc.tree.nodes[last as usize].href().and_then(|h| doc.ids.get(h));
            match next {
                Some(&next) if chain.len() < MAX_HREF && !chain.contains(&next) && same(&doc.tree.nodes[next as usize].name) => {
                    chain.push(next);
                    last = next;
                }
                _ => return chain,
            }
        }
    }

    /// The paint of a `linearGradient` or a `radialGradient` element. An attribute that the element does not have
    /// comes from the element that its `href` names.
    fn gradient(&mut self, server: u32, st: &State, bounds: [f32; 4], tf: &Tf, vp: Viewport) -> Option<Paint> {
        let doc = self.doc;
        let nodes = &doc.tree.nodes;
        let chain = self.chain(server, |name| name.ends_with("Gradient"));
        let first = &nodes[server as usize];
        let radial = match &*first.name {
            "linearGradient" => false,
            "radialGradient" => true,
            _ => return None,
        };
        let attr = |name: &str| chain.iter().find_map(|&c| nodes[c as usize].attr(name));
        // The stops come from the first gradient of the chain that has a stop.
        let mut stops: Vec<(f32, [f32; 4])> = Vec::new();
        let with_stops = chain.iter().find(|&&c| nodes[c as usize].children.iter().any(|&s| &*nodes[s as usize].name == "stop"));
        for &child in with_stops.map(|&c| &nodes[c as usize].children[..]).unwrap_or(&[]) {
            let stop = &nodes[child as usize];
            if &*stop.name != "stop" || stops.len() >= MAX_STOPS {
                continue;
            }
            self.read(child);
            let offset = match stop.attr("offset").and_then(parse_len) {
                Some(Len::Px(v)) => v,
                Some(Len::Percent(p)) => p / 100.0,
                _ => 0.0,
            };
            // An offset is not less than the offset before it.
            let offset = offset.clamp(0.0, 1.0).max(stops.last().map_or(0.0, |s| s.0));
            let c = stop.spec.stop_color.as_ref().map_or(Color::BLACK, |c| c.resolve(st.color));
            let alpha = c.a as f32 / 255.0 * stop.spec.stop_opacity.unwrap_or(1.0);
            stops.push((offset, [c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0, alpha]));
        }
        let last = stops.last()?.1;
        if stops.len() == 1 {
            return Some(Paint::Solid(last));
        }
        // The coordinates are parts of the bounding box, or lengths in the coordinates of the shape.
        let boxed = attr("gradientUnits").map(str::trim_ascii) != Some("userSpaceOnUse");
        let [bx, by, bw, bh] = bounds;
        if boxed && !(bw > 0.0 && bh > 0.0) {
            return None;
        }
        let coordinate = |name: &str, default: f32, base: f32| match attr(name).and_then(parse_len) {
            Some(Len::Percent(p)) if boxed => p / 100.0,
            Some(Len::Px(v)) if boxed => v,
            Some(l) if !boxed => l.resolve(base, st.font_size),
            _ if boxed => default,
            _ => default * base,
        };
        let kind = if radial {
            let (cx, cy) = (coordinate("cx", 0.5, vp.w), coordinate("cy", 0.5, vp.h));
            let r = coordinate("r", 0.5, vp.diagonal());
            if r.is_nan() || r <= 0.0 {
                return Some(Paint::Solid(last));
            }
            let fx = if attr("fx").is_some() { coordinate("fx", 0.5, vp.w) } else { cx };
            let fy = if attr("fy").is_some() { coordinate("fy", 0.5, vp.h) } else { cy };
            GradientKind::Radial { cx, cy, r, fx, fy }
        } else {
            let (x1, y1) = (coordinate("x1", 0.0, vp.w), coordinate("y1", 0.0, vp.h));
            let (x2, y2) = (coordinate("x2", 1.0, vp.w), coordinate("y2", 0.0, vp.h));
            if x1 == x2 && y1 == y2 {
                return Some(Paint::Solid(last));
            }
            GradientKind::Linear { x1, y1, x2, y2 }
        };
        let spread = match attr("spreadMethod").map(str::trim_ascii) {
            Some("reflect") => Spread::Reflect,
            Some("repeat") => Spread::Repeat,
            _ => Spread::Pad,
        };
        let mut to_pixels = *tf;
        if boxed {
            to_pixels = to_pixels.then(&Tf { a: bw, b: 0.0, c: 0.0, d: bh, e: bx, f: by });
        }
        if let Some(t) = attr("gradientTransform") {
            to_pixels = to_pixels.then(&parse_transform(t));
        }
        let linear = self.nearest(server, |s| s.linear_gradients) == Some(true);
        let make = if linear { Gradient::in_linear_rgb } else { Gradient::new };
        Some(Paint::Gradient(Box::new(make(kind, spread, &stops, to_pixels.invert()?))))
    }

    /// The transform from the content of a `clipPath` or a `mask` element to pixels. With the units
    /// `objectBoundingBox`, the content is in parts of the bounding box of the element that uses it.
    fn units(&mut self, n: &Node, attr: &str, user: u32, tf: Tf, st: &State, vp: Viewport) -> Option<Tf> {
        if n.attr(attr).map(str::trim_ascii) != Some("objectBoundingBox") {
            return Some(tf);
        }
        let [x, y, w, h] = self.bounds(user, Tf::IDENTITY, st, vp)?;
        (w > 0.0 && h > 0.0).then(|| tf.then(&Tf { a: w, b: 0.0, c: 0.0, d: h, e: x, f: y }))
    }

    /// The mask of a `clipPath` element for the element `user`: the union of its shapes. `None`: the element
    /// `user` does not show.
    pub(super) fn clip_mask(&mut self, clip: u32, user: u32, tf: Tf, st: &State, vp: Viewport) -> Option<Mask> {
        let doc = self.doc;
        self.read(clip);
        let n = &doc.tree.nodes[clip as usize];
        let st = State { color: st.color, ..self.inherited(clip) };
        let tf = self.units(n, "clipPathUnits", user, tf, &st, vp)?;
        let tf = tf.then(&self.transform_of(clip, &st, vp));
        if !self.enter(clip) {
            return None;
        }
        let Some(mut mask) = self.new_mask() else {
            self.open.pop();
            return None;
        };
        for &child in &n.children {
            let mut index = child;
            let mut c = &doc.tree.nodes[child as usize];
            if c.spec.hidden == Some(true) || !self.visit(child) {
                continue;
            }
            let mut shape_tf = tf.then(&self.transform_of(child, &st, vp));
            let mut shape_st = st.with(&c.spec);
            // A `use` element in a clip path can name only a shape.
            if &*c.name == "use" {
                let Some(&target) = c.href().and_then(|h| doc.ids.get(h)) else { continue };
                let x = self.len(c, "x", vp.w, &shape_st).unwrap_or(0.0);
                let y = self.len(c, "y", vp.h, &shape_st).unwrap_or(0.0);
                index = target;
                self.read(target);
                c = &doc.tree.nodes[target as usize];
                shape_tf = shape_tf.then(&Tf::translate(x, y));
                shape_tf = shape_tf.then(&self.transform_of(index, &shape_st, vp));
                shape_st = shape_st.with(&c.spec);
            }
            let mut edges = Vec::new();
            if &*c.name == "text" {
                for run in self.layout_text(index, &shape_st, vp).iter().filter(|r| r.state.visible) {
                    let segs = self.glyphs(run);
                    for sub in &self.flatten(&segs, &shape_tf).0 {
                        add_polygon(&mut edges, &sub.pts, &shape_tf);
                    }
                }
                mask.add(&mut edges, false, &mut self.work);
                continue;
            }
            if !matches!(&*c.name, "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon") || !shape_st.visible {
                continue;
            }
            let (subs, _) = self.lines(c, &shape_tf, &shape_st, vp);
            for sub in &subs {
                add_polygon(&mut edges, &sub.pts, &shape_tf);
            }
            mask.add(&mut edges, shape_st.clip_rule, &mut self.work);
        }
        // The clip path of the `clipPath` element clips the clip path.
        if let Some(outer) = n.spec.clip_path.as_deref().and_then(|c| self.target(c, "clipPath")) {
            match self.clip_mask(outer, user, tf, &st, vp) {
                Some(m) => {
                    mask.intersect(&m);
                    self.spend(mask.a.len() / 4);
                }
                None => mask.a.fill(0),
            }
        }
        self.held -= mask.a.len() / 4;
        self.open.pop();
        Some(mask)
    }

    /// The mask of a `mask` element for the element `user`: the luminance or the alpha of its content in the region
    /// of the mask. `alpha` is `mask-mode`, if it is not `match-source`.
    fn mask_mask(&mut self, mask: u32, user: u32, tf: Tf, st: &State, vp: Viewport, alpha: Option<bool>) -> Option<Mask> {
        let doc = self.doc;
        self.read(mask);
        let n = &doc.tree.nodes[mask as usize];
        let inner = State { color: st.color, ..self.inherited(mask) };
        let content = self.units(n, "maskContentUnits", user, tf, &inner, vp)?;
        let region = self.region(n, "maskUnits", user, st, vp)?;
        if !self.enter(mask) {
            return None;
        }
        let layer = self.layered(|r| {
            r.clipped(tf, region, |r| {
                for &child in &n.children {
                    r.node(child, content, &inner, vp, None, false);
                }
            })
        });
        self.open.pop();
        self.spend(self.size.0 * self.size.1 / 4);
        Some(Mask::of_layer(&layer?, alpha.unwrap_or(n.spec.alpha_mask == Some(true))))
    }

    /// The region of a `mask` or a `filter` element for the element `user` (x, y, width, height), from the
    /// attributes `x`, `y`, `width`, and `height`. It is 10 % larger than the bounding box on each side if the
    /// element does not have them.
    pub(super) fn region(&mut self, n: &Node, units: &str, user: u32, st: &State, vp: Viewport) -> Option<[f32; 4]> {
        if n.attr(units).map(str::trim_ascii) == Some("userSpaceOnUse") {
            let side = |name: &str, default: f32, base: f32| self.len(n, name, base, st).unwrap_or(default * base);
            let area = [side("x", -0.1, vp.w), side("y", -0.1, vp.h), side("width", 1.2, vp.w), side("height", 1.2, vp.h)];
            return (area[2] > 0.0 && area[3] > 0.0).then_some(area);
        }
        let [x, y, w, h] = self.bounds(user, Tf::IDENTITY, st, vp)?;
        let part = |name: &str, default: f32| match n.attr(name).and_then(parse_len) {
            Some(Len::Px(v)) => v,
            Some(Len::Percent(p)) => p / 100.0,
            _ => default,
        };
        let area = [x + part("x", -0.1) * w, y + part("y", -0.1) * h, part("width", 1.2) * w, part("height", 1.2) * h];
        (area[2] > 0.0 && area[3] > 0.0).then_some(area)
    }

    /// The bounding box of the shapes of an element with the properties `st`, without the strokes: x, y, width, and
    /// height in the coordinates of `tf`. The transform of the element does not count.
    pub(super) fn bounds(&mut self, id: u32, tf: Tf, st: &State, vp: Viewport) -> Option<[f32; 4]> {
        self.bounds_within(id, tf, st, vp, None)
    }

    pub(super) fn bounds_within(&mut self, id: u32, tf: Tf, st: &State, vp: Viewport, size: Option<UseSize>) -> Option<[f32; 4]> {
        if id == USER {
            return self.user;
        }
        if crate::guard::stack_low() || !self.visit(id) {
            return None;
        }
        let doc = self.doc;
        let n = &doc.tree.nodes[id as usize];
        let around = |all: Option<[f32; 4]>, b: [f32; 4]| match all {
            // The box of the two boxes.
            Some(a) => {
                let (x, y) = (a[0].min(b[0]), a[1].min(b[1]));
                Some([x, y, (a[0] + a[2]).max(b[0] + b[2]) - x, (a[1] + a[3]).max(b[1] + b[3]) - y])
            }
            None => Some(b),
        };
        match &*n.name {
            "g" | "a" => n.children.iter().fold(None, |all, &c| self.child_bounds(c, tf, st, vp, None).map_or(all, |b| around(all, b))),
            "svg" | "symbol" => {
                let (inner, _, inner_vp) = self.viewport_of(n, st, vp, size, id == 0)?;
                let tf = tf.then(&inner);
                n.children.iter().fold(None, |all, &c| self.child_bounds(c, tf, st, inner_vp, None).map_or(all, |b| around(all, b)))
            }
            "switch" => {
                let child = self.switched(id)?;
                self.child_bounds(child, tf, st, vp, None)
            }
            "use" => {
                let (target, size, shift) = self.used(id, st, vp)?;
                let found = self.child_bounds(target, tf.then(&shift), st, vp, Some(size));
                self.open.pop();
                found
            }
            "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" => {
                let (subs, _) = self.lines(n, &tf, st, vp);
                if self.strokes && !matches!(st.stroke, PaintSpec::None) {
                    let [x, y, w, h] = box_of(subs.iter().flat_map(|s| &s.pts).copied())?;
                    let d = self.stroke_reach(&n.name, &subs, st, vp);
                    return box_of([(x - d, y - d), (x + w + d, y - d), (x - d, y + h + d), (x + w + d, y + h + d)].into_iter().map(|(x, y)| tf.apply(x, y)));
                }
                box_of(subs.iter().flat_map(|s| &s.pts).map(|p| tf.apply(p.0, p.1)))
            }
            "image" => {
                let ([x, y, w, h], _) = self.image_box(n, st, vp)?;
                box_of([(x, y), (x + w, y), (x, y + h), (x + w, y + h)].into_iter().map(|(x, y)| tf.apply(x, y)))
            }
            "text" => {
                let runs = self.layout_text(id, st, vp);
                box_of(runs.iter().flat_map(|r| r.corners()).map(|(x, y)| tf.apply(x, y)))
            }
            _ => None,
        }
    }

    /// The largest distance of a stroke from the lines of its shape. A corner can be far from them.
    fn stroke_reach(&self, name: &str, subs: &[Sub], st: &State, vp: Viewport) -> f32 {
        let half = st.stroke_width(vp).max(0.0) / 2.0;
        let corners = matches!(name, "path" | "polyline" | "polygon") && st.join == Join::Miter && subs.iter().any(|s| s.pts.len() > 2);
        half * if corners { st.miter_limit.max(1.0) } else { 1.0 }
    }

    /// The bounding box of the shapes of a `clipPath` element in the coordinates of the element `user`.
    pub(super) fn clip_bounds(&mut self, clip: u32, user: u32, st: &State, vp: Viewport) -> Option<[f32; 4]> {
        let doc = self.doc;
        let n = &doc.tree.nodes[clip as usize];
        self.read(clip);
        let tf = self.units(n, "clipPathUnits", user, Tf::IDENTITY, st, vp)?;
        let st = self.inherited(clip);
        let tf = tf.then(&self.transform_of(clip, &st, vp));
        if !self.enter(clip) {
            return None;
        }
        let boxes: Vec<[f32; 4]> = n.children.iter().filter_map(|&c| self.child_bounds(c, tf, &st, vp, None)).collect();
        self.open.pop();
        box_of(boxes.into_iter().flat_map(|[x, y, w, h]| [(x, y), (x + w, y + h)]))
    }

    /// The bounding box of a child element in the coordinates of its parent.
    fn child_bounds(&mut self, id: u32, tf: Tf, parent: &State, vp: Viewport, size: Option<UseSize>) -> Option<[f32; 4]> {
        let n = &self.doc.tree.nodes[id as usize];
        if self.work == 0 || n.spec.hidden == Some(true) || n.is_text() || (&*n.name == "symbol" && size.is_none()) {
            return None;
        }
        let tf = tf.then(&self.transform_of(id, parent, vp));
        self.bounds_within(id, tf, &parent.with(&n.spec), vp, size)
    }
}

/// The bounding box of the points of the lines: x, y, width, height.
fn bounds_of(subs: &[Sub]) -> [f32; 4] {
    box_of(subs.iter().flat_map(|s| s.pts.iter().copied())).unwrap_or_default()
}

/// The bounding box of points. `None`: there is no point.
pub(crate) fn box_of(points: impl Iterator<Item = (f32, f32)>) -> Option<[f32; 4]> {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
    for p in points {
        (x0, y0, x1, y1) = (x0.min(p.0), y0.min(p.1), x1.max(p.0), y1.max(p.1));
    }
    (x0 <= x1).then_some([x0, y0, x1 - x0, y1 - y0])
}
