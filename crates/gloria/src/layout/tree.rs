//! The box tree: the boxes that the elements and the text nodes of the DOM tree make.

use crate::dom::{Dom, DomTree, ElementState, NodeId, NodeKind, Pseudo};
use crate::paint::ImageId;
use crate::style::*;
use std::rc::Rc;

/// A decoded image that a box shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageInfo {
    pub id: ImageId,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Replaced {
    /// An image. Without a decoded image, the box shows the `alt` text.
    Image(Option<ImageInfo>),
    Check {
        radio: bool,
        checked: bool,
    },
    /// An element without content in this round (`canvas`, `video`, `iframe`). The size is the intrinsic size.
    Empty(f32, f32),
}

/// A form control that is a block container with a special size.
#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    /// A one-line text field. `cols` is the width in characters.
    TextInput {
        cols: u32,
    },
    TextArea {
        cols: u32,
        rows: u32,
    },
    /// A drop-down list (`rows` is 1) or a list box. `options` has the labels of all options: the widest one gives
    /// the width.
    Select {
        options: Vec<String>,
        rows: u32,
    },
    Button,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Marker {
    Bullet(ListStyleType),
    Text(String),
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
}

#[derive(Clone, Debug)]
pub struct LayoutBox {
    pub style: Rc<ComputedStyle>,
    pub node: Option<NodeId>,
    pub kind: BoxKind,
    pub children: Vec<LayoutBox>,
    pub control: Option<Control>,
    /// `colspan` and `rowspan` of a table cell; the `span` of a column.
    pub span: (u32, u32),
}

impl LayoutBox {
    pub fn new(style: Rc<ComputedStyle>, node: Option<NodeId>, kind: BoxKind) -> LayoutBox {
        LayoutBox { style, node, kind, children: Vec::new(), control: None, span: (1, 1) }
    }

    fn anonymous(parent: &ComputedStyle, display: Display, kind: BoxKind) -> LayoutBox {
        LayoutBox::new(Rc::new(ComputedStyle::anonymous(parent, display)), None, kind)
    }

    /// True for a box that takes part in an inline formatting context.
    pub fn is_inline_level(&self) -> bool {
        match self.kind {
            BoxKind::Text(_) | BoxKind::Br | BoxKind::Inline => true,
            BoxKind::Marker(_) => false,
            _ => matches!(
                self.style.display,
                Display::Inline | Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::InlineTable
            ),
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

    fn is_collapsible_space(&self) -> bool {
        match &self.kind {
            BoxKind::Text(t) => {
                !matches!(self.style.white_space, WhiteSpace::Pre | WhiteSpace::PreWrap)
                    && t.chars().all(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C'))
            }
            _ => false,
        }
    }
}

/// What the tree builder asks the page.
pub trait Resources {
    /// The decoded image for the `src` of an element, if it is loaded.
    fn image(&self, src: &str) -> Option<ImageInfo>;
}

pub struct NoResources;

impl Resources for NoResources {
    fn image(&self, _src: &str) -> Option<ImageInfo> {
        None
    }
}

/// Builds the box tree of the document. Returns `None` if the root element makes no box.
pub fn build(dom: &Dom, resources: &dyn Resources) -> Option<LayoutBox> {
    let root = dom.root_element()?;
    let builder = Builder { dom, resources };
    let mut boxes = builder.element(root);
    if boxes.is_empty() {
        return None;
    }
    Some(boxes.remove(0))
}

struct Builder<'a> {
    dom: &'a Dom,
    resources: &'a dyn Resources,
}

fn transform_text(text: &str, transform: TextTransform) -> String {
    match transform {
        TextTransform::None => text.to_string(),
        TextTransform::Uppercase => text.to_uppercase(),
        TextTransform::Lowercase => text.to_lowercase(),
        TextTransform::Capitalize => {
            let mut out = String::with_capacity(text.len());
            let mut start = true;
            for c in text.chars() {
                if start && c.is_alphabetic() {
                    out.extend(c.to_uppercase());
                } else {
                    out.push(c);
                }
                start = !(c.is_alphanumeric() || c == '\'');
            }
            out
        }
    }
}

fn kind_for(display: Display) -> BoxKind {
    match display {
        Display::Inline => BoxKind::Inline,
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

fn roman(mut n: u32, upper: bool) -> String {
    const TABLE: [(u32, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut out = String::new();
    for (value, text) in TABLE {
        while n >= value {
            out.push_str(text);
            n -= value;
        }
    }
    if upper {
        out.to_uppercase()
    } else {
        out
    }
}

fn alpha(mut n: u32, upper: bool) -> String {
    let mut out = Vec::new();
    while n > 0 {
        n -= 1;
        out.push((if upper { b'A' } else { b'a' } + (n % 26) as u8) as char);
        n /= 26;
    }
    out.iter().rev().collect()
}

fn cjk(n: u32) -> String {
    const DIGITS: [char; 10] = ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
    n.to_string().chars().map(|c| DIGITS[c.to_digit(10).unwrap_or(0) as usize]).collect()
}

/// The text of the marker of a list item.
pub fn marker_text(ty: ListStyleType, n: i32) -> Marker {
    let positive = n.max(1) as u32;
    let text = match ty {
        ListStyleType::Disc | ListStyleType::Circle | ListStyleType::Square => return Marker::Bullet(ty),
        ListStyleType::None => String::new(),
        ListStyleType::Decimal => format!("{n}."),
        ListStyleType::DecimalLeadingZero => format!("{n:02}."),
        ListStyleType::LowerAlpha => format!("{}.", alpha(positive, false)),
        ListStyleType::UpperAlpha => format!("{}.", alpha(positive, true)),
        ListStyleType::LowerRoman => format!("{}.", roman(positive, false)),
        ListStyleType::UpperRoman => format!("{}.", roman(positive, true)),
        ListStyleType::CjkDecimal => format!("{}、", cjk(positive)),
    };
    Marker::Text(text)
}

impl Builder<'_> {
    fn attr_u32(&self, node: NodeId, name: &str, default: u32) -> u32 {
        self.dom.attr(node, name).and_then(|v| v.trim().parse::<u32>().ok()).filter(|v| *v > 0).unwrap_or(default)
    }

    /// The number of a list item: its position in the list, or its `value` attribute.
    fn list_ordinal(&self, node: NodeId) -> i32 {
        let dom = self.dom;
        let parent = dom.parent(node);
        let start = parent
            .filter(|p| dom.is_html(*p, "ol"))
            .and_then(|p| dom.attr(p, "start"))
            .and_then(|v| v.trim().parse::<i32>().ok())
            .unwrap_or(1);
        let mut n = start;
        let Some(parent) = parent else { return n };
        for c in dom.children(parent) {
            if !dom.is_html(c, "li") || dom.style(c).is_none_or(|s| s.display == Display::None) {
                continue;
            }
            if let Some(v) = dom.attr(c, "value").and_then(|v| v.trim().parse::<i32>().ok()) {
                n = v;
            }
            if c == node {
                return n;
            }
            n += 1;
        }
        n
    }

    fn text_box(&self, style: &Rc<ComputedStyle>, node: Option<NodeId>, text: &str) -> LayoutBox {
        // A text box has the inherited properties of its parent and no box properties.
        let s = Rc::new(ComputedStyle::anonymous(style, Display::Inline));
        LayoutBox::new(s, node, BoxKind::Text(transform_text(text, style.text_transform)))
    }

    /// The boxes of one element. An element makes zero boxes, one box, or (for an inline box with block children) more.
    fn element(&self, node: NodeId) -> Vec<LayoutBox> {
        let dom = self.dom;
        let Some(style) = dom.style(node).cloned() else { return Vec::new() };
        if style.display == Display::None {
            return Vec::new();
        }
        let html = dom.element(node).is_some_and(|e| e.name.ns == html5ever::ns!(html));
        let name = dom.local_name(node).map(|n| n.to_string()).unwrap_or_default();
        if html {
            if let Some(b) = self.special(node, &name, &style) {
                return vec![b];
            }
        }
        if style.display == Display::Contents {
            return self.children(node, &style);
        }
        let mut b = LayoutBox::new(style.clone(), Some(node), kind_for(style.display));
        if html && name == "button" {
            b.control = Some(Control::Button);
        }
        if b.kind == BoxKind::Cell {
            b.span = (self.attr_u32(node, "colspan", 1).min(1000), self.attr_u32(node, "rowspan", 1).min(65534));
        }
        if matches!(b.kind, BoxKind::Column | BoxKind::ColumnGroup) {
            b.span = (self.attr_u32(node, "span", 1).min(1000), 1);
        }
        let mut children = self.children(node, &style);
        if style.display == Display::ListItem && style.list_style_type != ListStyleType::None {
            let marker = marker_text(style.list_style_type, self.list_ordinal(node));
            match style.list_style_position {
                ListStylePosition::Outside => {
                    let m = LayoutBox::anonymous(&style, Display::Block, BoxKind::Marker(marker));
                    children.insert(0, m);
                }
                ListStylePosition::Inside => {
                    let text = match marker {
                        Marker::Bullet(ListStyleType::Circle) => "\u{25E6} ".to_string(),
                        Marker::Bullet(ListStyleType::Square) => "\u{25AA} ".to_string(),
                        Marker::Bullet(_) => "\u{2022} ".to_string(),
                        Marker::Text(t) => format!("{t} "),
                    };
                    children.insert(0, self.text_box(&style, None, &text));
                }
            }
        }
        if b.kind == BoxKind::Inline {
            return self.split_inline(b, children);
        }
        b.children = self.fix_children(&b, children);
        vec![b]
    }

    /// An inline box with a block-level child is split around the child (CSS 2.2 section 9.2.1.1).
    fn split_inline(&self, mut b: LayoutBox, children: Vec<LayoutBox>) -> Vec<LayoutBox> {
        let is_block = |c: &LayoutBox| !c.is_inline_level() && !c.is_out_of_flow() && !c.is_floating();
        if !children.iter().any(is_block) {
            b.children = children;
            return vec![b];
        }
        let mut out = Vec::new();
        let mut run: Vec<LayoutBox> = Vec::new();
        let flush = |run: &mut Vec<LayoutBox>, out: &mut Vec<LayoutBox>| {
            if !run.is_empty() {
                let mut part = LayoutBox::new(b.style.clone(), b.node, BoxKind::Inline);
                part.children = std::mem::take(run);
                out.push(part);
            }
        };
        for c in children {
            if is_block(&c) {
                flush(&mut run, &mut out);
                out.push(c);
            } else {
                run.push(c);
            }
        }
        flush(&mut run, &mut out);
        out
    }

    /// The boxes of the children of an element, with the boxes of `::before` and `::after`.
    fn children(&self, node: NodeId, style: &Rc<ComputedStyle>) -> Vec<LayoutBox> {
        let dom = self.dom;
        let mut out = Vec::new();
        let pseudo = |p: Pseudo, out: &mut Vec<LayoutBox>| {
            if let Some(ps) = dom.pseudo_style(node, p) {
                if let Content::Text(text) = &ps.content {
                    let mut b = LayoutBox::new(ps.clone(), None, kind_for(ps.display));
                    b.children.push(self.text_box(ps, None, text));
                    out.push(b);
                }
            }
        };
        pseudo(Pseudo::Before, &mut out);
        for c in dom.children(node) {
            match dom.kind(c) {
                NodeKind::Element => out.extend(self.element(c)),
                NodeKind::Text => {
                    let text = dom.text(c).unwrap_or("");
                    if !text.is_empty() {
                        out.push(self.text_box(style, Some(c), text));
                    }
                }
                _ => {}
            }
        }
        pseudo(Pseudo::After, &mut out);
        out
    }

    /// The elements of HTML that do not make boxes from their children: replaced elements and form controls.
    fn special(&self, node: NodeId, name: &str, style: &Rc<ComputedStyle>) -> Option<LayoutBox> {
        let dom = self.dom;
        let replaced = |r: Replaced| Some(LayoutBox::new(style.clone(), Some(node), BoxKind::Replaced(r)));
        let block_with_text = |text: &str, control: Control, text_style: &Rc<ComputedStyle>| {
            let mut b = LayoutBox::new(style.clone(), Some(node), BoxKind::Block);
            b.control = Some(control);
            if !text.is_empty() {
                b.children.push(self.text_box(text_style, None, text));
            }
            Some(b)
        };
        match name {
            "br" => Some(LayoutBox::new(style.clone(), Some(node), BoxKind::Br)),
            "wbr" => Some(self.text_box(style, Some(node), "\u{200B}")),
            "img" => {
                let info = dom.attr(node, "src").and_then(|src| self.resources.image(src));
                if info.is_none() {
                    // Without an image, the element is an inline box with the `alt` text, unless it has a size.
                    let alt = dom.attr(node, "alt").unwrap_or("");
                    if style.width.is_auto() && style.height.is_auto() {
                        let mut b = LayoutBox::new(style.clone(), Some(node), BoxKind::Inline);
                        if style.display != Display::Inline {
                            b.kind = BoxKind::Block;
                        }
                        if !alt.is_empty() {
                            b.children.push(self.text_box(style, None, alt));
                        }
                        return Some(b);
                    }
                }
                replaced(Replaced::Image(info))
            }
            "canvas" | "video" | "iframe" | "embed" | "object" | "svg" | "audio" => {
                let dim = |attr: &str, default: f32| {
                    dom.attr(node, attr).and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok()).unwrap_or(default)
                };
                if name == "audio" && !dom.has_attr(node, "controls") {
                    return Some(LayoutBox::new(style.clone(), Some(node), BoxKind::Replaced(Replaced::Empty(0.0, 0.0))));
                }
                replaced(Replaced::Empty(dim("width", 300.0), dim("height", 150.0)))
            }
            "input" => {
                let ty = dom.attr(node, "type").unwrap_or("text").to_ascii_lowercase();
                let value = dom.control_value(node);
                let value = value.as_str();
                match ty.as_str() {
                    "hidden" => None,
                    "checkbox" | "radio" => replaced(Replaced::Check {
                        radio: ty == "radio",
                        checked: dom.state(node).contains(ElementState::CHECKED),
                    }),
                    "submit" | "button" | "reset" => {
                        let label = match (value, ty.as_str()) {
                            ("", "submit") => "Submit",
                            ("", "reset") => "Reset",
                            (v, _) => v,
                        };
                        block_with_text(label, Control::Button, style)
                    }
                    "image" => {
                        let info = dom.attr(node, "src").and_then(|src| self.resources.image(src));
                        replaced(Replaced::Image(info))
                    }
                    "file" => block_with_text("Choose File", Control::Button, style),
                    "range" => replaced(Replaced::Empty(129.0, 16.0)),
                    "color" => replaced(Replaced::Empty(44.0, 23.0)),
                    _ => {
                        // The page paints the text of a text control (`crate::input::text`). The text child gives
                        // the box its baseline: a zero-width space does this for an empty value.
                        let cols = self.attr_u32(node, "size", 20);
                        let value = dom.control_value(node);
                        let shown = if !value.is_empty() { value.as_str() } else { dom.attr(node, "placeholder").unwrap_or("") };
                        let shown = if ty == "password" && !value.is_empty() {
                            shown.chars().map(|_| '\u{2022}').collect()
                        } else if shown.is_empty() {
                            "\u{200B}".to_string()
                        } else {
                            shown.to_string()
                        };
                        block_with_text(&shown, Control::TextInput { cols }, style)
                    }
                }
            }
            "textarea" => {
                // The page paints the text. The box has the height of its rows and the baseline of its first line:
                // a zero-width space gives it that line.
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
                        None => dom.text_content(n).split_whitespace().collect::<Vec<_>>().join(" "),
                    })
                    .collect();
                let size = self.attr_u32(node, "size", 0);
                if dom.has_attr(node, "multiple") || size > 1 {
                    // A list box: the options are its children. It shows `size` rows.
                    let rows = if size > 1 { size } else { 4 };
                    let mut b = LayoutBox::new(style.clone(), Some(node), BoxKind::Block);
                    b.control = Some(Control::Select { options, rows });
                    b.children = self.children(node, style);
                    return Some(b);
                }
                let shown = dom.selected_index(node).and_then(|i| options.get(i).cloned()).unwrap_or_default();
                block_with_text(&shown, Control::Select { options, rows: 1 }, style)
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
                        let mut anon = LayoutBox::anonymous(style, Display::Block, BoxKind::Block);
                        anon.children = std::mem::take(run);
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
                let mut anon = LayoutBox::anonymous(style, display, kind.clone());
                let kids = std::mem::take(run);
                anon.children = self.fix_children(&anon, kids);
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
                let mut table = LayoutBox::anonymous(style, Display::Table, BoxKind::Table);
                let kids = std::mem::take(run);
                table.children = self.fix_children(&table, kids);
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
                let mut anon = LayoutBox::anonymous(style, Display::Block, BoxKind::Block);
                anon.children = std::mem::take(run);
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
