//! Draws the tree of an SVG document to pixels.
//!
//! The renderer walks the tree with recursion. Each recursive function checks the stack (`crate::guard`), and
//! the counters of `Renderer` limit the work: a document cannot make the renderer run without an end.

use super::path::{self, Seg, Sub};
use super::raster::{add_polygon, Edge, Gradient, GradientKind, Layer, Mask, Paint, Spread};
use super::stroke::{stroke, Cap, Join, StrokeStyle};
use super::style::{parse_len, parse_transform, Len, PaintSpec, Spec};
use super::text::TextState;
use super::{parse_view_box, Document, Node, Shared, Tf};
use crate::geom::Color;
use crate::host::TextHost;
use std::rc::Rc;

/// The largest number of elements that one drawing visits. An element that `use` shows counts each time.
const MAX_VISITS: u32 = 200_000;
/// The largest number of points of the lines of all shapes of one drawing.
const MAX_POINTS: usize = 4_000_000;
/// The largest number of segments of one path.
const MAX_SEGMENTS: usize = 500_000;
/// The largest number of steps of the rasterizer for one drawing: one step is one side on one scan line.
const MAX_WORK: u64 = 400_000_000;
/// The largest number of `use`, `clipPath`, and `mask` references that are open at one time.
const MAX_REFERENCES: usize = 24;
/// The largest number of layers at one time. A group with opacity, a clip path, or a mask is one layer.
const MAX_LAYERS: usize = 8;
const MAX_STOPS: usize = 256;
/// The largest number of `href` steps from a gradient to the gradient that has its stops.
const MAX_HREF: usize = 8;

/// The inherited properties of an element.
#[derive(Clone)]
pub(super) struct State {
    fill: PaintSpec,
    stroke: PaintSpec,
    color: Color,
    fill_opacity: f32,
    stroke_opacity: f32,
    stroke_width: Len,
    cap: Cap,
    join: Join,
    miter_limit: f32,
    dashes: Shared<Len>,
    dash_offset: Len,
    fill_rule: bool,
    clip_rule: bool,
    visible: bool,
    pub(super) font_size: f32,
    pub(super) text: Rc<TextState>,
}

impl State {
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
    fn diagonal(&self) -> f32 {
        ((self.w * self.w + self.h * self.h) / 2.0).sqrt()
    }
}

/// The size that a `use` element gives to the `svg` or `symbol` element that it shows.
type UseSize = (Option<Len>, Option<Len>);

pub(super) struct Renderer<'a> {
    pub(super) doc: &'a Document,
    pub(super) host: &'a mut dyn TextHost,
    layers: Vec<Layer>,
    /// The size of the buffer in pixels.
    size: (usize, usize),
    /// The size of the outermost viewport in CSS pixels.
    outer: Viewport,
    pub(super) visits: u32,
    pub(super) points: usize,
    /// The number of characters that the drawing can still lay out.
    pub(super) chars: usize,
    work: u64,
    /// The targets of the `use`, `clipPath`, and `mask` references that are open. A target that is in the list
    /// is not opened again, so a reference cycle ends.
    open: Vec<u32>,
    /// The inherited properties at the root, before the properties of the root element.
    base: State,
}

pub fn render(doc: &Document, host: &mut dyn TextHost, width: f32, height: f32, px_width: u32, px_height: u32) -> crate::paint::Image {
    let (w, h) = (px_width.clamp(1, super::MAX_SIDE) as usize, px_height.clamp(1, super::MAX_SIDE) as usize);
    let empty = |w: usize, h: usize| crate::paint::Image { width: w as u32, height: h as u32, rgba: vec![0; w * h * 4] };
    if w * h > super::MAX_PIXELS || !(width > 0.0 && height > 0.0) {
        return empty(1, 1);
    }
    let base = State {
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
    };
    let mut r = Renderer {
        doc,
        host,
        layers: vec![Layer::new(w, h)],
        size: (w, h),
        outer: Viewport { w: width, h: height },
        visits: MAX_VISITS,
        points: MAX_POINTS,
        chars: super::text::MAX_CHARS,
        work: MAX_WORK,
        open: Vec::new(),
        base,
    };
    let tf = Tf::scale(w as f32 / width, h as f32 / height);
    let state = r.base.clone();
    r.node(0, tf, &state, r.outer, None, true);
    match r.layers.pop() {
        Some(layer) => crate::paint::Image { width: w as u32, height: h as u32, rgba: layer.into_rgba() },
        None => empty(w, h),
    }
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

impl Renderer<'_> {
    fn nodes(&self) -> &[Node] {
        &self.doc.tree.nodes
    }

    pub(super) fn len(&self, n: &Node, name: &str, base: f32, st: &State) -> Option<f32> {
        Some(parse_len(n.attr(name)?)?.resolve(base, st.font_size))
    }

    /// The inherited properties of an element as its place in the document gives them. The content of a
    /// `clipPath` or a `mask` element inherits from that element, not from the element that uses it.
    fn inherited(&self, id: u32) -> State {
        let mut chain = vec![id];
        while let Some(&parent) = chain.last().and_then(|n| self.doc.parents.get(*n as usize)).filter(|p| **p != u32::MAX) {
            chain.push(parent);
        }
        chain.iter().rev().fold(self.base.clone(), |st, &n| st.with(&self.nodes()[n as usize].spec))
    }

    /// The target of a reference by id, if it is an element with this name.
    fn target(&self, id: &str, name: &str) -> Option<u32> {
        let node = *self.doc.ids.get(id)?;
        (&*self.nodes()[node as usize].name == name).then_some(node)
    }

    /// Draws one element and its descendants. `tf` moves the coordinates of the parent to pixels.
    fn node(&mut self, id: u32, tf: Tf, parent: &State, vp: Viewport, size: Option<UseSize>, root: bool) {
        if crate::guard::stack_low() || self.visits == 0 || self.work == 0 {
            return;
        }
        self.visits -= 1;
        let doc = self.doc;
        let n = &doc.tree.nodes[id as usize];
        let shown = match &*n.name {
            "svg" | "g" | "a" | "switch" | "use" | "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" | "text" => true,
            // A `symbol` shows only as the target of a `use` element.
            "symbol" => size.is_some(),
            _ => false,
        };
        if !shown || n.spec.hidden == Some(true) {
            return;
        }
        let st = parent.with(&n.spec);
        // The outermost `svg` element has no transform of its own: the box of the image places it.
        let tf = match n.attr("transform") {
            Some(t) if !root => tf.then(&parse_transform(t)),
            _ => tf,
        };
        let opacity = n.spec.opacity.unwrap_or(1.0);
        if opacity <= 0.0 {
            return;
        }
        let clip = n.spec.clip_path.as_deref().and_then(|c| self.target(c, "clipPath"));
        let mask = n.spec.mask.as_deref().and_then(|m| self.target(m, "mask"));
        if opacity >= 1.0 && clip.is_none() && mask.is_none() {
            self.content(id, tf, &st, vp, size, root);
            return;
        }
        // A group: the element goes to its own layer, and the layer goes to the layer below with the opacity,
        // the clip path, and the mask.
        if self.layers.len() >= MAX_LAYERS {
            return;
        }
        let mut shape = None;
        if let Some(clip) = clip {
            match self.clip_mask(clip, id, tf, &st, vp) {
                Some(m) => shape = Some(m),
                None => return,
            }
        }
        if let Some(mask) = mask {
            match (self.mask_mask(mask, id, tf, &st, vp), &mut shape) {
                (Some(m), Some(s)) => s.intersect(&m),
                (Some(m), None) => shape = Some(m),
                (None, _) => return,
            }
        }
        self.layers.push(Layer::new(self.size.0, self.size.1));
        self.content(id, tf, &st, vp, size, root);
        if let (Some(top), Some(below)) = (self.layers.pop(), self.layers.last_mut()) {
            below.composite(&top, opacity.min(1.0), shape.as_ref());
        }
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
            // The first child that the engine can draw. The engine does not test the conditions of the children.
            "switch" => {
                let first = n.children.iter().find(|c| {
                    let name = &*doc.tree.nodes[**c as usize].name;
                    !name.contains(':') && !matches!(name, "foreignObject" | "image" | "title" | "desc")
                });
                if let Some(&child) = first {
                    self.node(child, tf, st, vp, None, false);
                }
            }
            "use" => self.use_element(id, tf, st, vp),
            "text" => self.text(id, tf, st, vp),
            _ => self.shape(id, tf, st, vp),
        }
    }

    /// Draws the children of an element that makes a viewport: `svg`, or a `symbol` that a `use` element shows.
    fn viewport(&mut self, id: u32, tf: Tf, st: &State, vp: Viewport, size: Option<UseSize>, root: bool) {
        let doc = self.doc;
        let n = &doc.tree.nodes[id as usize];
        let symbol = &*n.name == "symbol";
        let own = |r: &Self, name: &str, base: f32| r.len(n, name, base, st);
        let from_use = |len: Option<Len>, base: f32| len.map(|l| l.resolve(base, st.font_size));
        let (x, y, w, h) = if root {
            (0.0, 0.0, self.outer.w, self.outer.h)
        } else {
            let (use_w, use_h) = size.unwrap_or((None, None));
            let w = from_use(use_w, vp.w).or(if symbol { None } else { own(self, "width", vp.w) }).unwrap_or(vp.w);
            let h = from_use(use_h, vp.h).or(if symbol { None } else { own(self, "height", vp.h) }).unwrap_or(vp.h);
            let (x, y) = if symbol || size.is_some() { (0.0, 0.0) } else { (own(self, "x", vp.w).unwrap_or(0.0), own(self, "y", vp.h).unwrap_or(0.0)) };
            (x, y, w, h)
        };
        if !(w > 0.0 && h > 0.0) {
            return;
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
        let (inner, inner_vp) = match view_box {
            Some([bx, by, bw, bh]) => {
                let (align, slice) = parse_aspect(n.attr("preserveAspectRatio"));
                let (mut sx, mut sy) = (w / bw, h / bh);
                let (ax, ay) = align.unwrap_or((0.0, 0.0));
                if align.is_some() {
                    let s = if slice { sx.max(sy) } else { sx.min(sy) };
                    (sx, sy) = (s, s);
                }
                let to_box = Tf { a: sx, b: 0.0, c: 0.0, d: sy, e: x + (w - bw * sx) * ax - bx * sx, f: y + (h - bh * sy) * ay - by * sy };
                (tf.then(&to_box), Viewport { w: bw, h: bh })
            }
            None => (tf.then(&Tf::translate(x, y)), Viewport { w, h }),
        };
        // The viewport clips its content, unless `overflow` is `visible`. The buffer clips the outermost one.
        let overflow = n.attr("overflow").map(str::trim_ascii);
        let clips = !root && !matches!(overflow, Some("visible" | "auto")) && !self.covers_buffer(&tf, x, y, w, h);
        let mut shape = None;
        if clips {
            if self.layers.len() >= MAX_LAYERS {
                return;
            }
            let mut mask = Mask::new(self.size.0, self.size.1);
            let mut edges = Vec::new();
            add_polygon(&mut edges, &[(x, y), (x + w, y), (x + w, y + h), (x, y + h)], &tf);
            mask.add(&mut edges, false, &mut self.work);
            shape = Some(mask);
            self.layers.push(Layer::new(self.size.0, self.size.1));
        }
        for &child in &n.children {
            self.node(child, inner, st, inner_vp, None, false);
        }
        if clips {
            if let (Some(top), Some(below)) = (self.layers.pop(), self.layers.last_mut()) {
                below.composite(&top, 1.0, shape.as_ref());
            }
        }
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
        let doc = self.doc;
        let n = &doc.tree.nodes[id as usize];
        let Some(&target) = n.href().and_then(|h| doc.ids.get(h)) else { return };
        if self.open.contains(&target) || self.open.len() >= MAX_REFERENCES {
            return;
        }
        // A `use` element that names an element around itself shows nothing.
        let mut around = id;
        while let Some(&parent) = doc.parents.get(around as usize).filter(|p| **p != u32::MAX) {
            if parent == target {
                return;
            }
            around = parent;
        }
        let x = self.len(n, "x", vp.w, st).unwrap_or(0.0);
        let y = self.len(n, "y", vp.h, st).unwrap_or(0.0);
        let size = (n.attr("width").and_then(parse_len), n.attr("height").and_then(parse_len));
        self.open.push(target);
        self.node(target, tf.then(&Tf::translate(x, y)), st, vp, Some(size), false);
        self.open.pop();
    }

    /// The path of a shape element in the coordinates of the element.
    fn outline(&self, n: &Node, st: &State, vp: Viewport) -> Vec<Seg> {
        let x = |name: &str| self.len(n, name, vp.w, st);
        let y = |name: &str| self.len(n, name, vp.h, st);
        let other = |name: &str| self.len(n, name, vp.diagonal(), st);
        match &*n.name {
            "path" => path::parse_path(n.attr("d").unwrap_or(""), MAX_SEGMENTS),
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
        if !subs.is_empty() {
            let bounds = bounds_of(&subs);
            self.draw(&subs, tolerance, bounds, st.fill_rule, tf, st, vp);
        }
    }

    /// Draws a `text` element. The bounding box for a gradient is the box of the full text.
    fn text(&mut self, id: u32, tf: Tf, st: &State, vp: Viewport) {
        let runs = self.layout_text(id, st, vp);
        let Some(bounds) = box_of(runs.iter().flat_map(|r| r.corners())) else { return };
        for run in runs.iter().filter(|r| r.state.visible) {
            let segs = self.glyphs(run);
            let (subs, tolerance) = self.flatten(&segs, &tf);
            if !subs.is_empty() {
                self.draw(&subs, tolerance, bounds, false, tf, &run.state, vp);
            }
        }
    }

    /// Fills and strokes the lines of a shape with the bounding box `bounds`.
    #[allow(clippy::too_many_arguments)]
    fn draw(&mut self, subs: &[Sub], tolerance: f32, bounds: [f32; 4], even_odd: bool, tf: Tf, st: &State, vp: Viewport) {
        let mut edges: Vec<Edge> = Vec::new();
        if let Some(paint) = self.paint(&st.fill, st, bounds, &tf, vp) {
            for sub in subs {
                add_polygon(&mut edges, &sub.pts, &tf);
            }
            if let Some(layer) = self.layers.last_mut() {
                layer.fill(&mut edges, even_odd, &paint, st.fill_opacity, &mut self.work);
            }
        }
        let width = st.stroke_width.resolve(vp.diagonal(), st.font_size);
        if width > 0.0 {
            if let Some(paint) = self.paint(&st.stroke, st, bounds, &tf, vp) {
                let style = StrokeStyle {
                    width,
                    cap: st.cap,
                    join: st.join,
                    miter_limit: st.miter_limit,
                    dashes: st.dashes.iter().map(|d| d.resolve(vp.diagonal(), st.font_size)).collect(),
                    dash_offset: st.dash_offset.resolve(vp.diagonal(), st.font_size),
                };
                edges.clear();
                for polygon in stroke(subs, &style, tolerance, &mut self.points) {
                    add_polygon(&mut edges, &polygon, &tf);
                }
                if let Some(layer) = self.layers.last_mut() {
                    layer.fill(&mut edges, false, &paint, st.stroke_opacity, &mut self.work);
                }
            }
        }
    }

    /// The paint for a value of `fill` or `stroke`. `bounds` is the bounding box of the shape.
    fn paint(&self, spec: &PaintSpec, st: &State, bounds: [f32; 4], tf: &Tf, vp: Viewport) -> Option<Paint> {
        let solid = |c: Color| (c.a > 0).then(|| Paint::Solid([c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0, c.a as f32 / 255.0]));
        match spec {
            PaintSpec::None => None,
            PaintSpec::Color(c) => solid(*c),
            PaintSpec::Current => solid(st.color),
            PaintSpec::Server(id, fallback) => match self.doc.ids.get(&**id) {
                Some(&server) => self.gradient(server, st, bounds, tf, vp),
                None => fallback.and_then(solid),
            },
        }
    }

    /// The paint of a `linearGradient` or a `radialGradient` element. An attribute that the element does not have
    /// comes from the element that its `href` names.
    fn gradient(&self, server: u32, st: &State, bounds: [f32; 4], tf: &Tf, vp: Viewport) -> Option<Paint> {
        let nodes = self.nodes();
        let mut chain = vec![server];
        while chain.len() < MAX_HREF {
            let next = nodes[*chain.last()? as usize].href().and_then(|h| self.doc.ids.get(h));
            match next {
                Some(&next) if !chain.contains(&next) && nodes[next as usize].name.ends_with("Gradient") => chain.push(next),
                _ => break,
            }
        }
        let first = &nodes[server as usize];
        let radial = match &*first.name {
            "linearGradient" => false,
            "radialGradient" => true,
            // `pattern` and each other element.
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
        Some(Paint::Gradient(Box::new(Gradient::new(kind, spread, &stops, to_pixels.invert()?))))
    }

    /// The transform from the content of a `clipPath` or a `mask` element to pixels. With the units
    /// `objectBoundingBox`, the content is in parts of the bounding box of the element that uses it.
    fn units(&mut self, n: &Node, attr: &str, user: u32, tf: Tf, st: &State, vp: Viewport) -> Option<Tf> {
        if n.attr(attr).map(str::trim_ascii) != Some("objectBoundingBox") {
            return Some(tf);
        }
        let [x, y, w, h] = self.bounds(user, Tf::IDENTITY, st, vp, true)?;
        (w > 0.0 && h > 0.0).then(|| tf.then(&Tf { a: w, b: 0.0, c: 0.0, d: h, e: x, f: y }))
    }

    /// The mask of a `clipPath` element for the element `user`: the union of its shapes. `None`: the element
    /// `user` does not show.
    fn clip_mask(&mut self, clip: u32, user: u32, tf: Tf, st: &State, vp: Viewport) -> Option<Mask> {
        if crate::guard::stack_low() || self.open.contains(&clip) || self.open.len() >= MAX_REFERENCES {
            return None;
        }
        let doc = self.doc;
        let n = &doc.tree.nodes[clip as usize];
        let st = State { color: st.color, ..self.inherited(clip) };
        let tf = self.units(n, "clipPathUnits", user, tf, &st, vp)?;
        let tf = n.attr("transform").map_or(tf, |t| tf.then(&parse_transform(t)));
        let mut mask = Mask::new(self.size.0, self.size.1);
        self.open.push(clip);
        for &child in &n.children {
            let mut index = child;
            let mut c = &doc.tree.nodes[child as usize];
            if c.spec.hidden == Some(true) || self.visits == 0 {
                continue;
            }
            self.visits -= 1;
            let mut shape_tf = c.attr("transform").map_or(tf, |t| tf.then(&parse_transform(t)));
            let mut shape_st = st.with(&c.spec);
            // A `use` element in a clip path can name only a shape.
            if &*c.name == "use" {
                let Some(&target) = c.href().and_then(|h| doc.ids.get(h)) else { continue };
                let x = self.len(c, "x", vp.w, &shape_st).unwrap_or(0.0);
                let y = self.len(c, "y", vp.h, &shape_st).unwrap_or(0.0);
                index = target;
                c = &doc.tree.nodes[target as usize];
                shape_tf = shape_tf.then(&Tf::translate(x, y));
                shape_tf = c.attr("transform").map_or(shape_tf, |t| shape_tf.then(&parse_transform(t)));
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
                Some(m) => mask.intersect(&m),
                None => mask.a.fill(0),
            }
        }
        self.open.pop();
        Some(mask)
    }

    /// The mask of a `mask` element for the element `user`: the luminance of its content.
    fn mask_mask(&mut self, mask: u32, user: u32, tf: Tf, st: &State, vp: Viewport) -> Option<Mask> {
        if self.open.contains(&mask) || self.open.len() >= MAX_REFERENCES || self.layers.len() >= MAX_LAYERS {
            return None;
        }
        let doc = self.doc;
        let n = &doc.tree.nodes[mask as usize];
        let st = State { color: st.color, ..self.inherited(mask) };
        let tf = self.units(n, "maskContentUnits", user, tf, &st, vp)?;
        self.open.push(mask);
        self.layers.push(Layer::new(self.size.0, self.size.1));
        for &child in &n.children {
            self.node(child, tf, &st, vp, None, false);
        }
        self.open.pop();
        Some(Mask::from_luminance(&self.layers.pop()?))
    }

    /// The bounding box of the shapes of an element, without the strokes: x, y, width, height in the coordinates
    /// of the element. `own` is true for the element whose box the caller wants: its transform does not count.
    fn bounds(&mut self, id: u32, tf: Tf, st: &State, vp: Viewport, own: bool) -> Option<[f32; 4]> {
        if crate::guard::stack_low() || self.visits == 0 {
            return None;
        }
        self.visits -= 1;
        let doc = self.doc;
        let n = &doc.tree.nodes[id as usize];
        if n.spec.hidden == Some(true) {
            return None;
        }
        let tf = match n.attr("transform") {
            Some(t) if !own => tf.then(&parse_transform(t)),
            _ => tf,
        };
        let mut all: Option<[f32; 4]> = None;
        let mut add = |b: [f32; 4]| {
            all = Some(match all {
                Some(a) => [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])],
                None => b,
            })
        };
        match &*n.name {
            "g" | "a" | "svg" | "symbol" => {
                for &child in &n.children {
                    if let Some([x, y, w, h]) = self.bounds(child, tf, st, vp, false) {
                        add([x, y, x + w, y + h]);
                    }
                }
            }
            "use" => {
                let target = n.href().and_then(|h| doc.ids.get(h)).copied().filter(|t| !self.open.contains(t) && self.open.len() < MAX_REFERENCES);
                if let Some(target) = target {
                    let x = self.len(n, "x", vp.w, st).unwrap_or(0.0);
                    let y = self.len(n, "y", vp.h, st).unwrap_or(0.0);
                    self.open.push(target);
                    if let Some([x, y, w, h]) = self.bounds(target, tf.then(&Tf::translate(x, y)), st, vp, false) {
                        add([x, y, x + w, y + h]);
                    }
                    self.open.pop();
                }
            }
            "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" => {
                let (subs, _) = self.lines(n, &tf, st, vp);
                for p in subs.iter().flat_map(|s| &s.pts) {
                    let (x, y) = tf.apply(p.0, p.1);
                    add([x, y, x, y]);
                }
            }
            "text" => {
                for (x, y) in self.layout_text(id, st, vp).iter().flat_map(|r| r.corners()) {
                    let (x, y) = tf.apply(x, y);
                    add([x, y, x, y]);
                }
            }
            _ => {}
        }
        all.map(|[x0, y0, x1, y1]| [x0, y0, x1 - x0, y1 - y0])
    }
}

/// The bounding box of the points of the lines: x, y, width, height.
fn bounds_of(subs: &[Sub]) -> [f32; 4] {
    box_of(subs.iter().flat_map(|s| s.pts.iter().copied())).unwrap_or_default()
}

/// The bounding box of points. `None`: there is no point.
fn box_of(points: impl Iterator<Item = (f32, f32)>) -> Option<[f32; 4]> {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
    for p in points {
        (x0, y0, x1, y1) = (x0.min(p.0), y0.min(p.1), x1.max(p.0), y1.max(p.1));
    }
    (x0 <= x1).then_some([x0, y0, x1 - x0, y1 - y0])
}
