//! The functions of the window that need the page: timers, the console log, dialogs, values of the layout, the URL,
//! and the scripts that a script puts into the document. The prelude makes the interfaces from these functions.

use super::{arg, core, node_arg, nv, string, this_el, with_core, R};
use crate::css::sheet::MediaList;
use crate::dom::{DomTree, NodeId};
use crate::geom::{Point, Rect};
use crate::net::url::Url;
use crate::page::{LogLevel, Timer};
use crate::paint::build::Map;
use crate::scroll::{Behavior, Intent};
use crate::style::{ComputedStyle, Position};
use gloria_js::{JsResult, ObjId, Value, Vm};
use std::collections::HashMap;
use std::rc::Rc;

/// The function that runs the task of the page (`Core::task`). The page calls it through the engine, so that the
/// Rust code of the task runs as a native function.
pub(crate) fn trampoline(vm: &mut Vm) -> Value {
    Value::obj(vm.make_native("task", 0, run_task, false))
}

fn run_task(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    match core(vm).and_then(|c| c.task.take()) {
        Some(task) => task(vm),
        None => Ok(Value::UNDEFINED),
    }
}

/// The steps for a `script` element that a script put into the document. A classic script with text runs now.
/// A script with a `src` attribute and a module go to the page: they run after the current task.
pub(crate) fn prepare_script(vm: &mut Vm, node: NodeId) -> JsResult<()> {
    use super::node::{set_slot, slot, SLOT_STARTED};
    if slot(vm, node.value(), SLOT_STARTED) == Value::TRUE || !vm.is_connected(node) {
        return Ok(());
    }
    let ty = vm.attr(node, "type").map(|t| t.trim_ascii().to_ascii_lowercase());
    let module = match ty.as_deref() {
        Some("module") => true,
        None | Some("") => false,
        Some(t) if crate::net::mime::is_javascript_mime_type_essence_match(t) => false,
        Some(_) => return Ok(()),
    };
    let has_src = vm.has_attr(node, "src");
    let text = vm.text_content(node);
    if !has_src && text.is_empty() {
        return Ok(());
    }
    if has_src || module {
        vm.document_data_mut().pinned.push(node);
        if let Some(c) = core(vm) {
            if !c.dynamic_scripts.contains(&node) {
                c.dynamic_scripts.push(node);
            }
        }
        return Ok(());
    }
    set_slot(vm, node.value(), SLOT_STARTED, Value::TRUE);
    if !crate::policy::inline_ok(vm, crate::csp::Inline::Script, &text, Some(node)) {
        return Ok(());
    }
    let old = vm.document_data_mut().current_script.replace(node);
    // A script that a script made has no line in the text of the document.
    let url = core(vm).map(|c| c.url.clone()).unwrap_or_default();
    let line = vm.source_line(node).saturating_sub(1);
    let result = vm.eval_script_at(&text, &url, line, 0);
    vm.document_data_mut().current_script = old;
    match result {
        Ok(_) => Ok(()),
        Err(e) => super::events::report(vm, e),
    }
}

/// `$.setTimer(delay, repeat)`: makes a timer and returns its id. The prelude keeps the callback.
/// The delay is a whole number of milliseconds: `setTimeout` converts it with ToInt32 (HTML Standard, the
/// argument is a `long`), and `AbortSignal.timeout` gives an integer. Rust drops a fraction again: timers with a
/// fraction of a millisecond would let a script measure the clock more precisely than `Core::now`.
fn set_timer(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let delay = vm.to_number(arg(args, 0))?;
    let repeat = vm.to_boolean(arg(args, 1));
    let mut delay = if delay.is_finite() { delay.max(0.0).trunc() } else { 0.0 };
    let flat = vm.to_boolean(arg(args, 2));
    let Some(c) = core(vm) else { return Ok(Value::int(0)) };
    // A timer that a timer made is nested. After five levels, the delay is 4 ms or more (HTML Standard, "timers").
    // A task of the scheduler (`flat`) is not a timer of a script: it has no nesting.
    let nesting = if flat { 0 } else { c.timer_nesting + 1 };
    if nesting > 5 {
        delay = delay.max(4.0);
    }
    let id = c.next_timer_id;
    c.next_timer_id += 1;
    let due = c.clock_now() + delay;
    c.timers.insert(id, Timer { id, due, repeat: repeat.then_some(delay), nesting });
    Ok(Value::num(id as f64))
}

fn clear_timer(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let id = vm.to_number(arg(args, 0))?;
    if let Some(c) = core(vm) {
        if id >= 0.0 && id <= u32::MAX as f64 && id.fract() == 0.0 {
            c.timers.remove(&(id as u32));
        }
    }
    Ok(Value::UNDEFINED)
}

fn request_frame(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    if let Some(c) = core(vm) {
        c.frame_requested = true;
    }
    Ok(Value::UNDEFINED)
}

fn now(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    Ok(Value::num(core(vm).map_or(0.0, |c| c.now())))
}

/// `$.timeOrigin()`: `performance.timeOrigin` (`Core::time_origin_wall`), or null if the global scope has no state
/// yet. The prelude keeps the first number.
fn time_origin(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    let wall = vm.zones.clock.now();
    Ok(core(vm).map_or(Value::NULL, |c| Value::num(c.time_origin_wall(wall))))
}

/// `$.log(level, text)`: one line of the console log.
fn log(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let level = match string(vm, arg(args, 0))?.as_str() {
        "debug" => LogLevel::Debug,
        "info" => LogLevel::Info,
        "warn" => LogLevel::Warn,
        "error" => LogLevel::Error,
        _ => LogLevel::Log,
    };
    let text = string(vm, arg(args, 1))?;
    // The position of the script that called `console`. The code of the bindings has no URL, so it is not found.
    let pos = vm.current_pos();
    if let Some(c) = core(vm) {
        c.log_at(level, text, pos);
    }
    Ok(Value::UNDEFINED)
}

/// `$.dialog(kind, message, default)`: `alert`, `confirm`, or `prompt` of the host.
fn dialog(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let kind = string(vm, arg(args, 0))?;
    let message = string(vm, arg(args, 1))?;
    let default = string(vm, arg(args, 2))?;
    // The `sandbox` attribute of a frame can forbid dialogs.
    let dialogs = core(vm).filter(|c| !c.sandbox.modals).and_then(|c| c.dialogs.as_mut());
    Ok(match (kind.as_str(), dialogs) {
        ("alert", Some(d)) => {
            d.alert(&message);
            Value::UNDEFINED
        }
        ("confirm", Some(d)) => Value::bool(d.confirm(&message)),
        ("prompt", Some(d)) => match d.prompt(&message, &default) {
            Some(text) => vm.str(&text),
            None => Value::NULL,
        },
        ("confirm", None) => Value::FALSE,
        ("prompt", None) => Value::NULL,
        _ => Value::UNDEFINED,
    })
}

pub(super) fn numbers(vm: &mut Vm, list: &[f32]) -> Value {
    Value::obj(vm.new_array(list.iter().map(|n| Value::num(*n as f64)).collect()))
}

/// `$.viewport()`: the width, the height, the device pixel ratio, the scroll offset, the size of the content, and
/// the smallest scroll offset. The function makes the layout current.
fn viewport(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    let v = with_core(vm, |vm, c| {
        c.update_layout(vm);
        let s = c.content_size();
        let min = c.scroll_range.min;
        [c.viewport.width, c.viewport.height, c.viewport.device_pixel_ratio, c.scroll.x, c.scroll.y, s.width, s.height, min.x, min.y]
    });
    Ok(numbers(vm, &v.unwrap_or([0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0])))
}

/// `$.viewportSize()`: the width, the height, the device pixel ratio, and the size of the screen. The screen of a
/// document in a frame is its viewport. The function makes the layout current only after a change of the viewport tag.
fn viewport_size(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    if crate::dom::viewport_tag_changed(vm) {
        with_core(vm, |vm, c| c.update_layout(vm));
    }
    let v = core(vm).map_or([0.0, 0.0, 1.0, 0.0, 0.0], |c| {
        let screen = if c.frame_id == 0 { c.screen } else { c.viewport };
        [c.viewport.width, c.viewport.height, c.viewport.device_pixel_ratio, screen.width, screen.height]
    });
    Ok(numbers(vm, &v))
}

/// `$.visualViewport()`: the offset of the visual viewport in the layout viewport, its place in the document, its size,
/// and its scale. The function makes the layout current.
fn visual_viewport(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    let v = with_core(vm, |vm, c| {
        c.update_layout(vm);
        let (view, page) = (c.view(), c.view_scroll());
        [view.rect.x, view.rect.y, page.x, page.y, view.rect.width, view.rect.height, view.scale]
    });
    Ok(numbers(vm, &v.unwrap_or([0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0])))
}

fn scroll_to(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let (x, y) = (vm.to_number(arg(args, 0))? as f32, vm.to_number(arg(args, 1))? as f32);
    let (behavior, intent) = scroll_kind(vm, arg(args, 2), arg(args, 3))?;
    let to = Point::new(if x.is_finite() { x } else { 0.0 }, if y.is_finite() { y } else { 0.0 });
    let steps = with_core(vm, |vm, c| {
        c.update_layout(vm);
        c.move_scroll(vm, None, to, behavior, intent)
    });
    vm.tick(steps.unwrap_or(0))?;
    Ok(Value::UNDEFINED)
}

/// The kind of a scroll of a script: 0 for `auto`, 1 for `instant`, and 2 for `smooth`; `by` is true for a distance.
fn scroll_kind(vm: &mut Vm, behavior: Value, by: Value) -> JsResult<(Behavior, Intent)> {
    let behavior = match behavior {
        v if v.is_undefined() => Behavior::Auto,
        v => match vm.to_number(v)? as u8 {
            1 => Behavior::Instant,
            2 => Behavior::Smooth,
            _ => Behavior::Auto,
        },
    };
    Ok((behavior, if vm.to_boolean(by) { Intent::Direction } else { Intent::End }))
}

/// How a node goes from the coordinates of the layout slots (the page, without scroll offsets) to the viewport.
pub(crate) struct Place {
    /// The sum of the scroll offsets that move the node: the scroll containers around it, and the viewport.
    pub scroll: Point,
    /// The transforms of the boxes around the node, for coordinates after the scroll. The transform of the node
    /// itself is in it.
    pub map: Map,
}

impl Place {
    /// The bounds on the screen of a rectangle that the scroll offsets already moved.
    pub fn bounds(&self, r: Rect) -> Rect {
        self.map.bounds(r)
    }
}

/// Finds the place of a node. The walk follows the containing blocks: a box that is out of flow does not move with
/// the scroll containers and the transforms between it and its containing block. The walk counts as steps.
/// `scroll` is the scroll offset of the viewport, and `sticky` has the offsets of the boxes with `position: sticky`.
pub(crate) fn place(vm: &mut Vm, n: NodeId, scroll: Point, sticky: &HashMap<NodeId, Point>) -> JsResult<Place> {
    super::node::count_ancestors(vm, n)?;
    // The node and its containing blocks, from the node to the viewport. The last box of the list with
    // `position: fixed` and no containing block does not scroll with the viewport.
    let mut chain = vec![n];
    let mut scroll = scroll;
    let mut at = n;
    loop {
        let position = vm.style(at).map_or(Position::Static, |s| s.position);
        // The box of an element of the top layer is a child of the viewport.
        let top = vm.state(at).intersects(crate::dom::ElementState::TOP_LAYER);
        let mut cur = vm.flat_parent_element(at).filter(|_| !top);
        while let Some(p) = cur {
            let found = match position {
                Position::Fixed => vm.contains_fixed(p),
                Position::Absolute => vm.contains_absolute(p),
                _ => true,
            };
            if found {
                break;
            }
            cur = vm.flat_parent_element(p);
        }
        match cur {
            Some(p) => chain.push(p),
            None => {
                if position == Position::Fixed {
                    scroll = Point::default();
                }
                break;
            }
        }
        at = chain[chain.len() - 1];
    }
    let mut map = Map::None;
    // The nearest box that makes a space for its children.
    let mut space: Option<(Rc<ComputedStyle>, Rect)> = None;
    for (i, b) in chain.iter().enumerate().rev() {
        let wanted = |s: &&Rc<ComputedStyle>| s.has_transform() || s.in_space || s.makes_space();
        if let Some((s, r)) = vm.transformable_style(*b).filter(wanted).cloned().zip(vm.layout_rect(*b)) {
            let shift = sticky.get(b).copied().unwrap_or_default();
            let rect = r.translate(shift.x - scroll.x, shift.y - scroll.y);
            map = map.enter(&s, &rect, space.as_ref().map(|(s, r)| (&**s, r)));
            if s.makes_space() {
                space = Some((s, rect));
            }
        }
        if i > 0 {
            let s = vm.scroll_offset(*b);
            scroll = Point::new(scroll.x + s.x, scroll.y + s.y);
        }
    }
    Ok(Place { scroll, map })
}

/// The rectangles of the fragments of an element, with the place of the element and its sticky offset.
pub(super) struct ClientRects {
    /// The border boxes in the coordinates of the page: no scroll offset and no transform is in them.
    page: Vec<Rect>,
    inline: bool,
    /// True for an element in an `svg` element: the rectangle is its bounding box, and it has no box.
    drawn: bool,
    pub place: Place,
    shift: Point,
}

impl ClientRects {
    /// The rectangle of a fragment in the viewport, without the transforms.
    pub fn scrolled(&self, r: &Rect) -> Rect {
        r.translate(self.shift.x - self.place.scroll.x, self.shift.y - self.place.scroll.y)
    }
}

/// `None` for an element without a box. The function makes the layout current.
pub(super) fn client_rects(vm: &mut Vm, el: NodeId) -> JsResult<Option<ClientRects>> {
    let (mut page, steps, inline, scroll, sticky) = with_core(vm, |vm, c| {
        c.update_layout(vm);
        let sticky = c.update_sticky(vm);
        let boxes = c.boxes(vm);
        let (page, steps) = boxes.map(|b| b.rects(vm, el)).unwrap_or_default();
        // An inline element that has only blocks has no fragment of its own.
        let inline = boxes.is_some_and(|b| b.of(el).first().is_none_or(|b| b.inline));
        (page, steps, inline, c.scroll, sticky)
    })
    .unwrap_or_default();
    vm.tick(steps)?;
    let mut el = el;
    let mut drawn = false;
    if page.is_empty() {
        let Some((root, rect)) = super::svg::drawn_rect(vm, el)? else { return Ok(None) };
        (el, page, drawn) = (root, vec![rect], true);
    }
    let place = place(vm, el, scroll, &sticky)?;
    // A box with `position: sticky`, or a box in one, moves with the scroll offsets.
    let shift = sticky.get(&el).copied().unwrap_or_default();
    Ok(Some(ClientRects { page, inline, drawn, place, shift }))
}

/// The smallest rectangle around the rectangles that have an area (CSSOM View, `getBoundingClientRect`). It is
/// the first one if none has an area.
fn around(rects: impl Iterator<Item = Rect>) -> Rect {
    let mut first = None;
    let mut sum: Option<Rect> = None;
    for r in rects {
        first = first.or(Some(r));
        if r.width != 0.0 || r.height != 0.0 {
            sum = Some(sum.map_or(r, |s| s.union(&r)));
        }
    }
    sum.or(first).unwrap_or_default()
}

/// A list of rectangles for the bindings: four numbers for each one.
pub(super) fn rect_list(vm: &mut Vm, list: Vec<Rect>) -> R {
    let numbers: Vec<f32> = list.iter().flat_map(|r| [r.x, r.y, r.width, r.height]).collect();
    Ok(self::numbers(vm, &numbers))
}

/// `$.rect(el)`: the box of an element. The result is `[x, y, width, height, pageX, pageY, box, left, top, boundsWidth,
/// boundsHeight, zoom]`: the bounds of the border boxes of all its fragments in viewport coordinates without the
/// transforms, the offset of the first fragment from the page, the kind of the box (0: no box, 1: a box, 2: an
/// inline box), the bounds with the transforms, and the zoom of the element. `width` and `height` have no zoom.
/// An element without a box gives zeros.
fn rect(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let v = match client_rects(vm, el)? {
        Some(c) => {
            let r = around(c.page.iter().map(|r| c.scrolled(r)));
            let b = around(c.page.iter().map(|r| c.place.bounds(c.scrolled(r))));
            let kind = if c.drawn { 0.0 } else if c.inline { 2.0 } else { 1.0 };
            let zoom = zoom_of(vm, el);
            [r.x, r.y, r.width / zoom, r.height / zoom, c.page[0].x, c.page[0].y, kind, b.x, b.y, b.width, b.height, zoom]
        }
        None => [0.0; 12],
    };
    Ok(numbers(vm, &v))
}

/// `$.rects(el)`: the bounds of the border box of each fragment of an element in viewport coordinates, with the
/// transforms. The list has four numbers for each fragment: x, y, width, and height.
fn rects(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let list = client_rects(vm, el)?.map(|c| c.page.iter().map(|r| c.place.bounds(c.scrolled(r))).collect());
    rect_list(vm, list.unwrap_or_default())
}

/// `$.containsFixed(el)`: true if the box of the element is the containing block of the fixed boxes in it: it has a
/// transform or a filter.
fn contains_fixed(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    with_core(vm, |vm, c| c.update_layout(vm));
    Ok(Value::bool(vm.contains_fixed(el)))
}

/// `$.checkVisibility(el, opacity, visibility)`: true if the element has a box and no element around it skips its
/// content (CSSOM View, `checkVisibility`). `opacity` also asks for an opacity that is not zero, and `visibility` for
/// `visibility: visible`. The engine never skips the content of `content-visibility: auto`.
fn check_visibility(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let (opacity, visibility) = (arg(args, 1) == Value::TRUE, arg(args, 2) == Value::TRUE);
    with_core(vm, |vm, c| c.update_layout(vm));
    super::node::count_ancestors(vm, el)?;
    let mut visible = vm.is_connected(el)
        && vm.style(el).is_some_and(|s| s.display != crate::style::Display::Contents && (!visibility || s.visibility == crate::style::Visibility::Visible))
        && !vm.is_skipped(el);
    let mut at = Some(el);
    while let Some(n) = at.filter(|_| visible) {
        visible = vm.style(n).is_some_and(|s| s.display != crate::style::Display::None && (!opacity || s.opacity != 0.0));
        let parent = vm.flat_parent_element(n);
        // The content of a closed `details` element has no boxes.
        if parent.is_some_and(|p| vm.is_html(p, "details") && !vm.has_attr(p, "open")) && !crate::input::focus::is_details_summary(vm, n) {
            visible = false;
        }
        at = parent;
    }
    Ok(Value::bool(visible))
}

/// `$.showPicker(el)`: `showPicker()` of an `input` or a `select` element. Rust makes the checks (HTML Standard, section
/// 4.10.5.4) and uses the action of the user. The page opens the picker after the task (`Page::show_picker`).
fn show_picker(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let select = vm.is_html(el, "select");
    if !select && !vm.is_html(el, "input") {
        return vm.type_err("Illegal invocation");
    }
    if !crate::forms::is_mutable(vm, el) {
        return super::dom_err(vm, "InvalidStateError", "The user cannot change the control");
    }
    // The file type and the color type open their picker with a click in each frame.
    if crate::frames::foreign_document(vm) && (select || !matches!(crate::forms::input_type(vm, el).as_str(), "file" | "color")) {
        return super::dom_err(vm, "SecurityError", "A frame of another origin cannot show this picker");
    }
    let active = core(vm).is_some_and(|c| !c.picker_spent && c.hosts.clock.now() - c.activated <= crate::page::ACTIVATION_MS);
    if !active {
        return super::dom_err(vm, "NotAllowedError", "A picker needs an action of the user");
    }
    if select && check_visibility(vm, Value::UNDEFINED, &[el.value()])? != Value::TRUE {
        return super::dom_err(vm, "NotSupportedError", "The select element has no box");
    }
    vm.document_data_mut().pinned.push(el);
    if let Some(c) = core(vm) {
        c.picker_spent = true;
        c.actions.push_back(crate::page::Action::ShowPicker(el));
    }
    Ok(Value::UNDEFINED)
}

/// `$.scroll(el)` and `$.setScroll(el, x, y)`: the scroll offset of a scroll container.
fn scroll(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    // A layout can move the offset: the range changes, and a container stays at its snap areas.
    let steps = with_core(vm, |vm, c| {
        c.update_layout(vm);
        c.measure_text(vm, el)
    });
    vm.tick(steps.unwrap_or(0))?;
    let (s, zoom) = (vm.scroll_offset(el), zoom_of(vm, el));
    Ok(numbers(vm, &[s.x / zoom, s.y / zoom]))
}

/// `$.scrollArea(el)`: the width and the height of the scrollable overflow of an element that is not in its
/// padding box. `scrollWidth` is `clientWidth` plus the first number.
fn scroll_area(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let (size, steps) = with_core(vm, |vm, c| {
        c.update_layout(vm);
        let steps = c.measure_text(vm, el);
        (c.scroll_area(el).size(), steps)
    })
    .unwrap_or_default();
    vm.tick(steps)?;
    let zoom = zoom_of(vm, el);
    Ok(numbers(vm, &[size.x / zoom, size.y / zoom]))
}

/// The zoom that an element uses. `offsetWidth`, `clientWidth`, `scrollTop`, and the others like them are in the
/// lengths of the element, without its zoom.
fn zoom_of(vm: &Vm, el: NodeId) -> f32 {
    vm.style(el).map_or(1.0, |s| s.used_zoom())
}

/// One axis of `scrollIntoView`: the new scroll offset. `start` and `size` give the place of the element in the
/// coordinates of the scroll offset, `view` is the size of the scrollport, and `now` is the current offset.
/// `how` is 0 for the left or the top edge, 1 for the center, 2 for the right or the bottom edge, and 3 for
/// the nearest edge.
fn into_view(how: u8, start: f32, size: f32, view: f32, now: f32) -> f32 {
    match how {
        0 => start,
        1 => start + (size - view) / 2.0,
        2 => start + size - view,
        _ => {
            let (before, after) = (start < now, start + size > now + view);
            // CSSOM View, "scroll a target into view": an element that is larger than the scrollport and that
            // fills it does not move.
            if before == after {
                now
            } else if (before && size <= view) || (after && size > view) {
                start
            } else {
                start + size - view
            }
        }
    }
}

/// `$.scrollIntoView(el, block, inline)`: scrolls each scroll container around the element, and then the
/// viewport, so that the element shows (CSSOM View, section 6). `block` and `inline` are 0 for `start`, 1 for
/// `center`, 2 for `end`, and 3 for `nearest`. The start of the inline axis is the right edge in a scroll
/// container from right to left, and the block axis is the horizontal axis in a vertical scroll container.
fn scroll_into_view(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let block = vm.to_number(arg(args, 1))? as u8;
    let inline = vm.to_number(arg(args, 2))? as u8;
    let (behavior, intent) = scroll_kind(vm, arg(args, 3), Value::FALSE)?;
    with_core(vm, |vm, c| c.update_layout(vm));
    let Some(target) = vm.layout_rect(el) else { return Ok(Value::UNDEFINED) };
    let target = vm.style(el).map_or(target, |s| crate::scroll::with_margin(s, target));
    let mut steps = 0;
    super::node::count_ancestors(vm, el)?;
    // The alignments on the horizontal axis and on the vertical axis for the writing mode and the direction
    // of a scrollport.
    let physical = |mode: crate::writing::Mode, rtl: bool| {
        use crate::writing::Mode;
        let flip = |how: u8, yes: bool| match how {
            0 if yes => 2,
            2 if yes => 0,
            other => other,
        };
        match mode {
            Mode::Htb => (flip(inline, rtl), block),
            Mode::Vrl => (flip(block, true), flip(inline, rtl)),
            Mode::Vlr => (block, flip(inline, rtl)),
            Mode::Slr => (block, flip(inline, !rtl)),
        }
    };
    let rtl_of = |s: &crate::style::ComputedStyle| s.direction == crate::style::Direction::Rtl;
    // The rectangles of the layout have no scroll offsets. Thus the offset of each scroll container that puts
    // the element at its place does not depend on the offsets of the other scroll containers.
    let mut cur = vm.flat_parent_element(el);
    while let Some(p) = cur {
        cur = vm.flat_parent_element(p);
        let Some(style) = vm.style(p).cloned() else { continue };
        if !style.scrolls() {
            continue;
        }
        let Some(port) = with_core(vm, |vm, c| c.snapport(vm, Some(p), &style)).flatten() else { continue };
        let now = vm.scroll_offset(p);
        let (how_x, how_y) = physical(crate::writing::Mode::of(style.writing_mode), rtl_of(&style));
        let x = into_view(how_x, target.x - port.x, target.width, port.width, now.x);
        let y = into_view(how_y, target.y - port.y, target.height, port.height, now.y);
        steps += with_core(vm, |vm, c| c.move_scroll(vm, Some(p), Point::new(x, y), behavior, intent)).unwrap_or(0);
    }
    let rtl = crate::direction::principal(vm) == crate::style::Direction::Rtl;
    let (how_x, how_y) = physical(crate::direction::principal_mode(vm), rtl);
    steps += with_core(vm, |vm, c| {
        let (port, now) = (c.view_port(vm), c.view_scroll());
        let x = into_view(how_x, target.x - port.x, target.width, port.width, now.x);
        let y = into_view(how_y, target.y - port.y, target.height, port.height, now.y);
        c.move_view(vm, Point::new(x, y), behavior, intent)
    })
    .unwrap_or(0);
    vm.tick(steps)?;
    Ok(Value::UNDEFINED)
}

fn set_scroll(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = this_el(vm, arg(args, 0))?;
    let (x, y) = (vm.to_number(arg(args, 1))? as f32, vm.to_number(arg(args, 2))? as f32);
    let (behavior, intent) = scroll_kind(vm, arg(args, 3), arg(args, 4))?;
    if x.is_finite() && y.is_finite() {
        // An element that is not a scroll container keeps the offset zero.
        let steps = with_core(vm, |vm, c| {
            c.update_layout(vm);
            let zoom = zoom_of(vm, el);
            let steps = c.measure_text(vm, el);
            if vm.style(el).is_some_and(|s| s.scrolls()) { steps + c.move_scroll(vm, Some(el), Point::new(x * zoom, y * zoom), behavior, intent) } else { steps }
        });
        vm.tick(steps.unwrap_or(0))?;
    }
    Ok(Value::UNDEFINED)
}

/// `$.hitTest(x, y)`: the element at a point of the viewport.
fn hit_test(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let (x, y) = (vm.to_number(arg(args, 0))? as f32, vm.to_number(arg(args, 1))? as f32);
    let hit = with_core(vm, |vm, c| {
        c.update_layout(vm);
        c.hit_steps.set(0);
        (c.hit_test(vm, x, y), c.hit_steps.get())
    });
    let (hit, steps) = hit.unwrap_or_default();
    vm.tick(steps)?;
    let el = hit.and_then(|n| if vm.is_element(n) { Some(n) } else { vm.flat_parent_element(n) });
    // For an element in a shadow tree, the document gives the host.
    let document = vm.document();
    Ok(nv(el.map(|e| super::events::retarget(vm, e, document))))
}

/// `$.matchMedia(query, old)`: true if the media query list matches the device. With `old`, the device is the one
/// of the last evaluation (`Page::media_events`).
fn match_media(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let query = string(vm, arg(args, 0))?;
    let old = vm.to_boolean(arg(args, 1));
    let Some(c) = core(vm) else { return Ok(Value::FALSE) };
    let device = c.media_device.filter(|_| old).unwrap_or_else(|| c.device());
    Ok(Value::bool(MediaList::parse_str(&query).matches(&device)))
}

/// `$.url(reference)`: the parts of a URL that is resolved against the base URL of the document, or `null`.
/// Without an argument, the result is the URL of the document.
fn url(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let reference = if arg(args, 0).is_undefined() { None } else { Some(string(vm, arg(args, 0))?) };
    let Some(c) = core(vm) else { return Ok(Value::NULL) };
    let parsed = match &reference {
        None => Url::parse(&c.url, None),
        Some(r) => {
            let base = Url::parse(&c.base_url, None).ok();
            Url::parse(r, base.as_ref())
        }
    };
    let Ok(u) = parsed else { return Ok(Value::NULL) };
    let parts = [u.href(), u.protocol(), u.host(), u.hostname(), u.port(), u.pathname(), u.search(), u.hash(), u.origin().serialize()];
    let values = parts.iter().map(|p| vm.str(p)).collect();
    Ok(Value::obj(vm.new_array(values)))
}

/// `$.documentURL()`: the URL of the document as the page got it.
fn document_url(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    let url = core(vm).map(|c| c.url.clone()).unwrap_or_default();
    Ok(vm.str(&url))
}

/// `$.lastModified()`: the time of the `Last-Modified` header of the document in milliseconds, or null.
fn last_modified(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    Ok(core(vm).and_then(|c| c.last_modified).map_or(Value::NULL, |t| Value::num(t as f64 * 1000.0)))
}

/// `$.isHtmlDocument(document)`.
fn is_html_document(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let doc = super::node::this_doc(vm, arg(args, 0))?;
    Ok(Value::bool(vm.doc_data(doc).html))
}

/// `$.originURL()`: the URL whose origin is the origin of the document (see `Core::origin_url`).
fn origin_url(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    let url = core(vm).map(|c| c.origin_url().to_string()).unwrap_or_default();
    Ok(vm.str(&url))
}

/// `$.innerText(node)`: the text of a node as the layout shows it (HTML Standard, "rendered text collection
/// steps"). The steps run on the children of the node in the node tree, with the boxes that the flat tree gives
/// them:
///
/// - A child that has a box gives its text, and a block gives a line break before and after it.
/// - A child of a shadow host that is in a slot is in the block of that slot: a change of the block between two
///   children is a line break.
/// - A child of a shadow host without a slot, and the fallback content of a slot with assigned nodes, have no
///   box. They give nothing.
/// - The text of a shadow tree is never in the result: a script must not read a closed shadow tree through its
///   host.
/// - An element that the page does not show gives its text content.
fn inner_text(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    use crate::style::Display;
    let n = node_arg(vm, arg(args, 0))?;
    with_core(vm, |vm, c| c.update_layout(vm));
    let block = |d: Display| !d.is_inline_box() && !matches!(d, Display::InlineBlock | Display::Contents);
    // The page shows the element if it and each element around it in the flat tree has a box.
    let mut shown = vm.is_connected(n);
    let mut at = Some(n);
    while let Some(e) = at.filter(|_| shown) {
        shown = vm.style(e).is_some_and(|s| s.display != Display::None);
        at = match vm.flat_parent(e) {
            Some(p) if vm.is_element(p) => Some(p),
            Some(_) => None,
            None => {
                shown &= vm.parent(e).is_none_or(|p| !vm.is_element(p));
                None
            }
        };
    }
    if !shown {
        let text = vm.text_content(n);
        return Ok(vm.str(&text));
    }
    // The block of a child of a shadow host: the nearest block around its slot in the shadow tree, or the host.
    fn block_of(vm: &Vm, host: NodeId, c: NodeId, block: &dyn Fn(Display) -> bool) -> NodeId {
        let mut at = vm.flat_parent_element(c);
        while let Some(e) = at.filter(|e| *e != host) {
            if vm.style(e).is_some_and(|s| block(s.display)) {
                return e;
            }
            at = vm.flat_parent_element(e);
        }
        host
    }
    fn line_break(out: &mut String) {
        if !out.is_empty() && !out.ends_with('\n') {
            while out.ends_with(' ') {
                out.pop();
            }
            out.push('\n');
        }
    }
    // The result is false when the tree is too deep for the stack (`gloria_js::guard`).
    fn walk(vm: &Vm, n: NodeId, out: &mut String, block: &dyn Fn(Display) -> bool) -> bool {
        if crate::guard::stack_low() {
            return false;
        }
        if vm.style(n).is_some_and(|s| s.skips_content(s.display.is_inline_box())) {
            return true;
        }
        let host = vm.is_element(n) && vm.shadow_root(n).is_some();
        let mut last_block = None;
        // The children that have a box.
        let children: Vec<NodeId> = vm.children(n).filter(|c| vm.flat_parent(*c).is_some()).collect();
        for c in children {
            if host && (vm.text(c).is_some() || vm.style(c).is_some_and(|s| s.display != Display::None)) {
                let now = Some(block_of(vm, n, c, block));
                if last_block.is_some() && last_block != now {
                    line_break(out);
                }
                last_block = now;
            }
            if let Some(t) = vm.text(c) {
                let collapse = vm.flat_parent_element(c).and_then(|p| vm.style(p)).is_none_or(|s| !s.keeps_spaces());
                if collapse {
                    let mut last_space = out.is_empty() || out.ends_with(['\n', ' ']);
                    for ch in t.chars() {
                        if ch.is_ascii_whitespace() {
                            if !last_space {
                                out.push(' ');
                            }
                            last_space = true;
                        } else {
                            out.push(ch);
                            last_space = false;
                        }
                    }
                } else {
                    out.push_str(t);
                }
            } else if vm.is_element(c) {
                if vm.is_html(c, "br") {
                    out.push('\n');
                    continue;
                }
                let display = vm.style(c).map(|s| s.display);
                if matches!(display, None | Some(Display::None)) {
                    continue;
                }
                let is_block = display.is_some_and(block);
                if is_block {
                    line_break(out);
                }
                if !walk(vm, c, out, block) {
                    return false;
                }
                if is_block && !out.ends_with('\n') {
                    while out.ends_with(' ') {
                        out.pop();
                    }
                    out.push('\n');
                }
            }
        }
        true
    }
    let mut out = String::new();
    if !walk(vm, n, &mut out, &block) {
        return vm.range_err("Maximum call stack size exceeded");
    }
    let text = out.trim_end_matches(['\n', ' ']).to_string();
    Ok(vm.str(&text))
}

/// The offset in UTF-16 code units of a byte offset of a string.
fn to_utf16(text: &str, byte: usize) -> usize {
    let mut at = byte.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    text[..at].encode_utf16().count()
}

/// The byte offset of an offset in UTF-16 code units.
pub(super) fn from_utf16(text: &str, units: usize) -> usize {
    let mut seen = 0;
    for (i, c) in text.char_indices() {
        if seen >= units {
            return i;
        }
        seen += c.len_utf16();
    }
    text.len()
}

/// `$.page(what, ...)`: the functions of forms and of navigation. They call the code of the page that the user
/// interaction calls. A change of the document of the page waits until the task ends (`Action`).
fn page(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    use crate::dom::DomTree;
    use crate::page::Action;
    let what = string(vm, arg(args, 0))?;
    let action = match what.as_str() {
        "validate" => {
            let el = super::this_el(vm, arg(args, 1))?;
            let found = crate::forms::problems(vm, el);
            let Some((_, message)) = found.first() else { return Ok(Value::NULL) };
            let mut list = vec![vm.str(message)];
            for (problem, _) in &found {
                list.push(vm.str(&format!("{problem:?}")));
            }
            return Ok(Value::obj(vm.new_array(list)));
        }
        "willValidate" => {
            let el = super::this_el(vm, arg(args, 1))?;
            return Ok(Value::bool(crate::forms::will_validate(vm, el)));
        }
        // The number of the value of an `input` element, or `null`. With a true argument: the time value of a
        // Date for `valueAsDate`.
        "inputNumber" => {
            use crate::forms::number;
            let el = super::this_el(vm, arg(args, 1))?;
            let as_date = vm.to_boolean(arg(args, 2));
            let ty = crate::forms::input_type(vm, el);
            if !vm.is_html(el, "input") || !number::has_number(&ty) || (as_date && !number::has_date(&ty)) {
                return Ok(Value::NULL);
            }
            let v = number::to_number(&ty, &crate::forms::value(vm, el));
            return Ok(v.map(|v| if as_date { number::to_time_value(&ty, v) } else { v }).map_or(Value::NULL, Value::num));
        }
        // The value of an `input` element for a number (`valueAsNumber`) or for a time value (`valueAsDate`).
        "numberText" => {
            use crate::forms::number;
            let el = super::this_el(vm, arg(args, 1))?;
            let v = vm.to_number(arg(args, 2))?;
            let as_date = vm.to_boolean(arg(args, 3));
            let ty = crate::forms::input_type(vm, el);
            if !vm.is_html(el, "input") || !number::has_number(&ty) || (as_date && !number::has_date(&ty)) {
                return super::dom_err(vm, "InvalidStateError", "The type of the input element has no number");
            }
            let v = if as_date { number::from_time_value(&ty, v) } else { v };
            let text = number::to_text(&ty, v).unwrap_or_default();
            return Ok(vm.str(&text));
        }
        // `stepUp()` and `stepDown()`: the new value, or `null` if the value stays.
        "step" => {
            let el = super::this_el(vm, arg(args, 1))?;
            let count = vm.to_number(arg(args, 2))?;
            let up = vm.to_boolean(arg(args, 3));
            if !vm.is_html(el, "input") {
                return super::dom_err(vm, "InvalidStateError", "The element has no step");
            }
            return match crate::forms::number::step_by(vm, el, count, up) {
                Ok(Some(text)) => Ok(vm.str(&text)),
                Ok(None) => Ok(Value::NULL),
                Err(crate::forms::number::NoStep) => super::dom_err(vm, "InvalidStateError", "The input element has no step"),
            };
        }
        "resetForm" => {
            let form = super::this_el(vm, arg(args, 1))?;
            crate::forms::reset(vm, form);
            super::queue_form_resets(vm, form)?;
            return Ok(Value::UNDEFINED);
        }
        "selection" => {
            let el = super::this_el(vm, arg(args, 1))?;
            let value = vm.control_value(el);
            let (a, b) = vm.selection(el);
            let list = [Value::num(to_utf16(&value, a.min(b)) as f64), Value::num(to_utf16(&value, a.max(b)) as f64), Value::num(vm.selection_direction(el) as f64)];
            return Ok(Value::obj(vm.new_array(list.to_vec())));
        }
        "setSelection" => {
            let el = super::this_el(vm, arg(args, 1))?;
            let value = vm.control_value(el);
            let unit = |vm: &mut Vm, v: Value| -> gloria_js::JsResult<usize> {
                let n = vm.to_number(v)?;
                Ok(if n.is_nan() || n < 0.0 { 0 } else { n.min(u32::MAX as f64) as usize })
            };
            let (start, end) = (unit(vm, arg(args, 2))?, unit(vm, arg(args, 3))?);
            let (start, end) = (from_utf16(&value, start), from_utf16(&value, end));
            let direction = vm.to_number(arg(args, 4))?;
            let (start, direction) = (start.min(end), if direction == 1.0 { 1 } else if direction == 2.0 { 2 } else { 0 });
            // The caret of a backward selection is at its start.
            if direction == 2 {
                vm.set_selection(el, end, start);
            } else {
                vm.set_selection(el, start, end);
            }
            vm.set_selection_direction(el, direction);
            if let Some(c) = core(vm) {
                c.mark_paint();
            }
            return Ok(Value::UNDEFINED);
        }
        "historyLength" => return Ok(Value::num(core(vm).map_or(1, |c| c.history_length.max(1)) as f64)),
        "submit" => {
            let form = super::this_el(vm, arg(args, 1))?;
            let submitter = super::opt_node_arg(vm, arg(args, 2))?;
            if super::net::constructing(vm, form) {
                return Ok(Value::UNDEFINED);
            }
            // The page holds the nodes of an action until the end of the task. The GC must keep them until then.
            vm.document_data_mut().pinned.extend(submitter.into_iter().chain([form]));
            Action::Submit { form, submitter, request: vm.to_boolean(arg(args, 3)) }
        }
        "reportValidity" => {
            let el = super::this_el(vm, arg(args, 1))?;
            vm.document_data_mut().pinned.push(el);
            Action::ReportValidity(el, string(vm, arg(args, 2))?)
        }
        "navigate" => Action::Navigate { url: string(vm, arg(args, 1))?, replace: vm.to_boolean(arg(args, 2)), hash: vm.to_boolean(arg(args, 3)) },
        "reload" => Action::Reload,
        "go" => {
            let delta = vm.to_number(arg(args, 1))?;
            Action::Traverse(if delta.is_finite() { delta as i32 } else { 0 })
        }
        _ => return Ok(Value::UNDEFINED),
    };
    if let Some(c) = core(vm) {
        c.actions.push_back(action);
    }
    Ok(Value::UNDEFINED)
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] = &[
        ("setTimer", 2, set_timer),
        ("clearTimer", 1, clear_timer),
        ("requestFrame", 0, request_frame),
        ("now", 0, now),
        ("timeOrigin", 0, time_origin),
        ("log", 2, log),
        ("dialog", 3, dialog),
        ("viewport", 0, viewport),
        ("viewportSize", 0, viewport_size),
        ("visualViewport", 0, visual_viewport),
        ("scrollTo", 2, scroll_to),
        ("rect", 1, rect),
        ("rects", 1, rects),
        ("containsFixed", 1, contains_fixed),
        ("checkVisibility", 3, check_visibility),
        ("showPicker", 1, show_picker),
        ("scroll", 1, scroll),
        ("setScroll", 3, set_scroll),
        ("scrollArea", 1, scroll_area),
        ("scrollIntoView", 3, scroll_into_view),
        ("hitTest", 2, hit_test),
        ("matchMedia", 2, match_media),
        ("url", 1, url),
        ("documentURL", 0, document_url),
        ("lastModified", 0, last_modified),
        ("isHtmlDocument", 1, is_html_document),
        ("originURL", 0, origin_url),
        ("innerText", 1, inner_text),
        ("page", 1, page),
    ];
    for (name, length, func) in list {
        vm.method(internal, name, *length, *func);
    }
}
