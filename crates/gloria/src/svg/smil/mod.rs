//! The animations of SVG: `animate`, `set`, `animateTransform`, and `animateMotion` (SVG Animations 2, SMIL 3;
//! docs/browser-design.md, section 6, "SVG animations").
//!
//! A `Timeline` has the time of one outermost `svg` element or of one SVG file. It has the state of each animation
//! element: the times at which the animation can begin and end, and its current interval. `advance` runs the ends
//! of the intervals in the order of their times, because an interval can give another animation its times
//! (`begin="a.end+0.2s"`), also in a circle. `frame` gives a copy of the document with the values of one time.

mod value;

use super::{Document, Node};
use std::collections::{HashMap, VecDeque};
use value::{Effect, Sample};

/// The largest number of animation elements of one document that run.
const MAX_ANIMATIONS: usize = 4000;
/// The largest number of times in the list of one animation.
const MAX_TIMES: usize = 256;
/// The largest number of numbers in the values of the animations of one document.
const MAX_NUMBERS: usize = 1_000_000;
/// The largest amount of work of one call of `advance`. A timeline with more work runs behind its clock.
pub(super) const MAX_WORK: u64 = 1_000_000;
/// The largest amount of work of the values of one frame: the bytes and the numbers that the animations read and write.
/// The animations after that have no effect in the frame.
const MAX_FRAME_WORK: u64 = 16_000_000;

/// True for an element that starts an animation.
pub(super) fn is_animation(node: &Node) -> bool {
    matches!(&*node.name, "animate" | "set" | "animateTransform" | "animateMotion")
}

/// A time in the list of an animation. `from` is the interval that gave it: the key of its animation and its number.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Time {
    at: f64,
    from: Option<(u32, u32)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Interval {
    begin: f64,
    /// Infinite if the animation does not end.
    end: f64,
    number: u32,
}

/// One value of `begin` or of `end`.
#[derive(Clone, Debug, PartialEq)]
enum When {
    At(f64),
    /// The begin or the end (`true`) of the animation with this id, and an offset.
    Sync(Box<str>, bool, f64),
    /// `indefinite`, or a kind that the engine does not support: only a script gives the time.
    Open,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Restart {
    Always,
    WhenNotActive,
    Never,
}

/// The timing attributes of an animation element.
#[derive(Clone, Debug, PartialEq)]
struct Timing {
    begins: Vec<When>,
    ends: Vec<When>,
    /// The simple duration in seconds. Infinite without `dur`.
    dur: f64,
    /// The active duration.
    active: f64,
    restart: Restart,
    freeze: bool,
}

/// Reads a clock value: `02:30:03`, `02:33`, `30.5s`, `50ms`, `2min`, `1h`, or a number of seconds.
fn clock(text: &str) -> Option<f64> {
    let number = |t: &str| t.bytes().all(|b| b.is_ascii_digit() || b == b'.').then(|| t.parse::<f64>().ok()).flatten();
    let text = text.trim_ascii();
    if text.contains(':') {
        let parts: Option<Vec<f64>> = text.splitn(3, ':').map(number).collect();
        return match parts?[..] {
            [m, s] => Some(m * 60.0 + s),
            [h, m, s] => Some((h * 60.0 + m) * 60.0 + s),
            _ => None,
        };
    }
    let units = [("ms", 0.001), ("min", 60.0), ("h", 3600.0), ("s", 1.0)];
    let (digits, k) = units.iter().find_map(|(unit, k)| Some((text.strip_suffix(unit)?, *k))).unwrap_or((text, 1.0));
    number(digits.trim_ascii()).map(|v| v * k)
}

/// Reads a clock value with an optional sign.
fn offset(text: &str) -> Option<f64> {
    let text = text.trim_ascii();
    match text.strip_prefix('-') {
        Some(rest) => clock(rest).map(|v| -v),
        None => clock(text.strip_prefix('+').unwrap_or(text)),
    }
}

fn when(text: &str) -> When {
    let text = text.trim_ascii();
    if let Some(at) = offset(text) {
        return When::At(at);
    }
    let sync = [(".begin", false), (".end", true)].into_iter().find_map(|(word, end)| {
        let at = text.rfind(word)?;
        let rest = text[at + word.len()..].trim_ascii();
        let shift = if rest.is_empty() { Some(0.0) } else { rest.starts_with(['+', '-']).then(|| offset(rest)).flatten() };
        Some(When::Sync(text[..at].replace('\\', "").into(), end, shift?))
    });
    sync.unwrap_or(When::Open)
}

impl Timing {
    fn parse(node: &Node) -> Timing {
        let list = |name: &str| node.attr(name).map(|t| t.split(';').take(MAX_TIMES).filter(|t| !t.trim_ascii().is_empty()).map(when).collect::<Vec<_>>());
        let length = |name: &str| node.attr(name).and_then(clock).filter(|d| *d > 0.0 && d.is_finite());
        let dur = length("dur").unwrap_or(f64::INFINITY);
        let count = node.attr("repeatCount").map(str::trim_ascii).and_then(|c| if c == "indefinite" { Some(f64::INFINITY) } else { c.parse().ok().filter(|c| *c > 0.0) });
        let repeat_dur = node.attr("repeatDur").and_then(|t| if t.trim_ascii() == "indefinite" { Some(f64::INFINITY) } else { length("repeatDur") });
        let active = match (count, repeat_dur) {
            (None, None) => dur,
            (count, limit) => (dur * count.unwrap_or(f64::INFINITY)).min(limit.unwrap_or(f64::INFINITY)),
        };
        let active = active.min(length("max").unwrap_or(f64::INFINITY));
        Timing {
            begins: list("begin").unwrap_or_else(|| vec![When::At(0.0)]),
            ends: list("end").unwrap_or_default(),
            dur,
            active,
            restart: match node.attr("restart") {
                Some("never") => Restart::Never,
                Some("whenNotActive") => Restart::WhenNotActive,
                _ => Restart::Always,
            },
            freeze: node.attr("fill") == Some("freeze"),
        }
    }
}

/// An animation that gets a time from the intervals of another one.
#[derive(Clone, Copy)]
struct Link {
    to: usize,
    /// True for the list of the ends.
    ends: bool,
    /// True if the time is the end of the interval.
    of_end: bool,
    offset: f64,
}

struct Animation {
    /// The identity of the element in all documents of the timeline.
    key: u32,
    timing: Timing,
    effect: Option<Effect>,
    begins: Vec<Time>,
    ends: Vec<Time>,
    /// The interval that runs, or the next one.
    current: Option<Interval>,
    /// The last interval that ended.
    last: Option<Interval>,
    /// The next interval begins at this time or later, and later than `floor`.
    after: f64,
    floor: f64,
    number: u32,
}

impl Animation {
    fn new(key: u32, timing: Timing) -> Animation {
        let fixed = |list: &[When]| list.iter().filter_map(|w| if let When::At(at) = w { Some(Time { at: *at, from: None }) } else { None }).collect();
        let (begins, ends) = (fixed(&timing.begins), fixed(&timing.ends));
        let low = f64::NEG_INFINITY;
        Animation { key, timing, effect: None, begins, ends, current: None, last: None, after: low, floor: low, number: 0 }
    }

    /// The end of an interval with this begin. `None`: each end of the list is before the begin.
    fn end_of(&self, begin: f64) -> Option<f64> {
        let first = |list: &[Time], from: f64| list.iter().map(|t| t.at).filter(|t| *t >= from).reduce(f64::min);
        let limit = first(&self.ends, begin);
        if limit.is_none() && !self.timing.ends.is_empty() && self.timing.ends.iter().all(|w| matches!(w, When::At(_))) {
            return None;
        }
        let mut end = (begin + self.timing.active).min(limit.unwrap_or(f64::INFINITY));
        if self.timing.restart == Restart::Always {
            end = end.min(first(&self.begins, begin.next_up()).unwrap_or(f64::INFINITY));
        }
        Some(end)
    }

    /// The next interval after the last one.
    fn next_interval(&mut self) -> Option<(f64, f64)> {
        if self.timing.restart == Restart::Never && self.last.is_some() {
            return None;
        }
        loop {
            let begin = self.begins.iter().map(|t| t.at).filter(|t| *t >= self.after && *t > self.floor).reduce(f64::min)?;
            let end = self.end_of(begin)?;
            // An interval that ends before the document begins does not count.
            if end > 0.0 || begin >= 0.0 {
                return Some((begin, end));
            }
            (self.after, self.floor) = (end, begin);
        }
    }

    /// Gives a list one more time. The list drops the times that are over first.
    fn add(&mut self, ends: bool, time: Time) {
        let (after, floor) = (self.after, self.floor);
        let list = if ends { &mut self.ends } else { &mut self.begins };
        if list.len() >= MAX_TIMES && !ends {
            list.retain(|t| t.at >= after && t.at > floor);
        }
        if list.len() < MAX_TIMES && time.at.is_finite() {
            list.push(time);
        }
    }

    /// The interval that has an effect at a time: the current one, or the last one with `fill="freeze"`.
    fn shown(&self, now: f64) -> Option<Interval> {
        match self.current {
            Some(i) if i.begin <= now => Some(i),
            _ => self.last.filter(|_| self.timing.freeze),
        }
    }

    /// The part of the simple duration and the number of the iteration at a time.
    fn place(&self, interval: Interval, now: f64) -> (f32, u32) {
        let dur = self.timing.dur;
        if !dur.is_finite() {
            return (0.0, 0);
        }
        let time = now.min(interval.end) - interval.begin;
        let turn = (time / dur).floor();
        let part = time / dur - turn;
        // The end of an interval is the end of its last iteration.
        if part < 1e-9 && turn > 0.0 && now >= interval.end {
            return (1.0, (turn - 1.0) as u32);
        }
        (part as f32, turn as u32)
    }
}

/// The animations of one document and their time.
pub(super) struct Timeline {
    /// The time in seconds up to which the intervals are known.
    now: f64,
    animations: Vec<Animation>,
    links: Vec<Vec<Link>>,
    /// True if the animations give each other new times without an end. They stay as they are then.
    stuck: bool,
}

impl Timeline {
    pub fn new() -> Timeline {
        Timeline { now: f64::NEG_INFINITY, animations: Vec::new(), links: Vec::new(), stuck: false }
    }

    /// Reads the animation elements of a new version of the document. An element keeps its state if its timing
    /// attributes are the same. `key` gives the identity of the node with an index. Returns the work.
    pub fn read(&mut self, doc: &Document, key: impl Fn(u32) -> u32) -> u64 {
        let mut old: HashMap<u32, Animation> = self.animations.drain(..).map(|a| (a.key, a)).collect();
        let mut room = MAX_NUMBERS;
        let mut tracks = HashMap::new();
        let mut places: HashMap<u32, usize> = HashMap::new();
        let mut fresh = Vec::new();
        let nodes = doc.tree.nodes.iter().enumerate().filter(|(_, n)| is_animation(n)).take(MAX_ANIMATIONS);
        for (i, node) in nodes {
            let i = i as u32;
            let target = match node.source() {
                Some(_) => node.href().and_then(|id| doc.ids.get(id).copied()),
                None => Some(doc.parents[i as usize]).filter(|p| *p != u32::MAX),
            };
            let timing = Timing::parse(node);
            let kept = old.remove(&key(i)).filter(|a| a.timing == timing);
            let place = self.animations.len();
            if kept.is_none() {
                fresh.push(place);
            }
            let mut animation = kept.unwrap_or_else(|| Animation::new(key(i), timing));
            animation.effect = target.and_then(|t| Effect::parse(doc, node, t, &mut room, &mut tracks));
            places.insert(i, place);
            self.animations.push(animation);
        }
        self.links = vec![Vec::new(); self.animations.len()];
        for (to, animation) in self.animations.iter().enumerate() {
            for (ends, list) in [(false, &animation.timing.begins), (true, &animation.timing.ends)] {
                for w in list {
                    let When::Sync(id, of_end, offset) = w else { continue };
                    if let Some(from) = doc.ids.get(id).and_then(|n| places.get(n)) {
                        self.links[*from].push(Link { to, ends, of_end: *of_end, offset: *offset });
                    }
                }
            }
        }
        // A new animation gets the times of the intervals that are there.
        let is_fresh = |i: usize| fresh.binary_search(&i).is_ok();
        for from in 0..self.animations.len() {
            for at in 0..self.links[from].len() {
                let link = self.links[from][at];
                if let (true, Some(interval)) = (is_fresh(link.to), self.animations[from].current) {
                    self.give(from, link, interval);
                }
            }
        }
        let mut work = MAX_WORK;
        for i in fresh {
            self.settle(i, &mut work);
        }
        self.stuck = work == 0;
        MAX_WORK - work + (MAX_NUMBERS - room) as u64 + doc.reading()
    }

    fn give(&mut self, from: usize, link: Link, interval: Interval) {
        let at = if link.of_end { interval.end } else { interval.begin } + link.offset;
        let from = Some((self.animations[from].key, interval.number));
        self.animations[link.to].add(link.ends, Time { at, from });
    }

    /// Calculates the current interval of an animation again, and the ones that follow from it.
    fn settle(&mut self, first: usize, work: &mut u64) {
        let mut queue = VecDeque::from([first]);
        while let Some(i) = queue.pop_front() {
            let cost = 8 + self.animations[i].begins.len() + self.animations[i].ends.len() + self.links[i].len() * 8;
            *work = work.saturating_sub(cost as u64);
            if *work == 0 {
                return;
            }
            let now = self.now;
            let a = &mut self.animations[i];
            let old = a.current;
            let new = match old {
                Some(c) if c.begin <= now => a.end_of(c.begin).map_or(old, |end| Some(Interval { end: end.max(now.min(c.end)), ..c })),
                _ => a.next_interval().map(|(begin, end)| {
                    let number = old.map_or(a.number + 1, |o| o.number);
                    Interval { begin, end, number }
                }),
            };
            if new == old {
                continue;
            }
            a.current = new;
            a.number = new.map_or(a.number, |n| n.number);
            let from = (a.key, a.number);
            for at in 0..self.links[i].len() {
                let link = self.links[i][at];
                let to = &mut self.animations[link.to];
                let list = if link.ends { &mut to.ends } else { &mut to.begins };
                // Each link of the list gives its time again. The links of one list are neighbors (`read`).
                if at.checked_sub(1).is_none_or(|b| (self.links[i][b].to, self.links[i][b].ends) != (link.to, link.ends)) {
                    *work = work.saturating_sub(list.len() as u64);
                    list.retain(|t| t.from != Some(from));
                }
                if let Some(interval) = new {
                    self.give(i, link, interval);
                }
                queue.push_back(link.to);
            }
        }
    }

    /// Moves the time to `to`, and ends the intervals on the way. `work` is the work that is left for all timelines.
    pub fn advance(&mut self, to: f64, work: &mut u64) {
        if self.stuck || to < self.now {
            return;
        }
        let start = self.now;
        let full = *work >= MAX_WORK;
        let mut left = MAX_WORK.min(*work);
        let before = left;
        while left > 0 {
            left = left.saturating_sub(1 + self.animations.len() as u64);
            let ends = self.animations.iter().enumerate().filter_map(|(i, a)| Some((i, a.current?.end)));
            let Some((i, end)) = ends.filter(|e| e.1 <= to).reduce(|a, b| if b.1 < a.1 { b } else { a }) else {
                self.now = to;
                break;
            };
            self.now = self.now.max(end);
            let a = &mut self.animations[i];
            a.last = a.current.take();
            (a.after, a.floor) = (end, a.last.map_or(end, |l| l.begin));
            a.begins.retain(|t| t.at >= a.after && t.at > a.floor);
            a.ends.retain(|t| t.at >= a.after);
            // The next interval has another number.
            self.settle(i, &mut left);
        }
        *work -= before - left;
        self.stuck = full && left == 0 && self.now == start;
    }

    /// Moves the time back: each animation starts again. Returns the work.
    pub fn rewind(&mut self) -> u64 {
        self.now = f64::NEG_INFINITY;
        for a in &mut self.animations {
            *a = Animation { effect: a.effect.take(), ..Animation::new(a.key, a.timing.clone()) };
        }
        let mut work = MAX_WORK;
        for i in 0..self.animations.len() {
            self.settle(i, &mut work);
        }
        self.stuck = work == 0;
        MAX_WORK - work
    }

    /// `beginElementAt` and `endElementAt`: gives the animation with this key one more time. Returns the work.
    pub fn trigger(&mut self, key: u32, at: f64, end: bool) -> u64 {
        let Some(i) = self.animations.iter().position(|a| a.key == key) else { return 0 };
        // An end changes only an interval that runs.
        if end && self.animations[i].current.is_none_or(|c| c.begin > self.now) {
            return 0;
        }
        self.animations[i].add(end, Time { at, from: None });
        let mut work = MAX_WORK;
        self.settle(i, &mut work);
        MAX_WORK - work
    }

    /// The document at the current time, and the work of its values.
    pub fn frame(&self, doc: &Document) -> (Document, u64) {
        let mut shown: Vec<(f64, Sample)> = Vec::new();
        for a in &self.animations {
            if let (Some(effect), Some(interval)) = (&a.effect, a.shown(self.now)) {
                let (part, turn) = a.place(interval, self.now);
                shown.push((interval.begin, Sample { effect, part, turn }));
            }
        }
        // An animation that began later has a higher priority. The sort keeps the order of the document.
        shown.sort_by(|a, b| a.0.total_cmp(&b.0));
        let samples: Vec<Sample> = shown.into_iter().map(|s| s.1).collect();
        let mut doc = doc.clone();
        let mut work = MAX_FRAME_WORK;
        value::apply(&mut doc, &samples, &mut work);
        let spent = MAX_FRAME_WORK - work + doc.reading();
        (doc, spent)
    }

    /// The time of the next change in seconds. `None`: nothing changes. A value that changes all the time gives the
    /// current time.
    pub fn next_change(&self, target: f64) -> Option<f64> {
        if self.stuck {
            return None;
        }
        if self.now < target {
            return Some(self.now);
        }
        let next = self.animations.iter().filter_map(|a| {
            let i = a.current?;
            if i.begin > self.now {
                return Some(i.begin);
            }
            let Some(effect) = a.effect.as_ref().filter(|e| !e.is_constant() && a.timing.dur.is_finite()) else { return Some(i.end) };
            let (part, turn) = a.place(i, self.now);
            Some(effect.next_change(part).map_or(self.now, |p| (i.begin + (turn as f64 + p as f64) * a.timing.dur).min(i.end)))
        });
        next.filter(|t| t.is_finite()).reduce(f64::min)
    }
}
