//! The bindings of the 2D context of a canvas: `HTMLCanvasElement`, `CanvasRenderingContext2D`, `CanvasGradient`,
//! `CanvasPattern`, and `Path2D`. The state and the pixels are in `crate::canvas`. `canvas.js` has the classes
//! that need no native state (`ImageData`, `TextMetrics`, `DOMMatrix`) and the methods that take a dictionary.
//! The context of an `OffscreenCanvas` (`OffscreenCanvasRenderingContext2D`) has the same host data and the same
//! functions; a worker has only that one. `offscreen.rs` has `OffscreenCanvas` and `ImageBitmap`.
//!
//! The security rule: a context has the origin-clean flag (`Context::clean`). A draw of an image from another
//! origin, of a canvas without the flag, or with a pattern of such a source clears the flag. `getImageData`,
//! `toDataURL`, and `toBlob` of a context without the flag throw a `SecurityError`. `picture` is the one
//! function that gives the pixels of an image source, and it gives the flag of the source with them.

use super::node::{set_slot, slot, SLOT_CANVAS};
use super::{arg, core, define, dom_err, js, string, with_core, Method, R};
use crate::canvas::path::{self, Mat, Path};
use crate::canvas::paint::{COPY_BYTES, ENCODE_WORK, PIXEL_WORK, POINT_WORK, WORK_PER_STEP};
use crate::budget::much_memory;
use crate::canvas::bitmap::{Bitmap, Placeholder, Renderer};
use crate::canvas::{Budget, Charge, Context, FileFormat, GradientObj, GradientShape, Paint, PathObj, PatternObj, Style, Warn, MAX_DASHES, MAX_PIXELS, MAX_TEXT_BYTES};
use crate::css::values::{parse_color, CssColor};
use crate::dom::{DomTree, NodeId};
use crate::geom::Color;
use crate::host::{FontMetrics, FontQuery, OutlineCommand, TextHost};
use crate::page::{CanvasImage, LogLevel};
use crate::svg::path::Seg;
use crate::svg::stroke::{Cap, Join};
use gloria_js::{JsResult, ObjId, Value, Vm};
use std::collections::HashMap;
use std::rc::Rc;

// ---- Helpers ----

/// The context of `this`. A value that is not a context gives a TypeError.
fn cx(vm: &mut Vm, this: Value) -> JsResult<&mut Context> {
    if vm.host_data::<Context>(this).is_none() {
        return vm.type_err("Illegal invocation");
    }
    let left = work_left(vm);
    let c = vm.host_data_mut::<Context>(this).expect("the value is a context");
    // A draw stops when the task has no steps left.
    c.work.set_left(left);
    Ok(c)
}

/// The work that the task can still do before it has no steps left (`crate::canvas::paint::Work`).
pub(crate) fn work_left(vm: &Vm) -> u64 {
    match vm.step_limit() {
        0 => u64::MAX,
        limit => limit.saturating_sub(vm.steps).saturating_mul(WORK_PER_STEP),
    }
}

/// Counts work that is not the work of a context as steps of the task. An error: the task has no steps left.
pub(crate) fn spend(vm: &mut Vm, work: u64) -> JsResult<()> {
    vm.tick(work.div_ceil(WORK_PER_STEP))
}

/// The memory of the canvases of the page, and true if the global scope of the current realm is foreign (a
/// foreign document, or a worker of one): its canvases hold at most one half of the memory
/// (`crate::canvas::Budget`).
pub(crate) fn memory(vm: &mut Vm) -> (Rc<Budget>, bool) {
    let foreign = super::worker::foreign(vm);
    (core(vm).map(|c| c.canvas_held.clone()).unwrap_or_else(|| Rc::new(crate::canvas::budget())), foreign)
}

/// Asks the collector to run when the canvases of the page hold much memory. The collector counts objects, and
/// a pattern or a context is one object with many bytes. Without this request, the objects that a script
/// dropped keep their bytes, and a page that makes one pattern for each frame comes to the limit of the page.
/// The request comes again only after the memory grew by one more part, so a page that uses much memory does
/// not collect at each call.
pub(crate) fn collect_if_much_memory(vm: &mut Vm) {
    let foreign = super::worker::foreign(vm);
    let Some(core) = core(vm) else { return };
    // The parts follow the limit of the host (`Page::set_canvas_limit`).
    let held = core.canvas_held.clone();
    let mut much = much_memory(held.get(), held.limit(), &mut core.canvas_collect_over);
    // The canvases of the foreign documents have their own part of the memory.
    much |= foreign && much_memory(held.foreign(), held.foreign_limit(), &mut core.canvas_collect_over_foreign);
    if much {
        vm.request_gc();
    }
}

/// Ends a call that can change the bitmap of a context: the page paints the canvas again, the console log gets
/// the warnings of the context, and the task gets the work of the call as steps. An error: the task has no
/// steps left.
pub(crate) fn done(vm: &mut Vm, this: Value) -> JsResult<()> {
    let steps = report(vm, this);
    vm.tick(steps)
}

/// The part of `done` that gives no error. Returns the steps of the work of the context.
pub(crate) fn report(vm: &mut Vm, this: Value) -> u64 {
    collect_if_much_memory(vm);
    let left = work_left(vm);
    let Some(c) = vm.host_data_mut::<Context>(this) else { return 0 };
    let (mut steps, over) = c.work.settle();
    if over {
        // A draw stopped: the task has no steps left.
        steps = steps.max(left / WORK_PER_STEP + 1);
    }
    let wants_collection = std::mem::take(&mut c.wants_collection);
    let changed = c.take_change();
    let warnings = std::mem::take(&mut c.warnings);
    // The placeholder of an `OffscreenCanvas` gets the pixels at the end of the task (`Core::commit_surfaces`).
    let offer = match &c.link {
        Some(link) if changed || link.wants_offer() => link.offer(c.pixels().cloned(), c.width, c.height, c.clean).then(|| link.clone()),
        _ => None,
    };
    if wants_collection {
        // The context got no memory: the objects that the script dropped give their memory to the next context.
        vm.request_gc();
    }
    if !changed && warnings.is_empty() && offer.is_none() {
        return steps;
    }
    if let Some(core) = core(vm) {
        if changed {
            core.canvas_epoch += 1;
        }
        core.surface_offers.extend(offer);
        for text in warnings {
            core.log(LogLevel::Warn, text);
        }
    }
    steps
}

/// The first `N` arguments as numbers. `None`: one of them is not finite, and the call does nothing.
fn nums<const N: usize>(vm: &mut Vm, args: &[Value], what: &str) -> JsResult<Option<[f64; N]>> {
    if args.len() < N {
        return vm.type_err(&format!("{what} needs {N} arguments"));
    }
    let mut out = [0.0; N];
    let mut finite = true;
    for (i, v) in out.iter_mut().enumerate() {
        *v = vm.to_number(args[i])?;
        finite &= v.is_finite();
    }
    Ok(finite.then_some(out))
}

/// The same for an argument of the type `double`: a number that is not finite gives a TypeError.
fn finite_nums<const N: usize>(vm: &mut Vm, args: &[Value], what: &str) -> JsResult<[f64; N]> {
    match nums::<N>(vm, args, what)? {
        Some(v) => Ok(v),
        None => vm.type_err(&format!("An argument of {what} is not a finite number")),
    }
}

pub(crate) fn css_color(text: &str) -> Option<CssColor> {
    let mut input = cssparser::ParserInput::new(text);
    let mut parser = cssparser::Parser::new(&mut input);
    let color = parse_color(&mut parser).ok()?;
    parser.expect_exhausted().ok()?;
    Some(color)
}

/// Parses a color for a context. `currentColor` is the computed color of the `canvas` element; it is black for
/// an `OffscreenCanvas`.
fn context_color(vm: &mut Vm, this: Value, text: &str) -> Option<Color> {
    Some(match css_color(text)? {
        color @ (CssColor::Current | CssColor::Expr(_)) => {
            let canvas = vm.host_data::<Context>(this).and_then(|c| NodeId::from_value(vm, c.canvas)).filter(|n| vm.is_connected(*n));
            // The style must be current. The global scope of a worker has no style.
            if canvas.is_some() {
                with_core(vm, |vm, core| core.update_layout(vm));
            }
            let style = canvas.and_then(|n| vm.style(n));
            color.in_scheme(style.is_some_and(|s| s.inherited.dark)).resolve(style.map_or(Color::BLACK, |s| s.color))
        }
        color => color.resolve(Color::BLACK),
    })
}

/// The serialization of a color: `#rrggbb` for an opaque color, `rgba(r, g, b, a)` for the others.
fn color_text(c: Color) -> String {
    if c.a == 255 {
        return format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b);
    }
    crate::css::color::legacy_text(c)
}

fn num(v: f64) -> Value {
    Value::num(v)
}

fn array(vm: &mut Vm, values: &[f64]) -> Value {
    Value::obj(vm.new_array(values.iter().map(|v| Value::num(*v)).collect()))
}

// ---- The canvas element ----

fn this_canvas(vm: &mut Vm, this: Value) -> JsResult<NodeId> {
    match NodeId::from_value(vm, this).filter(|n| vm.is_html(*n, "canvas")) {
        Some(n) => Ok(n),
        None => vm.type_err("Illegal invocation"),
    }
}

/// `canvas.getContext(type, options)`: the 2D context or the `ImageBitmapRenderingContext`. Each other type
/// gives `null`, and a canvas has one context: the type of another context gives `null` too.
fn get_context(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let node = this_canvas(vm, this)?;
    if args.is_empty() {
        return vm.type_err("getContext needs 1 argument");
    }
    let kind = string(vm, args[0])?;
    if vm.host_data::<Placeholder>(slot(vm, this, SLOT_CANVAS)).is_some() {
        return dom_err(vm, "InvalidStateError", "The canvas gave its control to an OffscreenCanvas");
    }
    let owner = Owner { canvas: this, existing: &|vm| slot(vm, this, SLOT_CANVAS), size: &|vm| crate::canvas::element_size(vm, node), link: None, proto: "CanvasRenderingContext2D" };
    make_context(vm, owner, &kind, arg(args, 1))
}

/// The canvas that asks for a context: a `canvas` element or an `OffscreenCanvas`.
pub(crate) struct Owner<'a> {
    pub canvas: Value,
    /// Reads the context of the canvas (`undefined`: it has none).
    pub existing: &'a dyn Fn(&Vm) -> Value,
    /// Reads the size of the bitmap of the canvas.
    pub size: &'a dyn Fn(&Vm) -> (u32, u32),
    /// The connection to the placeholder of the canvas.
    pub link: Option<Rc<crate::canvas::bitmap::Surface>>,
    /// The interface of the 2D context of the canvas.
    pub proto: &'a str,
}

/// Makes or gives the context of a canvas. The result is `null` for a type that is not implemented, and for a
/// type that is not the type of the context that the canvas has.
pub(crate) fn make_context(vm: &mut Vm, owner: Owner, kind: &str, options: Value) -> R {
    let Owner { canvas, existing, size, link, proto } = owner;
    if kind != "2d" && kind != "bitmaprenderer" {
        return Ok(Value::NULL);
    }
    let found = |vm: &Vm| {
        let context = existing(vm);
        match kind {
            _ if context.is_undefined() => None,
            "2d" if vm.host_data::<Context>(context).is_some() => Some(context),
            "bitmaprenderer" if vm.host_data::<Renderer>(context).is_some() => Some(context),
            _ => Some(Value::NULL),
        }
    };
    if let Some(context) = found(vm) {
        return Ok(context);
    }
    let mut opaque = false;
    if let Some(o) = options.as_obj() {
        let key = vm.key("alpha");
        let alpha = vm.get(o, key, options)?;
        opaque = !alpha.is_undefined() && !vm.to_boolean(alpha);
        // The getter of `alpha` can ask for the context of this canvas. A canvas has one context: a second one
        // would have its own bitmap and its own origin-clean flag.
        if let Some(context) = found(vm) {
            return Ok(context);
        }
    }
    let (width, height) = size(vm);
    if kind == "bitmaprenderer" {
        let proto = js(vm).proto("ImageBitmapRenderingContext");
        let renderer = Renderer { canvas, px: None, width, height, clean: true, charge: None, version: 0, link };
        let context = Value::obj(vm.new_host_object(proto, Box::new(renderer)));
        keep_context(vm, canvas, context);
        super::offscreen::output_changed(vm, context);
        return Ok(context);
    }
    let (held, foreign) = memory(vm);
    let proto = js(vm).proto(proto);
    let mut made = Context::new(canvas, width, height, opaque, held, foreign);
    made.link = link;
    let context = Value::obj(vm.new_host_object(proto, Box::new(made)));
    keep_context(vm, canvas, context);
    done(vm, context)?;
    Ok(context)
}

/// Puts a new context into its canvas: into the slot of a `canvas` element, or into the state of an `OffscreenCanvas`.
fn keep_context(vm: &mut Vm, canvas: Value, context: Value) {
    match super::offscreen::state_of(vm, canvas) {
        Some(state) => {
            if let Some(o) = vm.host_data_mut::<crate::canvas::bitmap::Offscreen>(state) {
                o.context = context;
            }
        }
        None => set_slot(vm, canvas, SLOT_CANVAS, context),
    }
}

/// The pixels that a context object of a canvas holds and that are not the bitmap of a 2D context: the output
/// bitmap of an `ImageBitmapRenderingContext`, or the frame of a placeholder. The result has the pixels (`None`:
/// transparent black with the size of the canvas), their size, and the origin-clean flag.
pub(crate) fn held_pixels(vm: &Vm, context: Value) -> Option<(Option<crate::canvas::bitmap::Shared>, bool)> {
    if let Some(r) = vm.host_data::<Renderer>(context) {
        return Some((r.px.clone().map(|px| (px, r.width, r.height)), r.clean));
    }
    let surface = &vm.host_data::<Placeholder>(context)?.surface;
    Some((surface.shown(), surface.clean()))
}

/// The file of the pixels of a canvas with the context object `context` (or `undefined`) and the size
/// `size`. `None`: the canvas has no pixels. A canvas that is not origin-clean gives a `SecurityError`.
pub(crate) fn file_of(vm: &mut Vm, context: Value, size: (u32, u32), format: FileFormat) -> JsResult<Option<Vec<u8>>> {
    if vm.host_data::<Context>(context).is_some() {
        let c = cx(vm, context)?;
        if !c.clean {
            return dom_err(vm, "SecurityError", "The canvas has pixels of an image from another origin");
        }
        let file = c.file(format);
        done(vm, context)?;
        return Ok(file);
    }
    let held = held_pixels(vm, context);
    if held.as_ref().is_some_and(|h| !h.1) {
        return dom_err(vm, "SecurityError", "The canvas has pixels of an image from another origin");
    }
    if let Some((px, w, h)) = held.and_then(|h| h.0) {
        spend(vm, px.len() as u64 * ENCODE_WORK)?;
        return Ok(format.encode(&px, w, h));
    }
    // A canvas without pixels is transparent black.
    let (w, h) = size;
    if w == 0 || h == 0 || crate::canvas::over_limits(w, h) {
        return Ok(None);
    }
    spend(vm, w as u64 * h as u64 * 4 * ENCODE_WORK)?;
    Ok(format.encode(&vec![0u8; w as usize * h as usize * 4], w, h))
}

/// The format that the arguments `type` and `quality` ask for. A quality that is not a number has no effect.
fn file_format(vm: &mut Vm, mime_type: Value, quality: Value) -> JsResult<FileFormat> {
    let mime_type = if mime_type.is_undefined() { String::new() } else { string(vm, mime_type)? };
    Ok(FileFormat::of(&mime_type, quality.as_num()))
}

/// The file of the bitmap of a `canvas` element.
fn canvas_file(vm: &mut Vm, this: Value, format: FileFormat) -> JsResult<Option<Vec<u8>>> {
    let node = this_canvas(vm, this)?;
    let context = slot(vm, this, SLOT_CANVAS);
    let size = crate::canvas::element_size(vm, node);
    file_of(vm, context, size, format)
}

/// `canvas.toDataURL(type, quality)`. The engine writes PNG and JPEG: each other type gives a PNG file, as the
/// standard says for a type that is not supported.
fn to_data_url(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    this_canvas(vm, this)?;
    let format = file_format(vm, arg(args, 0), arg(args, 1))?;
    Ok(match canvas_file(vm, this, format)? {
        Some(file) => {
            // The text has two bytes for each character.
            spend(vm, file.len() as u64 * 4)?;
            vm.heap.str_from(&format!("data:{};base64,{}", format.mime_type(), crate::net::http::base64_encode(&file)))
        }
        None => vm.str("data:,"),
    })
}

/// `$.canvasFile(canvas, type, quality)`: `[file, type]`, the file of a `canvas` element or of an `OffscreenCanvas` as an
/// ArrayBuffer and its type, or `null`.
fn internal_file(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let format = file_format(vm, arg(args, 1), arg(args, 2))?;
    let file = match super::offscreen::facts(vm, arg(args, 0))? {
        Some((context, size)) => file_of(vm, context, size, format)?,
        None => canvas_file(vm, arg(args, 0), format)?,
    };
    match file {
        Some(file) => {
            spend(vm, file.len() as u64 / COPY_BYTES)?;
            let values = vec![Value::obj(vm.new_array_buffer(&file)?), vm.str(format.mime_type())];
            Ok(Value::obj(vm.new_array(values)))
        }
        None => Ok(Value::NULL),
    }
}

/// `$.canvasSize(canvas)`: `[width, height]` of the bitmap.
fn internal_size(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let node = this_canvas(vm, arg(args, 0))?;
    let (w, h) = crate::canvas::element_size(vm, node);
    Ok(array(vm, &[w as f64, h as f64]))
}

/// `$.canvasFixed(canvas)`: throws if the `canvas` element is a placeholder: a script cannot set its size.
fn internal_fixed(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    this_canvas(vm, arg(args, 0))?;
    if vm.host_data::<Placeholder>(slot(vm, arg(args, 0), SLOT_CANVAS)).is_some() {
        return dom_err(vm, "InvalidStateError", "The canvas gave its control to an OffscreenCanvas");
    }
    Ok(Value::UNDEFINED)
}

// ---- State ----

fn save(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    cx(vm, this)?.save();
    done(vm, this)?;
    Ok(Value::UNDEFINED)
}

fn restore(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    cx(vm, this)?.restore();
    Ok(Value::UNDEFINED)
}

fn reset(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    cx(vm, this)?.reset();
    done(vm, this)?;
    Ok(Value::UNDEFINED)
}

fn is_context_lost(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    Ok(Value::bool(cx(vm, this)?.lost))
}

fn get_context_attributes(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let opaque = cx(vm, this)?.opaque;
    let o = vm.new_object();
    let srgb = vm.str("srgb");
    for (name, value) in [("alpha", Value::bool(!opaque)), ("colorSpace", srgb), ("desynchronized", Value::FALSE), ("willReadFrequently", Value::FALSE)] {
        vm.data(o, name, value, gloria_js::heap::WEC);
    }
    Ok(Value::obj(o))
}

fn canvas_getter(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    Ok(cx(vm, this)?.canvas)
}

// ---- Transforms ----

fn multiply(vm: &mut Vm, this: Value, m: Mat) -> R {
    let c = cx(vm, this)?;
    c.state.ctm = c.state.ctm.then(&m);
    Ok(Value::UNDEFINED)
}

fn scale(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let Some([x, y]) = nums(vm, args, "scale")? else { return Ok(Value::UNDEFINED) };
    multiply(vm, this, Mat { a: x, d: y, ..Mat::IDENTITY })
}

fn rotate(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let Some([angle]) = nums(vm, args, "rotate")? else { return Ok(Value::UNDEFINED) };
    let (sin, cos) = angle.sin_cos();
    multiply(vm, this, Mat { a: cos, b: sin, c: -sin, d: cos, e: 0.0, f: 0.0 })
}

fn translate(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let Some([x, y]) = nums(vm, args, "translate")? else { return Ok(Value::UNDEFINED) };
    multiply(vm, this, Mat { e: x, f: y, ..Mat::IDENTITY })
}

fn transform(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let Some(v) = nums::<6>(vm, args, "transform")? else { return Ok(Value::UNDEFINED) };
    multiply(vm, this, Mat::from(v))
}

/// `$.c2dSetTransform(context, a, b, c, d, e, f)`. `canvas.js` reads a matrix object.
fn internal_set_transform(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let this = arg(args, 0);
    cx(vm, this)?;
    let Some(v) = nums::<6>(vm, &args[1.min(args.len())..], "setTransform")? else { return Ok(Value::UNDEFINED) };
    cx(vm, this)?.state.ctm = Mat::from(v);
    Ok(Value::UNDEFINED)
}

/// `$.c2dTransform(context)`: the six numbers of the current transformation matrix.
fn internal_transform(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let values = cx(vm, arg(args, 0))?.state.ctm.values();
    Ok(array(vm, &values))
}

fn reset_transform(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    cx(vm, this)?.state.ctm = Mat::IDENTITY;
    Ok(Value::UNDEFINED)
}

// ---- Attributes ----

fn get_global_alpha(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    Ok(num(cx(vm, this)?.state.alpha as f64))
}

fn set_global_alpha(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let v = vm.to_number(arg(args, 0))?;
    if (0.0..=1.0).contains(&v) {
        cx(vm, this)?.state.alpha = v as f32;
    }
    Ok(Value::UNDEFINED)
}

fn get_op(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let name = cx(vm, this)?.state.op.name();
    Ok(vm.str(name))
}

fn set_op(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let name = string(vm, arg(args, 0))?;
    if let Some(op) = crate::canvas::paint::Op::parse(&name) {
        cx(vm, this)?.state.op = op;
    }
    Ok(Value::UNDEFINED)
}

fn get_smoothing(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    Ok(Value::bool(cx(vm, this)?.state.smoothing))
}

fn set_smoothing(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let on = vm.to_boolean(arg(args, 0));
    cx(vm, this)?.state.smoothing = on;
    Ok(Value::UNDEFINED)
}

/// Makes the getter and the setter of an attribute whose value is one of a list of keywords. A value that is
/// not in the list changes nothing.
macro_rules! keyword_attribute {
    ($get:ident, $set:ident, $field:ident, [$($word:literal),*]) => {
        fn $get(vm: &mut Vm, this: Value, _: &[Value]) -> R {
            let word = cx(vm, this)?.state.$field;
            Ok(vm.str(word))
        }
        fn $set(vm: &mut Vm, this: Value, args: &[Value]) -> R {
            cx(vm, this)?;
            let text = string(vm, arg(args, 0))?;
            if let Some(word) = [$($word),*].into_iter().find(|w| *w == text) {
                cx(vm, this)?.state.$field = word;
            }
            Ok(Value::UNDEFINED)
        }
    };
}

keyword_attribute!(get_quality, set_quality, quality, ["low", "medium", "high"]);
keyword_attribute!(get_align, set_align, align, ["start", "end", "left", "right", "center"]);
keyword_attribute!(get_baseline, set_baseline, baseline, ["top", "hanging", "middle", "alphabetic", "ideographic", "bottom"]);
keyword_attribute!(get_direction, set_direction, direction, ["ltr", "rtl", "inherit"]);

/// Makes the getter and the setter of an attribute whose value is a number. The setter keeps a value for
/// which `$ok` is true.
macro_rules! number_attribute {
    ($get:ident, $set:ident, $field:ident, $ok:expr) => {
        fn $get(vm: &mut Vm, this: Value, _: &[Value]) -> R {
            Ok(num(cx(vm, this)?.state.$field as f64))
        }
        fn $set(vm: &mut Vm, this: Value, args: &[Value]) -> R {
            cx(vm, this)?;
            let v = vm.to_number(arg(args, 0))?;
            let ok: fn(f64) -> bool = $ok;
            if v.is_finite() && ok(v) {
                cx(vm, this)?.state.$field = v as f32;
            }
            Ok(Value::UNDEFINED)
        }
    };
}

number_attribute!(get_line_width, set_line_width, line_width, |v| v > 0.0);
number_attribute!(get_miter_limit, set_miter_limit, miter_limit, |v| v > 0.0);
number_attribute!(get_dash_offset, set_dash_offset, dash_offset, |_| true);
number_attribute!(get_shadow_x, set_shadow_x, shadow_x, |_| true);
number_attribute!(get_shadow_y, set_shadow_y, shadow_y, |_| true);
number_attribute!(get_shadow_blur, set_shadow_blur, shadow_blur, |v| v >= 0.0);

fn get_line_cap(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let name = match cx(vm, this)?.state.cap {
        Cap::Butt => "butt",
        Cap::Round => "round",
        Cap::Square => "square",
    };
    Ok(vm.str(name))
}

fn set_line_cap(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let cap = match string(vm, arg(args, 0))?.as_str() {
        "butt" => Cap::Butt,
        "round" => Cap::Round,
        "square" => Cap::Square,
        _ => return Ok(Value::UNDEFINED),
    };
    cx(vm, this)?.state.cap = cap;
    Ok(Value::UNDEFINED)
}

fn get_line_join(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let name = match cx(vm, this)?.state.join {
        Join::Miter => "miter",
        Join::Round => "round",
        Join::Bevel => "bevel",
    };
    Ok(vm.str(name))
}

fn set_line_join(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let join = match string(vm, arg(args, 0))?.as_str() {
        "miter" => Join::Miter,
        "round" => Join::Round,
        "bevel" => Join::Bevel,
        _ => return Ok(Value::UNDEFINED),
    };
    cx(vm, this)?.state.join = join;
    Ok(Value::UNDEFINED)
}

fn set_line_dash(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    if args.is_empty() {
        return vm.type_err("setLineDash needs 1 argument");
    }
    let mut values: Vec<f64> = Vec::new();
    let mut error = None;
    vm.iterate(args[0], &mut |vm, v| {
        // A list over the limit is not kept, so the values after the limit are not necessary.
        if values.len() <= MAX_DASHES {
            match vm.to_number(v) {
                Ok(n) => values.push(n),
                Err(e) => error = error.or(Some(e)),
            }
        }
        Ok(())
    })?;
    if let Some(e) = error {
        return Err(e);
    }
    let c = cx(vm, this)?;
    if values.iter().any(|v| !v.is_finite() || *v < 0.0) {
        return Ok(Value::UNDEFINED);
    }
    // A list with an odd number of items counts two times.
    if values.len() * (1 + values.len() % 2) > MAX_DASHES {
        c.warn(Warn::Dashes);
        done(vm, this)?;
        return Ok(Value::UNDEFINED);
    }
    let mut dashes: Vec<f32> = values.iter().map(|v| *v as f32).collect();
    if dashes.len() % 2 == 1 {
        dashes.extend_from_within(..);
    }
    c.state.dashes = Rc::from(dashes);
    Ok(Value::UNDEFINED)
}

fn get_line_dash(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let dashes: Vec<f64> = cx(vm, this)?.state.dashes.iter().map(|v| *v as f64).collect();
    Ok(array(vm, &dashes))
}

fn get_shadow_color(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let text = color_text(cx(vm, this)?.state.shadow_color);
    Ok(vm.str(&text))
}

fn set_shadow_color(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let text = string(vm, arg(args, 0))?;
    if let Some(color) = context_color(vm, this, &text) {
        cx(vm, this)?.state.shadow_color = color;
    }
    Ok(Value::UNDEFINED)
}

fn style_value(vm: &mut Vm, style: Style) -> Value {
    match style {
        Style::Color(c) => vm.str(&color_text(c)),
        Style::Gradient(v) | Style::Pattern(v) => v,
    }
}

/// The style of a value that a script gave. `None`: the value is not a color, a gradient, or a pattern.
fn style_of(vm: &mut Vm, this: Value, v: Value) -> JsResult<Option<Style>> {
    if vm.host_data::<GradientObj>(v).is_some() {
        return Ok(Some(Style::Gradient(v)));
    }
    if vm.host_data::<PatternObj>(v).is_some() {
        return Ok(Some(Style::Pattern(v)));
    }
    let text = string(vm, v)?;
    Ok(context_color(vm, this, &text).map(Style::Color))
}

fn get_fill_style(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let style = cx(vm, this)?.state.fill;
    Ok(style_value(vm, style))
}

fn set_fill_style(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    if let Some(style) = style_of(vm, this, arg(args, 0))? {
        cx(vm, this)?.state.fill = style;
    }
    Ok(Value::UNDEFINED)
}

fn get_stroke_style(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let style = cx(vm, this)?.state.stroke;
    Ok(style_value(vm, style))
}

fn set_stroke_style(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    if let Some(style) = style_of(vm, this, arg(args, 0))? {
        cx(vm, this)?.state.stroke = style;
    }
    Ok(Value::UNDEFINED)
}

fn get_filter(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let text = cx(vm, this)?.state.filter_text.clone();
    Ok(vm.str(&text))
}

/// `filter`: `none` or a list of the filter functions of CSS. A value that does not parse, or that has more than
/// `MAX_FILTER_BYTES` bytes, changes nothing. A
/// length in `em` uses the font of the `canvas` element, and `currentColor` is its color. A list with `url()`
/// draws as `none`: a canvas draws no SVG filter.
fn set_filter(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let text = string(vm, arg(args, 0))?;
    // Each saved state keeps the text: a longer text is not a filter.
    if text.len() > crate::canvas::MAX_FILTER_BYTES || crate::css::nests_too_deep(&text) {
        return Ok(Value::UNDEFINED);
    }
    let mut input = cssparser::ParserInput::new(&text);
    let mut parser = cssparser::Parser::new(&mut input);
    let parsed = parser.parse_entirely(|p| crate::css::properties::parse_filters(p).map_err(|_| p.new_custom_error::<(), ()>(())));
    let Ok(list) = parsed else { return Ok(Value::UNDEFINED) };
    let (ctx, style) = length_context(vm, this);
    let computed: Option<crate::style::List<crate::style::FilterFn<f32>>> = crate::style::FromSv::from_sv(&crate::css::properties::Sv::Filters(list), &ctx);
    let filters = computed.and_then(|l| crate::style::paint_filters(&l, style.color, &mut |_| None)).unwrap_or_default();
    let state = &mut cx(vm, this)?.state;
    state.filter_text = Rc::from(text.as_str());
    state.filter = Rc::from(filters);
    Ok(Value::UNDEFINED)
}

// ---- Text ----

/// The numbers for the relative units of a length of a context, and the style of the `canvas` element. An
/// `OffscreenCanvas` has no element: its lengths are relative to the default font of a context, and its viewport
/// has no size.
fn length_context(vm: &mut Vm, this: Value) -> (crate::css::values::Ctx, Rc<crate::style::ComputedStyle>) {
    let canvas = vm.host_data::<Context>(this).and_then(|c| NodeId::from_value(vm, c.canvas));
    if canvas.is_none() {
        return (crate::css::values::Ctx::new(10.0, 10.0, 0.0, 0.0), Rc::new(detached_style(10.0, 400)));
    }
    // The style must be current. An element in an element with `display: none` has no style slot: the page makes
    // its style, as in Chrome. An element that is not in a document that the page shows has no computed style.
    let style = canvas
        .and_then(|n| {
            with_core(vm, |vm, core| {
                core.update_layout(vm);
                core.style_of(vm, n)
            })
        })
        .flatten()
        .unwrap_or_else(|| Rc::new(detached_style(10.0, 400)));
    // The bitmap has no zoom.
    let style = if style.used_zoom() == 1.0 { style } else { Rc::new(style.without_zoom()) };
    let rem = vm.root_element().and_then(|r| vm.style(r)).map_or(16.0, |s| s.rem());
    let (vw, vh) = core(vm).map_or((0.0, 0.0), |c| (c.viewport.width, c.viewport.height));
    let mut ctx = crate::css::values::Ctx::new(style.font_size, rem, vw, vh);
    ctx.dark = style.inherited.dark;
    (ctx, style)
}

/// The style of a `canvas` element that has no style: the default font of a context.
fn detached_style(size: f32, weight: u16) -> crate::style::ComputedStyle {
    let mut style = crate::style::ComputedStyle::initial();
    (style.font_size, style.font_weight) = (size, weight);
    style
}

fn get_font(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let text = cx(vm, this)?.state.font.text.clone();
    Ok(vm.str(&text))
}

fn set_font(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let text = string(vm, arg(args, 0))?;
    // Each context keeps the text and the list of the families: a longer text is not a font.
    if text.len() > crate::canvas::MAX_FONT_BYTES {
        return Ok(Value::UNDEFINED);
    }
    // Drawing code sets the font often, and most values do not depend on the element: such a value needs no
    // current style. A value depends on the element if two different styles give two different fonts.
    let (vw, vh) = core(vm).map_or((0.0, 0.0), |c| (c.viewport.width, c.viewport.height));
    let probe = |size: f32, weight: u16| crate::css::cascade::canvas_font(&text, &detached_style(size, weight), crate::css::values::Ctx::new(size, size, vw, vh));
    let (Some(first), Some(second)) = (probe(10.0, 400), probe(20.0, 700)) else { return Ok(Value::UNDEFINED) };
    let fixed = first.font_size == second.font_size && first.font_weight == second.font_weight;
    let style = if fixed {
        first
    } else {
        let (ctx, parent) = length_context(vm, this);
        let Some(style) = crate::css::cascade::canvas_font(&text, &parent, ctx) else { return Ok(Value::UNDEFINED) };
        style
    };
    let italic = style.font_style.is_slanted();
    let mut out = String::new();
    if italic {
        out.push_str("italic ");
    }
    match style.font_weight {
        400 => {}
        700 => out.push_str("bold "),
        weight => out.push_str(&format!("{weight} ")),
    }
    let families = crate::css::serialize::families_text(&style.font_family);
    // A size has four digits after the point at most.
    out.push_str(&format!("{}px {}", (style.font_size as f64 * 1e4).round() / 1e4, families));
    // A font that does not fit in the budget of the canvases changes nothing.
    cx(vm, this)?.set_font(out, style.font_family.clone(), style.font_size, style.font_weight, italic);
    Ok(Value::UNDEFINED)
}

/// Makes the getter and the setter of an attribute whose value is a CSS length.
macro_rules! length_attribute {
    ($get:ident, $set:ident, $field:ident) => {
        fn $get(vm: &mut Vm, this: Value, _: &[Value]) -> R {
            let text = format!("{}px", cx(vm, this)?.state.$field);
            Ok(vm.str(&text))
        }
        fn $set(vm: &mut Vm, this: Value, args: &[Value]) -> R {
            cx(vm, this)?;
            let text = string(vm, arg(args, 0))?;
            let (mut ctx, _) = length_context(vm, this);
            ctx.em = cx(vm, this)?.state.font.size;
            if let Some(v) = crate::css::cascade::canvas_length(&text, &ctx) {
                cx(vm, this)?.state.$field = v;
            }
            Ok(Value::UNDEFINED)
        }
    };
}

length_attribute!(get_letter_spacing, set_letter_spacing, letter_spacing);
length_attribute!(get_word_spacing, set_word_spacing, word_spacing);

/// A text that the host measured: the advance width, the metrics of the font, and the outlines if the caller
/// asked for them and the host gives them.
struct Shaped {
    width: f32,
    metrics: FontMetrics,
    outline: Option<Vec<OutlineCommand>>,
}

/// Measures the text of a call with the font of the context. `None`: the page has no Text interface now.
fn shape(vm: &mut Vm, this: Value, text: &str, outline: bool) -> Option<Shaped> {
    let state = &vm.host_data::<Context>(this)?.state;
    let (font, letter, word) = (state.font.clone(), state.letter_spacing, state.word_spacing);
    with_core(vm, |_, core| {
        let host = core.hosts.text.get_mut();
        let id = host.font(&FontQuery { families: &font.families, weight: font.weight, italic: font.italic, web_fonts: &[] });
        let metrics = host.metrics(id, font.size);
        let spaces = text.chars().filter(|c| matches!(c, ' ' | '\u{a0}')).count();
        let width = host.measure(id, font.size, text) + letter * text.chars().count() as f32 + word * spaces as f32;
        let outline = if outline { host.outline(id, font.size, text, letter, word) } else { None };
        Shaped { width, metrics, outline }
    })
}

/// The place of the text relative to the point of the call: the x of the left end for a width, and the y of
/// the alphabetic baseline.
fn text_origin(c: &Context, width: f64, metrics: &FontMetrics) -> (f64, f64) {
    let rtl = c.state.direction == "rtl";
    let x = match (c.state.align, rtl) {
        ("left", _) | ("start", false) | ("end", true) => 0.0,
        ("center", _) => -width / 2.0,
        _ => -width,
    };
    let (ascent, descent) = (metrics.ascent as f64, metrics.descent as f64);
    let y = match c.state.baseline {
        "top" => ascent,
        "hanging" => ascent * 0.8,
        "middle" => (ascent - descent) / 2.0,
        "ideographic" | "bottom" => -descent,
        _ => 0.0,
    };
    (x, y)
}

/// A text of a call: the white space characters become spaces.
fn text_arg(vm: &mut Vm, v: Value) -> JsResult<String> {
    Ok(string(vm, v)?.replace(['\t', '\n', '\x0c', '\r'], " "))
}

fn draw_text(vm: &mut Vm, this: Value, args: &[Value], stroke: bool) -> R {
    cx(vm, this)?;
    if args.len() < 3 {
        return vm.type_err("The call needs 3 arguments");
    }
    let text = text_arg(vm, args[0])?;
    let (x, y) = (vm.to_number(args[1])?, vm.to_number(args[2])?);
    let max_width = if arg(args, 3).is_undefined() { None } else { Some(vm.to_number(args[3])?) };
    if !x.is_finite() || !y.is_finite() || max_width.is_some_and(|m| m.is_nan() || m <= 0.0) || text.is_empty() {
        return Ok(Value::UNDEFINED);
    }
    if text.len() > MAX_TEXT_BYTES {
        cx(vm, this)?.warn(Warn::Text);
        done(vm, this)?;
        return Ok(Value::UNDEFINED);
    }
    let Some(shaped) = shape(vm, this, &text, true) else { return Ok(Value::UNDEFINED) };
    let c = cx(vm, this)?;
    // The work of the host for the text, and the work for the path of its outlines.
    c.work.take((text.len() + shaped.outline.as_ref().map_or(0, Vec::len)) as u64 * POINT_WORK);
    let Some(outline) = shaped.outline else {
        c.warn(Warn::NoOutlines);
        done(vm, this)?;
        return Ok(Value::UNDEFINED);
    };
    // A text that is wider than the maximum width becomes narrower.
    let squeeze = match max_width {
        Some(m) if (shaped.width as f64) > m => m / shaped.width as f64,
        _ => 1.0,
    };
    let (ox, oy) = text_origin(c, shaped.width as f64 * squeeze, &shaped.metrics);
    let m = c.state.ctm.then(&Mat { a: squeeze, b: 0.0, c: 0.0, d: 1.0, e: x + ox, f: y + oy });
    let mut path = Path::default();
    for command in outline {
        match command {
            OutlineCommand::MoveTo(x, y) => path.move_to(&m, x as f64, y as f64),
            OutlineCommand::LineTo(x, y) => path.line_to(&m, x as f64, y as f64),
            OutlineCommand::QuadTo(cx, cy, x, y) => path.quad_to(&m, cx as f64, cy as f64, x as f64, y as f64),
            OutlineCommand::CurveTo(x1, y1, x2, y2, x, y) => path.cubic_to(&m, (x1 as f64, y1 as f64), (x2 as f64, y2 as f64), x as f64, y as f64),
            OutlineCommand::Close => path.close(),
        }
    }
    if path.over {
        c.warn(Warn::Path);
    }
    draw_segs(vm, this, &path.segs, if stroke { None } else { Some(false) })
}

fn fill_text(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    draw_text(vm, this, args, false)
}

fn stroke_text(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    draw_text(vm, this, args, true)
}

/// `$.c2dMeasure(context, text)`: the twelve numbers of a `TextMetrics` object, in the order of `canvas.js`.
fn internal_measure(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let this = arg(args, 0);
    cx(vm, this)?;
    let text = text_arg(vm, arg(args, 1))?;
    if text.len() > MAX_TEXT_BYTES {
        cx(vm, this)?.warn(Warn::Text);
        done(vm, this)?;
        return Ok(array(vm, &[0.0; 12]));
    }
    let Some(shaped) = shape(vm, this, &text, true) else { return Ok(array(vm, &[0.0; 12])) };
    spend(vm, (text.len() + shaped.outline.as_ref().map_or(0, Vec::len)) as u64 * POINT_WORK)?;
    let c = cx(vm, this)?;
    let width = shaped.width as f64;
    let (ox, oy) = text_origin(c, width, &shaped.metrics);
    let (ascent, descent) = (shaped.metrics.ascent as f64, shaped.metrics.descent as f64);
    // The box of the ink: from the outlines, or from the metrics of the font if the host gives no outlines.
    let mut ink = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    let mut add = |x: f32, y: f32| ink = [ink[0].min(x as f64), ink[1].min(y as f64), ink[2].max(x as f64), ink[3].max(y as f64)];
    for command in shaped.outline.iter().flatten() {
        match *command {
            OutlineCommand::MoveTo(x, y) | OutlineCommand::LineTo(x, y) => add(x, y),
            OutlineCommand::QuadTo(x1, y1, x, y) => [(x1, y1), (x, y)].into_iter().for_each(|p| add(p.0, p.1)),
            OutlineCommand::CurveTo(x1, y1, x2, y2, x, y) => [(x1, y1), (x2, y2), (x, y)].into_iter().for_each(|p| add(p.0, p.1)),
            OutlineCommand::Close => {}
        }
    }
    if !ink[0].is_finite() {
        ink = if shaped.outline.is_some() || text.is_empty() { [0.0; 4] } else { [0.0, -ascent, width, descent] };
    }
    let values = [
        width,
        -(ox + ink[0]),
        ox + ink[2],
        ascent - oy,
        descent + oy,
        -(oy + ink[1]),
        oy + ink[3],
        ascent - oy,
        descent + oy,
        ascent * 0.8 - oy,
        -oy,
        -descent - oy,
    ];
    Ok(array(vm, &values))
}

// ---- Paths ----

/// Runs a function on the path of `this`: the current default path of a context, or the path of a `Path2D`
/// object. The function gets the transform to the coordinates of the path and its inverse.
fn with_path(vm: &mut Vm, this: Value, f: impl FnOnce(&mut Path, &Mat, Option<&Mat>)) -> R {
    if let Some(c) = vm.host_data_mut::<Context>(this) {
        let m = c.state.ctm;
        f(&mut c.path, &m, m.invert().as_ref());
        if c.path.over {
            c.warn(Warn::Path);
            done(vm, this)?;
        }
        return Ok(Value::UNDEFINED);
    }
    match vm.host_data_mut::<PathObj>(this) {
        Some(p) => {
            f(&mut p.path, &Mat::IDENTITY, Some(&Mat::IDENTITY));
            Ok(Value::UNDEFINED)
        }
        None => vm.type_err("Illegal invocation"),
    }
}

fn is_path_target(vm: &mut Vm, this: Value) -> JsResult<()> {
    if vm.host_data::<Context>(this).is_none() && vm.host_data::<PathObj>(this).is_none() {
        return vm.type_err("Illegal invocation");
    }
    Ok(())
}

fn begin_path(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    cx(vm, this)?.path.clear();
    Ok(Value::UNDEFINED)
}

fn close_path(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    with_path(vm, this, |p, _, _| p.close())
}

fn move_to(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    is_path_target(vm, this)?;
    let Some([x, y]) = nums(vm, args, "moveTo")? else { return Ok(Value::UNDEFINED) };
    with_path(vm, this, |p, m, _| p.move_to(m, x, y))
}

fn line_to(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    is_path_target(vm, this)?;
    let Some([x, y]) = nums(vm, args, "lineTo")? else { return Ok(Value::UNDEFINED) };
    with_path(vm, this, |p, m, _| p.line_to(m, x, y))
}

fn quadratic_curve_to(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    is_path_target(vm, this)?;
    let Some([cpx, cpy, x, y]) = nums(vm, args, "quadraticCurveTo")? else { return Ok(Value::UNDEFINED) };
    with_path(vm, this, |p, m, _| p.quad_to(m, cpx, cpy, x, y))
}

fn bezier_curve_to(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    is_path_target(vm, this)?;
    let Some([x1, y1, x2, y2, x, y]) = nums(vm, args, "bezierCurveTo")? else { return Ok(Value::UNDEFINED) };
    with_path(vm, this, |p, m, _| p.cubic_to(m, (x1, y1), (x2, y2), x, y))
}

fn arc_to(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    is_path_target(vm, this)?;
    let Some([x1, y1, x2, y2, radius]) = nums(vm, args, "arcTo")? else { return Ok(Value::UNDEFINED) };
    if radius < 0.0 {
        return dom_err(vm, "IndexSizeError", "The radius of arcTo is negative");
    }
    with_path(vm, this, |p, m, inverse| p.arc_to(m, inverse, (x1, y1), (x2, y2), radius))
}

fn rect(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    is_path_target(vm, this)?;
    let Some([x, y, w, h]) = nums(vm, args, "rect")? else { return Ok(Value::UNDEFINED) };
    with_path(vm, this, |p, m, _| p.rect(m, x, y, w, h))
}

fn arc(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    is_path_target(vm, this)?;
    let ccw = vm.to_boolean(arg(args, 5));
    let Some([x, y, radius, start, end]) = nums(vm, args, "arc")? else { return Ok(Value::UNDEFINED) };
    if radius < 0.0 {
        return dom_err(vm, "IndexSizeError", "The radius of arc is negative");
    }
    with_path(vm, this, |p, m, _| p.ellipse(m, x, y, radius, radius, 0.0, start, end, ccw))
}

fn ellipse(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    is_path_target(vm, this)?;
    let ccw = vm.to_boolean(arg(args, 7));
    let Some([x, y, rx, ry, rotation, start, end]) = nums(vm, args, "ellipse")? else { return Ok(Value::UNDEFINED) };
    if rx < 0.0 || ry < 0.0 {
        return dom_err(vm, "IndexSizeError", "A radius of ellipse is negative");
    }
    with_path(vm, this, |p, m, _| p.ellipse(m, x, y, rx, ry, rotation, start, end, ccw))
}

/// `$.pathRoundRect(target, x, y, w, h, r1x, r1y, r2x, r2y, r3x, r3y, r4x, r4y)`: the radii are in the order
/// upper left, upper right, lower right, lower left. `canvas.js` reads the `radii` argument.
fn internal_round_rect(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let this = arg(args, 0);
    is_path_target(vm, this)?;
    let Some(v) = nums::<12>(vm, &args[1.min(args.len())..], "roundRect")? else { return Ok(Value::UNDEFINED) };
    let radii = [(v[4], v[5]), (v[6], v[7]), (v[8], v[9]), (v[10], v[11])];
    with_path(vm, this, |p, m, _| p.round_rect(m, v[0], v[1], v[2], v[3], radii))
}

/// `$.isPath(value)`: true if the value is a `Path2D`. It is the brand check of the bindings: a script cannot
/// make an object with the host data of a path.
fn internal_is_path(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    Ok(Value::bool(vm.host_data::<PathObj>(arg(args, 0)).is_some()))
}

/// `$.pathAdd(target, path, a, b, c, d, e, f)`: `Path2D.addPath()`.
fn internal_add_path(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let this = arg(args, 0);
    if vm.host_data::<PathObj>(this).is_none() {
        return vm.type_err("Illegal invocation");
    }
    let Some(other) = vm.host_data::<PathObj>(arg(args, 1)).map(|p| p.path.segs.clone()) else { return vm.type_err("The argument of addPath is not a Path2D") };
    let Some(v) = nums::<6>(vm, &args[2.min(args.len())..], "addPath")? else { return Ok(Value::UNDEFINED) };
    spend(vm, other.len() as u64)?;
    if let Some(p) = vm.host_data_mut::<PathObj>(this) {
        p.path.add_path(&other, &Mat::from(v));
    }
    Ok(Value::UNDEFINED)
}

/// `new Path2D(path)`: an empty path, a copy of a path, or the path of SVG path data.
pub(crate) fn path_constructor(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    if vm.new_target.is_undefined() {
        return vm.type_err("The constructor Path2D needs 'new'");
    }
    let source = arg(args, 0);
    let path = if source.is_undefined() {
        Path::default()
    } else if let Some(other) = vm.host_data::<PathObj>(source) {
        let path = other.path.clone();
        spend(vm, path.segs.len() as u64)?;
        path
    } else {
        let text = string(vm, source)?;
        spend(vm, text.len() as u64)?;
        Path::from_segs(crate::svg::path::parse_path(&text, path::MAX_SEGMENTS))
    };
    let proto = js(vm).proto("Path2D");
    let nt = vm.new_target;
    let o = vm.create_from_ctor(nt, proto, gloria_js::ObjectKind::Host(Box::new(PathObj { path })))?;
    Ok(Value::obj(o))
}

const PATH_METHODS: &[Method] = &[
    ("closePath", 0, close_path),
    ("moveTo", 2, move_to),
    ("lineTo", 2, line_to),
    ("quadraticCurveTo", 4, quadratic_curve_to),
    ("bezierCurveTo", 6, bezier_curve_to),
    ("arcTo", 5, arc_to),
    ("rect", 4, rect),
    ("arc", 5, arc),
    ("ellipse", 7, ellipse),
];

// ---- Drawing ----

/// The paint of the fill style or of the stroke style of a context, and the origin-clean flag of the paint.
fn paint_for(vm: &Vm, this: Value, stroke: bool) -> Option<(Paint, bool)> {
    let c = vm.host_data::<Context>(this)?;
    let style = if stroke { c.state.stroke } else { c.state.fill };
    let (gradient, pattern) = match style {
        Style::Gradient(v) => (vm.host_data::<GradientObj>(v), None),
        Style::Pattern(v) => (None, vm.host_data::<PatternObj>(v)),
        Style::Color(_) => (None, None),
    };
    Context::paint_of(&c.state, gradient, pattern, &style)
}

/// Fills (with the fill rule `even_odd`) or strokes (`None`) a path in the coordinates of the bitmap.
fn draw_segs(vm: &mut Vm, this: Value, segs: &[Seg], even_odd: Option<bool>) -> R {
    if let Some((paint, clean)) = paint_for(vm, this, even_odd.is_none()) {
        let c = cx(vm, this)?;
        c.clean &= clean;
        match even_odd {
            Some(even_odd) => c.fill_segs(segs, even_odd, &paint.source()),
            None => c.stroke_segs(segs, &paint.source()),
        }
    }
    done(vm, this)?;
    Ok(Value::UNDEFINED)
}

/// The arguments `(path, fillRule)` of a call, from the index `at`: the `Path2D` object if the call has one, the
/// number of arguments that the path took, and true for the rule `evenodd`.
fn path_and_rule(vm: &mut Vm, args: &[Value], points: usize) -> JsResult<(Option<Value>, usize, bool)> {
    let path = Some(arg(args, 0)).filter(|v| vm.host_data::<PathObj>(*v).is_some());
    let used = path.is_some() as usize;
    let rule = arg(args, used + points);
    let even_odd = if rule.is_undefined() {
        false
    } else {
        match string(vm, rule)?.as_str() {
            "nonzero" => false,
            "evenodd" => true,
            other => return vm.type_err(&format!("'{other}' is not a fill rule")),
        }
    };
    Ok((path, used, even_odd))
}

/// The segments of a call in the coordinates of the bitmap: a `Path2D` object after the current transformation
/// matrix, or the current default path.
fn target_segs(vm: &mut Vm, this: Value, path: Option<Value>) -> JsResult<Vec<Seg>> {
    let ctm = cx(vm, this)?.state.ctm;
    let Some(p) = path.and_then(|v| vm.host_data::<PathObj>(v)) else {
        let c = cx(vm, this)?;
        c.work.take(c.path.segs.len() as u64);
        return Ok(c.path.segs.clone());
    };
    let (segs, over) = (path::transform(&p.path.segs, &ctm), p.path.over);
    let c = cx(vm, this)?;
    c.work.take(segs.len() as u64 * 4);
    if over {
        c.warn(Warn::Path);
    }
    Ok(segs)
}

fn fill(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let (path, _, even_odd) = path_and_rule(vm, args, 0)?;
    let segs = target_segs(vm, this, path)?;
    draw_segs(vm, this, &segs, Some(even_odd))
}

fn stroke(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let path = Some(arg(args, 0)).filter(|v| vm.host_data::<PathObj>(*v).is_some());
    if path.is_none() && !args.is_empty() {
        return vm.type_err("The argument of stroke is not a Path2D");
    }
    let segs = target_segs(vm, this, path)?;
    draw_segs(vm, this, &segs, None)
}

fn clip(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let (path, _, even_odd) = path_and_rule(vm, args, 0)?;
    let segs = target_segs(vm, this, path)?;
    cx(vm, this)?.clip_segs(&segs, even_odd);
    done(vm, this)?;
    Ok(Value::UNDEFINED)
}

fn is_point_in_path(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let (path, used, even_odd) = path_and_rule(vm, args, 2)?;
    let Some([x, y]) = nums(vm, &args[used.min(args.len())..], "isPointInPath")? else { return Ok(Value::FALSE) };
    let segs = target_segs(vm, this, path)?;
    let inside = cx(vm, this)?.point_in_path(&segs, x, y, even_odd);
    done(vm, this)?;
    Ok(Value::bool(inside))
}

fn is_point_in_stroke(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let path = Some(arg(args, 0)).filter(|v| vm.host_data::<PathObj>(*v).is_some());
    let used = path.is_some() as usize;
    let Some([x, y]) = nums(vm, &args[used.min(args.len())..], "isPointInStroke")? else { return Ok(Value::FALSE) };
    let segs = target_segs(vm, this, path)?;
    let inside = cx(vm, this)?.point_in_stroke(&segs, x, y);
    done(vm, this)?;
    Ok(Value::bool(inside))
}

fn clear_rect(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let Some([x, y, w, h]) = nums(vm, args, "clearRect")? else { return Ok(Value::UNDEFINED) };
    cx(vm, this)?.clear_rect(x, y, w, h);
    done(vm, this)?;
    Ok(Value::UNDEFINED)
}

fn fill_rect(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let Some([x, y, w, h]) = nums(vm, args, "fillRect")? else { return Ok(Value::UNDEFINED) };
    let mut path = Path::default();
    path.rect(&cx(vm, this)?.state.ctm, x, y, w, h);
    draw_segs(vm, this, &path.segs, Some(false))
}

fn stroke_rect(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let Some([x, y, w, h]) = nums(vm, args, "strokeRect")? else { return Ok(Value::UNDEFINED) };
    if w == 0.0 && h == 0.0 {
        return Ok(Value::UNDEFINED);
    }
    let m = cx(vm, this)?.state.ctm;
    let mut path = Path::default();
    if w == 0.0 || h == 0.0 {
        // A rectangle without a width or without a height is a line.
        path.move_to(&m, x, y);
        path.line_to(&m, x + w, y + h);
    } else {
        path.rect(&m, x, y, w, h);
    }
    draw_segs(vm, this, &path.segs, None)
}

// ---- Gradients and patterns ----

fn new_gradient(vm: &mut Vm, shape: GradientShape) -> R {
    let proto = js(vm).proto("CanvasGradient");
    Ok(Value::obj(vm.new_host_object(proto, Box::new(GradientObj { shape, stops: Vec::new() }))))
}

fn create_linear_gradient(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let v = finite_nums::<4>(vm, args, "createLinearGradient")?;
    new_gradient(vm, GradientShape::Linear(v))
}

fn create_radial_gradient(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let v = finite_nums::<6>(vm, args, "createRadialGradient")?;
    if v[2] < 0.0 || v[5] < 0.0 {
        return dom_err(vm, "IndexSizeError", "A radius of createRadialGradient is negative");
    }
    new_gradient(vm, GradientShape::Radial(v))
}

fn create_conic_gradient(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let v = finite_nums::<3>(vm, args, "createConicGradient")?;
    new_gradient(vm, GradientShape::Conic(v))
}

fn add_color_stop(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    if vm.host_data::<GradientObj>(this).is_none() {
        return vm.type_err("Illegal invocation");
    }
    let [offset] = finite_nums::<1>(vm, args, "addColorStop")?;
    let text = string(vm, arg(args, 1))?;
    if !(0.0..=1.0).contains(&offset) {
        return dom_err(vm, "IndexSizeError", "The offset of a color stop is not between 0 and 1");
    }
    // A gradient has no canvas: `currentColor` is black.
    let color = match css_color(&text) {
        Some(c) => c.resolve(Color::BLACK),
        None => return dom_err(vm, "SyntaxError", "The color of a color stop does not parse"),
    };
    let added = vm.host_data_mut::<GradientObj>(this).is_some_and(|g| g.add_stop(offset as f32, color));
    if !added {
        if let Some(core) = core(vm) {
            core.log(LogLevel::Warn, format!("A gradient of a canvas has {} color stops: addColorStop() did nothing.", crate::canvas::MAX_STOPS));
        }
    }
    Ok(Value::UNDEFINED)
}

/// The pixels of an image source.
pub(crate) enum Pixels {
    Shared(Rc<Vec<u8>>),
    Own(Vec<u8>),
    /// A decoded image of the page.
    Page(crate::paint::ImageId),
}

/// An image source of `drawImage`, of `createPattern`, or of `createImageBitmap`.
pub(crate) struct Picture {
    pub pixels: Pixels,
    /// The size in pixels.
    pub width: u32,
    pub height: u32,
    /// The size in the units of the arguments of `drawImage`: CSS pixels.
    pub natural: (f64, f64),
    /// False if a draw of the picture makes a canvas not origin-clean.
    pub clean: bool,
}

/// The picture of a canvas (a `canvas` element or an `OffscreenCanvas`) with the context object `context` and
/// the size `w` by `h`.
fn canvas_picture(vm: &mut Vm, context: Value, w: u32, h: u32) -> JsResult<Option<Picture>> {
    if w == 0 || h == 0 {
        return dom_err(vm, "InvalidStateError", "The canvas of the image argument has no pixels");
    }
    let whole = |pixels, width: u32, height: u32, clean| Some(Picture { pixels, width, height, natural: (width as f64, height as f64), clean });
    if let Some(c) = vm.host_data_mut::<Context>(context) {
        let clean = c.clean;
        let px = c.snapshot();
        done(vm, context)?;
        return Ok(px.and_then(|px| whole(Pixels::Shared(px), w, h, clean)));
    }
    let held = held_pixels(vm, context);
    let clean = held.as_ref().is_none_or(|h| h.1);
    if let Some((px, width, height)) = held.and_then(|h| h.0) {
        return Ok(whole(Pixels::Shared(px), width, height, clean));
    }
    // A canvas without pixels is transparent black.
    if crate::canvas::over_limits(w, h) {
        return Ok(None);
    }
    spend(vm, w as u64 * h as u64 * 4 / COPY_BYTES)?;
    Ok(whole(Pixels::Own(vec![0; w as usize * h as usize * 4]), w, h, clean))
}

/// Gives the pixels of an image source: an `img` element, a `canvas` element, an `OffscreenCanvas`, or an
/// `ImageBitmap`. `None`: the source has no image now, and the call does nothing. `density` gets the natural size
/// of an SVG image in CSS pixels, and it gives the number of pixels that the caller wants for each CSS pixel.
/// This is the one function that reads the pixels of another object for a canvas: it gives the origin-clean flag
/// of the source with them.
pub(crate) fn picture(vm: &mut Vm, v: Value, density: &dyn Fn(f64, f64) -> f64) -> JsResult<Option<Picture>> {
    if let Some(b) = vm.host_data::<Bitmap>(v) {
        let Some(px) = b.px.clone() else { return dom_err(vm, "InvalidStateError", "The ImageBitmap of the image argument is closed") };
        return Ok(Some(Picture { pixels: Pixels::Shared(px), width: b.width, height: b.height, natural: (b.width as f64, b.height as f64), clean: b.clean }));
    }
    if let Some(state) = super::offscreen::state_of(vm, v) {
        let Some((w, h, context)) = vm.host_data::<crate::canvas::bitmap::Offscreen>(state).filter(|o| !o.detached).map(|o| (o.width, o.height, o.context)) else {
            return dom_err(vm, "InvalidStateError", "The OffscreenCanvas of the image argument is detached");
        };
        return canvas_picture(vm, context, w, h);
    }
    let Some(node) = NodeId::from_value(vm, v) else { return vm.type_err("The image is not an img element, a video, a canvas, or an ImageBitmap") };
    if vm.is_html(node, "canvas") {
        let (w, h) = crate::canvas::element_size(vm, node);
        let context = slot(vm, v, SLOT_CANVAS);
        return canvas_picture(vm, context, w, h);
    }
    if vm.is_html(node, "video") {
        let found = with_core(vm, |vm, core| crate::frames::with_document_of(vm, core, node, |vm, core| crate::media::picture(vm, core, node)).flatten()).flatten();
        // The natural size of the picture is the size of the frame.
        return Ok(found.map(|(id, width, height, clean)| Picture { pixels: Pixels::Page(id), width, height, natural: (width as f64, height as f64), clean }));
    }
    if !vm.is_html(node, "img") && !crate::svg::inline::is_svg(vm, node, "image") {
        return vm.type_err("The image is not an img element, a video, a canvas, or an ImageBitmap");
    }
    // The work of the drawing of an SVG image.
    let mut work = 0;
    let found = with_core(vm, |vm, core| {
        // The image belongs to the document of its element: the state of that frame has it.
        let facts = crate::frames::with_document_of(vm, core, node, |vm, core| core.canvas_image(vm, node)).unwrap_or(CanvasImage::None);
        match facts {
            CanvasImage::None => Ok(None),
            CanvasImage::Broken => Err(()),
            CanvasImage::Ready { id, width, height, density: image_density, clean } => {
                let natural = (width as f64 / image_density as f64, height as f64 / image_density as f64);
                // An SVG image has no pixels of its own: the page draws it for this call.
                let Some(document) = core.svgs.borrow().file(id) else { return Ok(Some(Picture { pixels: Pixels::Page(id), width, height, natural, clean })) };
                let density = density(width as f64, height as f64);
                let density = if density.is_finite() { density.clamp(1.0, 8.0) as f32 } else { 1.0 };
                let Some((pw, ph)) = crate::svg::raster_size(width as f32, height as f32, density) else { return Ok(None) };
                let env = crate::svg::Env { fonts: crate::svg::Fonts::Host(core.hosts.text.get_mut().plain()), images: &|_| None, languages: "en" };
                let (image, steps) = document.draw(env, width as f32, height as f32, pw, ph);
                work = pw as u64 * ph as u64 * PIXEL_WORK + steps;
                Ok(Some(Picture { pixels: Pixels::Own(image.rgba), width: pw, height: ph, natural: (width as f64, height as f64), clean }))
            }
        }
    });
    spend(vm, work)?;
    match found {
        Some(Ok(p)) => Ok(p.filter(|p| p.width > 0 && p.height > 0)),
        Some(Err(())) => dom_err(vm, "InvalidStateError", "The image of the image argument did not load or did not decode"),
        None => Ok(None),
    }
}

/// Runs a function with the pixels of a picture. The function does not run if the page has no memory for the pixels of an
/// image, or if the data of its file is not valid. The work of the decoder counts as steps.
pub(crate) fn with_pixels(vm: &mut Vm, picture: &Picture, f: impl FnOnce(&mut Vm, &[u8])) -> JsResult<()> {
    match &picture.pixels {
        Pixels::Shared(px) => f(vm, px),
        Pixels::Own(px) => f(vm, px),
        Pixels::Page(id) => {
            let Some((image, work)) = with_core(vm, |_, core| (core.pictures.full(id.0), core.pictures.take_work())) else { return Ok(()) };
            spend(vm, work * PIXEL_WORK)?;
            if let Some(image) = image.filter(|i| (i.width, i.height) == (picture.width, picture.height)) {
                f(vm, &image.rgba);
            }
        }
    }
    Ok(())
}

fn draw_image(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    let count = match args.len() {
        3 | 4 => 2,
        5..=8 => 4,
        n if n >= 9 => 8,
        _ => return vm.type_err("drawImage needs 3, 5, or 9 arguments"),
    };
    let mut v = [0.0f64; 8];
    let mut finite = true;
    for i in 0..count {
        v[i] = vm.to_number(args[i + 1])?;
        finite &= v[i].is_finite();
    }
    // The number of pixels that an SVG image needs for each of its CSS pixels: the scale of the draw.
    let scale = cx(vm, this)?.state.ctm.tf().mean_scale() as f64;
    let density = |nw: f64, nh: f64| {
        scale
            * match count {
                2 => 1.0,
                4 => (v[2] / nw).abs().max((v[3] / nh).abs()),
                _ => (v[6] / v[2]).abs().max((v[7] / v[3]).abs()),
            }
    };
    let Some(picture) = picture(vm, args[0], &density)? else { return Ok(Value::UNDEFINED) };
    if !finite {
        return Ok(Value::UNDEFINED);
    }
    let (nw, nh) = picture.natural;
    let [mut sx, mut sy, mut sw, mut sh, mut dx, mut dy, mut dw, mut dh] = match count {
        2 => [0.0, 0.0, nw, nh, v[0], v[1], nw, nh],
        4 => [0.0, 0.0, nw, nh, v[0], v[1], v[2], v[3]],
        _ => v,
    };
    // A negative size names the same rectangle from its other corner.
    for (start, size) in [(&mut sx, &mut sw), (&mut sy, &mut sh), (&mut dx, &mut dw), (&mut dy, &mut dh)] {
        if *size < 0.0 {
            *start += *size;
            *size = -*size;
        }
    }
    if sw == 0.0 || sh == 0.0 || dw == 0.0 || dh == 0.0 {
        return Ok(Value::UNDEFINED);
    }
    // Only the part of the source rectangle that is in the image, and the same part of the destination.
    let (x0, x1, y0, y1) = (sx.max(0.0), (sx + sw).min(nw), sy.max(0.0), (sy + sh).min(nh));
    if x1 <= x0 || y1 <= y0 {
        return Ok(Value::UNDEFINED);
    }
    let dest = [dx + (x0 - sx) * dw / sw, dy + (y0 - sy) * dh / sh, (x1 - x0) * dw / sw, (y1 - y0) * dh / sh];
    let (kx, ky) = (picture.width as f64 / nw, picture.height as f64 / nh);
    let source = [x0 * kx, y0 * ky, (x1 - x0) * kx, (y1 - y0) * ky];
    with_pixels(vm, &picture, |vm, px| {
        if let Ok(c) = cx(vm, this) {
            c.clean &= picture.clean;
            c.draw_image(px, (picture.width, picture.height), source, dest);
        }
    })?;
    done(vm, this)?;
    Ok(Value::UNDEFINED)
}

fn create_pattern(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    cx(vm, this)?;
    if args.len() < 2 {
        return vm.type_err("createPattern needs 2 arguments");
    }
    let repetition = if args[1].is_null() { String::new() } else { string(vm, args[1])? };
    let (repeat_x, repeat_y) = match repetition.as_str() {
        "" | "repeat" => (true, true),
        "repeat-x" => (true, false),
        "repeat-y" => (false, true),
        "no-repeat" => (false, false),
        _ => return dom_err(vm, "SyntaxError", "The repetition of createPattern is not a known value"),
    };
    let Some(picture) = picture(vm, args[0], &|_, _| 1.0)? else { return Ok(Value::NULL) };
    // The pattern keeps the pixels as they are now.
    let mut px = None;
    // The pixels of a canvas need no copy now: the canvas makes the copy at its next change.
    if !matches!(picture.pixels, Pixels::Shared(_)) {
        spend(vm, picture.width as u64 * picture.height as u64 * 4 / COPY_BYTES)?;
        with_pixels(vm, &picture, |_, pixels| px = Some(pixels.to_vec()))?;
    }
    let px = match picture.pixels {
        Pixels::Shared(shared) => Some(shared),
        _ => px.map(Rc::new),
    };
    let Some(px) = px else { return Ok(Value::NULL) };
    let (held, foreign) = memory(vm);
    let Some(charge) = Charge::take(&held, px.len(), foreign) else {
        // The next call finds the memory of the objects that the script dropped.
        vm.request_gc();
        return dom_err(vm, "InvalidStateError", "The canvases of the page hold too much memory for the image of a pattern");
    };
    // A pattern has the size of its image in CSS pixels: an image with more pixels has a smaller pattern cell.
    let base = Mat { a: picture.natural.0 / picture.width as f64, d: picture.natural.1 / picture.height as f64, ..Mat::IDENTITY };
    let pattern = PatternObj { px, w: picture.width, h: picture.height, repeat_x, repeat_y, base, tf: base, clean: picture.clean, charge: Some(charge) };
    let proto = js(vm).proto("CanvasPattern");
    let pattern = Value::obj(vm.new_host_object(proto, Box::new(pattern)));
    collect_if_much_memory(vm);
    Ok(pattern)
}

/// `$.patternTransform(pattern, a, b, c, d, e, f)`: `CanvasPattern.setTransform()`.
fn internal_pattern_transform(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let this = arg(args, 0);
    if vm.host_data::<PatternObj>(this).is_none() {
        return vm.type_err("Illegal invocation");
    }
    let Some(v) = nums::<6>(vm, &args[1.min(args.len())..], "setTransform")? else { return Ok(Value::UNDEFINED) };
    if let Some(p) = vm.host_data_mut::<PatternObj>(this) {
        p.tf = Mat::from(v).then(&p.base);
    }
    Ok(Value::UNDEFINED)
}

// ---- Pixels ----

/// `$.c2dGetImageData(context, sx, sy, sw, sh)`: the pixels of a rectangle as an ArrayBuffer. The width and the
/// height are positive integers.
fn internal_get_image_data(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let this = arg(args, 0);
    cx(vm, this)?;
    let [sx, sy, sw, sh] = finite_nums::<4>(vm, &args[1.min(args.len())..], "getImageData")?;
    if !cx(vm, this)?.clean {
        return dom_err(vm, "SecurityError", "The canvas has pixels of an image from another origin");
    }
    if sw < 1.0 || sh < 1.0 || sw * sh > MAX_PIXELS as f64 {
        return vm.range_err("The rectangle of getImageData is too large");
    }
    let data = cx(vm, this)?.get_image_data(sx as i64, sy as i64, sw as usize, sh as usize);
    done(vm, this)?;
    vm.new_array_buffer(&data).map(Value::obj)
}

/// `$.c2dPutImageData(context, buffer, offset, width, height, dx, dy, dirtyX, dirtyY, dirtyWidth, dirtyHeight)`:
/// copies pixels from the bytes of an ArrayBuffer that start at `offset`.
fn internal_put_image_data(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let this = arg(args, 0);
    cx(vm, this)?;
    let Some(bytes) = vm.array_buffer_bytes(arg(args, 1)) else { return vm.type_err("The data of the ImageData is not a buffer") };
    let v = finite_nums::<9>(vm, &args[2.min(args.len())..], "putImageData")?;
    let (offset, iw, ih) = (v[0] as usize, v[1] as usize, v[2] as usize);
    let Some(data) = bytes.get(offset..).filter(|d| iw.checked_mul(ih).and_then(|n| n.checked_mul(4)).is_some_and(|n| n <= d.len())) else {
        return dom_err(vm, "InvalidStateError", "The data of the ImageData is detached");
    };
    let clamp = |n: f64| n.clamp(-1e15, 1e15) as i64;
    cx(vm, this)?.put_image_data(data, iw, ih, clamp(v[3]), clamp(v[4]), [clamp(v[5]), clamp(v[6]), clamp(v[7]), clamp(v[8])]);
    done(vm, this)?;
    Ok(Value::UNDEFINED)
}

// ---- Install ----

pub(crate) fn install(vm: &mut Vm, protos: &HashMap<&'static str, ObjId>) {
    // The global scope of a worker has no `canvas` element.
    if let Some(proto) = protos.get("HTMLCanvasElement") {
        define(vm, *proto, &[("getContext", 1, get_context), ("toDataURL", 0, to_data_url)], &[]);
    }
    let context: &[Method] = &[
        ("save", 0, save),
        ("restore", 0, restore),
        ("reset", 0, reset),
        ("isContextLost", 0, is_context_lost),
        ("getContextAttributes", 0, get_context_attributes),
        ("scale", 2, scale),
        ("rotate", 1, rotate),
        ("translate", 2, translate),
        ("transform", 6, transform),
        ("resetTransform", 0, reset_transform),
        ("setLineDash", 1, set_line_dash),
        ("getLineDash", 0, get_line_dash),
        ("beginPath", 0, begin_path),
        ("fill", 0, fill),
        ("stroke", 0, stroke),
        ("clip", 0, clip),
        ("isPointInPath", 2, is_point_in_path),
        ("isPointInStroke", 2, is_point_in_stroke),
        ("clearRect", 4, clear_rect),
        ("fillRect", 4, fill_rect),
        ("strokeRect", 4, stroke_rect),
        ("fillText", 3, fill_text),
        ("strokeText", 3, stroke_text),
        ("drawImage", 3, draw_image),
        ("createLinearGradient", 4, create_linear_gradient),
        ("createRadialGradient", 6, create_radial_gradient),
        ("createConicGradient", 3, create_conic_gradient),
        ("createPattern", 2, create_pattern),
    ];
    let attributes: &[super::Accessor] = &[
        ("canvas", canvas_getter, None),
        ("globalAlpha", get_global_alpha, Some(set_global_alpha)),
        ("globalCompositeOperation", get_op, Some(set_op)),
        ("imageSmoothingEnabled", get_smoothing, Some(set_smoothing)),
        ("imageSmoothingQuality", get_quality, Some(set_quality)),
        ("strokeStyle", get_stroke_style, Some(set_stroke_style)),
        ("fillStyle", get_fill_style, Some(set_fill_style)),
        ("shadowOffsetX", get_shadow_x, Some(set_shadow_x)),
        ("shadowOffsetY", get_shadow_y, Some(set_shadow_y)),
        ("shadowBlur", get_shadow_blur, Some(set_shadow_blur)),
        ("shadowColor", get_shadow_color, Some(set_shadow_color)),
        ("filter", get_filter, Some(set_filter)),
        ("lineWidth", get_line_width, Some(set_line_width)),
        ("lineCap", get_line_cap, Some(set_line_cap)),
        ("lineJoin", get_line_join, Some(set_line_join)),
        ("miterLimit", get_miter_limit, Some(set_miter_limit)),
        ("lineDashOffset", get_dash_offset, Some(set_dash_offset)),
        ("font", get_font, Some(set_font)),
        ("textAlign", get_align, Some(set_align)),
        ("textBaseline", get_baseline, Some(set_baseline)),
        ("direction", get_direction, Some(set_direction)),
        ("letterSpacing", get_letter_spacing, Some(set_letter_spacing)),
        ("wordSpacing", get_word_spacing, Some(set_word_spacing)),
    ];
    // The two interfaces of the 2D context have the same members.
    for name in ["CanvasRenderingContext2D", "OffscreenCanvasRenderingContext2D"] {
        if let Some(proto) = protos.get(name) {
            define(vm, *proto, context, attributes);
            define(vm, *proto, PATH_METHODS, &[]);
        }
    }
    define(vm, protos["Path2D"], PATH_METHODS, &[]);
    define(vm, protos["CanvasGradient"], &[("addColorStop", 2, add_color_stop)], &[]);
    super::offscreen::install(vm, protos);
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[Method] = &[
        ("canvasFile", 3, internal_file),
        ("canvasSize", 1, internal_size),
        ("canvasFixed", 1, internal_fixed),
        ("c2dSetTransform", 7, internal_set_transform),
        ("c2dTransform", 1, internal_transform),
        ("c2dMeasure", 2, internal_measure),
        ("c2dGetImageData", 5, internal_get_image_data),
        ("c2dPutImageData", 11, internal_put_image_data),
        ("pathRoundRect", 13, internal_round_rect),
        ("isPath", 1, internal_is_path),
        ("pathAdd", 8, internal_add_path),
        ("patternTransform", 7, internal_pattern_transform),
    ];
    for (name, length, f) in list {
        vm.method(internal, name, *length, *f);
    }
}
