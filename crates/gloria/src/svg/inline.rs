//! The SVG document of an `svg` element of an HTML document, and the store of the drawings of a page.
//!
//! The cascade of the HTML document gives the presentation properties: `ComputedStyle` has the text of each one
//! (`crate::style::SvgValue`). The tree of the SVG document gets a property of an element only where the value
//! is different from the value of the parent. An element that a `use` element shows thus inherits from the `use`
//! element, as SVG says.

use super::style::{parse_len, Len, Spec, Weight, PRESENTATION};
use super::{parse_view_box, xml, Document, Env, Fonts, Node, Picture, Tree};
use crate::css::cascade::{RuleSet, Scopes};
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
    for name in ["clip-path", "mask"] {
        if let Some(value) = el.attr(name) {
            spec.set(name, value);
        }
    }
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

/// Copies an element and its descendants into the tree. Returns the index of the copy of the element.
fn copy(dom: &Dom, hidden: &Hidden, from: NodeId, root: bool, tree: &mut Tree) -> Option<u32> {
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
            }
            continue;
        };
        if tree.nodes.len() >= xml::MAX_NODES || depth >= xml::MAX_DEPTH {
            break;
        }
        let svg = &*el.name.ns == SVG_NS;
        // An element of another namespace has a name with a prefix: the renderer does not draw it.
        let mut node = Node::new(&if svg { el.name.local.to_string() } else { format!("x:{}", el.name.local) });
        if svg {
            for a in &el.attrs {
                if a.name.ns.is_empty() {
                    node.attrs.push(((&*a.name.local).into(), a.value.as_str().into()));
                } else if &*a.name.ns == XLINK_NS {
                    node.attrs.push((format!("xlink:{}", a.name.local).into(), a.value.as_str().into()));
                }
            }
            node.spec = spec_of(dom, hidden, n, el, root && parent.is_none());
        }
        let index = tree.nodes.len() as u32;
        if let Some(p) = parent {
            tree.nodes[p as usize].children.push(index);
        }
        tree.nodes.push(node);
        if svg {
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
        for paint in [&spec.fill, &spec.stroke] {
            if let Some(super::PaintSpec::Server(id, _)) = paint {
                out.push(id.clone());
            }
        }
    }
}

/// Makes the SVG document of an `svg` element. The tree has the element, its descendants, and the elements of
/// other places of the HTML document that they refer to by id (a `symbol` of another `svg` element, for example).
/// `picture` finds the picture of a URL.
fn document(dom: &Dom, root: NodeId, ids: &mut Ids, hidden: &mut Hidden, around: &Surroundings, picture: &dyn Fn(&str) -> Option<Picture>) -> Option<Document> {
    let mut tree = Tree::default();
    copy(dom, hidden, root, true, &mut tree)?;
    let mut known: HashSet<Rc<str>> = HashSet::new();
    let mut wanted = Vec::new();
    let (mut from, mut imports) = (0, 0);
    while from < tree.nodes.len() {
        known.extend(tree.nodes[from..].iter().filter_map(|n| n.attr("id")).map(Rc::from));
        references(&tree, from, &mut wanted);
        from = tree.nodes.len();
        for id in wanted.drain(..) {
            if id.is_empty() || known.contains(&id) || imports >= MAX_IMPORTS {
                continue;
            }
            known.insert(id.clone());
            if let Some(target) = ids.get(dom, &id) {
                imports += 1;
                hidden.add(dom, target, around.rules, around.scopes);
                copy(dom, hidden, target, false, &mut tree);
            }
        }
    }
    let style = dom.style(root)?;
    let mut document = Document::new(tree, false, style.color, style.rem());
    for node in document.tree.nodes.iter().filter(|n| matches!(&*n.name, "image" | "feImage")) {
        if let Some(url) = node.source().filter(|u| !u.is_empty() && !u.starts_with('#')) {
            if let Some(found) = picture(url) {
                document.pictures.insert(url.into(), found);
            }
        }
    }
    Some(document)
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
}

/// A drawing without pixels: the id of its image, the document, the size of the box in CSS pixels, the size in
/// pixels, and the color of a mask.
type Waiting = (u32, Rc<Document>, f32, f32, u32, u32, Option<[u8; 4]>);

/// The answer to a request for a drawing: the image and its size in pixels.
/// The outer `None`: the source is not an SVG document. The inner `None`: the drawing does not show.
pub type Drawing = Option<Option<(ImageId, u32, u32)>>;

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
    ids: Ids,
    hidden: Hidden,
    /// The web fonts of the last paint.
    fonts: Rc<Vec<LoadedFace>>,
    /// The ids of images that a new drawing can use, and the next id after them.
    free: Vec<u32>,
    next: u32,
}

impl Store {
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
    /// `fonts` has the web fonts of the document: text gets new shapes when they change.
    pub(crate) fn begin(&mut self, free: Vec<u32>, next: u32, fonts: &Rc<Vec<LoadedFace>>) {
        (self.free, self.next) = (free, next);
        if !Rc::ptr_eq(&self.fonts, fonts) {
            self.fonts = fonts.clone();
            self.elements.retain(|_, document| !document.has_text());
        }
        self.ids = Ids::default();
        self.current.clear();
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
            Source::File(id) | Source::Mask(id, _) => self.files.get(&id.0)?.clone(),
            Source::Canvas(_) => return None,
            Source::Element(node) => {
                if !self.current.contains(&node) {
                    // The first request of this paint: read the element again, and compare with the last paint.
                    let version = dom.tree_version();
                    if !self.hidden.key.as_ref().is_some_and(|(v, rules)| *v == version && around.rules.is_some_and(|r| Rc::ptr_eq(r, rules))) {
                        self.hidden = Hidden { key: around.rules.map(|r| (version, r.clone())), ..Hidden::default() };
                    }
                    let files = &self.files;
                    let find = |url: &str| {
                        let info = (around.picture)(url)?;
                        Some(files.get(&info.id.0).map_or(Picture::Page(info.id, info.width, info.height), |d| Picture::Drawing(d.clone())))
                    };
                    let Some(new) = document(dom, node, &mut self.ids, &mut self.hidden, around, &find) else { return Some(None) };
                    if self.elements.get(&node).is_none_or(|old| **old != new) {
                        self.elements.insert(node, Rc::new(new));
                        self.drawings.retain(|key, _| key.0 != source);
                    }
                    self.current.insert(node);
                }
                self.elements.get(&node)?.clone()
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
        let color = if let Source::Mask(_, color) = source { Some(color) } else { None };
        // A `zoom` makes the units of the drawing larger.
        let zoom = if let Source::Element(node) = source { dom.style(node).map_or(1.0, |s| s.used_zoom()) } else { 1.0 };
        self.waiting.push((id, document, width / zoom, height / zoom, w, h, color));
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
        for (id, document, width, height, w, h, color) in self.waiting.drain(..) {
            let mut image = document.draw(Env { fonts: Fonts::Page(text), images, languages }, width, height, w, h);
            if let Some(color) = color {
                tint(&mut image, color);
            }
            images[id as usize] = image;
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
        self.elements.retain(|node, _| shown.contains(&Source::Element(*node)));
        self.canvases.retain(|node, _| shown.contains(&Source::Canvas(*node)));
    }
}
