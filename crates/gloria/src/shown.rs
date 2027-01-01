//! The content of a page as simple HTML, for a program that reads: `Page::shown_html`.
//!
//! The walk follows the flat tree with the styles of the last layout. So the text has what the scripts of the page made,
//! and it has no text that the page does not show. The result has a small set of elements and attributes, and no
//! script, no style, and no value of a control. `docs/browser-design.md`, section 12, "The shown HTML", has the rules.

use crate::dom::{Dom, DomTree, NodeId, NodeKind};
use crate::html::escape;
use crate::navigate::resolve;
use crate::net::url::Url;
use crate::page::Page;
use crate::style::{Display, Visibility, WhiteSpaceCollapse};
use std::collections::{HashMap, HashSet};

/// The result of `Page::shown_html`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShownHtml {
    pub html: String,
    /// False if the page has more content than the limit, or if the page does not show its document (the layout limit).
    pub complete: bool,
}

/// The elements that the result has under their names.
const KEPT: &[&str] = &[
    "a", "article", "aside", "blockquote", "button", "caption", "dd", "dialog", "dl", "dt", "figcaption", "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header", "li", "main", "menu", "nav",
    "ol", "p", "pre", "section", "summary", "table", "tbody", "td", "tfoot", "th", "thead", "tr", "ul",
];
/// The elements whose content is not text of the page.
const SKIPPED: &[&str] = &[
    "audio", "canvas", "datalist", "embed", "iframe", "math", "meter", "noembed", "noframes", "noscript", "object", "progress", "script", "style", "svg", "template", "title", "video",
];
const HEADINGS: [&str; 6] = ["h1", "h2", "h3", "h4", "h5", "h6"];
/// The largest length of the name of a control, in characters.
const MAX_NAME: usize = 200;

enum Work {
    Node(NodeId),
    /// The end tag of an element.
    Close(&'static str),
}

struct Writer<'a> {
    dom: &'a Dom,
    base: &'a str,
    out: String,
    /// The number of `pre` elements around the next node.
    pre: usize,
    /// The labels with a `for` attribute, and the labels that gave a name to a control.
    labels: HashMap<&'a str, NodeId>,
    used: HashSet<NodeId>,
}

fn is_block(display: Display) -> bool {
    use Display::*;
    matches!(display, Block | Flex | Grid | ListItem | FlowRoot | Table | TableCaption | TableRow | BlockRuby)
}

/// The text with one space for each white space, without a space at its ends, and cut at `MAX_NAME`.
fn one_line(text: &str) -> String {
    let mut out = String::new();
    for (n, word) in text.split_ascii_whitespace().enumerate() {
        if out.len() > MAX_NAME * 4 {
            break;
        }
        if n > 0 {
            out.push(' ');
        }
        out.push_str(word);
    }
    match out.char_indices().nth(MAX_NAME) {
        Some((at, _)) => out[..at].to_string(),
        None => out,
    }
}

impl<'a> Writer<'a> {
    fn attr(&mut self, name: &str, value: &str) {
        self.out.push(' ');
        self.out.push_str(name);
        self.out.push_str("=\"");
        escape(value, true, &mut self.out);
        self.out.push('"');
    }

    fn text(&mut self, n: NodeId) {
        let Some((text, style)) = self.dom.text(n).zip(self.dom.flat_parent_element(n).and_then(|p| self.dom.style(p))) else { return };
        if style.visibility != Visibility::Visible {
            return;
        }
        // The marks of `-webkit-text-security` are the text that the user sees.
        if let Some(mark) = style.inherited.text.security.mark() {
            if style.keeps_spaces() || !text.trim_ascii().is_empty() {
                self.out.extend(std::iter::repeat_n(mark, text.chars().count()));
            }
            return;
        }
        // A line break that the page keeps is a `br` element where no `pre` element is around it.
        if self.pre == 0 && style.white_space_collapse != WhiteSpaceCollapse::Collapse {
            for (i, line) in text.split('\n').enumerate() {
                if i > 0 {
                    self.out.push_str("<br>");
                }
                escape(line, false, &mut self.out);
            }
        } else {
            escape(text, false, &mut self.out);
        }
    }

    /// The name of a control: `aria-label`, its label, `title`, its placeholder, its `name`.
    fn name(&mut self, n: NodeId) -> String {
        let dom = self.dom;
        let of = |name: &str| dom.attr(n, name).map(one_line).filter(|t| !t.is_empty());
        if let Some(name) = of("aria-label") {
            return name;
        }
        let around = || std::iter::successors(dom.flat_parent_element(n), |p| dom.flat_parent_element(*p)).take(32).find(|p| dom.is_html(*p, "label"));
        let label = dom.attr(n, "id").and_then(|id| self.labels.get(id).copied()).or_else(around);
        // A label names one control, so the function reads the text of each label one time.
        if let Some(label) = label.filter(|l| self.used.insert(*l)) {
            let text = one_line(&dom.text_content(label));
            if !text.is_empty() {
                return text;
            }
        }
        of("title").or_else(|| of("placeholder")).or_else(|| of("name")).unwrap_or_default()
    }

    /// Writes an `input`, a `select`, or a `textarea` element.
    fn control(&mut self, n: NodeId) {
        let dom = self.dom;
        if let Some(label) = crate::layout::tree::button_label(dom, n) {
            self.out.push_str("<button>");
            escape(&one_line(&label), false, &mut self.out);
            self.out.push_str("</button>");
            return;
        }
        let tag = ["textarea", "select"].into_iter().find(|t| dom.is_html(n, t)).unwrap_or("input");
        let name = self.name(n);
        self.out.push('<');
        self.out.push_str(tag);
        if tag == "input" {
            self.attr("type", &one_line(&dom.attr(n, "type").unwrap_or("text").to_ascii_lowercase()));
        }
        self.attr("aria-label", &name);
        self.out.push('>');
        if tag != "input" {
            self.out.push_str("</");
            self.out.push_str(tag);
            self.out.push('>');
        }
    }

    /// The absolute URL of a link. A URL that runs a script gives none.
    fn link(&self, n: NodeId) -> Option<String> {
        let url = Url::parse(&resolve(self.base, self.dom.attr(n, "href")?), None).ok()?.serialize(false);
        (!url.starts_with("javascript:")).then_some(url)
    }

    fn element(&mut self, n: NodeId, work: &mut Vec<Work>) {
        let dom = self.dom;
        let Some((e, style)) = dom.element(n).zip(dom.style(n)) else { return };
        let html = e.name.ns == html5ever::ns!(html);
        let local: &str = &e.name.local;
        if style.display == Display::None || SKIPPED.contains(&local) {
            return;
        }
        let visible = style.visibility == Visibility::Visible;
        if html && matches!(local, "input" | "select" | "textarea") {
            if visible {
                self.control(n);
            }
            return;
        }
        if html && matches!(local, "br" | "hr") {
            self.out.push_str(if local == "br" { "<br>" } else { "<hr>" });
            return;
        }
        if html && local == "img" {
            if let Some(alt) = dom.attr(n, "alt").map(str::trim_ascii).filter(|a| visible && !a.is_empty()) {
                self.out.push_str("<img");
                self.attr("alt", alt);
                self.out.push('>');
            }
            return;
        }
        if style.skips_content(style.display.is_inline_box()) {
            return;
        }
        let role = e.attr("role").map(one_line).filter(|r| !r.is_empty());
        let link = (html && local == "a").then(|| self.link(n)).flatten();
        let level = || e.attr("aria-level").and_then(|l| l.trim_ascii().parse::<usize>().ok()).unwrap_or(2).clamp(1, 6);
        let tag = match role.as_deref() {
            Some("heading") if !HEADINGS.contains(&local) => Some(HEADINGS[level() - 1]),
            Some("button") if local != "button" => Some("button"),
            _ => match KEPT.iter().find(|k| html && **k == local) {
                // A link without a place to go is text.
                Some(&"a") if link.is_none() => None,
                Some(k) => Some(*k),
                None => is_block(style.display).then_some("div"),
            },
        };
        if let Some(tag) = tag {
            self.out.push('<');
            self.out.push_str(tag);
            if let Some(url) = link.filter(|_| tag == "a") {
                self.attr("href", &url);
            }
            if let Some(role) = role.filter(|r| !matches!(&**r, "heading" | "button")) {
                self.attr("role", &role);
            }
            // A button that shows only an icon has its name in an attribute.
            if matches!(tag, "a" | "button") {
                if let Some(name) = e.attr("aria-label").or(e.attr("title")).map(one_line).filter(|t| !t.is_empty()) {
                    self.attr("aria-label", &name);
                }
            }
            self.out.push('>');
            self.pre += usize::from(tag == "pre");
            work.push(Work::Close(tag));
        }
        let at = work.len();
        if html && local == "details" && !dom.has_attr(n, "open") {
            work.extend(dom.children(n).find(|c| dom.is_html(*c, "summary")).map(Work::Node));
        } else {
            work.extend(dom.flat_children(n).map(Work::Node));
        }
        work[at..].reverse();
    }
}

impl Page {
    /// The content that the document of the page shows, as simple HTML for a program that reads: text, headings, lists,
    /// tables, links with absolute URLs, and the names of the buttons and of the input fields. Call it after `pump`.
    ///
    /// The walk ends after about `limit` bytes: then `complete` is false, and each element has its end tag. The result
    /// has no content of a frame. It is text of the page: a page can write anything in it.
    pub fn shown_html(&self, limit: usize) -> ShownHtml {
        if self.c.layout_refused {
            return ShownHtml::default();
        }
        let dom: &Dom = &self.dom;
        let mut labels = HashMap::new();
        for label in dom.composed_elements(dom.document(), |e| e.is_html("label")) {
            if let Some(id) = dom.attr(label, "for") {
                labels.entry(id).or_insert(label);
            }
        }
        let mut w = Writer { dom, base: &self.c.base_url, out: String::new(), pre: 0, labels, used: HashSet::new() };
        let mut work: Vec<Work> = dom.children(dom.document()).map(Work::Node).collect();
        work.reverse();
        let mut complete = true;
        while let Some(item) = work.pop() {
            match item {
                Work::Close(tag) => {
                    w.pre -= usize::from(tag == "pre");
                    w.out.push_str("</");
                    w.out.push_str(tag);
                    w.out.push('>');
                }
                Work::Node(_) if w.out.len() >= limit => complete = false,
                Work::Node(n) => match dom.kind(n) {
                    NodeKind::Text => w.text(n),
                    NodeKind::Element => w.element(n, &mut work),
                    _ => {}
                },
            }
        }
        ShownHtml { html: w.out, complete }
    }
}
