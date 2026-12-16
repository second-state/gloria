//! The bindings of `ImageBitmap`, `createImageBitmap`, `OffscreenCanvas`, and `ImageBitmapRenderingContext`
//! (HTML Standard, sections 4.12.5.2, 4.12.5.3, and 8.10). The state is in `crate::canvas::bitmap`. `canvas.js`
//! has the functions that return a promise and the conversion of the dictionaries.
//!
//! The rules:
//!
//! - An `ImageBitmap` has the origin-clean flag of its source (`canvas::picture`). A bitmap without the flag
//!   taints each canvas that draws it, and it does not go into a message: `bitmap_clone`, `bitmap_move`, and
//!   `bitmap_bytes` throw a `DataCloneError`. Rust does these checks; the bindings cannot skip them.
//! - Each bitmap and each output bitmap owns a part of the budget of the canvases. A worker counts for its owner.
//! - An `OffscreenCanvas` object is an event target that keeps its state (`Offscreen`) in a slot. A script
//!   cannot make an object with that state, so the slot is the brand check.
//! - An `OffscreenCanvas` that goes to another heap is a record of the page (`worker::Hub::surfaces`). The
//!   number of the record is in the message. It is not a fact: the page gives the canvas only to the global
//!   scope that gets the message (`Hub::accept`, `Hub::claim`).

use super::canvas::{done, memory, picture, spend, with_pixels};
use super::node::{set_slot, slot, SLOT_CANVAS};
use super::{arg, core, define, dom_err, js, Method, R};
use crate::canvas::bitmap::{resample, Bitmap, Offscreen, Owned, Placeholder, Renderer, Surface};
use crate::canvas::paint::{COPY_BYTES, PIXEL_WORK};
use crate::canvas::{over_limits, Charge, Context};
use crate::dom::{DomTree, NodeId, Target};
use gloria_js::{JsResult, ObjId, ObjectKind, Value, Vm};
use std::collections::HashMap;
use std::rc::Rc;

// ---- ImageBitmap ----

/// Makes an `ImageBitmap` object with these pixels. An InvalidStateError: the page has no memory for the pixels.
fn new_bitmap(vm: &mut Vm, px: Vec<u8>, width: u32, height: u32, clean: bool) -> R {
    let (held, foreign) = memory(vm);
    let Some(charge) = Charge::take(&held, px.len(), foreign) else {
        // The next call finds the memory of the objects that the script dropped.
        vm.request_gc();
        return dom_err(vm, "InvalidStateError", "The canvases of the page hold too much memory for an ImageBitmap");
    };
    let bitmap = wrap_bitmap(vm, Owned { px: Rc::new(px), width, height, clean, charge: Rc::new(charge) });
    super::canvas::collect_if_much_memory(vm);
    Ok(bitmap)
}

fn wrap_bitmap(vm: &mut Vm, from: Owned) -> Value {
    let proto = js(vm).proto("ImageBitmap");
    Value::obj(vm.new_host_object(proto, Box::new(Bitmap { px: Some(from.px), width: from.width, height: from.height, clean: from.clean, charge: Some(from.charge) })))
}

fn this_bitmap(vm: &mut Vm, this: Value) -> JsResult<&mut Bitmap> {
    if vm.host_data::<Bitmap>(this).is_none() {
        return vm.type_err("Illegal invocation");
    }
    Ok(vm.host_data_mut::<Bitmap>(this).expect("the value is a bitmap"))
}

fn bitmap_width(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    Ok(Value::num(this_bitmap(vm, this)?.width as f64))
}

fn bitmap_height(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    Ok(Value::num(this_bitmap(vm, this)?.height as f64))
}

fn bitmap_close(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    this_bitmap(vm, this)?.close();
    Ok(Value::UNDEFINED)
}

/// The arguments of `createImageBitmap` after the conversions of `canvas.js`: nine numbers, `[hasRect, sx, sy, sw,
/// sh, flipY, resizeWidth, resizeHeight, pixelated]`. A resize value of 0 says that the option is not there.
struct Cut {
    rect: Option<[f64; 4]>,
    flip: bool,
    resize: (u32, u32),
    pixelated: bool,
}

fn cut(vm: &mut Vm, args: &[Value]) -> JsResult<Cut> {
    let mut n = [0.0f64; 9];
    for (i, v) in n.iter_mut().enumerate() {
        *v = vm.to_number(arg(args, i))?;
        if !v.is_finite() {
            return vm.type_err("An argument of createImageBitmap is not a finite number");
        }
    }
    let side = |v: f64| v.clamp(0.0, u32::MAX as f64) as u32;
    Ok(Cut { rect: (n[0] != 0.0).then_some([n[1], n[2], n[3], n[4]]), flip: n[5] != 0.0, resize: (side(n[6]), side(n[7])), pixelated: n[8] != 0.0 })
}

/// The part of a source that becomes a bitmap: the rectangle in the units of the source (CSS pixels), and the
/// size of the bitmap in pixels.
struct Plan {
    rect: [f64; 4],
    width: u32,
    height: u32,
    smooth: bool,
    flip: bool,
}

/// Calculates the bitmap of `createImageBitmap` for a source with the size `natural`, and counts its work as steps.
fn plan(vm: &mut Vm, natural: (f64, f64), cut: &Cut) -> JsResult<Plan> {
    let [mut sx, mut sy, mut sw, mut sh] = cut.rect.unwrap_or([0.0, 0.0, natural.0, natural.1]);
    if sw == 0.0 || sh == 0.0 {
        return vm.range_err("The rectangle of createImageBitmap has no width or no height");
    }
    // A negative size names the same rectangle from its other corner.
    if sw < 0.0 {
        (sx, sw) = (sx + sw, -sw);
    }
    if sh < 0.0 {
        (sy, sh) = (sy + sh, -sh);
    }
    let (ow, oh) = match cut.resize {
        (0, 0) => (sw.ceil(), sh.ceil()),
        (w, 0) => (w as f64, (sh * w as f64 / sw).ceil()),
        (0, h) => ((sw * h as f64 / sh).ceil(), h as f64),
        (w, h) => (w as f64, h as f64),
    };
    if !(ow >= 1.0 && oh >= 1.0) || ow > u32::MAX as f64 || oh > u32::MAX as f64 || over_limits(ow as u32, oh as u32) {
        return dom_err(vm, "InvalidStateError", "The bitmap of createImageBitmap is larger than the limits of a canvas");
    }
    spend(vm, ow as u64 * oh as u64 * PIXEL_WORK)?;
    Ok(Plan { rect: [sx, sy, sw, sh], width: ow as u32, height: oh as u32, smooth: !cut.pixelated, flip: cut.flip })
}

impl Plan {
    /// The pixels of the bitmap from the pixels of the source.
    fn pixels(&self, px: &[u8], width: u32, height: u32, natural: (f64, f64)) -> Vec<u8> {
        let (kx, ky) = (width as f64 / natural.0, height as f64 / natural.1);
        let [sx, sy, sw, sh] = self.rect;
        resample(px, (width, height), [sx * kx, sy * ky, sw * kx, sh * ky], (self.width, self.height), self.smooth, self.flip)
    }
}

/// Makes the bitmap of `createImageBitmap` from pixels that Rust holds.
fn cut_bitmap(vm: &mut Vm, px: &[u8], width: u32, height: u32, cut: &Cut) -> R {
    let natural = (width as f64, height as f64);
    let plan = plan(vm, natural, cut)?;
    let out = plan.pixels(px, width, height, natural);
    new_bitmap(vm, out, plan.width, plan.height, true)
}

/// `$.bitmapCreate(source, ...cut)`: the bitmap of an `img` element, a canvas, or an `ImageBitmap`.
fn bitmap_create(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let cut = cut(vm, &args[1.min(args.len())..])?;
    // An SVG image has the pixels of its natural size.
    let Some(source) = picture(vm, arg(args, 0), &|_, _| 1.0)? else {
        return dom_err(vm, "InvalidStateError", "The image of createImageBitmap has no pixels now");
    };
    let plan = plan(vm, source.natural, &cut)?;
    let mut out = None;
    with_pixels(vm, &source, |_, px| out = Some(plan.pixels(px, source.width, source.height, source.natural)))?;
    match out {
        Some(px) => new_bitmap(vm, px, plan.width, plan.height, source.clean),
        None => dom_err(vm, "InvalidStateError", "The image of createImageBitmap has no pixels now"),
    }
}

/// `$.bitmapFromData(buffer, offset, width, height, ...cut)`: the bitmap of an `ImageData`.
fn bitmap_from_data(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let cut = cut(vm, &args[4.min(args.len())..])?;
    let Some(bytes) = vm.array_buffer_bytes(arg(args, 0)) else { return dom_err(vm, "InvalidStateError", "The data of the ImageData is detached") };
    let (offset, width, height) = (vm.to_number(arg(args, 1))? as usize, vm.to_number(arg(args, 2))? as u32, vm.to_number(arg(args, 3))? as u32);
    let size = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(4));
    let Some(data) = bytes.get(offset..).zip(size).filter(|(d, n)| *n > 0 && *n <= d.len()).map(|(d, n)| &d[..n]) else {
        return dom_err(vm, "InvalidStateError", "The data of the ImageData is detached");
    };
    spend(vm, data.len() as u64 / COPY_BYTES)?;
    cut_bitmap(vm, data, width, height, &cut)
}

/// `$.bitmapDecode(buffer, ...cut)`: the bitmap of the image file of a `Blob`. The decoder has the limits of the
/// images of a page (`crate::image`), and the work counts as steps of the task.
fn bitmap_decode(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let cut = cut(vm, &args[1.min(args.len())..])?;
    let bytes = super::net::buffer_bytes(vm, arg(args, 0));
    vm.tick(bytes.len() as u64 / super::BYTES_PER_STEP + 1)?;
    // The decoder gets its memory from the limit of the images. The bitmap then is in the limit of the canvases.
    let foreign = super::worker::foreign(vm);
    let working = crate::image::header(&bytes).map(|h| super::with_core(vm, |_, core| core.pictures.reserve(h.work(0), foreign)).flatten());
    if matches!(working, Some(None)) {
        return dom_err(vm, "InvalidStateError", "The page has no memory for the image of the Blob");
    }
    let Some(image) = working.and_then(|_| crate::image::decode(&bytes)) else {
        return dom_err(vm, "InvalidStateError", "The data of the Blob is not an image that the page decodes");
    };
    spend(vm, image.rgba.len() as u64 / COPY_BYTES)?;
    cut_bitmap(vm, &image.rgba, image.width, image.height, &cut)
}

/// The pixels of a bitmap that can go into a message. A `DataCloneError`: the bitmap is closed, or it is not
/// origin-clean (HTML Standard, the serialization steps of `ImageBitmap`).
fn sendable(vm: &mut Vm, v: Value) -> JsResult<Owned> {
    let found = vm.host_data::<Bitmap>(v).map(|b| (b.px.clone().zip(b.charge.clone()), b.width, b.height, b.clean));
    match found {
        None => vm.type_err("The value is not an ImageBitmap"),
        Some((None, ..)) => dom_err(vm, "DataCloneError", "An ImageBitmap that is closed cannot be cloned"),
        Some((_, _, _, false)) => dom_err(vm, "DataCloneError", "An ImageBitmap with pixels of an image from another origin cannot be cloned"),
        Some((Some((px, charge)), width, height, true)) => Ok(Owned { px, width, height, clean: true, charge }),
    }
}

/// `$.isBitmap(value)`: the brand check of the bindings.
fn is_bitmap(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    Ok(Value::bool(vm.host_data::<Bitmap>(arg(args, 0)).is_some()))
}

/// `$.bitmapClone(bitmap)`: a new object with the same pixels (the structured clone in one heap).
fn bitmap_clone(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let pixels = sendable(vm, arg(args, 0))?;
    Ok(wrap_bitmap(vm, pixels))
}

/// `$.bitmapCheck(bitmap)`: throws if the bitmap cannot go into a message.
fn bitmap_check(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    sendable(vm, arg(args, 0))?;
    Ok(Value::UNDEFINED)
}

/// `$.bitmapMove(bitmap)`: a new object with the pixels (a transfer in one heap). The old object is closed.
fn bitmap_move(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let pixels = sendable(vm, arg(args, 0))?;
    if let Some(b) = vm.host_data_mut::<Bitmap>(arg(args, 0)) {
        b.close();
    }
    Ok(wrap_bitmap(vm, pixels))
}

/// `$.bitmapBytes(bitmap, close)`: `[buffer, width, height]`, the pixels for another heap or for a text. With
/// `close`, the bitmap is closed after the copy.
fn bitmap_bytes(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let Owned { px, width, height, .. } = sendable(vm, arg(args, 0))?;
    spend(vm, px.len() as u64 / COPY_BYTES)?;
    let buffer = Value::obj(vm.new_array_buffer(&px)?);
    if vm.to_boolean(arg(args, 1)) {
        if let Some(b) = vm.host_data_mut::<Bitmap>(arg(args, 0)) {
            b.close();
        }
    }
    Ok(Value::obj(vm.new_array(vec![buffer, Value::num(width as f64), Value::num(height as f64)])))
}

/// `$.bitmapMake(buffer, width, height)`: the bitmap of a message of another heap. The numbers come from a text:
/// a TypeError if they do not agree with the bytes, or if the bitmap is larger than the limits of a canvas.
fn bitmap_make(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let (width, height) = (vm.to_number(arg(args, 1))?, vm.to_number(arg(args, 2))?);
    let valid = width >= 1.0 && height >= 1.0 && width <= u32::MAX as f64 && height <= u32::MAX as f64 && width.fract() == 0.0 && height.fract() == 0.0;
    let (w, h) = (width as u32, height as u32);
    if !valid || over_limits(w, h) || super::net::buffer_len(vm, arg(args, 0)) != w as usize * h as usize * 4 {
        return vm.type_err("The data of an ImageBitmap is not valid");
    }
    spend(vm, w as u64 * h as u64 * 4 / COPY_BYTES)?;
    let px = super::net::buffer_bytes(vm, arg(args, 0));
    new_bitmap(vm, px, w, h, true)
}

// ---- OffscreenCanvas ----

/// The state object of an `OffscreenCanvas` object. `None`: the value is not an `OffscreenCanvas`.
pub(crate) fn state_of(vm: &Vm, v: Value) -> Option<Value> {
    // A node is not an `OffscreenCanvas`: the slot of a `canvas` element has its context.
    if v.as_obj().is_none() || NodeId::from_value(vm, v).is_some() {
        return None;
    }
    Some(slot(vm, v, SLOT_CANVAS)).filter(|s| vm.host_data::<Offscreen>(*s).is_some())
}

fn this_state(vm: &mut Vm, this: Value) -> JsResult<Value> {
    match state_of(vm, this) {
        Some(state) => Ok(state),
        None => vm.type_err("Illegal invocation"),
    }
}

/// The state of an `OffscreenCanvas` that a transfer did not take: its width, its height, and its context.
fn live(vm: &mut Vm, state: Value) -> JsResult<(u32, u32, Value)> {
    match vm.host_data::<Offscreen>(state).filter(|o| !o.detached).map(|o| (o.width, o.height, o.context)) {
        Some(facts) => Ok(facts),
        None => dom_err(vm, "InvalidStateError", "The OffscreenCanvas is detached"),
    }
}

/// The context object and the size of an `OffscreenCanvas`. `None`: the value is not an `OffscreenCanvas`.
pub(crate) fn facts(vm: &mut Vm, v: Value) -> JsResult<Option<(Value, (u32, u32))>> {
    let Some(state) = state_of(vm, v) else { return Ok(None) };
    let (width, height, context) = live(vm, state)?;
    Ok(Some((context, (width, height))))
}

/// Makes an `OffscreenCanvas` object. `like` is the constructor of a `new` expression, if a script called one.
fn new_offscreen(vm: &mut Vm, like: Option<Value>, width: u32, height: u32, link: Option<Rc<Surface>>) -> R {
    let proto = js(vm).proto("OffscreenCanvas");
    let target = Box::new(Target::default());
    let canvas = match like {
        Some(new_target) => vm.create_from_ctor(new_target, proto, ObjectKind::Host(target))?,
        None => vm.new_host_object(proto, target),
    };
    let plain = vm.realm.object_proto;
    let state = vm.new_host_object(plain, Box::new(Offscreen { width, height, context: Value::UNDEFINED, link, detached: false }));
    set_slot(vm, Value::obj(canvas), SLOT_CANVAS, Value::obj(state));
    Ok(Value::obj(canvas))
}

/// A value of the type `[EnforceRange] unsigned long long`. A size above the largest side of a bitmap makes a
/// canvas without a bitmap, so the function keeps at most `u32::MAX`.
fn side(vm: &mut Vm, v: Value) -> JsResult<u32> {
    let n = vm.to_number(v)?;
    if !n.is_finite() || n.trunc() < 0.0 || n.trunc() > 9_007_199_254_740_991.0 {
        return vm.type_err("The size of an OffscreenCanvas is not in the range of its type");
    }
    Ok(n.trunc().min(u32::MAX as f64) as u32)
}

/// `new OffscreenCanvas(width, height)`.
pub(crate) fn constructor(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let new_target = vm.new_target;
    if new_target.is_undefined() {
        return vm.type_err("The constructor OffscreenCanvas needs 'new'");
    }
    if args.len() < 2 {
        return vm.type_err("OffscreenCanvas needs 2 arguments");
    }
    let (width, height) = (side(vm, args[0])?, side(vm, args[1])?);
    new_offscreen(vm, Some(new_target), width, height, None)
}

fn get_width(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let state = this_state(vm, this)?;
    Ok(Value::num(vm.host_data::<Offscreen>(state).map_or(0, |o| o.width) as f64))
}

fn get_height(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let state = this_state(vm, this)?;
    Ok(Value::num(vm.host_data::<Offscreen>(state).map_or(0, |o| o.height) as f64))
}

/// Sets the width or the height. The bitmap of the context becomes transparent black with the new size.
fn set_side(vm: &mut Vm, this: Value, args: &[Value], width: bool) -> R {
    let state = this_state(vm, this)?;
    let value = side(vm, arg(args, 0))?;
    let (w, h, context) = live(vm, state)?;
    let (w, h) = if width { (value, h) } else { (w, value) };
    if let Some(o) = vm.host_data_mut::<Offscreen>(state) {
        (o.width, o.height) = (w, h);
    }
    if let Some(c) = vm.host_data_mut::<Context>(context) {
        c.set_size(w, h);
        done(vm, context)?;
    } else if vm.host_data::<Renderer>(context).is_some() {
        set_output(vm, context, None);
    }
    Ok(Value::UNDEFINED)
}

fn set_width(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    set_side(vm, this, args, true)
}

fn set_height(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    set_side(vm, this, args, false)
}

/// `offscreen.getContext(type, options)`.
fn get_context(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let state = this_state(vm, this)?;
    if args.is_empty() {
        return vm.type_err("getContext needs 1 argument");
    }
    let kind = super::string(vm, args[0])?;
    live(vm, state)?;
    let link = vm.host_data::<Offscreen>(state).and_then(|o| o.link.clone());
    let read = |vm: &Vm| vm.host_data::<Offscreen>(state).map_or(Value::UNDEFINED, |o| o.context);
    let size = |vm: &Vm| vm.host_data::<Offscreen>(state).map_or((0, 0), |o| (o.width, o.height));
    let owner = super::canvas::Owner { canvas: this, existing: &read, size: &size, link, proto: "OffscreenCanvasRenderingContext2D" };
    super::canvas::make_context(vm, owner, &kind, arg(args, 1))
}

/// `offscreen.transferToImageBitmap()`: a bitmap with the pixels of the canvas. The canvas is transparent black
/// after the call.
fn transfer_to_image_bitmap(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let state = this_state(vm, this)?;
    let (width, height, context) = live(vm, state)?;
    if context.is_undefined() {
        return dom_err(vm, "InvalidStateError", "The OffscreenCanvas has no context");
    }
    if let Some(c) = vm.host_data_mut::<Context>(context) {
        let clean = c.clean;
        let taken = c.take_bitmap();
        done(vm, context)?;
        let Some((px, charge)) = taken else { return dom_err(vm, "InvalidStateError", "The OffscreenCanvas has no bitmap") };
        return Ok(wrap_bitmap(vm, Owned { px, width, height, clean, charge: Rc::new(charge) }));
    }
    let taken = vm.host_data_mut::<Renderer>(context).and_then(|r| Some(Owned { px: r.px.take()?, charge: r.charge.take()?, width: r.width, height: r.height, clean: r.clean }));
    set_output(vm, context, None);
    match taken {
        Some(pixels) => Ok(wrap_bitmap(vm, pixels)),
        None => {
            if width == 0 || height == 0 || over_limits(width, height) {
                return dom_err(vm, "InvalidStateError", "The OffscreenCanvas has no bitmap");
            }
            spend(vm, width as u64 * height as u64 * 4 / COPY_BYTES)?;
            new_bitmap(vm, vec![0; width as usize * height as usize * 4], width, height, true)
        }
    }
}

/// `$.isOffscreen(value)`: the brand check of the bindings.
fn is_offscreen(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    Ok(Value::bool(state_of(vm, arg(args, 0)).is_some()))
}

/// The state of a canvas that a transfer can take (HTML Standard, the transfer steps of `OffscreenCanvas`): a
/// `DataCloneError` for a detached canvas, and an `InvalidStateError` for a canvas with a context.
fn movable(vm: &mut Vm, v: Value) -> JsResult<Value> {
    let Some(state) = state_of(vm, v) else { return vm.type_err("The value is not an OffscreenCanvas") };
    match vm.host_data::<Offscreen>(state).map(|o| (o.detached, o.context.is_undefined())) {
        Some((false, true)) => Ok(state),
        Some((true, _)) => dom_err(vm, "DataCloneError", "An OffscreenCanvas that is detached cannot be transferred"),
        _ => dom_err(vm, "InvalidStateError", "An OffscreenCanvas with a context cannot be transferred"),
    }
}

/// `$.offscreenCheck(canvas)`: throws if a transfer cannot take the canvas.
fn offscreen_check(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    movable(vm, arg(args, 0))?;
    Ok(Value::UNDEFINED)
}

/// Takes the state of a canvas for a transfer: the width, the height, and the connection to the placeholder.
fn detach(vm: &mut Vm, state: Value) -> (u32, u32, Option<Rc<Surface>>) {
    let Some(o) = vm.host_data_mut::<Offscreen>(state) else { return (0, 0, None) };
    o.detached = true;
    let taken = (o.width, o.height, o.link.take());
    (o.width, o.height) = (0, 0);
    taken
}

/// `$.offscreenMove(canvas)`: a new object with the state of the canvas (a transfer in one heap).
fn offscreen_move(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let state = movable(vm, arg(args, 0))?;
    let (width, height, link) = detach(vm, state);
    new_offscreen(vm, None, width, height, link)
}

/// `$.offscreenLeave(canvas)`: the canvas goes into a message for another heap. The result is the number of the
/// record of the page.
fn offscreen_leave(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let state = movable(vm, arg(args, 0))?;
    if core(vm).is_none_or(|c| c.workers.surfaces.len() >= crate::worker::MAX_SURFACES) {
        return dom_err(vm, "DataCloneError", "The page has too many OffscreenCanvas objects in messages");
    }
    let (width, height, link) = detach(vm, state);
    let id = core(vm).map_or(0, |c| {
        let doc = c.doc_id;
        c.workers.surface_leave(doc, width, height, link)
    });
    Ok(Value::num(id as f64))
}

/// `$.offscreenArrive(id)`: the canvas of a message of another heap. `null`: the message of the current task has
/// no canvas with this number.
fn offscreen_arrive(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let id = vm.to_number(arg(args, 0))? as u32;
    let found = core(vm).and_then(|c| {
        let (doc, worker) = (c.doc_id, c.worker_id);
        c.workers.surface_arrive(id, doc).map(|t| (t, worker))
    });
    let Some((transit, worker)) = found else { return Ok(Value::NULL) };
    if let Some(link) = &transit.link {
        link.worker.set(worker);
    }
    new_offscreen(vm, None, transit.width, transit.height, transit.link)
}

// ---- ImageBitmapRenderingContext ----

/// Sets the output bitmap of an `ImageBitmapRenderingContext`. `None`: transparent black with the size of the canvas.
pub(crate) fn set_output(vm: &mut Vm, context: Value, bitmap: Option<Owned>) {
    let Some(canvas) = vm.host_data::<Renderer>(context).map(|r| r.canvas) else { return };
    let size = match state_of(vm, canvas) {
        Some(state) => vm.host_data::<Offscreen>(state).map_or((0, 0), |o| (o.width, o.height)),
        None => NodeId::from_value(vm, canvas).map_or((0, 0), |n| crate::canvas::element_size(vm, n)),
    };
    let Some(r) = vm.host_data_mut::<Renderer>(context) else { return };
    match bitmap {
        Some(b) => (r.px, r.width, r.height, r.clean, r.charge) = (Some(b.px), b.width, b.height, b.clean, Some(b.charge)),
        None => (r.px, r.width, r.height, r.clean, r.charge) = (None, size.0, size.1, true, None),
    }
    output_changed(vm, context);
}

/// The output bitmap of an `ImageBitmapRenderingContext` changed: the page paints the canvas again, and a
/// placeholder gets the pixels at the end of the task.
pub(crate) fn output_changed(vm: &mut Vm, context: Value) {
    let Some(r) = vm.host_data_mut::<Renderer>(context) else { return };
    r.version += 1;
    let offer = r.link.as_ref().and_then(|link| link.offer(r.px.clone(), r.width, r.height, r.clean).then(|| link.clone()));
    if let Some(core) = core(vm) {
        core.canvas_epoch += 1;
        core.surface_offers.extend(offer);
    }
}

fn renderer_canvas(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    match vm.host_data::<Renderer>(this).map(|r| r.canvas) {
        Some(canvas) => Ok(canvas),
        None => vm.type_err("Illegal invocation"),
    }
}

/// `context.transferFromImageBitmap(bitmap)`: the canvas shows the pixels of the bitmap, and the bitmap is closed.
/// `null` makes the canvas transparent black.
fn transfer_from_image_bitmap(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    if vm.host_data::<Renderer>(this).is_none() {
        return vm.type_err("Illegal invocation");
    }
    if args.is_empty() {
        return vm.type_err("transferFromImageBitmap needs 1 argument");
    }
    if args[0].is_null() {
        set_output(vm, this, None);
        return Ok(Value::UNDEFINED);
    }
    let Some(b) = vm.host_data_mut::<Bitmap>(args[0]) else { return vm.type_err("The argument is not an ImageBitmap") };
    let taken = b.px.take().zip(b.charge.take()).map(|(px, charge)| Owned { px, width: b.width, height: b.height, clean: b.clean, charge });
    b.close();
    match taken {
        Some(bitmap) => set_output(vm, this, Some(bitmap)),
        None => return dom_err(vm, "InvalidStateError", "The ImageBitmap is closed"),
    }
    Ok(Value::UNDEFINED)
}

// ---- The placeholder ----

/// `canvas.transferControlToOffscreen()`: an `OffscreenCanvas` whose frames the `canvas` element shows.
fn transfer_control(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let Some(node) = NodeId::from_value(vm, this).filter(|n| vm.is_html(*n, "canvas")) else { return vm.type_err("Illegal invocation") };
    if !slot(vm, this, SLOT_CANVAS).is_undefined() {
        return dom_err(vm, "InvalidStateError", "The canvas has a context, or it gave its control to an OffscreenCanvas");
    }
    let (width, height) = crate::canvas::element_size(vm, node);
    let (held, foreign) = memory(vm);
    let surface = Surface::new(held, foreign);
    let plain = vm.realm.object_proto;
    let placeholder = vm.new_host_object(plain, Box::new(Placeholder { surface: surface.clone() }));
    set_slot(vm, this, SLOT_CANVAS, Value::obj(placeholder));
    new_offscreen(vm, None, width, height, Some(surface))
}

// ---- Install ----

pub(crate) fn install(vm: &mut Vm, protos: &HashMap<&'static str, ObjId>) {
    define(vm, protos["ImageBitmap"], &[("close", 0, bitmap_close)], &[("width", bitmap_width, None), ("height", bitmap_height, None)]);
    define(
        vm,
        protos["OffscreenCanvas"],
        &[("getContext", 1, get_context), ("transferToImageBitmap", 0, transfer_to_image_bitmap)],
        &[("width", get_width, Some(set_width)), ("height", get_height, Some(set_height))],
    );
    define(vm, protos["ImageBitmapRenderingContext"], &[("transferFromImageBitmap", 1, transfer_from_image_bitmap)], &[("canvas", renderer_canvas, None)]);
    if let Some(proto) = protos.get("HTMLCanvasElement") {
        define(vm, *proto, &[("transferControlToOffscreen", 0, transfer_control)], &[]);
    }
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[Method] = &[
        ("isBitmap", 1, is_bitmap),
        ("bitmapCreate", 10, bitmap_create),
        ("bitmapFromData", 13, bitmap_from_data),
        ("bitmapDecode", 10, bitmap_decode),
        ("bitmapCheck", 1, bitmap_check),
        ("bitmapClone", 1, bitmap_clone),
        ("bitmapMove", 1, bitmap_move),
        ("bitmapBytes", 2, bitmap_bytes),
        ("bitmapMake", 3, bitmap_make),
        ("isOffscreen", 1, is_offscreen),
        ("offscreenCheck", 1, offscreen_check),
        ("offscreenMove", 1, offscreen_move),
        ("offscreenLeave", 1, offscreen_leave),
        ("offscreenArrive", 1, offscreen_arrive),
    ];
    for (name, length, f) in list {
        vm.method(internal, name, *length, *f);
    }
}
