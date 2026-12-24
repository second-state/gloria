//! The 2D context of a `canvas` element (docs/browser-design.md, section 6, "Canvas").
//!
//! The engine draws a canvas itself into an RGBA bitmap, with the path code and the rasterizer of `crate::svg`.
//! `Context` is the host data of a `CanvasRenderingContext2D` object: the bitmap, the drawing state, and the
//! current default path. The `canvas` element keeps its context object in a slot, so the GC keeps the bitmap as
//! long as it keeps the element, and the page finds the bitmap from the element. The bindings are in
//! `crate::js::canvas`.
//!
//! A bitmap is memory that a page controls. The limits are constants of this module, of `path`, and of `paint`.

pub(crate) mod bitmap;
pub mod paint;
pub mod path;
mod jpeg;
mod png;

use crate::count::{List};
use crate::geom::Color;
use crate::svg::path::{flatten, Seg, Sub};
use crate::svg::raster::{Gradient, GradientKind, Spread};
use crate::svg::stroke::{stroke, Cap, Join, StrokeStyle};
use gloria_js::{HostObject, Tracer, Value};
use paint::{ImageSource, Op, Shadow, Shape, Source, Target, Work};
use path::{Mat, Path};
use std::rc::Rc;

/// The largest number of pixels of the bitmap of one canvas.
pub const MAX_PIXELS: usize = 16 * 1024 * 1024;
/// The largest width and height of the bitmap of one canvas.
pub const MAX_SIDE: u32 = 16_384;
/// The largest number of bytes that the canvases of one page hold: the bitmaps, the masks of the clipping regions,
/// and the images of the patterns. A host sets a smaller number with `Page::set_canvas_limit`.
pub const MAX_PAGE_BYTES: usize = 256 * 1024 * 1024;
/// The largest number of points of the lines of one draw. A draw stops when it has this number.
pub const MAX_POINTS: usize = 2_000_000;
/// The largest number of steps of the rasterizer for one draw.
pub const MAX_WORK: u64 = 400_000_000;
/// The largest number of items of a dash list.
pub const MAX_DASHES: usize = 1024;
/// The largest number of states that `save()` keeps.
pub const MAX_STATES: usize = 1024;
/// The largest number of color stops of one gradient.
pub const MAX_STOPS: usize = 1024;
/// The largest number of bytes of the text of one `fillText`, `strokeText`, or `measureText`.
pub const MAX_TEXT_BYTES: usize = 65_536;
/// The largest number of bytes of the text of `filter`.
pub const MAX_FILTER_BYTES: usize = 4096;
/// The largest number of bytes of the text of `font`.
pub const MAX_FONT_BYTES: usize = 4096;
/// The largest distance in pixels between a curve and the lines that draw it.
const TOLERANCE: f32 = 0.02;

pub use crate::budget::{Budget, Charge};

/// The budget of the canvases of a page (`crate::budget`): the bitmaps, the masks of the clipping regions, and
/// the images of the patterns. The canvases of all foreign documents together hold at most one half of the limit.
pub fn budget() -> Budget {
    Budget::new(MAX_PAGE_BYTES, MAX_PAGE_BYTES)
}

/// The value of `fillStyle` or `strokeStyle`. A gradient or a pattern is its JavaScript object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Style {
    Color(Color),
    Gradient(Value),
    Pattern(Value),
}

/// The shape of a `CanvasGradient`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradientShape {
    Linear([f64; 4]),
    /// The two circles: x0, y0, r0, x1, y1, r1.
    Radial([f64; 6]),
    /// The start angle and the center.
    Conic([f64; 3]),
}

/// The host data of a `CanvasGradient` object.
pub struct GradientObj {
    pub shape: GradientShape,
    /// The offsets (0 to 1, in order) and the colors.
    pub stops: Vec<(f32, Color)>,
}

impl HostObject for GradientObj {
    fn trace(&self, _: &mut Tracer) {}
}

impl GradientObj {
    /// `addColorStop()`: a stop goes after the stops with the same offset. Returns false at the limit.
    pub fn add_stop(&mut self, offset: f32, color: Color) -> bool {
        if self.stops.len() >= MAX_STOPS {
            return false;
        }
        let at = self.stops.iter().position(|s| s.0 > offset).unwrap_or(self.stops.len());
        self.stops.insert(at, (offset, color));
        true
    }

    /// The source of color for a draw. `inverse` moves a pixel of the bitmap to the coordinates of the gradient.
    fn source(&self, inverse: &Mat) -> Source<'static> {
        let nothing = Source::Solid([0.0; 4]);
        if self.stops.is_empty() {
            return nothing;
        }
        let kind = match self.shape {
            // A gradient between two equal points, or between two equal circles, paints nothing.
            GradientShape::Linear([x0, y0, x1, y1]) if x0 == x1 && y0 == y1 => return nothing,
            GradientShape::Radial([x0, y0, r0, x1, y1, r1]) if x0 == x1 && y0 == y1 && r0 == r1 => return nothing,
            GradientShape::Linear(v) => GradientKind::Linear { x1: v[0] as f32, y1: v[1] as f32, x2: v[2] as f32, y2: v[3] as f32 },
            GradientShape::Radial(v) => GradientKind::TwoCircles { x0: v[0] as f32, y0: v[1] as f32, r0: v[2] as f32, x1: v[3] as f32, y1: v[4] as f32, r1: v[5] as f32 },
            GradientShape::Conic(v) => GradientKind::Conic { angle: v[0] as f32, cx: v[1] as f32, cy: v[2] as f32 },
        };
        let stops: Vec<(f32, [f32; 4])> = self.stops.iter().map(|(o, c)| (*o, [c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0, c.a as f32 / 255.0])).collect();
        Source::Gradient(Box::new(Gradient::new(kind, Spread::Pad, &stops, inverse.tf())))
    }
}

/// The host data of a `CanvasPattern` object.
pub struct PatternObj {
    /// RGBA without premultiplied alpha.
    pub px: Rc<Vec<u8>>,
    pub w: u32,
    pub h: u32,
    pub repeat_x: bool,
    pub repeat_y: bool,
    /// The transform from the pixels of the image to the pattern space: the size of the image is in CSS pixels.
    pub base: Mat,
    /// The transform from the pixels of the image to the coordinates of the context at the time of a draw:
    /// the transform of `setTransform()` after `base`.
    pub tf: Mat,
    /// False if the image of the pattern is from another origin: a draw with the pattern taints the canvas.
    pub clean: bool,
    pub charge: Option<Charge>,
}

impl HostObject for PatternObj {
    fn trace(&self, _: &mut Tracer) {}
}

/// The host data of a `Path2D` object.
#[derive(Default)]
pub struct PathObj {
    pub path: Path,
}

impl HostObject for PathObj {
    fn trace(&self, _: &mut Tracer) {}
}

/// What a style paints at the time of one draw.
pub enum Paint {
    Fixed(Source<'static>),
    Pattern { px: Rc<Vec<u8>>, w: usize, h: usize, inverse: crate::svg::Tf, repeat_x: bool, repeat_y: bool, smooth: bool },
}

impl Paint {
    pub fn source(&self) -> Source<'_> {
        match self {
            Paint::Fixed(source) => source.clone(),
            Paint::Pattern { px, w, h, inverse, repeat_x, repeat_y, smooth } => {
                Source::Image(Box::new(ImageSource { px: &px[..], w: *w, h: *h, inverse: *inverse, repeat_x: *repeat_x, repeat_y: *repeat_y, bounds: None, smooth: *smooth }))
            }
        }
    }
}

/// The font of a context: the value of `font` as the context gives it back, and what the Text interface needs. The
/// states of a context share it. A font of a script owns a part of the budget of the canvases for its text and for
/// its families.
#[derive(Debug)]
pub struct Font {
    pub text: String,
    pub families: List<String>,
    pub size: f32,
    pub weight: u16,
    pub italic: bool,
    _charge: Option<Charge>,
}

impl Default for Font {
    fn default() -> Font {
        Font { text: "10px sans-serif".to_string(), families: List::from(vec!["sans-serif".to_string()]), size: 10.0, weight: 400, italic: false, _charge: None }
    }
}

/// The mask of a clipping region: for each pixel of the bitmap, the part that is in the region (0 to 255).
pub struct Clip {
    pub mask: Vec<u8>,
    _charge: Charge,
}

/// The drawing state: the part of a context that `save()` keeps.
#[derive(Clone)]
pub struct State {
    /// The current transformation matrix.
    pub ctm: Mat,
    pub fill: Style,
    pub stroke: Style,
    pub alpha: f32,
    pub op: Op,
    pub line_width: f32,
    pub cap: Cap,
    pub join: Join,
    pub miter_limit: f32,
    pub dashes: Rc<[f32]>,
    pub dash_offset: f32,
    pub shadow_color: Color,
    pub shadow_blur: f32,
    pub shadow_x: f32,
    pub shadow_y: f32,
    pub smoothing: bool,
    pub quality: &'static str,
    pub font: Rc<Font>,
    pub align: &'static str,
    pub baseline: &'static str,
    pub direction: &'static str,
    pub letter_spacing: f32,
    pub word_spacing: f32,
    pub clip: Option<Rc<Clip>>,
    /// The value of `filter` as the context gives it back.
    pub filter_text: Rc<str>,
    /// The functions of `filter`. Empty for `none` and for a list with `url()`: a canvas draws no SVG filter.
    pub filter: Rc<[crate::paint::Filter]>,
}

impl Default for State {
    fn default() -> State {
        State {
            ctm: Mat::IDENTITY,
            fill: Style::Color(Color::BLACK),
            stroke: Style::Color(Color::BLACK),
            alpha: 1.0,
            op: Op::SourceOver,
            line_width: 1.0,
            cap: Cap::Butt,
            join: Join::Miter,
            miter_limit: 10.0,
            dashes: Rc::from(Vec::new()),
            dash_offset: 0.0,
            shadow_color: Color::TRANSPARENT,
            shadow_blur: 0.0,
            shadow_x: 0.0,
            shadow_y: 0.0,
            smoothing: true,
            quality: "low",
            font: Rc::new(Font::default()),
            align: "start",
            baseline: "alphabetic",
            direction: "inherit",
            letter_spacing: 0.0,
            word_spacing: 0.0,
            clip: None,
            filter_text: Rc::from("none"),
            filter: Rc::from(Vec::new()),
        }
    }
}

/// A thing that a context tells the page one time, as a warning in the console log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Warn {
    Size,
    Memory,
    Path,
    States,
    Dashes,
    Stops,
    Shadow,
    Work,
    Text,
    NoOutlines,
    Filter,
}

impl Warn {
    fn text(self) -> String {
        match self {
            Warn::Size => format!("A canvas is larger than {MAX_PIXELS} pixels or has a side longer than {MAX_SIDE} pixels: it has no bitmap, and each draw does nothing."),
            Warn::Memory => "The canvases of the page hold too much memory (the limit of the page, or one half of it for the frames of other origins): a canvas lost its context, and each draw on it does nothing.".to_string(),
            Warn::Path => format!("A path of a canvas has more than {} segments: the page dropped the segments over the limit.", path::MAX_SEGMENTS),
            Warn::States => format!("A canvas context has {MAX_STATES} saved states: save() did nothing."),
            Warn::Dashes => format!("A dash list of a canvas has more than {MAX_DASHES} items: setLineDash() did nothing."),
            Warn::Stops => format!("A gradient of a canvas has {MAX_STOPS} color stops: addColorStop() did nothing."),
            Warn::Shadow => "The shadow of a shape on a canvas needs a buffer that is too large: the page did not draw the shadow.".to_string(),
            Warn::Work => "A shape on a canvas has too many lines: the page drew a part of it.".to_string(),
            Warn::Text => format!("The text of a canvas call has more than {MAX_TEXT_BYTES} bytes: the page did not draw or measure it."),
            Warn::NoOutlines => "The host gives no outlines of text (TextHost::outline): fillText() and strokeText() of a canvas draw nothing.".to_string(),
            Warn::Filter => format!("The filter of a draw on a canvas needs a buffer of more than {} pixels: the page drew the shape without the filter.", crate::filter::MAX_PIXELS),
        }
    }
}

/// The host data of a `CanvasRenderingContext2D` object.
pub struct Context {
    /// The `canvas` element or the `OffscreenCanvas` object.
    pub canvas: Value,
    pub width: u32,
    pub height: u32,
    /// RGBA without premultiplied alpha. `None`: no draw and no read needed the bitmap yet. All its pixels are
    /// then transparent black (opaque black for a context without alpha).
    px: Option<Rc<Vec<u8>>>,
    charge: Option<Charge>,
    held: Rc<Budget>,
    /// True if a foreign document made the context (`Budget`). The context keeps this value: a script moves a
    /// node only between documents of one origin, so the value stays correct while the document of the page lives.
    foreign: bool,
    /// True if the bitmap is larger than the limits: the canvas has no bitmap.
    pub broken: bool,
    /// True after the page had no memory for the context (`isContextLost()`).
    pub lost: bool,
    /// True for a context with `alpha: false`: the alpha of each pixel is 1.
    pub opaque: bool,
    /// The origin-clean flag: false after a draw of an image from another origin.
    pub clean: bool,
    /// A number that changes with each change of the bitmap.
    pub version: u64,
    pub state: State,
    pub stack: Vec<State>,
    /// The current default path, in the coordinates of the bitmap.
    pub path: Path,
    warned: u32,
    /// The version that the page knows (`take_change`).
    reported: u64,
    /// The warnings that the page did not put into the console log yet.
    pub warnings: Vec<String>,
    /// True after the page had no memory for this context, until the page asked the collector to run.
    pub wants_collection: bool,
    /// The work of the draws that the task did not get as steps yet (`crate::js::canvas::done`).
    pub work: Work,
    /// The context of an `OffscreenCanvas` with a placeholder: the placeholder shows the frames of this bitmap.
    pub(crate) link: Option<Rc<bitmap::Surface>>,
}

impl HostObject for Context {
    fn trace(&self, tracer: &mut Tracer) {
        tracer.mark(self.canvas);
        for state in self.stack.iter().chain([&self.state]) {
            for style in [&state.fill, &state.stroke] {
                if let Style::Gradient(v) | Style::Pattern(v) = style {
                    tracer.mark(*v);
                }
            }
        }
    }
}

/// The value of the `width` or the `height` attribute of a `canvas` element: a non-negative integer, or the default.
fn dimension(value: Option<&str>, default: u32) -> u32 {
    match value.and_then(crate::microsyntax::parse_non_negative_integer) {
        Some(n) if n <= i32::MAX as i64 => n as u32,
        _ => default,
    }
}

/// The size of the bitmap of a `canvas` element, from its attributes.
pub fn element_size(dom: &crate::dom::Dom, node: crate::dom::NodeId) -> (u32, u32) {
    use crate::dom::DomTree;
    (dimension(dom.attr(node, "width"), 300), dimension(dom.attr(node, "height"), 150))
}

/// The context of a `canvas` element, if a script asked for it.
pub fn context_of(dom: &crate::dom::Dom, node: crate::dom::NodeId) -> Option<&Context> {
    dom.host_data::<Context>(crate::js::node::slot(dom, node.value(), crate::js::node::SLOT_CANVAS))
}

/// The pixels that a `canvas` element shows: the pixels, the width, the height, and a number that changes with
/// the pixels. They come from the bitmap of the 2D context, from the output bitmap of the
/// `ImageBitmapRenderingContext`, or from the last frame of the `OffscreenCanvas` of a placeholder.
/// `None`: the element shows nothing.
pub(crate) fn shown(dom: &crate::dom::Dom, node: crate::dom::NodeId) -> Option<(Rc<Vec<u8>>, u32, u32, u64)> {
    let slot = crate::js::node::slot(dom, node.value(), crate::js::node::SLOT_CANVAS);
    if let Some(c) = dom.host_data::<Context>(slot) {
        return Some((c.pixels()?.clone(), c.width, c.height, c.version));
    }
    if let Some(r) = dom.host_data::<bitmap::Renderer>(slot) {
        return Some((r.px.clone()?, r.width, r.height, r.version));
    }
    let surface = &dom.host_data::<bitmap::Placeholder>(slot)?.surface;
    let (px, width, height) = surface.shown()?;
    Some((px, width, height, surface.version()))
}

/// The `width` or the `height` attribute of an element changed. The context of a `canvas` element gets a new
/// bitmap and its default state, also if the value of the attribute is the same.
pub(crate) fn size_attr_changed(vm: &mut gloria_js::Vm, node: crate::dom::NodeId) {
    use crate::dom::DomTree;
    if !vm.is_html(node, "canvas") {
        return;
    }
    let (width, height) = element_size(vm, node);
    let context = crate::js::node::slot(vm, node.value(), crate::js::node::SLOT_CANVAS);
    if let Some(c) = vm.host_data_mut::<Context>(context) {
        c.set_size(width, height);
        // This function gives no error. The interpreter stops the task at its next check of the steps.
        let steps = crate::js::canvas::report(vm, context);
        vm.steps = vm.steps.saturating_add(steps);
    } else if vm.host_data::<bitmap::Renderer>(context).is_some() {
        // The output bitmap becomes transparent black with the new size.
        crate::js::offscreen::set_output(vm, context, None);
    }
}

/// True if a canvas of this size has no bitmap.
pub fn over_limits(width: u32, height: u32) -> bool {
    width > MAX_SIDE || height > MAX_SIDE || width as usize * height as usize > MAX_PIXELS
}

pub fn color_source(c: Color) -> Source<'static> {
    let a = c.a as f32 / 255.0;
    Source::Solid([c.r as f32 / 255.0 * a, c.g as f32 / 255.0 * a, c.b as f32 / 255.0 * a, a])
}

fn rect_polygon(x: f64, y: f64, w: f64, h: f64) -> Vec<(f32, f32)> {
    vec![(x as f32, y as f32), ((x + w) as f32, y as f32), ((x + w) as f32, (y + h) as f32), (x as f32, (y + h) as f32)]
}

impl Context {
    pub fn new(canvas: Value, width: u32, height: u32, opaque: bool, held: Rc<Budget>, foreign: bool) -> Context {
        let mut context = Context {
            canvas,
            width,
            height,
            px: None,
            charge: None,
            held,
            foreign,
            broken: false,
            lost: false,
            opaque,
            clean: true,
            version: 0,
            state: State::default(),
            stack: Vec::new(),
            path: Path::default(),
            warned: 0,
            reported: 0,
            warnings: Vec::new(),
            wants_collection: false,
            work: Work::default(),
            link: None,
        };
        context.set_size(width, height);
        context
    }

    pub fn warn(&mut self, what: Warn) {
        let bit = 1 << what as u32;
        if self.warned & bit == 0 {
            self.warned |= bit;
            self.warnings.push(what.text());
        }
    }

    /// True if the bitmap changed after the last call.
    pub fn take_change(&mut self) -> bool {
        let changed = self.reported != self.version;
        self.reported = self.version;
        changed
    }

    /// Sets the size of the bitmap. The bitmap becomes transparent black, and the context gets its default state.
    pub fn set_size(&mut self, width: u32, height: u32) {
        (self.width, self.height) = (width, height);
        // A new size gives a new bitmap: a context that lost its bitmap works again.
        self.lost = false;
        self.broken = over_limits(width, height);
        if self.broken {
            self.warn(Warn::Size);
        }
        self.reset();
    }

    /// `reset()`: clears the bitmap, the path, the stack, and the state.
    pub fn reset(&mut self) {
        self.px = None;
        self.charge = None;
        self.state = State::default();
        self.stack.clear();
        self.path.clear();
        self.version += 1;
        // A context without alpha shows opaque black before the first draw: it makes its bitmap now.
        if self.opaque {
            self.pixels_mut();
        }
    }

    /// True if a draw can change the bitmap.
    pub fn drawable(&self) -> bool {
        !self.broken && !self.lost && self.width > 0 && self.height > 0
    }

    fn lose(&mut self) {
        self.lost = true;
        self.wants_collection = true;
        self.px = None;
        self.charge = None;
        self.state.clip = None;
        for state in &mut self.stack {
            state.clip = None;
        }
        self.warn(Warn::Memory);
        self.version += 1;
    }

    /// The bitmap, for a change. The first call makes the bitmap.
    fn pixels_mut(&mut self) -> Option<&mut Vec<u8>> {
        if !self.drawable() {
            return None;
        }
        // The offer for the placeholder shares the pixels. It goes away before the change, so the change makes
        // no copy; the context makes the offer again after the change (`crate::js::canvas::report`).
        if let Some(link) = &self.link {
            link.withdraw();
        }
        if self.px.is_none() {
            let bytes = self.width as usize * self.height as usize * 4;
            let Some(charge) = Charge::take(&self.held, bytes, self.foreign) else {
                self.lose();
                return None;
            };
            let mut px = vec![0u8; bytes];
            if self.opaque {
                for p in px.as_chunks_mut::<4>().0 {
                    p[3] = 255;
                }
            }
            self.work.copy(bytes);
            (self.px, self.charge) = (Some(Rc::new(px)), Some(charge));
        }
        let px = self.px.as_mut()?;
        if Rc::strong_count(px) > 1 {
            // A pattern or a draw has the pixels: the change makes a copy.
            self.work.copy(px.len());
        }
        Some(Rc::make_mut(px))
    }

    /// The pixels of the bitmap as they are now. The bitmap copies itself before its next change, so the
    /// result stays as it is. `None`: the canvas has no bitmap.
    pub fn snapshot(&mut self) -> Option<Rc<Vec<u8>>> {
        self.pixels_mut()?;
        self.px.clone()
    }

    /// The pixels, if a draw or a read made the bitmap.
    pub fn pixels(&self) -> Option<&Rc<Vec<u8>>> {
        self.px.as_ref()
    }

    /// `transferToImageBitmap()`: gives the pixels and their part of the budget away. The bitmap of the context
    /// is transparent black after the call, and the drawing state stays. `None`: the canvas has no bitmap.
    pub(crate) fn take_bitmap(&mut self) -> Option<(Rc<Vec<u8>>, Charge)> {
        self.pixels_mut()?;
        let taken = self.px.take().zip(self.charge.take());
        self.version += 1;
        if self.opaque {
            self.pixels_mut();
        }
        taken
    }

    /// Gives the context the font of a script. `text` is the value that `font` gives back. The font takes its bytes
    /// from the budget of the canvases. Returns false if the page has no memory for them: the font did not change.
    pub(crate) fn set_font(&mut self, text: String, families: List<String>, size: f32, weight: u16, italic: bool) -> bool {
        let block = crate::layout::meter::BLOCK;
        let names: usize = families.iter().map(|f| std::mem::size_of::<String>() + f.capacity() + block).sum();
        let bytes = std::mem::size_of::<Font>() + text.capacity() + names + 4 * block;
        let Some(charge) = Charge::take(&self.held, bytes, self.foreign) else { return false };
        self.state.font = Rc::new(Font { text, families, size, weight, italic, _charge: Some(charge) });
        true
    }

    pub fn save(&mut self) {
        if self.stack.len() >= MAX_STATES {
            self.warn(Warn::States);
            return;
        }
        self.stack.push(self.state.clone());
    }

    pub fn restore(&mut self) {
        if let Some(state) = self.stack.pop() {
            self.state = state;
        }
    }

    /// The paint of a style. `None`: the draw does nothing. The flag is false for a pattern whose image is from
    /// another origin. `gradient` or `pattern` is the host data of the object of the style.
    pub fn paint_of(state: &State, gradient: Option<&GradientObj>, pattern: Option<&PatternObj>, style: &Style) -> Option<(Paint, bool)> {
        match style {
            Style::Color(c) => Some((Paint::Fixed(color_source(*c)), true)),
            Style::Gradient(_) => Some((Paint::Fixed(gradient?.source(&state.ctm.invert()?)), true)),
            Style::Pattern(_) => {
                let p = pattern?;
                let inverse = p.tf.invert()?.then(&state.ctm.invert()?);
                Some((Paint::Pattern { px: p.px.clone(), w: p.w as usize, h: p.h as usize, inverse: inverse.tf(), repeat_x: p.repeat_x, repeat_y: p.repeat_y, smooth: state.smoothing }, p.clean))
            }
        }
    }

    fn shadow(&self) -> Option<Shadow> {
        let s = &self.state;
        if s.shadow_color.a == 0 || (s.shadow_blur == 0.0 && s.shadow_x == 0.0 && s.shadow_y == 0.0) {
            return None;
        }
        let Source::Solid(color) = color_source(s.shadow_color) else { return None };
        Some(Shadow { color, blur: s.shadow_blur, dx: s.shadow_x, dy: s.shadow_y })
    }

    /// Draws a shape on the bitmap through the clipping region, with the filter of the state (HTML, "Drawing
    /// model"): the shape goes into a buffer, the filter applies to the buffer, and the buffer is the shape and
    /// the source of the draw with the shadow, the alpha, the operator, and the clip.
    fn paint_filtered(&mut self, shape: &Shape, source: &Source, shadow: Option<Shadow>) {
        let filters = self.state.filter.clone();
        let (op, alpha) = (self.state.op, self.state.alpha);
        if filters.is_empty() {
            return self.paint(shape, source, shadow, op, alpha);
        }
        // A shape without points draws nothing, but an operator such as `copy` still clears the bitmap.
        let Some(b) = shape.bounds() else { return self.paint(shape, source, shadow, op, alpha) };
        // The part of the plane that the filter can bring into the bitmap: the shape and the reach of the filter,
        // inside the bitmap and the reach around it.
        let m = crate::filter::reach(&filters, [1.0, 0.0, 0.0, 1.0]) as i64;
        let edge = |v: f32| v.clamp(-1e9, 1e9) as i64;
        let (w, h) = (self.width as i64, self.height as i64);
        let (x0, y0) = ((edge(b[0].floor()) - m).max(-m), (edge(b[1].floor()) - m).max(-m));
        let (x1, y1) = ((edge(b[2].ceil()) + m).min(w + m), (edge(b[3].ceil()) + m).min(h + m));
        if x0 >= x1 || y0 >= y1 {
            return self.paint(shape, source, shadow, op, alpha);
        }
        let (bw, bh) = ((x1 - x0) as usize, (y1 - y0) as usize);
        if bw.saturating_mul(bh) > crate::filter::MAX_PIXELS {
            self.warn(Warn::Filter);
            return self.paint(shape, source, shadow, op, alpha);
        }
        if !self.drawable() || !self.work.take(crate::filter::cost(&filters, bw * bh)) {
            return;
        }
        let mut buffer = vec![0u8; bw * bh * 4];
        let mut lines = MAX_WORK;
        let mut target = Target { w: bw, h: bh, px: &mut buffer, clip: None, op: Op::SourceOver, alpha: 1.0, origin: (x0, y0) };
        paint::draw(&mut target, shape, source, None, &mut self.work, &mut lines);
        if lines == 0 {
            self.warn(Warn::Work);
        }
        crate::filter::apply(&filters, &mut buffer, bw, bh, false, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], crate::filter::Edge::Transparent);
        let image = ImageSource {
            px: &buffer,
            w: bw,
            h: bh,
            inverse: crate::svg::Tf::translate(-x0 as f32, -y0 as f32),
            repeat_x: false,
            repeat_y: false,
            bounds: None,
            smooth: false,
        };
        let area = Shape { polygons: vec![rect_polygon(x0 as f64, y0 as f64, bw as f64, bh as f64)], tf: crate::svg::Tf::IDENTITY, even_odd: false };
        self.paint(&area, &Source::Image(Box::new(image)), shadow, op, alpha);
    }

    /// Draws a shape on the bitmap through the clipping region.
    fn paint(&mut self, shape: &Shape, source: &Source, shadow: Option<Shadow>, op: Op, alpha: f32) {
        let clip = self.state.clip.clone();
        let (w, h, opaque) = (self.width as usize, self.height as usize, self.opaque);
        if self.pixels_mut().is_none() {
            return;
        }
        let Context { px: Some(px), work, .. } = self else { return };
        let px = Rc::make_mut(px);
        let mut target = Target { w, h, px: &mut px[..], clip: clip.as_ref().map(|c| &c.mask[..]), op, alpha, origin: (0, 0) };
        let mut lines = MAX_WORK;
        let shadow_ok = paint::draw(&mut target, shape, source, shadow.as_ref(), work, &mut lines);
        if opaque {
            work.copy(px.len());
            for p in px.as_chunks_mut::<4>().0 {
                if p[3] != 255 {
                    // The color over black.
                    let a = p[3] as u32;
                    *p = [((p[0] as u32 * a + 127) / 255) as u8, ((p[1] as u32 * a + 127) / 255) as u8, ((p[2] as u32 * a + 127) / 255) as u8, 255];
                }
            }
        }
        if !shadow_ok {
            self.warn(Warn::Shadow);
        }
        if lines == 0 {
            self.warn(Warn::Work);
        }
        self.version += 1;
    }

    fn fill_shape(&mut self, segs: &[Seg], even_odd: bool) -> Shape {
        let mut budget = MAX_POINTS;
        let subs = flatten(segs, TOLERANCE, &mut budget);
        self.work.take((MAX_POINTS - budget) as u64 * paint::POINT_WORK);
        if budget == 0 {
            self.warn(Warn::Work);
        }
        Shape { polygons: subs.into_iter().map(|s| s.pts).collect(), tf: crate::svg::Tf::IDENTITY, even_odd }
    }

    /// The shape of the stroke of a path with the line styles of the state. `None`: the transform has no inverse.
    fn stroke_shape(&mut self, segs: &[Seg]) -> Option<Shape> {
        let s = &self.state;
        let inverse = s.ctm.invert()?;
        let mut budget = MAX_POINTS;
        // A subpath with one point has no line: it has no stroke.
        let subs: Vec<Sub> = flatten(segs, TOLERANCE, &mut budget)
            .into_iter()
            .filter(|sub| sub.pts.len() > 1)
            .map(|sub| Sub {
                pts: sub
                    .pts
                    .iter()
                    .map(|p| {
                        let q = inverse.apply(p.0 as f64, p.1 as f64);
                        (q.0 as f32, q.1 as f32)
                    })
                    .collect(),
                closed: sub.closed,
            })
            .collect();
        let tf = s.ctm.tf();
        let style = StrokeStyle { width: s.line_width, cap: s.cap, join: s.join, miter_limit: s.miter_limit, dashes: s.dashes.to_vec(), dash_offset: s.dash_offset };
        let polygons = stroke(&subs, &style, TOLERANCE / tf.mean_scale().max(1e-6), &mut budget);
        self.work.take((MAX_POINTS - budget) as u64 * if style.dashes.is_empty() { paint::POINT_WORK } else { paint::DASH_POINT_WORK });
        if budget == 0 {
            self.warn(Warn::Work);
        }
        Some(Shape { polygons, tf, even_odd: false })
    }

    /// Fills a path that is in the coordinates of the bitmap.
    pub fn fill_segs(&mut self, segs: &[Seg], even_odd: bool, source: &Source) {
        if !self.drawable() {
            return;
        }
        let shape = self.fill_shape(segs, even_odd);
        self.paint_filtered(&shape, source, self.shadow());
    }

    /// Strokes a path that is in the coordinates of the bitmap.
    pub fn stroke_segs(&mut self, segs: &[Seg], source: &Source) {
        if !self.drawable() {
            return;
        }
        let Some(shape) = self.stroke_shape(segs) else { return };
        self.paint_filtered(&shape, source, self.shadow());
    }

    /// `clearRect()`: the pixels of the rectangle in the clipping region become transparent black.
    pub fn clear_rect(&mut self, x: f64, y: f64, w: f64, h: f64) {
        // A canvas without a bitmap is transparent black already.
        if !self.drawable() || self.px.is_none() {
            return;
        }
        let shape = Shape { polygons: vec![rect_polygon(x, y, w, h)], tf: self.state.ctm.tf(), even_odd: false };
        self.paint(&shape, &Source::Solid([0.0, 0.0, 0.0, 1.0]), None, Op::DestinationOut, 1.0);
    }

    /// `clip()`: the clipping region becomes its intersection with a path in the coordinates of the bitmap.
    pub fn clip_segs(&mut self, segs: &[Seg], even_odd: bool) {
        if !self.drawable() {
            return;
        }
        let (w, h) = (self.width as usize, self.height as usize);
        let Some(charge) = Charge::take(&self.held, w * h, self.foreign) else {
            self.lose();
            return;
        };
        let shape = self.fill_shape(segs, even_odd);
        let mut lines = MAX_WORK;
        let mask = paint::clip_mask(w, h, &shape, self.state.clip.as_ref().map(|c| &c.mask[..]), &mut self.work, &mut lines);
        if lines == 0 {
            self.warn(Warn::Work);
        }
        self.state.clip = Some(Rc::new(Clip { mask, _charge: charge }));
    }

    /// `drawImage()`: draws the part `source` of an image (x, y, width, height in pixels of the image) into the
    /// rectangle `dest` of the coordinates of the context. The widths and the heights are more than zero.
    pub fn draw_image(&mut self, px: &[u8], size: (u32, u32), source: [f64; 4], dest: [f64; 4]) {
        if !self.drawable() {
            return;
        }
        let Some(inverse) = self.state.ctm.invert() else { return };
        let [sx, sy, sw, sh] = source;
        let [dx, dy, dw, dh] = dest;
        let to_image = Mat { a: sw / dw, b: 0.0, c: 0.0, d: sh / dh, e: sx - dx * sw / dw, f: sy - dy * sh / dh };
        let image = ImageSource {
            px,
            w: size.0 as usize,
            h: size.1 as usize,
            inverse: to_image.then(&inverse).tf(),
            repeat_x: false,
            repeat_y: false,
            bounds: Some([sx as f32, sy as f32, (sx + sw) as f32, (sy + sh) as f32]),
            smooth: self.state.smoothing,
        };
        let shape = Shape { polygons: vec![rect_polygon(dx, dy, dw, dh)], tf: self.state.ctm.tf(), even_odd: false };
        self.paint_filtered(&shape, &Source::Image(Box::new(image)), self.shadow());
    }

    /// `getImageData()`: the pixels of a rectangle of the bitmap. A pixel outside of the bitmap is transparent black.
    pub fn get_image_data(&mut self, sx: i64, sy: i64, sw: usize, sh: usize) -> Vec<u8> {
        let mut out = vec![0u8; sw * sh * 4];
        // The bytes go into the buffer of the result one more time.
        self.work.copy(out.len() * 2);
        let (w, h) = (self.width as i64, self.height as i64);
        let (opaque, broken) = (self.opaque, !self.drawable());
        // The part of the rectangle that is in the bitmap.
        let (x0, x1) = (sx.clamp(0, w), sx.saturating_add(sw as i64).clamp(0, w));
        let (y0, y1) = (sy.clamp(0, h), sy.saturating_add(sh as i64).clamp(0, h));
        if x1 <= x0 || y1 <= y0 || broken {
            return out;
        }
        match &self.px {
            Some(px) => {
                for y in y0..y1 {
                    let from = (y * w + x0) as usize * 4;
                    let to = ((y - sy) as usize * sw + (x0 - sx) as usize) * 4;
                    let count = (x1 - x0) as usize * 4;
                    out[to..to + count].copy_from_slice(&px[from..from + count]);
                }
            }
            None if opaque => {
                for y in y0..y1 {
                    for x in x0..x1 {
                        out[((y - sy) as usize * sw + (x - sx) as usize) * 4 + 3] = 255;
                    }
                }
            }
            None => {}
        }
        out
    }

    /// `putImageData()`: copies the part `dirty` (x, y, width, height) of an image of `iw` by `ih` pixels to the
    /// bitmap. The pixel (0, 0) of the image goes to (`dx`, `dy`). The copy ignores the state of the context.
    pub fn put_image_data(&mut self, data: &[u8], iw: usize, ih: usize, dx: i64, dy: i64, dirty: [i64; 4]) {
        let (w, h, opaque) = (self.width as i64, self.height as i64, self.opaque);
        let [mut x0, mut y0, dw, dh] = dirty;
        let (mut x1, mut y1) = (x0.saturating_add(dw).min(iw as i64), y0.saturating_add(dh).min(ih as i64));
        // Only the part that goes into the bitmap.
        x0 = x0.max(0).max(-dx);
        y0 = y0.max(0).max(-dy);
        x1 = x1.min(w.saturating_sub(dx));
        y1 = y1.min(h.saturating_sub(dy));
        if x1 <= x0 || y1 <= y0 || data.len() < iw * ih * 4 {
            return;
        }
        self.work.copy((x1 - x0) as usize * (y1 - y0) as usize * if opaque { 16 } else { 4 });
        let Some(px) = self.pixels_mut() else { return };
        for y in y0..y1 {
            let from = (y as usize * iw + x0 as usize) * 4;
            let to = ((y + dy) * w + x0 + dx) as usize * 4;
            let count = (x1 - x0) as usize * 4;
            px[to..to + count].copy_from_slice(&data[from..from + count]);
            if opaque {
                for p in px[to..to + count].as_chunks_mut::<4>().0 {
                    let a = p[3] as u32;
                    *p = [((p[0] as u32 * a + 127) / 255) as u8, ((p[1] as u32 * a + 127) / 255) as u8, ((p[2] as u32 * a + 127) / 255) as u8, 255];
                }
            }
        }
        self.version += 1;
    }

    /// `isPointInPath()`: the point is in the coordinates of the bitmap, as the path is.
    pub fn point_in_path(&mut self, segs: &[Seg], x: f64, y: f64, even_odd: bool) -> bool {
        let mut budget = MAX_POINTS;
        let subs = flatten(segs, TOLERANCE, &mut budget);
        self.work.take((MAX_POINTS - budget) as u64 * paint::POINT_WORK);
        path::contains(&subs, x as f32, y as f32, even_odd)
    }

    /// `isPointInStroke()`.
    pub fn point_in_stroke(&mut self, segs: &[Seg], x: f64, y: f64) -> bool {
        let Some(inverse) = self.state.ctm.invert() else { return false };
        let Some(shape) = self.stroke_shape(segs) else { return false };
        let (ux, uy) = inverse.apply(x, y);
        shape.polygons.into_iter().any(|pts| path::contains(&[Sub { pts, closed: true }], ux as f32, uy as f32, false))
    }

    /// The bitmap as a file. `None`: the canvas has no bitmap, or it has no pixels.
    pub fn file(&mut self, format: FileFormat) -> Option<Vec<u8>> {
        if !self.drawable() {
            return None;
        }
        self.work.take(self.width as u64 * self.height as u64 * 4 * paint::ENCODE_WORK);
        match &self.px {
            Some(px) => format.encode(px, self.width, self.height),
            // No draw made the bitmap: the file has the pixels that the bitmap would have.
            None => {
                let mut px = vec![0u8; self.width as usize * self.height as usize * 4];
                if self.opaque {
                    px.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
                }
                format.encode(&px, self.width, self.height)
            }
        }
    }
}

/// The format of the file of a canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FileFormat {
    Png,
    /// With the quality, from 0 to 1.
    Jpeg(f64),
}

impl FileFormat {
    /// The format of a MIME type. A type that the page does not write gives PNG, as the HTML Standard says.
    pub fn of(mime_type: &str, quality: Option<f64>) -> FileFormat {
        match mime_type.eq_ignore_ascii_case("image/jpeg") {
            true => FileFormat::Jpeg(quality.unwrap_or(jpeg::DEFAULT_QUALITY)),
            false => FileFormat::Png,
        }
    }

    pub fn mime_type(self) -> &'static str {
        match self {
            FileFormat::Png => "image/png",
            FileFormat::Jpeg(_) => "image/jpeg",
        }
    }

    /// Encodes RGBA pixels without premultiplied alpha.
    pub fn encode(self, rgba: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
        match self {
            FileFormat::Png => png::encode(rgba, width, height),
            FileFormat::Jpeg(quality) => jpeg::encode(rgba, width, height, quality),
        }
    }
}

/// Encodes RGBA pixels without premultiplied alpha as a PNG file.
pub fn encode_png(rgba: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    png::encode(rgba, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(w: u32, h: u32) -> Context {
        Context::new(Value::UNDEFINED, w, h, false, Rc::new(budget()), false)
    }

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Vec<Seg> {
        vec![Seg::Move(x, y), Seg::Line(x + w, y), Seg::Line(x + w, y + h), Seg::Line(x, y + h), Seg::Close]
    }

    fn px(c: &mut Context, x: i64, y: i64) -> [u8; 4] {
        c.get_image_data(x, y, 1, 1).try_into().unwrap()
    }

    #[test]
    fn a_fill_writes_the_bytes_of_an_opaque_color() {
        let mut c = context(4, 4);
        c.fill_segs(&rect(1.0, 1.0, 2.0, 2.0), false, &color_source(Color::rgb(18, 52, 86)));
        assert_eq!(px(&mut c, 1, 1), [18, 52, 86, 255]);
        assert_eq!(px(&mut c, 0, 0), [0, 0, 0, 0]);
        assert_eq!(px(&mut c, -1, 9), [0, 0, 0, 0]);
        // A color with alpha over a transparent pixel keeps its channels.
        c.fill_segs(&rect(3.0, 3.0, 1.0, 1.0), false, &color_source(Color::rgba(200, 100, 50, 128)));
        assert_eq!(px(&mut c, 3, 3), [200, 100, 50, 128]);
    }

    #[test]
    fn the_bitmap_is_made_at_the_first_draw() {
        let held = Rc::new(budget());
        let mut c = Context::new(Value::UNDEFINED, 10, 10, false, held.clone(), false);
        assert_eq!(held.get(), 0);
        c.clear_rect(0.0, 0.0, 10.0, 10.0);
        assert_eq!(held.get(), 0);
        c.fill_segs(&rect(0.0, 0.0, 1.0, 1.0), false, &color_source(Color::BLACK));
        assert_eq!(held.get(), 400);
        // A new size frees the bitmap, and the drop of the context frees a new one.
        c.set_size(5, 5);
        assert_eq!(held.get(), 0);
        c.snapshot();
        assert_eq!(held.get(), 100);
        drop(c);
        assert_eq!(held.get(), 0);
    }

    #[test]
    fn a_canvas_over_the_limits_has_no_bitmap() {
        let mut c = context(MAX_SIDE + 1, 1);
        assert!(c.broken && !c.drawable());
        c.fill_segs(&rect(0.0, 0.0, 1.0, 1.0), false, &color_source(Color::BLACK));
        assert_eq!(px(&mut c, 0, 0), [0, 0, 0, 0]);
        assert!(c.file(FileFormat::Png).is_none());
        assert_eq!(c.warnings.len(), 1);
        let mut c = context(4097, 4097);
        assert!(c.broken);
        // The memory of the page: the second canvas loses its context.
        let held = Rc::new(budget());
        let _other = Charge::take(&held, MAX_PAGE_BYTES - 100, false);
        let mut c = Context::new(Value::UNDEFINED, 10, 10, false, held.clone(), false);
        c.fill_segs(&rect(0.0, 0.0, 1.0, 1.0), false, &color_source(Color::BLACK));
        assert!(c.lost && c.pixels().is_none());
        assert_eq!(held.get(), MAX_PAGE_BYTES - 100);
    }

    #[test]
    fn the_foreign_documents_hold_one_half_of_the_limit() {
        let held = Rc::new(budget());
        held.set_limit(1000);
        let mut far = Context::new(Value::UNDEFINED, 10, 10, false, held.clone(), true);
        far.snapshot();
        assert_eq!((held.get(), held.foreign()), (400, 400));
        // 400 more bytes do not fit in the half of the foreign documents. They fit for the page.
        let mut second = Context::new(Value::UNDEFINED, 10, 10, false, held.clone(), true);
        second.snapshot();
        assert!(second.lost);
        let mut own = Context::new(Value::UNDEFINED, 10, 10, false, held.clone(), false);
        own.snapshot();
        assert!(!own.lost);
        assert_eq!((held.get(), held.foreign()), (800, 400));
        // The mask of a clipping region has the class of its context, and each part goes back to its counter.
        far.clip_segs(&rect(0.0, 0.0, 2.0, 2.0), false);
        assert_eq!((held.get(), held.foreign()), (900, 500));
        drop(far);
        assert_eq!((held.get(), held.foreign()), (400, 0));
        // The total limit is also a limit for a foreign document.
        let mut large = Context::new(Value::UNDEFINED, 10, 15, false, held.clone(), false);
        large.snapshot();
        assert_eq!((held.get(), held.foreign()), (1000, 0));
        let mut far = Context::new(Value::UNDEFINED, 1, 1, false, held.clone(), true);
        far.snapshot();
        assert!(far.lost);
    }

    #[test]
    fn a_clip_limits_a_draw_and_restore_brings_the_old_region_back() {
        let mut c = context(4, 4);
        c.save();
        c.clip_segs(&rect(0.0, 0.0, 2.0, 4.0), false);
        c.clip_segs(&rect(0.0, 0.0, 4.0, 2.0), false);
        c.fill_segs(&rect(0.0, 0.0, 4.0, 4.0), false, &color_source(Color::BLACK));
        assert_eq!(px(&mut c, 1, 1)[3], 255);
        assert_eq!(px(&mut c, 3, 1)[3], 0);
        assert_eq!(px(&mut c, 1, 3)[3], 0);
        c.restore();
        c.fill_segs(&rect(0.0, 0.0, 4.0, 4.0), false, &color_source(Color::BLACK));
        assert_eq!(px(&mut c, 3, 3)[3], 255);
    }

    #[test]
    fn put_and_get_give_back_each_pixel() {
        let mut c = context(3, 2);
        let data: Vec<u8> = (0..24).map(|i| (i * 10 + 3) as u8).collect();
        c.put_image_data(&data, 3, 2, 0, 0, [0, 0, 3, 2]);
        assert_eq!(c.get_image_data(0, 0, 3, 2), data);
        // A dirty rectangle, and a place that is partly outside of the bitmap.
        let mut c = context(3, 2);
        c.put_image_data(&data, 3, 2, 1, 1, [1, 0, 2, 2]);
        assert_eq!(px(&mut c, 2, 1), [43, 53, 63, 73]);
        assert_eq!(px(&mut c, 1, 1), [0, 0, 0, 0]);
        // A context without alpha keeps the alpha 255.
        let mut c = Context::new(Value::UNDEFINED, 1, 1, true, Rc::new(budget()), false);
        assert_eq!(px(&mut c, 0, 0), [0, 0, 0, 255]);
        c.put_image_data(&[255, 255, 255, 128], 1, 1, 0, 0, [0, 0, 1, 1]);
        assert_eq!(px(&mut c, 0, 0), [128, 128, 128, 255]);
        c.clear_rect(0.0, 0.0, 1.0, 1.0);
        assert_eq!(px(&mut c, 0, 0), [0, 0, 0, 255]);
    }

    #[test]
    fn the_png_decodes_to_the_same_pixels() {
        let mut c = context(5, 3);
        let data: Vec<u8> = (0..60).map(|i| (i * 4 + 1) as u8).collect();
        c.put_image_data(&data, 5, 3, 0, 0, [0, 0, 5, 3]);
        let png = c.file(FileFormat::Png).unwrap();
        let image = crate::image::decode(&png).unwrap();
        assert_eq!((image.width, image.height), (5, 3));
        assert_eq!(image.rgba, data);
    }

    #[test]
    fn a_stroke_has_the_width_of_the_state_under_the_transform() {
        let mut c = context(20, 20);
        c.state.ctm = Mat { a: 2.0, b: 0.0, c: 0.0, d: 2.0, e: 0.0, f: 0.0 };
        c.state.line_width = 2.0;
        // A horizontal line at y = 10 of the bitmap: the stroke is 4 pixels high.
        c.stroke_segs(&[Seg::Move(2.0, 10.0), Seg::Line(18.0, 10.0)], &color_source(Color::BLACK));
        assert_eq!(px(&mut c, 10, 8)[3], 255);
        assert_eq!(px(&mut c, 10, 11)[3], 255);
        assert_eq!(px(&mut c, 10, 7)[3], 0);
        assert_eq!(px(&mut c, 10, 12)[3], 0);
        assert!(c.point_in_stroke(&[Seg::Move(2.0, 10.0), Seg::Line(18.0, 10.0)], 10.0, 11.5));
        assert!(!c.point_in_stroke(&[Seg::Move(2.0, 10.0), Seg::Line(18.0, 10.0)], 10.0, 12.5));
        // A subpath with one point has no stroke, also with round caps.
        let mut c = context(8, 8);
        c.state.cap = Cap::Round;
        c.state.line_width = 4.0;
        c.stroke_segs(&[Seg::Move(4.0, 4.0)], &color_source(Color::BLACK));
        assert_eq!(px(&mut c, 4, 4)[3], 0);
        c.stroke_segs(&[Seg::Move(4.0, 4.0), Seg::Line(4.0, 4.0)], &color_source(Color::BLACK));
        assert_eq!(px(&mut c, 4, 4)[3], 255);
    }

    #[test]
    fn draw_image_copies_and_scales() {
        let image = Rc::new(vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 128]);
        let mut c = context(4, 4);
        c.draw_image(&image, (2, 2), [0.0, 0.0, 2.0, 2.0], [1.0, 1.0, 2.0, 2.0]);
        assert_eq!(c.get_image_data(1, 1, 2, 2), *image);
        // Two times the size without a filter: each pixel of the image is four pixels.
        let mut c = context(4, 4);
        c.state.smoothing = false;
        c.draw_image(&image, (2, 2), [0.0, 0.0, 2.0, 2.0], [0.0, 0.0, 4.0, 4.0]);
        assert_eq!(px(&mut c, 1, 1), [255, 0, 0, 255]);
        assert_eq!(px(&mut c, 2, 1), [0, 255, 0, 255]);
        assert_eq!(px(&mut c, 3, 3), [255, 255, 255, 128]);
        // A source rectangle: only the pixel (1, 0) of the image, also with the filter.
        let mut c = context(4, 4);
        c.draw_image(&image, (2, 2), [1.0, 0.0, 1.0, 1.0], [0.0, 0.0, 4.0, 4.0]);
        assert_eq!(px(&mut c, 0, 0), [0, 255, 0, 255]);
        assert_eq!(px(&mut c, 3, 3), [0, 255, 0, 255]);
    }

    #[test]
    fn a_shadow_has_an_offset_and_a_blur() {
        let mut c = context(20, 20);
        c.state.shadow_color = Color::rgb(255, 0, 0);
        c.state.shadow_x = 8.0;
        c.fill_segs(&rect(2.0, 2.0, 4.0, 4.0), false, &color_source(Color::BLACK));
        assert_eq!(px(&mut c, 3, 3), [0, 0, 0, 255]);
        assert_eq!(px(&mut c, 11, 3), [255, 0, 0, 255]);
        assert_eq!(px(&mut c, 8, 3), [0, 0, 0, 0]);
        // A shape outside of the bitmap gives a shadow in the bitmap. The blur makes the side soft.
        let mut c = context(20, 20);
        c.state.shadow_color = Color::rgb(255, 0, 0);
        c.state.shadow_x = 30.0;
        c.state.shadow_blur = 4.0;
        c.fill_segs(&rect(-25.0, 5.0, 10.0, 10.0), false, &color_source(Color::BLACK));
        let middle = px(&mut c, 10, 10);
        assert!(middle[0] == 255 && middle[3] > 240, "{middle:?}");
        let side = px(&mut c, 5, 10)[3];
        assert!(side > 60 && side < 200, "{side}");
        assert_eq!(px(&mut c, 0, 0)[3], 0);
    }
}
