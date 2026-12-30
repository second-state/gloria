//! The embedding API: a page that a host loads, pumps, and paints.
//!
//! The page owns the engine of its document (`Page::dom`). The engine owns the heap with the DOM tree.
//! The state that the native functions of the bindings need is `Core`: the host interfaces, the style sheets, the
//! layout, the timers, and the console log. The page holds it (`Page::c`). While a script runs, it is in the host
//! state of the VM, so that a native function can reach it. Each document gets a new engine.

use crate::count::Kept;
use crate::css::cascade::{Origin, RuleSet, Scopes, Sheets};
use crate::css::invalidate;
pub use crate::css::sheet::{ColorScheme, Contrast};
use crate::css::sheet::{parse_page_stylesheet, Device, ImportLayers, MediaList, Stylesheet};
use crate::css::ua;
use crate::dom::{self, Dom, DomTree, ElementState, NodeId, NodeKind, Pseudo, QuirksMode, ReadyState};
use crate::geom::{Color, Point, Rect, Size};
use crate::host::{Clock, Entropy, Network, NetworkEvent, Request, RequestId, ResourceKind, TextHost};
use crate::html::{DocumentParser, ParseStep};
use crate::input::InputState;
use crate::js;
use crate::layout::fragment::{self, Fragment};
use crate::layout::tree::{self, ElementImage, ImageInfo, Resources};
use crate::layout::Canvas;
use crate::input::pointer::{Border, MOUSE};
use crate::input::touch::TouchState;
use crate::navigate::{resolve, NavKind, NavRequest, NavState, PageEvent};
use crate::net::cache::{CacheMode, CacheUse, HttpCache, Start};
use crate::net::url::{Url, MAX_URL_LEN};
use crate::paint::build::parts::Parts;
use crate::paint::build::{build_within, PaintInput};
use crate::paint::{DisplayItem, DisplayList, Image, ImageId};
use crate::pictures::{Owner, Pictures};
use crate::script_time::{whole_steps, EngineClock, ScriptTime};
use crate::style::Cursor;
use gloria_js::heap::WEC;
use gloria_js::{Engine, EngineError, Handle, JsResult, Value, Vm};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::{Deref, DerefMut};
use std::rc::Rc;

/// The size of the viewport in CSS pixels, and the number of device pixels for one CSS pixel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
    pub device_pixel_ratio: f32,
}

/// The interfaces that the host implements.
pub struct Hosts {
    pub text: Box<dyn TextHost>,
    pub network: Box<dyn Network>,
    pub clock: Box<dyn Clock>,
    /// The random bytes of the operating system. There is no default: see `Entropy`.
    pub entropy: Box<dyn Entropy>,
}

impl Hosts {
    pub fn new(text: Box<dyn TextHost>, network: Box<dyn Network>, clock: Box<dyn Clock>, entropy: Box<dyn Entropy>) -> Hosts {
        Hosts { text, network, clock, entropy }
    }
}

/// A function that gives a new engine its host data: the locale data, the wall clock, and the time zone data
/// (`Engine::set_locale_data`, `Engine::set_clock`, `Engine::set_time_zone_data`).
pub type EngineSetup = Box<dyn FnMut(&mut Engine)>;

/// The dialogs of `alert`, `confirm`, and `prompt`. The host shows them. Without a host, `confirm` gives false and
/// `prompt` gives null.
pub trait Dialogs {
    fn alert(&mut self, message: &str);
    fn confirm(&mut self, message: &str) -> bool;
    fn prompt(&mut self, message: &str, default: &str) -> Option<String>;
}

/// The result of `Page::pump`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pump {
    /// True if the display list changed in this call.
    pub needs_paint: bool,
    /// The time of the next timer in milliseconds of the Clock. The host calls `pump` again at this time.
    /// A page that asked for an animation frame gives the current time. A page with a task of a worker that is
    /// suspended gives the current time also (`Page::set_worker_budget`).
    pub next_timer: Option<f64>,
    /// True if a request is not complete.
    pub loading: bool,
    /// True if `Page::text_input_state` changed in this call. The host shows, moves, or hides its on-screen keyboard.
    pub text_input_changed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerButton {
    Primary,
    Secondary,
    Middle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Key {
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    PageUp,
    PageDown,
    Home,
    End,
    Tab,
    Enter,
    Escape,
    Backspace,
    Delete,
    Space,
    Character(char),
    Other(String),
}

impl Key {
    /// The value of `KeyboardEvent.key`.
    pub fn name(&self) -> String {
        match self {
            Key::Space => " ".to_string(),
            Key::Character(c) => c.to_string(),
            Key::Other(s) => s.clone(),
            other => format!("{other:?}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum InputEvent {
    PointerMove { x: f32, y: f32 },
    PointerDown { x: f32, y: f32, button: PointerButton },
    PointerUp { x: f32, y: f32, button: PointerButton },
    PointerLeave,
    /// The press of the primary button does not end in a click: a touch became a scroll gesture, or the system
    /// took the pointer. The page dispatches `pointercancel`, ends the active state and the selection drag, and
    /// dispatches no `click`.
    PointerCancel,
    Wheel { x: f32, y: f32, dx: f32, dy: f32 },
    /// One finger on a touch screen. The host sends one event for each finger that changed. `id` names the finger
    /// from its `Start` to its `End` or `Cancel`; the host selects the number, and it can use it again later.
    /// The page makes the pointer events, the touch events (`Page::set_touch_points`), and the scroll of a drag.
    /// For a tap it makes the mouse events and the `click`. The host sends no pointer event for a finger.
    Touch { id: u32, x: f32, y: f32, phase: TouchPhase },
    KeyDown { key: Key, modifiers: Modifiers },
    KeyUp { key: Key, modifiers: Modifiers },
    /// Committed text from the keyboard or the input method. A key that makes a character sends this event:
    /// `KeyDown` with `Key::Character` is only for shortcuts.
    Text(String),
    /// The text that the input method composes now. It shows in the text control and it is not in the value.
    /// `cursor` is the byte offset of the caret in the text. The accepted text comes as `Text`.
    Composition { text: String, cursor: usize },
    /// The input method ended the composition. The text of the composition goes away.
    CompositionEnd,
}

/// The phase of a finger (`InputEvent::Touch`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchPhase {
    Start,
    Move,
    End,
    /// The system took the touch. It does not end in a tap.
    Cancel,
}

/// One field of the init dictionary of a DOM event.
#[derive(Clone, Debug, PartialEq)]
pub enum EventField {
    Bool(bool),
    Number(f64),
    Text(String),
    Node(Option<NodeId>),
}

/// A DOM event that the page dispatches: the interface, the type, and the init dictionary.
#[derive(Clone, Debug, PartialEq)]
pub struct DomEvent {
    /// The name of the interface: `Event`, `MouseEvent`, `KeyboardEvent`, `InputEvent`, `FocusEvent`, `SubmitEvent`.
    pub interface: &'static str,
    pub kind: String,
    pub fields: Vec<(&'static str, EventField)>,
}

impl DomEvent {
    pub fn new(kind: &str, bubbles: bool, cancelable: bool) -> DomEvent {
        DomEvent { interface: "Event", kind: kind.to_string(), fields: Vec::new() }.with("bubbles", EventField::Bool(bubbles)).with("cancelable", EventField::Bool(cancelable))
    }

    pub fn with(mut self, name: &'static str, value: EventField) -> DomEvent {
        self.fields.push((name, value));
        self
    }

    /// Gives a field of the event another value.
    pub(crate) fn set(mut self, name: &'static str, value: EventField) -> DomEvent {
        match self.fields.iter_mut().find(|f| f.0 == name) {
            Some(field) => field.1 = value,
            None => self.fields.push((name, value)),
        }
        self
    }

    pub fn interface(mut self, name: &'static str) -> DomEvent {
        self.interface = name;
        self
    }

    /// The init dictionary of the event for the bindings.
    pub(crate) fn init(&self, vm: &mut Vm) -> gloria_js::ObjId {
        let init = js::events::event_init(vm);
        for (name, field) in &self.fields {
            let v = match field {
                EventField::Bool(b) => Value::bool(*b),
                EventField::Number(n) => Value::num(*n),
                EventField::Text(s) => vm.str(s),
                EventField::Node(n) => js::nv(*n),
            };
            vm.data(init, name, v, WEC);
        }
        init
    }

    /// A mouse event or a pointer event at a point of the viewport. It bubbles and it is cancelable.
    pub fn pointer(interface: &'static str, kind: &str, x: f32, y: f32, button: PointerButton, pressed: bool) -> DomEvent {
        let number = match button {
            PointerButton::Primary => 0.0,
            PointerButton::Middle => 1.0,
            PointerButton::Secondary => 2.0,
        };
        let e = DomEvent::new(kind, true, true)
            .interface(interface)
            .with("composed", EventField::Bool(true))
            .with("clientX", EventField::Number(x as f64))
            .with("clientY", EventField::Number(y as f64))
            .with("screenX", EventField::Number(x as f64))
            .with("screenY", EventField::Number(y as f64))
            .with("button", EventField::Number(number))
            .with("buttons", EventField::Number(match (pressed, button) {
                (false, _) => 0.0,
                (_, PointerButton::Primary) => 1.0,
                (_, PointerButton::Secondary) => 2.0,
                (_, PointerButton::Middle) => 4.0,
            }))
            .with("detail", EventField::Number(if kind == "click" || kind == "mousedown" || kind == "mouseup" { 1.0 } else { 0.0 }));
        if interface == "PointerEvent" {
            e.with("pointerId", EventField::Number(1.0)).with("pointerType", EventField::Text("mouse".to_string())).with("isPrimary", EventField::Bool(true))
        } else {
            e
        }
    }

    pub fn keyboard(kind: &str, key: &Key, modifiers: Modifiers) -> DomEvent {
        let code = match key {
            Key::Character(c) if c.is_ascii_alphabetic() => format!("Key{}", c.to_ascii_uppercase()),
            Key::Character(c) if c.is_ascii_digit() => format!("Digit{c}"),
            Key::Character(_) | Key::Other(_) => String::new(),
            other => format!("{other:?}"),
        };
        DomEvent::new(kind, true, true)
            .interface("KeyboardEvent")
            .with("composed", EventField::Bool(true))
            .with("key", EventField::Text(key.name()))
            .with("code", EventField::Text(code))
            .with("shiftKey", EventField::Bool(modifiers.shift))
            .with("ctrlKey", EventField::Bool(modifiers.ctrl))
            .with("altKey", EventField::Bool(modifiers.alt))
            .with("metaKey", EventField::Bool(modifiers.meta))
    }

    /// An `input` event or a `beforeinput` event of text that the user typed.
    pub fn input(kind: &str, data: Option<&str>, input_type: &str, cancelable: bool) -> DomEvent {
        let e = DomEvent::new(kind, true, cancelable).interface("InputEvent").with("composed", EventField::Bool(true)).with("inputType", EventField::Text(input_type.to_string()));
        match data {
            Some(d) => e.with("data", EventField::Text(d.to_string())),
            None => e,
        }
    }
}

/// The level of a line of the console log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Debug,
    Log,
    Info,
    Warn,
    Error,
}

/// One line of the console log: an output of `console`, an error that no script caught, or an error of the page
/// (a script that did not load, a script that used more steps than the budget).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    pub level: LogLevel,
    pub text: String,
    /// The position of the call of `console`, or of the error: the URL of the script, the line, and the column.
    /// It is `None` for a line that does not come from a script with a URL.
    pub pos: Option<gloria_js::SourcePos>,
}

/// An error of a script that no code of the page handled. It becomes a `PageEvent::ScriptError`.
pub(crate) struct ScriptErrorInfo {
    pub message: String,
    pub url: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
    pub stack: Option<String>,
}

/// One style sheet of the document, in document order. The sheets that it imports come before its own rules.
#[derive(Default)]
pub(crate) struct SheetSlot {
    sheet: Option<Rc<Stylesheet>>,
    /// How the page parses the text of the sheet. A slot with it and without `sheet` waits: the page refused the
    /// document, and it parses the sheet again in the next pass (`Core::restore_sheets`).
    source: Option<SheetSource>,
    imports: Vec<usize>,
    /// The file of the sheet of a `link` element or of an `@import` rule.
    file: Option<SheetFile>,
    /// How to parse the sheet of an `@import` rule again (`Core::edit_imports`).
    import: Option<(Vec<Rc<str>>, u32, ImportLayers)>,
    /// The URL of the `@import` rule of the sheet.
    import_url: String,
    /// The rules that a script gave to the sheet of an `@import` rule, and their version.
    edited: Option<(crate::js::sheets::SharedRules, u64)>,
    /// The document must not read the file, or the sheet that imports it. The files that it loads have no entry in the
    /// performance timeline (`Core::hide_files`).
    closed: bool,
    /// The parser of the document made the sheet (`LoadOptions::blocking`).
    blocking: bool,
    /// Another slot has the rules of the document for this file: a script changed the sheet of the `link` element
    /// (`DocSheet::file`). The slot is the slot of the file or of a sheet that the file imports. It keeps its text, and it
    /// has no parsed form (`Core::rest_file`).
    resting: bool,
}

/// The arguments of `Core::install_sheet` without the text. The text of a sheet stays in one place: the content of
/// its `style` element, the rules of a script, or the file of the slot (`Core::restore_sheets`).
#[derive(Clone)]
struct SheetSource {
    base: String,
    /// The texts of the media queries of the sheet. Each parse of the sheet parses them too, so a sheet without a parsed
    /// form has no media list in the count.
    media: Vec<Rc<str>>,
    depth: u32,
    layers: ImportLayers,
    /// True after the page made the slots and the loads of the `@import` rules of the sheet.
    imported: bool,
}

/// The file of a sheet, for the bindings (`link.sheet` and `styleSheet` of a `CSSImportRule`).
struct SheetFile {
    /// The number of the file. No other file of the document has it: a slot gets more than one file in its life.
    id: usize,
    /// The URL of the response: the base URL of the sheet.
    base: String,
    /// The text. The page parses it again after a refusal of the document (`Core::restore_sheets`).
    text: String,
    /// The bytes of the text in the Blob budget of the page (`Core::sheet_file`).
    _charge: crate::budget::Charge,
    /// False if the document must not read the text: the file is of another origin, and no CORS check permitted
    /// it (the origin-clean flag of CSSOM, section 6.1).
    readable: bool,
}

impl SheetFile {
    /// The text, if the document can read it.
    fn open_text(&self) -> Option<&str> {
        self.readable.then_some(&*self.text)
    }
}

/// What the bindings get for the sheet of a file (`Core::link_sheet`, `Core::import_sheet`).
pub(crate) struct LinkSheet {
    /// The number of the load. A new load of the element has a new number.
    pub(crate) id: usize,
    /// The URL of the element or of the `@import` rule. It is not the target of a redirect: the document must not learn that URL.
    pub(crate) href: String,
    /// True if the document can read the rules.
    pub(crate) readable: bool,
}

/// What a `link` element says about its style sheet.
struct LinkSource {
    key: String,
    target: String,
    /// The `rel` attribute has the keyword `alternate`.
    alternate: bool,
    options: LoadOptions,
}

/// The key of the sheet of a `style` element. With a policy, two elements with one text can have different answers.
fn style_key(dom: &Dom, n: NodeId, media: &str) -> SheetKey {
    // The CSS text of a `style` element: its text content, or the rules that a script changed.
    let text = match crate::dom::style_edit(dom, n).and_then(|e| e.rules.as_ref()) {
        Some(rules) => rules.text(),
        None => Rc::from(dom.text_content(n)),
    };
    SheetKey { head: format!("s{media}\0{}", crate::policy::element_nonce(dom, n)), text }
}

/// What says if the source of a sheet changed: the facts of the element that the page reads (`head`), and the text of
/// a `style` element or of a sheet of a script. The page parses the sheet from this text, also after a refusal of
/// the document (`Core::waiting_sheets`). The rules of a script are one object with `RuleTexts::text`: a sheet with
/// such rules has no copy of its text here.
#[derive(Clone, PartialEq)]
struct SheetKey {
    head: String,
    text: Rc<str>,
}

/// The rules and the media queries that a script gave to the sheet of a `link` element.
type EditedText = (Rc<str>, String);

/// A `style` element or a `link` element that has a sheet now, as `Core::collect` reads it.
struct SheetElement {
    node: NodeId,
    media: String,
    link: Option<LinkSource>,
    key: SheetKey,
    /// The index of the sheet in the list before the change, if the element or a shadow tree had a sheet with this key.
    was: Option<usize>,
}

/// A `style` element or a `link` element with its sheet. The key says if the source changed.
pub(crate) struct DocSheet {
    node: NodeId,
    key: SheetKey,
    slot: usize,
    /// The slot of the file of a `link` element. It is `slot`, until a script changes the rules: then `slot` has
    /// the rules of `edited`, and the slot of the file has no parsed form (`Core::rest_file`).
    file: Option<usize>,
    edited: Option<EditedText>,
    /// The shadow root of the shadow tree that has the element. `None` for an element of the document tree.
    scope: Option<NodeId>,
    /// The scoping root of an `@scope` rule without a start: the parent element of the element. For an adopted
    /// sheet, and for an element at the top of a shadow tree, it is the root element or the host.
    owner: Option<NodeId>,
    /// The `title` attribute of the element when the sheet came (CSSOM, section 6.1, "title"), and the `alternate`
    /// keyword of a `link` element. A later change of the attribute does not change the sheet, as in Chrome.
    title: Rc<str>,
    alternate: bool,
    /// The sheet is in the list of the document but does not apply: it is in another style sheet set
    /// (`Core::apply_sheet_sets`).
    off: bool,
}

/// The style sheet sets of a document (CSSOM, section 6.2, "Style sheet collections").
#[derive(Default)]
pub(crate) struct SheetSets {
    /// The preferred CSS style sheet set name: the title of the first sheet with a title that is not an alternative
    /// sheet, or the value of the last `<meta http-equiv=default-style>`. It does not change when that sheet goes away.
    preferred: Option<Rc<str>>,
    /// The `content` of the last `<meta http-equiv=default-style>` that the page read. A new value sets the preferred name.
    meta: Option<String>,
}

pub(crate) enum Pending {
    /// The document of a navigation. `crate::navigate` keeps its bytes and handles its events.
    Document,
    /// A style sheet for a slot. `media` applies to all its rules. `depth` is the number of `@import` steps.
    /// `layers` are the cascade layers that the `@import` rule gives to the sheet.
    Sheet { slot: usize, media: Vec<Rc<str>>, depth: u32, layers: ImportLayers },
    Image,
    /// The index of the script in `Page::scripts`.
    Script(usize),
    /// A file of a module that the engine asked for. The text is the URL that the engine asked for.
    Module(String),
    /// The font file of a face of the document: of an `@font-face` rule, or of a `FontFace` of a script
    /// (`crate::font`).
    Font(crate::font::FaceId),
    /// An icon of the page that the host asked for (`Page::request_icon`), with the size that it wants.
    Icon(u32),
    /// A part of the file of a media element, from the byte `from` (`crate::media`).
    Media { player: crate::host::PlayerId, from: u64, video: bool },
    /// The file of a `track` element, with its number in `js/media.js`.
    Track(u32),
}

/// The files of the modules of all documents of a page. The module loader of the engine and the page share it.
/// Each document has its own files and its own import maps: a document of one origin must not give a module or
/// an import map to a document of another origin. `current` is the identity of the document whose script runs
/// (`Core::doc_id`); `Page::lend` and `dom::sync_core` write it.
#[derive(Default)]
pub(crate) struct AllModuleFiles {
    pub(crate) current: u64,
    /// The policies of the document `current`: they decide if a module with a `data:` URL can load.
    pub(crate) csp: Rc<crate::csp::Policies>,
    scopes: HashMap<u64, ModuleFiles>,
}

impl AllModuleFiles {
    fn scope(&mut self) -> &mut ModuleFiles {
        self.scopes.entry(self.current).or_default()
    }
    pub(crate) fn forget(&mut self, doc: u64) {
        self.scopes.remove(&doc);
    }
}

/// The files of the modules of one document.
#[derive(Default)]
pub(crate) struct ModuleFiles {
    /// The key is the URL that the engine asked for. The value has the URL after redirects and the bytes, or the
    /// reason of the failure.
    files: HashMap<String, Result<(String, Vec<u8>), String>>,
    /// The URLs that the engine asked for and that the page did not request yet, with the nonce of the request.
    wanted: Vec<(String, String)>,
    /// The nonce of the scripts with a nonce, by URL: the requests for the modules that they import have it too
    /// (HTML Standard, "descendant script fetch options").
    nonces: HashMap<String, String>,
    /// The URLs that the engine asked for.
    asked: std::collections::HashSet<String>,
    /// The `imports` of the import maps of the document.
    imports: SpecifierMap,
    /// The `scopes` of the import maps of the document: the URL of a scope, or the start of a URL that ends with
    /// `/`, and the map for the modules in it. The largest URL is first.
    scopes: Vec<(String, SpecifierMap)>,
}

/// A specifier map of an import map: a specifier, or the start of a specifier that ends with `/`, and the URL in
/// its place. An entry without a URL blocks the specifier. The largest key is first, thus the longest start
/// that matches is the first one that matches.
type SpecifierMap = Vec<(String, Option<String>)>;

/// Adds an entry to a specifier map. An entry that the map has already wins: a later import map does not change
/// the URL of a specifier.
fn add_specifier(map: &mut SpecifierMap, key: &str, address: Option<&str>) {
    if let Err(at) = map.binary_search_by(|(k, _)| key.cmp(k)) {
        map.insert(at, (key.to_string(), address.map(str::to_string)));
    }
}

/// A specifier that starts with `/`, `./`, or `../` is a URL relative to `base`; each other specifier is a URL
/// only if it is an absolute URL (HTML, "resolve a URL-like module specifier").
fn url_like_specifier(specifier: &str, base: &Url) -> Option<Url> {
    if specifier.starts_with('/') || specifier.starts_with("./") || specifier.starts_with("../") {
        return Url::parse(specifier, Some(base)).ok();
    }
    Url::parse(specifier, None).ok()
}

/// The entry of a specifier map for a specifier (HTML, "resolve an imports match"). `Ok(None)` says that the
/// map has no entry.
fn imports_match(normalized: &str, as_url: Option<&Url>, map: &SpecifierMap) -> Result<Option<String>, String> {
    for (key, address) in map {
        let exact = key == normalized;
        if !exact && !(key.ends_with('/') && normalized.starts_with(key.as_str()) && as_url.is_none_or(Url::is_special)) {
            continue;
        }
        let Some(address) = address else {
            return Err(format!("the import map has no URL for '{key}'"));
        };
        if exact {
            return Ok(Some(address.clone()));
        }
        let url = Url::parse(address, None).and_then(|a| Url::parse(&normalized[key.len()..], Some(&a))).map(|u| u.href());
        return match url {
            // The rest of the specifier must not go out of the directory of the entry (`kit/../secret.js`).
            Ok(url) if url.starts_with(address.as_str()) => Ok(Some(url)),
            _ => Err(format!("the import map gives no URL in '{address}'")),
        };
    }
    Ok(None)
}

impl ModuleFiles {
    /// The URL of a module specifier (HTML, "resolve a module specifier"): the scopes of the import maps that
    /// contain the referrer first, then the `imports`, then the specifier as a URL. A specifier that is not a
    /// URL and that no map has is an error.
    fn resolve(&self, referrer: &str, specifier: &str) -> Result<String, String> {
        let base = Url::parse(referrer, None).map_err(|_| format!("the URL of the importer '{referrer}' is not valid"))?;
        let as_url = url_like_specifier(specifier, &base);
        let normalized = as_url.as_ref().map_or_else(|| specifier.to_string(), Url::href);
        let base = base.href();
        let scopes = self.scopes.iter().filter(|(scope, _)| *scope == base || (scope.ends_with('/') && base.starts_with(scope.as_str())));
        for map in scopes.map(|(_, map)| map).chain([&self.imports]) {
            if let Some(url) = imports_match(&normalized, as_url.as_ref(), map)? {
                return Ok(url);
            }
        }
        match as_url {
            Some(_) => Ok(normalized),
            None => Err("the specifier is not a URL, and no import map has it; a relative specifier starts with '/', './', or '../'".to_string()),
        }
    }
}

impl AllModuleFiles {
    /// The URL of a module specifier for the document `doc` (`import.meta.resolve`). The module loader gives the same URL.
    pub(crate) fn resolve(&mut self, doc: u64, referrer: &str, specifier: &str) -> Result<String, String> {
        self.current = doc;
        self.scope().resolve(referrer, specifier)
    }
}

impl Pending {
    pub(crate) fn kind(&self) -> ResourceKind {
        match self {
            Pending::Document => ResourceKind::Document,
            Pending::Sheet { .. } => ResourceKind::StyleSheet,
            Pending::Image | Pending::Icon(_) => ResourceKind::Image,
            Pending::Script(_) | Pending::Module(_) => ResourceKind::Script,
            Pending::Font(_) => ResourceKind::Font,
            Pending::Media { video: true, .. } => ResourceKind::Video,
            Pending::Media { .. } => ResourceKind::Audio,
            Pending::Track(_) => ResourceKind::Track,
        }
    }

    /// True for a file that the `load` event does not wait for as a request. A media element has its own flag
    /// (`Core::media_delays`).
    pub(crate) fn is_media(&self) -> bool {
        matches!(self, Pending::Media { .. } | Pending::Track(_))
    }
}

pub(crate) struct Load {
    pub(crate) what: Pending,
    pub(crate) url: String,
    pub(crate) data: Vec<u8>,
    /// The URL of the request that is open now. It differs from `url` after a redirect.
    pub(crate) fetch_url: String,
    /// The number of redirects that the page followed for this resource.
    pub(crate) redirects: u32,
    /// The status of the response.
    pub(crate) status: u16,
    /// True if the URL of the request, the target of a redirect, or the URL of the response has another origin
    /// than the document. The page does no CORS check, so the document must not read such a resource
    /// (the origin-clean flag of a canvas, `crate::js::canvas`).
    pub(crate) foreign: bool,
    /// The CORS mode of the `crossorigin` attribute of the element: `None` without the attribute, `Some(true)`
    /// for `use-credentials`, and `Some(false)` for each other value.
    pub(crate) cors: Option<bool>,
    /// The integrity metadata of the element (the `integrity` attribute), or empty.
    pub(crate) integrity: String,
    /// The referrer policy of the `referrerpolicy` attribute of the element, if it has one.
    pub(crate) policy: Option<crate::navigate::ReferrerPolicy>,
    /// The value of `Sec-Fetch-Site` of the requests before a redirect (`crate::navigate::Relation`).
    pub(crate) site: crate::navigate::Relation,
    /// The facts for the policies of the document (`LoadOptions`).
    pub(crate) nonce: String,
    pub(crate) parser_inserted: bool,
    pub(crate) image_set: bool,
    /// The entry of the performance timeline for the resource.
    pub(crate) timing: Option<Box<crate::resource_timing::Record>>,
    /// The part of the Blob budget for the copy of the bytes of a `blob:` URL: many elements can have the same URL.
    pub(crate) copy: Option<crate::budget::Charge>,
    /// `LoadOptions::lazy`.
    pub(crate) lazy: bool,
}

/// What an element says about the request for its resource. `cors`, `integrity`, and `policy`: see `Load`.
#[derive(Clone, Default)]
pub(crate) struct LoadOptions {
    pub(crate) cors: Option<bool>,
    pub(crate) integrity: String,
    pub(crate) policy: Option<crate::navigate::ReferrerPolicy>,
    /// The nonce of the element (`crate::policy::element_nonce`).
    pub(crate) nonce: String,
    /// True if the HTML parser made the script element.
    pub(crate) parser_inserted: bool,
    /// True if the image comes from `srcset` or from a `picture` element.
    pub(crate) image_set: bool,
    /// `initiatorType` of the entry of the performance timeline, or empty for the usual type of the resource.
    pub(crate) initiator: &'static str,
    /// The document does not show its content before it has the resource.
    pub(crate) blocking: bool,
    /// The resource has no entry in the performance timeline.
    pub(crate) hidden: bool,
    /// The load of a lazy element (`crate::lazy`): it does not delay the `load` event of the document.
    pub(crate) lazy: bool,
}

/// What `drawImage` and `createPattern` of a canvas get for an `img` element.
pub(crate) enum CanvasImage {
    /// The element has no image, or the image is not complete.
    None,
    /// The image did not load, or it did not decode.
    Broken,
    /// The image of the page with this id. The size is in pixels; for an SVG file it is the natural size in CSS
    /// pixels. `density` is the number of pixels for each CSS pixel. `clean` is false for an image from another
    /// origin.
    Ready { id: ImageId, width: u32, height: u32, density: f32, clean: bool },
}

/// The state of the image of one URL.
pub(crate) enum ImageState {
    Loading,
    Failed,
    Ready(ImageInfo),
}

/// The states of the images of a document by their URLs.
#[derive(Default)]
pub(crate) struct ImageUrls {
    /// The images that load and the ones that are ready.
    states: HashMap<String, ImageState>,
    /// The hashes of the URLs of the images that failed. A `data:` URL can have many bytes, and no limit counts the URL of
    /// an image without a file.
    failed: HashSet<u64>,
    /// The hashes of the URLs that a script gave to an `img` element. Such an element can be outside of the tree.
    scripted: HashSet<u64>,
}

impl ImageUrls {
    fn hash(&self, url: &str) -> u64 {
        std::hash::BuildHasher::hash_one(self.states.hasher(), url)
    }

    pub fn get(&self, url: &str) -> Option<&ImageState> {
        let state = self.states.get(url);
        if state.is_none() && !self.failed.is_empty() && self.failed.contains(&self.hash(url)) {
            return Some(&ImageState::Failed);
        }
        state
    }

    fn insert(&mut self, url: &str, state: ImageState) {
        if matches!(state, ImageState::Failed) {
            self.states.remove(url);
            self.failed.insert(self.hash(url));
        } else {
            self.states.insert(url.to_string(), state);
        }
    }

    /// The images of the document that are ready.
    pub fn ready(&self) -> impl Iterator<Item = (&str, ImageInfo)> {
        self.states.iter().filter_map(|(url, state)| if let ImageState::Ready(info) = state { Some((&**url, *info)) } else { None })
    }
}

/// What a hit test reads besides the point (`Core::hit_facts`).
#[derive(PartialEq)]
pub(crate) struct HitFacts {
    version: u64,
    layout: u64,
    styles: u64,
    scrolls: u64,
    scroll: Point,
    view: crate::visual::View,
}

/// A box on the path from the viewport to a point.
struct Hit {
    node: Option<NodeId>,
    /// The range of the scroll offset of a scroll container.
    range: Option<crate::paint::build::ScrollRange>,
}

pub(crate) struct Timer {
    pub id: u32,
    pub due: f64,
    /// The interval of `setInterval`.
    pub repeat: Option<f64>,
    pub nesting: u32,
}

/// A thing that a script asked for and that the page does after the current task.
pub(crate) enum Action {
    /// The activation behavior of an element that got a `click` event that no listener canceled. True: the user clicked.
    Activate(NodeId, bool),
    /// The activation behavior of a link with a `download` attribute and a `blob:` URL: the file is here already.
    SaveBlob(Box<crate::download::BlobFile>),
    /// `showPicker()` of a control. The call used the action of the user.
    ShowPicker(NodeId),
    /// A form that a script or the user submitted: the request has the entries of the form at that time (`forms::submit`).
    /// `target` is a frame (`frames::target_frame`).
    Send { form: NodeId, target: Option<u32>, request: Box<NavRequest> },
    /// `location.href = url`, `location.assign(url)`, and `location.replace(url)`. `hash`: `location.hash = text`,
    /// which does nothing if the document has the fragment already.
    Navigate { url: String, replace: bool, hash: bool, start: crate::navigate::NavStart },
    /// `location.reload()`. True: the document had its `navigate` event already (`navigation.reload()`).
    Reload(bool),
    /// `document.open()`: the navigation that waits for its response ends.
    EndNavigation,
    /// `history.go(delta)`.
    Traverse(i32),
    /// The `content` of a `meta` element with `http-equiv="refresh"` that a script put into the document.
    Refresh(String),
    /// A traversal of the Navigation API to the place with this name (`EntryFacts::key`). True as for `Reload`.
    TraverseTo(u128, bool),
    /// The end of a navigation that a listener of `navigate` took (`Page::nav_settled`).
    NavSettled { scroll: Option<bool>, focus: bool },
    /// `window.stop()`.
    Stop,
    /// `history.pushState`, `history.replaceState`, and the navigations to a fragment and in the document of the
    /// Navigation API. `reveal`: the target of the fragment is in content that an element hides, and the page shows it
    /// and scrolls to it after the task (`Page::reveal`).
    PushState { entry: Rc<crate::navigate::HistoryEntry>, replace: bool, fragment: bool, reveal: bool },
    /// `window.open(url, name)`. The sandbox is the sandbox of the entry document if a script of another frame
    /// called the function (`parent.open()`).
    Open(String, String, Option<Sandbox>),
    /// A navigation of another frame through its cross-origin window. The page checks it (`Page::may_navigate`).
    NavigateFrame { frame: u32, url: String, replace: bool },
    /// `window.close()`.
    Close,
    /// `window.print()`.
    Print,
    /// A control that is not valid, for `reportValidity()` or for a submission: the page shows the message. The host gets
    /// the problem of a submission.
    ReportValidity(NodeId, Option<crate::forms::ValidationProblem>, String),
}

/// The parts of the `sandbox` attribute of a frame that the page enforces. A true field forbids the thing.
/// The frames in a frame get the limits of that frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Sandbox {
    /// The frame has a `sandbox` attribute, or a frame around it has one.
    pub present: bool,
    /// The document has an opaque origin: the attribute has no `allow-same-origin`.
    pub origin: bool,
    /// The scripts of the document do not run: the attribute has no `allow-scripts`.
    pub scripts: bool,
    pub forms: bool,
    pub top_navigation: bool,
    /// `allow-top-navigation-by-user-activation`: a navigation of the top frame needs a user activation.
    pub top_with_activation: bool,
    pub modals: bool,
    pub popups: bool,
    /// A new view of the document must have the same flags: the attribute has no
    /// `allow-popups-to-escape-sandbox`. The page has one view, so it does not open such a view.
    pub popups_keep: bool,
    /// The "sandboxed custom protocols navigation" flag: the attribute has none of `allow-popups`,
    /// `allow-top-navigation`, and `allow-top-navigation-to-custom-protocols`. The document of a frame does not
    /// give a URL of another scheme to the host (`Page::hand_to_host`).
    pub custom_protocols: bool,
    /// The document asks the host for no download: the attribute has no `allow-downloads`.
    pub downloads: bool,
}

impl Sandbox {
    /// The flags with each limit on.
    pub(crate) fn all() -> Sandbox {
        Sandbox { present: true, origin: true, scripts: true, forms: true, top_navigation: true, top_with_activation: true, modals: true, popups: true, popups_keep: true, custom_protocols: true, downloads: true }
    }

    /// Reads the attribute. No attribute gives the limits of the frame around this frame.
    pub(crate) fn parse(value: Option<&str>, inherited: Sandbox) -> Sandbox {
        let Some(value) = value else { return inherited };
        let has = |token: &str| value.split_ascii_whitespace().any(|t| t.eq_ignore_ascii_case(token));
        let top = !has("allow-top-navigation");
        Sandbox {
            present: true,
            origin: inherited.origin || !has("allow-same-origin"),
            scripts: inherited.scripts || !has("allow-scripts"),
            forms: inherited.forms || !has("allow-forms"),
            top_navigation: inherited.top_navigation || (top && !has("allow-top-navigation-by-user-activation")),
            top_with_activation: inherited.top_with_activation || top,
            modals: inherited.modals || !has("allow-modals"),
            popups: inherited.popups || !has("allow-popups"),
            popups_keep: inherited.popups_keep || !has("allow-popups-to-escape-sandbox"),
            custom_protocols: inherited.custom_protocols || !(has("allow-popups") || !top || has("allow-top-navigation-to-custom-protocols")),
            downloads: inherited.downloads || !has("allow-downloads"),
        }
    }
}

/// The origin of a document. Two documents can read each other only if `same` is true for their origins.
/// The origin does not change while the document lives: `document.domain` has no setter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DocOrigin {
    /// The scheme, the host, and the port of an HTTP URL, as text.
    Tuple(String),
    /// An opaque origin with its identity. The identity 0 is the origin of a document that the page unloaded:
    /// it is the same as no origin.
    Opaque(u64),
}

impl DocOrigin {
    /// The origin of a document with this URL. `id` is the identity of an opaque origin.
    pub(crate) fn of_url(url: &str, id: u64) -> DocOrigin {
        match Url::parse(url, None).map(|u| u.origin()) {
            Ok(origin) if !origin.is_opaque() => DocOrigin::Tuple(origin.serialize()),
            _ => DocOrigin::Opaque(id),
        }
    }

    pub(crate) fn same(&self, other: &DocOrigin) -> bool {
        match (self, other) {
            (DocOrigin::Tuple(a), DocOrigin::Tuple(b)) => a == b,
            (DocOrigin::Opaque(a), DocOrigin::Opaque(b)) => a == b && *a != 0,
            _ => false,
        }
    }

    /// The serialization: `null` for an opaque origin.
    pub(crate) fn serialize(&self) -> String {
        match self {
            DocOrigin::Tuple(text) => text.clone(),
            DocOrigin::Opaque(_) => "null".to_string(),
        }
    }
}

/// A message of `postMessage` from a document to the window of a frame with another origin. The data is text:
/// no object goes from one origin to the other.
pub(crate) struct CrossMessage {
    pub to: u32,
    pub from: u32,
    /// The origin of the sender, as `MessageEvent.origin` gives it.
    pub origin: String,
    /// The origin that the receiver must have. `None`: each origin (`*`).
    pub target_origin: Option<DocOrigin>,
    pub data: String,
    /// The part of the budget of the page for the messages that wait (`worker::Hub::memory`).
    pub _charge: crate::budget::Charge,
}

/// One `iframe` element of a document that a frame shows, and its frame. The frame of the page (the top frame)
/// has the id 0 and no record.
/// A navigation that waits until the page handles no event (`Page::run_later`).
pub(crate) struct Later {
    /// The frame that navigates.
    pub(crate) frame: u32,
    pub(crate) request: NavRequest,
    pub(crate) kind: NavKind,
    /// The document that asked.
    pub(crate) asker: Asker,
    /// True if the document that asked is the document of the frame that navigates.
    pub(crate) own: bool,
    /// A form submission: each newer navigation of the frame takes its place (HTML Standard, "plan to navigate").
    pub(crate) planned: bool,
}

/// The identity of a document that asked for a navigation.
pub(crate) struct Asker {
    pub(crate) doc: u64,
    pub(crate) origin: DocOrigin,
    /// The URL that gives the origin (`Core::origin_url`).
    pub(crate) origin_url: String,
    /// The URL of the document for the `Referer` header, the `Origin` header, and the `SameSite` rule of the
    /// request. A document with an `about:` URL gives the URL that gives its origin.
    pub(crate) url: String,
    /// The referrer policy of the request: the policy of the document, or of the element that asked.
    pub(crate) policy: crate::navigate::ReferrerPolicy,
    /// The Content Security Policies of the document. A document without a response gets a copy of them.
    pub(crate) csp: Rc<crate::csp::Policies>,
    /// The sandbox of the document forbids a download (`Sandbox::downloads`).
    pub(crate) no_downloads: bool,
    /// The user did something in the document in the last time.
    pub(crate) active: bool,
}

/// The document that asked for a navigation, for its request and for a download that it becomes.
#[derive(Clone, Debug)]
pub(crate) struct Initiator {
    /// `Asker::url`.
    pub(crate) url: String,
    pub(crate) policy: crate::navigate::ReferrerPolicy,
    /// The document has an opaque origin.
    pub(crate) opaque: bool,
    pub(crate) no_downloads: bool,
    pub(crate) active: bool,
}

/// What a document without a response (`about:blank`, `about:srcdoc`, a `data:` URL) gets from the document that
/// asked for it: the origin, the URL that gives the origin, and the Content Security Policies.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Creator {
    pub(crate) origin: DocOrigin,
    pub(crate) origin_url: String,
    pub(crate) csp: Rc<crate::csp::Policies>,
}

impl Asker {
    pub(crate) fn initiator(&self) -> Initiator {
        Initiator { url: self.url.clone(), policy: self.policy, opaque: matches!(self.origin, DocOrigin::Opaque(_)), no_downloads: self.no_downloads, active: self.active }
    }

    pub(crate) fn creator(&self) -> Creator {
        Creator { origin: self.origin.clone(), origin_url: self.origin_url.clone(), csp: self.csp.clone() }
    }
}

pub(crate) struct FrameRec {
    pub id: u32,
    /// The id of the frame whose document has the element.
    pub parent: u32,
    /// The realm of the document of the frame. `None`: the frame shows nothing (the page did not load its URL).
    pub realm: Option<u16>,
    pub element: NodeId,
    /// The handles keep the element and the global object of the frame in the heap while the record exists.
    pub(crate) element_root: Handle,
    pub(crate) global_root: Option<Handle>,
    /// The number of frames around this frame.
    pub depth: u32,
    /// The `src` and `srcdoc` attributes that the page loaded last. `None`: the page did not start the load.
    pub(crate) key: Option<(Option<String>, Option<String>)>,
    /// The `src` and `srcdoc` attributes when the page made the first document of the frame before the load
    /// (`frames::ensure_initial_realm`; a script read `contentWindow`). That document is the document of the
    /// insertion only while the attributes stay the same (`Page::load_frame`).
    pub(crate) first_key: Option<(Option<String>, Option<String>)>,
    /// The name of the window: the `name` attribute of the element, or the name that a script gave to `window.name`.
    /// A `target` attribute and `window.open` find the frame with it.
    pub(crate) name: String,
    pub(crate) name_charge: Option<crate::budget::Charge>,
    /// The `name` attribute that the page read last.
    pub(crate) attr_name: String,
    /// Why the frame never loads a document: it is too deep, or the page has too many frames.
    pub(crate) never: Option<&'static str>,
    /// True if a foreign document has the element (`frames::foreign_document`). The foreign frames are at most
    /// one half of the frames of a page.
    pub(crate) foreign: bool,
    /// The origin of the document that has the element, and the URL that gives that origin. A document with the
    /// URL `about:blank` or `about:srcdoc` takes them. The document of the parent does not change while the
    /// record exists.
    pub(crate) parent_origin: DocOrigin,
    pub(crate) parent_origin_url: String,
    /// True if the document of the parent is in a third-party context (see `FrameCore::third_party`).
    pub(crate) parent_third_party: bool,
    /// The policies and the identity of the document of the parent: `frame-src` decides about each URL of the frame.
    pub(crate) parent_csp: Rc<crate::csp::Policies>,
    pub(crate) parent_home: crate::worker::Home,
    /// The name of the frame for the session history of its parent document (`navigate::FrameName`): a traversal
    /// that makes the document again gives the frame with the same name its session history again
    /// (`navigate::SavedFrame`). `None` for a frame that a script made: it gets no session history again.
    pub(crate) history_name: Option<crate::navigate::FrameName>,
}

/// The largest number of frames around a frame.
pub(crate) const MAX_FRAME_DEPTH: u32 = 8;

/// The largest number of frames of a page that a host can set (`Page::set_frame_limit`).
pub(crate) const MAX_FRAMES: usize = 256;

/// The largest number of frames of a page, if the host sets no other number. Each frame has a realm, and a
/// realm is expensive on a small device (owner decision, 2026-12-11; the number waits for a measurement on a device).
pub(crate) const DEFAULT_FRAMES: usize = 32;

/// The time in milliseconds for which a user activation permits a navigation of the top frame.
pub(crate) const ACTIVATION_MS: f64 = 5000.0;

/// The facts of a document that the kept intrinsic widths read (`layout::kept`). A change of one clears them.
pub(crate) struct KeptFacts {
    device: Device,
    quirks: QuirksMode,
    direction: crate::style::Direction,
    fonts: Rc<Vec<crate::font::LoadedFace>>,
}

impl KeptFacts {
    fn same(&self, other: &KeptFacts) -> bool {
        self.device == other.device && self.quirks == other.quirks && self.direction == other.direction && Rc::ptr_eq(&self.fonts, &other.fonts)
    }
}

/// The nodes whose boxes can be different from the boxes of the kept box tree, from the changes of the tree
/// (`tree::update`). The elements with a new style are in the style log of the document (`dom::StyleLog`).
#[derive(Default)]
pub(crate) struct BoxChanges {
    nodes: Vec<NodeId>,
    /// Each node can be different.
    all: bool,
}

impl BoxChanges {
    /// The most nodes in the list. With more, a new box tree costs less.
    const MAX: usize = 1024;

    fn add(&mut self, n: NodeId) {
        if self.nodes.len() < Self::MAX {
            self.nodes.push(n);
        } else {
            self.all = true;
        }
    }
}

/// Declares the part of `Core` that belongs to one document. Each frame has one. The fields of the frame of the
/// current realm are in `Core`; `Core::swap_frame` exchanges them with a `FrameCore` (see `dom::FrameEntry`).
macro_rules! frame_core {
    ($($name:ident: $ty:ty = $init:expr,)*) => {
        pub(crate) struct FrameCore {
            $(pub(crate) $name: $ty,)*
        }
        impl Default for FrameCore {
            fn default() -> FrameCore {
                FrameCore { $($name: $init,)* }
            }
        }
        impl Core {
            pub(crate) fn swap_frame(&mut self, f: &mut FrameCore) {
                $(std::mem::swap(&mut self.$name, &mut f.$name);)*
                // The Text interface gives its queries the web fonts of the document of the current frame.
                self.hosts.text.get_mut().set_faces(self.fonts.loaded());
            }
        }
    };
}

frame_core! {
    frame_id: u32 = 0,
    worker_id: u32 = 0,
    dead: bool = false,
    doc_id: u64 = 0,
    random_seed: Option<u64> = None,
    origin: DocOrigin = DocOrigin::Opaque(0),
    origin_source: Option<String> = None,
    third_party: bool = false,
    revalidate: bool = false,
    activated: f64 = f64::NEG_INFINITY,
    manual_scroll: bool = false,
    clipboard_writes: u32 = 0,
    print_asked: bool = false,
    ignore_writes: u32 = 0,
    ignore_opens: bool = false,
    opens: u64 = 0,
    report_load: bool = false,
    reload_url: Option<(String, String)> = None,
    constructing: Vec<(NodeId, u64)> = Vec::new(),
    submitting: Vec<(NodeId, u64)> = Vec::new(),
    clicking: Vec<(NodeId, u64)> = Vec::new(),
    task_number: u64 = 0,
    fallback_base: Option<String> = None,
    sandbox: Sandbox = Sandbox::default(),
    frames_version: Option<u64> = None,
    trampoline: Value = Value::UNDEFINED,
    phase: Phase = Phase::Complete,
    scripts: Vec<Script> = Vec::new(),
    waiting: Option<usize> = None,
    module_wait: Option<usize> = None,
    deferred: VecDeque<usize> = VecDeque::new(),
    in_order: VecDeque<usize> = VecDeque::new(),
    load_reported: bool = true,
    has_focus: bool = false,
    shown: Option<crate::scroll::Shown> = None,
    script_focus: bool = false,
    viewport: Viewport = Viewport { width: 300.0, height: 150.0, device_pixel_ratio: 1.0 },
    url: String = String::new(),
    base_url: String = String::new(),
    url_memo: RefCell<crate::navigate::UrlMemo> = Default::default(),
    title: String = String::new(),
    quirks: QuirksMode = QuirksMode::NoQuirks,
    slots: Vec<SheetSlot> = Vec::new(),
    free_slots: Vec<usize> = Vec::new(),
    stale: Vec<usize> = Vec::new(),
    file_count: usize = 0,
    edited_imports: bool = false,
    doc_sheets: Vec<DocSheet> = Vec::new(),
    sheet_sets: SheetSets = SheetSets::default(),
    loads: HashMap<RequestId, Load> = HashMap::new(),
    outbox: Vec<(RequestId, String, ResourceKind)> = Vec::new(),
    image_urls: ImageUrls = ImageUrls::default(),
    image_owner: Option<Rc<Owner>> = None,
    tainted_images: HashSet<String> = HashSet::new(),
    shape_rows: ShapeRowsCache = HashMap::new(),
    canvas_seen: u64 = 0,
    fragment: Option<Fragment> = None,
    derived: Vec<tree::Derived> = Vec::new(),
    kept_boxes: Option<tree::Boxes> = None,
    boxes_bytes: usize = 0,
    boxes_charge: Option<crate::budget::Charge> = None,
    box_changes: BoxChanges = BoxChanges::default(),
    box_facts: Option<(Rc<RuleSet>, String)> = None,
    boxes_version: u64 = 0,
    layout_charge: Option<crate::budget::Charge> = None,
    styles: Option<Rc<crate::count::Counter>> = None,
    styles_told: usize = 0,
    widths: crate::layout::kept::KeptWidths = Default::default(),
    kept_facts: Option<KeptFacts> = None,
    kept_charge: Option<crate::budget::Charge> = None,
    boxes: std::cell::OnceCell<(crate::layout::boxes::Boxes, crate::budget::Charge)> = std::cell::OnceCell::new(),
    list_charge: Option<crate::budget::Charge> = None,
    layout_refused: bool = false,
    read_refused: bool = false,
    sheets_out: bool = false,
    sheets_cut: bool = false,
    refused_room: Option<usize> = None,
    layout_quiet: bool = false,
    collect_wanted: bool = false,
    collected: bool = false,
    list_refused: bool = false,
    list: DisplayList = DisplayList::default(),
    content: Size = Size::default(),
    has_sticky: bool = false,
    sticky_memo: RefCell<Option<StickyMemo>> = RefCell::new(None),
    boxes_memo: RefCell<Option<BoxesMemo>> = RefCell::new(None),
    controls: RefCell<ElementList> = Default::default(),
    frame_elements: RefCell<ElementList> = Default::default(),
    anchors: crate::layout::anchor::States = Default::default(),
    new_anchors: Option<crate::layout::anchor::States> = None,
    scroll: Point = Point::default(),
    scroll_range: crate::paint::build::ScrollRange = Default::default(),
    scroll_areas: HashMap<NodeId, crate::paint::build::ScrollRange> = HashMap::new(),
    around: HashMap<NodeId, crate::shape::Boxes> = HashMap::new(),
    text_ranges: HashMap<NodeId, crate::paint::build::ScrollRange> = HashMap::new(),
    style_dirty: bool = false,
    layout_dirty: bool = false,
    paint_dirty: bool = false,
    paint_ids: bool = false,
    dirty: bool = false,
    seen_tree: Option<u64> = None,
    rules: Option<Rc<RuleSet>> = None,
    registered: Vec<Kept<crate::css::registered::Registration>> = Vec::new(),
    registered_charges: Vec<crate::budget::Charge> = Vec::new(),
    scope_rules: Scopes = Scopes::default(),
    containers: crate::css::container::Containers = Default::default(),
    bars: crate::bars::Bars = Default::default(),
    bars_stale: bool = false,
    looks: crate::bars::Looks = Default::default(),
    style_fonts: Rc<Vec<crate::font::LoadedFace>> = Default::default(),
    control_items: HashMap<NodeId, Vec<DisplayItem>> = HashMap::new(),
    animator: crate::animate::Animator = Default::default(),
    timers: std::collections::BTreeMap<u32, Timer> = Default::default(),
    timer_nesting: u32 = 0,
    frame_requested: bool = false,
    time_origin: f64 = 0.0,
    parser: Option<DocumentParser> = None,
    actions: VecDeque<Action> = VecDeque::new(),
    acting: u8 = 0,
    older_actions: usize = 0,
    dynamic_scripts: VecDeque<NodeId> = VecDeque::new(),
    starting_scripts: bool = false,
    running_in_order: bool = false,
    base_seen: Option<(u64, u64, String)> = None,
    fetches: HashMap<RequestId, js::net::FetchLoad> = HashMap::new(),
    timings: crate::resource_timing::Timings = Default::default(),
    metrics: crate::metrics::Metrics = Default::default(),
    hidden_files: crate::resource_timing::HiddenFiles = Default::default(),
    referrer: String = String::new(),
    referrer_policy: crate::navigate::ReferrerPolicy = crate::navigate::ReferrerPolicy::StrictOriginWhenCrossOrigin,
    next_policy: Option<crate::navigate::ReferrerPolicy> = None,
    last_modified: Option<i64> = None,
    next_last_modified: Option<i64> = None,
    csp: Rc<crate::csp::Policies> = Rc::default(),
    next_csp: Option<crate::csp::Policies> = None,
    base_checked: Option<(String, bool)> = None,
    encoding: &'static str = "UTF-8",
    next_encoding: Option<&'static str> = None,
    nav_state: Option<Rc<crate::navigate::HistoryState>> = None,
    history: crate::navigate::HistoryView = Default::default(),
    target: Option<NodeId> = None,
    navigation_spent: f64 = f64::NEG_INFINITY,
    navigation: crate::navigate::Navigation = Default::default(),
    history_old: Vec<std::rc::Weak<crate::navigate::HistoryState>> = Vec::new(),
    image_waiters: Vec<(NodeId, String)> = Vec::new(),
    lazy: crate::lazy::Waiting = Default::default(),
    resource_events: Vec<(NodeId, bool)> = Vec::new(),
    scrolled: ScrollTargets = Default::default(),
    scroll_ends: ScrollTargets = Default::default(),
    motion: crate::scroll::Motion = Default::default(),
    media_device: Option<Device> = None,
    media_delays: usize = 0,
    prefs: Prefs = Prefs::default(),
    schemes: crate::style::ColorSchemes = Default::default(),
    sheet_done: Vec<(usize, bool)> = Vec::new(),
    image_done: Vec<(String, bool)> = Vec::new(),
    fonts_changed: bool = false,
    fonts_watched: bool = false,
    visual: Option<(crate::visual::View, Point)> = None,
    reselect: bool = false,
    observing: bool = false,
    fonts: crate::font::FontSet = Default::default(),
    highlights: Option<(crate::highlight::Shown, crate::budget::Charge)> = None,
    layout_count: u64 = 0,
    find: Option<Box<crate::find::FrameFind>> = None,
    highlight_edits: u64 = 0,
    hidden_styles: ((u64, u64, u64), HashMap<NodeId, Rc<crate::style::ComputedStyle>>) = Default::default(),
    style_work: u64 = 0,
}

/// The largest number of `@import` steps from a sheet of the document.
const MAX_IMPORT_DEPTH: u32 = 8;
/// The largest number of actions (`Action`) that the page does after one task. The others wait for the next `pump`:
/// a listener that navigates to a fragment for each `popstate` event would not let the page end.
const MAX_ACTIONS: usize = 100;
/// The largest number of actions in one call of `pump`. Each task does the actions of its document after it, and an
/// action can make a task: the `hashchange` event of a navigation to a fragment is a task of its own. A `popstate`
/// listener that goes back and navigates to a fragment makes two actions for each one, so without this limit the work
/// of each call grows by the factor of `MAX_ACTIONS` / 3.
const MAX_PUMP_ACTIONS: usize = 10 * MAX_ACTIONS;
/// The largest number of timer callbacks in one call of `pump`, for the documents of all frames. A script can make
/// timers without a limit, and each callback is a task: without this limit, one call of `pump` runs all of them,
/// and the host does not get control back. The timers that do not run stay due for the next call.
const MAX_PUMP_TIMERS: usize = 1000;

/// The default number of interpreter steps for one task (one script, one callback of a timer, one event).
pub const DEFAULT_STEP_BUDGET: u64 = 200_000_000;
/// The steps for the fragment of a box, or for the widths of its content, in a layout that a script asks for.
const STEPS_PER_BOX: u64 = 16;
/// The steps for the new style of an element.
const STEPS_PER_STYLE: u64 = 32;
/// The most text controls with a new value whose content gets a new layout alone (`Core::relayout_controls`).
const MAX_RELAYOUT_CONTROLS: usize = 8;
/// The steps for the text of a text control that a script measures.
const TEXT_BYTES_PER_STEP: u64 = 8;
const STEPS_PER_LINE: u64 = 4;

/// The default heap limit of the documents of a page, in bytes (`Page::set_heap_limit`).
pub const DEFAULT_HEAP_LIMIT: usize = 512 << 20;

/// The default heap limit of one worker, in bytes (`Page::set_worker_heap_limit`).
pub const DEFAULT_WORKER_HEAP_LIMIT: usize = 256 << 20;

/// The memory of the heaps of a page (`Page::heap_memory`). The numbers are bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeapMemory {
    /// The heap of the documents of the page holds this number of bytes now. The number has the memory that
    /// the last collection did not free yet.
    pub bytes: usize,
    /// The largest value of `bytes` since the page made the heap: a navigation makes a new heap.
    pub peak: usize,
    /// The heap limit of the documents (`Page::set_heap_limit`). 0 means no limit.
    pub limit: usize,
    /// The part of `bytes` that the foreign documents hold: the documents of the frames whose origin is not
    /// the origin of the document of the page. The number is exact after a collection of the full heap.
    pub foreign_bytes: usize,
    /// The largest value of `foreign_bytes` since the page made the heap.
    pub foreign_peak: usize,
    /// The foreign documents hold at most this number of bytes together: one half of `limit`.
    pub foreign_limit: usize,
    /// The heaps of the workers hold this number of bytes together now.
    pub worker_bytes: usize,
    /// The largest value that the heap of one worker had. The workers that ended are not in this number.
    pub worker_peak: usize,
    /// The heap limit of one worker (`Page::set_worker_heap_limit`). 0 means no limit.
    pub worker_limit: usize,
}

type Task = Box<dyn FnOnce(&mut Vm) -> JsResult<Value>>;

/// The network of the host, behind the HTTP cache of the page (`crate::net::cache`). All clones are one network.
#[derive(Clone)]
pub(crate) struct SharedNetwork {
    network: Rc<RefCell<Box<dyn Network>>>,
    /// The events that a synchronous wait for one request read for other requests.
    backlog: Rc<RefCell<VecDeque<(RequestId, NetworkEvent)>>>,
    /// The events that the page made itself: the events of a response of the cache, and a request that failed
    /// before the network got it.
    ready: Rc<RefCell<VecDeque<(RequestId, NetworkEvent)>>>,
    layer: Rc<RefCell<crate::net::cache::Layer>>,
    /// The time of the cache is the time of day of the Clock, not the time of the scripts.
    clock: Rc<dyn Clock>,
    next_request: Rc<Cell<u32>>,
}

impl SharedNetwork {
    /// Gives a request to the cache and then to the host. A URL that is longer than `MAX_URL_LEN` fails as a
    /// network error: the URL parser refuses such a URL, but a text that is not a URL (the path of a local file)
    /// does not go through it.
    pub(crate) fn start(&mut self, id: RequestId, mut request: Request, how: CacheUse) {
        if request.url.len() > MAX_URL_LEN {
            return self.refuse(id, "the URL is longer than 2 MiB".to_string());
        }
        if let Some(reason) = crate::policy::blocked_port(&request.url) {
            return self.refuse(id, reason);
        }
        let now = self.clock.unix_time();
        let started = self.layer.borrow_mut().start(id, &mut request, how, now, &mut self.ready.borrow_mut());
        match started {
            Start::Send => self.network.borrow_mut().start(id, request),
            Start::Served => {}
            Start::ServedStale(again) => {
                let id = RequestId(self.next_request.get());
                self.next_request.set(id.0 + 1);
                self.layer.borrow_mut().refresh(id);
                self.network.borrow_mut().start(id, *again);
            }
        }
    }
    /// Ends a request that the network does not get.
    pub(crate) fn refuse(&mut self, id: RequestId, reason: String) {
        self.ready.borrow_mut().push_back((id, NetworkEvent::Error(reason)));
    }
    /// Gives a request the bytes that the page has already.
    pub(crate) fn serve(&mut self, id: RequestId, url: &str, bytes: Vec<u8>, content_type: &str) {
        let headers = if content_type.is_empty() { Vec::new() } else { vec![("content-type".to_string(), content_type.to_string())] };
        let response = NetworkEvent::Response { status: 200, url: url.to_string(), headers };
        self.ready.borrow_mut().extend([(id, response), (id, NetworkEvent::Data(bytes)), (id, NetworkEvent::Done)]);
    }
    pub(crate) fn cancel(&mut self, id: RequestId) {
        self.backlog.borrow_mut().retain(|(i, _)| *i != id);
        let before = self.ready.borrow().len();
        self.ready.borrow_mut().retain(|(i, _)| *i != id);
        let local = self.ready.borrow().len() != before;
        // The host did not get a request that the cache answered.
        if self.layer.borrow_mut().cancel(id) || !local {
            self.network.borrow_mut().cancel(id);
        }
    }
    /// Opens a network stream. It does not go through the HTTP cache. False: the port is blocked, or the host has
    /// no streams.
    pub(crate) fn open_stream(&mut self, id: RequestId, target: &crate::host::StreamTarget) -> bool {
        !crate::policy::port_is_blocked(target.port) && self.network.borrow_mut().open_stream(id, target)
    }
    /// The number of bytes that the host took. It is at most the length of `bytes`.
    pub(crate) fn write_stream(&mut self, id: RequestId, bytes: &[u8]) -> usize {
        self.network.borrow_mut().write_stream(id, bytes).min(bytes.len())
    }
    pub(crate) fn poll(&mut self) -> Option<(RequestId, NetworkEvent)> {
        let next = self.backlog.borrow_mut().pop_front();
        next.or_else(|| self.poll_fresh())
    }
    /// The next event of the cache or of the host. The events that `keep` got stay where they are.
    pub(crate) fn poll_fresh(&mut self) -> Option<(RequestId, NetworkEvent)> {
        loop {
            if let Some(next) = self.ready.borrow_mut().pop_front() {
                return Some(next);
            }
            let (id, event) = self.network.borrow_mut().poll()?;
            let now = self.clock.unix_time();
            if let Some(event) = self.layer.borrow_mut().event(id, event, now, &mut self.ready.borrow_mut()) {
                return Some((id, event));
            }
        }
    }
    /// Keeps an event for the next `poll`. A synchronous wait for one request reads the events of the others.
    pub(crate) fn keep(&mut self, id: RequestId, event: NetworkEvent) {
        self.backlog.borrow_mut().push_back((id, event));
    }
    pub(crate) fn set_cache(&mut self, cache: Option<HttpCache>) {
        self.layer.borrow_mut().cache = cache;
    }
    /// `Some` if the response of a request that the page handles now came from the cache. True: after a 304 response.
    pub(crate) fn cache_answer(&self, id: RequestId) -> Option<bool> {
        self.layer.borrow().hits.iter().find(|h| h.0 == id).map(|h| h.2)
    }
    /// The URLs of the responses that came from the cache since the last call.
    pub(crate) fn take_cache_hits(&mut self) -> Vec<(RequestId, String, bool)> {
        std::mem::take(&mut self.layer.borrow_mut().hits)
    }
}

pub(crate) struct CoreHosts {
    /// The Text interface of the host, with the web fonts of the documents (`crate::font::PageText`).
    pub(crate) text: RefCell<crate::font::PageText>,
    pub(crate) network: SharedNetwork,
    pub(crate) clock: Rc<dyn Clock>,
    pub(crate) entropy: Box<dyn Entropy>,
}

/// A list of scroll containers without duplicates, in the order of their first change. `None` is the viewport.
#[derive(Default)]
pub(crate) struct ScrollTargets {
    order: VecDeque<Option<NodeId>>,
    known: HashSet<Option<NodeId>>,
}

impl ScrollTargets {
    /// Returns false if the list had the target.
    fn add(&mut self, target: Option<NodeId>) -> bool {
        let new = self.known.insert(target);
        if new {
            self.order.push_back(target);
        }
        new
    }

    /// Returns false if the list did not have the target.
    fn remove(&mut self, target: Option<NodeId>) -> bool {
        self.order.retain(|t| *t != target);
        self.known.remove(&target)
    }

    fn take(&mut self) -> Option<Option<NodeId>> {
        let target = self.order.pop_front()?;
        self.known.remove(&target);
        Some(target)
    }
}

/// The state of the page that the native functions of the bindings use. See the comment of the module.
pub(crate) struct Core {
    pub(crate) hosts: CoreHosts,
    /// The clock of the page for its scripts (`script_time`).
    pub(crate) time: ScriptTime,
    pub(crate) dialogs: Option<Box<dyn Dialogs>>,
    // ---- Frames ----
    /// The realm of the frame whose fields are in this struct now (see `FrameCore`).
    pub(crate) realm: u16,
    /// The frames of the `iframe` elements of all documents of the page.
    pub(crate) frames: Vec<FrameRec>,
    /// `window.name` of the top window. A frame has its name in `FrameRec`.
    pub(crate) window_name: (String, Option<crate::budget::Charge>),
    pub(crate) next_frame_id: u32,
    /// The ids of the images of a document that went away. A display list can have them until the next update.
    pub(crate) stale_images: Vec<u32>,
    /// The URL of the document of the top frame when the page committed it.
    pub(crate) top_url: String,
    /// The identity of the next document.
    pub(crate) next_doc: u64,
    /// The largest number of frames of the page (`Page::set_frame_limit`).
    pub(crate) max_frames: usize,
    /// The messages of `postMessage` to a window of another origin that wait for their task.
    pub(crate) messages: Vec<CrossMessage>,
    /// The last action of the user opened a picker already (`crate::input::picker`). All frames share it.
    pub(crate) picker_spent: bool,
    /// The Fullscreen API (`crate::fullscreen`).
    pub(crate) fullscreen: crate::fullscreen::Fullscreen,
    /// The workers of the page, as the native functions see them (`crate::worker`).
    pub(crate) workers: crate::worker::Hub,
    /// The open `BroadcastChannel` objects of all global scopes of the page and their messages (`crate::broadcast`).
    pub(crate) channels: crate::broadcast::Channels,
    /// The databases of IndexedDB, and the use of them by the page (`crate::idb`).
    pub(crate) idb: crate::idb::Attachment,
    /// The locks of `navigator.locks` (`crate::locks`).
    pub(crate) locks: crate::locks::Locks,
    /// The `WebSocket` objects of all global scopes of the page, and the number of the open connections
    /// (`crate::sockets`).
    pub(crate) sockets: crate::sockets::Sockets,
    /// The id of the frame of this state: 0 for the top frame. For the state of the global scope of a worker, it is
    /// the frame of the document that made the worker.
    pub(crate) frame_id: u32,
    /// The id of the worker, if this is the state of the global scope of a worker. 0: the state of a document.
    pub(crate) worker_id: u32,
    /// True for the state of a document that the page does not show any more. `js::core` gives no state then.
    pub(crate) dead: bool,
    /// The identity of the document. No other document of the page has it, also not a later one.
    pub(crate) doc_id: u64,
    /// The seed of the function `random()` of CSS in the document.
    random_seed: Option<u64>,
    /// The origin of the document. It decides what a script of another document can reach (`crate::frames`).
    pub(crate) origin: DocOrigin,
    /// The URL that gives the origin, if it is not the URL of the document: the URL of the creator for
    /// `about:blank` and `about:srcdoc`, and `about:blank` for a document with a sandboxed origin.
    pub(crate) origin_source: Option<String>,
    /// True if a document around this document has another site. Then the requests of the document are
    /// cross-site requests for the `SameSite` attribute of cookies.
    pub(crate) third_party: bool,
    /// True if a reload shows the document: the requests for its resources validate the stored responses.
    pub(crate) revalidate: bool,
    /// The time of the Clock of the last input event of the user in this document or in a frame in it.
    pub(crate) activated: f64,
    /// `history.scrollRestoration` is `manual`.
    pub(crate) manual_scroll: bool,
    /// The calls of `navigator.clipboard.write` that wait for the values of their item (`js::editing`).
    pub(crate) clipboard_writes: u32,
    /// A script called `window.print()`, and the host did not get the request.
    pub(crate) print_asked: bool,
    /// Not 0 while a script runs that cannot write into a document whose parser ended: a script with a file that did not
    /// block the parser, or a module (HTML Standard, the "ignore-destructive-writes counter").
    pub(crate) ignore_writes: u32,
    /// The page leaves the document: `document.open` does nothing in its listeners.
    pub(crate) ignore_opens: bool,
    /// The number of calls of `document.open` that had an effect. Code that dispatched an event compares it.
    pub(crate) opens: u64,
    /// The `iframe` element of this document gets a `load` event after the task (`js/open.rs`).
    pub(crate) report_load: bool,
    /// `document.open` gave the document the URL of its caller: that URL, and the URL that a reload loads.
    pub(crate) reload_url: Option<(String, String)>,
    /// The forms whose `formdata` event runs now, with the number of the task (`js::net::constructing`).
    pub(crate) constructing: Vec<(NodeId, u64)>,
    /// The same for the events of a submission before `formdata` (`forms::submit`).
    pub(crate) submitting: Vec<(NodeId, u64)>,
    /// The elements whose `click()` runs, with the number of the task (HTML Standard, "click in progress flag").
    pub(crate) clicking: Vec<(NodeId, u64)>,
    /// The number of the tasks of this global scope until now. A task in slices is one task.
    pub(crate) task_number: u64,
    /// The base URL of a document whose URL is `about:blank` or `about:srcdoc`: the base URL of its parent.
    pub(crate) fallback_base: Option<String>,
    pub(crate) sandbox: Sandbox,
    /// The version of the tree at the last search for `iframe` elements.
    pub(crate) frames_version: Option<u64>,
    /// The function that runs a closure of Rust as a native function (see `Page::task`).
    pub(crate) trampoline: Value,
    pub(crate) phase: Phase,
    scripts: Vec<Script>,
    /// The script that the parser waits for.
    waiting: Option<usize>,
    /// The module record of a deferred module script whose graph the page loads now. The next deferred script
    /// waits for it.
    module_wait: Option<usize>,
    deferred: VecDeque<usize>,
    /// The scripts of [`ScriptMode::InOrder`] that did not run.
    in_order: VecDeque<usize>,
    /// False while the `iframe` element of the frame did not get the `load` event of this document.
    pub(crate) load_reported: bool,
    /// True if the keyboard goes to this frame: it is the top frame, or its `iframe` element has the focus in
    /// a frame for which this is true.
    pub(crate) has_focus: bool,
    /// The place that the last scroll to an element shows. The documents around this frame did not scroll yet.
    pub(crate) shown: Option<crate::scroll::Shown>,
    /// True if `focus()` of a script moved the focus in this task: it scrolls itself.
    pub(crate) script_focus: bool,
    /// The place holder VMs of parsers (see `DocumentParser`) that no parser uses now. A parser holds its VM
    /// in a `Box`, so the list keeps the boxes.
    #[allow(clippy::vec_box)]
    pub(crate) spares: Vec<Box<Vm>>,
    pub(crate) viewport: Viewport,
    /// The viewport that the host set: the size of the screen of the page.
    pub(crate) screen: Viewport,
    /// The height of the on-screen keyboard that covers the screen (`Page::set_keyboard_height`).
    pub(crate) keyboard: f32,
    /// A page without a viewport tag gets a wide layout viewport (`Page::set_wide_fallback`).
    pub(crate) wide: bool,
    /// The viewport tag changed the layout viewport: the window gets `resize`.
    pub(crate) viewport_changed: bool,
    /// The visual viewport of the document of the page. The other documents have none (`Core::view`).
    pub(crate) pinch: crate::visual::Pinch,
    pub(crate) url: String,
    pub(crate) base_url: String,
    /// The full URLs of the references of the styles (`navigate::UrlMemo`).
    url_memo: RefCell<crate::navigate::UrlMemo>,
    pub(crate) title: String,
    ua_sheet: Rc<Stylesheet>,
    quirks: QuirksMode,
    slots: Vec<SheetSlot>,
    /// The slots of `slots` that no sheet uses (`Core::free_slots`).
    free_slots: Vec<usize>,
    /// The slots of the sheets that the document does not have after the change that `collect` reads now. Their
    /// parsed forms go away before the parser reads the next sheet (`Core::make_room`).
    stale: Vec<usize>,
    /// The number of the last file of a sheet (`SheetFile::id`).
    file_count: usize,
    /// A script changed a sheet that a sheet of the document imports (`Core::edit_imports`).
    edited_imports: bool,
    pub(crate) doc_sheets: Vec<DocSheet>,
    pub(crate) sheet_sets: SheetSets,
    pub(crate) loads: HashMap<RequestId, Load>,
    /// The requests that the page did not give to the network yet. The page adds the headers (`Page::flush_requests`).
    pub(crate) outbox: Vec<(RequestId, String, ResourceKind)>,
    next_request: Rc<Cell<u32>>,
    /// The decoded images of the page and the files that give them.
    pub(crate) pictures: Pictures,
    /// The SVG documents of the page and their drawings. The paint asks for drawings through a shared reference.
    pub(crate) svgs: RefCell<crate::svg::inline::Store>,
    /// A number that grows when a pass of the cascade can change a style.
    pub(crate) style_version: u64,
    /// A number that grows with each change of the scroll offset of an element (`scroll_node`).
    pub(crate) scroll_moves: u64,
    /// The work of the hit tests in drawings since the last hit test of a script, in steps of a task.
    pub(crate) hit_steps: std::cell::Cell<u64>,
    /// The `use` element that the last hit test found, and the link around the shape at the point in the copy.
    pub(crate) copied_link: std::cell::Cell<Option<(NodeId, NodeId)>>,
    /// The gaps of the underlines of the page.
    pub(crate) ink: RefCell<crate::paint::decoration::InkCache>,
    image_urls: ImageUrls,
    /// The document of this frame as the owner of its images (`Core::image_owner`).
    image_owner: Option<Rc<Owner>>,
    /// The URLs of the images whose bytes came from another origin (`Load::foreign`).
    tainted_images: HashSet<String>,
    shape_rows: ShapeRowsCache,
    /// The value of `canvas_epoch` at the last paint of this frame.
    canvas_seen: u64,
    /// A number that grows when the bitmap of a canvas of the page changes. All frames share it.
    pub(crate) canvas_epoch: u64,
    /// The number of bytes that the canvases of the page hold (`crate::canvas::Charge`).
    pub(crate) canvas_held: Rc<crate::canvas::Budget>,
    /// The placeholders whose `OffscreenCanvas` has new pixels: they get their frame at the end of the task
    /// (`Core::commit_surfaces`).
    pub(crate) surface_offers: Vec<Rc<crate::canvas::bitmap::Surface>>,
    /// The memory that the states of the compression streams of the page hold (`js::compression`).
    pub(crate) codec_held: Rc<std::cell::Cell<usize>>,
    /// The part of `codec_held` that the foreign documents hold.
    pub(crate) codec_foreign: Rc<std::cell::Cell<usize>>,
    /// The number of bytes of the canvases over which the page asks the collector to run
    /// (`crate::js::canvas::collect_if_much_memory`).
    pub(crate) canvas_collect_over: usize,
    /// The same number for the bytes of the canvases of the foreign documents (`crate::canvas::Budget`).
    pub(crate) canvas_collect_over_foreign: usize,
    pub(crate) fragment: Option<Fragment>,
    /// The styles of the fragments without an element (`tree::Derived`), if the page does not keep the box tree.
    derived: Vec<tree::Derived>,
    /// The box tree of the last layout pass, with the styles of its boxes without an element. It stays between the passes
    /// (`tree::update`; docs/browser-design.md, section 6, "The box tree between passes").
    kept_boxes: Option<tree::Boxes>,
    /// The bytes of `kept_boxes` in the count of a layout pass, and in the budget of the layout.
    boxes_bytes: usize,
    boxes_charge: Option<crate::budget::Charge>,
    /// The nodes of the changes of the tree since the last update of `kept_boxes`.
    box_changes: BoxChanges,
    /// The rules and the base URL that the kept box tree read (`PageResources`). Another value builds the tree from nothing.
    box_facts: Option<(Rc<RuleSet>, String)>,
    /// The `tree_changes` of the document at the last walk of `Page::forget_removed_nodes` over `kept_boxes`.
    boxes_version: u64,
    /// The bytes of `fragment`, and the bytes of `list`, in the budget of the layout.
    layout_charge: Option<crate::budget::Charge>,
    /// The count of the bytes of the styles of the document (`crate::count`). The bytes are in `layout_held` from the
    /// time when a style exists.
    styles: Option<Rc<crate::count::Counter>>,
    /// The bytes of `styles` that the heap knows, for a foreign document (`styles_refused`).
    styles_told: usize,
    /// The intrinsic widths that stay between the layout passes, the facts that they read, and their bytes in the budget
    /// of the layout (`layout::kept`).
    widths: crate::layout::kept::KeptWidths,
    kept_facts: Option<KeptFacts>,
    kept_charge: Option<crate::budget::Charge>,
    /// The boxes of the elements in `fragment`, after the first read of a script (`Core::boxes`).
    boxes: std::cell::OnceCell<(crate::layout::boxes::Boxes, crate::budget::Charge)>,
    list_charge: Option<crate::budget::Charge>,
    /// True if the last layout pass, or the last display list, needed more memory than the layout limit.
    pub(crate) layout_refused: bool,
    /// True if the style that a script read for an element without a box did not fit in the layout limit
    /// (`style_of`): the next pass refuses the document.
    read_refused: bool,
    /// True while the document has no parsed style sheet: the page refused it, or a sheet did not fit (`drop_sheets`).
    /// A new sheet waits until the next pass parses all of them (`restore_sheets`).
    sheets_out: bool,
    /// True if the values of a sheet did not fit in the layout limit, and no pass handled it (`parse_sheet`).
    sheets_cut: bool,
    /// The room that the layout budget had for the document at the last refusal (`room_without`): an attempt with
    /// this room did not fit (`retry_fits`).
    refused_room: Option<usize>,
    /// True while the page refused the document without a report: a collection of the engine can free styles that only
    /// objects without a reference keep, and the page tries one time more after it (`Page::collect_for_layout`).
    layout_quiet: bool,
    /// The page asks for that collection.
    collect_wanted: bool,
    /// True in the pass that follows that collection: the page does not collect two times for one pass.
    collected: bool,
    list_refused: bool,
    pub(crate) list: DisplayList,
    pub(crate) content: Size,
    /// True if the fragment tree has a box with `position: sticky`.
    has_sticky: bool,
    /// The last result of `move_boxes`. A script can read the boxes of many elements without a change between the
    /// reads, and each walk visits each fragment.
    sticky_memo: RefCell<Option<StickyMemo>>,
    /// The last result of `Page::boxes`, for the facts of `Core::boxes_key`. `paint_controls` and each `box_of` read
    /// it, and a walk visits each fragment.
    pub(crate) boxes_memo: RefCell<Option<BoxesMemo>>,
    /// The form controls and the media elements of the document (`Page::paint_controls`).
    pub(crate) controls: RefCell<ElementList>,
    /// The `iframe` elements of the document (`Page::sync_frames`).
    pub(crate) frame_elements: RefCell<ElementList>,
    /// The position options of the boxes with an anchor (`layout::anchor`): the ones of the last frame, and the ones of
    /// the last layout before a frame showed them.
    anchors: crate::layout::anchor::States,
    new_anchors: Option<crate::layout::anchor::States>,
    pub(crate) scroll: Point,
    /// The range of the scroll offset of the viewport.
    pub(crate) scroll_range: crate::paint::build::ScrollRange,
    /// The range of the scroll offset of each box whose content overflows, for the current fragment tree.
    scroll_areas: HashMap<NodeId, crate::paint::build::ScrollRange>,
    /// The boxes of the containing blocks for the motion paths that read them.
    pub(crate) around: HashMap<NodeId, crate::shape::Boxes>,
    /// The ranges of the text controls, from the last paint or from `measure_text`. The layout does not know them: the
    /// fragment tree has only the first line of the text. Thus a control has a range here also if its text fits.
    pub(crate) text_ranges: HashMap<NodeId, crate::paint::build::ScrollRange>,
    pub(crate) style_dirty: bool,
    pub(crate) layout_dirty: bool,
    pub(crate) paint_dirty: bool,
    /// The last paint found an element of the tree by its id: a `mask`, a `clipPath`, or a `filter` element for a box,
    /// or an element that a drawing refers to from another place of the document. A new id needs a paint then.
    paint_ids: bool,
    pub(crate) dirty: bool,
    /// The version of the tree that the fragment tree comes from.
    seen_tree: Option<u64>,
    /// The rule set of the last cascade pass (`Core::rule_set`).
    rules: Option<Rc<RuleSet>>,
    /// The custom properties that the scripts of the document registered (`CSS.registerProperty`), and their memory in
    /// the Blob budget.
    pub(crate) registered: Vec<Kept<crate::css::registered::Registration>>,
    pub(crate) registered_charges: Vec<crate::budget::Charge>,
    /// The rule sets of the shadow trees (`Core::scope_rule_sets`).
    scope_rules: Scopes,
    /// The sizes of the containers of the container queries, and the elements that read them.
    pub(crate) containers: crate::css::container::Containers,
    /// The space of the scroll bars with a style of the page, and the styles of their parts (`crate::bars`).
    pub(crate) bars: crate::bars::Bars,
    /// A transform changed without a layout: the fragment tree can have other bars than `bars` (`Core::layout_pass`).
    bars_stale: bool,
    pub(crate) looks: crate::bars::Looks,
    /// The fonts of the document at the last pass of the cascade for the full document.
    style_fonts: Rc<Vec<crate::font::LoadedFace>>,
    pub(crate) control_items: HashMap<NodeId, Vec<DisplayItem>>,
    /// The transitions and the animations of the document (see `crate::animate`).
    pub(crate) animator: crate::animate::Animator,
    /// What the user prefers. The host states it for the document of the page, and each frame gets it from the
    /// document around it (`Page::update_child_frames`).
    pub(crate) prefs: Prefs,
    /// The color schemes of `<meta name=color-scheme>` (`Core::collect`).
    pub(crate) schemes: crate::style::ColorSchemes,
    pub(crate) clipboard: crate::input::editing::PageClipboard,
    /// The number of `Page::set_touch_points`. `DomState::touch_points` is the copy for the bindings.
    pub(crate) touch_points: u32,
    /// True if the display list has the scroll bars.
    pub(crate) scrollbars: bool,
    // Scripts.
    pub(crate) log: Vec<LogEntry>,
    /// The bytes of the text of `log`.
    pub(crate) log_bytes: usize,
    /// The timers, by id: a script clears a timer by its id, and a page can have many timers.
    pub(crate) timers: std::collections::BTreeMap<u32, Timer>,
    pub(crate) next_timer_id: u32,
    /// The nesting level of the timer whose callback runs now.
    pub(crate) timer_nesting: u32,
    pub(crate) frame_requested: bool,
    /// The step of the grid of the page when the document started, in milliseconds of the Clock
    /// (`ScriptTime::now_ms`). `performance.now()` counts from it.
    time_origin: f64,
    /// The parser of the document, while the document loads. It is here, and not in `Page`, because
    /// `document.write` gives its text to the parser while a script runs.
    pub(crate) parser: Option<DocumentParser>,
    pub(crate) actions: VecDeque<Action>,
    /// The loop of `Page::frame_work` that does the actions now: 0 for none, 1 for the loop of a task, and 2 for the
    /// loop of an event of a document that the page leaves.
    pub(crate) acting: u8,
    /// The number of the first actions of `actions` that wait for the end of such an event (`Page::unload_events`).
    pub(crate) older_actions: usize,
    /// The `script` elements that a script put into the document and that the page must load or run.
    pub(crate) dynamic_scripts: VecDeque<NodeId>,
    /// The loop of `Page::frame_work` that starts these scripts runs now.
    starting_scripts: bool,
    /// The loop of `Page::run_in_order` runs now.
    running_in_order: bool,
    /// The document, the version of its tree, and its URL when `refresh_base` ran last.
    base_seen: Option<(u64, u64, String)>,
    pub(crate) task: Option<Task>,
    /// The number of steps of the joint session history (`history.length`) and the place of the current step in them.
    /// The page writes them before each task (`crate::joint`), and `history.pushState` changes them.
    pub(crate) history_length: usize,
    pub(crate) history_place: usize,
    /// The cookies of the page. Scripts read them (`document.cookie`, `fetch`), so they are here.
    pub(crate) cookies: crate::net::cookie::CookieJar,
    /// The documents that get the changes of their cookies, and the changes that wait (`js::cookies`).
    pub(crate) cookie_watchers: Vec<js::cookies::Watcher>,
    pub(crate) cookie_notes: Vec<(crate::worker::Home, js::cookies::Note)>,
    pub(crate) settings: crate::navigate::NavSettings,
    /// The requests of scripts (`fetch`, `XMLHttpRequest`). They are not in `loads`: the `load` event does not wait for them.
    pub(crate) fetches: HashMap<RequestId, js::net::FetchLoad>,
    /// The resource entries of the performance timeline (`crate::resource_timing`).
    pub(crate) timings: crate::resource_timing::Timings,
    /// The paints, the layout shifts, and the input of the document for the performance timeline.
    pub(crate) metrics: crate::metrics::Metrics,
    /// The paints that the host took.
    pub(crate) presented: crate::metrics::Presented,
    /// The files that a sheet names that the document must not read.
    hidden_files: crate::resource_timing::HiddenFiles,
    /// The `keepalive` requests of the documents that went away, with the state of their fetches (`Core::end_fetch`).
    pub(crate) kept: HashMap<RequestId, crate::keepalive::Kept>,
    /// The CORS-preflight cache of the page: the documents, the frames, and the workers share it (`crate::preflight`).
    pub(crate) preflights: crate::preflight::PreflightCache,
    /// The `blob:` URLs of the documents and of the workers of the page.
    pub(crate) blobs: HashMap<String, js::net::BlobUrl>,
    /// The `blob:` URLs that a script revoked since the last `pump`. The requests of the elements and of the frames start
    /// after the task: they still find the bytes.
    pub(crate) revoked_blobs: HashMap<String, js::net::BlobUrl>,
    /// The number of bytes that the Blob objects and the `blob:` URLs of the page hold (`crate::budget`).
    pub(crate) blob_held: Rc<crate::budget::Budget>,
    /// The players of the media elements of all documents (`crate::media`).
    pub(crate) media: crate::media::Media,
    /// The budget of the states of the session histories of all frames (`navigate::HistoryState`).
    pub(crate) history_held: Rc<crate::budget::Budget>,
    /// The number of bytes that the results of the layout of the documents hold (`Page::set_layout_limit`): the
    /// fragment trees with their styles, and the display lists.
    pub(crate) layout_held: Rc<crate::budget::Budget>,
    /// The highlighted parts of the text (`crate::highlight`) for the layout and the styles of now. `None`: the next
    /// paint makes them.
    highlights: Option<(crate::highlight::Shown, crate::budget::Charge)>,
    /// The number of the fragment trees of the document that the page made or freed. A search of the text (`crate::find`)
    /// reads it to know if its result is old.
    pub(crate) layout_count: u64,
    /// The elements of the document of the page with an icon, a theme color, or a manifest, and the number of the walks
    /// that found them.
    pub(crate) icon_items: crate::icons::Items,
    pub(crate) icon_version: u64,
    /// The text search in this document.
    pub(crate) find: Option<Box<crate::find::FrameFind>>,
    /// The number of changes of the ranges that the last update saw.
    pub(crate) highlight_edits: u64,
    /// The styles that scripts read of elements without a style slot (`style_of`), for a version of the tree and of the
    /// styles and of the time of the animations, and the steps for them that no task counted.
    hidden_styles: ((u64, u64, u64), HashMap<NodeId, Rc<crate::style::ComputedStyle>>),
    pub(crate) style_work: u64,
    /// True while `Page::update` runs: a layout pass that the page refused can run again. A native function
    /// that reads the layout in the same task does not start the pass again.
    pub(crate) layout_retry: bool,
    /// The URLs of the documents whose layout the page refused, for `PageEvent::OutOfMemory`.
    pub(crate) layout_ends: Vec<String>,
    /// The numbers of bytes over which the page asks the collector to run (`crate::budget::much_memory`): for
    /// all Blob objects, and for the Blob objects of the foreign documents.
    pub(crate) blob_collect_over: (usize, usize),
    pub(crate) module_files: Rc<RefCell<AllModuleFiles>>,
    /// `navigator.onLine`.
    pub(crate) online: bool,
    /// `document.referrer`.
    pub(crate) referrer: String,
    /// The referrer policy of the `Referrer-Policy` header of the document. `Core::policy` gives the policy of
    /// the document: a `meta` element can set another one.
    pub(crate) referrer_policy: crate::navigate::ReferrerPolicy,
    /// The policy of the header of the document that the next commit shows.
    pub(crate) next_policy: Option<crate::navigate::ReferrerPolicy>,
    /// The time of the `Last-Modified` header of the document, in seconds (`document.lastModified`).
    pub(crate) last_modified: Option<i64>,
    pub(crate) next_last_modified: Option<i64>,
    /// The Content Security Policies of the document or of the worker (`crate::policy`). The document in the
    /// heap has the same list (`dom::DocumentData::csp`). A document that the page unloaded keeps it.
    pub(crate) csp: Rc<crate::csp::Policies>,
    /// The policies of the headers of the document that the next commit shows.
    pub(crate) next_csp: Option<crate::csp::Policies>,
    /// The last URL of a `base` element, and the answer of the policies (`Core::base_permitted`).
    pub(crate) base_checked: Option<(String, bool)>,
    /// The violations of the documents and of the workers of the page that wait for their events.
    pub(crate) violations: Vec<crate::policy::Violation>,
    /// The name of the encoding of the document (`document.characterSet`). A form submits its entries in it.
    pub(crate) encoding: &'static str,
    /// The encoding of the document that the next commit shows.
    pub(crate) next_encoding: Option<&'static str>,
    /// The state of the history entry of the document: `history.state` of a document that comes back.
    pub(crate) nav_state: Option<Rc<crate::navigate::HistoryState>>,
    /// The session history of the frame for the scripts of the document (`js::state`, `js::navigation`).
    pub(crate) history: crate::navigate::HistoryView,
    /// The element that the fragment of the URL names (`:target`). A navigation to a fragment changes it in the call.
    pub(crate) target: Option<NodeId>,
    /// `activated` at the last traversal that a listener of `navigate` canceled (`Page::navigate_event`).
    pub(crate) navigation_spent: f64,
    /// The navigation that made the document, for `PerformanceNavigationTiming`.
    pub(crate) navigation: crate::navigate::Navigation,
    /// The states of the entries of the other documents of the frame, the oldest first (`NavState::old_states`).
    /// A `pushState` without room discards them. The page sets the list before each task of the frame.
    pub(crate) history_old: Vec<std::rc::Weak<crate::navigate::HistoryState>>,
    /// False while the host does not show the page (`Page::set_visible`).
    pub(crate) visible: bool,
    /// The items of `localStorage` and of `sessionStorage`.
    pub(crate) storage: crate::storage::WebStorage,
    pub(crate) session_storage: crate::storage::WebStorage,
    /// The elements that wait for the `load` or the `error` event of their image, and its URL.
    pub(crate) image_waiters: Vec<(NodeId, String)>,
    /// The lazy elements that wait for their loads (`crate::lazy`).
    pub(crate) lazy: crate::lazy::Waiting,
    /// The `load` (true) and `error` events that elements get at the next `pump`.
    pub(crate) resource_events: Vec<(NodeId, bool)>,
    /// The `load` and `error` events that `Page::resource_events` dispatches now. The next event is the last item.
    pub(crate) resource_dispatch: Vec<(NodeId, bool)>,
    /// The scroll containers whose offset changed since their last `scroll` event (`Page::scroll_events`).
    pub(crate) scrolled: ScrollTargets,
    /// The scroll containers that had `scroll` and did not have `scrollend`.
    pub(crate) scroll_ends: ScrollTargets,
    /// The smooth scrolls that run, and the snap positions of the scroll containers.
    pub(crate) motion: crate::scroll::Motion,
    /// The device of the last evaluation of the media query lists of scripts (`Page::media_events`).
    pub(crate) media_device: Option<Device>,
    /// The number of media elements that the `load` event of the document waits for (`crate::media`).
    pub(crate) media_delays: usize,
    /// The style sheets of `link` elements and the images whose load ended: the slot or the URL, and the result.
    sheet_done: Vec<(usize, bool)>,
    image_done: Vec<(String, bool)>,
    /// True after a change of the state of a face of the document, or of the state of the document: the page
    /// tells the bindings at the next `pump` (`hooks.fontsUpdate`, `crate::js::fonts`).
    pub(crate) fonts_changed: bool,
    /// True after the first use of the CSS Font Loading API in the document. Before it, no binding needs to
    /// know a change.
    pub(crate) fonts_watched: bool,
    /// The visual viewport and the scroll offset that the scripts know: a change gives the events of
    /// `visualViewport`. `None` before the first `pump` of the document.
    visual: Option<(crate::visual::View, Point)>,
    /// True after a change of the viewport: the `img` elements select their sources again.
    pub(crate) reselect: bool,
    /// The errors of scripts of this task that no code handled: the message and the URL.
    pub(crate) script_errors: Vec<ScriptErrorInfo>,
    /// True while an observer of the layout has a target (`ResizeObserver`, `IntersectionObserver`).
    pub(crate) observing: bool,
    /// The faces of the `@font-face` rules and of the `FontFace` objects of the document, and the state of their
    /// fonts (`crate::font`).
    pub(crate) fonts: crate::font::FontSet,
    /// The origin whose `localStorage` a script changed in this task.
    pub(crate) storage_changed: Option<String>,
}

struct PageResources<'a> {
    base: &'a str,
    urls: &'a ImageUrls,
    device: Device,
    /// The rule set of the document and the rule sets of its shadow trees: they have the `@counter-style` rules.
    rules: &'a RuleSet,
    scopes: &'a Scopes,
    bars: &'a HashMap<NodeId, crate::geom::Edges>,
}

impl Resources for PageResources<'_> {
    fn bars(&self, node: NodeId) -> Option<crate::geom::Edges> {
        if self.bars.is_empty() { None } else { self.bars.get(&node).copied() }
    }

    fn counter_style(&self, dom: &Dom, node: NodeId, name: &str) -> Option<Kept<crate::css::counter::CounterStyleRule>> {
        self.scopes.counter_style(self.rules, dom, node, name)
    }

    fn image(&self, src: &str) -> Option<ImageInfo> {
        match self.urls.get(&resolve(self.base, src)) {
            Some(ImageState::Ready(info)) => Some(*info),
            _ => None,
        }
    }

    fn element_image(&self, dom: &Dom, node: NodeId) -> ElementImage {
        let Some(choice) = crate::srcset::select(dom, node, &self.device) else { return ElementImage::None };
        match self.urls.get(&resolve(self.base, &choice.url)) {
            Some(ImageState::Ready(info)) => ElementImage::Ready(*info, choice.density),
            Some(ImageState::Failed) => ElementImage::Broken,
            _ => ElementImage::Loading,
        }
    }
}

/// The images of `shape-outside` for a layout pass (`layout::ShapeRows`).
struct ShapeImages<'a> {
    base: &'a str,
    urls: &'a ImageUrls,
    tainted: &'a HashSet<String>,
    pictures: RefCell<&'a mut Pictures>,
    svgs: &'a RefCell<crate::svg::inline::Store>,
    rows: RefCell<&'a mut ShapeRowsCache>,
    /// The number of the pass.
    pass: u64,
}

/// The rows of the images by their URLs and the bits of the threshold, with the number of the last layout pass that read them.
type ShapeRowsCache = HashMap<(String, u32), (Rc<crate::shape::ImageRows>, u64)>;

/// The inputs of a walk of `Core::move_boxes` that the fragment tree does not have (the viewport, the scroll offset of the
/// viewport, and `fresh`), and its results. A change of the fragment tree or of a scroll offset of an element forgets it.
type StickyMemo = ((Size, Point, bool), Rc<HashMap<NodeId, Point>>, bool);

/// The facts besides the fragment tree that `Page::boxes` reads (`Core::boxes_key`), and its result.
pub(crate) type BoxesMemo = ((u64, u64, Point, Size, bool), Rc<HashMap<NodeId, crate::input::BoxGeom>>);

/// The elements of the composed tree of a document that one test selects, for one version of the structure of the
/// tree (`ElementList::get`). The test must read only facts that do not change while the node lives (its name).
#[derive(Default)]
pub(crate) struct ElementList {
    key: Option<(NodeId, u64)>,
    nodes: Rc<[NodeId]>,
}

impl ElementList {
    /// The elements of the document that `test` selects. Only an insertion or a removal of a node changes them, and the
    /// walk visits each node of the document: a paint and each change of an attribute ask for them.
    pub(crate) fn get(list: &RefCell<ElementList>, dom: &Dom, test: impl Fn(&dom::ElementData) -> bool) -> Rc<[NodeId]> {
        let key = Some((dom.document(), dom.structure_version()));
        let mut list = list.borrow_mut();
        if list.key != key {
            *list = ElementList { key, nodes: dom.composed_elements(dom.document(), test).into() };
        }
        list.nodes.clone()
    }
}

impl ShapeImages<'_> {
    fn get(&self, url: &str, threshold: f32, text: &mut dyn TextHost) -> Option<Rc<crate::shape::ImageRows>> {
        let url = resolve(self.base, url);
        let Some(ImageState::Ready(info)) = self.urls.get(&url).filter(|_| !self.tainted.contains(&url)) else { return None };
        let mut cache = self.rows.borrow_mut();
        let key = (url, threshold.to_bits());
        if let Some((rows, pass)) = cache.get_mut(&key) {
            if *pass != self.pass {
                *pass = self.pass;
                crate::layout::meter::add(rows.bytes());
            }
            return Some(rows.clone());
        }
        let size = (info.width as f32, info.height as f32);
        let document = self.svgs.borrow().file(info.id);
        let rows = match document {
            Some(document) => {
                let (w, h) = crate::svg::raster_size(size.0, size.1, 1.0)?;
                let env = crate::svg::Env { fonts: crate::svg::Fonts::Host(text), images: &|_| None, languages: "en" };
                crate::shape::ImageRows::new(&document.draw(env, size.0, size.1, w, h).0, threshold, size, info.ratio_only)
            }
            None => crate::shape::ImageRows::new(&*self.pictures.borrow_mut().full(info.id.0)?, threshold, size, false),
        };
        let rows = Rc::new(rows);
        crate::layout::meter::add(rows.bytes());
        cache.insert(key, (rows.clone(), self.pass));
        Some(rows)
    }
}

/// The text of a `media` attribute, for `Core::install_sheet`.
fn media_texts(media: &str) -> Vec<Rc<str>> {
    if media.is_empty() { Vec::new() } else { vec![media.into()] }
}

/// True if a request of a document is open. The requests of the media elements do not count.
pub(crate) fn loads_wait(loads: &HashMap<RequestId, Load>) -> bool {
    loads.values().any(|load| !load.what.is_media())
}

/// True if a load delays the `load` event of the document. The load of a lazy element does not (`crate::lazy`).
pub(crate) fn loads_delay(loads: &HashMap<RequestId, Load>) -> bool {
    loads.values().any(|load| !load.what.is_media() && !load.lazy)
}

/// The CORS mode of the `crossorigin` attribute of an element: `None` without the attribute (the request is in
/// the mode `no-cors`), `Some(true)` for `use-credentials`, and `Some(false)` for each other value (`anonymous`).
pub(crate) fn cors_mode(dom: &Dom, node: NodeId) -> Option<bool> {
    dom.attr(node, "crossorigin").map(|v| v.eq_ignore_ascii_case("use-credentials"))
}

/// True if the source of an `img` element comes from `srcset` or from a `picture` element.
fn image_set(dom: &Dom, node: NodeId) -> bool {
    dom.has_attr(node, "srcset") || dom.parent(node).is_some_and(|p| dom.is_html(p, "picture"))
}

/// What the user of the device prefers: the values of the media features `prefers-*`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Prefs {
    pub reduced_motion: bool,
    pub color_scheme: ColorScheme,
    pub contrast: Contrast,
}

/// The color schemes that the first `<meta name=color-scheme>` element of the document gives.
pub(crate) fn document_schemes(dom: &Dom) -> crate::style::ColorSchemes {
    schemes_of(dom, &dom.descendants(dom.document()))
}

fn schemes_of(dom: &Dom, nodes: &[NodeId]) -> crate::style::ColorSchemes {
    nodes.iter().find_map(|n| meta_schemes(dom, *n)).unwrap_or_default()
}

/// The color schemes of an element `<meta name=color-scheme>` (HTML Standard, section 4.2.5.1). `None`: the element
/// is another element, or its content is not a value of `color-scheme`.
fn meta_schemes(dom: &Dom, n: NodeId) -> Option<crate::style::ColorSchemes> {
    if !dom.is_html(n, "meta") || !dom.attr(n, "name")?.eq_ignore_ascii_case("color-scheme") || dom.containing_shadow_root(n).is_some() {
        return None;
    }
    let mut input = cssparser::ParserInput::new(dom.attr(n, "content")?);
    let text = crate::css::properties::parse_color_scheme(&mut cssparser::Parser::new(&mut input)).ok()?;
    Some(crate::style::ColorSchemes::from_text(&text))
}

/// The referrer policy of a `<meta name=referrer>` element of the current document (see `Core::policy`).
pub(crate) fn meta_policy(dom: &Dom) -> Option<crate::navigate::ReferrerPolicy> {
    let metas = crate::dom::indexed(dom, dom.document(), crate::dom::Table::Name, "referrer");
    let policy = |n: NodeId| crate::navigate::ReferrerPolicy::from_meta(dom.attr(n, "content")?);
    let found = metas.filter(|n| crate::dom::in_doc(dom, *n) && dom.is_html(*n, "meta")).filter_map(|n| policy(n).map(|p| (n, p))).max_by_key(|(n, _)| n.0);
    found.map(|(_, p)| p)
}

/// The referrer policy of the `referrerpolicy` attribute of an element, if the attribute has a policy.
pub(crate) fn element_policy(dom: &Dom, node: NodeId) -> Option<crate::navigate::ReferrerPolicy> {
    crate::navigate::ReferrerPolicy::from_token(dom.attr(node, "referrerpolicy")?)
}

pub(crate) fn is_blob_url(url: &str) -> bool {
    url.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("blob:"))
}

/// The bytes of a `data:` URL.
pub(crate) fn data_url(url: &str) -> Option<Vec<u8>> {
    if !url.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
        return None;
    }
    let url = Url::parse(url, None).ok()?;
    crate::net::http::process_data_url(&url).map(|d| d.body)
}

/// Puts the clock of the page (`script_time::EngineClock`) in the place of the clock of an engine, after the setup
/// of the host (`Page::set_engine_setup`).
fn coarse_engine_clock(engine: &mut Engine, time: &ScriptTime) {
    let zones = &mut engine.vm().zones;
    let wall = std::mem::replace(&mut zones.clock, Box::new(gloria_js::clock::SystemClock));
    zones.clock = Box::new(EngineClock { wall, time: time.clone() });
}

impl Core {
    /// The time since the time origin of the document or of the worker, as a script sees it: `performance.now()`,
    /// `event.timeStamp`, the argument of an animation frame callback. This is the one function that gives a
    /// script a time: each other time for a script comes from it (`script_clock`, `time_origin_wall`). The time
    /// origin and the time now are steps of the grid of the page (`script_time`), so the result is a whole number
    /// of steps of 0.1 ms.
    pub(crate) fn now(&self) -> f64 {
        whole_steps(self.time.now_ms() - self.time_origin)
    }

    /// The time of the Clock at `now()`. The transitions and the animations sample at this time: a script reads
    /// the sample through the computed styles and `elapsedTime`.
    pub(crate) fn script_clock(&self) -> f64 {
        self.time_origin + self.now()
    }

    /// `performance.timeOrigin`: the time of the time origin in milliseconds since 1970, from the wall clock of the
    /// engine (`wall_ns`). The bindings read it one time and keep it. Its precision is 0.1 ms.
    pub(crate) fn time_origin_wall(&self, wall_ns: i128) -> f64 {
        whole_steps(wall_ns as f64 / 1e6 - self.now())
    }

    /// The time of the Clock at the time origin of the document.
    pub(crate) fn time_origin(&self) -> f64 {
        self.time_origin
    }

    pub(crate) fn clock_now(&self) -> f64 {
        self.hosts.clock.now()
    }

    pub(crate) fn new_request_id(&mut self) -> RequestId {
        let id = RequestId(self.next_request.get());
        self.next_request.set(id.0 + 1);
        id
    }

    /// How a request of a script of this global scope uses the HTTP cache. The partition is the origin of the
    /// document of the top frame, so a document of another page does not get a response that this page stored.
    pub(crate) fn cache_use(&self, mode: CacheMode, foreign: bool) -> CacheUse {
        CacheUse { partition: crate::net::cache::partition_of(&self.top_url), mode, foreign }
    }

    /// True if a URL has another origin than the document.
    pub(crate) fn other_origin(&self, url: &str) -> bool {
        // A `blob:` URL of a document with an opaque origin does not name the origin.
        self.blob_of(url, &self.origin).is_none() && !DocOrigin::of_url(url, 0).same(&self.origin)
    }

    /// The relation of the document and a URL for the `Sec-Fetch-Site` header. A document with an opaque
    /// origin is of no site.
    pub(crate) fn site_of(&self, target: &Url) -> crate::navigate::Relation {
        use crate::navigate::Relation;
        if !self.other_origin(&target.href()) {
            return Relation::SameOrigin;
        }
        match self.origin {
            DocOrigin::Tuple(_) => Relation::between(self.origin_url(), target).max(Relation::SameSite),
            DocOrigin::Opaque(_) => Relation::CrossSite,
        }
    }

    /// True if a load is the file of a module: such a request has CORS mode.
    pub(crate) fn is_module(&self, load: &Load) -> bool {
        match load.what {
            Pending::Module(_) => true,
            Pending::Script(index) => self.scripts.get(index).is_some_and(|s| s.module),
            _ => false,
        }
    }

    /// The referrer policy of the document: the policy of a `<meta name=referrer>` element of the document, or
    /// the policy of the `Referrer-Policy` header. With more than one element, one of them decides: the page
    /// does not keep their order. The global scope of a worker has no document.
    pub(crate) fn policy(&self, dom: &Dom) -> crate::navigate::ReferrerPolicy {
        if self.worker_id != 0 {
            return self.referrer_policy;
        }
        meta_policy(dom).unwrap_or(self.referrer_policy)
    }

    /// A request with what its element says about it. If the policies of the document do not permit the request,
    /// it fails as a request without a response does: the load is there, and the network gives its error.
    pub(crate) fn request_with(&mut self, url: &str, what: Pending, options: LoadOptions) -> RequestId {
        let LoadOptions { cors, integrity, policy, nonce, parser_inserted, image_set, initiator, blocking, hidden, lazy } = options;
        let foreign = self.other_origin(url);
        let initiator = match &what {
            _ if !initiator.is_empty() => initiator,
            Pending::Script(_) | Pending::Module(_) => "script",
            Pending::Sheet { depth: 0, .. } => "link",
            Pending::Sheet { .. } | Pending::Font(_) => "css",
            Pending::Image => "img",
            Pending::Document | Pending::Icon(_) => "other",
            Pending::Media { .. } | Pending::Track(_) => "track",
        };
        // A font file and the file of a module have CORS mode without an attribute. `flush_requests` knows if a script
        // is a module.
        let mode = match &what {
            Pending::Font(_) | Pending::Module(_) => Some(false),
            _ => cors,
        };
        let timing = crate::resource_timing::Record::new(&self.origin, url, initiator, mode, blocking, self.script_clock()).filter(|_| !hidden).map(Box::new);
        let mut load = Load { what, url: url.to_string(), data: Vec::new(), fetch_url: url.to_string(), redirects: 0, status: 0, foreign, cors, integrity, policy, site: Default::default(), nonce, parser_inserted, image_set, timing, copy: None, lazy };
        let id = self.new_request_id();
        match self.admit_load(&load) {
            Ok(changed) => {
                if let Some(changed) = changed {
                    load.foreign = self.other_origin(&changed);
                    if let Some(t) = &mut load.timing {
                        t.request(&changed, false, self.script_clock());
                    }
                    load.fetch_url = changed;
                }
                // Only a module with a `data:` URL comes here.
                match data_url(&load.fetch_url) {
                    Some(bytes) => self.hosts.network.serve(id, &load.fetch_url, bytes, ""),
                    None if is_blob_url(&load.fetch_url) => {
                        let blob = self.blob_of(&load.fetch_url, &self.origin).ok_or("no document of this origin has the blob: URL");
                        match blob.and_then(|b| b.copy(&self.blob_held).ok_or("the page has no memory for the file")) {
                            Ok((bytes, content_type, charge)) => {
                                load.copy = Some(charge);
                                self.hosts.network.serve(id, &load.fetch_url, bytes, &content_type);
                            }
                            Err(reason) => self.hosts.network.refuse(id, reason.to_string()),
                        }
                    }
                    None => self.outbox.push((id, load.fetch_url.clone(), load.what.kind())),
                }
            }
            Err(reason) => self.hosts.network.refuse(id, reason),
        }
        self.loads.insert(id, load);
        id
    }

    /// A request ended: its entry goes into the performance timeline of this document.
    pub(crate) fn end_timing(&mut self, record: Option<Box<crate::resource_timing::Record>>, failed: bool) {
        if let Some(r) = record {
            let entry = r.entry(failed, self.time_origin, self.script_clock());
            self.timings.push(entry);
        }
    }

    /// The decision of the policies about a load before its request, and before the request of a redirect
    /// (`crate::policy::Core::admit`).
    pub(crate) fn admit_load(&mut self, load: &Load) -> Result<Option<String>, String> {
        use crate::csp::Kind;
        let kind = match load.what {
            Pending::Sheet { .. } => Kind::Style,
            Pending::Image | Pending::Icon(_) => Kind::Image,
            Pending::Font(_) => Kind::Font,
            Pending::Script(_) | Pending::Module(_) => Kind::Script,
            // The request of a `track` element without `crossorigin` has the mode `same-origin`.
            Pending::Track(_) if load.foreign && load.cors.is_none() => {
                self.log(LogLevel::Error, format!("The page did not load {}: a text track of another origin needs the `crossorigin` attribute of the media element.", load.fetch_url));
                return Err("the text track is of another origin".to_string());
            }
            Pending::Media { .. } | Pending::Track(_) => Kind::Media,
            Pending::Document => return Ok(None),
        };
        self.admit(&crate::policy::Ask { kind, url: &load.fetch_url, first: &load.url, redirects: load.redirects, nonce: &load.nonce, integrity: &load.integrity, parser_inserted: load.parser_inserted, image_set: load.image_set || matches!(load.what, Pending::Track(_)) }, None)
    }

    /// True if the document can use a resource with a `data:` URL.
    pub(crate) fn admit_data(&mut self, kind: crate::csp::Kind, url: &str, options: &LoadOptions) -> bool {
        self.admit(&crate::policy::Ask { nonce: &options.nonce, integrity: &options.integrity, parser_inserted: options.parser_inserted, ..crate::policy::Ask::new(kind, url) }, None).is_ok()
    }

    /// The module loader gives a script the files of the document of this state.
    pub(crate) fn enter_modules(&self) {
        let mut all = self.module_files.borrow_mut();
        all.current = self.doc_id;
        all.csp = self.csp.clone();
    }

    /// The check of Subresource Integrity for the bytes of a resource. A resource of another origin without a
    /// CORS check is opaque: the document must learn nothing about its bytes, so it has no integrity.
    fn integrity_ok(&mut self, load: &Load) -> bool {
        if load.integrity.is_empty() {
            return true;
        }
        // The file of a module always has a CORS check.
        let opaque = load.foreign && load.cors.is_none() && !self.is_module(load);
        if opaque {
            self.log(LogLevel::Error, format!("The integrity check of {} needs the `crossorigin` attribute: the resource is of another origin.", load.url));
            return false;
        }
        if !crate::net::integrity::matches(&load.integrity, &load.data) {
            self.log(LogLevel::Error, format!("The bytes of {} do not have a digest of the integrity metadata '{}'.", load.url, load.integrity));
            return false;
        }
        true
    }

    /// True if the document has all its resources. The icons that the host asked for are not resources of the document.
    pub(crate) fn loads_done(&self) -> bool {
        self.dynamic_scripts.is_empty() && self.media_delays == 0 && self.loads.values().all(|load| matches!(load.what, Pending::Icon(_)) || load.what.is_media() || load.lazy)
    }

    /// True while the parser waits for the file of a script.
    pub(crate) fn waits_for_script(&self) -> bool {
        self.waiting.is_some()
    }

    /// True while a style sheet of the parser that applies to this device has no file: a script of the parser waits for
    /// it, because the script can read the styles (HTML, "has a style sheet that is blocking scripts").
    pub(crate) fn sheets_block_scripts(&mut self, dom: &mut Dom) -> bool {
        if std::mem::take(&mut dom.document_data_mut().parsed_sheets) && self.seen_tree != Some(dom.tree_version()) {
            self.collect(dom);
        }
        let device = self.device();
        self.loads.values().any(|load| matches!(&load.what, Pending::Sheet { slot, media, .. } if self.slots[*slot].blocking && media.iter().all(|m| MediaList::text_matches(m, &device))))
    }

    /// True if no script waits for the end of the parse.
    pub(crate) fn no_script_waits(&self) -> bool {
        self.deferred.is_empty() && self.module_wait.is_none() && self.dynamic_scripts.is_empty()
    }

    /// Makes the style and the layout current, and says if the document has all its resources and no element waits for
    /// the event of its resource.
    pub(crate) fn settled(&mut self, dom: &mut Dom) -> bool {
        self.update_layout(dom);
        self.loads_done() && self.sheet_done.is_empty() && self.image_done.is_empty() && self.resource_events.is_empty() && self.resource_dispatch.is_empty()
    }

    /// Ends the parse and the load of the document, for `document.open`. The scripts of the old parser do not run.
    pub(crate) fn forget_parse(&mut self) {
        self.opens += 1;
        self.phase = Phase::Parsing;
        self.load_reported = false;
        self.report_load = false;
        self.waiting = None;
        self.module_wait = None;
        for index in std::mem::take(&mut self.deferred) {
            self.scripts[index].state = ScriptState::Done;
        }
        if let Some(spare) = self.parser.take().and_then(|mut p| p.take_spare()) {
            self.keep_spare(spare);
        }
    }

    fn cancel_loads(&mut self) {
        self.outbox.clear();
        for (id, _) in self.loads.drain() {
            self.hosts.network.cancel(id);
        }
    }

    fn new_slot(&mut self, parent: Option<usize>) -> usize {
        let slot = self.free_slots.pop().unwrap_or(self.slots.len());
        if slot == self.slots.len() {
            self.slots.push(SheetSlot::default());
        }
        if let Some(p) = parent {
            self.slots[p].imports.push(slot);
        }
        slot
    }

    /// Makes the slots free that no sheet of the document and no load uses. A script that changes a sheet in a loop gets
    /// the same slots again. `old` is the list of the sheets before the change.
    /// `imports`: the imports of a slot can be different.
    fn free_unused_slots(&mut self, old: &[DocSheet], imports: bool) {
        let mut todo: Vec<usize> = self.doc_sheets.iter().flat_map(|s| [Some(s.slot), s.file]).flatten().collect();
        let mut used = vec![false; self.slots.len()];
        for slot in &todo {
            used[*slot] = true;
        }
        if !imports && old.iter().flat_map(|s| [Some(s.slot), s.file]).flatten().all(|slot| used[slot]) {
            return;
        }
        used.fill(false);
        todo.extend(self.loads.values().filter_map(|load| if let Pending::Sheet { slot, .. } = load.what { Some(slot) } else { None }));
        todo.extend(self.sheet_done.iter().map(|(slot, _)| *slot));
        while let Some(slot) = todo.pop() {
            if !std::mem::replace(&mut used[slot], true) {
                todo.extend(&self.slots[slot].imports);
            }
        }
        self.free_slots.clear();
        for (slot, used) in used.into_iter().enumerate().rev() {
            if !used {
                self.slots[slot] = SheetSlot::default();
                self.free_slots.push(slot);
            }
        }
    }

    /// Makes the file of a sheet. The page keeps the text for the rule objects of the scripts and for the parse after a
    /// refusal, also if the document must not read it, so a document controls the bytes: they count in the Blob
    /// budget, and the foreign documents hold at most one half of it. `None`: the budget has no room. Then the file
    /// did not load.
    fn sheet_file(&mut self, base: String, mut text: String, readable: bool) -> Option<SheetFile> {
        let foreign = self.styles_counter().foreign();
        let Some(charge) = crate::budget::Charge::take(&self.blob_held, text.len(), foreign) else {
            self.log(LogLevel::Error, format!("The page has no memory for the text of the style sheet {base}. The page does not use the style sheet."));
            return None;
        };
        // A decoder can give a string with room for two times its bytes. The count is the bytes of the text.
        text.shrink_to_fit();
        self.file_count += 1;
        Some(SheetFile { id: self.file_count, base, text, readable, _charge: charge })
    }

    fn load_sheet(&mut self, slot: usize, target: &str, media: Vec<Rc<str>>, depth: u32, layers: ImportLayers) {
        let hidden = self.slots[slot].closed;
        self.load_sheet_with(slot, target, media, depth, layers, LoadOptions { hidden, ..Default::default() });
    }

    /// Loads the style sheet of a `link` element. `link`: what the element says about the request.
    fn load_sheet_with(&mut self, slot: usize, target: &str, media: Vec<Rc<str>>, depth: u32, layers: ImportLayers, link: LoadOptions) {
        if let Some(bytes) = data_url(target) {
            if !self.admit_data(crate::csp::Kind::Style, target, &link) {
                if depth == 0 {
                    self.sheet_done.push((slot, false));
                }
                return;
            }
            let integrity = link.integrity;
            if !crate::net::integrity::matches(&integrity, &bytes) {
                self.log(LogLevel::Error, format!("The bytes of a style sheet do not have a digest of the integrity metadata '{integrity}'."));
                self.sheet_done.push((slot, false));
                return;
            }
            let file = self.sheet_file(String::new(), String::from_utf8_lossy(&bytes).into_owned(), true);
            if depth == 0 {
                self.sheet_done.push((slot, file.is_some()));
            }
            if let Some(file) = file {
                self.install_sheet(slot, &file.text, "", media, depth, &layers);
                self.slots[slot].file = Some(file);
            }
        } else {
            let blocking = self.slots[slot].blocking;
            self.request_with(target, Pending::Sheet { slot, media, depth, layers }, LoadOptions { blocking, ..link });
        }
    }

    /// True if the document is in quirks mode: a length can have no unit.
    pub(crate) fn has_quirks(&self) -> bool {
        self.quirks == QuirksMode::Quirks
    }

    /// Gives a slot the text of a style sheet, parses it, and starts the loads of its imports. `layers` are the cascade
    /// layers that the `@import` rule of the sheet gives to it. A sheet of a document that the page refused waits: the
    /// next pass of that document parses it (`restore_sheets`). A sheet that no rule set reads waits too (`rest_file`).
    fn install_sheet(&mut self, slot: usize, css: &str, base: &str, media: Vec<Rc<str>>, depth: u32, layers: &ImportLayers) {
        let source = Some(SheetSource { base: base.to_string(), media, depth, layers: layers.clone(), imported: false });
        if self.slots[slot].resting {
            self.slots[slot].source = source;
            return;
        }
        self.make_room(slot);
        self.slots[slot].source = source;
        self.style_dirty = true;
        if !self.sheets_out {
            self.parse_sheet(slot, css);
        }
    }

    /// Parses the text of the sheet of a slot. Returns false if the values of the sheet do not fit in the layout limit
    /// with the other values of the page: then the document has no parsed sheet, and the next pass handles the refusal
    /// (`sheets_cut`).
    fn parse_sheet(&mut self, slot: usize, css: &str) -> bool {
        let Some(SheetSource { base, media, depth, layers, imported }) = self.slots[slot].source.clone() else { return true };
        // The values of the sheet count for the document (`crate::count`), as the values that the cascade makes do.
        let _count = crate::count::enter(self.styles_counter());
        crate::work::sheet();
        crate::count::take_cut();
        let lists = MediaList::parse_all(&media);
        let mut sheet = parse_page_stylesheet(css, self.has_quirks(), crate::font::page_formats(self.hosts.text.get_mut().font_formats()));
        sheet.resolve_urls(&base);
        sheet.add_media(&lists);
        // The last rule went above the limit, or the parser stopped at the limit. The counter can have room after a stop:
        // the parser drops a keyframe or an `@position-try` rule whose block it did not read to the end.
        let full = crate::count::full();
        if crate::count::take_cut() || full {
            drop(sheet);
            self.drop_sheets();
            self.sheets_cut = true;
            return false;
        }
        let closed = self.slots[slot].closed;
        if closed {
            sheet.each_url(&mut |url| self.hidden_files.add(url));
        }
        sheet.enter_layers(&layers);
        if depth < MAX_IMPORT_DEPTH && !imported {
            let imports: Vec<(String, Rc<str>, ImportLayers)> =
                sheet.imports.iter().enumerate().map(|(n, i)| (i.url.clone(), i.media.clone(), sheet.import_layers(n))).collect();
            for (target, import_media, layers) in imports {
                let mut all = media.clone();
                all.push(import_media);
                let child = self.new_slot(Some(slot));
                self.slots[child].import = Some((all.clone(), depth + 1, layers.clone()));
                self.slots[child].import_url.clone_from(&target);
                self.slots[child].closed = closed;
                self.slots[child].blocking = self.slots[slot].blocking;
                self.load_sheet(child, &target, all, depth + 1, layers);
            }
        }
        if let Some(source) = &mut self.slots[slot].source {
            source.imported = true;
        }
        // The load of an import with a `data:` URL can end the parsed sheets of the document.
        if !self.sheets_out {
            self.slots[slot].sheet = Some(Rc::new(sheet));
        }
        !self.sheets_out
    }

    /// Frees the parsed form of each style sheet of the document: the rules, the keyframes, the registered properties,
    /// and the rule sets of the document and of its shadow trees. Their values go out of the count of the layout limit
    /// (docs/browser-design.md, section 9, "The layout limit"). The text of each sheet stays in its place, and the slots
    /// stay, so the sheet objects of the scripts are the same. Until `restore_sheets`, a new sheet waits.
    fn drop_sheets(&mut self) {
        for slot in &mut self.slots {
            slot.sheet = None;
        }
        self.rules = None;
        self.scope_rules = Scopes::default();
        // The kept box tree names its rule set.
        self.drop_boxes();
        self.svgs.get_mut().forget_styles();
        self.sheets_out = true;
    }

    /// Makes room before the parser reads the text of a sheet for `slot`. It is the one place that does this:
    /// `install_sheet` calls it for each new parsed form of a sheet (docs/browser-design.md, section 9, "The layout
    /// limit", "The room of a new sheet").
    ///
    /// The parsed forms that the document does not have after the change go away: the form that `slot` has, and the
    /// forms of the slots of `stale` with the sheets that they import. The things that keep such a form go away with
    /// it: the rule set of the document or of a shadow tree that has the sheet, and the styles of the SVG store. So
    /// the values of an old sheet that no style has are out of the count before the parser makes the values of the
    /// new sheet.
    ///
    /// The results that only a pass with the old sheets can use go away too: the results of the layout, the kept box
    /// tree, and the styles that the page kept for the reads of a script. A new parsed form asks for a pass that
    /// computes all styles (`style_dirty`), and that pass frees them before its cascade. The styles of the nodes and
    /// of the animator stay: that pass reads them as the styles before the change.
    fn make_room(&mut self, slot: usize) {
        let mut gone: Vec<Rc<Stylesheet>> = self.slots[slot].sheet.take().into_iter().collect();
        let mut todo = std::mem::take(&mut self.stale);
        while let Some(slot) = todo.pop() {
            gone.extend(self.slots[slot].sheet.take());
            todo.extend(&self.slots[slot].imports);
        }
        if !gone.is_empty() {
            let has = |set: &Rc<RuleSet>| gone.iter().any(|sheet| set.has_sheet(sheet));
            if self.rules.as_ref().is_some_and(has) {
                self.rules = None;
            }
            self.scope_rules.sets.retain(|_, set| !has(set));
            if gone.iter().any(|sheet| !sheet.font_faces.is_empty()) {
                self.fonts.release_rules(false, self.hosts.text.get_mut());
            }
            self.svgs.get_mut().forget_styles();
        }
        self.hidden_styles = Default::default();
        self.drop_layout();
        self.drop_boxes();
    }

    /// The slots whose sheets wait, in the order of the document: the sheet of an element or of a script first, then
    /// the sheets that it imports. Each has its text, or `None` if the text is the text of the file of the slot.
    fn waiting_sheets(&self) -> Vec<(usize, Option<Rc<str>>)> {
        let mut out: Vec<(usize, Option<Rc<str>>)> = Vec::new();
        let mut seen = vec![false; self.slots.len()];
        let waits = |slot: usize| self.slots[slot].sheet.is_none() && self.slots[slot].source.is_some();
        for s in &self.doc_sheets {
            // The file of a `link` element whose rules a script changed rests: no code reads its rules (`rest_file`).
            let mut todo: Vec<usize> = Vec::new();
            if !std::mem::replace(&mut seen[s.slot], true) {
                if waits(s.slot) {
                    out.push(match (&s.edited, s.file) {
                        (Some(edited), _) => (s.slot, Some(edited.0.clone())),
                        (None, Some(file)) => (file, None),
                        (None, None) => (s.slot, Some(s.key.text.clone())),
                    });
                }
                todo.push(s.slot);
            }
            // A sheet that waits has no imports: `parse_sheet` makes them.
            while let Some(slot) = todo.pop() {
                for &child in &self.slots[slot].imports {
                    if !std::mem::replace(&mut seen[child], true) {
                        if waits(child) {
                            out.push((child, self.slots[child].edited.as_ref().map(|(rules, _)| rules.text())));
                        }
                        todo.push(child);
                    }
                }
            }
        }
        out
    }

    /// Parses the sheets of the document again after a refusal, in the order of the document, each under the layout
    /// limit. Returns false if they do not fit: then the document has no parsed sheet again.
    fn restore_sheets(&mut self) -> bool {
        self.sheets_out = false;
        self.sheets_cut = false;
        for (slot, text) in self.waiting_sheets() {
            if !self.parse_again(slot, text) {
                self.sheets_cut = false;
                return false;
            }
        }
        // The import of a sheet that waited can have a `data:` URL: its sheet is there now, or it did not fit.
        self.sheets_cut = false;
        !self.sheets_out
    }

    /// Parses the sheet of a slot again. `text`: the rules of a script or the text of an element, or `None` for the text
    /// of the file of the slot. Returns the result of `parse_sheet`.
    fn parse_again(&mut self, slot: usize, text: Option<Rc<str>>) -> bool {
        if let Some(text) = text {
            return self.parse_sheet(slot, &text);
        }
        // The parser reads the text of the file in its place. No code reads the file of the slot in the parse.
        let Some(text) = self.slots[slot].file.as_mut().map(|f| std::mem::take(&mut f.text)) else { return true };
        let fits = self.parse_sheet(slot, &text);
        if let Some(file) = &mut self.slots[slot].file {
            file.text = text;
        }
        fits
    }

    /// The slot of a file and the slots of the sheets that it imports.
    fn with_imports(&self, file: usize) -> Vec<usize> {
        let mut out = vec![file];
        let mut next = 0;
        while let Some(slot) = out.get(next) {
            out.extend(&self.slots[*slot].imports);
            next += 1;
        }
        out
    }

    /// The document gets the rules of a `link` element from another slot than the slot of its file: a script changed
    /// them. No code reads the parsed form of the file and of its imports then, so these forms go away before the
    /// parser makes the new form (`make_room`). The files stay (docs/browser-design.md, section 9, "The layout limit").
    fn rest_file(&mut self, file: usize) {
        for slot in self.with_imports(file) {
            self.slots[slot].resting = true;
        }
        self.stale.push(file);
    }

    /// The document uses the rules of the file of a `link` element again: a script took its change back
    /// (`sheet.disabled = false`). The page parses the file and its imports, in the place of the form of the change.
    fn wake_file(&mut self, file: usize) {
        let slots = self.with_imports(file);
        for slot in &slots {
            self.slots[*slot].resting = false;
        }
        self.make_room(file);
        self.style_dirty = true;
        for slot in slots {
            if self.sheets_out {
                // The sheets wait for the next attempt of the refused document.
                return;
            }
            // The first parse of a sheet makes the slots of its imports, and `install_sheet` parses these.
            if self.slots[slot].sheet.is_none() && self.slots[slot].source.is_some() {
                let text = self.slots[slot].edited.as_ref().map(|(rules, _)| rules.text());
                self.parse_again(slot, text);
            }
        }
    }

    /// `initiator`: the type of the element, for the performance timeline.
    fn load_image(&mut self, target: &str, initiator: &'static str) {
        self.load_image_with(target, LoadOptions { initiator, ..Default::default() });
    }

    /// Loads an image for an element with the referrer policy of its `referrerpolicy` attribute.
    fn load_image_with(&mut self, target: &str, options: LoadOptions) {
        if self.image_urls.get(target).is_some() {
            if !options.lazy && matches!(self.image_urls.get(target), Some(ImageState::Loading)) {
                // An element that is not lazy needs the image: the load delays the `load` event of the document now.
                for load in self.loads.values_mut().filter(|l| l.lazy && matches!(l.what, Pending::Image) && l.url == target) {
                    load.lazy = false;
                }
            }
            return;
        }
        if let Some(bytes) = data_url(target) {
            if self.admit_data(crate::csp::Kind::Image, target, &LoadOptions::default()) {
                self.install_image(target, bytes);
            } else {
                self.image_urls.insert(target, ImageState::Failed);
                self.image_done.push((target.to_string(), false));
                // The box of the element shows that the image is broken.
                self.clear_kept();
            }
        } else {
            self.image_urls.insert(target, ImageState::Loading);
            self.request_with(target, Pending::Image, LoadOptions { hidden: options.initiator == "css" && self.hidden_files.has(target), ..options });
        }
    }

    /// Keeps the file of an image. The pixels come when the image shows (`Pictures::show`).
    pub(crate) fn install_image(&mut self, target: &str, bytes: Vec<u8>) {
        let owner = self.image_owner();
        let size = bytes.len();
        let info = if crate::image::sniff(&bytes).is_some() {
            self.pictures.add(bytes, target.len(), &owner).map(|(id, width, height)| ImageInfo { id: ImageId(id), width, height, ratio_only: false })
        } else {
            self.install_svg(&bytes, target.len(), &owner)
        };
        if let Some(info) = info {
            let now = self.now();
            self.metrics.image(info.id.0, size, now);
        }
        self.image_urls.insert(target, info.map_or(ImageState::Failed, ImageState::Ready));
        self.layout_dirty = true;
        // The boxes of each element with the image have another size.
        self.clear_kept();
    }

    /// Keeps the document of an SVG file. The bytes say that the file is SVG; the `Content-Type` header does not. The
    /// paint asks for a drawing at the size that the page shows. `more` is the memory of the URL.
    fn install_svg(&mut self, bytes: &[u8], more: usize, owner: &Owner) -> Option<ImageInfo> {
        let now = self.script_clock();
        let mut memory = self.pictures.room_for_file(owner.foreign);
        let mut document = self.svgs.get_mut().parse(bytes, now, owner.foreign, &mut memory)?;
        let Some(charges) = self.pictures.reserve_file(memory.saturating_add(more), owner.foreign) else {
            self.pictures.refuse(owner);
            return None;
        };
        document.set_memory(charges);
        // The size of an SVG image is its natural size in CSS pixels.
        let n = document.natural();
        let id = self.pictures.new_file();
        self.svgs.get_mut().add_file(id, document);
        Some(ImageInfo { id: ImageId(id), width: n.width.ceil() as u32, height: n.height.ceil() as u32, ratio_only: n.ratio_only })
    }

    /// Finishes the load of a style sheet or of an image.
    fn finish(&mut self, mut load: Load, ok: bool) {
        match load.what {
            Pending::Sheet { slot, media, depth, layers } => {
                // A response with an error status has no style sheet.
                let ok = ok && !(400..600).contains(&load.status);
                let file = if ok {
                    // The text takes the place of the bytes of the response in the Blob budget. The usual file is UTF-8
                    // without a byte order mark: its bytes are the text, and the page makes no second block.
                    let data = std::mem::take(&mut load.data);
                    let css = if crate::net::encoding::sniff_bom(&data).is_some() {
                        crate::navigate::decode_subresource(&data, self.encoding)
                    } else {
                        String::from_utf8(data).unwrap_or_else(|e| crate::navigate::decode_subresource(e.as_bytes(), self.encoding))
                    };
                    load.copy = None;
                    // A load with a CORS mode ended with an error if its CORS check failed.
                    let readable = !load.foreign || load.cors.is_some();
                    self.sheet_file(load.url, css, readable)
                } else {
                    None
                };
                if depth == 0 {
                    self.sheet_done.push((slot, file.is_some()));
                }
                if let Some(file) = file {
                    self.slots[slot].closed = !file.readable || (depth > 0 && self.slots[slot].closed);
                    self.install_sheet(slot, &file.text, &file.base, media, depth, &layers);
                    self.slots[slot].file = Some(file);
                    if depth > 0 && self.edited_imports {
                        // `collect` gives the sheet the rules of the script again: at the next read of a sheet object, or in
                        // the next pass.
                        self.seen_tree = None;
                        self.reselect = true;
                    }
                }
            }
            Pending::Image => {
                if load.foreign && load.cors.is_none() {
                    self.tainted_images.insert(load.url.clone());
                }
                if ok {
                    self.install_image(&load.url, std::mem::take(&mut load.data));
                } else {
                    self.image_urls.insert(&load.url, ImageState::Failed);
                    // The box of the element shows that the image is broken.
                    self.layout_dirty = true;
                    self.clear_kept();
                }
                let ready = matches!(self.image_urls.get(&load.url), Some(ImageState::Ready(_)));
                self.image_done.push((load.url, ready));
            }
            Pending::Font(id) => {
                let ok = ok && !(400..600).contains(&load.status);
                self.install_font(id, ok.then_some(&load.data[..]), &load.url);
            }
            Pending::Document | Pending::Script(_) | Pending::Module(_) | Pending::Icon(_) | Pending::Media { .. } | Pending::Track(_) => {}
        }
    }

    /// The `@font-face` rules of the document: the rules of the sheets of the document, then the rules of the
    /// sheets of each shadow tree in the order of the tree. All rules are in one scope (see `crate::font`).
    fn sync_fonts(&mut self, rules: &RuleSet) {
        let mut all = rules.font_faces.clone();
        let mut seen: Vec<*const RuleSet> = Vec::new();
        for sheet in &self.doc_sheets {
            let Some(set) = sheet.scope.and_then(|root| self.scope_rules.sets.get(&root)) else { continue };
            // The shadow trees with the same sheets have one rule set.
            if !set.font_faces.is_empty() && !seen.contains(&Rc::as_ptr(set)) {
                seen.push(Rc::as_ptr(set));
                all.extend(set.font_faces.iter().cloned());
            }
        }
        if self.fonts.set_rules(&all, self.hosts.text.get_mut()) {
            self.layout_dirty = true;
            self.clear_kept();
        }
    }

    /// Asks for the font files that the text of the last layout uses.
    fn load_used_fonts(&mut self, dom: &Dom) {
        if !self.fonts.can_load() {
            return;
        }
        let Some(root) = &self.fragment else { return };
        for id in self.fonts.scan(root, dom) {
            self.start_font(id);
        }
    }

    /// Asks for the font file of a face that waits: the first entry of its `src` that the host reads. A face
    /// that has no such entry fails.
    pub(crate) fn start_font(&mut self, id: crate::font::FaceId) {
        let formats = crate::font::page_formats(self.hosts.text.get_mut().font_formats());
        let now = self.hosts.clock.now();
        let was = self.fonts.status(id);
        let started = self.fonts.begin(id, formats, now);
        if self.fonts.status(id) != was {
            self.fonts_changed = true;
        }
        let Some((_, source)) = started else { return };
        match data_url(&source.url) {
            Some(bytes) => {
                let ok = self.admit_data(crate::csp::Kind::Font, &source.url, &LoadOptions::default());
                self.install_font(id, ok.then_some(&bytes[..]), "data:");
            }
            None => {
                self.request_with(&source.url, Pending::Font(id), LoadOptions { hidden: self.hidden_files.has(&source.url), ..Default::default() });
            }
        }
    }

    /// Gives the bytes of a font file to the host. `None`: the file did not arrive.
    fn install_font(&mut self, id: crate::font::FaceId, bytes: Option<&[u8]>, url: &str) {
        let now = self.hosts.clock.now();
        self.fonts_changed = true;
        match self.fonts.finish(id, bytes, now, self.hosts.text.get_mut()) {
            // The text has another font now.
            Ok(true) => {
                self.layout_dirty = true;
                self.clear_kept();
            }
            Ok(false) => {}
            Err(reason) => {
                let family = self.fonts.family(id).unwrap_or_default();
                self.log(LogLevel::Warn, format!("The font {url} of the family \"{family}\" did not load: {reason}."));
                // The next entry of `src`, if the face has one. The count of files of a document limits the depth.
                if self.fonts.status(id) == Some(crate::font::FaceStatus::Unloaded) {
                    self.start_font(id);
                }
            }
        }
    }

    /// Adds the sheets of a slot: the imported sheets first. `owner` is `DocSheet::owner`: it is in the list only
    /// for a sheet that reads it, so that two shadow trees with the same sheets have one rule set.
    fn flatten(&self, slot: usize, owner: Option<NodeId>, out: &mut Sheets) {
        if crate::guard::stack_low() {
            return;
        }
        for &i in &self.slots[slot].imports {
            self.flatten(i, owner, out);
        }
        if let Some(s) = &self.slots[slot].sheet {
            out.push((Origin::Author, s.clone(), owner.filter(|_| s.implicit_scope)));
        }
    }

    /// Reads the base URL of the document. The parser calls it before it resolves the URL of a script, because a
    /// `base` element before the script changes that URL. The result is the number of the nodes that it read.
    pub(crate) fn refresh_base(&mut self, dom: &Dom) -> u64 {
        // A task can add many scripts, and each one comes here: the search must not walk the same tree again.
        let seen = (self.doc_id, dom.version(), self.url.clone());
        if self.base_seen.as_ref() == Some(&seen) {
            return 0;
        }
        self.base_seen = Some(seen);
        // Without a `base` element the base URL is the URL of the document. A document with the URL `about:blank`
        // or `about:srcdoc` has the base URL of its parent.
        self.base_url = match &self.fallback_base {
            Some(base) if self.url.starts_with("about:") => base.clone(),
            _ => self.url.clone(),
        };
        // The first `base` element with an `href` gives the base URL.
        let nodes = dom.descendants(dom.document());
        if let Some(href) = nodes.iter().find(|n| dom.is_html(**n, "base") && dom.has_attr(**n, "href")).and_then(|n| dom.attr(*n, "href")) {
            let base = resolve(&self.url, href);
            if self.base_permitted(&base) {
                self.base_url = base;
            }
        }
        nodes.len() as u64
    }

    /// The image source that an `img` element shows on this device: the URL, and the pixel density of the image.
    /// The selection reads `src`, `srcset`, `sizes`, and the `source` elements of a `picture` (`crate::srcset`).
    /// An image button (`input`) has only `src`, with the density 1.
    pub(crate) fn element_source(&self, dom: &Dom, node: NodeId) -> Option<(String, f32)> {
        if dom.is_html(node, "input") {
            return dom.attr(node, "src").filter(|s| !s.is_empty()).map(|src| (resolve(&self.base_url, src), 1.0));
        }
        if crate::svg::inline::is_svg(dom, node, "image") {
            return crate::svg::inline::href(dom, node).map(|href| (resolve(&self.base_url, href), 1.0));
        }
        let choice = crate::srcset::select(dom, node, &self.device())?;
        Some((resolve(&self.base_url, &choice.url), choice.density))
    }

    /// The number of an image source for `ElementData::image_source` and `ElementData::lazy_source`. It is never 0.
    pub(crate) fn image_number(&self, target: &str) -> u64 {
        self.image_urls.hash(target) | 1
    }

    /// Loads the source of an `img` element with the referrer policy of the element.
    pub(crate) fn load_element_image(&mut self, dom: &Dom, node: NodeId, target: &str, lazy: bool) {
        self.load_image_with(target, LoadOptions { policy: element_policy(dom, node), image_set: image_set(dom, node), initiator: "img", lazy, ..Default::default() });
    }

    /// True if the page has the image of a URL, and it decoded its header.
    pub(crate) fn has_image(&self, target: &str) -> bool {
        matches!(self.image_urls.get(target), Some(ImageState::Ready(_)))
    }

    /// The natural size in pixels of an image of a fragment.
    pub(crate) fn image_size(&self, id: ImageId) -> Option<(u32, u32)> {
        self.svgs.borrow().natural(id).or_else(|| self.pictures.size(id.0))
    }

    /// The full URL of an image of a style, and the image if it is complete.
    pub(crate) fn style_image(&self, url: &str) -> Option<(String, ImageInfo)> {
        crate::navigate::UrlMemo::with(&self.url_memo, &self.base_url, url, |url| match self.image_urls.get(url) {
            Some(ImageState::Ready(info)) => Some((url.to_string(), *info)),
            _ => None,
        })
    }

    /// True if the image at `url` is of another origin, and the document must not read it.
    pub(crate) fn is_tainted(&self, url: &str) -> bool {
        self.tainted_images.contains(url)
    }

    /// `$.image('load', el)`: a script set the `src` or the `srcset` of an image. The image loads also when it is
    /// not in the tree (`new Image()`), and the element gets a `load` or an `error` event.
    pub(crate) fn script_image(&mut self, dom: &Dom, node: NodeId) {
        let source = self.element_source(dom, node).map(|s| s.0);
        if source.as_deref().is_some_and(|target| self.lazy_waits(dom, node, target)) {
            // `collect` puts an element of the document into the list of the lazy elements.
            self.wait_lazy(dom, node);
            return;
        }
        if let Some(target) = &source {
            self.load_element_image(dom, node, target, false);
            self.image_urls.scripted.insert(self.image_urls.hash(target));
        }
        self.note_image(dom, node, source, true);
    }

    /// Gives an element that shows an image its `load` or `error` event for a source, one time. The event comes when the
    /// image is complete. `None`: the element selects no source. It gets `error` if it has `src`. `again`: it gets the
    /// event also if the source is the old one.
    pub(crate) fn note_image(&mut self, dom: &Dom, node: NodeId, source: Option<String>, again: bool) {
        let Some(e) = dom.element(node) else { return };
        let number = match &source {
            Some(target) => self.image_number(target),
            None if dom.is_html(node, "img") && dom.has_attr(node, "src") => 2,
            None => 0,
        };
        let old = e.image_source.replace(number);
        if old == number && !again {
            return;
        }
        if old != 0 {
            // The event of the old source does not come.
            self.image_waiters.retain(|(n, _)| *n != node);
            self.resource_events.retain(|(n, _)| *n != node);
            self.resource_dispatch.retain(|(n, _)| *n != node);
        }
        match source.as_ref().and_then(|target| self.image_urls.get(target)) {
            Some(ImageState::Ready(_)) => self.resource_events.push((node, true)),
            Some(ImageState::Failed) => self.resource_events.push((node, false)),
            _ => match source {
                Some(target) => self.image_waiters.push((node, target)),
                None if number != 0 => self.resource_events.push((node, false)),
                None => {}
            },
        }
    }

    /// A lazy element waits for its load (`crate::lazy`): the event of its old source does not come, and it has no source.
    fn wait_lazy(&mut self, dom: &Dom, node: NodeId) {
        let Some(e) = dom.element(node) else { return };
        if e.image_source.replace(0) != 0 {
            self.image_waiters.retain(|(n, _)| *n != node);
            self.resource_events.retain(|(n, _)| *n != node);
            self.resource_dispatch.retain(|(n, _)| *n != node);
        }
    }

    /// `$.image('info', el)`: `complete`, `naturalWidth`, `naturalHeight`, and `currentSrc` of an `img` element.
    /// The natural size is the size of the image in pixels divided by the pixel density of the source. A lazy image that
    /// waits is not complete, and it has no current source, as in Chrome.
    pub(crate) fn image_facts(&self, dom: &Dom, node: NodeId) -> (bool, u32, u32, String) {
        let Some((target, density)) = self.element_source(dom, node) else { return (true, 0, 0, String::new()) };
        if self.lazy_waits(dom, node, &target) {
            return (false, 0, 0, String::new());
        }
        let natural = |pixels: u32| (pixels as f32 / density).round() as u32;
        match self.image_urls.get(&target) {
            Some(ImageState::Ready(info)) => (true, natural(info.width), natural(info.height), target),
            Some(ImageState::Failed) => (true, 0, 0, target),
            _ => (false, 0, 0, target),
        }
    }

    /// The end of a task: each placeholder gets the frame that its `OffscreenCanvas` offered in the task. The
    /// canvases of the workers of `suspended` wait: their task is not at its end.
    pub(crate) fn commit_surfaces(&mut self, suspended: &[u32]) {
        if self.surface_offers.is_empty() {
            return;
        }
        let mut waiting = Vec::new();
        for surface in std::mem::take(&mut self.surface_offers) {
            if suspended.contains(&surface.worker.get()) {
                waiting.push(surface);
                continue;
            }
            if surface.commit() {
                // The document of the placeholder paints again.
                self.canvas_epoch += 1;
            }
            if surface.refused.replace(false) {
                self.log(LogLevel::Warn, "The canvases of the page hold too much memory for a frame of an OffscreenCanvas: its canvas element shows nothing.".to_string());
            }
        }
        self.surface_offers = waiting;
    }

    /// The image of an `img` element for a canvas.
    pub(crate) fn canvas_image(&mut self, dom: &Dom, node: NodeId) -> CanvasImage {
        let Some((target, density)) = self.element_source(dom, node) else { return CanvasImage::None };
        // A lazy image that waits has no image, and a draw does not start its load.
        if self.lazy_waits(dom, node, &target) {
            return CanvasImage::None;
        }
        // The page can forget the image of an element outside of the tree (`Page::forget_images`).
        self.load_element_image(dom, node, &target, false);
        match self.image_urls.get(&target) {
            Some(ImageState::Ready(info)) if self.pictures.is_broken(info.id.0) => CanvasImage::Broken,
            Some(ImageState::Ready(info)) => CanvasImage::Ready { id: info.id, width: info.width, height: info.height, density, clean: !self.tainted_images.contains(&target) },
            Some(ImageState::Failed) => CanvasImage::Broken,
            _ => CanvasImage::None,
        }
    }

    /// The style sheet that a `link` element asks for, or `None`.
    fn link_source(&self, dom: &Dom, n: NodeId) -> Option<LinkSource> {
        let rel = dom.attr(n, "rel").unwrap_or("").to_ascii_lowercase();
        // An alternative sheet loads and has its object, as in Chrome, but it applies only after a script enabled it
        // (`Core::apply_sheet_sets`).
        let is_sheet = rel.split_ascii_whitespace().any(|t| t == "stylesheet");
        let alternate = rel.split_ascii_whitespace().any(|t| t == "alternate");
        // A script disables a sheet with the `disabled` attribute (`link.disabled = true`).
        let is_sheet = is_sheet && dom.attr(n, "disabled").is_none();
        let href = dom.attr(n, "href").filter(|h| is_sheet && !h.is_empty())?;
        let media = dom.attr(n, "media").map(str::trim_ascii).unwrap_or("");
        let target = resolve(&self.base_url, href);
        let cors = cors_mode(dom, n);
        let integrity = dom.attr(n, "integrity").unwrap_or("").to_string();
        let nonce = if self.csp.is_empty() { String::new() } else { crate::policy::element_nonce(dom, n) };
        let key = format!("l{media}\0{target}\0{cors:?}\0{integrity}\0{alternate}");
        Some(LinkSource { key, target, alternate, options: LoadOptions { cors, integrity, policy: element_policy(dom, n), nonce, ..Default::default() } })
    }

    /// The sheet of a `link` element whose file is complete. The bindings call it (`link.sheet`).
    pub(crate) fn link_sheet(&mut self, dom: &Dom, n: NodeId) -> Option<LinkSheet> {
        let key = self.link_source(dom, n)?.key;
        if !self.doc_sheets.iter().any(|s| s.node == n && s.key.head == key) {
            // The element is new, or it has new attributes.
            self.collect(dom);
        }
        let source = self.link_source(dom, n)?;
        let slot = self.doc_sheets.iter().find(|s| s.node == n && s.key.head == source.key)?.file?;
        let file = self.slots[slot].file.as_ref()?;
        Some(LinkSheet { id: file.id, href: source.target, readable: file.readable })
    }

    /// The sheet of an `@import` rule whose file is complete. `path` has the index of each `@import` rule, from the sheet
    /// of the element on.
    pub(crate) fn import_sheet(&mut self, dom: &Dom, n: NodeId, path: &[u32]) -> Option<LinkSheet> {
        if self.seen_tree != Some(dom.tree_version()) {
            self.collect(dom);
        }
        let mut slot = self.doc_sheets.iter().find(|s| s.node == n)?.slot;
        let mut href = String::new();
        for i in path {
            slot = *self.slots[slot].imports.get(*i as usize)?;
            href.clone_from(&self.slots[slot].import_url);
        }
        let file = self.slots[slot].file.as_ref()?;
        Some(LinkSheet { id: file.id, href, readable: file.readable })
    }

    /// The imported sheets below a slot with the rules of a script that are not in `edits` any more: a script took the
    /// change back (`sheet.disabled = false`).
    fn undone_imports(&self, root: usize, edits: &[(Vec<u32>, crate::js::sheets::SharedRules)]) -> Vec<usize> {
        let mut out = Vec::new();
        let mut todo = vec![(root, Vec::new())];
        while let Some((parent, path)) = todo.pop() {
            for (&slot, i) in self.slots[parent].imports.iter().zip(0u32..) {
                let mut path: Vec<u32> = path.clone();
                path.push(i);
                if self.slots[slot].edited.is_some() && !edits.iter().any(|e| e.0 == path) {
                    // The parse of its file makes the slots of its imports again.
                    out.push(slot);
                } else if !self.slots[slot].imports.is_empty() {
                    todo.push((slot, path));
                }
            }
        }
        out
    }

    /// Gives the imported sheets below a slot the rules that a script gave them, or the rules of their files again.
    /// Returns true if a sheet changed.
    fn edit_imports(&mut self, root: usize, edits: &[(Vec<u32>, crate::js::sheets::SharedRules)]) -> bool {
        let mut changed = false;
        for slot in self.undone_imports(root, edits) {
            let entry = &mut self.slots[slot];
            entry.edited = None;
            let (Some(file), Some((media, depth, layers))) = (&mut entry.file, entry.import.clone()) else { continue };
            // The parser reads the text in its place. No code reads the file of the slot in the parse.
            let (text, base) = (std::mem::take(&mut file.text), file.base.clone());
            let imports = std::mem::take(&mut entry.imports);
            self.stale.extend(imports);
            self.install_sheet(slot, &text, &base, media, depth, &layers);
            if let Some(file) = &mut self.slots[slot].file {
                file.text = text;
            }
            changed = true;
        }
        for (path, rules) in edits {
            let found = path.iter().try_fold(root, |slot, i| self.slots[slot].imports.get(*i as usize).copied());
            let Some(slot) = found.filter(|s| *s != root) else { continue };
            let entry = &self.slots[slot];
            let (Some(file), Some(import)) = (&entry.file, &entry.import) else { continue };
            if !file.readable || entry.edited.as_ref().is_some_and(|(r, v)| Rc::ptr_eq(r, rules) && *v == rules.version()) {
                continue;
            }
            let (base, (media, depth, layers)) = (file.base.clone(), import.clone());
            // The sheets that the old rules import go away with the old rules.
            let imports = std::mem::take(&mut self.slots[slot].imports);
            self.stale.extend(imports);
            self.install_sheet(slot, &rules.text(), &base, media, depth, &layers);
            self.slots[slot].edited = Some((rules.clone(), rules.version()));
            changed = true;
        }
        changed
    }

    /// The text of the file of a `LinkSheet`, if the document can read it.
    pub(crate) fn link_sheet_text(&self, id: usize) -> Option<&str> {
        self.slots.iter().filter_map(|s| s.file.as_ref()).find(|f| f.id == id)?.open_text()
    }

    /// The slot that the document uses for a `link` element: the slot of its file, or a slot with the rules or the media
    /// queries that a script gave to the sheet.
    fn edited_slot(&mut self, dom: &Dom, n: NodeId, file: usize, media: &str, old: &[DocSheet]) -> (usize, Option<EditedText>) {
        let Some(source) = self.slots[file].file.as_ref() else { return (file, None) };
        // The slot with the rules of an older change.
        let older = old.iter().filter(|s| s.node == n && s.file == Some(file) && s.slot != file).map(|s| s.slot);
        let edit = crate::dom::sheet_edit(dom, n, &source.id.to_string());
        let rules = match edit.map(|e| (&e.rules, &e.media)) {
            Some((Some(rules), _)) => Some(rules.text()),
            // The document has no text of a file that it must not read: its media queries do not change.
            Some((None, Some(_))) => source.open_text().map(Rc::from),
            _ => None,
        };
        let Some((edit, rules)) = edit.zip(rules) else {
            // The document uses the rules of the file.
            if self.slots[file].resting {
                self.stale.extend(older);
                self.wake_file(file);
            }
            return (file, None);
        };
        let edited = (rules, edit.media.clone().unwrap_or_else(|| media.to_string()));
        let base = source.base.clone();
        let slot = match old.iter().find(|s| s.node == n && s.file == Some(file) && s.edited.as_ref() == Some(&edited)) {
            Some(s) => s.slot,
            None => {
                // The sheet with the rules of an older change goes away, and the parsed form of the file too.
                self.stale.extend(older);
                self.rest_file(file);
                let slot = self.new_slot(None);
                self.install_sheet(slot, &edited.0, &base, media_texts(&edited.1), 0, &ImportLayers::default());
                slot
            }
        };
        (slot, Some(edited))
    }

    /// Decides which sheets of the document tree apply (CSSOM, section 6.2, "Style sheet collections"; HTML Standard,
    /// section 4.6.7, "Link type stylesheet"). A sheet without a title applies. A sheet with a title applies if the title
    /// is the preferred name. An alternative sheet applies only if a script removed the `disabled` attribute of its
    /// `link` element and it has a title; such a removal enables a sheet with another title too. Chrome does the same.
    /// The sheets of the shadow trees have no sets.
    /// `meta` is the last `<meta http-equiv=default-style>` of the document tree.
    fn apply_sheet_sets(&mut self, dom: &Dom, meta: Option<NodeId>) {
        if let Some(content) = meta.and_then(|n| dom.attr(n, "content")).filter(|c| !c.is_empty()) {
            if self.sheet_sets.meta.as_deref() != Some(content) {
                self.sheet_sets.meta = Some(content.to_string());
                self.sheet_sets.preferred = Some(Rc::from(content));
            }
        }
        for s in self.doc_sheets.iter_mut().filter(|s| s.scope.is_none()) {
            if self.sheet_sets.preferred.is_none() && !s.title.is_empty() && !s.alternate {
                self.sheet_sets.preferred = Some(s.title.clone());
            }
            let enabled = dom.explicitly_enabled(s.node);
            s.off = if s.alternate { s.title.is_empty() || !enabled } else { !enabled && !s.title.is_empty() && self.sheet_sets.preferred.as_ref() != Some(&s.title) };
        }
    }

    /// Reads the document for the things that the page keeps outside of the tree: the base URL, the title,
    /// the style sheets, and the images. The page calls it after each change of the tree.
    ///
    /// The function first reads the key of each sheet that the document has now. An old sheet whose key is not there
    /// is in `stale`, so its parsed form goes away before the parser reads a new sheet (`make_room`).
    fn collect(&mut self, dom: &Dom) {
        // The parser of a sheet stops when the counter of the document is full, and a foreign document has one half of
        // the limit. The first `collect` of a document of a frame runs before its first pass: the counter learns here
        // if the document is a foreign document (`count_styles`).
        let foreign = crate::frames::foreign_core(dom, self);
        self.styles_counter().set_foreign(foreign);
        // The style sheets and the images of a shadow tree count too.
        let nodes: Vec<NodeId> = dom.composed_descendants(dom.document());
        let shadow = dom.has_shadow_trees();
        let mode = dom.quirks_mode();
        if std::mem::replace(&mut self.quirks, mode) != mode {
            // The layout reads the mode.
            self.style_dirty = true;
        }
        self.refresh_base(dom);
        self.title.clear();
        let old = std::mem::take(&mut self.doc_sheets);
        let mut reparsed = false;
        self.edited_imports = false;
        let media_of = |n: NodeId| match crate::dom::style_edit(dom, n).and_then(|e| e.media.as_ref()).filter(|_| !dom.is_html(n, "link")) {
            Some(media) => media.clone(),
            None => dom.attr(n, "media").map(str::trim_ascii).unwrap_or("").to_string(),
        };
        let mut has_title = false;
        let mut default_style = None;
        self.schemes = schemes_of(dom, &nodes);
        self.icon_items.clear();
        self.icon_version += 1;
        self.read_viewport_tag(dom, &nodes);
        let lazy = std::mem::take(&mut self.lazy.images);
        // The sheets that the document has now. A `style` element in a shadow tree with the text of another one has
        // the sheet of that one: each instance of a component has the same text. The shadow roots with the same
        // sheet of a script share its slot.
        let same = |s: &DocSheet, node: NodeId, key: &SheetKey, shared: bool| s.key == *key && (s.node == node || (shared && s.scope.is_some()));
        let mut used = vec![false; old.len()];
        let mut elements: Vec<SheetElement> = Vec::new();
        for &n in &nodes {
            if !(dom.is_html(n, "style") || dom.is_html(n, "link") || crate::svg::inline::is_svg(dom, n, "style")) {
                continue;
            }
            let scope = if shadow { dom.containing_shadow_root(n) } else { None };
            let media = media_of(n);
            // A `style` element of SVG is a style sheet of the document, as a `style` element of HTML is.
            let link = if dom.is_html(n, "link") {
                let Some(link) = self.link_source(dom, n) else { continue };
                Some(link)
            } else {
                None
            };
            let mut key = link.as_ref().map_or_else(|| style_key(dom, n, &media), |l| SheetKey { head: l.key.clone(), text: Rc::from("") });
            if scope.is_some() && link.is_none() && crate::dom::style_edit(dom, n).is_some_and(|e| !e.imports.is_empty()) {
                // The sheet belongs to this element only: a script changed a sheet that it imports.
                key.head.push_str(&format!("\0{n:?}"));
            }
            let was = old.iter().position(|s| same(s, n, &key, scope.is_some() && link.is_none()));
            elements.push(SheetElement { node: n, media, link, key, was });
        }
        let roots: Vec<NodeId> = std::iter::once(dom.document()).chain(nodes.iter().copied().filter(|n| shadow && dom.shadow_data(*n).is_some())).collect();
        let adopted_key = |a: &crate::dom::AdoptedSheet| SheetKey { head: format!("a{}", a.media), text: a.rules.text() };
        let adopted = roots.iter().flat_map(|root| crate::dom::adopted_sheets(dom, *root).iter().map(|a| (*root, adopted_key(a))));
        let adopted = adopted.filter_map(|(root, key)| old.iter().position(|s| same(s, root, &key, root != dom.document())));
        for i in elements.iter().filter_map(|e| e.was).chain(adopted).collect::<Vec<_>>() {
            used[i] = true;
        }
        let mut live = vec![false; self.slots.len()];
        for s in old.iter().zip(&used).filter(|(_, used)| **used).map(|(s, _)| s) {
            live[s.slot] = true;
            live[s.file.unwrap_or(s.slot)] = true;
        }
        self.stale = old.iter().flat_map(|s| [Some(s.slot), s.file]).flatten().filter(|slot| !live[*slot]).collect();
        let mut elements = elements.into_iter().peekable();
        for &n in &nodes {
            let scope = if shadow { dom.containing_shadow_root(n) } else { None };
            if scope.is_none() && dom.is_html(n, "meta") && dom.attr(n, "http-equiv").is_some_and(|v| v.trim_ascii().eq_ignore_ascii_case("default-style")) {
                default_style = Some(n);
            }
            if self.frame_id == 0 && scope.is_none() && (dom.is_html(n, "link") || dom.is_html(n, "meta")) {
                self.icon_items.read(dom, n);
            }
            if dom.is_html(n, "title") && !has_title && scope.is_none() {
                has_title = true;
                self.title = dom.text_content(n).split_ascii_whitespace().collect::<Vec<_>>().join(" ");
            } else if let Some(SheetElement { media, link, key, was, .. }) = elements.next_if(|e| e.node == n) {
                let is_link = link.is_some();
                let alternate = link.as_ref().is_some_and(|l| l.alternate);
                let shared = scope.is_some() && !is_link;
                let found = was.map(|i| &old[i]).or_else(|| self.doc_sheets.iter().find(|s| same(s, n, &key, shared))).map(|s| s.file.unwrap_or(s.slot));
                let slot = match found {
                    Some(slot) => slot,
                    None => {
                        let media = media_texts(&media);
                        let slot = self.new_slot(None);
                        // An alternative sheet does not block the scripts and the rendering, as in Chrome.
                        self.slots[slot].blocking = self.phase <= Phase::Deferred && dom.source_line(n) > 0 && !alternate;
                        match link {
                            Some(l) => self.load_sheet_with(slot, &l.target, media, 0, ImportLayers::default(), l.options),
                            // A sheet that the policies do not permit keeps its empty slot.
                            None if !self.csp.is_empty() && !self.csp.style_element_ok(dom, n) => {}
                            None => {
                                let base = self.base_url.clone();
                                self.install_sheet(slot, &key.text, &base, media, 0, &ImportLayers::default());
                            }
                        }
                        slot
                    }
                };
                let file = is_link.then_some(slot);
                let (slot, edited) = if is_link { self.edited_slot(dom, n, slot, &media, &old) } else { (slot, None) };
                let edit = match file.and_then(|f| self.slots[f].file.as_ref()) {
                    Some(file) => crate::dom::sheet_edit(dom, n, &file.id.to_string()),
                    None => crate::dom::style_edit(dom, n).filter(|_| !is_link),
                };
                let imports = edit.map_or(&[][..], |e| &e.imports);
                self.edited_imports |= !imports.is_empty();
                reparsed |= self.edit_imports(slot, imports);
                let owner = dom.parent_element(n).or_else(|| scope.and_then(|root| dom.shadow_host(root)));
                let (title, alternate) = match old.iter().find(|s| s.node == n && s.key == key) {
                    Some(s) => (s.title.clone(), s.alternate),
                    None => (Rc::from(dom.attr(n, "title").unwrap_or("")), alternate),
                };
                self.doc_sheets.push(DocSheet { node: n, key, slot, file, edited, scope, owner, title, alternate, off: false });
            } else if let Some((target, kind)) = self.picture_source(dom, n) {
                if kind == "img" && self.lazy_waits(dom, n, &target) {
                    // The element waits until its box comes near the viewport (`crate::lazy`).
                    self.wait_lazy(dom, n);
                    self.lazy.images.push(n);
                    continue;
                }
                let policy = if matches!(kind, "img" | "image") { element_policy(dom, n) } else { None };
                self.load_image_with(&target, LoadOptions { policy, image_set: kind == "img" && image_set(dom, n), initiator: kind, ..Default::default() });
                if matches!(kind, "img" | "input") || crate::svg::inline::is_svg(dom, n, "image") {
                    self.note_image(dom, n, Some(target), false);
                }
            } else if dom.is_html(n, "img") {
                self.note_image(dom, n, None, false);
            }
        }
        if lazy != self.lazy.images {
            self.lazy.stale = true;
        }
        // The sheets that a script gave to the document or to a shadow root (`adoptedStyleSheets`) come after the
        // sheets of the elements of the tree.
        for root in roots {
            let scope = (root != dom.document()).then_some(root);
            for sheet in crate::dom::adopted_sheets(dom, root) {
                let key = adopted_key(sheet);
                let same = |s: &&DocSheet| same(s, root, &key, scope.is_some());
                let found = old.iter().find(same).or_else(|| self.doc_sheets.iter().find(same)).map(|s| s.slot);
                let slot = found.unwrap_or_else(|| {
                    let media = media_texts(&sheet.media);
                    let slot = self.new_slot(None);
                    let base = self.base_url.clone();
                    self.install_sheet(slot, &key.text, &base, media, 0, &ImportLayers::default());
                    slot
                });
                let owner = match scope {
                    Some(root) => dom.shadow_host(root),
                    None => dom.children(root).find(|c| dom.is_element(*c)),
                };
                self.doc_sheets.push(DocSheet { node: root, key, slot, file: None, edited: None, scope, owner, title: Rc::from(""), alternate: false, off: false });
            }
        }
        self.apply_sheet_sets(dom, default_style);
        // A change of the sheets of a shadow tree gives new styles only to that tree (`scope_rule_sets`).
        let of_document = |list: &[DocSheet]| list.iter().filter(|s| s.scope.is_none() && !s.off).map(|s| s.slot).collect::<Vec<_>>();
        if of_document(&old) != of_document(&self.doc_sheets) {
            self.style_dirty = true;
        }
        self.stale.clear();
        self.free_unused_slots(&old, reparsed);
    }

    /// The URL of the image that an element of the tree shows, and the type of the element for the performance timeline.
    fn picture_source(&self, dom: &Dom, n: NodeId) -> Option<(String, &'static str)> {
        if dom.is_html(n, "img") {
            // Only the source that the element shows on this device loads.
            self.element_source(dom, n).map(|(target, _)| (target, "img"))
        } else if crate::svg::inline::is_svg(dom, n, "image") || crate::svg::inline::is_svg(dom, n, "feImage") {
            // A filter reads only a `data:` URL.
            let href = crate::svg::inline::href(dom, n).filter(|h| crate::svg::inline::is_svg(dom, n, "image") || h.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")));
            href.map(|h| (resolve(&self.base_url, h), "image"))
        } else if dom.is_html(n, "video") {
            dom.attr(n, "poster").filter(|s| !s.is_empty()).map(|s| (resolve(&self.base_url, s), "video"))
        } else if dom.is_html(n, "input") && dom.attr(n, "type") == Some("image") {
            dom.attr(n, "src").filter(|s| !s.is_empty()).map(|s| (resolve(&self.base_url, s), "input"))
        } else {
            None
        }
    }

    /// The ready images that no element of the tree and no style of the document uses: true if a script asked for the
    /// image (it can have an element outside of the tree), the last use, and the id.
    fn idle_images(&self, dom: &Dom) -> Vec<(bool, u64, u32)> {
        // A `load` event that waits needs its image.
        let waiting = self.image_waiters.iter().map(|(n, _)| *n).chain(self.resource_events.iter().map(|(n, _)| *n));
        let mut used: HashSet<String> = waiting.filter_map(|n| self.element_source(dom, n)).map(|s| s.0).collect();
        for n in dom.composed_descendants(dom.document()) {
            used.extend(self.picture_source(dom, n).map(|s| s.0));
            self.style_images(dom, n, &mut |url, _| {
                used.insert(url);
            });
        }
        self.image_urls.ready().filter(|(url, _)| !used.contains(*url)).map(|(url, info)| (self.image_urls.scripted.contains(&self.image_urls.hash(url)), self.pictures.used(info.id.0), info.id.0)).collect()
    }

    /// The URLs of the images of the computed styles of an element: the background images, and the images of list
    /// markers and of generated content.
    /// The second argument of `f` is true for the image of `shape-outside`.
    fn style_images(&self, dom: &Dom, n: NodeId, f: &mut dyn FnMut(String, bool)) {
        let pseudos = [Pseudo::Before, Pseudo::After, Pseudo::Marker, Pseudo::Backdrop].into_iter().filter_map(|p| dom.pseudo_style(n, p));
        for style in dom.style(n).into_iter().chain(pseudos) {
            style.image_urls(&mut |u| f(resolve(&self.base_url, u), false));
            if let Some(u) = style.shape_image() {
                f(resolve(&self.base_url, u), true);
            }
        }
    }

    /// The document of this frame as the owner of its images.
    pub(crate) fn image_owner(&mut self) -> Rc<Owner> {
        let foreign = self.frame_id != 0 && self.other_origin(&self.top_url);
        self.image_owner.get_or_insert_with(|| Owner::new(self.url.clone(), foreign)).clone()
    }

    /// Makes the rule sets of the shadow trees current. Returns the hosts of the shadow trees whose rules changed.
    fn scope_rule_sets(&mut self, dom: &Dom, rules: &Rc<RuleSet>) -> Vec<NodeId> {
        if self.scope_rules.sets.is_empty() && self.doc_sheets.iter().all(|s| s.scope.is_none()) {
            return Vec::new();
        }
        let device = self.device();
        // The sheets of each shadow root, in the order of the tree.
        let mut sheets: Vec<(NodeId, Sheets)> = Vec::new();
        for s in self.doc_sheets.iter().filter(|s| s.scope.is_some()) {
            let root = s.scope.expect("a sheet of a shadow tree");
            let i = sheets.iter().position(|(r, _)| *r == root).unwrap_or_else(|| {
                sheets.push((root, Sheets::new()));
                sheets.len() - 1
            });
            self.flatten(s.slot, s.owner, &mut sheets[i].1);
        }
        let mut changed: Vec<NodeId> = Vec::new();
        let mut sets: HashMap<NodeId, Rc<RuleSet>> = HashMap::new();
        for (root, list) in sheets {
            // The shadow trees with the same sheets have one rule set.
            // An `@property` rule of a shadow tree registers nothing: only the rule set of the document has a registry
            // that the cascade reads.
            let old = self.scope_rules.sets.get(&root).filter(|set| set.is_for(&list, device, &[]));
            let set = match old {
                Some(set) => set.clone(),
                None => {
                    changed.push(root);
                    let same = sets.values().chain(self.scope_rules.sets.values()).find(|set| set.is_for(&list, device, &[]));
                    same.cloned().unwrap_or_else(|| Rc::new(RuleSet::new(&list, device, &[])))
                }
            };
            sets.insert(root, set);
        }
        changed.extend(self.scope_rules.sets.keys().filter(|r| !sets.contains_key(r)));
        let stale = self.scope_rules.features.is_none() && !sets.is_empty();
        self.scope_rules.sets = sets;
        if !changed.is_empty() || stale || self.style_dirty {
            self.scope_rules.features = (!self.scope_rules.sets.is_empty()).then(|| {
                let mut features = rules.features.clone();
                let mut seen: Vec<*const RuleSet> = Vec::new();
                for set in self.scope_rules.sets.values() {
                    if !seen.contains(&Rc::as_ptr(set)) {
                        seen.push(Rc::as_ptr(set));
                        features.merge(&set.features);
                    }
                }
                Kept::new(features)
            });
            crate::count::full();
        }
        // The GC can have collected a shadow root that has no sheet now.
        changed.into_iter().filter(|r| crate::dom::is_live(dom, *r) && dom.is_shadow_root_node(*r)).filter_map(|r| dom.shadow_host(r)).collect()
    }

    /// The numbers that media queries read.
    pub(crate) fn device(&self) -> Device {
        Device {
            width: self.viewport.width,
            height: self.viewport.height,
            device_pixel_ratio: self.viewport.device_pixel_ratio,
            reduced_motion: self.prefs.reduced_motion,
            touch: self.touch_points > 0,
            color_scheme: self.prefs.color_scheme,
            contrast: self.prefs.contrast,
            schemes: self.schemes,
        }
    }

    /// True if the next `update_layout` computes the styles of all elements.
    pub(crate) fn full_restyle_follows(&self, dom: &Dom) -> bool {
        self.style_dirty || crate::dom::changes_unknown(dom)
    }

    /// The rule set of the style sheets of the page for the device of now. The page keeps it until a style sheet
    /// or the device changes; then all elements need new styles.
    fn rule_set(&mut self) -> Rc<RuleSet> {
        let mut sheets: Sheets = vec![(Origin::UserAgent, self.ua_sheet.clone(), None)];
        if self.has_quirks() {
            sheets.push((Origin::UserAgent, ua::quirks_sheet(), None));
        }
        for s in self.doc_sheets.iter().filter(|s| s.scope.is_none() && !s.off) {
            self.flatten(s.slot, s.owner, &mut sheets);
        }
        let device = self.device();
        if let Some(rules) = &self.rules {
            if rules.is_for(&sheets, device, &self.registered) {
                return rules.clone();
            }
        }
        self.style_dirty = true;
        // A new size of the viewport changes the lengths, and most sizes give no media query a new answer.
        let mut rules = self.rules.take();
        let kept = rules.as_mut().and_then(Rc::get_mut).is_some_and(|set| set.set_device(&sheets, device, &self.registered));
        if !kept {
            // The old rule set goes away before the page makes the new one. The kept box tree names it, and the pass that
            // computes all styles does not use that tree.
            rules = None;
            self.drop_boxes();
        }
        let rules = rules.unwrap_or_else(|| {
            let mut set = RuleSet::new(&sheets, device, &self.registered);
            // The numbers of `random()` stay the same while the document is the same document.
            set.seed = *self.random_seed.get_or_insert_with(|| {
                let mut seed = [0; 8];
                self.hosts.entropy.fill(&mut seed);
                u64::from_le_bytes(seed)
            });
            Rc::new(set)
        });
        self.rules = Some(rules.clone());
        rules
    }

    /// Puts the new styles of elements into the fragment tree, for styles that need no layout (`tree::patch_styles`).
    /// If the fragment tree is not current or does not have a style, layout runs. If the new styles need more memory
    /// than the layout limit, the page refuses them and the result is false.
    pub(crate) fn patch_styles(&mut self, dom: &mut Dom, pairs: &[tree::Patch]) -> bool {
        if pairs.is_empty() {
            return true;
        }
        self.patch_fragments(dom, pairs);
        // The new styles are in the count (`crate::count`). The old ones go away with `pairs`.
        if !self.layout_held.is_over(crate::frames::foreign_core(dom, self)) {
            return true;
        }
        self.refuse_layout(dom);
        false
    }

    fn patch_fragments(&mut self, dom: &Dom, pairs: &[tree::Patch]) {
        let derived = match &mut self.kept_boxes {
            Some(b) => &mut b.derived,
            None => &mut self.derived,
        };
        let patched = !self.layout_dirty && self.fragment.as_mut().is_some_and(|root| tree::patch_styles(root, derived, pairs));
        if patched {
            self.paint_dirty = true;
            self.sticky_memo.take();
            // A transform moves the scrollable overflow of its box, without a layout.
            // The boxes of `around` have the corners of their styles.
            if pairs.iter().any(|p| crate::metrics::reads_change(&p.0, &p.1)) {
                self.metrics.restyled = true;
            }
            // `Page::boxes` reads the transforms and the motion paths.
            if !self.around.is_empty() || pairs.iter().any(|p| [&p.0, &p.1].iter().any(|s| s.has_transform() || s.makes_space() || s.in_space)) {
                self.boxes_memo.take();
            }
            if !self.around.is_empty() || pairs.iter().any(|p| [&p.0, &p.1].iter().any(|s| s.has_transform() || s.makes_space())) {
                if let Some(root) = &mut self.fragment {
                    root.compute_overflow();
                }
                // A scroll bar that takes space comes or goes with the overflow: the next layout pass looks.
                self.bars_stale = true;
                self.measure_content(dom);
                self.scroll_to(self.scroll.x, self.scroll.y);
            }
        } else {
            self.layout_dirty = true;
        }
    }

    /// Sets the size of the content from the scrollable overflow of the fragment tree.
    fn measure_content(&mut self, dom: &Dom) {
        let size = Size::new(self.viewport.width, self.viewport.height);
        self.scroll_range = self.fragment.as_ref().map(|f| crate::paint::build::viewport_range(f, size)).unwrap_or_default();
        let range = self.scroll_range.size();
        self.content = Size::new(size.width + range.x, size.height + range.y);
        self.scroll_areas.clear();
        self.around.clear();
        if let Some(f) = &self.fragment {
            Self::collect_areas(dom, f, &mut self.scroll_areas, &mut self.around);
        }
    }

    /// The range of the scroll offset that an element has as a scroll container. An element whose content
    /// does not overflow has an empty range.
    pub(crate) fn scroll_area(&self, n: NodeId) -> crate::paint::build::ScrollRange {
        self.text_ranges.get(&n).or_else(|| self.scroll_areas.get(&n)).copied().unwrap_or_default()
    }

    /// The offset in the value of a text control at a point of the viewport, in UTF-16 code units, and the steps of the
    /// work. The text of a composition does not count here.
    pub(crate) fn caret_in_control(&mut self, dom: &Dom, n: NodeId, x: f32, y: f32) -> Option<(usize, u64)> {
        use crate::input::text::{TextLayout, TextSource};
        let kind = crate::input::text_control_kind(dom, n)?;
        let style = dom.style(n)?.clone();
        let b = self.boxes(dom)?.of(n).first().copied()?;
        let content = b.rect.inset(&b.border).inset(&b.padding);
        let value = dom.control_value(n);
        let source = TextSource { value: &value, mask: kind == crate::input::TextInputKind::Password, multiline: kind == crate::input::TextInputKind::Multiline, preedit: None };
        let layout = TextLayout::new(self.hosts.text.get_mut().as_mut(), &style, &source, content.width, content.height);
        let scroll = dom.scroll_offset(n);
        let at = layout.value_at(self.hosts.text.get_mut().as_mut(), x - content.x + scroll.x, y - content.y + scroll.y);
        let units = value[..at].encode_utf16().count();
        Some((units, value.len() as u64 / TEXT_BYTES_PER_STEP + layout.lines.len() as u64 * STEPS_PER_LINE))
    }

    /// Makes the range of the scroll offset of a text control current for a script, and puts the offset into it. A new
    /// value gives no layout and no paint before the next frame. The text of a composition does not count here. Returns the
    /// steps of the work.
    pub(crate) fn measure_text(&mut self, dom: &mut Dom, n: NodeId) -> u64 {
        use crate::input::text::{control_range, TextLayout, TextSource};
        let Some(kind) = crate::input::text_control_kind(dom, n) else { return 0 };
        let Some(style) = dom.style(n).cloned() else { return 0 };
        let Some(b) = self.boxes(dom).and_then(|b| b.of(n).first().copied()) else { return 0 };
        let content = b.rect.inset(&b.border).inset(&b.padding);
        let value = dom.control_value(n);
        let placeholder = dom.attr(n, "placeholder").filter(|_| value.is_empty());
        let own = placeholder.and_then(|_| dom.pseudo_style(n, crate::dom::Pseudo::Placeholder).cloned());
        let source = TextSource {
            value: placeholder.unwrap_or(&value),
            mask: (kind == crate::input::TextInputKind::Password || style.inherited.text.security != crate::style::TextSecurity::None) && placeholder.is_none(),
            multiline: kind == crate::input::TextInputKind::Multiline,
            preedit: None,
        };
        let bytes = source.value.len() as u64;
        let layout = TextLayout::new(self.hosts.text.get_mut().as_mut(), own.as_ref().unwrap_or(&style), &source, content.width, content.height);
        let range = control_range(&layout, &style, &content, &b.padding);
        let steps = bytes / TEXT_BYTES_PER_STEP + layout.lines.len() as u64 * STEPS_PER_LINE;
        self.text_ranges.insert(n, range);
        let to = range.clamp(dom.scroll_offset(n));
        self.scroll_node(dom, n, to);
        steps
    }

    /// The elements whose content overflows.
    pub(crate) fn scroll_containers(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.scroll_areas.keys().copied()
    }

    /// Puts the scroll offset of each scroll container into its range. The range changes with the layout.
    fn limit_scrolls(&mut self, dom: &mut Dom) {
        let mut moved = Vec::new();
        for n in self.scroll_areas.keys() {
            let (old, range) = (dom.scroll_offset(*n), self.scroll_area(*n));
            if old != Point::default() && range.clamp(old) != old {
                moved.push((*n, range.clamp(old)));
            }
        }
        // The order of a hash map is not fixed: the events have the order of the nodes.
        moved.sort_by_key(|(n, _)| *n);
        for (n, to) in moved {
            self.scroll_node(dom, n, to);
        }
    }

    /// Sets the scroll offset of a scroll container. A change gives a `scroll` event in the next frame.
    pub(crate) fn scroll_node(&mut self, dom: &mut Dom, n: NodeId, to: Point) {
        if dom.scroll_offset(n) != to {
            dom.set_scroll_offset(n, to);
            self.scroll_moves += 1;
            self.sticky_memo.take();
            self.paint_dirty = true;
            self.lazy.stale = true;
            if self.scrolled.add(Some(n)) {
                // The task of now can remove the element and collect. The next tasks read `held_nodes`.
                dom.document_data_mut().pinned.push(n);
            }
        }
    }

    /// Makes the styles and the layout current (`update_pass`).
    ///
    /// A script can move the effect of an animation of CSS to another element. A pass that changes such an
    /// animation for the element that names it does not give the element with the effect a new style: that
    /// element gets its style in one more pass.
    ///
    /// The work counts as steps of the task: a script can change a style and read the layout in a loop.
    #[inline(never)]
    pub(crate) fn update_layout(&mut self, dom: &mut Dom) {
        // `pump` and a native function of a script call this function at different depths of the stack. The page
        // keeps the styles and the boxes of each call, so the depth at which the guard stops a deep tree must not
        // depend on the caller (`crate::guard::fixed_depth`). The function is not inline: `fixed_depth` reads the
        // stack in this frame, and the frame of a caller has another size.
        crate::guard::fixed_depth(|| self.update_layout_now(dom));
    }

    fn update_layout_now(&mut self, dom: &mut Dom) {
        let boxes = crate::work::boxes();
        // A font that arrives changes the lengths in `ex` and `cap`. A font of a `data:` URL arrives in the pass.
        for _ in 0..3 {
            self.update_passes(dom);
            if !self.containers.reads_fonts.get() || Rc::ptr_eq(&self.style_fonts, self.fonts.loaded()) || self.layout_refused {
                break;
            }
            self.style_dirty = true;
        }
        dom.steps = dom.steps.saturating_add(crate::work::boxes().wrapping_sub(boxes) * STEPS_PER_BOX);
    }

    fn update_passes(&mut self, dom: &mut Dom) {
        self.update_pass(dom);
        self.animator.end_update();
        // A dialog that closed and has no transition of `overlay` goes out of the top layer.
        if !self.layout_refused && crate::toplayer::settle(dom) {
            self.update_pass(dom);
            self.animator.end_update();
        }
        for _ in 0..2 {
            let moved = self.animator.take_stale();
            if moved.is_empty() {
                break;
            }
            for n in moved {
                crate::dom::request_restyle(dom, n);
            }
            self.update_pass(dom);
            self.animator.end_update();
        }
    }

    /// Makes the style and the layout current. A native function calls it before it reads a value of the layout.
    fn update_pass(&mut self, dom: &mut Dom) {
        if std::mem::take(&mut self.read_refused) && !self.layout_refused {
            return self.refuse_layout(dom);
        }
        self.seen_tree = Some(dom.tree_version());
        // The changes of the document since the last call say which elements need new styles.
        let changes = crate::dom::take_changes(dom);
        self.forget_kept(dom, changes.as_deref());
        self.note_box_changes(dom, changes.as_deref());
        // A new viewport or new fonts clear the kept widths before the cascade: then it records no style.
        if self.kept_facts.as_ref().is_some_and(|f| f.device != self.device() || f.quirks != self.quirks || !Rc::ptr_eq(&f.fonts, self.fonts.loaded())) {
            self.clear_kept();
        }
        dom.document_data_mut().style_log.on = !self.widths.is_empty();
        dom.document_data_mut().style_log.boxes_on = self.kept_boxes.is_some();
        // A new viewport can select other image sources, and a file can need the rules of a script.
        let reselect = std::mem::take(&mut self.reselect);
        if reselect || changes.as_ref().is_none_or(|c| c.iter().any(invalidate::changes_resources)) {
            self.collect(dom);
            crate::policy::report_styles(dom, self);
        }
        // The elements in an `svg` element have no boxes: the paint reads them from the tree.
        let drawing = changes.as_ref().is_some_and(|c| c.iter().any(|change| change.nodes().into_iter().flatten().any(|n| crate::svg::inline::in_svg(dom, n))));
        self.paint_dirty |= drawing;
        // The paint finds the elements that a `mask`, a `clip-path`, a `filter`, or a drawing names by their ids.
        let named = |c: &crate::dom::Change| matches!(c, crate::dom::Change::Attr { ns, name, .. } if ns.is_empty() && &**name == "id");
        self.paint_dirty |= self.paint_ids && changes.as_ref().is_some_and(|c| c.iter().any(named));
        // The rule sets have values too: the initial values of the registered properties, for example.
        let foreign = crate::frames::foreign_core(dom, self);
        let _count = self.count_styles(dom);
        // The values of a sheet did not fit beside the styles that the document holds (`make_room` freed the old form
        // of the sheet and the results of the layout before the parse): the page refuses the document.
        if std::mem::take(&mut self.sheets_cut) && !self.layout_refused {
            return self.refuse_layout(dom);
        }
        if self.sheets_out {
            // The document has no parsed sheet, so no rule says which changes need new styles: each change of the
            // document starts a new pass, and only in the next `Page::update`, as below.
            let change = self.style_dirty || self.layout_dirty || changes.as_ref().is_none_or(|c| !c.is_empty());
            self.style_dirty |= change;
            if !change || !self.layout_retry {
                return;
            }
            if !self.restore_sheets() {
                return self.refuse_layout(dom);
            }
        }
        crate::count::take_cut();
        let rules = self.rule_set();
        let hosts = self.scope_rule_sets(dom, &rules);
        // A new rule set stops at the limit: its rules, its index, and what the selectors read are in the count. A pass with
        // the rule sets of the last pass makes nothing here, so it goes on.
        if crate::count::take_cut() {
            drop(rules);
            return self.refuse_layout(dom);
        }
        self.sync_fonts(&rules);
        // The text controls with a new value (`relayout_controls`).
        let values: Vec<NodeId> = changes.iter().flatten().filter_map(|c| if let crate::dom::Change::Value(n) = c { Some(*n) } else { None }).collect();
        let mut roots = Vec::new();
        // A pass for all elements that keeps the fragment tree: a partial pass from the root element. It keeps the
        // object of each style that did not change, so layout runs only if a style changed in a layout property.
        let mut keep = false;
        match &changes {
            None => self.style_dirty = true,
            Some(changes) if !self.style_dirty && !changes.is_empty() => {
                let features = self.scope_rules.features.as_deref().unwrap_or(&rules.features);
                let inv = invalidate::invalidate(dom, features, changes);
                keep = inv.full && !inv.layout && !self.layout_dirty && !self.layout_refused && self.fragment.is_some();
                self.style_dirty |= inv.full && !keep;
                self.layout_dirty |= inv.layout;
                self.paint_dirty |= inv.paint;
                roots = inv.roots;
                if let Some(root) = dom.root_element().filter(|_| keep) {
                    roots = vec![(root, true)];
                }
            }
            Some(_) => {}
        }
        // The elements of a shadow tree with new rules, and its host, need new styles.
        if !hosts.is_empty() {
            self.layout_dirty = true;
            roots.extend(hosts.into_iter().filter(|h| dom.is_connected(*h)).map(|h| (h, true)));
        }
        // The cascade gives each element with a transition or an animation to the animator.
        let mut styled: Vec<NodeId> = Vec::new();
        if self.layout_refused {
            // The page refused the last pass. A new pass starts only after a change, and only in the next
            // `Page::update`: a script that reads the layout in a loop does not start a pass for each read.
            let change = self.style_dirty || self.layout_dirty || !roots.is_empty();
            if change {
                // The styles are not complete: the pass computes all of them.
                self.style_dirty = true;
            }
            if !change || !self.layout_retry {
                return;
            }
        }
        self.animator.begin_update(self.device().device_pixel_ratio);
        if self.style_dirty {
            self.style_dirty = false;
            self.style_version += 1;
            // The styles that the page kept for the reads of a script are old now.
            self.hidden_styles = Default::default();
            // The fragment tree and the box tree keep the old styles in memory. All styles are new after this pass, and
            // layout runs after it, so the old results go away first.
            self.drop_layout();
            self.drop_boxes();
            self.animator.sync(self.script_clock(), self.time_origin);
            crate::layout::meter::begin(self.style_room(dom, foreign));
            self.style_fonts = self.fonts.loaded().clone();
            rules.style_document(dom, &self.scope_rules, Some(&self.hosts.text), Some(&mut self.animator), &mut self.containers);
            crate::policy::report_styles(dom, self);
            if self.styles_refused(dom, foreign) {
                return;
            }
            styled = dom.composed_descendants(dom.document());
            dom.steps = dom.steps.saturating_add(styled.len() as u64 * STEPS_PER_STYLE);
            self.layout_dirty = true;
        } else if !roots.is_empty() {
            self.animator.sync(self.script_clock(), self.time_origin);
            let before = (crate::work::styles(), dom.steps);
            if keep {
                // The pass finds the elements that read the sizes of containers again, as a full pass does.
                self.containers.begin_full();
            }
            if !self.restyle_roots(dom, &rules, &roots, foreign, &mut styled) {
                return;
            }
            if keep {
                // The pass computed each style, as a full pass does.
                dom.steps = before.1.saturating_add(crate::work::styles().wrapping_sub(before.0).saturating_mul(STEPS_PER_STYLE));
            }
            self.highlights_changed(!dom.document_data().highlights.list.is_empty());
        }
        self.load_style_images(dom, &styled);
        if !values.is_empty() && !self.layout_dirty && !self.relayout_controls(dom, &rules, &values, foreign) {
            self.layout_dirty = true;
        }
        let mut laid_out = self.layout_pass(dom, &rules, foreign);
        if drawing && !laid_out {
            // The text of a drawing can use a font that the page did not ask for.
            self.load_used_fonts(dom);
            laid_out = self.layout_pass(dom, &rules, foreign);
        }
        // The sizes of the containers after the layout: the elements that read another size get new styles
        // (`css::container`). The limit ends a document whose containers nest deeper, or whose sizes do not settle.
        for _ in 0..crate::css::container::MAX_PASSES {
            let Some(f) = self.fragment.as_ref().filter(|_| !self.containers.is_current()) else { break };
            let roots: Vec<(NodeId, bool)> = self.containers.update(dom, f).into_iter().map(|n| (n, false)).collect();
            if roots.is_empty() {
                break;
            }
            self.animator.repeat_update();
            let mut styled = Vec::new();
            if !self.restyle_roots(dom, &rules, &roots, foreign, &mut styled) {
                return;
            }
            self.highlights_changed(!dom.document_data().highlights.list.is_empty());
            self.load_style_images(dom, &styled);
            laid_out |= self.layout_pass(dom, &rules, foreign);
        }
        if laid_out && !self.layout_refused {
            self.measure_content(dom);
            self.limit_scrolls(dom);
            self.scroll_to(self.scroll.x, self.scroll.y);
            self.snap_again(dom);
            self.paint_dirty = true;
        }
    }

    /// Makes the fragment tree for the styles of now. Returns false if it is current.
    fn layout_pass(&mut self, dom: &mut Dom, rules: &Rc<RuleSet>, foreign: bool) -> bool {
        // A scroll can take away the room of a position option. A layout that is not current can have nodes that the
        // collector freed: the pass does not read it.
        self.layout_dirty = self.layout_dirty || (self.has_anchors() && self.move_boxes(dom).1);
        // The scroll bars that take space (`crate::bars`): the layout runs again after a bar comes or goes.
        let styled_bars = self.scrollbars && rules.has_bars(&self.scope_rules);
        if !styled_bars && !self.bars.is_empty() {
            self.bars = Default::default();
            self.clear_kept();
        }
        self.bars.begin();
        let mut bar_passes = 0;
        // A transform moved the scrollable overflow of a box, and the fragment tree is current: it says which bars
        // show now, as it does after a layout.
        if std::mem::take(&mut self.bars_stale) && styled_bars && !self.layout_dirty && !self.layout_refused {
            if let Some(f) = &self.fragment {
                if self.bars.settle(dom, f) {
                    self.layout_dirty = true;
                    self.clear_kept();
                    bar_passes += 1;
                }
            }
        }
        let laid_out = self.layout_dirty;
        // A font of a `data:` URL arrives in the pass that finds its text: then layout runs again.
        let mut passes = 0;
        while passes < 3 + bar_passes {
            passes += 1;
            if !self.layout_dirty {
                break;
            }
            self.layout_dirty = false;
            // The old results go away first: the memory holds one fragment tree at a time.
            self.drop_layout();
            let direction = crate::direction::principal(dom);
            let log = self.kept_for_pass(dom, direction);
            let changed = self.box_update_list(rules, log);
            if changed.is_none() || self.kept_boxes.as_ref().is_some_and(|b| !b.can_update()) {
                // The old tree goes away before the count starts.
                self.drop_boxes();
                self.box_facts = Some((rules.clone(), self.base_url.clone()));
            }
            // The table and the box tree are in the count of the pass, with the entries that the pass adds.
            self.kept_charge = None;
            self.boxes_charge = None;
            crate::layout::meter::begin(self.layout_held.room(foreign));
            crate::layout::meter::add(self.widths.bytes() + self.boxes_bytes);
            let resources = PageResources { base: &self.base_url, urls: &self.image_urls, device: self.device(), rules, scopes: &self.scope_rules, bars: &self.bars.space };
            let size = Size::new(self.viewport.width, self.viewport.height);
            let mut boxes = self.kept_boxes.take();
            let start = crate::layout::meter::held();
            let updated = boxes.is_some();
            if let Some(b) = boxes.as_mut() {
                if tree::update(b, dom, &resources, changed.as_deref().unwrap_or_default()) {
                    self.boxes_bytes = (self.boxes_bytes + crate::layout::meter::held()).saturating_sub(start);
                } else {
                    // The count loses the bytes of the old tree, also the bytes that its boxes do not give back.
                    drop(boxes.take());
                    let freed = start.saturating_sub(crate::layout::meter::held());
                    crate::layout::meter::sub(self.boxes_bytes.saturating_sub(freed));
                    self.boxes_bytes = 0;
                }
            }
            if boxes.is_none() {
                let start = crate::layout::meter::held();
                boxes = tree::build_all(dom, &resources);
                // Without a tree, the styles of the root element are in the count of the results.
                self.boxes_bytes = if boxes.is_some() { crate::layout::meter::held().saturating_sub(start) } else { 0 };
            }
            let dom_now: &Dom = dom;
            let anchors = crate::layout::anchor::AnchorInput {
                scroll: self.scroll,
                scroll_of: &|n| dom_now.scroll_offset(n),
                states: &self.anchors,
                sources: if crate::css::math::has_anchor_functions() { crate::layout::anchor::Sources::new(dom.document_data().top.sources()) } else { Default::default() },
            };
            let shapes = ShapeImages { base: &self.base_url, urls: &self.image_urls, tainted: &self.tainted_images, pictures: RefCell::new(&mut self.pictures), svgs: &self.svgs, rows: RefCell::new(&mut self.shape_rows), pass: self.layout_count };
            let kept = Some(&mut self.widths);
            let fragment = boxes.as_ref().map(|b| crate::layout::layout_document_kept(&b.root, &b.top, self.hosts.text.get_mut().as_mut(), Canvas { viewport: size, direction, quirks: self.quirks }, &anchors, &|url, threshold, text| shapes.get(url, threshold, text), kept));
            self.shape_rows.retain(|_, r| r.1 == self.layout_count);
            if boxes.as_ref().is_some_and(|b| !b.can_update()) {
                // The next pass builds such a tree from nothing: it goes away before the count ends. The styles without an
                // element stay with the fragment tree. The nodes keep the styles of the elements, and their
                // bytes do not go out of the count (`Boxes::end`): `layout_charge` holds them.
                self.derived = boxes.take().expect("a box tree").end();
                self.boxes_bytes = 0;
            }
            let (bytes, over) = crate::layout::meter::end();
            if over {
                drop((fragment, boxes));
                self.derived = Vec::new();
                self.boxes_bytes = 0;
                if updated {
                    // The new boxes did not fit beside the old ones. The pass runs one time more and builds the tree from
                    // nothing: the old boxes are gone now. That pass updates no tree, so it does not come here.
                    self.clear_kept();
                    self.layout_dirty = true;
                    passes -= 1;
                    continue;
                }
                self.refuse_layout(dom);
                break;
            }
            self.layout_refused = false;
            self.layout_quiet = false;
            self.containers.layout_changed();
            let kept_bytes = self.widths.bytes();
            self.kept_charge = Some(crate::budget::Charge::force(&self.layout_held, kept_bytes, foreign));
            self.boxes_charge = Some(crate::budget::Charge::force(&self.layout_held, self.boxes_bytes, foreign));
            self.layout_charge = Some(crate::budget::Charge::force(&self.layout_held, bytes.saturating_sub(kept_bytes + self.boxes_bytes), foreign));
            // The setters of the styles record the elements with a new layout while the table has entries, and each element
            // with another style while the page keeps the box tree.
            self.kept_boxes = boxes;
            if self.kept_boxes.is_none() {
                self.drop_boxes();
            }
            let log = &mut dom.document_data_mut().style_log;
            log.on = !self.widths.is_empty();
            log.boxes_on = self.kept_boxes.is_some();
            self.fragment = fragment;
            if let Some(f) = &self.fragment {
                // `store_rects` writes layout slots, not the tree: the version is the same.
                crate::layout::store_rects(dom, f);
                self.has_sticky = crate::layout::sticky::any(f);
                let states = crate::layout::anchor::states(f);
                self.new_anchors = Some(states).filter(|s| !s.is_empty() || !self.anchors.is_empty());
                if styled_bars && bar_passes < crate::bars::MAX_PASSES && self.bars.settle(dom, f) {
                    self.layout_dirty = true;
                    self.clear_kept();
                    bar_passes += 1;
                }
            }
            self.load_used_fonts(dom);
        }
        laid_out
    }

    /// Lays out the content of the text controls with a new value again, without a layout of the document
    /// (`layout::relayout_control`). Returns false if a control needs the full layout: its size can change with its
    /// value (`field-sizing: content`), it is not a text control, or its box is not a plain box of the last layout.
    fn relayout_controls(&mut self, dom: &Dom, rules: &RuleSet, values: &[NodeId], foreign: bool) -> bool {
        let mut nodes: Vec<NodeId> = Vec::new();
        for &n in values {
            // A control that has no box shows no value, and a control that went away has its own change.
            let shown = dom.is_connected(n) && dom.style(n).is_some_and(|s| s.display != crate::style::Display::None);
            if shown && !nodes.contains(&n) {
                nodes.push(n);
            }
            // Each control walks the fragment tree: for many controls one layout is less work.
            if nodes.len() > MAX_RELAYOUT_CONTROLS {
                return false;
            }
        }
        let resources = PageResources { base: &self.base_url, urls: &self.image_urls, device: self.device(), rules, scopes: &self.scope_rules, bars: &self.bars.space };
        let Some(root) = self.fragment.as_mut().filter(|_| !self.layout_refused) else { return nodes.is_empty() };
        let viewport = Size::new(self.viewport.width, self.viewport.height);
        let text = self.hosts.text.get_mut().as_mut();
        crate::layout::meter::begin(self.layout_held.room(foreign));
        let (mut added, mut removed, mut fonts, mut old) = (0, 0, Vec::new(), Vec::new());
        let mut done = true;
        for &n in &nodes {
            let b = tree::text_control_box(dom, &resources, n, self.kept_boxes.as_ref().map_or(&self.derived, |b| &b.derived));
            let frag = b.as_ref().and_then(|_| crate::layout::control_fragment(root, n));
            let Some((b, frag)) = b.as_ref().zip(frag) else {
                done = false;
                break;
            };
            let Some(children) = crate::layout::relayout_control(b, frag, text, viewport, self.quirks) else {
                done = false;
                break;
            };
            removed += children.iter().map(Fragment::tree_bytes).sum::<usize>();
            added += frag.children.iter().map(Fragment::tree_bytes).sum::<usize>();
            fonts.extend(self.fonts.scan(frag, dom));
            old.push(children);
        }
        let (_, over) = crate::layout::meter::end();
        drop(old);
        if !done || over {
            return false;
        }
        let held = self.layout_charge.take().map_or(0, |c| c.bytes());
        self.layout_charge = Some(crate::budget::Charge::force(&self.layout_held, (held + added).saturating_sub(removed), foreign));
        for id in fonts {
            self.start_font(id);
        }
        self.paint_dirty = true;
        self.sticky_memo.take();
        true
    }

    /// Loads the images of the new computed styles of the elements.
    fn load_style_images(&mut self, dom: &Dom, styled: &[NodeId]) {
        let mut wanted = Vec::new();
        for &n in styled {
            self.style_images(dom, n, &mut |url, shape| wanted.push((url, shape)));
        }
        for (target, shape) in wanted {
            // The request for the image of a shape has CORS mode: the places of the lines of text show its pixels.
            self.load_image_with(&target, LoadOptions { cors: shape.then_some(false), initiator: "css", ..Default::default() });
        }
    }

    /// Computes the styles of a part of the document (`RuleSet::restyle`), and puts the elements whose style changed on
    /// `styled`. Layout runs after it only if it can give another result. Returns false if the page refused the styles.
    fn restyle_roots(&mut self, dom: &mut Dom, rules: &RuleSet, roots: &[(NodeId, bool)], foreign: bool, styled: &mut Vec<NodeId>) -> bool {
        self.style_version += 1;
        self.hidden_styles = Default::default();
        let room = self.style_room(dom, foreign);
        crate::layout::meter::begin(room);
        // The results of the last layout go away in the pass if the new styles do not fit beside them, as they do before a
        // pass for all elements. Then layout runs after the pass.
        let bytes = [&self.layout_charge, &self.boxes_charge].into_iter().flatten().map(crate::budget::Charge::bytes).sum::<usize>();
        // The results are not in the heap: they give no room in the part of the heap that the foreign documents have.
        let bytes = if foreign { bytes.min(dom.guest_heap_room().saturating_sub(room)) } else { bytes };
        let old = (self.fragment.take(), self.kept_boxes.take(), std::mem::take(&mut self.derived), self.layout_charge.take(), self.boxes_charge.take());
        let (changed, old) = crate::layout::meter::with_spare(old, bytes, || {
            rules.restyle(dom, &self.scope_rules, Some(&self.hosts.text), roots, Some(&mut self.animator), &mut self.containers)
        });
        match old {
            Some(old) => (self.fragment, self.kept_boxes, self.derived, self.layout_charge, self.boxes_charge) = old,
            None => {
                self.drop_layout();
                self.drop_boxes();
                self.layout_dirty = true;
            }
        }
        crate::policy::report_styles(dom, self);
        if self.styles_refused(dom, foreign) {
            return false;
        }
        styled.extend(changed.iter().map(|c| c.node));
        dom.steps = dom.steps.saturating_add(changed.len() as u64 * STEPS_PER_STYLE);
        // Layout runs only if a new style can give a different box tree or a different fragment tree.
        let mut room = crate::layout::TRANSFORM_WALK;
        let pairs: Option<Vec<Vec<_>>> = changed
            .into_iter()
            .map(|mut c| match (c.old, c.new) {
                (Some(old), Some(new))
                    if !c.pseudo
                        && old.same_layout(&new)
                        && (!self.has_anchors() || old.same_transforms(&new))
                        && !crate::layout::transform_moves_boxes(dom, c.node, &old, &new, &mut room)
                        && !c.pseudo_paint.iter().any(|(old, new)| crate::layout::transform_in_columns(dom, Some(c.node), old, new, &mut room)) =>
                {
                    c.pseudo_paint.push((old, new));
                    Some(c.pseudo_paint)
                }
                _ => None,
            })
            .collect();
        let pairs = pairs.map(|lists| lists.concat());
        match pairs {
            Some(pairs) => self.patch_styles(dom, &pairs),
            None => {
                self.layout_dirty = true;
                true
            }
        }
    }

    /// The bytes that a pass of the cascade can make. The nodes own their computed styles, and a node is in
    /// the heap: the styles of a foreign document must also fit in the part of the heap that the foreign
    /// documents have ("The heap limit" in the design). No task runs in the cascade, so the heap limit cannot
    /// stop it.
    fn style_room(&self, dom: &Dom, foreign: bool) -> usize {
        let room = self.layout_held.room(foreign);
        if foreign {
            room.min(dom.guest_heap_room())
        } else {
            room
        }
    }

    /// The bytes by which the styles of one frame of the effects can be larger than the styles before them
    /// (`animate::sample`), as for a pass of the cascade for a part of the document (`restyle_roots`).
    pub(crate) fn frame_room(&self, dom: &Dom) -> usize {
        self.style_room(dom, crate::frames::foreign_core(dom, self))
    }

    /// The counter of the styles of the document (`crate::count`). The document of a frame is a foreign document
    /// until `count_styles` knows its origin: a new document of a frame cannot take the part of the page.
    fn styles_counter(&mut self) -> &Rc<crate::count::Counter> {
        let (held, foreign) = (&self.layout_held, self.frame_id != 0);
        self.styles.get_or_insert_with(|| crate::count::Counter::new(held, foreign))
    }

    /// Makes the counter of the styles of the document the current counter (`crate::count`), and gives it to the
    /// document: the cascade, the tree builder, and the animator count their styles there.
    pub(crate) fn count_styles(&mut self, dom: &mut Dom) -> crate::count::Scope {
        let foreign = crate::frames::foreign_core(dom, self);
        let counter = self.styles_counter();
        counter.set_foreign(foreign);
        if !dom.document_data().styles.as_ref().is_some_and(|c| Rc::ptr_eq(c, counter)) {
            dom.document_data_mut().styles = Some(counter.clone());
        }
        crate::count::enter(counter)
    }

    /// Ends the count of a pass of the cascade. Returns true if the styles needed more memory than the layout limit:
    /// then the page refused the pass.
    fn styles_refused(&mut self, dom: &mut Dom, foreign: bool) -> bool {
        let (_, over) = crate::layout::meter::end();
        if over || self.layout_held.is_over(foreign) {
            self.refuse_layout(dom);
            return true;
        }
        if foreign {
            // The heap finds the size of a node at its next collection. Tell it now: the styles of
            // the next pass must fit in the part of the foreign documents with the styles of this pass.
            let now = self.styles.as_ref().map_or(0, |c| c.bytes());
            dom.note_host_bytes(now.saturating_sub(std::mem::replace(&mut self.styles_told, now)));
        }
        false
    }

    /// The styles or the layout of the document needed more memory than the layout limit: the document shows
    /// nothing, and each node has no box (docs/browser-design.md, section 9, "The layout limit"). The page
    /// tries again after the next change of the document, and that pass computes all styles.
    pub(crate) fn refuse_layout(&mut self, dom: &mut Dom) {
        // The animations that live only while a script has their objects, before the kept styles go away.
        let garbage = self.animator.has_garbage();
        self.free_document(dom);
        self.refused_room = Some(self.room_without(dom));
        // After a refusal without a report, the nodes can have the rectangles of the layout before it.
        if !self.layout_refused || self.layout_quiet {
            crate::layout::clear_rects(dom);
            self.has_sticky = false;
            self.measure_content(dom);
            self.scroll_to(self.scroll.x, self.scroll.y);
            self.paint_dirty = true;
        }
        // An animation that has no effect lives while a script has its object, and the engine frees an object without
        // a reference only in a collection. If there are such animations, the page collects one time and tries
        // again before it tells the host. The kept styles of the animator went away above, and a pass makes the
        // keyframes only of the animations with an effect. Thus a page that is above the limit without new animations
        // of that kind gets no collection for each pass.
        if garbage && !self.collected {
            // The host knows a refusal that started before.
            self.layout_quiet |= !self.layout_refused;
            self.layout_refused = true;
            self.collect_wanted = true;
            return;
        }
        // The host gets the event of the refusal with the next display list.
        self.paint_dirty |= self.layout_quiet;
        self.refuse(true);
    }

    /// False if the page refused the document, and the layout budget has no more room for the document now than it
    /// had after that refusal. An attempt for the same document needs the same bytes, so it does not fit. Each
    /// `Page::pump` starts a new attempt for a refused document if this is true (`animate::sample`): the host set a
    /// larger limit, or another document gave memory back. A frame of an animation starts no attempt without it:
    /// a document that fits only between two frames would be shown and refused in turns, with an event and a parse
    /// of its sheets for each turn. A change of
    /// the document, of a sheet, or of the viewport starts an attempt without this question.
    pub(crate) fn retry_fits(&self, dom: &Dom) -> bool {
        self.refused_room.is_none_or(|room| self.room_without(dom) > room)
    }

    /// The room of the layout budget for the document if the document counts nothing: the room of now, and the bytes
    /// that the document counts now. After a refusal these are the values that live to the end of the pass (a rule
    /// set) and the display list that the page showed before.
    fn room_without(&self, dom: &Dom) -> usize {
        let held = self.styles.as_ref().map_or(0, |c| c.bytes()) + self.list_charge.as_ref().map_or(0, |c| c.bytes());
        self.layout_held.room(crate::frames::foreign_core(dom, self)).saturating_add(held)
    }

    /// Frees all that the document counts in the layout limit: the results of the layout, the styles, and the parsed
    /// form of the style sheets. A new kind of value that a document counts must go away here.
    fn free_document(&mut self, dom: &mut Dom) {
        self.drop_layout();
        self.clear_kept();
        // The document shows nothing, so its styles go away: the budget gets their bytes back, and the other
        // documents of the page have room.
        self.animator.forget_styles();
        self.hidden_styles = Default::default();
        self.looks.clear();
        let document = dom.document();
        crate::dom::forget_styles(dom, document);
        // The faces of the fonts have the rules of the sheets that made them.
        self.fonts.release_rules(true, self.hosts.text.get_mut());
        // The parsed sheets have no reader either, and their values are in the count. The next pass parses them again.
        self.drop_sheets();
        self.style_dirty = false;
        self.layout_dirty = false;
    }

    /// Removes the intrinsic widths that the page keeps between the layout passes (`layout::kept`): a fact that each of
    /// them can read changed.
    pub(crate) fn clear_kept(&mut self) {
        self.widths.clear();
        self.kept_facts = None;
        self.kept_charge = None;
        self.drop_boxes();
    }

    /// Frees the kept box tree: the next layout pass builds it from nothing.
    fn drop_boxes(&mut self) {
        self.kept_boxes = None;
        self.boxes_bytes = 0;
        self.boxes_charge = None;
        self.box_changes = BoxChanges::default();
        self.box_facts = None;
    }

    /// Brings the kept box tree up to date for `Page::check_incremental` and takes it out of the page. Returns the tree and
    /// its bytes, or `None` if the next layout pass builds the tree from nothing.
    fn current_boxes(&mut self, dom: &mut Dom) -> Option<(tree::Boxes, usize)> {
        let rules = self.rules.clone()?;
        let direction = crate::direction::principal(dom);
        let log = self.kept_for_pass(dom, direction);
        let changed = self.box_update_list(&rules, log)?;
        let mut boxes = self.kept_boxes.take()?;
        crate::layout::meter::begin(usize::MAX);
        crate::layout::meter::add(self.boxes_bytes);
        let start = crate::layout::meter::held();
        let resources = PageResources { base: &self.base_url, urls: &self.image_urls, device: self.device(), rules: &rules, scopes: &self.scope_rules, bars: &self.bars.space };
        let updated = tree::update(&mut boxes, dom, &resources, &changed);
        let bytes = (self.boxes_bytes + crate::layout::meter::held()).saturating_sub(start);
        crate::layout::meter::end();
        updated.then_some((boxes, bytes))
    }

    /// Builds the box tree of the current styles from nothing, outside of a layout pass, for `Page::check_incremental`.
    fn build_boxes(&self, dom: &Dom) -> Option<tree::Boxes> {
        let rules = self.rules.as_ref()?;
        let resources = PageResources { base: &self.base_url, urls: &self.image_urls, device: self.device(), rules, scopes: &self.scope_rules, bars: &self.bars.space };
        tree::build_all(dom, &resources)
    }

    /// The changed nodes for `tree::update`, from the changes of the tree and from the style log (`kept_for_pass`). `None`:
    /// the box tree must be built from nothing.
    fn box_update_list(&mut self, rules: &Rc<RuleSet>, log: Option<Vec<NodeId>>) -> Option<Vec<NodeId>> {
        let changes = std::mem::take(&mut self.box_changes);
        let same = self.box_facts.as_ref().is_some_and(|(r, base)| Rc::ptr_eq(r, rules) && *base == self.base_url);
        self.box_facts = Some((rules.clone(), self.base_url.clone()));
        let mut log = log.filter(|_| same && !changes.all && self.kept_boxes.is_some())?;
        log.extend(changes.nodes);
        Some(log)
    }

    /// Records the nodes of the changes of the tree whose boxes can be different (`tree::update`). `None`: each node can
    /// be different.
    fn note_box_changes(&mut self, dom: &Dom, changes: Option<&[dom::Change]>) {
        if self.kept_boxes.is_none() {
            return;
        }
        let Some(changes) = changes else {
            self.box_changes.all = true;
            return;
        };
        // The states that only selectors read: a new style of the element is in the style log.
        let selectors = ElementState::HOVER.0 | ElementState::ACTIVE.0 | ElementState::FOCUS.0 | ElementState::FOCUS_VISIBLE.0 | ElementState::FOCUS_WITHIN.0;
        for change in changes {
            match change {
                // The box tree reads the language of the ancestors of a text (`Builder::is_cjk`).
                dom::Change::Attr { name, .. } if &**name == "lang" || &**name == "xml:lang" => self.box_changes.all = true,
                // These attributes change only the styles.
                dom::Change::Attr { ns, name, .. } if ns.is_empty() && matches!(&**name, "class" | "id" | "style") => {}
                dom::Change::Attr { node, .. } | dom::Change::Text(node) | dom::Change::Value(node) | dom::Change::Flat(node) | dom::Change::Custom(node) => {
                    self.box_changes.add(*node)
                }
                dom::Change::State { node, old } => {
                    if dom::is_live(dom, *node) && (old.0 ^ dom.state(*node).0) & !selectors != 0 {
                        self.box_changes.add(*node);
                    }
                }
                // A node that comes from another place lost the changes in its subtree (`dom::forget_changes`): its boxes
                // are new too.
                dom::Change::Insert { parent, child } => {
                    self.box_changes.add(*parent);
                    self.box_changes.add(*child);
                }
                dom::Change::Remove { parent, .. } => self.box_changes.add(*parent),
                dom::Change::Restyle(_) | dom::Change::Sheets(_) => {}
            }
        }
    }

    /// Removes the kept intrinsic widths that the changes of the tree can make wrong: the widths of the elements of
    /// the changes and of their ancestors. `None`: each node can be different.
    fn forget_kept(&mut self, dom: &Dom, changes: Option<&[dom::Change]>) {
        if self.widths.is_empty() {
            return;
        }
        let Some(changes) = changes else { return self.clear_kept() };
        // The states that only selectors read. The box tree reads the others (`layout::tree`).
        let selectors = ElementState::HOVER.0 | ElementState::ACTIVE.0 | ElementState::FOCUS.0 | ElementState::FOCUS_VISIBLE.0 | ElementState::FOCUS_WITHIN.0;
        let mut seen = HashSet::new();
        for change in changes {
            match change {
                // The box tree reads the language of the ancestors of a text (`Builder::is_cjk`).
                dom::Change::Attr { name, .. } if &**name == "lang" || &**name == "xml:lang" => return self.clear_kept(),
                dom::Change::State { node, old } if (old.0 ^ dom.state(*node).0) & !selectors == 0 => continue,
                // A node that comes from another place has other ancestors: the language of its text can change.
                dom::Change::Insert { child, .. } => self.widths.forget_below(dom, *child),
                // The assigned nodes of the slots changed.
                dom::Change::Flat(host) => self.widths.forget_below(dom, *host),
                _ => {}
            }
            self.widths.forget_around(dom, change.nodes().into_iter().flatten(), &mut seen);
        }
    }

    /// Prepares the kept intrinsic widths for a layout pass: it removes the widths of the elements whose style changed,
    /// and all of them if a fact of the document changed.
    /// Returns the elements with another style for the kept box tree, or `None` if each element can have another style.
    fn kept_for_pass(&mut self, dom: &mut Dom, direction: crate::style::Direction) -> Option<Vec<NodeId>> {
        let log = std::mem::take(&mut dom.document_data_mut().style_log);
        let boxes = (log.boxes_on && !log.boxes_full).then_some(log.boxes);
        let facts = KeptFacts { device: self.device(), quirks: self.quirks, direction, fonts: self.fonts.loaded().clone() };
        if log.full || self.kept_facts.as_ref().is_some_and(|f| !f.same(&facts)) {
            self.clear_kept();
        } else if !self.widths.is_empty() {
            let live: Vec<NodeId> = log.nodes.into_iter().filter(|n| dom::is_live(dom, *n)).collect();
            self.widths.forget_around(dom, live, &mut HashSet::new());
        }
        self.kept_facts = Some(facts);
        boxes
    }

    /// Frees the results of the last layout pass, and gives their bytes back to the budget.
    pub(crate) fn drop_layout(&mut self) {
        self.fragment = None;
        self.derived = Vec::new();
        self.layout_charge = None;
        self.highlights = None;
        self.layout_count += 1;
        self.boxes.take();
        self.sticky_memo.take();
    }

    /// Records the range of the scroll offset of each box below `f` whose content overflows, the empty range of a box
    /// with an offset, and the boxes around each box with a motion path that reads them.
    fn collect_areas(dom: &Dom, f: &Fragment, out: &mut HashMap<NodeId, crate::paint::build::ScrollRange>, around: &mut HashMap<NodeId, crate::shape::Boxes>) {
        if crate::guard::stack_low() {
            return;
        }
        if let Some(b) = f.as_box() {
            if let Some(n) = b.node.filter(|_| b.role != "viewport" && !b.inline) {
                let range = crate::paint::build::overflow_range(f);
                if range != Default::default() || (b.style.scrolls() && dom.scroll_offset(n) != Point::default()) {
                    out.entry(n).or_insert(range);
                }
                if let Some(boxes) = b.around() {
                    around.entry(n).or_insert_with(|| boxes.clone());
                }
            }
        }
        for c in &f.children {
            Self::collect_areas(dom, c, out, around);
        }
    }

    /// Records that the layout (`layout` true) or the display list of the document needed more memory than
    /// the layout limit of the page. The host gets one `PageEvent::OutOfMemory` when the state starts.
    pub(crate) fn refuse(&mut self, layout: bool) {
        // A refusal without a report is the start of the state too.
        let first = (!self.layout_refused || std::mem::take(&mut self.layout_quiet)) && !self.list_refused;
        if layout {
            self.layout_refused = true;
        } else {
            self.list_refused = true;
        }
        if first {
            self.log(LogLevel::Error, "The layout of the document needed more memory than the layout limit of the page. The page does not show the document.".to_string());
            self.layout_ends.push(self.url.clone());
        }
    }

    pub(crate) fn scroll_to(&mut self, x: f32, y: f32) {
        let to = self.scroll_range.clamp(Point::new(x, y));
        if to != self.scroll {
            self.scroll = to;
            self.paint_dirty = true;
            self.lazy.stale = true;
            self.scrolled.add(None);
        }
    }

    /// Makes the offsets of the boxes with `position: sticky` current for the scroll offsets of now.
    /// Returns the sum of the sticky offsets that move each node. Paint and each read of a box position call it.
    pub(crate) fn update_sticky(&self, dom: &Dom) -> Rc<HashMap<NodeId, Point>> {
        self.move_boxes(dom).0
    }

    /// The facts that `Page::boxes` reads besides the fragment tree and the transforms: the layout, the scroll offsets,
    /// the viewport, and the state of the position options. `None` if the fragment tree is not current.
    pub(crate) fn boxes_key(&self, dom: &Dom) -> Option<(u64, u64, Point, Size, bool)> {
        self.current_fragment(dom)?;
        Some((self.layout_count, self.scroll_moves, self.scroll, Size::new(self.viewport.width, self.viewport.height), self.new_anchors.is_some()))
    }

    fn has_anchors(&self) -> bool {
        self.new_anchors.is_some() || !self.anchors.is_empty()
    }

    /// The style of the position option of an element.
    pub(crate) fn option_style(&self, n: NodeId) -> Option<Rc<crate::style::ComputedStyle>> {
        self.new_anchors.as_ref().unwrap_or(&self.anchors).get(&n)?.style.clone()
    }

    /// `layout::sticky::update` for the fragments of now. The walk gives the same result while the fragment tree, the
    /// viewport, the scroll offsets, and the state of the position options stay: then the result of the last walk is
    /// the result.
    fn move_boxes(&self, dom: &Dom) -> (Rc<HashMap<NodeId, Point>>, bool) {
        match self.current_fragment(dom) {
            Some(f) if self.has_sticky => {
                let size = Size::new(self.viewport.width, self.viewport.height);
                let fresh = self.new_anchors.is_some();
                if let Some((_, shifts, misfit)) = self.sticky_memo.borrow().as_ref().filter(|m| m.0 == (size, self.scroll, fresh)) {
                    return (shifts.clone(), *misfit);
                }
                let (shifts, misfit) = crate::layout::sticky::update(f, size, self.scroll, &|n| dom.scroll_offset(n), fresh);
                let shifts = Rc::new(shifts);
                *self.sticky_memo.borrow_mut() = Some(((size, self.scroll, fresh), shifts.clone(), misfit));
                (shifts, misfit)
            }
            _ => Default::default(),
        }
    }

    pub(crate) fn mark_paint(&mut self) {
        self.paint_dirty = true;
    }

    pub(crate) fn content_size(&self) -> Size {
        self.content
    }

    /// The fragment tree, if it comes from the current tree. A fragment tree of an older tree can have handles of
    /// nodes that the GC collected.
    pub(crate) fn current_fragment(&self, dom: &Dom) -> Option<&Fragment> {
        self.fragment.as_ref().filter(|_| self.seen_tree == Some(dom.tree_version()))
    }

    /// The style of a pseudo-element for a script: the style of its slot, or the style that it has without a box.
    pub(crate) fn pseudo_style(&mut self, dom: &Dom, node: NodeId, pseudo: Option<crate::dom::Pseudo>) -> Option<Rc<crate::style::ComputedStyle>> {
        // The slot of `::first-line` has the style that the content inherits.
        if let Some(style) = pseudo.filter(|p| *p != crate::dom::Pseudo::FirstLine).and_then(|p| dom.pseudo_style(node, p)) {
            return Some(style.clone());
        }
        let rules = self.rules.clone()?;
        let parent = self.style_of(dom, node)?;
        Some(Rc::new(rules.pseudo_style(dom, &self.scope_rules, Some(&self.hosts.text), &mut self.containers, node, parent, pseudo)))
    }

    /// The style of an element for a script. An element in an element with `display: none` has no style slot: the page
    /// makes its style now, and keeps it until something changes. The style in the slot of an element with
    /// `display: none` has no effects, so the page adds the effects of the animations of scripts in the same way.
    pub(crate) fn style_of(&mut self, dom: &Dom, node: NodeId) -> Option<Rc<crate::style::ComputedStyle>> {
        /// A script can read the styles of many elements.
        const MAX_KEPT: usize = 1000;
        if let Some(style) = dom.style(node) {
            if style.display != crate::style::Display::None || !self.animator.has_script_effects(crate::animate::Who::element(node)) {
                return Some(style.clone());
            }
        }
        let rules = self.rules.clone().filter(|_| dom.is_connected(node))?;
        // The effects change with the time of the animations.
        let version = (dom.tree_version(), self.style_version, self.animator.time().to_bits());
        if self.hidden_styles.0 != version || self.hidden_styles.1.len() > MAX_KEPT {
            self.hidden_styles = (version, HashMap::new());
        }
        let foreign = crate::frames::foreign_core(dom, self);
        // The styles count themselves (`crate::count`). If they do not fit in the layout limit, the kept styles of the
        // earlier reads go away, and the page makes the style one time more.
        for _ in 0..2 {
            let kept = !self.hidden_styles.1.is_empty();
            self.styles_counter().take_cut();
            let (style, walk) = rules.hidden_style(dom, &self.scope_rules, Some(&self.hosts.text), Some(&self.animator), node, &mut self.hidden_styles.1);
            self.style_work += walk as u64 * STEPS_PER_STYLE;
            // A `style` attribute that the parser cut gives a style without a part of its declarations.
            if !self.styles_counter().take_cut() && !self.layout_held.is_over(foreign) {
                return style;
            }
            drop(style);
            self.hidden_styles = (version, HashMap::new());
            if !kept {
                break;
            }
        }
        // One style does not fit: the next pass refuses the document, and the host gets the event.
        self.read_refused = true;
        None
    }

    /// The style of `::highlight(name)` for a script. Without a rule, it has the inherited values of the element.
    pub(crate) fn highlight_style(&mut self, dom: &Dom, node: NodeId, name: &str) -> Option<Rc<crate::style::ComputedStyle>> {
        let rules = self.rules.clone()?;
        let own = rules.highlight(dom, &self.scope_rules, Some(&self.hosts.text), &mut self.containers, node, name, &mut crate::highlight::Known { work: usize::MAX, ..Default::default() });
        own.map(|h| h.style.clone()).or_else(|| self.pseudo_style(dom, node, None))
    }

    /// The highlighted parts of the text are old. `paint`: they can show.
    pub(crate) fn highlights_changed(&mut self, paint: bool) {
        self.highlights = None;
        self.paint_dirty |= paint;
    }

    /// Makes the highlighted parts of the text current, for the paint.
    fn show_highlights(&mut self, dom: &Dom) {
        let all = &dom.document_data().highlights;
        if all.list.is_empty() || self.highlights.is_some() {
            return;
        }
        let Some(rules) = self.rules.clone().filter(|r| r.has_highlight(&self.scope_rules)) else { return };
        let Some(map) = self.current_fragment(dom).map(|root| crate::editing::geom::Map::build(dom, root, self.scroll)) else { return };
        let (scopes, containers) = (&self.scope_rules, &mut self.containers);
        let mut known: HashMap<usize, crate::highlight::Known> = HashMap::new();
        let shown = crate::highlight::show(dom, &map, self.hosts.text.get_mut().as_mut(), all, &mut |at, element, work| {
            let known = known.entry(at).or_default();
            known.work = *work;
            let style = rules.highlight(dom, scopes, None, containers, element, &all.list[at].name, known);
            *work = known.work;
            style
        });
        let charge = crate::budget::Charge::force(&self.layout_held, shown.bytes, crate::frames::foreign_core(dom, self));
        self.highlights = Some((shown, charge));
    }

    /// Makes the styles of the parts of the scroll bars (`crate::bars::Look`) current for the next paint.
    fn show_bars(&mut self, dom: &mut Dom) {
        let rules = self.rules.clone().filter(|r| self.scrollbars && r.has_bars(&self.scope_rules));
        let (Some(rules), Some(root)) = (rules, self.current_fragment(dom)) else {
            self.looks.clear();
            return;
        };
        let wanted = crate::bars::wanted(dom, root, &self.text_ranges, self.scroll_range);
        let (scopes, containers, fonts) = (&self.scope_rules, &mut self.containers, &self.hosts.text);
        let mut looks = std::mem::take(&mut self.looks);
        let made = looks.update(self.style_version, wanted, &mut |w, hot| {
            let parent = dom.style(w.node)?.clone();
            Some(rules.bar_styles(dom, scopes, Some(fonts), containers, w.node, &parent, |style| crate::bars::Look::new(dom, w, hot, style)))
        });
        let mut urls = Vec::new();
        for style in made.iter().flat_map(|l| l.styles()) {
            style.image_urls(&mut |u| urls.push(resolve(&self.base_url, u)));
        }
        dom.steps = dom.steps.saturating_add(made.len() as u64 * crate::bars::STYLES as u64 * STEPS_PER_STYLE);
        if !made.is_empty() {
            let foreign = crate::frames::foreign_core(dom, self);
            looks.charge = None;
            // The styles of the looks count themselves (`crate::count`).
            if looks.bytes() > self.layout_held.room(foreign) || self.layout_held.is_over(foreign) {
                looks.clear();
            }
            looks.charge = Some(crate::budget::Charge::force(&self.layout_held, looks.bytes(), foreign));
        }
        self.looks = looks;
        for url in urls {
            self.load_image(&url, "css");
        }
    }

    /// Sets the part of a scroll bar below the pointer (`at` is 0) or the part that the user holds (`at` is 1).
    pub(crate) fn set_hot_bar(&mut self, at: usize, part: Option<crate::bars::Hot>) {
        if self.looks.hot[at] != part {
            self.looks.hot[at] = part;
            self.mark_paint();
        }
    }

    /// The style of a part of a scroll bar for a script.
    pub(crate) fn bar_style(&mut self, dom: &Dom, node: NodeId, piece: crate::bars::Piece) -> Option<Rc<crate::style::ComputedStyle>> {
        let rules = self.rules.clone()?;
        let parent = self.style_of(dom, node)?;
        let own = rules.bar_styles(dom, &self.scope_rules, Some(&self.hosts.text), &mut self.containers, node, &parent, |style| style(piece, 0));
        own.or_else(|| self.pseudo_style(dom, node, None))
    }

    /// The highlights at a point of the viewport (`highlight::at_point`). `roots` has the trees whose text counts.
    pub(crate) fn highlights_at(&mut self, dom: &Dom, x: f32, y: f32, roots: &[NodeId]) -> (Vec<(usize, Vec<usize>)>, u64) {
        self.update_sticky(dom);
        if dom.document_data().highlights.list.is_empty() {
            return Default::default();
        }
        let Some(root) = self.current_fragment(dom) else { return Default::default() };
        let map = crate::editing::geom::Map::build(dom, root, self.scroll);
        let known = RefCell::new(std::collections::HashMap::new());
        let in_roots = |n: NodeId| *known.borrow_mut().entry(n).or_insert_with(|| roots.contains(&dom.root_of(n)));
        let (found, work) = crate::highlight::at_point(dom, &map, self.hosts.text.get_mut().as_mut(), &dom.document_data().highlights, (x, y), &in_roots);
        (found, (work + map.size() * 4) as u64)
    }

    /// The fragments of the elements and of the text nodes, for the current layout.
    pub(crate) fn boxes(&self, dom: &Dom) -> Option<&crate::layout::boxes::Boxes> {
        let root = self.current_fragment(dom)?;
        let (boxes, _) = self.boxes.get_or_init(|| {
            let boxes = crate::layout::boxes::Boxes::new(dom, root);
            let foreign = crate::frames::foreign_core(dom, self);
            let charge = crate::budget::Charge::force(&self.layout_held, boxes.bytes(), foreign);
            (boxes, charge)
        });
        Some(boxes)
    }

    /// Runs a hit test on the fragment tree. `scrollbars`: the test finds the scroll bars too.
    fn with_hit_input<T>(&self, dom: &Dom, scrollbars: bool, f: impl FnOnce(&Fragment, &PaintInput) -> T) -> Option<T> {
        self.update_sticky(dom);
        let root = self.current_fragment(dom)?;
        let picture = |u: &str| self.image_info(u);
        let around = self.svg_surroundings(dom, &picture);
        let shape = |node: NodeId, at: Point, size: Size, all: bool| {
            let Some((document, nodes)) = self.svgs.borrow_mut().hit_document(dom, node, (dom.tree_version(), self.style_version), &around) else { return Vec::new() };
            let zoom = dom.style(node).map_or(1.0, |s| s.used_zoom());
            let mut text = self.hosts.text.borrow_mut();
            let env = crate::svg::Env { fonts: crate::svg::Fonts::Page(&mut text), images: &|_| None, languages: &self.settings.accept_language };
            let (found, link, steps) = document.hit(env, [size.width / zoom, size.height / zoom], (at.x / zoom, at.y / zoom), all);
            self.hit_steps.set(self.hit_steps.get() + steps);
            let found: Vec<NodeId> = found.into_iter().filter_map(|index| nodes.get(index as usize).copied()).collect();
            if let Some(&top) = found.first() {
                let link = link.and_then(|l| nodes.get(l as usize)).filter(|_| crate::svg::inline::is_svg(dom, top, "use"));
                self.copied_link.set(link.map(|l| (top, *l)));
            }
            found
        };
        self.copied_link.set(None);
        let input = PaintInput {
            dom,
            background: &|_| None,
            image_size: &|_| None,
            svg: &|_, _, _| None,
            filter: &|_, _, _, _| None,
            cover: &|_, _, _| None,
            shape: &shape,
            canvas: &|_| None,
            outline: &|_, _| None,
            ink: &|_, _| Rc::from([]),
            scroll: self.scroll,
            viewport: Size::new(self.viewport.width, self.viewport.height),
            view: self.view(),
            controls: &self.control_items,
            ranges: &self.text_ranges,
            frames: &HashMap::new(),
            scrollbars,
            selection: &Default::default(),
            looks: &self.looks,
            highlights: None,
            finds: None,
        };
        Some(f(root, &input))
    }

    /// The decoded image of a URL of the document.
    fn image_info(&self, url: &str) -> Option<ImageInfo> {
        crate::navigate::UrlMemo::with(&self.url_memo, &self.base_url, url, |url| match self.image_urls.get(url) {
            Some(ImageState::Ready(info)) => Some(*info),
            _ => None,
        })
    }

    /// Calls `f` with the geometry of an SVG element, the outermost SVG element around it, the content box of that
    /// element in the coordinates of the page (`None`: it has no box), and its zoom. `whole`: `f` reads the content of
    /// the element too. The second value of the result is the work in steps of the task. `None`: the
    /// node is not an SVG element. The layout must be current.
    pub(crate) fn svg_geometry<T>(&self, dom: &Dom, el: NodeId, whole: bool, f: impl FnOnce(&mut crate::svg::geometry::Geometry, NodeId, Option<Rect>, f32) -> T) -> Option<(T, u64)> {
        let picture = |u: &str| self.image_info(u);
        let around = self.svg_surroundings(dom, &picture);
        let branch = self.svgs.borrow().branch(dom, el, whole, &around)?;
        let content = self.boxes(dom).and_then(|b| b.of(branch.root).first()).map(|b| b.rect.inset(&b.border).inset(&b.padding));
        let zoom = dom.style(branch.root).map_or(1.0, |s| s.used_zoom());
        let size = match content {
            Some(c) => [c.width / zoom, c.height / zoom],
            None => {
                let natural = branch.document.natural();
                [natural.width, natural.height]
            }
        };
        let mut text = self.hosts.text.borrow_mut();
        let env = crate::svg::Env { fonts: crate::svg::Fonts::Page(&mut text), images: &|_| None, languages: &self.settings.accept_language };
        let mut geometry = crate::svg::geometry::Geometry::new(&branch.document, env, size, branch.leaf);
        let value = f(&mut geometry, branch.root, content, zoom);
        Some((value, geometry.steps()))
    }

    /// The bounding box of an element in an `svg` element in the coordinates of the page, and the outermost `svg`
    /// element, whose place the box has. The second value is the work in steps of the task. `None`: the node is not
    /// such an element, or it has no bounding box. The layout must be current.
    #[allow(clippy::type_complexity)]
    pub(crate) fn svg_rect(&self, dom: &Dom, el: NodeId) -> Option<(Option<(NodeId, Rect)>, u64)> {
        dom.style(el)?;
        dom.parent(el).and_then(|p| dom.element(p)).filter(|e| e.name.ns == html5ever::ns!(svg))?;
        self.svg_geometry(dom, el, true, |g, root, content, k| {
            let content = content.filter(|_| root != el && g.shown())?;
            let ([x, y, w, h], tf) = (g.bbox()?, g.full());
            let [x, y, w, h] = crate::svg::box_of([(x, y), (x + w, y), (x, y + h), (x + w, y + h)].into_iter().map(|(x, y)| tf.apply(x, y)))?;
            Some((root, Rect::new(content.x + x * k, content.y + y * k, w * k, h * k)))
        })
    }

    /// What a document of an `svg` element reads from this document.
    fn svg_surroundings<'a>(&'a self, dom: &Dom, picture: &'a dyn Fn(&str) -> Option<ImageInfo>) -> crate::svg::inline::Surroundings<'a> {
        let foreign = crate::frames::foreign_core(dom, self);
        crate::svg::inline::Surroundings { picture, rules: self.rules.as_ref(), scopes: &self.scope_rules, held: &self.layout_held, foreign, device: self.device() }
    }

    /// Calls `f` with the clock of an outermost `svg` element and the time of the page. The page then paints the element
    /// again. `None`: the element has no style. The second value is the work in steps of the task. The styles must be
    /// current.
    pub(crate) fn svg_clock<T>(&mut self, dom: &Dom, root: NodeId, f: impl FnOnce(&mut crate::svg::inline::Moving, f64) -> T) -> Option<(T, u64)> {
        let now = self.script_clock();
        let picture = |u: &str| self.image_info(u);
        let around = self.svg_surroundings(dom, &picture);
        let mut svgs = self.svgs.borrow_mut();
        let (moving, steps) = svgs.clock(dom, root, now, &around)?;
        let value = f(moving, now);
        let steps = steps + std::mem::take(&mut moving.spent);
        drop(svgs);
        self.paint_dirty = true;
        Some((value, steps))
    }

    /// The facts besides the point that a hit test reads: the tree and the states of its elements, the layout, the
    /// styles, the scroll offsets, and the visual viewport. Two tests at one point with the same facts find the same
    /// element.
    pub(crate) fn hit_facts(&self, dom: &Dom) -> HitFacts {
        HitFacts { version: dom.version(), layout: self.layout_count, styles: self.style_version, scrolls: self.scroll_moves, scroll: self.scroll, view: self.view() }
    }

    /// The boxes at a point of the viewport, from the viewport box to the box that is painted last at the point.
    /// The search follows the paint order (`paint::build::hit_test`).
    fn hit_path(&self, dom: &Dom, x: f32, y: f32) -> Vec<Hit> {
        crate::work::hit();
        self.with_hit_input(dom, false, |root, input| {
            let (path, shape, visited) = crate::paint::build::hit_path(root, input, x, y);
            self.hit_steps.set(self.hit_steps.get() + visited);
            // A point on a backdrop belongs to its element: the next child of the viewport.
            let backdrop = path.last().filter(|f| f.as_box().is_some_and(|b| b.role == "backdrop"));
            let element = backdrop.and_then(|f| root.children.iter().skip_while(|c| !std::ptr::eq(*c, *f)).nth(1)?.as_box()?.node);
            let mut hits: Vec<Hit> =
                path.iter().map(|f| Hit { node: f.as_box().and_then(|b| b.node), range: crate::paint::build::range_of(f, input) }).collect();
            if let Some(h) = hits.last_mut().filter(|_| element.is_some()) {
                h.node = element;
            }
            // The element of a pseudo-element whose box is not in the box of the element.
            let owner = crate::paint::build::pseudo_owner(dom, &path).filter(|_| element.is_none());
            hits.extend(owner.map(|n| Hit { node: Some(n), range: None }));
            // The elements of a drawing have no boxes.
            hits.extend(shape.map(|n| Hit { node: Some(n), range: None }));
            hits
        })
        .unwrap_or_default()
    }

    /// The scroll bar or the resize handle at a point of the viewport (`paint::build::parts::find_parts`).
    pub(crate) fn parts_at(&self, dom: &Dom, x: f32, y: f32, of: Option<Option<NodeId>>) -> Option<Parts> {
        self.with_hit_input(dom, self.scrollbars, |root, input| crate::paint::build::parts::find_parts(root, input, x, y, of)).flatten()
    }

    pub(crate) fn hit_test(&self, dom: &Dom, x: f32, y: f32) -> Option<NodeId> {
        let path = self.hit_path(dom, x, y);
        // A point that only the viewport has belongs to the root element.
        path.iter().rev().find_map(|h| h.node).or_else(|| path.first().and_then(|_| dom.root_element()))
    }

    /// The point that a script asks about (CSSOM View 1, `elementFromPoint`), or `None` for a point out of the viewport:
    /// it has no element. As in Chrome, the rounded point decides.
    pub(crate) fn point_of_script(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        let within = |v: f32, size: f32| (0.0..size).contains(&(v + 0.5).floor()).then_some(v.max(0.0));
        Some((within(x, self.viewport.width)?, within(y, self.viewport.height)?))
    }

    /// The elements at a point of the viewport, from the top (`paint::build::hit_list`). The work is in `hit_steps`.
    pub(crate) fn hit_list(&self, dom: &Dom, x: f32, y: f32) -> Vec<NodeId> {
        let (list, visited) = self.with_hit_input(dom, false, |root, input| crate::paint::build::hit_list(root, input, x, y)).unwrap_or_default();
        self.hit_steps.set(self.hit_steps.get() + visited);
        list
    }

    pub(crate) fn log(&mut self, level: LogLevel, text: String) {
        self.log_at(level, text, None);
    }

    /// Records an error of a script that no code of the page handled: a line of the console log, and an event
    /// for the host. Without a position, the URL is the URL of the document.
    pub(crate) fn script_error(&mut self, message: String, pos: Option<gloria_js::SourcePos>, stack: Option<String>) {
        let text = match &pos {
            Some(p) => format!("{message} ({}:{}:{})", p.file, p.line, p.column),
            None => message.clone(),
        };
        // The error of a worker goes to the `Worker` object of its owner first: the owner writes the line.
        if self.worker_id == 0 {
            self.log_at(LogLevel::Error, text, pos.clone());
        }
        let (url, line, column) = match pos {
            Some(p) => (p.file, Some(p.line), Some(p.column)),
            None => (self.url.clone(), None, None),
        };
        self.push_script_error(ScriptErrorInfo { message, url, line, column, stack });
    }

    pub(crate) fn log_at(&mut self, level: LogLevel, mut text: String, pos: Option<gloria_js::SourcePos>) {
        // The lines are text of a script that waits for the host: they have a limit. A long line loses its
        // end. When the lines hold too much memory, the oldest half goes away, and one line tells the number.
        cut_text(&mut text, LOG_LINE_BYTES);
        self.log_bytes += text.len();
        self.log.push(LogEntry { level, text, pos });
        if self.log_bytes > LOG_BYTES || self.log.len() > LOG_LINES {
            let gone = self.log.len() / 2;
            let was: usize = self.log.drain(..gone).map(|e| e.text.len()).sum();
            self.log_bytes -= was;
            let text = format!("The page removed {gone} old lines of the console log: the host did not take them.");
            self.log_bytes += text.len();
            self.log.insert(0, LogEntry { level: LogLevel::Warn, text, pos: None });
        }
    }

    /// Adds the record of a script error for the host. The records that wait have a limit.
    pub(crate) fn push_script_error(&mut self, mut info: ScriptErrorInfo) {
        cut_text(&mut info.message, LOG_LINE_BYTES);
        if let Some(stack) = &mut info.stack {
            cut_text(stack, LOG_LINE_BYTES);
        }
        cut_text(&mut info.url, LOG_LINE_BYTES);
        if self.script_errors.len() < SCRIPT_ERRORS {
            self.script_errors.push(info);
        }
    }
}

/// The longest line of the console log, and the longest message and stack of a script error, in bytes.
pub const LOG_LINE_BYTES: usize = 64 * 1024;
/// The bytes and the number of the lines of the console log that wait for the host (`Page::take_log`).
pub const LOG_BYTES: usize = 8 * 1024 * 1024;
pub const LOG_LINES: usize = 100_000;
/// The number of script errors of one task that the host gets as events.
const SCRIPT_ERRORS: usize = 256;

/// Cuts a text at `max` bytes, at the start of a character, and says how much is gone.
pub(crate) fn cut_text(text: &mut String, max: usize) {
    if text.len() > max {
        let gone = text.len() - max;
        let mut at = max;
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        text.truncate(at);
        text.push_str(&format!("... ({gone} bytes more)"));
        // The buffer of the long text goes back.
        text.shrink_to_fit();
    }
}

/// The engine of the document. It is a `Dom` (`Deref`), so the code of the page reads the tree as `self.dom`.
pub(crate) struct Doc(Option<Box<Engine>>);

impl Doc {
    pub(crate) fn engine(&mut self) -> &mut Engine {
        self.0.as_deref_mut().expect("the page has the engine")
    }

    /// The place of the engine. The engine of a worker takes it while the worker is the current context
    /// (`Page::in_worker`).
    pub(crate) fn slot(&mut self) -> &mut Option<Box<Engine>> {
        &mut self.0
    }
}

impl Deref for Doc {
    type Target = Dom;
    fn deref(&self) -> &Dom {
        self.0.as_deref().expect("the page has the engine").vm_ref()
    }
}

impl DerefMut for Doc {
    fn deref_mut(&mut self) -> &mut Dom {
        self.engine().vm()
    }
}

/// A value that the page holds, and that it lends to the VM while a script runs.
pub(crate) struct Lent<T>(Option<Box<T>>);

impl<T> Lent<T> {
    /// False while a task has the state.
    pub(crate) fn is_here(&self) -> bool {
        self.0.is_some()
    }
}

impl<T> Deref for Lent<T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0.as_deref().expect("the page holds its state")
    }
}

impl<T> DerefMut for Lent<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.0.as_deref_mut().expect("the page holds its state")
    }
}

/// How a script runs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScriptMode {
    /// The parser waits for the script.
    Blocking,
    /// The script runs after the parse, in document order.
    Defer,
    /// The script runs when its load is complete.
    Async,
    /// A script that a script added with `async = false`: it runs when its load is complete and the scripts of this
    /// kind before it ran.
    InOrder,
}

pub(crate) enum ScriptState {
    Loading,
    Ready(String),
    Failed,
    Done,
}

pub(crate) struct Script {
    node: NodeId,
    module: bool,
    mode: ScriptMode,
    url: String,
    /// The number of lines of the file `url` before the text of the script. An inline script that the parser
    /// of the document made has the line of its element here.
    line: u32,
    state: ScriptState,
}

/// The steps of the load of a document.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd)]
pub(crate) enum Phase {
    Parsing,
    /// The parse is complete. The deferred scripts run.
    Deferred,
    /// `DOMContentLoaded` was dispatched. The page waits for the sub-resources.
    Settling,
    /// `load` was dispatched.
    Complete,
}

pub struct Page {
    /// The engine with the document.
    pub(crate) dom: Doc,
    /// True while the engine of the first empty document of the page has no bindings (`Page::bindings`).
    bare: bool,
    pub(crate) c: Lent<Core>,
    pub(crate) engine_setup: Option<EngineSetup>,
    pub(crate) step_budget: u64,
    /// The heap limit of the documents, and the heap limit of one worker. 0 means no limit.
    pub(crate) heap_limit: usize,
    pub(crate) worker_heap_limit: usize,
    /// The steps of one slice and of one whole task of a worker (`crate::worker_task`).
    pub(crate) worker_slice: u64,
    pub(crate) worker_task_budget: u64,
    /// The engines of the workers of the page (`crate::worker`).
    pub(crate) workers: Vec<crate::worker::WorkerVm>,
    /// The id of the worker that is the current context (`Page::in_worker`). `None`: a document is.
    pub(crate) worker: Option<u32>,
    /// The number of collections of the engine of the page at the last search for `Worker` objects that the GC freed.
    pub(crate) workers_gc_seen: usize,
    /// More than zero while the page handles an input event or runs a task. A navigation that replaces the
    /// document at once (`about:`, `data:`, `javascript:`) waits until the count is zero.
    pub(crate) busy: u32,
    /// The navigations that wait, with the id of their frame.
    /// The last item is the origin of the document that asked for a `javascript:` URL in another frame.
    pub(crate) later: Vec<Later>,
    /// The document that asked for the navigation to an `about:` URL that runs now in a frame: its origin and
    /// the URL that gives the origin. The new document gets this origin (`frames::doc_identity`). `None`: the
    /// attributes of the `iframe` element asked, and the document gets the origin of the document around it.
    pub(crate) about_asker: Option<Creator>,
    /// The document that asked for the navigation that starts now. `None`: the current document asked.
    pub(crate) nav_initiator: Option<Initiator>,
    /// The number of the downloads since the last action of the user, and the limit (`Page::set_download_limit`).
    pub(crate) downloads: u32,
    pub(crate) download_limit: u32,
    /// The host got a request to print since the last action of the user.
    pub(crate) print_spent: bool,
    /// The host prints the page (`Page::begin_print`).
    printing: bool,
    /// The record of the navigation that starts now, if the `src` attribute of a frame started it.
    pub(crate) frame_timing: Option<crate::navigate::FrameTiming>,
    /// The records of such navigations that ended (true: with an error). The documents around the frames get them
    /// (`Page::give_frame_timings`).
    pub(crate) frame_timings: Vec<(u64, Box<crate::resource_timing::Record>, bool)>,
    /// The referrer policy of the element that asks for the navigation that starts now (`referrerpolicy`,
    /// `rel=noreferrer`). `None`: the policy of the document.
    pub(crate) nav_policy: Option<crate::navigate::ReferrerPolicy>,
    /// True while the page does the activation behavior of a click of the user.
    pub(crate) nav_user: bool,
    /// The id of the frame whose state is in `input` and `nav` now, and whose document is `dom.document()`.
    pub(crate) frame: u32,
    /// The frames that the page left with `enter_frame`: the id, the realm, and the number of events at that time.
    pub(crate) frame_stack: Vec<(u32, u16, usize)>,
    /// The interaction state and the navigation state of the frames that are not the current frame.
    pub(crate) sides: HashMap<u32, (InputState, NavState)>,
    /// The session histories of the frames of the documents that went away, by the number in `HistoryEntry::saved`
    /// (`crate::joint`).
    pub(crate) saved: HashMap<u64, Vec<crate::navigate::SavedFrame>>,
    pub(crate) next_saved: u64,
    /// The actions that `frame_work` can still do in this call of `pump` (`MAX_PUMP_ACTIONS`). Outside of `pump` there
    /// is no limit: no timer runs there.
    actions_left: usize,
    /// The timer callbacks that `run_timers` can still start in this call of `pump` (`MAX_PUMP_TIMERS`), and their
    /// steps. The timers of a call get the steps of one task: a callback that starts below that number can use a
    /// full budget, so the timers of a call use less than two budgets.
    timers_left: (usize, u64),
    /// The steps of the engine in all tasks of the page (`run_task`). A difference of two values is the steps of the
    /// tasks between them.
    task_steps: u64,
    /// The file controls that asked the host for files, with `Core::doc_id` of their documents. The last one is first.
    pub(crate) file_requests: Vec<crate::input::picker::FileRequest>,
    /// The drag and drop operation that runs now (`crate::input::drag`).
    pub(crate) dnd: Option<crate::input::drag::Operation>,
    /// The icons of the page (`crate::icons`).
    pub(crate) icons: crate::icons::Icons,
    /// The text search of the host (`crate::find`).
    pub(crate) find: Option<crate::find::Find>,
    /// The frames whose document got its `load` event: their `iframe` elements get a `load` event.
    pub(crate) frame_loaded: Vec<u32>,
    /// The frames that the page must unload because their navigation went to a document that they must not show:
    /// the id, the URL, and the reason. The page unloads a frame when it leaves the frame.
    pub(crate) frame_blocked: Vec<(u32, String, String)>,
    /// A file of a module came: each frame continues its module loads.
    modules_came: bool,
    /// The frames whose display list must have a new list of a child frame, or must lose one.
    pub(crate) repaint: Vec<u32>,
    /// The display lists of the frames, by the ids of the frames. The list of a frame is in the list of its parent.
    pub(crate) frame_lists: HashMap<u32, Rc<DisplayList>>,
    /// The Tab key went past the last element (false) or the first element (true) of a child frame.
    pub(crate) tab_out: Option<bool>,
    /// The state of user interaction: the caret, the selection drag, the list of a `select` (see `crate::input`).
    pub(crate) input: InputState,
    /// The fingers on the touch screen. It is the state of the page, not of one frame.
    pub(crate) touch: TouchState,
    /// The session history, the cookies, and the navigation that waits for its response (see `crate::navigate`).
    pub(crate) nav: NavState,
    /// The events for the host that `take_events` returns.
    pub(crate) events: Vec<PageEvent>,
}

impl Page {
    pub fn new(hosts: Hosts, viewport: Viewport) -> Page {
        let viewport = viewport.checked();
        let mut entropy = hosts.entropy;
        // The secret of the edges of the steps of the clock of the scripts.
        let mut key = [0u8; 16];
        entropy.fill(&mut key);
        let key = [u64::from_le_bytes(key[..8].try_into().unwrap_or_default()), u64::from_le_bytes(key[8..].try_into().unwrap_or_default())];
        let clock: Rc<dyn Clock> = Rc::from(hosts.clock);
        let time = ScriptTime::new(clock.clone(), key);
        let time_origin = time.now_ms();
        let next_request = Rc::new(Cell::new(1));
        let network = SharedNetwork { network: Rc::new(RefCell::new(hosts.network)), backlog: Default::default(), ready: Default::default(), layer: Default::default(), clock: clock.clone(), next_request: next_request.clone() };
        let mut core = Core {
            hosts: CoreHosts { text: RefCell::new(crate::font::PageText::new(hosts.text)), network, clock, entropy },
            time,
            dialogs: None,
            viewport,
            screen: viewport,
            keyboard: 0.0,
            wide: false,
            viewport_changed: false,
            pinch: Default::default(),
            realm: 0,
            frames: Vec::new(),
            window_name: Default::default(),
            next_frame_id: 1,
            pictures: Pictures::new(),
            stale_images: Vec::new(),
            top_url: String::new(),
            next_doc: 2,
            max_frames: DEFAULT_FRAMES,
            messages: Vec::new(),
            workers: Default::default(),
            channels: Default::default(),
            idb: Default::default(),
            locks: Default::default(),
            sockets: Default::default(),
            frame_id: 0,
            worker_id: 0,
            dead: false,
            doc_id: 1,
            random_seed: None,
            origin: DocOrigin::Opaque(1),
            origin_source: None,
            third_party: false,
            revalidate: false,
            activated: f64::NEG_INFINITY,
            manual_scroll: false,
            clipboard_writes: 0,
            print_asked: false,
            ignore_writes: 0,
            ignore_opens: false,
            opens: 0,
            report_load: false,
            reload_url: None,
            constructing: Vec::new(),
            submitting: Vec::new(),
            clicking: Vec::new(),
            picker_spent: false,
            fullscreen: Default::default(),
            task_number: 0,
            fallback_base: None,
            sandbox: Sandbox::default(),
            frames_version: None,
            trampoline: Value::UNDEFINED,
            phase: Phase::Complete,
            scripts: Vec::new(),
            waiting: None,
            module_wait: None,
            deferred: VecDeque::new(),
            in_order: VecDeque::new(),
            load_reported: true,
            shown: None,
            script_focus: false,
            has_focus: true,
            spares: Vec::new(),
            url: String::new(),
            base_url: String::new(),
            url_memo: Default::default(),
            title: String::new(),
            ua_sheet: ua::sheet(),
            quirks: QuirksMode::NoQuirks,
            slots: Vec::new(),
            free_slots: Vec::new(),
            stale: Vec::new(),
            file_count: 0,
            edited_imports: false,
            doc_sheets: Vec::new(),
            sheet_sets: SheetSets::default(),
            loads: HashMap::new(),
            outbox: Vec::new(),
            next_request,
            svgs: RefCell::default(),
            style_version: 0,
            scroll_moves: 0,
            hit_steps: Default::default(),
            copied_link: Default::default(),
            ink: RefCell::default(),
            image_urls: ImageUrls::default(),
            image_owner: None,
            tainted_images: HashSet::new(),
            shape_rows: HashMap::new(),
            canvas_seen: 0,
            canvas_epoch: 0,
            canvas_held: Rc::new(crate::canvas::budget()),
            surface_offers: Vec::new(),
            codec_held: Rc::default(),
            codec_foreign: Rc::default(),
            canvas_collect_over: crate::canvas::MAX_PAGE_BYTES / 2,
            canvas_collect_over_foreign: crate::canvas::MAX_PAGE_BYTES / 4,
            fragment: None,
            derived: Vec::new(),
            kept_boxes: None,
            boxes_bytes: 0,
            boxes_charge: None,
            box_changes: BoxChanges::default(),
            box_facts: None,
            boxes_version: 0,
            layout_charge: None,
            styles: None,
            styles_told: 0,
            widths: Default::default(),
            kept_facts: None,
            kept_charge: None,
            boxes: std::cell::OnceCell::new(),
            list_charge: None,
            layout_refused: false,
            read_refused: false,
            sheets_out: false,
            sheets_cut: false,
            refused_room: None,
            layout_quiet: false,
            collect_wanted: false,
            collected: false,
            list_refused: false,
            list: DisplayList::default(),
            content: Size::default(),
            has_sticky: false,
            sticky_memo: RefCell::new(None),
            boxes_memo: RefCell::new(None),
            controls: Default::default(),
            frame_elements: Default::default(),
            anchors: Default::default(),
            new_anchors: None,
            scroll: Point::default(),
            scroll_range: Default::default(),
            scroll_areas: HashMap::new(),
            around: HashMap::new(),
            text_ranges: HashMap::new(),
            style_dirty: false,
            layout_dirty: false,
            paint_dirty: false,
            paint_ids: false,
            dirty: false,
            seen_tree: None,
            rules: None,
            registered: Vec::new(),
            registered_charges: Vec::new(),
            scope_rules: Scopes::default(),
            containers: Default::default(),
            bars: Default::default(),
            bars_stale: false,
            looks: Default::default(),
            style_fonts: Default::default(),
            control_items: HashMap::new(),
            animator: Default::default(),
            prefs: Prefs::default(),
            schemes: Default::default(),
            clipboard: Default::default(),
            touch_points: 0,
            scrollbars: true,
            log: Vec::new(),
            log_bytes: 0,
            timers: Default::default(),
            next_timer_id: 1,
            timer_nesting: 0,
            frame_requested: false,
            time_origin,
            parser: None,
            actions: VecDeque::new(),
            acting: 0,
            older_actions: 0,
            dynamic_scripts: VecDeque::new(),
            starting_scripts: false,
            running_in_order: false,
            base_seen: None,
            task: None,
            history_length: 0,
            history_place: 0,
            cookies: crate::net::cookie::CookieJar::new(),
            cookie_watchers: Vec::new(),
            cookie_notes: Vec::new(),
            settings: crate::navigate::NavSettings::default(),
            fetches: HashMap::new(),
            timings: Default::default(),
            metrics: Default::default(),
            presented: Default::default(),
            hidden_files: Default::default(),
            kept: HashMap::new(),
            preflights: Default::default(),
            blobs: HashMap::new(),
            revoked_blobs: HashMap::new(),
            blob_held: Rc::new(crate::budget::Budget::new(crate::budget::DEFAULT_BLOB_BYTES, usize::MAX)),
            history_held: Rc::new(crate::budget::Budget::new(crate::budget::DEFAULT_HISTORY_BYTES, usize::MAX)),
            layout_held: Rc::new(crate::budget::Budget::new(crate::budget::DEFAULT_LAYOUT_BYTES, usize::MAX)),
            highlights: None,
            layout_count: 0,
            icon_items: Default::default(),
            icon_version: 0,
            find: None,
            highlight_edits: 0,
            hidden_styles: Default::default(),
            style_work: 0,
            layout_retry: false,
            layout_ends: Vec::new(),
            blob_collect_over: (crate::budget::DEFAULT_BLOB_BYTES / 2, crate::budget::DEFAULT_BLOB_BYTES / 4),
            module_files: Rc::default(),
            online: true,
            referrer: String::new(),
            referrer_policy: Default::default(),
            next_policy: None,
            last_modified: None,
            next_last_modified: None,
            csp: Rc::default(),
            next_csp: None,
            base_checked: None,
            violations: Vec::new(),
            encoding: "UTF-8",
            next_encoding: None,
            nav_state: None,
            history: Default::default(),
            target: None,
            navigation_spent: f64::NEG_INFINITY,
            navigation: Default::default(),
            history_old: Vec::new(),
            visible: true,
            storage: crate::storage::WebStorage::new(),
            session_storage: crate::storage::WebStorage::new(),
            storage_changed: None,
            script_errors: Vec::new(),
            observing: false,
            fonts: Default::default(),
            image_waiters: Vec::new(),
            lazy: Default::default(),
            resource_events: Vec::new(),
            resource_dispatch: Vec::new(),
            scrolled: Default::default(),
            scroll_ends: Default::default(),
            motion: Default::default(),
            media_device: None,
            media_delays: 0,
            media: Default::default(),
            sheet_done: Vec::new(),
            image_done: Vec::new(),
            fonts_changed: false,
            fonts_watched: false,
            visual: None,
            reselect: false,
        };
        let step_budget = DEFAULT_STEP_BUDGET;
        let mut engine_setup = None;
        // The first empty document gets its bindings when a task needs them (`Page::bindings`).
        let mut engine = engine_without_bindings(&mut core, &mut engine_setup);
        set_limits(&mut engine, step_budget, DEFAULT_HEAP_LIMIT);
        Page {
            dom: Doc(Some(engine)),
            bare: true,
            c: Lent(Some(Box::new(core))),
            engine_setup,
            step_budget,
            heap_limit: DEFAULT_HEAP_LIMIT,
            worker_heap_limit: DEFAULT_WORKER_HEAP_LIMIT,
            worker_slice: crate::worker_task::DEFAULT_SLICE,
            worker_task_budget: crate::worker_task::DEFAULT_TASK,
            workers: Vec::new(),
            worker: None,
            workers_gc_seen: 0,
            busy: 0,
            later: Vec::new(),
            about_asker: None,
            nav_initiator: None,
            downloads: 0,
            download_limit: crate::download::DEFAULT_LIMIT,
            print_spent: false,
            printing: false,
            frame_timing: None,
            frame_timings: Vec::new(),
            nav_policy: None,
            nav_user: false,
            frame: 0,
            frame_stack: Vec::new(),
            file_requests: Vec::new(),
            dnd: None,
            icons: Default::default(),
            find: None,
            sides: HashMap::new(),
            saved: HashMap::new(),
            next_saved: 1,
            actions_left: usize::MAX,
            timers_left: (usize::MAX, u64::MAX),
            task_steps: 0,
            frame_loaded: Vec::new(),
            frame_blocked: Vec::new(),
            modules_came: false,
            repaint: Vec::new(),
            frame_lists: HashMap::new(),
            tab_out: None,
            input: InputState::new(),
            touch: TouchState::new(),
            nav: NavState::new(),
            events: Vec::new(),
        }
    }

    /// States the stack of the calling thread: `bytes` are free below the caller. The limit belongs to the thread
    /// (`gloria::guard::set_stack_budget`). A host that starts the thread of the page calls that function
    /// before `Page::new`. Without a statement, the limit is `guard::DEFAULT_STACK_BUDGET`.
    pub fn set_stack_budget(&mut self, bytes: usize) {
        gloria_js::guard::set_stack_budget(bytes);
    }

    /// Sets the function that gives each engine its host data. The page makes one engine for each document.
    /// The function runs now for the current engine, and for each engine that the page makes later.
    pub fn set_engine_setup(&mut self, mut setup: EngineSetup) {
        setup(self.dom.engine());
        coarse_engine_clock(self.dom.engine(), &self.c.time);
        self.engine_setup = Some(setup);
    }

    /// Turns the scroll bars in the display list on or off. They are on at the start. A host that draws its own
    /// scroll bars turns them off.
    pub fn set_scrollbars(&mut self, on: bool) {
        if self.c.scrollbars != on {
            self.c.scrollbars = on;
            // A scroll bar with a style of the page takes space.
            self.c.layout_dirty = true;
            self.c.mark_paint();
        }
    }

    /// Sets the decoders of audio and video (`crate::host::MediaHost`). Call it before the first navigation. Without a
    /// media host, the page works as in a browser that supports no media format, and it makes no request for media.
    pub fn set_media_host(&mut self, host: Box<dyn crate::host::MediaHost>) {
        self.c.close_media(None);
        self.c.media.host = Some(host);
    }

    /// The number of bytes of media files that the page holds now. The frames of the videos are images
    /// (`Page::image_memory`).
    pub fn media_memory(&self) -> usize {
        self.c.media.held.get()
    }

    /// Sets the largest number of bytes of media files that the page holds. The default is
    /// `crate::media::DEFAULT_MEDIA_BYTES`. The documents whose origin is not the origin of the document of the page hold
    /// at most one half. A file that is larger plays if its server gives a part of a file (`Range`).
    pub fn set_media_limit(&mut self, bytes: usize) {
        self.c.media.held.set_limit(bytes);
    }

    /// Sets the dialogs of `alert`, `confirm`, and `prompt`.
    pub fn set_dialogs(&mut self, dialogs: Box<dyn Dialogs>) {
        self.c.dialogs = Some(dialogs);
    }

    /// Sets the number of interpreter steps that one task can use (one script, one callback of a timer, one event).
    /// A task that uses more steps stops, and the console log gets an error. 0 means no limit. The work of a
    /// draw on a canvas counts as steps (`crate::canvas::paint::Work`).
    pub fn set_step_budget(&mut self, steps: u64) {
        self.step_budget = steps;
        self.dom.engine().set_step_limit(steps);
        for w in &mut self.workers {
            w.set_step_limit(steps);
        }
    }

    /// Sets the heap limit of the documents of the page, in bytes. The default is `DEFAULT_HEAP_LIMIT`. 0 means
    /// no limit. The document of the page, the documents of its frames, and the documents that a script makes
    /// are in one heap: they have this limit together. The limit stays for the documents of later navigations.
    ///
    /// The heap counts the memory of the values of the scripts and of the nodes of the DOM tree
    /// (`docs/browser-design.md`, section 9, "The heap limit", lists what it does not count). An allocation
    /// that does not fit throws a RangeError if its size comes from the script (an ArrayBuffer, a typed array,
    /// a string). Each other allocation ends the task: the script cannot catch this end, the host gets
    /// `PageEvent::OutOfMemory`, and the page runs its next task. The memory that the documents hold stays, so
    /// the next task can end in the same way: the host decides whether it navigates away.
    ///
    /// The limit is not exact. The heap can pass it by the memory that one native function makes before the
    /// next check. A host on a small device also sets a limit of the operating system for its process.
    ///
    /// The foreign documents (the documents of the frames whose origin is not the origin of the document of
    /// the page) hold at most one half of the limit together. A task of a foreign document that needs more
    /// ends in the same way, and the document of the page keeps the other half.
    pub fn set_heap_limit(&mut self, bytes: usize) {
        self.heap_limit = bytes;
        let engine = self.dom.engine();
        engine.set_heap_limit(bytes);
        engine.vm().set_guest_heap_limit(bytes / 2);
    }

    /// Sets the heap limit of each worker of the page, in bytes. The default is `DEFAULT_WORKER_HEAP_LIMIT`.
    /// 0 means no limit. Each worker has a heap of its own, so the workers of a page hold at most the number of
    /// workers (`Page::set_worker_limit`) times this limit. A task of a worker that needs more memory ends, and
    /// the `Worker` object of the owner gets an `error` event.
    pub fn set_worker_heap_limit(&mut self, bytes: usize) {
        self.worker_heap_limit = bytes;
        for w in &mut self.workers {
            w.set_heap_limit(bytes);
        }
    }

    /// The memory of the heaps of the page now.
    pub fn heap_memory(&mut self) -> HeapMemory {
        let (worker_bytes, worker_peak) = self.workers.iter_mut().map(|w| w.heap_memory()).fold((0, 0), |(b, p), (wb, wp)| (b + wb, p.max(wp)));
        let engine = self.dom.engine();
        let (foreign_bytes, foreign_peak) = (engine.vm_ref().guest_heap_bytes(), engine.vm_ref().guest_heap_bytes_peak());
        HeapMemory { bytes: engine.heap_bytes(), peak: engine.heap_bytes_peak(), limit: self.heap_limit, foreign_bytes, foreign_peak, foreign_limit: self.heap_limit / 2, worker_bytes, worker_peak, worker_limit: self.worker_heap_limit }
    }

    /// The bytes of the heap of the documents by part, after two full collections (the second one frees the
    /// empty blocks of slots). It is for measurements.
    pub fn heap_parts(&mut self) -> gloria_js::heap::HeapParts {
        let vm = self.dom.engine().vm();
        vm.gc();
        vm.gc();
        vm.heap_parts()
    }

    /// Sets the largest number of frames (`iframe` elements with a document) of the page. The default is 32.
    /// Each frame has a realm of its own, and the page makes it in the task that adds the element: a host on a
    /// small device sets a smaller number, and a host that needs more frames sets a larger one. A frame above the limit is an empty box (`PageEvent::FrameBlocked`).
    /// The number is at most 256.
    pub fn set_frame_limit(&mut self, frames: usize) {
        self.c.max_frames = frames.min(MAX_FRAMES);
    }

    /// Takes the lines of the console log.
    pub fn take_log(&mut self) -> Vec<LogEntry> {
        self.c.log_bytes = 0;
        std::mem::take(&mut self.c.log)
    }

    // ---- Tasks ----

    /// The nodes that the page holds outside of the heap. The GC must keep them while a script runs.
    fn held_nodes(&self) -> Vec<NodeId> {
        let mut held = self.c.held_nodes();
        held.extend(self.input.nodes());
        held.extend(self.dnd.iter().flat_map(|d| d.nodes()));
        held.extend(self.file_requests.iter().filter(|r| !r.old_heap).map(|r| r.node));
        // The submit button of a form submission that waits.
        held.extend(self.later.iter().filter(|l| self.shown_document(l.frame).is_some_and(|d| d.0 == l.asker.doc)).filter_map(|l| l.request.start.source));
        held
    }

    /// Makes the nodes that the page holds outside of the heap roots of the collector, until the end of the
    /// next task.
    fn pin_held_nodes(&mut self) {
        // The nodes are in the heap of the page. The heap of a worker has no node.
        if self.worker.is_none() {
            let mut held = self.held_nodes();
            // A script of this frame can change the document of each other frame.
            held.extend(self.other_held_nodes());
            self.dom.document_data_mut().pinned.extend(held);
        }
    }

    pub(crate) fn lend(&mut self) {
        self.pin_held_nodes();
        self.nav.show(&mut self.c.history);
        (self.c.history_length, self.c.history_place) = self.joint_place();
        self.c.history_old = self.nav.old_states();
        self.c.enter_modules();
        let core = self.c.0.take().expect("the page holds its state: a task does not start in a task");
        dom::state_mut(&mut self.dom).page = Some(core);
    }

    pub(crate) fn take_back(&mut self) {
        self.c.0 = dom::state_mut(&mut self.dom).page.take();
        dom::sync_page(&mut self.dom, &mut self.c);
    }

    /// Runs Rust code that uses JavaScript values as one task: the code runs as a native function, so the GC keeps
    /// the values that it holds. The microtasks run at the end of the task.
    /// Returns the result of the function, or `None` if the task stopped with an error.
    pub(crate) fn task<T: 'static>(&mut self, f: impl FnOnce(&mut Vm) -> JsResult<T> + 'static) -> Option<T> {
        self.run_task(f, true)
    }

    /// Runs Rust code as a part of a task: the microtasks do not run after it, and the work after a task is not
    /// done. A task of a worker that runs in slices is made of such parts (`crate::worker_task`).
    pub(crate) fn task_part<T: 'static>(&mut self, f: impl FnOnce(&mut Vm) -> JsResult<T> + 'static) -> Option<T> {
        self.run_task(f, false)
    }

    fn run_task<T: 'static>(&mut self, f: impl FnOnce(&mut Vm) -> JsResult<T> + 'static, whole: bool) -> Option<T> {
        self.bindings();
        // The foreign documents hold their part of the heap and its extra part: a task of a foreign document
        // ends before it starts ("The heap limit" in the design). The heap limit ends a task only at a
        // safepoint of the interpreter, and the Rust code of a task can put memory into the heap before that.
        if self.worker.is_none() && self.heap_limit != 0 && self.dom.guest_task_room() == 0 && crate::frames::foreign_core(&self.dom, &self.c) {
            // The question can collect, as the task can.
            self.pin_held_nodes();
            if self.dom.guest_heap_full() {
                self.task_error(Some(EngineError::OutOfMemory));
                return None;
            }
        }
        self.c.task_number += whole as u64;
        let out: Rc<RefCell<Option<T>>> = Rc::new(RefCell::new(None));
        let slot = out.clone();
        self.c.task = Some(Box::new(move |vm| {
            let v = f(vm)?;
            *slot.borrow_mut() = Some(v);
            // The reactions of custom elements for the changes that Rust code of the task made.
            if vm.take_boundary() {
                js::boundary(vm);
            }
            if !whole {
                return Ok(Value::UNDEFINED);
            }
            // The parser can change the nodes of a slot.
            js::shadow::slot_signals(vm)?;
            js::run_jobs(vm)?;
            // A `details` element that opened or closed in this task gets its `toggle` event in a later task.
            js::shadow::details_signals(vm)?;
            js::toplayer::popover_signals(vm)?;
            // A promise that is rejected and has no handler after the jobs: the page reports it.
            for _ in 0..8 {
                let unhandled = vm.take_unhandled_rejections();
                if unhandled.is_empty() {
                    break;
                }
                for (promise, reason) in unhandled {
                    // The event goes to the window of the realm of the promise. A promise of another document
                    // can be in the list when an earlier task stopped before its end: a script of this
                    // document must not get it.
                    let realm = promise.as_obj().map(|o| vm.object_realm(o));
                    let here = vm.current_realm();
                    match realm {
                        Some(r) if r == here => {
                            js::hook(vm, "unhandledRejection", &[promise, reason])?;
                        }
                        Some(r) if dom::state(vm).frames.contains_key(&r) && vm.realm_global(r).is_some() => {
                            let from = vm.enter_realm(r);
                            let alive = js::core(vm).is_some();
                            let out = if alive { js::hook(vm, "unhandledRejection", &[promise, reason]) } else { Ok(Value::UNDEFINED) };
                            vm.leave_realm(from);
                            out?;
                        }
                        _ => {}
                    }
                }
                js::run_jobs(vm)?;
            }
            Ok(Value::UNDEFINED)
        }));
        self.busy += 1;
        let trampoline = self.c.trampoline;
        self.lend();
        let result = self.dom.engine().call(trampoline, Value::UNDEFINED, &[]);
        self.task_steps = self.task_steps.wrapping_add(self.dom.engine().vm_ref().steps);
        self.take_back();
        self.task_error(result.err());
        if whole {
            self.after_task();
        }
        self.busy -= 1;
        let r = out.borrow_mut().take();
        r
    }

    /// Puts the bindings into the first empty document of the page, if it has none. `Page::new` makes that document
    /// without them: a page that navigates before something uses the document does not need them, and an install
    /// is about one half of the work of a load (docs/plans/incremental-layout.md, section 19). Each task calls this
    /// function first, so a script and an event see the same document as before.
    fn bindings(&mut self) {
        if !self.bare || self.worker.is_some() || !self.c.is_here() {
            return;
        }
        self.bare = false;
        let engine = self.dom.engine();
        // The limits do not apply to the bindings (`set_limits`).
        engine.set_step_limit(0);
        engine.set_heap_limit(0);
        engine.vm().set_guest_heap_limit(0);
        install_bindings(&mut self.c, engine);
        set_limits(engine, self.step_budget, self.heap_limit);
    }

    pub(crate) fn task_error(&mut self, error: Option<EngineError>) {
        let text = match error {
            None => return,
            // The task of a worker that used its budget ends here, and the `Worker` object of the owner gets an
            // `error` event. The worker runs its next task. The budgets are in `crate::worker_task`.
            Some(EngineError::StepLimit) if self.worker.is_some() => {
                let message = "A task of the worker used more steps than the budget of a task. The page stopped the task.".to_string();
                let url = self.c.url.clone();
                self.c.script_errors.push(ScriptErrorInfo { message, url, line: None, column: None, stack: None });
                return;
            }
            Some(EngineError::StepLimit) => "A script used more steps than the budget of a task. The page stopped it.".to_string(),
            // The same for a task of a worker that needs more memory than the heap limit of a worker.
            Some(EngineError::OutOfMemory) if self.worker.is_some() => {
                let message = "A task of the worker needed more memory than the heap limit of a worker. The page stopped the task.".to_string();
                let url = self.c.url.clone();
                self.c.script_errors.push(ScriptErrorInfo { message, url, line: None, column: None, stack: None });
                return;
            }
            Some(EngineError::OutOfMemory) => {
                self.events.push(PageEvent::OutOfMemory { url: self.c.url.clone() });
                "A script needed more memory than the heap limit of the page. The page stopped it.".to_string()
            }
            // An error of a module: the engine ran the module, so no code of the page saw the error.
            Some(EngineError::Parse { name, message, pos }) => return self.c.script_error(format!("Uncaught {name}: {message}"), pos, None),
            // The error of a module also rejects the promise of its evaluation: the report of that rejection
            // makes the event for the host. This line of the log names the position.
            Some(EngineError::Thrown { name, message, pos: Some(p), .. }) => {
                format!("uncaught {}: {message} ({}:{}:{})", name.as_deref().unwrap_or("value"), p.file, p.line, p.column)
            }
            Some(e) => e.to_string(),
        };
        self.c.log(LogLevel::Error, text);
    }

    /// The work after each task: the requests, the focus, the scripts that a script put into the document, and the
    /// things that the script asked the page to do.
    pub(crate) fn after_task(&mut self) {
        if !self.c.surface_offers.is_empty() {
            let suspended = self.long_workers();
            self.c.commit_surfaces(&suspended);
        }
        if let Some(worker) = self.worker {
            // The state of the nodes, of the focus, and of the frames belongs to the documents of the page.
            self.dom.document_data_mut().pinned.clear();
            for ScriptErrorInfo { message, url, line, column, .. } in std::mem::take(&mut self.c.script_errors) {
                let out = crate::worker::Out::Error { message: message.clone(), file: url, line: line.unwrap_or(0), column: column.unwrap_or(0) };
                if !self.c.workers.send(worker, out) {
                    self.c.log(LogLevel::Error, message);
                }
            }
            self.flush_requests();
            return;
        }
        // A script can remove a node that the page holds. The page forgets it before the GC can collect it.
        self.forget_removed_nodes();
        self.dom.document_data_mut().pinned.clear();
        self.forget_in_other_frames();
        for ScriptErrorInfo { message, url, line, column, stack } in std::mem::take(&mut self.c.script_errors) {
            self.events.push(PageEvent::ScriptError { message, url, line, column, stack });
        }
        if let Some(origin) = self.c.storage_changed.take() {
            self.events.push(PageEvent::StorageChanged { origin });
        }
        self.frame_work();
    }

    /// Starts the scripts that a script put into the document, and the scripts of `document.write` that do not block the
    /// parser.
    fn start_dynamic_scripts(&mut self) {
        // A script with a `data:` URL runs at once, in a task that ends here again: the outer loop starts the scripts
        // that it adds. A script that adds a script again and again does not stop the page: the rest waits.
        if !std::mem::replace(&mut self.c.starting_scripts, true) {
            for _ in 0..self.c.dynamic_scripts.len() + MAX_ACTIONS {
                let Some(node) = self.c.dynamic_scripts.pop_front() else { break };
                // A script that moved to another document does not run.
                if self.dom.document_of(node) == self.dom.document() {
                    // `prepare_script` marks the script of a script. The other scripts are in the text of `document.write`.
                    let written = js::node::slot(&self.dom, node.value(), js::node::SLOT_STARTED) != Value::TRUE;
                    self.start_script(node, written);
                }
            }
            self.c.starting_scripts = false;
        }
    }

    /// The work for one frame after a task, and in each `pump`: a script of another frame can ask for it.
    pub(crate) fn frame_work(&mut self) {
        self.sync_focus();
        self.flush_requests();
        self.start_dynamic_scripts();
        // A navigation keeps the index of its entry while it dispatches `beforeunload`, `pagehide`, and `unload`.
        // Thus the session history does not change in these events: the page does the changes of the session
        // history after the events, or never if the document goes away. The actions from before the events wait too.
        let unloading = self.nav.unloading;
        if !unloading {
            self.drop_discarded_entries();
        }
        // An event of an action runs a task, and the task can ask for an action. The outer loop does it, so a
        // listener that navigates again and again does not make the stack grow. While the document unloads, the
        // actions of its listeners run in one loop of these events: a navigation has no effect then.
        let level = if unloading { 2 } else { 1 };
        if self.c.acting >= level {
            return;
        }
        let outer = self.c.acting;
        let mut kept = VecDeque::new();
        for _ in 0..MAX_ACTIONS {
            if self.actions_left == 0 {
                break;
            }
            let older = self.c.older_actions;
            let Some(action) = self.c.actions.remove(older) else { break };
            self.actions_left -= 1;
            // An action can give the frame another document, with another `Core`.
            self.c.acting = level;
            match action {
                action @ Action::PushState { .. } if unloading => kept.push_back(action),
                Action::PushState { entry, replace, fragment, reveal } => self.push_state(entry, replace, fragment, reveal),
                Action::TraverseTo(key, announced) => self.traverse_to(key, announced),
                Action::NavSettled { scroll, focus } => self.nav_settled(scroll, focus),
                Action::Stop => self.stop_loading(),
                Action::Open(url, name, entry) => self.open_window(url, &name, entry),
                Action::NavigateFrame { frame, url, replace } => self.navigate_frame(frame, &url, replace),
                Action::Close => self.events.push(PageEvent::CloseRequest),
                Action::Print => self.ask_print(),
                // ==== default action ====
                // The element got a `click` event that no listener canceled: its activation behavior runs.
                Action::Activate(n, user) => {
                    self.nav_user = user;
                    self.activate(n);
                    self.nav_user = false;
                }
                Action::SaveBlob(file) => self.save_blob(*file),
                Action::ShowPicker(n) => self.show_picker(n),
                Action::Send { target, request, .. } => self.plan_navigation(target, *request),
                Action::Navigate { url, replace, hash, start } => {
                    let url = resolve(&self.c.base_url, &url);
                    if hash && crate::navigate::fragment_of(&url).unwrap_or("") == crate::navigate::fragment_of(&self.c.url).unwrap_or("") {
                        continue;
                    }
                    self.navigate_with(NavRequest { start, ..self.nav_request(&url) }, if replace { NavKind::Replace } else { NavKind::New });
                }
                Action::Reload(announced) => self.reload_with(crate::navigate::NavStart { announced, ..Default::default() }),
                Action::EndNavigation => self.stop(),
                Action::Traverse(delta) => self.traverse_by(delta),
                Action::Refresh(content) => {
                    if let Some(refresh) = crate::net::http::parse_refresh(&content) {
                        self.schedule_refresh(&refresh);
                    }
                }
                Action::ReportValidity(node, problem, message) => {
                    // A form-associated custom element can name another element for the focus and the message.
                    let at = problem.and_then(|_| crate::forms::validation_anchor(&self.dom, node)).unwrap_or(node);
                    if let Some(problem) = problem {
                        self.events.push(PageEvent::ValidationFailed { node, problem, message: message.clone() });
                    }
                    self.show_validation(at, message);
                }
            }
        }
        self.c.acting = outer;
        // The copy for the scripts does not keep the states of the entries that went away.
        self.nav.show(&mut self.c.history);
        for action in kept.into_iter().rev() {
            let older = self.c.older_actions;
            self.c.actions.insert(older, action);
        }
    }

    /// Dispatches the events of a document that the page leaves (`beforeunload`, or `pagehide` and `unload`). The
    /// result is true if a listener canceled an event. The actions of the listeners run in the events. The ones
    /// that did not run go away: a listener must not navigate later, when the navigation of the user runs.
    pub(crate) fn unload_events(&mut self, events: &[&str]) -> bool {
        self.nav.unloading = true;
        self.c.ignore_opens = true;
        self.c.older_actions = self.c.actions.len();
        let mut canceled = false;
        for event in events {
            canceled |= self.state_event(&[event]);
        }
        self.nav.unloading = false;
        self.c.ignore_opens = false;
        let mut older = std::mem::take(&mut self.c.older_actions);
        self.c.actions.retain(|a| {
            let keep = older > 0 || matches!(a, Action::PushState { .. });
            older = older.saturating_sub(1);
            keep
        });
        // A document that stays can ask again. Before the `load` event the request waits without an action.
        self.c.print_asked &= self.c.phase != Phase::Complete || self.c.actions.iter().any(|a| matches!(a, Action::Print));
        canceled
    }

    pub(crate) fn forget_removed_nodes(&mut self) {
        let dom: &Dom = &self.dom;
        let gone = |n: &NodeId| !dom.is_connected(*n);
        // A script often makes a link or a file control only to click it: the element is not in the tree.
        let loose = |n: &NodeId| dom.is_html(*n, "a") || crate::navigate::link_href(dom, *n).is_some() || (dom.is_html(*n, "input") && crate::forms::input_type(dom, *n) == "file");
        let (focus, hover, active) = {
            let d = dom.document_data();
            (d.focus.filter(gone), d.hover.filter(gone), d.active.filter(gone))
        };
        let select = self.input.popup.as_ref().map(|p| p.select).filter(gone);
        self.input.forget(&gone);
        if self.c.target.as_ref().is_some_and(gone) {
            self.c.target = None;
        }
        let waiting = self.c.older_actions;
        let (mut at, mut older) = (0, waiting);
        self.c.actions.retain(|a| {
            let keep = match a {
                Action::Activate(n, _) | Action::ShowPicker(n) => !gone(n) || loose(n),
                Action::ReportValidity(n, ..) => !gone(n),
                _ => true,
            };
            older -= usize::from(!keep && at < waiting);
            at += 1;
            keep
        });
        self.c.older_actions = older;
        self.c.animator.forget(&gone);
        self.c.metrics.forget(&gone);
        // The table of the kept intrinsic widths is not a root of the collector.
        let version = dom.document_data().tree_changes;
        if !self.c.widths.is_empty() && self.c.widths.version != version {
            self.c.widths.retain(|n| dom::is_live(dom, n));
            self.c.widths.version = version;
        }
        // The kept box tree is not a root of the collector too.
        if self.c.kept_boxes.is_some() && self.c.boxes_version != version && dom::changes_remove(dom) {
            if let Some(b) = self.c.kept_boxes.as_mut().filter(|b| b.can_update()) {
                b.forget_nodes(|n| dom::is_live(dom, n) && dom.in_document(n));
            } else {
                self.c.drop_boxes();
            }
        }
        self.c.boxes_version = version;
        if let Some(n) = select {
            self.dom.set_state(n, ElementState::PICKER_OPEN, false);
        }
        if focus.is_some() || hover.is_some() || active.is_some() {
            // The focus fixup of the HTML Standard: the document has no focused element. No event fires.
            for (n, state) in [(focus, ElementState::FOCUS), (focus, ElementState::FOCUS_VISIBLE), (hover, ElementState::HOVER), (active, ElementState::ACTIVE)] {
                if let Some(n) = n {
                    self.dom.set_state(n, state, false);
                }
            }
            let d = self.dom.document_data_mut();
            if focus.is_some() {
                d.focus = None;
            }
            if hover.is_some() {
                d.hover = None;
            }
            if active.is_some() {
                d.active = None;
            }
        }
    }

    /// How the request for a resource of the document uses the HTTP cache.
    pub(crate) fn resource_cache_use(&self) -> CacheUse {
        let mode = if self.c.revalidate { CacheMode::Revalidate } else { CacheMode::Default };
        self.c.cache_use(mode, crate::frames::foreign_core(&self.dom, &self.c))
    }

    /// Gives the page an HTTP cache, or takes it away (`None`). A page without a cache sends each request to
    /// the Network interface. The host can give one cache to more than one page.
    pub fn set_http_cache(&mut self, cache: Option<HttpCache>) {
        self.c.hosts.network.set_cache(cache);
    }

    /// Gives the network the requests that the document asked for.
    pub(crate) fn flush_requests(&mut self) {
        // The files of modules that the engine asked for in the last task.
        self.c.enter_modules();
        let wanted = std::mem::take(&mut self.c.module_files.borrow_mut().scope().wanted);
        for (url, nonce) in wanted {
            // The policy permitted the script that imports the module, so the parser did not insert the request.
            self.c.request_with(&url, Pending::Module(url.clone()), LoadOptions { nonce, ..Default::default() });
        }
        for (id, url, kind) in std::mem::take(&mut self.c.outbox) {
            if self.c.loads.contains_key(&id) {
                let (cors, policy, module) = self.c.loads.get(&id).map_or((None, None, false), |load| (load.cors, load.policy, self.c.is_module(load)));
                if let Some(t) = self.c.loads.get_mut(&id).filter(|_| module).and_then(|load| load.timing.as_mut()) {
                    t.module();
                }
                let mut request = self.subresource_request(&url, kind, cors, policy, module, Default::default());
                if let Some(load) = self.c.loads.get(&id) {
                    crate::media::range_headers(&load.what, &mut request);
                }
                let how = self.resource_cache_use();
                self.c.hosts.network.start(id, request, how);
            }
        }
    }

    /// Runs a script of the host as one task. The result is the completion value as text, or the error.
    pub fn eval(&mut self, source: &str) -> Result<String, String> {
        let source = source.to_string();
        let r = self.task(move |vm| {
            Ok(match vm.eval_source(&source, false) {
                Ok(v) => Ok(vm.to_rust_string(v).unwrap_or_else(|_| "<value>".to_string())),
                Err(e) if vm.fatal.is_some() => return Err(e),
                Err(e) => {
                    let (name, message) = vm.error_info(e);
                    Err(format!("{}: {message}", name.unwrap_or_else(|| "uncaught".to_string())))
                }
            })
        });
        r.unwrap_or_else(|| Err("the task stopped".to_string()))
    }

    /// Collects the heap now. A host does not need this function. The tests of the GC use it.
    pub fn gc(&mut self) -> usize {
        self.pin_held_nodes();
        self.dom.engine().gc()
    }

    /// Dispatches a DOM event at a node of the document. Returns true if no listener canceled the event.
    ///
    /// All events of the page go through this function. The default action of the event belongs to the caller:
    /// it runs the default action when the result is true. The activation behavior of a `click` is an exception:
    /// the page runs it after the event (see `after_task`).
    pub fn dispatch_event(&mut self, target: NodeId, event: DomEvent) -> bool {
        self.dispatch_at(Some(target), event)
    }

    /// Dispatches a DOM event at the window.
    pub fn dispatch_window_event(&mut self, event: DomEvent) -> bool {
        self.dispatch_at(None, event)
    }

    /// A script called `window.print()` (HTML Standard, "printing steps"). Before the `load` event the request waits.
    /// One action of the user permits one request, so a page cannot open the print window again and again.
    fn ask_print(&mut self) {
        if self.c.phase != Phase::Complete || !std::mem::take(&mut self.c.print_asked) || self.nav.unloading || self.c.sandbox.modals || self.print_spent {
            return;
        }
        self.print_spent = true;
        self.events.push(PageEvent::PrintRequested { origin: self.c.origin_text() });
    }

    /// The host starts to print the page, because of `PageEvent::PrintRequested` or for its own command. Each
    /// document gets the event `beforeprint`. Call `pump` before you read the display list: a script can change
    /// the document for the paper.
    pub fn begin_print(&mut self) {
        if !std::mem::replace(&mut self.printing, true) {
            self.print_event("beforeprint");
        }
    }

    /// The print ended, or the user canceled it. Each document gets the event `afterprint`.
    pub fn end_print(&mut self) {
        if std::mem::take(&mut self.printing) {
            self.print_event("afterprint");
        }
    }

    fn print_event(&mut self, kind: &'static str) {
        for id in self.frame_ids() {
            self.in_frame(id, |page| page.dispatch_window_event(DomEvent::new(kind, false, false)));
        }
    }

    fn dispatch_at(&mut self, target: Option<NodeId>, event: DomEvent) -> bool {
        // No script ran in the first empty document without bindings, so no listener can get the event.
        if self.bare {
            return true;
        }
        // The caller reads the target after the event. A listener can remove the target, and the actions of the listener
        // run before this function returns.
        self.holding(target.as_slice(), |page| {
            page.task(move |vm| {
                let target = target.map_or(Value::obj(vm.realm.global), NodeId::value);
                let init = event.init(vm);
                js::events::fire_with(vm, target, event.interface, &event.kind, init, true)
            })
            .unwrap_or(true)
        })
    }

    /// Dispatches a `click` event at an element, as a key or a label does. The activation behavior runs after it.
    pub(crate) fn click_element(&mut self, node: NodeId) {
        self.dispatch_event(node, DomEvent::pointer("PointerEvent", "click", 0.0, 0.0, PointerButton::Primary, false));
    }

    /// Dispatches the `input` event and the `change` event of a control that the user changed in one step.
    pub(crate) fn fire_input_change(&mut self, node: NodeId) {
        // A listener of `input` can remove the control, and a file control can be out of the tree.
        self.hold(&[node]);
        let loose = !self.dom.is_connected(node);
        self.dispatch_event(node, DomEvent::new("input", true, false));
        if loose || self.dom.is_connected(node) {
            self.dom.set_state(node, ElementState::USER_VALIDITY, true);
            self.dispatch_event(node, DomEvent::new("change", true, false));
        }
    }

    // ---- Loading ----

    /// Starts the request for a document. The page changes when the response is complete.
    /// The page keeps its document and its other requests until then.
    pub fn navigate(&mut self, url: &str) {
        // The user of the host asked.
        self.downloads = 0;
        self.print_spent = false;
        let start = crate::navigate::NavStart { outside: true, user: true, ..Default::default() };
        self.start_navigation(NavRequest { start, ..NavRequest::get(url) });
    }

    /// Parses a document now. The parser stops at a script that must load. The style sheets, the images, and the
    /// scripts load in `pump`. The document becomes a new entry of the session history.
    pub fn load_html(&mut self, html: &str, base_url: &str) {
        self.c.next_csp = None;
        self.commit(html, base_url, NavKind::New, 200);
    }

    /// True if the page must keep a navigation for later (see `Page::busy`). Then the page keeps it.
    pub(crate) fn defer_navigation(&mut self, request: &NavRequest, kind: NavKind) -> bool {
        if self.busy == 0 {
            return false;
        }
        // The document around the frame asked (`Page::load_frame`), or the document of the frame.
        let (asker, own) = match (self.about_asker.clone(), self.nav_initiator.clone()) {
            (Some(Creator { origin, origin_url, csp }), Some(i)) => (Asker { doc: 0, origin, origin_url, url: i.url, policy: i.policy, csp, no_downloads: i.no_downloads, active: i.active }, false),
            _ => (self.asker(), true),
        };
        let mut request = request.clone();
        // The navigation of another document does not say its element (`navigateEvent.sourceElement`).
        request.start.source = None;
        self.later.push(Later { frame: self.frame, request, kind, asker, own, planned: false });
        true
    }

    /// The identity of the current document as the document that asks for a navigation.
    pub(crate) fn asker(&self) -> Asker {
        // The base URL of a document is not its identity: a `base` element sets it to each URL.
        let url = if self.c.url.starts_with("about:") { self.c.origin_url().to_string() } else { self.c.url.clone() };
        let policy = self.nav_policy.unwrap_or_else(|| self.c.policy(&self.dom));
        Asker { doc: self.c.doc_id, origin: self.c.origin.clone(), origin_url: self.c.origin_url().to_string(), url, policy, csp: self.c.csp.clone(), no_downloads: self.c.sandbox.downloads, active: self.user_active() }
    }

    /// Keeps the navigation of a form submission until the end of the task. `frame` is the target, `None` for the current
    /// frame. A newer navigation of the frame, a newer submission, and `window.stop()` take it away.
    fn plan_navigation(&mut self, frame: Option<u32>, request: NavRequest) {
        match frame.filter(|id| *id != self.frame) {
            Some(id) => {
                let before = self.later.len();
                self.navigate_other(id, request, NavKind::New);
                if self.later.len() > before {
                    self.later[before].planned = true;
                }
            }
            None if self.nav.unloading => {}
            None => {
                self.drop_planned(self.frame);
                self.later.push(Later { frame: self.frame, request, kind: NavKind::New, asker: self.asker(), own: true, planned: true });
            }
        }
    }

    /// Forgets the form submission that waits for a frame.
    pub(crate) fn drop_planned(&mut self, frame: u32) {
        self.later.retain(|l| l.frame != frame || !l.planned);
    }

    /// Starts the submission that waits for the current frame, if it sends a request: it does not change the document now.
    fn send_planned(&mut self) {
        let frame = self.frame;
        let sends = |l: &Later| l.frame == frame && l.planned && l.own && Url::parse(&l.request.url, None).is_ok_and(|u| matches!(u.scheme(), "http" | "https"));
        if let Some(at) = self.later.iter().position(sends) {
            let Later { request, kind, asker, .. } = self.later.remove(at);
            if asker.doc == self.c.doc_id {
                self.nav_initiator = Some(asker.initiator());
                self.navigate_with(request, kind);
                self.nav_initiator = None;
            }
        }
    }

    pub(crate) fn run_later(&mut self) {
        if self.busy == 0 && self.frame_stack.is_empty() && self.worker.is_none() {
            if self.later.iter().any(|l| l.planned) {
                // The script can have removed the target frame, or navigated it through its element or its window.
                self.sync_all_frames();
                self.each_frame(false, |page| page.frame_work());
            }
            // A form submission is a task of its own, after the navigations that the script started.
            self.later.sort_by_key(|l| l.planned);
            for Later { frame, mut request, kind, asker, own, .. } in std::mem::take(&mut self.later) {
                // The frame can have a new document since the request: an earlier navigation of this list, or a
                // navigation that ended in the same `pump`. A document that went away navigates nothing.
                if own && self.shown_document(frame).map(|d| d.0) != Some(asker.doc) {
                    self.c.log(LogLevel::Warn, format!("The page did not navigate to {}: the document that asked went away.", request.url));
                    continue;
                }
                // The script of a `javascript:` URL runs only in a document of the origin that asked.
                if Url::parse(&request.url, None).is_ok_and(|u| u.scheme() == "javascript") && !self.shown_document(frame).is_some_and(|d| d.1.same(&asker.origin)) {
                    self.c.log(LogLevel::Warn, "The page does not run a javascript: URL in a document of another origin.".to_string());
                    continue;
                }
                request.start.outside |= !self.shown_document(frame).is_some_and(|d| d.1.same(&asker.origin));
                // The document of an `about:` URL gets the origin of the document that asked.
                self.about_asker = Some(asker.creator());
                // The request has the `Referer`, the `Origin`, and the `SameSite` context of the document that asked.
                self.nav_initiator = Some(asker.initiator());
                self.in_frame(frame, move |page| page.navigate_with(request, kind));
                self.about_asker = None;
                self.nav_initiator = None;
            }
        }
    }

    /// Runs the script of a `javascript:` URL in the document.
    pub(crate) fn run_javascript_url(&mut self, url: &str) {
        if self.c.sandbox.scripts {
            return;
        }
        if !self.inline_permitted(crate::csp::Inline::Navigation, url, None) {
            return;
        }
        let code = url.get("javascript:".len()..).unwrap_or("");
        let code = crate::net::url::percent_decode_to_string(code);
        let Some(code) = self.task(move |vm| js::trusted::url_script(vm, code)).flatten() else { return };
        if let Err(message) = self.eval(&code) {
            self.c.log(LogLevel::Error, format!("Uncaught {message}"));
        }
    }

    /// Replaces the document of the page. `crate::navigate` calls this function and then changes the session history.
    /// The old document goes away with its engine: its timers, its listeners, and its global object.
    pub(crate) fn install_document(&mut self, html: &str, base_url: &str) {
        if self.frame != 0 {
            return self.install_frame_document(html, base_url);
        }
        debug_assert!(self.frame_stack.is_empty(), "the document of the page changes while the page is not in a frame");
        // The workers go away with their documents.
        self.drop_workers();
        // The frames go away with the engine. Their requests end here; a `keepalive` request goes on.
        let frames = &dom::state(&self.dom).frames;
        let loads: Vec<RequestId> = frames.values().flat_map(|e| e.core.loads.keys().copied().collect::<Vec<_>>()).collect();
        for id in loads {
            self.c.hosts.network.cancel(id);
        }
        let fetches: Vec<(RequestId, js::net::FetchLoad)> = dom::state_mut(&mut self.dom).frames.values_mut().flat_map(|e| std::mem::take(&mut e.core.fetches)).collect();
        for (id, load) in fetches {
            self.c.end_fetch(id, load.keepalive, load.fetch);
        }
        self.sides.clear();
        self.frame_loaded.clear();
        self.frame_blocked.clear();
        self.forget_fullscreen();
        self.printing = false;
        self.repaint.clear();
        self.frame_lists.clear();
        self.later.clear();
        if let Some(d) = &mut self.dnd {
            d.forget_nodes();
        }
        self.file_requests.iter_mut().for_each(|r| r.old_heap = true);
        let core = &mut *self.c;
        // The documents with an opaque origin go away, and their storage areas with them.
        core.storage.drop_opaque();
        core.session_storage.drop_opaque();
        core.frames.clear();
        core.stale_images.clear();
        core.frames_version = None;
        // A document of another origin does not read the name that the old document gave (HTML, 7.4.6.1).
        if !DocOrigin::of_url(&core.top_url, 0).same(&DocOrigin::of_url(base_url, 1)) {
            core.window_name = Default::default();
        }
        core.top_url = base_url.to_string();
        core.messages.clear();
        core.channels.clear();
        core.clear_databases();
        core.locks.clear();
        core.close_sockets(None);
        core.close_media(None);
        let old = core.home();
        core.cookie_watchers.retain(|w| !w.is_for(old));
        core.doc_id = core.new_doc_id();
        core.random_seed = None;
        core.origin = DocOrigin::of_url(base_url, core.doc_id);
        core.origin_source = None;
        core.third_party = false;
        core.revalidate = std::mem::take(&mut self.nav.reload_commit);
        // The `sandbox` directive of a policy works as the attribute of an `iframe` element does.
        let mut csp = core.next_csp.take().unwrap_or_default();
        core.sandbox = csp.sandbox(Sandbox::default());
        if core.sandbox.origin {
            core.origin = DocOrigin::Opaque(core.doc_id);
            core.origin_source = Some("about:blank".to_string());
        }
        csp.set_own(&core.origin, base_url);
        core.csp = Rc::new(csp);
        core.base_checked = None;
        core.violations.clear();
        core.activated = f64::NEG_INFINITY;
        core.navigation_spent = f64::NEG_INFINITY;
        core.clipboard_writes = 0;
        core.print_asked = false;
        core.ignore_writes = 0;
        core.report_load = false;
        core.reload_url = None;
        core.realm = 0;
        core.cancel_loads();
        core.cancel_fetches();
        core.url = base_url.to_string();
        core.base_url = base_url.to_string();
        core.title.clear();
        core.slots.clear();
        core.free_slots.clear();
        core.doc_sheets.clear();
        core.sheet_sets = SheetSets::default();
        // The new document has a new heap: no table can keep a node of the old one.
        core.scope_rules = Default::default();
        core.containers = Default::default();
        core.hidden_styles = Default::default();
        core.anchors = Default::default();
        core.new_anchors = None;
        core.scroll_areas.clear();
        core.text_ranges.clear();
        core.constructing.clear();
        core.submitting.clear();
        core.clicking.clear();
        core.copied_link.take();
        core.pictures.clear();
        core.svgs.borrow_mut().clear();
        core.image_urls = ImageUrls::default();
        core.image_owner = None;
        core.tainted_images.clear();
        core.shape_rows.clear();
        core.metrics = Default::default();
        // The fonts of the old document leave the host.
        core.fonts = Default::default();
        core.hosts.text.get_mut().set_faces(core.fonts.loaded());
        core.scroll = Point::default();
        core.pinch = Default::default();
        core.fit_viewport(true);
        core.viewport_changed = false;
        core.drop_layout();
        core.clear_kept();
        core.layout_refused = false;
        core.list_refused = false;
        core.sheets_out = false;
        core.sheets_cut = false;
        core.seen_tree = None;
        core.find = None;
        self.find = None;
        self.icons.forget();
        core.control_items.clear();
        core.animator = Default::default();
        core.timers.clear();
        core.frame_requested = false;
        let spare = core.parser.take().map(DocumentParser::into_spare).or_else(|| core.spares.pop());
        core.actions.clear();
        core.dynamic_scripts.clear();
        core.observing = false;
        core.image_waiters.clear();
        core.lazy = Default::default();
        core.resource_events.clear();
        core.resource_dispatch.clear();
        core.scrolled = Default::default();
        core.scroll_ends = Default::default();
        core.motion = Default::default();
        core.media_device = None;
        core.media_delays = 0;
        core.sheet_done.clear();
        core.image_done.clear();
        core.visual = None;
        core.time_origin = core.time.now_ms();
        self.c.scripts.clear();
        self.c.deferred.clear();
        self.c.in_order.clear();
        self.c.waiting = None;
        self.c.module_wait = None;
        // The state of the interaction has nodes of the old document.
        self.input.reset();
        self.c.target = None;

        let engine = new_engine(&mut self.c, &mut self.engine_setup, self.step_budget, self.heap_limit);
        self.dom = Doc(Some(engine));
        // The kept results have nodes of the old engine, and the versions of the new engine start again.
        self.c.boxes_memo.take();
        self.c.controls.take();
        self.c.frame_elements.take();
        self.bare = false;
        self.dom.document_data_mut().csp = self.c.csp.clone();
        let mut parser = DocumentParser::new(&self.dom, spare.unwrap_or_else(|| Box::new(Vm::new())));
        parser.push(html);
        self.c.parser = Some(parser);
        self.c.phase = Phase::Parsing;
        self.advance();
        // The title and the style sheets of the part of the document that is parsed.
        self.c.update_layout(&mut self.dom);
        self.c.style_dirty = true;
        self.flush_requests();
    }

    /// The kind of a script element: `Some(true)` for a module, `Some(false)` for a classic script, and `None` for
    /// an element that the page does not run.
    fn script_kind(&self, node: NodeId) -> Option<bool> {
        let dom: &Dom = &self.dom;
        let ty = dom.attr(node, "type").map(|t| t.trim_ascii().to_ascii_lowercase());
        match ty.as_deref() {
            Some("module") => Some(true),
            None | Some("") => (!dom.has_attr(node, "nomodule")).then_some(false),
            Some(t) if crate::net::mime::is_javascript_mime_type_essence_match(t) => (!dom.has_attr(node, "nomodule")).then_some(false),
            Some(_) => None,
        }
    }

    /// Adds the `imports` and the `scopes` of a `<script type="importmap">` element to the import maps of the
    /// document. `integrity` of a map is not implemented: the console log gets a warning for it.
    fn add_import_map(&mut self, node: NodeId) {
        let is_map = self.dom.attr(node, "type").is_some_and(|t| t.trim_ascii().eq_ignore_ascii_case("importmap"));
        if !is_map || !self.dom.is_connected(node) || js::node::slot(&self.dom, node.value(), js::node::SLOT_STARTED) == Value::TRUE {
            return;
        }
        js::node::set_slot(&mut self.dom, node.value(), js::node::SLOT_STARTED, Value::TRUE);
        if self.dom.has_attr(node, "src") {
            self.c.log(LogLevel::Warn, "not implemented: an import map with a `src` attribute".to_string());
            return;
        }
        let text = self.dom.text_content(node);
        self.c.refresh_base(&self.dom);
        let base = self.c.base_url.clone();
        // The engine parses the JSON text. The result is one text with three lines for each entry: the URL of
        // its scope (empty for `imports`), the specifier, and its URL (empty for an entry that blocks the specifier).
        let lines = self.task(move |vm| {
            let (text, base) = (vm.str(&text), vm.str(&base));
            let out = js::hook(vm, "importMap", &[text, base])?;
            vm.to_rust_string(out)
        });
        let Some(lines) = lines else { return };
        let mut lines = lines.lines();
        let mut all = self.c.module_files.borrow_mut();
        all.current = self.c.doc_id;
        let files = all.scope();
        while let (Some(scope), Some(from), Some(to)) = (lines.next(), lines.next(), lines.next()) {
            let map = if scope.is_empty() {
                &mut files.imports
            } else {
                let at = match files.scopes.binary_search_by(|(s, _)| scope.cmp(s)) {
                    Ok(at) => at,
                    Err(at) => {
                        files.scopes.insert(at, (scope.to_string(), Vec::new()));
                        at
                    }
                };
                &mut files.scopes[at].1
            };
            add_specifier(map, from, (!to.is_empty()).then_some(to));
        }
    }

    /// Starts a script element: it runs now, or the page asks for its file. `parser` says that the HTML parser made
    /// the element. Returns the index of a script that the parser must wait for.
    fn start_script(&mut self, node: NodeId, parser: bool) -> Option<usize> {
        // `prepare_script` marked a script that a script put into the document.
        let started = parser && js::node::slot(&self.dom, node.value(), js::node::SLOT_STARTED) == Value::TRUE;
        if started || self.dom.kind(node) != NodeKind::Element {
            return None;
        }
        // The `sandbox` attribute of the frame forbids the scripts of the document.
        if self.c.sandbox.scripts {
            return None;
        }
        let Some(module) = self.script_kind(node) else {
            self.add_import_map(node);
            return None;
        };
        // A script in the content of a `template` element is not in the document: it does not run.
        if parser && !self.dom.is_connected(node) {
            return None;
        }
        js::node::set_slot(&mut self.dom, node.value(), js::node::SLOT_STARTED, Value::TRUE);
        let dom: &Dom = &self.dom;
        let src = dom.attr(node, "src").map(str::to_string);
        let (defer, is_async) = (dom.has_attr(node, "defer"), dom.has_attr(node, "async"));
        let mode = match (&src, parser) {
            (Some(_), true) if is_async => ScriptMode::Async,
            (Some(_), true) if defer || module => ScriptMode::Defer,
            (Some(_), true) => ScriptMode::Blocking,
            (Some(_), false) if is_async || dom.force_async(node) => ScriptMode::Async,
            (Some(_), false) => ScriptMode::InOrder,
            (None, true) if module => ScriptMode::Defer,
            (None, _) => ScriptMode::Blocking,
        };
        let run = self.dom.take_script_run(node);
        // A script put the element into the document with a `src` attribute, which went away: nothing checked its text.
        if src.is_none() && run.is_none() && !parser && js::trusted::active(&self.dom, node) {
            return None;
        }
        let text = if src.is_none() { run.unwrap_or_else(|| self.dom.text_content(node)) } else { String::new() };
        if src.is_none() && !self.c.csp.is_empty() && !self.inline_permitted(crate::csp::Inline::Script, &text, Some(node)) {
            return None;
        }
        let index = self.c.scripts.len();
        match src {
            None => {
                let url = self.c.url.clone();
                let line = self.dom.source_line(node).saturating_sub(1);
                self.c.scripts.push(Script { node, module, mode, url, line, state: ScriptState::Ready(text) });
            }
            Some(src) => {
                self.c.refresh_base(&self.dom);
                let url = resolve(&self.c.base_url, &src);
                let cors = cors_mode(&self.dom, node);
                let integrity = self.dom.attr(node, "integrity").unwrap_or("").to_string();
                let nonce = crate::policy::element_nonce(&self.dom, node);
                let options = LoadOptions { cors, integrity, policy: element_policy(&self.dom, node), nonce, parser_inserted: parser, blocking: parser && !module && mode == ScriptMode::Blocking, ..Default::default() };
                let integrity = options.integrity.clone();
                let state = match data_url(&url) {
                    Some(_) if !self.c.admit_data(crate::csp::Kind::Script, &url, &options) => ScriptState::Failed,
                    Some(bytes) if !crate::net::integrity::matches(&integrity, &bytes) => {
                        self.c.log(LogLevel::Error, format!("The bytes of a script do not have a digest of the integrity metadata '{integrity}'."));
                        ScriptState::Failed
                    }
                    Some(bytes) => ScriptState::Ready(String::from_utf8_lossy(&bytes).into_owned()),
                    None if src.is_empty() => ScriptState::Failed,
                    None => {
                        self.c.request_with(&url, Pending::Script(index), options);
                        ScriptState::Loading
                    }
                };
                self.c.scripts.push(Script { node, module, mode, url, line: 0, state });
                // The request starts after the page knows the script: a module has a request in CORS mode.
                self.flush_requests();
            }
        }
        match mode {
            ScriptMode::Blocking if parser => Some(index),
            ScriptMode::Blocking => {
                self.run_script(index, false);
                None
            }
            ScriptMode::Defer => {
                self.c.deferred.push_back(index);
                None
            }
            ScriptMode::InOrder => {
                self.c.in_order.push_back(index);
                self.run_in_order();
                None
            }
            ScriptMode::Async => {
                if !matches!(self.c.scripts[index].state, ScriptState::Loading) {
                    self.run_script(index, false);
                }
                None
            }
        }
    }

    /// Upgrades the custom elements that the parser made. The parser does not run a script, so the page does this
    /// before each script and at the end of the parse.
    fn upgrade_custom_elements(&mut self) {
        if js::js(&self.dom).custom {
            self.task(|vm| js::hook(vm, "upgradeDocument", &[]).map(|_| ()));
        }
    }

    /// The modules that a script imports have the nonce of the script.
    fn note_nonce(&mut self, node: NodeId, url: &str) {
        let nonce = crate::policy::element_nonce(&self.dom, node);
        if !self.c.csp.is_empty() && !nonce.is_empty() {
            self.c.enter_modules();
            self.c.module_files.borrow_mut().scope().nonces.insert(url.to_string(), nonce);
        }
    }

    /// Runs the scripts at the start of the list `in_order` whose files are there.
    fn run_in_order(&mut self) {
        // A script of the list can add a script to it: the outer loop runs that script.
        if std::mem::replace(&mut self.c.running_in_order, true) {
            return;
        }
        while let Some(index) = self.c.in_order.front().copied().filter(|i| !matches!(self.c.scripts[*i].state, ScriptState::Loading)) {
            self.c.in_order.pop_front();
            self.run_script(index, false);
        }
        self.c.running_in_order = false;
    }

    /// Runs a script whose text is ready. A script that did not load gets an `error` event.
    fn run_script(&mut self, index: usize, parser: bool) {
        // A script can remove its element: the element still gets the `load` event.
        let node = self.c.scripts[index].node;
        self.holding(&[node], |page| page.run_held_script(index, parser));
    }

    fn run_held_script(&mut self, index: usize, parser: bool) {
        let script = &mut self.c.scripts[index];
        // The list keeps a script that ran. A `data:` URL can be long.
        let (node, module, url, line) = (script.node, script.module, std::mem::take(&mut script.url), script.line);
        let state = std::mem::replace(&mut script.state, ScriptState::Done);
        // A script that moved to another document while it waited does not run.
        if self.dom.document_of(node) != self.dom.document() {
            return;
        }
        let external = self.dom.has_attr(node, "src");
        let text = match state {
            ScriptState::Ready(text) => text,
            ScriptState::Failed => {
                self.c.log(LogLevel::Error, format!("The script {url} did not load."));
                self.dispatch_event(node, DomEvent::new("error", false, false));
                return;
            }
            ScriptState::Loading | ScriptState::Done => return,
        };
        self.upgrade_custom_elements();
        // The script can read the URL of a link: a `base` element can be in the part of the document that is new.
        self.c.refresh_base(&self.dom);
        self.dom.engine().set_script_origin(&url, line, 0);
        self.dom.document_data_mut().current_script = if module { None } else { Some(node) };
        // `document.write` of a script of the parser adds text at the place where the parser reads next.
        if let Some(p) = self.c.parser.as_mut().filter(|_| parser) {
            p.enter_script();
        }
        // Such a script cannot replace the document with `document.write`, except if it calls `document.open`.
        let late = external || module;
        self.c.ignore_writes += late as u32;
        if module {
            // The engine loads the graph of the module through the module loader of the page. The link and the
            // evaluation run in a job: in this task if the page has each file, or after the last file came.
            let deferred = self.c.scripts[index].mode == ScriptMode::Defer;
            // The URL of an inline module is the base URL of the document: its imports and `import.meta.url` use it.
            // The engine has one name for a module, thus the position of an error also has this URL.
            let url = if external {
                url
            } else {
                self.c.base_url.clone()
            };
            self.note_nonce(node, &url);
            let record = self.task(move |vm| match vm.start_module(&text, &url, line, 0) {
                Ok(start) => {
                    let on_rejected = vm.make_native_closure("", 1, module_failed, Vec::new());
                    vm.promise_then(start.promise, Value::UNDEFINED, on_rejected);
                    Ok(Some(start.record))
                }
                Err(e) => {
                    js::events::report(vm, e)?;
                    Ok(None)
                }
            });
            if deferred {
                self.c.module_wait = record.flatten();
            }
        } else {
            self.note_nonce(node, &url);
            self.task(move |vm| {
                if let Err(e) = vm.eval_script_at(&text, &url, line, 0) {
                    js::events::report(vm, e)?;
                }
                Ok(())
            });
        }
        self.c.ignore_writes = self.c.ignore_writes.saturating_sub(late as u32);
        self.dom.document_data_mut().current_script = None;
        if let Some(p) = self.c.parser.as_mut().filter(|_| parser) {
            p.leave_script();
            p.end_open();
            // The text of `document.write` had a script that must load: the parser waits for it.
            if let Some(written) = p.take_blocked() {
                self.c.waiting = self.start_script(written, true);
            }
        }
        if external && self.dom.document_of(node) == self.dom.document() {
            self.dispatch_event(node, DomEvent::new("load", false, false));
        }
    }

    fn sheets_block_scripts(&mut self) -> bool {
        let blocked = self.c.sheets_block_scripts(&mut self.dom);
        self.flush_requests();
        blocked
    }

    /// Continues the load of the document as far as it can go without a network event.
    pub(crate) fn advance(&mut self) {
        loop {
            if let Some(i) = self.c.waiting {
                if matches!(self.c.scripts[i].state, ScriptState::Loading) || self.sheets_block_scripts() {
                    return;
                }
                self.c.waiting = None;
                self.run_script(i, true);
                // The script can leave a script of `document.write` that the parser must wait for.
                continue;
            }
            match self.c.phase {
                Phase::Parsing => {
                    let Some(mut parser) = self.c.parser.take() else {
                        self.c.phase = Phase::Complete;
                        continue;
                    };
                    // A script with a file in the text of `document.write` blocks the parser of `document.open`.
                    if let Some(written) = parser.take_blocked() {
                        self.c.parser = Some(parser);
                        self.c.waiting = self.start_script(written, true);
                        continue;
                    }
                    parser.observe(js::js(&self.dom).observing);
                    let step = parser.step(&mut self.dom);
                    let changes = parser.take_changes();
                    if !changes.is_empty() {
                        self.c.parser = Some(parser);
                        // The observers run before the script, and they can open the document again.
                        let opens = self.c.opens;
                        self.task(|vm| js::node::parser_records(vm, changes));
                        match self.c.parser.take() {
                            Some(p) if self.c.opens == opens => parser = p,
                            p => {
                                self.c.parser = p;
                                continue;
                            }
                        }
                    }
                    match step {
                        ParseStep::Input if parser.is_open() => {
                            self.c.parser = Some(parser);
                            return;
                        }
                        ParseStep::Script(node) => {
                            self.c.parser = Some(parser);
                            self.c.waiting = self.start_script(node, true);
                        }
                        ParseStep::Input => {
                            parser.end(&mut self.dom);
                            let spare = parser.into_spare();
                            self.c.keep_spare(spare);
                            self.upgrade_custom_elements();
                            self.dom.document_data_mut().ready_state = ReadyState::Interactive;
                            self.c.phase = Phase::Deferred;
                            let document = self.dom.document();
                            self.dispatch_event(document, DomEvent::new("readystatechange", false, false));
                        }
                    }
                }
                // The deferred scripts run in the order of the document. A module script runs after the page
                // has each file of its graph.
                Phase::Deferred if self.c.module_wait.is_some_and(|record| self.dom.engine().vm().module_is_loading(record)) => return,
                // `document.write` gave the document scripts with `defer`, and the page did not start them.
                Phase::Deferred if !self.c.dynamic_scripts.is_empty() && !self.c.starting_scripts => {
                    self.start_dynamic_scripts();
                    if !self.c.dynamic_scripts.is_empty() {
                        return;
                    }
                }
                Phase::Deferred => match self.c.deferred.front().copied() {
                    Some(i) if matches!(self.c.scripts[i].state, ScriptState::Loading) || self.sheets_block_scripts() => return,
                    Some(i) => {
                        self.c.deferred.pop_front();
                        self.run_script(i, false);
                    }
                    None => {
                        self.c.phase = Phase::Settling;
                        // The parser holds no nodes any more.
                        self.dom.document_data_mut().parser_nodes.clear();
                        let document = self.dom.document();
                        self.dispatch_event(document, DomEvent::new("DOMContentLoaded", true, false));
                    }
                },
                Phase::Settling => {
                    // The style can name more resources (a background image): compute it before the test.
                    self.c.update_layout(&mut self.dom);
                    self.flush_requests();
                    self.media_select();
                    // The elements get their `load` events before the window gets its event.
                    // The `iframe` elements of the document get their frames: the `load` event waits for them.
                    self.sync_frames();
                    self.resource_events();
                    if !self.c.loads_done() || self.child_frames_load() {
                        return;
                    }
                    self.c.phase = Phase::Complete;
                    // `document.fonts` can be ready now.
                    self.c.fonts_changed = true;
                    self.dom.document_data_mut().ready_state = ReadyState::Complete;
                    let document = self.dom.document();
                    let opens = self.c.opens;
                    self.dispatch_event(document, DomEvent::new("readystatechange", false, false));
                    if self.c.opens == opens {
                        self.dispatch_window_event(DomEvent::new("load", false, false));
                    }
                    // A listener opened the document again: the new text has its own events.
                    if self.c.opens != opens {
                        continue;
                    }
                    self.dispatch_window_event(DomEvent::new("pageshow", false, false));
                    self.ask_print();
                    if self.frame != 0 && !std::mem::replace(&mut self.c.load_reported, true) {
                        // The `iframe` element of this frame gets its `load` event.
                        self.frame_loaded.push(self.frame);
                    }
                }
                Phase::Complete => {
                    if std::mem::take(&mut self.c.report_load) {
                        self.frame_loaded.push(self.frame);
                    }
                    return;
                }
            }
        }
    }

    fn finish(&mut self, load: Load, ok: bool) {
        let ok = ok && self.c.integrity_ok(&load);
        match load.what {
            // `crate::navigate` handles the events of a document request.
            Pending::Document => {}
            Pending::Script(index) => {
                let encoding = self.c.encoding;
                let Some(script) = self.c.scripts.get_mut(index) else { return };
                script.url = load.url;
                script.state = if ok { ScriptState::Ready(crate::navigate::decode_subresource(&load.data, encoding)) } else { ScriptState::Failed };
                match script.mode {
                    ScriptMode::Async => self.run_script(index, false),
                    ScriptMode::InOrder => self.run_in_order(),
                    ScriptMode::Blocking | ScriptMode::Defer => {}
                }
            }
            Pending::Module(asked) => {
                let final_url = ok.then(|| load.url.clone());
                let result = if ok { Ok((load.url, load.data)) } else { Err("the file did not load".to_string()) };
                {
                    let mut all = self.c.module_files.borrow_mut();
                    all.current = self.c.doc_id;
                    let files = all.scope();
                    if let Some(url) = final_url.filter(|_| !load.nonce.is_empty()) {
                        files.nonces.insert(url, load.nonce);
                    }
                    files.files.insert(asked, result);
                }
                // The engine asks again for each module that waits. It links and evaluates a graph that is complete.
                self.continue_modules();
                // The frames have one module map: a module of another frame can wait for the same file.
                self.modules_came = !self.c.frames.is_empty();
            }
            Pending::Icon(size) => {
                let ok = ok && !(400..600).contains(&load.status);
                self.icon_done(&load.url, size, ok.then_some(&load.data[..]));
            }
            Pending::Media { player, .. } => self.media_load_ended(player, ok),
            Pending::Track(number) => {
                // A host can follow a redirect itself: the request had the mode `same-origin`, so the file of another
                // origin needs CORS.
                let foreign = load.foreign && load.cors.is_none();
                if foreign {
                    self.c.log(LogLevel::Error, format!("The page did not load {}: a text track of another origin needs the `crossorigin` attribute of the media element.", load.url));
                }
                self.track_loaded(number, (ok && !foreign).then_some(&load.data[..]))
            }
            Pending::Sheet { .. } | Pending::Image | Pending::Font(_) => self.c.finish(load, ok),
        }
    }

    /// Evaluates the modules whose files are there now.
    fn continue_modules(&mut self) {
        self.c.ignore_writes += 1;
        self.task(|vm| vm.continue_module_loads());
        self.c.ignore_writes = self.c.ignore_writes.saturating_sub(1);
    }

    /// The CORS check for the file of a module script (Fetch Standard, section 4.9, with the credentials mode
    /// `same-origin`). A classic script has no such check. A file that does not come from a server has no check.
    fn module_cors_ok(&self, url: &str, headers: &[(String, String)]) -> bool {
        self.cors_ok(url, headers, false)
    }

    /// The CORS check of a response for a request in CORS mode. `credentials`: the request has the credentials
    /// mode `include`, so `*` is not sufficient, and the response must permit credentials.
    fn cors_ok(&self, url: &str, headers: &[(String, String)], credentials: bool) -> bool {
        // A URL that does not parse is a path of a file of the host: it has no check.
        let (Ok(document), Ok(file)) = (Url::parse(self.c.origin_url(), None), Url::parse(url, None)) else { return true };
        if !matches!(file.scheme(), "http" | "https") || document.origin().same_origin(&file.origin()) {
            return true;
        }
        // Two headers are one value (Fetch, "get a value from a header list"), and that value is no origin.
        let find = |name: &str| crate::keepalive::find_header(headers, name).map(|value| crate::ascii::trim_http(&value).to_string());
        let allowed = find("access-control-allow-origin");
        let allowed = allowed.as_deref();
        if credentials {
            return allowed == Some(document.origin().serialize().as_str()) && find("access-control-allow-credentials").as_deref() == Some("true");
        }
        allowed == Some("*") || allowed == Some(document.origin().serialize().as_str())
    }

    /// Handles the network events that are ready, runs the timers that are due and the animation frame callbacks,
    /// then updates style, layout, and the display list one time.
    pub fn pump(&mut self) -> Pump {
        debug_assert!(self.frame == 0 && self.frame_stack.is_empty(), "the host calls pump when the page is in no frame");
        self.metrics_before();
        self.actions_left = MAX_PUMP_ACTIONS;
        self.timers_left = (MAX_PUMP_TIMERS, if self.step_budget == 0 { u64::MAX } else { self.step_budget });
        self.run_later();
        self.drag_tick();
        self.touch_tick();
        self.sync_all_frames();
        // A script of one frame can ask for work in each other frame.
        self.each_frame(false, |page| page.frame_work());
        // The messages to windows of another origin: one task for each message. A message that a task of this
        // call sends waits for the next call.
        let frames = self.frame_ids();
        self.c.messages.retain(|m| frames.contains(&m.to));
        if !self.c.messages.is_empty() {
            self.each_frame(false, |page| page.deliver_messages());
        }
        self.run_later();
        // A kept request ends after its time (`keepalive::KEPT_MS`). `end_fetch` checks the time too.
        self.c.expire_kept();
        while let Some((id, event)) = self.c.hosts.network.poll() {
            // The event goes to the frame that sent the request.
            if let Some(frame) = self.frame_of_request(id) {
                self.in_frame(frame, move |page| page.net_event(id, event));
            } else if let Some(worker) = self.worker_of_request(id) {
                self.worker_net_event(worker, id, event);
            } else if self.c.sockets.contains(id) {
                self.c.socket_event(id, event);
            } else if self.c.kept.contains_key(&id) {
                self.c.kept_event(id, event);
            }
        }
        self.give_frame_timings();
        for (_, url, validated) in self.c.hosts.network.take_cache_hits() {
            self.events.push(PageEvent::FromCache { url, validated });
        }
        if std::mem::take(&mut self.modules_came) {
            self.each_frame(false, |page| {
                page.continue_modules();
            });
        }
        self.fullscreen_steps();
        // A child frame comes before its parent: the `load` event of a document waits for its child frames.
        self.each_frame(true, |page| page.stage_before_update());
        // The workers run after the tasks of the documents, and their messages come before the update.
        self.run_workers();
        // The messages of `BroadcastChannel` objects of the documents and of the workers.
        self.give_broadcasts();
        // The events of the databases of the documents and of the workers.
        self.run_databases();
        self.give_locks();
        // The events of `WebSocket` objects of the documents and of the workers.
        self.give_socket_events();
        self.give_violations();
        self.give_cookie_events();
        self.run_later();
        self.each_frame(false, |page| {
            page.nav_before_update();
            page.input_before_update();
        });
        self.sync_all_frames();
        let mut needs_paint = self.update();
        if self.collect_for_layout() {
            needs_paint |= self.update();
            self.each_frame(false, |page| page.c.collected = false);
        }
        // The lazy elements whose boxes came near the viewport start their loads (`crate::lazy`).
        self.each_frame(false, |page| page.lazy_loads());
        self.each_frame(true, |page| page.stage_after_update());
        self.sync_all_frames();
        needs_paint |= self.update();
        // The observers of the layout. A callback can change the document: then the stages run again.
        for _ in 0..4 {
            let called = std::cell::Cell::new(false);
            self.each_frame(false, |page| {
                if page.c.observing {
                    let out = page.task(|vm| {
                        let out = js::hook(vm, "observe", &[])?;
                        Ok(vm.to_boolean(out))
                    });
                    called.set(called.get() || out == Some(true));
                }
            });
            if !called.get() {
                break;
            }
            needs_paint |= self.update();
        }
        // Each element and each frame asked for its URL by now.
        self.c.revoked_blobs.clear();
        self.update_page_info();
        if self.find.is_some() {
            self.pump_find();
            needs_paint |= self.update();
        }
        // No display list has the images of the documents that went away.
        let core = &mut *self.c;
        for id in std::mem::take(&mut core.stale_images) {
            core.svgs.get_mut().remove_file(id);
            core.pictures.remove(id);
        }
        if self.forget_images() {
            needs_paint |= self.update();
        }
        // The next frames of the animated images that show. A new frame changes only the ids of the display list: it needs
        // no style, no layout, and no paint.
        if self.c.visible {
            let core = &mut *self.c;
            if core.pictures.tick(core.clock_now(), &mut core.list) {
                (needs_paint, core.dirty) = (true, true);
            }
        }
        for url in std::mem::take(&mut self.c.pictures.ends) {
            self.c.log(LogLevel::Error, format!("The images of the document {url} needed more memory than the image limit of the page. The page does not show each image."));
            self.events.push(PageEvent::ImageOutOfMemory { url });
        }
        let wants_paint = self.metrics_after(needs_paint);
        let text_input_changed = self.update_text_input();
        // The messages that the tasks of this call sent go to the host now.
        self.c.drive_sockets();
        let next_timer = self.min_over_frames(|page| {
            let scrolled = !page.c.scrolled.order.is_empty() || (!page.holds_scroll() && page.c.scroll_ends.order.iter().any(|t| !page.c.motion.moves(*t)));
            let script_timer = if page.c.frame_requested || page.c.timings.due() || scrolled || page.c.media_device.is_some_and(|d| d != page.c.device()) { Some(page.c.clock_now()) } else { page.c.timers.values().map(|t| t.due).reduce(f64::min) };
            // While a transition or an animation runs, the page asks for the next frame.
            // The effects sample at a time with a precision of 0.1 ms (`Core::script_clock`): the page wakes at the
            // next step of that time, so that a sample at the wake time sees it.
            let svg_wake = page.c.svgs.get_mut().wake(page.frame);
            let effect_timer = [page.c.animator.next_wake(), svg_wake].into_iter().flatten().reduce(f64::min).map(|t| page.c.time.wake_for(t));
            let scroll_timer = page.c.motion.next_wake(page.c.clock_now());
            // A script changed the selection after the work of this call for it.
            let selected = page.dom.document_data().selection_epoch != page.input.selection_seen;
            let actions = (selected || !page.c.actions.is_empty() || !page.c.dynamic_scripts.is_empty()).then(|| page.c.clock_now());
            let media = page.media_next_timer();
            [media, page.input_next_timer(), page.nav_next_timer(), script_timer, effect_timer, scroll_timer, actions].into_iter().flatten().reduce(f64::min)
        });
        // A message to a window of another origin or to a `BroadcastChannel`, the event of a violation of a policy, the event of a cookie, the
        // rest of a text search, and a navigation to a `javascript:` URL that such a URL started wait for the next call.
        let next_timer = if self.later.is_empty() && self.c.messages.is_empty() && !self.c.channels.has_work() && !self.has_database_events() && !self.c.locks.has_work() && self.c.violations.is_empty() && self.c.cookie_notes.is_empty() && !self.c.fullscreen.waits() && !self.find_waits() && !wants_paint { next_timer } else { Some(self.c.clock_now()) };
        // An animated image wakes the host only while it shows.
        let frames = if self.c.visible { self.c.pictures.next_wake() } else { None };
        let next_timer = [next_timer, self.workers_next_timer(), self.c.sockets_next_timer(), self.dnd.as_ref().map(|d| d.next), self.touch_next(), frames].into_iter().flatten().reduce(f64::min);
        self.actions_left = usize::MAX;
        self.timers_left = (usize::MAX, u64::MAX);
        Pump { needs_paint, next_timer, loading: self.is_loading(), text_input_changed }
    }

    /// Handles one network event of a request of the current frame.
    pub(crate) fn net_event(&mut self, id: RequestId, event: NetworkEvent) {
        {
            // Navigation sees each event first: it keeps the events of a document request, stores cookies, and
            // follows the redirects of sub-resources.
            let Some(event) = self.network_event(id, event) else { return };
            match event {
                NetworkEvent::Response { status, url, headers } => {
                    let is_module = match self.c.loads.get(&id).map(|load| &load.what) {
                        Some(Pending::Module(_)) => true,
                        Some(Pending::Script(index)) => self.c.scripts.get(*index).is_some_and(|s| s.module),
                        _ => false,
                    };
                    // A response without a URL has the URL of the request. The CORS check needs that URL: without
                    // it, the check does not see that the file is of another origin.
                    let from = match self.c.loads.get(&id) {
                        Some(load) if url.is_empty() => load.fetch_url.clone(),
                        _ => url.clone(),
                    };
                    // A font file is a request in CORS mode, as a module is.
                    let is_font = self.c.loads.get(&id).is_some_and(|load| matches!(load.what, Pending::Font(_)));
                    // An element with the `crossorigin` attribute asks for a request in CORS mode.
                    let element_cors = self.c.loads.get(&id).and_then(|load| load.cors.filter(|_| load.foreign));
                    let now = self.c.script_clock();
                    let cache = self.c.hosts.network.cache_answer(id);
                    if let Some(t) = self.c.loads.get_mut(&id).and_then(|load| load.timing.as_mut()) {
                        t.response(status, &headers, &url, cache, now);
                    }
                    let received = status;
                    let status = if element_cors.is_some_and(|credentials| !self.cors_ok(&from, &headers, credentials)) {
                        self.c.log(LogLevel::Error, format!("The resource {from} is from another origin, and its response does not allow this origin."));
                        403
                    } else if is_module && !self.module_cors_ok(&from, &headers) {
                        self.c.log(LogLevel::Error, format!("The module {from} is from another origin, and its response does not allow this origin."));
                        403
                    } else if is_font && !self.module_cors_ok(&from, &headers) {
                        self.c.log(LogLevel::Error, format!("The font {from} is from another origin, and its response does not allow this origin."));
                        403
                    } else if self.c.loads.get(&id).is_some_and(|load| crate::policy::nosniff_blocks_load(&headers, load)) {
                        self.c.log(LogLevel::Error, format!("The page does not use {from}: its Content-Type is not the type of the resource, and the response has X-Content-Type-Options: nosniff."));
                        403
                    } else {
                        status
                    };
                    if let Some(load) = self.c.loads.get_mut(&id) {
                        if let Some(t) = load.timing.as_mut().filter(|_| status != received) {
                            t.refuse();
                        }
                        load.status = status;
                        let media = matches!(load.what, Pending::Media { .. });
                        // The URL after redirects is the base of the resource. Images keep the URL that the page asked for.
                        if !matches!(load.what, Pending::Image | Pending::Icon(_)) && !url.is_empty() {
                            load.url = url;
                        }
                        if !(200..300).contains(&status) && status != 0 {
                            self.c.hosts.network.cancel(id);
                            if let Some(mut load) = self.c.loads.remove(&id) {
                                self.c.end_timing(load.timing.take(), false);
                                self.finish(load, false);
                            }
                        } else if media {
                            self.media_response(id, status, &headers, &from);
                        }
                    }
                }
                NetworkEvent::Data(bytes) if self.c.loads.get(&id).is_some_and(|load| matches!(load.what, Pending::Media { .. })) => {
                    if let Some(t) = self.c.loads.get_mut(&id).and_then(|load| load.timing.as_mut()) {
                        t.data(bytes.len());
                    }
                    self.media_data(id, &bytes);
                }
                NetworkEvent::Data(bytes) => {
                    let (held, foreign) = (self.c.blob_held.clone(), self.c.styles_counter().foreign());
                    if let Some(load) = self.c.loads.get_mut(&id) {
                        load.data.extend_from_slice(&bytes);
                        if let Some(t) = &mut load.timing {
                            t.data(bytes.len());
                        }
                        // The page keeps the text of the file of a style sheet (`Core::sheet_file`). The bytes of the response
                        // count in the Blob budget while they arrive, and a response without room stops here.
                        if matches!(load.what, Pending::Sheet { .. }) {
                            load.copy = None;
                            load.copy = crate::budget::Charge::take(&held, load.data.len(), foreign);
                            if load.copy.is_none() {
                                self.c.hosts.network.cancel(id);
                                if let Some(mut load) = self.c.loads.remove(&id) {
                                    self.c.log(LogLevel::Error, format!("The page has no memory for the text of the style sheet {}. The page does not use the style sheet.", load.url));
                                    self.c.end_timing(load.timing.take(), true);
                                    self.finish(load, false);
                                }
                            }
                        }
                    }
                    if let Some(load) = self.c.loads.get_mut(&id) {
                        // A file that is too large stops here: the page does not keep the rest.
                        if matches!(load.what, Pending::Icon(_)) && load.data.len() > crate::icons::MAX_FILE_BYTES {
                            self.c.hosts.network.cancel(id);
                            if let Some(load) = self.c.loads.remove(&id) {
                                self.finish(load, false);
                            }
                        } else if matches!(load.what, Pending::Font(_)) && load.data.len() > crate::font::MAX_FONT_FILE_BYTES {
                            self.c.hosts.network.cancel(id);
                            if let Some(load) = self.c.loads.remove(&id) {
                                self.c.finish(load, true);
                            }
                        } else if matches!(load.what, Pending::Track(_)) && load.data.len() > crate::media::webvtt::MAX_FILE_BYTES {
                            self.c.hosts.network.cancel(id);
                            if let Some(load) = self.c.loads.remove(&id) {
                                self.finish(load, false);
                            }
                        }
                    }
                }
                NetworkEvent::Done => {
                    if let Some(mut load) = self.c.loads.remove(&id) {
                        self.c.end_timing(load.timing.take(), false);
                        self.finish(load, true);
                    }
                }
                NetworkEvent::Error(_) => {
                    if let Some(mut load) = self.c.loads.remove(&id) {
                        self.c.end_timing(load.timing.take(), true);
                        self.finish(load, false);
                    }
                }
            }
            self.flush_requests();
        }
    }

    /// The work of `pump` for one frame before style and layout.
    fn stage_before_update(&mut self) {
        if self.c.timings.due() {
            self.task(|vm| js::hook(vm, "resourceEntries", &[]).map(|_| ()));
        }
        if self.c.metrics.due() {
            self.task(|vm| js::hook(vm, "metricEntries", &[]).map(|_| ()));
        }
        self.resource_events();
        self.advance();
        self.run_timers();
        let finger = self.holds_scroll();
        self.c.tick_scrolls(&mut self.dom, finger);
        self.scroll_events();
        self.media_events();
        self.media_stage();
        // The transitions and the animations get the time of the Clock, and their events are dispatched.
        crate::animate::sample(&mut self.c, &mut self.dom);
        self.dispatch_effect_events();
        // The animation frame callbacks run before style and layout.
        if std::mem::take(&mut self.c.frame_requested) {
            self.task(|vm| {
                let now = Value::num(js::core(vm).map_or(0.0, |c| c.now()));
                js::hook(vm, "runFrame", &[now])?;
                Ok(())
            });
        }
    }

    /// The work of `pump` for one frame after style and layout.
    fn stage_after_update(&mut self) {
        // These steps need the layout. They can move the focus and scroll the page: then the stages run again.
        self.input_after_update();
        self.media_select();
        // A load can end in the update (an image of a `data:` URL): the `load` event can be due now.
        self.resource_events();
        self.advance();
        self.font_events();
        self.visual_viewport_events();
        self.nav_after_update();
        self.show_around();
        // The events of the transitions and the animations that the update started.
        self.dispatch_effect_events();
    }

    /// Tells the bindings that the state of a face or of the document changed: the `FontFace` objects, their
    /// promises, and `document.fonts` follow it (`hooks.fontsUpdate` of `js/fonts.js`). The layout of the update
    /// before this call started the loads of the fonts that the text uses.
    fn font_events(&mut self) {
        if self.c.fonts_watched && std::mem::take(&mut self.c.fonts_changed) {
            self.task(|vm| js::hook(vm, "fontsUpdate", &[]).map(|_| ()));
        }
    }

    /// Dispatches `scroll` and `scrollend` at the scroll containers whose offset changed since the last frame, one time
    /// for each (CSSOM View, section 13.1, "run the scroll steps"). The scrolls of scripts, of the user, and of the
    /// host, and the changes of the layout that move an offset, all come here. A scroll in a listener waits for the
    /// next frame. Each scroll is at its end at once, except the scroll of a finger that is on the screen.
    fn scroll_events(&mut self) {
        // A target stays in `scroll_ends` between its two events: a root of the collector.
        if !self.holds_scroll() {
            self.scroll_end_events(true);
        }
        for _ in 0..self.c.scrolled.order.len() {
            let Some(target) = self.c.scrolled.take() else { break };
            self.c.scroll_ends.add(target);
            self.fire_scroll(target, "scroll");
            if !self.holds_scroll() {
                self.scroll_end_events(false);
            }
        }
    }

    fn scroll_end_events(&mut self, start: bool) {
        // A smooth scroll, and a container that snaps when the user rests, are not at the end. At the start of a
        // frame, the `scroll` event of this frame comes first.
        let targets: Vec<_> = std::iter::from_fn(|| self.c.scroll_ends.take()).collect();
        let (moving, ended): (Vec<_>, Vec<_>) = targets.into_iter().partition(|t| self.c.motion.moves(*t) || (start && self.c.scrolled.known.contains(t)));
        for target in moving.into_iter().chain(ended.iter().copied()) {
            self.c.scroll_ends.add(target);
        }
        // A target stays in the list until its event: a root of the collector.
        for target in ended {
            if self.c.scroll_ends.remove(target) {
                self.fire_scroll(target, "scrollend");
            }
        }
    }

    /// An event of the viewport goes to the document and bubbles to the window.
    fn fire_scroll(&mut self, target: Option<NodeId>, name: &str) {
        let node = target.unwrap_or_else(|| self.dom.document());
        self.dispatch_event(node, DomEvent::new(name, target.is_none(), false));
    }

    /// Dispatches `change` at the `MediaQueryList` objects whose answer changed since the last frame (CSSOM View,
    /// section 4.2, "evaluate media queries and report changes"; `hooks.mediaUpdate` of `js/dom.js`).
    fn media_events(&mut self) {
        let device = self.c.device();
        // The first empty document without bindings has no `MediaQueryList` object.
        if self.c.media_device != Some(device) {
            if !self.bare {
                self.task(|vm| js::hook(vm, "mediaUpdate", &[]).map(|_| ()));
            }
            self.c.media_device = Some(device);
        }
    }

    /// Dispatches `resize` and `scroll` at `visualViewport` after a change of the visual viewport or of the scroll
    /// offset.
    fn visual_viewport_events(&mut self) {
        if self.frame == 0 && std::mem::take(&mut self.c.viewport_changed) && self.c.phase == Phase::Complete {
            self.dispatch_window_event(DomEvent::new("resize", false, false));
        }
        let now = (self.c.view(), self.c.scroll);
        let Some(before) = self.c.visual.replace(now) else { return };
        // The window gets no `resize` before the end of the load.
        let size = |v: &crate::visual::View| (v.scale, v.rect.width, v.rect.height);
        let resized = size(&before.0) != size(&now.0) && self.c.phase == Phase::Complete;
        let scrolled = before.1 != now.1 || before.0.offset() != now.0.offset();
        for (kind, changed) in [("resize", resized), ("scroll", scrolled)] {
            // No script listens in the first empty document without bindings.
            if changed && !self.bare {
                self.task(|vm| {
                    let target = js::hook(vm, "visualViewport", &[])?;
                    js::events::fire(vm, target, "Event", kind, false, false, true).map(|_| ())
                });
            }
        }
    }

    /// Dispatches `load` and `error` at the `link` and `img` elements whose resource is complete.
    fn resource_events(&mut self) {
        let core = &mut *self.c;
        let mut events = std::mem::take(&mut core.resource_events);
        for (slot, ok) in std::mem::take(&mut core.sheet_done) {
            if let Some(sheet) = core.doc_sheets.iter().find(|s| s.file == Some(slot)) {
                events.push((sheet.node, ok));
            }
        }
        let done = std::mem::take(&mut core.image_done);
        if !done.is_empty() {
            let done: HashMap<String, bool> = done.into_iter().collect();
            core.image_waiters.retain(|(n, url)| match done.get(url) {
                Some(ok) => {
                    events.push((*n, *ok));
                    false
                }
                None => true,
            });
        }
        // The `iframe` elements of this document whose frame has a document that is complete, or shows nothing.
        let me = self.frame;
        let (mine, other): (Vec<u32>, Vec<u32>) =
            std::mem::take(&mut self.frame_loaded).into_iter().partition(|id| self.c.frames.iter().any(|f| f.id == *id && f.parent == me));
        self.frame_loaded = other;
        for id in mine {
            if let Some(f) = self.c.frames.iter().find(|f| f.id == id) {
                events.push((f.element, true));
            }
        }
        // The list stays in the state of the page while the events run: the GC must keep a node that only this
        // list refers to (an `Image` that a script made and did not keep).
        events.reverse();
        events.append(&mut self.c.resource_dispatch);
        self.c.resource_dispatch = events;
        while let Some((node, ok)) = self.c.resource_dispatch.pop() {
            if !self.dom.is_connected(node) && self.dom.is_html(node, "iframe") {
                continue;
            }
            self.dispatch_event(node, DomEvent::new(if ok { "load" } else { "error" }, false, false));
        }
    }

    /// Runs the timers that are due at the start of the call, in the order of their times, while the call of `pump`
    /// has callbacks and steps for timers left (`Page::timers_left`). A worker runs its timers in slices
    /// (`Page::worker_timers`).
    pub(crate) fn run_timers(&mut self) {
        let now = self.c.clock_now();
        for id in self.due_timers(now) {
            // A callback can remove the frame of its document. The page unloads the document later.
            if self.frame_left() || self.timers_left.0 == 0 || self.timers_left.1 == 0 {
                break;
            }
            // A form that an earlier task submitted goes first.
            self.send_planned();
            let Some(nesting) = self.take_timer(id, now) else { continue };
            self.c.timer_nesting = nesting;
            let before = self.task_steps;
            self.task(move |vm| {
                js::hook(vm, "runTimer", &[Value::num(id as f64)])?;
                Ok(())
            });
            self.c.timer_nesting = 0;
            let steps = self.task_steps.wrapping_sub(before);
            self.timers_left = (self.timers_left.0 - 1, self.timers_left.1.saturating_sub(steps));
        }
    }

    /// The ids of the timers that are due at `now`, in the order of their times.
    pub(crate) fn due_timers(&self, now: f64) -> Vec<u32> {
        let mut due: Vec<(f64, u32)> = self.c.timers.values().filter(|t| t.due <= now).map(|t| (t.due, t.id)).collect();
        due.sort_by(|a, b| a.partial_cmp(b).expect("a time is a number"));
        due.into_iter().map(|(_, id)| id).collect()
    }

    /// Takes a timer that is due for its task: a timer that repeats gets its next time, and the page removes a
    /// timer that does not repeat. The result is the nesting level of the timer, or `None` if an earlier
    /// callback cleared the timer.
    pub(crate) fn take_timer(&mut self, id: u32, now: f64) -> Option<u32> {
        let core = &mut *self.c;
        let t = core.timers.get_mut(&id)?;
        let nesting = t.nesting;
        match t.repeat {
            Some(interval) => {
                t.due = now + interval;
                t.nesting += 1;
                if t.nesting > 5 {
                    t.due = t.due.max(now + 4.0);
                }
            }
            None => {
                core.timers.remove(&id);
            }
        }
        Some(nesting)
    }

    /// True if a request is not complete: a request of the document, or a request of a script. The connections of
    /// `EventSource` and `WebSocket` objects do not count: they stay open while the page shows.
    pub fn is_loading(&self) -> bool {
        self.c.media_delays > 0 || loads_wait(&self.c.loads) || js::net::fetching(&self.c.fetches) || self.frames_loading() || self.workers_loading()
    }

    /// Tells the page if the host shows it. A change dispatches `visibilitychange` at the document.
    /// The value is `document.visibilityState` and `document.hidden`. The page starts visible.
    pub fn set_visible(&mut self, visible: bool) {
        if self.c.visible != visible {
            self.c.visible = visible;
            let document = self.dom.document();
            self.dispatch_event(document, DomEvent::new("visibilitychange", true, false));
        }
    }

    /// The items of `localStorage` of all origins. The host saves them after `PageEvent::StorageChanged`.
    pub fn storage(&self) -> &crate::storage::WebStorage {
        &self.c.storage
    }

    /// Gives the page the items of `localStorage` that the host saved. Call it before the first navigation.
    pub fn set_storage(&mut self, storage: crate::storage::WebStorage) {
        self.c.storage = storage;
    }

    /// Tells the page if the user asked for less motion. The value is the answer of the media query
    /// `(prefers-reduced-motion: reduce)`. The page still runs transitions and animations: a style sheet turns
    /// them off with the media query.
    ///
    /// Call this function, `set_color_scheme`, and `set_contrast` for the document of the page. The documents of the
    /// frames get the values at the next `pump`.
    pub fn set_reduced_motion(&mut self, reduce: bool) {
        self.set_prefs(Prefs { reduced_motion: reduce, ..self.c.prefs });
    }

    /// Tells the page which color scheme the user prefers: the answer of the media query
    /// `(prefers-color-scheme: dark)`. The start value is `Light`.
    ///
    /// A document is dark only if it says that it supports the dark color scheme, with the property
    /// `color-scheme` or with `<meta name=color-scheme>`. Then the canvas, the form controls, the scroll bars, and
    /// the system colors are dark.
    pub fn set_color_scheme(&mut self, color_scheme: ColorScheme) {
        self.set_prefs(Prefs { color_scheme, ..self.c.prefs });
    }

    /// Tells the page which contrast the user prefers: the answer of the media feature `prefers-contrast`. The
    /// page changes no color: a style sheet uses the media feature.
    pub fn set_contrast(&mut self, contrast: Contrast) {
        self.set_prefs(Prefs { contrast, ..self.c.prefs });
    }

    pub(crate) fn set_prefs(&mut self, prefs: Prefs) {
        if self.c.prefs != prefs {
            self.c.prefs = prefs;
            self.c.style_dirty = true;
        }
    }

    /// States the largest number of fingers that the touch screen of the device sees. 0 (the start value) means
    /// that the device has no touch screen.
    ///
    /// `navigator.maxTouchPoints` has this number. With a touch screen, the media features `pointer` and
    /// `any-pointer` are `coarse`, and `hover` and `any-hover` are `none`. The interfaces `TouchEvent`, `Touch`,
    /// and `TouchList` and the handlers `ontouchstart` and the others are in a document only if the number was
    /// not 0 when the page made the document. Thus call this function before the first navigation.
    ///
    /// Only a page with a touch screen reads `<meta name=viewport>` and has the zoom of the fingers, as in Chrome.
    /// Without one, the layout viewport has the size of `set_viewport`.
    pub fn set_touch_points(&mut self, points: u32) {
        if self.c.touch_points != points {
            self.c.touch_points = points;
            self.c.style_dirty = true;
            dom::state_mut(&mut self.dom).touch_points = points;
            self.refit_viewport();
        }
    }

    /// Tells the page if the device has a network. A change dispatches `online` or `offline` at the window.
    /// The value is `navigator.onLine`. The page does not stop requests while the value is false.
    pub fn set_online(&mut self, online: bool) {
        if self.c.online != online {
            self.c.online = online;
            self.dispatch_window_event(DomEvent::new(if online { "online" } else { "offline" }, false, false));
        }
    }

    /// Forgets the images that no element and no style uses, if the files need much memory. The oldest use is the first
    /// one. A document that uses the URL again loads the image again. Returns true if an image that had no room can have
    /// room now.
    fn forget_images(&mut self) -> bool {
        let refused = self.c.pictures.refused();
        if !self.c.pictures.wants_search() {
            return false;
        }
        let mut idle = Vec::new();
        for frame in self.frame_ids() {
            idle.extend(self.in_frame(frame, |page| page.c.idle_images(&page.dom)).unwrap_or_default());
        }
        idle.sort_unstable();
        let mut gone: HashSet<u32> = HashSet::new();
        for (_, _, id) in idle {
            if !self.c.pictures.holds_much() {
                break;
            }
            self.c.svgs.get_mut().remove_file(id);
            self.c.pictures.remove(id);
            gone.insert(id);
        }
        for frame in self.frame_ids() {
            self.in_frame(frame, |page| {
                let core = &mut *page.c;
                core.image_urls.states.retain(|url, state| {
                    let keep = !matches!(state, ImageState::Ready(info) if gone.contains(&info.id.0));
                    if !keep {
                        core.tainted_images.remove(url);
                        core.shape_rows.retain(|key, _| key.0 != *url);
                    }
                    keep
                });
                core.paint_dirty |= refused && !gone.is_empty();
            });
        }
        refused && !gone.is_empty()
    }

    /// A document did not fit in the layout limit, and animations that only an object of a script keeps hold styles
    /// (`Core::refuse_layout`): collects the heap one time, so that the animations of the objects without a reference go
    /// away. Returns true if a document must try its styles and its layout again. `pump` calls the function between
    /// two stages, where a task can run and thus a collection is permitted.
    fn collect_for_layout(&mut self) -> bool {
        let wanted = std::cell::Cell::new(false);
        self.each_frame(false, |page| wanted.set(wanted.get() | page.c.collect_wanted));
        if !wanted.get() {
            return false;
        }
        self.gc();
        self.each_frame(false, |page| {
            page.c.animator.collected();
            if std::mem::take(&mut page.c.collect_wanted) {
                // The pass after a refusal computes all styles.
                page.c.style_dirty = true;
                page.c.collected = true;
            }
        });
        true
    }

    /// Runs the stages that are not current. Returns true if the display list changed.
    pub(crate) fn update(&mut self) -> bool {
        let old_title = self.c.title.clone();
        self.c.layout_retry = true;
        self.c.update_layout(&mut self.dom);
        self.c.layout_retry = false;
        if let Some(anchors) = self.c.new_anchors.take() {
            self.c.anchors = anchors;
        }
        self.flush_requests();
        if old_title != self.c.title {
            self.events.push(PageEvent::TitleChanged { title: self.c.title.clone() });
        }
        // The child frames get their viewports from this layout, and this display list has their lists.
        // A listener of `resize` in a child frame can change the tree: the paint needs the boxes of the current tree.
        for _ in 0..3 {
            if self.c.frames.is_empty() {
                break;
            }
            self.c.paint_dirty |= self.update_child_frames();
            if self.c.fragment.is_none() || self.c.current_fragment(&self.dom).is_some() {
                break;
            }
            self.update_layout();
        }
        // A script drew on a canvas: the display list gets the new image of the canvas.
        if self.c.canvas_seen != self.c.canvas_epoch {
            self.c.canvas_seen = self.c.canvas_epoch;
            self.c.paint_dirty = true;
        }
        // An animation of SVG has its next picture.
        self.c.paint_dirty |= self.c.svgs.get_mut().wake(self.frame).is_some_and(|t| t <= self.c.script_clock());
        if !self.c.paint_dirty {
            return false;
        }
        self.c.paint_dirty = false;
        self.c.update_sticky(&self.dom);
        self.c.control_items = self.paint_controls();
        let selection = self.paint_selection();
        self.c.show_highlights(&self.dom);
        self.c.show_bars(&mut self.dom);
        let frames = self.child_lists();
        let top = self.frame == 0;
        // The items of this document are in the list of this frame, in the copy that the frame of the parent
        // keeps, and in the lists of the frames around it with their copies. The document counts all of them.
        let around = std::iter::successors(self.c.frames.iter().find(|f| f.id == self.frame), |f| self.c.frames.iter().find(|p| p.id == f.parent)).count();
        let copies = 2 * around + 1;
        let foreign = crate::frames::foreign_core(&self.dom, &self.c);
        self.c.list_charge = None;
        let room = self.c.layout_held.room(foreign) / copies;
        let mut refused = false;
        let core = &mut *self.c;
        let now = core.script_clock();
        let find_key = core.find_key(&self.dom);
        let owner = core.image_owner();
        let (view, device) = (core.view(), core.device());
        core.svgs.get_mut().begin(&self.dom, now, core.fonts.loaded(), foreign, self.frame, |id| id == 0 || core.frames.iter().any(|f| f.id == id));
        core.list = match &core.fragment {
            Some(f) => {
                let base = &core.base_url;
                let urls = &core.image_urls;
                let pictures = RefCell::new(&mut core.pictures);
                let memo = &core.url_memo;
                let background = |u: &str| {
                    crate::navigate::UrlMemo::with(memo, base, u, |full| match urls.get(full) {
                        Some(ImageState::Ready(info)) => Some(*info),
                        _ => None,
                    })
                };
                let (svgs, ratio) = (&core.svgs, core.viewport.device_pixel_ratio * view.detail());
                let image_size = |id: ImageId| svgs.borrow().natural(id).or_else(|| pictures.borrow().size(id.0));
                let around = crate::svg::inline::Surroundings { picture: &background, rules: core.rules.as_ref(), scopes: &core.scope_rules, held: &core.layout_held, foreign, device };
                let svg = |source, width: f32, height: f32| svgs.borrow_mut().request(&self.dom, source, width, height, ratio, &around, &mut pictures.borrow_mut());
                let canvas = |node: NodeId| {
                    if self.dom.is_html(node, "video") {
                        // The frame, or the poster before the first play.
                        let e = dom::media(&self.dom, node)?;
                        let poster = self.dom.attr(node, "poster").filter(|p| !p.is_empty() && e.shows_poster()).and_then(background);
                        return poster.map(|p| (p.id, p.width, p.height)).or_else(|| e.frame.as_ref().map(|f| (f.id, f.width, f.height)));
                    }
                    let (_, width, height, version) = crate::canvas::shown(&self.dom, node)?;
                    Some(svgs.borrow_mut().request_canvas(node, version, width, height, &mut pictures.borrow_mut()))
                };
                let host = RefCell::new(core.hosts.text.get_mut().as_mut());
                let outline = |item: &DisplayItem, budget: &mut usize| crate::paint::text_clip::contours(&mut **host.borrow_mut(), item, budget);
                let ink = |item: &DisplayItem, band: (f32, f32)| crate::paint::decoration::gaps(&core.ink, &outline, item, band);
                let filter = |id: &str, owner: Option<NodeId>, size: [f32; 2], zoom: f32| {
                    let mut host = host.borrow_mut();
                    let images = |id: ImageId| pictures.borrow_mut().full(id.0);
                    let env = crate::svg::Env { fonts: crate::svg::Fonts::Host(&mut **host), images: &images, languages: &core.settings.accept_language };
                    svgs.borrow_mut().filter(&self.dom, id, owner, size, zoom, ratio, &around, env)
                };
                let cover = |id: &str, name: &str, owner: Option<NodeId>| svgs.borrow_mut().cover(&self.dom, id, name, owner);
                let input = PaintInput {
                    dom: &self.dom,
                    background: &background,
                    image_size: &image_size,
                    svg: &svg,
                    filter: &filter,
                    cover: &cover,
                    shape: &|_, _, _, _| Vec::new(),
                    canvas: &canvas,
                    outline: &outline,
                    ink: &ink,
                    scroll: core.scroll,
                    viewport: Size::new(core.viewport.width, core.viewport.height),
                    view,
                    controls: &core.control_items,
                    ranges: &core.text_ranges,
                    frames: &frames,
                    scrollbars: core.scrollbars,
                    selection: &selection,
                    looks: &core.looks,
                    highlights: core.highlights.as_ref().map(|h| &h.0),
                    finds: core.find.as_ref().and_then(|f| f.marks(find_key)),
                };
                match build_within(f, &input, room) {
                    Some((mut list, bytes)) => {
                        core.list_charge = Some(crate::budget::Charge::force(&core.layout_held, bytes * copies, foreign));
                        // The canvas of a frame has no color of its own: the document around the frame shows through it.
                        // The canvas is opaque if its color scheme is not the color scheme of the `iframe` element
                        // (CSS Color Adjustment 1, section 2.4). The element gives the frame its preference.
                        let same = crate::paint::build::is_dark(&self.dom) == (core.prefs.color_scheme == ColorScheme::Dark);
                        if !top && same && !crate::paint::build::has_canvas_color(f, &self.dom) {
                            list.background = Color::TRANSPARENT;
                        }
                        list
                    }
                    // The list needs more memory than the layout limit: the document shows nothing.
                    None => {
                        refused = true;
                        DisplayList::default()
                    }
                }
            }
            None => DisplayList::default(),
        };
        if refused {
            self.c.refuse(false);
        } else {
            self.c.list_refused = false;
        }
        for url in std::mem::take(&mut self.c.layout_ends) {
            self.events.push(PageEvent::OutOfMemory { url });
        }
        // The paint asked for drawings of SVG documents: the store draws the new ones now.
        let core = &mut *self.c;
        core.paint_ids = core.svgs.get_mut().found_ids();
        core.svgs.get_mut().draw(&mut core.pictures, &owner, core.hosts.text.get_mut(), &core.settings.accept_language);
        // The images of the canvases that changed get a copy of the bitmaps.
        for (id, node) in core.svgs.get_mut().take_canvases() {
            if let Some((px, width, height, _)) = crate::canvas::shown(&self.dom, node) {
                match core.pictures.reserve(px.len(), foreign) {
                    Some(charge) => core.pictures.put(id, Image { width, height, rgba: px.to_vec() }, charge),
                    None => {
                        // The next paint asks for the image again.
                        core.svgs.get_mut().forget_canvas(node);
                        core.pictures.refuse(&owner);
                    }
                }
            }
        }
        // The list of a `select` and the validation message are above the document.
        let mut overlay = Vec::new();
        self.paint_overlay(&mut overlay);
        self.c.list.items.extend(overlay);
        let core = &mut *self.c;
        core.hosts.text.get_mut().finish(&mut core.list.items);
        if top {
            // The list of the top frame has the items of all frames: a drawing that is not in it shows nowhere.
            let core = &mut *self.c;
            let viewport = Size::new(core.viewport.width, core.viewport.height);
            core.svgs.get_mut().sweep(&core.list, viewport, &mut core.pictures);
            let ratio = core.viewport.device_pixel_ratio * core.view().detail();
            let now = core.clock_now();
            core.pictures.show(&mut core.list, viewport, ratio, now);
            // The scale of the page is one transform around all items: the host draws sharp glyphs with its scale.
            if let Some(matrix) = core.view().matrix() {
                core.list.items.insert(0, DisplayItem::PushTransform { matrix });
                core.list.items.push(DisplayItem::PopTransform);
            }
        }
        self.c.dirty = true;
        self.c.metrics.changed = true;
        true
    }

    /// Makes the style and the layout current now. The hit test needs the layout of the current tree.
    pub(crate) fn update_layout(&mut self) {
        self.c.update_layout(&mut self.dom);
        self.flush_requests();
    }

    /// The display list of the last `pump`. Its coordinates are CSS pixels in the viewport. If the page has a scale
    /// (`visual_viewport`), one `PushTransform` is around all items.
    ///
    /// The time of this call is the time of the paint for the performance entries of the page (`PerformancePaintTiming`).
    pub fn display_list(&self) -> &DisplayList {
        self.c.presented.take(&self.c.time);
        &self.c.list
    }

    /// The region of the viewport that changed since the last call. It is the full viewport after each change.
    pub fn take_dirty(&mut self) -> Option<Rect> {
        if std::mem::take(&mut self.c.dirty) {
            Some(Rect::new(0.0, 0.0, self.c.screen.width, self.c.screen.height))
        } else {
            None
        }
    }

    /// The number of bytes that the canvases of the page hold now: the bitmaps, the masks of the clipping
    /// regions, and the images of the patterns. The limit is `crate::canvas::MAX_PAGE_BYTES`, or the number of
    /// `set_canvas_limit`.
    pub fn canvas_memory(&self) -> usize {
        self.c.canvas_held.get()
    }

    /// Sets the largest number of bytes that the canvases of the page hold. A page controls this memory, so a
    /// host on a small device sets a number that fits its memory. The number is at most
    /// `crate::canvas::MAX_PAGE_BYTES`, which is the default. A canvas that needs more loses its context: each
    /// draw on it does nothing. Memory that the canvases hold already stays. The canvases of the documents whose
    /// origin is not the origin of the document of the page hold at most one half of the number
    /// (`crate::canvas::Budget`).
    pub fn set_canvas_limit(&mut self, bytes: usize) {
        self.c.canvas_held.set_limit(bytes);
    }

    /// The number of bytes of the messages that wait now: the messages for the workers, for the owners of the
    /// workers, for the message ports whose other port is in another heap, for the windows of other origins, and
    /// for the `BroadcastChannel` objects, with the names of the open channels. The number has also the bodies of
    /// the requests that the host did not send.
    pub fn message_memory(&self) -> usize {
        self.c.workers.memory.get()
    }

    /// The largest value of `message_memory` and of `blob_memory` since the host made the page. A host reads the
    /// two numbers on its device to select its limits.
    pub fn memory_peaks(&self) -> (usize, usize) {
        (self.c.workers.memory.peak(), self.c.blob_held.peak())
    }

    /// Sets the largest number of bytes of the messages that wait. The default is
    /// `crate::budget::DEFAULT_MESSAGE_BYTES`. A `postMessage` that needs more throws a `QuotaExceededError`; a
    /// message for a window of another origin does not go, and the console log gets a line. The same budget has
    /// the bodies of the requests that the host did not send (the request fails as a network error). The messages
    /// that wait already stay. The documents whose origin is not the origin of the document of the page, and their
    /// workers, hold at most one half of the number (`crate::budget::Budget`).
    pub fn set_message_limit(&mut self, bytes: usize) {
        self.c.workers.memory.set_limit(bytes);
    }

    /// The number of bytes that the results of the layout of the documents of the page hold now, and the
    /// largest value of this number since the host made the page: the fragment trees, the styles of the boxes
    /// without an element, and the display lists. A host reads the numbers on its device to select its limit.
    pub fn layout_memory(&self) -> (usize, usize) {
        (self.c.layout_held.get(), self.c.layout_held.peak())
    }

    /// Sets the largest number of bytes that the layout of the documents of the page holds: the box trees and
    /// the tables of a layout pass while it runs, the fragment trees, and the display lists. The default is
    /// `crate::budget::DEFAULT_LAYOUT_BYTES`. A script controls the number of the boxes of a document, so a host
    /// on a small device sets a number that fits its memory. A document whose layout needs more shows nothing,
    /// its nodes have no boxes, and the host gets `PageEvent::OutOfMemory` one time. The page tries again
    /// after the next change of the document, and in the next `pump` after a call with a larger number. The
    /// documents whose origin is not the origin of the document of the page hold at most one half of the number
    /// (`crate::budget::Budget`).
    pub fn set_layout_limit(&mut self, bytes: usize) {
        self.c.layout_held.set_limit(bytes);
    }

    /// The number of bytes that the states of the compression streams of the page hold now: a constant for
    /// each stream, and the input that a `DecompressionStream` did not read (`js::compression::MAX_CODEC_BYTES`).
    pub fn stream_memory(&self) -> usize {
        self.c.codec_held.get()
    }

    /// The number of bytes that the states of the session histories of the page and of its frames hold now
    /// (`history.pushState`, `history.replaceState`).
    pub fn history_memory(&self) -> usize {
        self.c.history_held.get()
    }

    /// Sets the largest number of bytes of the states of the session histories of the page and of its frames.
    /// The default is `crate::budget::DEFAULT_HISTORY_BYTES`. A `pushState` or `replaceState` without room first
    /// removes the oldest entries of other documents of its frame that have a state; if the states of the current
    /// document do not fit, it throws a `DataCloneError`. The states that the page holds already stay. The
    /// documents whose origin is not the origin of the document of the page hold at most one half of the number
    /// (`crate::budget::Budget`).
    pub fn set_history_limit(&mut self, bytes: usize) {
        self.c.history_held.set_limit(bytes);
    }

    /// The number of bytes that the Blob objects, the File objects, the `blob:` URLs, and the text of the files of
    /// the style sheets of the page hold now.
    pub fn blob_memory(&self) -> usize {
        self.c.blob_held.get()
    }

    /// Sets the largest number of bytes that the Blob objects, the File objects, the `blob:` URLs, and the text of
    /// the files of the style sheets of the page hold. A style sheet without room does not load. The default is
    /// `crate::budget::DEFAULT_BLOB_BYTES`. A script that needs more gets a `RangeError`. Memory that the page holds already stays. The documents whose origin is not the origin of
    /// the document of the page, and their workers, hold at most one half of the number
    /// (`crate::budget::Budget`).
    pub fn set_blob_limit(&mut self, bytes: usize) {
        self.c.blob_held.set_limit(bytes);
    }

    /// The pixels of an image of the display list. `None`: no part of the viewport shows the image and the page freed
    /// its pixels, the data of the file is not valid, or the page has no memory for the pixels (`set_image_limit`). The
    /// host draws nothing for such an item. An id never names other pixels.
    pub fn image(&self, id: ImageId) -> Option<&Image> {
        self.c.pictures.get(id.0)
    }

    /// The number of bytes that the images of the page hold now, and the largest value of this number since the host
    /// made the page: the files of the images, the decoded pixels, the memory of a decoder while it works, the
    /// documents and the drawings of SVG, and the copies of the canvases that show. A host reads the numbers on its
    /// device to select its limit.
    pub fn image_memory(&self) -> (usize, usize) {
        (self.c.pictures.held.get(), self.c.pictures.held.peak())
    }

    /// Sets the largest number of bytes that the images of the page hold (`image_memory`). The default is
    /// `crate::budget::DEFAULT_IMAGE_BYTES`. Above one half of the number, the page frees the pixels of the images that
    /// do not show, and it decodes them again when they show. An image that has no room does not show, and the host gets
    /// `PageEvent::ImageOutOfMemory` one time for each document. Memory that the images hold already stays. The documents
    /// whose origin is not the origin of the document of the page hold at most one half of the number
    /// (`crate::budget::Budget`).
    pub fn set_image_limit(&mut self, bytes: usize) {
        self.c.pictures.set_limit(bytes);
    }

    /// Sets the size of the viewport: the part of the screen that shows the page. The layout viewport has this size, if
    /// the document has no `<meta name=viewport>` that states another one (`visual_viewport`). If a text control has
    /// the focus, the next `pump` scrolls the page so that the control shows.
    pub fn set_viewport(&mut self, viewport: Viewport) {
        let viewport = viewport.checked();
        if viewport != self.c.screen {
            self.c.screen = viewport;
            self.refit_viewport();
        }
    }

    /// Sets the viewport of the current frame, which is not the frame of the page.
    pub(crate) fn apply_viewport(&mut self, viewport: Viewport) {
        if viewport != self.c.viewport {
            self.c.viewport = viewport;
            // Media queries and viewport units read the viewport.
            self.c.style_dirty = true;
            self.c.reselect = true;
            self.viewport_resized();
        }
    }

    /// The layout viewport of the current document has a new size.
    pub(crate) fn viewport_resized(&mut self) {
        // A host makes the viewport smaller when it shows its on-screen keyboard: the control that the user
        // edits stays in view.
        self.reveal_focus();
        if self.c.phase == Phase::Complete {
            self.dispatch_window_event(DomEvent::new("resize", false, false));
        }
    }

    /// The next `pump` scrolls the text control with the focus into view.
    pub(crate) fn reveal_focus(&mut self) {
        if let Some((id, _)) = self.focused_frame() {
            self.in_frame(id, |page| page.reveal_focus());
        } else if self.editable_focus().is_some() {
            self.input.reveal_focus = true;
        } else if self.editing_focus().is_some() {
            self.input.reveal_caret = true;
        }
    }

    /// The viewport that the host set.
    #[allow(clippy::misnamed_getters)]
    pub fn viewport(&self) -> Viewport {
        self.c.screen
    }

    /// The scroll offset of the layout viewport. The part that the screen shows is at this offset plus the offset of
    /// `visual_viewport`. `x` is zero or negative if the principal direction of the document
    /// is from right to left (see `scroll_range`).
    pub fn scroll_offset(&self) -> Point {
        self.c.scroll
    }

    /// The smallest and the largest scroll offset of the viewport. The scroll origin is the start of the
    /// content. In a document from left to right the smallest offset is (0, 0). In a document from right to
    /// left (`direction: rtl` on the `body` element, or on the root element if there is no `body` element)
    /// the content overflows to the left: the largest `x` is 0, and the smallest `x` is
    /// `viewport width - content width`, which is zero or negative.
    pub fn scroll_range(&self) -> (Point, Point) {
        (self.c.scroll_range.min, self.c.scroll_range.max)
    }

    /// Moves the viewport at once, as a scroll of the user. The page puts the offset into `scroll_range`. The next
    /// `pump` dispatches `scroll`. If the document has snap positions, the viewport goes to one of them when the
    /// host does not scroll for 150 ms.
    pub fn scroll_to(&mut self, x: f32, y: f32) {
        let from = self.c.scroll;
        self.c.scroll_to(crate::visual::number(x), crate::visual::number(y));
        let finger = self.holds_scroll();
        self.c.user_scrolled(&self.dom, None, from, finger, crate::scroll::Intent::End);
    }

    /// Scrolls by a distance on the screen, as a scroll of the user. The visual viewport moves first, and then the
    /// layout viewport.
    pub fn scroll_by(&mut self, dx: f32, dy: f32) {
        let scale = self.c.view().scale;
        let rest = self.c.pan(Point::new(crate::visual::number(dx) / scale, crate::visual::number(dy) / scale));
        self.scroll_to(self.c.scroll.x + rest.x, self.c.scroll.y + rest.y);
    }

    /// The size of the scrollable area of the page.
    pub fn content_size(&self) -> Size {
        self.c.content
    }

    pub fn title(&self) -> &str {
        &self.c.title
    }

    pub fn url(&self) -> &str {
        &self.c.url
    }

    pub fn dom(&self) -> &Dom {
        &self.dom
    }

    /// A test of the incremental update: computes the styles, the layout, and the display list of the document again
    /// from nothing, and compares them with the state that the page has. Returns the first difference.
    #[doc(hidden)]
    pub fn check_incremental(&mut self) -> Result<(), String> {
        type Styles = Vec<(NodeId, Vec<Option<Rc<crate::style::ComputedStyle>>>)>;
        fn fragment_styles(f: &Fragment, out: &mut Vec<Rc<crate::style::ComputedStyle>>) {
            if crate::guard::stack_low() {
                return;
            }
            match &f.kind {
                fragment::FragKind::Box(b) => out.push(b.style.clone()),
                fragment::FragKind::Text(t) => out.push(t.style.clone()),
                fragment::FragKind::Line => {}
            }
            for c in &f.children {
                fragment_styles(c, out);
            }
        }
        fn snapshot(page: &Page) -> (Styles, String, DisplayList, Vec<Rc<crate::style::ComputedStyle>>) {
            let dom = &page.dom;
            let styles = dom
                .composed_descendants(dom.document())
                .into_iter()
                .filter(|n| dom.is_element(*n))
                .map(|n| (n, std::iter::once(dom.style(n)).chain(Pseudo::ALL.iter().map(|p| dom.pseudo_style(n, *p))).map(|s| s.cloned()).collect()))
                .collect();
            let mut fragments = Vec::new();
            if let Some(f) = &page.c.fragment {
                fragment_styles(f, &mut fragments);
            }
            (styles, page.dump_layout(), page.c.list.clone(), fragments)
        }
        fn difference(what: &str, a: &str, b: &str) -> String {
            let at = a.bytes().zip(b.bytes()).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
            let part = |s: &str| s.chars().skip(s[..at].chars().count().saturating_sub(120)).take(240).collect::<String>();
            format!("{what} is different.\nincremental: {}\nfull:        {}", part(a), part(b))
        }
        crate::dom::check_tree_tables(&self.dom)?;
        // The page did not paint the last picture of an animation that does not show.
        let now = self.c.script_clock();
        self.c.paint_dirty |= self.c.svgs.get_mut().is_late(self.frame, now);
        // The text search belongs to one layout: the next `pump` searches the new one.
        let find = self.c.find.take();
        self.c.paint_dirty |= find.is_some();
        self.update();
        let dirty = self.c.dirty;
        let incremental = snapshot(self);
        // The results that the page keeps between updates must be the results of a new walk.
        if *self.boxes() != self.walk_boxes() {
            return Err("the kept boxes of the elements are different from a new walk".to_string());
        }
        for (list, names) in [(&self.c.controls, &crate::input::CONTROL_NAMES[..]), (&self.c.frame_elements, &["iframe"][..])] {
            let test = |e: &dom::ElementData| names.iter().any(|n| e.is_html(n));
            if *ElementList::get(list, &self.dom, test) != *self.dom.composed_elements(self.dom.document(), test) {
                return Err(format!("the kept elements {names:?} are different from a new walk"));
            }
        }
        // The update from nothing computes each intrinsic width again. Each width that the page kept must be the same.
        let kept: Vec<_> = self.c.widths.entries().collect();
        // The copy of the styles of the first update counts until the end of this function. It is not memory of the page.
        let limit = self.c.layout_held.suspend();
        // The update from nothing builds the box tree again. The kept box tree must be the same.
        let kept_boxes = self.c.current_boxes(&mut self.dom);
        self.c.clear_kept();
        self.c.style_dirty = true;
        self.c.containers = Default::default();
        self.update();
        self.c.layout_held.restore(limit);
        self.c.dirty = dirty;
        self.c.find = find;
        let full = snapshot(self);
        if incremental.0.len() != full.0.len() {
            return Err("the number of elements is different".to_string());
        }
        for ((node, a), (_, b)) in incremental.0.iter().zip(&full.0) {
            for (i, (a, b)) in a.iter().zip(b).enumerate() {
                if a.as_deref() != b.as_deref() {
                    let name = self.dom.element(*node).map(|e| format!("<{} id={:?} class={:?}>", e.name.local, e.id(), e.classes())).unwrap_or_default();
                    return Err(difference(&format!("style slot {i} of {name}"), &format!("{a:?}"), &format!("{b:?}")));
                }
            }
        }
        if incremental.1 != full.1 {
            return Err(difference("the layout", &incremental.1, &full.1));
        }
        if let Some((a, b)) = incremental.3.iter().zip(&full.3).find(|(a, b)| a != b) {
            return Err(difference("the style of a fragment", &format!("{a:?}"), &format!("{b:?}")));
        }
        if incremental.2 != full.2 {
            return Err(difference("the display list", &format!("{:?}", incremental.2), &format!("{:?}", full.2)));
        }
        for (node, key, old) in kept {
            let new = self.c.widths.get(node, &key);
            if new.is_some_and(|new| (new.0.to_bits(), new.1.to_bits()) != (old.0.to_bits(), old.1.to_bits())) {
                let name = self.dom.element(node).map(|e| format!("<{} id={:?} class={:?}>", e.name.local, e.id(), e.classes())).unwrap_or_default();
                return Err(format!("the kept intrinsic widths of {name} are wrong: {old:?}, not {new:?} ({key:?})"));
            }
        }
        if let Some((boxes, bytes)) = kept_boxes {
            let Some(new) = &self.c.kept_boxes else { return Err("the page keeps a box tree that a new build does not keep".to_string()) };
            // The tree of the page can wait for the styles of a change without a layout (`patch_styles`): a build of the
            // current styles is the reference.
            let fresh = self.c.build_boxes(&self.dom).ok_or("a new build of the box tree failed")?;
            tree::compare(&boxes, &fresh)?;
            for (what, held, tree) in [("kept", bytes, &boxes), ("new", self.c.boxes_bytes, new)] {
                if held != tree::bytes(tree) {
                    return Err(format!("the {what} box tree has {} bytes, and the count of the page is {held}", tree::bytes(tree)));
                }
            }
        }
        Ok(())
    }

    /// The layout tree as text, for tests.
    pub fn dump_layout(&self) -> String {
        match self.c.current_fragment(&self.dom) {
            Some(f) => fragment::dump(f, &self.dom),
            None => String::new(),
        }
    }

    /// The deepest node at a point of the viewport. The result is `None` when the tree changed after the last layout.
    pub fn hit_test(&self, x: f32, y: f32) -> Option<NodeId> {
        let Point { x, y } = self.c.view().point_in_page(Point::new(x, y));
        self.c.hit_test(&self.dom, x, y)
    }

    /// The cursor for a point of the viewport. `cursor: auto` gives the cursor of a link, of a text field, or the default.
    pub fn cursor_at(&self, x: f32, y: f32) -> Cursor {
        let dom: &Dom = &self.dom;
        let Point { x, y } = self.c.view().point_in_page(Point::new(x, y));
        if let Some(cursor) = self.part_cursor(x, y) {
            return cursor;
        }
        let Some(mut n) = self.c.hit_test(dom, x, y) else { return Cursor::Default };
        if !dom.is_element(n) {
            match dom.flat_parent_element(n) {
                Some(p) => n = p,
                None => return Cursor::Default,
            }
        }
        match dom.style(n).map(|s| s.cursor) {
            Some(Cursor::Auto) | None => {}
            Some(c) => return c,
        }
        if self.link_in_copy(n, x, y).is_some() {
            return Cursor::Pointer;
        }
        let mut cur = Some(n);
        while let Some(e) = cur {
            if !dom.is_html(e, "area") && crate::navigate::link_href(dom, e).is_some() {
                return Cursor::Pointer;
            }
            cur = dom.flat_parent_element(e);
        }
        let text_field = dom.is_html(n, "textarea")
            || (dom.is_html(n, "input")
                && !matches!(
                    dom.attr(n, "type").unwrap_or("text"),
                    "checkbox" | "radio" | "button" | "submit" | "reset" | "image" | "file" | "range" | "color" | "hidden"
                ));
        if text_field {
            Cursor::Text
        } else {
            Cursor::Default
        }
    }

    /// The link at a point in the copy that a `use` element shows. `None`: the element is not a `use` element, or the point
    /// is in no link. A `use` element in an editing host is content.
    pub(crate) fn link_in_copy(&self, node: NodeId, x: f32, y: f32) -> Option<NodeId> {
        if !crate::svg::inline::is_svg(&self.dom, node, "use") || crate::editing::is_editable(&self.dom, node) {
            return None;
        }
        self.c.hit_test(&self.dom, x, y)?;
        self.c.copied_link.take().filter(|l| l.0 == node).map(|l| l.1)
    }

    /// The element at a point, or the parent element of the text at the point. The element can be in a shadow
    /// tree: the dispatch of an event gives each listener the target of its tree.
    pub(crate) fn element_at(&self, x: f32, y: f32) -> Option<NodeId> {
        let n = self.c.hit_test(&self.dom, x, y)?;
        if self.dom.is_element(n) {
            Some(n)
        } else {
            self.dom.flat_parent_element(n)
        }
    }

    pub(crate) fn set_chain(&mut self, from: Option<NodeId>, state: ElementState, on: bool) {
        let mut cur = from;
        while let Some(n) = cur {
            self.dom.set_state(n, state, on);
            // The ancestors in the flat tree: a slot and a shadow host are in the chain.
            cur = self.dom.flat_parent_element(n);
        }
    }

    pub(crate) fn set_hover(&mut self, to: Option<NodeId>) {
        let old = self.dom.document_data().hover;
        if old != to {
            self.set_chain(old, ElementState::HOVER, false);
            self.set_chain(to, ElementState::HOVER, true);
            self.dom.document_data_mut().hover = to;
        }
    }

    /// Scrolls the deepest scroll container at the point that can move in the direction, or the viewport.
    /// Returns false if nothing scrolled.
    pub(crate) fn wheel(&mut self, x: f32, y: f32, dx: f32, dy: f32) -> bool {
        // The open list of a `select` scrolls first.
        if self.popup_wheel(x, y, dy) {
            return true;
        }
        let (mut dx, mut dy) = (dx, dy);
        for (node, range) in self.scroll_boxes(x, y) {
            if self.scroll_box(node, range, dx, dy, false) {
                return true;
            }
            // The rest of the scroll does not go to the containers around this one.
            let (stop_x, stop_y) = self.overscroll_stops(Some(node));
            (dx, dy) = (if stop_x { 0.0 } else { dx }, if stop_y { 0.0 } else { dy });
            if dx == 0.0 && dy == 0.0 {
                return true;
            }
        }
        if !self.pan_viewport(Point::new(dx, dy), false) {
            // The frame around this document does not get the scroll.
            let (stop_x, stop_y) = self.overscroll_stops(None);
            return (dx != 0.0 || dy != 0.0) && (dx == 0.0 || stop_x) && (dy == 0.0 || stop_y);
        }
        true
    }

    /// `overscroll-behavior` of a scroll container, or of the viewport: true for an axis whose scroll does not go
    /// to the containers around it.
    pub(crate) fn overscroll_stops(&self, target: Option<NodeId>) -> (bool, bool) {
        use crate::style::OverscrollBehavior::Auto;
        self.c.scroll_style(&self.dom, target).map_or((false, false), |s| (s.overscroll_behavior_x != Auto, s.overscroll_behavior_y != Auto))
    }

    /// The scroll containers at a point of the viewport, the innermost one first, each with the range that the
    /// user can scroll.
    pub(crate) fn scroll_boxes(&self, x: f32, y: f32) -> Vec<(NodeId, crate::paint::build::ScrollRange)> {
        let path = self.c.hit_path(&self.dom, x, y);
        path.iter().rev().filter_map(|hit| Some((hit.node?, hit.range?))).map(|(n, range)| (n, self.user_range(n, range))).collect()
    }

    /// Scrolls one scroll container in its range. Returns true if its offset changed.
    /// `finger` is true while a finger scrolls or the pointer drags the thumb.
    pub(crate) fn scroll_box(&mut self, node: NodeId, range: crate::paint::build::ScrollRange, dx: f32, dy: f32, finger: bool) -> bool {
        let old = self.dom.scroll_offset(node);
        let new = range.clamp(Point::new(old.x + dx, old.y + dy));
        if new == old {
            return false;
        }
        self.c.scroll_node(&mut self.dom, node, new);
        let intent = if finger { crate::scroll::Intent::End } else { crate::scroll::Intent::Direction };
        self.c.user_scrolled(&self.dom, Some(node), old, finger, intent);
        true
    }

    /// The mouse is over an element of this document: dispatches the pointer events and the mouse events of the
    /// borders. For a tap, the pointer events came before.
    pub(crate) fn mouse_moves_over(&mut self, to: Option<NodeId>, x: f32, y: f32) {
        self.dom.document_data_mut().held.clear();
        let at = Point::new(x, y);
        match self.touch.tap {
            None => self.move_over(Border::Pointer(MOUSE), to, at, false),
            Some(tap) if !tap.mouse => return,
            Some(_) => {}
        }
        self.move_over(Border::Mouse, to, at, false);
    }

    /// Dispatches a pointer event and the mouse event that follows it, at the element `hit` or at the element
    /// that captured the mouse. For a tap, the pointer events came before: only the mouse event follows, if no
    /// listener canceled `pointerdown`. Returns false if a listener canceled the mouse event.
    fn fire_mouse(&mut self, hit: Option<NodeId>, name: &str, at: Point, button: PointerButton, pressed: bool) -> bool {
        let captured = self.captured(MOUSE);
        match self.touch.tap {
            None => {
                self.fire_pointer(MOUSE, &format!("pointer{name}"), hit, at, button, pressed);
                if name == "up" {
                    self.release_pointer(MOUSE, at);
                }
            }
            Some(tap) if !tap.mouse => return true,
            Some(_) => {}
        }
        // The capture that `pointerdown` asked for starts before the next pointer event.
        let target = captured.filter(|n| self.dom.is_connected(*n)).or(hit);
        self.move_over(Border::Mouse, target, at, pressed);
        match target {
            Some(t) => {
                let mut event = DomEvent::pointer("MouseEvent", &format!("mouse{name}"), at.x, at.y, button, pressed);
                if name != "move" && button == PointerButton::Primary {
                    event = event.set("detail", EventField::Number(self.click_count() as f64));
                }
                self.tell(t, event)
            }
            None => true,
        }
    }

    /// A press outside of a popover closes it (HTML Standard, "light dismiss"): the bindings have the rules. `down`:
    /// the pointer is down now, else it is up. As in Chrome, it closes after `mouseup` and before `click`.
    /// Returns true if a dialog closed: then the press gives no `click` event.
    fn light_dismiss(&mut self, down: bool, hit: Option<NodeId>, at: Point) -> bool {
        if !self.dom.document_data().top.can_close() {
            return false;
        }
        let target = hit.filter(|n| self.dom.is_connected(*n));
        self.task(move |vm| {
            let args = [Value::bool(down), js::nv(target), Value::num(at.x as f64), Value::num(at.y as f64)];
            js::hook(vm, "lightDismiss", &args).map(|v| v == Value::TRUE)
        })
        .unwrap_or(false)
    }

    /// The Escape key asks to close the popover, the dialog, or the `CloseWatcher` that opened last. Returns true
    /// if there is one.
    pub(crate) fn close_request(&mut self) -> bool {
        self.dom.document_data().top.can_close()
            && self.task(|vm| js::hook(vm, "closeRequest", &[]).map(|v| v == Value::TRUE)).unwrap_or(false)
    }

    /// The element that gets the events of the keyboard: the element with the focus, or the body.
    pub(crate) fn key_target(&self) -> Option<NodeId> {
        let dom: &Dom = &self.dom;
        dom.document_data().focus.or_else(|| {
            let root = dom.root_element()?;
            dom.children(root).find(|c| dom.is_html(*c, "body")).or(Some(root))
        })
    }

    /// Handles one input event: the page dispatches the DOM events, and then it does the default action if no
    /// listener canceled the event. The changes show after the next `pump`.
    pub fn handle_event(&mut self, event: InputEvent) {
        self.run_later();
        if matches!(&event, InputEvent::KeyDown { key: Key::Escape, .. }) && self.leave_by_key() {
            return;
        }
        let event = self.event_in_page(event);
        self.busy += 1;
        // The events of the mouse and of the keys belong to the drag and drop operation while it runs.
        if !self.drag_event(&event) {
            self.route_event(event);
        }
        self.busy -= 1;
        self.run_later();
    }

    /// Handles an input event in the current frame. Returns false for a wheel event that scrolled nothing.
    pub(crate) fn handle_local(&mut self, event: InputEvent) -> bool {
        let mut used = true;
        self.dom.document_data_mut().held.clear();
        match event {
            InputEvent::PointerMove { x, y } => {
                let hit = self.element_at(x, y);
                let facts = self.c.hit_facts(&self.dom);
                let pressed = self.dom.document_data().active.is_some();
                self.fire_mouse(hit, "move", Point::new(x, y), PointerButton::Primary, pressed);
                self.update_layout();
                // ==== default action ====
                if !self.start_drag(Point::new(x, y)) {
                    // The hit test is a walk of the boxes: if the listeners changed nothing that it reads, its result stays.
                    let known = (self.c.hit_facts(&self.dom) == facts).then_some(hit);
                    self.pointer_move_at(x, y, known);
                }
            }
            InputEvent::PointerLeave => {
                self.mouse_moves_over(None, 0.0, 0.0);
                self.set_hover(None);
            }
            InputEvent::PointerCancel => {
                if let Some(t) = self.dom.document_data().active {
                    self.fire_pointer(MOUSE, "pointercancel", Some(t), Point::default(), PointerButton::Primary, false);
                    self.release_pointer(MOUSE, Point::default());
                }
                self.pointer_cancel_default();
            }
            InputEvent::PointerDown { x, y, button } => {
                let hit = self.element_at(x, y);
                if self.touch.tap.is_none() {
                    self.pointer_state(MOUSE).down = true;
                }
                if button == PointerButton::Primary {
                    self.count_press(x, y);
                }
                let popup = self.input.popup.is_some();
                let go = self.fire_mouse(hit, "down", Point::new(x, y), button, true);
                self.light_dismiss(true, hit, Point::new(x, y));
                self.update_layout();
                // ==== default action ====
                if go {
                    self.pointer_down_default(x, y, button);
                } else if button == PointerButton::Primary && !(self.touch.tap.is_none() && self.bar_pointer_down(x, y)) {
                    // A canceled `mousedown` stops the move of the focus and the selection. The `click` comes. It
                    // does not stop a scroll bar, as in Chrome.
                    let to = self.element_at(x, y);
                    let old = self.dom.document_data().active;
                    self.set_chain(old, ElementState::ACTIVE, false);
                    self.set_chain(to, ElementState::ACTIVE, true);
                    self.dom.document_data_mut().active = to;
                }
                if button == PointerButton::Secondary && !popup {
                    self.mouse_menu(x, y);
                }
            }
            InputEvent::PointerUp { x, y, button } => {
                let captured = self.captured(MOUSE).filter(|_| self.touch.tap.is_none());
                self.hold(&captured.into_iter().collect::<Vec<_>>());
                let hit = self.element_at(x, y);
                self.fire_mouse(hit, "up", Point::new(x, y), button, false);
                let dismissed = self.light_dismiss(false, hit, Point::new(x, y));
                self.update_layout();
                // ==== default action ====
                // The result is the element that the pointer clicked. The activation behavior runs after the
                // `click` event, if no listener canceled it (`after_task`).
                if let Some(target) = self.pointer_up_default(x, y, button).filter(|_| !dismissed) {
                    // The element that captured the mouse gets the `click` too.
                    let target = captured.filter(|n| self.dom.is_connected(*n)).unwrap_or(target);
                    let pointer = self.touch.tap.map_or(MOUSE, |tap| tap.pointer);
                    self.dom.document_data_mut().copied_link = self.link_in_copy(target, x, y).map(|link| (target, link));
                    self.hold(&[target]);
                    let count = EventField::Number(self.click_count() as f64);
                    self.dispatch_event(target, pointer.event("click", Point::new(x, y), button, false).set("detail", count.clone()));
                    self.dom.document_data_mut().copied_link = None;
                    if self.click_count() == 2 && self.dom.is_connected(target) {
                        self.tell(target, DomEvent::pointer("MouseEvent", "dblclick", x, y, button, false).set("detail", count));
                    }
                }
            }
            InputEvent::Wheel { x, y, dx, dy } => {
                let go = match self.element_at(x, y) {
                    Some(t) => {
                        let event = DomEvent::pointer("WheelEvent", "wheel", x, y, PointerButton::Primary, false)
                            .with("deltaX", EventField::Number(dx as f64))
                            .with("deltaY", EventField::Number(dy as f64));
                        let go = self.dispatch_event(t, event);
                        self.update_layout();
                        go
                    }
                    None => true,
                };
                // ==== default action ====
                if go {
                    used = self.wheel(x, y, dx, dy);
                }
            }
            InputEvent::KeyDown { key, modifiers } => {
                // A key ends the composition: the host sends the text that the user accepted before the key.
                if self.composing() {
                    self.finish_composition_with(None, false);
                }
                self.input.key_down = true;
                let go = match self.key_target() {
                    Some(t) => self.dispatch_event(t, DomEvent::keyboard("keydown", &key, modifiers)),
                    None => true,
                };
                // ==== default action ====
                if go {
                    self.update_layout();
                    if !self.menu_key(&key, modifiers) {
                        self.default_key_action(&key, modifiers);
                    }
                }
            }
            InputEvent::KeyUp { key, modifiers } => {
                self.input.key_down = false;
                if let Some(t) = self.key_target() {
                    self.dispatch_event(t, DomEvent::keyboard("keyup", &key, modifiers));
                }
            }
            // Text in a composition session is the text that the user accepted: it ends the session.
            InputEvent::Text(text) if self.composing() => self.finish_composition(Some(&text)),
            InputEvent::Text(text) => {
                // Text without a key (an on-screen keyboard, an input method) has the key events that other
                // browsers dispatch for it: the key is `Unidentified`, and `keyCode` is 229. A listener
                // cannot cancel this text. Many pages hide a label on top of a field in a `keydown` listener.
                let unidentified = Key::Other("Unidentified".to_string());
                let keys = !self.input.key_down;
                if let (true, Some(t)) = (keys, self.key_target()) {
                    self.dispatch_event(t, DomEvent::keyboard("keydown", &unidentified, Modifiers::default()));
                }
                let go = match self.editable_focus() {
                    Some(t) => self.dispatch_event(t, DomEvent::input("beforeinput", Some(&text), "insertText", true)),
                    None => true,
                };
                // ==== default action ==== (the `input` event comes from the editing code)
                if go {
                    self.insert_text(&text);
                }
                if let (true, Some(t)) = (keys, self.key_target()) {
                    self.dispatch_event(t, DomEvent::keyboard("keyup", &unidentified, Modifiers::default()));
                }
            }
            InputEvent::Composition { text, cursor } => self.compose(&text, cursor),
            InputEvent::CompositionEnd => self.finish_composition(None),
            // `Page::touch` gives a tap to this function as the events of a pointer.
            InputEvent::Touch { .. } => {}
        }
        used
    }

    /// The default action of a key that no element used: the viewport scrolls. Returns true if the key is a scroll key.
    pub(crate) fn scroll_key(&mut self, key: &Key) -> bool {
        let line = 40.0;
        let page = (self.c.view().rect.height * 0.9).max(line);
        use crate::scroll::Intent;
        let (dx, dy, intent) = match key {
            Key::ArrowUp => (0.0, -line, Intent::Direction),
            Key::ArrowDown => (0.0, line, Intent::Direction),
            Key::ArrowLeft => (-line, 0.0, Intent::Direction),
            Key::ArrowRight => (line, 0.0, Intent::Direction),
            Key::PageUp => (0.0, -page, Intent::Direction),
            Key::PageDown | Key::Space => (0.0, page, Intent::Direction),
            Key::Home => (0.0, f32::MIN, Intent::End),
            Key::End => (0.0, f32::MAX, Intent::End),
            _ => return false,
        };
        // The visual viewport moves first.
        let rest = self.c.pan(Point::new(dx, dy));
        let Point { x, y } = self.c.scroll;
        let y = if *key == Key::Home { 0.0 } else { y + rest.y };
        self.c.move_scroll(&mut self.dom, None, Point::new(x + rest.x, y), crate::scroll::Behavior::Instant, intent);
        true
    }
}

/// The nodes that the state of one frame holds outside of the heap.
#[allow(clippy::too_many_arguments)]
pub(crate) fn held_nodes(
    scripts: &[Script],
    doc_sheets: &[DocSheet],
    image_waiters: &[(NodeId, String)],
    resource_events: &[(NodeId, bool)],
    actions: &VecDeque<Action>,
    dynamic_scripts: &VecDeque<NodeId>,
    animator: &crate::animate::Animator,
    scrolled: [&ScrollTargets; 2],
) -> Vec<NodeId> {
    let mut held: Vec<NodeId> = scripts.iter().filter(|s| !matches!(s.state, ScriptState::Done)).map(|s| s.node).collect();
    // The list is the list of the last style update. A script can remove an element before its file is there.
    held.extend(doc_sheets.iter().flat_map(|s| [Some(s.node), s.scope, s.owner]).flatten());
    held.extend(image_waiters.iter().map(|(n, _)| *n));
    held.extend(resource_events.iter().map(|(n, _)| *n));
    for action in actions {
        match action {
            Action::Activate(n, _) | Action::ShowPicker(n) | Action::ReportValidity(n, ..) => held.push(*n),
            // A new node must not get the identity of the form while the request waits.
            Action::Send { form, request, .. } => held.extend([*form].into_iter().chain(request.start.source)),
            Action::SaveBlob(_) | Action::Navigate { .. } | Action::Reload(_) | Action::Traverse(_) | Action::TraverseTo(..) | Action::NavSettled { .. } | Action::Stop | Action::EndNavigation | Action::Refresh(_) | Action::PushState { .. } | Action::Open(..) | Action::NavigateFrame { .. } | Action::Close | Action::Print => {}
        }
    }
    held.extend(dynamic_scripts.iter().copied());
    held.extend(animator.nodes());
    held.extend(scrolled.iter().flat_map(|s| &s.order).flatten());
    held
}

impl FrameCore {
    /// The nodes that the lists of a frame hold whose realm is not the current realm.
    pub(crate) fn held_nodes(&self) -> Vec<NodeId> {
        let mut held = held_nodes(&self.scripts, &self.doc_sheets, &self.image_waiters, &self.resource_events, &self.actions, &self.dynamic_scripts, &self.animator, [&self.scrolled, &self.scroll_ends]);
        held.extend(self.motion.nodes());
        held.extend(self.metrics.nodes());
        held.extend(self.target);
        held
    }
}

impl Core {
    /// The nodes that the lists of the state of the page hold, for the document of the current frame.
    pub(crate) fn held_nodes(&self) -> Vec<NodeId> {
        let mut held = held_nodes(&self.scripts, &self.doc_sheets, &self.image_waiters, &self.resource_events, &self.actions, &self.dynamic_scripts, &self.animator, [&self.scrolled, &self.scroll_ends]);
        held.extend(self.motion.nodes());
        // A collection does not come while the store is in use: a paint runs no script.
        if let Ok(svgs) = self.svgs.try_borrow() {
            held.extend(svgs.nodes());
        }
        held.extend(self.target);
        held.extend(self.fullscreen.nodes());
        held.extend(self.resource_dispatch.iter().map(|(n, _)| *n));
        held.extend(self.metrics.nodes());
        held
    }
}

/// Adds the nodes that the lists of the page hold to the roots of a collection (`Vm::set_roots_hook`), while a task
/// runs. A native function records a node in such a list in the middle of a task: the target of an event for its
/// times, the element of a transition, the target of a fragment. The script can remove the node in the same task,
/// and the task can collect before its end, where `Page::forget_removed_nodes` reads each list. Between two tasks,
/// the lists have only nodes that are in a document, and `Page::pin_held_nodes` adds the lists of the `Page`.
pub(crate) fn task_roots(vm: &Vm, roots: &mut Vec<Value>) {
    let Some(state) = vm.host_state::<dom::DomState>() else { return };
    // The heap of a worker has no node: in its task, the lists of the page name the nodes of another heap.
    let Some(c) = state.page.as_deref().filter(|c| c.worker_id == 0) else { return };
    roots.extend(c.held_nodes().into_iter().map(|n| n.value()));
    for entry in state.frames.values() {
        roots.extend(entry.core.held_nodes().into_iter().map(|n| n.value()));
    }
}

/// The handler for the promise of a module script that is rejected: the page reports the error as it reports an
/// error of a classic script.
pub(crate) fn module_failed(vm: &mut Vm, _: Value, args: &[Value]) -> JsResult<Value> {
    js::events::report(vm, args.first().copied().unwrap_or(Value::UNDEFINED))?;
    Ok(Value::UNDEFINED)
}

/// Makes an engine with the host data, a seed for `Math.random`, and the module loader of the page.
fn bare_engine(core: &mut Core, setup: &mut Option<EngineSetup>) -> Box<Engine> {
    let mut engine = Box::new(Engine::new());
    if let Some(setup) = setup {
        setup(&mut engine);
    }
    coarse_engine_clock(&mut engine, &core.time);
    // `Math.random` is a fast generator. Its seed comes from the entropy of the host, so that two documents
    // and two runs do not get the same numbers.
    let mut seed = [0u8; 16];
    core.hosts.entropy.fill(&mut seed);
    engine.set_random_seed(seed);
    // The module map of the document. The loader does not wait: for a file that the page does not have, it
    // notes the URL and answers `Pending`. The page requests the file as each other resource, so the request
    // has the cookies and the `Referer` header, and it follows redirects. See `Page::finish`.
    let files = core.module_files.clone();
    engine.set_module_loader(Box::new(move |specifier, referrer| {
        let mut all = files.borrow_mut();
        let free = all.csp.is_empty();
        let files = all.scope();
        let url = files.resolve(referrer, specifier)?;
        match files.files.get(&url) {
            Some(Ok((final_url, bytes))) => return Ok((final_url.clone(), gloria_js::ModuleData::Bytes(bytes.clone()))),
            Some(Err(reason)) => return Err(reason.clone()),
            None => {}
        }
        // The policies of the document can forbid a `data:` URL: the page checks the request then.
        if let Some(bytes) = data_url(&url).filter(|_| free) {
            files.files.insert(url.clone(), Ok((url.clone(), bytes.clone())));
            return Ok((url, gloria_js::ModuleData::Bytes(bytes)));
        }
        // The engine asks again while the request is open. The page requests a file one time.
        if files.asked.insert(url.clone()) {
            let nonce = files.nonces.get(referrer).cloned().unwrap_or_default();
            files.wanted.push((url.clone(), nonce));
        }
        Ok((url, gloria_js::ModuleData::Pending))
    }));
    engine
}

/// Makes the engine of a worker: the bindings of the global scope of a worker, and no interface of a node.
/// The engine shares the module files of the page: the global scope has its own identity (`Core::doc_id`), and
/// thus its own module map.
pub(crate) fn new_worker_engine(core: &mut Core, setup: &mut Option<EngineSetup>, step_budget: u64, heap_limit: usize, secure: bool) -> Box<Engine> {
    let mut engine = bare_engine(core, setup);
    let vm = engine.vm();
    dom::install(vm);
    dom::state_mut(vm).secure = secure;
    if let Err(error) = js::install_worker(vm) {
        panic!("the bindings of a worker failed: {error}");
    }
    engine.set_step_limit(step_budget);
    // The bindings are not a part of what a page can make: the limit starts after them, but it counts them.
    if heap_limit != 0 {
        engine.set_heap_limit(heap_limit);
    }
    engine
}

/// Makes the engine of a document: the DOM tree and the bindings.
fn new_engine(core: &mut Core, setup: &mut Option<EngineSetup>, step_budget: u64, heap_limit: usize) -> Box<Engine> {
    let mut engine = engine_without_bindings(core, setup);
    install_bindings(core, &mut engine);
    set_limits(&mut engine, step_budget, heap_limit);
    engine
}

/// Makes the engine of a document with the DOM tree and without the bindings (`Page::bindings`).
fn engine_without_bindings(core: &mut Core, setup: &mut Option<EngineSetup>) -> Box<Engine> {
    core.module_files = Rc::default();
    let mut engine = bare_engine(core, setup);
    let vm = engine.vm();
    dom::install(vm);
    dom::state_mut(vm).touch_points = core.touch_points;
    dom::state_mut(vm).secure = crate::frames::secure_url(&core.url, None);
    core.realm = vm.current_realm();
    engine
}

/// Puts the bindings into the realm of the document of an engine.
fn install_bindings(core: &mut Core, engine: &mut Engine) {
    let vm = engine.vm();
    if let Err(error) = js::install(vm) {
        panic!("the bindings failed: {error}");
    }
    core.trampoline = js::js(vm).trampoline;
}

/// Sets the step limit and the heap limit of the engine of a document. The bindings are not a part of what a page
/// can make: the limits start after them, but the heap counts them.
fn set_limits(engine: &mut Engine, step_budget: u64, heap_limit: usize) {
    engine.set_step_limit(step_budget);
    if heap_limit != 0 {
        engine.set_heap_limit(heap_limit);
        // The realms of the foreign documents are the guest realms of the engine (`dom::create_frame_realm`).
        engine.vm().set_guest_heap_limit(heap_limit / 2);
    }
}

/// The slots of the style sheets: the fields are private, so the tests are here.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{FixedText, ManualClock, ScriptedNetwork, ScriptedResponse, TestEntropy};

    fn page(net: &ScriptedNetwork, html: &str) -> Page {
        let hosts = Hosts { text: Box::new(FixedText::new()), network: Box::new(net.clone()), clock: Box::new(ManualClock::new()), entropy: Box::new(TestEntropy::new()) };
        let mut p = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
        p.load_html(&format!("<!doctype html>{html}"), "http://site.test/");
        for _ in 0..4 {
            p.pump();
        }
        p
    }

    /// The number of slots and the bytes of the heap after a number of steps. Each step is a frame.
    fn run(p: &mut Page, steps: u32, script: &str) -> (usize, usize) {
        for _ in 0..steps {
            // The text is the same in each step: the engine keeps the strings of each new source text.
            p.eval(&format!("n++; {script}")).unwrap();
            p.pump();
        }
        p.gc();
        (p.c.slots.len(), p.heap_memory().bytes)
    }

    #[test]
    fn a_script_that_changes_sheets_in_a_loop_gets_the_same_slots() {
        let net = ScriptedNetwork::new();
        net.respond("GET", "http://site.test/a.css", ScriptedResponse::new(200, "text/css", b"p { left: 0 }"));
        let start = "<style id=s>p { top: 0 }</style><link id=l rel=stylesheet href=/a.css><p>x</p><div id=host></div>
            <script>var n = 0; var made = new CSSStyleSheet(); document.adoptedStyleSheets = [made]; host.attachShadow({ mode: 'open' }).adoptedStyleSheets = [made];</script>";
        for script in [
            "s.sheet.insertRule(`p { width: ${n}px }`); s.sheet.deleteRule(1);",
            "s.textContent = `p { width: ${n}px }`;",
            "made.replaceSync(`p { width: ${n}px }`);",
            "l.sheet.insertRule(`p { width: ${n}px }`); l.sheet.deleteRule(1);",
            "s.textContent = `@import url(data:text/css,p{top:${n}px}); @import url(/a.css); p { width: ${n}px }`;",
            "s.media = `(min-width: ${n}px)`;",
            "{ const e = document.createElement('style'); e.textContent = `p { width: ${n}px }`; s.replaceWith(e); e.id = 's'; window.s = e; }",
            "{ const e = document.createElement('link'); e.rel = 'stylesheet'; e.href = '/a.css?' + n; l.replaceWith(e); e.id = 'l'; window.l = e; }",
        ] {
            let mut p = page(&net, start);
            let (slots, _) = run(&mut p, 20, script);
            let (_, bytes) = run(&mut p, 500, script);
            let (more, last) = run(&mut p, 1500, script);
            assert!(slots <= 10 && more <= slots + 1, "{script}: {slots} {more} slots");
            assert!(last < bytes + 200_000, "{script}: {bytes} {last} bytes");
        }
    }

    /// The page gets the file of a `link` element after a script removed the element and the collector freed it.
    #[test]
    fn the_file_of_a_removed_link_arrives_after_a_collection() {
        let net = ScriptedNetwork::new();
        net.respond("GET", "http://site.test/a.css", ScriptedResponse::new(200, "text/css", b"p { left: 0 }"));
        let mut p = page(&net, "<link id=l rel=stylesheet href=/a.css><p>x</p>");
        for n in 0..20 {
            p.eval(&format!("{{ const e = document.createElement('link'); e.rel = 'stylesheet'; e.href = '/a.css?{n}'; document.querySelector('link').replaceWith(e); getComputedStyle(document.body).left; }}")).unwrap();
            p.eval("{ const e = document.createElement('link'); e.rel = 'stylesheet'; e.href = '/a.css'; document.querySelector('link').replaceWith(e); }").unwrap();
            p.gc();
            p.pump();
        }
    }

    #[test]
    fn a_free_slot_does_not_mix_two_files() {
        let net = ScriptedNetwork::new();
        for n in 0..4 {
            net.respond("GET", &format!("http://site.test/{n}.css"), ScriptedResponse::new(200, "text/css", format!("p {{ width: {}px }}", 10 + n).as_bytes()));
        }
        let mut p = page(&net, "<link id=l rel=stylesheet href=/0.css><p id=p>x</p>");
        let read = "[l.sheet.cssRules.length, l.sheet.cssRules[0].cssText, getComputedStyle(p).width].join()";
        for n in 0..8 {
            p.eval(&format!("window.old = l.sheet; l.href = '/{}.css'", n % 4)).unwrap();
            p.pump();
            p.pump();
            assert_eq!(p.eval(read).unwrap(), format!("1,p {{ width: {}px; }},{}px", 10 + n % 4, 10 + n % 4));
            // The rules of the script belong to the old file, also when the new file gets its slot.
            p.eval("l.sheet.insertRule('p { width: 99px }', 1)").unwrap();
            p.pump();
            assert_eq!(p.eval("getComputedStyle(p).width").unwrap(), "99px");
        }
        // The load of a sheet that is not in the document any more does not write into the slot of another one.
        p.eval("l.href = '/1.css'; document.styleSheets.length; l.remove(); const e = document.createElement('style'); e.textContent = 'p { width: 5px }'; document.head.append(e); e.sheet; getComputedStyle(p).width").unwrap();
        p.pump();
        p.pump();
        assert_eq!(p.eval("getComputedStyle(p).width").unwrap(), "5px");
    }
}
