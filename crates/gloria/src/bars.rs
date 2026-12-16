//! The scroll bars that a page styles with `::-webkit-scrollbar` and its parts.
//!
//! Such a scroll bar takes space: it is between the border and the padding of its box. The layout does not know if the
//! content overflows before it has a result, so `Core::layout_pass` runs the layout, reads which bars show
//! (`Bars::settle`), and runs it again if a bar came or went. The box tree gives the box a style whose border has the
//! space of the bars (`ComputedStyle::bars`).
//!
//! The cascade keeps the styles of `::-webkit-scrollbar` (`Pseudo::Scrollbar` and `Pseudo::ScrollbarH`), because the layout
//! reads them. The styles of the parts depend on the place of the pointer: the page makes them before a paint (`Look`).

use crate::dom::{Dom, DomTree, NodeId, Pseudo};
use crate::geom::Edges;
use crate::layout::fragment::{BoxContent, Fragment};
use crate::paint::build::ScrollRange;
use crate::style::{ComputedStyle, Direction, Display, Overflow, ScrollbarGutter, ScrollbarWidth, Size};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The bits of the states of a part.
pub(crate) mod state {
    pub const HORIZONTAL: u16 = 1;
    pub const VERTICAL: u16 = 1 << 1;
    pub const DECREMENT: u16 = 1 << 2;
    pub const INCREMENT: u16 = 1 << 3;
    pub const START: u16 = 1 << 4;
    pub const END: u16 = 1 << 5;
    pub const DOUBLE_BUTTON: u16 = 1 << 6;
    pub const SINGLE_BUTTON: u16 = 1 << 7;
    pub const NO_BUTTON: u16 = 1 << 8;
    pub const CORNER_PRESENT: u16 = 1 << 9;
    pub const HOVER: u16 = 1 << 10;
    pub const ACTIVE: u16 = 1 << 11;
    pub const ENABLED: u16 = 1 << 12;
    /// No part has it: the host does not say if its window is active.
    pub const WINDOW_INACTIVE: u16 = 1 << 13;
}

/// The pseudo-classes that only a part of a scroll bar has. No part has `:single-button` or `:double-button`: the
/// scroll bars of the engine have no buttons of their own, as the ones of Chrome on macOS.
pub(crate) const STATES: [(&str, u16); 11] = [
    ("horizontal", state::HORIZONTAL),
    ("vertical", state::VERTICAL),
    ("decrement", state::DECREMENT),
    ("increment", state::INCREMENT),
    ("start", state::START),
    ("end", state::END),
    ("double-button", state::DOUBLE_BUTTON),
    ("single-button", state::SINGLE_BUTTON),
    ("no-button", state::NO_BUTTON),
    ("corner-present", state::CORNER_PRESENT),
    ("window-inactive", state::WINDOW_INACTIVE),
];

/// What a pseudo-element of a scroll bar names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    Bar,
    Button,
    Corner,
    Thumb,
    Track,
    Section,
    Resizer,
}

impl Piece {
    const ALL: [Piece; 7] = [Piece::Bar, Piece::Button, Piece::Corner, Piece::Thumb, Piece::Track, Piece::Section, Piece::Resizer];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Piece::Bar => "-webkit-scrollbar",
            Piece::Button => "-webkit-scrollbar-button",
            Piece::Corner => "-webkit-scrollbar-corner",
            Piece::Thumb => "-webkit-scrollbar-thumb",
            Piece::Track => "-webkit-scrollbar-track",
            Piece::Section => "-webkit-scrollbar-track-piece",
            Piece::Resizer => "-webkit-resizer",
        }
    }

    pub(crate) fn of_name(name: &str) -> Option<Piece> {
        Piece::ALL.into_iter().find(|p| p.name() == name)
    }
}

/// A part of one scroll bar. A bar can have two buttons at each end; a page that gives `::-webkit-scrollbar-button`
/// `display: block` selects the ones that it wants with the states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Slot {
    Bar,
    Track,
    Before,
    After,
    Thumb,
    BackStart,
    ForwardStart,
    BackEnd,
    ForwardEnd,
}

impl Slot {
    pub const ALL: [Slot; 9] =
        [Slot::Bar, Slot::Track, Slot::Before, Slot::After, Slot::Thumb, Slot::BackStart, Slot::ForwardStart, Slot::BackEnd, Slot::ForwardEnd];

    fn piece(self) -> Piece {
        match self {
            Slot::Bar => Piece::Bar,
            Slot::Track => Piece::Track,
            Slot::Before | Slot::After => Piece::Section,
            Slot::Thumb => Piece::Thumb,
            _ => Piece::Button,
        }
    }

    /// True for a button that scrolls to the start.
    pub fn goes_back(self) -> bool {
        matches!(self, Slot::BackStart | Slot::BackEnd)
    }

    pub fn is_button(self) -> bool {
        self.piece() == Piece::Button
    }

    /// The states that do not change.
    fn own_states(self) -> u16 {
        use state::*;
        match self {
            Slot::Bar | Slot::Track | Slot::Thumb => 0,
            Slot::Before => DECREMENT | START | NO_BUTTON,
            Slot::After => INCREMENT | END | NO_BUTTON,
            Slot::BackStart => DECREMENT | START,
            Slot::ForwardStart => INCREMENT | START,
            Slot::BackEnd => DECREMENT | END,
            Slot::ForwardEnd => INCREMENT | END,
        }
    }

    /// True if this part has `:hover` or `:active` when the pointer is on the part `at` of the bar.
    fn follows(self, at: Slot) -> bool {
        match self {
            Slot::Bar => true,
            Slot::Track => matches!(at, Slot::Before | Slot::After | Slot::Thumb),
            _ => self == at,
        }
    }
}

/// A part of the scroll bar of a box (`None` is the viewport) on an axis: 0 is the vertical bar.
pub(crate) type Hot = (Option<NodeId>, usize, Slot);

/// A box whose scroll bars or whose resize handle can have styles of the page.
#[derive(Clone, Copy)]
pub(crate) struct Wanted {
    /// The element of the box. `None`: the viewport.
    pub owner: Option<NodeId>,
    /// The element whose rules apply.
    pub node: NodeId,
    /// True for each axis whose content overflows.
    pub scrolls: [bool; 2],
    /// True if the two bars show.
    pub both: bool,
}

/// The styles of the parts of the scroll bars of one box.
#[derive(Default)]
pub(crate) struct Look {
    bars: [[Option<Rc<ComputedStyle>>; SLOTS]; 2],
    /// The thickness of the two bars. `None`: the box has the scroll bars of the engine.
    pub size: [Option<f32>; 2],
    pub corner: Option<Rc<ComputedStyle>>,
    pub resizer: Option<Rc<ComputedStyle>>,
}

const SLOTS: usize = Slot::ALL.len();

/// The number of styles that one look computes.
pub(crate) const STYLES: usize = 2 * SLOTS + 2;

impl Look {
    pub fn style(&self, axis: usize, slot: Slot) -> Option<&Rc<ComputedStyle>> {
        self.bars[axis][slot as usize].as_ref()
    }

    pub fn styles(&self) -> impl Iterator<Item = &Rc<ComputedStyle>> {
        self.bars.iter().flatten().chain([&self.corner, &self.resizer]).flatten()
    }

    /// Makes the styles. `style` gives the style of a piece in a state, or `None` if no rule matches.
    pub fn new(dom: &Dom, wanted: &Wanted, hot: [Option<(usize, Slot)>; 2], style: &mut dyn FnMut(Piece, u16) -> Option<Rc<ComputedStyle>>) -> Look {
        let mut look = Look { size: [thickness(dom, wanted.node, 0), thickness(dom, wanted.node, 1)], ..Look::default() };
        for axis in [0, 1].into_iter().filter(|a| look.size[*a].is_some()) {
            let common = [state::VERTICAL, state::HORIZONTAL][axis] | if wanted.scrolls[axis] { state::ENABLED } else { 0 } | if wanted.both { state::CORNER_PRESENT } else { 0 };
            for slot in Slot::ALL {
                let mut states = common | slot.own_states();
                for (at, bit) in hot.iter().zip([state::HOVER, state::ACTIVE]) {
                    if at.is_some_and(|(a, at)| a == axis && slot.follows(at)) {
                        states |= bit;
                    }
                }
                let shows = |s: &Rc<ComputedStyle>| if slot.is_button() { s.display == Display::Block } else { s.display != Display::None };
                look.bars[axis][slot as usize] = style(slot.piece(), states).filter(shows);
            }
        }
        let shows = |s: &Rc<ComputedStyle>| s.display != Display::None;
        look.corner = style(Piece::Corner, 0).filter(shows);
        look.resizer = style(Piece::Resizer, 0).filter(shows);
        look
    }

    /// The length of a button or of the track on its axis, or the smallest length of the thumb, for a bar with the length
    /// `view`.
    pub fn length(&self, axis: usize, slot: Slot, view: f32) -> f32 {
        self.style(axis, slot).map_or(0.0, |s| size_on(s, axis == 1, view))
    }
}

/// The looks of the boxes of a document, for the paint and for the hit test.
#[derive(Default)]
pub(crate) struct Looks {
    known: HashMap<Option<NodeId>, (Key, Rc<Look>)>,
    /// The part below the pointer, and the part that the user holds.
    pub hot: [Option<Hot>; 2],
    pub charge: Option<crate::budget::Charge>,
}

/// What a look depends on: the version of the styles, the overflow, and the parts with a state.
type Key = (u64, NodeId, [bool; 2], bool, [Option<(usize, Slot)>; 2]);

/// The function that makes the look of the bars of an element with the part that the pointer is on and the pressed part.
type MakeLook<'a> = dyn FnMut(&Wanted, [Option<(usize, Slot)>; 2]) -> Option<Look> + 'a;

impl Looks {
    pub fn get(&self, owner: Option<NodeId>) -> Option<&Rc<Look>> {
        self.known.get(&owner).map(|k| &k.1)
    }

    pub fn is_empty(&self) -> bool {
        self.known.is_empty()
    }

    pub fn clear(&mut self) {
        self.known.clear();
        self.charge = None;
    }

    pub fn bytes(&self) -> usize {
        let styles = |l: &Look| l.styles().map(|s| crate::layout::meter::STYLE + s.list_bytes()).sum::<usize>();
        self.known.values().map(|(_, l)| std::mem::size_of::<(Key, Look)>() + styles(l)).sum()
    }

    /// Keeps the looks that are current and makes the others. Returns the new looks.
    pub fn update(&mut self, version: u64, wanted: Vec<Wanted>, make: &mut MakeLook) -> Vec<Rc<Look>> {
        let mut old = std::mem::take(&mut self.known);
        let mut made = Vec::new();
        for w in wanted {
            let hot = self.hot.map(|h| h.filter(|h| h.0 == w.owner).map(|h| (h.1, h.2)));
            let key = (version, w.node, w.scrolls, w.both, hot);
            let look = match old.remove(&w.owner) {
                Some((k, look)) if k == key => look,
                _ => {
                    let Some(look) = make(&w, hot).map(Rc::new) else { continue };
                    made.push(look.clone());
                    look
                }
            };
            self.known.insert(w.owner, (key, look));
        }
        made
    }
}

/// The boxes of a document whose looks the paint needs.
pub(crate) fn wanted(dom: &Dom, root: &Fragment, texts: &HashMap<NodeId, ScrollRange>, view: ScrollRange) -> Vec<Wanted> {
    let mut out = Vec::new();
    let shown = |o: Overflow, over: bool| o == Overflow::Scroll || (o == Overflow::Auto && over);
    let page = dom.root_element();
    let body = page.and_then(|r| dom.children(r).find(|c| dom.is_html(*c, "body")));
    let scrolls = [view.size().y > 0.5, view.size().x > 0.5];
    // As in Chrome, the rules for `body` come before the rules for the root element.
    if let Some(node) = body.into_iter().chain(page).find(|n| thickness(dom, *n, 0).is_some()) {
        out.push(Wanted { owner: None, node, scrolls, both: scrolls == [true; 2] });
    }
    let mut work = vec![root];
    while let Some(f) = work.pop() {
        work.extend(&f.children);
        let Some(b) = f.as_box().filter(|b| !b.inline && b.style.scrolls()) else { continue };
        let Some(node) = b.node.filter(|n| !is_viewport(dom, *n)) else { continue };
        if thickness(dom, node, 0).is_none() && b.style.resize == crate::style::Resize::None {
            continue;
        }
        let over = texts.get(&node).copied().unwrap_or_else(|| crate::paint::build::overflow_range(f)).size();
        let scrolls = [over.y > 0.5, over.x > 0.5];
        let both = shown(b.style.overflow_y, scrolls[0]) && shown(b.style.overflow_x, scrolls[1]);
        out.push(Wanted { owner: Some(node), node, scrolls, both });
    }
    out
}

/// The thickness of a scroll bar without a size in its style, as in Chrome.
const USUAL: f32 = 16.0;

/// The thickness of the scroll bar of an element on an axis. `None`: the page gives the bar no style, or the element has
/// `scrollbar-width` or `scrollbar-color`, which win over `::-webkit-scrollbar` as in Chrome.
pub(crate) fn thickness(dom: &Dom, node: NodeId, axis: usize) -> Option<f32> {
    let slots = [dom.pseudo_style(node, Pseudo::Scrollbar), dom.pseudo_style(node, Pseudo::ScrollbarH)];
    if slots[0].is_none() && slots[1].is_none() {
        return None;
    }
    let own = dom.style(node)?;
    if own.scrollbar_width != ScrollbarWidth::Auto || own.inherited.text.scrollbar_color.0.is_some() {
        return None;
    }
    let Some(style) = slots[axis] else { return Some(USUAL) };
    if style.display == Display::None {
        return Some(0.0);
    }
    // A percentage is zero, as in Chrome.
    Some(size_on(style, axis == 0, 0.0))
}

/// The width or the height of a part of a scroll bar. `auto` is the usual thickness, as in Chrome.
fn size_on(style: &ComputedStyle, width: bool, view: f32) -> f32 {
    let (size, min, max) =
        if width { (&style.width, &style.min_width, &style.max_width) } else { (&style.height, &style.min_height, &style.max_height) };
    let length = |s: &Size| if matches!(s, Size::Lp(_)) { s.resolve(Some(view)) } else { None };
    let size = length(size).unwrap_or(USUAL).min(length(max).unwrap_or(f32::INFINITY)).max(length(min).unwrap_or(0.0));
    size.clamp(0.0, MAX_THICKNESS).round()
}

/// The largest size of a part.
const MAX_THICKNESS: f32 = 10_000.0;

/// The largest number of times that one layout runs again for the scroll bars. Each pass gives the bars of one more level
/// of nested boxes.
pub(crate) const MAX_PASSES: usize = 8;

/// True for the element whose `overflow` the viewport has: the root element, or `body` if the root has `visible`.
pub(crate) fn is_viewport(dom: &Dom, node: NodeId) -> bool {
    let root = dom.root_element();
    let root_visible = root.and_then(|r| dom.style(r)).is_some_and(|s| !s.clips_overflow());
    Some(node) == root || (root_visible && dom.is_html(node, "body"))
}

/// The space of the scroll bars in the boxes of a document.
#[derive(Default)]
pub(crate) struct Bars {
    /// The boxes whose bars or gutters take space.
    pub space: HashMap<NodeId, Edges>,
    /// The bars that show: the vertical bar and the horizontal bar.
    shown: HashMap<NodeId, [bool; 2]>,
    /// The boxes that lost a bar in this update. A bar that comes back stays: the two layouts would go on forever.
    lost: HashSet<NodeId>,
}

impl Bars {
    /// Starts an update of the layout.
    pub fn begin(&mut self) {
        self.lost.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.space.is_empty() && self.shown.is_empty()
    }

    /// Reads from the fragment tree which bars show. Returns true if the layout must run again with the new space.
    pub fn settle(&mut self, dom: &Dom, root: &Fragment) -> bool {
        let (mut space, mut shown) = (HashMap::new(), HashMap::new());
        let mut work = vec![root];
        while let Some(f) = work.pop() {
            work.extend(&f.children);
            let Some(b) = f.as_box().filter(|b| !b.inline && b.style.scrolls() && b.content == BoxContent::None) else { continue };
            let Some(n) = b.node.filter(|n| !is_viewport(dom, *n)) else { continue };
            // The text of a text control is not in the fragment tree.
            if ["input", "textarea", "select"].iter().any(|name| dom.is_html(n, name)) {
                continue;
            }
            let (Some(v), Some(h)) = (thickness(dom, n, 0), thickness(dom, n, 1)) else { continue };
            let over = crate::paint::build::overflow_range(f).size();
            let old = self.shown.get(&n).copied().unwrap_or_default();
            let overflow = [b.style.overflow_y, b.style.overflow_x];
            let over = [over.y, over.x];
            // The content fits if the two bars go away together: each of them took the space that the other one needs.
            let free = |axis: usize| !old[axis] || overflow[axis] == Overflow::Auto;
            let fits = free(0) && free(1) && over[0] <= if old[1] { h } else { 0.0 } && over[1] <= if old[0] { v } else { 0.0 };
            let mut now = [false; 2];
            for axis in [0, 1] {
                now[axis] = match overflow[axis] {
                    Overflow::Scroll => true,
                    Overflow::Auto => (over[axis] > 0.5 && !fits) || (old[axis] && self.lost.contains(&n)),
                    _ => false,
                };
            }
            if (old[0] && !now[0]) || (old[1] && !now[1]) {
                self.lost.insert(n);
            }
            let stable = b.style.scrollbar_gutter != ScrollbarGutter::Auto;
            let (mut start, mut end) = (0.0, if now[0] || stable { v } else { 0.0 });
            if b.style.scrollbar_gutter == ScrollbarGutter::StableBothEdges {
                start = v;
            }
            if b.style.direction == Direction::Rtl {
                std::mem::swap(&mut start, &mut end);
            }
            let edges = Edges::new(0.0, end, if now[1] { h } else { 0.0 }, start);
            if !edges.is_zero() {
                space.insert(n, edges);
            }
            if now != [false; 2] {
                shown.insert(n, now);
            }
        }
        let again = space != self.space;
        (self.space, self.shown) = (space, shown);
        again
    }

}
