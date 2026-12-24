//! The box tree: the boxes that the elements and the text nodes of the DOM tree make.

use super::fragment::{FragKind, Fragment};
use crate::geom::Edges;
use crate::dom::{Dom, DomTree, ElementState, NodeId, NodeKind, Pseudo, QuirksMode};
use crate::paint::ImageId;
use crate::css::counter::{counter_text, marker_text, CounterStyleRule};
use crate::css::values::LP;
use crate::style::*;
use crate::writing::Mode;
use gloria_js::unicode;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// A decoded image that a box shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageInfo {
    pub id: ImageId,
    pub width: u32,
    pub height: u32,
    /// True for an SVG image that gives only a ratio: `width` and `height` are then the default object size
    /// with that ratio, and a box with the width `auto` has the width that is available.
    pub ratio_only: bool,
}

/// The image of an `img` element, as the page knows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ElementImage {
    /// The element names no image.
    None,
    /// The load of the image is not complete.
    Loading,
    /// The load or the decoding of the image failed.
    Broken,
    /// A decoded image, and its pixel density: the number of image pixels for each CSS pixel.
    Ready(ImageInfo, f32),
}

/// The width and the height of the broken-image icon. The width has a gap of 4 pixels after the picture.
pub const BROKEN_ICON: (f32, f32) = (20.0, 16.0);

#[derive(Clone, Debug, PartialEq)]
pub enum Replaced {
    /// An image. Without a decoded image, the box is empty. The natural size of the image is its size in pixels
    /// divided by `density`.
    Image { info: Option<ImageInfo>, density: f32 },
    /// An `svg` element. The page draws its content (`crate::svg`). The numbers are the `width` and the `height`
    /// attributes as absolute lengths, and the ratio of the width to the height.
    Svg { width: Option<f32>, height: Option<f32>, ratio: Option<f32> },
    /// A `canvas` element: the width and the height of its bitmap.
    Canvas(f32, f32),
    /// The icon of an image that did not load.
    BrokenIcon,
    Check {
        radio: bool,
        checked: bool,
    },
    /// An element without content in this round (`canvas`, `video`, `iframe`). The size is the intrinsic size.
    Empty(f32, f32),
    /// A form control that the page paints (a slider, a gauge): a default size without a ratio.
    Control(f32, f32),
    /// `input type=range`.
    Slider,
    /// `input type=color`. The style sheet of the engine gives its size.
    ColorWell,
}

/// A form control that is a block container with a special size.
#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    /// A one-line text field. `cols` is the width in characters. `None`: the width of its text (`field-sizing`).
    TextInput {
        cols: Option<u32>,
    },
    TextArea {
        cols: u32,
        rows: u32,
    },
    /// A `textarea` with the size of its text (`field-sizing: content`).
    Content,
    /// A drop-down list (`rows` is 1) or a list box. `options` has the labels of all options: the widest one gives
    /// the width.
    Select {
        options: Vec<String>,
        rows: u32,
    },
    Button,
    /// `input type=button`, `submit`, or `reset`: its line has the normal line height of the font.
    InputButton,
    /// `input type=file`: a button and a text.
    File,
    /// The symbol of a list marker in a line (`super::marker`).
    Symbol(Bullet),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Marker {
    /// A drawn shape: `disc`, `circle`, or `square`.
    Bullet(Bullet),
    Text(String),
    /// The image of `list-style-image`.
    Image(ImageInfo),
}

#[derive(Clone, Debug, PartialEq)]
pub enum BoxKind {
    /// A block container: a block box, an inline-block, a list item, a table cell content, an anonymous block.
    Block,
    Inline,
    Text(String),
    /// A forced line break (`<br>`).
    Br,
    Replaced(Replaced),
    Flex,
    Grid,
    Table,
    RowGroup,
    Row,
    Cell,
    Caption,
    Column,
    ColumnGroup,
    /// The marker of a list item with `list-style-position: outside`.
    Marker(Marker),
    /// A ruby base with its annotations (`super::ruby`): the first child is the base, and the other children are
    /// the annotations in the order of their levels. For each annotation: true if it is under the base.
    RubyPair(Vec<bool>),
    /// A box whose writing mode is not the writing mode of its formatting context (an orthogonal flow). Its
    /// style is the style for that formatting context, and its one child is the box itself with the style for
    /// its own writing mode (`modes`, `LayoutCx::layout_orthogonal`).
    Orthogonal,
}

/// What a block container has from the `fieldset` element (`super::fieldset`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fieldset {
    /// The box is not the box of a `fieldset`.
    No,
    /// A `fieldset` without a rendered legend: it only makes a block formatting context.
    Plain,
    /// A `fieldset` with two children: the rendered legend, and the anonymous box of the content.
    Legend,
}

/// A box on the first formatted line of a block container with a `::first-line` style.
#[derive(Clone, Debug)]
pub struct OnLine {
    pub style: Rc<ComputedStyle>,
    /// For a text box whose text is different on that line (`text-transform`).
    pub text: Option<LineText>,
}

/// The text of a text box on the first line.
#[derive(Clone, Debug)]
pub struct LineText {
    pub text: String,
    /// The places from which the distance between an offset in `text` and its offset in the usual text of the box is
    /// different: the two offsets.
    steps: Vec<(u32, u32)>,
}

impl LineText {
    fn new(raw: &str, line: TextTransform, usual: TextTransform) -> LineText {
        let mut out = LineText { text: transform_text(raw, line), steps: Vec::new() };
        let (mut at, mut delta) = ((0u32, 0u32), 0i64);
        for c in raw.chars() {
            let c = c.encode_utf8(&mut [0; 4]).to_string();
            at.0 += transform_text(&c, line).len() as u32;
            at.1 += transform_text(&c, usual).len() as u32;
            let now = i64::from(at.0) - i64::from(at.1);
            if now != delta {
                delta = now;
                out.steps.push(at);
            }
        }
        out
    }

    /// The offset in the usual text for an offset in the text of the line.
    pub fn usual(&self, at: usize) -> usize {
        map_offset(&self.steps, at, |s| s)
    }

    /// The text from an offset of the usual text on, and the text before it.
    fn split(&self, usual: usize) -> (LineText, LineText) {
        let mut at = map_offset(&self.steps, usual, |(a, b)| (b, a)).min(self.text.len());
        while !self.text.is_char_boundary(at) {
            at += 1;
        }
        let (from, to) = (at as u32, usual as u32);
        let steps = self.steps.iter().filter(|s| s.1 > to).map(|s| (s.0.saturating_sub(from), s.1 - to)).collect();
        let before = self.steps.iter().copied().filter(|s| s.1 <= to).collect();
        (LineText { text: self.text[..at].to_string(), steps: before }, LineText { text: self.text[at..].to_string(), steps })
    }
}

fn map_offset(steps: &[(u32, u32)], at: usize, order: impl Fn((u32, u32)) -> (u32, u32)) -> usize {
    let at = at as u32;
    let last = steps.partition_point(|s| order(*s).0 <= at);
    let (from, to) = if last == 0 { (0, 0) } else { order(steps[last - 1]) };
    let mapped = to + (at - from);
    steps.get(last).map_or(mapped, |next| mapped.min(order(*next).1)) as usize
}

#[derive(Debug)]
pub struct LayoutBox {
    pub style: Rc<ComputedStyle>,
    pub node: Option<NodeId>,
    pub kind: BoxKind,
    pub children: Kids,
    pub control: Option<Control>,
    pub fieldset: Fieldset,
    /// `colspan` and `rowspan` of a table cell; the `span` of a column. A `rowspan` of 0 is a cell that grows
    /// downward to the end of its row group.
    pub span: (u32, u32),
    /// For a text box: the byte offset of its text in the text of its node. The box of a first letter and the
    /// box after it are parts of one text node.
    pub text_start: u32,
    /// For a text box with marks of `-webkit-text-security`: the offset in the text of the node of each character, and the
    /// end of the text. `text_start` counts the bytes of the marks.
    pub hidden: Option<Rc<[u32]>>,
    /// For a text box: the content language is Chinese or Japanese. The layout reads it only for a text with a
    /// character whose line breaking depends on the language, so it is false for each other text.
    pub cjk: bool,
    /// For a part of an inline box with a block in it: the box goes on before the part, and after the part. The part has no
    /// margin, border, and padding at that side.
    pub cut: (bool, bool),
    /// The place of the box in the order-modified document order (see `number`).
    pub order: u32,
    /// What the box has on the first line of its block container, if that line can have a `::first-line` style. For a
    /// block container: the style of its first line. Without this, the box has no such line.
    pub line: Option<Box<OnLine>>,
    /// For a grid and for a multi-column container with size containment: the same box without content. Its tracks or its
    /// columns give the box a size (`modes` makes it). The other boxes without content have the size of
    /// `ComputedStyle::contained_size`.
    pub empty: Option<Box<LayoutBox>>,
    /// The box or a box in it has content that comes from other elements: the text of counters or of quotation
    /// marks, a first letter or a first line of a box around it. Or the box is a copy with another style (`with_style`).
    /// Its intrinsic widths do not stay after the layout pass (`super::kept`). `mark_outside` sets it for the boxes
    /// around such a box.
    pub outside: bool,
    /// The box itself has such content (`outside` without the boxes in it).
    own_outside: bool,
    /// The bytes that the box holds in the count of the layout pass besides `own_bytes`: the computed styles of its element
    /// and of the elements in it that have no box of their own (`Builder::element`). The box tree stays between the
    /// passes, so a box that goes away takes them out of the count. The nodes keep these styles: code that drops a box
    /// and does not build the boxes of its elements again drops it in `styles_stay`.
    held: usize,
}

/// The children of a box. The boxes that the layout makes for the position options of an anchored box share the list
/// (`super::anchor`).
#[derive(Debug)]
pub enum Kids {
    Own(Vec<LayoutBox>),
    Shared(Rc<Vec<LayoutBox>>),
}

impl Kids {
    /// The children, if no other box has them.
    pub fn take(&mut self) -> Vec<LayoutBox> {
        match std::mem::replace(self, Kids::Own(Vec::new())) {
            Kids::Own(list) => list,
            Kids::Shared(list) => Rc::try_unwrap(list).unwrap_or_default(),
        }
    }

    /// Puts the list into a form that another box can have too.
    fn share(&mut self) {
        *self = Kids::Shared(Rc::new(self.take()));
    }
}

impl From<Vec<LayoutBox>> for Kids {
    fn from(list: Vec<LayoutBox>) -> Kids {
        Kids::Own(list)
    }
}

impl std::ops::Deref for Kids {
    type Target = Vec<LayoutBox>;
    fn deref(&self) -> &Vec<LayoutBox> {
        match self {
            Kids::Own(list) => list,
            Kids::Shared(list) => list,
        }
    }
}

impl std::ops::DerefMut for Kids {
    fn deref_mut(&mut self) -> &mut Vec<LayoutBox> {
        match self {
            Kids::Own(list) => list,
            Kids::Shared(list) => Rc::get_mut(list).expect("only the builder changes the list, and it makes no copy"),
        }
    }
}

impl<'a> IntoIterator for &'a Kids {
    type Item = &'a LayoutBox;
    type IntoIter = std::slice::Iter<'a, LayoutBox>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a> IntoIterator for &'a mut Kids {
    type Item = &'a mut LayoutBox;
    type IntoIter = std::slice::IterMut<'a, LayoutBox>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

thread_local! {
    /// `Some`: a box that goes away now leaves the bytes of the styles of its elements (`LayoutBox::held`) in the count
    /// of the layout pass. The number is the sum of these bytes.
    static STAY: Cell<Option<usize>> = const { Cell::new(None) };
}

/// Runs `f`. Each box that goes away in it leaves the bytes of the styles of its elements in the count of the layout
/// pass: the nodes keep these styles. Returns the result and the sum of these bytes, which need a new owner. The count
/// around the call goes on after it.
fn styles_stay<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let around = STAY.replace(Some(0));
    let out = f();
    (out, STAY.replace(around).unwrap_or(0))
}

impl Drop for LayoutBox {
    /// Free the descendants with a list of work, not with recursion (see `Fragment`).
    fn drop(&mut self) {
        super::meter::sub(self.own_bytes());
        // The children go away in the loop below, each with this function.
        match STAY.get() {
            Some(sum) => STAY.set(Some(sum + self.held)),
            None => super::meter::sub(self.held),
        }
        if matches!(&self.children, Kids::Own(list) if list.is_empty()) {
            return;
        }
        let mut work = self.children.take();
        while let Some(mut b) = work.pop() {
            work.append(&mut b.children.take());
        }
    }
}

impl LayoutBox {
    pub fn new(style: Rc<ComputedStyle>, node: Option<NodeId>, kind: BoxKind) -> LayoutBox {
        let b = LayoutBox { style, node, kind, children: Vec::new().into(), control: None, fieldset: Fieldset::No, span: (1, 1), text_start: 0, hidden: None, cjk: false, cut: (false, false), order: 0, line: None, empty: None, outside: false, own_outside: false, held: 0 };
        // The layout pass that runs counts the bytes of its boxes (`super::meter`).
        super::meter::add(b.own_bytes());
        b
    }

    /// True for a box that an alignment does not stretch to its container. The engine makes a check mark and a slider as
    /// replaced boxes, but they are no replaced elements.
    pub(super) fn keeps_size(&self) -> bool {
        matches!(&self.kind, BoxKind::Replaced(r) if !matches!(r, Replaced::Check { .. } | Replaced::Slider))
    }

    /// The element of an item of a flex container or of a grid. A box with another writing mode has a box around it.
    pub(super) fn item_node(&self) -> Option<NodeId> {
        self.node.or_else(|| self.children.iter().next().filter(|_| matches!(self.kind, BoxKind::Orthogonal))?.node)
    }

    /// The same box with another style. `None`: the children are not in a form that two boxes can have.
    pub(super) fn with_style(&self, style: Rc<ComputedStyle>, children: Option<Kids>) -> Option<LayoutBox> {
        let children = match (children, &self.children) {
            (Some(children), _) => children,
            (None, Kids::Shared(list)) => Kids::Shared(list.clone()),
            (None, Kids::Own(list)) => return list.is_empty().then(|| self.copy(style, Vec::new().into())).map(LayoutBox::unkept),
        };
        Some(self.copy(style, children).unkept())
    }

    /// The box with `outside`: a copy with another style must not have the kept intrinsic widths of its element.
    fn unkept(mut self) -> LayoutBox {
        self.outside = true;
        self.own_outside = true;
        self
    }

    fn copy(&self, style: Rc<ComputedStyle>, children: Kids) -> LayoutBox {
        let empty = self.empty.as_ref().map(|e| Box::new(e.copy(style.clone(), Vec::new().into())));
        let (line, control) = (self.line.clone(), self.control.clone());
        let b = LayoutBox { style, node: self.node, kind: self.kind.clone(), children, control, fieldset: self.fieldset, span: self.span, text_start: self.text_start, hidden: self.hidden.clone(), cjk: self.cjk, cut: self.cut, order: self.order, line, empty, outside: self.outside, own_outside: self.own_outside, held: 0 };
        super::meter::add(b.own_bytes());
        b
    }

    /// The bytes of the box without its children: its place in the list of its parent, and its text.
    fn own_bytes(&self) -> usize {
        std::mem::size_of::<LayoutBox>() + match &self.kind {
            BoxKind::Text(t) => t.capacity(),
            BoxKind::RubyPair(sides) => sides.capacity(),
            _ => 0,
        } + self.hidden.as_ref().map_or(0, |list| std::mem::size_of_val(&**list)) + self.line.as_ref().map_or(0, |line| {
            std::mem::size_of::<OnLine>() + line.text.as_ref().map_or(0, |t| t.text.capacity() + t.steps.capacity() * std::mem::size_of::<(u32, u32)>())
        })
    }

    /// Gives the box what it has on the first line.
    fn set_line(&mut self, line: Option<OnLine>) {
        super::meter::sub(self.own_bytes());
        self.line = line.map(Box::new);
        super::meter::add(self.own_bytes());
    }

    /// Gives a text box the offsets of its hidden characters.
    fn set_hidden(&mut self, hidden: Option<Rc<[u32]>>) {
        super::meter::sub(self.own_bytes());
        self.hidden = hidden;
        super::meter::add(self.own_bytes());
    }

    /// True for a box that takes part in an inline formatting context.
    pub fn is_inline_level(&self) -> bool {
        match self.kind {
            BoxKind::Text(_) | BoxKind::Br | BoxKind::Inline | BoxKind::RubyPair(_) => true,
            BoxKind::Marker(_) => false,
            _ => {
                self.style.display.is_inline_box()
                    || matches!(self.style.display, Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::InlineTable)
            }
        }
    }

    pub fn is_out_of_flow(&self) -> bool {
        self.style.is_out_of_flow() && !matches!(self.kind, BoxKind::Text(_) | BoxKind::Br)
    }

    pub fn is_floating(&self) -> bool {
        self.style.is_floating() && !matches!(self.kind, BoxKind::Text(_) | BoxKind::Br)
    }

    /// True if the children of this block container are an inline formatting context.
    pub fn has_inline_children(&self) -> bool {
        self.children.iter().any(|c| c.is_inline_level() && !c.is_out_of_flow() && !c.is_floating())
    }

    fn is_table_part(&self) -> bool {
        matches!(
            self.kind,
            BoxKind::RowGroup | BoxKind::Row | BoxKind::Cell | BoxKind::Caption | BoxKind::Column | BoxKind::ColumnGroup
        )
    }

    pub(super) fn is_collapsible_space(&self) -> bool {
        match &self.kind {
            BoxKind::Text(t) => {
                !self.style.keeps_spaces()
                    && t.chars().all(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C'))
            }
            _ => false,
        }
    }
}

/// What the tree builder asks the page.
pub trait Resources {
    /// The decoded image for a URL that a style or an attribute has, if it is loaded.
    fn image(&self, src: &str) -> Option<ImageInfo>;

    /// The image of an `img` element. The page selects it from `src`, `srcset`, and the `source` elements of a
    /// `picture`.
    fn element_image(&self, dom: &Dom, node: NodeId) -> ElementImage {
        match dom.attr(node, "src").filter(|s| !s.is_empty()) {
            Some(src) => self.image(src).map_or(ElementImage::Loading, |info| ElementImage::Ready(info, 1.0)),
            None => ElementImage::None,
        }
    }

    /// The space that the scroll bars of an element take (`crate::bars`).
    fn bars(&self, _node: NodeId) -> Option<Edges> {
        None
    }

    /// The `@counter-style` rule of the style sheets for a name in a style of the element `node`. `None`: the
    /// name is the name of a predefined style, or it has no rule.
    fn counter_style(&self, _dom: &Dom, _node: NodeId, _name: &str) -> Option<Rc<CounterStyleRule>> {
        None
    }
}

pub struct NoResources;

impl Resources for NoResources {
    fn image(&self, _src: &str) -> Option<ImageInfo> {
        None
    }
}

/// Builds the box tree of the document. Returns `None` if the root element makes no box.
pub fn build(dom: &Dom, resources: &dyn Resources) -> Option<LayoutBox> {
    build_all(dom, resources).map(|all| all.root)
}

/// The boxes of a document. The page keeps them between the layout passes, and `update` builds the boxes of the changed
/// elements again.
pub(crate) struct Boxes {
    pub root: LayoutBox,
    /// The boxes of the top layer, from the lowest one. The box of a backdrop is before the box of its element.
    pub top: Vec<LayoutBox>,
    /// The styles that the builder made for the boxes without an element.
    pub derived: Vec<Derived>,
    facts: BuildFacts,
}

impl Boxes {
    /// False if `update` builds the tree from nothing: then the page does not keep it.
    pub(crate) fn can_update(&self) -> bool {
        let f = &self.facts;
        !(f.vertical || f.counters || f.cut || f.top || f.anchors || crate::css::math::has_anchor_functions())
    }

    /// Drops the boxes of a tree that the page does not keep, in a layout pass. The bytes of the styles of the elements
    /// stay in the count of the pass, because the nodes keep these styles: the charge of the results holds them until
    /// the next pass builds the tree from nothing. Returns the styles without an element.
    pub(crate) fn end(self) -> Vec<Derived> {
        let Boxes { root, top, derived, .. } = self;
        styles_stay(|| drop((root, top)));
        derived
    }

    /// Takes the nodes for which `keep` is false out of the boxes: the collector can free such a node, and a new node can
    /// get its identity. The boxes of such nodes are in an element with a change of the tree, so `update` builds them
    /// again.
    pub(crate) fn forget_nodes(&mut self, keep: impl Fn(NodeId) -> bool) {
        let mut work: Vec<&mut LayoutBox> = vec![&mut self.root];
        work.extend(self.top.iter_mut());
        while let Some(b) = work.pop() {
            if b.node.is_some_and(|n| !keep(n)) {
                b.node = None;
            }
            if let Some(e) = b.empty.as_deref_mut() {
                work.push(e);
            }
            work.extend(b.children.iter_mut());
        }
    }
}

/// What the last build from nothing found. Each fact that is true makes `update` build the tree from nothing.
#[derive(Clone, Copy, Default)]
struct BuildFacts {
    /// A box has a writing mode that is not `horizontal-tb` (`modes`).
    vertical: bool,
    /// A box shows a counter or a quotation mark: its text depends on the elements before it.
    counters: bool,
    /// The stack guard stopped the walk.
    cut: bool,
    /// An element is in the top layer: its boxes are not at its place in the tree.
    top: bool,
    /// The style sheets of the thread had an anchor function (`share`).
    anchors: bool,
    /// The largest depth of the walk (`depth_of`). A walk to this depth did not stop at the stack guard.
    max_depth: usize,
}

/// The `order` of the first box of the top layer. A box of the document has a smaller number.
pub(crate) const TOP_ORDER: u32 = 1 << 31;

pub(crate) fn build_all(dom: &Dom, resources: &dyn Resources) -> Option<Boxes> {
    let root = dom.root_element()?;
    let builder = Builder::new(dom, resources);
    let mut boxes = builder.element(root);
    if boxes.is_empty() {
        // The styles of a root element without a box stay in the count of the pass: no box holds them.
        return None;
    }
    let mut root = boxes.remove(0);
    // The other boxes of the root element go away, and their elements keep their styles: the first box holds them.
    root.held += styles_stay(|| drop(boxes)).1;
    let mode = crate::direction::principal_mode(dom);
    let mut vertical = modes(&mut root, mode, Some(mode), &mut builder.derived.borrow_mut(), &|_| false);
    number(&mut root, 0);
    mark_outside(&mut root);
    share(&mut root);
    let top_layer = !builder.waiting.borrow().is_empty();
    let mut top = builder.top_layer();
    let mut next = TOP_ORDER;
    for b in &mut top {
        vertical |= modes(b, mode, None, &mut builder.derived.borrow_mut(), &|_| false);
        next = number(b, next);
        mark_outside(b);
        share(b);
    }
    // The styles that no box of an element holds: the root box holds them.
    root.held += builder.pending.take();
    let facts = BuildFacts {
        vertical,
        counters: builder.read_counters.get(),
        cut: builder.cut.get(),
        top: top_layer,
        anchors: crate::css::math::has_anchor_functions(),
        max_depth: builder.max_depth.get(),
    };
    let builder_styles = builder.styles.get();
    let derived = builder.derived.into_inner();
    let mut boxes = Boxes { root, top, derived, facts };
    // Each style that the walk counted has an owner. A walk that stopped can have styles without one: the page does not
    // use the tree of a pass above its limit, and it does not keep a tree that the stack guard cut.
    debug_assert!(super::meter::over() || facts.cut || builder_styles == style_bytes(&boxes), "a box tree that does not hold the styles of its elements");
    // Only a tree that stays needs the sweep. The boxes of a vertical tree have copies of the styles (`modes`).
    if boxes.can_update() {
        sweep(&boxes.root, &boxes.top, &mut boxes.derived);
    }
    Some(boxes)
}

/// The most elements whose boxes `update` builds again. With more, a build from nothing costs less.
const MAX_TARGETS: usize = 256;

/// The most rounds of `update`: a round that finds an element whose boxes cannot go into the place of its old box tries
/// again with the element around it.
const MAX_ROUNDS: usize = 8;

/// The element whose boxes `update` builds again for a changed node.
enum Owner {
    /// The tree is new: the root element or the document changed.
    All,
    /// The node has no box and changes no box.
    Nothing,
    Element(NodeId),
}

fn owner(dom: &Dom, n: NodeId) -> Owner {
    match dom.kind(n) {
        NodeKind::Element => Owner::Element(n),
        NodeKind::Document => Owner::All,
        // The children of a shadow root are the children of its host in the flat tree.
        NodeKind::Fragment => dom.shadow_host(n).map_or(Owner::Nothing, Owner::Element),
        _ => dom.flat_parent_element(n).map_or(Owner::Nothing, Owner::Element),
    }
}

/// The element around `n` whose box has the boxes of `n` as children: the nearest ancestor in the flat tree without
/// `display: contents`.
fn box_parent(dom: &Dom, n: NodeId) -> Option<NodeId> {
    let mut p = dom.flat_parent_element(n)?;
    while dom.style(p).is_some_and(|s| s.display == Display::Contents) {
        p = dom.flat_parent_element(p)?;
    }
    Some(p)
}

/// True if the builder reads the children of the element for the box of the element, or puts boxes of the element into
/// the boxes of its descendants. The boxes of its descendants are then not complete without the element.
fn reads_descendants(dom: &Dom, n: NodeId) -> bool {
    [Pseudo::FirstLetter, Pseudo::FirstLine].into_iter().any(|p| dom.pseudo_style(n, p).is_some()) || dom.is_html(n, "select")
}

/// True if the builder reads the children of the element for the place of each child box: the legend of a `fieldset`, and
/// the pairs of a ruby container.
fn arranges_children(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, "fieldset")
        || dom.style(n).is_some_and(|s| {
            matches!(s.display, Display::Ruby | Display::BlockRuby | Display::RubyBase | Display::RubyBaseContainer | Display::RubyText | Display::RubyTextContainer)
        })
}

/// An element whose boxes `update` builds again, and the depth of the walk at the element.
struct Target {
    node: NodeId,
    depth: usize,
}

/// What `targets` knows about the ancestors of an element in the flat tree.
#[derive(Clone, Copy)]
struct Ancestors {
    /// They reach the root element, and each has a style without `display: none`: the element can have boxes.
    shown: bool,
    /// The outermost one whose boxes read their descendants (`reads_descendants`).
    reader: Option<NodeId>,
    /// The depth of the walk of the builder at the element, without the element (`depth_of`).
    depth: usize,
}

/// The facts of the ancestors of `n`. `memo` keeps the facts of each element that the walk reaches, so the walks for many
/// elements read each ancestor one time.
fn ancestors(dom: &Dom, root: NodeId, memo: &mut HashMap<NodeId, Ancestors>, n: NodeId) -> Ancestors {
    let mut chain = Vec::new();
    let mut at = n;
    let mut facts = loop {
        if let Some(facts) = memo.get(&at) {
            break *facts;
        }
        match dom.flat_parent_element(at) {
            Some(p) => {
                chain.push(at);
                at = p;
            }
            None => {
                let facts = Ancestors { shown: at == root, reader: None, depth: 0 };
                memo.insert(at, facts);
                break facts;
            }
        }
    };
    for &c in chain.iter().rev() {
        facts = Ancestors {
            shown: facts.shown && dom.style(at).is_some_and(|s| s.display != Display::None),
            reader: facts.reader.or_else(|| reads_descendants(dom, at).then_some(at)),
            depth: facts.depth + depth_of(dom, at),
        };
        memo.insert(c, facts);
        at = c;
    }
    facts
}

/// The elements whose boxes `update` builds again for the elements `list`: the element itself, or an element around
/// it whose boxes depend on it. No element is in another one. Also the elements around them. `None`: the root element
/// must be built again.
fn targets(dom: &Dom, root: NodeId, list: &[NodeId]) -> Option<(Vec<Target>, std::collections::HashSet<NodeId>)> {
    let mut memo = HashMap::new();
    let mut nodes = Vec::new();
    let mut set = std::collections::HashSet::new();
    for &n in list {
        if n == root {
            return None;
        }
        // An element that is not in the flat tree of the document has no box. An element in an element without a style or
        // with `display: none` has no box too, but a reader around it can read it: a `select` reads the text of each
        // option.
        let facts = ancestors(dom, root, &mut memo, n);
        let mut node = match facts.reader {
            Some(r) if ancestors(dom, root, &mut memo, r).shown && dom.style(r).is_some_and(|s| s.display != Display::None) => r,
            Some(_) => continue,
            None if facts.shown => n,
            None => continue,
        };
        // The legend of a `fieldset`, and the parts of a ruby container.
        while let Some(p) = box_parent(dom, node).filter(|p| arranges_children(dom, *p)) {
            node = p;
        }
        if node == root {
            return None;
        }
        if set.insert(node) {
            nodes.push(node);
        }
    }
    // An element in another target needs no build of its own: `within` is true for an element in a target or below one.
    let mut within: HashMap<NodeId, bool> = HashMap::new();
    let mut out = Vec::new();
    let mut around = std::collections::HashSet::new();
    for node in nodes {
        let mut chain = Vec::new();
        let mut at = dom.flat_parent_element(node);
        let mut inside = false;
        while let Some(a) = at {
            if let Some(known) = within.get(&a) {
                inside = *known;
                break;
            }
            chain.push(a);
            at = dom.flat_parent_element(a);
        }
        for &a in chain.iter().rev() {
            inside |= set.contains(&a);
            within.insert(a, inside);
        }
        if inside {
            continue;
        }
        let mut at = dom.flat_parent_element(node);
        while let Some(a) = at.filter(|a| around.insert(*a)) {
            at = dom.flat_parent_element(a);
        }
        out.push(Target { node, depth: ancestors(dom, root, &mut memo, node).depth });
    }
    Some((out, around))
}

/// The places of the boxes of the targets in the tree: for each target, the paths from the root box. A path has the index
/// of each box in the children of its parent. The search goes only into the boxes of the elements `around` the targets
/// and into the boxes without an element.
fn find(root: &LayoutBox, targets: &[Target], around: &std::collections::HashSet<NodeId>) -> Vec<Vec<Vec<usize>>> {
    let index: HashMap<NodeId, usize> = targets.iter().enumerate().map(|(i, t)| (t.node, i)).collect();
    let mut out = vec![Vec::new(); targets.len()];
    // A list of work, not recursion: the tree can be deep.
    let mut work: Vec<(&LayoutBox, Vec<usize>)> = vec![(root, Vec::new())];
    while let Some((b, path)) = work.pop() {
        for (i, c) in b.children.iter().enumerate() {
            let at = || path.iter().copied().chain([i]).collect::<Vec<usize>>();
            match c.node {
                Some(n) if index.contains_key(&n) => out[index[&n]].push(at()),
                Some(n) if !around.contains(&n) => {}
                _ => work.push((c, at())),
            }
        }
    }
    out
}

fn at<'b>(root: &'b LayoutBox, path: &[usize]) -> &'b LayoutBox {
    path.iter().fold(root, |b, i| &b.children[*i])
}

fn at_mut<'b>(root: &'b mut LayoutBox, path: &[usize]) -> &'b mut LayoutBox {
    path.iter().fold(root, |b, i| &mut b.children[*i])
}

/// Adds to `out` the elements of `list` and the elements around them in the flat tree: their boxes can be different.
fn add_around(dom: &Dom, list: &[NodeId], out: &mut std::collections::HashSet<NodeId>) {
    for &n in list {
        let mut at = Some(n);
        while let Some(a) = at.filter(|a| out.insert(*a)) {
            at = dom.flat_parent_element(a);
        }
    }
}

/// True if the walk for the element can take the boxes of its children from the last build (`take_children`): the
/// builder only puts the boxes of the children into the box of the element and into anonymous boxes. The other elements
/// read or change the boxes of their children.
fn reuses_children(dom: &Dom, n: NodeId) -> bool {
    const OWN_CHILDREN: [&str; 13] = ["details", "select", "fieldset", "button", "textarea", "input", "legend", "option", "optgroup", "video", "audio", "object", "picture"];
    // The children of a shadow host are the children of its shadow root, and a change of the slots is a change of the host.
    !reads_descendants(dom, n)
        && !arranges_children(dom, n)
        && dom.shadow_root(n).is_none()
        && dom.element(n).is_some_and(|e| e.name.ns == html5ever::ns!(html) && !OWN_CHILDREN.contains(&&*e.name.local))
}

/// Takes from the old box of `parent` the boxes of its children in the flat tree that are not `dirty`: each such child has
/// one box with its node in the box of the parent or in an anonymous box there. Returns each box with its path in the box
/// of the parent; an empty box takes its place.
fn take_children(dom: &Dom, parent: NodeId, old: &mut LayoutBox, dirty: &std::collections::HashSet<NodeId>) -> Vec<(Vec<usize>, LayoutBox)> {
    // A box with content from other elements in it (`LayoutBox::outside`: a first letter, a first line) can have had that
    // content from the old style of the parent.
    if old.outside {
        return Vec::new();
    }
    let children: std::collections::HashSet<NodeId> = dom.flat_children(parent).filter(|c| dom.is_element(*c) && !dirty.contains(c)).collect();
    if children.is_empty() {
        return Vec::new();
    }
    // The places of the boxes of the children, and the number of boxes of each child.
    let mut found: Vec<(Vec<usize>, NodeId)> = Vec::new();
    let mut count: HashMap<NodeId, usize> = HashMap::new();
    let mut work: Vec<(&LayoutBox, Vec<usize>)> = vec![(&*old, Vec::new())];
    while let Some((b, path)) = work.pop() {
        for (i, c) in b.children.iter().enumerate() {
            let at = || path.iter().copied().chain([i]).collect::<Vec<usize>>();
            match c.node {
                None => work.push((c, at())),
                Some(n) if children.contains(&n) => {
                    // A part of an inline box, and a box on a first line, are not the box of the child alone.
                    let alone = c.cut == (false, false) && c.line.is_none();
                    *count.entry(n).or_default() += if alone { 1 } else { 2 };
                    found.push((at(), n));
                }
                Some(_) => {}
            }
        }
    }
    found
        .into_iter()
        .filter(|(_, n)| count[n] == 1)
        .map(|(path, _)| {
            let place = at_mut(old, &path);
            let empty = LayoutBox::new(place.style.clone(), None, BoxKind::Block);
            (path, std::mem::replace(place, empty))
        })
        .collect()
}

/// True if the builder treats the two boxes of one element the same when it makes the children of the box around them:
/// the anonymous boxes of tables, of inline content, and of flex and grid items. A part of an inline box with a block in
/// it is not alone: the other boxes of the element can have other nodes.
fn same_place(old: &LayoutBox, new: &LayoutBox) -> bool {
    old.cut == (false, false)
        && new.cut == (false, false)
        && std::mem::discriminant(&old.kind) == std::mem::discriminant(&new.kind)
        && old.node == new.node
        && old.style.display == new.style.display
        && old.is_inline_level() == new.is_inline_level()
        && old.is_out_of_flow() == new.is_out_of_flow()
        && old.is_floating() == new.is_floating()
        && old.is_table_part() == new.is_table_part()
        && old.is_collapsible_space() == new.is_collapsible_space()
}

/// Builds the boxes of the elements whose boxes can be different again, and puts them into the places of their old boxes
/// (docs/browser-design.md, section 6, "The box tree between passes"). `changed` has the changed nodes: the nodes of the
/// changes of the tree, and the elements with a new style. Returns false if the tree must be built from nothing; the tree
/// can then have new boxes in some places.
pub(crate) fn update(boxes: &mut Boxes, dom: &Dom, resources: &dyn Resources, changed: &[NodeId]) -> bool {
    let facts = boxes.facts;
    if !boxes.can_update() {
        return false;
    }
    let Some(root) = dom.root_element().filter(|r| boxes.root.node == Some(*r)) else { return false };
    let mut list: Vec<NodeId> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for &n in changed {
        if !crate::dom::is_live(dom, n) {
            continue;
        }
        match owner(dom, n) {
            Owner::All => return false,
            Owner::Nothing => {}
            Owner::Element(e) => {
                if seen.insert(e) {
                    list.push(e);
                }
            }
        }
    }
    // The changed elements and the elements around them: a later round keeps the changed elements of the earlier ones.
    let mut dirty = std::collections::HashSet::new();
    for _ in 0..MAX_ROUNDS {
        add_around(dom, &list, &mut dirty);
        let Some((targets, around)) = targets(dom, root, &list) else { return false };
        if targets.len() > MAX_TARGETS {
            return false;
        }
        if targets.is_empty() {
            return true;
        }
        let places = find(&boxes.root, &targets, &around);
        let builder = Builder::new(dom, resources);
        let mut again = Vec::new();
        let mut built = Vec::new();
        let mut failed = Vec::new();
        // The boxes that the walk takes from the old tree: the path of the box of the target, the path in that box, and the
        // node of the box.
        let mut taken: Vec<(Vec<usize>, Vec<usize>, NodeId)> = Vec::new();
        let mut taken_nodes = std::collections::HashSet::new();
        for (t, places) in targets.iter().zip(places) {
            // An element with more than one box, or without a box: the element around it has them.
            let [path] = <[Vec<usize>; 1]>::try_from(places).unwrap_or_else(|_| [Vec::new()]);
            // An element without a box of its own (`display: contents` or `none`) can have had boxes in the box around it.
            if path.is_empty() || dom.style(t.node).is_none_or(|s| matches!(s.display, Display::None | Display::Contents)) {
                again.push(box_parent(dom, t.node));
                continue;
            }
            if reuses_children(dom, t.node) {
                for (rel, b) in take_children(dom, t.node, at_mut(&mut boxes.root, &path), &dirty) {
                    let n = b.node.expect("the box of a child has its node");
                    taken.push((path.clone(), rel, n));
                    taken_nodes.insert(n);
                    builder.reuse.borrow_mut().insert(n, b);
                }
            }
            builder.depth.set(t.depth);
            let mut new = builder.element(t.node);
            // The styles that no new box holds: the round fails for this element, and the box of the element around it
            // holds them after the next round.
            super::meter::sub(builder.pending.take());
            // A counter, an element of the top layer, or a deeper tree than the last build: a build from nothing.
            if builder.read_counters.get() || !builder.waiting.borrow().is_empty() || builder.cut.get() || builder.max_depth.get() > facts.max_depth {
                return false;
            }
            match new.pop() {
                Some(mut b) if new.is_empty() && same_place(at(&boxes.root, &path), &b) => {
                    // The boxes that the walk took have the same content as in the last build.
                    let kept = |c: &LayoutBox| c.node.is_some_and(|n| taken_nodes.contains(&n));
                    if modes(&mut b, Mode::Htb, None, &mut builder.derived.borrow_mut(), &kept) {
                        return false;
                    }
                    mark_outside_with(&mut b, &kept);
                    built.push((path, b));
                }
                other => {
                    failed.extend(other);
                    failed.append(&mut new);
                    again.push(box_parent(dom, t.node));
                }
            }
        }
        if !again.is_empty() {
            // The boxes that the walk took go back into the old tree.
            let mut back = std::mem::take(&mut *builder.reuse.borrow_mut());
            let mut work: Vec<&mut LayoutBox> = built.iter_mut().map(|(_, b)| b).chain(failed.iter_mut()).collect();
            while let Some(b) = work.pop() {
                for c in b.children.iter_mut() {
                    match c.node {
                        Some(n) if taken_nodes.contains(&n) => {
                            let empty = LayoutBox::new(c.style.clone(), None, BoxKind::Block);
                            back.insert(n, std::mem::replace(c, empty));
                        }
                        _ => work.push(c),
                    }
                }
            }
            for (p, rel, n) in &taken {
                let Some(b) = back.remove(n) else { return false };
                *at_mut(at_mut(&mut boxes.root, p), rel) = b;
            }
            // The next round drops each element that is in the element around it.
            list = targets.iter().map(|t| t.node).collect();
            for p in again {
                let Some(p) = p else { return false };
                if !list.contains(&p) {
                    list.push(p);
                }
            }
            continue;
        }
        // A box of a node that went away can have the identity of a new node: no place can be in another one.
        built.sort_by(|a, b| a.0.cmp(&b.0));
        if built.windows(2).any(|w| w[1].0.starts_with(&w[0].0)) {
            return false;
        }
        for (path, b) in built.iter_mut() {
            std::mem::swap(at_mut(&mut boxes.root, path), b);
        }
        // The old boxes go away before the records of their styles.
        let paths: Vec<Vec<usize>> = built.into_iter().map(|(path, _)| path).collect();
        for path in &paths {
            for len in (0..path.len()).rev() {
                let b = at_mut(&mut boxes.root, &path[..len]);
                b.outside = b.own_outside || b.line.is_some() || b.children.iter().any(|c| c.outside);
            }
        }
        number(&mut boxes.root, 0);
        boxes.derived.extend(builder.derived.into_inner());
        sweep(&boxes.root, &boxes.top, &mut boxes.derived);
        return true;
    }
    false
}

/// Removes the records whose style no box has: the records of old boxes, and the records that the builder made for no box.
/// A record can be made from the style of an earlier record: that record stays too.
fn sweep(root: &LayoutBox, top: &[LayoutBox], derived: &mut Vec<Derived>) {
    let mut used: std::collections::HashSet<*const ComputedStyle> = std::collections::HashSet::new();
    let mut work: Vec<&LayoutBox> = vec![root];
    work.extend(top);
    while let Some(b) = work.pop() {
        used.insert(Rc::as_ptr(&b.style));
        if let Some(line) = &b.line {
            used.insert(Rc::as_ptr(&line.style));
        }
        work.extend(b.empty.as_deref());
        work.extend(b.children.iter());
    }
    let mut keep = vec![false; derived.len()];
    for (i, d) in derived.iter().enumerate().rev() {
        if used.contains(&Rc::as_ptr(&d.style)) {
            keep[i] = true;
            used.insert(Rc::as_ptr(&d.from));
        }
    }
    let mut keep = keep.into_iter();
    derived.retain(|_| keep.next().unwrap_or(false));
}

/// The bytes of the computed styles that the boxes of a tree hold for their elements (`LayoutBox::held`), for the check
/// of `build_all`. A list of work, not recursion: the tree can be deep.
fn style_bytes(boxes: &Boxes) -> usize {
    let mut sum = 0;
    let mut work: Vec<&LayoutBox> = vec![&boxes.root];
    work.extend(&boxes.top);
    while let Some(b) = work.pop() {
        sum += b.held;
        work.extend(b.empty.as_deref());
        work.extend(b.children.iter());
    }
    sum
}

/// The bytes that the boxes and the records of a tree hold in the count of a layout pass, for `Page::check_incremental`.
/// The shares of the lists of a style change when other styles share them, so the bytes of two equal trees can be
/// different; the page must count the bytes of its own tree.
pub(crate) fn bytes(boxes: &Boxes) -> usize {
    let mut sum: usize = boxes.derived.iter().map(|d| d.bytes).sum();
    let mut work: Vec<&LayoutBox> = vec![&boxes.root];
    work.extend(&boxes.top);
    while let Some(b) = work.pop() {
        sum += b.own_bytes() + b.held;
        work.extend(b.empty.as_deref());
        work.extend(b.children.iter());
    }
    sum
}

/// Compares two box trees, for `Page::check_incremental`. Returns the first difference.
pub(crate) fn compare(a: &Boxes, b: &Boxes) -> Result<(), String> {
    fn line(l: &Option<Box<OnLine>>) -> Option<(&ComputedStyle, Option<&str>)> {
        l.as_ref().map(|l| (&*l.style, l.text.as_ref().map(|t| t.text.as_str())))
    }
    /// The name of the first field that is different.
    fn one(x: &LayoutBox, y: &LayoutBox) -> Option<&'static str> {
        let fields = [
            ("node", x.node == y.node),
            ("kind", x.kind == y.kind),
            ("style", *x.style == *y.style),
            ("control", x.control == y.control),
            ("fieldset", x.fieldset == y.fieldset),
            ("span", x.span == y.span),
            ("text_start", x.text_start == y.text_start),
            ("hidden", x.hidden == y.hidden),
            ("cjk", x.cjk == y.cjk),
            ("cut", x.cut == y.cut),
            ("order", x.order == y.order),
            ("line", line(&x.line) == line(&y.line)),
            ("empty", x.empty.is_some() == y.empty.is_some()),
            ("outside", x.outside == y.outside),
            ("own_outside", x.own_outside == y.own_outside),
            ("children", x.children.len() == y.children.len()),
            ("shared", matches!(x.children, Kids::Shared(_)) == matches!(y.children, Kids::Shared(_))),
        ];
        fields.into_iter().find(|(_, same)| !same).map(|(name, _)| name)
    }
    let mut work: Vec<(&LayoutBox, &LayoutBox)> = vec![(&a.root, &b.root)];
    work.extend(a.top.iter().zip(&b.top));
    if a.top.len() != b.top.len() {
        return Err("the number of boxes of the top layer is different".to_string());
    }
    while let Some((x, y)) = work.pop() {
        if let Some(field) = one(x, y) {
            let show = |b: &LayoutBox| format!("{:?} {:?} order {} children {}", b.kind, b.node, b.order, b.children.len());
            return Err(format!("the field {field} of a kept box is different from a new build: {} and {}", show(x), show(y)));
        }
        work.extend(x.children.iter().zip(y.children.iter()));
    }
    if a.derived.len() != b.derived.len() {
        return Err(format!("the kept box tree has {} styles without an element, and a new build {}", a.derived.len(), b.derived.len()));
    }
    Ok(())
}

/// The box of a text control alone, for a new layout of its content (`super::relayout_control`). Its text box gets the
/// style that the box tree of the last layout made for it (`derived`), so that `patch_styles` finds that style later.
/// `None` if the element is not a text control without `field-sizing: content`, or if `derived` has no such style.
pub(crate) fn text_control_box(dom: &Dom, resources: &dyn Resources, node: NodeId, derived: &[Derived]) -> Option<LayoutBox> {
    let name = ["input", "textarea"].into_iter().find(|name| dom.is_html(node, name))?;
    let style = dom.style(node)?;
    let builder = Builder::new(dom, resources);
    let mut b = builder.special(node, name, style)?;
    if !matches!(b.control, Some(Control::TextInput { cols: Some(_) } | Control::TextArea { .. })) {
        return None;
    }
    let made = builder.derived.into_inner();
    let [made] = made.as_slice() else { return None };
    let kept = derived.iter().find(|d| Rc::ptr_eq(&d.from, style) && d.part == made.part && *d.style == *made.style)?;
    for c in b.children.iter_mut().filter(|c| Rc::ptr_eq(&c.style, &made.style)) {
        c.style = kept.style.clone();
    }
    Some(b)
}

/// Sets `LayoutBox::outside` for each box that has a box with content from other elements in it. A box on the first line
/// of a block with a `::first-line` style (`LayoutBox::line`) has such content too. Lists of work, not recursion: the
/// tree can be deep.
fn mark_outside(root: &mut LayoutBox) {
    mark_outside_with(root, &|_| false);
}

/// The same, for a box whose boxes for which `kept` is true have their flags already: the walk does not go into them.
fn mark_outside_with(root: &mut LayoutBox, kept: &dyn Fn(&LayoutBox) -> bool) {
    let own = |b: &LayoutBox, top: bool| if !top && kept(b) { b.outside } else { b.own_outside || b.line.is_some() };
    // Most trees have no such box. A walk that only reads finds that with less work than the walk below.
    let mut work: Vec<(&LayoutBox, bool)> = vec![(root, true)];
    let mut found = false;
    while let Some((b, top)) = work.pop() {
        if own(b, top) {
            found = true;
            break;
        }
        if top || !kept(b) {
            work.extend(b.children.iter().map(|c| (c, false)));
        }
    }
    if !found {
        return;
    }
    // The boxes in the order of a walk from the root, each with the index of its parent and its own flag.
    let mut list: Vec<(usize, bool)> = Vec::new();
    let mut work: Vec<(&LayoutBox, usize, bool)> = vec![(root, 0, true)];
    while let Some((b, parent, top)) = work.pop() {
        let at = list.len();
        list.push((parent, own(b, top)));
        if top || !kept(b) {
            work.extend(b.children.iter().rev().map(|c| (c, at, false)));
        }
    }
    // A parent comes before its children.
    for i in (1..list.len()).rev() {
        if list[i].1 {
            let parent = list[i].0;
            list[parent].1 = true;
        }
    }
    let mut flags = list.into_iter().map(|(_, flag)| flag);
    let mut work: Vec<(&mut LayoutBox, bool)> = vec![(root, true)];
    while let Some((b, top)) = work.pop() {
        b.outside = flags.next().unwrap_or(true);
        if top || !kept(b) {
            work.extend(b.children.iter_mut().rev().map(|c| (c, false)));
        }
    }
}

/// Gives each box its place in the order-modified document order: the tree order, with the items of a flex container
/// and of a grid in the order of the `order` property. `next` is the first number; the result is the number after
/// the last one.
fn number(root: &mut LayoutBox, mut next: u32) -> u32 {
    // A list of work, not recursion: the tree can be deep.
    let mut work = vec![root];
    while let Some(b) = work.pop() {
        b.order = next;
        next += 1;
        let start = work.len();
        let items = matches!(b.kind, BoxKind::Flex | BoxKind::Grid).then(|| b.style.clone());
        work.extend(b.children.iter_mut().rev());
        let Some(style) = items else { continue };
        if style.legacy_box || work[start..].iter().any(|c| c.style.order != 0) {
            // The list has the last child first. An absolutely positioned child has the order 0 (CSS Flexbox, 4.1).
            work[start..].sort_by_key(|c| std::cmp::Reverse(if c.is_out_of_flow() { 0 } else { c.style.flex_in(&style).2 }));
        }
    }
    next
}

/// Gives each box the style for the writing mode of its formatting context (`crate::writing::logical_style`),
/// and makes the boxes of the orthogonal flows. `principal` is the principal writing mode of the document: the
/// writing mode of the root box. A tree in which each box has `horizontal-tb` does not change. `forced` is the
/// writing mode that `root` must have; without it, the box has the writing mode of its style. `derived` gets the new
/// styles that `patch_styles` makes again. The walk does not go into the boxes for which `kept` is true: boxes of the last
/// build in a context with `horizontal-tb`. Returns true if a box has a writing mode that is not `horizontal-tb`, or is in
/// a formatting context with such a mode.
fn modes(root: &mut LayoutBox, principal: Mode, forced: Option<Mode>, derived: &mut Vec<Derived>, kept: &dyn Fn(&LayoutBox) -> bool) -> bool {
    let mut vertical = false;
    // The copies of the styles. The key has the address of a style; the copy keeps that style, so the address
    // is not used again.
    let mut copies: HashMap<(*const ComputedStyle, Mode), Rc<ComputedStyle>> = HashMap::new();
    let mut logical = |style: &Rc<ComputedStyle>, mode: Mode| -> Rc<ComputedStyle> {
        if mode == Mode::Htb {
            return style.clone();
        }
        copies
            .entry((Rc::as_ptr(style), mode))
            .or_insert_with(|| {
                super::meter::add(super::meter::STYLE);
                crate::writing::logical_style(style, mode)
            })
            .clone()
    };
    // A list of work, not recursion: the tree can be deep. An entry has a box, the writing mode of its
    // formatting context, and the mode that the box must have.
    let mut work: Vec<(&mut LayoutBox, Mode, Option<Mode>)> = vec![(root, principal, forced)];
    while let Some((b, outer, forced)) = work.pop() {
        let style = b.style.clone();
        let container = matches!(b.kind, BoxKind::Block | BoxKind::Flex | BoxKind::Grid | BoxKind::Table | BoxKind::Cell | BoxKind::Caption);
        let own = match forced {
            Some(mode) => mode,
            // A box without an element has the writing mode of the box around it.
            None if container && b.node.is_some() => Mode::of(style.writing_mode),
            None => outer,
        };
        vertical |= own != Mode::Htb || outer != Mode::Htb;
        let combine = outer.is_vertical()
            && style.text_combine_upright == TextCombine::All
            && matches!(&b.kind, BoxKind::Text(t) if !t.chars().all(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C')));
        let b = if combine {
            // The text is horizontal in a box that has the size of one character (`text-combine-upright`).
            let mut cell = ComputedStyle::anonymous(&style, Display::InlineBlock);
            cell.width = Size::Lp(LP::px(style.font_size));
            cell.line_height = LineHeight::Px(style.font_size);
            cell.text_align = TextAlign::Center;
            cell.text_wrap_mode = crate::style::TextWrapMode::Nowrap;
            cell.letter_spacing = 0.0;
            if cell.inherited.text.indent != TextIndent::ZERO {
                cell.inherited.text.indent = TextIndent::ZERO;
            }
            cell.writing_mode = WritingMode::HorizontalTb;
            // The cell gets one mark from the line (`layout::inline::emphasis`).
            if cell.inherited.text.emphasis_style != TextEmphasisStyle::None {
                cell.inherited.text.emphasis_style = TextEmphasisStyle::None;
            }
            let cell = Rc::new(cell);
            super::meter::add(3 * super::meter::STYLE + cell.group_bytes());
            let outer_style = logical(&Rc::new(ComputedStyle::anonymous(&style, Display::InlineBlock)), outer);
            let mut text = std::mem::replace(b, LayoutBox::new(outer_style, None, BoxKind::Orthogonal));
            text.style = Rc::new(ComputedStyle::anonymous(&cell, Display::Inline));
            text.set_line(None);
            let mut inner = LayoutBox::new(cell, None, BoxKind::Block);
            inner.children.push(text);
            b.children.push(inner);
            continue;
        } else if own == outer {
            b.style = logical(&style, outer);
            b
        } else if matches!(b.kind, BoxKind::Cell | BoxKind::Caption) {
            // The table reads the cell. The content of the cell is the orthogonal flow.
            b.style = logical(&style, outer);
            let anon = Rc::new(ComputedStyle::anonymous(&style, Display::Block));
            let bytes = super::meter::STYLE + std::mem::size_of::<Derived>();
            super::meter::add(bytes);
            derived.push(Derived { borrowed: anon.borrowed(&style, None), kept: None, from: style.clone(), style: anon.clone(), marker: None, part: DerivedPart::Anonymous, bytes });
            let mut inner = LayoutBox::new(logical(&anon, own), None, BoxKind::Block);
            inner.children = b.children.take().into();
            let mut facade = LayoutBox::new(logical(&anon, outer), None, BoxKind::Orthogonal);
            facade.children.push(inner);
            b.children.push(facade);
            &mut b.children[0].children[0]
        } else {
            let mut inner = std::mem::replace(b, LayoutBox::new(logical(&style, outer), b.node, BoxKind::Orthogonal));
            inner.style = logical(&style, own);
            b.children.push(inner);
            &mut b.children[0]
        };
        if let Some(line) = &mut b.line {
            line.style = logical(&line.style, own);
        }
        // Only these two have a size without content.
        if (b.kind == BoxKind::Grid || b.style.is_multicol()) && !b.children.is_empty() && b.style.containment(false).has(Contain::SIZE | Contain::INLINE_SIZE) {
            let mut empty = LayoutBox::new(b.style.clone(), b.node, b.kind.clone());
            empty.control = b.control.clone();
            b.empty = Some(Box::new(empty));
        }
        for c in b.children.iter_mut().filter(|c| own != Mode::Htb || !kept(c)) {
            work.push((c, own, None));
        }
    }
    vertical
}

/// Lets the layout copy the boxes that can have position options (`super::anchor`).
fn share(root: &mut LayoutBox) {
    if !crate::css::math::has_anchor_functions() {
        return;
    }
    let mut work = vec![root];
    while let Some(b) = work.pop() {
        if super::anchor::is_anchored(b) {
            if let (BoxKind::Orthogonal, Some(inner)) = (&b.kind, b.children.first_mut()) {
                inner.children.share();
            } else {
                b.children.share();
            }
        }
        work.extend(&mut b.children);
    }
}

/// A style that the tree builder made from another style, for a box without an element: a text box, an anonymous
/// box, a marker. `patch_styles` makes it again when the other style changes.
pub(crate) struct Derived {
    from: Rc<ComputedStyle>,
    style: Rc<ComputedStyle>,
    /// For the style of a marker box: the style of `::marker`, if the list item has one.
    marker: Option<Option<Rc<ComputedStyle>>>,
    part: DerivedPart,
    /// The lists and the groups that `style` has from `from`: `style` counts no part of them.
    borrowed: Borrowed,
    /// The same for the style that a box of the kept box tree has, after `patch_styles` made `style` again: that box
    /// keeps its style until the next layout pass.
    kept: Option<Box<(std::rc::Weak<ComputedStyle>, Borrowed)>>,
    /// The bytes that the record and its style hold in the count of the layout pass.
    bytes: usize,
}

impl Drop for Derived {
    fn drop(&mut self) {
        super::meter::sub(self.bytes);
    }
}

/// What a box without an element is.
#[derive(Clone, Copy, PartialEq)]
enum DerivedPart {
    /// A box with only the inherited properties.
    Anonymous,
    /// The box of the content of a `fieldset`.
    Fieldset,
    /// The box of an element whose scroll bars take this space (`crate::bars`).
    Bars(Edges),
    /// The box of a `::first-letter` with `initial-letter` (`ComputedStyle::initial_box`).
    Initial,
    /// The box of a symbol or of an image (`None`) that is the marker in a line.
    Inside(Option<Bullet>),
    /// The box of the text in an `input` that is a button: it does not read the `line-height` of the author.
    ButtonText,
    /// The box of the text in a drop-down list: it has the room of the arrow.
    MenuText,
}

/// The padding around the text of a drop-down list, as in Chrome: top, start, bottom, and end (the arrow).
const MENU_PADDING: [f32; 4] = [1.0, 4.0, 1.0, 12.0];

impl Derived {
    fn make(from: &ComputedStyle, display: Display, marker: &Option<Option<Rc<ComputedStyle>>>, part: DerivedPart) -> ComputedStyle {
        if part == DerivedPart::Fieldset {
            return ComputedStyle::fieldset_content(from, display);
        }
        if matches!(part, DerivedPart::ButtonText | DerivedPart::MenuText) {
            let mut s = ComputedStyle::anonymous(from, display);
            s.line_height = LineHeight::Normal;
            if part == DerivedPart::MenuText {
                (s.overflow_x, s.overflow_y) = (Overflow::Clip, Overflow::Clip);
                s.overflow_clip_margin.edge = crate::style::BgBox::ContentBox;
                if from.appearance != Appearance::None {
                    let [top, start, bottom, end] = MENU_PADDING.map(|v| LP::px(v * from.used_zoom()));
                    (s.padding_top, s.padding_bottom) = (top, bottom);
                    (s.padding_left, s.padding_right) = if s.direction == Direction::Rtl { (end, start) } else { (start, end) };
                }
            }
            return s;
        }
        if let DerivedPart::Bars(edges) = part {
            let mut s = from.clone();
            s.bars = edges;
            return s;
        }
        if let (DerivedPart::Initial, Some(of)) = (part, from.initial_box) {
            let mut s = from.clone();
            let px = |v: f32| Size::Lp(LP::px(v));
            if s.float == Float::None {
                s.float = if s.direction == Direction::Rtl { Float::Right } else { Float::Left };
            }
            s.display = display;
            s.font_size = of.font_size;
            s.line_height = LineHeight::Px(of.line_height);
            s.box_sizing = BoxSizing::ContentBox;
            (s.height, s.min_height, s.max_height) = (px(of.height), Size::Auto, Size::Auto);
            // The border and the padding do not move the letter or the lines.
            let zero = LP::px(0.0);
            let border = s.border_widths();
            let edge = |width: f32, padding: &LP| -(width + padding.resolve(0.0));
            if s.margin_top.is_auto() || matches!(&s.margin_top, Size::Lp(l) if *l == zero) {
                s.margin_top = px(edge(border.top, &s.padding_top));
            }
            if s.margin_bottom.is_auto() || matches!(&s.margin_bottom, Size::Lp(l) if *l == zero) {
                s.margin_bottom = px(edge(border.bottom, &s.padding_bottom));
            }
            return s;
        }
        let mut s = ComputedStyle::anonymous(from, display);
        // The marker box has no box properties of its own in this implementation: only the text properties count.
        if let Some(Some(ms)) = marker {
            s.color = ms.color;
            s.font_family = ms.font_family.clone();
            s.font_size = ms.font_size;
            s.font_weight = ms.font_weight;
            s.font_style = ms.font_style;
            s.letter_spacing = ms.letter_spacing;
            s.text_transform = ms.text_transform;
        }
        if let DerivedPart::Inside(symbol) = part {
            let (start, end) = super::marker::inside_margins(symbol, &s);
            let mode = crate::writing::Mode::of(s.writing_mode);
            // The inline start is the side 3, and the inline end is the side 1.
            for (side, v) in [(3, start), (1, end)] {
                let margins = [&mut s.margin_top, &mut s.margin_right, &mut s.margin_bottom, &mut s.margin_left];
                *margins.into_iter().nth(crate::writing::physical_side(mode, s.direction, side)).unwrap() = Size::Lp(LP::px(v));
            }
        }
        s
    }
}

/// The old and the new style of an element.
pub(crate) type Patch = (Rc<ComputedStyle>, Rc<ComputedStyle>);

type FastMap<K, V> = gloria_js::heap::FastMap<K, V>;

/// Puts new styles into the fragment tree after a change that needs no layout. Each fragment that has the old
/// style of a pair gets the new style, and the styles that the builder made from an old style are made again from
/// the new style. Returns false if a pair found no fragment and no style made from it: then the fragment tree
/// does not show the element as the style slot has it, and layout must run.
pub(crate) fn patch_styles(root: &mut Fragment, derived: &mut [Derived], pairs: &[Patch]) -> bool {
    // The key is the address of an old style. The value holds the old style, so the address is not used again. The walk
    // looks up the style of each fragment: the hash of `FastMap` costs less than the hash of `HashMap`.
    let mut map: FastMap<*const ComputedStyle, (Patch, bool)> = pairs.iter().map(|p| (Rc::as_ptr(&p.0), (p.clone(), false))).collect();
    // A style comes after the style that it is made from.
    // The records whose old style has an owner other than the record and the fragments: a box of the kept box tree.
    let mut boxed = Vec::new();
    for (i, d) in derived.iter_mut().enumerate() {
        if d.kept.as_ref().is_some_and(|kept| kept.0.strong_count() == 0) {
            d.kept = None;
        }
        let Some((pair, found)) = map.get_mut(&Rc::as_ptr(&d.from)) else { continue };
        *found = true;
        let from = pair.1.clone();
        let style = Rc::new(Derived::make(&from, d.style.display, &d.marker, d.part));
        let borrowed = std::mem::replace(&mut d.borrowed, style.borrowed(&from, d.marker.as_ref().and_then(|m| m.as_deref())));
        let old = std::mem::replace(&mut d.style, style.clone());
        d.from = from;
        if d.kept.is_none() {
            boxed.push((i, Rc::downgrade(&old), borrowed));
        }
        map.insert(Rc::as_ptr(&old), ((old, style), true));
    }
    fn walk(f: &mut Fragment, map: &mut FastMap<*const ComputedStyle, (Patch, bool)>) {
        if crate::guard::stack_low() {
            return;
        }
        for c in &mut f.children {
            walk(c, map);
        }
        let style = match &mut f.kind {
            FragKind::Box(b) => &mut b.style,
            FragKind::Text(t) => &mut t.style,
            FragKind::Line => return,
        };
        if let Some((pair, found)) = map.get_mut(&Rc::as_ptr(style)) {
            *style = pair.1.clone();
            *found = true;
        }
    }
    walk(root, &mut map);
    let all = map.values().all(|(_, found)| *found);
    // The old style of such a record has the lists of the new style of its element, if an effect made that style. It
    // stays no owner of them (`style::Borrowed`).
    drop(map);
    for (i, old, borrowed) in boxed {
        if old.strong_count() != 0 {
            derived[i].kept = Some(Box::new((old, borrowed)));
        }
    }
    all
}

/// The styles of the text boxes of one element: an element can have many text nodes.
#[derive(Default)]
struct TextStyles {
    own: Option<Rc<ComputedStyle>>,
    /// On the first line.
    line: Option<Rc<ComputedStyle>>,
}

struct Builder<'a> {
    dom: &'a Dom,
    resources: &'a dyn Resources,
    counters: RefCell<Counters>,
    derived: RefCell<Vec<Derived>>,
    /// The elements of the top layer that the walk of the tree found, with the counters at their place. Their
    /// boxes are not at that place (`top_layer`).
    waiting: RefCell<Vec<(NodeId, Counters)>>,
    /// The element of the top layer whose boxes `top_layer` makes.
    placed: Cell<Option<NodeId>>,
    /// `content_parts` read a counter or the depth of the quotation marks: values of other elements.
    counted: Cell<bool>,
    /// The same, for each box that the builder made: it stays true.
    read_counters: Cell<bool>,
    /// The bytes of the styles that `open_element` counted for the element whose boxes are not complete
    /// (`LayoutBox::held`), and for the elements in it that have no box.
    pending: Cell<usize>,
    /// The bytes of all styles that `open_element` counted. `build_all` compares them with the bytes that the boxes hold.
    styles: Cell<usize>,
    /// The depth of the element that the walk is at, and the largest depth (`depth_of`).
    depth: Cell<usize>,
    max_depth: Cell<usize>,
    /// The stack guard stopped the walk: the tree has no boxes below some element.
    cut: Cell<bool>,
    /// The boxes of the last build that `update` gives the walk for elements whose boxes stay the same (`element`).
    reuse: RefCell<HashMap<NodeId, LayoutBox>>,
}

impl<'a> Builder<'a> {
    fn new(dom: &'a Dom, resources: &'a dyn Resources) -> Builder<'a> {
        Builder {
            dom,
            resources,
            counters: RefCell::new(Counters::default()),
            derived: RefCell::new(Vec::new()),
            waiting: RefCell::new(Vec::new()),
            placed: Cell::new(None),
            counted: Cell::new(false),
            read_counters: Cell::new(false),
            pending: Cell::new(0),
            styles: Cell::new(0),
            depth: Cell::new(0),
            max_depth: Cell::new(0),
            cut: Cell::new(false),
            reuse: RefCell::new(HashMap::new()),
        }
    }

    /// Records that a box reads a value of other elements: a counter, or the depth of the quotation marks.
    fn read_counter(&self) {
        self.counted.set(true);
        self.read_counters.set(true);
    }
}

/// The depth that an element adds to the walk of the builder. The frames of `details_children` and of a list box make the
/// stack of these two deeper for each level.
fn depth_of(dom: &Dom, node: NodeId) -> usize {
    if dom.is_html(node, "details") || dom.is_html(node, "select") {
        3
    } else {
        1
    }
}

/// The text of a button that is an `input` element. `None` for each other element.
pub(crate) fn button_label(dom: &Dom, node: NodeId) -> Option<String> {
    if !dom.is_html(node, "input") {
        return None;
    }
    let default = match &*dom.attr(node, "type")?.to_ascii_lowercase() {
        "submit" => "Submit",
        "reset" => "Reset",
        "button" => "",
        _ => return None,
    };
    Some(if dom.has_attr(node, "value") { dom.control_value(node) } else { default.to_string() })
}

/// The text of a box with the style `style`: after `text-transform` and `-webkit-text-security`.
fn shown_text(text: &str, style: &ComputedStyle) -> String {
    match style.inherited.text.security.mark() {
        // White space has a mark too, so it does not collapse and shows no length of a word. A text of only white space
        // can have no box: the inline layout puts the marks in (`Collector::text`).
        Some(_) if !style.keeps_spaces() && text.trim_ascii().is_empty() => text.to_string(),
        Some(mark) => std::iter::repeat_n(mark, text.chars().count()).collect(),
        None => transform_text(text, style.text_transform),
    }
}

/// A part of a text after `text-transform`, for a text that a script or the clipboard gets. The text before the part
/// decides about `capitalize`.
pub(crate) fn transformed_part<'a>(text: &'a str, part: std::ops::Range<usize>, transform: TextTransform) -> std::borrow::Cow<'a, str> {
    let plain = &text[part.clone()];
    if transform == TextTransform::NONE {
        return plain.into();
    }
    let before = transform_text(&text[..part.start], transform).len();
    transform_text(&text[..part.end], transform).get(before..).map_or(plain.into(), |t| t.to_string().into())
}

/// The offset of each character of a text with marks of `-webkit-text-security`, and the end of the text.
fn hidden_text(text: &str, style: &ComputedStyle) -> Option<Rc<[u32]>> {
    style.inherited.text.security.mark()?;
    Some(text.char_indices().map(|(i, _)| i).chain([text.len()]).map(|i| i as u32).collect())
}

/// The text on the first line, if `text-transform` gives another text there. A mark hides each of the two texts.
fn line_text(text: &str, line: &ComputedStyle, usual: &ComputedStyle) -> Option<LineText> {
    let hidden = usual.inherited.text.security.mark().is_some();
    (line.text_transform != usual.text_transform && !hidden).then(|| LineText::new(text, line.text_transform, usual.text_transform))
}

/// The text after `text-transform`.
pub(crate) fn transform_text(text: &str, transform: TextTransform) -> String {
    if transform.full_width || transform.full_size_kana {
        let cased = transform_text(text, TextTransform { case: transform.case, ..TextTransform::NONE });
        return cased
            .chars()
            .map(|c| if transform.full_size_kana { super::kana::full_size_kana(c) } else { c })
            .map(|c| if transform.full_width { super::kana::full_width(c) } else { c })
            .collect();
    }
    match transform.case {
        TextCase::None => text.to_string(),
        TextCase::Uppercase => unicode::uppercase_text(text),
        TextCase::Lowercase => unicode::lowercase_text(text),
        TextCase::Capitalize => {
            let mut out = String::with_capacity(text.len());
            let mut start = true;
            for c in text.chars() {
                if start && unicode::is_alphabetic(c) {
                    out.extend(unicode::uppercase(c));
                } else {
                    out.push(c);
                }
                start = !(unicode::is_alphanumeric(c) || c == '\'');
            }
            out
        }
    }
}

fn kind_for(display: Display) -> BoxKind {
    match display {
        Display::Inline | Display::Ruby | Display::RubyBase | Display::RubyBaseContainer => BoxKind::Inline,
        Display::Flex | Display::InlineFlex => BoxKind::Flex,
        Display::Grid | Display::InlineGrid => BoxKind::Grid,
        Display::Table | Display::InlineTable => BoxKind::Table,
        Display::TableRowGroup | Display::TableHeaderGroup | Display::TableFooterGroup => BoxKind::RowGroup,
        Display::TableRow => BoxKind::Row,
        Display::TableCell => BoxKind::Cell,
        Display::TableCaption => BoxKind::Caption,
        Display::TableColumn => BoxKind::Column,
        Display::TableColumnGroup => BoxKind::ColumnGroup,
        _ => BoxKind::Block,
    }
}

/// The counters of the document at one place of the walk through the tree (CSS Lists Level 3, section 4), and
/// the depth of the quotation marks.
#[derive(Clone, Default)]
struct Counters {
    /// The counters of each name, from the outermost one: the value, and the depth of the element that made it.
    map: HashMap<String, Vec<(i32, usize)>>,
    /// The number of ancestors of the element that the walk is at.
    depth: usize,
    /// The depth of the children of the nearest element with style containment. A counter that is older than this
    /// element does not change in it.
    contained: usize,
    quotes: usize,
}

impl Counters {
    /// Makes a new counter. It replaces a counter that an earlier sibling made: the scope of that one ends here.
    fn reset(&mut self, name: &str, value: i32) {
        let depth = self.depth;
        let stack = self.map.entry(name.to_string()).or_default();
        match stack.last_mut() {
            Some(top) if top.1 == depth => top.0 = value,
            _ => stack.push((value, depth)),
        }
    }

    /// The innermost counter with a name. A name without a counter gets one with the value 0.
    fn top(&mut self, name: &str) -> &mut i32 {
        let (depth, contained) = (self.depth, self.contained);
        let stack = self.map.entry(name.to_string()).or_default();
        // A change in a box with style containment makes a counter of that box (CSS Containment 2, section 3.4).
        if stack.last().is_none_or(|c| c.1 < contained) {
            stack.push((0, if contained == 0 { depth } else { contained }));
        }
        let last = stack.len() - 1;
        &mut stack[last].0
    }

    fn value(&self, name: &str) -> i32 {
        self.map.get(name).and_then(|s| s.last()).map_or(0, |c| c.0)
    }

    /// Applies the counter properties of one box: the resets, then the increments, then the sets.
    /// `list_item` has the values for the `list-item` counter that the element gives without a declaration.
    fn apply(&mut self, style: &ComputedStyle, list_item: [Option<i32>; 3]) {
        let lists = [&style.counter_reset, &style.counter_increment, &style.counter_set];
        for (step, list) in lists.into_iter().enumerate() {
            let mut all: Vec<(&str, i32)> = list.iter().map(|(n, v)| (n.as_str(), *v)).collect();
            if let Some(v) = list_item[step].filter(|_| !list.iter().any(|(n, _)| n == "list-item")) {
                all.push(("list-item", v));
            }
            for (name, v) in all {
                match step {
                    0 => self.reset(name, v),
                    1 => {
                        let top = self.top(name);
                        *top = top.saturating_add(v);
                    }
                    _ => *self.top(name) = v,
                }
            }
        }
    }

    /// Starts the children of an element. `contains`: the element has style containment. Gives the value for
    /// `leave_children`.
    fn enter_children(&mut self, contains: bool) -> Option<(usize, usize)> {
        self.depth += 1;
        contains.then(|| (std::mem::replace(&mut self.contained, self.depth), self.quotes))
    }

    /// Ends the scope of the counters that the children of an element made.
    fn leave_children(&mut self, outside: Option<(usize, usize)>) {
        if let Some((contained, quotes)) = outside {
            (self.contained, self.quotes) = (contained, quotes);
        }
        let depth = self.depth;
        for stack in self.map.values_mut() {
            while stack.last().is_some_and(|c| c.1 >= depth) {
                stack.pop();
            }
        }
        self.depth -= 1;
    }
}

/// A part of the generated content of a box.
enum Part {
    Text(String),
    Image(ImageInfo),
}

fn is_punctuation(c: char) -> bool {
    c.is_ascii_punctuation()
        || matches!(c, '\u{2018}'..='\u{201F}' | '\u{00AB}' | '\u{00BB}' | '\u{3001}'..='\u{3003}' | '\u{3008}'..='\u{3011}' | '\u{FF08}' | '\u{FF09}' | '\u{2014}' | '\u{2026}' | '\u{00A1}' | '\u{00BF}')
}

/// What `Builder::open_element` gives.
enum Start {
    /// The element is complete: it has no box, or it is a replaced element or a form control.
    Done(Vec<LayoutBox>),
    /// `display: contents`: the boxes of the children replace the element.
    Contents(Rc<ComputedStyle>),
    Open(Box<Open>),
}

/// A box that waits for the boxes of its children.
struct Open {
    b: LayoutBox,
    /// The marker, its style, and true if its text is the value of a counter.
    marker: Option<(Marker, Rc<ComputedStyle>, bool)>,
}

impl Builder<'_> {
    /// An attribute that is a non-negative integer greater than zero, or the default. A large value saturates.
    fn attr_u32(&self, node: NodeId, name: &str, default: u32) -> u32 {
        let value = self.dom.attr(node, name).and_then(crate::microsyntax::parse_non_negative_integer);
        value.filter(|v| *v > 0).map_or(default, |v| v.min(u32::MAX as i64) as u32)
    }

    /// The values for the `list-item` counter that an element gives without a declaration: the reset of a list,
    /// the increment of a list item, and the `value` attribute of an `li`.
    fn list_item_counter(&self, node: NodeId, style: &ComputedStyle, html: bool, name: &str) -> [Option<i32>; 3] {
        let dom = self.dom;
        // The rules for parsing integers. A value outside of the range of `i32` is an error, as for the reflection
        // of a `long` attribute.
        let number = |n: NodeId, attr: &str| dom.attr(n, attr).and_then(crate::microsyntax::parse_integer).and_then(|v| i32::try_from(v).ok());
        let reversed = |n: NodeId| dom.is_html(n, "ol") && dom.has_attr(n, "reversed");
        let reset = match name {
            "ol" if html && reversed(node) => {
                // A reversed list counts down to 1, or from its `start` attribute.
                let items = || {
                    dom.children(node).filter(|c| dom.style(*c).is_some_and(|s| s.display == Display::ListItem)).count() as i32
                };
                Some(number(node, "start").unwrap_or_else(items).saturating_add(1))
            }
            "ol" if html => Some(number(node, "start").unwrap_or(1).saturating_sub(1)),
            "ul" | "menu" | "dir" if html => Some(0),
            _ => None,
        };
        let item = style.display == Display::ListItem;
        let step = if dom.parent(node).is_some_and(reversed) { -1 } else { 1 };
        let set = if item && html && name == "li" { number(node, "value") } else { None };
        [reset, item.then_some(step), set]
    }

    /// The parts of the generated content of a box: the text, and the images that are loaded.
    fn content_parts(&self, items: &[ContentItem], style: &ComputedStyle, node: NodeId) -> Vec<Part> {
        let mut parts: Vec<Part> = Vec::new();
        let mut counters = self.counters.borrow_mut();
        let find = |name: &str| self.resources.counter_style(self.dom, node, name);
        for item in items {
            let text = match item {
                ContentItem::Text(t) => t.clone(),
                ContentItem::Alt(_) => continue,
                ContentItem::Counter(name, ty) => {
                    self.read_counter();
                    counter_text(&find, ty, counters.value(name))
                }
                ContentItem::Counters(name, separator, ty) => {
                    self.read_counter();
                    match counters.map.get(name).filter(|s| !s.is_empty()) {
                        Some(stack) => stack.iter().map(|c| counter_text(&find, ty, c.0)).collect::<Vec<_>>().join(separator),
                        None => counter_text(&find, ty, 0),
                    }
                }
                ContentItem::OpenQuote | ContentItem::NoOpenQuote => {
                    self.read_counter();
                    counters.quotes += 1;
                    match item {
                        ContentItem::OpenQuote => style.quotes.mark(counters.quotes - 1, true).to_string(),
                        _ => String::new(),
                    }
                }
                ContentItem::CloseQuote | ContentItem::NoCloseQuote => {
                    self.read_counter();
                    // A closing mark without an open quotation shows nothing.
                    if counters.quotes == 0 {
                        continue;
                    }
                    counters.quotes -= 1;
                    match item {
                        ContentItem::CloseQuote => style.quotes.mark(counters.quotes, false).to_string(),
                        _ => String::new(),
                    }
                }
                ContentItem::Image(url) => {
                    if let Some(info) = self.resources.image(url) {
                        parts.push(Part::Image(info));
                    }
                    continue;
                }
            };
            match parts.last_mut() {
                Some(Part::Text(t)) => t.push_str(&text),
                _ => parts.push(Part::Text(text)),
            }
        }
        parts
    }

    /// The box of a marker in the line of a list item.
    fn inside_marker(&self, marker: Marker, style: &Rc<ComputedStyle>) -> LayoutBox {
        let inline = self.anonymous(style, Display::Inline);
        let atom = |symbol: Option<Bullet>, kind: BoxKind| {
            LayoutBox::new(self.derive(style, Display::InlineBlock, None, DerivedPart::Inside(symbol)), None, kind)
        };
        match marker {
            Marker::Bullet(b) => {
                // The line gets the height of the font of the marker from the inline box.
                let mut line = LayoutBox::new(inline, None, BoxKind::Inline);
                let mut symbol = atom(Some(b), BoxKind::Block);
                symbol.control = Some(Control::Symbol(b));
                line.children.push(symbol);
                line
            }
            Marker::Text(t) => LayoutBox::new(inline, None, BoxKind::Text(t)),
            Marker::Image(info) => atom(None, BoxKind::Replaced(Replaced::Image { info: Some(info), density: 1.0 })),
        }
    }

    /// The marker of a list item and the style of its box. `node` is the list item.
    fn marker(&self, node: NodeId, style: &Rc<ComputedStyle>) -> Option<(Marker, Rc<ComputedStyle>)> {
        let own = self.dom.pseudo_style(node, Pseudo::Marker);
        let marker_style = self.derive(style, Display::Block, Some(own.cloned()), DerivedPart::Anonymous);
        let marker = match own.map(|ms| &ms.content) {
            Some(Content::None) => return None,
            Some(Content::Items(items)) => {
                let parts = self.content_parts(items, &marker_style, node);
                match parts.into_iter().next()? {
                    Part::Image(info) => Marker::Image(info),
                    Part::Text(t) => Marker::Text(t),
                }
            }
            _ => {
                let image = style.list_style_image.url().and_then(|url| self.resources.image(url));
                let n = self.counters.borrow().value("list-item");
                match (&style.list_style_type, image) {
                    (_, Some(info)) => Marker::Image(info),
                    (ListStyleType::None, None) => return None,
                    (ListStyleType::Str(s), None) => Marker::Text(s.to_string()),
                    (ListStyleType::Style(ty), None) => {
                        // An `@counter-style` rule cannot define the names of the bullets.
                        let bullet = match ty {
                            CounterStyle::Name(name) => Bullet::from_kw(name),
                            CounterStyle::Symbols(_) => None,
                        };
                        match bullet {
                            Some(b) => Marker::Bullet(b),
                            None => {
                                self.read_counter();
                                let find = |name: &str| self.resources.counter_style(self.dom, node, name);
                                Marker::Text(marker_text(&find, ty, n))
                            }
                        }
                    }
                }
            }
        };
        Some((marker, marker_style))
    }

    /// Puts the first letter of the content of a block container into a box with the style of `::first-letter`.
    /// Returns true when the search is at its end.
    /// `line` is the style of the letter on a first line with a `::first-line` style.
    fn first_letter(&self, boxes: &mut Vec<LayoutBox>, style: &Rc<ComputedStyle>, line: Option<&Rc<ComputedStyle>>) -> bool {
        for i in 0..boxes.len() {
            let c = &mut boxes[i];
            match &c.kind {
                BoxKind::Marker(_) => continue,
                BoxKind::Text(t) => {
                    let start = t.len() - t.trim_start_matches(unicode::is_white_space).len();
                    if start == t.len() {
                        continue;
                    }
                    // The letter, with the punctuation before it and after it.
                    let rest = &t[start..];
                    let mut end = 0;
                    let mut letter = false;
                    for (idx, ch) in rest.char_indices() {
                        if is_punctuation(ch) {
                            end = idx + ch.len_utf8();
                        } else if !letter && !unicode::is_white_space(ch) {
                            letter = true;
                            end = idx + ch.len_utf8();
                        } else {
                            break;
                        }
                    }
                    let (space, first, tail) = (t[..start].to_string(), rest[..end].to_string(), rest[end..].to_string());
                    let base = c.text_start;
                    let hidden = c.hidden.clone();
                    let on_line = c.line.clone();
                    let text = |text: String, at: usize| {
                        let len = text.len();
                        let mut b = LayoutBox::new(c.style.clone(), c.node, BoxKind::Text(text));
                        b.text_start = base + at as u32;
                        b.set_hidden(hidden.clone());
                        if let Some(line) = &on_line {
                            let text = line.text.as_ref().map(|t| t.split(at).1.split(len).0);
                            b.set_line(Some(OnLine { style: line.style.clone(), text }));
                        }
                        b
                    };
                    let mut new = Vec::new();
                    if !space.is_empty() {
                        new.push(text(space, 0));
                    }
                    let initial = style.initial_box.map(|_| self.derive(style, Display::Block, None, DerivedPart::Initial));
                    // The box of `initial-letter` is the same on a first line with a style.
                    let line = line.filter(|_| initial.is_none());
                    let style = initial.as_ref().unwrap_or(style);
                    let mut b = LayoutBox::new(style.clone(), None, kind_for(style.display));
                    // The style of the letter belongs to a box around it.
                    b.own_outside = true;
                    let inner = self.anonymous(style, Display::Inline);
                    let mut letter = LayoutBox::new(inner, c.node, BoxKind::Text(shown_text(&first, style)));
                    letter.text_start = base + start as u32;
                    letter.set_hidden(hidden.clone());
                    if let Some(line) = line {
                        let text = line_text(&first, line, style);
                        letter.set_line(Some(OnLine { style: self.anonymous(line, Display::Inline), text }));
                        b.set_line(Some(OnLine { style: line.clone(), text: None }));
                    }
                    b.children.push(letter);
                    new.push(b);
                    if !tail.is_empty() {
                        new.push(text(tail, start + end));
                    }
                    boxes.splice(i..=i, new);
                    return true;
                }
                _ if c.is_out_of_flow() || c.is_floating() => continue,
                BoxKind::Inline => {
                    if self.first_letter(&mut c.children, style, line) {
                        return true;
                    }
                }
                // The letter is in the base, not in an annotation.
                BoxKind::RubyPair(_) => {
                    if self.first_letter(&mut c.children[0].children, style, line) {
                        return true;
                    }
                }
                BoxKind::Block if c.control.is_none() && !c.is_inline_level() => {
                    if self.first_letter(&mut c.children, style, line) {
                        return true;
                    }
                }
                // Other content comes first: the block has no first letter.
                _ => return true,
            }
        }
        false
    }

    /// Makes the style of a box without an element from the style `from`, and records it for `patch_styles`.
    fn derive(&self, from: &Rc<ComputedStyle>, display: Display, marker: Option<Option<Rc<ComputedStyle>>>, part: DerivedPart) -> Rc<ComputedStyle> {
        let style = Rc::new(Derived::make(from, display, &marker, part));
        // The page keeps the style and its record with the fragment tree.
        // The style has the lists and the groups of `from`, and `from` counts them. The box of a `fieldset` has copies of
        // groups: the style counts the groups that are its own.
        let groups = if part != DerivedPart::Anonymous { style.own_group_bytes(from) } else { 0 };
        let bytes = super::meter::STYLE + std::mem::size_of::<Derived>() + groups;
        super::meter::add(bytes);
        let borrowed = style.borrowed(from, marker.as_ref().and_then(|m| m.as_deref()));
        self.derived.borrow_mut().push(Derived { from: from.clone(), style: style.clone(), marker, part, borrowed, kept: None, bytes });
        style
    }

    /// The style of an anonymous box that has a box with the style `from` as its parent.
    fn anonymous(&self, from: &Rc<ComputedStyle>, display: Display) -> Rc<ComputedStyle> {
        self.derive(from, display, None, DerivedPart::Anonymous)
    }

    fn text_box(&self, style: &Rc<ComputedStyle>, node: Option<NodeId>, text: &str) -> LayoutBox {
        // A text box has the inherited properties of its parent and no box properties.
        self.text_box_with(self.anonymous(style, Display::Inline), style, node, text)
    }

    /// A text box in a box with the style `style`. `s` is the style of the text box (`anonymous`).
    fn text_box_with(&self, s: Rc<ComputedStyle>, style: &Rc<ComputedStyle>, node: Option<NodeId>, text: &str) -> LayoutBox {
        let mut b = LayoutBox::new(s, node, BoxKind::Text(shown_text(text, style)));
        b.cjk = self.is_cjk(style, node, text);
        if node.is_some() {
            b.set_hidden(hidden_text(text, style));
        }
        b
    }

    /// A text box on the first line. `s` is the style of the box, which comes from the style `line` of its parent on
    /// that line. `usual` is the usual style of the parent.
    fn text_on_line(&self, s: Rc<ComputedStyle>, line: &ComputedStyle, usual: &ComputedStyle, text: &str) -> OnLine {
        OnLine { style: s, text: line_text(text, line, usual) }
    }

    /// True if the line breaking of a text depends on the content language (CSS Text 3, section 5.3), and the
    /// language is Chinese or Japanese: the nearest `lang` attribute in the flat tree starts with `zh` or `ja`.
    fn is_cjk(&self, style: &ComputedStyle, node: Option<NodeId>, text: &str) -> bool {
        if text.is_ascii() || style.line_break == LineBreak::Strict || style.line_break == LineBreak::Anywhere {
            return false;
        }
        if style.line_break != LineBreak::Loose && !text.contains(['\u{301C}', '\u{30A0}']) {
            return false;
        }
        let dom = self.dom;
        let mut at = node;
        while let Some(n) = at {
            if let Some(lang) = dom.attr(n, "lang") {
                let lang = lang.as_bytes();
                return lang.len() >= 2
                    && (lang[..2].eq_ignore_ascii_case(b"zh") || lang[..2].eq_ignore_ascii_case(b"ja"))
                    && lang.get(2).is_none_or(|c| *c == b'-');
            }
            at = dom.flat_parent_element(n);
        }
        false
    }

    /// The boxes of one element. An element makes zero boxes, one box, or (for an inline box with block children) more.
    ///
    /// This function and `children` call each other for each level of the tree, so they keep their frames small:
    /// the work with large values is in `open_element`, `close_element`, and `pseudo_box`, which return before
    /// the next level starts, and the box that is in work is in the heap.
    fn element(&self, node: NodeId) -> Vec<LayoutBox> {
        // The stack is low (`gloria_js::guard`): the element and its descendants get no box.
        // The same if the layout pass holds more than its limit (`super::meter`).
        if crate::guard::stack_low() {
            self.cut.set(true);
            return Vec::new();
        }
        if super::meter::over() {
            return Vec::new();
        }
        if let Some(b) = self.reuse.borrow_mut().remove(&node) {
            return vec![b];
        }
        let depth = self.depth.get();
        self.depth.set(depth + depth_of(self.dom, node));
        self.max_depth.set(self.max_depth.get().max(self.depth.get()));
        let outer = self.pending.replace(0);
        // A box that the walk makes and drops (a ruby container, for example) leaves the bytes of its styles in the count.
        let around = STAY.replace(Some(0));
        let mut boxes = match self.open_element(node) {
            Start::Done(boxes) => boxes,
            Start::Contents(style) => self.children(node, &style),
            Start::Open(open) => {
                let children = self.children(node, &open.b.style);
                self.close_element(node, open, children)
            }
        };
        self.depth.set(depth);
        // The first box of the element holds the styles of the element, and the styles of the boxes that the walk dropped.
        // The node keeps the styles of an element without a box (`display: none`, `display: contents`), so they stay in
        // the count: the box of the nearest element around it that has a box holds them. The caller of the outermost
        // walk takes the bytes that no box holds.
        let own = self.pending.replace(outer) + STAY.replace(around).unwrap_or(0);
        match boxes.iter_mut().find(|b| b.node == Some(node)) {
            Some(first) => first.held += own,
            None => self.pending.set(outer + own),
        }
        boxes
    }

    /// The boxes of the elements of the top layer that the walk of the tree found. The boxes of an element can
    /// contain other elements of the top layer.
    fn top_layer(&self) -> Vec<LayoutBox> {
        let mut done: Vec<(Option<usize>, Vec<LayoutBox>)> = Vec::new();
        loop {
            let Some((node, counters)) = self.waiting.borrow_mut().pop() else { break };
            *self.counters.borrow_mut() = counters;
            self.placed.set(Some(node));
            let boxes = self.element(node);
            // An element with effects of `display: none` has no box, and no backdrop.
            if boxes.is_empty() {
                continue;
            }
            let mut both = Vec::new();
            if let Some(style) = self.dom.pseudo_style(node, Pseudo::Backdrop).filter(|s| s.display != Display::None) {
                both.push(LayoutBox::new(style.clone(), None, BoxKind::Block));
            }
            both.extend(boxes);
            done.push((self.dom.doc_data(self.dom.document_of(node)).top.place(node), both));
        }
        done.sort_by_key(|(place, _)| *place);
        done.into_iter().flat_map(|(_, boxes)| boxes).collect()
    }

    /// The part of `element` before the children.
    #[inline(never)]
    fn open_element(&self, node: NodeId) -> Start {
        let dom = self.dom;
        if dom.state(node).intersects(ElementState::TOP_LAYER) && self.placed.get() != Some(node) {
            self.waiting.borrow_mut().push((node, self.counters.borrow().clone()));
            return Start::Done(Vec::new());
        }
        let Some(style) = dom.style(node).cloned() else { return Start::Done(Vec::new()) };
        // The page keeps the styles of the element and of its pseudo-elements with the results of the pass.
        // The style of the parent counts the lists that the style of the element has from it (`ComputedStyle::count_in`).
        let pseudos: usize = Pseudo::ALL.iter().filter_map(|p| dom.pseudo_style(node, *p)).map(|s| s.count_in(Some(&style), true)).sum();
        let bytes = style.count_in(dom.flat_parent_element(node).and_then(|p| dom.style(p)).map(|s| &**s), true) + pseudos;
        super::meter::add(bytes);
        self.styles.set(self.styles.get() + bytes);
        self.pending.set(bytes);
        if style.display == Display::None {
            return Start::Done(Vec::new());
        }
        let html = dom.element(node).is_some_and(|e| e.name.ns == html5ever::ns!(html));
        let name: &str = dom.local_name(node).map(|n| &**n).unwrap_or_default();
        let list_item = self.list_item_counter(node, &style, html, name);
        self.counters.borrow_mut().apply(&style, list_item);
        if html {
            if let Some(b) = self.special(node, name, &style) {
                return Start::Done(vec![b]);
            }
        } else if crate::svg::inline::is_svg(dom, node, "svg") {
            // The outermost `svg` element is a replaced element. Its descendants make no boxes.
            let (width, height, ratio) = crate::svg::inline::intrinsic(dom, node, style.rem());
            return Start::Done(vec![LayoutBox::new(style.clone(), Some(node), BoxKind::Replaced(Replaced::Svg { width, height, ratio }))]);
        }
        if style.display == Display::Contents {
            return Start::Contents(style);
        }
        let own = match self.resources.bars(node).filter(|_| name != "fieldset") {
            Some(edges) => self.derive(&style, style.display, None, DerivedPart::Bars(edges)),
            None => style.clone(),
        };
        let mut b = LayoutBox::new(own, Some(node), kind_for(style.display));
        if html && name == "button" {
            b.control = Some(Control::Button);
        }
        if html && name == "fieldset" {
            if b.kind == BoxKind::Inline {
                // An inline `fieldset` has the layout of an inline-block. `patch_styles` finds no box for a new
                // style of the element, so layout runs.
                let mut block = (*style).clone();
                block.display = Display::InlineBlock;
                b = LayoutBox::new(Rc::new(block), Some(node), BoxKind::Block);
            }
            b.fieldset = Fieldset::Plain;
        }
        if b.kind == BoxKind::Cell {
            // HTML, "forming a table": `rowspan="0"` makes a cell that grows downward. The standard has an exception
            // for quirks mode, and Chrome does not have it.
            let rowspan = self.dom.attr(node, "rowspan").and_then(crate::microsyntax::parse_non_negative_integer);
            let rowspan = if rowspan == Some(0) { 0 } else { self.attr_u32(node, "rowspan", 1).min(65534) };
            b.span = (self.attr_u32(node, "colspan", 1).min(1000), rowspan);
        }
        if matches!(b.kind, BoxKind::Column | BoxKind::ColumnGroup) {
            b.span = (self.attr_u32(node, "span", 1).min(1000), 1);
        }
        // The marker shows the counters as they are before the children change them.
        let marker = if style.display == Display::ListItem {
            let counted = self.counted.replace(false);
            let marker = self.marker(node, &style).map(|(m, s)| (m, s, self.counted.get()));
            self.counted.set(counted);
            marker
        } else {
            None
        };
        Start::Open(Box::new(Open { b, marker }))
    }

    /// The part of `element` after the children.
    #[inline(never)]
    #[allow(clippy::boxed_local)] // The box keeps the value out of the frame of `element`.
    fn close_element(&self, node: NodeId, open: Box<Open>, mut children: Vec<LayoutBox>) -> Vec<LayoutBox> {
        let dom = self.dom;
        let Open { mut b, marker } = *open;
        let style = b.style.clone();
        if b.kind == BoxKind::Block {
            if let Some(letter) = dom.pseudo_style(node, Pseudo::FirstLetter) {
                self.first_letter(&mut children, letter, dom.pseudo_style(node, Pseudo::LineLetter));
            }
        }
        if let Some((marker, marker_style, counted)) = marker {
            let mut mark = match style.list_style_position {
                ListStylePosition::Outside => LayoutBox::new(marker_style, None, BoxKind::Marker(marker)),
                ListStylePosition::Inside => self.inside_marker(marker, &marker_style),
            };
            mark.own_outside = counted;
            children.insert(0, mark);
        }
        if b.fieldset != Fieldset::No && matches!(b.kind, BoxKind::Block | BoxKind::Flex | BoxKind::Grid) {
            if let Some(at) = children.iter().position(|c| self.is_rendered_legend(c)) {
                self.fieldset_children(&mut b, children, at);
                self.mark_first_line(node, &mut b);
                return vec![b];
            }
        }
        children = self.ruby_parts(&b, children);
        if b.kind == BoxKind::Inline {
            if let Some(line) = dom.pseudo_style(node, Pseudo::FirstLine) {
                b.set_line(Some(OnLine { style: line.clone(), text: None }));
            }
            return self.split_inline(b, children);
        }
        b.children = self.fix_children(&b, children).into();
        self.mark_first_line(node, &mut b);
        vec![b]
    }

    /// Finds the block container that has the first formatted line of an element with a `::first-line` style, and gives
    /// it the style of that line (CSS Pseudo-Elements 4, section 2.1.2): the box of the element, or the first box in
    /// normal flow in it, and so on. A table, a flex container, and an inline block end the search.
    fn mark_first_line(&self, node: NodeId, b: &mut LayoutBox) {
        let dom = self.dom;
        let Some(style) = dom.pseudo_style(node, Pseudo::FirstLine) else { return };
        // The style of the parent: a block container around the element searches.
        if dom.flat_parent_element(node).and_then(|p| dom.pseudo_style(p, Pseudo::FirstLine)).is_some_and(|s| Rc::ptr_eq(s, style)) {
            return;
        }
        let mut style = style.clone();
        let mut cur = b;
        while matches!(cur.kind, BoxKind::Block | BoxKind::Cell | BoxKind::Caption) && cur.line.is_none() {
            if cur.has_inline_children() {
                cur.set_line(Some(OnLine { style, text: None }));
                // The box of a first letter that floats is not on the line, but its style inherits from the line.
                let mut work: Vec<&mut LayoutBox> = cur.children.iter_mut().collect();
                while let Some(c) = work.pop() {
                    if c.kind == BoxKind::Inline {
                        work.extend(c.children.iter_mut());
                    } else if let (Some(line), true) = (&c.line, c.is_floating()) {
                        c.style = line.style.clone();
                        for text in &mut c.children {
                            super::meter::sub(text.own_bytes());
                            if let Some(line) = text.line.take() {
                                text.style = line.style;
                                if let Some(t) = line.text {
                                    text.kind = BoxKind::Text(t.text);
                                }
                            }
                            super::meter::add(text.own_bytes());
                        }
                    }
                }
                return;
            }
            let flows = |c: &LayoutBox| !c.is_out_of_flow() && !c.is_floating() && !matches!(c.kind, BoxKind::Marker(_));
            let Some(next) = cur.children.iter_mut().find(|c| flows(c)) else { return };
            if let Some(s) = next.node.and_then(|n| dom.pseudo_style(n, Pseudo::FirstLine)) {
                style = s.clone();
            }
            cur = next;
        }
    }

    /// The rendered legend of a `fieldset` is its first `legend` child that is in the flow.
    fn is_rendered_legend(&self, c: &LayoutBox) -> bool {
        !c.is_out_of_flow() && !c.is_floating() && c.node.is_some_and(|n| self.dom.is_html(n, "legend"))
    }

    /// Gives the box of a `fieldset` its two children: the rendered legend `children[at]`, and an anonymous box
    /// with the other children.
    fn fieldset_children(&self, b: &mut LayoutBox, mut children: Vec<LayoutBox>, at: usize) {
        let mut legend = children.remove(at);
        if legend.kind == BoxKind::Inline {
            // The rendered legend is a block.
            legend.kind = BoxKind::Block;
            let parts = legend.children.take();
            legend.children = self.fix_children(&legend, parts).into();
        }
        let display = match b.kind {
            BoxKind::Flex => Display::Flex,
            BoxKind::Grid => Display::Grid,
            _ => Display::FlowRoot,
        };
        let mut content = LayoutBox::new(self.derive(&b.style, display, None, DerivedPart::Fieldset), None, b.kind.clone());
        let children = self.ruby_parts(&content, children);
        content.children = self.fix_children(&content, children).into();
        b.kind = BoxKind::Block;
        b.fieldset = Fieldset::Legend;
        b.children = vec![legend, content].into();
    }

    /// Puts the ruby boxes of the children of a box into pairs (`super::ruby`).
    fn ruby_parts(&self, b: &LayoutBox, mut children: Vec<LayoutBox>) -> Vec<LayoutBox> {
        let style = &b.style;
        let anonymous = |from: &Rc<ComputedStyle>, display: Display| self.anonymous(from, display);
        match style.display {
            Display::Ruby => super::ruby::pairs(style, self.wrap_table_parts(style, children), &anonymous),
            Display::BlockRuby => {
                let ruby = self.anonymous(style, Display::Ruby);
                let marker = children.first().is_some_and(|c| matches!(c.kind, BoxKind::Marker(_))).then(|| children.remove(0));
                let mut inner = LayoutBox::new(ruby.clone(), None, BoxKind::Inline);
                inner.children = super::ruby::pairs(&ruby, self.wrap_table_parts(style, children), &anonymous).into();
                marker.into_iter().chain([inner]).collect()
            }
            // The parent of the container makes the pairs.
            Display::RubyBaseContainer | Display::RubyTextContainer => children,
            _ => super::ruby::wrap_parts(style, children, &anonymous),
        }
    }

    /// An inline box with a block-level child is split around the child (CSS 2.2 section 9.2.1.1).
    fn split_inline(&self, mut b: LayoutBox, children: Vec<LayoutBox>) -> Vec<LayoutBox> {
        let is_block = |c: &LayoutBox| !c.is_inline_level() && !c.is_out_of_flow() && !c.is_floating();
        if !children.iter().any(is_block) {
            b.children = children.into();
            return vec![b];
        }
        // A part without content stays if its side has an edge: it makes a line.
        let dims = (b.style.margin(0.0), b.style.border_widths(), b.style.padding(0.0));
        let edge = |of: fn(&Edges) -> f32| of(&dims.0) != 0.0 || of(&dims.1) != 0.0 || of(&dims.2) != 0.0;
        let (left, right) = (edge(|e| e.left), edge(|e| e.right));
        let (start, end) = if b.style.direction == Direction::Rtl { (right, left) } else { (left, right) };
        let mut out = Vec::new();
        let mut run: Vec<LayoutBox> = Vec::new();
        let flush = |run: &mut Vec<LayoutBox>, out: &mut Vec<LayoutBox>, cut: (bool, bool)| {
            if !run.is_empty() || (!cut.0 && start) || (!cut.1 && end) {
                let mut part = LayoutBox::new(b.style.clone(), b.node, BoxKind::Inline);
                part.set_line(b.line.as_deref().cloned());
                part.children = std::mem::take(run).into();
                part.cut = cut;
                out.push(part);
            }
        };
        let mut first = true;
        for c in children {
            if is_block(&c) {
                flush(&mut run, &mut out, (!std::mem::take(&mut first), true));
                out.push(c);
            } else {
                run.push(c);
            }
        }
        flush(&mut run, &mut out, (true, false));
        out
    }

    /// Adds the box of `::before` or `::after`, if the element has one.
    #[inline(never)]
    fn pseudo_box(&self, node: NodeId, p: Pseudo, out: &mut Vec<LayoutBox>) {
        let dom = self.dom;
        if let Some(ps) = dom.pseudo_style(node, p) {
            if let Content::Items(items) = &ps.content {
                self.counters.borrow_mut().apply(ps, [None; 3]);
                let mut b = LayoutBox::new(ps.clone(), None, kind_for(ps.display));
                let line = dom.pseudo_style(node, if p == Pseudo::Before { Pseudo::LineBefore } else { Pseudo::LineAfter });
                if let Some(line) = line {
                    b.set_line(Some(OnLine { style: line.clone(), text: None }));
                }
                let counted = self.counted.replace(false);
                let parts = self.content_parts(items, ps, node);
                b.own_outside = self.counted.replace(counted);
                for part in parts {
                    match part {
                        Part::Text(text) => {
                            let mut t = self.text_box(ps, None, &text);
                            if let Some(line) = line {
                                t.set_line(Some(self.text_on_line(self.anonymous(line, Display::Inline), line, ps, &text)));
                            }
                            b.children.push(t)
                        }
                        Part::Image(info) => {
                            let image = self.anonymous(ps, Display::InlineBlock);
                            b.children.push(LayoutBox::new(image, None, BoxKind::Replaced(Replaced::Image { info: Some(info), density: 1.0 })));
                        }
                    }
                }
                let parts = b.children.take();
                b.children = self.fix_children(&b, parts).into();
                out.push(b);
            }
        }
    }

    /// The boxes of the children of a `details` element (HTML Standard, section 15.6.1): the first `summary` child, and a
    /// box for the other children with the style of `::details-content`. The style sheet of the engine gives that box
    /// `content-visibility: hidden` if the element has no `open` attribute: then the content has no boxes, it gets no
    /// pointer event, and it cannot have the focus. An element without a `summary` child gets a summary with the text
    /// "Details".
    #[inline(never)]
    fn details_children(&self, node: NodeId, style: &Rc<ComputedStyle>, out: &mut Vec<LayoutBox>) {
        let dom = self.dom;
        let open = dom.has_attr(node, "open");
        let summary = dom.children(node).find(|c| dom.is_html(*c, "summary"));
        if let Some(summary) = summary {
            out.extend(self.element(summary));
        } else {
            let mut b = LayoutBox::new(self.anonymous(style, Display::Block), None, BoxKind::Block);
            b.children.push(self.inside_marker(Marker::Bullet(if open { Bullet::Open } else { Bullet::Closed }), style));
            b.children.push(self.text_box(style, None, "Details"));
            out.push(b);
        }
        let Some(own) = dom.pseudo_style(node, Pseudo::DetailsContent).filter(|s| s.display != Display::None) else { return };
        let mut b = LayoutBox::new(own.clone(), None, kind_for(own.display));
        let mut children = Vec::new();
        if !own.skips_content(own.display.is_inline_box()) {
            let mut text = TextStyles::default();
            for c in dom.children(node).filter(|c| Some(*c) != summary) {
                if super::meter::over() {
                    break;
                }
                self.child(c, own, None, &mut text, &mut children);
            }
        }
        if own.display == Display::Contents {
            out.extend(children);
        } else if b.kind == BoxKind::Inline {
            out.extend(self.split_inline(b, children));
        } else {
            b.children = self.fix_children(&b, children).into();
            out.push(b);
        }
    }

    /// The boxes of one child of an element with the style `style`. `line` is the style of the first line.
    fn child(&self, c: NodeId, style: &Rc<ComputedStyle>, line: Option<&Rc<ComputedStyle>>, text_styles: &mut TextStyles, out: &mut Vec<LayoutBox>) {
        let dom = self.dom;
        match dom.kind(c) {
            NodeKind::Element => out.extend(self.element(c)),
            NodeKind::Text => {
                let text = dom.text(c).unwrap_or("");
                if !text.is_empty() {
                    let s = text_styles.own.get_or_insert_with(|| self.anonymous(style, Display::Inline)).clone();
                    let mut b = self.text_box_with(s, style, Some(c), text);
                    if let Some(line) = line {
                        let s = text_styles.line.get_or_insert_with(|| self.anonymous(line, Display::Inline)).clone();
                        b.set_line(Some(self.text_on_line(s, line, style, text)));
                    }
                    out.push(b);
                }
            }
            _ => {}
        }
    }

    /// The boxes of the children of an element, with the boxes of `::before` and `::after`.
    fn children(&self, node: NodeId, style: &Rc<ComputedStyle>) -> Vec<LayoutBox> {
        let dom = self.dom;
        let mut out = Vec::new();
        // `content-visibility: hidden`: the content has no boxes, as the content of an element with `display: none`.
        if style.skips_content(style.display.is_inline_box()) {
            return out;
        }
        let outside = self.counters.borrow_mut().enter_children(style.containment(false).has(Contain::STYLE));
        self.pseudo_box(node, Pseudo::Before, &mut out);
        // The children in the flat tree: the shadow tree of a host, and the assigned nodes of a slot.
        if dom.is_html(node, "details") {
            self.details_children(node, style, &mut out);
        } else {
            let line = dom.pseudo_style(node, Pseudo::FirstLine);
            let mut text = TextStyles::default();
            for c in dom.flat_children(node) {
                if super::meter::over() {
                    break;
                }
                self.child(c, style, line, &mut text, &mut out);
            }
        }
        self.pseudo_box(node, Pseudo::After, &mut out);
        self.counters.borrow_mut().leave_children(outside);
        out
    }

    /// The box of a file control: the button (`::file-selector-button`), and the name of the file or the number of files.
    fn file_control(&self, node: NodeId, style: &Rc<ComputedStyle>) -> LayoutBox {
        let mut b = LayoutBox::new(style.clone(), Some(node), BoxKind::Block);
        b.control = Some(Control::File);
        let mut parts = Vec::new();
        if let Some(ps) = self.dom.pseudo_style(node, Pseudo::FileButton) {
            let mut button = LayoutBox::new(ps.clone(), None, kind_for(ps.display));
            button.control = Some(Control::Button);
            let label = if self.dom.attr(node, "multiple").is_some() { "Choose Files" } else { "Choose File" };
            button.children = self.fix_children(&button, vec![self.text_box(ps, None, label)]).into();
            parts.push(button);
        }
        let label = match crate::dom::files(self.dom, node) {
            [] => "No file chosen".to_string(),
            [one] => one.name.clone(),
            files => format!("{} files", files.len()),
        };
        parts.push(self.text_box(style, None, &label));
        b.children = self.fix_children(&b, parts).into();
        b
    }

    /// The elements of HTML that do not make boxes from their children: replaced elements and form controls.
    fn special(&self, node: NodeId, name: &str, style: &Rc<ComputedStyle>) -> Option<LayoutBox> {
        let dom = self.dom;
        let replaced = |r: Replaced| Some(LayoutBox::new(style.clone(), Some(node), BoxKind::Replaced(r)));
        let block_with_text = |text: &str, control: Control, text_style: &Rc<ComputedStyle>| {
            let mut b = LayoutBox::new(style.clone(), Some(node), BoxKind::Block);
            b.control = Some(control);
            b.children.push(self.text_box(text_style, None, text));
            Some(b)
        };
        // A control whose text is in an anonymous block of its own.
        let block_with_inner = |text: &str, of: Option<NodeId>, control: Control, part: DerivedPart| {
            let mut b = LayoutBox::new(style.clone(), Some(node), BoxKind::Block);
            b.control = Some(control);
            let mut inner = LayoutBox::new(self.derive(style, Display::Block, None, part), None, BoxKind::Block);
            // A control without text has a line too.
            let text = if text.is_empty() { "\u{200B}" } else { text };
            let line = self.text_box(&inner.style, of, text);
            inner.children.push(line);
            b.children.push(inner);
            Some(b)
        };
        match name {
            "br" => Some(LayoutBox::new(style.clone(), Some(node), BoxKind::Br)),
            "wbr" => Some(self.text_box(style, Some(node), "\u{200B}")),
            "img" => {
                let alt = dom.attr(node, "alt");
                let sized = !(style.width.is_auto() && style.height.is_auto());
                // A box that is not a replaced box: it has the icon and the `alt` text as its content.
                let with_content = |style: &Rc<ComputedStyle>, kind: BoxKind, icon: bool| {
                    let mut b = LayoutBox::new(style.clone(), Some(node), kind);
                    if icon {
                        let icon_style = self.anonymous(style, Display::InlineBlock);
                        b.children.push(LayoutBox::new(icon_style, None, BoxKind::Replaced(Replaced::BrokenIcon)));
                    }
                    if let Some(alt) = alt.filter(|a| !a.is_empty()) {
                        b.children.push(self.text_box(style, None, alt));
                    }
                    Some(b)
                };
                let quirks = dom.quirks_mode() == QuirksMode::Quirks;
                let inline_kind = if style.display == Display::Inline { BoxKind::Inline } else { BoxKind::Block };
                match self.resources.element_image(dom, node) {
                    ElementImage::Ready(info, density) => replaced(Replaced::Image { info: Some(info), density }),
                    // An image that failed and has an empty `alt` attribute shows nothing and has no size. In quirks mode
                    // it keeps the size that it has in the document: the images for spaces in old pages.
                    ElementImage::Broken if alt == Some("") && !(quirks && sized) => Some(LayoutBox::new(style.clone(), Some(node), BoxKind::Inline)),
                    // An image that failed and has a size keeps its box. The box clips the icon and the text.
                    ElementImage::Broken if sized => {
                        let mut clipped = (**style).clone();
                        if clipped.display == Display::Inline {
                            clipped.display = Display::InlineBlock;
                        }
                        (clipped.overflow_x, clipped.overflow_y) = (Overflow::Hidden, Overflow::Hidden);
                        if quirks {
                            // One length stands for the two sides, as in Chrome.
                            match (&clipped.width, &clipped.height) {
                                (Size::Lp(w), Size::Auto) if !w.has_percent() => clipped.height = clipped.width.clone(),
                                (Size::Auto, Size::Lp(h)) if !h.has_percent() => clipped.width = clipped.height.clone(),
                                _ => {}
                            }
                        }
                        // The style is not the style of the element, so `patch_styles` finds no box for a new
                        // style of the element, and layout runs.
                        with_content(&Rc::new(clipped), BoxKind::Block, alt != Some(""))
                    }
                    ElementImage::Broken => with_content(style, inline_kind, true),
                    // No image yet: the box with the size of the style, or an inline box with the `alt` text.
                    ElementImage::None | ElementImage::Loading if sized => replaced(Replaced::Image { info: None, density: 1.0 }),
                    ElementImage::None | ElementImage::Loading => with_content(style, inline_kind, false),
                }
            }
            // The page paints the bar (`input/gauge.rs`).
            "progress" | "meter" => {
                let (long, short) = (if name == "meter" { 5.0 } else { 10.0 } * style.font_size, style.font_size);
                replaced(if crate::writing::Mode::of(style.writing_mode).is_vertical() { Replaced::Control(short, long) } else { Replaced::Control(long, short) })
            }
            "canvas" | "video" | "iframe" | "embed" | "object" | "svg" | "audio" => {
                // A dimension value that is a length. A percentage gives the default.
                let dim = |attr: &str, default: f32| match dom.attr(node, attr).and_then(crate::microsyntax::parse_dimension) {
                    Some(crate::microsyntax::Dimension::Length(v)) => v as f32,
                    _ => default,
                };
                if name == "audio" {
                    // The page paints the control bar (`input/media.rs`).
                    let (width, height) = crate::input::media::AUDIO_SIZE;
                    return replaced(Replaced::Control(width, height));
                }
                if name == "canvas" {
                    // The natural size of a canvas is the size of its bitmap.
                    let (width, height) = crate::canvas::element_size(dom, node);
                    return replaced(Replaced::Canvas(width as f32, height as f32));
                }
                if name == "video" {
                    // The size of the video, then the size of the poster.
                    let size = crate::dom::media(dom, node).map_or((0, 0), |e| e.size);
                    if size != (0, 0) {
                        return replaced(Replaced::Canvas(size.0 as f32, size.1 as f32));
                    }
                    let poster = dom.attr(node, "poster").filter(|p| !p.is_empty()).and_then(|p| self.resources.image(p));
                    if let Some(info) = poster {
                        return replaced(Replaced::Image { info: Some(info), density: 1.0 });
                    }
                }
                replaced(Replaced::Empty(dim("width", 300.0), dim("height", 150.0)))
            }
            "input" => {
                let ty = dom.attr(node, "type").unwrap_or("text").to_ascii_lowercase();
                match ty.as_str() {
                    "hidden" => None,
                    // Without its look, such a control is an element without content.
                    "checkbox" | "radio" if style.appearance == Appearance::None => None,
                    "checkbox" | "radio" => replaced(Replaced::Check {
                        radio: ty == "radio",
                        checked: dom.state(node).contains(ElementState::CHECKED),
                    }),
                    "submit" | "button" | "reset" => block_with_inner(&button_label(dom, node).unwrap_or_default(), Some(node), Control::InputButton, DerivedPart::ButtonText),
                    "image" => match dom.attr(node, "src").and_then(|src| self.resources.image(src)) {
                        Some(info) => replaced(Replaced::Image { info: Some(info), density: 1.0 }),
                        // Without an image, the text of `alt` is the content.
                        None => match dom.attr(node, "alt").filter(|a| !a.is_empty()) {
                            Some(alt) => {
                                let mut b = LayoutBox::new(style.clone(), Some(node), BoxKind::Block);
                                b.children.push(self.text_box(style, Some(node), alt));
                                Some(b)
                            }
                            None => replaced(Replaced::Empty(0.0, 0.0)),
                        },
                    },
                    "file" => Some(self.file_control(node, style)),
                    "range" => replaced(Replaced::Slider),
                    "color" => replaced(Replaced::ColorWell),
                    _ => {
                        // The page paints the text of a text control (`crate::input::text`). The text child gives
                        // the box its baseline: a zero-width space does this for an empty value.
                        let cols = match ty.as_str() {
                            // These types have no `size`: the widths of Chrome have about these numbers of characters.
                            "date" => 12,
                            "month" | "week" => 15,
                            "time" => 11,
                            "datetime-local" => 22,
                            _ => self.attr_u32(node, "size", 20),
                        };
                        let value = dom.control_value(node);
                        let shown = if !value.is_empty() { value.as_str() } else { dom.attr(node, "placeholder").unwrap_or("") };
                        let shown = if ty == "password" && !value.is_empty() {
                            shown.chars().map(|_| '\u{2022}').collect()
                        } else if shown.is_empty() {
                            "\u{200B}".to_string()
                        } else {
                            shown.to_string()
                        };
                        let content = style.field_sizing == FieldSizing::Content;
                        block_with_text(&shown, Control::TextInput { cols: (!content).then_some(cols) }, style)
                    }
                }
            }
            "textarea" => {
                // The page paints the text. The box has the height of its rows and the baseline of its first line:
                // a zero-width space gives it that line.
                if style.field_sizing == FieldSizing::Content {
                    let value = dom.control_value(node);
                    let value = if value.is_empty() { dom.attr(node, "placeholder").unwrap_or("").to_string() } else { value };
                    // The last line has a height, also if it is empty.
                    return block_with_text(&format!("{value}\u{200B}"), Control::Content, style);
                }
                let control =
                    Control::TextArea { cols: self.attr_u32(node, "cols", 20), rows: self.attr_u32(node, "rows", 2) };
                block_with_text("\u{200B}", control, style)
            }
            "select" => {
                let options: Vec<String> = dom
                    .select_options(node)
                    .into_iter()
                    .map(|n| match dom.attr(n, "label") {
                        Some(l) => l.to_string(),
                        None => dom.text_content(n).split_ascii_whitespace().collect::<Vec<_>>().join(" "),
                    })
                    .collect();
                let size = self.attr_u32(node, "size", 0);
                if crate::forms::is_list_box(dom, node) {
                    // A list box: the options are its children. It shows `size` rows.
                    let rows = match style.field_sizing {
                        FieldSizing::Content => options.len() as u32,
                        FieldSizing::Fixed if size > 1 => size,
                        FieldSizing::Fixed => 4,
                    };
                    let mut b = LayoutBox::new(style.clone(), Some(node), BoxKind::Block);
                    b.control = Some(Control::Select { options, rows });
                    b.children = self.children(node, style).into();
                    return Some(b);
                }
                let shown = dom.selected_index(node).and_then(|i| options.get(i).cloned()).unwrap_or_default();
                let options = if style.field_sizing == FieldSizing::Content { vec![shown.clone()] } else { options };
                block_with_inner(&shown, None, Control::Select { options, rows: 1 }, DerivedPart::MenuText)
            }
            _ => None,
        }
    }

    /// Makes the children of a box valid for its kind: anonymous blocks around inline runs, anonymous table boxes.
    fn fix_children(&self, parent: &LayoutBox, children: Vec<LayoutBox>) -> Vec<LayoutBox> {
        let style = &parent.style;
        match parent.kind {
            BoxKind::Table => self.wrap_runs(
                style,
                children,
                |c| matches!(c.kind, BoxKind::RowGroup | BoxKind::Row | BoxKind::Caption | BoxKind::Column | BoxKind::ColumnGroup),
                Display::TableRow,
                BoxKind::Row,
            ),
            BoxKind::RowGroup => {
                self.wrap_runs(style, children, |c| c.kind == BoxKind::Row, Display::TableRow, BoxKind::Row)
            }
            BoxKind::Row => {
                self.wrap_runs(style, children, |c| c.kind == BoxKind::Cell, Display::TableCell, BoxKind::Cell)
            }
            BoxKind::Flex | BoxKind::Grid => {
                // Each run of text and inline boxes is an anonymous flex item or grid item. White space between items makes no item.
                let mut out = Vec::new();
                let mut run: Vec<LayoutBox> = Vec::new();
                let flush = |run: &mut Vec<LayoutBox>, out: &mut Vec<LayoutBox>| {
                    if run.iter().any(|c| !c.is_collapsible_space()) {
                        let mut anon = LayoutBox::new(self.anonymous(style, Display::Block), None, BoxKind::Block);
                        anon.children = std::mem::take(run).into();
                        out.push(anon);
                    }
                    run.clear();
                };
                for c in children {
                    if matches!(c.kind, BoxKind::Text(_) | BoxKind::Br) {
                        run.push(c);
                    } else {
                        flush(&mut run, &mut out);
                        out.push(c);
                    }
                }
                flush(&mut run, &mut out);
                self.wrap_table_parts(style, out)
            }
            BoxKind::Inline | BoxKind::ColumnGroup | BoxKind::Column => children,
            _ => {
                let children = self.wrap_table_parts(style, children);
                self.wrap_inline_runs(style, children)
            }
        }
    }

    /// Wraps each run of children that are not `proper` in an anonymous box. A run of only white space is dropped.
    fn wrap_runs(
        &self,
        style: &Rc<ComputedStyle>,
        children: Vec<LayoutBox>,
        proper: impl Fn(&LayoutBox) -> bool,
        display: Display,
        kind: BoxKind,
    ) -> Vec<LayoutBox> {
        let mut out = Vec::new();
        let mut run: Vec<LayoutBox> = Vec::new();
        let flush = |run: &mut Vec<LayoutBox>, out: &mut Vec<LayoutBox>| {
            if run.iter().any(|c| !c.is_collapsible_space()) {
                let mut anon = LayoutBox::new(self.anonymous(style, display), None, kind.clone());
                let kids = std::mem::take(run);
                anon.children = self.fix_children(&anon, kids).into();
                out.push(anon);
            }
            run.clear();
        };
        for c in children {
            if proper(&c) {
                flush(&mut run, &mut out);
                out.push(c);
            } else {
                run.push(c);
            }
        }
        flush(&mut run, &mut out);
        out
    }

    /// Table parts that are not in a table get an anonymous table.
    fn wrap_table_parts(&self, style: &Rc<ComputedStyle>, children: Vec<LayoutBox>) -> Vec<LayoutBox> {
        if !children.iter().any(LayoutBox::is_table_part) {
            return children;
        }
        let mut out = Vec::new();
        let mut run: Vec<LayoutBox> = Vec::new();
        let flush = |run: &mut Vec<LayoutBox>, out: &mut Vec<LayoutBox>| {
            // White space at the two ends of the run is not part of the table.
            while run.last().is_some_and(LayoutBox::is_collapsible_space) {
                run.pop();
            }
            if !run.is_empty() {
                let mut table = LayoutBox::new(self.anonymous(style, Display::Table), None, BoxKind::Table);
                let kids = std::mem::take(run);
                table.children = self.fix_children(&table, kids).into();
                out.push(table);
            }
        };
        for c in children {
            if c.is_table_part() || (!run.is_empty() && c.is_collapsible_space()) {
                run.push(c);
            } else {
                flush(&mut run, &mut out);
                out.push(c);
            }
        }
        flush(&mut run, &mut out);
        out
    }

    /// If a block container has block-level children and inline-level children, each run of inline-level children
    /// goes into an anonymous block box.
    fn wrap_inline_runs(&self, style: &Rc<ComputedStyle>, children: Vec<LayoutBox>) -> Vec<LayoutBox> {
        let neutral = |c: &LayoutBox| c.is_out_of_flow() || c.is_floating() || matches!(c.kind, BoxKind::Marker(_));
        let block = |c: &LayoutBox| !c.is_inline_level() && !neutral(c);
        if !children.iter().any(block) {
            return children;
        }
        let mut out = Vec::new();
        let mut run: Vec<LayoutBox> = Vec::new();
        let flush = |run: &mut Vec<LayoutBox>, out: &mut Vec<LayoutBox>| {
            if run.iter().any(|c| !c.is_collapsible_space() && !neutral(c)) {
                let mut anon = LayoutBox::new(self.anonymous(style, Display::Block), None, BoxKind::Block);
                anon.children = std::mem::take(run).into();
                out.push(anon);
            } else {
                // Only white space, floats, and positioned boxes: they stay as block-level children.
                out.extend(run.drain(..).filter(|c| !c.is_collapsible_space() && !matches!(c.kind, BoxKind::Text(_))));
            }
        };
        for c in children {
            if block(&c) {
                flush(&mut run, &mut out);
                out.push(c);
            } else {
                run.push(c);
            }
        }
        flush(&mut run, &mut out);
        out
    }
}
