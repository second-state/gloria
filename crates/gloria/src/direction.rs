//! The directionality of an element (HTML Standard, section 3.2.6.4, "The dir attribute").
//!
//! `:dir()` reads it, and the rules of the user agent for `[dir]` and `bdi` give it to `direction`
//! (HTML Standard, section 15.3.5). The functions walk the tree with loops, not with recursion.

use crate::bidi::{self, Class};
use crate::dom::{Dom, DomTree, NodeId};
use crate::style::Direction;

/// The state of the `dir` attribute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirState {
    Ltr,
    Rtl,
    Auto,
}

/// The state of the `dir` attribute of an HTML element, or `None` if it has no valid value.
pub fn dir_state(dom: &Dom, n: NodeId) -> Option<DirState> {
    let e = dom.element(n)?;
    if e.name.ns != html5ever::ns!(html) {
        return None;
    }
    let value = e.attr("dir")?;
    if value.eq_ignore_ascii_case("ltr") {
        Some(DirState::Ltr)
    } else if value.eq_ignore_ascii_case("rtl") {
        Some(DirState::Rtl)
    } else if value.eq_ignore_ascii_case("auto") {
        Some(DirState::Auto)
    } else {
        None
    }
}

/// True if the element finds its direction from its content: `dir=auto`, or a `bdi` without a valid `dir`.
pub fn is_auto(dom: &Dom, n: NodeId) -> bool {
    match dir_state(dom, n) {
        Some(state) => state == DirState::Auto,
        None => dom.is_html(n, "bdi"),
    }
}

/// The directionality of an element.
pub fn directionality(dom: &Dom, node: NodeId) -> Direction {
    let mut n = node;
    loop {
        match dir_state(dom, n) {
            Some(DirState::Ltr) => return Direction::Ltr,
            Some(DirState::Rtl) => return Direction::Rtl,
            Some(DirState::Auto) => return auto_directionality(dom, n).unwrap_or(Direction::Ltr),
            None => {}
        }
        if dom.is_html(n, "input") && crate::forms::input_type(dom, n) == "tel" {
            return Direction::Ltr;
        }
        if dom.is_html(n, "bdi") {
            return auto_directionality(dom, n).unwrap_or(Direction::Ltr);
        }
        // The parent element, or the host of a shadow root.
        let parent = match dom.parent(n) {
            Some(p) if dom.is_element(p) => p,
            Some(p) => match dom.shadow_host(p) {
                Some(host) => host,
                None => return Direction::Ltr,
            },
            None => return Direction::Ltr,
        };
        n = parent;
    }
}

/// The direction of the first strong character of a text, or `None`.
pub fn first_strong(text: &str) -> Option<Direction> {
    text.chars().find_map(|c| match bidi::class(c) {
        Class::L => Some(Direction::Ltr),
        Class::R | Class::AL => Some(Direction::Rtl),
        _ => None,
    })
}

/// True for the elements whose value gives their auto directionality.
fn uses_value(dom: &Dom, n: NodeId) -> bool {
    if dom.is_html(n, "textarea") {
        return true;
    }
    dom.is_html(n, "input")
        && matches!(
            crate::forms::input_type(dom, n).as_str(),
            "hidden" | "text" | "search" | "tel" | "url" | "email" | "password" | "submit" | "reset" | "button"
        )
}

/// The auto directionality of an element: the first strong character of its value or of its text.
fn auto_directionality(dom: &Dom, n: NodeId) -> Option<Direction> {
    if uses_value(dom, n) {
        let value = dom.control_value(n);
        return first_strong(&value).or(if value.is_empty() { None } else { Some(Direction::Ltr) });
    }
    // The text of the descendants, without the elements that have their own direction or no text to show.
    let skip = |d: NodeId| {
        dom.is_element(d)
            && (dom.is_html(d, "bdi")
                || dom.is_html(d, "script")
                || dom.is_html(d, "style")
                || dom.is_html(d, "textarea")
                || dir_state(dom, d).is_some()
                || uses_value(dom, d))
    };
    let mut cur = dom.first_child(n);
    while let Some(d) = cur {
        if let Some(text) = dom.text(d).filter(|_| dom.kind(d) == crate::dom::NodeKind::Text) {
            if let Some(dir) = first_strong(text) {
                return Some(dir);
            }
        }
        let down = if skip(d) { None } else { dom.first_child(d) };
        cur = down.or_else(|| {
            // The next node after the subtree of `d`, inside `n`.
            let mut up = d;
            loop {
                if let Some(next) = dom.next_sibling(up) {
                    return Some(next);
                }
                up = dom.parent(up).filter(|p| *p != n)?;
            }
        });
    }
    None
}

/// The element whose auto directionality a change of a text node, of a child, or of a value below `n` (or of
/// `n` itself) can change. `None` if no such element exists.
pub fn auto_ancestor(dom: &Dom, n: NodeId) -> Option<NodeId> {
    let mut cur = if dom.is_element(n) { Some(n) } else { dom.parent(n) };
    while let Some(e) = cur.filter(|e| dom.is_element(*e)) {
        if is_auto(dom, e) {
            return Some(e);
        }
        if dir_state(dom, e).is_some() || dom.is_html(e, "script") || dom.is_html(e, "style") || dom.is_html(e, "textarea") {
            return None;
        }
        cur = dom.parent(e);
    }
    None
}

/// The principal direction of the document that the page shows: the direction of the viewport and of the
/// initial containing block. It is the computed `direction` of the `body` element of an HTML document, or of
/// the root element if no `body` element is there (CSS Writing Modes 4, section 8).
pub fn principal(dom: &Dom) -> Direction {
    let Some(root) = dom.root_element() else { return Direction::Ltr };
    let body = if dom.is_html(root, "html") { dom.children(root).find(|c| dom.is_html(*c, "body")) } else { None };
    body.and_then(|b| dom.style(b)).or_else(|| dom.style(root)).map_or(Direction::Ltr, |s| s.direction)
}

/// The principal writing mode of the document that the page shows: the writing mode of the viewport, of the
/// initial containing block, and of the root element. It comes from the `body` element of an HTML document,
/// or from the root element if no `body` element is there (CSS Writing Modes 4, section 8).
pub fn principal_mode(dom: &Dom) -> crate::writing::Mode {
    let Some(root) = dom.root_element() else { return crate::writing::Mode::Htb };
    let body = if dom.is_html(root, "html") { dom.children(root).find(|c| dom.is_html(*c, "body")) } else { None };
    body.and_then(|b| dom.style(b)).or_else(|| dom.style(root)).map_or(crate::writing::Mode::Htb, |s| crate::writing::Mode::of(s.writing_mode))
}
