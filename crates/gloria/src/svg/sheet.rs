//! The styles of an SVG file that has CSS (docs/browser-design.md, section 6, "SVG").
//!
//! The module makes a small document of its own for the file: a DOM tree without scripts. The cascade of the page
//! (`crate::css`) runs on it, so a file has the selectors, the at-rules, and the values that a page has. The
//! computed styles then give each node of the tree of the file its presentation properties, as for an `svg` element
//! of a page (`inline::spec_of`). A file without CSS has no such document: `style::apply_attributes` is enough.

use super::inline::{bytes_of, spec_of, Hidden, MAX_HIDDEN};
use super::style::{apply_attributes, PRESENTATION};
use super::{Document, Natural, Node, Tree};
use crate::budget::Budget;
use crate::count::Counter;
use crate::css::cascade::{Origin, RuleSet, Scopes, Sheets};
use crate::css::container::Containers;
use crate::css::math::without_anchors;
use crate::css::select::{use_steps, with_steps};
use crate::css::sheet::{parse_stylesheet, ColorScheme, Contrast, Device, MediaList, Stylesheet};
use crate::css::ua;
use crate::animate::Animator;
use crate::dom::{new_dom, take_changes, Attr, Change, Dom, DomTree, NodeId};
use crate::geom::Color;
use crate::layout::meter;
use crate::layout::tree::transform_text;
use crate::style::ComputedStyle;
use html5ever::{LocalName, Namespace, Prefix, QualName};
use cssparser::ToCss;
use std::rc::Rc;

/// The largest number of bytes of the style sheets of a file. A long run of letters and digits does not count: it is
/// the data of a font in a `data:` URL.
const MAX_SHEET_BYTES: usize = 1024 * 1024;
/// The largest number of bytes of the styles of a file. The elements after the limit have only their attributes.
const MAX_STYLE_BYTES: usize = 96 * 1024 * 1024;
/// The largest number of bytes of the parsed style sheets of a file and of a rule set of them. A sheet that goes above
/// it has no effect.
const MAX_PARSED_BYTES: usize = 32 * 1024 * 1024;
/// The steps for the style of one element and for the copy of its properties.
const STEPS_PER_STYLE: u64 = 1024;
/// The steps for the empty document of a file: the heap of an engine and its first objects. They keep the number of the
/// files with CSS in a file small.
const STEPS_PER_DOCUMENT: u64 = 400_000;

/// The style sheets of a file, and what they read from the device.
pub(super) struct Css {
    sheets: Vec<(MediaList, Rc<Stylesheet>)>,
    /// The counter of the parsed sheets, and of the rule set while a `Styler` has it.
    parsed: Rc<Counter>,
    /// The text of each text node before `text-transform`, if the file uses this property.
    texts: Vec<(u32, String)>,
    /// The styles read the size of the image: a media query, or a unit of the viewport.
    sized: bool,
    /// The styles read the color scheme of the element that shows the image.
    schemed: bool,
    /// The sheets have media queries.
    media: bool,
    /// The bytes of the sheets that count.
    size: usize,
    /// The largest number of steps that the matcher needs to compare one element with one selector.
    per_match: u64,
    /// The device of the styles that the file has after its load: the natural size and the light color scheme.
    pub device: Device,
}

/// The bytes of a style sheet that count.
fn weight(text: &str) -> usize {
    let data = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=');
    text.as_bytes().split(|b| !data(b)).map(|run| if run.len() > 1000 { 1 } else { run.len() + 1 }).sum()
}

/// True if the value of a presentation attribute needs the parser of CSS.
fn is_complex(value: &str) -> bool {
    let value = value.trim_ascii();
    value.contains('(') && !["url(", "rgb", "hsl"].iter().any(|start| value.starts_with(start))
}

/// True if the text has a length in a unit of the viewport or of a container.
fn has_viewport_unit(text: &str) -> bool {
    let b = text.as_bytes();
    let at = |i: usize| b.get(i).map_or(0, u8::to_ascii_lowercase);
    (1..b.len()).filter(|i| b[i - 1].is_ascii_digit() || b[i - 1] == b'.').any(|i| {
        let i = if matches!((at(i), at(i + 1)), (b's' | b'l' | b'd', b'v')) { i + 1 } else { i };
        matches!((at(i), at(i + 1)), (b'v', b'w' | b'h' | b'i' | b'b' | b'm') | (b'c', b'q'))
    })
}

impl Css {
    /// The style sheets of a file. `None`: the file has no CSS.
    pub fn read(tree: &Tree, natural: Natural) -> Option<Css> {
        let simple = |n: &Node| &*n.name != "style" && !n.attrs.iter().any(|(name, value)| &**name == "style" || (is_complex(value) && PRESENTATION.contains(&&**name)));
        if tree.nodes.iter().all(simple) {
            return None;
        }
        let device = Device {
            width: natural.width,
            height: natural.height,
            device_pixel_ratio: 1.0,
            reduced_motion: false,
            touch: false,
            color_scheme: ColorScheme::Light,
            contrast: Contrast::NoPreference,
            schemes: Default::default(),
        };
        let parsed = Counter::new(&Rc::new(Budget::new(MAX_PARSED_BYTES, usize::MAX)), false);
        let mut css = Css { sheets: Vec::new(), parsed, texts: Vec::new(), sized: false, schemed: false, media: false, size: 0, per_match: 1, device };
        let (mut room, mut transforms, mut compares) = (MAX_SHEET_BYTES, false, false);
        let mut look = |css: &mut Css, text: &str| {
            let has = |word: &str| text.as_bytes().windows(word.len()).any(|w| w.eq_ignore_ascii_case(word.as_bytes()));
            css.media |= has("@media");
            css.schemed |= has("color-scheme");
            css.sized |= has_viewport_unit(text) || (has("@media") && ["width", "height", "orientation", "aspect-ratio"].iter().any(|w| has(w)));
            transforms |= has("text-transform");
        };
        for node in &tree.nodes {
            for (name, value) in &node.attrs {
                if &**name == "style" || (is_complex(value) && PRESENTATION.contains(&&**name)) {
                    look(&mut css, value);
                }
            }
            let is_css = node.attr("type").is_none_or(|t| t.trim_ascii().is_empty() || t.trim_ascii().eq_ignore_ascii_case("text/css"));
            let size = if &*node.name == "style" && is_css { weight(&node.text) } else { 0 };
            if size == 0 || size > room {
                continue;
            }
            room -= size;
            css.size += size;
            // The matcher can read each part of a selector for an element, and the full value of an attribute for `[d*=x]`.
            compares |= node.text.contains('[');
            look(&mut css, &node.text);
            let media = node.attr("media").unwrap_or("").trim_ascii();
            if !media.is_empty() {
                look(&mut css, &format!("@media {media}"));
            }
            // The file can stay longer than the document whose pass reads it. Thus the sheets of a file have a counter of
            // their own, and their bytes are a part of the memory of the file (`Css::bytes`).
            let count = crate::count::enter(&css.parsed);
            let sheet = without_anchors(|| parse_stylesheet(&node.text, false));
            let full = crate::count::full();
            drop(count);
            if css.parsed.take_cut() || full {
                continue;
            }
            css.per_match = sheet.rules.iter().flat_map(|r| r.selectors.slice()).map(|s| 1 + s.to_css_string().len() as u64 / 8).fold(css.per_match, u64::max);
            css.sheets.push((MediaList::parse_str(media), Rc::new(sheet)));
        }
        let longest = |wanted: &dyn Fn(&str) -> bool| tree.nodes.iter().flat_map(|n| &n.attrs).filter(|a| wanted(&a.0)).map(|a| a.1.len() as u64).max().unwrap_or(0);
        css.per_match += longest(&|name| name == "class") / 8 + longest(&|_| compares) / 4;
        if transforms {
            css.texts = tree.nodes.iter().enumerate().filter(|(_, n)| n.is_text()).map(|(i, n)| (i as u32, n.text.clone())).collect();
        }
        Some(css)
    }

    /// The memory of the parsed sheets in bytes.
    pub fn bytes(&self) -> usize {
        self.parsed.bytes()
    }

    /// The device that the styles of the file read when a page shows it with the size `width` by `height` in CSS pixels.
    /// What the sheets do not read has the value of `Css::device`, so two equal devices have the same styles.
    pub fn device_of(&self, page: &Device, dark: bool, width: f32, height: f32) -> Device {
        let mut d = self.device;
        if self.sized {
            (d.width, d.height) = (width, height);
        }
        if self.schemed && dark {
            d.color_scheme = ColorScheme::Dark;
        }
        if self.media {
            (d.device_pixel_ratio, d.reduced_motion, d.contrast, d.touch) = (page.device_pixel_ratio, page.reduced_motion, page.contrast, page.touch);
        }
        d
    }

    /// True if the styles can change with the time. Without a script, only a starting style starts a transition.
    pub fn moves(&self) -> bool {
        self.sheets.iter().any(|(_, s)| !s.keyframes.is_empty() || s.rules.iter().any(|r| r.starting))
    }

    /// Gives the nodes of a document their properties for a device. `work` is the number of steps that the matcher can
    /// still use. `times` has the time of the page at which the animations of the file started, and the time now. Without
    /// it no animation runs. The result is there while an animation runs. The second result is the memory of the properties
    /// and of the styles that stay, without the estimate of `styler_bytes`.
    pub fn style(&self, document: &mut Document, device: Device, times: Option<(f64, f64)>, work: &mut u64) -> (Option<Box<Styler>>, usize) {
        let mut sheets: Sheets = vec![(Origin::UserAgent, ua::svg_sheet(), None)];
        sheets.extend(self.sheets.iter().filter(|s| s.0.matches(&device)).map(|s| (Origin::Author, s.1.clone(), None)));
        let fixed = STEPS_PER_DOCUMENT + 16 * self.size as u64 + STEPS_PER_STYLE * document.tree.nodes.len() as u64;
        if fixed >= *work {
            // Too many files with CSS in this file: the attributes give the properties.
            apply_attributes(&mut document.tree);
            return (None, 0);
        }
        let (mut styler, left) = with_steps((*work - fixed) / self.per_match, || without_anchors(|| {
            let mut styler = Styler::new(&document.tree, &sheets, &self.parsed, device, times.map(|t| t.0));
            if let Some((_, now)) = times {
                styler.tick(now);
            }
            styler
        }));
        *work = left * self.per_match;
        styler.write(document);
        for (i, text) in &self.texts {
            if let Some(style) = styler.style(styler.parents[*i as usize]) {
                document.tree.nodes[*i as usize].text = transform_text(text, style.text_transform);
            }
        }
        let moves = styler.next().is_some();
        let bytes = styler.bytes(moves);
        (moves.then(|| Box::new(styler)), bytes)
    }

    /// Moves the animations of a document to the time `now`. Returns true if a property changed.
    pub fn step(&self, styler: &mut Styler, document: &mut Document, now: f64, work: &mut u64) -> bool {
        let fixed = styler.animator.frame_steps() + styler.nodes.len() as u64;
        let (_, left) = with_steps(work.saturating_sub(fixed) / self.per_match, || without_anchors(|| styler.tick(now)));
        *work = left * self.per_match;
        let written = styler.write(document);
        *work = work.saturating_sub(written);
        written > 0
    }
}

/// The document of a file for the cascade. A file with animations keeps it.
pub(super) struct Styler {
    dom: Dom,
    /// The node of the DOM tree for each node of the tree of the file.
    nodes: Vec<NodeId>,
    parents: Vec<u32>,
    hidden: Hidden,
    rules: RuleSet,
    scopes: Scopes,
    containers: Containers,
    animator: Animator,
    /// The style of each node at the last call of `write`.
    written: Vec<Option<Rc<ComputedStyle>>>,
    first: bool,
    /// The bytes of the rule set.
    rule_bytes: usize,
    /// The counter of the bytes of the styles of the file.
    count: Rc<Counter>,
}

/// The name of an element or of an attribute. A prefix that is not a prefix of SVG gives a namespace of its own.
fn qual_name(name: &str, element: bool) -> QualName {
    match name.split_once(':') {
        None if element => QualName::new(None, html5ever::ns!(svg), LocalName::from(name)),
        None => QualName::new(None, html5ever::ns!(), LocalName::from(name)),
        Some((prefix, local)) => {
            let ns = match prefix {
                "xlink" if !element => html5ever::ns!(xlink),
                "xml" if !element => html5ever::ns!(xml),
                "xmlns" if !element => html5ever::ns!(xmlns),
                _ => Namespace::from(prefix),
            };
            QualName::new(Some(Prefix::from(prefix)), ns, LocalName::from(local))
        }
    }
}

impl Styler {
    /// Makes the DOM tree and runs the cascade. `start` is the time at which the animations start.
    fn new(tree: &Tree, sheets: &Sheets, parsed: &Rc<Counter>, device: Device, start: Option<f64>) -> Styler {
        let mut dom = new_dom();
        let mut nodes: Vec<NodeId> = Vec::with_capacity(tree.nodes.len());
        let mut parents = vec![u32::MAX; tree.nodes.len()];
        for (i, node) in tree.nodes.iter().enumerate() {
            let id = if node.is_text() {
                dom.create_text(&node.text)
            } else {
                let attrs = node.attrs.iter().map(|(name, value)| Attr { name: qual_name(name, false), value: value.to_string() }).collect();
                dom.create_element(qual_name(&node.name, true), attrs)
            };
            // A parent comes before its children.
            let parent = nodes.get(parents[i] as usize).copied().unwrap_or(dom.document());
            dom.append_child(parent, id);
            if !node.is_text() && !node.text.is_empty() {
                // The element is not `:empty`.
                let text = dom.create_text(" ");
                dom.append_child(id, text);
            }
            nodes.push(id);
            for &child in &node.children {
                parents[child as usize] = i as u32;
            }
        }
        let written = vec![None; nodes.len()];
        let before = parsed.bytes();
        let mut rules = {
            let _count = crate::count::enter(parsed);
            RuleSet::new(sheets, device, &[])
        };
        if parsed.take_cut() {
            // A part of the rules would give a wrong picture: the sheets of the file have no effect.
            let engine: Sheets = sheets.iter().filter(|s| matches!(s.0, Origin::UserAgent)).cloned().collect();
            let _outside = crate::count::outside();
            rules = RuleSet::new(&engine, device, &[]);
        }
        let rule_bytes = parsed.bytes().saturating_sub(before);
        // The styles of the file count in a budget of the file: the limit ends the pass (`crate::count`).
        let count = Counter::new(&Rc::new(Budget::new(MAX_STYLE_BYTES, usize::MAX)), false);
        dom.document_data_mut().styles = Some(count.clone());
        let mut styler = Styler { dom, nodes, parents, hidden: Hidden::default(), rules, scopes: Scopes::default(), containers: Containers::default(), animator: Animator::default(), written, first: true, rule_bytes, count };
        meter::within(MAX_STYLE_BYTES, || {
            if let Some(start) = start {
                styler.animator.sync(start, start);
            }
            styler.rules.style_document(&mut styler.dom, &styler.scopes, None, start.is_some().then_some(&mut styler.animator), &mut styler.containers);
            styler.hide();
        });
        take_changes(&mut styler.dom);
        styler
    }

    /// Computes the styles of the elements in an element without a box: they have no style yet.
    fn hide(&mut self) {
        self.hidden = Hidden::default();
        for &node in self.nodes.iter().filter(|n| self.dom.is_element(**n)) {
            let room = MAX_HIDDEN.saturating_sub(self.hidden.styles.len());
            if room == 0 || meter::over() || !use_steps(0) {
                break;
            }
            if self.dom.style(node).is_none() && !self.hidden.styles.contains_key(&node) {
                // The pass starts with the elements around this one.
                use_steps(256 + 8 * super::xml::MAX_DEPTH as u64);
                self.rules.hidden_styles(&self.dom, &self.scopes, node, &mut self.hidden.styles, room);
            }
        }
    }

    /// Moves the animations to a time of the page. The styles of the descendants follow.
    fn tick(&mut self, now: f64) {
        self.animator.tick(now, &mut self.dom, false);
        let roots: Vec<(NodeId, bool)> = match take_changes(&mut self.dom) {
            None => vec![(self.nodes[0], true)],
            Some(changes) => changes.iter().filter_map(|c| if let Change::Restyle(n) = c { Some((*n, true)) } else { None }).collect(),
        };
        if !roots.is_empty() {
            meter::within(MAX_STYLE_BYTES, || {
                self.rules.restyle(&mut self.dom, &self.scopes, None, &roots, Some(&mut self.animator), &mut self.containers);
                if !self.hidden.styles.is_empty() {
                    self.hide();
                }
            });
            take_changes(&mut self.dom);
        }
        // No script listens.
        self.animator.take_events();
        self.animator.take_notes();
    }

    /// The time of the page at which a style changes again.
    pub fn next(&self) -> Option<f64> {
        self.animator.next_change()
    }

    /// The style of a node of the tree of the file. A text node has the style of its parent.
    fn style(&self, index: u32) -> Option<&Rc<ComputedStyle>> {
        self.hidden.style(&self.dom, *self.nodes.get(index as usize)?)
    }

    /// The memory of the lists and of the texts in the styles in bytes. The properties of a document have copies of them.
    /// `kept`: the document keeps the styles and the rule set too. The counter of the file has the bytes of all its styles.
    pub fn bytes(&self, kept: bool) -> usize {
        let structures = self.written.iter().flatten().count() * meter::STYLE;
        let properties = self.count.bytes().saturating_sub(structures);
        if !kept {
            return properties;
        }
        properties + self.count.bytes() + self.rule_bytes
    }

    /// Gives the nodes of a document the properties of their styles. Returns the steps of the nodes that changed.
    fn write(&mut self, document: &mut Document) -> u64 {
        // The first call writes each node.
        let first = std::mem::take(&mut self.first);
        let mut changed = vec![false; self.nodes.len()];
        let mut steps = 0;
        for (i, node) in document.tree.nodes.iter_mut().enumerate() {
            let Some(el) = self.dom.element(self.nodes[i]) else { continue };
            let style = self.style(i as u32).cloned();
            changed[i] = style.as_ref().map(Rc::as_ptr) != self.written[i].as_ref().map(Rc::as_ptr);
            // The properties are the differences from the parent.
            if first || changed[i] || changed.get(self.parents[i] as usize) == Some(&true) {
                node.spec = spec_of(&self.dom, &self.hidden, self.nodes[i], el, false);
                steps += STEPS_PER_STYLE + u64::from(document.costs[i]);
            }
            self.written[i] = style;
        }
        // `display: none` has no effect on the root of an image. Its background covers the full image.
        document.tree.nodes[0].spec.hidden = None;
        document.tree.nodes[0].spec.outline = None;
        document.background = self.style(0).map_or(Color::TRANSPARENT, |s| s.background_color.resolve(s.color));
        steps
    }
}

/// Gives the nodes of a file their properties after the parse. `work` is the number of steps that the matcher can use.
pub(super) fn apply(document: &mut Document, work: &mut u64) {
    match Css::read(&document.tree, document.natural()) {
        None => apply_attributes(&mut document.tree),
        Some(css) => {
            css.style(document, css.device, None, work);
            document.css = Sheet(Some(Rc::new(css)));
        }
    }
}

/// The memory of the parsed style sheets of a file in bytes.
pub(super) fn sheet_bytes(document: &Document) -> usize {
    document.css.0.as_ref().map_or(0, |css| css.bytes())
}

/// The memory of the nodes of a document in bytes.
pub(super) fn document_bytes(document: &Document) -> usize {
    document.tree.nodes.iter().map(|n| bytes_of(n) + n.children.len() * 4 + 16).sum()
}

/// The memory of the styles of a file with animations in bytes, for `count` nodes.
pub(super) const fn styler_bytes(count: usize) -> usize {
    400 * 1024 + count * (meter::STYLE + 256)
}

/// The style sheets of a document. Two copies of a document have the same sheets.
#[derive(Clone, Default)]
pub(super) struct Sheet(pub Option<Rc<Css>>);

impl PartialEq for Sheet {
    fn eq(&self, other: &Sheet) -> bool {
        self.0.as_ref().map(Rc::as_ptr) == other.0.as_ref().map(Rc::as_ptr)
    }
}

impl std::fmt::Debug for Sheet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Sheet({})", self.0.is_some())
    }
}
