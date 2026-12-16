//! The values of an SVG animation: the attributes of the element, and the value at a part of the simple duration.

use super::super::path::{self, Seg};
use super::super::style::{parse_color, PaintSpec, Spec};
use super::super::text::Measured;
use super::super::{Document, Len, Node};
use crate::animate::ease;
use crate::css::values::CssColor;
use crate::geom::Color;
use crate::style::Easing;
use std::collections::HashMap;
use std::rc::Rc;

/// The largest number of values of one animation.
const MAX_VALUES: usize = 1000;
/// The largest number of segments of the path of `animateMotion`, and of the points of its lines.
const MAX_MOTION: usize = 20_000;

/// One value of an attribute.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Value {
    /// The text around the numbers (`path::template`), and the numbers.
    Numbers(Rc<str>, Vec<f32>),
    Color([f32; 4]),
    Text(Rc<str>),
}

impl Value {
    /// Reads a value of the attribute `name`. `color` is the value of `currentColor`, and `room` is the number of
    /// numbers that the animations of the document can still have.
    fn parse(name: &str, text: &str, color: Color, room: &mut usize) -> Value {
        let text = text.trim_ascii();
        let plain = || Value::Text(text.into());
        match name {
            "fill" | "stroke" | "color" | "stop-color" | "flood-color" | "lighting-color" => {
                let found = match parse_color(text) {
                    Some(CssColor::Rgba(c)) => c,
                    Some(CssColor::Current) => color,
                    _ => return plain(),
                };
                Value::Color([found.r as f32, found.g as f32, found.b as f32, found.a as f32 / 255.0])
            }
            "href" | "xlink:href" | "id" | "class" | "in" | "in2" | "result" => plain(),
            _ => match path::template(text, name == "d", *room) {
                Some((template, numbers)) => {
                    *room -= numbers.len();
                    Value::Numbers(template.into(), numbers)
                }
                None => plain(),
            },
        }
    }

    /// Adds `b` times `k` to this value times `j`. `None`: the two values have different forms.
    fn combine(&self, j: f32, b: &Value, k: f32) -> Option<Value> {
        match (self, b) {
            (Value::Color(a), Value::Color(b)) => Some(Value::Color(std::array::from_fn(|i| a[i] * j + b[i] * k))),
            (Value::Numbers(t, a), Value::Numbers(u, b)) if a.len() == b.len() => {
                // A zero without a unit has the unit of the other value.
                let template = match t == u {
                    true => t,
                    false if a[..] == [0.0] && t.chars().eq([path::PLACE]) => u,
                    false if b[..] == [0.0] && u.chars().eq([path::PLACE]) => t,
                    false => return None,
                };
                Some(Value::Numbers(template.clone(), a.iter().zip(b).map(|(a, b)| a * j + b * k).collect()))
            }
            _ => None,
        }
    }

    /// The distance between two values, for `calcMode="paced"`.
    fn distance(&self, b: &Value) -> Option<f32> {
        let sum = |v: &[f32]| v.iter().map(|v| v * v).sum::<f32>().sqrt();
        match self.combine(-1.0, b, 1.0)? {
            Value::Numbers(_, v) => Some(sum(&v)),
            Value::Color(v) => Some(sum(&v)),
            Value::Text(_) => None,
        }
    }

    /// The number of bytes of the text, about.
    fn size(&self) -> u64 {
        match self {
            Value::Numbers(template, numbers) => (template.len() + 8 * numbers.len()) as u64,
            Value::Color(_) => 32,
            Value::Text(text) => text.len() as u64,
        }
    }

    fn text(&self) -> String {
        match self {
            Value::Numbers(template, numbers) => path::fill(template, numbers),
            Value::Color([r, g, b, a]) => {
                let byte = |v: &f32| v.round().clamp(0.0, 255.0);
                format!("rgba({}, {}, {}, {})", byte(r), byte(g), byte(b), a.clamp(0.0, 1.0))
            }
            Value::Text(text) => text.to_string(),
        }
    }
}

/// What an animation changes.
#[derive(Clone)]
enum Kind {
    Attribute,
    /// The function of `animateTransform`.
    Transform(&'static str),
    Motion(Rc<Motion>),
}

/// The path of `animateMotion`. The values of the animation are distances along it.
struct Motion {
    track: Rc<Track>,
    turn: Turn,
}

pub(super) struct Track {
    line: Measured,
    /// The place of a path without a length.
    start: (f32, f32),
}

/// The paths of the `mpath` elements of a document, by the element with the path. Many animations can use one path.
pub(super) type Tracks = HashMap<u32, Option<Rc<Track>>>;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Turn {
    Fixed(f32),
    /// The direction of the path and an angle in degrees.
    Path(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Discrete,
    Linear,
    Spline,
}

/// What an animation element does to its target.
#[derive(Clone)]
pub(super) struct Effect {
    /// The index of the target in the document.
    target: u32,
    name: Box<str>,
    kind: Kind,
    /// One value or more.
    values: Vec<Value>,
    /// The key times. Without them, the values have equal parts of the duration.
    times: Option<Vec<f32>>,
    splines: Vec<Easing>,
    mode: Mode,
    /// `additive="sum"`, and an animation with only `by`.
    sum: bool,
    accumulate: bool,
    /// An animation with only `to`: it starts at the value below it.
    to_only: bool,
}

/// The state of one animation at the time of a frame.
pub(super) struct Sample<'a> {
    pub effect: &'a Effect,
    /// The part of the simple duration from 0 to 1, and the number of the iteration.
    pub part: f32,
    pub turn: u32,
}

fn list(text: &str) -> Vec<&str> {
    let text = text.trim_ascii();
    text.strip_suffix(';').unwrap_or(text).split(';').take(MAX_VALUES + 1).map(str::trim_ascii).collect()
}

/// The key times of a list, if they are valid: they start at 0, and they do not decrease.
fn key_times(text: &str) -> Option<Vec<f32>> {
    let times: Option<Vec<f32>> = list(text).into_iter().map(|t| t.parse::<f32>().ok().filter(|t| (0.0..=1.0).contains(t))).collect();
    times.filter(|t| t[0] == 0.0 && t.is_sorted())
}

impl Effect {
    /// Reads the effect of the animation element `node`. `None`: the element has no effect, or its attributes are not
    /// valid.
    pub fn parse(doc: &Document, node: &Node, target: u32, room: &mut usize, tracks: &mut Tracks) -> Option<Effect> {
        let color = current_color(doc, target);
        let motion = &*node.name == "animateMotion";
        let (name, function) = match &*node.name {
            "animateMotion" => ("", ""),
            "animateTransform" => {
                let types = ["translate", "scale", "rotate", "skewX", "skewY"];
                let kind = node.attr("type").unwrap_or("translate");
                (node.attr("attributeName")?.trim_ascii(), *types.iter().find(|t| **t == kind)?)
            }
            _ => (node.attr("attributeName")?.trim_ascii(), ""),
        };
        // `transform` has only `animateTransform`, and `animateTransform` has only a list of transforms.
        let transforms = matches!(name, "transform" | "gradientTransform" | "patternTransform");
        if !motion && (name.is_empty() || name.starts_with("on") || transforms == function.is_empty()) {
            return None;
        }
        let set = &*node.name == "set";
        let mut read = |text: &str| match function {
            "" => Value::parse(name, text, color, room),
            _ => transform_value(function, text),
        };
        let mut mode = match node.attr("calcMode").map(str::trim_ascii) {
            Some("discrete") => "discrete",
            Some("linear") => "linear",
            Some("paced") => "paced",
            Some("spline") => "spline",
            _ if motion => "paced",
            _ => "linear",
        };
        let mut sum = node.attr("additive") == Some("sum");
        let mut to_only = false;
        let mut times = match node.attr("keyTimes").filter(|_| !set && mode != "paced") {
            Some(text) => Some(key_times(text)?),
            None => None,
        };
        let mut kind = if function.is_empty() { Kind::Attribute } else { Kind::Transform(function) };
        let values = if motion {
            let (track, places) = track_of(doc, node, room, tracks)?;
            let turn = match node.attr("rotate").map(str::trim_ascii) {
                Some("auto") => Turn::Path(0.0),
                Some("auto-reverse") => Turn::Path(180.0),
                Some(angle) => Turn::Fixed(super::super::style::parse_angle(angle).unwrap_or(0.0)),
                None => Turn::Fixed(0.0),
            };
            let distance = |v: f32| Value::Numbers(path::PLACE.to_string().into(), vec![v]);
            let values = match node.attr("keyPoints").filter(|_| mode != "paced") {
                Some(points) => {
                    // Each point has its time.
                    times.as_ref()?;
                    let points: Option<Vec<f32>> = list(points).into_iter().map(|p| p.parse::<f32>().ok().filter(|p| (0.0..=1.0).contains(p))).collect();
                    points?.into_iter().map(|p| distance(p * track.line.length)).collect()
                }
                None if mode == "paced" => vec![distance(0.0), distance(track.line.length)],
                None => places.into_iter().map(distance).collect::<Vec<_>>(),
            };
            // The key times of a path without key points have no values: the motion has one speed.
            if mode == "paced" || (node.attr("values").is_none() && node.attr("keyPoints").is_none() && times.as_ref().is_some_and(|t| t.len() != 2)) {
                (mode, times) = ("linear", None);
            }
            kind = Kind::Motion(Rc::new(Motion { track, turn }));
            values
        } else if let (Some(to), true) = (node.attr("to"), set) {
            vec![read(to)]
        } else if set {
            return None;
        } else if let Some(values) = node.attr("values") {
            list(values).into_iter().filter(|v| !v.is_empty()).map(&mut read).collect()
        } else {
            match (node.attr("from"), node.attr("to"), node.attr("by")) {
                (Some(from), Some(to), _) => vec![read(from), read(to)],
                (Some(from), None, Some(by)) => {
                    let from = read(from);
                    let to = from.combine(1.0, &read(by), 1.0)?;
                    vec![from, to]
                }
                (None, Some(to), _) => {
                    to_only = true;
                    sum = false;
                    let to = read(to);
                    vec![to.clone(), to]
                }
                (None, None, Some(by)) => {
                    sum = true;
                    let by = read(by);
                    vec![by.combine(0.0, &by, 0.0)?, by]
                }
                _ => return None,
            }
        };
        if values.is_empty() || values.len() > MAX_VALUES {
            return None;
        }
        let pairs = || values.iter().zip(&values[1..]);
        // A list whose values have no values between them is discrete.
        if mode != "discrete" && !pairs().all(|(a, b)| a.combine(1.0, b, 1.0).is_some()) {
            mode = "discrete";
            times = times.filter(|t| t.len() == values.len());
        }
        if mode == "paced" && !to_only {
            let steps: Vec<f32> = pairs().filter_map(|(a, b)| a.distance(b)).collect();
            let total: f32 = steps.iter().sum();
            if total > 0.0 && total.is_finite() {
                let mut at = 0.0;
                times = Some(std::iter::once(0.0).chain(steps.iter().map(|s| { at += s; at / total })).collect());
            }
        }
        if times.as_ref().is_some_and(|t| t.len() != values.len() || (mode != "discrete" && t.last() != Some(&1.0) && mode != "paced")) {
            return None;
        }
        let splines = if mode == "spline" {
            let curves: Option<Vec<Easing>> = list(node.attr("keySplines")?).into_iter().map(|s| match path::numbers(s, 5)[..] {
                [a, b, c, d] if [a, b, c, d].iter().all(|v| (0.0..=1.0).contains(v)) => Some(Easing::CubicBezier(a, b, c, d)),
                _ => None,
            }).collect();
            curves.filter(|c| c.len() + 1 == values.len())?
        } else {
            Vec::new()
        };
        let mode = match mode {
            "discrete" => Mode::Discrete,
            "spline" => Mode::Spline,
            _ => Mode::Linear,
        };
        let accumulate = node.attr("accumulate") == Some("sum") && !to_only && !motion;
        Some(Effect { target, name: name.into(), kind, values, times, splines, mode, sum, accumulate, to_only })
    }

    /// True if the value is the same in the full interval.
    pub fn is_constant(&self) -> bool {
        self.values.len() == 1 && !self.accumulate
    }

    /// The part of the simple duration at which a discrete animation has its next value. `None`: the value changes
    /// all the time.
    pub fn next_change(&self, part: f32) -> Option<f32> {
        let n = self.values.len();
        match (self.mode, &self.times) {
            (Mode::Discrete, Some(times)) => Some(times.iter().copied().find(|t| *t > part).unwrap_or(1.0)),
            (Mode::Discrete, None) => Some(((part * n as f32).floor() + 1.0) / n as f32),
            _ => None,
        }
    }

    /// The value at a part of the simple duration. `below` is the value that the animation changes.
    fn value(&self, part: f32, turn: u32, below: impl Fn() -> Value) -> Value {
        let n = self.values.len();
        let discrete = || match &self.times {
            Some(times) if self.mode == Mode::Discrete => times.partition_point(|t| *t <= part).saturating_sub(1),
            _ => ((part * n as f32) as usize).min(n - 1),
        };
        let mut out = if n == 1 {
            self.values[0].clone()
        } else {
            let start = self.to_only.then(&below);
            let value = |i: usize| if i == 0 { start.as_ref().unwrap_or(&self.values[0]) } else { &self.values[i] };
            let mixed = (self.mode != Mode::Discrete).then(|| {
                let (i, local) = match &self.times {
                    Some(times) => {
                        let i = times.partition_point(|t| *t <= part).clamp(1, n - 1) - 1;
                        let span = times[i + 1] - times[i];
                        (i, if span > 0.0 { ((part - times[i]) / span).clamp(0.0, 1.0) } else { 1.0 })
                    }
                    None => {
                        let at = part * (n - 1) as f32;
                        let i = (at as usize).min(n - 2);
                        (i, at - i as f32)
                    }
                };
                let local = self.splines.get(i).map_or(local, |s| ease(s, local as f64) as f32);
                value(i).combine(1.0 - local, value(i + 1), local)
            });
            mixed.flatten().unwrap_or_else(|| value(discrete()).clone())
        };
        if self.accumulate && turn > 0 {
            out = out.combine(1.0, &self.values[n - 1], turn as f32).unwrap_or(out);
        }
        if self.sum && matches!(self.kind, Kind::Attribute) {
            out = below().combine(1.0, &out, 1.0).unwrap_or(out);
        }
        out
    }
}

/// The numbers of one function of `animateTransform`, with the values that an author can leave out.
fn transform_value(function: &str, text: &str) -> Value {
    let mut v = path::numbers(text, 3);
    let count = match function {
        "rotate" => 3,
        "translate" | "scale" => 2,
        _ => 1,
    };
    if function == "scale" && v.len() == 1 {
        v.push(v[0]);
    }
    v.resize(count, 0.0);
    Value::Numbers(path::PLACE.to_string().repeat(count).into(), v)
}

/// The lines of the path of `animateMotion`, and the distances of the values along it.
fn track_of(doc: &Document, node: &Node, room: &mut usize, tracks: &mut Tracks) -> Option<(Rc<Track>, Vec<f32>)> {
    let mpath = node.children.iter().map(|c| &doc.tree.nodes[*c as usize]).find(|c| &*c.name == "mpath");
    if let Some(mpath) = mpath {
        let target = *doc.ids.get(mpath.href()?)?;
        let read = || Track::new(&path::parse_path(doc.tree.nodes[target as usize].path_data(), MAX_MOTION), room);
        let track = tracks.entry(target).or_insert_with(read).clone()?;
        let length = track.line.length;
        return Some((track, vec![0.0, length]));
    }
    let (segs, places) = if let Some(d) = node.attr("path") {
        (path::parse_path(d, MAX_MOTION), None)
    } else {
        let point = |text: &str| match path::numbers(text, 3)[..] {
            [x, y] => Some((x, y)),
            _ => None,
        };
        let points = if let Some(values) = node.attr("values") {
            list(values).into_iter().map(point).collect::<Option<Vec<_>>>()?
        } else {
            let from = node.attr("from").map_or(Some((0.0, 0.0)), point)?;
            let to = match (node.attr("to"), node.attr("by")) {
                (Some(to), _) => point(to)?,
                (None, by) => point(by?).map(|by| (from.0 + by.0, from.1 + by.1))?,
            };
            vec![from, to]
        };
        let mut at = 0.0;
        let steps = points.windows(2).map(|w| {
            at += (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
            at
        });
        let places: Vec<f32> = std::iter::once(0.0).chain(steps).collect();
        let segs = points.iter().enumerate().map(|(i, p)| if i == 0 { Seg::Move(p.0, p.1) } else { Seg::Line(p.0, p.1) });
        (segs.collect(), Some(places))
    };
    let track = Track::new(&segs, room)?;
    let places = places.unwrap_or_else(|| vec![0.0, track.line.length]);
    Some((track, places))
}

impl Track {
    /// `room` is the number of numbers that the animations of the document can still have: a line has five.
    fn new(segs: &[Seg], room: &mut usize) -> Option<Rc<Track>> {
        let Seg::Move(x, y) = *segs.first()? else { return None };
        let line = Measured::new(&path::flatten(segs, 0.05, &mut MAX_MOTION.min(*room / 5)));
        *room -= line.points() * 5;
        Some(Rc::new(Track { line, start: (x, y) }))
    }
}

fn ancestors(doc: &Document, node: u32) -> impl Iterator<Item = &Node> {
    let parent = |n: &u32| doc.parents.get(*n as usize).copied().filter(|p| *p != u32::MAX);
    std::iter::successors(Some(node), parent).map(|n| &doc.tree.nodes[n as usize])
}

fn current_color(doc: &Document, node: u32) -> Color {
    ancestors(doc, node).find_map(|n| n.spec.color).unwrap_or(doc.color)
}

/// The value of an attribute without the animation.
fn below(doc: &Document, node: u32, name: &str) -> Value {
    let len = |l: Len| match l {
        Len::Px(v) => v.to_string(),
        Len::Percent(v) => format!("{v}%"),
        Len::Em(v) => format!("{v}em"),
        Len::Sum(p, v) => format!("calc({p}% {} {}px)", if v < 0.0 { '-' } else { '+' }, v.abs()),
    };
    let number = |v: f32| v.to_string();
    let rgba = |c: &Color| format!("rgba({}, {}, {}, {})", c.r, c.g, c.b, c.a as f32 / 255.0);
    let css = |c: &CssColor| if let CssColor::Rgba(c) = c { rgba(c) } else { "currentColor".into() };
    let paint = |p: &PaintSpec| match p {
        PaintSpec::Color(c) => rgba(c),
        PaintSpec::Current => "currentColor".into(),
        // The colors between no color and a color start at black, as in the browsers.
        _ => "black".into(),
    };
    let own = &doc.tree.nodes[node as usize];
    let up = |get: &dyn Fn(&Spec) -> Option<String>| ancestors(doc, node).find_map(|n| get(&n.spec));
    let found = match name {
        "fill" => up(&|s| s.fill.as_ref().map(paint)),
        "stroke" => up(&|s| s.stroke.as_ref().map(paint)),
        "fill-opacity" => up(&|s| s.fill_opacity.map(number)),
        "stroke-opacity" => up(&|s| s.stroke_opacity.map(number)),
        "stroke-width" => up(&|s| s.stroke_width.map(len)),
        "stroke-dashoffset" => up(&|s| s.dash_offset.map(len)),
        "font-size" => up(&|s| s.font_size.map(len)),
        "opacity" => own.spec.opacity.map(number),
        "stop-opacity" => own.spec.stop_opacity.map(number),
        "stop-color" => own.spec.stop_color.as_ref().map(css),
        "flood-opacity" => own.spec.flood_opacity.map(number),
        _ => own.attr(name).map(str::to_string),
    };
    let initial = match name {
        "fill" | "color" | "stop-color" | "flood-color" => "black",
        "lighting-color" => "white",
        "stroke" => "none",
        "opacity" | "fill-opacity" | "stroke-opacity" | "stop-opacity" | "flood-opacity" | "stroke-width" => "1",
        "stroke-miterlimit" => "4",
        "font-size" => "16",
        _ => "0",
    };
    Value::parse(name, found.as_deref().unwrap_or(initial), current_color(doc, node), &mut usize::MAX.clone())
}

/// Gives the document the values of the animations. The last sample has the highest priority. `work` is the number of
/// bytes that the values can still read and write.
pub(super) fn apply(doc: &mut Document, samples: &[Sample], work: &mut u64) {
    // The motion of an element comes before its `transform`. The list has the order of the first motions.
    let mut motions: Vec<(u32, String)> = Vec::new();
    let mut places: HashMap<u32, usize> = HashMap::new();
    for Sample { effect, part, turn } in samples {
        if *work == 0 {
            break;
        }
        let target = effect.target;
        // The value below can come from each element around the target, or from a long attribute.
        let old = doc.tree.nodes[target as usize].attr(&effect.name).map_or(0, str::len) as u64;
        let first = effect.values[0].size().max(effect.values[effect.values.len() - 1].size());
        *work = work.saturating_sub(256 + first + if effect.sum || effect.to_only { 1024 + 2 * old } else { 0 });
        let value = effect.value(*part, *turn, || match effect.kind {
            Kind::Transform(function) => {
                let text = doc.tree.nodes[target as usize].attr(&effect.name).unwrap_or_default().trim_ascii();
                let args = text.strip_prefix(function).and_then(|t| t.trim_ascii().strip_prefix('(')?.strip_suffix(')'));
                transform_value(function, args.unwrap_or("0"))
            }
            _ => below(doc, target, &effect.name),
        });
        let text = value.text();
        *work = work.saturating_sub(text.len() as u64);
        match &effect.kind {
            Kind::Attribute => doc.set_attribute(target, &effect.name, &text),
            Kind::Transform(function) => {
                let old = if effect.sum { doc.tree.nodes[target as usize].attr(&effect.name).unwrap_or_default() } else { "" };
                let text = format!("{old} {function}({text})");
                doc.set_attribute(target, &effect.name, &text);
            }
            Kind::Motion(motion) => {
                let Value::Numbers(_, at) = value else { continue };
                let (x, y, direction) = motion.track.line.at(at[0]).unwrap_or((motion.track.start.0, motion.track.start.1, 0.0));
                let angle = match motion.turn {
                    Turn::Fixed(a) => a,
                    Turn::Path(a) => direction.to_degrees() + a,
                };
                let text = format!("translate({x} {y}) rotate({angle})");
                match places.get(&target).map(|i| &mut motions[*i].1) {
                    Some(m) if effect.sum => {
                        m.push(' ');
                        m.push_str(&text);
                    }
                    Some(m) => *m = text,
                    None => {
                        places.insert(target, motions.len());
                        motions.push((target, text));
                    }
                }
            }
        }
    }
    for (target, motion) in motions {
        let old = doc.tree.nodes[target as usize].attr("transform").unwrap_or_default();
        let text = format!("{motion} {old}");
        doc.set_attribute(target, "transform", &text);
    }
}
