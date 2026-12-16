//! The internal functions of `svg.js`: the geometry of the elements of an inline `svg` (`crate::svg::geometry`).

use super::node::set_attribute_ns;
use super::window::{client_rects, numbers};
use super::{arg, nv, opt_str, string, this_el, with_core, R};
use crate::dom::{DomTree, NodeId};
use crate::geom::Rect;
use crate::page::Core;
use crate::style::Display;
use crate::svg::geometry::{self, Geometry, Measured};
use crate::svg::inline::{href_text, is_svg, outermost, viewport_around};
use crate::svg::{box_of, Tf};
use gloria_js::{JsResult, NativeFn, ObjId, Value, Vm};
use html5ever::QualName;
use std::rc::Rc;

/// The largest number of lines of a path that the page keeps for a script (20 bytes for each one).
const MAX_KEPT: usize = 200_000;

/// The SVG element that a binding gives as the first argument. Another node is a TypeError: the members of the SVG
/// interfaces check their `this` with it.
fn svg_el(vm: &mut Vm, v: Value) -> JsResult<NodeId> {
    let el = this_el(vm, v)?;
    if vm.element(el).is_none_or(|e| e.name.ns != html5ever::ns!(svg)) {
        return vm.type_err("Illegal invocation");
    }
    Ok(el)
}

fn float(vm: &mut Vm, v: Value) -> JsResult<f32> {
    Ok(vm.to_number(v)? as f32)
}

fn matrix(vm: &mut Vm, m: Tf) -> Value {
    numbers(vm, &[m.a, m.b, m.c, m.d, m.e, m.f])
}

/// The outermost `svg` element of an element, the content box of it in the coordinates of the page without scroll
/// offsets and transforms, and its zoom.
struct Root {
    node: NodeId,
    /// `None`: the element has no box.
    content: Option<Rect>,
    zoom: f32,
}

/// Calls `f` with the geometry of an SVG element. `whole`: `f` reads the content of the element too. The function makes
/// the layout current. `None`: the node is not an SVG element.
fn with_geometry<T>(vm: &mut Vm, el: NodeId, whole: bool, f: impl FnOnce(&mut Geometry, &Root) -> T) -> JsResult<Option<T>> {
    super::node::count_ancestors(vm, el)?;
    let found = with_core(vm, |vm, c: &mut Core| {
        c.update_layout(vm);
        c.svg_geometry(vm, el, whole, |g, node, content, zoom| f(g, &Root { node, content, zoom }))
    });
    let Some((value, steps)) = found.flatten() else { return Ok(None) };
    vm.tick(steps)?;
    Ok(Some(value))
}

/// `$.svgBox(el)`: the bounding box of the fill (`getBBox`): x, y, width, and height. An element that the page does
/// not show has zeros.
fn bbox(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = svg_el(vm, arg(args, 0))?;
    let shown = |vm: &Vm| vm.style(el).is_some_and(|s| s.display != Display::None);
    let found = with_geometry(vm, el, true, |g, root| root.content.and_then(|_| g.bbox()))?.flatten().filter(|_| shown(vm));
    Ok(numbers(vm, &found.unwrap_or_default()))
}

/// `$.svgMatrix(el, screen)`: the matrix of `getCTM`, or the one of `getScreenCTM`.
fn ctm(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = svg_el(vm, arg(args, 0))?;
    if arg(args, 1) != Value::TRUE {
        let m = with_geometry(vm, el, false, |g, _| g.ctm())?.unwrap_or(Tf::IDENTITY);
        return Ok(matrix(vm, m));
    }
    let found = with_geometry(vm, el, false, |g, root| (g.full(), Root { ..*root }))?;
    let Some((full, root)) = found else { return Ok(matrix(vm, Tf::IDENTITY)) };
    let m = match root.content {
        Some(content) => to_screen(vm, root.node, content, root.zoom)?.then(&full),
        None => full,
    };
    Ok(matrix(vm, m))
}

/// The matrix from the content box of an outermost `svg` element, in pixels without its zoom, to the viewport.
fn to_screen(vm: &mut Vm, root: NodeId, content: Rect, zoom: f32) -> JsResult<Tf> {
    let Some(c) = client_rects(vm, root)? else { return Ok(Tf::IDENTITY) };
    let at = c.scrolled(&content);
    let [a, b, cc, d, e, f] = c.place.map.affine();
    let outer = Tf { a, b, c: cc, d, e, f };
    Ok(outer.then(&Tf { a: zoom, b: 0.0, c: 0.0, d: zoom, e: at.x, f: at.y }))
}

/// `$.svgLength(el, axis, text)`: a length of an attribute in user units. `null`: the text is not a length.
fn length(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = svg_el(vm, arg(args, 0))?;
    let axis = vm.to_number(arg(args, 1))? as usize;
    let text = string(vm, arg(args, 2))?;
    // An absolute length needs no layout.
    let bases = match crate::svg::style::parse_len(&text) {
        None => return Ok(Value::NULL),
        Some(crate::svg::Len::Px(v)) => return Ok(Value::num(v as f64)),
        Some(_) => with_geometry(vm, el, false, |g, _| g.bases())?.unwrap_or_default(),
    };
    Ok(geometry::length(&text, axis, bases).map_or(Value::NULL, |v| Value::num(v as f64)))
}

/// The lines of a shape element. A script reads many points of one path in a loop, so the page keeps the lines of the
/// last path. The other shapes have lengths that follow the layout.
fn measured(vm: &mut Vm, el: NodeId) -> JsResult<Option<Rc<Measured>>> {
    let keeps = ["path", "polyline", "polygon"].iter().any(|name| is_svg(vm, el, name));
    // After a collection, a new element can have the id of a freed one.
    let state = (el, vm.tree_version(), vm.heap.gc_count);
    let kept = |c: &Core| c.svgs.borrow().measured.as_ref().filter(|m| m.0 == state).map(|m| m.1.clone());
    if let Some(found) = with_core(vm, |_, c| kept(c)).flatten().filter(|_| keeps) {
        return Ok(Some(found));
    }
    let Some(lines) = with_geometry(vm, el, false, |g, _| Rc::new(g.measured()))? else { return Ok(None) };
    if keeps && lines.points() <= MAX_KEPT {
        let keep = lines.clone();
        with_core(vm, |vm, c| c.svgs.borrow_mut().measured = Some(((el, vm.tree_version(), vm.heap.gc_count), keep)));
    }
    Ok(Some(lines))
}

/// `$.svgTotal(el)`: the length of the lines of a shape element.
fn total(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = svg_el(vm, arg(args, 0))?;
    let length = measured(vm, el)?.map_or(0.0, |m| m.length);
    Ok(Value::num(length as f64))
}

/// `$.svgPoint(el, length)`: the point at a distance along the lines of a shape element. `null`: it has no line.
fn point(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = svg_el(vm, arg(args, 0))?;
    let at = float(vm, arg(args, 1))?;
    let found = measured(vm, el)?.and_then(|m| m.at(at));
    Ok(found.map_or(Value::NULL, |(x, y, _)| numbers(vm, &[x, y])))
}

/// `$.svgInside(el, x, y, stroke)`: `isPointInFill` and `isPointInStroke`.
fn inside(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = svg_el(vm, arg(args, 0))?;
    let at = (float(vm, arg(args, 1))?, float(vm, arg(args, 2))?);
    let stroke = arg(args, 3) == Value::TRUE;
    Ok(Value::bool(with_geometry(vm, el, false, |g, _| g.inside(at, stroke))?.unwrap_or(false)))
}

/// `$.svgText(el)`: the characters of a text element. Each one has eleven numbers: the count of its UTF-16 code units,
/// its advance, its start and its end (x, y), its turn in degrees, and its box (x, y, width, height).
fn text(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = svg_el(vm, arg(args, 0))?;
    let cells = with_geometry(vm, el, true, |g, _| g.text())?.unwrap_or_default();
    let list: Vec<f32> = cells
        .iter()
        .flat_map(|c| {
            let [x, y, w, h] = box_of(c.corners.into_iter()).unwrap_or_default();
            [c.units as f32, c.advance, c.start.0, c.start.1, c.end.0, c.end.1, c.angle, x, y, w, h]
        })
        .collect();
    Ok(numbers(vm, &list))
}

/// `$.svgViewport(el)`: the nearest `svg` or `symbol` element around an element, or `null`.
fn viewport(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = svg_el(vm, arg(args, 0))?;
    super::node::count_ancestors(vm, el)?;
    Ok(nv(viewport_around(vm, el)))
}

const XLINK: &str = "http://www.w3.org/1999/xlink";

/// `$.svgHref(el)`: the value of `href`, or the one of `xlink:href`, or `null`.
fn href(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = svg_el(vm, arg(args, 0))?;
    let text = href_text(vm, el).map(str::to_string);
    Ok(opt_str(vm, text.as_deref()))
}

/// `$.setSvgHref(el, text)`: changes the attribute that `$.svgHref` reads.
fn set_href(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = svg_el(vm, arg(args, 0))?;
    let text = string(vm, arg(args, 1))?;
    let old = vm.attr(el, "href").is_none() && href_text(vm, el).is_some();
    let name = if old {
        QualName::new(Some("xlink".into()), XLINK.into(), "href".into())
    } else {
        QualName::new(None, "".into(), "href".into())
    };
    set_attribute_ns(vm, el, name, &text)?;
    Ok(Value::UNDEFINED)
}

/// The bounding box of an element in an `svg` element in the coordinates of the page, and the outermost `svg` element,
/// whose place the box has. `None`: the node is not such an element, or it has no bounding box. The layout must be
/// current.
pub(super) fn drawn_rect(vm: &mut Vm, el: NodeId) -> JsResult<Option<(NodeId, Rect)>> {
    if vm.parent(el).is_none_or(|p| !vm.element(p).is_some_and(|e| e.name.ns == html5ever::ns!(svg))) || vm.style(el).is_none() {
        return Ok(None);
    }
    super::node::count_ancestors(vm, el)?;
    let found = with_core(vm, |vm, c: &mut Core| c.svg_rect(vm, el));
    let Some((found, steps)) = found.flatten() else { return Ok(None) };
    vm.tick(steps)?;
    Ok(found)
}

/// `$.svgClock(el, op, value)`: the clock of the outermost `svg` element around an element. The operations: 0 gives the
/// time in seconds, 1 moves the clock to `value`, 2 stops it, 3 starts it, 4 tells if it is stopped, and 5 and 6 begin
/// and end the animation of `el` after `value` seconds.
fn clock(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let el = svg_el(vm, arg(args, 0))?;
    let op = vm.to_number(arg(args, 1))? as u32;
    let value = Some(vm.to_number(arg(args, 2))?).filter(|v| v.is_finite()).unwrap_or(0.0);
    super::node::count_ancestors(vm, el)?;
    let Some(root) = outermost(vm, el).filter(|r| is_svg(vm, *r, "svg") && vm.is_connected(*r)) else { return Ok(if op == 4 { Value::FALSE } else { Value::num(0.0) }) };
    let found = with_core(vm, |vm, c: &mut Core| {
        c.update_layout(vm);
        c.svg_clock(vm, root, |m, now| {
            match op {
                // The argument is a `float`.
                1 => m.seek((value as f32).max(0.0) as f64, now),
                2 => m.pause(now),
                3 => m.resume(now),
                4 => return Value::bool(m.is_paused()),
                5 | 6 => m.trigger(el, value, op == 6, now),
                _ => {}
            }
            Value::num(m.time(now))
        })
    });
    let Some((value, steps)) = found.flatten() else { return Ok(Value::num(0.0)) };
    vm.tick(steps)?;
    Ok(value)
}

/// `$.svgVersion()`: the version of the nodes and of their attributes. A list of the DOM of SVG reads its attribute
/// again only when the version changed.
fn version(vm: &mut Vm, _this: Value, _: &[Value]) -> R {
    Ok(Value::num(vm.tree_version() as f64))
}

pub fn install_internal(vm: &mut Vm, internal: ObjId) {
    const INTERNAL: &[(&str, u32, NativeFn)] = &[
        ("svgBox", 1, bbox),
        ("svgMatrix", 2, ctm),
        ("svgLength", 3, length),
        ("svgTotal", 1, total),
        ("svgPoint", 2, point),
        ("svgInside", 4, inside),
        ("svgText", 1, text),
        ("svgViewport", 1, viewport),
        ("svgClock", 3, clock),
        ("svgHref", 1, href),
        ("svgVersion", 0, version),
        ("setSvgHref", 2, set_href),
    ];
    for (name, length, func) in INTERNAL {
        vm.method(internal, name, *length, *func);
    }
}
