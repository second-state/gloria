//! The rules in the gaps of a grid, a flex container, and a multi-column container (CSS Gap Decorations 1).
//! `layout::gaps` finds the gaps, and `paint::gaps` makes the rules.

use super::{BorderStyle, FromSv, LP};
use crate::css::properties::Sv;
use crate::css::values::{Ctx, CssColor};
use std::rc::Rc;

/// How many times a part of a list of rules repeats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Times {
    /// The part is not in a `repeat()`.
    Once,
    Count(u32),
    Auto,
}

impl Times {
    /// The text of a part with the text of its values.
    pub(crate) fn text(self, values: &str) -> String {
        match self {
            Times::Once => values.to_string(),
            Times::Count(n) => format!("repeat({n}, {values})"),
            Times::Auto => format!("repeat(auto, {values})"),
        }
    }
}

/// The largest number of a `repeat()` in a list of rules.
pub const MAX_RULE_REPEAT: u32 = 10_000;

/// The largest number of values of a list between two lists.
const MAX_MIX: usize = 1000;

type Part<T> = (Times, Rc<[T]>);

/// Adds the values of `parts` after the first `skip` values, until the list has `n` values.
fn append<'l, T>(out: &mut Vec<&'l T>, parts: &'l [Part<T>], mut skip: usize, n: usize, size: &impl Fn(&Part<T>) -> usize) {
    for part in parts {
        if out.len() >= n {
            return;
        }
        let count = size(part);
        let room = n - out.len();
        out.extend((skip.min(count)..count).take(room).map(|i| &part.1[i % part.1.len()]));
        skip = skip.saturating_sub(count);
    }
}

/// The values of one property of the rules, one for each gap. The most usual list has one value.
#[derive(Clone, Debug, PartialEq)]
pub enum GapList<T> {
    One(T),
    Parts(Rc<[Part<T>]>),
}

impl<T> GapList<T> {
    fn parts(&self) -> impl Iterator<Item = (Times, &[T])> {
        let (one, parts): (Option<&T>, &[_]) = match self {
            GapList::One(v) => (Some(v), &[]),
            GapList::Parts(p) => (None, p),
        };
        one.map(|v| (Times::Once, std::slice::from_ref(v))).into_iter().chain(parts.iter().map(|(t, v)| (*t, &**v)))
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.parts().flat_map(|(_, v)| v)
    }

    /// The values of `n` gaps. The time is linear in `n` and in the length of the list.
    pub fn values(&self, n: usize) -> Vec<&T> {
        let mut out = Vec::with_capacity(n);
        let parts = match self {
            GapList::One(v) => {
                out.resize(n, v);
                return out;
            }
            GapList::Parts(p) => p,
        };
        let size = |(times, values): &(Times, Rc<[T]>)| values.len() * if let Times::Count(n) = times { *n as usize } else { 1 };
        match parts.iter().position(|p| p.0 == Times::Auto) {
            None => {
                while out.len() < n && parts.iter().any(|p| size(p) > 0) {
                    append(&mut out, parts, 0, n, &size);
                }
            }
            Some(at) => {
                let (before, after) = (&parts[..at], &parts[at + 1..]);
                let end: usize = after.iter().map(size).sum();
                append(&mut out, before, 0, n, &size);
                let middle = n.saturating_sub(end);
                while out.len() < middle {
                    let room = middle - out.len();
                    out.extend(parts[at].1.iter().take(room));
                }
                let skip = (out.len() + end).saturating_sub(n);
                append(&mut out, after, skip, n, &size);
            }
        }
        out
    }

    /// The list with each value changed. The parts stay.
    pub(crate) fn map<U>(&self, mut f: impl FnMut(&T) -> U) -> GapList<U> {
        match self {
            GapList::One(v) => GapList::One(f(v)),
            GapList::Parts(p) => GapList::Parts(p.iter().map(|(t, v)| (*t, v.iter().map(&mut f).collect())).collect()),
        }
    }

    /// The list between two lists: each value has its place. A list without an automatic `repeat()` is the list of its values, and
    /// an automatic `repeat()` has values only between it and another one after the same number of values. The shorter of two
    /// lists repeats.
    pub(crate) fn mix(&self, to: &GapList<T>, f: impl Fn(&T, &T) -> Option<T>) -> Option<GapList<T>>
    where
        T: Clone,
    {
        if let (GapList::One(a), GapList::One(b)) = (self, to) {
            return f(a, b).map(GapList::One);
        }
        let size = |list: &GapList<T>| list.parts().map(|(t, v)| v.len() * if let Times::Count(n) = t { n as usize } else { 1 }).sum::<usize>();
        // The number of values before the automatic `repeat()`, in it, and after it.
        let shape = |list: &GapList<T>| match list {
            GapList::Parts(p) => p.iter().position(|p| p.0 == Times::Auto).map(|at| {
                let of = |parts: &[Part<T>]| if parts.is_empty() { 0 } else { size(&GapList::Parts(parts.into())) };
                [of(&p[..at]), p[at].1.len(), of(&p[at + 1..])]
            }),
            GapList::One(_) => None,
        };
        let common = |n: usize, m: usize| (1..=m).map(|k| n * k).find(|c| c % m == 0).filter(|c| *c <= MAX_MIX);
        match (shape(self), shape(to)) {
            (None, None) => {
                let n = common(size(self), size(to))?;
                let values = self.values(n).into_iter().zip(to.values(n)).map(|(a, b)| Some((Times::Once, Rc::from([f(a, b)?])))).collect::<Option<Rc<_>>>()?;
                Some(GapList::Parts(values))
            }
            (Some([before, a, after]), Some([x, b, y])) if before == x && after == y && before.max(after) <= MAX_MIX => {
                let middle = common(a, b)?;
                let n = before + middle + after;
                let mut values = self.values(n).into_iter().zip(to.values(n)).map(|(a, b)| f(a, b)).collect::<Option<Vec<T>>>()?;
                let last = values.split_off(before + middle);
                let middle = values.split_off(before);
                let one = |v: Vec<T>| v.into_iter().map(|v| (Times::Once, Rc::from([v])));
                Some(GapList::Parts(one(values).chain([(Times::Auto, middle.into())]).chain(one(last)).collect()))
            }
            _ => None,
        }
    }

    /// The text of the list with the text of each value.
    pub(crate) fn text(&self, f: impl Fn(&T) -> String) -> String {
        let part = |(times, values): (Times, &[T])| times.text(&values.iter().map(&f).collect::<Vec<_>>().join(", "));
        self.parts().map(part).collect::<Vec<_>>().join(", ")
    }

    /// The bytes that the list owns. `f` gives the bytes of a value outside of the list.
    pub(crate) fn bytes(&self) -> usize {
        match self {
            GapList::One(_) => 0,
            GapList::Parts(p) => {
                let block = crate::layout::meter::BLOCK;
                block + p.iter().map(|(_, v)| std::mem::size_of::<(Times, Rc<[T]>)>() + block + std::mem::size_of_val(&**v)).sum::<usize>()
            }
        }
    }
}

impl<T: FromSv> FromSv for GapList<T> {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<GapList<T>> {
        let Sv::GapList(parts) = sv else { return T::from_sv(sv, ctx).map(GapList::One) };
        let part = |(times, values): &(Times, Vec<Sv>)| Some((*times, values.iter().map(|v| T::from_sv(v, ctx)).collect::<Option<Rc<[T]>>>()?));
        parts.iter().map(part).collect::<Option<Rc<_>>>().map(GapList::Parts)
    }
}

super::keywords!(RuleBreak {
    None = "none", Normal = "normal", Intersection = "intersection",
});

super::keywords!(RuleItems {
    Normal = "normal", All = "all", Around = "around", Between = "between",
});

super::keywords!(RuleOverlap {
    RowOverColumn = "row-over-column", ColumnOverRow = "column-over-row",
});

/// The distance between an end of a rule and the end of its gap, or the other gap that it meets. `None` is `overlap-join`.
#[derive(Clone, Debug, PartialEq)]
pub struct RuleInset(pub Option<LP>);

impl FromSv for RuleInset {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<RuleInset> {
        Some(RuleInset(match sv {
            Sv::Len(l) => Some(l.to_lp(ctx)),
            Sv::Kw(_) => None,
            _ => return None,
        }))
    }
}

/// The rules of the gaps between the columns, or between the rows.
#[derive(Clone, Debug, PartialEq)]
pub struct AxisRules {
    pub width: GapList<f32>,
    pub style: GapList<BorderStyle>,
    pub color: GapList<CssColor>,
    pub breaks: RuleBreak,
    pub items: RuleItems,
    pub cap_start: RuleInset,
    pub cap_end: RuleInset,
    pub junction_start: RuleInset,
    pub junction_end: RuleInset,
}

impl AxisRules {
    /// True if a rule shows.
    pub fn shows(&self) -> bool {
        self.style.iter().any(|s| s.is_visible()) && self.width.iter().any(|w| *w > 0.0)
    }

    pub(crate) fn insets(&self) -> [&RuleInset; 4] {
        [&self.cap_start, &self.cap_end, &self.junction_start, &self.junction_end]
    }
}

/// The group of the rules. `RarerStyle` shares it.
#[derive(Clone, Debug, PartialEq)]
pub struct GapRules {
    pub column: AxisRules,
    pub row: AxisRules,
    pub overlap: RuleOverlap,
}

impl Default for GapRules {
    fn default() -> GapRules {
        let zero = RuleInset(Some(LP::ZERO));
        let axis = AxisRules {
            width: GapList::One(3.0),
            style: GapList::One(BorderStyle::None),
            color: GapList::One(CssColor::Current),
            breaks: RuleBreak::Normal,
            items: RuleItems::Normal,
            cap_start: zero.clone(),
            cap_end: zero.clone(),
            junction_start: zero.clone(),
            junction_end: zero,
        };
        GapRules { column: axis.clone(), row: axis, overlap: RuleOverlap::RowOverColumn }
    }
}

impl GapRules {
    pub fn shows(&self) -> bool {
        self.column.shows() || self.row.shows()
    }

    /// Gives each width of a rule a new value.
    pub(crate) fn map_widths(&mut self, f: impl Fn(f32) -> f32) {
        for axis in [&mut self.column, &mut self.row] {
            axis.width = axis.width.map(|w| f(*w));
        }
    }

    /// Multiplies each length by `f`.
    pub(crate) fn scale(&mut self, f: f32) {
        self.map_widths(|w| w * f);
        for axis in [&mut self.column, &mut self.row] {
            for inset in [&mut axis.cap_start, &mut axis.cap_end, &mut axis.junction_start, &mut axis.junction_end] {
                if let Some(l) = &mut inset.0 {
                    *l = l.scaled(f);
                }
            }
        }
    }

    /// The bytes that the lists own.
    pub(crate) fn bytes(&self) -> usize {
        let axis = |a: &AxisRules| a.width.bytes() + a.style.bytes() + a.color.bytes() + a.insets().iter().filter_map(|i| i.0.as_ref()).map(LP::bytes).sum::<usize>();
        axis(&self.column) + axis(&self.row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_gap_has_its_value() {
        let part = |t, v: &[u32]| (t, Rc::from(v));
        let of = |list: &GapList<u32>, n: usize| list.values(n).into_iter().copied().collect::<Vec<_>>();
        assert_eq!(of(&GapList::One(7), 2), [7, 7]);
        let plain = GapList::Parts(Rc::from([part(Times::Once, &[1]), part(Times::Count(2), &[2, 3])]));
        assert_eq!(of(&plain, 7), [1, 2, 3, 2, 3, 1, 2]);
        let auto = GapList::Parts(Rc::from([part(Times::Once, &[1]), part(Times::Auto, &[2, 3]), part(Times::Count(2), &[9]), part(Times::Once, &[8])]));
        assert_eq!(of(&auto, 7), [1, 2, 3, 2, 9, 9, 8]);
        assert_eq!(of(&auto, 4), [1, 9, 9, 8]);
        assert_eq!(of(&auto, 3), [1, 9, 8]);
        assert_eq!(of(&auto, 1), [1]);
        assert_eq!(of(&plain, 0), []);
        let half = |a: &u32, b: &u32| Some((a + b) / 2);
        assert_eq!(of(&GapList::One(4).mix(&plain, half).unwrap(), 5), [2, 3, 3, 3, 3]);
        assert!(auto.mix(&plain, half).is_none());
        let other = GapList::Parts(Rc::from([part(Times::Once, &[3]), part(Times::Auto, &[4]), part(Times::Count(3), &[1])]));
        assert_eq!(of(&auto.mix(&other, half).unwrap(), 6), [2, 3, 3, 5, 5, 4]);
    }
}
