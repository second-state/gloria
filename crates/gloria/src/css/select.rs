//! The glue between the `selectors` crate and the DOM tree API.

use crate::bars::state;
use crate::dom::{Dom, DomTree, ElementState, NodeId, NodeKind, Pseudo, QuirksMode};
use cssparser::{CowRcStr, ParseError, SourceLocation, ToCss};
use html5ever::{LocalName, Namespace};
use precomputed_hash::PrecomputedHash;
use selectors::attr::{AttrSelectorOperation, CaseSensitivity, NamespaceConstraint};
use selectors::bloom::BloomFilter;
use selectors::context::{
    MatchingContext, MatchingForInvalidation, MatchingMode, NeedsSelectorFlags, SelectorCaches,
};
use selectors::matching::ElementSelectorFlags;
use selectors::parser::{AncestorHashes, Component, ParseRelative, Selector, SelectorParseErrorKind};
use selectors::{OpaqueElement, SelectorImpl, SelectorList};
use std::fmt;

/// An identifier in a selector: a class, an id, an element name, or an attribute name.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct Ident(pub LocalName);

impl From<&str> for Ident {
    fn from(s: &str) -> Ident {
        Ident(LocalName::from(s))
    }
}

impl ToCss for Ident {
    fn to_css<W: fmt::Write>(&self, dest: &mut W) -> fmt::Result {
        cssparser::serialize_identifier(&self.0, dest)
    }
}

impl PrecomputedHash for Ident {
    fn precomputed_hash(&self) -> u32 {
        self.0.precomputed_hash()
    }
}

/// A namespace URL in a selector.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct Ns(pub Namespace);

impl PrecomputedHash for Ns {
    fn precomputed_hash(&self) -> u32 {
        self.0.precomputed_hash()
    }
}

/// The value of an attribute selector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttrValue(pub String);

impl From<&str> for AttrValue {
    fn from(s: &str) -> AttrValue {
        AttrValue(s.to_string())
    }
}

impl AsRef<str> for AttrValue {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl ToCss for AttrValue {
    fn to_css<W: fmt::Write>(&self, dest: &mut W) -> fmt::Result {
        cssparser::serialize_string(&self.0, dest)
    }
}

/// The compound selectors of a `:host-context()`.
#[derive(Clone)]
pub struct HostContext(pub(crate) std::rc::Rc<SelectorList<Impl>>);

impl PartialEq for HostContext {
    fn eq(&self, other: &HostContext) -> bool {
        std::rc::Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for HostContext {}

impl fmt::Debug for HostContext {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("host-context")
    }
}

/// The list of a parent rule that a nested selector reads with `&` (`css::nest`).
#[derive(Clone)]
pub struct Nested(pub(crate) std::rc::Rc<SelectorList<Impl>>);

impl PartialEq for Nested {
    fn eq(&self, other: &Nested) -> bool {
        std::rc::Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Nested {}

impl fmt::Debug for Nested {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("nested")
    }
}

/// The answers of `Nested` for the elements, in one run of the matcher. The answer depends on the list, the element, the
/// element of `:scope`, and the host of the shadow tree.
#[derive(Default)]
pub struct NestedAnswers(std::cell::RefCell<std::collections::HashMap<NestedKey, bool>>);

type NestedKey = (*const SelectorList<Impl>, OpaqueElement, Option<OpaqueElement>, Option<OpaqueElement>, bool);

/// The number of answers that the matcher keeps. The answers of one element are far fewer.
const MAX_ANSWERS: usize = 1 << 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PseudoClass {
    Hover,
    Active,
    Focus,
    FocusVisible,
    FocusWithin,
    Checked,
    Disabled,
    Enabled,
    Link,
    AnyLink,
    Visited,
    Target,
    Required,
    Optional,
    ReadOnly,
    ReadWrite,
    PlaceholderShown,
    Indeterminate,
    Default,
    Defined,
    /// `:valid` and `:invalid`: a candidate for constraint validation that satisfies its constraints or not, and
    /// a `form` or a `fieldset` with such controls.
    Valid,
    Invalid,
    /// The same, after the user changed the control or tried to submit the form.
    UserValid,
    UserInvalid,
    /// `:in-range` and `:out-of-range`: a candidate for constraint validation with a minimum or a maximum.
    InRange,
    OutOfRange,
    /// `:state(name)`: the element has the custom state `name` (`ElementInternals.states`).
    State(Ident),
    /// `:dir(ltr)` and `:dir(rtl)`: the directionality of the element (`crate::direction`). Another name is valid
    /// and matches no element (`None`).
    Dir(Option<crate::style::Direction>),
    /// `:modal`: a modal dialog.
    Modal,
    /// `:popover-open`: a popover that shows.
    PopoverOpen,
    /// An element that is in the top layer as a modal dialog or as a popover, also while it leaves. Only the style sheet
    /// of the engine has these two (`for_engine`).
    InternalModalLayer,
    InternalPopoverLayer,
    /// `:open`: a `details` element or a `dialog` element that is open, and a `select` whose list shows.
    Open,
    /// `:fullscreen`: an element on the full screen.
    Fullscreen,
    /// A pseudo-class of a feature that the engine does not have: a selector with it is valid, and it matches no
    /// element.
    Never(&'static str),
    /// A state of a part of a scroll bar (`crate::bars`): `:horizontal`, `:increment`, and the others. The number is a bit
    /// of `bars::state`. It matches no element.
    Bar(u16),
    /// `:autofill` matches no element, because the page has no such element.
    Autofill,
    /// `:lang(range, ...)`: the content language of the element matches a language range (RFC 4647, section 3.3.2).
    /// A range with the value true is an identifier in the source, not a string.
    Lang(std::rc::Rc<[(String, bool)]>),
    /// `:host-context(S)`: the element or an ancestor of it matches `S`. The ancestors include the hosts of the
    /// shadow trees around the element. The parser has this pseudo-class only in `:host()` (`parse_selectors`).
    HostContext(HostContext),
    /// `&` with a large parent list. No text makes this pseudo-class (`nested_list`).
    Nested(Nested),
}

/// The name of a pseudo-class or of a pseudo-element: `FocusVisible` is `focus-visible`.
fn kebab(value: &dyn fmt::Debug) -> String {
    let mut out = String::new();
    for c in format!("{value:?}").chars() {
        if c.is_ascii_uppercase() && !out.is_empty() {
            out.push('-');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

impl ToCss for PseudoClass {
    fn to_css<W: fmt::Write>(&self, dest: &mut W) -> fmt::Result {
        match self {
            PseudoClass::State(name) => {
                dest.write_str(":state(")?;
                name.to_css(dest)?;
                dest.write_str(")")
            }
            PseudoClass::Dir(dir) => dest.write_str(match dir {
                Some(crate::style::Direction::Ltr) => ":dir(ltr)",
                Some(crate::style::Direction::Rtl) => ":dir(rtl)",
                None => ":dir()",
            }),
            PseudoClass::Lang(ranges) => {
                dest.write_str(":lang(")?;
                for (i, (range, ident)) in ranges.iter().enumerate() {
                    if i > 0 {
                        dest.write_str(", ")?;
                    }
                    if *ident {
                        cssparser::serialize_identifier(range, dest)?;
                    } else {
                        cssparser::serialize_string(range, dest)?;
                    }
                }
                dest.write_str(")")
            }
            PseudoClass::HostContext(list) => {
                dest.write_str(":host-context(")?;
                list.0.to_css(dest)?;
                dest.write_str(")")
            }
            PseudoClass::Never(name) => write!(dest, ":{name}"),
            PseudoClass::Bar(bit) => write!(dest, ":{}", crate::bars::STATES.iter().find(|s| s.1 == *bit).map_or("", |s| s.0)),
            _ => write!(dest, ":{}", kebab(self)),
        }
    }
}

impl selectors::parser::NonTSPseudoClass for PseudoClass {
    type Impl = Impl;
    fn is_active_or_hover(&self) -> bool {
        matches!(self, PseudoClass::Hover | PseudoClass::Active)
    }
    fn is_user_action_state(&self) -> bool {
        // The pseudo-classes after a part of a scroll bar. No other pseudo-element of `PseudoElement` has states.
        matches!(
            self,
            PseudoClass::Hover | PseudoClass::Active | PseudoClass::Enabled | PseudoClass::Disabled | PseudoClass::Bar(_)
        )
    }
}

/// A pseudo-element in a selector. `Other` is a pseudo-element that parses and matches nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PseudoElement {
    Before,
    After,
    Marker,
    Placeholder,
    Selection,
    FirstLetter,
    FirstLine,
    /// `::-webkit-scrollbar`, its parts, and `::-webkit-resizer`.
    Bar(crate::bars::Piece),
    /// `::details-content`.
    DetailsContent,
    Backdrop,
    FileSelectorButton,
    /// `::highlight(name)`.
    Highlight(Ident),
    /// These parse and have no style: the page marks no text with them.
    TargetText,
    SpellingError,
    GrammarError,
    SearchText,
    Other,
}

impl ToCss for PseudoElement {
    fn to_css<W: fmt::Write>(&self, dest: &mut W) -> fmt::Result {
        if let PseudoElement::Highlight(name) = self {
            dest.write_str("::highlight(")?;
            name.to_css(dest)?;
            return dest.write_str(")");
        }
        if let PseudoElement::Bar(piece) = self {
            return write!(dest, "::{}", piece.name());
        }
        write!(dest, "::{}", kebab(self))
    }
}

impl selectors::parser::PseudoElement for PseudoElement {
    type Impl = Impl;
    fn accepts_state_pseudo_classes(&self) -> bool {
        matches!(self, PseudoElement::Bar(_))
    }
    /// `::slotted(S)::before` is a selector. CSS Scoping permits the tree-abiding pseudo-elements there.
    fn valid_after_slotted(&self) -> bool {
        matches!(self, PseudoElement::Before | PseudoElement::After | PseudoElement::Marker | PseudoElement::Placeholder)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Impl;

impl SelectorImpl for Impl {
    type ExtraMatchingData<'a> = Option<&'a NestedAnswers>;
    type AttrValue = AttrValue;
    type Identifier = Ident;
    type LocalName = Ident;
    type NamespaceUrl = Ns;
    type NamespacePrefix = Ident;
    type BorrowedNamespaceUrl = Ns;
    type BorrowedLocalName = Ident;
    type NonTSPseudoClass = PseudoClass;
    type PseudoElement = PseudoElement;
}

/// The names of `PseudoClass::Never`.
const NEVER: [&str; 18] = [
    "target-current", "target-before", "target-after", "picture-in-picture", "playing", "paused", "seeking", "buffering", "stalled", "muted",
    "volume-locked", "current", "past", "future", "active-view-transition", "interest-source", "interest-target", "xr-overlay",
];

thread_local! {
    /// The parser reads the style sheet of the engine.
    static ENGINE_SHEET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// True while the parser reads the style sheet of the engine.
pub(crate) fn in_engine_sheet() -> bool {
    ENGINE_SHEET.get()
}

/// Runs the parser for the style sheet of the engine. Its selectors can have the internal pseudo-classes.
pub(crate) fn for_engine<T>(f: impl FnOnce() -> T) -> T {
    ENGINE_SHEET.set(true);
    let out = f();
    ENGINE_SHEET.set(false);
    out
}

/// The parser of the selectors. `&` parses in each selector: outside of a style rule it is `:scope`.
pub struct SelectorParser {
    /// The list that `nested_list` puts into a selector.
    nested: Option<Nested>,
}

impl<'i> selectors::parser::Parser<'i> for SelectorParser {
    type Impl = Impl;
    type Error = SelectorParseErrorKind<'i>;

    fn parse_is_and_where(&self) -> bool {
        true
    }
    fn parse_has(&self) -> bool {
        true
    }
    fn parse_nth_child_of(&self) -> bool {
        true
    }
    fn is_is_alias(&self, name: &str) -> bool {
        name.eq_ignore_ascii_case("-webkit-any")
    }
    fn parse_host(&self) -> bool {
        true
    }
    fn parse_slotted(&self) -> bool {
        true
    }
    fn parse_part(&self) -> bool {
        true
    }
    fn parse_parent_selector(&self) -> bool {
        true
    }

    fn parse_non_ts_pseudo_class(
        &self,
        location: SourceLocation,
        name: CowRcStr<'i>,
    ) -> Result<PseudoClass, ParseError<'i, Self::Error>> {
        if let Some(nested) = &self.nested {
            return Ok(PseudoClass::Nested(nested.clone()));
        }
        Ok(match name.to_ascii_lowercase().as_str() {
            "hover" => PseudoClass::Hover,
            "active" => PseudoClass::Active,
            "focus" => PseudoClass::Focus,
            "focus-visible" => PseudoClass::FocusVisible,
            "focus-within" => PseudoClass::FocusWithin,
            "checked" => PseudoClass::Checked,
            "disabled" => PseudoClass::Disabled,
            "enabled" => PseudoClass::Enabled,
            "link" => PseudoClass::Link,
            "any-link" | "-webkit-any-link" => PseudoClass::AnyLink,
            "visited" => PseudoClass::Visited,
            "target" => PseudoClass::Target,
            "required" => PseudoClass::Required,
            "optional" => PseudoClass::Optional,
            "read-only" => PseudoClass::ReadOnly,
            "read-write" => PseudoClass::ReadWrite,
            "placeholder-shown" => PseudoClass::PlaceholderShown,
            "indeterminate" => PseudoClass::Indeterminate,
            "default" => PseudoClass::Default,
            "defined" => PseudoClass::Defined,
            "valid" => PseudoClass::Valid,
            "invalid" => PseudoClass::Invalid,
            "user-valid" => PseudoClass::UserValid,
            "user-invalid" => PseudoClass::UserInvalid,
            "in-range" => PseudoClass::InRange,
            "out-of-range" => PseudoClass::OutOfRange,
            "modal" => PseudoClass::Modal,
            "popover-open" => PseudoClass::PopoverOpen,
            "-internal-modal-layer" if ENGINE_SHEET.get() => PseudoClass::InternalModalLayer,
            "-internal-popover-layer" if ENGINE_SHEET.get() => PseudoClass::InternalPopoverLayer,
            "open" => PseudoClass::Open,
            "fullscreen" | "-webkit-full-screen" => PseudoClass::Fullscreen,
            "autofill" | "-webkit-autofill" => PseudoClass::Autofill,
            lower => match (NEVER.iter().find(|n| **n == lower), crate::bars::STATES.iter().find(|s| s.0 == lower)) {
                (Some(n), _) => PseudoClass::Never(n),
                (None, Some((_, bit))) => PseudoClass::Bar(*bit),
                (None, None) => return Err(location.new_custom_error(SelectorParseErrorKind::UnsupportedPseudoClassOrElement(name))),
            },
        })
    }

    fn parse_non_ts_functional_pseudo_class<'t>(
        &self,
        name: CowRcStr<'i>,
        parser: &mut cssparser::Parser<'i, 't>,
        _after_part: bool,
    ) -> Result<PseudoClass, ParseError<'i, Self::Error>> {
        if name.eq_ignore_ascii_case("state") {
            // The name of a custom state is a `<custom-ident>`: the case of its letters counts.
            let ident = parser.expect_ident()?;
            return Ok(PseudoClass::State(Ident::from(&**ident)));
        }
        if name.eq_ignore_ascii_case("dir") {
            let ident = parser.expect_ident()?;
            return Ok(PseudoClass::Dir(crate::style::Direction::from_kw(&ident.to_ascii_lowercase())));
        }
        if name.eq_ignore_ascii_case("lang") {
            let ranges = parser.parse_comma_separated(|p| {
                let ident = p.try_parse(|p| p.expect_ident().map(|s| s.to_string()));
                Ok::<_, ParseError<'i, Self::Error>>(match ident {
                    Ok(range) => (range, true),
                    Err(_) => (p.expect_string()?.to_string(), false),
                })
            })?;
            return Ok(PseudoClass::Lang(ranges.into()));
        }
        if !name.eq_ignore_ascii_case("host-context") {
            return Err(parser.new_custom_error(SelectorParseErrorKind::UnsupportedPseudoClassOrElement(name)));
        }
        let list = SelectorList::parse(self, parser, ParseRelative::No)?;
        Ok(PseudoClass::HostContext(HostContext(std::rc::Rc::new(list))))
    }

    fn parse_pseudo_element(
        &self,
        location: SourceLocation,
        name: CowRcStr<'i>,
    ) -> Result<PseudoElement, ParseError<'i, Self::Error>> {
        Ok(match name.to_ascii_lowercase().as_str() {
            "before" => PseudoElement::Before,
            "after" => PseudoElement::After,
            "marker" => PseudoElement::Marker,
            "placeholder" | "-webkit-input-placeholder" => PseudoElement::Placeholder,
            "selection" => PseudoElement::Selection,
            "first-letter" => PseudoElement::FirstLetter,
            "details-content" => PseudoElement::DetailsContent,
            "backdrop" => PseudoElement::Backdrop,
            "file-selector-button" | "-webkit-file-upload-button" => PseudoElement::FileSelectorButton,
            "target-text" => PseudoElement::TargetText,
            "spelling-error" => PseudoElement::SpellingError,
            "grammar-error" => PseudoElement::GrammarError,
            "search-text" => PseudoElement::SearchText,
            "first-line" => PseudoElement::FirstLine,
            n if n.starts_with("-webkit-") => crate::bars::Piece::of_name(n).map_or(PseudoElement::Other, PseudoElement::Bar),
            _ => {
                return Err(location.new_custom_error(
                    SelectorParseErrorKind::UnsupportedPseudoClassOrElement(name),
                ))
            }
        })
    }

    fn parse_functional_pseudo_element<'t>(
        &self,
        name: CowRcStr<'i>,
        arguments: &mut cssparser::Parser<'i, 't>,
    ) -> Result<PseudoElement, ParseError<'i, Self::Error>> {
        if name.eq_ignore_ascii_case("highlight") {
            let name = arguments.expect_ident()?;
            return Ok(PseudoElement::Highlight(Ident::from(&**name)));
        }
        Err(arguments.new_custom_error(SelectorParseErrorKind::UnsupportedPseudoClassOrElement(name)))
    }
}

/// Parses a list of selectors.
pub fn parse_selectors<'i>(
    input: &mut cssparser::Parser<'i, '_>,
) -> Result<SelectorList<Impl>, ParseError<'i, SelectorParseErrorKind<'i>>> {
    parse_list(input, ParseRelative::No, true)
}

/// Parses a list of scoped selectors (CSS Cascade 6, section 2.5): `:scope` and `&` are the scoping root, and a
/// selector can start with a combinator. A selector without `:scope` and `&` is for a descendant of the root.
pub(crate) fn parse_scoped_selectors<'i>(
    input: &mut cssparser::Parser<'i, '_>,
) -> Result<SelectorList<Impl>, ParseError<'i, SelectorParseErrorKind<'i>>> {
    parse_list(input, ParseRelative::ForScope, true)
}

/// Parses the selectors of a nested style rule (CSS Nesting 1): a selector can start with a combinator, and a selector
/// without `&` starts with `&`. The caller puts the list of the parent into the place of `&` (`Nest::resolve`).
pub(crate) fn parse_nested_selectors<'i>(
    input: &mut cssparser::Parser<'i, '_>,
) -> Result<SelectorList<Impl>, ParseError<'i, SelectorParseErrorKind<'i>>> {
    parse_list(input, ParseRelative::ForNesting, true)
}

/// A list with one selector that has only `PseudoClass::Nested`.
pub(super) fn nested_list(nested: Nested) -> SelectorList<Impl> {
    let parser = SelectorParser { nested: Some(nested) };
    let mut input = cssparser::ParserInput::new(":nested");
    let list = SelectorList::parse(&parser, &mut cssparser::Parser::new(&mut input), ParseRelative::No);
    list.unwrap_or_else(|_| SelectorList::from_one(Selector::new_invalid("")))
}

/// Parses the selectors of the prelude of an `@scope` rule. They name elements: a pseudo-element is not valid.
pub(crate) fn parse_scope_bounds<'i>(
    input: &mut cssparser::Parser<'i, '_>,
    relative: ParseRelative,
) -> Result<SelectorList<Impl>, ParseError<'i, SelectorParseErrorKind<'i>>> {
    parse_list(input, relative, false)
}

fn parse_list<'i>(
    input: &mut cssparser::Parser<'i, '_>,
    relative: ParseRelative,
    pseudo_elements: bool,
) -> Result<SelectorList<Impl>, ParseError<'i, SelectorParseErrorKind<'i>>> {
    let parser = SelectorParser { nested: None };
    // The crate `selectors` parses and matches a nested selector recursively: limit the nesting before it.
    let state = input.state();
    let start = input.position();
    while input.next().is_ok() {}
    let text = input.slice_from(start);
    let too_deep = super::nests_too_deep(text);
    if too_deep {
        input.reset(&state);
        return Err(input.new_custom_error(SelectorParseErrorKind::EmptySelector));
    }
    if text.as_bytes().windows(14).any(|w| w.eq_ignore_ascii_case(b":host-context(")) {
        // The crate `selectors` has no `:host-context()`, and it lets only `:host` and `:host()` match a host.
        // Thus the parser reads `:host(:host-context(S))`, and `:host-context()` is a pseudo-class of `Impl`.
        let parsed = host_context_as_host(text).filter(|t| !super::nests_too_deep(t)).and_then(|t| {
            let mut input = cssparser::ParserInput::new(&t);
            SelectorList::parse(&parser, &mut cssparser::Parser::new(&mut input), relative).ok()
        });
        return parsed.ok_or_else(|| input.new_custom_error(SelectorParseErrorKind::EmptySelector));
    }
    input.reset(&state);
    if pseudo_elements {
        SelectorList::parse(&parser, input, relative)
    } else {
        SelectorList::parse_disallow_pseudo(&parser, input, relative)
    }
}

/// The answer of `selector()` in a condition of `@supports`: the text is one complex selector, and the engine
/// implements each part of it. A part that parses and matches no element is not implemented.
pub(crate) fn supports_selector(input: &mut cssparser::Parser) -> bool {
    parse_selectors(input).is_ok_and(|list| list.len() == 1 && list.slice().iter().all(has_effect))
}

fn has_effect(selector: &Selector<Impl>) -> bool {
    let all = |list: &SelectorList<Impl>| list.slice().iter().all(has_effect);
    selector.iter_raw_match_order().all(|component| match component {
        Component::PseudoElement(p) => pseudo_slot(p).is_some(),
        Component::NonTSPseudoClass(pc) => match pc {
            PseudoClass::Visited | PseudoClass::Never(_) | PseudoClass::Dir(None) => false,
            PseudoClass::HostContext(list) => all(&list.0),
            _ => true,
        },
        Component::Negation(list) | Component::Is(list) | Component::Where(list) => all(list),
        Component::Has(list) => list.iter().all(|r| has_effect(&r.selector)),
        Component::NthOf(nth) => nth.selectors().iter().all(has_effect),
        Component::Host(Some(s)) | Component::Slotted(s) => has_effect(s),
        // An alternative of `:is()` that is not valid.
        Component::Invalid(_) => false,
        _ => true,
    })
}

/// The text of a selector with `:host(:host-context(S))` in the place of each `:host-context(S)`.
fn host_context_as_host(text: &str) -> Option<String> {
    const NAME: &str = ":host-context(";
    let lower = text.to_ascii_lowercase();
    let mut out = String::new();
    let mut at = 0;
    while let Some(i) = lower[at..].find(NAME) {
        let open = at + i + NAME.len();
        let mut depth = 1;
        let mut end = None;
        for (j, c) in text[open..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(open + j);
                        break;
                    }
                }
                _ => {}
            }
        }
        let end = end?;
        let argument = text[open..end].trim_ascii();
        // The argument is one compound selector.
        if argument.is_empty() || argument.contains([',', ' ', '>', '+', '~', '&']) {
            return None;
        }
        out.push_str(&text[at..at + i]);
        out.push_str(":host(:host-context(");
        out.push_str(argument);
        out.push_str("))");
        at = end + 1;
    }
    out.push_str(&text[at..]);
    Some(out)
}

thread_local! {
    /// The steps that the matcher can use (`with_steps`). The cascade has no limit.
    static STEPS: std::cell::Cell<u64> = const { std::cell::Cell::new(u64::MAX) };
}

/// Runs `f` with `steps` steps for the matcher. Returns the result and the steps that `f` did not use. With 0 steps
/// left, the result has no meaning: the caller ends the task.
pub(crate) fn with_steps<T>(steps: u64, f: impl FnOnce() -> T) -> (T, u64) {
    let before = STEPS.replace(steps);
    let out = f();
    (out, STEPS.replace(before))
}

/// Uses `n` steps. Returns false if there are not so many.
pub(crate) fn use_steps(n: u64) -> bool {
    let left = STEPS.get();
    STEPS.set(left.saturating_sub(n));
    left > n
}

/// The matcher goes to the next element. One step of the engine is about one move.
fn walk() -> bool {
    !crate::guard::stack_low() && use_steps(1)
}

/// One element of the DOM tree, for selector matching.
#[derive(Clone, Copy)]
pub struct El<'a> {
    pub dom: &'a Dom,
    pub id: NodeId,
    /// The states of a part of a scroll bar of the element (`bars::state`): the matcher is at the compound selector of the
    /// pseudo-element.
    part: Option<u16>,
}

impl fmt::Debug for El<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "El({})", self.id.0)
    }
}

impl<'a> El<'a> {
    fn el(&self, id: NodeId) -> El<'a> {
        El { dom: self.dom, id, part: None }
    }
    fn is_html(&self) -> bool {
        self.dom
            .element(self.id)
            .is_some_and(|e| e.name.ns == html5ever::ns!(html))
    }
    fn name_is(&self, names: &[&str]) -> bool {
        self.is_html()
            && self
                .dom
                .local_name(self.id)
                .is_some_and(|n| names.contains(&&**n))
    }
    fn is_form_control(&self) -> bool {
        self.name_is(&[
            "input", "button", "select", "textarea", "option", "optgroup", "fieldset",
        ]) || crate::forms::is_form_associated(self.dom, self.id)
    }
    fn disabled(&self) -> bool {
        if !self.is_form_control() {
            return false;
        }
        crate::forms::is_disabled(self.dom, self.id)
    }
}

impl<'a> selectors::Element for El<'a> {
    type Impl = Impl;

    fn opaque(&self) -> OpaqueElement {
        OpaqueElement::new(self.dom.element(self.id).expect("the node is an element"))
    }
    // The crate `selectors` recurses for each combinator of a selector and for each level of the tree below
    // `:has()`. It asks for the next element at each step. When the stack is low (`gloria_js::guard`), the four
    // functions that give the next element give none: the selector does not match. They do the same when the work of
    // a call of a script has no more steps (`with_steps`).
    fn parent_element(&self) -> Option<Self> {
        if !walk() {
            return None;
        }
        self.dom.parent_element(self.id).map(|n| self.el(n))
    }
    fn parent_node_is_shadow_root(&self) -> bool {
        self.dom.parent(self.id).is_some_and(|p| self.dom.shadow_data(p).is_some())
    }
    fn containing_shadow_host(&self) -> Option<Self> {
        let root = self.dom.containing_shadow_root(self.id)?;
        self.dom.shadow_host(root).map(|h| self.el(h))
    }
    fn assigned_slot(&self) -> Option<Self> {
        self.dom.assigned_slot(self.id).map(|s| self.el(s))
    }
    fn is_pseudo_element(&self) -> bool {
        self.part.is_some()
    }
    fn pseudo_element_originating_element(&self) -> Option<Self> {
        Some(self.el(self.id))
    }
    fn prev_sibling_element(&self) -> Option<Self> {
        if !walk() {
            return None;
        }
        let mut n = self.dom.prev_sibling(self.id);
        while let Some(x) = n {
            if self.dom.is_element(x) {
                return Some(self.el(x));
            }
            n = self.dom.prev_sibling(x);
        }
        None
    }
    fn next_sibling_element(&self) -> Option<Self> {
        if !walk() {
            return None;
        }
        let mut n = self.dom.next_sibling(self.id);
        while let Some(x) = n {
            if self.dom.is_element(x) {
                return Some(self.el(x));
            }
            n = self.dom.next_sibling(x);
        }
        None
    }
    fn first_element_child(&self) -> Option<Self> {
        if !walk() {
            return None;
        }
        self.dom
            .children(self.id)
            .find(|c| self.dom.is_element(*c))
            .map(|n| self.el(n))
    }
    fn is_html_element_in_html_document(&self) -> bool {
        self.is_html()
    }
    fn has_local_name(&self, local_name: &Ident) -> bool {
        self.dom.local_name(self.id) == Some(&local_name.0)
    }
    fn has_namespace(&self, ns: &Ns) -> bool {
        self.dom.element(self.id).is_some_and(|e| e.name.ns == ns.0)
    }
    fn is_same_type(&self, other: &Self) -> bool {
        match (self.dom.element(self.id), self.dom.element(other.id)) {
            (Some(a), Some(b)) => a.name == b.name,
            _ => false,
        }
    }
    fn attr_matches(
        &self,
        ns: &NamespaceConstraint<&Ns>,
        local_name: &Ident,
        operation: &AttrSelectorOperation<&AttrValue>,
    ) -> bool {
        let Some(e) = self.dom.element(self.id) else {
            return false;
        };
        e.attrs.iter().any(|a| {
            a.name.local == local_name.0
                && match ns {
                    NamespaceConstraint::Any => true,
                    NamespaceConstraint::Specific(ns) => a.name.ns == ns.0,
                }
                && operation.eval_str(&a.value)
        })
    }
    fn match_non_ts_pseudo_class(
        &self,
        pc: &PseudoClass,
        context: &mut MatchingContext<Impl>,
    ) -> bool {
        if let Some(part) = self.part {
            return match pc {
                PseudoClass::Hover => part & state::HOVER != 0,
                PseudoClass::Active => part & state::ACTIVE != 0,
                PseudoClass::Enabled => part & state::ENABLED != 0,
                PseudoClass::Disabled => part & state::ENABLED == 0,
                PseudoClass::Bar(bit) => part & bit != 0,
                _ => false,
            };
        }
        let state = self.dom.state(self.id);
        let attr = |name: &str| self.dom.has_attr(self.id, name);
        match pc {
            PseudoClass::Hover => state.contains(ElementState::HOVER),
            PseudoClass::Active => state.contains(ElementState::ACTIVE),
            PseudoClass::Focus => state.contains(ElementState::FOCUS),
            PseudoClass::FocusVisible => state.contains(ElementState::FOCUS_VISIBLE),
            PseudoClass::FocusWithin => {
                state.contains(ElementState::FOCUS)
                    || self
                        .dom
                        .composed_descendants(self.id)
                        .iter()
                        .any(|n| self.dom.state(*n).contains(ElementState::FOCUS))
            }
            PseudoClass::Checked => {
                (self.name_is(&["input"]) && state.contains(ElementState::CHECKED))
                    || (self.name_is(&["option"]) && self.dom.option_selected(self.id))
            }
            PseudoClass::Disabled => self.disabled(),
            PseudoClass::Enabled => self.is_form_control() && !self.disabled(),
            PseudoClass::Link | PseudoClass::AnyLink => self.is_link(),
            PseudoClass::Target => state.contains(ElementState::TARGET),
            PseudoClass::Visited | PseudoClass::Never(_) | PseudoClass::Bar(_) => false,
            PseudoClass::Required => {
                self.name_is(&["input", "select", "textarea"]) && attr("required")
            }
            PseudoClass::Optional => {
                self.name_is(&["input", "select", "textarea"]) && !attr("required")
            }
            PseudoClass::ReadWrite => {
                self.name_is(&["input", "textarea"]) && !attr("readonly") && !self.disabled()
            }
            PseudoClass::ReadOnly => {
                !(self.name_is(&["input", "textarea"]) && !attr("readonly") && !self.disabled())
            }
            PseudoClass::PlaceholderShown => {
                self.name_is(&["input", "textarea"])
                    && attr("placeholder")
                    && self.dom.control_value(self.id).is_empty()
            }
            PseudoClass::Valid | PseudoClass::Invalid => {
                let valid = if self.name_is(&["form"]) {
                    Some(crate::forms::form_controls(self.dom, self.id).into_iter().all(|n| crate::forms::is_valid(self.dom, n) != Some(false)))
                } else if self.name_is(&["fieldset"]) {
                    Some(self.dom.descendants(self.id).into_iter().all(|n| crate::forms::is_valid(self.dom, n) != Some(false)))
                } else {
                    crate::forms::is_valid(self.dom, self.id)
                };
                valid == Some(*pc == PseudoClass::Valid)
            }
            PseudoClass::UserValid | PseudoClass::UserInvalid => {
                state.contains(ElementState::USER_VALIDITY) && crate::forms::is_valid(self.dom, self.id) == Some(*pc == PseudoClass::UserValid)
            }
            PseudoClass::Indeterminate => {
                (state.contains(ElementState::INDETERMINATE) && crate::forms::is_checkbox(self.dom, self.id))
                    || (self.name_is(&["progress"]) && !attr("value"))
                    || crate::forms::no_radio_checked(self.dom, self.id)
            }
            PseudoClass::InRange | PseudoClass::OutOfRange => crate::forms::in_range(self.dom, self.id) == Some(*pc == PseudoClass::InRange),
            PseudoClass::Default => {
                (self.name_is(&["input"]) && attr("checked"))
                    || (self.name_is(&["option"]) && attr("selected"))
            }
            PseudoClass::HostContext(list) => {
                let dom = self.dom;
                let mut cur = Some(self.id);
                while let Some(n) = cur {
                    let el = self.el(n);
                    let hit = context.nest(|context| {
                        context.with_featureless(false, |context| list.0.slice().iter().any(|s| selectors::matching::matches_selector(s, 0, None, &el, context)))
                    });
                    if hit {
                        return true;
                    }
                    cur = dom.parent_element(n).or_else(|| dom.parent(n).and_then(|p| dom.shadow_host(p)));
                }
                false
            }
            PseudoClass::Nested(list) => {
                // Each level of the rules is a level of calls here.
                if crate::guard::stack_low() {
                    return false;
                }
                let key = (std::rc::Rc::as_ptr(&list.0), selectors::Element::opaque(self), context.scope_element, context.current_host, context.featureless);
                let answers = context.extra_data;
                if let Some(answer) = answers.and_then(|a| a.0.borrow().get(&key).copied()) {
                    return answer;
                }
                crate::work::items(list.0.len() as u64);
                let answer = context.nest(|context| list.0.slice().iter().any(|s| selectors::matching::matches_selector(s, 0, None, self, context)));
                if let Some(answers) = answers {
                    let mut answers = answers.0.borrow_mut();
                    if answers.len() >= MAX_ANSWERS {
                        answers.clear();
                    }
                    answers.insert(key, answer);
                }
                answer
            }
            // An element is not defined only while it has the name of a custom element or an "is value", and no
            // definition.
            PseudoClass::Defined => {
                state.contains(ElementState::CUSTOM_DEFINED)
                    || !(self.is_html() && (self.dom.local_name(self.id).is_some_and(|n| n.contains('-')) || crate::dom::is_value(self.dom, self.id).is_some()))
            }
            PseudoClass::Modal => state.contains(ElementState::MODAL) && !state.contains(ElementState::LEAVING),
            PseudoClass::PopoverOpen => state.contains(ElementState::POPOVER_OPEN) && !state.contains(ElementState::LEAVING),
            PseudoClass::InternalModalLayer => state.contains(ElementState::MODAL),
            PseudoClass::InternalPopoverLayer => state.contains(ElementState::POPOVER_OPEN),
            PseudoClass::Open => {
                (self.name_is(&["details", "dialog"]) && attr("open")) || (self.name_is(&["select"]) && state.contains(ElementState::PICKER_OPEN))
            }
            PseudoClass::Fullscreen => state.contains(ElementState::FULLSCREEN),
            PseudoClass::Autofill => false,
            PseudoClass::Lang(ranges) => {
                let lang = crate::dom::content_language(self.dom, self.id);
                ranges.iter().any(|(r, _)| language_matches(r, lang))
            }
            PseudoClass::State(name) => self.has_custom_state(name),
            PseudoClass::Dir(dir) => dir.is_some_and(|d| crate::direction::directionality(self.dom, self.id) == d),
        }
    }
    fn match_pseudo_element(
        &self,
        _pe: &PseudoElement,
        _context: &mut MatchingContext<Impl>,
    ) -> bool {
        // The cascade asks for the rules of a pseudo-element separately (see `matches`).
        true
    }
    // The matcher marks each element on which it evaluates `:has()`: only such an element can be an anchor whose
    // match a later change changes (`css::invalidate`).
    fn apply_selector_flags(&self, flags: ElementSelectorFlags) {
        let mut bits = 0;
        if flags.contains(ElementSelectorFlags::ANCHORS_RELATIVE_SELECTOR) {
            bits |= super::invalidate::SUBJECT_ANCHOR;
        }
        if flags.contains(ElementSelectorFlags::ANCHORS_RELATIVE_SELECTOR_NON_SUBJECT) {
            bits |= super::invalidate::OTHER_ANCHOR;
        }
        if bits != 0 {
            if let Some(e) = self.dom.element(self.id) {
                e.has_anchor.set(e.has_anchor.get() | bits);
            }
        }
    }
    fn is_link(&self) -> bool {
        // The matching code asks this question for each element on the way to an ancestor: the answer must be fast.
        self.dom.element(self.id).is_some_and(|e| {
            if e.name.ns == html5ever::ns!(svg) {
                return crate::navigate::link_href(self.dom, self.id).is_some();
            }
            e.name.ns == html5ever::ns!(html)
                && matches!(e.name.local, html5ever::local_name!("a") | html5ever::local_name!("area") | html5ever::local_name!("link"))
                && e.attr("href").is_some()
        })
    }
    fn is_html_slot_element(&self) -> bool {
        self.dom.element(self.id).is_some_and(|e| e.name.ns == html5ever::ns!(html) && e.name.local == html5ever::local_name!("slot"))
    }
    fn has_id(&self, id: &Ident, case_sensitivity: CaseSensitivity) -> bool {
        self.dom
            .element(self.id)
            .and_then(|e| e.id())
            .is_some_and(|v| case_sensitivity.eq(v.as_bytes(), id.0.as_bytes()))
    }
    fn has_class(&self, name: &Ident, case_sensitivity: CaseSensitivity) -> bool {
        self.dom.element(self.id).is_some_and(|e| {
            e.classes()
                .iter()
                .any(|c| case_sensitivity.eq(c.as_bytes(), name.0.as_bytes()))
        })
    }
    fn has_custom_state(&self, name: &Ident) -> bool {
        crate::dom::custom_data(self.dom, self.id).is_some_and(|c| c.states.contains(&*name.0))
    }
    /// The name in the shadow tree of this host of the part that has the name `name` outside (`exportparts`).
    fn imported_part(&self, name: &Ident) -> Option<Ident> {
        let list = self.dom.attr(self.id, "exportparts")?;
        list.split(',').find_map(|item| {
            let (inner, outer) = match item.split_once(':') {
                Some((inner, outer)) => (inner.trim_ascii(), outer.trim_ascii()),
                None => (item.trim_ascii(), item.trim_ascii()),
            };
            (outer == &*name.0 && !inner.is_empty()).then(|| Ident::from(inner))
        })
    }
    fn is_part(&self, name: &Ident) -> bool {
        self.dom.attr(self.id, "part").is_some_and(|p| p.split_ascii_whitespace().any(|t| t == &*name.0))
    }
    fn is_empty(&self) -> bool {
        !self.dom.children(self.id).any(|c| match self.dom.kind(c) {
            NodeKind::Element => true,
            NodeKind::Text => !self.dom.text(c).unwrap_or("").is_empty(),
            _ => false,
        })
    }
    fn is_root(&self) -> bool {
        self.dom.parent(self.id) == Some(self.dom.document())
    }
    fn add_element_unique_hashes(&self, _filter: &mut BloomFilter) -> bool {
        false
    }
}

/// True if the language range matches the language tag (RFC 4647, section 3.3.2, "Extended Filtering"). An empty
/// range matches only an empty language.
fn language_matches(range: &str, tag: &str) -> bool {
    if range.is_empty() || tag.is_empty() {
        return range.is_empty() && tag.is_empty();
    }
    let mut wanted = range.split('-');
    let mut parts = tag.split('-');
    let (first, start) = (wanted.next().unwrap_or(""), parts.next().unwrap_or(""));
    if first != "*" && !first.eq_ignore_ascii_case(start) {
        return false;
    }
    for w in wanted.filter(|w| *w != "*") {
        loop {
            match parts.next() {
                None => return false,
                Some(p) if p.eq_ignore_ascii_case(w) => break,
                // A singleton starts an extension: the range cannot skip it.
                Some(p) if p.len() == 1 => return false,
                Some(_) => {}
            }
        }
    }
    true
}

/// The style slot of a pseudo-element.
pub fn pseudo_slot(p: &PseudoElement) -> Option<Pseudo> {
    Some(match p {
        PseudoElement::Before => Pseudo::Before,
        PseudoElement::After => Pseudo::After,
        PseudoElement::Marker => Pseudo::Marker,
        PseudoElement::Placeholder => Pseudo::Placeholder,
        PseudoElement::Selection => Pseudo::Selection,
        PseudoElement::FirstLetter => Pseudo::FirstLetter,
        PseudoElement::FirstLine => Pseudo::FirstLine,
        PseudoElement::Bar(_) => Pseudo::Scrollbar,
        PseudoElement::DetailsContent => Pseudo::DetailsContent,
        PseudoElement::Backdrop => Pseudo::Backdrop,
        PseudoElement::FileSelectorButton => Pseudo::FileButton,
        PseudoElement::Highlight(_) => Pseudo::Highlight,
        PseudoElement::TargetText | PseudoElement::SpellingError | PseudoElement::GrammarError | PseudoElement::SearchText | PseudoElement::Other => return None,
    })
}

/// The pseudo-element that a text names for `getComputedStyle`: a selector with one pseudo-element and no other part.
pub(crate) fn parse_pseudo(text: &str) -> Option<PseudoElement> {
    let mut input = cssparser::ParserInput::new(text);
    let mut parser = cssparser::Parser::new(&mut input);
    let list = parse_selectors(&mut parser).ok().filter(|_| parser.is_exhausted())?;
    let [selector] = list.slice() else { return None };
    let pseudo = selector.pseudo_element()?;
    let alone = selector.iter_raw_match_order().all(|c| matches!(c, Component::PseudoElement(_) | Component::Combinator(selectors::parser::Combinator::PseudoElement)));
    alone.then(|| pseudo.clone())
}

/// The state that one matching run keeps.
pub struct Matcher {
    caches: SelectorCaches,
    /// The names, the ids, and the classes of the ancestors of the element that the cascade matches now.
    /// `matches_fast` uses it to reject a selector that needs an ancestor that the element does not have.
    ancestors: BloomFilter,
    /// The number of ancestors in the filter.
    depth: usize,
    /// The element is the host of the shadow tree of the selector (`matches_host`).
    featureless: bool,
    /// The states of the part of a scroll bar whose rules the cascade looks for (`bars::state`).
    pub(crate) part: u16,
    /// The element that `:scope` matches. `None`: `:scope` matches the root element of the document.
    scope: Option<NodeId>,
    /// The caches for the selectors that match with a scope element, and that element. A cache has answers for
    /// one selector, and the answer of a selector with `:scope` is another one for another scope element.
    scoped_caches: (Option<NodeId>, SelectorCaches),
    nested: NestedAnswers,
}

/// The hashes of the ancestors that a selector needs (`Matcher::matches_fast`).
pub(crate) fn ancestor_hashes(selector: &selectors::parser::Selector<Impl>) -> AncestorHashes {
    AncestorHashes::new(selector, selectors::context::QuirksMode::NoQuirks)
}

impl Default for Matcher {
    fn default() -> Self {
        Self::new()
    }
}

impl Matcher {
    pub fn new() -> Matcher {
        Matcher {
            caches: SelectorCaches::default(),
            ancestors: BloomFilter::new(),
            depth: 0,
            featureless: false,
            part: 0,
            scope: None,
            scoped_caches: (None, SelectorCaches::default()),
            nested: NestedAnswers::default(),
        }
    }

    /// Sets the element that `:scope` matches in the next calls.
    pub(crate) fn set_scope(&mut self, scope: Option<NodeId>) {
        self.scope = scope;
        if scope.is_some() && self.scoped_caches.0 != scope {
            self.scoped_caches = (scope, SelectorCaches::default());
        }
    }

    /// Calls `f` with each hash of an element that a selector can ask an ancestor for.
    fn element_hashes(dom: &Dom, node: NodeId, f: &mut dyn FnMut(u32)) {
        let Some(e) = dom.element(node) else { return };
        f(e.name.local.precomputed_hash());
        f(e.name.ns.precomputed_hash());
        for name in e.id().into_iter().chain(e.classes().iter().map(String::as_str)) {
            f(LocalName::from(name).precomputed_hash());
        }
    }

    /// Tells the matcher that the cascade goes to the children of an element.
    pub(crate) fn enter(&mut self, dom: &Dom, node: NodeId) {
        Self::element_hashes(dom, node, &mut |h| self.ancestors.insert_hash(h));
        self.depth += 1;
    }

    /// Tells the matcher that the cascade leaves the children of an element. The element did not change after `enter`.
    pub(crate) fn leave(&mut self, dom: &Dom, node: NodeId) {
        Self::element_hashes(dom, node, &mut |h| self.ancestors.remove_hash(h));
        self.depth -= 1;
    }

    /// Makes the ancestors of `node` the ancestors of the matcher.
    pub(crate) fn set_ancestors(&mut self, dom: &Dom, node: NodeId) {
        if self.depth > 0 {
            self.ancestors.clear();
            self.depth = 0;
        }
        // The ancestors in the flat tree: they include the ancestors that a selector of each tree can ask for.
        let mut cur = dom.flat_parent_element(node);
        while let Some(n) = cur {
            self.enter(dom, n);
            cur = dom.flat_parent_element(n);
        }
    }

    /// The same as `matches`, for the cascade: `enter` and `leave` gave the matcher the ancestors of `node`, and
    /// `hashes` comes from `ancestor_hashes`. In quirks mode the function does not use the hashes, because
    /// classes and ids match without case.
    pub(crate) fn matches_fast(
        &mut self,
        selector: &selectors::parser::Selector<Impl>,
        hashes: &AncestorHashes,
        dom: &Dom,
        node: NodeId,
        pseudo: Option<Pseudo>,
    ) -> bool {
        let hashes = (dom.quirks_mode() != QuirksMode::Quirks).then_some(hashes);
        self.matches_with(selector, hashes, dom, node, pseudo, None)
    }

    /// The same as `matches`, for a selector of a style sheet of a shadow tree. `host` is the host of that
    /// shadow tree: `:host` matches it, and `::slotted()` matches the nodes in the slots of the tree.
    /// For a selector of the document, `host` is `None`.
    pub(crate) fn matches_scoped(
        &mut self,
        selector: &selectors::parser::Selector<Impl>,
        dom: &Dom,
        node: NodeId,
        pseudo: Option<Pseudo>,
        host: Option<NodeId>,
    ) -> bool {
        self.matches_with(selector, None, dom, node, pseudo, host)
    }

    /// True if a selector of a style sheet of the shadow tree of `host` matches the host. In its own shadow
    /// tree, the host has no name, no class, and no attribute: only `:host` and `:host()` match it.
    pub(crate) fn matches_host(&mut self, selector: &selectors::parser::Selector<Impl>, dom: &Dom, host: NodeId, pseudo: Option<Pseudo>) -> bool {
        self.featureless = true;
        let hit = self.matches_with(selector, None, dom, host, pseudo, Some(host));
        self.featureless = false;
        hit
    }

    /// True if the selector matches the element. A selector with a pseudo-element matches only when `pseudo`
    /// is that pseudo-element. For an element in a shadow tree, `:host` matches the host of that tree.
    pub fn matches(
        &mut self,
        selector: &selectors::parser::Selector<Impl>,
        dom: &Dom,
        node: NodeId,
        pseudo: Option<Pseudo>,
    ) -> bool {
        let host = dom.containing_shadow_root(node).and_then(|r| dom.shadow_host(r));
        self.matches_with(selector, None, dom, node, pseudo, host)
    }

    fn matches_with(
        &mut self,
        selector: &selectors::parser::Selector<Impl>,
        hashes: Option<&AncestorHashes>,
        dom: &Dom,
        node: NodeId,
        pseudo: Option<Pseudo>,
        host: Option<NodeId>,
    ) -> bool {
        let wanted = match selector.pseudo_element() {
            None => None,
            Some(p) => match pseudo_slot(p) {
                Some(slot) => Some(slot),
                None => return false,
            },
        };
        if wanted != pseudo {
            return false;
        }
        let quirks = match dom.quirks_mode() {
            QuirksMode::Quirks => selectors::context::QuirksMode::Quirks,
            QuirksMode::LimitedQuirks => selectors::context::QuirksMode::LimitedQuirks,
            QuirksMode::NoQuirks => selectors::context::QuirksMode::NoQuirks,
        };
        let part = (pseudo == Some(Pseudo::Scrollbar)).then_some(self.part);
        let mode = if pseudo.is_some() && part.is_none() {
            MatchingMode::ForStatelessPseudoElement
        } else {
            MatchingMode::Normal
        };
        let mut context = MatchingContext::new(
            mode,
            hashes.map(|_| &self.ancestors),
            if self.scope.is_some() { &mut self.scoped_caches.1 } else { &mut self.caches },
            quirks,
            NeedsSelectorFlags::Yes,
            MatchingForInvalidation::No,
        );
        context.extra_data = Some(&self.nested);
        let element = El { dom, id: node, part };
        context.scope_element = self.scope.filter(|n| dom.is_element(*n)).map(|id| selectors::Element::opaque(&El { dom, id, part: None }));
        let featureless = self.featureless;
        match host {
            None => selectors::matching::matches_selector(selector, 0, hashes, &element, &mut context),
            Some(h) => context.with_shadow_host(Some(El { dom, id: h, part: None }), |context| {
                context.with_featureless(featureless, |context| selectors::matching::matches_selector(selector, 0, hashes, &element, context))
            }),
        }
    }
}
