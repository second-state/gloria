//! SVG images: the engine draws an SVG document to RGBA pixels (docs/browser-design.md, section 6, "SVG").
//!
//! An SVG document is a tree of elements (`Tree`). It comes from an SVG file (`Document::parse`) or from an `svg`
//! element of an HTML document (`crate::svg::inline`). `Document::render` draws the tree at a size in pixels.
//! The rest of the engine uses the result as a decoded image.
//!
//! An SVG document is input that the engine does not trust. The limits are constants of this module and of
//! `xml`. A document never loads a file, and a script in it never runs.

mod filter;
pub(crate) mod geometry;
pub mod inline;
mod marker;
mod outline;
pub mod path;
pub mod raster;
mod render;
mod server;
mod sheet;
mod smil;
pub mod stroke;
pub mod style;
mod text;
pub mod xml;

use crate::budget::Charge;
use crate::font::PageText;
use crate::geom::Color;
use crate::host::TextHost;
use crate::paint::{Image, ImageId};
use std::collections::HashMap;
use std::rc::Rc;
pub use filter::SvgFilter;
pub(crate) use render::box_of;
pub use style::{Len, PaintSpec, Spec};

/// The largest size of an SVG file in bytes.
pub const MAX_BYTES: usize = 16 * 1024 * 1024;
/// The largest number of pixels of one drawing. A larger image is drawn with fewer pixels and shown larger.
pub const MAX_PIXELS: usize = 8 * 1024 * 1024;
/// The largest width and height of one drawing in pixels.
pub const MAX_SIDE: u32 = 8192;

/// The largest number of `image` elements of an SVG file that have a picture.
const MAX_PICTURES: usize = 64;
/// The largest number of pixels of the decoded pictures of an SVG file and of the files in it.
const MAX_PICTURE_PIXELS: usize = 64 * 1024 * 1024;

/// A transform of the plane: `x' = a x + c y + e` and `y' = b x + d y + f`, as `matrix()` of CSS.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tf {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl Tf {
    pub const IDENTITY: Tf = Tf { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    pub fn translate(x: f32, y: f32) -> Tf {
        Tf { e: x, f: y, ..Tf::IDENTITY }
    }

    pub fn scale(x: f32, y: f32) -> Tf {
        Tf { a: x, d: y, ..Tf::IDENTITY }
    }

    /// A turn around the origin by an angle in degrees.
    pub fn rotate(angle: f32) -> Tf {
        let (s, c) = angle.to_radians().sin_cos();
        Tf { a: c, b: s, c: -s, d: c, e: 0.0, f: 0.0 }
    }

    /// The transform that applies `inner` first and then `self`.
    pub fn then(&self, inner: &Tf) -> Tf {
        Tf {
            a: self.a * inner.a + self.c * inner.b,
            b: self.b * inner.a + self.d * inner.b,
            c: self.a * inner.c + self.c * inner.d,
            d: self.b * inner.c + self.d * inner.d,
            e: self.a * inner.e + self.c * inner.f + self.e,
            f: self.b * inner.e + self.d * inner.f + self.f,
        }
    }

    pub fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        (self.a * x + self.c * y + self.e, self.b * x + self.d * y + self.f)
    }

    pub fn invert(&self) -> Option<Tf> {
        let det = self.a * self.d - self.b * self.c;
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        let (a, b, c, d) = (self.d / det, -self.b / det, -self.c / det, self.a / det);
        Some(Tf { a, b, c, d, e: -(a * self.e + c * self.f), f: -(b * self.e + d * self.f) })
    }

    /// The factor by which the transform changes a length, as the mean of the two axes.
    pub fn mean_scale(&self) -> f32 {
        (self.a * self.d - self.b * self.c).abs().sqrt()
    }
}

/// One element of an SVG document.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// The name with its prefix, if it has one. An element with a prefix is not an SVG element for the renderer.
    pub name: Box<str>,
    pub attrs: Vec<(Box<str>, Box<str>)>,
    pub children: Vec<u32>,
    /// The text of a `style` element, or of a text node (`Node::of_text`). One space for another element with a text that
    /// does not show.
    pub text: String,
    /// The presentation properties that the element specifies.
    pub spec: Spec,
}

impl Node {
    pub fn new(name: &str) -> Node {
        Node { name: name.into(), attrs: Vec::new(), children: Vec::new(), text: String::new(), spec: Spec::default() }
    }

    /// A text node of a `text` element. A renderer reads the text with its neighbors (`text`).
    pub fn of_text(text: &str) -> Node {
        Node { text: text.to_string(), ..Node::new("#text") }
    }

    pub fn is_text(&self) -> bool {
        &*self.name == "#text"
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|a| &*a.0 == name).map(|a| &*a.1)
    }

    /// The path data of a `path` element: the property `d` or the attribute.
    pub fn path_data(&self) -> &str {
        self.spec.path.as_deref().or(self.attr("d")).unwrap_or("")
    }

    fn keeps_text(&self) -> bool {
        &*self.name == "style"
    }

    /// The URL of `href` or `xlink:href`.
    fn source(&self) -> Option<&str> {
        self.attr("href").or_else(|| self.attr("xlink:href")).map(crate::ascii::trim_c0_space)
    }

    /// The id that `href` or `xlink:href` names, if the reference is in the same document.
    fn href(&self) -> Option<&str> {
        self.source()?.strip_prefix('#')
    }
}

/// The picture of an `image` element.
#[derive(Clone, Debug)]
pub(crate) enum Picture {
    /// The pixels of a `data:` URL in an SVG file.
    Own(Rc<Image>),
    /// A decoded image of the page, its width, and its height.
    Page(ImageId, u32, u32),
    Drawing(Rc<Document>),
}

impl PartialEq for Picture {
    fn eq(&self, other: &Picture) -> bool {
        match (self, other) {
            (Picture::Own(a), Picture::Own(b)) => Rc::ptr_eq(a, b),
            (Picture::Page(a, w, h), Picture::Page(b, x, y)) => (a, w, h) == (b, x, y),
            (Picture::Drawing(a), Picture::Drawing(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl Picture {
    fn size(&self) -> (f32, f32) {
        match self {
            Picture::Own(i) => (i.width as f32, i.height as f32),
            Picture::Page(_, w, h) => (*w as f32, *h as f32),
            Picture::Drawing(d) => {
                let n = d.natural();
                (n.width, n.height)
            }
        }
    }

    /// The decoded image. `None`: it is a drawing, or the page does not have the pixels.
    fn pixels(&self, images: &dyn Fn(ImageId) -> Option<Rc<Image>>) -> Option<Rc<Image>> {
        let image = match self {
            Picture::Own(i) => i.clone(),
            Picture::Page(id, ..) => images(*id)?,
            Picture::Drawing(_) => return None,
        };
        let (w, h) = (image.width as usize, image.height as usize);
        (w > 0 && h > 0 && image.rgba.len() == w * h * 4).then_some(image)
    }
}

/// The text interface of a drawing.
pub(crate) enum Fonts<'a> {
    Host(&'a mut dyn TextHost),
    /// The text of an `svg` element has the web fonts of the document, and the text of a file in it has not.
    Page(&'a mut PageText),
}

/// What a drawing reads from its surroundings.
pub(crate) struct Env<'a> {
    pub fonts: Fonts<'a>,
    /// The pixels of an image of the page (`Picture::Page`).
    pub images: &'a dyn Fn(ImageId) -> Option<Rc<Image>>,
    /// The languages of the user, as in `Accept-Language`.
    pub languages: &'a str,
}

impl Env<'_> {
    /// The same surroundings for a shorter time.
    fn reborrow(&mut self) -> Env<'_> {
        let fonts = match &mut self.fonts {
            Fonts::Host(host) => Fonts::Host(&mut **host),
            Fonts::Page(page) => Fonts::Page(page),
        };
        Env { fonts, images: self.images, languages: self.languages }
    }
}

/// The elements of a document. The first node is the root. A node has the indexes of its children, so the tree
/// has no recursive structure.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
}

/// The natural size of an SVG image in CSS pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Natural {
    pub width: f32,
    pub height: f32,
    /// True if the document gives only a ratio (a `viewBox` without `width` and `height`). The width and the
    /// height are then the default object size with that ratio.
    pub ratio_only: bool,
}

/// An SVG document that is ready to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    tree: Tree,
    ids: HashMap<Box<str>, u32>,
    /// The parent of each node. The root, and a node that is in the tree only as the target of a reference,
    /// have `u32::MAX`.
    parents: Vec<u32>,
    /// The `width` and the `height` of the root element, if they are absolute lengths.
    width: Option<f32>,
    height: Option<f32>,
    view_box: Option<[f32; 4]>,
    /// True for an SVG file. The size of the box of the image scales the drawing also without a `viewBox`.
    image: bool,
    /// The value of `currentColor` at the root.
    color: Color,
    font_size: f32,
    /// The pictures of the `image` elements by their URLs.
    pictures: HashMap<Box<str>, Picture>,
    /// True if the document has an element that starts an animation (`smil`).
    animated: bool,
    /// The steps that a drawing needs to read each node (`reading_cost`).
    costs: Vec<u32>,
    /// The memory of the document in the budget of the page, if it is the document of an element.
    memory: Memory,
    /// The style sheets of an SVG file with CSS.
    css: sheet::Sheet,
    /// The background of the root element of an SVG file.
    background: Color,
}

/// The part of a budget that a document and its copies hold. It is not a part of the identity of the document.
#[derive(Clone, Debug, Default)]
struct Memory {
    _charges: Vec<Rc<Charge>>,
}

impl PartialEq for Memory {
    fn eq(&self, _: &Memory) -> bool {
        true
    }
}

/// The steps of `Renderer::work` for one use of a node: its properties, the text of its attributes, and the list of its
/// children.
fn reading_cost(n: &Node) -> u32 {
    let text: usize = n.attrs.iter().map(|a| a.1.len()).sum();
    (64 + 8 * n.attrs.len() + 2 * (text + n.text.len() + n.children.len())).min(u32::MAX as usize) as u32
}

/// What the files in an SVG file can still use.
struct Room {
    /// The bytes of the pictures.
    bytes: usize,
    /// The bytes of the documents without their pictures, and of the pictures that found no room in the page.
    own: usize,
    /// The page has fewer bytes for the pictures than a file can have.
    tight: bool,
    /// The steps of the match of the style rules.
    style: u64,
}

/// Reads the `viewBox` attribute: four numbers, and the width and the height are more than zero.
fn parse_view_box(text: &str) -> Option<[f32; 4]> {
    let v = path::numbers(text, 5);
    (v.len() == 4 && v[2] > 0.0 && v[3] > 0.0).then(|| [v[0], v[1], v[2], v[3]])
}

/// True if the bytes can be an SVG file: the text starts with a tag, after spaces and a byte order mark.
pub fn sniff(data: &[u8]) -> bool {
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    let start = data.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(data.len());
    data[start..].starts_with(b"<")
}

impl Document {
    /// Parses an SVG file. Returns `None` if the bytes are not a well-formed XML document with the root `svg`.
    pub fn parse(data: &[u8]) -> Option<Document> {
        Document::parse_with(data, &mut style::MAX_STYLE_WORK.clone(), &mut usize::MAX.clone())
    }

    /// `parse` with at most `steps` steps for the styles, and with at most `bytes` bytes for the pictures in the file. The
    /// steps that stay are in `steps` after it, and the memory that the document needs is in `bytes`: it is above the first
    /// value if a picture found no room.
    pub(crate) fn parse_with(data: &[u8], steps: &mut u64, bytes: &mut usize) -> Option<Document> {
        let all = (*bytes).min(MAX_PICTURE_PIXELS * 4);
        let mut room = Room { bytes: all, own: 0, tight: all < MAX_PICTURE_PIXELS * 4, style: *steps };
        let document = Document::parse_within(data, &mut room);
        (*steps, *bytes) = (room.style, (all - room.bytes).saturating_add(room.own));
        document
    }

    /// Gives the document the memory that it holds in budgets.
    pub(crate) fn set_memory(&mut self, charges: impl IntoIterator<Item = Charge>) {
        self.memory = Memory { _charges: charges.into_iter().map(Rc::new).collect() };
    }

    /// `parse` with the limits that are left.
    fn parse_within(data: &[u8], room: &mut Room) -> Option<Document> {
        if data.len() > MAX_BYTES || !sniff(data) {
            return None;
        }
        let text = std::str::from_utf8(data).ok()?;
        let tree = xml::parse(text)?;
        if &*tree.nodes[0].name != "svg" {
            return None;
        }
        let mut document = Document::new(tree, true, Color::BLACK, 16.0);
        sheet::apply(&mut document, &mut room.style);
        room.own += sheet::document_bytes(&document) + sheet::sheet_bytes(&document);
        document.read_pictures(room);
        Some(document)
    }

    /// Decodes the `data:` URLs of the `image` elements of a file. Another URL has no picture: a file loads nothing.
    fn read_pictures(&mut self, room: &mut Room) {
        if crate::guard::stack_low() {
            return;
        }
        for node in self.tree.nodes.iter().filter(|n| matches!(&*n.name, "image" | "feImage")) {
            let Some(url) = node.source().filter(|u| !u.starts_with('#')) else { continue };
            if self.pictures.len() >= MAX_PICTURES || self.pictures.contains_key(url) {
                continue;
            }
            let Some(bytes) = crate::page::data_url(url) else { continue };
            let picture = if crate::image::sniff(&bytes).is_some() {
                // The decoder gets its memory only if the page has it.
                let header = crate::image::header(&bytes);
                let need = header.map_or(0, |h| h.work(0));
                if need > room.bytes && room.tight {
                    room.own = room.own.saturating_add(need);
                }
                header.filter(|_| need <= room.bytes).and_then(|_| crate::image::decode(&bytes)).map(|i| {
                    room.bytes = room.bytes.saturating_sub(i.rgba.len());
                    Picture::Own(Rc::new(i))
                })
            } else {
                // A file in a file is shorter than the file around it, so the depth has an end.
                Document::parse_within(&bytes, room).map(|d| Picture::Drawing(Rc::new(d)))
            };
            if let Some(picture) = picture {
                self.pictures.insert(url.into(), picture);
            }
        }
    }

    /// Makes a document from a tree whose nodes have their presentation properties.
    pub fn new(tree: Tree, image: bool, color: Color, font_size: f32) -> Document {
        let mut ids = HashMap::new();
        let mut parents = vec![u32::MAX; tree.nodes.len()];
        for (i, node) in tree.nodes.iter().enumerate() {
            if let Some(id) = node.attr("id").filter(|id| !id.is_empty()) {
                ids.entry(id.into()).or_insert(i as u32);
            }
            for &child in &node.children {
                parents[child as usize] = i as u32;
            }
        }
        let root = &tree.nodes[0];
        let side = |name: &str| match root.attr(name).and_then(style::parse_len) {
            Some(Len::Px(v)) if v >= 0.0 => Some(v),
            Some(Len::Em(v)) if v >= 0.0 => Some(v * font_size),
            _ => None,
        };
        let (width, height) = (side("width"), side("height"));
        let view_box = root.attr("viewBox").and_then(parse_view_box);
        let animated = tree.nodes.iter().any(smil::is_animation);
        let costs = tree.nodes.iter().map(reading_cost).collect();
        Document { tree, ids, parents, width, height, view_box, image, color, font_size, pictures: HashMap::new(), animated, costs, memory: Memory::default(), css: sheet::Sheet::default(), background: Color::TRANSPARENT }
    }

    /// The `width` and the `height` attributes of the root as absolute lengths, and the ratio of the width to
    /// the height.
    pub fn intrinsic(&self) -> (Option<f32>, Option<f32>, Option<f32>) {
        let ratio = match (self.view_box, self.width, self.height) {
            (Some(v), _, _) => Some(v[2] / v[3]),
            (None, Some(w), Some(h)) if w > 0.0 && h > 0.0 => Some(w / h),
            _ => None,
        };
        (self.width, self.height, ratio)
    }

    /// The natural size by the rules of CSS for a replaced element: a side that the document does not give
    /// comes from the ratio or from the default object size of 300 by 150.
    pub fn natural(&self) -> Natural {
        let (width, height, ratio) = self.intrinsic();
        let (width, height, ratio_only) = match (width, height, ratio) {
            (Some(w), Some(h), _) => (w, h, false),
            (Some(w), None, Some(r)) => (w, w / r, false),
            (Some(w), None, None) => (w, 150.0, false),
            (None, Some(h), Some(r)) => (h * r, h, false),
            (None, Some(h), None) => (300.0, h, false),
            (None, None, Some(r)) => (300.0, 300.0 / r, true),
            (None, None, None) => (300.0, 150.0, false),
        };
        Natural { width, height, ratio_only }
    }

    /// Draws the document into a box of `width` by `height` CSS pixels, as an image of `px_width` by `px_height`
    /// pixels. The caller gets the size in pixels from `raster_size`. `text` gives the shapes of the glyphs.
    /// The document does not read images of a page: see `draw`.
    pub fn render(&self, text: &mut dyn TextHost, width: f32, height: f32, px_width: u32, px_height: u32) -> Image {
        self.draw(Env { fonts: Fonts::Host(text), images: &|_| None, languages: "en" }, width, height, px_width, px_height).0
    }

    /// `render` with the fonts, the images, and the languages of a page. The second value is the work in the steps of
    /// `render::MAX_WORK`.
    pub(crate) fn draw<'a>(&'a self, env: Env<'a>, width: f32, height: f32, px_width: u32, px_height: u32) -> (Image, u64) {
        render::render(self, env, width, height, px_width, px_height)
    }

    /// The filter of a document whose root is a `filter` element, for a box with this width and height at the origin.
    /// `None`: the box does not show.
    pub(crate) fn filter<'a>(&'a self, env: Env<'a>, [width, height]: [f32; 2]) -> Option<SvgFilter> {
        render::filter(self, env, width, height)
    }

    /// The coverage of a document whose root is a `mask` or a `clipPath` element, as the alpha of an image of
    /// `w` by `h` pixels, and the work. `size` is the size of the box at the origin, and `part` is the rectangle of the
    /// image.
    pub(crate) fn cover<'a>(&'a self, env: Env<'a>, size: [f32; 2], part: [f32; 4], alpha: Option<bool>, w: u32, h: u32) -> (Image, u64) {
        render::cover(self, env, size, part, alpha, w, h)
    }

    /// The indexes of the elements that show at a point of the box of the root, from the top, the index of the link around
    /// the first of them, and the work in steps of a task. The size is the one of the box. Without `all`, the list has
    /// only the first element.
    pub(crate) fn hit<'a>(&'a self, env: Env<'a>, size: [f32; 2], at: (f32, f32), all: bool) -> (Vec<u32>, Option<u32>, u64) {
        geometry::hit(self, env, size, at, all)
    }

    /// The steps of a copy or of a comparison of the document.
    fn reading(&self) -> u64 {
        self.costs.iter().map(|c| u64::from(*c)).sum::<u64>() / 4
    }

    /// Gives an attribute the value of an animation.
    fn set_attribute(&mut self, node: u32, name: &str, value: &str) {
        let n = &mut self.tree.nodes[node as usize];
        let cost = &mut self.costs[node as usize];
        *cost = cost.saturating_add((2 * value.len()).min(u32::MAX as usize) as u32);
        match n.attrs.iter_mut().find(|a| &*a.0 == name) {
            Some(attr) => attr.1 = value.into(),
            None => n.attrs.push((name.into(), value.into())),
        }
        if style::PRESENTATION.contains(&name) {
            n.spec.set(name, value);
        }
        if node == 0 && name == "viewBox" {
            self.view_box = parse_view_box(value);
        }
    }

    /// True if the document has text. The fonts of the page are then a part of its drawing.
    pub fn has_text(&self) -> bool {
        self.tree.nodes.iter().any(Node::is_text)
    }
}

/// The size in pixels of the drawing for a box of `width` by `height` CSS pixels on a device with this pixel
/// ratio. The limits `MAX_PIXELS` and `MAX_SIDE` make the size smaller and keep the ratio.
pub fn raster_size(width: f32, height: f32, device_pixel_ratio: f32) -> Option<(u32, u32)> {
    let ratio = if device_pixel_ratio.is_finite() { device_pixel_ratio.clamp(0.1, 16.0) } else { 1.0 };
    let (w, h) = (width * ratio, height * ratio);
    if !(w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) {
        return None;
    }
    let mut k = 1.0f32;
    k = k.min(MAX_SIDE as f32 / w).min(MAX_SIDE as f32 / h);
    k = k.min((MAX_PIXELS as f32 / (w * h)).sqrt());
    let side = |v: f32| ((v * k).round() as u32).clamp(1, MAX_SIDE);
    let (mut w, mut h) = (side(w), side(h));
    // The rounding can go over the limit by a few pixels.
    while w as usize * h as usize > MAX_PIXELS {
        if w >= h {
            w -= 1;
        } else {
            h -= 1;
        }
    }
    Some((w, h))
}

/// A list of values that the nodes of a tree share.
pub(crate) type Shared<T> = Rc<[T]>;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod sheet_memory;
