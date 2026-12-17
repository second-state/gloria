//! The parser of the basic shapes: `clip-path` and `shape-outside` (CSS Shapes 1 and 2, CSS Masking 1).

use super::properties::{ident_in, parse_position};
use super::math::Calc;
use super::values::{parse_angle, parse_len, parse_len_nonneg, Len, PR};
use crate::shape::{Form, PathCommand, Shape, ShapeBox, ShapePath, ShapeRadius, ShapeValue};
use crate::style::{Curve, Ray, RaySize, Route};
use crate::svg::path::Scan;
use cssparser::Parser;
use std::rc::Rc;

/// Parses `none`, a basic shape with or without a box, or a box. The default box is the border box for `clip-path`
/// and the margin box for `shape-outside` (`outside`).
pub(super) fn parse(input: &mut Parser, outside: bool) -> PR<ShapeValue<Len>> {
    if ident_in(input, |s| s == "none").is_ok() {
        return Ok(None);
    }
    if let Some(url) = (!outside).then(|| input.try_parse(|i| i.expect_url().map(|u| u.as_ref().to_string())).ok()).flatten() {
        return Ok(Some(Rc::new(Shape { form: Form::Url(url.into()), area: ShapeBox::Border })));
    }
    if let Some(image) = outside.then(|| input.try_parse(super::properties::parse_image).ok()).flatten() {
        return Ok(Some(Rc::new(Shape { form: Form::Image(image), area: ShapeBox::Margin })));
    }
    let area = |i: &mut Parser| area(i, if outside { &ShapeBox::NAMES[..4] } else { &ShapeBox::NAMES[..7] });
    let before = area(input).ok();
    let form = match input.try_parse(form) {
        Ok(form) => form,
        Err(()) if before.is_some() => Form::Box,
        Err(()) => return Err(()),
    };
    let given = before.or_else(|| area(input).ok());
    let default = if outside { ShapeBox::Margin } else { ShapeBox::Border };
    Ok(Some(Rc::new(Shape { form, area: given.unwrap_or(default) })))
}

/// Parses the value of `object-view-box`: `none`, `inset()`, `rect()`, or `xywh()`.
pub(super) fn view_box(input: &mut Parser) -> PR<ShapeValue<Len>> {
    if ident_in(input, |s| s == "none").is_ok() {
        return Ok(None);
    }
    match form(input)? {
        form @ Form::Inset(..) => Ok(Some(Rc::new(Shape { form, area: ShapeBox::Content }))),
        _ => Err(()),
    }
}

/// Parses `<corner-shape-value>`: a keyword or `superellipse()`. The result is the parameter of the superellipse.
pub(super) fn corner(input: &mut Parser) -> PR<f32> {
    if let Ok(name) = ident_in(input, |s| Curve::NAMES.iter().any(|n| n.0 == s)) {
        return Curve::NAMES.iter().find(|n| n.0 == name).map(|n| n.1).ok_or(());
    }
    input.expect_function_matching("superellipse").map_err(|_| ())?;
    input
        .parse_nested_block(|i| {
            let value = match ident_in(i, |s| s == "infinity" || s == "-infinity") {
                Ok(word) => Ok(if word == "infinity" { f32::INFINITY } else { f32::NEG_INFINITY }),
                // The result of `calc(infinity)` is the largest number.
                Err(()) => super::values::parse_number(i).map(|v| if v.abs() == f32::MAX { v.signum() * f32::INFINITY } else { v }),
            };
            value.map_err(|_| i.new_custom_error::<(), ()>(()))
        })
        .map_err(|_: cssparser::ParseError<()>| ())
}

/// Parses `border-shape`: `none`, or one or two basic shapes, each with or without a box after it. One shape is the
/// line in the middle of the border. Two shapes are the outer edge and the inner edge.
pub(super) fn border(input: &mut Parser) -> PR<[ShapeValue<Len>; 2]> {
    if ident_in(input, |s| s == "none").is_ok() {
        return Ok([None, None]);
    }
    let one = |i: &mut Parser| -> PR<(Form<Len>, Option<ShapeBox>)> { Ok((form(i)?, area(i, &ShapeBox::NAMES).ok())) };
    let (outer, outer_box) = one(input)?;
    let inner = input.try_parse(one).ok();
    let default = if inner.is_some() { ShapeBox::Border } else { ShapeBox::HalfBorder };
    let shape = |form, area| Some(Rc::new(Shape { form, area }));
    Ok([shape(outer, outer_box.unwrap_or(default)), inner.and_then(|(form, area)| shape(form, area.unwrap_or(ShapeBox::Padding)))])
}

/// One of the boxes `names`.
fn area(input: &mut Parser, names: &[(&str, ShapeBox)]) -> PR<ShapeBox> {
    let word = ident_in(input, |s| names.iter().any(|n| n.0 == s))?;
    names.iter().find(|n| n.0 == word).map(|n| n.1).ok_or(())
}

/// The value of `offset-path` without `none`: `ray()` or a basic shape, with or without a box, or a box.
pub(super) fn route(input: &mut Parser) -> PR<(Route<Len>, ShapeBox)> {
    let area = |i: &mut Parser| area(i, &ShapeBox::NAMES[1..7]);
    let before = area(input).ok();
    if path_with_rule(input) {
        return Err(());
    }
    let route = match input.try_parse(|i| ray(i).map(Route::Ray).or_else(|_| form(i).map(Route::Shape))) {
        Ok(route) => route,
        Err(()) if before.is_some() => Route::Shape(Form::Box),
        Err(()) => return Err(()),
    };
    let after = before.or_else(|| area(input).ok());
    Ok((route, after.unwrap_or(ShapeBox::Border)))
}

/// True if the next value is `path()` with a fill rule. The `path()` of a route has no fill rule (Motion Path 1,
/// section 2.1.1), and `polygon()` and `shape()` can have one.
fn path_with_rule(input: &mut Parser) -> bool {
    let start = input.state();
    let found = input.expect_function_matching("path").is_ok()
        && input
            .parse_nested_block(|i| {
                let word = i.expect_ident().is_ok();
                while i.next().is_ok() {}
                Ok::<_, cssparser::ParseError<()>>(word)
            })
            .unwrap_or(false);
    input.reset(&start);
    found
}

/// An angle: the number zero is not an angle here.
fn angle_with_unit(input: &mut Parser) -> PR<f32> {
    let start = input.state();
    if matches!(input.next(), Ok(cssparser::Token::Number { .. })) {
        return Err(());
    }
    input.reset(&start);
    parse_angle(input)
}

/// `ray(<angle> && <ray-size>? && contain? && [at <position>]?)`.
fn ray(input: &mut Parser) -> PR<Ray<Len>> {
    input.try_parse(|i| {
        i.expect_function_matching("ray").map_err(|_| ())?;
        i.parse_nested_block(|i| -> Result<_, cssparser::ParseError<()>> {
            let (mut angle, mut size, mut contain, mut at) = (None, None, false, None);
            while !i.is_exhausted() {
                if let Some(a) = (angle.is_none()).then(|| i.try_parse(angle_with_unit).ok()).flatten() {
                    angle = Some(a);
                } else if let Some(s) = (size.is_none()).then(|| ident_in(i, |s| RaySize::from_kw(s).is_some()).ok()).flatten() {
                    size = RaySize::from_kw(&s);
                } else if !contain && i.try_parse(|i| i.expect_ident_matching("contain")).is_ok() {
                    contain = true;
                } else if at.is_none() && i.try_parse(|i| i.expect_ident_matching("at")).is_ok() {
                    at = Some(parse_position(i, 4).map(|(x, y)| [x, y]).map_err(|_| i.new_custom_error::<(), ()>(()))?);
                } else {
                    return Err(i.new_custom_error(()));
                }
            }
            let angle = angle.ok_or_else(|| i.new_custom_error::<(), ()>(()))?;
            Ok(Ray { angle, size: size.unwrap_or(RaySize::ClosestSide), contain, at })
        })
        .map_err(|_| ())
    })
}

pub(super) fn form(input: &mut Parser) -> PR<Form<Len>> {
    let name = input.expect_function().map_err(|_| ())?.to_ascii_lowercase();
    input
        .parse_nested_block(|i| {
            function(&name, i).and_then(|f| i.expect_exhausted().map(|_| f).map_err(|_| ())).map_err(|_| i.new_custom_error::<(), ()>(()))
        })
        .map_err(|_: cssparser::ParseError<()>| ())
}

fn function(name: &str, i: &mut Parser) -> PR<Form<Len>> {
    let radius = |i: &mut Parser| -> PR<ShapeRadius<Len>> {
        if let Ok(k) = ident_in(i, |s| s == "closest-side" || s == "farthest-side") {
            return Ok(if k == "closest-side" { ShapeRadius::ClosestSide } else { ShapeRadius::FarthestSide });
        }
        parse_len_nonneg(i, true).map(ShapeRadius::Length)
    };
    let at = |i: &mut Parser| -> PR<Option<[Len; 2]>> {
        if i.try_parse(|i| i.expect_ident_matching("at")).is_ok() { parse_position(i, 4).map(|(x, y)| Some([x, y])) } else { Ok(None) }
    };
    let rule = |i: &mut Parser| ident_in(i, |s| s == "nonzero" || s == "evenodd").map(|k| k == "evenodd");
    Ok(match name {
        "inset" => Form::Inset(four(i, false)?, round(i)?),
        "rect" => {
            // The distances of the edges from the top left corner. `auto` is the edge of the box.
            let mut edge = |far: bool| -> PR<Len> {
                if ident_in(i, |s| s == "auto").is_ok() {
                    return Ok(Len::Pct(0.0));
                }
                parse_len(i, true, false).map(|l| if far { from_end(&[l]) } else { l })
            };
            let edges = [edge(false)?, edge(true)?, edge(true)?, edge(false)?];
            Form::Inset(edges, round(i)?)
        }
        "xywh" => {
            let (x, y) = (parse_len(i, true, false)?, parse_len(i, true, false)?);
            let (w, h) = (parse_len_nonneg(i, true)?, parse_len_nonneg(i, true)?);
            let edges = [y.clone(), from_end(&[x.clone(), w]), from_end(&[y, h]), x];
            Form::Inset(edges, round(i)?)
        }
        "circle" => {
            let r = i.try_parse(radius).unwrap_or(ShapeRadius::ClosestSide);
            Form::Circle(r, at(i)?)
        }
        "ellipse" => {
            let radii = i.try_parse(|i| Ok::<_, ()>((radius(i)?, radius(i)?)));
            let (rx, ry) = radii.unwrap_or((ShapeRadius::ClosestSide, ShapeRadius::ClosestSide));
            Form::Ellipse(rx, ry, at(i)?)
        }
        "polygon" => {
            let even_odd = i.try_parse(|i| rule(i).and_then(|k| i.expect_comma().map(|_| k).map_err(|_| ())));
            let mut points = Vec::new();
            loop {
                points.push([parse_len(i, true, false)?, parse_len(i, true, false)?]);
                if i.try_parse(|i| i.expect_comma()).is_err() {
                    break;
                }
            }
            Form::Polygon(points, even_odd.unwrap_or(false))
        }
        "path" => {
            let even_odd = i.try_parse(|i| rule(i).and_then(|k| i.expect_comma().map(|_| k).map_err(|_| ())));
            let text = i.expect_string_cloned().map_err(|_| ())?;
            Form::Path(ShapePath { commands: path_data(&text)?, even_odd: even_odd.unwrap_or(false), shape: false })
        }
        "shape" => {
            let even_odd = rule(i).unwrap_or(false);
            i.expect_ident_matching("from").map_err(|_| ())?;
            let mut commands = vec![PathCommand::Move(false, pair(i, true)?)];
            while i.try_parse(|i| i.expect_comma()).is_ok() {
                commands.push(command(i)?);
            }
            Form::Path(ShapePath { commands, even_odd, shape: true })
        }
        _ => return Err(()),
    })
}

/// `100%` minus the lengths.
fn from_end(lengths: &[Len]) -> Len {
    Len::Calc(Box::new(Calc::from_end(lengths)))
}

/// One to four values give four values, as in `margin`.
fn four(i: &mut Parser, nonneg: bool) -> PR<[Len; 4]> {
    let mut v: Vec<Len> = Vec::new();
    while v.len() < 4 {
        let one = i.try_parse(|i| if nonneg { parse_len_nonneg(i, true) } else { parse_len(i, true, false) });
        match one {
            Ok(l) => v.push(l),
            Err(()) => break,
        }
    }
    let first = v.first().ok_or(())?.clone();
    let get = |i: usize, fallback: usize| v.get(i).or(v.get(fallback)).unwrap_or(&first).clone();
    Ok([first.clone(), get(1, 0), get(2, 0), get(3, 1)])
}

/// The radii after `round`, as in `border-radius`.
fn round(i: &mut Parser) -> PR<[[Len; 2]; 4]> {
    if i.try_parse(|i| i.expect_ident_matching("round")).is_err() {
        return Ok([const { [Len::ZERO, Len::ZERO] }; 4]);
    }
    let x = four(i, true)?;
    let [y0, y1, y2, y3] = if i.try_parse(|i| i.expect_delim('/')).is_ok() { four(i, true)? } else { x.clone() };
    let [x0, x1, x2, x3] = x;
    Ok([[x0, y0], [x1, y1], [x2, y2], [x3, y3]])
}

/// Two coordinates: a position, or two lengths for a relative point.
fn pair(i: &mut Parser, absolute: bool) -> PR<[Len; 2]> {
    if absolute {
        return parse_position(i, 2).map(|(x, y)| [x, y]);
    }
    Ok([parse_len(i, true, false)?, parse_len(i, true, false)?])
}

/// One command of `shape()` (CSS Shapes 2, section 3.1). A control point has the reference point of the end point:
/// the words `from start`, `from end`, and `from origin` are not implemented.
fn command(i: &mut Parser) -> PR<PathCommand<Len>> {
    use PathCommand as C;
    let name = ident_in(i, |s| matches!(s, "move" | "line" | "hline" | "vline" | "curve" | "smooth" | "arc" | "close"))?;
    if name == "close" {
        return Ok(C::Close);
    }
    let absolute = ident_in(i, |s| s == "to" || s == "by")? == "to";
    let relative = !absolute;
    let one = |i: &mut Parser, start: &'static str, end: &'static str| -> PR<Len> {
        if absolute {
            if let Ok(word) = ident_in(i, |s| s == start || s == end || s == "center") {
                return Ok(Len::Pct(if word == start { 0.0 } else if word == end { 1.0 } else { 0.5 }));
            }
        }
        parse_len(i, true, false)
    };
    if name == "hline" {
        return Ok(C::Horizontal(relative, one(i, "left", "right")?));
    }
    if name == "vline" {
        return Ok(C::Vertical(relative, one(i, "top", "bottom")?));
    }
    let to = pair(i, absolute)?;
    Ok(match name.as_str() {
        "move" => C::Move(relative, to),
        "line" => C::Line(relative, to),
        "curve" => {
            i.expect_ident_matching("with").map_err(|_| ())?;
            let first = pair(i, absolute)?;
            if i.try_parse(|i| i.expect_delim('/')).is_ok() { C::Cubic(relative, to, first, pair(i, absolute)?) } else { C::Quadratic(relative, to, first) }
        }
        "smooth" => {
            if i.try_parse(|i| i.expect_ident_matching("with")).is_ok() { C::SmoothCubic(relative, to, pair(i, absolute)?) } else { C::SmoothQuadratic(relative, to) }
        }
        _ => {
            i.expect_ident_matching("of").map_err(|_| ())?;
            let x = parse_len_nonneg(i, true)?;
            let y = i.try_parse(|i| parse_len_nonneg(i, true)).unwrap_or_else(|_| x.clone());
            let (mut sweep, mut large, mut angle) = (None, None, None);
            loop {
                if let Ok(word) = ident_in(i, |s| (sweep.is_none() && matches!(s, "cw" | "ccw")) || (large.is_none() && matches!(s, "large" | "small"))) {
                    match word.as_str() {
                        "cw" | "ccw" => sweep = Some(word == "cw"),
                        _ => large = Some(word == "large"),
                    }
                } else if angle.is_none() && i.try_parse(|i| i.expect_ident_matching("rotate")).is_ok() {
                    angle = Some(parse_angle(i)?);
                } else {
                    break;
                }
            }
            C::Arc { relative, to, radii: [x, y], angle: angle.unwrap_or(0.0), large: large.unwrap_or(false), sweep: sweep.unwrap_or(false) }
        }
    })
}

/// Parses the string of `path()`. A string with an error is not valid: it does not give the part before the error.
/// The commands are absolute (CSS Shapes 1, section 4.3).
fn path_data(text: &str) -> PR<Vec<PathCommand<Len>>> {
    use PathCommand as C;
    let mut scan = Scan::new(text);
    let mut out = Vec::new();
    let (mut at, mut start) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32));
    let mut letter = 0u8;
    loop {
        match scan.command() {
            Some(c) => letter = c,
            None if scan.at_end() => break,
            // Numbers without a command repeat the last command. The pairs after a move are lines.
            None => match letter {
                0 | b'Z' | b'z' => return Err(()),
                b'M' => letter = b'L',
                b'm' => letter = b'l',
                _ => {}
            },
        }
        if out.is_empty() && !matches!(letter, b'M' | b'm') {
            return Err(());
        }
        let (ox, oy) = if letter.is_ascii_lowercase() { at } else { (0.0, 0.0) };
        let point = |scan: &mut Scan| -> PR<(f32, f32)> { Ok((scan.number().ok_or(())? + ox, scan.number().ok_or(())? + oy)) };
        let len = |p: (f32, f32)| [Len::Px(p.0), Len::Px(p.1)];
        match letter.to_ascii_uppercase() {
            b'M' => {
                at = point(&mut scan)?;
                start = at;
                out.push(C::Move(false, len(at)));
            }
            b'L' => {
                at = point(&mut scan)?;
                out.push(C::Line(false, len(at)));
            }
            b'H' => {
                at.0 = scan.number().ok_or(())? + ox;
                out.push(C::Horizontal(false, Len::Px(at.0)));
            }
            b'V' => {
                at.1 = scan.number().ok_or(())? + oy;
                out.push(C::Vertical(false, Len::Px(at.1)));
            }
            b'C' => {
                let (a, b) = (point(&mut scan)?, point(&mut scan)?);
                at = point(&mut scan)?;
                out.push(C::Cubic(false, len(at), len(a), len(b)));
            }
            b'S' => {
                let b = point(&mut scan)?;
                at = point(&mut scan)?;
                out.push(C::SmoothCubic(false, len(at), len(b)));
            }
            b'Q' => {
                let a = point(&mut scan)?;
                at = point(&mut scan)?;
                out.push(C::Quadratic(false, len(at), len(a)));
            }
            b'T' => {
                at = point(&mut scan)?;
                out.push(C::SmoothQuadratic(false, len(at)));
            }
            b'A' => {
                let (rx, ry, angle) = (scan.number().ok_or(())?, scan.number().ok_or(())?, scan.number().ok_or(())?);
                let (large, sweep) = (scan.flag().ok_or(())?, scan.flag().ok_or(())?);
                at = point(&mut scan)?;
                out.push(C::Arc { relative: false, to: len(at), radii: [Len::Px(rx.abs()), Len::Px(ry.abs())], angle, large, sweep });
            }
            b'Z' => {
                at = start;
                out.push(C::Close);
            }
            _ => return Err(()),
        }
    }
    if out.is_empty() { Err(()) } else { Ok(out) }
}
