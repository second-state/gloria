//! The SVG document of an `svg` element of an HTML document, and the store of the drawings of a page.
//!
//! The cascade of the HTML document gives the presentation properties: `ComputedStyle` has the text of each one
//! (`crate::style::SvgValue`). The tree of the SVG document gets a property of an element only where the value
//! is different from the value of the parent. An element that a `use` element shows thus inherits from the `use`
//! element, as SVG says.

use super::outline::Outline;
use super::sheet::{document_bytes, styler_bytes, Css, Styler};
use super::style::{mixed_color, parse_len, parse_transform, Len, MotionSpec, PaintSpec, Spec, TransformSpec, Weight, MAX_STYLE_WORK, PRESENTATION};
use super::smil::{Timeline, MAX_WORK};
use super::{parse_view_box, xml, Tf, Document, Env, Fonts, Memory, Node, Picture, Tree};
use crate::budget::{Budget, Charge};
use crate::css::cascade::{RuleSet, Scopes};
use crate::css::properties::{Decl, PValue, Prop};
use crate::css::sheet::{ColorScheme, Device};
use crate::shape::Form;
use crate::css::values::{CssColor, Ctx, LP};
use crate::geom::{Rect, Size};
use crate::style::{BgImage, ColorSchemes, FilterFn, TransformOp};
use crate::zoom::Scale;
use super::SvgFilter;
use crate::dom::{Dom, DomTree, ElementData, NodeId};
use crate::font::{LoadedFace, PageText};
use crate::layout::meter;
use crate::layout::tree::{transform_text, ImageInfo};
use crate::canvas::paint::Op;
use crate::paint::{BlendMode, DisplayItem, DisplayList, Image, ImageId};
use crate::style::{ComputedStyle, Display, FromSv, Isolation, SvgValue, Visibility};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

/// The largest number of elements from other places of the HTML document that one `svg` element can refer to.
const MAX_IMPORTS: usize = 64;
/// The largest number of pixels of all drawings that a page keeps. A drawing that goes over the limit does not show.
/// The drawings of the foreign documents have at most one half.
pub const MAX_STORE_PIXELS: usize = 48 * 1024 * 1024;

/// The work that the drawings of a page can do before they wait, in the steps of a drawing. After one drawing with the
/// largest work, the next one waits.
const LOAD_LIMIT: f64 = super::render::MAX_WORK as f64;
/// The largest number of steps for the styles of all files that the page loads at the same time. The work of the past gets
/// smaller with the time, as for `LOAD_LIMIT`.
const FILE_STYLE_LIMIT: f64 = 8.0 * MAX_STYLE_WORK as f64;
/// Each file has at least this number of steps for its styles: a usual icon needs one fourth of them.
const FILE_STYLE_WORK: u64 = 4_000_000;
/// The looks of the SVG files of a page have at most this part of the layout limit. The site of a file is often not the
/// site of the page, and a page without memory for its layout shows nothing.
const LOOK_PART: usize = 4;
/// The steps of the work of the past that the page forgets in one millisecond. It is about one half of the steps that a
/// fast device does in this time, so the drawings leave time for the other tasks.
const LOAD_PER_MS: f64 = 100_000.0;

/// True if the node is an SVG element with this name.
pub fn is_svg(dom: &Dom, node: NodeId, name: &str) -> bool {
    dom.element(node).is_some_and(|e| &*e.name.ns == SVG_NS && &*e.name.local == name)
}

/// The value of `href` or, without it, the one of `xlink:href`.
pub fn href_text(dom: &Dom, node: NodeId) -> Option<&str> {
    let el = dom.element(node)?;
    let find = |ns: &str| el.attrs.iter().find(|a| &*a.name.local == "href" && &*a.name.ns == ns).map(|a| &*a.value);
    find("").or_else(|| find(XLINK_NS))
}

/// The URL of `href` or `xlink:href` of an element, if it is not empty and not a reference in the document.
pub fn href(dom: &Dom, node: NodeId) -> Option<&str> {
    href_text(dom, node).map(crate::ascii::trim_c0_space).filter(|h| !h.is_empty() && !h.starts_with('#'))
}

/// The search for the links in the copies of `use` elements. It has a limit for the nodes that it reads.
pub(crate) struct Copies {
    /// The ids, for a search from many elements.
    ids: Option<Ids>,
    room: usize,
}

impl Copies {
    /// For one element.
    pub fn one() -> Copies {
        Copies { ids: None, room: 1000 }
    }

    /// For the elements of a document.
    pub fn many() -> Copies {
        Copies { ids: Some(Ids::default()), room: 100_000 }
    }

    fn target(&mut self, dom: &Dom, node: NodeId) -> Option<NodeId> {
        let id = href_text(dom, node)?.strip_prefix('#')?;
        let scope = scope_of(dom, node);
        match &mut self.ids {
            Some(ids) => ids.get(dom, scope, id),
            None => dom.element_by_id(scope, id),
        }
    }

    /// The first link in the copy that a `use` element shows. The `use` element has the focus for it. `None` for another
    /// element, and for a `use` element in an editing host.
    pub fn link(&mut self, dom: &Dom, node: NodeId) -> Option<NodeId> {
        if !is_svg(dom, node, "use") || crate::editing::is_editable(dom, node) {
            return None;
        }
        let mut work: Vec<NodeId> = self.target(dom, node).into_iter().collect();
        // The limit ends a cycle of references too.
        while let Some(n) = work.pop().filter(|_| self.room > 0) {
            self.room -= 1;
            if is_svg(dom, n, "a") && href_text(dom, n).is_some() {
                return Some(n);
            }
            if is_svg(dom, n, "use") {
                work.extend(self.target(dom, n));
            } else {
                let children: Vec<NodeId> = dom.children(n).take(self.room).collect();
                self.room -= children.len();
                work.extend(children.into_iter().rev());
            }
        }
        None
    }
}

/// The elements whose content does not show at its own place.
const HIDDEN_CONTENT: [&str; 8] = ["defs", "symbol", "clipPath", "mask", "marker", "pattern", "linearGradient", "radialGradient"];

/// True if the drawing of an `svg` element with a box shows the element. An element of a drawing has no box of
/// its own. The styles and the layout must be current.
pub fn rendered(dom: &Dom, node: NodeId) -> bool {
    if svg_parent(dom, node).is_none() {
        return false;
    }
    let mut cur = node;
    // A drawing has no deeper element.
    for _ in 0..xml::MAX_DEPTH {
        if dom.style(cur).is_none_or(|s| s.display == Display::None) {
            return false;
        }
        match svg_parent(dom, cur) {
            None => return is_svg(dom, cur, "svg") && dom.layout_rect(cur).is_some(),
            Some(p) if HIDDEN_CONTENT.iter().any(|name| is_svg(dom, p, name)) => return false,
            Some(p) => cur = p,
        }
    }
    false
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

/// The elements of a tree (a document or a shadow tree) by their ids. The page makes the map of a tree only when an
/// `svg` element in it refers to an element outside of itself.
#[derive(Default)]
pub struct Ids(HashMap<NodeId, HashMap<String, NodeId>>);

impl Ids {
    fn get(&mut self, dom: &Dom, root: NodeId, id: &str) -> Option<NodeId> {
        let map = self.0.entry(root).or_insert_with(|| {
            let mut map = HashMap::new();
            for n in dom.descendants(root) {
                if let Some(id) = dom.element(n).and_then(|e| e.id()) {
                    map.entry(id.to_string()).or_insert(n);
                }
            }
            map
        });
        map.get(id).copied()
    }
}

/// The root of the tree in which an element finds its references: its shadow root, or its document.
fn scope_of(dom: &Dom, el: NodeId) -> NodeId {
    dom.containing_shadow_root(el).unwrap_or_else(|| dom.document_of(el))
}

/// The tree for the references of an HTML box: the shadow tree of its element or the document, as in Chrome.
fn tree_of(dom: &Dom, owner: Option<NodeId>) -> NodeId {
    owner.and_then(|n| dom.containing_shadow_root(n)).unwrap_or_else(|| dom.document())
}

/// The largest number of elements whose hidden styles a page keeps.
pub(super) const MAX_HIDDEN: usize = 20_000;
/// The largest number of bytes of the styles that one hidden element and its descendants get.
const MAX_HIDDEN_BYTES: usize = 64 * 1024 * 1024;

/// The styles of the elements that have no box because an element around them has `display: none`, for one version
/// of the tree and of the rules. A `symbol` in a hidden `svg` element is the usual case.
#[derive(Default)]
pub(crate) struct Hidden {
    pub(super) styles: HashMap<NodeId, Rc<ComputedStyle>>,
    /// The elements whose descendants have their styles too. An element around a target has only its own style.
    whole: HashSet<NodeId>,
    key: Option<(u64, Rc<RuleSet>)>,
}

impl Hidden {
    pub(super) fn style<'a>(&'a self, dom: &'a Dom, node: NodeId) -> Option<&'a Rc<ComputedStyle>> {
        dom.style(node).or_else(|| self.styles.get(&node))
    }

    /// Computes the styles of an element and its descendants, if the element has no style.
    fn add(&mut self, dom: &Dom, node: NodeId, rules: Option<&Rc<RuleSet>>, scopes: &Scopes) {
        let Some(rules) = rules.filter(|_| dom.style(node).is_none() && !self.whole.contains(&node)) else { return };
        let room = MAX_HIDDEN.saturating_sub(self.styles.len());
        if room > 0 {
            self.whole.insert(node);
            meter::within(MAX_HIDDEN_BYTES, || rules.hidden_styles(dom, scopes, node, &mut self.styles, room));
        }
    }
}

/// What the store reads from the page for a document of an `svg` element.
#[derive(Clone, Copy)]
pub(crate) struct Surroundings<'a> {
    /// The loaded image for the URL of an `image` element.
    pub picture: &'a dyn Fn(&str) -> Option<ImageInfo>,
    pub rules: Option<&'a Rc<RuleSet>>,
    pub scopes: &'a Scopes,
    /// The budget for the memory of the documents, and true for a foreign document.
    pub held: &'a Rc<Budget>,
    pub foreign: bool,
    /// The numbers that the media queries of the document read.
    pub device: Device,
}

/// The presentation properties that an element specifies, from its computed style and the style of its parent.
pub(super) fn spec_of(dom: &Dom, hidden: &Hidden, node: NodeId, el: &ElementData, root: bool) -> Spec {
    let mut spec = Spec::default();
    let Some(s) = hidden.style(dom, node) else {
        // The cascade gave the element no style. The attributes of the element give the properties.
        for a in el.attrs.iter().filter(|a| a.name.ns.is_empty() && PRESENTATION.contains(&&*a.name.local)) {
            spec.set(&a.name.local, &a.value);
        }
        return spec;
    };
    let parent: Option<&ComputedStyle> = if root { None } else { dom.parent(node).and_then(|p| hidden.style(dom, p)).map(|p| &**p) };
    // The parent of a copy in a `use` element is another one: a property with a value of its own stays.
    let own = |p: Prop| s.inherited.declared & p.drawing_bit() != 0;
    macro_rules! text {
        ($($field:ident $name:literal $initial:literal $prop:ident)*) => {
            $(if let Some(value) = &s.inherited.$field.0 {
                let mixed = if value.contains('(') { mixed_color(value, s.color) } else { None };
                if own(Prop::$prop) || parent.is_none_or(|p| p.inherited.$field != s.inherited.$field || (mixed.is_some() && p.color != s.color)) {
                    spec.set($name, value);
                    match (mixed, $name) {
                        (Some(color), "fill") => spec.fill = Some(PaintSpec::Color(color)),
                        (Some(color), "stroke") => spec.stroke = Some(PaintSpec::Color(color)),
                        _ => {}
                    }
                }
            } else if own(Prop::$prop) || parent.is_some_and(|p| p.inherited.$field.0.is_some()) {
                // `initial` on an element whose parent has a value.
                spec.set($name, $initial);
            })*
        };
    }
    text!(fill "fill" "black" Fill stroke "stroke" "none" Stroke fill_opacity "fill-opacity" "1" FillOpacity stroke_opacity "stroke-opacity" "1" StrokeOpacity
        stroke_width "stroke-width" "1" StrokeWidth stroke_linecap "stroke-linecap" "butt" StrokeLinecap stroke_linejoin "stroke-linejoin" "miter" StrokeLinejoin
        stroke_miterlimit "stroke-miterlimit" "4" StrokeMiterlimit stroke_dasharray "stroke-dasharray" "none" StrokeDasharray
        stroke_dashoffset "stroke-dashoffset" "0" StrokeDashoffset fill_rule "fill-rule" "nonzero" FillRule clip_rule "clip-rule" "nonzero" ClipRule);
    if own(Prop::Color) || parent.is_none_or(|p| p.color != s.color) {
        spec.color = Some(s.color);
    }
    if own(Prop::Visibility) || parent.is_none_or(|p| p.visibility != s.visibility) {
        spec.visible = Some(s.visibility == Visibility::Visible);
    }
    if own(Prop::PointerEvents) || parent.is_none_or(|p| p.pointer_events != s.pointer_events) {
        spec.pointer = Some(s.pointer_events);
    }
    if own(Prop::FontSize) || parent.is_none_or(|p| p.font_size != s.font_size) {
        // The zoom of the page applies to the drawing as one (`Store::request`).
        spec.font_size = Some(Len::Px(s.rem()));
    }
    text_of(el, s, parent, &mut spec);
    if let Some(space) = el.attrs.iter().find(|a| &*a.name.ns == XML_NS && &*a.name.local == "space") {
        spec.text().preserve = Some(space.value.trim_ascii() == "preserve");
    }
    if let Some(value) = &s.stop_color.0 {
        spec.set("stop-color", value);
        spec.stop_color = mixed_color(value, s.color).map(CssColor::Rgba).or(spec.stop_color);
    }
    if let Some(value) = &s.stop_opacity.0 {
        spec.set("stop-opacity", value);
    }
    if matches!(&*el.name.local, "svg" | "symbol" | "marker") && s.overflow_x == crate::style::Overflow::Visible {
        spec.overflow = Some(true);
    }
    if !root && s.display == Display::Contents {
        // Only the children of a container show. Another element does not show (CSS Display 3, appendix B).
        if !matches!(&*el.name.local, "svg" | "g" | "use" | "tspan") {
            spec.hidden = Some(true);
        }
        spec.transform = Some(Box::new(TransformSpec { list: Some(Rc::new([])), motion: None, origin: None, fill_box: None }));
        return spec;
    }
    // The box of the outermost `svg` element has the opacity of that element: the paint of the page applies it.
    if !root {
        if s.opacity < 1.0 {
            spec.opacity = Some(s.opacity.max(0.0));
        }
        if s.mix_blend_mode != BlendMode::Normal {
            spec.blend = Op::parse(s.mix_blend_mode.name());
        }
        if s.isolation == Isolation::Isolate {
            spec.isolate = Some(true);
        }
        if s.display == Display::None {
            spec.hidden = Some(true);
        }
        let origin = [s.transform_origin[0].clone(), s.transform_origin[1].clone()];
        let k = 1.0 / s.used_zoom();
        let attribute = el.attrs.iter().find(|a| a.name.ns.is_empty() && &*a.name.local == "transform").map(|a| parse_transform(&a.value));
        // The attribute gives the value of `transform` if no declaration gives one (`svg_hints` of the cascade).
        let by_attribute = attribute.is_some_and(|t| match s.transform[..] {
            [] => t == Tf::IDENTITY,
            [TransformOp::Matrix([a, b, c, d, e, f])] => [(a, t.a), (b, t.b), (c, t.c), (d, t.d), (e * k, t.e), (f * k, t.f)].iter().all(|(x, y)| (x - y).abs() <= y.abs() * 1e-5),
            _ => false,
        });
        let others = [&s.translate, &s.rotate, &s.scale];
        // Without other properties, the drawing reads the attribute: an animation of SVG can change it.
        let offset = s.offset_place();
        let plain = by_attribute && offset.is_none() && origin == [LP::ZERO; 2] && others.iter().all(|l| l.is_empty());
        if !plain && (s.has_transform() || attribute.is_some()) {
            let mut list: Vec<TransformOp<LP>> = others.into_iter().flat_map(|l| l.iter().cloned()).collect();
            let mut after = s.transform.to_vec();
            after.iter_mut().chain(&mut list).for_each(|f| f.scale(k));
            let motion = match offset {
                Some((x, y, angle)) => {
                    let anchor = s.motion.anchor.as_ref().map(|a| a.each_ref().map(|l| l.scaled(k)));
                    Some(MotionSpec { place: (x * k, y * k, angle), anchor, after: after.into() })
                }
                None => {
                    list.append(&mut after);
                    None
                }
            };
            let origin = origin.map(|mut l| {
                l.scale(k);
                l
            });
            spec.transform = Some(Box::new(TransformSpec { list: Some(list.into()), motion, origin: Some(origin), fill_box: None }));
            if let Some(value) = &s.rarer.svg.transform_box.0 {
                spec.set("transform-box", value);
            }
        }
        if s.outline_style.line.is_visible() && s.outline_width > 0.0 {
            let color = s.outline_color.resolve(s.color);
            spec.outline = Some(Box::new(Outline { width: s.outline_width * k, offset: s.outline_offset * k, color, style: s.outline_style.line }));
        }
        let id = |url: &str| url.strip_prefix('#').filter(|id| id.len() <= 1024).map(Rc::from);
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
fn text_of(el: &ElementData, s: &ComputedStyle, parent: Option<&ComputedStyle>, spec: &mut Spec) {
    let own = |p: Prop| s.inherited.declared & p.drawing_bit() != 0;
    let differs = |p: Prop, same: fn(&ComputedStyle, &ComputedStyle) -> bool| own(p) || parent.is_none_or(|p| !same(p, s));
    if differs(Prop::FontFamily, |a, b| Rc::ptr_eq(&a.font_family, &b.font_family) || a.font_family == b.font_family) {
        spec.text().families = Some(s.font_family.clone());
    }
    if differs(Prop::FontWeight, |a, b| a.font_weight == b.font_weight) {
        spec.text().weight = Some(Weight::Number(s.font_weight));
    }
    if differs(Prop::FontStyle, |a, b| a.font_style == b.font_style) {
        spec.text().italic = Some(s.font_style.is_slanted());
    }
    if differs(Prop::FontStretch, |a, b| a.inherited.font == b.inherited.font) {
        spec.text().font = Some(Rc::new((*s.inherited.font).clone()));
    }
    if differs(Prop::LetterSpacing, |a, b| a.letter_spacing == b.letter_spacing) {
        spec.text().letter_spacing = Some(Len::Px(s.letter_spacing / s.used_zoom()));
    }
    if differs(Prop::WordSpacing, |a, b| a.word_spacing == b.word_spacing) {
        spec.text().word_spacing = Some(Len::Px(s.word_spacing / s.used_zoom()));
    }
    if differs(Prop::Direction, |a, b| a.direction == b.direction) {
        spec.text().rtl = Some(s.direction == crate::style::Direction::Rtl);
    }
    if differs(Prop::WhiteSpaceCollapse, |a, b| a.white_space_collapse == b.white_space_collapse) {
        spec.text().preserve = Some(s.keeps_spaces());
    }
    // The value `initial` has no text.
    let initial = |name: &str| match name {
        "text-anchor" => "start",
        "dominant-baseline" | "shape-rendering" => "auto",
        "paint-order" => "normal",
        "color-interpolation-filters" => "linearRGB",
        _ => "none",
    };
    let values = [
        ("text-anchor", &s.inherited.svg.text_anchor, parent.map(|p| &p.inherited.svg.text_anchor), own(Prop::TextAnchor)),
        ("dominant-baseline", &s.inherited.svg.dominant_baseline, parent.map(|p| &p.inherited.svg.dominant_baseline), own(Prop::DominantBaseline)),
        ("alignment-baseline", &s.rarer.svg.alignment_baseline, None, false),
        ("baseline-shift", &s.rarer.svg.baseline_shift, None, false),
        ("marker-start", &s.inherited.svg.marker_start, parent.map(|p| &p.inherited.svg.marker_start), own(Prop::MarkerStart)),
        ("marker-mid", &s.inherited.svg.marker_mid, parent.map(|p| &p.inherited.svg.marker_mid), own(Prop::MarkerMid)),
        ("marker-end", &s.inherited.svg.marker_end, parent.map(|p| &p.inherited.svg.marker_end), own(Prop::MarkerEnd)),
        ("paint-order", &s.inherited.svg.paint_order, parent.map(|p| &p.inherited.svg.paint_order), own(Prop::PaintOrder)),
        ("color-interpolation-filters", &s.inherited.svg.color_interpolation_filters, parent.map(|p| &p.inherited.svg.color_interpolation_filters), own(Prop::ColorInterpolationFilters)),
        ("shape-rendering", &s.inherited.svg.shape_rendering, parent.map(|p| &p.inherited.svg.shape_rendering), own(Prop::ShapeRendering)),
        ("vector-effect", &s.rarer.svg.vector_effect, None, false),
        ("mask-type", &s.rarer.svg.mask_type, None, false),
        ("flood-color", &s.rarer.svg.flood_color, None, false),
        ("flood-opacity", &s.rarer.svg.flood_opacity, None, false),
        ("lighting-color", &s.rarer.svg.lighting_color, None, false),
    ];
    for (name, value, parent, own) in values {
        match &value.0 {
            Some(text) if own || parent != Some(value) => spec.set(name, text),
            None if own || parent.is_some_and(|p| p.0.is_some()) => spec.set(name, initial(name)),
            _ => {}
        }
    }
    if s.rarer.svg.has_geometry() {
        for (name, value) in geometry(&mut (*s.rarer.svg).clone()) {
            // An animation of SVG can change the attribute (`fill_geometry`).
            if let Some(text) = value.0.as_ref().filter(|_| geometry_attribute(el, name).as_ref() != Some(value)) {
                spec.set(name, text);
            }
        }
    }
    for (value, slot) in [(&s.rarer.svg.flood_color, &mut spec.flood_color), (&s.rarer.svg.lighting_color, &mut spec.lighting_color)] {
        if let Some(color) = value.0.as_ref().and_then(|v| mixed_color(v, s.color)) {
            *slot = Some(CssColor::Rgba(color));
        }
    }
}

/// The geometry properties of a style, with their names.
fn geometry(svg: &mut crate::style::SvgRare) -> [(&'static str, &mut SvgValue); 8] {
    [
        ("cx", &mut svg.cx),
        ("cy", &mut svg.cy),
        ("x", &mut svg.x),
        ("y", &mut svg.y),
        ("r", &mut svg.r),
        ("rx", &mut svg.rx),
        ("ry", &mut svg.ry),
        ("d", &mut svg.d),
    ]
}

/// The value that the attribute of a geometry property gives the property.
fn geometry_attribute(el: &ElementData, name: &str) -> Option<SvgValue> {
    let a = el.attrs.iter().find(|a| a.name.ns.is_empty() && &*a.name.local == name)?;
    let text = if name == "d" { format!("path(\"{}\")", a.value.replace(['"', '\\', '\n'], " ")) } else { a.value.clone() };
    let declarations = crate::css::sheet::parse_declaration(name, &text, false)?;
    match &declarations.first()?.decl {
        Decl::Longhand(_, PValue::Value(value)) => SvgValue::from_sv(value, &Ctx::new(16.0, 16.0, 0.0, 0.0)),
        _ => None,
    }
}

/// Puts the values of the attributes into the geometry properties without a declaration. The cascade does this only for an
/// element with effects: a transition starts at the value of the attribute.
pub(crate) fn fill_geometry(el: &ElementData, style: &mut ComputedStyle) {
    let mut svg = (*style.rarer.svg).clone();
    for (name, value) in geometry(&mut svg) {
        if value.0.is_none() {
            *value = geometry_attribute(el, name).unwrap_or_default();
        }
    }
    if svg != *style.rarer.svg {
        *style.rarer.svg = svg;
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

/// The memory of a node of a tree in bytes.
pub(super) fn bytes_of(node: &Node) -> usize {
    let attrs: usize = node.attrs.iter().map(|a| std::mem::size_of_val(a) + a.0.len() + a.1.len()).sum();
    std::mem::size_of::<Node>() + node.name.len() + attrs + node.text.len()
}

/// Copies an element and its descendants into the tree. Returns the index of the copy of the element. `nodes` gets the
/// nodes of the page for the copies. `room` is the memory that the tree can still take: at 0 the copy stops.
fn copy(dom: &Dom, hidden: &Hidden, from: NodeId, root: bool, tree: &mut Tree, nodes: &mut Vec<NodeId>, room: &mut usize) -> Option<u32> {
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
                let node = Node::of_text(&text);
                *room = room.saturating_sub(bytes_of(&node));
                tree.nodes.push(node);
                nodes.push(n);
            }
            continue;
        };
        if tree.nodes.len() >= xml::MAX_NODES || *room == 0 {
            break;
        }
        if depth >= xml::MAX_DEPTH {
            continue;
        }
        let index = tree.nodes.len() as u32;
        if let Some(p) = parent {
            tree.nodes[p as usize].children.push(index);
        }
        let node = node_of(dom, hidden, n, el, root && parent.is_none());
        *room = room.saturating_sub(bytes_of(&node));
        tree.nodes.push(node);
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
    room: &mut usize,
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
                copy(dom, hidden, target, false, tree, nodes, room);
            }
        }
    }
}

/// Makes the SVG document of an `svg` element. The tree has the element, its descendants, and the elements of
/// other places of the HTML document that they refer to by id (a `symbol` of another `svg` element, for example).
/// `picture` finds the picture of a URL, and `nodes` gets the node of the page for each node of the tree. `None`: the
/// element has no style, or the page has no memory for the document.
fn document(dom: &Dom, root: NodeId, ids: &mut Ids, hidden: &mut Hidden, around: &Surroundings, picture: &dyn Fn(&str) -> Option<Picture>, nodes: &mut Vec<NodeId>) -> Option<Document> {
    let mut tree = Tree::default();
    hidden.add(dom, root, around.rules, around.scopes);
    let room = around.held.room(around.foreign);
    let mut left = room;
    copy(dom, hidden, root, is_svg(dom, root, "svg"), &mut tree, nodes, &mut left)?;
    let scope = scope_of(dom, root);
    import(dom, &mut tree, nodes, hidden, around, references, &mut |id| ids.get(dom, scope, id), &mut left);
    if left == 0 {
        return None;
    }
    let style = hidden.style(dom, root)?.clone();
    let mut document = finish(tree, &style, picture);
    document.memory = Memory { _charge: Charge::take(around.held, room - left, around.foreign).map(Rc::new) };
    Some(document)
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
    /// The file reads the color scheme of the element that shows it: `color-scheme` of the element.
    File(ImageId, ColorSchemes),
    Element(NodeId),
    /// The bitmap of a `canvas` element (`crate::canvas`). The store only gives the image its id.
    Canvas(NodeId),
    /// An SVG file as a mask of one color (`mask-image`): each pixel has the color (red, green, blue, alpha) times
    /// the alpha of the file.
    Mask(ImageId, [u8; 4], ColorSchemes),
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
    /// The id of the image of the SVG file that the drawing shows.
    fn file(&self) -> Option<u32> {
        match self {
            Source::File(id, _) | Source::Mask(id, ..) => Some(id.0),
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

/// The work of the SVG filters of the HTML boxes that a page shows, in the steps of `SvgFilter` (a page with more shows
/// the other boxes without their filters). The foreign documents have at most one half.
const MAX_FILTER_WORK: u64 = 1_600_000_000;

/// The document of a `filter` element and the box that uses it: the element, and the bits of the width, the
/// height, and the zoom.
type FilterKey = (NodeId, [u32; 3]);

/// The key of a drawing: its source, the number of the look of an SVG file, and the size in pixels.
type Key = (Source, u32, u32, u32);

/// A drawing without pixels.
struct Waiting {
    /// The id of its image.
    id: u32,
    key: Key,
    document: Rc<Document>,
    /// The size of the box in CSS pixels.
    size: [f32; 2],
    purpose: Use,
    /// The time of the page from which it waits. `None`: it does not wait, because its document changed now.
    since: Option<f64>,
}

/// A thing that can wait because the drawings of the past needed too much work (`Store::turn`).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Turn {
    Draw(Key),
    /// The next picture of a document.
    Step(Clocked),
    /// The styles of a file for a size of its image.
    Look(u32, [u32; 2]),
}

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

/// The thing that has a timeline: an SVG file by the id of its image and the number of its look, or an `svg` element.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Clocked {
    File(u32, u32),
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
    /// The work of the operations of scripts that `svg_clock` did not count yet.
    pub spent: u64,
}

impl Moving {
    fn new(now: f64) -> Moving {
        Moving { timeline: Timeline::new(), base: None, frame: None, seen: now, start: now, paused: None, spent: 0 }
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
            self.spent += self.timeline.rewind();
        }
        match &mut self.paused {
            Some(time) => *time = to,
            None => self.start = now - to * 1000.0,
        }
    }

    /// `beginElementAt` (`end`: `endElementAt`) of the animation element, `delay` seconds after now.
    pub fn trigger(&mut self, element: NodeId, delay: f64, end: bool, now: f64) {
        self.spent += self.timeline.trigger(element.0, self.time(now) + delay, end);
    }

    /// The document at the time `now`. `key` gives the identity of a node of `base`. `work` is the work that is left for
    /// the intervals of all timelines, and `spent` gets the other work.
    fn step(&mut self, base: Rc<Document>, key: impl Fn(u32) -> u32, now: f64, work: &mut u64, spent: &mut f64) -> Rc<Document> {
        let kept = self.base.as_ref().is_some_and(|b| Rc::ptr_eq(b, &base) || **b == *base);
        if !kept {
            *spent += self.timeline.read(&base, key) as f64;
        }
        self.timeline.advance(self.time(now), work);
        let (frame, steps) = self.timeline.frame(&base);
        *spent += steps as f64;
        let frame = Rc::new(frame);
        (self.base, self.frame, self.seen) = (Some(base), Some(frame.clone()), now);
        frame
    }

    /// The time of the page at which the document changes again.
    fn wake(&self, now: f64) -> Option<f64> {
        let next = self.timeline.next_change(self.time(now)).filter(|_| self.paused.is_none())?;
        Some((self.start + next * 1000.0).max(now + crate::animate::FRAME_MS))
    }
}

/// The state of the last paint of one frame.
#[derive(Default)]
struct Painted {
    /// The time of the page at which the frame needs a paint because a drawing waits, or because a filter changes.
    wake: Option<f64>,
    /// The drawings with an animation: the id of the image, and the time of the page at which the next picture comes.
    moves: Vec<(u32, f64)>,
    /// What had to wait.
    waits: HashSet<Turn>,
    /// The looks of the files: the id of the image of the file, and the number of the look.
    looks: HashSet<(u32, u32)>,
    /// The work of the filters of the HTML boxes.
    filter_work: u64,
    foreign: bool,
}

/// An SVG file of a page.
struct File {
    /// The document with the styles for its natural size and the light color scheme (`Css::device`). A file in a file,
    /// and a file that a script draws into a canvas, has these styles.
    document: Rc<Document>,
    looks: Vec<Look>,
    /// The time of the page at which the animations started: the first paint of the file.
    start: Option<f64>,
}

/// An SVG file with the styles for another device: an image of another size, or an image in the dark color scheme.
struct Look {
    number: u32,
    device: Device,
    document: Rc<Document>,
    /// The styles of a file with CSS animations, while one of them runs.
    styler: Option<Box<Styler>>,
    /// The time of the page that the document shows.
    seen: f64,
    /// The memory of the document and of the styles, in the layout limit and in `Store::look_memory`.
    held: [Charge; 2],
    /// The part of `held` that does not change.
    fixed: usize,
}

/// Takes memory for a look from the layout limit and from the limit of the looks.
fn take_memory(bytes: usize, memory: &Rc<Budget>, around: &Surroundings) -> Option<[Charge; 2]> {
    memory.set_limit(around.held.limit() / LOOK_PART);
    Some([Charge::take(around.held, bytes, around.foreign)?, Charge::take(memory, bytes, around.foreign)?])
}

impl Look {
    /// Counts the memory of the styles. Without room, the look shows the document of the file without animations, and
    /// the result is false. The look stays, so the next paint does not compute the styles again.
    fn charge(&mut self, lists: usize, base: &Rc<Document>, memory: &Rc<Budget>, around: &Surroundings) -> bool {
        self.held = [around.held, memory].map(|b| Charge::force(b, 0, around.foreign));
        let held = take_memory(self.fixed + lists, memory, around);
        let fits = held.is_some();
        match held {
            Some(held) => self.held = held,
            None => (self.document, self.styler) = (base.clone(), None),
        }
        fits
    }
}

/// The SVG documents of a page and their drawings.
///
/// A drawing is an image of the page (`Page::image`) for one source at one size in pixels. The paint of the page
/// asks for a drawing with `request`. The store draws the new ones after the paint (`draw`), and it frees the
/// drawings that the display list does not use (`sweep`).
#[derive(Default)]
pub struct Store {
    files: HashMap<u32, File>,
    elements: HashMap<NodeId, Rc<Document>>,
    /// The id of the image of a drawing.
    drawings: HashMap<Key, u32>,
    /// The last picture of a drawing whose document changed: it shows while the new picture waits.
    old: HashMap<Key, u32>,
    /// The things that wait: the time from which they wait, and true for a foreign document.
    late: HashMap<Turn, (f64, bool)>,
    /// The smallest time in `late` at the start of this paint.
    oldest: f64,
    /// The document that changed now: its drawing does not wait.
    granted: Option<Clocked>,
    /// The steps for the styles of the files that the page loaded, without and with the foreign documents, and the time
    /// of the last one.
    read: [f64; 2],
    read_at: f64,
    /// The number of the last look.
    looks: u32,
    /// The memory of the looks of all files.
    look_memory: Rc<Budget>,
    /// The number of pixels of each image that is a drawing, and true for a drawing of a foreign document.
    pixels: HashMap<u32, (usize, bool)>,
    /// The sums of `pixels`: the documents of the origin of the page, and the foreign documents.
    held: [usize; 2],
    /// The work of the drawings of the past: the documents of the origin of the page, and the foreign documents.
    load: [f64; 2],
    /// The time of the page at which the store made `load` smaller.
    load_at: f64,
    /// The frame of this paint, and true if its document is a foreign document.
    frame: u32,
    foreign: bool,
    /// What the last paint of each frame left.
    painted: HashMap<u32, Painted>,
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
    /// The filters that this paint made for HTML boxes.
    filters: HashMap<FilterKey, Rc<SvgFilter>>,
    /// The web fonts of the last paint.
    fonts: Rc<Vec<LoadedFace>>,
    /// The documents with animations.
    moving: HashMap<Clocked, Moving>,
    /// The time at which the document of this paint changes, for each document with an animation. The second number of
    /// the key of a file is its look.
    next_pictures: HashMap<Clocked, f64>,
    /// The images that a part of the viewport shows, from the last list of the top frame.
    visible: HashSet<u32>,
    /// The time of the page in this paint, and the work that is left for the timelines.
    now: f64,
    timeline_work: u64,
    /// The ids of images that a new drawing can use, and the next id after them.
    free: Vec<u32>,
    next: u32,
}

/// The picture of the URL of an `image` element.
fn picture(files: &HashMap<u32, File>, around: &Surroundings, url: &str) -> Option<Picture> {
    let info = (around.picture)(url)?;
    Some(files.get(&info.id.0).map_or(Picture::Page(info.id, info.width, info.height), |f| Picture::Drawing(f.document.clone())))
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
            let mut room = around.held.room(around.foreign).max(1);
            let scope = scope_of(dom, el);
            let copied = copy(dom, &hidden, from, last == 0 && is_svg(dom, from, "svg"), &mut tree, &mut nodes, &mut room)?;
            if let Some(parent) = last.checked_sub(1) {
                tree.nodes[parent].children.push(copied);
            }
            import(dom, &mut tree, &mut nodes, &mut hidden, around, shape_references, &mut |id| dom.element_by_id(scope, id), &mut room);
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
            document = m.timeline.frame(&document).0;
        }
        let made: HitDocument = (Rc::new(document), Rc::from(nodes));
        self.hit = Some((node, version, made.clone()));
        Some(made)
    }

    /// Keeps the document of an SVG file. `id` is the id of the image of the file.
    pub fn add_file(&mut self, id: u32, document: Document) {
        self.files.insert(id, File { document: Rc::new(document), looks: Vec::new(), start: None });
    }

    /// The document of an SVG file.
    /// Parses a file. The files that a script makes in a loop share the work for their styles.
    pub(crate) fn parse(&mut self, data: &[u8], now: f64, foreign: bool) -> Option<Document> {
        let time = (now - std::mem::replace(&mut self.read_at, now)).max(0.0);
        self.read = self.read.map(|r| (r - time * LOAD_PER_MS).max(0.0));
        let left = FILE_STYLE_LIMIT / if foreign { 2.0 } else { 1.0 } - self.read[usize::from(foreign)];
        let room = (left.max(0.0) as u64).clamp(FILE_STYLE_WORK, MAX_STYLE_WORK);
        let mut steps = room;
        let document = Document::parse_with(data, &mut steps);
        crate::work::items(room - steps);
        self.read[usize::from(foreign)] += (room - steps) as f64;
        document
    }

    pub fn file(&self, id: ImageId) -> Option<Rc<Document>> {
        self.files.get(&id.0).map(|f| f.document.clone())
    }

    /// The image of the bitmap of a `canvas` element. `version` changes when the bitmap changes: the image gets
    /// another id then, so a host that keeps its own form of an image by its id makes a new one.
    pub fn request_canvas(&mut self, node: NodeId, version: u64, width: u32, height: u32) -> (ImageId, u32, u32) {
        let key = (Source::Canvas(node), 0, width, height);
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
        self.pixels.insert(id, (0, false));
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
        self.moving.retain(|key, _| !matches!(key, Clocked::File(i, _) if *i == id));
        // Another file can get this id.
        self.drawings.retain(|key, _| key.0.file() != Some(id));
        self.old.retain(|key, _| key.0.file() != Some(id));
    }

    pub fn clear(&mut self) {
        *self = Store::default();
    }

    /// The natural size of an SVG file in CSS pixels, rounded up.
    pub fn natural(&self, id: ImageId) -> Option<(u32, u32)> {
        let n = self.files.get(&id.0)?.document.natural();
        Some((n.width.ceil() as u32, n.height.ceil() as u32))
    }

    /// Starts a paint. `free` has the ids of images that are free, and `next` is the first id after all images.
    /// `fonts` has the web fonts of the document: text gets new shapes when they change. `now` is the time of the
    /// page in milliseconds. `foreign` is true for a foreign document. `frame` is the frame of the document, and
    /// `frames` is true for a frame that is there.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn begin(&mut self, dom: &Dom, now: f64, free: Vec<u32>, next: u32, fonts: &Rc<Vec<LoadedFace>>, foreign: bool, frame: u32, frames: impl Fn(u32) -> bool) {
        (self.frame, self.foreign) = (frame, foreign);
        self.painted.retain(|id, _| frames(*id));
        self.painted.insert(frame, Painted { foreign, ..Painted::default() });
        self.forget(now);
        (self.free, self.next) = (free, next);
        (self.now, self.timeline_work) = (now, MAX_TIMELINE_WORK);
        self.moving.retain(|key, _| if let Clocked::Element(node) = key { dom.is_connected(*node) } else { true });
        if !Rc::ptr_eq(&self.fonts, fonts) {
            self.fonts = fonts.clone();
            self.elements.retain(|_, document| !document.has_text());
        }
        self.ids = Ids::default();
        self.filters.clear();
        self.current.clear();
        self.next_pictures.clear();
        self.oldest = self.late.values().filter(|l| l.1 == foreign).map(|l| l.0).fold(f64::INFINITY, f64::min);
        self.granted = None;
        self.hit = None;
    }

    /// The work of the past gets smaller with the time.
    fn forget(&mut self, now: f64) {
        let time = now - std::mem::replace(&mut self.load_at, now);
        self.load = self.load.map(|l| (l - time.max(0.0) * LOAD_PER_MS).max(0.0));
    }

    /// True if the drawings of this document must wait, because the ones of the past needed too much work. The store then
    /// keeps the old pictures, and it asks for a paint at the time at which the next drawing can start. The limit of the
    /// foreign documents is one half.
    fn must_wait(&mut self) -> bool {
        let over = self.load[usize::from(self.foreign)] - LOAD_LIMIT / if self.foreign { 2.0 } else { 1.0 };
        if over < 0.0 {
            return false;
        }
        let at = self.now + (over / LOAD_PER_MS).max(crate::animate::FRAME_MS) + 1.0;
        self.wake_at(at);
        true
    }

    /// True if this thing can use time now. The thing that waits for the longest time is the first one: a heavy animation
    /// does not stop the other drawings. A thing that gets `false` waits, and the store asks for a paint.
    fn turn(&mut self, thing: Turn) -> bool {
        let since = self.late.get(&thing).map_or(self.now, |l| l.0);
        if self.must_wait() {
        } else if since <= self.oldest {
            self.late.remove(&thing);
            return true;
        } else {
            self.wake_at(self.now + crate::animate::FRAME_MS);
        }
        self.wait(thing, since);
        false
    }

    fn wait(&mut self, thing: Turn, since: f64) {
        self.late.entry(thing).or_insert((since, self.foreign));
        self.painted.entry(self.frame).or_default().waits.insert(thing);
    }

    /// A document changed: its drawings are old. They show until the new ones are there.
    fn outdate(&mut self, is_old: impl Fn(&Key) -> bool) {
        self.count(self.drawings.len() as f64);
        let keys: Vec<Key> = self.drawings.keys().filter(|key| is_old(key)).copied().collect();
        for key in keys {
            if let Some(id) = self.drawings.remove(&key) {
                self.old.insert(key, id);
            }
        }
    }

    /// The frame of this paint needs the next paint at this time or before.
    fn wake_at(&mut self, at: f64) {
        let wake = &mut self.painted.entry(self.frame).or_default().wake;
        *wake = Some(wake.map_or(at, |w| w.min(at)));
    }

    fn count(&mut self, steps: f64) {
        crate::work::items(steps as u64);
        self.load[usize::from(self.foreign)] += steps;
    }

    /// True if the page has room for a drawing with `count` more pixels.
    fn has_room(&self, count: usize) -> bool {
        self.held[0] + self.held[1] + count <= MAX_STORE_PIXELS && (!self.foreign || self.held[1] + count <= MAX_STORE_PIXELS / 2)
    }

    /// Counts the pixels of an image.
    fn hold(&mut self, id: u32, count: usize) {
        self.pixels.insert(id, (count, self.foreign));
        self.held[usize::from(self.foreign)] += count;
    }

    /// The nodes that the store keeps between two paints.
    pub(crate) fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.moving.keys().filter_map(|key| if let Clocked::Element(node) = key { Some(*node) } else { None })
    }

    /// The time of the page at which the next paint of a frame shows another picture, because an animation of SVG runs or
    /// because a drawing waits. An animation that no part of the viewport shows does not count.
    pub(crate) fn wake(&self, frame: u32) -> Option<f64> {
        let painted = self.painted.get(&frame)?;
        let moves = painted.moves.iter().filter(|m| self.visible.contains(&m.0)).map(|m| m.1);
        moves.chain(painted.wake).reduce(f64::min)
    }

    /// True if the last paint of a frame has an old picture, also of an animation that does not show.
    pub(crate) fn is_late(&self, frame: u32, now: f64) -> bool {
        self.painted.get(&frame).is_some_and(|p| p.moves.iter().any(|m| m.1 <= now))
    }

    /// The document of this paint changes at this time.
    fn next_picture(&mut self, clocked: Clocked, at: f64) {
        self.next_pictures.entry(clocked).and_modify(|t| *t = t.min(at)).or_insert(at);
    }

    /// The clock of an `svg` element for a script, and the work of the timeline in steps of a task. `None`: the element
    /// has no style.
    pub(crate) fn clock(&mut self, dom: &Dom, node: NodeId, now: f64, around: &Surroundings) -> Option<(&mut Moving, u64)> {
        // The tree can be another one than in the last paint.
        self.current.remove(&node);
        self.hit = None;
        (self.now, self.timeline_work, self.foreign) = (now, MAX_TIMELINE_WORK, around.foreign);
        self.moving.entry(Clocked::Element(node)).or_insert_with(|| Moving::new(now));
        // The script does not wait.
        self.oldest = f64::INFINITY;
        let before = std::mem::take(&mut self.load);
        let found = self.element(dom, node, around).is_some();
        // The work is the one of the task of the script, not the one of the drawings.
        let work = std::mem::replace(&mut self.load, before).iter().sum::<f64>() as u64;
        self.moving.get_mut(&Clocked::Element(node)).filter(|_| found).map(|m| (m, work))
    }

    /// The frame of a document with animations for this paint.
    fn frame(&mut self, clocked: Clocked, base: Rc<Document>, nodes: &[NodeId]) -> Rc<Document> {
        let now = self.now;
        let (mut spent, left) = (0.0, self.timeline_work);
        let start = match clocked {
            Clocked::File(id, _) => self.files.get_mut(&id).map(|f| *f.start.get_or_insert(now)),
            Clocked::Element(_) => None,
        };
        let moving = self.moving.entry(clocked).or_insert_with(|| Moving { start: start.unwrap_or(now), ..Moving::new(now) });
        let frame = moving.step(base, |i| nodes.get(i as usize).map_or(i, |n| n.0), now, &mut self.timeline_work, &mut spent);
        self.load[usize::from(self.foreign)] += spent + (left - self.timeline_work) as f64;
        let wake = moving.wake(now);
        if let Some(at) = wake {
            self.next_picture(clocked, at);
        }
        frame
    }

    /// The document of an SVG file with the styles for an image of `width` by `height` CSS pixels, and the number of its
    /// look. `schemes` is `color-scheme` of the element that shows the image.
    fn look(&mut self, id: u32, schemes: ColorSchemes, width: f32, height: f32, around: &Surroundings) -> Option<(u32, Rc<Document>)> {
        let file = self.files.get(&id)?;
        let base = file.document.clone();
        let Some(css) = base.css.0.clone() else { return Some((0, base)) };
        let dark = schemes.image_is_dark(around.device.schemes, around.device.color_scheme == ColorScheme::Dark);
        let device = css.device_of(&around.device, dark, width, height);
        let moves = css.moves();
        if device == css.device && !moves {
            return Some((0, base));
        }
        if let Some(at) = file.looks.iter().position(|l| l.device == device) {
            return self.look_now(id, at, &css, around);
        }
        // Without time or memory for other styles, the image shows the styles of the file.
        if !self.turn(Turn::Look(id, [width.to_bits(), height.to_bits()])) {
            return Some((0, base));
        }
        let bytes = document_bytes(&base) + if moves { styler_bytes(base.tree.nodes.len()) } else { 0 };
        let memory = self.look_memory.clone();
        let Some(held) = take_memory(bytes, &memory, around) else { return Some((0, base)) };
        let (now, mut work) = (self.now, MAX_STYLE_WORK);
        let start = *self.files.get_mut(&id)?.start.get_or_insert(now);
        let mut document = (*base).clone();
        let (styler, lists) = css.style(&mut document, device, moves.then_some((start, now)), &mut work);
        self.count((MAX_STYLE_WORK - work) as f64);
        self.looks = self.looks.wrapping_add(1).max(1);
        let mut look = Look { number: self.looks, device, document: Rc::new(document), styler, seen: now, held, fixed: bytes };
        look.charge(lists, &base, &memory, around);
        let looks = &mut self.files.get_mut(&id)?.looks;
        looks.push(look);
        let at = looks.len() - 1;
        self.look_now(id, at, &css, around)
    }

    /// The look of a file at the time of this paint.
    fn look_now(&mut self, id: u32, at: usize, css: &Css, around: &Surroundings) -> Option<(u32, Rc<Document>)> {
        let now = self.now;
        let base = self.files.get(&id)?.document.clone();
        let due = |l: &Look| l.seen != now && l.styler.as_ref().is_some_and(|s| s.next().is_some_and(|t| t <= now));
        let look = self.files.get(&id)?.looks.get(at)?;
        let clocked = Clocked::File(id, look.number);
        let wait = due(look) && !self.turn(Turn::Step(clocked));
        let look = self.files.get_mut(&id)?.looks.get_mut(at)?;
        let (number, mut spent, mut changed) = (look.number, 0.0, false);
        if let Some(styler) = look.styler.as_mut().filter(|s| !wait && look.seen != now && s.next().is_some_and(|t| t <= now)) {
            let mut work = MAX_STYLE_WORK;
            // An animation of SVG keeps the document of the last frame: this one is a copy then.
            let copy = if Rc::strong_count(&look.document) > 1 { document_bytes(&look.document) } else { 0 };
            changed = css.step(styler, Rc::make_mut(&mut look.document), now, &mut work);
            spent = (MAX_STYLE_WORK - work + copy as u64 / 16) as f64;
            look.seen = now;
            let lists = styler.bytes(true);
            changed |= !look.charge(lists, &base, &self.look_memory, around);
        }
        let (document, next) = (look.document.clone(), look.styler.as_ref().and_then(|s| s.next()));
        if next.is_none() {
            // The animations are at their end.
            look.styler = None;
        }
        self.count(spent);
        if changed {
            self.outdate(|key| key.1 == number && key.0.file() == Some(id));
            self.granted = Some(clocked);
        }
        if let Some(next) = next.filter(|_| !wait) {
            self.next_picture(clocked, next.max(now + crate::animate::FRAME_MS));
        }
        Some((number, document))
    }

    /// The document of an SVG file at the time of this paint.
    fn file_now(&mut self, id: u32, number: u32, base: Rc<Document>) -> Rc<Document> {
        if !base.animated {
            return base;
        }
        let clocked = Clocked::File(id, number);
        let old = self.moving.get(&clocked).and_then(|m| Some((m.seen, m.frame.clone()?)));
        match old {
            Some((seen, frame)) if seen == self.now || !self.turn(Turn::Step(clocked)) => frame,
            old => {
                let new = self.frame(clocked, base, &[]);
                if old.is_none_or(|(_, frame)| *frame != *new) {
                    self.outdate(|key| key.1 == number && key.0.file() == Some(id));
                    self.granted = Some(clocked);
                }
                new
            }
        }
    }

    /// The document of an element of the page. The first request of a paint reads the element again.
    fn element(&mut self, dom: &Dom, node: NodeId, around: &Surroundings) -> Option<Rc<Document>> {
        if !self.current.contains(&node) && !self.turn(Turn::Step(Clocked::Element(node))) {
            return self.elements.get(&node).cloned();
        }
        if !self.current.contains(&node) {
            // The first request of this paint: read the element again, and compare with the last paint.
            let version = dom.tree_version();
            if !self.hidden.key.as_ref().is_some_and(|(v, rules)| *v == version && around.rules.is_some_and(|r| Rc::ptr_eq(r, rules))) {
                self.hidden = Hidden { key: around.rules.map(|r| (version, r.clone())), ..Hidden::default() };
            }
            let find = |url: &str| picture(&self.files, around, url);
            let mut nodes = Vec::new();
            let new = document(dom, node, &mut self.ids, &mut self.hidden, around, &find, &mut nodes);
            // The copy of a node from its computed style. A document that has no room is work too.
            self.count((new.as_ref().map_or(0, Document::reading) + 512 * nodes.len() as u64) as f64);
            let mut new = Rc::new(new?);
            if new.animated || self.moving.contains_key(&Clocked::Element(node)) {
                new = self.frame(Clocked::Element(node), new, &nodes);
            }
            if self.elements.get(&node).is_none_or(|old| **old != *new) {
                self.elements.insert(node, new);
                self.outdate(|key| key.0.element() == Some(node));
                self.granted = Some(Clocked::Element(node));
            }
            self.current.insert(node);
        }
        self.elements.get(&node).cloned()
    }

    /// The `filter` element with this id for a box of `width` by `height` CSS pixels. `None`: there is no such
    /// element, or the filters of the page need too much work. The box shows without the filter. `ratio` is the
    /// device pixel ratio.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn filter(&mut self, dom: &Dom, id: &str, owner: Option<NodeId>, [width, height]: [f32; 2], zoom: f32, ratio: f32, around: &Surroundings, mut env: Env) -> Option<Rc<SvgFilter>> {
        let node = self.ids.get(dom, tree_of(dom, owner), id).filter(|n| is_svg(dom, *n, "filter"))?;
        let key = (node, [width, height, zoom].map(f32::to_bits));
        let filter = match self.filters.get(&key) {
            Some(filter) => filter.clone(),
            None => {
                let document = self.element(dom, node, around)?;
                if let Some(&at) = self.next_pictures.get(&Clocked::Element(node)) {
                    self.wake_at(at);
                }
                let filter = Rc::new(document.filter(env.reborrow(), [width / zoom, height / zoom]).unwrap_or_else(SvgFilter::nothing));
                self.filters.insert(key, filter.clone());
                filter
            }
        };
        let own = self.painted.entry(self.frame).or_default();
        own.filter_work = own.filter_work.saturating_add(filter.page_work(zoom * ratio));
        let sum = |foreign: bool| self.painted.values().filter(|p| p.foreign || !foreign).fold(0u64, |s, p| s.saturating_add(p.filter_work));
        let fits = sum(false) <= MAX_FILTER_WORK && (!self.foreign || sum(true) <= MAX_FILTER_WORK / 2);
        fits.then_some(filter)
    }

    /// The `mask` or the `clipPath` element with this id in the tree of the element `owner`.
    pub(crate) fn cover(&mut self, dom: &Dom, id: &str, name: &str, owner: Option<NodeId>) -> Option<NodeId> {
        self.ids.get(dom, tree_of(dom, owner), id).filter(|n| is_svg(dom, *n, name))
    }

    /// The drawing of a source for a box of `width` by `height` CSS pixels: the image and its size in pixels.
    /// The outer `None`: the source is not an SVG document. The inner `None`: the drawing does not show.
    pub(crate) fn request(&mut self, dom: &Dom, mut source: Source, width: f32, height: f32, device_pixel_ratio: f32, around: &Surroundings) -> Drawing {
        let mut schemes = ColorSchemes::default();
        if let Source::File(_, s) | Source::Mask(.., s) = &mut source {
            // The look has the color scheme, so the key of the drawing does not need it.
            schemes = std::mem::take(s);
        }
        if let Source::Mask(from, color, _) = source {
            if !self.files.contains_key(&from.0) {
                // A decoded image as a mask: the mask has the pixels of the image. The size 0 by 0 tells the
                // caller that the item keeps its source rectangle.
                let id = match self.drawings.get(&(source, 0, 0, 0)) {
                    Some(&id) => id,
                    None => {
                        let id = self.new_id();
                        self.drawings.insert((source, 0, 0, 0), id);
                        self.pixels.insert(id, (0, self.foreign));
                        self.copies.push((id, from.0, color));
                        id
                    }
                };
                return Some(Some((ImageId(id), 0, 0)));
            }
        }
        let mut number = 0;
        let document = match source {
            Source::File(id, _) | Source::Mask(id, ..) => {
                let (look, base) = self.look(id.0, schemes, width, height, around)?;
                number = look;
                self.file_now(id.0, look, base)
            }
            Source::Canvas(_) => return None,
            Source::Element(node) | Source::Cover(Cover { element: node, .. }) => {
                match self.element(dom, node, around) {
                    Some(document) => document,
                    None => return Some(None),
                }
            }
        };
        let Some((w, h)) = super::raster_size(width, height, device_pixel_ratio) else { return Some(None) };
        let clocked = match source {
            Source::File(id, _) | Source::Mask(id, ..) => Clocked::File(id.0, number),
            Source::Canvas(node) | Source::Element(node) | Source::Cover(Cover { element: node, .. }) => Clocked::Element(node),
        };
        let next = self.next_pictures.get(&clocked).copied();
        let painted = self.painted.entry(self.frame).or_default();
        if let Clocked::File(id, number @ 1..) = clocked {
            painted.looks.insert((id, number));
        }
        let key = (source, number, w, h);
        if let Some(&id) = self.drawings.get(&key) {
            painted.moves.extend(next.map(|at| (id, at)));
            return Some(Some((ImageId(id), w, h)));
        }
        let count = w as usize * h as usize;
        let old = self.old.get(&key).copied();
        // The new picture takes the place of the old one (`draw`).
        if old.is_none() && !self.has_room(count) {
            return Some(None);
        }
        let since = self.late.get(&Turn::Draw(key)).map_or(self.now, |l| l.0);
        let sure = self.granted.take_if(|g| *g == clocked).is_some();
        if sure {
            self.late.remove(&Turn::Draw(key));
        } else if !self.turn(Turn::Draw(key)) {
            return Some(old.map(|id| (ImageId(id), w, h)));
        }
        let id = self.new_id();
        self.drawings.insert(key, id);
        self.hold(id, count);
        self.painted.entry(self.frame).or_default().moves.extend(next.map(|at| (id, at)));
        // A `zoom` makes the units of the drawing larger.
        let zoom = if let Source::Element(node) = source { dom.style(node).map_or(1.0, |s| s.used_zoom()) } else { 1.0 };
        let purpose = match source {
            Source::Mask(_, color, _) => Use::Mask(color),
            Source::Cover(cover) => Use::Cover(cover),
            _ => Use::Image,
        };
        self.waiting.push(Waiting { id, key, document, size: [width / zoom, height / zoom], purpose, since: (!sure).then_some(since) });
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
        for (id, from, color) in std::mem::take(&mut self.copies) {
            let Some(source) = images.get(from as usize) else { continue };
            let count = source.width as usize * source.height as usize;
            // Over the limit of the page, the mask stays empty.
            if !self.has_room(count) {
                continue;
            }
            let mut image = Image { width: source.width, height: source.height, rgba: source.rgba.clone() };
            tint(&mut image, color);
            self.hold(id, count);
            images[id as usize] = image;
        }
        for Waiting { id, key, document, size: [width, height], purpose, since } in std::mem::take(&mut self.waiting) {
            let old = self.old.remove(&key).map(|old| old as usize);
            if let Some(since) = since.filter(|_| self.must_wait()) {
                // The image has the old picture or it stays empty, and the next paint asks for the drawing again.
                self.drawings.remove(&key);
                self.wait(Turn::Draw(key), since);
                if let Some(old) = old {
                    images.swap(id as usize, old);
                    self.old.insert(key, id);
                }
                continue;
            }
            if let Some(old) = old {
                images[old].rgba = Vec::new();
            }
            let (_, _, w, h) = key;
            let env = Env { fonts: Fonts::Page(text), images, languages };
            let (image, steps) = match purpose {
                Use::Image => document.draw(env, width, height, w, h),
                Use::Mask(color) => {
                    let (mut image, steps) = document.draw(env, width, height, w, h);
                    tint(&mut image, color);
                    (image, steps)
                }
                Use::Cover(cover) => document.cover(env, cover.size.map(f32::from_bits), cover.part.map(f32::from_bits), cover.alpha, w, h),
            };
            images[id as usize] = image;
            self.count(steps as f64);
        }
        std::mem::take(&mut self.free)
    }

    /// Frees the drawings that the display list does not show. `free` gets the ids of their images.
    pub fn sweep(&mut self, list: &DisplayList, viewport: Size, images: &mut [Image], free: &mut Vec<u32>) {
        self.visible.clear();
        if self.painted.values().any(|p| !p.moves.is_empty()) {
            Shown::at(viewport).walk(&list.items, &mut self.visible);
        }
        // What no frame asks for does not wait.
        let painted = &self.painted;
        self.late.retain(|thing, _| painted.values().any(|p| p.waits.contains(thing)));
        if self.pixels.is_empty() && self.files.values().all(|f| f.looks.is_empty()) {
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
        self.pixels.retain(|id, (count, foreign)| {
            let keep = used.contains(id);
            if !keep {
                held[usize::from(*foreign)] -= *count;
                if let Some(image) = images.get_mut(*id as usize) {
                    *image = Image { width: 0, height: 0, rgba: Vec::new() };
                }
                free.push(*id);
            }
            keep
        });
        let pixels = &self.pixels;
        self.drawings.retain(|_, id| pixels.contains_key(id));
        self.old.retain(|_, id| pixels.contains_key(id));
        // The document of an element stays while a drawing of the element shows.
        let shown: HashSet<Source> = self.drawings.keys().chain(self.old.keys()).map(|key| key.0).collect();
        let elements: HashSet<NodeId> = shown.iter().filter_map(Source::element).collect();
        self.elements.retain(|node, _| elements.contains(node));
        // A look of a file stays while a drawing of it shows or waits.
        let looks: HashSet<(u32, u32)> = self.painted.values().flat_map(|p| p.looks.iter().copied()).collect();
        for (id, file) in &mut self.files {
            file.looks.retain(|look| looks.contains(&(*id, look.number)));
        }
        self.moving.retain(|key, _| if let Clocked::File(id, number) = key { *number == 0 || looks.contains(&(*id, *number)) } else { true });
        self.canvases.retain(|node, _| shown.contains(&Source::Canvas(*node)));
    }
}

/// The part of the viewport that an item of a display list can change: the clip in the coordinates of the viewport, and
/// the transform to them.
#[derive(Clone, Copy)]
struct Shown {
    clip: Rect,
    tf: Tf,
    /// A filter or a projection moves the pixels: each item can show.
    all: bool,
}

impl Shown {
    fn at(viewport: Size) -> Shown {
        Shown { clip: Rect::new(0.0, 0.0, viewport.width, viewport.height), tf: Tf::IDENTITY, all: false }
    }

    /// The part of the clip that contains the points.
    fn cut(&self, points: impl Iterator<Item = (f32, f32)>) -> Rect {
        let around = super::box_of(points.map(|(x, y)| self.tf.apply(x, y)));
        around.map_or(Rect::new(0.0, 0.0, 0.0, 0.0), |[x, y, w, h]| self.clip.intersect(&Rect::new(x, y, w, h)))
    }

    fn cut_rect(&self, r: &Rect) -> Rect {
        self.cut([(r.x, r.y), (r.right(), r.y), (r.x, r.bottom()), (r.right(), r.bottom())].into_iter())
    }

    /// Puts the ids of the images that show into `out`.
    fn walk(self, items: &[DisplayItem], out: &mut HashSet<u32>) {
        let mut around = Vec::new();
        let mut now = self;
        for item in items {
            let mut inner = now;
            match item {
                DisplayItem::Image { rect, image, .. } => {
                    if now.all || !now.cut_rect(rect).is_empty() {
                        out.insert(image.0);
                    }
                    continue;
                }
                DisplayItem::PushClip { rect, .. } => inner.clip = now.cut_rect(rect),
                DisplayItem::PushClipPolygon { points, .. } => inner.clip = now.cut(points.iter().map(|p| (p.x, p.y))),
                DisplayItem::PushTransform { matrix: [a, b, c, d, e, f] } => inner.tf = now.tf.then(&Tf { a: *a, b: *b, c: *c, d: *d, e: *e, f: *f }),
                DisplayItem::PushProjection { .. } | DisplayItem::PushBlur { .. } => inner.all = true,
                DisplayItem::PushOpacity { .. } => {}
                DisplayItem::PushEffect { filters, mask, .. } => {
                    for layer in mask.iter().flat_map(|m| &m.layers) {
                        // A layer has no group.
                        now.walk(&layer.items, out);
                    }
                    inner.all |= !filters.is_empty();
                }
                DisplayItem::PopClip | DisplayItem::PopTransform | DisplayItem::PopProjection | DisplayItem::PopOpacity | DisplayItem::PopBlur | DisplayItem::PopEffect => {
                    now = around.pop().unwrap_or(self);
                    continue;
                }
                _ => continue,
            }
            around.push(std::mem::replace(&mut now, inner));
        }
    }
}
