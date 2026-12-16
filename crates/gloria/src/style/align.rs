//! The values of the alignment properties (CSS Box Alignment 3): `justify-content`, `align-content`, `justify-items`,
//! `align-items`, `justify-self`, and `align-self`.

use super::{Direction, FromSv};
use crate::css::properties::Sv;
use crate::css::values::{parse_ident, Ctx, PR};
use cssparser::Parser;

/// The place that an alignment names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignKind {
    Auto,
    Normal,
    Stretch,
    Start,
    End,
    /// `flex-start` and `flex-end`: the sides of the flex axis. In another container, `start` and `end`.
    FlowStart,
    FlowEnd,
    SelfStart,
    SelfEnd,
    Left,
    Right,
    Center,
    Baseline,
    LastBaseline,
    AnchorCenter,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

/// The value of an alignment property.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Alignment {
    pub kind: AlignKind,
    /// `Some(true)` is `safe`: content that overflows goes to the start. `Some(false)` is `unsafe`.
    pub safe: Option<bool>,
    /// `legacy` of `justify-items`.
    pub legacy: bool,
}

/// The property of an alignment: each has another set of keywords.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignUse {
    /// `align-content`, or `justify-content` if `inline` is true.
    Content { inline: bool },
    Items { inline: bool },
    Own { inline: bool },
}

impl Alignment {
    pub const AUTO: Alignment = Alignment::new(AlignKind::Auto);
    pub const NORMAL: Alignment = Alignment::new(AlignKind::Normal);

    pub const fn new(kind: AlignKind) -> Alignment {
        Alignment { kind, safe: None, legacy: false }
    }

    /// The alignment of an item: `auto` is the value of the container.
    pub fn or_items(self, items: Alignment) -> Alignment {
        if self.kind == AlignKind::Auto { items } else { self }
    }

    pub(crate) fn parse(of: AlignUse, input: &mut Parser) -> PR<Alignment> {
        use AlignKind as K;
        let word = |i: &mut Parser, ok: &dyn Fn(&str) -> bool| i.try_parse(|i| parse_ident(i).and_then(|s| if ok(&s) { Ok(s) } else { Err(()) }));
        let (content, inline) = match of {
            AlignUse::Content { inline } => (true, inline),
            AlignUse::Items { inline } | AlignUse::Own { inline } => (false, inline),
        };
        let side = |s: &str| {
            Some(match s {
                "start" => K::Start,
                "end" => K::End,
                "center" => K::Center,
                "flex-start" | "flow-start" => K::FlowStart,
                "flex-end" | "flow-end" => K::FlowEnd,
                "left" if inline => K::Left,
                "right" if inline => K::Right,
                "self-start" if !content => K::SelfStart,
                "self-end" if !content => K::SelfEnd,
                "anchor-center" if matches!(of, AlignUse::Own { .. }) => K::AnchorCenter,
                _ => return None,
            })
        };
        let first = parse_ident(input)?;
        let one = |kind| Ok(Alignment::new(kind));
        match first.as_str() {
            "auto" if matches!(of, AlignUse::Own { .. }) => one(K::Auto),
            "normal" => one(K::Normal),
            "stretch" => one(K::Stretch),
            "space-between" if content => one(K::SpaceBetween),
            "space-around" if content => one(K::SpaceAround),
            "space-evenly" if content => one(K::SpaceEvenly),
            "baseline" if !(content && inline) => one(K::Baseline),
            // Chrome accepts no `last baseline` for the tracks and the lines.
            "first" | "last" if !content || (!inline && first == "first") => {
                word(input, &|s| s == "baseline")?;
                one(if first == "first" { K::Baseline } else { K::LastBaseline })
            }
            "safe" | "unsafe" => {
                let kind = side(&word(input, &|s| side(s).is_some())?).ok_or(())?;
                Ok(Alignment { kind, safe: Some(first == "safe"), legacy: false })
            }
            // `legacy` and a side, in each order.
            "legacy" if of == (AlignUse::Items { inline: true }) => {
                let kind = word(input, &|s| matches!(s, "left" | "right" | "center")).ok().and_then(|s| side(&s));
                Ok(Alignment { kind: kind.unwrap_or(K::Normal), safe: None, legacy: kind.is_some() })
            }
            s => {
                let kind = side(s).ok_or(())?;
                let legacy = of == (AlignUse::Items { inline: true }) && matches!(kind, K::Left | K::Right | K::Center) && word(input, &|s| s == "legacy").is_ok();
                Ok(Alignment { kind, safe: None, legacy })
            }
        }
    }

    pub fn text(self) -> String {
        use AlignKind as K;
        let word = match self.kind {
            K::Auto => "auto",
            K::Normal => "normal",
            K::Stretch => "stretch",
            K::Start => "start",
            K::End => "end",
            // The names of the computed value in Chrome.
            K::FlowStart => "flow-start",
            K::FlowEnd => "flow-end",
            K::SelfStart => "self-start",
            K::SelfEnd => "self-end",
            K::Left => "left",
            K::Right => "right",
            K::Center => "center",
            K::Baseline => "baseline",
            K::LastBaseline => "last baseline",
            K::AnchorCenter => "anchor-center",
            K::SpaceBetween => "space-between",
            K::SpaceAround => "space-around",
            K::SpaceEvenly => "space-evenly",
        };
        let before = match (self.safe, self.legacy) {
            (Some(true), _) => "safe ",
            (Some(false), _) => "unsafe ",
            (None, true) => "legacy ",
            (None, false) => "",
        };
        format!("{before}{word}")
    }

    /// The alignment on an axis that goes in the other direction.
    pub(super) fn flipped(self) -> Alignment {
        use AlignKind as K;
        let kind = match self.kind {
            K::FlowStart => K::FlowEnd,
            K::FlowEnd => K::FlowStart,
            K::Start => K::End,
            K::End => K::Start,
            K::SelfStart => K::SelfEnd,
            K::SelfEnd => K::SelfStart,
            K::Left => K::Right,
            K::Right => K::Left,
            other => other,
        };
        Alignment { kind, ..self }
    }

    /// The alignment of `justify-self` as a value of `align-self`.
    pub(super) fn to_block_axis(self, direction: Direction) -> Alignment {
        let kind = match self.kind {
            AlignKind::Left | AlignKind::Right => {
                if (self.kind == AlignKind::Left) == (direction == Direction::Ltr) { AlignKind::Start } else { AlignKind::End }
            }
            other => other,
        };
        Alignment { kind, ..self }
    }

    /// The used value for a thing with this free space: `safe` is `start` if the thing overflows.
    pub(crate) fn used(self, free: f32) -> AlignKind {
        if self.safe == Some(true) && free < 0.0 { AlignKind::Start } else { self.kind }
    }
}

impl FromSv for Alignment {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<Alignment> {
        match sv {
            Sv::Align(a) => Some(*a),
            _ => None,
        }
    }
}
