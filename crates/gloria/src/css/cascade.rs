//! The cascade: from the style sheets and the DOM tree to one `ComputedStyle` for each element.

use super::properties::{parse_property_text, Decl, Declaration, PValue, Prop, Sv};
use super::select::{Impl, Matcher};
use super::sheet::{parse_declaration, parse_style_attribute, Device, Keyframes, Stylesheet};
use super::values::Ctx;
use crate::animate::{Animator, KeyframeSource};
use crate::dom::{Dom, DomTree, NodeId, NodeKind, Pseudo, QuirksMode};
use crate::style::*;
use selectors::parser::Selector;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    UserAgent,
    Author,
}

struct ActiveRule<'a> {
    selector: &'a Selector<Impl>,
    specificity: u32,
    order: u32,
    origin: Origin,
    declarations: &'a Rc<Vec<Declaration>>,
}

/// The style sheets of a page, in cascade order.
pub struct Stylist {
    pub sheets: Vec<(Origin, Rc<Stylesheet>)>,
    pub device: Device,
}

/// The cascade levels, from low to high.
const UA: u8 = 0;
const HINT: u8 = 1;
const AUTHOR: u8 = 2;
const ATTR: u8 = 3;
const AUTHOR_IMPORTANT: u8 = 4;
const ATTR_IMPORTANT: u8 = 5;
const UA_IMPORTANT: u8 = 6;

impl Stylist {
    pub fn new(device: Device) -> Stylist {
        Stylist {
            sheets: Vec::new(),
            device,
        }
    }

    pub fn add(&mut self, origin: Origin, sheet: Rc<Stylesheet>) {
        self.sheets.push((origin, sheet));
    }

    fn active_rules(&self) -> Vec<ActiveRule<'_>> {
        let mut out = Vec::new();
        let mut order = 0;
        for (origin, sheet) in &self.sheets {
            for rule in &sheet.rules {
                order += 1;
                if !rule.media.iter().all(|m| m.matches(&self.device)) {
                    continue;
                }
                for selector in rule.selectors.slice() {
                    out.push(ActiveRule {
                        selector,
                        specificity: selector.specificity(),
                        order,
                        origin: *origin,
                        declarations: &rule.declarations,
                    });
                }
            }
        }
        out
    }

    /// Computes the style of each element of the document and puts it into the style slot.
    pub fn style_document(&self, dom: &mut Dom) {
        self.style_document_animated(dom, None);
    }

    /// The `@keyframes` rules whose media queries match. The last rule with a name wins.
    fn active_keyframes(&self) -> HashMap<&str, &Keyframes> {
        let mut out = HashMap::new();
        for (_, sheet) in &self.sheets {
            for k in &sheet.keyframes {
                if k.media.iter().all(|m| m.matches(&self.device)) {
                    out.insert(k.name.as_str(), &**k);
                }
            }
        }
        out
    }

    /// Computes the style of each element, as `style_document` does. For an element with a transition or an
    /// animation, `animator` gets the style of the cascade and gives the style with the effects: that style goes
    /// into the style slot, and the children inherit from it.
    pub(crate) fn style_document_animated(&self, dom: &mut Dom, mut animator: Option<&mut Animator>) {
        let rules = self.active_rules();
        if let Some(a) = animator.as_deref_mut() {
            a.begin_pass();
        }
        let mut cx = Cx {
            animator,
            keyframes: self.active_keyframes(),
            rules,
            matcher: Matcher::new(),
            ctx: Ctx {
                em: 16.0,
                rem: 16.0,
                vw: self.device.width,
                vh: self.device.height,
            },
            initial: ComputedStyle::initial(),
            quirks: dom.quirks_mode() == QuirksMode::Quirks,
            has_pseudo: [false; Pseudo::COUNT],
        };
        for rule in &cx.rules {
            if let Some(slot) = rule.selector.pseudo_element().and_then(|p| super::select::pseudo_slot(*p)) {
                cx.has_pseudo[slot as usize] = true;
            }
        }
        let Some(root) = dom.root_element() else {
            return;
        };
        let initial = Rc::new(ComputedStyle::initial());
        cx.style_element(dom, root, &initial, None);
        if let Some(a) = cx.animator {
            a.end_pass();
        }
    }
}

struct Cx<'a> {
    /// The transitions and the animations of the document, if the caller has them.
    animator: Option<&'a mut Animator>,
    keyframes: HashMap<&'a str, &'a Keyframes>,
    rules: Vec<ActiveRule<'a>>,
    matcher: Matcher,
    ctx: Ctx,
    initial: ComputedStyle,
    quirks: bool,
    /// True for each pseudo-element that a selector of an active rule has.
    has_pseudo: [bool; Pseudo::COUNT],
}

impl Cx<'_> {
    fn style_element(
        &mut self,
        dom: &mut Dom,
        node: NodeId,
        parent: &Rc<ComputedStyle>,
        parent_display: Option<Display>,
    ) {
        let is_root = parent_display.is_none();
        let decls = self.collect(dom, node, None);
        let mut style = self.compute(&decls, parent, is_root);
        if is_root {
            self.ctx.rem = style.font_size;
        }
        fix_display(&mut style, is_root, parent_display);
        // ==== The hook of the transitions and the animations ====
        // `style` is the result of the cascade. The style slot holds the style of the last pass, with its effects.
        if let Some(animator) = self.animator.take() {
            // An element without a box has no effects: the animator drops them at the end of the pass.
            if style.display != Display::None && (style.has_effects() || animator.has(node)) {
                style = animator.restyle(node, style, dom.style(node), parent, &*self);
            }
            self.animator = Some(animator);
            if is_root {
                self.ctx.rem = style.font_size;
            }
        }
        let style = Rc::new(style);
        dom.set_style(node, Some(style.clone()));

        let text_control = dom.is_html(node, "input") || dom.is_html(node, "textarea");
        let block_container = matches!(
            style.display,
            Display::Block | Display::ListItem | Display::InlineBlock | Display::FlowRoot | Display::TableCell | Display::TableCaption
        );
        let scrolls = style.clips_overflow() || is_root || dom.is_html(node, "body");
        for pseudo in [
            Pseudo::Before,
            Pseudo::After,
            Pseudo::Marker,
            Pseudo::Placeholder,
            Pseudo::Selection,
            Pseudo::FirstLetter,
            Pseudo::Scrollbar,
        ] {
            // Each pseudo-element has a style only on the boxes that use it.
            let wanted = self.has_pseudo[pseudo as usize]
                && match pseudo {
                    Pseudo::Before | Pseudo::After => style.display != Display::None,
                    Pseudo::Marker => style.display == Display::ListItem,
                    Pseudo::Placeholder | Pseudo::Selection => text_control,
                    Pseudo::FirstLetter => block_container,
                    Pseudo::Scrollbar => scrolls,
                };
            let mut slot = None;
            if wanted {
                let decls = self.collect(dom, node, Some(pseudo));
                if !decls.is_empty() {
                    let mut ps = self.compute(&decls, &style, false);
                    match pseudo {
                        Pseudo::Before | Pseudo::After => {
                            if matches!(ps.content, Content::Items(_)) && ps.display != Display::None {
                                fix_display(&mut ps, false, Some(style.display));
                                slot = Some(Rc::new(ps));
                            }
                        }
                        Pseudo::FirstLetter => {
                            // The box of the first letter is an inline box or a float.
                            ps.position = Position::Static;
                            if ps.float == Float::None {
                                ps.display = Display::Inline;
                            } else {
                                fix_display(&mut ps, false, Some(style.display));
                            }
                            slot = Some(Rc::new(ps));
                        }
                        _ => slot = Some(Rc::new(ps)),
                    }
                }
            }
            dom.set_pseudo_style(node, pseudo, slot);
        }

        if style.display == Display::None {
            // The descendants of a box without display have no style.
            for d in dom.descendants(node) {
                if dom.is_element(d) {
                    dom.set_style(d, None);
                }
            }
            return;
        }
        let children: Vec<NodeId> = dom
            .children(node)
            .filter(|c| dom.kind(*c) == NodeKind::Element)
            .collect();
        for c in children {
            self.style_element(dom, c, &style, Some(style.display));
        }
    }

    /// The declarations that apply to the element (or to its pseudo-element), in cascade order.
    fn collect(&mut self, dom: &Dom, node: NodeId, pseudo: Option<Pseudo>) -> Vec<Declaration> {
        // The key is (level, specificity, order).
        let mut matched: Vec<((u8, u32, u32), Declaration)> = Vec::new();
        for rule in &self.rules {
            if !self.matcher.matches(rule.selector, dom, node, pseudo) {
                continue;
            }
            for d in rule.declarations.iter() {
                let level = match (rule.origin, d.important) {
                    (Origin::UserAgent, false) => UA,
                    (Origin::UserAgent, true) => UA_IMPORTANT,
                    (Origin::Author, false) => AUTHOR,
                    (Origin::Author, true) => AUTHOR_IMPORTANT,
                };
                matched.push(((level, rule.specificity, rule.order), d.clone()));
            }
        }
        if pseudo.is_none() {
            for d in presentational_hints(dom, node) {
                matched.push(((HINT, 0, 0), d));
            }
            if let Some(text) = dom.attr(node, "style") {
                for d in parse_style_attribute(text, self.quirks) {
                    let level = if d.important { ATTR_IMPORTANT } else { ATTR };
                    matched.push(((level, 0, 0), d));
                }
            }
        }
        matched.sort_by_key(|(key, _)| *key);
        matched.into_iter().map(|(_, d)| d).collect()
    }

    fn compute(
        &self,
        decls: &[Declaration],
        parent: &ComputedStyle,
        is_root: bool,
    ) -> ComputedStyle {
        let mut style = ComputedStyle::inherit(parent);

        // Step 1: the custom properties.
        let mut declared: Vec<(&str, &str)> = Vec::new();
        for d in decls {
            if let Decl::Custom(name, value) = &d.decl {
                declared.retain(|(n, _)| n != name);
                declared.push((name, value));
            }
        }
        if !declared.is_empty() {
            let mut map: HashMap<String, String> = (*parent.custom).clone();
            let raw: HashMap<&str, &str> = declared.iter().copied().collect();
            for (name, _) in &declared {
                let mut visiting = Vec::new();
                match resolve_custom(name, &raw, &parent.custom, &mut visiting) {
                    Some(v) => map.insert(name.to_string(), v),
                    None => map.remove(*name),
                };
            }
            style.custom = Rc::new(map);
        }

        self.apply_declarations(&mut style, decls, parent, is_root);

        // Step 5: the values that depend on other properties.
        let own = style.text_decoration_line;
        let propagates = !(style.is_floating()
            || style.is_out_of_flow()
            || matches!(
                style.display,
                Display::InlineBlock | Display::InlineTable | Display::InlineFlex | Display::InlineGrid
            ));
        if own.0 != 0 {
            style.decor_color = style.text_decoration_color.resolve(style.color);
            style.decor_lines =
                DecorLines(own.0 | if propagates { parent.decor_lines.0 } else { 0 });
        } else if !propagates {
            style.decor_lines = DecorLines(0);
        }
        if style.is_out_of_flow() {
            style.float = Float::None;
        }
        style.opacity = style.opacity.clamp(0.0, 1.0);
        style
    }

    /// Applies the declarations that are not custom properties to a style, in order. `style` has its custom
    /// properties. Returns the longhands that the declarations set.
    fn apply_declarations(&self, style: &mut ComputedStyle, decls: &[Declaration], parent: &ComputedStyle, is_root: bool) -> Vec<Prop> {
        // Step 2: the declarations with `var()` become longhands.
        let mut longhands: Vec<(Prop, PValue)> = Vec::new();
        for d in decls {
            match &d.decl {
                Decl::Longhand(p, v) => longhands.push((*p, v.clone())),
                Decl::WithVar(name, text) => {
                    let mut out = Vec::new();
                    let ok = substitute(text, &|n| style.custom.get(n).cloned())
                        .is_some_and(|t| parse_property_text(name, &t, &mut out).is_ok());
                    if ok {
                        longhands.extend(out);
                    } else {
                        // The declaration is not valid at computed-value time: the properties behave as `unset`.
                        let props = super::properties::shorthand(name)
                            .unwrap_or_else(|| Prop::from_name(name).into_iter().collect());
                        longhands.extend(props.into_iter().map(|p| (p, PValue::Unset)));
                    }
                }
                Decl::Custom(..) => {}
            }
        }

        // Step 3: the font size and the font weight first. Other lengths in `em` need the font size.
        let mut ctx = self.ctx;
        ctx.em = parent.font_size;
        if is_root {
            ctx.rem = self.initial.font_size;
        }
        for (p, v) in &longhands {
            match (p, v) {
                (Prop::FontSize, PValue::Value(sv)) => {
                    style.font_size = font_size(sv, parent.font_size, &ctx)
                }
                (Prop::FontWeight, PValue::Value(Sv::Kw(k))) if k == "bolder" => {
                    style.font_weight = match parent.font_weight {
                        0..=349 => 400,
                        350..=549 => 700,
                        _ => 900,
                    }
                }
                (Prop::FontWeight, PValue::Value(Sv::Kw(k))) if k == "lighter" => {
                    style.font_weight = match parent.font_weight {
                        0..=549 => 100,
                        550..=749 => 400,
                        _ => 700,
                    }
                }
                (Prop::FontSize | Prop::FontWeight, v) => {
                    self.apply(style, *p, v, parent, &ctx)
                }
                _ => {}
            }
        }

        // Step 4: the other properties in cascade order.
        ctx.em = style.font_size;
        if is_root {
            ctx.rem = style.font_size;
        }
        for (p, v) in &longhands {
            if !matches!(p, Prop::FontSize | Prop::FontWeight) {
                self.apply(style, *p, v, parent, &ctx);
            }
        }
        longhands.into_iter().map(|(p, _)| p).collect()
    }

    fn apply(
        &self,
        style: &mut ComputedStyle,
        p: Prop,
        v: &PValue,
        parent: &ComputedStyle,
        ctx: &Ctx,
    ) {
        match v {
            PValue::Value(sv) => p.apply(style, sv, ctx),
            PValue::Inherit => p.copy(style, parent),
            PValue::Initial => p.copy(style, &self.initial),
            PValue::Unset => {
                if p.inherited() {
                    p.copy(style, parent)
                } else {
                    p.copy(style, &self.initial)
                }
            }
        }
    }
}

impl KeyframeSource for Cx<'_> {
    fn keyframes(&self, name: &str) -> Option<&Keyframes> {
        self.keyframes.get(name).copied()
    }

    fn keyframe_style(&self, decls: &[Declaration], base: &ComputedStyle, parent: &ComputedStyle) -> (ComputedStyle, Vec<Prop>) {
        let mut style = base.clone();
        let props = self.apply_declarations(&mut style, decls, parent, false);
        (style, props)
    }
}

fn font_size(sv: &Sv, parent: f32, ctx: &Ctx) -> f32 {
    match sv {
        Sv::Kw(k) => match k.as_str() {
            "xx-small" => 9.0,
            "x-small" => 10.0,
            "small" => 13.0,
            "medium" => 16.0,
            "large" => 18.0,
            "x-large" => 24.0,
            "xx-large" => 32.0,
            "xxx-large" => 48.0,
            "smaller" => parent / 1.2,
            "larger" => parent * 1.2,
            _ => parent,
        },
        Sv::Len(l) => l.to_px(ctx, parent).max(0.0),
        _ => parent,
    }
}

/// Changes `display` as CSS 2.2 section 9.7 and Flexbox section 4 require.
fn fix_display(style: &mut ComputedStyle, is_root: bool, parent_display: Option<Display>) {
    if style.display == Display::None {
        return;
    }
    let flex_item = matches!(
        parent_display,
        Some(Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid)
    );
    if is_root || style.is_out_of_flow() || style.float != Float::None || flex_item {
        style.was_inline =
            matches!(
                style.display,
                Display::Inline | Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::InlineTable
            );
        style.display = match style.display {
            Display::Inline | Display::InlineBlock | Display::Contents if is_root => Display::Block,
            Display::Inline | Display::InlineBlock => Display::Block,
            Display::InlineFlex => Display::Flex,
            Display::InlineGrid => Display::Grid,
            Display::InlineTable => Display::Table,
            Display::TableRowGroup
            | Display::TableHeaderGroup
            | Display::TableFooterGroup
            | Display::TableRow
            | Display::TableCell
            | Display::TableColumn
            | Display::TableColumnGroup
            | Display::TableCaption => Display::Block,
            d => d,
        };
    }
}

/// Resolves the `var()` references in the value of a custom property. Returns `None` for a cycle or a missing name.
fn resolve_custom(
    name: &str,
    declared: &HashMap<&str, &str>,
    inherited: &HashMap<String, String>,
    visiting: &mut Vec<String>,
) -> Option<String> {
    let Some(raw) = declared.get(name) else {
        return inherited.get(name).cloned();
    };
    if visiting.iter().any(|v| v == name) {
        return None;
    }
    visiting.push(name.to_string());
    let lookup = |n: &str| -> Option<String> {
        // The closure cannot borrow `visiting` two times, so it uses a copy.
        let mut inner = visiting.clone();
        resolve_custom(n, declared, inherited, &mut inner)
    };
    let result = substitute(raw, &lookup);
    visiting.pop();
    result
}

/// Replaces each `var(--name, fallback)` in the text. Returns `None` if a name has no value and no fallback.
pub fn substitute(text: &str, lookup: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    substitute_depth(text, lookup, 0)
}

fn substitute_depth(
    text: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
    depth: u32,
) -> Option<String> {
    if depth > 32 {
        return None;
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        let rest = &text[i..];
        let is_var = rest.len() >= 4 && rest.as_bytes()[..4].eq_ignore_ascii_case(b"var(");
        let is_env = rest.len() >= 4 && rest.as_bytes()[..4].eq_ignore_ascii_case(b"env(");
        let boundary = i == 0
            || !(bytes[i - 1].is_ascii_alphanumeric()
                || bytes[i - 1] == b'-'
                || bytes[i - 1] == b'_');
        if (is_var || is_env) && boundary {
            // Find the matching parenthesis.
            let mut level = 0;
            let mut end = None;
            let mut comma = None;
            for (k, c) in rest.char_indices().skip(3) {
                match c {
                    '(' => level += 1,
                    ')' => {
                        level -= 1;
                        if level == 0 {
                            end = Some(k);
                            break;
                        }
                    }
                    ',' if level == 1 && comma.is_none() => comma = Some(k),
                    _ => {}
                }
            }
            let end = end?;
            let name = rest[4..comma.unwrap_or(end)].trim();
            let fallback = comma.map(|c| &rest[c + 1..end]);
            let value = if is_var { lookup(name) } else { None };
            match (value, fallback) {
                (Some(v), _) => out.push_str(&v),
                (None, Some(f)) => out.push_str(&substitute_depth(f, lookup, depth + 1)?),
                (None, None) => return None,
            }
            i += end + 1;
        } else {
            let c = rest.chars().next()?;
            out.push(c);
            i += c.len_utf8();
        }
    }
    Some(out)
}

/// The declarations that come from the presentational attributes of HTML.
fn presentational_hints(dom: &Dom, node: NodeId) -> Vec<Declaration> {
    let Some(el) = dom.element(node) else {
        return Vec::new();
    };
    if el.name.ns != html5ever::ns!(html) || el.attrs.is_empty() {
        return Vec::new();
    }
    let name: &str = &el.name.local;
    let mut out = Vec::new();
    let mut add = |prop: &str, value: &str| {
        if let Some(d) = parse_declaration(prop, value, true) {
            out.extend(d);
        }
    };
    let dimension = |v: &str| -> Option<String> {
        let v = v.trim();
        let digits = v.trim_end_matches('%').trim_end_matches("px");
        digits.parse::<f32>().ok().filter(|n| *n >= 0.0)?;
        Some(if v.ends_with('%') {
            v.to_string()
        } else {
            format!("{digits}px")
        })
    };
    let sized = matches!(
        name,
        "img"
            | "table"
            | "td"
            | "th"
            | "col"
            | "colgroup"
            | "canvas"
            | "video"
            | "iframe"
            | "embed"
            | "object"
            | "hr"
    );
    for a in &el.attrs {
        let value = a.value.as_str();
        match (&*a.name.local, name) {
            ("width", _) if sized => {
                if let Some(v) = dimension(value) {
                    add("width", &v);
                }
            }
            ("height", _) if sized && name != "hr" => {
                if let Some(v) = dimension(value) {
                    add("height", &v);
                }
            }
            ("bgcolor", "body" | "table" | "tr" | "td" | "th" | "thead" | "tbody" | "tfoot") => {
                add("background-color", &legacy_color(value))
            }
            ("text", "body") => add("color", &legacy_color(value)),
            ("color", "font") => add("color", &legacy_color(value)),
            ("face", "font") => add("font-family", value),
            ("size", "font") => {
                let size = match value.trim().parse::<i32>().unwrap_or(3).clamp(1, 7) {
                    1 => "x-small",
                    2 => "small",
                    3 => "medium",
                    4 => "large",
                    5 => "x-large",
                    6 => "xx-large",
                    _ => "xxx-large",
                };
                add("font-size", size);
            }
            ("align", "img" | "table") => match value.to_ascii_lowercase().as_str() {
                "left" => add("float", "left"),
                "right" => add("float", "right"),
                "center" if name == "table" => {
                    add("margin-left", "auto");
                    add("margin-right", "auto");
                }
                "middle" => add("vertical-align", "middle"),
                "top" => add("vertical-align", "top"),
                _ => {}
            },
            (
                "align",
                "div" | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "td" | "th" | "tr"
                | "thead" | "tbody" | "tfoot",
            ) => match value.to_ascii_lowercase().as_str() {
                v @ ("left" | "right" | "justify") => add("text-align", v),
                "center" | "middle" => add("text-align", "-webkit-center"),
                _ => {}
            },
            ("valign", "td" | "th" | "tr" | "thead" | "tbody" | "tfoot") => {
                add("vertical-align", &value.to_ascii_lowercase())
            }
            ("nowrap", "td" | "th") => add("white-space", "nowrap"),
            ("border", "table") => {
                let width = value.trim().parse::<f32>().unwrap_or(1.0);
                if width > 0.0 {
                    add("border", &format!("{width}px outset gray"));
                }
            }
            ("border", "img") => {
                if let Ok(width) = value.trim().parse::<f32>() {
                    add("border", &format!("{width}px solid"));
                }
            }
            ("cellspacing", "table") => {
                if let Ok(v) = value.trim().parse::<f32>() {
                    add("border-spacing", &format!("{v}px"));
                }
            }
            ("hspace", "img") => {
                if let Ok(v) = value.trim().parse::<f32>() {
                    add("margin-left", &format!("{v}px"));
                    add("margin-right", &format!("{v}px"));
                }
            }
            ("vspace", "img") => {
                if let Ok(v) = value.trim().parse::<f32>() {
                    add("margin-top", &format!("{v}px"));
                    add("margin-bottom", &format!("{v}px"));
                }
            }
            _ => {}
        }
    }
    if matches!(name, "td" | "th") {
        // `cellpadding` of the table sets the padding of each cell.
        let mut p = dom.parent_element(node);
        while let Some(n) = p {
            if dom.is_html(n, "table") {
                if let Some(v) = dom
                    .attr(n, "cellpadding")
                    .and_then(|v| v.trim().parse::<f32>().ok())
                {
                    add("padding", &format!("{v}px"));
                }
                break;
            }
            p = dom.parent_element(n);
        }
    }
    out
}

/// Changes a color attribute of HTML to CSS text. A value of six hex digits without `#` gets the `#`.
fn legacy_color(value: &str) -> String {
    let v = value.trim();
    if (v.len() == 6 || v.len() == 3) && v.chars().all(|c| c.is_ascii_hexdigit()) {
        format!("#{v}")
    } else {
        v.to_string()
    }
}
