//! Layout: from the box tree to the fragment tree.

pub mod anchor;
pub mod block;
pub mod boxes;
mod clamp;
mod controls;
mod fieldset;
pub mod flex;
pub mod flip;
pub mod float;
pub mod fragment;
pub(crate) mod gaps;
pub(crate) mod kept;
pub mod grid;
pub mod inline;
mod kana;
pub mod linebreak;
mod marker;
pub(crate) mod meter;
pub mod multicol;
mod quirks;
mod ruby;
pub mod sticky;
pub mod table;
pub mod tree;
mod trim;

use crate::dom::QuirksMode;
use crate::geom::{Edges, Point, Rect, Size as GSize};
use crate::host::{FontId, FontMetrics, TextHost};
use crate::style::*;
use float::{FloatCtx, FloatRun};
use fragment::{BoxContent, BoxFrag, FragKind, Fragment};
use std::collections::HashMap;
use crate::writing::Mode;
use std::rc::Rc;
use tree::{BoxKind, Control, Fieldset, LayoutBox, Replaced};
use trim::Trim;

/// The containing block: the width, and the height if it is definite.
#[derive(Clone, Copy, Debug)]
pub struct Cb {
    pub width: f32,
    pub height: Option<f32>,
}

/// The base of the percentage heights of some children of a cell. The other children read the height of the cell, which is
/// definite only in its second layout.
#[derive(Clone, Copy, Debug, Default)]
struct CellBase {
    /// The content-box height that the style gives to the cell: the base for a replaced element.
    replaced: Option<f32>,
    /// This is the first layout, and the second one has a definite height: a child that scrolls adds no height.
    measure: bool,
}

/// How `layout_box` finds the content-box height of a box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BoxHeight {
    /// The style and the content give it.
    Style,
    /// The caller decided it: the stretch, or the used main size of a flex item. It is definite, so the
    /// percentages in the content read it.
    Fixed(f32),
    /// The same, but it is not definite: the caller found it from content. A percentage in the content is `auto`
    /// (CSS Flexbox 1, section 9.8).
    Loose(f32),
    /// The content gives it, also if the style has a height, and the limits of the style do not apply: the content size
    /// suggestion of a flex item, and the size that a content keyword of a limit names.
    Content,
    /// The first layout of a cell, for the height of its content. The cell has a height that is not definite. True: the
    /// percentages in the content are definite in the second layout (`CellBase`).
    Measure(f32, bool),
}

impl BoxHeight {
    /// The height that the caller decided.
    pub fn value(self) -> Option<f32> {
        match self {
            BoxHeight::Fixed(h) | BoxHeight::Loose(h) | BoxHeight::Measure(h, _) => Some(h),
            BoxHeight::Style | BoxHeight::Content => None,
        }
    }
    /// The height `h` of the box as the base of the percentages in its content.
    pub fn base(self, h: Option<f32>) -> Option<f32> {
        h.filter(|_| !matches!(self, BoxHeight::Loose(_) | BoxHeight::Measure(..)))
    }
    fn key(self) -> (u8, u32) {
        match self {
            BoxHeight::Style => (0, 0),
            BoxHeight::Fixed(h) => (1, h.to_bits()),
            BoxHeight::Loose(h) => (2, h.to_bits()),
            BoxHeight::Content => (3, 0),
            BoxHeight::Measure(h, sized) => (4 + u8::from(sized), h.to_bits()),
        }
    }
}

impl From<Option<f32>> for BoxHeight {
    fn from(h: Option<f32>) -> BoxHeight {
        h.map_or(BoxHeight::Style, BoxHeight::Fixed)
    }
}

/// True if a limit of the height names the height of the content.
pub(super) fn reads_content(style: &ComputedStyle) -> bool {
    [&style.min_height, &style.max_height].into_iter().any(|s| s.of_content().is_some_and(|c| c.basis != SizeBasis::Auto))
}

/// The used border, padding, and margin of a box. An `auto` margin is zero here.
#[derive(Clone, Copy, Debug, Default)]
pub struct Dims {
    pub border: Edges,
    pub padding: Edges,
    pub margin: Edges,
}

impl Dims {
    /// The sum of border and padding on the left and the right.
    pub fn bp_h(&self) -> f32 {
        self.border.horizontal() + self.padding.horizontal()
    }
    pub fn bp_v(&self) -> f32 {
        self.border.vertical() + self.padding.vertical()
    }
    pub fn content_x(&self) -> f32 {
        self.border.left + self.padding.left
    }
    pub fn content_y(&self) -> f32 {
        self.border.top + self.padding.top
    }
}

/// The preferred aspect ratio of a box (CSS Sizing 4, section 5.1). The functions change content-box sizes.
#[derive(Clone, Copy, Debug)]
pub(super) struct Ratio {
    /// The width divided by the height.
    value: f32,
    /// The box whose sizes have the ratio.
    sizing: BoxSizing,
}

impl Ratio {
    /// The ratio that `aspect-ratio` gives. With `auto`, the content box has the ratio, also with
    /// `box-sizing: border-box`.
    fn of_style(style: &ComputedStyle) -> Option<Ratio> {
        let ratio = style.aspect_ratio;
        Some(Ratio { value: ratio.ratio()?, sizing: if ratio.auto { BoxSizing::ContentBox } else { style.box_sizing } })
    }
    pub(super) fn width(&self, height: f32, dims: &Dims) -> f32 {
        let w = match self.sizing {
            BoxSizing::ContentBox => height * self.value,
            BoxSizing::BorderBox => ((height + dims.bp_v()) * self.value - dims.bp_h()).max(0.0),
        };
        limit_side(w, height)
    }
    pub(super) fn height(&self, width: f32, dims: &Dims) -> f32 {
        let h = match self.sizing {
            BoxSizing::ContentBox => width / self.value,
            BoxSizing::BorderBox => ((width + dims.bp_h()) / self.value - dims.bp_v()).max(0.0),
        };
        limit_side(h, width)
    }
}

/// A side that comes from `other` and a ratio. A very large or a very small ratio gives a side that is not finite.
fn limit_side(side: f32, other: f32) -> f32 {
    if other.is_finite() { crate::css::values::limit_px(side) } else { side }
}

/// A box with `position: absolute` or `fixed` that waits for the layout of its containing block.
#[derive(Clone)]
pub struct AbsPending<'a> {
    pub b: &'a LayoutBox,
    /// The static position, relative to the border box of the fragment that is in work: the top left corner
    /// of the margin box that the box has in the flow, or the top right corner if `rtl` is true.
    pub pos: Point,
    /// The point of the margin box that is at `pos`, as a part of its width and of its height: (0, 0) is the top
    /// left corner, and (1, 0) is the top right corner. The second one is for a containing block from right to
    /// left (CSS 2.2, section 10.3.7): the box grows to the left. A flex container and a grid give the
    /// alignment of the box.
    pub anchor: (f32, f32),
}

/// The `context` of an intrinsic width that read no state of the layout around its box. `context` never gives it.
const ANY_CONTEXT: u64 = u64::MAX;

/// The key of an intrinsic width in one pass: the box, the definite height as bits, and `LayoutCx::context`.
type IntrinsicKey = (*const LayoutBox, Option<u32>, u64);

pub struct LayoutCx<'a> {
    pub text: &'a mut dyn TextHost,
    pub viewport: GSize,
    fonts: HashMap<FontKey, FontId>,
    /// The last answer of `font`: the boxes and the words that follow each other usually have one font.
    last_font: Option<(FontKey, FontId)>,
    metrics: HashMap<(FontId, u32), FontMetrics>,
    widths: HashMap<(FontId, u32), HashMap<String, f32>>,
    /// The bytes of `widths` that the layout pass counts (`meter`).
    widths_bytes: usize,
    /// The intrinsic widths of a box for its content-box height, if that height is definite and has an effect, and for the
    /// state of the layout around it (`context`). The first flag is true for a result that must not stay after the pass,
    /// and the second one for a result that read the state of the layout around the box.
    intrinsic: gloria_js::heap::FastMap<IntrinsicKey, ((f32, f32), bool, bool)>,
    /// The intrinsic widths that stay between the passes (`kept`). `None`: the pass keeps no result.
    kept: Option<&'a mut kept::KeptWidths>,
    /// The box that has the entries of an element and a kind of box in `kept` in this pass. A null pointer: two boxes
    /// have them, and the element has no entry.
    owners: gloria_js::heap::FastMap<(crate::dom::NodeId, u8), *const LayoutBox>,
    /// True if the intrinsic width in work read a state of the layout that is not in its key: the result does not stay.
    unkept: std::cell::Cell<bool>,
    /// True if the intrinsic width in work read the state of the layout around its box (`context`). A result that did
    /// not read it is the same for each state (`ANY_CONTEXT`).
    reads: std::cell::Cell<bool>,
    /// The results of `reads_height`.
    height_readers: HashMap<*const LayoutBox, bool>,
    /// The results of `collapses_through` and of `top_margin_chain` for a box and the width of its containing
    /// block. Without them, the time for nested blocks grows with the third power of the depth.
    through: std::cell::RefCell<HashMap<(*const LayoutBox, u32), bool>>,
    top_margins: std::cell::RefCell<HashMap<(*const LayoutBox, u32, u8), block::Margin>>,
    /// The results of `layout_box`. A container can lay out one child more than one time (a flex item: one time
    /// for its content size and one time for its used size). Without this table, the time for nested containers
    /// grows exponentially with the depth. The value is `None` after the first layout and the result after the
    /// second layout: thus a box that has one layout, which is the usual case, makes no copy of its fragment. A box
    /// at the depth `keep_at` has its result after the first layout.
    boxes: HashMap<BoxKey, Option<BoxResult<'a>>>,
    /// The number of the calls of `layout_box` in work.
    depth: u32,
    /// The calls of `layout_box` at this depth keep their result at the first layout (zero: none). Their parent can
    /// soon get a second layout in which they have the same input (`layout_box_keeping`).
    keep_at: u32,
    /// What each subgrid gets from the grid of its parent (`grid::SubInfo`), with a number that is not zero.
    /// The number is a part of the key of `layout_box`: a subgrid with other tracks has another layout.
    subgrids: HashMap<*const LayoutBox, (u32, grid::SubInfo)>,
    /// The first or the last child in normal flow of a block container in work that has `text-box-trim`: the trim of the
    /// container at the start and at the end goes to its lines (`trim`).
    trim: Option<(*const LayoutBox, Trim)>,
    subgrid_count: u32,
    pub abs: Vec<AbsPending<'a>>,
    /// More than zero while a layout only measures: then boxes out of flow are not recorded.
    measuring: u32,
    /// More than zero while a layout finds the min-content or the max-content width of a box. Then the inline
    /// content does not place its floats: a float adds its width to the width of the content.
    sizing: u32,
    /// The lists of the line breaker, for the next inline formatting context (`inline::layout_inline`).
    finder: linebreak::Finder,
    /// The list is there while the layout is in the block formatting context of the content of a multi-column
    /// container: each box with `column-span: all` and its position in that content goes into the list, and the
    /// container lays it out (`multicol`). `layout_box` takes the list away for the box that it lays out.
    spanners: Option<Vec<(&'a LayoutBox, f32)>>,
    /// The style of a fragment that only has a place (`multicol`). It shows nothing and the hit test does not see it.
    plain: Option<Rc<ComputedStyle>>,
    /// The box of the root element. A filter on it does not make a containing block. The pointer is only an identity.
    root: *const LayoutBox,
    /// What the page gives for the boxes with an anchor, the end of the list of their position options, and the work that
    /// the layout can do for them (`anchor`).
    anchors: &'a anchor::AnchorInput<'a>,
    alts: &'a anchor::Alts,
    anchor_walk: usize,
    option_room: usize,
    /// The images of `shape-outside`, and the number of points of gradients that the layout can read for it.
    shape_rows: &'a ShapeRows<'a>,
    shape_work: usize,
    /// The mode of the document (`quirks`).
    quirks: QuirksMode,
    /// In quirks mode: the base of the percentage heights in the box in work comes from a box around it (`base_through`).
    base_passed: bool,
    /// The box is in a cell, in a flex container, or in a grid, at some depth (`table::outward`).
    in_item: bool,
    /// What the children of the cell in work read.
    cell: CellBase,
    /// The widths of each table.
    tables: HashMap<*const LayoutBox, table::Sizes>,
}

/// Gives the rows of the image with a URL for a threshold (`shape::ImageRows`). `None`: the image is not there, or the document
/// must not read its pixels.
pub type ShapeRows<'a> = dyn Fn(&str, f32, &mut dyn TextHost) -> Option<Rc<crate::shape::ImageRows>> + 'a;

/// The points of gradients that one layout pass reads for `shape-outside`. After them, a float has its margin box.
const SHAPE_WORK: usize = 1 << 23;

/// The properties that select a font: the address of the family list, the weight, the style, and the address of the
/// other font properties.
type FontKey = (usize, u16, bool, usize);

/// The input of `layout_box`: the box, the content-box width, the containing block, the height, and the mode (a layout that only measures does not record the boxes out of flow, and a layout for an intrinsic
/// width does not place the floats of inline content), and the number of the tracks that a subgrid got from its
/// parent (zero for other boxes). The numbers are bit patterns.
type BoxKey = (*const LayoutBox, u32, u32, Option<u32>, (u8, u32), u8, u32);

/// The output of `layout_box`: the fragment, and the positioned boxes that still wait for a containing block.
type BoxResult<'a> = (Fragment, Vec<AbsPending<'a>>);

/// The facts of a document that the layout reads: the size of the viewport, and the mode of the document.
/// `direction` is the principal direction (`crate::direction::principal`): the direction of the viewport and of the
/// initial containing block.
pub struct Canvas {
    pub viewport: GSize,
    pub direction: Direction,
    pub quirks: QuirksMode,
}

impl<'a> LayoutCx<'a> {
    fn new(
        text: &'a mut dyn TextHost,
        viewport: GSize,
        root: &LayoutBox,
        anchors: &'a anchor::AnchorInput<'a>,
        alts: &'a anchor::Alts,
        shape_rows: &'a ShapeRows<'a>,
        quirks: QuirksMode,
    ) -> Self {
        LayoutCx {
            text,
            viewport,
            fonts: HashMap::new(),
            last_font: None,
            metrics: HashMap::new(),
            widths: HashMap::new(),
            widths_bytes: 0,
            intrinsic: Default::default(),
            kept: None,
            owners: Default::default(),
            unkept: std::cell::Cell::new(false),
            reads: std::cell::Cell::new(false),
            height_readers: HashMap::new(),
            through: Default::default(),
            top_margins: Default::default(),
            boxes: HashMap::new(),
            depth: 0,
            keep_at: 0,
            subgrids: HashMap::new(),
            trim: None,
            subgrid_count: 0,
            abs: Vec::new(),
            measuring: 0,
            sizing: 0,
            finder: linebreak::Finder::new(),
            spanners: None,
            plain: None,
            root: root as *const LayoutBox,
            anchors,
            alts,
            anchor_walk: anchor::ROOM.0,
            option_room: anchor::ROOM.1,
            shape_rows,
            shape_work: SHAPE_WORK,
            quirks,
            base_passed: false,
            in_item: false,
            cell: CellBase::default(),
            tables: HashMap::new(),
        }
    }
}

/// Lays out the box tree of a document. Returns the fragment of the viewport: its children are the root box and
/// the positioned boxes whose containing block is the viewport.
/// `top_layer` has the boxes of the top layer (`tree::Boxes`). `anchors` is for the boxes with an anchor,
/// and `shape_rows` is for the images of `shape-outside`.
pub fn layout_document(root: &LayoutBox, top_layer: &[LayoutBox], text: &mut dyn TextHost, canvas: Canvas, anchors: &anchor::AnchorInput, shape_rows: &ShapeRows) -> Fragment {
    layout_document_kept(root, top_layer, text, canvas, anchors, shape_rows, None)
}

/// `layout_document` with the intrinsic widths of the last passes (`kept`). The pass reads them and adds its own.
pub(crate) fn layout_document_kept(
    root: &LayoutBox,
    top_layer: &[LayoutBox],
    text: &mut dyn TextHost,
    canvas: Canvas,
    anchors: &anchor::AnchorInput,
    shape_rows: &ShapeRows,
    kept: Option<&mut kept::KeptWidths>,
) -> Fragment {
    crate::work::layout();
    let Canvas { viewport, direction, quirks } = canvas;
    let alts = anchor::Alts::default();
    let mut cx = LayoutCx::new(text, viewport, root, anchors, &alts, shape_rows, quirks);
    cx.kept = kept;
    // The layout is in the logical space of the principal writing mode: the root box has that mode (`tree::modes`).
    let mode = root.style.space;
    let viewport = mode.size(viewport);
    let cb = Cb { width: viewport.width, height: Some(viewport.height) };
    let mut floats = FloatCtx::new();
    // The top margin of the root box collapses with the margins of its first children, as for other boxes.
    let top = cx.top_margin_chain(root, cb.width, 0).value();
    let mut style = ComputedStyle::initial();
    style.direction = direction;
    let style = crate::writing::logical_style(&Rc::new(style), mode);
    let placed = cx.layout_block_level(root, cb, &mut floats, Point::new(0.0, 0.0), 0.0, Some(&style));
    let mut frag = placed.fragment;
    frag.rect.y = top;
    cx.shift_abs(0, 0.0, top);
    let mut height = (frag.rect.bottom() + placed.bottom_margin.value()).max(floats.bottom() + top).max(viewport.height);
    if mode.is_vertical() {
        // The fragment of the viewport has the size of the viewport: the content that is longer overflows at
        // the block end, which is the left side for `vertical-rl`.
        height = viewport.height;
    }
    let mut view = Fragment::new_box(
        Rect::new(0.0, 0.0, viewport.width, height),
        BoxFrag {
            style,
            node: None,
            border: Edges::default(),
            padding: Edges::default(),
            margin: Edges::default(),
            inset: Edges::default(),
            content: BoxContent::None,
            inline: false,
            first_baseline: None,
            last_baseline: None,
        end_baseline: None,
        flow_end: (0.0, 0.0),
        tracks: None,
            overflow: Rect::default(),
            sticky: Default::default(),
            flow: Default::default(),
            order: 0,
            slice: None,
            role: "viewport",
            paint: Default::default(),
        },
    );
    view.children.push(frag);
    // The initial containing block has the size of the viewport.
    let icb = Rect::new(0.0, 0.0, viewport.width, viewport.height);
    cx.resolve_abs(0, &mut view, icb, true);
    // The containing block of a box of the top layer is the viewport or the initial containing block, and its
    // fragment comes after the fragments of the document (CSS Positioned Layout 4, section 3.1).
    let first = view.children.len();
    for b in top_layer {
        let rtl = direction == Direction::Rtl;
        cx.push_abs(b, Point::new(if rtl { viewport.width } else { 0.0 }, 0.0), rtl);
    }
    cx.resolve_abs(0, &mut view, icb, true);
    for b in view.children[first..].iter_mut().filter_map(|f| f.as_box_mut()).filter(|b| b.node.is_none()) {
        b.role = "backdrop";
    }
    flip::reframe(&mut view, mode, Mode::Htb, None);
    view.compute_overflow();
    // The table of the widths goes away with this function.
    meter::sub(cx.widths_bytes);
    view
}

/// Lays out the content of a text control again after a change of its value (docs/browser-design.md, section 5, "The
/// incremental update"). `frag` is the fragment of the control from the last layout, and `b` is the new box of the control
/// (`tree::text_control_box`). The size and the baselines of a control without `field-sizing: content` do not come from its
/// value: only the children of the fragment, the end of its flow, and its scrollable overflow change. Returns the old
/// children, or `None` if the document must have a full layout.
pub(crate) fn relayout_control(b: &LayoutBox, frag: &mut Fragment, text: &mut dyn TextHost, viewport: GSize, quirks: QuirksMode) -> Option<Vec<Fragment>> {
    let fixed = matches!(b.control, Some(Control::TextInput { cols: Some(_) } | Control::TextArea { .. }));
    // The box of a scroll container keeps its content: the boxes around it do not read it.
    if !fixed || !b.style.scrolls() || b.style.clamp().is_some() || b.style.space != Mode::Htb {
        return None;
    }
    let bf = frag.as_box().filter(|bf| bf.slice.is_none() && bf.role == "control" && Rc::ptr_eq(&bf.style, &b.style))?;
    let dims = Dims { border: bf.border, padding: bf.padding, margin: bf.margin };
    let content = GSize::new(frag.rect.width - dims.bp_h(), frag.rect.height - dims.bp_v());
    let states = anchor::States::default();
    let anchors = anchor::AnchorInput { scroll: Point::default(), scroll_of: &|_| Point::default(), states: &states, sources: Default::default() };
    let alts = anchor::Alts::default();
    let rows: &ShapeRows = &|_, _, _| None;
    let mut cx = LayoutCx::new(text, viewport, b, &anchors, &alts, rows, quirks);
    let mut floats = FloatCtx::new();
    let flow = cx.layout_contents(b, content.width, None, &mut floats, Point::default(), false, false);
    let mark = cx.abs.len();
    let mut new = cx.finish_root(b, flow, &floats, content, &dims, mark);
    meter::sub(cx.widths_bytes);
    let flow_end = new.as_box()?.flow_end;
    let old = std::mem::replace(&mut frag.children, std::mem::take(&mut new.children));
    if let Some(bf) = frag.as_box_mut() {
        bf.flow_end = flow_end;
    }
    // A scroll container gives the boxes around it only its border box: its own overflow is all that changes.
    frag.compute_overflow();
    Some(old)
}

/// The fragment of the box of `node` for `relayout_control`. `None` if the node has more than one box fragment, or if a
/// box around it has a vertical flow (`flip::reframe` moved the fragments after the layout) or `text-box-trim` (the trim
/// can reach the lines of its first child and of its last child).
pub(crate) fn control_fragment(root: &mut Fragment, node: crate::dom::NodeId) -> Option<&mut Fragment> {
    // A walk that is a loop: the tree can be deep. Each entry of `seen` is the entry of the parent and the index of the
    // fragment in the children of the parent.
    let mut seen: Vec<(usize, usize)> = vec![(0, 0)];
    let mut found = None;
    let mut work: Vec<(&Fragment, usize, bool)> = vec![(root, 0, true)];
    while let Some((f, at, plain)) = work.pop() {
        let plain = match &f.kind {
            FragKind::Box(b) => {
                let horizontal = f.flow() == Mode::Htb;
                if b.node == Some(node) {
                    if found.is_some() || !plain || !horizontal {
                        return None;
                    }
                    found = Some(at);
                }
                plain && horizontal && b.style.rarer.text_box_trim == TextBoxTrim::None
            }
            FragKind::Line => plain,
            FragKind::Text(_) => continue,
        };
        for (i, c) in f.children.iter().enumerate() {
            seen.push((at, i));
            work.push((c, seen.len() - 1, plain));
        }
    }
    let mut path = Vec::new();
    let mut at = found?;
    while at != 0 {
        path.push(seen[at].1);
        at = seen[at].0;
    }
    let mut f = root;
    for i in path.into_iter().rev() {
        f = f.children.get_mut(i)?;
    }
    Some(f)
}

/// True for the box of a flow (`BoxKind::Orthogonal`) whose writing mode has the inline axis of the formatting
/// context around it: `vertical-lr` in `vertical-rl`, for example. Only the direction of an axis is different,
/// so the box has the sizes that it has without the change.
pub(super) fn parallel(b: &LayoutBox) -> bool {
    b.children.first().is_some_and(|inner| inner.style.space.is_vertical() == b.style.space.is_vertical())
}

/// Chrome keeps a length of the layout in units of 1/64 pixel. A line height has many lines in a long document, and without
/// this the difference adds up.
pub(super) fn layout_unit(v: f32) -> f32 {
    (v * 64.0 + 0.01).floor() / 64.0
}

impl<'a> LayoutCx<'a> {
    pub fn font(&mut self, style: &ComputedStyle) -> FontId {
        let italic = style.font_style.is_slanted();
        let key = (Rc::as_ptr(&style.font_family) as *const u8 as usize, style.font_weight, italic, style.inherited.font.address());
        if let Some((_, font)) = self.last_font.filter(|(k, _)| *k == key) {
            return font;
        }
        let id = match self.fonts.get(&key) {
            Some(f) => *f,
            None => {
                let id = crate::font::font_of(self.text, style);
                self.fonts.insert(key, id);
                id
            }
        };
        self.last_font = Some((key, id));
        id
    }

    pub fn metrics(&mut self, style: &ComputedStyle) -> FontMetrics {
        let font = self.font(style);
        let key = (font, style.font_size.to_bits());
        if let Some(m) = self.metrics.get(&key) {
            return *m;
        }
        let m = style.line_metrics(self.text.metrics(font, style.font_size));
        self.metrics.insert(key, m);
        m
    }

    /// The metrics of a font on the lines of a block container. `central`: the baseline of the lines is the center line of
    /// the text (`inline::is_central`).
    pub fn metrics_on(&mut self, style: &ComputedStyle, central: bool) -> FontMetrics {
        let m = self.metrics(style);
        let height = m.ascent + m.descent;
        // The side under the text has the smaller number of whole pixels.
        let under = (height / 2.0 * style.inherited.pixels + 0.001).floor() / style.inherited.pixels;
        if central { FontMetrics { ascent: height - under, descent: under, ..m } } else { m }
    }

    /// The used line height of a box with this style.
    pub fn line_height(&mut self, style: &ComputedStyle) -> f32 {
        match style.line_height {
            LineHeight::Normal => {
                let m = self.metrics(style);
                m.ascent + m.descent + m.line_gap
            }
            _ => layout_unit(style.line_height_px(0.0)),
        }
    }

    /// The width of text on one line, with `letter-spacing` and `word-spacing`.
    pub fn measure(&mut self, style: &ComputedStyle, text: &str) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        if style.space.is_vertical() && !(text.is_ascii() && crate::writing::text_flow(style, 'A') != crate::writing::TextFlow::Upright) {
            // Vertical text: the length of the text along the line. An upright character has a cell with the
            // height of the font size. Sideways text has the width that it has in a horizontal line.
            let mut sum = 0.0;
            for (from, to, flow) in crate::writing::flow_runs(style, text) {
                let part = &text[from..to];
                sum += if flow == crate::writing::TextFlow::Upright {
                    let spaces = part.chars().filter(|c| *c == ' ' || *c == '\u{00A0}').count() as f32;
                    crate::writing::cells(part) as f32 * (style.font_size + style.letter_spacing) + spaces * style.word_spacing
                } else {
                    self.measure_run(style, part)
                };
            }
            return sum;
        }
        self.measure_run(style, text)
    }

    /// The width of text that has the form of horizontal text.
    fn measure_run(&mut self, style: &ComputedStyle, text: &str) -> f32 {
        let font = self.font(style);
        // The table keeps the widths of words. A long text does not come again, and the parts of a long word
        // that breaks between its characters would fill the table with copies of the word.
        const LONGEST: usize = 256;
        let base = if text.len() > LONGEST {
            self.text.measure(font, style.font_size, text)
        } else {
            let cache = self.widths.entry((font, style.font_size.to_bits())).or_default();
            match cache.get(text) {
                Some(w) => *w,
                None => {
                    let w = self.text.measure(font, style.font_size, text);
                    // The table of the widths lives to the end of the pass.
                    let bytes = text.len() + std::mem::size_of::<(String, f32)>() + meter::BLOCK;
                    meter::add(bytes);
                    self.widths_bytes += bytes;
                    cache.insert(text.to_string(), w);
                    w
                }
            }
        };
        let mut extra = 0.0;
        if style.letter_spacing != 0.0 {
            extra += style.letter_spacing * text.chars().count() as f32;
        }
        if style.word_spacing != 0.0 {
            extra += style.word_spacing * text.chars().filter(|c| *c == ' ' || *c == '\u{00A0}').count() as f32;
        }
        base + extra
    }

    pub fn dims(&self, style: &ComputedStyle, cb_width: f32) -> Dims {
        Dims { border: style.border_widths(), padding: style.padding(cb_width), margin: style.margin(cb_width) }
    }

    /// Makes an empty box fragment at (0, 0) with the size of the content box plus padding and border.
    pub fn make_box(&self, b: &LayoutBox, content: GSize, dims: &Dims, role: &'static str) -> Fragment {
        crate::work::layout_box();
        Fragment::new_box(
            Rect::new(0.0, 0.0, content.width + dims.bp_h(), content.height + dims.bp_v()),
            BoxFrag {
                style: b.style.clone(),
                node: b.node,
                border: dims.border,
                padding: dims.padding,
                margin: dims.margin,
                inset: Edges::default(),
                content: BoxContent::None,
                inline: false,
                first_baseline: None,
                last_baseline: None,
        end_baseline: None,
        flow_end: (0.0, 0.0),
        tracks: None,
                overflow: Rect::default(),
                sticky: Default::default(),
                flow: Default::default(),
                order: b.order,
                slice: None,
                role,
                paint: Default::default(),
            },
        )
    }

    /// Changes a width of the style to the width of the content box. The scroll bars of `crate::bars` take their space
    /// from it.
    fn inner_width(style: &ComputedStyle, v: f32, dims: &Dims) -> f32 {
        match style.box_sizing {
            BoxSizing::ContentBox => Self::without_bars(v, style.bars.horizontal()),
            BoxSizing::BorderBox => (v - dims.bp_h()).max(0.0),
        }
    }

    /// The same for a height.
    fn inner_height(style: &ComputedStyle, v: f32, dims: &Dims) -> f32 {
        match style.box_sizing {
            BoxSizing::ContentBox => Self::without_bars(v, style.bars.vertical()),
            BoxSizing::BorderBox => (v - dims.bp_v()).max(0.0),
        }
    }

    fn without_bars(v: f32, bars: f32) -> f32 {
        if bars > 0.0 { (v - bars).max(0.0) } else { v }
    }

    /// The content-box width of `stretch` (CSS Sizing 4): the margin box has the width of the containing block. An
    /// `auto` margin is zero. An absolutely positioned box has the space between its offsets.
    fn stretch_width(style: &ComputedStyle, cb_width: f32, dims: &Dims) -> f32 {
        let offsets = if style.is_out_of_flow() { style.left.or_zero(cb_width) + style.right.or_zero(cb_width) } else { 0.0 };
        (cb_width - offsets - dims.margin.horizontal() - dims.bp_h()).max(0.0)
    }

    /// The content-box height of `stretch`.
    fn stretch_height(style: &ComputedStyle, cb_height: f32, dims: &Dims) -> f32 {
        let offsets = if style.is_out_of_flow() { style.top.or_zero(cb_height) + style.bottom.or_zero(cb_height) } else { 0.0 };
        (cb_height - offsets - dims.margin.vertical() - dims.bp_v()).max(0.0)
    }

    /// The content-box width of a width property, if it is a length, a percentage, or `stretch`.
    fn width_of(style: &ComputedStyle, size: &Size, cb_width: f32, dims: &Dims) -> Option<f32> {
        match size {
            Size::Stretch => Some(Self::stretch_width(style, cb_width, dims)),
            Size::Calc(c) if c.basis == SizeBasis::Stretch => Some(c.used(Self::stretch_width(style, cb_width, dims), Some(cb_width), dims.bp_h(), style.box_sizing)),
            _ => size.resolve(Some(cb_width)).map(|v| Self::inner_width(style, v, dims)),
        }
    }

    /// The content-box height of a height property, if it is definite.
    fn height_of(style: &ComputedStyle, size: &Size, cb_height: Option<f32>, dims: &Dims) -> Option<f32> {
        match size {
            Size::Stretch => cb_height.map(|h| Self::stretch_height(style, h, dims)),
            Size::Calc(c) if c.basis == SizeBasis::Stretch => cb_height.map(|h| c.used(Self::stretch_height(style, h, dims), cb_height, dims.bp_v(), style.box_sizing)),
            _ => size.resolve(cb_height).map(|v| Self::inner_height(style, v, dims)),
        }
    }

    /// The specified content-box width, if it is a length, a percentage, or `stretch`.
    pub fn definite_width(&self, style: &ComputedStyle, cb_width: f32, dims: &Dims) -> Option<f32> {
        Self::width_of(style, &style.width, cb_width, dims).map(|v| v.max(0.0))
    }

    /// The specified content-box height, if it is definite.
    pub fn definite_height(&self, style: &ComputedStyle, cb_height: Option<f32>, dims: &Dims) -> Option<f32> {
        let stretch = matches!(style.height, Size::Stretch | Size::Calc(CalcSize { basis: SizeBasis::Stretch, .. }));
        if stretch && cb_height.is_some() {
            self.read_context();
        }
        let cb_height = cb_height.filter(|_| !self.base_passed || !stretch);
        Self::height_of(style, &style.height, cb_height, dims).map(|v| v.max(0.0))
    }

    /// The content-box height that `aspect-ratio` gives to a box with a known content-box width and without a
    /// definite height. The ratio is the ratio of the box that `box-sizing` names.
    pub fn ratio_height(&self, style: &ComputedStyle, content_w: f32, cb_height: Option<f32>, dims: &Dims) -> Option<f32> {
        let ratio = Ratio::of_style(style)?;
        if self.definite_height(style, cb_height, dims).is_some() {
            return None;
        }
        Some(ratio.height(content_w, dims))
    }

    /// The content-box width that `aspect-ratio` gives to a box with a definite height and with `width: auto`, or with
    /// `width: stretch` for which no containing block is known.
    pub fn ratio_width(&self, style: &ComputedStyle, cb_height: Option<f32>, dims: &Dims) -> Option<f32> {
        let ratio = Ratio::of_style(style)?;
        if !matches!(style.width, Size::Auto | Size::Stretch) {
            return None;
        }
        let height = self.clamp_height(style, self.definite_height(style, cb_height, dims)?, cb_height, dims);
        Some(ratio.width(height, dims))
    }

    /// The width `w` of a box with a ratio and an `auto` height, with the limits of the height: `min-height` and
    /// `max-height` limit the width through the ratio (CSS Sizing 4, section 5.1).
    pub(super) fn limit_by_ratio(&self, style: &ComputedStyle, w: f32, cb_height: Option<f32>, dims: &Dims) -> f32 {
        let Some(ratio) = Ratio::of_style(style).filter(|_| style.height.is_auto()) else { return w };
        let limit = |size| Self::height_of(style, size, cb_height, dims).map(|h| ratio.width(h.max(0.0), dims));
        let w = limit(&style.max_height).map_or(w, |max| w.min(max));
        limit(&style.min_height).map_or(w, |min| w.max(min))
    }

    /// `ratio_width` for a box that is not replaced. The automatic minimum width of such a box is its min-content
    /// width (CSS Sizing 4, section 5.2).
    fn ratio_box_width(&mut self, b: &'a LayoutBox, cb_height: Option<f32>, dims: &Dims) -> Option<f32> {
        let w = self.ratio_width(&b.style, cb_height, dims)?;
        let height = self.own_height(&b.style, cb_height, dims);
        let least = if b.style.min_width.is_auto() && !b.style.scrolls() { self.intrinsic_in(b, height).0 } else { 0.0 };
        Some(w.max(least))
    }

    /// The content-box height that `aspect-ratio` gives to a flex container or to a grid. It is not less than the
    /// height of the content, unless the box clips its content.
    fn container_ratio_height(&mut self, b: &'a LayoutBox, content_w: f32, cb: Cb, height: BoxHeight, dims: &Dims) -> Option<f32> {
        let style = &b.style;
        let h = match height {
            BoxHeight::Content => Ratio::of_style(style)?.height(content_w, dims),
            _ => self.ratio_height(style, content_w, cb.height, dims)?,
        };
        let content = if !style.scrolls() && style.min_height.is_auto() {
            self.begin_measure();
            let frag = if b.kind == BoxKind::Flex { flex::layout(self, b, content_w, cb, BoxHeight::Content) } else { grid::layout(self, b, content_w, cb, BoxHeight::Content) };
            self.end_measure();
            frag.rect.height - dims.bp_v()
        } else {
            0.0
        };
        // The size that the ratio gives is the size that a content keyword names.
        Some(if height == BoxHeight::Content { h.max(content) } else { Self::clamp_height_in(style, h.max(content), Some(h), cb.height, dims) })
    }

    /// True if the layout of the content of a box is different when the height of the box is definite: a
    /// descendant has a height with a percentage, or an item of a flex container gets its width from its height.
    /// The answer is true for some boxes without such a difference: they get one more layout.
    pub(super) fn reads_height(&mut self, b: &LayoutBox) -> bool {
        let key = b as *const LayoutBox;
        if let Some(v) = self.height_readers.get(&key) {
            return *v;
        }
        let own = LayoutCx::reads_own_height(b);
        // `flex-basis` applies only to a flex item, and it reads the height only in a column.
        let column = b.kind == BoxKind::Flex && !flex::is_row(&b.style);
        // A block child in the flow of a block container is the containing block of its content. If its height does
        // not read the height of `b`, its content does not read it either (CSS 2.2, section 10.5). The percentages
        // ignore an anonymous block (section 9.2.1.1), and in quirks mode they go through a block (`base_through`).
        let stops = b.kind == BoxKind::Block && !self.in_quirks() && !b.has_inline_children();
        let v = own || crate::guard::stack_low() || b.children.iter().any(|c| {
            let s = &c.style;
            [&s.height, &s.min_height, &s.max_height, &s.top, &s.bottom].into_iter().any(Size::needs_base)
                || (column && s.flex_basis.needs_base())
                || c.kind == BoxKind::Orthogonal
                || (b.kind == BoxKind::Flex && self.ratio(c).is_some())
                || (!(stops && c.node.is_some() && !c.is_out_of_flow()) && self.reads_height(c))
        });
        self.height_readers.insert(key, v);
        v
    }

    /// True for a container with a percentage of its own height in its gap or in its rows.
    fn reads_own_height(b: &LayoutBox) -> bool {
        matches!(b.kind, BoxKind::Flex | BoxKind::Grid) && (b.style.row_gap.has_percent() || (b.kind == BoxKind::Grid && grid::percent_rows(&b.style)))
    }

    /// The content-box width that a content keyword gives to a box (CSS Sizing 3, section 3.2). `available` is the
    /// width that the margin box can have: `fit-content` reads it. `fit-content(L)` reads its limit, which is a
    /// width of the box that `box-sizing` names. `size` is not `auto` and not a length.
    pub fn keyword_width(&mut self, b: &'a LayoutBox, size: &Size, available: f32, cb_width: f32, dims: &Dims) -> f32 {
        self.keyword_width_in(b, size, available, cb_width, None, dims)
    }

    /// The content-box width of a minimum, of a maximum, or of `flex-basis` with a keyword. `calc-size()` gives the width
    /// from the width of its basis. The basis `auto` of a minimum is `auto`, and a percentage has the base `cb_width`.
    pub(super) fn limit_width(&mut self, b: &'a LayoutBox, size: &Size, auto: f32, available: f32, cb_width: f32, dims: &Dims) -> f32 {
        let Size::Calc(c) = size else { return self.keyword_width(b, size, available, cb_width, dims) };
        let base = if c.basis == SizeBasis::Auto { auto } else { self.keyword_width(b, &c.keyword(), available, cb_width, dims) };
        c.used(base, Some(cb_width), dims.bp_h(), b.style.box_sizing)
    }

    /// `keyword_width` for a box with the content-box height `height`, if it is definite.
    fn keyword_width_in(&mut self, b: &'a LayoutBox, size: &Size, available: f32, cb_width: f32, height: Option<f32>, dims: &Dims) -> f32 {
        let (min, max) = self.intrinsic_in(b, height);
        match size {
            Size::MinContent => min,
            Size::MaxContent => max,
            Size::FitContentFn(lp) => {
                let limit = Self::inner_width(&b.style, lp.resolve(cb_width).max(0.0), dims);
                min.max(limit).min(max).max(0.0)
            }
            _ => min.max(available - dims.bp_h() - dims.margin.horizontal()).min(max).max(0.0),
        }
    }

    /// Applies `min-width` and `max-width` to a content-box width.
    pub fn clamp_width(&mut self, b: &'a LayoutBox, w: f32, cb_width: f32, dims: &Dims) -> f32 {
        let style = &b.style;
        let mut w = w;
        // `fit-content` is the max-content width, but not more than the width that is available in the
        // containing block, and not less than the min-content width (CSS Sizing 3, section 2.1).
        match &style.max_width {
            size if size.is_given() => w = w.min(Self::width_of(style, size, cb_width, dims).unwrap_or(w)),
            Size::Auto => {}
            kw => w = w.min(self.limit_width(b, kw, f32::INFINITY, cb_width, cb_width, dims)),
        }
        match &style.min_width {
            size if size.is_given() => w = w.max(Self::width_of(style, size, cb_width, dims).unwrap_or(w)),
            Size::Auto => {}
            kw => w = w.max(self.limit_width(b, kw, 0.0, cb_width, cb_width, dims)),
        }
        w.max(0.0)
    }

    /// Applies the limits of the width that are lengths: no percentage, no keyword, and no `stretch`.
    fn clamp_by_lengths(style: &ComputedStyle, w: f32, dims: &Dims) -> f32 {
        let limit = |size: &Size| match size {
            Size::Lp(lp) if !lp.has_percent() => Some(Self::inner_width(style, lp.px, dims)),
            _ => None,
        };
        w.min(limit(&style.max_width).unwrap_or(f32::INFINITY)).max(limit(&style.min_width).unwrap_or(0.0)).max(0.0)
    }

    /// The width and the height that size containment gives to the content of a box, in place of the size of the
    /// content (CSS Containment 2, section 3.1). `None`: the content gives the size.
    /// The rows and the columns of a text control, and the rows of a `select`, are not content.
    pub(super) fn contained(&self, b: &LayoutBox) -> (Option<f32>, Option<f32>) {
        let (mut w, mut h) = b.style.contained_size(b.kind == BoxKind::Inline);
        if b.children.is_empty() && (b.kind == BoxKind::Grid || b.style.is_multicol()) {
            // The tracks and the columns give the size of a box without content (`LayoutBox::empty`).
            w = w.filter(|_| b.style.contain_intrinsic_width.length.is_some());
            h = h.filter(|_| b.style.contain_intrinsic_height.length.is_some());
        }
        match &b.control {
            Some(Control::TextInput { .. } | Control::TextArea { .. }) => (None, None),
            Some(Control::Select { .. }) => (w, None),
            _ => (w, h),
        }
    }

    /// The content-box height of a box without a definite height, from the height `content` of its content:
    /// `calc-size()` gives the height from `content`, and `min-height` and `max-height` apply.
    /// A box with size containment has the height of `contain-intrinsic-height`.
    pub fn auto_height(&self, b: &LayoutBox, content: f32, cb_height: Option<f32>, dims: &Dims) -> f32 {
        let style = &b.style;
        let content = self.contained(b).1.unwrap_or(content);
        let h = match &style.height {
            Size::Calc(c) => c.used(content, cb_height, dims.bp_v(), style.box_sizing),
            _ => content,
        };
        Self::clamp_height_in(style, h, Some(content), cb_height, dims)
    }

    /// The content-box height of a box before the layout of its content, if it is known.
    pub(super) fn known_height(&self, style: &ComputedStyle, height: BoxHeight, cb_height: Option<f32>, dims: &Dims) -> Option<f32> {
        match height {
            BoxHeight::Style => self.own_height(style, cb_height, dims),
            _ => height.value(),
        }
    }

    /// `auto_height` for a box that `layout_box` lays out with `height`.
    pub(super) fn content_height(&self, b: &LayoutBox, height: BoxHeight, content: f32, cb_height: Option<f32>, dims: &Dims) -> f32 {
        match height {
            BoxHeight::Content => self.contained(b).1.unwrap_or(content),
            _ => self.auto_height(b, content, cb_height, dims),
        }
    }

    /// Applies `min-height` and `max-height` to a content-box height.
    pub fn clamp_height(&self, style: &ComputedStyle, h: f32, cb_height: Option<f32>, dims: &Dims) -> f32 {
        Self::clamp_height_in(style, h, None, cb_height, dims)
    }

    /// `clamp_height` for a height that the box around `b` decided, as the stretch. A limit with a content keyword needs the
    /// height of the content at the content-box width `width`.
    pub(super) fn clamp_forced(&mut self, b: &'a LayoutBox, h: f32, width: f32, cb: Cb, dims: &Dims) -> f32 {
        let content = reads_content(&b.style).then(|| {
            self.begin_measure();
            let content = self.layout_box(b, width, cb, BoxHeight::Content).rect.height - dims.bp_v();
            self.end_measure();
            content
        });
        Self::clamp_height_in(&b.style, h, content, cb.height, dims)
    }

    /// `clamp_height` for a box whose content has the height `content`: the limits with a content keyword read it.
    pub(super) fn clamp_height_in(style: &ComputedStyle, h: f32, content: Option<f32>, cb_height: Option<f32>, dims: &Dims) -> f32 {
        let limit = |size: &Size| match size.of_content() {
            // `auto` of a minimum is zero here. The automatic minimum of a flex item is in `flex.rs`.
            Some(c) => content.map(|v| if c.basis == SizeBasis::Auto { 0.0 } else { v }).map(|v| c.used(v, Some(cb_height.unwrap_or(0.0)), dims.bp_v(), style.box_sizing)),
            None => Self::height_of(style, size, cb_height, dims),
        };
        let mut h = h;
        if let Some(max) = limit(&style.max_height) {
            h = h.min(max);
        }
        if let Some(min) = limit(&style.min_height) {
            h = h.max(min);
        }
        h.max(0.0)
    }

    /// The intrinsic size of a replaced element in the space of the style of its box: width, height. In a
    /// vertical formatting context, the width of that space is the height of the picture.
    fn replaced_intrinsic(&self, b: &LayoutBox, r: &Replaced) -> (f32, f32) {
        let (w, h) = self.viewed_size(b, r);
        let (w, h) = if b.style.space.is_vertical() { (h, w) } else { (w, h) };
        let contained = self.contained(b);
        (contained.0.unwrap_or(w), contained.1.unwrap_or(h))
    }

    /// The natural size of a replaced element with the zoom.
    fn natural_size(&self, r: &Replaced, zoom: f32) -> (f32, f32) {
        let (w, h) = self.replaced_physical(r);
        (w * zoom, h * zoom)
    }

    /// `natural_size`, or the size of the part of the image that `object-view-box` selects.
    fn viewed_size(&self, b: &LayoutBox, r: &Replaced) -> (f32, f32) {
        let size = self.natural_size(r, b.style.used_zoom());
        match r {
            Replaced::Image { info: Some(_), .. } | Replaced::Canvas(..) => crate::paint::build::view_box(&b.style, size).map_or(size, |v| (v.width, v.height)),
            _ => size,
        }
    }

    /// The intrinsic size of a replaced element on the screen: width, height.
    fn replaced_physical(&self, r: &Replaced) -> (f32, f32) {
        match r {
            Replaced::Image { info: Some(info), density } => (info.width as f32 / density, info.height as f32 / density),
            Replaced::Image { info: None, .. } => (24.0, 24.0),
            // A side that the element does not give comes from the ratio or from the default object size.
            Replaced::Svg { width, height, ratio } => match (*width, *height, *ratio) {
                (Some(w), Some(h), _) => (w, h),
                (Some(w), None, Some(r)) => (w, w / r),
                (Some(w), None, None) => (w, 150.0),
                (None, Some(h), Some(r)) => (h * r, h),
                (None, Some(h), None) => (300.0, h),
                (None, None, Some(r)) => (300.0, 300.0 / r),
                (None, None, None) => (300.0, 150.0),
            },
            Replaced::BrokenIcon => tree::BROKEN_ICON,
            Replaced::Check { .. } => (13.0, 13.0),
            Replaced::Empty(w, h) | Replaced::Canvas(w, h) | Replaced::Control(w, h) => (*w, *h),
            Replaced::Slider => (129.0, 16.0),
            Replaced::ColorWell => (0.0, 0.0),
        }
    }

    /// The used content-box size of a replaced element (CSS 2.2 sections 10.3.2, 10.6.2, and 10.4).
    pub fn replaced_size(&self, b: &LayoutBox, r: &Replaced, cb: Cb, dims: &Dims) -> GSize {
        let fill = (cb.width - dims.bp_h() - dims.margin.horizontal()).max(0.0);
        self.replaced_size_in(b, r, cb, dims, fill)
    }

    /// True for a replaced element with a ratio and without a natural size: an SVG image with only a view box.
    pub(super) fn ratio_only(&self, b: &LayoutBox, r: &Replaced) -> bool {
        match r {
            _ if self.contained(b).0.is_some() => false,
            Replaced::Svg { width: None, height: None, ratio: Some(_) } => true,
            Replaced::Image { info: Some(info), .. } => info.ratio_only,
            _ => false,
        }
    }

    /// The preferred aspect ratio of a box.
    pub(super) fn ratio(&self, b: &LayoutBox) -> Option<Ratio> {
        match &b.kind {
            BoxKind::Replaced(r) => self.replaced_ratio(b, r),
            _ => Ratio::of_style(&b.style),
        }
    }

    /// The preferred aspect ratio of a replaced element.
    fn replaced_ratio(&self, b: &LayoutBox, r: &Replaced) -> Option<Ratio> {
        let style = &b.style;
        let contained = self.contained(b).0.is_some();
        let (iw, ih) = if contained { self.viewed_size(b, r) } else { self.replaced_intrinsic(b, r) };
        // The box of an image that is not loaded has a default size, but no ratio.
        let missing = matches!(r, Replaced::Image { info: None, .. } | Replaced::Control(..) | Replaced::Slider | Replaced::Check { .. });
        let ratio = if iw > 0.0 && ih > 0.0 && !missing { Some(iw / ih) } else { None };
        let ratio = match r {
            // Size containment takes the ratio of the content away. The attributes of a canvas give an `aspect-ratio`
            // to the element (HTML Standard, section 15.4.3).
            Replaced::Canvas(..) if contained => ratio.map(|r| if style.space.is_vertical() { 1.0 / r } else { r }),
            _ if contained => None,
            Replaced::Svg { ratio, .. } if style.space.is_vertical() => ratio.map(|r| 1.0 / r),
            Replaced::Svg { ratio, .. } => *ratio,
            _ => ratio,
        };
        // `aspect-ratio` replaces the ratio of the content, unless it has `auto` and the content has a ratio.
        let natural = ratio.map(|value| Ratio { value, sizing: BoxSizing::ContentBox });
        match style.aspect_ratio {
            AspectRatio { auto: true, .. } if natural.is_some() => natural,
            ratio if ratio.ratio().is_some() => Ratio::of_style(style),
            _ => natural,
        }
    }

    /// `replaced_size`, with the width `fill` for an `auto` width of a box that has only a ratio.
    fn replaced_size_in(&self, b: &LayoutBox, r: &Replaced, cb: Cb, dims: &Dims, fill: f32) -> GSize {
        let w_spec = self.definite_width(&b.style, cb.width, dims);
        let h_spec = self.definite_height(&b.style, cb.height, dims);
        self.replaced_size_of(b, r, cb, dims, fill, (w_spec, h_spec), (true, true))
    }

    /// The size of a replaced element with the content-box width and the content-box height of `spec`. `None` is
    /// `auto`. `limits` says if the limits of the width and of the height apply.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn replaced_size_of(&self, b: &LayoutBox, r: &Replaced, cb: Cb, dims: &Dims, fill: f32, spec: (Option<f32>, Option<f32>), limits: (bool, bool)) -> GSize {
        let style = &b.style;
        let content = r;
        let (iw, ih) = self.replaced_intrinsic(b, r);
        let ratio = self.replaced_ratio(b, r);
        let of_width = |size| Self::width_of(style, size, cb.width, dims).filter(|_| limits.0);
        let min_w = of_width(&style.min_width).unwrap_or(0.0);
        let max_w = of_width(&style.max_width).unwrap_or(f32::INFINITY).max(min_w);
        // The height that a content keyword of a limit names: the height without a height property and without limits.
        let auto_w = if self.ratio_only(b, content) { fill } else { iw };
        let natural = ratio.map_or(ih, |r| r.height(spec.0.unwrap_or(auto_w).clamp(min_w, max_w), dims));
        let of_height = |size: &Size| match size.of_content().filter(|c| c.basis != SizeBasis::Auto) {
            Some(c) => Some(c.used(natural, cb.height, dims.bp_v(), style.box_sizing)),
            None => Self::height_of(style, size, self.real_base(cb.height), dims),
        }
        .filter(|_| limits.1);
        let min_h = of_height(&style.min_height).unwrap_or(0.0);
        let max_h = of_height(&style.max_height).unwrap_or(f32::INFINITY).max(min_h);
        let (mut w, mut h) = match (spec.0, spec.1, ratio) {
            (Some(w), Some(h), _) => return GSize::new(w.clamp(min_w, max_w), h.clamp(min_h, max_h)),
            (Some(w), None, Some(r)) => {
                let w = w.clamp(min_w, max_w);
                return GSize::new(w, r.height(w, dims).clamp(min_h, max_h));
            }
            (None, Some(h), Some(r)) => {
                let h = h.clamp(min_h, max_h);
                return GSize::new(r.width(h, dims).clamp(min_w, max_w), h);
            }
            (Some(w), None, None) => (w, ih),
            (None, Some(h), None) => (iw, h),
            (None, None, Some(r)) if self.ratio_only(b, content) => (fill, r.height(fill, dims)),
            // `aspect-ratio` gives the height from the natural width.
            (None, None, Some(r)) if style.aspect_ratio.ratio().is_some() || self.contained(b).0.is_some() => (iw, r.height(iw, dims)),
            (None, None, _) => (iw, ih),
        };
        // Both sizes are `auto`: the limits keep the ratio where they can.
        if let Some(r) = ratio {
            if w > max_w {
                w = max_w;
                h = r.height(w, dims);
            }
            if h > max_h {
                h = max_h;
                w = r.width(h, dims);
            }
            if w < min_w {
                w = min_w;
                h = r.height(w, dims);
            }
            if h < min_h {
                h = min_h;
                w = r.width(h, dims);
            }
        }
        GSize::new(w.clamp(min_w, max_w), h.clamp(min_h, max_h))
    }

    /// The definite content-box height that the style gives, with its limits.
    pub(super) fn own_height(&self, style: &ComputedStyle, cb_height: Option<f32>, dims: &Dims) -> Option<f32> {
        self.definite_height(style, cb_height, dims).map(|h| self.clamp_height(style, h, cb_height, dims))
    }

    /// The min-content and max-content widths of the content box of a box. The `width` property is not read.
    pub fn intrinsic(&mut self, b: &'a LayoutBox) -> (f32, f32) {
        self.intrinsic_in(b, None)
    }

    /// `intrinsic` for a box with the content-box height `height`, if the caller knows that it is definite: an
    /// image with `height: 100%` in the box gets its width from this height.
    pub fn intrinsic_in(&mut self, b: &'a LayoutBox, height: Option<f32>) -> (f32, f32) {
        crate::work::layout_box();
        let height = height.or_else(|| {
            let dims = self.dims(&b.style, 0.0);
            self.own_height(&b.style, None, &dims)
        });
        // Most boxes have the same widths with each height: they have one entry in the table.
        let height = height.filter(|_| matches!(b.kind, BoxKind::Replaced(_)) || self.reads_height(b));
        let bits = height.map(f32::to_bits);
        let context = self.context();
        // A result that read no state of the layout around the box has the key `ANY_CONTEXT`.
        let asked = [(b as *const LayoutBox, bits, ANY_CONTEXT), (b as *const LayoutBox, bits, context)];
        if let Some(&(v, unkept, reads)) = asked.iter().find_map(|k| self.intrinsic.get(k)) {
            self.unkept.set(self.unkept.get() || unkept);
            self.reads.set(self.reads.get() || reads);
            return v;
        }
        let kept = self.kept_key(b, height, context);
        let table = self.kept.as_ref();
        if let Some((v, reads)) = kept.and_then(|(node, k)| {
            let table = table?;
            let any = kept::Key { context: ANY_CONTEXT, ..k };
            table.get(node, &any).map(|v| (v, false)).or_else(|| table.get(node, &k).map(|v| (v, true)))
        }) {
            self.intrinsic.insert(asked[usize::from(reads)], (v, false, reads));
            self.reads.set(self.reads.get() || reads);
            return v;
        }
        crate::work::intrinsic();
        let outer = (self.unkept.replace(false), self.reads.replace(false));
        let stops = crate::guard::stops();
        let in_item = self.enter_item(b);
        let mut v = self.compute_intrinsic(b, height);
        self.in_item = in_item;
        if matches!(b.control, Some(Control::Content | Control::TextInput { cols: None })) {
            // An empty control has room for the caret.
            v = (v.0.max(1.0), v.1.max(1.0));
        }
        // A result that the stack guard cut depends on the depth of the call.
        let unkept = self.unkept.get() || crate::guard::stops() != stops;
        let reads = self.reads.get();
        self.unkept.set(outer.0 || unkept);
        self.reads.set(outer.1 || reads);
        self.intrinsic.insert(asked[usize::from(reads)], (v, unkept, reads));
        if let (false, Some((node, k)), Some(table)) = (unkept, kept, self.kept.as_mut()) {
            let k = if reads { k } else { kept::Key { context: ANY_CONTEXT, ..k } };
            table.put(node, k, v);
        }
        v
    }

    /// Records that the layout read the state of the layout around the box in work (`context`).
    fn read_context(&self) {
        self.reads.set(true);
    }

    /// The state of the layout around a box that its intrinsic widths read: the box is in a cell, a flex container, or a
    /// grid (`in_item`), the base of the percentage heights (`base_passed`), and what the children of a cell read (`cell`).
    fn context(&self) -> u64 {
        let replaced = self.cell.replaced.map_or(0, |h| u64::from(h.to_bits()) << 32 | 8);
        replaced | u64::from(self.in_item) | u64::from(self.base_passed) << 1 | u64::from(self.cell.measure) << 2
    }

    /// The element and the key of the entry of a box in `kept`. `None`: the box has no entry. Only the boxes of
    /// elements whose content is their own, in a horizontal flow, have one.
    fn kept_key(&mut self, b: &LayoutBox, height: Option<f32>, context: u64) -> Option<(crate::dom::NodeId, kept::Key)> {
        let table = self.kept.as_mut()?;
        let node = b.node.filter(|_| !b.outside && b.cut == (false, false) && b.style.space == Mode::Htb && !std::ptr::eq(b, self.root))?;
        // A box that anchor positioning places reads the places of other boxes.
        if crate::css::math::has_anchor_functions() && (anchor::is_anchored(b) || b.style.has_anchor_lengths()) {
            return None;
        }
        let kind = match b.kind {
            BoxKind::Block => 1,
            BoxKind::Flex => 2,
            BoxKind::Grid => 3,
            BoxKind::Table => 4,
            BoxKind::Cell => 5,
            BoxKind::Caption => 6,
            BoxKind::Orthogonal => 7,
            _ => return None,
        };
        // The copy of a box with size containment has the element and the kind of the box, and no children.
        let tag = kind | u8::from(b.children.is_empty()) << 4;
        let owner = self.owners.entry((node, tag)).or_insert(b as *const LayoutBox);
        if !std::ptr::eq(*owner, b) {
            *owner = std::ptr::null();
            table.forget(node);
            return None;
        }
        Some((node, kept::Key { tag, height: height.map(f32::to_bits), context }))
    }

    /// Sets `in_item` for the content of a box. The result is the old value.
    fn enter_item(&mut self, b: &LayoutBox) -> bool {
        let old = self.in_item;
        self.in_item |= matches!(b.kind, BoxKind::Cell | BoxKind::Flex | BoxKind::Grid);
        old
    }

    fn compute_intrinsic(&mut self, b: &'a LayoutBox, height: Option<f32>) -> (f32, f32) {
        if crate::guard::stack_low() {
            return (0.0, 0.0);
        }
        if let (Some(w), _) = self.control_size(b) {
            return (w, w);
        }
        // Size containment: the content of a box does not change its width. A grid keeps its tracks and a multi-column
        // container keeps its columns. The box in an orthogonal flow has its own style.
        if let Some(empty) = b.empty.as_ref().filter(|_| b.style.contain_intrinsic_width.length.is_none()) {
            return self.compute_intrinsic(empty, height);
        }
        if let (Some(w), false) = (self.contained(b).0, matches!(b.kind, BoxKind::Replaced(_) | BoxKind::Orthogonal)) {
            return (w, w);
        }
        match &b.kind {
            // A replaced element with a ratio and no natural size adds only the width that a minimum size gives.
            // CSS Sizing 3, section 5.1, gives it the width of the initial containing block as its max-content
            // width. No browser does that, and an icon in a float would be as wide as the page.
            BoxKind::Replaced(r) if self.ratio_only(b, r) && b.style.height == Size::Auto && b.style.width == Size::Auto => {
                let dims = self.dims(&b.style, 0.0);
                let min = self.replaced_size_in(b, r, Cb { width: 0.0, height: None }, &dims, 0.0).width;
                (min, min)
            }
            // With a definite height, a percentage in `width` is `auto` for the max-content width.
            BoxKind::Replaced(r) if self.ratio_only(b, r) && b.style.width.needs_base() => {
                let dims = self.dims(&b.style, 0.0);
                let height = self.definite_height(&b.style, None, &dims);
                let ratio = self.replaced_ratio(b, r);
                (0.0, height.map_or(self.replaced_intrinsic(b, r).0, |h| ratio.map_or(0.0, |r| r.width(h, &dims))))
            }
            BoxKind::Replaced(r) => {
                let dims = self.dims(&b.style, 0.0);
                let by_height = height.and_then(|h| Some(self.replaced_ratio(b, r)?.width(h, &dims)));
                // A replaced element with a percentage width or with `stretch` can shrink to zero.
                if b.style.width.needs_base() || b.style.max_width.needs_base() {
                    let natural = by_height.unwrap_or(self.replaced_intrinsic(b, r).0);
                    return (0.0, Self::clamp_by_lengths(&b.style, natural, &dims));
                }
                let w = match by_height {
                    Some(w) if b.style.width.is_auto() => self.clamp_width(b, w, 0.0, &dims),
                    _ => self.replaced_size(b, r, Cb { width: 0.0, height: None }, &dims).width,
                };
                (w, w)
            }
            BoxKind::Orthogonal if parallel(b) => match b.children.first() {
                Some(inner) => self.intrinsic_in(inner, height),
                None => (0.0, 0.0),
            },
            BoxKind::Orthogonal => {
                let w = self.orthogonal_width(b, None);
                (w, w)
            }
            BoxKind::Flex => flex::intrinsic(self, b, height),
            BoxKind::Grid => grid::intrinsic(self, b),
            BoxKind::Table => table::intrinsic(self, b),
            BoxKind::Text(_) | BoxKind::Br | BoxKind::Marker(_) => (0.0, 0.0),
            _ if b.fieldset == Fieldset::Legend => b.children.iter().fold((0.0, 0.0), |(min, max), c| {
                let (cmin, cmax) = self.outer_intrinsic(c);
                (min.max(cmin), max.max(cmax))
            }),
            _ if multicol::applies(b) => {
                let content = self.flow_intrinsic(b, height);
                multicol::intrinsic(&b.style, content)
            }
            _ => self.flow_intrinsic(b, height),
        }
    }

    /// The min-content and max-content widths of the content of a block container.
    fn flow_intrinsic(&mut self, b: &'a LayoutBox, height: Option<f32>) -> (f32, f32) {
        if b.has_inline_children() {
            self.measuring += 1;
            self.sizing += 1;
            let mark = self.abs.len();
            let (min, max) = inline::intrinsic::widths(self, b, height);
            self.abs.truncate(mark);
            self.sizing -= 1;
            self.measuring -= 1;
            (min, max.max(min))
        } else {
            let (mut min, mut max) = (0.0f32, 0.0f32);
            // The floats in a row add their widths for the max-content width.
            let mut floats = FloatRun::default();
            for c in &b.children {
                if c.is_out_of_flow() || matches!(c.kind, BoxKind::Marker(_)) {
                    continue;
                }
                let base = if c.is_floating() { height } else { self.cb_in(&b.style, c, Cb { width: 0.0, height }).height };
                let (cmin, cmax) = self.outer_intrinsic_in(c, base);
                min = min.max(cmin);
                floats.clear(c.style.clear_side());
                if c.is_floating() {
                    floats.add(c.style.float_side(), cmax);
                    max = max.max(floats.width());
                    continue;
                }
                // A box that makes a block formatting context goes next to the floats, and the lines of an
                // anonymous block do too. The content of another block can flow below the floats.
                let beside = block::establishes_bfc(c) || (c.node.is_none() && c.has_inline_children());
                let cmax = if beside && floats.width() > 0.0 {
                    let margin = self.dims(&c.style, 0.0).margin;
                    cmax - margin.horizontal() + floats.left.max(margin.left) + floats.right.max(margin.right)
                } else {
                    cmax
                };
                max = max.max(cmax);
                floats = FloatRun::default();
            }
            (min, max)
        }
    }

    /// The min-content and max-content contributions of a box: the margin box widths.
    pub fn outer_intrinsic(&mut self, b: &'a LayoutBox) -> (f32, f32) {
        self.outer_intrinsic_in(b, None)
    }

    /// `outer_intrinsic` for a box in a containing block with the height `cb_height`, if it is definite.
    pub fn outer_intrinsic_in(&mut self, b: &'a LayoutBox, cb_height: Option<f32>) -> (f32, f32) {
        let dims = self.dims(&b.style, 0.0);
        let height = self.own_height(&b.style, cb_height, &dims).or_else(|| self.base_through(b, cb_height, &dims));
        self.contributions(b, cb_height, height)
    }

    /// The contributions of a box with the content-box height `height`, if it is definite.
    pub(super) fn contributions(&mut self, b: &'a LayoutBox, cb_height: Option<f32>, height: Option<f32>) -> (f32, f32) {
        let style = &b.style;
        let dims = self.dims(style, 0.0);
        if b.kind == BoxKind::Table {
            return table::contributions(self, b, &dims);
        }
        let extra = dims.bp_h() + dims.margin.horizontal();
        // A percentage in a limit of `fit-content()` has no base here: the size is `auto`.
        let limit = |lp: &crate::css::values::LP| (!lp.has_percent()).then(|| Self::inner_width(style, lp.px.max(0.0), &dims));
        let (mut min, mut max) = match &style.width {
            Size::Lp(lp) if !lp.has_percent() => {
                let w = Self::inner_width(style, lp.px.max(0.0), &dims);
                (w, w)
            }
            Size::MinContent => {
                let w = self.intrinsic_in(b, height).0;
                (w, w)
            }
            Size::MaxContent => {
                let w = self.intrinsic_in(b, height).1;
                (w, w)
            }
            Size::FitContentFn(lp) if !lp.has_percent() => {
                let (imin, imax) = self.intrinsic_in(b, height);
                let w = imin.max(limit(lp).unwrap_or(0.0)).min(imax);
                (w, w)
            }
            // `calc-size()`: the calculation for the contributions of its basis.
            Size::Calc(c) if !c.add.has_percent() => {
                let (imin, imax) = self.intrinsic_in(b, height);
                let (lo, hi) = match c.basis {
                    SizeBasis::MinContent => (imin, imin),
                    SizeBasis::MaxContent | SizeBasis::Content => (imax, imax),
                    SizeBasis::Auto | SizeBasis::FitContent | SizeBasis::Stretch => (imin, imax),
                };
                let used = |v: f32| c.used(v, None, dims.bp_h(), style.box_sizing);
                (used(lo).min(used(hi)), used(hi).max(used(lo)))
            }
            _ => match if matches!(b.kind, BoxKind::Replaced(_)) { None } else { self.ratio_box_width(b, cb_height, &dims) } {
                Some(w) => (w, w),
                None => {
                    let (min, max) = self.intrinsic_in(b, height);
                    if matches!(b.kind, BoxKind::Replaced(_)) { (min, max) } else { (min, self.limit_by_ratio(style, max, cb_height, &dims).max(min)) }
                }
            },
        };
        // A replaced element whose `max-width` has a percentage can shrink to zero (CSS Sizing 3, section 5.2.2).
        if matches!(b.kind, BoxKind::Replaced(_)) && style.max_width.needs_base() {
            min = 0.0;
        }
        // The value of a minimum or of a maximum for the two contributions. `fit-content` is each contribution
        // itself: it changes nothing.
        let bound = |cx: &mut Self, size: &Size| match size {
            Size::Lp(lp) => limit(lp).map(|m| (m, m)),
            Size::MinContent => Some(cx.intrinsic_in(b, height).0).map(|m| (m, m)),
            Size::MaxContent => Some(cx.intrinsic_in(b, height).1).map(|m| (m, m)),
            Size::FitContentFn(lp) => limit(lp).map(|l| {
                let (imin, imax) = cx.intrinsic_in(b, height);
                let m = imin.max(l).min(imax);
                (m, m)
            }),
            // `stretch` has no containing block here.
            Size::Auto | Size::FitContent | Size::Stretch => None,
            Size::Calc(c) => match c.basis {
                SizeBasis::Auto | SizeBasis::Stretch => None,
                basis => {
                    let (lo, hi) = cx.intrinsic_in(b, height);
                    let (lo, hi) = match basis {
                        SizeBasis::MinContent => (lo, lo),
                        SizeBasis::FitContent => (lo, hi),
                        _ => (hi, hi),
                    };
                    // A percentage is zero here.
                    let used = |v: f32| c.used(v, Some(0.0), dims.bp_h(), style.box_sizing);
                    Some((used(lo).min(used(hi)), used(hi).max(used(lo))))
                }
            },
        };
        if let Some((a, z)) = bound(self, &style.max_width) {
            min = min.min(a);
            max = max.min(z);
        }
        if let Some((a, z)) = bound(self, &style.min_width) {
            min = min.max(a);
            max = max.max(z);
        }
        (min + extra, max + extra)
    }

    /// The used content-box width of a box that is not in normal block flow: a float, an inline-block,
    /// a positioned box, a table cell content. `available` is the width that the margin box can have.
    pub fn auto_or_specified_width(&mut self, b: &'a LayoutBox, cb: Cb, available: f32, dims: &Dims) -> f32 {
        let style = &b.style;
        if b.kind == BoxKind::Table {
            return table::used_width(self, b, Some(cb.width), cb.height, available, dims);
        }
        if b.kind == BoxKind::Orthogonal && !parallel(b) {
            // The width is the block size of the orthogonal flow: the content gives it.
            let w = match style.width {
                ref w if w.is_given() => self.definite_width(style, cb.width, dims).unwrap_or(0.0),
                _ => self.orthogonal_width(b, Some(cb)),
            };
            return self.clamp_width(b, w, cb.width, dims);
        }
        // `calc-size()`: the width of its basis first, then the calculation.
        let calc = match &style.width {
            Size::Calc(c) if c.basis != SizeBasis::Stretch => Some(c),
            _ => None,
        };
        let height = self.own_height(style, cb.height, dims).or_else(|| self.base_through(b, cb.height, dims));
        let w = match calc.map_or(style.width.clone(), |c| c.keyword()) {
            w if w.is_given() => self.definite_width(style, cb.width, dims).unwrap_or(0.0),
            Size::Auto | Size::FitContent => match self.control_size(b).0.or_else(|| self.ratio_box_width(b, cb.height, dims)) {
                Some(w) => w,
                // The shrink-to-fit width (CSS 2.2, section 10.3.5).
                None => self.keyword_width_in(b, &Size::FitContent, available, cb.width, height, dims),
            },
            kw => self.keyword_width_in(b, &kw, available, cb.width, height, dims),
        };
        let w = calc.map_or(w, |c| c.used(w, Some(cb.width), dims.bp_h(), style.box_sizing));
        self.clamp_width(b, w, cb.width, dims)
    }

    /// Lays out a box that makes its own formatting context, with a known content-box width.
    /// The fragment is at (0, 0). `height` is the content-box height that the caller decided (the stretch, for
    /// example), or `None` if the style gives it.
    pub fn layout_box(&mut self, b: &'a LayoutBox, content_w: f32, cb: Cb, height: impl Into<BoxHeight>) -> Fragment {
        self.layout_box_keeping(b, content_w, cb, height.into(), false)
    }

    fn layout_box_as(&mut self, b: &'a LayoutBox, content_w: f32, cb: Cb, height: BoxHeight) -> Fragment {
        self.layout_box_keeping(b, content_w, cb, height, false)
    }

    /// True if the box in work can get a second layout soon (`layout_box_keeping`).
    pub(super) fn keeps(&self) -> bool {
        self.keep_at != 0 && self.keep_at == self.depth
    }

    /// `layout_box`. If `keep_children` is true, the caller can lay out the box again soon with another input: the
    /// boxes in it that the box lays out with `layout_box` keep their results at their first layout, so that the
    /// second layout of the box gets them without a layout.
    pub(super) fn layout_box_keeping(&mut self, b: &'a LayoutBox, content_w: f32, cb: Cb, height: BoxHeight, keep_children: bool) -> Fragment {
        // The stack is low (`gloria_js::guard`): the box is empty.
        // The same if the pass holds more than its limit (`meter`): the page does not use the result.
        if crate::guard::stack_low() || meter::over() {
            let dims = self.dims(&b.style, cb.width);
            return self.make_box(b, GSize::new(content_w, height.value().unwrap_or(0.0)), &dims, "block");
        }
        let key: BoxKey = (
            b as *const LayoutBox,
            content_w.to_bits(),
            cb.width.to_bits(),
            cb.height.map(f32::to_bits),
            height.key(),
            (self.measuring > 0) as u8 + (self.sizing > 0) as u8 + 4 * u8::from(self.base_passed),
            match b.kind {
                BoxKind::Grid => match self.subgrids.get(&(b as *const LayoutBox)) {
                    // The tracks come from the grid around the box (`subgrid`).
                    Some(e) => {
                        self.unkept.set(true);
                        e.0
                    }
                    None => 0,
                },
                _ => self.trim_of(b).bits(),
            },
        );
        let mark = self.abs.len();
        let seen = match self.boxes.get(&key) {
            Some(Some((frag, abs))) => {
                let frag = frag.clone();
                self.abs.extend(abs.iter().cloned());
                return frag;
            }
            Some(None) => true,
            None => false,
        };
        let keep = seen || self.keeps();
        self.depth += 1;
        let keep_at = self.keep_at;
        if keep_children {
            self.keep_at = self.depth;
        }
        let frag = self.layout_box_now(b, content_w, cb, height);
        (self.keep_at, self.depth) = (keep_at, self.depth - 1);
        let result = keep.then(|| (frag.clone(), self.abs[mark..].to_vec()));
        self.boxes.insert(key, result);
        frag
    }

    /// The work of `layout_box`.
    #[inline(never)]
    fn layout_box_now(&mut self, b: &'a LayoutBox, content_w: f32, cb: Cb, height: BoxHeight) -> Fragment {
        // The box makes a formatting context of its own: a box in it is not a spanner of a container around it.
        let spanners = self.spanners.take();
        let (passed, cell) = (self.base_passed, std::mem::take(&mut self.cell));
        // A block container changes the flag for its content (`layout_block_root`).
        self.base_passed = passed && matches!(b.kind, BoxKind::Replaced(_) | BoxKind::Block);
        let in_item = self.enter_item(b);
        let mut frag = self.layout_box_kind(b, content_w, cb, height);
        self.in_item = in_item;
        self.spanners = spanners;
        (self.base_passed, self.cell) = (passed, cell);
        // The baselines of a scroll container are in its border box. A text field keeps the baseline of its text, as in Chrome.
        if b.style.scrolls() && !matches!(b.control, Some(Control::TextInput { .. })) {
            let h = frag.rect.height.max(0.0);
            if let Some(bf) = frag.as_box_mut() {
                bf.first_baseline = bf.first_baseline.map(|v| v.clamp(0.0, h));
                bf.last_baseline = bf.last_baseline.map(|v| v.clamp(0.0, h));
                bf.end_baseline = bf.end_baseline.map(|v| v.clamp(0.0, h));
            }
        }
        // A box with layout containment has no baseline.
        if b.style.containment(false).has(Contain::LAYOUT) {
            if let Some(bf) = frag.as_box_mut() {
                (bf.first_baseline, bf.last_baseline, bf.end_baseline) = (None, None, None);
            }
        }
        frag
    }

    /// The height of a grid with size containment: its content does not change it, but its tracks give it a height.
    fn contained_height(&mut self, b: &'a LayoutBox, content_w: f32, cb: Cb, height: BoxHeight, dims: &Dims) -> BoxHeight {
        let Some(empty) = b.empty.as_ref().filter(|_| b.kind == BoxKind::Grid && height.value().is_none() && self.contained(b).1.is_some() && b.style.contain_intrinsic_height.length.is_none()) else { return height };
        if height == BoxHeight::Style && self.definite_height(&b.style, cb.height, dims).is_some() {
            return height;
        }
        self.begin_measure();
        let h = self.layout_box_as(empty, content_w, cb, height).rect.height - dims.bp_v();
        self.end_measure();
        // The height from a ratio is definite. Another height is not: the percentages in the content are `auto`.
        if Ratio::of_style(&b.style).is_some() { BoxHeight::Fixed(h) } else { BoxHeight::Loose(h) }
    }

    /// The height of a flex container, a grid, or a multi-column container that fills its containing block in quirks mode
    /// (`quirks`). Content that is higher gives the height.
    fn filled(&mut self, b: &'a LayoutBox, content_w: f32, cb: Cb, height: BoxHeight, dims: &Dims) -> BoxHeight {
        let Some(fill) = self.fill_height(b, cb.height, dims).filter(|_| height == BoxHeight::Style) else { return height };
        self.begin_measure();
        let content = match b.kind {
            BoxKind::Flex => flex::layout(self, b, content_w, cb, BoxHeight::Content),
            BoxKind::Grid => grid::layout(self, b, content_w, cb, BoxHeight::Content),
            _ => multicol::layout(self, b, content_w, cb, BoxHeight::Content),
        };
        self.end_measure();
        if content.rect.height - dims.bp_v() <= fill { BoxHeight::Fixed(fill) } else { height }
    }

    fn layout_box_kind(&mut self, b: &'a LayoutBox, content_w: f32, cb: Cb, height: BoxHeight) -> Fragment {
        if b.kind == BoxKind::Orthogonal {
            return self.layout_orthogonal(b, content_w, cb, height.value());
        }
        let mark = self.abs.len();
        let dims = self.dims(&b.style, cb.width);
        let mut height = self.contained_height(b, content_w, cb, height, &dims);
        // These containers need their height before the layout of the content: a limit with a content keyword needs a layout.
        if height == BoxHeight::Style && reads_content(&b.style) && (matches!(b.kind, BoxKind::Flex | BoxKind::Grid) || multicol::applies(b)) {
            if let Some(h) = self.definite_height(&b.style, cb.height, &dims) {
                height = BoxHeight::Fixed(self.clamp_forced(b, h, content_w, cb, &dims));
            }
        }
        let mut frag = match &b.kind {
            BoxKind::Replaced(r) => {
                let size = self.replaced_size(b, r, cb, &dims);
                let h = height.value().unwrap_or(if (size.width - content_w).abs() > 0.01 && size.width > 0.0 {
                    // The caller changed the width: the height keeps the ratio, unless the style gives it.
                    match (self.definite_height(&b.style, cb.height, &dims), self.replaced_ratio(b, r)) {
                        (None, Some(ratio)) => self.clamp_height(&b.style, ratio.height(content_w, &dims), cb.height, &dims),
                        _ => size.height,
                    }
                } else {
                    size.height
                });
                let mut frag = self.make_box(b, GSize::new(content_w, h), &dims, "replaced");
                if let Some(bf) = frag.as_box_mut() {
                    bf.content = match r {
                        _ if b.style.skips_content(false) => BoxContent::None,
                        Replaced::Image { info: Some(info), density } => BoxContent::Image(info.id, *density),
                        Replaced::Svg { .. } => BoxContent::Svg,
                        Replaced::Canvas(..) => BoxContent::Canvas,
                        Replaced::BrokenIcon => BoxContent::BrokenIcon,
                        Replaced::Check { radio, checked } => BoxContent::Check { radio: *radio, checked: *checked },
                        _ => BoxContent::None,
                    };
                    if let Replaced::ColorWell = r {
                        // The baseline is the bottom of the swatch, which has a padding of 4 pixels. In a small box the
                        // swatch has no height and is near the middle (measured in Chrome).
                        let zoom = b.style.used_zoom();
                        let baseline = dims.content_y() + (h / 2.0 + 2.0 * zoom).min(6.0 * zoom).max(h - 4.0 * zoom);
                        (bf.first_baseline, bf.last_baseline) = (Some(baseline), Some(baseline));
                    }
                }
                frag
            }
            BoxKind::Flex | BoxKind::Grid => {
                let height = self.filled(b, content_w, cb, height, &dims);
                let height = match height {
                    BoxHeight::Style | BoxHeight::Content => self.container_ratio_height(b, content_w, cb, height, &dims).map_or(height, BoxHeight::Fixed),
                    _ => height,
                };
                if b.kind == BoxKind::Flex {
                    flex::layout(self, b, content_w, cb, height)
                } else {
                    grid::layout(self, b, content_w, cb, height)
                }
            }
            BoxKind::Table => table::layout(self, b, content_w, cb, height),
            _ if b.fieldset == Fieldset::Legend => fieldset::layout(self, b, content_w, cb, height),
            _ if multicol::applies(b) => {
                let height = self.filled(b, content_w, cb, height, &dims);
                multicol::layout(self, b, content_w, cb, height)
            }
            _ => self.layout_block_root(b, content_w, cb, height),
        };
        if let Some(fixed) = self.abs_container(b) {
            let pb = frag.padding_box();
            self.resolve_abs(mark, &mut frag, pb, fixed);
        }
        frag
    }

    /// The descendants out of flow that a box is the containing block for: `None` for none, `Some(false)` for
    /// the absolutely positioned boxes (a positioned box), and `Some(true)` also for the fixed boxes (a box with
    /// a transform or a filter, `ComputedStyle::contains_fixed`).
    pub(super) fn abs_container(&self, b: &LayoutBox) -> Option<bool> {
        let (root, inline) = (std::ptr::eq(b, self.root), b.kind == BoxKind::Inline);
        b.style.contains_absolute(root, inline).then(|| b.style.contains_fixed(root, inline))
    }

    /// The containing block of a child of the cell in work (`CellBase`).
    fn in_cell(&self, b: &LayoutBox, cb: Cb) -> Cb {
        let style = &b.style;
        let scrolls = || matches!(style.overflow_y, Overflow::Auto | Overflow::Scroll) && matches!(&style.height, Size::Lp(lp) if lp.has_percent());
        match b.kind {
            BoxKind::Replaced(_) => {
                self.read_context();
                Cb { height: self.cell.replaced.or(cb.height), ..cb }
            }
            _ if scrolls() => {
                self.read_context();
                if self.cell.measure { Cb { height: Some(0.0), ..cb } } else { cb }
            }
            _ => cb,
        }
    }

    /// Lays out a float, an inline-block, or another box whose width shrinks to fit. Returns the fragment at (0, 0).
    pub fn layout_shrink(&mut self, b: &'a LayoutBox, cb: Cb, available: f32) -> Fragment {
        let cb = self.in_cell(b, cb);
        let w = self.shrink_width(b, cb, available);
        self.layout_box(b, w, cb, None)
    }

    /// The containing block of an orthogonal flow in the logical space of the flow. `cb` is the containing block
    /// in the space of the formatting context around the flow. The inline size that is available is the block
    /// size of the containing block if it is definite, and the size of the viewport if not (CSS Writing Modes 4,
    /// section 7.3.1).
    fn orthogonal_cb(&self, inner: &LayoutBox, cb: Option<Cb>) -> Cb {
        let fallback = inner.style.space.size(self.viewport).width;
        match cb {
            Some(cb) => Cb { width: cb.height.unwrap_or(fallback), height: Some(cb.width).filter(|w| w.is_finite()) },
            None => Cb { width: fallback, height: None },
        }
    }

    /// The content-box width of the box of an orthogonal flow whose `width` is `auto`: the block size that
    /// the content has when its inline size shrinks to fit (CSS Writing Modes 4, section 7.3.2).
    fn orthogonal_width(&mut self, b: &'a LayoutBox, cb: Option<Cb>) -> f32 {
        let Some(inner) = b.children.first() else { return 0.0 };
        if crate::guard::stack_low() {
            return 0.0;
        }
        let cb_in = self.orthogonal_cb(inner, cb);
        let dims = self.dims(&inner.style, cb_in.width);
        // The layout of the flow is not a part of the search for an intrinsic width around it.
        let sizing = std::mem::take(&mut self.sizing);
        let mark = self.abs.len();
        let frag = self.layout_shrink(inner, cb_in, cb_in.width);
        self.abs.truncate(mark);
        self.sizing = sizing;
        (frag.rect.height - dims.bp_v()).max(0.0)
    }

    /// Lays out the box of an orthogonal flow (`BoxKind::Orthogonal`). The layout of the content is in the
    /// logical space of the flow; the fragment comes back in the space of the formatting context around it.
    /// `content_w` is the block size of the flow, and `forced_height` is its inline size.
    fn layout_orthogonal(&mut self, b: &'a LayoutBox, content_w: f32, cb: Cb, forced_height: Option<f32>) -> Fragment {
        let Some(inner) = b.children.first() else {
            let dims = self.dims(&b.style, cb.width);
            return self.make_box(b, GSize::new(content_w, forced_height.unwrap_or(0.0)), &dims, "block");
        };
        let (from, to) = (inner.style.space, b.style.space);
        if parallel(b) {
            // The two writing modes have the same inline axis: the sizes are the same in the two spaces.
            let mark = self.abs.len();
            let mut frag = self.layout_box(inner, content_w, cb, forced_height);
            let size = GSize::new(frag.rect.width, frag.rect.height);
            for e in &mut self.abs[mark..] {
                e.pos = flip::repoint(e.pos, from, to, size);
            }
            flip::reframe(&mut frag, from, to, None);
            if let Some(bf) = frag.as_box_mut() {
                bf.style = b.style.clone();
                bf.flow = Some(from);
                bf.margin = b.style.margin(cb.width);
            }
            return frag;
        }
        let cb_in = self.orthogonal_cb(inner, Some(cb));
        let dims = self.dims(&inner.style, cb_in.width);
        let sizing = std::mem::take(&mut self.sizing);
        let mark = self.abs.len();
        let w = match forced_height {
            Some(h) => h,
            None => self.shrink_width(inner, cb_in, cb_in.width),
        };
        let mut frag = self.layout_box(inner, w, cb_in, None);
        if (frag.rect.height - dims.bp_v() - content_w).abs() > 0.01 {
            // The formatting context around the flow gave the box another block size.
            self.abs.truncate(mark);
            frag = self.layout_box(inner, w, cb_in, Some(content_w));
        }
        self.sizing = sizing;
        // The positioned boxes that wait for a containing block around the flow.
        let size = GSize::new(frag.rect.width, frag.rect.height);
        for e in &mut self.abs[mark..] {
            e.pos = flip::repoint(e.pos, from, to, size);
        }
        flip::reframe(&mut frag, from, to, None);
        if let Some(bf) = frag.as_box_mut() {
            // The fragment has the style of the box for the formatting context around the flow, and it keeps
            // the writing mode of its content.
            bf.style = b.style.clone();
            bf.flow = Some(from);
            bf.margin = b.style.margin(cb.width);
        }
        if to.is_vertical() {
            // The lines of the box give no baseline to a vertical line.
            if let Some(bf) = frag.as_box_mut() {
                bf.first_baseline = None;
                bf.last_baseline = None;
                bf.end_baseline = None;
            }
        }
        frag
    }

    /// The content-box width of a float, an inline-block, or another box whose width shrinks to fit.
    pub fn shrink_width(&mut self, b: &'a LayoutBox, cb: Cb, available: f32) -> f32 {
        let dims = self.dims(&b.style, cb.width);
        match &b.kind {
            // For the max-content width, `stretch` is `auto`.
            // The same for a percentage: an image with `width: 100%` gives its natural width.
            BoxKind::Replaced(_) if !available.is_finite() && b.style.width.needs_base() => {
                let height = self.own_height(&b.style, cb.height, &dims);
                self.intrinsic_in(b, height).1
            }
            BoxKind::Replaced(r) if !available.is_finite() && self.ratio_only(b, r) => self.intrinsic(b).1,
            BoxKind::Replaced(r) => {
                // CSS Sizing 3, section 5.2.1: for the max-content width, a percentage in `max-width` is `none`.
                let no_limit = !available.is_finite()
                    && b.style.max_width.needs_base()
                    && !b.style.width.needs_base();
                // A large width makes the limit large. It is not infinite: zero percent of it must be zero.
                let cb = if no_limit { Cb { width: 1.0e9, ..cb } } else { cb };
                self.replaced_size(b, r, cb, &dims).width
            }
            BoxKind::Table if !available.is_finite() => table::used_width(self, b, None, None, available, &dims),
            // CSS Sizing 3, section 5.2.1: for the max-content width of the container, a percentage in `width`
            // is `auto`, and a percentage in `max-width` is `none`.
            _ if !available.is_finite() => {
                let style = &b.style;
                let height = self.own_height(style, cb.height, &dims).or_else(|| self.base_through(b, cb.height, &dims));
                let w = match &style.width {
                    Size::Lp(lp) if !lp.has_percent() => self.definite_width(style, cb.width, &dims),
                    Size::MinContent => Some(self.intrinsic_in(b, height).0),
                    Size::Calc(c) if !c.add.has_percent() => {
                        let base = match c.basis {
                            SizeBasis::MinContent => self.intrinsic_in(b, height).0,
                            _ => match self.control_size(b).0 {
                                Some(w) => w,
                                None => self.intrinsic_in(b, height).1,
                            },
                        };
                        Some(c.used(base, None, dims.bp_h(), style.box_sizing))
                    }
                    Size::FitContentFn(lp) if !lp.has_percent() => Some(self.keyword_width_in(b, &style.width, available, cb.width, height, &dims)),
                    _ => None,
                };
                let w = match w.or_else(|| self.control_size(b).0).or_else(|| self.ratio_box_width(b, cb.height, &dims)) {
                    Some(w) => w,
                    None => {
                        let (min, max) = self.intrinsic_in(b, height);
                        self.limit_by_ratio(style, max, cb.height, &dims).max(min)
                    }
                };
                let (min, max) = (&style.min_width, &style.max_width);
                if min.needs_base() || max.needs_base() {
                    Self::clamp_by_lengths(style, w, &dims)
                } else {
                    self.clamp_width(b, w, cb.width, &dims)
                }
            }
            _ => self.auto_or_specified_width(b, cb, available, &dims),
        }
    }

    /// Records what a subgrid gets from the grid of its parent. The parent calls this before it lays out the box.
    pub(super) fn set_subgrid(&mut self, b: &LayoutBox, info: grid::SubInfo) {
        let key = b as *const LayoutBox;
        if self.subgrids.get(&key).is_some_and(|e| e.1 == info) {
            return;
        }
        self.subgrid_count += 1;
        self.subgrids.insert(key, (self.subgrid_count, info));
    }

    /// What a box gets as a subgrid.
    pub(super) fn subgrid(&self, b: &LayoutBox) -> grid::SubInfo {
        let info = self.subgrids.get(&(b as *const LayoutBox));
        // The tracks come from the grid around the box: an intrinsic width that reads them does not stay.
        if info.is_some() {
            self.unkept.set(true);
        }
        info.map(|e| e.1.clone()).unwrap_or_default()
    }

    /// Starts a layout that only measures: boxes out of flow are not recorded.
    pub fn begin_measure(&mut self) {
        self.measuring += 1;
    }

    pub fn end_measure(&mut self) {
        self.measuring -= 1;
    }

    pub fn is_measuring(&self) -> bool {
        self.measuring > 0
    }

    /// True while a layout finds an intrinsic width.
    pub fn is_sizing(&self) -> bool {
        self.sizing > 0
    }

    /// Moves the static positions of the pending positioned boxes from `mark` on.
    pub fn shift_abs(&mut self, mark: usize, dx: f32, dy: f32) {
        for e in &mut self.abs[mark..] {
            e.pos.x += dx;
            e.pos.y += dy;
        }
    }

    /// Records a box with `position: absolute` or `fixed`. `pos` is its static position: the left edge, or the
    /// right edge if `rtl` is true (the containing block of the static position is from right to left).
    pub fn push_abs(&mut self, b: &'a LayoutBox, pos: Point, rtl: bool) {
        self.push_abs_at(b, pos, (if rtl { 1.0 } else { 0.0 }, 0.0));
    }

    /// The same for a static position with an alignment (`AbsPending::anchor`).
    pub fn push_abs_at(&mut self, b: &'a LayoutBox, pos: Point, anchor: (f32, f32)) {
        if self.measuring == 0 {
            self.abs.push(AbsPending { b, pos, anchor });
        }
    }

    /// Lays out the pending positioned boxes from `mark` on and adds them to `frag`.
    /// `cb_rect` is the containing block, relative to the border box of `frag`.
    /// A box with `position: fixed` waits for the viewport or for a box with a transform or a filter (`all` is
    /// true there).
    pub fn resolve_abs(&mut self, mark: usize, frag: &mut Fragment, cb_rect: Rect, all: bool) {
        if self.abs.len() > mark {
            let page = frag.as_box().is_some_and(|b| b.role == "viewport");
            self.resolve_abs_in(mark, frag, cb_rect, all, anchor::Index::default(), page);
        }
    }

    /// `resolve_abs` with the anchors that are not in `frag`. `page`: the viewport scrolls the fragments in `frag`.
    fn resolve_abs_in(&mut self, mark: usize, frag: &mut Fragment, cb_rect: Rect, all: bool, mut index: anchor::Index, page: bool) {
        let pending: Vec<AbsPending<'a>> = self.abs.drain(mark..).collect();
        let mut keep = Vec::new();
        let direction = frag.as_box().map_or(Direction::Ltr, |b| b.style.direction);
        let cb_rtl = direction == Direction::Rtl;
        let rect_in_frag = cb_rect;
        // The space of `frag` and of `cb_rect`: the logical space of the writing mode of the box.
        let space = frag.as_box().map_or(Mode::Htb, |b| b.style.space);
        let outer = GSize::new(frag.rect.width, frag.rect.height);
        for entry in pending {
            if !all && entry.b.style.position == Position::Fixed {
                keep.push(entry);
                continue;
            }
            let inner_mark = self.abs.len();
            // The style of the box is for the writing mode of its parent. If that is not the writing mode of
            // the containing block, the layout is in the space of the parent, and the result goes to `space`.
            let own = entry.b.style.space;
            let outer_own = own.size(space.size(outer));
            let (cb_rect, pos) = (flip::rerect(cb_rect, space, own, outer), flip::repoint(entry.pos, space, own, outer));
            let scrolls = page && entry.b.style.position != Position::Fixed;
            let mut child = if anchor::is_anchored(entry.b) {
                self.layout_anchored(&entry, frag, &mut index, rect_in_frag, scrolls)
            } else {
                let place = anchor::plain(entry.b, space, direction).map(|align| anchor::Placement { align, limit: cb_rect });
                self.layout_absolute(entry.b, cb_rect, cb_rtl && own == space, pos, entry.anchor, place).0
            };
            if all {
                // This is the viewport or a box with a transform or a filter: it is also the containing block of the fixed boxes
                // inside `child`.
                // Their fragments are children of `child`, so that they paint in its stacking context.
                let rect = Rect::new(cb_rect.x - child.rect.x, cb_rect.y - child.rect.y, cb_rect.width, cb_rect.height);
                let mut inner = anchor::Index::default();
                if own == space && self.abs[inner_mark..].iter().any(|e| anchor::is_anchored(e.b)) {
                    self.index(&mut index, frag);
                    inner = index.around(Point::new(child.rect.x, child.rect.y));
                }
                self.resolve_abs_in(inner_mark, &mut child, rect, true, inner, scrolls);
            } else {
                // A fixed box inside `child` stays in the list for the viewport. Its position was relative to `child`.
                let (dx, dy) = (child.rect.x, child.rect.y);
                self.shift_abs(inner_mark, dx, dy);
            }
            if own != space {
                for e in &mut self.abs[inner_mark..] {
                    e.pos = flip::repoint(e.pos, own, space, outer_own);
                }
                flip::reframe(&mut child, own, space, Some(outer_own));
            }
            child.compute_overflow();
            frag.children.push(child);
        }
        self.abs.extend(keep);
    }

    /// Lays out one absolutely positioned box in a containing block that its parent knows (a grid area).
    /// `cb_rect` and the result are relative to the border box of `frag`, the fragment of the parent.
    /// `static_pos` and `anchor` are the static position (`AbsPending`).
    pub fn layout_abs_in(&mut self, b: &'a LayoutBox, frag: &Fragment, cb_rect: Rect, static_pos: Point, anchor: (f32, f32)) -> Fragment {
        let inner_mark = self.abs.len();
        let mut child = if anchor::is_anchored(b) {
            self.layout_anchored(&AbsPending { b, pos: static_pos, anchor }, frag, &mut anchor::Index::default(), cb_rect, false)
        } else {
            let (space, direction) = frag.as_box().map_or((Mode::Htb, Direction::Ltr), |b| (b.style.space, b.style.direction));
            let place = anchor::plain(b, space, direction).map(|align| anchor::Placement { align, limit: cb_rect });
            self.layout_absolute(b, cb_rect, direction == Direction::Rtl, static_pos, anchor, place).0
        };
        let (dx, dy) = (child.rect.x, child.rect.y);
        self.shift_abs(inner_mark, dx, dy);
        child.compute_overflow();
        child
    }

    /// Lays out one absolutely positioned box (CSS 2.2 sections 10.3.7 and 10.6.4). `cb_rtl` is true if the
    /// containing block is from right to left. `anchor` is the point of the margin box at `static_pos`. `place` is
    /// the self-alignment of the box. The second result is the space between the insets.
    fn layout_absolute(&mut self, b: &'a LayoutBox, cb_rect: Rect, cb_rtl: bool, static_pos: Point, anchor: (f32, f32), place: Option<anchor::Placement>) -> (Fragment, Rect) {
        let style = &b.style;
        let cb = Cb { width: cb_rect.width, height: Some(cb_rect.height) };
        let dims = self.dims(style, cb.width);
        let left = style.left.resolve(Some(cb.width));
        let right = style.right.resolve(Some(cb.width));
        let top = style.top.resolve(cb.height);
        let bottom = style.bottom.resolve(cb.height);
        let margin_h = dims.margin.horizontal();
        // The self-alignment of an axis needs two insets. The box has the size of its content then.
        let aligned = |axis: usize, sides: [Option<f32>; 2]| place.map(|p| p.align[axis]).filter(|a| *a != anchor::Align::Fill && sides.iter().all(Option::is_some));
        let (align_x, align_y) = (aligned(0, [left, right]), aligned(1, [top, bottom]));

        // The width.
        let width = match &b.kind {
            // A box with only a ratio fills the width from its static position or between its offsets.
            BoxKind::Replaced(r) if self.ratio_only(b, r) => {
                let used = match (left, right) {
                    (None, None) if anchor.0 == 1.0 => cb_rect.x + cb.width - static_pos.x,
                    (None, None) => static_pos.x - cb_rect.x,
                    _ => left.unwrap_or(0.0) + right.unwrap_or(0.0),
                };
                self.replaced_size_in(b, r, cb, &dims, (cb.width - used - margin_h - dims.bp_h()).max(0.0)).width
            }
            BoxKind::Replaced(r) => self.replaced_size(b, r, cb, &dims).width,
            _ => match (style.width.of_auto(), left, right) {
                (Some(calc), Some(l), Some(r)) if align_x.is_none() && self.control_size(b).0.is_none() && b.kind != BoxKind::Table => {
                    let w = cb.width - l - r - margin_h - dims.bp_h();
                    let w = calc.used(w.max(0.0), Some(cb.width), dims.bp_h(), style.box_sizing);
                    let w = if style.width.is_auto() { self.limit_by_ratio(style, w, cb.height, &dims) } else { w };
                    self.clamp_width(b, w, cb.width, &dims)
                }
                _ => {
                    let available = match (left, right) {
                        // The space from the static position to the edge of the containing block. A box at the
                        // center grows to the two sides.
                        (None, None) => {
                            let before = static_pos.x - cb_rect.x;
                            let after = cb.width - before;
                            match anchor.0 {
                                0.0 => after,
                                1.0 => before,
                                _ => 2.0 * before.min(after),
                            }
                        }
                        _ => cb.width - left.unwrap_or(0.0) - right.unwrap_or(0.0),
                    };
                    self.auto_or_specified_width(b, cb, available, &dims)
                }
            },
        };
        // The height, if the offsets give it.
        let forced_h = match (style.height.of_auto(), top, bottom) {
            (Some(calc), Some(t), Some(bt)) if align_y.is_none() && !matches!(b.kind, BoxKind::Replaced(_) | BoxKind::Table) => {
                let h = cb_rect.height - t - bt - dims.margin.vertical() - dims.bp_v();
                let h = calc.used(h.max(0.0), cb.height, dims.bp_v(), style.box_sizing);
                Some(self.clamp_forced(b, h, width, cb, &dims))
            }
            _ => None,
        };
        let mut frag = self.layout_box(b, width, cb, forced_h);
        let (bw, bh) = (frag.rect.width, frag.rect.height);

        // The horizontal position.
        let mut margin = dims.margin;
        let limit = place.map_or(cb_rect, |p| p.limit).translate(-cb_rect.x, -cb_rect.y);
        // An `auto` margin wins over the alignment.
        let align_x = align_x.filter(|_| !style.margin_left.is_auto() && !style.margin_right.is_auto());
        let align_y = align_y.filter(|_| !style.margin_top.is_auto() && !style.margin_bottom.is_auto());
        let x = match (left, right) {
            (Some(l), Some(r)) if align_x.is_some() => {
                let align = align_x.unwrap_or(anchor::Align::Fill);
                margin.left + align.place((l, cb.width - r), bw + margin.horizontal(), (limit.x, limit.right()), cb_rtl)
            }
            (Some(l), Some(r)) => {
                let free = cb.width - l - r - bw;
                let (ml, mr) = (style.margin_left.is_auto(), style.margin_right.is_auto());
                (margin.left, margin.right) = match (ml, mr) {
                    (true, true) if free >= 0.0 => (free / 2.0, free / 2.0),
                    (true, true) if cb_rtl => (free, 0.0),
                    (true, true) => (0.0, free),
                    (true, false) => (free - margin.right, margin.right),
                    (false, true) => (margin.left, free - margin.left),
                    (false, false) => (margin.left, margin.right),
                };
                match (ml, mr) {
                    (true, true) if free >= 0.0 => l + free / 2.0,
                    // The box is too wide for two `auto` margins: the margin at the start is zero.
                    (true, true) if cb_rtl => l + free,
                    (true, false) => l + free - dims.margin.right,
                    // The values are over-constrained: `left` is ignored in a containing block from right to
                    // left, and `right` in a containing block from left to right.
                    (false, false) if cb_rtl => cb.width - r - dims.margin.right - bw,
                    _ => l + dims.margin.left,
                }
            }
            (Some(l), None) => l + dims.margin.left,
            (None, Some(r)) => cb.width - r - dims.margin.right - bw,
            (None, None) => static_pos.x - cb_rect.x + dims.margin.left - anchor.0 * (bw + dims.margin.horizontal()),
        };
        let y = match (top, bottom) {
            (Some(t), Some(bt)) if align_y.is_some() => {
                let align = align_y.unwrap_or(anchor::Align::Fill);
                margin.top + align.place((t, cb_rect.height - bt), bh + margin.vertical(), (limit.y, limit.bottom()), false)
            }
            (Some(t), Some(bt)) => {
                let free = cb_rect.height - t - bt - bh;
                let (mt, mb) = (style.margin_top.is_auto(), style.margin_bottom.is_auto());
                (margin.top, margin.bottom) = match (mt, mb) {
                    (true, true) => (free / 2.0, free / 2.0),
                    (true, false) => (free - margin.bottom, margin.bottom),
                    (false, true) => (margin.top, free - margin.top),
                    (false, false) => (margin.top, margin.bottom),
                };
                match (mt, mb) {
                    (true, true) => t + free / 2.0,
                    (true, false) => t + free - dims.margin.bottom,
                    _ => t + dims.margin.top,
                }
            }
            (Some(t), None) => t + dims.margin.top,
            (None, Some(bt)) => cb_rect.height - bt - dims.margin.bottom - bh,
            (None, None) => static_pos.y - cb_rect.y + dims.margin.top - anchor.1 * (bh + dims.margin.vertical()),
        };
        frag.rect.x = cb_rect.x + x;
        frag.rect.y = cb_rect.y + y;
        if let Some(bf) = frag.as_box_mut() {
            bf.margin = margin;
            // An `auto` offset is the distance between the margin box and the containing block.
            bf.inset = Edges {
                top: top.unwrap_or(y - margin.top),
                right: right.unwrap_or(cb_rect.width - x - bw - margin.right),
                bottom: bottom.unwrap_or(cb_rect.height - y - bh - margin.bottom),
                left: left.unwrap_or(x - margin.left),
            };
        }
        let [left, right, top, bottom] = [left, right, top, bottom].map(|v| v.unwrap_or(0.0));
        (frag, Rect::new(cb_rect.x + left, cb_rect.y + top, cb_rect.width - left - right, cb_rect.height - top - bottom))
    }

    /// `relative_offset` for the fragment of the box. The fragment gets the used values of its offsets.
    fn relative(&self, frag: &mut Fragment, style: &ComputedStyle, cb: Cb, rtl: bool) -> (f32, f32) {
        if !matches!(style.position, Position::Relative | Position::Sticky) {
            return (0.0, 0.0);
        }
        let [left, right] = [&style.left, &style.right].map(|v| v.resolve(Some(cb.width)));
        let [top, bottom] = [&style.top, &style.bottom].map(|v| v.resolve(self.real_base(cb.height)));
        // The side of a relative box with `auto` has the negative offset of the other side.
        let used = |own: Option<f32>, other: Option<f32>| match (own, other) {
            (Some(v), _) => v,
            _ if style.position == Position::Sticky => f32::NAN,
            (None, Some(v)) if v != 0.0 => -v,
            _ => 0.0,
        };
        if let Some(bf) = frag.as_box_mut() {
            bf.inset = Edges { top: used(top, bottom), right: used(right, left), bottom: used(bottom, top), left: used(left, right) };
        }
        self.relative_offset(style, cb, rtl)
    }

    /// The offset of a box with `position: relative`. `rtl` is true if the containing block is from right to
    /// left: then `right` wins over `left` (CSS 2.2, section 9.4.3).
    pub fn relative_offset(&self, style: &ComputedStyle, cb: Cb, rtl: bool) -> (f32, f32) {
        if style.position != Position::Relative {
            return (0.0, 0.0);
        }
        let dx = match (style.left.resolve(Some(cb.width)), style.right.resolve(Some(cb.width))) {
            (Some(_), Some(r)) if rtl => -r,
            (Some(l), _) => l,
            (None, Some(r)) => -r,
            _ => 0.0,
        };
        let dy = match [&style.top, &style.bottom].map(|v| v.resolve(self.real_base(cb.height))) {
            [Some(t), _] => t,
            [None, Some(b)] => -b,
            _ => 0.0,
        };
        (dx, dy)
    }
}

/// Empties the layout slot of each node: no node has a box.
pub(crate) fn clear_rects(dom: &mut crate::dom::Dom) {
    use crate::dom::DomTree;
    for n in dom.composed_descendants(dom.document()) {
        dom.set_layout_rect(n, None, false);
    }
}

/// The elements that `transform_moves_boxes` visits in one update at most.
pub(crate) const TRANSFORM_WALK: usize = 10_000;

/// True if layout must run because the transform of an element became `none`, or the reverse: the box of the
/// element is or was the containing block of descendants out of flow (`ComputedStyle::contains_fixed`), or the
/// box is in a multi-column container, which does not break a box with a transform. The
/// answer is true also if the walk needs more elements than `room`, which the calls of one update share.
pub(crate) fn transform_moves_boxes(dom: &crate::dom::Dom, n: crate::dom::NodeId, old: &ComputedStyle, new: &ComputedStyle, room: &mut usize) -> bool {
    use crate::dom::{DomTree, Pseudo};
    use crate::style::Position;
    let holds = |s: &ComputedStyle| s.has_transform() || s.makes_space();
    if holds(old) == holds(new) {
        return false;
    }
    if transform_in_columns(dom, dom.flat_parent_element(n), old, new, room) {
        return true;
    }
    // Each element with a flag: no box from the changed one to it contains the absolute boxes.
    let mut work = vec![(n, !new.is_positioned())];
    while let Some((n, absolute)) = work.pop() {
        if *room == 0 {
            return true;
        }
        *room -= 1;
        let moves = |s: &ComputedStyle| s.position == Position::Fixed || (absolute && s.position == Position::Absolute);
        if [Pseudo::Before, Pseudo::After].iter().any(|p| dom.pseudo_style(n, *p).is_some_and(|s| moves(s))) {
            return true;
        }
        for c in dom.flat_children(n) {
            let Some(s) = dom.style(c).filter(|s| s.display != Display::None) else { continue };
            if moves(s) {
                return true;
            }
            if !s.contains_fixed(false, true) {
                work.push((c, absolute && !s.is_positioned()));
            }
        }
    }
    false
}

/// True if layout must run because the transform of a box became `none`, or the reverse, and the box is in a
/// multi-column container: the columns do not break a box with a transform (`multicol::breakable`). `from` is the
/// element around the box: the parent of an element, or the element of a pseudo-element. The answer is true also
/// if the walk needs more elements than `room`.
pub(crate) fn transform_in_columns(dom: &crate::dom::Dom, from: Option<crate::dom::NodeId>, old: &ComputedStyle, new: &ComputedStyle, room: &mut usize) -> bool {
    use crate::dom::DomTree;
    let holds = |s: &ComputedStyle| s.has_transform() || s.makes_space();
    if holds(old) == holds(new) {
        return false;
    }
    let mut up = from;
    while let Some(p) = up {
        if *room == 0 || dom.style(p).is_some_and(|s| s.is_multicol()) {
            return true;
        }
        *room -= 1;
        up = dom.flat_parent_element(p);
    }
    false
}

/// Sets the layout slot of each node from the fragment tree: the border box of its first fragment, and for a
/// block that breaks between columns the bounds of its parts.
pub fn store_rects(dom: &mut crate::dom::Dom, root: &Fragment) {
    use crate::dom::DomTree;
    clear_rects(dom);
    fn walk(dom: &mut crate::dom::Dom, f: &Fragment, ox: f32, oy: f32) {
        if crate::guard::stack_low() {
            return;
        }
        let x = ox + f.rect.x;
        let y = oy + f.rect.y;
        if let FragKind::Box(b) = &f.kind {
            if let Some(n) = b.node {
                let rect = Rect::new(x, y, f.rect.width, f.rect.height);
                match dom.layout_rect(n) {
                    None => dom.set_layout_rect(n, Some(rect), b.inline),
                    // A block that breaks between columns: the bounds of its parts.
                    Some(first) if b.role == multicol::PART => dom.set_layout_rect(n, Some(first.union(&rect)), b.inline),
                    Some(_) => {}
                }
            }
        }
        for c in &f.children {
            walk(dom, c, x, y);
        }
    }
    walk(dom, root, 0.0, 0.0);
}
