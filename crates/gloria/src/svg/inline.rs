//! The SVG document of an `svg` element of an HTML document, and the store of the drawings of a page.
//!
//! The cascade of the HTML document gives the presentation properties: `ComputedStyle` has the text of each one
//! (`crate::style::SvgValue`). The tree of the SVG document gets a property of an element only where the value
//! is different from the value of the parent. An element that a `use` element shows thus inherits from the `use`
//! element, as SVG says.

use super::style::{parse_len, parse_transform, Len, Spec, TransformSpec, Weight, PRESENTATION};
use super::smil::{Timeline, MAX_WORK};
use super::{parse_view_box, xml, Document, Env, Fonts, Node, Picture, Tree};
use crate::css::cascade::{RuleSet, Scopes};
use crate::shape::Form;
use crate::css::values::LP;
use crate::style::{BgImage, FilterFn, TransformOp};
use crate::zoom::Scale;
use super::SvgFilter;
use crate::dom::{Dom, DomTree, ElementData, NodeId};
use crate::font::{LoadedFace, PageText};
use crate::layout::tree::{transform_text, ImageInfo};
use crate::paint::{DisplayItem, DisplayList, Image, ImageId};
use crate::style::{ComputedStyle, Display, Visibility};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

/// The largest number of elements from other places of the HTML document that one `svg` element can refer to.
const MAX_IMPORTS: usize = 64;
/// The largest number of pixels of all drawings that a page keeps. A drawing that goes over the limit does not show.
pub const MAX_STORE_PIXELS: usize = 48 * 1024 * 1024;

/// True if the node is an SVG element with this name.
pub fn is_svg(dom: &Dom, node: NodeId, name: &str) -> bool {
    dom.element(node).is_some_and(|e| &*e.name.ns == SVG_NS && &*e.name.local == name)
}

/// The URL of `href` or `xlink:href` of an element, if it is not empty and not a reference in the document.
pub fn href(dom: &Dom, node: NodeId) -> Option<&str> {
    let el = dom.element(node)?;
    let find = |ns: &str| el.attrs.iter().find(|a| &*a.name.local == "href" && &*a.name.ns == ns).map(|a| crate::ascii::trim_c0_space(&a.value));
    find("").or_else(|| find(XLINK_NS)).filter(|h| !h.is_empty() && !h.starts_with('#'))
}

/// True if the node is an SVG element, or a node whose parent is an SVG element (the text of a `style` element,
/// for example). A change of such a node can change a drawing, and it can leave each style and each box as it was.
pub fn in_svg(dom: &Dom, node: NodeId) -> bool {
    [Some(node), dom.parent(node)].into_iter().flatten().any(|n| dom.element(n).is_some_and(|e| &*e.name.ns == SVG_NS))
}

/// The `width` and the `height` attributes of an `svg` element as absolute lengths in CSS pixels, and the ratio
/// of its width to its height.
pub fn intrinsic(dom: &Dom, node: NodeId, font_size: f32) -> (Option<f32>, Option<f32>, Option<f32>) {
    let side = |name: &str| match dom.attr(node, name).and_then(parse_len) {
        Some(Len::Px(v)) if v >= 0.0 => Some(v),
        Some(Len::Em(v)) if v >= 0.0 => Some(v * font_size),
        _ => None,
    };
    let (width, height) = (side("width"), side("height"));
    let ratio = match (dom.attr(node, "viewBox").and_then(parse_view_box), width, height) {
        (Some(v), _, _) => Some(v[2] / v[3]),
        (None, Some(w), Some(h)) if w > 0.0 && h > 0.0 => Some(w / h),
        _ => None,
    };
    (width, height, ratio)
}

/// The elements of the HTML document by their ids. The page makes the map only when an `svg` element refers to
/// an element outside of itself.
#[derive(Default)]
pub struct Ids(Option<HashMap<String, NodeId>>);

impl Ids {
    fn get(&mut self, dom: &Dom, id: &str) -> Option<NodeId> {
        let map = self.0.get_or_insert_with(|| {
            let mut map = HashMap::new();
            for n in dom.descendants(dom.document()) {
                if let Some(id) = dom.element(n).and_then(|e| e.id()) {
                    map.entry(id.to_string()).or_insert(n);
                }
            }
            map
        });
        map.get(id).copied()
    }
}

/// The largest number of elements whose hidden styles a page keeps.
const MAX_HIDDEN: usize = 20_000;

/// The styles of the elements that have no box because an element around them has `display: none`, for one version
/// of the tree and of the rules. A `symbol` in a hidden `svg` element is the usual case.
#[derive(Default)]
pub(crate) struct Hidden {
    styles: HashMap<NodeId, Rc<ComputedStyle>>,
    key: Option<(u64, Rc<RuleSet>)>,
}

impl Hidden {
    fn style<'a>(&'a self, dom: &'a Dom, node: NodeId) -> Option<&'a Rc<ComputedStyle>> {
        dom.style(node).or_else(|| self.styles.get(&node))
    }

    /// Computes the styles of an element and its descendants, if the element has no style.
    fn add(&mut self, dom: &Dom, node: NodeId, rules: Option<&Rc<RuleSet>>, scopes: &Scopes) {
        let Some(rules) = rules.filter(|_| self.style(dom, node).is_none()) else { return };
        let room = MAX_HIDDEN.saturating_sub(self.styles.len());
        self.styles.extend(rules.hidden_styles(dom, scopes, node, room));
    }
}

/// What the store reads from the page for a document of an `svg` element.
pub(crate) struct Surroundings<'a> {
    /// The loaded image for the URL of an `image` element.
    pub picture: &'a dyn Fn(&str) -> Option<ImageInfo>,
    pub rules: Option<&'a Rc<RuleSet>>,
    pub scopes: &'a Scopes,
}

/// The presentation properties that an element specifies, from its computed style and the style of its parent.
fn spec_of(dom: &Dom, hidden: &Hidden, node: NodeId, el: &ElementData, root: bool) -> Spec {
    let mut spec = Spec::default();
    let Some(s) = hidden.style(dom, node) else {
        // The cascade gave the element no style. The attributes of the element give the properties.
        for a in el.attrs.iter().filter(|a| a.name.ns.is_empty() && PRESENTATION.contains(&&*a.name.local)) {
            spec.set(&a.name.local, &a.value);
        }
        return spec;
    };
    let parent: Option<&ComputedStyle> = if root { None } else { dom.parent(node).and_then(|p| hidden.style(dom, p)).map(|p| &**p) };
    macro_rules! text {
        ($($field:ident $name:literal)*) => {
            $(if let Some(value) = &s.inherited.$field.0 {
                if parent.is_none_or(|p| p.inherited.$field != s.inherited.$field) {
                    spec.set($name, value);
                }
            })*
        };
    }
    text!(fill "fill" stroke "stroke" fill_opacity "fill-opacity" stroke_opacity "stroke-opacity" stroke_width "stroke-width"
        stroke_linecap "stroke-linecap" stroke_linejoin "stroke-linejoin" stroke_miterlimit "stroke-miterlimit"
        stroke_dasharray "stroke-dasharray" stroke_dashoffset "stroke-dashoffset" fill_rule "fill-rule" clip_rule "clip-rule");
    if parent.is_none_or(|p| p.color != s.color) {
        spec.color = Some(s.color);
    }
    if parent.is_none_or(|p| p.visibility != s.visibility) {
        spec.visible = Some(s.visibility == Visibility::Visible);
    }
    if parent.is_none_or(|p| p.pointer_events != s.pointer_events) {
        spec.pointer = Some(s.pointer_events);
    }
    if parent.is_none_or(|p| p.font_size != s.font_size) {
        // The zoom of the page applies to the drawing as one (`Store::request`).
        spec.font_size = Some(Len::Px(s.rem()));
    }
    text_of(s, parent, &mut spec);
    if let Some(space) = el.attrs.iter().find(|a| &*a.name.ns == XML_NS && &*a.name.local == "space") {
        spec.text().preserve = Some(space.value.trim_ascii() == "preserve");
    }
    if let Some(value) = &s.stop_color.0 {
        spec.set("stop-color", value);
    }
    if let Some(value) = &s.stop_opacity.0 {
        spec.set("stop-opacity", value);
    }
    if matches!(&*el.name.local, "svg" | "symbol" | "marker") && s.overflow_x == crate::style::Overflow::Visible {
        spec.overflow = Some(true);
    }
    // The box of the outermost `svg` element has the opacity of that element: the paint of the page applies it.
    if !root {
        if s.opacity < 1.0 {
            spec.opacity = Some(s.opacity.max(0.0));
        }
        if s.display == Display::None {
            spec.hidden = Some(true);
        }
        let origin = [s.transform_origin[0].clone(), s.transform_origin[1].clone()];
        let attribute = el.attrs.iter().find(|a| a.name.ns.is_empty() && &*a.name.local == "transform");
        if s.has_transform() || (attribute.is_some() && origin != [LP::ZERO; 2]) {
            // The attribute gives the value of `transform` if no declaration gives one.
            let attribute = attribute.filter(|_| s.transform.is_empty()).map(|a| parse_transform(&a.value));
            let k = 1.0 / s.used_zoom();
            let mut list: Vec<TransformOp<LP>> = [&s.translate, &s.rotate, &s.scale, &s.transform].into_iter().flat_map(|l| l.iter().cloned()).collect();
            list.iter_mut().for_each(|f| f.scale(k));
            list.extend(attribute.map(|t| TransformOp::Matrix([t.a, t.b, t.c, t.d, t.e, t.f])));
            let origin = origin.map(|mut l| {
                l.scale(k);
                l
            });
            spec.transform = Some(Box::new(TransformSpec { list: Some(list.into()), origin: Some(origin), fill_box: None }));
            if let Some(value) = &s.rarer.svg.transform_box.0 {
                spec.set("transform-box", value);
            }
        }
        let id = |url: &str| url.strip_prefix('#').map(Rc::from);
        if let Some(Form::Url(url)) = s.clip_path.as_ref().map(|c| &c.form) {
            spec.clip_path = id(url);
        }
        if let [BgImage::Url(url)] = &s.mask_image.0[..] {
            spec.mask = id(url);
        }
        if !s.filter.is_empty() {
            let mut list = s.filter.to_vec();
            list.iter_mut().for_each(|f| f.scale(1.0 / s.used_zoom()));
            spec.filter = Some(list.into());
        }
    }
    spec
}

/// Gives a spec the text properties, and the properties that few drawings set, that are different from the ones of
/// the parent.
fn text_of(s: &ComputedStyle, parent: Option<&ComputedStyle>, spec: &mut Spec) {
    let differs = |same: fn(&ComputedStyle, &ComputedStyle) -> bool| parent.is_none_or(|p| !same(p, s));
    if differs(|a, b| Rc::ptr_eq(&a.font_family, &b.font_family) || a.font_family == b.font_family) {
        spec.text().families = Some(s.font_family.clone());
    }
    if differs(|a, b| a.font_weight == b.font_weight) {
        spec.text().weight = Some(Weight::Number(s.font_weight));
    }
    if differs(|a, b| a.font_style == b.font_style) {
        spec.text().italic = Some(s.font_style == crate::style::FontStyle::Italic);
    }
    if differs(|a, b| a.inherited.font == b.inherited.font) {
        spec.text().font = Some(Rc::new((*s.inherited.font).clone()));
    }
    if differs(|a, b| a.letter_spacing == b.letter_spacing) {
        spec.text().letter_spacing = Some(Len::Px(s.letter_spacing / s.used_zoom()));
    }
    if differs(|a, b| a.word_spacing == b.word_spacing) {
        spec.text().word_spacing = Some(Len::Px(s.word_spacing / s.used_zoom()));
    }
    if differs(|a, b| a.direction == b.direction) {
        spec.text().rtl = Some(s.direction == crate::style::Direction::Rtl);
    }
    if differs(|a, b| a.white_space_collapse == b.white_space_collapse) {
        spec.text().preserve = Some(s.keeps_spaces());
    }
    let values = [
        ("text-anchor", &s.inherited.svg.text_anchor, parent.map(|p| &p.inherited.svg.text_anchor)),
        ("dominant-baseline", &s.inherited.svg.dominant_baseline, parent.map(|p| &p.inherited.svg.dominant_baseline)),
        ("alignment-baseline", &s.rarer.svg.alignment_baseline, None),
        ("baseline-shift", &s.rarer.svg.baseline_shift, None),
        ("marker-start", &s.inherited.svg.marker_start, parent.map(|p| &p.inherited.svg.marker_start)),
        ("marker-mid", &s.inherited.svg.marker_mid, parent.map(|p| &p.inherited.svg.marker_mid)),
        ("marker-end", &s.inherited.svg.marker_end, parent.map(|p| &p.inherited.svg.marker_end)),
        ("paint-order", &s.inherited.svg.paint_order, parent.map(|p| &p.inherited.svg.paint_order)),
        ("color-interpolation-filters", &s.inherited.svg.color_interpolation_filters, parent.map(|p| &p.inherited.svg.color_interpolation_filters)),
        ("vector-effect", &s.rarer.svg.vector_effect, None),
        ("mask-type", &s.rarer.svg.mask_type, None),
        ("flood-color", &s.rarer.svg.flood_color, None),
        ("flood-opacity", &s.rarer.svg.flood_opacity, None),
        ("lighting-color", &s.rarer.svg.lighting_color, None),
    ];
    for (name, value, parent) in values {
        if let Some(text) = value.0.as_ref().filter(|_| parent != Some(value)) {
            spec.set(name, text);
        }
    }
}

/// The copy of one element, without its children.
fn node_of(dom: &Dom, hidden: &Hidden, n: NodeId, el: &ElementData, root: bool) -> Node {
    if &*el.name.ns != SVG_NS {
        // An element of another namespace has a name with a prefix: the renderer does not draw it.
        return Node::new(&format!("x:{}", el.name.local));
    }
    let mut node = Node::new(&el.name.local);
    for a in &el.attrs {
        if a.name.ns.is_empty() {
            node.attrs.push(((&*a.name.local).into(), a.value.as_str().into()));
        } else if &*a.name.ns == XLINK_NS {
            node.attrs.push((format!("xlink:{}", a.name.local).into(), a.value.as_str().into()));
        }
    }
    node.spec = spec_of(dom, hidden, n, el, root);
    node
}

/// Copies an element and its descendants into the tree. Returns the index of the copy of the element. `nodes` gets the
/// nodes of the page for the copies.
fn copy(dom: &Dom, hidden: &Hidden, from: NodeId, root: bool, tree: &mut Tree, nodes: &mut Vec<NodeId>) -> Option<u32> {
    let first = tree.nodes.len() as u32;
    // The work list: the node, the index of its parent in the tree, its depth, and true in a `text` element.
    let mut work: Vec<(NodeId, Option<u32>, usize, bool)> = vec![(from, None, 0, false)];
    while let Some((n, parent, depth, in_text)) = work.pop() {
        let Some(el) = dom.element(n) else {
            if let (true, Some(p), Some(text)) = (in_text && tree.nodes.len() < xml::MAX_NODES, parent, dom.text(n)) {
                // The text has the style of its parent.
                let text = dom.parent(n).and_then(|e| hidden.style(dom, e)).map_or_else(|| text.to_string(), |s| transform_text(text, s.text_transform));
                let index = tree.nodes.len() as u32;
                tree.nodes[p as usize].children.push(index);
                tree.nodes.push(Node::of_text(&text));
                nodes.push(n);
            }
            continue;
        };
        if tree.nodes.len() >= xml::MAX_NODES || depth >= xml::MAX_DEPTH {
            break;
        }
        let index = tree.nodes.len() as u32;
        if let Some(p) = parent {
            tree.nodes[p as usize].children.push(index);
        }
        tree.nodes.push(node_of(dom, hidden, n, el, root && parent.is_none()));
        nodes.push(n);
        if &*el.name.ns == SVG_NS {
            // The list gives its last item first, so the children go in from the last child to the first child.
            let in_text = in_text || &*el.name.local == "text";
            let children: Vec<NodeId> = dom.children(n).collect();
            work.extend(children.into_iter().rev().map(|c| (c, Some(index), depth + 1, in_text)));
        }
    }
    (tree.nodes.len() as u32 > first).then_some(first)
}

/// The ids that the nodes from `from` refer to.
fn references(tree: &Tree, from: usize, out: &mut Vec<Rc<str>>) {
    for node in &tree.nodes[from..] {
        if let Some(id) = node.href() {
            out.push(id.into());
        }
        let spec = &node.spec;
        out.extend(spec.clip_path.iter().chain(&spec.mask).chain(spec.markers.iter().flatten()).cloned());
        for url in spec.filter.iter().flat_map(|l| l.iter()) {
            if let FilterFn::Url(url) = url {
                out.extend(url.strip_prefix('#').map(Rc::from));
            }
        }
        for paint in [&spec.fill, &spec.stroke] {
            if let Some(super::PaintSpec::Server(id, _)) = paint {
                out.push(id.clone());
            }
        }
    }
}

/// The ids that the shape of the nodes from `from` needs: the ones of `use` and `textPath` elements.
fn shape_references(tree: &Tree, from: usize, out: &mut Vec<Rc<str>>) {
    let nodes = tree.nodes[from..].iter().filter(|n| matches!(&*n.name, "use" | "textPath"));
    out.extend(nodes.filter_map(Node::href).map(Rc::from));
}

/// Adds the elements of other places of the HTML document that the tree refers to by id. `references` gives the ids,
/// and `find` finds an element.
#[allow(clippy::too_many_arguments)]
fn import(
    dom: &Dom,
    tree: &mut Tree,
    nodes: &mut Vec<NodeId>,
    hidden: &mut Hidden,
    around: &Surroundings,
    references: fn(&Tree, usize, &mut Vec<Rc<str>>),
    find: &mut dyn FnMut(&str) -> Option<NodeId>,
) {
    let mut known: HashSet<Rc<str>> = HashSet::new();
    let mut wanted = Vec::new();
    let (mut from, mut imports) = (0, 0);
    while from < tree.nodes.len() {
        known.extend(tree.nodes[from..].iter().filter_map(|n| n.attr("id")).map(Rc::from));
        references(tree, from, &mut wanted);
        from = tree.nodes.len();
        for id in wanted.drain(..) {
            if id.is_empty() || known.contains(&id) || imports >= MAX_IMPORTS {
                continue;
            }
            known.insert(id.clone());
            if let Some(target) = find(&id) {
                imports += 1;
                hidden.add(dom, target, around.rules, around.scopes);
                copy(dom, hidden, target, false, tree, nodes);
            }
        }
    }
}

/// Makes the SVG document of an `svg` element. The tree has the element, its descendants, and the elements of
/// other places of the HTML document that they refer to by id (a `symbol` of another `svg` element, for example).
/// `picture` finds the picture of a URL, and `nodes` gets the node of the page for each node of the tree.
fn document(dom: &Dom, root: NodeId, ids: &mut Ids, hidden: &mut Hidden, around: &Surroundings, picture: &dyn Fn(&str) -> Option<Picture>, nodes: &mut Vec<NodeId>) -> Option<Document> {
    let mut tree = Tree::default();
    hidden.add(dom, root, around.rules, around.scopes);
    copy(dom, hidden, root, is_svg(dom, root, "svg"), &mut tree, nodes)?;
    import(dom, &mut tree, nodes, hidden, around, references, &mut |id| ids.get(dom, id));
    let style = hidden.style(dom, root)?.clone();
    Some(finish(tree, &style, picture))
}

/// A document from a tree, with the pictures of its `image` elements. `style` is the style of the root.
fn finish(tree: Tree, style: &ComputedStyle, picture: &dyn Fn(&str) -> Option<Picture>) -> Document {
    let mut document = Document::new(tree, false, style.color, style.rem());
    for node in document.tree.nodes.iter().filter(|n| matches!(&*n.name, "image" | "feImage")) {
        if let Some(url) = node.source().filter(|u| !u.is_empty() && !u.starts_with('#')) {
            if let Some(found) = picture(url) {
                document.pictures.insert(url.into(), found);
            }
        }
    }
    document
}

/// The document of an `svg` element for a hit test, and the node of the page for each node of its tree.
type HitDocument = (Rc<Document>, Rc<[NodeId]>);

/// The document of one element for its geometry (`super::geometry`).
pub(crate) struct Branch {
    pub document: Document,
    /// The outermost SVG element around the element.
    pub root: NodeId,
    /// The index of the element in the document.
    pub leaf: u32,
}

/// The SVG element around a node.
fn svg_parent(dom: &Dom, node: NodeId) -> Option<NodeId> {
    dom.parent(node).filter(|p| dom.element(*p).is_some_and(|e| &*e.name.ns == SVG_NS))
}

/// The outermost SVG element around an SVG element, or the element itself.
pub fn outermost(dom: &Dom, node: NodeId) -> Option<NodeId> {
    std::iter::successors(Some(node), |n| svg_parent(dom, *n)).last()
}

/// The nearest `svg` or `symbol` element around an element.
pub fn viewport_around(dom: &Dom, node: NodeId) -> Option<NodeId> {
    std::iter::successors(svg_parent(dom, node), |n| svg_parent(dom, *n)).find(|n| is_svg(dom, *n, "svg") || is_svg(dom, *n, "symbol"))
}

/// What a drawing shows: an SVG file by the id of its image, or an `svg` element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    File(ImageId),
    Element(NodeId),
    /// The bitmap of a `canvas` element (`crate::canvas`). The store only gives the image its id.
    Canvas(NodeId),
    /// An SVG file as a mask of one color (`mask-image`): each pixel has the color (red, green, blue, alpha) times
    /// the alpha of the file.
    Mask(ImageId, [u8; 4]),
    /// The coverage that a `mask` or a `clipPath` element gives an HTML box, in the alpha of the image.
    Cover(Cover),
}

impl Source {
    /// The element of the page whose document the drawing shows.
    fn element(&self) -> Option<NodeId> {
        match self {
            Source::Element(node) | Source::Cover(Cover { element: node, .. }) => Some(*node),
            _ => None,
        }
    }
}

/// A `mask` or a `clipPath` element and the box that uses it. The numbers are the bits of an `f32`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Cover {
    pub element: NodeId,
    /// `mask-mode: alpha` (true) or `luminance` (false). `None`: the `mask` element decides.
    pub alpha: Option<bool>,
    /// The width and the height of the border box.
    size: [u32; 2],
    /// The part of the plane that the image shows: the origin is the corner of the border box.
    part: [u32; 4],
}

impl Cover {
    pub fn new(element: NodeId, alpha: Option<bool>, size: [f32; 2], part: [f32; 4]) -> Cover {
        Cover { element, alpha, size: size.map(f32::to_bits), part: part.map(f32::to_bits) }
    }
}

/// The work of the SVG filters of the HTML boxes in one paint, in the steps of `SvgFilter` (a page with more shows
/// the other boxes without their filters).
const MAX_FILTER_WORK: u64 = 1_600_000_000;

/// The document of a `filter` element and the box that uses it: the element, and the bits of the width, the
/// height, and the zoom.
type FilterKey = (NodeId, [u32; 3]);

/// A drawing without pixels: the id of its image, the document, the size of the box in CSS pixels, the size in
/// pixels, and its use.
type Waiting = (u32, Rc<Document>, f32, f32, u32, u32, Use);

/// What a drawing without pixels is for.
#[derive(Clone, Copy)]
enum Use {
    Image,
    /// The color of a mask.
    Mask([u8; 4]),
    Cover(Cover),
}

/// The answer to a request for a drawing: the image and its size in pixels.
/// The outer `None`: the source is not an SVG document. The inner `None`: the drawing does not show.
pub type Drawing = Option<Option<(ImageId, u32, u32)>>;

/// The thing that has a timeline: an SVG file by the id of its image, or an `svg` element.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Clocked {
    File(u32),
    Element(NodeId),
}

/// The work of the timelines of one paint (`smil::Timeline::advance`).
const MAX_TIMELINE_WORK: u64 = 8 * MAX_WORK;

/// A document with animations, and its clock. The times of the page are in milliseconds, and the times of the
/// document are in seconds.
pub(crate) struct Moving {
    timeline: Timeline,
    /// The document without the values of the animations.
    base: Option<Rc<Document>>,
    /// The document at the time `seen` of the page.
    frame: Option<Rc<Document>>,
    seen: f64,
    /// The time of the page at which the document began.
    start: f64,
    /// The time of the document while it is paused.
    paused: Option<f64>,
}

impl Moving {
    fn new(now: f64) -> Moving {
        Moving { timeline: Timeline::new(), base: None, frame: None, seen: now, start: now, paused: None }
    }

    /// The time of the document.
    pub fn time(&self, now: f64) -> f64 {
        self.paused.unwrap_or((now - self.start) / 1000.0)
    }

    pub fn is_paused(&self) -> bool {
        self.paused.is_some()
    }

    pub fn pause(&mut self, now: f64) {
        self.paused = Some(self.time(now));
    }

    pub fn resume(&mut self, now: f64) {
        if let Some(time) = self.paused.take() {
            self.start = now - time * 1000.0;
        }
    }

    /// Moves the document to a time.
    pub fn seek(&mut self, to: f64, now: f64) {
        if to < self.time(now) {
            self.timeline.rewind();
        }
        match &mut self.paused {
            Some(time) => *time = to,
            None => self.start = now - to * 1000.0,
        }
    }

    /// `beginElementAt` (`end`: `endElementAt`) of the animation element, `delay` seconds after now.
    pub fn trigger(&mut self, element: NodeId, delay: f64, end: bool, now: f64) {
        self.timeline.trigger(element.0, self.time(now) + delay, end);
    }

    /// The document at the time `now`. `key` gives the identity of a node of `base`.
    fn step(&mut self, base: Rc<Document>, key: impl Fn(u32) -> u32, now: f64, work: &mut u64) -> Rc<Document> {
        let kept = self.base.as_ref().is_some_and(|b| Rc::ptr_eq(b, &base) || **b == *base);
        if !kept {
            self.timeline.read(&base, key);
        }
        self.timeline.advance(self.time(now), work);
        let frame = Rc::new(self.timeline.frame(&base));
        (self.base, self.frame, self.seen) = (Some(base), Some(frame.clone()), now);
        frame
    }

    /// The time of the page at which the document changes again.
    fn wake(&self, now: f64) -> Option<f64> {
        let next = self.timeline.next_change(self.time(now)).filter(|_| self.paused.is_none())?;
        Some((self.start + next * 1000.0).max(now + crate::animate::FRAME_MS))
    }
}

/// The SVG documents of a page and their drawings.
///
/// A drawing is an image of the page (`Page::image`) for one source at one size in pixels. The paint of the page
/// asks for a drawing with `request`. The store draws the new ones after the paint (`draw`), and it frees the
/// drawings that the display list does not use (`sweep`).
#[derive(Default)]
pub struct Store {
    files: HashMap<u32, Rc<Document>>,
    elements: HashMap<NodeId, Rc<Document>>,
    /// The id of the image of a drawing.
    drawings: HashMap<(Source, u32, u32), u32>,
    /// The number of pixels of each image that is a drawing.
    pixels: HashMap<u32, usize>,
    /// The sum of `pixels`.
    held: usize,
    /// The drawings that `request` gave an id and that have no pixels yet: the id, the document, and the sizes.
    waiting: Vec<Waiting>,
    /// The masks from images that are not SVG files, without pixels yet: the id of the mask, the id of the image,
    /// and the color.
    copies: Vec<(u32, u32, [u8; 4])>,
    /// The version of the bitmap that the image of each `canvas` element shows.
    canvases: HashMap<NodeId, u64>,
    /// The images of `canvas` elements that have no pixels yet.
    canvas_waiting: Vec<(u32, NodeId)>,
    /// The `svg` elements whose documents this paint made.
    current: HashSet<NodeId>,
    /// The lines of the last path that a script measured: its element and the version of the tree.
    pub(crate) measured: Option<(NodeId, u64, Rc<super::geometry::Measured>)>,
    /// The document of the last hit test: its element, the versions of the page, and the document.
    hit: Option<(NodeId, (u64, u64), HitDocument)>,
    ids: Ids,
    hidden: Hidden,
    /// The filters that this paint made for HTML boxes, and their work.
    filters: HashMap<FilterKey, Rc<SvgFilter>>,
    filter_work: u64,
    /// The web fonts of the last paint.
    fonts: Rc<Vec<LoadedFace>>,
    /// The documents with animations.
    moving: HashMap<Clocked, Moving>,
    /// The time of the page in this paint, the time at which a drawing of this paint changes, and the work that is
    /// left for the timelines.
    now: f64,
    wake: Option<f64>,
    timeline_work: u64,
    /// The ids of images that a new drawing can use, and the next id after them.
    free: Vec<u32>,
    next: u32,
}

/// The picture of the URL of an `image` element.
fn picture(files: &HashMap<u32, Rc<Document>>, around: &Surroundings, url: &str) -> Option<Picture> {
    let info = (around.picture)(url)?;
    Some(files.get(&info.id.0).map_or(Picture::Page(info.id, info.width, info.height), |d| Picture::Drawing(d.clone())))
}

impl Store {
    /// The document of an SVG element with the elements around it, without their other children. `whole`: the document
    /// has the content of the element too. An element of a text gets the full text. `None`: the node is not an SVG
    /// element.
    pub(crate) fn branch(&self, dom: &Dom, el: NodeId, whole: bool, around: &Surroundings) -> Option<Branch> {
        dom.element(el).filter(|e| &*e.name.ns == SVG_NS)?;
        let up = |n: NodeId| std::iter::successors(Some(n), |n| svg_parent(dom, *n));
        let from = up(el).take_while(|n| ["tspan", "textPath", "a", "text"].iter().any(|name| is_svg(dom, *n, name))).find(|n| is_svg(dom, *n, "text")).unwrap_or(el);
        let mut chain: Vec<NodeId> = up(from).collect();
        let root = *chain.last()?;
        if !whole && from == el {
            chain.insert(0, el);
        }
        let (mut tree, mut nodes, mut hidden) = (Tree::default(), Vec::new(), Hidden::default());
        for (i, &n) in chain[1..].iter().rev().enumerate() {
            let node = node_of(dom, &hidden, n, dom.element(n)?, i == 0 && is_svg(dom, n, "svg"));
            if let Some(last) = tree.nodes.last_mut() {
                last.children.push(i as u32);
            }
            tree.nodes.push(node);
            nodes.push(n);
        }
        if whole || from != el {
            let last = tree.nodes.len();
            let copied = copy(dom, &hidden, from, last == 0 && is_svg(dom, from, "svg"), &mut tree, &mut nodes)?;
            if let Some(parent) = last.checked_sub(1) {
                tree.nodes[parent].children.push(copied);
            }
            import(dom, &mut tree, &mut nodes, &mut hidden, around, shape_references, &mut |id| dom.element_by_id(dom.document(), id));
        }
        let leaf = nodes.iter().position(|n| *n == el)? as u32;
        let initial = ComputedStyle::initial();
        let style = dom.style(root).map_or(&initial, |s| &**s);
        Some(Branch { document: finish(tree, style, &|url| picture(&self.files, around, url)), root, leaf })
    }

    /// The document of an `svg` element for a hit test, with the node of the page for each node of its tree. `version`
    /// changes when the tree of the page or a style changes.
    pub(crate) fn hit_document(&mut self, dom: &Dom, node: NodeId, version: (u64, u64), around: &Surroundings) -> Option<HitDocument> {
        if let Some((_, _, kept)) = self.hit.as_ref().filter(|h| (h.0, h.1) == (node, version)) {
            return Some(kept.clone());
        }
        let mut nodes = Vec::new();
        let mut document = document(dom, node, &mut Ids::default(), &mut Hidden::default(), around, &|url| picture(&self.files, around, url), &mut nodes)?;
        // The shapes are in the places that the last paint shows.
        if let Some(m) = self.moving.get(&Clocked::Element(node)).filter(|m| m.base.as_ref().is_some_and(|b| **b == document)) {
            document = m.timeline.frame(&document);
        }
        let made: HitDocument = (Rc::new(document), Rc::from(nodes));
        self.hit = Some((node, version, made.clone()));
        Some(made)
    }

    /// Keeps the document of an SVG file. `id` is the id of the image of the file.
    pub fn add_file(&mut self, id: u32, document: Document) {
        self.files.insert(id, Rc::new(document));
    }

    /// The document of an SVG file.
    pub fn file(&self, id: ImageId) -> Option<Rc<Document>> {
        self.files.get(&id.0).cloned()
    }

    /// The image of the bitmap of a `canvas` element. `version` changes when the bitmap changes: the image gets
    /// another id then, so a host that keeps its own form of an image by its id makes a new one.
    pub fn request_canvas(&mut self, node: NodeId, version: u64, width: u32, height: u32) -> (ImageId, u32, u32) {
        let key = (Source::Canvas(node), width, height);
        if self.canvases.get(&node) == Some(&version) {
            if let Some(&id) = self.drawings.get(&key) {
                return (ImageId(id), width, height);
            }
        }
        // The old image stays until the sweep, so the new image has another id.
        self.drawings.retain(|k, _| k.0 != Source::Canvas(node));
        let id = self.new_id();
        self.drawings.insert(key, id);
        // The pixels are a copy of the bitmap: the limit of the canvases counts them, not the limit of this store.
        self.pixels.insert(id, 0);
        self.canvases.insert(node, version);
        self.canvas_waiting.push((id, node));
        (ImageId(id), width, height)
    }

    /// The images that `request_canvas` made in this paint. The caller gives them their pixels after `draw`.
    pub fn take_canvases(&mut self) -> Vec<(u32, NodeId)> {
        std::mem::take(&mut self.canvas_waiting)
    }

    pub fn remove_file(&mut self, id: u32) {
        self.files.remove(&id);
        self.moving.remove(&Clocked::File(id));
    }

    pub fn clear(&mut self) {
        *self = Store::default();
    }

    /// The natural size of an SVG file in CSS pixels, rounded up.
    pub fn natural(&self, id: ImageId) -> Option<(u32, u32)> {
        let n = self.files.get(&id.0)?.natural();
        Some((n.width.ceil() as u32, n.height.ceil() as u32))
    }

    /// Starts a paint. `free` has the ids of images that are free, and `next` is the first id after all images.
    /// `fonts` has the web fonts of the document: text gets new shapes when they change. `now` is the time of the
    /// page in milliseconds.
    pub(crate) fn begin(&mut self, dom: &Dom, now: f64, free: Vec<u32>, next: u32, fonts: &Rc<Vec<LoadedFace>>) {
        (self.free, self.next) = (free, next);
        (self.now, self.wake, self.timeline_work) = (now, None, MAX_TIMELINE_WORK);
        self.moving.retain(|key, _| if let Clocked::Element(node) = key { dom.is_connected(*node) } else { true });
        if !Rc::ptr_eq(&self.fonts, fonts) {
            self.fonts = fonts.clone();
            self.elements.retain(|_, document| !document.has_text());
        }
        self.ids = Ids::default();
        self.filters.clear();
        self.filter_work = 0;
        self.current.clear();
        self.hit = None;
    }

    /// The nodes that the store keeps between two paints.
    pub(crate) fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.moving.keys().filter_map(|key| if let Clocked::Element(node) = key { Some(*node) } else { None })
    }

    /// The time of the page at which the next paint shows another picture, because an animation of SVG runs.
    pub(crate) fn wake(&self) -> Option<f64> {
        self.wake
    }

    /// The clock of an `svg` element for a script, and the work of the timeline in steps of a task. `None`: the element
    /// has no style.
    pub(crate) fn clock(&mut self, dom: &Dom, node: NodeId, now: f64, around: &Surroundings) -> Option<(&mut Moving, u64)> {
        // The tree can be another one than in the last paint.
        self.current.remove(&node);
        self.hit = None;
        (self.now, self.timeline_work) = (now, MAX_TIMELINE_WORK);
        self.moving.entry(Clocked::Element(node)).or_insert_with(|| Moving::new(now));
        let size = self.element(dom, node, around)?.tree.nodes.len() as u64;
        let work = MAX_TIMELINE_WORK - self.timeline_work;
        Some((self.moving.get_mut(&Clocked::Element(node))?, size * 16 + work))
    }

    /// The frame of a document with animations for this paint.
    fn frame(&mut self, clocked: Clocked, base: Rc<Document>, nodes: &[NodeId]) -> Rc<Document> {
        let now = self.now;
        let moving = self.moving.entry(clocked).or_insert_with(|| Moving::new(now));
        let frame = moving.step(base, |i| nodes.get(i as usize).map_or(i, |n| n.0), now, &mut self.timeline_work);
        self.wake = [self.wake, moving.wake(now)].into_iter().flatten().reduce(f64::min);
        frame
    }

    /// The document of an SVG file at the time of this paint.
    fn file_now(&mut self, id: u32) -> Option<Rc<Document>> {
        let base = self.files.get(&id)?.clone();
        if !base.animated {
            return Some(base);
        }
        let old = self.moving.get(&Clocked::File(id)).and_then(|m| Some((m.seen, m.frame.clone()?)));
        match old {
            Some((seen, frame)) if seen == self.now => Some(frame),
            old => {
                let new = self.frame(Clocked::File(id), base, &[]);
                if old.is_none_or(|(_, frame)| *frame != *new) {
                    self.drawings.retain(|key, _| !matches!(key.0, Source::File(i) | Source::Mask(i, _) if i.0 == id));
                }
                Some(new)
            }
        }
    }

    /// The document of an element of the page. The first request of a paint reads the element again.
    fn element(&mut self, dom: &Dom, node: NodeId, around: &Surroundings) -> Option<Rc<Document>> {
        if !self.current.contains(&node) {
            // The first request of this paint: read the element again, and compare with the last paint.
            let version = dom.tree_version();
            if !self.hidden.key.as_ref().is_some_and(|(v, rules)| *v == version && around.rules.is_some_and(|r| Rc::ptr_eq(r, rules))) {
                self.hidden = Hidden { key: around.rules.map(|r| (version, r.clone())), ..Hidden::default() };
            }
            let find = |url: &str| picture(&self.files, around, url);
            let mut nodes = Vec::new();
            let mut new = Rc::new(document(dom, node, &mut self.ids, &mut self.hidden, around, &find, &mut nodes)?);
            if new.animated || self.moving.contains_key(&Clocked::Element(node)) {
                new = self.frame(Clocked::Element(node), new, &nodes);
            }
            if self.elements.get(&node).is_none_or(|old| **old != *new) {
                self.elements.insert(node, new);
                self.drawings.retain(|key, _| key.0.element() != Some(node));
            }
            self.current.insert(node);
        }
        self.elements.get(&node).cloned()
    }

    /// The `filter` element with this id for a box of `width` by `height` CSS pixels. `None`: there is no such
    /// element, or the filters of the page need too much work. The box shows without the filter. `ratio` is the
    /// device pixel ratio.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn filter(&mut self, dom: &Dom, id: &str, [width, height]: [f32; 2], zoom: f32, ratio: f32, around: &Surroundings, mut env: Env) -> Option<Rc<SvgFilter>> {
        let node = self.ids.get(dom, id).filter(|n| is_svg(dom, *n, "filter"))?;
        let key = (node, [width, height, zoom].map(f32::to_bits));
        let filter = match self.filters.get(&key) {
            Some(filter) => filter.clone(),
            None => {
                let document = self.element(dom, node, around)?;
                let filter = Rc::new(document.filter(env.reborrow(), [width / zoom, height / zoom]).unwrap_or_else(SvgFilter::nothing));
                self.filters.insert(key, filter.clone());
                filter
            }
        };
        self.filter_work += filter.page_work(zoom * ratio);
        (self.filter_work <= MAX_FILTER_WORK).then_some(filter)
    }

    /// The `mask` or the `clipPath` element with this id.
    pub(crate) fn cover(&mut self, dom: &Dom, id: &str, name: &str) -> Option<NodeId> {
        self.ids.get(dom, id).filter(|n| is_svg(dom, *n, name))
    }

    /// The drawing of a source for a box of `width` by `height` CSS pixels: the image and its size in pixels.
    /// The outer `None`: the source is not an SVG document. The inner `None`: the drawing does not show.
    pub(crate) fn request(&mut self, dom: &Dom, source: Source, width: f32, height: f32, device_pixel_ratio: f32, around: &Surroundings) -> Drawing {
        if let Source::Mask(from, color) = source {
            if !self.files.contains_key(&from.0) {
                // A decoded image as a mask: the mask has the pixels of the image. The size 0 by 0 tells the
                // caller that the item keeps its source rectangle.
                let id = match self.drawings.get(&(source, 0, 0)) {
                    Some(&id) => id,
                    None => {
                        let id = self.new_id();
                        self.drawings.insert((source, 0, 0), id);
                        self.pixels.insert(id, 0);
                        self.copies.push((id, from.0, color));
                        id
                    }
                };
                return Some(Some((ImageId(id), 0, 0)));
            }
        }
        let document = match source {
            Source::File(id) | Source::Mask(id, _) => self.file_now(id.0)?,
            Source::Canvas(_) => return None,
            Source::Element(node) | Source::Cover(Cover { element: node, .. }) => {
                match self.element(dom, node, around) {
                    Some(document) => document,
                    None => return Some(None),
                }
            }
        };
        let Some((w, h)) = super::raster_size(width, height, device_pixel_ratio) else { return Some(None) };
        if let Some(&id) = self.drawings.get(&(source, w, h)) {
            return Some(Some((ImageId(id), w, h)));
        }
        let count = w as usize * h as usize;
        if self.held + count > MAX_STORE_PIXELS {
            return Some(None);
        }
        let id = self.new_id();
        self.drawings.insert((source, w, h), id);
        self.pixels.insert(id, count);
        self.held += count;
        // A `zoom` makes the units of the drawing larger.
        let zoom = if let Source::Element(node) = source { dom.style(node).map_or(1.0, |s| s.used_zoom()) } else { 1.0 };
        let purpose = match source {
            Source::Mask(_, color) => Use::Mask(color),
            Source::Cover(cover) => Use::Cover(cover),
            _ => Use::Image,
        };
        self.waiting.push((id, document, width / zoom, height / zoom, w, h, purpose));
        Some(Some((ImageId(id), w, h)))
    }

    fn new_id(&mut self) -> u32 {
        self.free.pop().unwrap_or_else(|| {
            self.next += 1;
            self.next - 1
        })
    }

    /// Ends a paint: draws the new drawings into the images of the page. Returns the ids that are still free.
    /// An SVG file has the fonts of the host only: the web fonts belong to the document that shows the file.
    /// `languages` is the list of `Accept-Language`.
    pub(crate) fn draw(&mut self, images: &mut Vec<Image>, text: &mut PageText, languages: &str) -> Vec<u32> {
        if images.len() < self.next as usize {
            images.resize(self.next as usize, Image { width: 0, height: 0, rgba: Vec::new() });
        }
        let tint = |image: &mut Image, [r, g, b, a]: [u8; 4]| {
            for pixel in image.rgba.as_chunks_mut::<4>().0 {
                let alpha = (pixel[3] as u32 * a as u32 + 127) / 255;
                *pixel = [r, g, b, alpha as u8];
            }
        };
        for (id, from, color) in self.copies.drain(..) {
            let Some(source) = images.get(from as usize) else { continue };
            let count = source.width as usize * source.height as usize;
            // Over the limit of the page, the mask stays empty.
            if self.held + count > MAX_STORE_PIXELS {
                continue;
            }
            let mut image = Image { width: source.width, height: source.height, rgba: source.rgba.clone() };
            tint(&mut image, color);
            self.pixels.insert(id, count);
            self.held += count;
            images[id as usize] = image;
        }
        for (id, document, width, height, w, h, purpose) in self.waiting.drain(..) {
            let env = Env { fonts: Fonts::Page(text), images, languages };
            images[id as usize] = match purpose {
                Use::Image => document.draw(env, width, height, w, h),
                Use::Mask(color) => {
                    let mut image = document.draw(env, width, height, w, h);
                    tint(&mut image, color);
                    image
                }
                Use::Cover(cover) => document.cover(env, cover.size.map(f32::from_bits), cover.part.map(f32::from_bits), cover.alpha, w, h),
            };
        }
        std::mem::take(&mut self.free)
    }

    /// Frees the drawings that the display list does not show. `free` gets the ids of their images.
    pub fn sweep(&mut self, list: &DisplayList, images: &mut [Image], free: &mut Vec<u32>) {
        if self.pixels.is_empty() {
            return;
        }
        let mut used: HashSet<u32> = HashSet::new();
        for item in &list.items {
            // The items of a mask are not in the list.
            let mask = if let DisplayItem::PushEffect { mask: Some(mask), .. } = item { &mask.layers[..] } else { &[] };
            let images = std::iter::once(item).chain(mask.iter().flat_map(|l| &l.items));
            used.extend(images.filter_map(|i| if let DisplayItem::Image { image, .. } = i { Some(image.0) } else { None }));
        }
        let held = &mut self.held;
        self.pixels.retain(|id, count| {
            let keep = used.contains(id);
            if !keep {
                *held -= *count;
                if let Some(image) = images.get_mut(*id as usize) {
                    *image = Image { width: 0, height: 0, rgba: Vec::new() };
                }
                free.push(*id);
            }
            keep
        });
        let pixels = &self.pixels;
        self.drawings.retain(|_, id| pixels.contains_key(id));
        // The document of an element stays while a drawing of the element shows.
        let shown: HashSet<Source> = self.drawings.keys().map(|key| key.0).collect();
        let elements: HashSet<NodeId> = shown.iter().filter_map(Source::element).collect();
        self.elements.retain(|node, _| elements.contains(node));
        self.canvases.retain(|node, _| shown.contains(&Source::Canvas(*node)));
    }
}
