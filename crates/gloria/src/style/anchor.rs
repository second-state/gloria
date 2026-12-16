//! The properties of CSS Anchor Positioning. The layout of a box that uses them is in `crate::layout::anchor`.

use super::FromSv;
use crate::css::properties::Sv;
use crate::css::math::AnchorFn;
use crate::css::values::{Ctx, PR};
use crate::dom::NodeId;
use crate::style::{AlignItems, AlignSelf, ComputedStyle, Direction, JustifySelf, Size};
use crate::writing::{physical_side, Mode};
use cssparser::{Parser, Token};
use std::rc::Rc;

/// The properties that name anchors and that place a box beside an anchor. Few elements have them, so a style
/// shares the group with the initial values.
#[derive(Clone, Debug, PartialEq)]
pub struct AnchorStyle {
    /// `anchor-name`. An empty list is `none`.
    pub names: AnchorNames,
    pub scope: AnchorScope,
    /// `position-anchor`.
    pub anchor: PositionAnchor,
    pub area: PositionArea,
    /// `position-try-fallbacks`. An empty list is `none`.
    pub tries: TryList,
    pub order: TryOrder,
    pub visibility: PositionVisibility,
    /// Not a property: the tree of the element, and its shadow tree if it is a host. An anchor and a box find each
    /// other only in one tree.
    pub trees: [Option<NodeId>; 2],
    /// Not a property: the style of the element with the `@position-try` rule of each item of `tries`. `None`: the
    /// item has no name, or no rule has the name.
    pub styles: Rc<[Option<Rc<ComputedStyle>>]>,
}

impl AnchorStyle {
    pub(super) fn initial() -> AnchorStyle {
        AnchorStyle {
            names: AnchorNames(Rc::from([])),
            scope: AnchorScope::None,
            anchor: PositionAnchor::Normal,
            area: PositionArea::NONE,
            tries: TryList(Rc::from([])),
            order: TryOrder::Normal,
            visibility: PositionVisibility { anchor: true, overflow: false },
            trees: [None; 2],
            styles: Rc::from([]),
        }
    }

    /// The bytes of the lists of the group (`ComputedStyle::list_bytes`).
    pub(super) fn list_bytes(&self) -> usize {
        let names = |l: &Rc<[Rc<str>]>| super::part(l, l.iter().map(|n| std::mem::size_of::<Rc<str>>() + n.len()).sum());
        names(&self.names.0)
            + if let AnchorScope::Names(l) = &self.scope { names(l) } else { 0 }
            + super::part(&self.tries.0, std::mem::size_of_val(&*self.tries.0))
            + super::part(&self.styles, self.styles.iter().map(|s| 16 + s.as_ref().map_or(0, |_| crate::layout::meter::STYLE)).sum())
    }
}

/// The largest number of items of `position-try-fallbacks` that a box tries. The others have no effect.
pub const MAX_TRIES: usize = 64;

impl ComputedStyle {
    /// True if one of the properties of this module has another value than its initial value.
    pub(crate) fn has_anchor_properties(&self) -> bool {
        super::INITIAL.with(|initial| !Rc::ptr_eq(&self.anchor.0, &initial.anchor.0))
    }

    /// The lengths that can have an anchor function: the insets, the margins, and the sizes. The number is the side of
    /// the box (top, right, bottom, left), or the axis (4 is the width, and 5 is the height).
    fn anchor_lengths(&mut self) -> [(&mut Size, usize); 14] {
        [
            (&mut self.top, 0),
            (&mut self.right, 1),
            (&mut self.bottom, 2),
            (&mut self.left, 3),
            (&mut self.margin_top, 4),
            (&mut self.margin_right, 5),
            (&mut self.margin_bottom, 6),
            (&mut self.margin_left, 7),
            (&mut self.width, 8),
            (&mut self.height, 9),
            (&mut self.min_width, 10),
            (&mut self.min_height, 11),
            (&mut self.max_width, 12),
            (&mut self.max_height, 13),
        ]
    }

    pub(crate) fn has_anchor_lengths(&self) -> bool {
        let has = |s: &Size| matches!(s, Size::Lp(lp) if lp.has_anchor());
        [
            &self.top, &self.right, &self.bottom, &self.left, &self.margin_top, &self.margin_right, &self.margin_bottom, &self.margin_left,
            &self.width, &self.height, &self.min_width, &self.min_height, &self.max_width, &self.max_height,
        ]
        .into_iter()
        .any(has)
    }

    /// Puts a length in the place of each anchor function. `find` gets the place of the property, and it gives the length
    /// of the function in pixels. A property without a length has its initial value.
    pub(crate) fn place_anchors(&mut self, find: &mut dyn FnMut(AnchorPlace, &AnchorFn) -> Option<f32>) {
        if !self.has_anchor_lengths() {
            return;
        }
        for (size, i) in self.anchor_lengths() {
            let Size::Lp(lp) = &*size else { continue };
            if !lp.has_anchor() {
                continue;
            }
            let place = match i {
                0..4 => AnchorPlace::Inset(i),
                4..8 => AnchorPlace::Axis(i % 2),
                _ => AnchorPlace::Axis(1 - i % 2),
            };
            *size = match (lp.place_anchors(&mut |f| find(place, f)), i) {
                (Some(lp), _) => Size::Lp(lp),
                (None, 4..8) => Size::ZERO,
                (None, _) => Size::Auto,
            };
        }
    }
}

/// The property that has an anchor function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnchorPlace {
    /// The inset of a side: top, right, bottom, left.
    Inset(usize),
    /// A margin or a size. The number 0 is the vertical axis and 1 is the horizontal axis.
    Axis(usize),
}

/// A specified value of one of the properties. The computed value is the same, except for `position-area`.
#[derive(Clone, Debug, PartialEq)]
pub enum AnchorValue {
    Names(AnchorNames),
    Scope(AnchorScope),
    Anchor(PositionAnchor),
    Area(PositionArea),
    Tries(TryList),
    Order(TryOrder),
    Visibility(PositionVisibility),
}

/// The syntax of one of the properties.
#[derive(Clone, Copy, Debug)]
pub enum AnchorSyn {
    Names,
    Scope,
    Anchor,
    Area,
    Tries,
    Order,
    Visibility,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AnchorNames(pub Rc<[Rc<str>]>);

#[derive(Clone, Debug, PartialEq)]
pub enum AnchorScope {
    None,
    All,
    Names(Rc<[Rc<str>]>),
}

impl AnchorScope {
    fn has(&self, name: &str) -> bool {
        match self {
            AnchorScope::None => false,
            AnchorScope::All => true,
            AnchorScope::Names(l) => l.iter().any(|n| **n == *name),
        }
    }
}

/// The elements with `anchor-scope` around an element, and the element itself. The list is in the inherited group of
/// the style. The nearest element comes first.
#[derive(Debug)]
pub struct ScopeLink {
    scope: AnchorScope,
    node: NodeId,
    up: Option<Rc<ScopeLink>>,
    depth: u16,
}

/// The largest number of elements with `anchor-scope` around an element. A deeper one has no effect.
const MAX_SCOPES: u16 = 64;

impl ScopeLink {
    pub(crate) fn push(up: &Option<Rc<ScopeLink>>, scope: &AnchorScope, node: NodeId) -> Option<Rc<ScopeLink>> {
        let depth = up.as_ref().map_or(0, |u| u.depth) + 1;
        if depth > MAX_SCOPES {
            return up.clone();
        }
        Some(Rc::new(ScopeLink { scope: scope.clone(), node, up: up.clone(), depth }))
    }

    /// The number of elements in the list.
    pub(crate) fn len(&self) -> usize {
        usize::from(self.depth)
    }

    /// The element that limits the name.
    pub(crate) fn of(list: &Option<Rc<ScopeLink>>, name: &str) -> Option<NodeId> {
        let mut at = list.as_deref();
        while let Some(link) = at {
            if link.scope.has(name) {
                return Some(link.node);
            }
            at = link.up.as_deref();
        }
        None
    }
}

impl PartialEq for ScopeLink {
    fn eq(&self, other: &ScopeLink) -> bool {
        let same = match (&self.up, &other.up) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b) || a == b,
            (None, None) => true,
            _ => false,
        };
        self.node == other.node && self.scope == other.scope && same
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PositionAnchor {
    /// `auto` for a box with a `position-area`, and `none` for another box.
    Normal,
    /// The implicit anchor: the element that opened a popover.
    Auto,
    None,
    Name(Rc<str>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TryOrder {
    Normal,
    MostWidth,
    MostHeight,
    MostBlockSize,
    MostInlineSize,
}

impl TryOrder {
    const ALL: [(TryOrder, &'static str); 5] = [
        (TryOrder::Normal, "normal"),
        (TryOrder::MostWidth, "most-width"),
        (TryOrder::MostHeight, "most-height"),
        (TryOrder::MostBlockSize, "most-block-size"),
        (TryOrder::MostInlineSize, "most-inline-size"),
    ];

    /// The physical axis whose size selects the order: 0 is the width, and 1 is the height.
    pub fn axis(self, mode: Mode) -> Option<usize> {
        match self {
            TryOrder::Normal => None,
            TryOrder::MostWidth => Some(0),
            TryOrder::MostHeight => Some(1),
            TryOrder::MostBlockSize => Some(usize::from(!mode.is_vertical())),
            TryOrder::MostInlineSize => Some(usize::from(mode.is_vertical())),
        }
    }
}

/// `position-visibility`. `always` is a value without the two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PositionVisibility {
    /// `anchor-visible`: the box does not show if a scroll container clips its anchor fully.
    pub anchor: bool,
    /// `no-overflow`: the box does not show if it has no room.
    pub overflow: bool,
}

/// The base of a word of `position-area`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// `center` and `span-all`: the other word gives the axis.
    Any,
    /// `left`, `x-start`, `self-x-start`.
    X,
    LogicalX,
    SelfX,
    /// `top`, `y-start`, `self-y-start`.
    Y,
    LogicalY,
    SelfY,
    Block,
    SelfBlock,
    Inline,
    SelfInline,
    /// `start` and `self-start`: the place in the value gives the axis.
    Flow,
    SelfFlow,
}

/// The part of the three tracks of an axis: before, at, and after the anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tracks {
    Start,
    Center,
    End,
    SpanStart,
    SpanEnd,
    SpanAll,
}

impl Tracks {
    fn flipped(self) -> Tracks {
        match self {
            Tracks::Start => Tracks::End,
            Tracks::End => Tracks::Start,
            Tracks::SpanStart => Tracks::SpanEnd,
            Tracks::SpanEnd => Tracks::SpanStart,
            other => other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AreaWord {
    pub family: Family,
    pub tracks: Tracks,
}

const CENTER: AreaWord = AreaWord { family: Family::Any, tracks: Tracks::Center };
const SPAN_ALL: AreaWord = AreaWord { family: Family::Any, tracks: Tracks::SpanAll };

/// The group of families that can be in one value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Any,
    /// The first word is on the horizontal axis.
    Physical,
    /// The first word is on the block axis.
    Logical,
    SelfLogical,
    Flow,
    SelfFlow,
}

impl AreaWord {
    fn parse(text: &str) -> Option<AreaWord> {
        use {Family as F, Tracks as T};
        let word = |family, tracks| Some(AreaWord { family, tracks });
        match text {
            "center" => return Some(CENTER),
            "span-all" => return Some(SPAN_ALL),
            _ => {}
        }
        let (span, text) = text.strip_prefix("span-").map_or((false, text), |t| (true, t));
        let of = |end: bool| match (span, end) {
            (false, false) => T::Start,
            (false, true) => T::End,
            (true, false) => T::SpanStart,
            (true, true) => T::SpanEnd,
        };
        match text {
            "left" => return word(F::X, of(false)),
            "right" => return word(F::X, of(true)),
            "top" => return word(F::Y, of(false)),
            "bottom" => return word(F::Y, of(true)),
            _ => {}
        }
        let (own, text) = text.strip_prefix("self-").map_or((false, text), |t| (true, t));
        let (axis, side) = text.rsplit_once('-').unwrap_or(("", text));
        let end = match side {
            "start" => false,
            "end" => true,
            _ => return None,
        };
        let family = match (axis, own) {
            ("", false) => F::Flow,
            ("", true) => F::SelfFlow,
            ("x", false) => F::LogicalX,
            ("x", true) => F::SelfX,
            ("y", false) => F::LogicalY,
            ("y", true) => F::SelfY,
            ("block", false) => F::Block,
            ("block", true) => F::SelfBlock,
            ("inline", false) => F::Inline,
            ("inline", true) => F::SelfInline,
            _ => return None,
        };
        word(family, of(end))
    }

    fn text(self) -> String {
        use {Family as F, Tracks as T};
        let (span, end) = match self.tracks {
            T::Center => return "center".to_string(),
            T::SpanAll => return "span-all".to_string(),
            T::Start => ("", false),
            T::End => ("", true),
            T::SpanStart => ("span-", false),
            T::SpanEnd => ("span-", true),
        };
        let name = match (self.family, end) {
            (F::X, false) => return format!("{span}left"),
            (F::X, true) => return format!("{span}right"),
            (F::Y, false) => return format!("{span}top"),
            (F::Y, true) => return format!("{span}bottom"),
            (F::LogicalX, _) => "x-",
            (F::SelfX, _) => "self-x-",
            (F::LogicalY, _) => "y-",
            (F::SelfY, _) => "self-y-",
            (F::Block, _) => "block-",
            (F::SelfBlock, _) => "self-block-",
            (F::Inline, _) => "inline-",
            (F::SelfInline, _) => "self-inline-",
            (F::SelfFlow, _) => "self-",
            (F::Flow | F::Any, _) => "",
        };
        format!("{span}{name}{}", if end { "end" } else { "start" })
    }

    fn group(self) -> Group {
        use Family as F;
        match self.family {
            F::Any => Group::Any,
            F::X | F::LogicalX | F::SelfX | F::Y | F::LogicalY | F::SelfY => Group::Physical,
            F::Block | F::Inline => Group::Logical,
            F::SelfBlock | F::SelfInline => Group::SelfLogical,
            F::Flow => Group::Flow,
            F::SelfFlow => Group::SelfFlow,
        }
    }

    /// True for a word on the second axis of its group.
    fn second(self) -> bool {
        matches!(self.family, Family::Y | Family::LogicalY | Family::SelfY | Family::Inline | Family::SelfInline)
    }

    fn is_self(self) -> bool {
        matches!(self.family, Family::SelfX | Family::SelfY | Family::SelfBlock | Family::SelfInline | Family::SelfFlow)
    }
}

/// `position-area`. The two words are in the order of their axes: the horizontal axis and the vertical axis, or the
/// block axis and the inline axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PositionArea(pub Option<[AreaWord; 2]>);

/// The writing mode and the direction of a containing block, and of the box in it.
#[derive(Clone, Copy)]
pub struct Flows {
    pub outer: (Mode, Direction),
    pub own: (Mode, Direction),
}

/// True if the start of the physical axis (0 is horizontal) is at its left or top side.
pub fn starts_low(axis: usize, (mode, direction): (Mode, Direction)) -> bool {
    // The block start and the inline start: one of the two is on the axis.
    [0, 3].into_iter().map(|side| physical_side(mode, direction, side)).any(|side| side == if axis == 0 { 3 } else { 0 })
}

/// The physical axis of the block axis.
fn block_axis((mode, _): (Mode, Direction)) -> usize {
    usize::from(!mode.is_vertical())
}

impl PositionArea {
    pub const NONE: PositionArea = PositionArea(None);

    pub fn is_none(&self) -> bool {
        self.0.is_none()
    }

    fn parse(input: &mut Parser) -> PR<PositionArea> {
        let word = |i: &mut Parser| i.expect_ident().map_err(|_| ()).and_then(|s| AreaWord::parse(&s.to_ascii_lowercase()).ok_or(()));
        let a = input.try_parse(word)?;
        let Ok(b) = input.try_parse(word) else {
            let pair = match a.group() {
                Group::Any | Group::Flow | Group::SelfFlow => [a, a],
                _ if a.second() => [SPAN_ALL, a],
                _ => [a, SPAN_ALL],
            };
            return Ok(PositionArea(Some(pair)));
        };
        let group = if a.group() == Group::Any { b.group() } else { a.group() };
        if [a, b].iter().any(|w| ![group, Group::Any].contains(&w.group())) {
            return Err(());
        }
        let pair = if matches!(group, Group::Any | Group::Flow | Group::SelfFlow) {
            [a, b]
        } else if a.group() != Group::Any && b.group() != Group::Any {
            match (a.second(), b.second()) {
                (false, true) => [a, b],
                (true, false) => [b, a],
                _ => return Err(()),
            }
        } else {
            // The word without an axis is on the axis that the other word does not have.
            let (known, other) = if a.group() == Group::Any { (b, a) } else { (a, b) };
            if known.second() { [other, known] } else { [known, other] }
        };
        Ok(PositionArea(Some(pair)))
    }

    fn group(&self) -> Group {
        self.0.map_or(Group::Any, |[a, b]| if a.group() == Group::Any { b.group() } else { a.group() })
    }

    pub fn text(&self) -> String {
        let Some([a, b]) = self.0 else { return "none".to_string() };
        match self.group() {
            Group::Physical | Group::Logical | Group::SelfLogical if b == SPAN_ALL => a.text(),
            Group::Physical | Group::Logical | Group::SelfLogical if a == SPAN_ALL => b.text(),
            _ if a == b => a.text(),
            _ => format!("{} {}", a.text(), b.text()),
        }
    }

    /// The computed value: `block-start inline-end` is `start end`.
    fn computed(self) -> PositionArea {
        let family = match self.group() {
            Group::Logical => Family::Flow,
            Group::SelfLogical => Family::SelfFlow,
            _ => return self,
        };
        PositionArea(self.0.map(|pair| {
            if pair.contains(&SPAN_ALL) {
                return pair;
            }
            pair.map(|w| if w.family == Family::Any { w } else { AreaWord { family, ..w } })
        }))
    }

    /// The physical axis of the first word.
    fn first_axis(&self, flows: Flows) -> usize {
        match self.group() {
            Group::Physical => 0,
            Group::SelfLogical | Group::SelfFlow => block_axis(flows.own),
            _ => block_axis(flows.outer),
        }
    }

    /// The lines of the area on the horizontal axis and on the vertical axis. The lines 0 and 3 are the sides of the
    /// containing block, and the lines 1 and 2 are the sides of the anchor.
    pub fn lines(&self, flows: Flows) -> Option<[(usize, usize); 2]> {
        let pair = self.0?;
        let first = self.first_axis(flows);
        let mut out = [(0, 3); 2];
        for (i, w) in pair.into_iter().enumerate() {
            let axis = if i == 0 { first } else { 1 - first };
            let low = match w.family {
                Family::X | Family::Y | Family::Any => true,
                _ if w.is_self() => starts_low(axis, flows.own),
                _ => starts_low(axis, flows.outer),
            };
            out[axis] = match if low { w.tracks } else { w.tracks.flipped() } {
                Tracks::Start => (0, 1),
                Tracks::Center => (1, 2),
                Tracks::End => (2, 3),
                Tracks::SpanStart => (0, 2),
                Tracks::SpanEnd => (1, 3),
                Tracks::SpanAll => (0, 3),
            };
        }
        Some(out)
    }

    /// The area after a mirror of the physical axis.
    fn flipped(self, axis: usize, flows: Flows) -> PositionArea {
        let at = if self.first_axis(flows) == axis { 0 } else { 1 };
        PositionArea(self.0.map(|mut pair| {
            pair[at].tracks = pair[at].tracks.flipped();
            pair
        }))
    }

    /// The area after the exchange of the block axis and the inline axis.
    fn swapped(self, flows: Flows) -> PositionArea {
        let physical = self.group() == Group::Physical;
        let mirror = starts_low(0, flows.own) != starts_low(1, flows.own);
        PositionArea(self.0.map(|[a, b]| {
            let turn = |w: AreaWord| {
                let family = match w.family {
                    Family::X => Family::Y,
                    Family::Y => Family::X,
                    Family::LogicalX => Family::LogicalY,
                    Family::LogicalY => Family::LogicalX,
                    Family::SelfX => Family::SelfY,
                    Family::SelfY => Family::SelfX,
                    Family::Block => Family::Inline,
                    Family::Inline => Family::Block,
                    Family::SelfBlock => Family::SelfInline,
                    Family::SelfInline => Family::SelfBlock,
                    other => other,
                };
                let mirror = physical && mirror && matches!(w.family, Family::X | Family::Y);
                AreaWord { family, tracks: if mirror { w.tracks.flipped() } else { w.tracks } }
            };
            [turn(b), turn(a)]
        }))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tactic {
    FlipBlock,
    FlipInline,
    FlipStart,
    FlipX,
    FlipY,
}

impl Tactic {
    const ALL: [(Tactic, &'static str); 5] = [
        (Tactic::FlipBlock, "flip-block"),
        (Tactic::FlipInline, "flip-inline"),
        (Tactic::FlipStart, "flip-start"),
        (Tactic::FlipX, "flip-x"),
        (Tactic::FlipY, "flip-y"),
    ];
}

/// One item of `position-try-fallbacks`.
#[derive(Clone, Debug, PartialEq)]
pub enum TryItem {
    /// The name of an `@position-try` rule, then the tactics.
    Rule(Option<Rc<str>>, [Option<Tactic>; 5]),
    Area(PositionArea),
}

#[derive(Clone, Debug, PartialEq)]
pub struct TryList(pub Rc<[TryItem]>);

impl TryItem {
    fn parse(input: &mut Parser) -> PR<TryItem> {
        if let Ok(area) = input.try_parse(PositionArea::parse) {
            return Ok(TryItem::Area(area));
        }
        let (mut name, mut tactics, mut count) = (None, [None; 5], 0);
        while let Ok(word) = input.try_parse(|i| i.expect_ident_cloned()) {
            if word.starts_with("--") {
                if name.is_some() {
                    return Err(());
                }
                name = Some(Rc::from(&*word));
                continue;
            }
            let word = word.to_ascii_lowercase();
            let tactic = Tactic::ALL.iter().find(|t| t.1 == word).ok_or(())?.0;
            if tactics.contains(&Some(tactic)) {
                return Err(());
            }
            tactics[count] = Some(tactic);
            count += 1;
        }
        if name.is_none() && count == 0 { Err(()) } else { Ok(TryItem::Rule(name, tactics)) }
    }

    fn text(&self) -> String {
        match self {
            TryItem::Area(area) => area.text(),
            TryItem::Rule(name, tactics) => {
                let tactics = tactics.iter().flatten().map(|t| Tactic::ALL.iter().find(|a| a.0 == *t).map_or("", |a| a.1).to_string());
                name.iter().map(|n| name_text(n)).chain(tactics).collect::<Vec<_>>().join(" ")
            }
        }
    }
}

/// Where each physical side of a box was before the tactics: the sides are top, right, bottom, left.
pub type Sides = [usize; 4];

/// The style of the box after the tactics, and the side that each side of the box was before them. `style` has the
/// physical properties.
pub fn apply_tactics(style: &mut ComputedStyle, tactics: &[Option<Tactic>; 5], flows: Flows) -> Sides {
    let mut from: Sides = [0, 1, 2, 3];
    for tactic in tactics.iter().flatten() {
        let axis = match tactic {
            Tactic::FlipBlock => Some(block_axis(flows.own)),
            Tactic::FlipInline => Some(1 - block_axis(flows.own)),
            Tactic::FlipX => Some(0),
            Tactic::FlipY => Some(1),
            Tactic::FlipStart => None,
        };
        // The side that each side gets.
        let step: Sides = match axis {
            Some(0) => [0, 3, 2, 1],
            Some(_) => [2, 1, 0, 3],
            None => {
                let side = |i| physical_side(flows.own.0, flows.own.1, i);
                let mut step = [0; 4];
                for (a, b) in [(0, 3), (2, 1)] {
                    (step[side(a)], step[side(b)]) = (side(b), side(a));
                }
                step
            }
        };
        let s = &mut *style;
        let inset = [s.top.clone(), s.right.clone(), s.bottom.clone(), s.left.clone()];
        [s.top, s.right, s.bottom, s.left] = step.map(|i| inset[i].clone());
        let margin = [s.margin_top.clone(), s.margin_right.clone(), s.margin_bottom.clone(), s.margin_left.clone()];
        [s.margin_top, s.margin_right, s.margin_bottom, s.margin_left] = step.map(|i| margin[i].clone());
        from = step.map(|i| from[i]);
        let (align, justify) = (s.align_self, s.justify_self);
        let Some(axis) = axis else {
            std::mem::swap(&mut s.width, &mut s.height);
            std::mem::swap(&mut s.min_width, &mut s.min_height);
            std::mem::swap(&mut s.max_width, &mut s.max_height);
            s.rare.align_self = justify.to_align(flows.outer.1);
            s.rare.justify_self = align.to_justify();
            if !s.anchor.area.is_none() {
                s.anchor.area = s.anchor.area.swapped(flows);
            }
            continue;
        };
        if axis == block_axis(flows.outer) {
            if align.flipped() != align {
                s.rare.align_self = align.flipped();
            }
        } else if justify.flipped() != justify {
            s.rare.justify_self = justify.flipped();
        }
        if !s.anchor.area.is_none() {
            s.anchor.area = s.anchor.area.flipped(axis, flows);
        }
    }
    from
}

impl AlignSelf {
    /// The alignment of an item of a flex container or of a grid. `items` is the `align-items` of the container. The
    /// result is never `AlignItems::Normal`.
    pub fn item(self, items: AlignItems) -> AlignItems {
        use AlignSelf as A;
        match self {
            A::Auto if items != AlignItems::Normal => items,
            A::Auto | A::Normal | A::Stretch => AlignItems::Stretch,
            A::FlexStart | A::Start | A::SelfStart => AlignItems::FlexStart,
            A::FlexEnd | A::End | A::SelfEnd => AlignItems::FlexEnd,
            A::Center | A::AnchorCenter => AlignItems::Center,
            A::Baseline => AlignItems::Baseline,
        }
    }

    fn flipped(self) -> AlignSelf {
        use AlignSelf as A;
        match self {
            A::FlexStart => A::FlexEnd,
            A::FlexEnd => A::FlexStart,
            A::Start => A::End,
            A::End => A::Start,
            A::SelfStart => A::SelfEnd,
            A::SelfEnd => A::SelfStart,
            other => other,
        }
    }

    fn to_justify(self) -> JustifySelf {
        use {AlignSelf as A, JustifySelf as J};
        match self {
            A::Auto => J::Auto,
            A::Normal => J::Normal,
            A::Stretch => J::Stretch,
            A::FlexStart => J::FlexStart,
            A::FlexEnd => J::FlexEnd,
            A::Start => J::Start,
            A::End => J::End,
            A::SelfStart => J::SelfStart,
            A::SelfEnd => J::SelfEnd,
            A::Center => J::Center,
            A::Baseline => J::Baseline,
            A::AnchorCenter => J::AnchorCenter,
        }
    }
}

impl JustifySelf {
    fn flipped(self) -> JustifySelf {
        use JustifySelf as J;
        match self {
            J::FlexStart => J::FlexEnd,
            J::FlexEnd => J::FlexStart,
            J::Start => J::End,
            J::End => J::Start,
            J::SelfStart => J::SelfEnd,
            J::SelfEnd => J::SelfStart,
            J::Left => J::Right,
            J::Right => J::Left,
            other => other,
        }
    }

    fn to_align(self, direction: Direction) -> AlignSelf {
        use {AlignSelf as A, JustifySelf as J};
        match self {
            J::Auto => A::Auto,
            J::Normal => A::Normal,
            J::Stretch => A::Stretch,
            J::FlexStart => A::FlexStart,
            J::FlexEnd => A::FlexEnd,
            J::Start => A::Start,
            J::End => A::End,
            J::SelfStart => A::SelfStart,
            J::SelfEnd => A::SelfEnd,
            J::Center => A::Center,
            J::Baseline => A::Baseline,
            J::AnchorCenter => A::AnchorCenter,
            J::Left | J::Right => {
                if (self == J::Left) == (direction == Direction::Ltr) {
                    A::Start
                } else {
                    A::End
                }
            }
        }
    }
}

fn name_text(name: &str) -> String {
    let mut out = String::new();
    let _ = cssparser::serialize_identifier(name, &mut out);
    out
}

/// Parses a name with two hyphens at its start.
pub(crate) fn parse_dashed(input: &mut Parser) -> PR<Rc<str>> {
    input.try_parse(|i| match i.next() {
        Ok(Token::Ident(name)) if name.starts_with("--") => Ok(Rc::from(&**name)),
        _ => Err(()),
    })
}

/// Parses a value of one of the properties.
pub(crate) fn parse_anchor(syn: AnchorSyn, input: &mut Parser) -> PR<AnchorValue> {
    crate::css::math::note_anchors();
    let word = |input: &mut Parser, w: &str| input.try_parse(|i| i.expect_ident_matching(w)).is_ok();
    let names = |input: &mut Parser| input.parse_comma_separated(|i| parse_dashed(i).map_err(|_| i.new_custom_error::<(), ()>(()))).map(Rc::from).map_err(|_| ());
    Ok(match syn {
        AnchorSyn::Names if word(input, "none") => AnchorValue::Names(AnchorNames(Rc::from([]))),
        AnchorSyn::Names => AnchorValue::Names(AnchorNames(names(input)?)),
        AnchorSyn::Scope if word(input, "none") => AnchorValue::Scope(AnchorScope::None),
        AnchorSyn::Scope if word(input, "all") => AnchorValue::Scope(AnchorScope::All),
        AnchorSyn::Scope => AnchorValue::Scope(AnchorScope::Names(names(input)?)),
        AnchorSyn::Anchor if word(input, "normal") => AnchorValue::Anchor(PositionAnchor::Normal),
        AnchorSyn::Anchor if word(input, "auto") => AnchorValue::Anchor(PositionAnchor::Auto),
        AnchorSyn::Anchor if word(input, "none") => AnchorValue::Anchor(PositionAnchor::None),
        AnchorSyn::Anchor => AnchorValue::Anchor(PositionAnchor::Name(parse_dashed(input)?)),
        AnchorSyn::Area if word(input, "none") => AnchorValue::Area(PositionArea::NONE),
        AnchorSyn::Area => AnchorValue::Area(PositionArea::parse(input)?),
        AnchorSyn::Tries if word(input, "none") => AnchorValue::Tries(TryList(Rc::from([]))),
        AnchorSyn::Tries => {
            let list = input.parse_comma_separated(|i| TryItem::parse(i).map_err(|_| i.new_custom_error::<(), ()>(()))).map_err(|_| ())?;
            AnchorValue::Tries(TryList(list.into()))
        }
        AnchorSyn::Order => {
            let word = input.expect_ident().map_err(|_| ())?.to_ascii_lowercase();
            AnchorValue::Order(TryOrder::ALL.iter().find(|o| o.1 == word).ok_or(())?.0)
        }
        AnchorSyn::Visibility if word(input, "always") => AnchorValue::Visibility(PositionVisibility { anchor: false, overflow: false }),
        AnchorSyn::Visibility => {
            let mut v = PositionVisibility { anchor: false, overflow: false };
            while let Ok(word) = input.try_parse(|i| i.expect_ident_cloned()) {
                let flag = match word.to_ascii_lowercase().as_str() {
                    "anchor-visible" | "anchors-visible" => &mut v.anchor,
                    "no-overflow" => &mut v.overflow,
                    _ => return Err(()),
                };
                if std::mem::replace(flag, true) {
                    return Err(());
                }
            }
            if !v.anchor && !v.overflow {
                return Err(());
            }
            AnchorValue::Visibility(v)
        }
    })
}

impl AnchorValue {
    pub fn text(&self) -> String {
        let names = |l: &[Rc<str>]| if l.is_empty() { "none".to_string() } else { l.iter().map(|n| name_text(n)).collect::<Vec<_>>().join(", ") };
        match self {
            AnchorValue::Names(l) => names(&l.0),
            AnchorValue::Scope(AnchorScope::None) => "none".to_string(),
            AnchorValue::Scope(AnchorScope::All) => "all".to_string(),
            AnchorValue::Scope(AnchorScope::Names(l)) => names(l),
            AnchorValue::Anchor(PositionAnchor::Normal) => "normal".to_string(),
            AnchorValue::Anchor(PositionAnchor::Auto) => "auto".to_string(),
            AnchorValue::Anchor(PositionAnchor::None) => "none".to_string(),
            AnchorValue::Anchor(PositionAnchor::Name(n)) => name_text(n),
            AnchorValue::Area(a) => a.text(),
            AnchorValue::Tries(l) if l.0.is_empty() => "none".to_string(),
            AnchorValue::Tries(l) => l.0.iter().map(TryItem::text).collect::<Vec<_>>().join(", "),
            AnchorValue::Order(o) => TryOrder::ALL.iter().find(|a| a.0 == *o).map_or("", |a| a.1).to_string(),
            AnchorValue::Visibility(v) => match (v.anchor, v.overflow) {
                (true, true) => "anchor-visible no-overflow",
                (true, false) => "anchor-visible",
                (false, true) => "no-overflow",
                (false, false) => "always",
            }
            .to_string(),
        }
    }
}

macro_rules! from_value {
    ($($t:ident $var:ident $v:ident => $e:expr;)*) => {
        $(impl FromSv for $t {
            fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<$t> {
                match sv {
                    Sv::Anchor(AnchorValue::$var($v)) => Some($e),
                    _ => None,
                }
            }
        })*
    };
}

from_value! {
    AnchorNames Names v => v.clone();
    AnchorScope Scope v => v.clone();
    PositionAnchor Anchor v => v.clone();
    PositionArea Area v => v.computed();
    TryList Tries v => v.clone();
    TryOrder Order v => *v;
    PositionVisibility Visibility v => *v;
}
