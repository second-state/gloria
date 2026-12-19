//! Frames: the documents of the `iframe` elements (docs/browser-design.md, section 9).
//!
//! A page has one engine. Each frame has its own realm and its own document in the heap of that engine.
//! Each document has an origin (`DocOrigin`). A script gets an object of another document only if the two
//! documents have the same origin: `frame_window` is the one function that gives a window to a script, and
//! `frame_element` and `content_document` in `js/frames.rs` use the same check. For a document of another origin
//! the script gets a cross-origin window: an object of its own realm that knows only the id of the frame
//! (`js/cross.js`). Its operations are native functions that take the id, and each of them does only what the
//! HTML Standard permits across origins.
//!
//! `Core::frame_url_allowed` decides if a frame can load a URL, and `Page::commit` calls it for each document
//! of a frame. A frame whose navigation fails a check shows nothing: the page unloads its document and tells the
//! host (`PageEvent::FrameBlocked`).

use crate::csp::Policies;
use crate::input::pointer::MOUSE;
use crate::dom::{self, Dom, DomTree, NodeId, ReadyState};
use crate::geom::Point;
use crate::html::DocumentParser;
use crate::input::InputState;
use crate::js;
use crate::navigate::{resolve, NavKind, NavRequest, NavState, PageEvent};
use crate::net::url::{Url, MAX_URL_LEN};
use crate::page::{ColorScheme, Core, Creator, CrossMessage, Initiator, Later, DocOrigin, FrameCore, FrameRec, InputEvent, LogLevel, Page, Phase, Prefs, Sandbox, Viewport, ACTIVATION_MS, MAX_FRAMES, MAX_FRAME_DEPTH};
use crate::scroll::{Around, Intent};
use crate::worker::Home;
use gloria_js::heap::{ACCESSOR, CONFIGURABLE};
use gloria_js::{JsResult, Value, Vm};
use std::rc::Rc;

/// The realm of the document of the page.
pub(crate) const TOP_REALM: u16 = 0;

/// Why a document gives a URL to the host (`Page::hand_to_host`).
#[derive(Clone, Copy, Debug)]
pub(crate) enum HandOff {
    /// `window.open` without the name of a frame: the host can open a new view.
    NewView,
    /// A navigation to a URL whose scheme the page does not load (`navigate::goes_to_host`). `top` is true if the
    /// frame that navigates is the top frame.
    OtherScheme { top: bool },
}

pub(crate) fn without_fragment(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

/// The number of the `src` and `srcdoc` attributes of a frame for `ElementData::lazy_source`. It is never 0.
fn frame_number(key: &(Option<String>, Option<String>)) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish() | 1
}

impl Core {
    /// The place holder VM for a new parser.
    pub(crate) fn spare(&mut self) -> Box<Vm> {
        self.spares.pop().unwrap_or_else(|| Box::new(Vm::new()))
    }

    /// Keeps a VM that a parser does not need any more.
    pub(crate) fn keep_spare(&mut self, vm: Box<Vm>) {
        if self.spares.len() < 2 {
            self.spares.push(vm);
        }
    }

    /// The URL whose origin is the origin of the document. A document of a frame with the URL `about:blank` or
    /// `about:srcdoc` has the origin of the document that has its `iframe` element. A document with a sandboxed
    /// origin gives `about:blank`: it has no cookies, and each HTTP URL is another origin for it.
    pub(crate) fn origin_url(&self) -> &str {
        self.origin_source.as_deref().unwrap_or(&self.url)
    }

    /// The URL of the cookies of `document.cookie`. A document with a `blob:` URL has none, as in Chrome.
    pub(crate) fn document_cookie_url(&self) -> Option<Url> {
        Url::parse(self.origin_url(), None).ok().filter(|u| matches!(u.scheme(), "http" | "https") && !crate::page::is_blob_url(&self.url))
    }

    /// The identity for a new document.
    pub(crate) fn new_doc_id(&mut self) -> u64 {
        self.next_doc += 1;
        self.next_doc
    }

    /// Decides if a frame can load a document with this URL. A frame shows `about:blank`, `about:srcdoc`, a document
    /// with an HTTP URL that has a host, and a document with a `data:` or a `blob:` URL. `doc_identity` gives the
    /// origin of the document. Each other URL (`file:`, `javascript:`) does not load into a frame.
    pub(crate) fn frame_url_allowed(&self, url: &str) -> Result<(), &'static str> {
        let Ok(target) = Url::parse(url, None) else { return Err("the URL of the document does not parse") };
        match target.scheme() {
            "about" if matches!(without_fragment(url), "about:blank" | "about:srcdoc") => Ok(()),
            "http" | "https" if !target.origin().is_opaque() => Ok(()),
            "data" | "blob" => Ok(()),
            _ => Err("a frame does not show a document with this scheme"),
        }
    }

    /// True if a URL has the origin of the document. `history.pushState` uses it. A URL with an opaque origin
    /// (`about:blank`, `file:`, `data:`) can differ from the URL of the document only in the fragment.
    pub(crate) fn url_has_own_origin(&self, url: &str) -> bool {
        // A document with a sandboxed origin can change the path of its URL also.
        match (Url::parse(&self.url, None), Url::parse(url, None)) {
            (Ok(mine), Ok(u)) if !u.origin().is_opaque() && mine.scheme() != "blob" && u.scheme() != "blob" => u.origin().same_origin(&mine.origin()),
            (Ok(_), Ok(_)) => without_fragment(&self.url) == without_fragment(url),
            _ => false,
        }
    }

    /// The context of a request of the document for the `SameSite` attribute of cookies: true if the URL and each
    /// document around this document have the site of this document.
    pub(crate) fn same_site_context(&self, target: &Url) -> bool {
        !self.third_party && Url::parse(self.origin_url(), None).is_ok_and(|d| crate::navigate::same_site(&d, target))
    }

    /// The frames around a frame, the nearest first. The top frame has none.
    pub(crate) fn ancestors(&self, mut id: u32) -> Vec<u32> {
        let mut out = Vec::new();
        while let Some(f) = self.frames.iter().find(|f| f.id == id) {
            out.push(f.parent);
            id = f.parent;
            if out.len() > MAX_FRAMES {
                break;
            }
        }
        out
    }

    /// Stops the requests of a document that goes away, and keeps what the next document can use.
    pub(crate) fn release(&mut self, mut old: FrameCore) {
        self.module_files.borrow_mut().forget(old.doc_id);
        // The `blob:` URLs of a global scope go away with it (File API, "Lifetime of blob URLs").
        self.blobs.retain(|_, b| b.doc != old.doc_id);
        self.revoked_blobs.retain(|_, b| b.doc != old.doc_id);
        // The `BroadcastChannel` objects of the global scope close.
        self.channels.forget(old.doc_id);
        self.forget_databases(old.doc_id);
        self.locks.forget(old.doc_id);
        self.close_sockets(Some(old.doc_id));
        self.close_media(Some(old.doc_id));
        for id in old.loads.keys() {
            self.hosts.network.cancel(*id);
        }
        // A `keepalive` request goes on (`end_fetch`).
        for (id, load) in std::mem::take(&mut old.fetches) {
            self.end_fetch(id, load.keepalive, load.fetch);
        }
        if let Some(parser) = old.parser.take() {
            self.keep_spare(parser.into_spare());
        }
        self.stale_images.extend(old.image_urls.ready().map(|(_, info)| info.id.0));
    }

    /// The frame that a keyword of a `target` names, for a navigation from the frame of this state. `_blank` names no
    /// frame. `None`: the target is a name.
    fn target_keyword(&self, target: &str) -> Option<Option<u32>> {
        let me = self.frame_id;
        if target.is_empty() || target.eq_ignore_ascii_case("_self") {
            Some(Some(me))
        } else if target.eq_ignore_ascii_case("_parent") {
            Some(Some(self.frames.iter().find(|f| f.id == me).map_or(0, |f| f.parent)))
        } else if target.eq_ignore_ascii_case("_top") {
            Some(Some(0))
        } else {
            target.eq_ignore_ascii_case("_blank").then_some(None)
        }
    }

    /// The realm of a frame, if the frame shows a document.
    pub(crate) fn realm_of(&self, id: u32) -> Option<u16> {
        if id == 0 {
            Some(TOP_REALM)
        } else {
            self.frames.iter().find(|f| f.id == id).and_then(|f| f.realm)
        }
    }
}

/// The origin, the URL that gives the origin, and the third-party state of the document that a frame shows.
/// `core` is the state of the current realm.
fn doc_facts(vm: &Vm, core: &Core, id: u32) -> Option<(DocOrigin, String, bool)> {
    if core.frame_id == id {
        return (!core.dead).then(|| (core.origin.clone(), core.origin_url().to_string(), core.third_party));
    }
    let realm = core.realm_of(id)?;
    let c = &dom::state(vm).frames.get(&realm)?.core;
    (!c.dead).then(|| (c.origin.clone(), c.origin_source.clone().unwrap_or_else(|| c.url.clone()), c.third_party))
}

/// The policies and the identity of the document that a frame shows.
fn doc_policies(vm: &Vm, core: &Core, id: u32) -> Option<(Rc<Policies>, Home)> {
    if core.frame_id == id {
        return Some((core.csp.clone(), core.home()));
    }
    let c = &dom::state(vm).frames.get(&core.realm_of(id)?)?.core;
    Some((c.csp.clone(), Home { doc: c.doc_id, frame: id, worker: 0 }))
}

/// The policies of a new document of a frame. A document without a response (`policy::is_local`) has a copy of
/// the policies of the document that asked (HTML Standard, "determining navigation params policy container"),
/// and each other document has the policies of its headers. Each document takes `upgrade-insecure-requests` and
/// `block-all-mixed-content` from the document around the frame.
fn new_policies(rec: &FrameRec, url: &str, asker: Option<&Creator>, headers: Option<Policies>) -> Policies {
    let policies = if crate::policy::is_local(url) { asker.map_or(&rec.parent_csp, |a| &a.csp).inherit() } else { headers.unwrap_or_default() };
    policies.inherit_flags(&rec.parent_csp);
    policies
}

/// True if the document of the current realm is a foreign document for the memory of the canvases
/// (`crate::canvas::Budget`): a frame shows it or showed it, and its origin is not the origin of the document
/// of the page. A document with a sandboxed origin and a document that the page unloaded are foreign documents.
pub(crate) fn foreign_document(vm: &Vm) -> bool {
    dom::state(vm).page.as_deref().is_some_and(|core| foreign_core(vm, core))
}

/// The answer of `foreign_document` for the document whose state is `core`.
pub(crate) fn foreign_core(vm: &Vm, core: &Core) -> bool {
    core.frame_id != 0 && !doc_facts(vm, core, 0).is_some_and(|f| f.0.same(&core.origin))
}

/// True if the document of the current realm can read the document that a frame shows: the two have the same
/// origin. A document that the page unloaded reads nothing.
pub(crate) fn can_read(vm: &Vm, id: u32) -> bool {
    let Some(core) = dom::state(vm).page.as_deref().filter(|c| !c.dead) else { return false };
    core.frame_id == id || doc_facts(vm, core, id).is_some_and(|f| f.0.same(&core.origin))
}

/// True if the `iframe` element of a frame, or of a frame around it, is in no document now.
pub(crate) fn left(vm: &Vm, core: &Core, mut id: u32) -> bool {
    // The tree of the frames has no circle, and each step goes to the parent.
    while id != 0 {
        match core.frames.iter().find(|f| f.id == id) {
            Some(f) if vm.is_connected(f.element) => id = f.parent,
            _ => return true,
        }
    }
    false
}

/// True if the document of the current realm is a secure context (Secure Contexts, section 3.1): its URL and the
/// URL of each document around it are potentially trustworthy (`policy::potentially_trustworthy`). A document with the URL `about:srcdoc` or `about:blank`
/// has the URL of the document that made it.
pub(crate) fn secure_context(vm: &Vm) -> bool {
    dom::state(vm).page.as_deref().is_some_and(|core| secure_from(vm, core, core.frame_id))
}

/// The same for the document of a frame. `core` is the state of the current realm.
fn secure_from(vm: &Vm, core: &Core, mut id: u32) -> bool {
    // The tree of the frames has no circle, and each step goes to the parent.
    loop {
        let secure = if core.frame_id == id { !core.dead && secure_url(&core.url, core.origin_source.as_deref()) } else { core.realm_of(id).and_then(|r| dom::state(vm).frames.get(&r)).is_some_and(|f| !f.core.dead && secure_url(&f.core.url, f.core.origin_source.as_deref())) };
        if !secure {
            return false;
        }
        match core.frames.iter().find(|f| f.id == id) {
            Some(f) => id = f.parent,
            None => return id == 0,
        }
    }
}

/// True if the URL of a document is potentially trustworthy. `source` is `FrameCore::origin_source`: the URL of the
/// document that made a document with an `about:` URL.
pub(crate) fn secure_url(url: &str, source: Option<&str>) -> bool {
    // A sandboxed document with an `about:` or a `blob:` URL: the documents around it decide, as in Chrome.
    let made = url.starts_with("about:") || crate::page::is_blob_url(url);
    if source == Some("about:blank") && made {
        return true;
    }
    let url = source.filter(|_| made).unwrap_or(url);
    Url::parse(url, None).is_ok_and(|u| crate::policy::potentially_trustworthy(&u))
}

/// The window of a frame for a script of the current realm. This is the one function that gives a window to a
/// script. The result is the global object of the document only if the two documents have the same origin. If
/// not, it is the cross-origin window of the current realm for the frame (`js/cross.js`). `null`: the frame
/// shows nothing, or the page unloaded the document of the current realm.
pub(crate) fn frame_window(vm: &mut Vm, id: u32) -> JsResult<Value> {
    let Some(core) = dom::state(vm).page.as_deref().filter(|c| !c.dead) else { return Ok(Value::NULL) };
    if core.frame_id == id {
        return Ok(vm.realm_global(core.realm).map_or(Value::NULL, Value::obj));
    }
    let Some(realm) = core.realm_of(id) else { return Ok(Value::NULL) };
    if can_read(vm, id) {
        return Ok(vm.realm_global(realm).map_or(Value::NULL, Value::obj));
    }
    js::hook(vm, "crossWindow", &[Value::num(id as f64)])
}

/// The identity of a new document of a frame: its id, its origin, the URL that gives the origin if it is not
/// the URL of the document, and its third-party state.
fn doc_identity(core: &mut Core, at: usize, url: &str, asker: Option<Creator>, sandbox: Sandbox) -> (u64, DocOrigin, Option<String>, bool) {
    let id = core.new_doc_id();
    let rec = &core.frames[at];
    let (mut origin, mut source) = if url.starts_with("about:") || crate::page::is_blob_url(url) {
        // The document that asked for the navigation gives the origin (HTML Standard, "determining the origin").
        // Only a document with the origin of a `blob:` URL navigates to it (`Page::navigate_with`).
        // A document of another origin that navigates a frame to `about:blank` must not get a document with
        // the origin of the document around the frame.
        match asker {
            Some(asker) => (asker.origin, Some(asker.origin_url)),
            None => (rec.parent_origin.clone(), Some(rec.parent_origin_url.clone())),
        }
    } else {
        (DocOrigin::of_url(url, id), None)
    };
    let site = source.as_deref().unwrap_or(url);
    let same_site = match (Url::parse(&rec.parent_origin_url, None), Url::parse(site, None)) {
        (Ok(a), Ok(b)) => crate::navigate::same_site(&a, &b),
        _ => false,
    };
    let third_party = rec.parent_third_party || !same_site;
    if sandbox.origin {
        origin = DocOrigin::Opaque(id);
        source = Some("about:blank".to_string());
    }
    (id, origin, source, third_party)
}

/// The sandbox flags of a new document of a frame: the `sandbox` attribute that the `iframe` element has now,
/// with the flags of the document around the frame (HTML Standard, "iframe sandboxing flag set").
/// This is the one function that gives the flags of a new document of a frame. Each path that installs a
/// document in a frame calls it at that time: a change of `src` or `srcdoc`, a navigation through `location` or
/// a `target`, and a reload. The flags of the element at an earlier load do not apply.
/// `core` is the state of the current realm. If the document around the frame went away, all flags are set.
pub(crate) fn frame_sandbox(vm: &Vm, core: &Core, element: NodeId, parent: u32) -> Sandbox {
    let around = if core.frame_id == parent {
        (!core.dead).then_some(core.sandbox)
    } else {
        core.realm_of(parent).and_then(|r| dom::state(vm).frames.get(&r)).filter(|e| !e.core.dead).map(|e| e.core.sandbox)
    };
    Sandbox::parse(vm.attr(element, "sandbox"), around.unwrap_or_else(Sandbox::all))
}

/// The id of the frame that shows a document.
pub(crate) fn frame_of_document(vm: &Vm, core: &Core, document: NodeId) -> Option<u32> {
    if dom::frame_document(vm, TOP_REALM) == Some(document) {
        return Some(0);
    }
    core.frames.iter().find(|f| f.realm.is_some_and(|r| dom::frame_document(vm, r) == Some(document))).map(|f| f.id)
}

/// Runs a function with the state of the document of a node. A node of a document that no frame shows (the
/// document of `DOMParser`, for example) uses the state of the current realm: its images load there.
/// `None`: the document of the node has another origin than the current document, or the page unloaded it.
pub(crate) fn with_document_of<T>(vm: &mut Vm, core: &mut Core, node: NodeId, f: impl FnOnce(&mut Vm, &mut Core) -> T) -> Option<T> {
    let frame = vm.owner_document(node).and_then(|d| frame_of_document(vm, core, d));
    let Some(realm) = frame.filter(|id| *id != core.frame_id).and_then(|id| core.realm_of(id)) else { return Some(f(vm, core)) };
    let origin = core.origin.clone();
    let from = vm.enter_realm(realm);
    dom::sync_page(vm, core);
    let out = (!core.dead && core.origin.same(&origin)).then(|| f(vm, core));
    vm.leave_realm(from);
    dom::sync_page(vm, core);
    out
}

/// The getter of a property of a window that gives a child frame: `window[0]`. The data of the function is the index.
fn child_frame_get(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    let index = vm.callee_data().first().and_then(|v| v.as_num()).map(|n| n as usize);
    let Some(core) = js::core(vm) else { return Ok(Value::UNDEFINED) };
    let me = core.frame_id;
    let child = index.and_then(|i| core.frames.iter().filter(|f| f.parent == me).nth(i));
    let Some(id) = child.filter(|f| f.realm.is_some()).map(|f| f.id) else { return Ok(Value::UNDEFINED) };
    let window = frame_window(vm, id)?;
    Ok(if window.is_null() { Value::UNDEFINED } else { window })
}

/// The setter of such a property: the property becomes a data property, as a declaration of a script expects.
fn child_frame_set(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let key = vm.callee_data().first().copied().unwrap_or(Value::UNDEFINED);
    let key = vm.to_key(key)?;
    let global = vm.realm.global;
    vm.define_data(global, key, args.first().copied().unwrap_or(Value::UNDEFINED), gloria_js::heap::WEC)?;
    Ok(Value::UNDEFINED)
}

/// Gives the window of a frame one property for the index of each child frame. The names of the frames are in
/// `js::named`.
fn define_window_properties(vm: &mut Vm, core: &Core, frame: u32) {
    let Some(realm) = core.realm_of(frame) else { return };
    let count = core.frames.iter().filter(|f| f.parent == frame).count();
    let from = vm.enter_realm(realm);
    let global = vm.realm.global;
    for i in 0..count {
        let key = vm.key(&i.to_string());
        if !vm.has_own(global, key) {
            let data = Value::num(i as f64);
            let get = vm.make_native_closure("", 0, child_frame_get, vec![data]);
            let set = vm.make_native_closure("", 1, child_frame_set, vec![data]);
            vm.heap.add_prop(global, key, CONFIGURABLE | ACCESSOR, get, set);
        }
    }
    vm.leave_realm(from);
}

/// The number of the frames that can load a document: all of them, or only the foreign frames. A frame that
/// never loads a document has a record and no realm, so it does not count.
fn live(frames: &[FrameRec], foreign: bool) -> usize {
    frames.iter().filter(|f| f.never.is_none() && (f.foreign || !foreign)).count()
}

/// Finds the record of an `iframe` element, or makes it. The element must be in the document of a frame.
pub(crate) fn ensure_record(vm: &mut Vm, core: &mut Core, element: NodeId) -> Option<usize> {
    if !vm.is_html(element, "iframe") || !vm.is_connected(element) {
        return None;
    }
    let document = vm.document_of(element);
    let parent = frame_of_document(vm, core, document)?;
    if let Some(at) = core.frames.iter().position(|f| f.element == element) {
        return (core.frames[at].parent == parent).then_some(at);
    }
    let depth = core.frames.iter().find(|f| f.id == parent).map_or(1, |p| p.depth + 1);
    let (parent_origin, parent_origin_url, parent_third_party) = doc_facts(vm, core, parent)?;
    let (parent_csp, parent_home) = doc_policies(vm, core, parent)?;
    // A frame that a foreign document makes is a foreign frame (`foreign_document`). The foreign frames are at
    // most one half of the frames of the page: a frame of another origin must not take the frames that the
    // page needs.
    let foreign = parent != 0 && !doc_facts(vm, core, 0).is_some_and(|top| top.0.same(&parent_origin));
    let never = if depth > MAX_FRAME_DEPTH {
        Some("the frame has too many frames around it")
    } else if live(&core.frames, false) >= core.max_frames || (foreign && live(&core.frames, true) >= core.max_frames / 2) {
        Some("the page has too many frames")
    } else {
        None
    };
    let id = core.next_frame_id;
    core.next_frame_id += 1;
    let element_root = vm.root(element.value());
    let name = vm.attr(element, "name").unwrap_or("").to_string();
    let data = vm.doc_data_mut(document);
    let slot = data.frame_slots;
    data.frame_slots += 1;
    let history_name = crate::navigate::FrameName::of(vm.source_line(element) > 0, &name, slot, core.frames.iter().filter(|f| f.parent == parent).filter_map(|f| f.history_name.as_ref()));
    core.frames.push(FrameRec { history_name, id, parent, realm: None, element, element_root, global_root: None, depth, key: None, first_key: None, attr_name: name.clone(), name, name_charge: None, never, foreign, parent_origin, parent_origin_url, parent_third_party, parent_csp, parent_home });
    define_window_properties(vm, core, parent);
    Some(core.frames.len() - 1)
}

/// Gives the window of a frame the `name` attribute of its element, if the attribute changed. `window.name` does not
/// change the attribute.
fn sync_name(dom: &Dom, frame: &mut FrameRec) {
    let name = dom.attr(frame.element, "name").unwrap_or("");
    if frame.attr_name != name {
        (frame.name, frame.attr_name, frame.name_charge) = (name.to_string(), name.to_string(), None);
    }
}

/// The frame that a `target` attribute or the name of `window.open` names, for a navigation from the current frame.
/// `None`: the name is `_blank`, or no frame has the name. A script often adds an `iframe`, or changes its name, and
/// navigates it in the same task, before `Page::sync_frames`: the elements of now decide.
pub(crate) fn target_frame(vm: &mut Vm, core: &mut Core, target: &str) -> Option<u32> {
    if let Some(id) = core.target_keyword(target) {
        return id;
    }
    let document = vm.document();
    let element = dom::indexed(vm, document, dom::Table::Name, target).find(|n| dom::in_doc(vm, *n) && vm.is_html(*n, "iframe") && vm.attr(*n, "name") == Some(target));
    if let Some(element) = element {
        ensure_record(vm, core, element);
    }
    let me = core.frame_id;
    for frame in core.frames.iter_mut().filter(|f| f.parent == me) {
        sync_name(vm, frame);
    }
    core.frames.iter().find(|f| f.name == target && f.never.is_none() && vm.is_connected(f.element)).map(|f| f.id)
}

/// Makes a realm with an empty document and the bindings for the frame of a record. The current realm does not
/// change. The state of the page must not be in the VM (see `js::with_core`).
fn make_realm(vm: &mut Vm, core: &mut Core, at: usize, new_core: FrameCore) -> Option<u16> {
    // The same answer as `foreign_core` gives for the new document. The origin of a document does not change.
    let foreign = !doc_facts(vm, core, 0).is_some_and(|top| top.0.same(&new_core.origin));
    let secure = secure_url(&new_core.url, new_core.origin_source.as_deref()) && secure_from(vm, core, core.frames[at].parent);
    let csp = new_core.csp.clone();
    let (realm, document) = dom::create_frame_realm(vm, Box::new(new_core), foreign)?;
    vm.doc_data_mut(document).csp = csp;
    dom::state_mut(vm).secure = secure;
    // The document has no owner in the heap until the bindings keep it.
    let document_root = vm.root(document.value());
    let global_root = vm.realm_global(realm).map(|g| vm.root(Value::obj(g)));
    let from = vm.enter_realm(realm);
    let installed = js::install(vm);
    let trampoline = if installed.is_ok() { js::js(vm).trampoline } else { Value::UNDEFINED };
    vm.leave_realm(from);
    vm.unroot(document_root);
    let entry = dom::state_mut(vm).frames.get_mut(&realm);
    match (installed, entry, global_root) {
        (Ok(()), Some(entry), Some(global_root)) => {
            entry.core.trampoline = trampoline;
            let rec = &mut core.frames[at];
            if let Some(old) = rec.global_root.replace(global_root) {
                vm.unroot(old);
            }
            rec.realm = Some(realm);
            Some(realm)
        }
        (installed, entry, global_root) => {
            if let Some(entry) = entry {
                entry.core.dead = true;
            }
            if let Some(root) = global_root {
                vm.unroot(root);
            }
            core.log(LogLevel::Error, format!("The page cannot make the document of a frame: {}", installed.err().unwrap_or_default()));
            None
        }
    }
}

/// Gives a frame that shows nothing its first document: `about:blank` with an `html`, a `head`, and a `body`
/// element. A script reads it with `contentWindow` before the page loads the URL of the frame.
/// Without `force`, a frame that the page did not load stays empty.
pub(crate) fn ensure_initial_realm(vm: &mut Vm, core: &mut Core, at: usize, force: bool) -> Option<u16> {
    let rec = &core.frames[at];
    if rec.realm.is_some() {
        return rec.realm;
    }
    if rec.never.is_some() || (rec.key.is_some() && !force) {
        return None;
    }
    let (id, parent, element) = (rec.id, rec.parent, rec.element);
    if rec.key.is_none() {
        core.frames[at].first_key = Some((vm.attr(element, "src").map(str::to_string), vm.attr(element, "srcdoc").map(str::to_string)));
    }
    let mut csp = new_policies(&core.frames[at], "about:blank", None, None);
    let sandbox = csp.sandbox(frame_sandbox(vm, core, element, parent));
    let (doc_id, origin, origin_source, third_party) = doc_identity(core, at, "about:blank", None, sandbox);
    csp.set_own(&origin, origin_source.as_deref().unwrap_or("about:blank"));
    // The base URL of the document is the base URL of its parent.
    let base = if core.frame_id == parent {
        core.base_url.clone()
    } else {
        core.realm_of(parent).and_then(|r| dom::state(vm).frames.get(&r)).map(|e| e.core.base_url.clone()).unwrap_or_default()
    };
    let new_core = FrameCore {
        frame_id: id,
        url: "about:blank".to_string(),
        base_url: base.clone(),
        fallback_base: Some(base),
        sandbox,
        doc_id,
        origin,
        origin_source,
        third_party,
        csp: Rc::new(csp),
        viewport: Viewport { width: 300.0, height: 150.0, device_pixel_ratio: core.viewport.device_pixel_ratio },
        prefs: prefs_of(vm, core, element),
        time_origin: core.time.now_ms(),
        style_dirty: true,
        ..Default::default()
    };
    let realm = make_realm(vm, core, at, new_core)?;
    let from = vm.enter_realm(realm);
    let document = vm.document();
    let html = vm.create_html_element("html");
    vm.append_child(document, html);
    for name in ["head", "body"] {
        let element = vm.create_html_element(name);
        vm.append_child(html, element);
    }
    vm.document_data_mut().ready_state = ReadyState::Complete;
    // The first document of a frame is in quirks mode (HTML Standard, "creating a new browsing context").
    vm.set_quirks_mode_of(document, crate::dom::QuirksMode::Quirks);
    vm.leave_realm(from);
    Some(realm)
}

/// What the user prefers, for the document of a frame. The color scheme is the used color scheme of the `iframe`
/// element (CSS Color Adjustment 1, section 2.1). Before the first styles of the document around the frame, it is
/// the color scheme that its `meta` element gives.
fn prefs_of(dom: &Dom, core: &Core, element: NodeId) -> Prefs {
    let prefers = core.prefs.color_scheme == ColorScheme::Dark;
    let dark = match dom.style(element).or_else(|| dom.style(dom.root_element()?)) {
        Some(style) => style.inherited.dark,
        None => prefers && crate::page::document_schemes(dom).is_dark(Default::default(), prefers),
    };
    Prefs { color_scheme: if dark { ColorScheme::Dark } else { ColorScheme::Light }, ..core.prefs }
}

/// The numbers of a page for the tests of the GC.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameStats {
    /// The realms that exist in the engine.
    pub realms: usize,
    /// The nodes that exist in the heap, of all documents.
    pub nodes: usize,
    /// The frames that show a document.
    pub frames: usize,
    /// The timers of all frames.
    pub timers: usize,
}

impl Page {
    #[doc(hidden)]
    pub fn frame_stats(&self) -> FrameStats {
        let others: usize = dom::state(&self.dom).frames.values().map(|e| e.core.timers.len()).sum();
        FrameStats {
            realms: self.dom.realm_count(),
            nodes: self.dom.live_nodes(),
            frames: self.c.frames.iter().filter(|f| f.realm.is_some()).count(),
            timers: self.c.timers.len() + others,
        }
    }

    /// Runs a script in the document of a frame, as `Page::eval` does for the document of the page. `index`
    /// counts the frames of the page that show a document, in the order of the records of the page. A host does
    /// not need this function. The tests use it.
    #[doc(hidden)]
    pub fn eval_in_frame(&mut self, index: usize, source: &str) -> Result<String, String> {
        let id = self.c.frames.iter().filter(|f| f.realm.is_some()).nth(index).map(|f| f.id);
        let Some(id) = id else { return Err("the page has no such frame".to_string()) };
        self.in_frame(id, |page| page.eval(source)).unwrap_or_else(|| Err("the frame shows nothing".to_string()))
    }

    // ---- The current frame ----

    fn swap_side(&mut self, from: u32, to: u32) {
        let (mut input, mut nav) = self.sides.remove(&to).unwrap_or_else(|| (InputState::new(), NavState::new()));
        std::mem::swap(&mut self.input, &mut input);
        std::mem::swap(&mut self.nav, &mut nav);
        // The state for the on-screen keyboard belongs to the page.
        self.input.modifiers = input.modifiers;
        self.input.text_input = input.text_input.take();
        self.sides.insert(from, (input, nav));
    }

    /// Makes a frame the current frame: its document is `self.dom.document()`, and its state is in `self.c`,
    /// `self.input`, and `self.nav`. Returns false if the frame shows nothing. `leave_frame` goes back.
    pub(crate) fn enter_frame(&mut self, id: u32) -> bool {
        let Some(realm) = self.c.realm_of(id) else { return false };
        let previous_realm = self.dom.enter_realm(realm);
        dom::sync_page(&mut self.dom, &mut self.c);
        let previous = self.frame;
        self.swap_side(previous, id);
        self.frame_stack.push((previous, previous_realm, self.events.len()));
        self.frame = id;
        self.name_scripts();
        true
    }

    pub(crate) fn leave_frame(&mut self) {
        let Some((previous, previous_realm, mark)) = self.frame_stack.pop() else { return };
        let left = self.frame;
        if left != 0 {
            // The events of a navigation tell the host about the document of the page, not about a frame.
            let tail: Vec<PageEvent> = self.events.drain(mark.min(self.events.len())..).collect();
            self.events.extend(tail.into_iter().filter(|e| {
                !matches!(
                    e,
                    PageEvent::NavigationStarted { .. }
                        | PageEvent::Redirected { .. }
                        | PageEvent::NavigationCommitted { .. }
                        | PageEvent::NavigationAborted { .. }
                        | PageEvent::UrlChanged { .. }
                        | PageEvent::TitleChanged { .. }
                        | PageEvent::LoadFinished { .. }
                        | PageEvent::LoadFailed { .. }
                        | PageEvent::UnsupportedContent { .. }
                        | PageEvent::CloseRequest
                        | PageEvent::TextInputChanged
                )
            }));
        }
        self.dom.leave_realm(previous_realm);
        dom::sync_page(&mut self.dom, &mut self.c);
        self.swap_side(left, previous);
        self.frame = previous;
        self.name_scripts();
        // A navigation of the frame failed the origin check while the frame was the current frame.
        if left != previous && !self.frame_stack.iter().any(|s| s.0 == left) {
            while let Some(at) = self.frame_blocked.iter().position(|b| b.0 == left) {
                let (_, url, reason) = self.frame_blocked.remove(at);
                self.unload_frame(left);
                self.report_block(left, url, reason);
            }
        }
    }

    /// Gives the engine the URL of the current document as the name of the script text that has no other name
    /// (the text of a timer, for example). Without this, such a text of one document has the name of the last
    /// script of another document, and `error.stack` shows that URL to a script of another origin.
    fn name_scripts(&mut self) {
        let url = self.c.url.clone();
        self.dom.engine().set_script_origin(&url, 0, 0);
    }

    /// Runs a function with a frame as the current frame. Returns `None` if the frame shows nothing.
    pub(crate) fn in_frame<T>(&mut self, id: u32, f: impl FnOnce(&mut Page) -> T) -> Option<T> {
        if id == self.frame {
            return Some(f(self));
        }
        if !self.enter_frame(id) {
            return None;
        }
        let out = f(self);
        self.leave_frame();
        Some(out)
    }

    /// True if the `iframe` element of the current frame, or of a frame around it, is in no document now.
    pub(crate) fn frame_left(&self) -> bool {
        left(&self.dom, &self.c, self.frame)
    }

    /// The ids of the frames that show a document, the frame of the page first. A parent comes before its children.
    pub(crate) fn frame_ids(&self) -> Vec<u32> {
        let mut ids = vec![0];
        ids.extend(self.c.frames.iter().filter(|f| f.realm.is_some()).map(|f| f.id));
        ids.sort_unstable();
        ids
    }

    /// Runs a function for each frame that shows a document. `children_first` gives the order.
    pub(crate) fn each_frame(&mut self, children_first: bool, f: impl Fn(&mut Page)) {
        if self.c.frames.is_empty() {
            return f(self);
        }
        let mut ids = self.frame_ids();
        if children_first {
            ids.reverse();
        }
        for id in ids {
            self.in_frame(id, &f);
        }
    }

    /// The smallest result of a function over all frames.
    pub(crate) fn min_over_frames(&mut self, f: impl Fn(&mut Page) -> Option<f64>) -> Option<f64> {
        let mut out = None;
        for id in self.frame_ids() {
            let t = self.in_frame(id, &f).flatten();
            out = [out, t].into_iter().flatten().reduce(f64::min);
        }
        out
    }

    /// Reads the state of a frame.
    pub(crate) fn peek<T>(&self, id: u32, f: impl FnOnce(&FrameCore) -> T) -> Option<T> {
        let realm = self.c.realm_of(id)?;
        dom::state(&self.dom).frames.get(&realm).map(|e| f(&e.core))
    }

    /// The identity and the origin of the document that a frame shows, also of the current frame.
    pub(crate) fn shown_document(&self, id: u32) -> Option<(u64, DocOrigin)> {
        if id == self.frame {
            return Some((self.c.doc_id, self.c.origin.clone()));
        }
        self.peek(id, |c| (c.doc_id, c.origin.clone())).filter(|_| self.c.realm_of(id).is_some())
    }

    fn frame_url(&self, id: u32) -> String {
        if id == self.frame {
            self.c.url.clone()
        } else {
            self.peek(id, |c| c.url.clone()).unwrap_or_default()
        }
    }

    // ---- The frames of a document ----

    /// Makes the frames of all documents agree with their `iframe` elements.
    pub(crate) fn sync_all_frames(&mut self) {
        let mut queue = vec![0u32];
        while let Some(id) = queue.pop() {
            self.in_frame(id, |page| page.sync_frames());
            queue.extend(self.c.frames.iter().filter(|f| f.parent == id && f.realm.is_some()).map(|f| f.id));
        }
    }

    /// Makes the frames of the current document agree with its `iframe` elements: a new element gets a frame, an
    /// element that left the document loses its frame, and a frame loads when `src` or `srcdoc` changed.
    pub(crate) fn sync_frames(&mut self) {
        let version = self.dom.version();
        if self.c.frames_version == Some(version) {
            return;
        }
        self.c.frames_version = Some(version);
        let me = self.frame;
        let dom: &Dom = &self.dom;
        // An `iframe` element in a shadow tree has a frame too.
        let elements = crate::page::ElementList::get(&self.c.frame_elements, dom, |e| e.is_html("iframe"));
        if elements.is_empty() && !self.c.frames.iter().any(|f| f.parent == me) {
            return;
        }
        let gone: Vec<u32> = self.c.frames.iter().filter(|f| f.parent == me && !elements.contains(&f.element)).map(|f| f.id).collect();
        for id in gone {
            self.destroy_frame(id);
        }
        let lazy = std::mem::take(&mut self.c.lazy.frames);
        for &element in elements.iter() {
            // The element came from the document of another frame: its old frame goes away.
            if let Some(old) = self.c.frames.iter().find(|f| f.element == element && f.parent != me).map(|f| f.id) {
                self.destroy_frame(old);
            }
            let Some(at) = ensure_record(&mut self.dom, &mut self.c, element) else { continue };
            let id = self.c.frames[at].id;
            sync_name(&self.dom, &mut self.c.frames[at]);
            let key = (self.dom.attr(element, "src").map(str::to_string), self.dom.attr(element, "srcdoc").map(str::to_string));
            if self.c.frames[at].key.as_ref() != Some(&key) {
                // A frame with `srcdoc` or without a URL does not wait (HTML Standard, "process the iframe attributes").
                let has_url = key.1.is_none() && key.0.as_deref().is_some_and(|s| !crate::ascii::trim_c0_space(s).is_empty());
                if has_url && crate::lazy::is_lazy(&self.dom, element) && self.dom.element(element).is_some_and(|e| e.lazy_source.get() != frame_number(&key)) {
                    // The frame waits until its box comes near the viewport (`crate::lazy`).
                    self.c.lazy.frames.push(element);
                    continue;
                }
                self.load_frame(id, key);
            }
        }
        if lazy != self.c.lazy.frames {
            self.c.lazy.stale = true;
        }
        // `window[i]` is the frame of the `iframe` element with the index `i` in tree order: the records of
        // this document get the order of their elements.
        let dom: &Dom = &self.dom;
        let order = crate::page::ElementList::get(&self.c.frame_elements, dom, |e| e.is_html("iframe"));
        let place = |f: &FrameRec| order.iter().position(|n| *n == f.element).unwrap_or(usize::MAX);
        let frames = &mut self.c.frames;
        let slots: Vec<usize> = (0..frames.len()).filter(|i| frames[*i].parent == me).collect();
        if !slots.windows(2).all(|w| place(&frames[w[0]]) <= place(&frames[w[1]])) {
            let mut sorted = slots.clone();
            sorted.sort_by_key(|i| place(&frames[*i]));
            // `sorted[k]` is the slot of the record that goes to `slots[k]`.
            let mut taken: Vec<Option<FrameRec>> = std::mem::take(frames).into_iter().map(Some).collect();
            let moved: Vec<Option<FrameRec>> = sorted.iter().map(|i| taken[*i].take()).collect();
            for (slot, rec) in slots.iter().zip(moved) {
                taken[*slot] = rec;
            }
            *frames = taken.into_iter().flatten().collect();
        }
    }

    /// The URLs of the documents of a frame and of the frames around it.
    fn ancestor_urls(&self, mut id: u32) -> Vec<String> {
        let mut out = Vec::new();
        loop {
            out.push(self.frame_url(id));
            match self.c.frames.iter().find(|f| f.id == id) {
                Some(f) => id = f.parent,
                None => return out,
            }
        }
    }

    /// The URL that gives the origin of each document around the current frame, the nearest first.
    pub(crate) fn ancestor_origin_urls(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut id = self.frame;
        while let Some(f) = self.c.frames.iter().find(|f| f.id == id) {
            out.push(f.parent_origin_url.clone());
            id = f.parent;
        }
        out
    }

    /// The context of a document request of the current frame for the `SameSite` attribute of cookies: true
    /// for the top frame, and for a frame if each document around it has the site of the URL.
    pub(crate) fn frame_site_context(&self, target: &Url) -> bool {
        match self.c.frames.iter().find(|f| f.id == self.frame) {
            Some(f) => !f.parent_third_party && Url::parse(&f.parent_origin_url, None).is_ok_and(|p| crate::navigate::same_site(&p, target)),
            None => true,
        }
    }

    /// Starts the load of a lazy frame whose box came near the viewport. The load has the checks of each other load
    /// of a frame (`load_frame`).
    pub(crate) fn start_lazy_frame(&mut self, element: NodeId) {
        self.c.lazy.frames.retain(|n| *n != element);
        let me = self.frame;
        let Some(id) = self.c.frames.iter().find(|f| f.parent == me && f.element == element).map(|f| f.id) else { return };
        let key = (self.dom.attr(element, "src").map(str::to_string), self.dom.attr(element, "srcdoc").map(str::to_string));
        if let Some(e) = self.dom.element(element) {
            e.lazy_source.set(frame_number(&key));
        }
        self.load_frame(id, key);
    }

    /// Starts the load of a child frame of the current frame for new values of `src` and `srcdoc`.
    fn load_frame(&mut self, id: u32, key: (Option<String>, Option<String>)) {
        let Some(at) = self.c.frames.iter().position(|f| f.id == id) else { return };
        // The load for the insertion of the element. A script can have made the first document already
        // (`contentWindow`): that document is the document of the insertion only if `src` and `srcdoc` did not
        // change since then. Otherwise the HTML Standard navigates the frame ("process the iframe attributes"), and
        // a new `about:blank` document gets the sandbox that the element has now.
        let first = self.c.frames[at].key.is_none() && self.c.frames[at].first_key.as_ref().is_none_or(|k| *k == key);
        self.c.frames[at].key = Some(key.clone());
        let (src, srcdoc) = key;
        let mut target = match &src {
            Some(s) if !crate::ascii::trim_c0_space(s).is_empty() => resolve(&self.c.base_url, crate::ascii::trim_c0_space(s)),
            _ => "about:blank".to_string(),
        };
        // A URL that does not parse gives `about:blank` (HTML Standard, "shared attribute processing steps").
        // A text that is not a URL (the path of a local file) has the limit of a URL here.
        if target.len() > MAX_URL_LEN {
            target = "about:blank".to_string();
        }
        if srcdoc.is_some() {
            target = "about:srcdoc".to_string();
        }
        if let Some(reason) = self.c.frames[at].never {
            self.unload_frame(id);
            return self.report_block(id, target, reason.to_string());
        }
        if Url::parse(&target, None).is_ok_and(|u| u.scheme() == "javascript") {
            // The script would run in the first document of the frame. The page does not run it.
            self.c.log(LogLevel::Warn, "The page does not run a javascript: URL in the src attribute of a frame.".to_string());
            target = "about:blank".to_string();
        }
        if !target.starts_with("about:") && self.ancestor_urls(self.frame).iter().any(|u| without_fragment(u) == without_fragment(&target)) {
            self.unload_frame(id);
            return self.report_block(id, target, "the frame would show the document of a frame around it".to_string());
        }
        // The origin check, before the frame gets a document and before the page sends a request.
        if let Err(reason) = self.c.frame_url_allowed(&target) {
            self.unload_frame(id);
            return self.report_block(id, target, reason.to_string());
        }
        let fresh = self.c.frames[at].realm.is_none();
        if ensure_initial_realm(&mut self.dom, &mut self.c, at, true).is_none() {
            return self.report_block(id, target, "the page cannot make the document of the frame".to_string());
        }
        self.repaint.push(self.frame);
        // A traversal made the document again: the frame goes to its entry of the session history that it had.
        if first && srcdoc.is_none() {
            if let Some((url, index)) = self.restore_frame(id) {
                let request = NavRequest::get(&url);
                self.in_frame(id, move |page| page.navigate_with(request, NavKind::Traverse(index)));
                return;
            }
        }
        match srcdoc {
            Some(html) => {
                self.in_frame(id, move |page| page.commit(&html, "about:srcdoc", NavKind::New, 200));
            }
            // The frame shows its first document already.
            None if target == "about:blank" && (first || fresh) => self.frame_loaded.push(id),
            None => {
                // The document of the element asked: an `about:` document gets its origin.
                let me = self.asker();
                let frame_policy = crate::page::element_policy(&self.dom, self.c.frames[at].element);
                self.about_asker = Some(me.creator());
                self.nav_initiator = Some(Initiator { policy: frame_policy.unwrap_or(me.policy), ..me.initiator() });
                let request = self.nav_request(&target);
                let timing = crate::resource_timing::Record::new(&self.c.origin, &target, "iframe", None, false, self.c.script_clock());
                self.frame_timing = timing.map(|t| (self.c.doc_id, Box::new(t)));
                self.in_frame(id, move |page| page.navigate_with(request, NavKind::New));
                self.frame_timing = None;
                self.about_asker = None;
                self.nav_initiator = None;
            }
        }
    }

    /// Gives the entries of the documents that the `src` attributes of frames loaded to the documents around them.
    pub(crate) fn give_frame_timings(&mut self) {
        let ended = std::mem::take(&mut self.frame_timings);
        if ended.is_empty() {
            return;
        }
        let ended = std::cell::RefCell::new(ended);
        self.each_frame(false, |page| {
            let mine = ended.borrow_mut().extract_if(.., |e| e.0 == page.c.doc_id).collect::<Vec<_>>();
            for (_, record, failed) in mine {
                page.c.end_timing(Some(record), failed);
            }
        });
    }

    /// Records that a navigation of the current frame went to a document that the frame must not show. The page
    /// unloads the frame when it leaves the frame.
    pub(crate) fn block_frame(&mut self, url: &str, reason: &str) {
        if !self.frame_blocked.iter().any(|b| b.0 == self.frame) {
            self.frame_blocked.push((self.frame, url.to_string(), reason.to_string()));
        }
    }

    /// Tells the host and the console log that a frame shows nothing.
    fn report_block(&mut self, id: u32, url: String, reason: String) {
        self.c.log(LogLevel::Warn, format!("The page did not load {url} into a frame: {reason}."));
        self.events.push(PageEvent::FrameBlocked { url, reason });
        // A script that waits for the `load` event of the element goes on.
        self.frame_loaded.push(id);
    }

    /// Unloads the document of a frame that is not the current frame: its timers stop, the page cancels its
    /// requests, and its child frames go away. The frame shows nothing after that. A script that kept the window
    /// or a node of the document has objects that do nothing.
    pub(crate) fn unload_frame(&mut self, id: u32) {
        let children: Vec<u32> = self.c.frames.iter().filter(|f| f.parent == id).map(|f| f.id).collect();
        for child in children {
            self.destroy_frame(child);
        }
        let Some(at) = self.c.frames.iter().position(|f| f.id == id) else { return };
        self.repaint.push(self.c.frames[at].parent);
        self.frame_lists.remove(&id);
        self.sides.remove(&id);
        self.later.retain(|l| l.frame != id);
        let Some(realm) = self.c.frames[at].realm.take() else { return };
        if let Some(root) = self.c.frames[at].global_root.take() {
            self.dom.unroot(root);
        }
        let Some(entry) = dom::state_mut(&mut self.dom).frames.get_mut(&realm) else { return };
        // A script that kept a function of the document can call `eval`: the policies stay.
        let csp = entry.core.csp.clone();
        let old = std::mem::replace(&mut *entry.core, FrameCore { dead: true, frame_id: id, csp, ..Default::default() });
        if let Some(document) = dom::frame_document(&self.dom, realm) {
            self.c.fullscreen.leave |= crate::fullscreen::element_of(&self.dom, document).is_some();
            self.dom.doc_data_mut(document).shown = false;
        }
        self.c.release(old);
    }

    /// Unloads a frame and removes its record: its `iframe` element left the document.
    fn destroy_frame(&mut self, id: u32) {
        self.unload_frame(id);
        if let Some(at) = self.c.frames.iter().position(|f| f.id == id) {
            let rec = self.c.frames.remove(at);
            self.dom.unroot(rec.element_root);
        }
        self.frame_loaded.retain(|f| *f != id);
        self.frame_blocked.retain(|b| b.0 != id);
        // The session history of the frame goes away with the frame, and with it the states of its entries
        // (`navigate::HistoryState`): they are in the budget of the messages. Its steps leave the joint session
        // history, and the saved session histories of its old documents go too (`crate::joint`).
        self.sides.remove(&id);
        self.collect_saved();
    }

    /// Replaces the document of the current frame, which is not the frame of the page. The frame gets a new
    /// realm: the old window and the old document stay in the heap while a script holds them, and they do nothing.
    pub(crate) fn install_frame_document(&mut self, html: &str, url: &str) {
        let id = self.frame;
        let Some(&(_, previous_realm, _)) = self.frame_stack.last() else { return };
        let Some(at) = self.c.frames.iter().position(|f| f.id == id) else { return };
        let children: Vec<u32> = self.c.frames.iter().filter(|f| f.parent == id).map(|f| f.id).collect();
        for child in children {
            self.destroy_frame(child);
        }
        let Some(at) = self.c.frames.iter().position(|f| f.id == id).or(Some(at)) else { return };
        let asker = self.about_asker.take();
        let old_realm = self.c.realm;
        let mut old = FrameCore { dead: true, frame_id: id, csp: self.c.csp.clone(), ..Default::default() };
        self.c.swap_frame(&mut old);
        let mut csp = new_policies(&self.c.frames[at], url, asker.as_ref(), old.next_csp.take());
        let sandbox = csp.sandbox(frame_sandbox(&self.dom, &self.c, self.c.frames[at].element, self.c.frames[at].parent));
        let (doc_id, origin, origin_source, third_party) = doc_identity(&mut self.c, at, url, asker, sandbox);
        csp.set_own(&origin, origin_source.as_deref().unwrap_or(url));
        let new_core = FrameCore {
            frame_id: id,
            url: url.to_string(),
            base_url: url.to_string(),
            viewport: old.viewport,
            prefs: old.prefs,
            sandbox,
            doc_id,
            origin,
            origin_source,
            third_party,
            csp: Rc::new(csp),
            revalidate: std::mem::take(&mut self.nav.reload_commit),
            has_focus: old.has_focus,
            fallback_base: old.fallback_base.clone(),
            nav_state: old.nav_state.take(),
            navigation: std::mem::take(&mut old.navigation),
            referrer: std::mem::take(&mut old.referrer),
            referrer_policy: old.referrer_policy,
            encoding: old.encoding,
            time_origin: self.c.time.now_ms(),
            phase: Phase::Parsing,
            load_reported: false,
            style_dirty: true,
            ..Default::default()
        };
        self.c.release(old);
        // The state of the interaction has nodes of the old document.
        self.input.reset();
        self.c.fullscreen.leave |= crate::fullscreen::element_of(&self.dom, self.dom.document()).is_some();
        self.dom.document_data_mut().shown = false;
        self.dom.leave_realm(previous_realm);
        dom::sync_page(&mut self.dom, &mut self.c);
        let made = make_realm(&mut self.dom, &mut self.c, at, new_core);
        let again = self.dom.enter_realm(made.unwrap_or(old_realm));
        debug_assert_eq!(again, previous_realm);
        dom::sync_page(&mut self.dom, &mut self.c);
        let parent = self.c.frames[at].parent;
        self.repaint.push(parent);
        self.frame_lists.remove(&id);
        if made.is_none() {
            return self.block_frame(url, "the page cannot make the document of the frame");
        }
        let spare = self.c.spare();
        let mut parser = DocumentParser::new(&self.dom, spare);
        parser.push(html);
        self.c.parser = Some(parser);
        self.advance();
        // The title and the style sheets of the part of the document that is parsed.
        self.c.update_layout(&mut self.dom);
        self.c.style_dirty = true;
        self.flush_requests();
    }

    /// True if a child frame of the current frame is not complete. The `load` event of the window waits for it.
    pub(crate) fn child_frames_load(&self) -> bool {
        let me = self.frame;
        self.c.frames.iter().filter(|f| f.parent == me).any(|f| {
            (f.key.is_none() && !self.c.lazy.frames.contains(&f.element)) || self.frame_loaded.contains(&f.id)
                || self.peek(f.id, |c| c.phase != Phase::Complete || crate::page::loads_delay(&c.loads) || c.media_delays > 0).unwrap_or(false)
        })
    }

    /// True if a request of a frame is not complete, or an `iframe` element waits for its `load` event.
    pub(crate) fn frames_loading(&self) -> bool {
        if self.c.frames.is_empty() {
            return false;
        }
        !self.frame_loaded.is_empty() || dom::state(&self.dom).frames.values().any(|e| e.core.media_delays > 0 || crate::page::loads_wait(&e.core.loads) || crate::js::net::fetching(&e.core.fetches))
    }

    /// The id of the frame that sent a request.
    pub(crate) fn frame_of_request(&self, id: crate::host::RequestId) -> Option<u32> {
        if self.c.loads.contains_key(&id) || self.c.fetches.contains_key(&id) {
            return Some(self.frame);
        }
        if self.c.frames.is_empty() {
            return None;
        }
        let frames = &dom::state(&self.dom).frames;
        let owns = |realm: u16| frames.get(&realm).is_some_and(|e| e.core.loads.contains_key(&id) || e.core.fetches.contains_key(&id));
        if owns(TOP_REALM) {
            return Some(0);
        }
        self.c.frames.iter().find(|f| f.realm.is_some_and(owns)).map(|f| f.id)
    }

    // ---- The nodes that the page holds ----

    /// The nodes that the state of the frames that are not the current frame holds.
    pub(crate) fn other_held_nodes(&self) -> Vec<NodeId> {
        let mut held = Vec::new();
        if self.c.frames.is_empty() {
            return held;
        }
        for (input, _) in self.sides.values() {
            held.extend(input.nodes());
        }
        for entry in dom::state(&self.dom).frames.values() {
            let c = &entry.core;
            held.extend(crate::page::held_nodes(&c.scripts, &c.doc_sheets, &c.image_waiters, &c.resource_events, &c.actions, &c.dynamic_scripts, &c.animator, [&c.scrolled, &c.scroll_ends]));
            held.extend(c.motion.nodes());
            held.extend(c.metrics.nodes());
            held.extend(c.target);
        }
        held
    }

    /// A script of one frame can remove a node of each other frame: each frame forgets the nodes that left its document.
    pub(crate) fn forget_in_other_frames(&mut self) {
        if self.c.frames.is_empty() {
            return;
        }
        let me = self.frame;
        for id in self.frame_ids() {
            if id != me {
                self.in_frame(id, |page| page.forget_removed_nodes());
            }
        }
    }

    // ---- Navigation with a target ----

    /// Decides if a script or an element of the current frame can navigate another frame (HTML Standard,
    /// "allowed to navigate"). A frame navigates itself and the frames in it. It navigates the top frame if it has
    /// the origin of the top document, or if the user did something in it a short time ago; the `sandbox`
    /// attribute can forbid that or permit that. It navigates each other frame only if it has the origin of the
    /// document of that frame or of the document around that frame. A frame with a `sandbox` attribute navigates
    /// only itself, the frames in it, and the top frame.
    pub(crate) fn may_navigate(&self, to: u32) -> Result<(), &'static str> {
        let me = self.frame;
        if to == me || self.c.ancestors(to).contains(&me) {
            return Ok(());
        }
        let sandbox = self.c.sandbox;
        let active = self.c.hosts.clock.now() - self.c.activated <= ACTIVATION_MS;
        if to == 0 {
            if sandbox.top_navigation {
                return Err("the sandbox attribute of the frame does not allow a navigation of the top frame");
            }
            if sandbox.present {
                // `allow-top-navigation`, or `allow-top-navigation-by-user-activation`.
                return if !sandbox.top_with_activation || active { Ok(()) } else { Err("a navigation of the top frame from this frame needs an action of the user") };
            }
            let same = self.peek(0, |c| c.origin.same(&self.c.origin)).unwrap_or(false);
            return if same || active { Ok(()) } else { Err("a navigation of the top frame from a frame of another origin needs an action of the user") };
        }
        if sandbox.present {
            return Err("the sandbox attribute of the frame does not allow a navigation of this frame");
        }
        let target = self.peek(to, |c| c.origin.clone());
        let around = self.c.frames.iter().find(|f| f.id == to).map(|f| f.parent_origin.clone());
        if [target, around].into_iter().flatten().any(|o| o.same(&self.c.origin)) {
            Ok(())
        } else {
            Err("a frame of another origin cannot navigate this frame")
        }
    }

    /// Starts a navigation of another frame from the current frame, after the checks. A `javascript:` URL
    /// would run in the document of the other frame: it runs only if the two documents have the same origin.
    pub(crate) fn navigate_other(&mut self, id: u32, request: NavRequest, kind: NavKind) {
        if let Err(reason) = self.may_navigate(id) {
            self.c.log(LogLevel::Warn, format!("The page did not navigate a frame to {}: {reason}.", request.url));
            return;
        }
        // The host gets such a URL now, with the sandbox of this document: the document that asked.
        if crate::navigate::goes_to_host(&request.url, id) {
            return self.hand_to_host(request.url, HandOff::OtherScheme { top: id == 0 }, self.c.sandbox);
        }
        if crate::navigate::is_javascript(&request.url) {
            let same = self.peek(id, |c| c.origin.same(&self.c.origin)).unwrap_or(false);
            if !same {
                self.c.log(LogLevel::Warn, "The page does not run a javascript: URL in a document of another origin.".to_string());
                return;
            }
            // The policies of this document decide too: the code comes from it.
            if !self.inline_permitted(crate::csp::Inline::Navigation, &request.url, None) {
                return;
            }
            // The script runs later (`Page::run_later`), and the check runs again then.
        }
        // A frame that shows nothing gets its first document again, so that it can navigate.
        if let Some(at) = self.c.frames.iter().position(|f| f.id == id && f.realm.is_none()) {
            ensure_initial_realm(&mut self.dom, &mut self.c, at, true);
        }
        if !crate::navigate::is_javascript(&request.url) {
            self.drop_planned(id);
        }
        self.later.push(Later { frame: id, request, kind, asker: self.asker(), own: false, planned: false });
    }

    /// Starts a navigation in the frame that a target names. A target that names no frame (`_blank`, or a name
    /// that no frame has) names the current frame: the page has one view.
    pub(crate) fn navigate_target(&mut self, target: &str, request: NavRequest) {
        let frame = target_frame(&mut self.dom, &mut self.c, target);
        self.navigate_to(frame, request);
    }

    /// The same for a target that is known.
    pub(crate) fn navigate_to(&mut self, frame: Option<u32>, request: NavRequest) {
        match frame {
            Some(id) if id != self.frame => self.navigate_other(id, request, NavKind::New),
            _ => self.start_navigation(request),
        }
    }

    /// The navigation that a script asked for through the cross-origin window of a frame
    /// (`location.href = url`, `location.replace(url)`). The base URL is the base URL of the script.
    pub(crate) fn navigate_frame(&mut self, id: u32, url: &str, replace: bool) {
        let url = resolve(&self.c.base_url, url);
        let kind = if replace { NavKind::Replace } else { NavKind::New };
        if id == self.frame {
            return self.navigate_with(self.nav_request(&url), kind);
        }
        if id != 0 && !self.c.frames.iter().any(|f| f.id == id) {
            return;
        }
        self.navigate_other(id, self.nav_request(&url), kind);
    }

    /// `window.open(url, name)`: a name of a frame navigates the frame. Without such a name the host gets the
    /// URL (`PageEvent::OpenUrlRequest`) and decides: the page does not open a second view. `entry` is the sandbox
    /// of the entry document if a script of another frame called the function.
    pub(crate) fn open_window(&mut self, url: String, name: &str, entry: Option<Sandbox>) {
        let url = resolve(&self.c.base_url, &url);
        let blank = name.is_empty() || name.eq_ignore_ascii_case("_blank");
        if !blank && target_frame(&mut self.dom, &mut self.c, name).is_some() {
            self.navigate_target(name, self.nav_request(&url));
        } else {
            self.hand_to_host(url, HandOff::NewView, entry.unwrap_or(self.c.sandbox));
        }
    }

    /// Decides if a document may give a URL to the host, and gives it (`PageEvent::OpenUrlRequest`) or reports
    /// `PageEvent::FrameBlocked`. Each `OpenUrlRequest` goes through this function. `sandbox` is the sandbox of the
    /// document that asked: the current document, or the entry document of `window.open`. The host opens the URL
    /// outside of the page, so the sandbox cannot go with it:
    /// - A new view needs `allow-popups` and `allow-popups-to-escape-sandbox` (HTML Standard, "sandbox propagates
    ///   to auxiliary browsing contexts").
    /// - A URL of another scheme from a frame (HTML Standard, "hand-off to external software") needs one of
    ///   `allow-popups`, `allow-top-navigation`, and `allow-top-navigation-to-custom-protocols`, or
    ///   `allow-top-navigation-by-user-activation` with an action of the user in the document. The top frame
    ///   gives such a URL without a check: a document navigates the top frame only after `Page::may_navigate`.
    pub(crate) fn hand_to_host(&mut self, url: String, how: HandOff, sandbox: Sandbox) {
        let active = self.c.hosts.clock.now() - self.c.activated <= ACTIVATION_MS;
        let reason = match how {
            HandOff::NewView if sandbox.popups => Some("the sandbox attribute of the frame does not allow a new view"),
            HandOff::NewView if sandbox.popups_keep => Some("a new view of a sandboxed frame must keep the sandbox, and the page cannot give the sandbox to the host"),
            HandOff::OtherScheme { top: false } if sandbox.custom_protocols && (sandbox.top_navigation || !active) => {
                Some("the sandbox attribute of the frame does not allow a URL for another program")
            }
            _ => None,
        };
        match reason {
            Some(reason) => {
                self.c.log(LogLevel::Warn, format!("The page did not give {url} to the host: {reason}."));
                self.events.push(PageEvent::FrameBlocked { url, reason: reason.to_string() });
            }
            None => self.events.push(PageEvent::OpenUrlRequest { url }),
        }
    }

    // ---- Messages to a window of another origin ----

    /// Gives the current frame the messages that wait for it. A message whose target origin is not the origin of
    /// the document now is dropped. The source of the event is the window of the sender as the receiver can
    /// have it: `frame_window` makes it in the realm of the receiver.
    pub(crate) fn deliver_messages(&mut self) {
        let me = self.frame;
        if !self.c.messages.iter().any(|m| m.to == me) {
            return;
        }
        let (mine, other): (Vec<CrossMessage>, Vec<CrossMessage>) = std::mem::take(&mut self.c.messages).into_iter().partition(|m| m.to == me);
        self.c.messages = other;
        for message in mine {
            if message.target_origin.as_ref().is_some_and(|o| !o.same(&self.c.origin)) {
                continue;
            }
            self.task(move |vm| {
                let source = frame_window(vm, message.from)?;
                let (data, origin) = (vm.str(&message.data), vm.str(&message.origin));
                js::hook(vm, "crossMessage", &[data, origin, source])
            });
        }
    }

    // ---- Layout and paint ----

    /// Gives each child frame of the current frame its viewport (the content box of its `iframe` element), and
    /// updates it. Returns true if the display list of a child changed.
    pub(crate) fn update_child_frames(&mut self) -> bool {
        let me = self.frame;
        let mut changed = false;
        if self.repaint.contains(&me) {
            self.repaint.retain(|f| *f != me);
            changed = true;
        }
        let kids: Vec<(u32, NodeId)> = self.c.frames.iter().filter(|f| f.parent == me && f.realm.is_some()).map(|f| (f.id, f.element)).collect();
        if kids.is_empty() {
            return changed;
        }
        let boxes = self.boxes();
        let focus = self.dom.document_data().focus;
        let has_focus = self.c.has_focus;
        let ratio = self.c.viewport.device_pixel_ratio;
        for (id, element) in kids {
            let content = boxes.get(&element).map(|b| b.content());
            let focused = has_focus && focus == Some(element);
            let prefs = prefs_of(&self.dom, &self.c, element);
            let list = self.in_frame(id, |page| {
                if let Some(r) = content {
                    page.apply_viewport(Viewport { width: r.width.max(0.0), height: r.height.max(0.0), device_pixel_ratio: ratio });
                }
                page.set_prefs(prefs);
                if page.c.has_focus != focused {
                    page.c.has_focus = focused;
                    page.c.paint_dirty = true;
                }
                page.update().then(|| Rc::new(page.c.list.clone()))
            });
            if let Some(Some(list)) = list {
                self.frame_lists.insert(id, list);
                changed = true;
            }
        }
        changed
    }

    /// The display lists of the child frames of the current frame, by their `iframe` elements.
    pub(crate) fn child_lists(&self) -> std::collections::HashMap<NodeId, Rc<crate::paint::DisplayList>> {
        let me = self.frame;
        self.c.frames.iter().filter(|f| f.parent == me && f.realm.is_some()).filter_map(|f| Some((f.element, self.frame_lists.get(&f.id)?.clone()))).collect()
    }

    // ---- Input ----

    /// The child frame of the current frame at a point of the viewport, with its `iframe` element and the point
    /// in the viewport of the child frame.
    pub(crate) fn frame_at(&self, x: f32, y: f32) -> Option<(u32, NodeId, Point)> {
        let me = self.frame;
        if self.input.popup.is_some() || !self.c.frames.iter().any(|f| f.parent == me && f.realm.is_some()) {
            return None;
        }
        let n = self.element_at(x, y)?;
        let id = self.c.frames.iter().find(|f| f.element == n && f.parent == me && f.realm.is_some())?.id;
        let content = self.box_of(n)?.content();
        content.contains(x, y).then(|| (id, n, Point::new(x - content.x, y - content.y)))
    }

    /// The child frame of the current frame whose `iframe` element has the focus.
    pub(crate) fn focused_frame(&self) -> Option<(u32, NodeId)> {
        let focus = self.dom.document_data().focus?;
        let me = self.frame;
        self.c.frames.iter().find(|f| f.element == focus && f.parent == me && f.realm.is_some()).map(|f| (f.id, f.element))
    }

    /// Scrolls the documents around the current frame, so that the place shows that the frame scrolled to.
    pub(crate) fn show_around(&mut self) {
        let Some(mut shown) = self.c.shown.take() else { return };
        let (mut id, origin) = (self.frame, self.c.origin.clone());
        // The tree of the frames has no circle, and each step goes to the parent.
        while let Some((parent, element)) = self.c.frames.iter().find(|f| f.id == id).map(|f| (f.parent, f.element)) {
            let next = self.in_frame(parent, |page| {
                let focus = page.dom.document_data().focus == Some(element);
                let go = page.c.origin.same(&origin) || shown.around == Around::All || (shown.around == Around::Focus && focus);
                let frame = page.box_of(element).filter(|_| go)?;
                if focus {
                    // The place in the frame is more exact than the frame.
                    page.input.reveal_focus = false;
                }
                let (slot, content) = (page.dom.layout_rect(element)?, frame.content());
                let rect = shown.rect.translate(slot.x + content.x - frame.rect.x, slot.y + content.y - frame.rect.y);
                page.c.show_rect(&mut page.dom, element, rect, shown.how, shown.behavior, Intent::End, shown.around);
                Some(page.c.shown.take())
            });
            let Some(Some(Some(next))) = next else { return };
            (shown, id) = (next, parent);
        }
    }

    /// This frame or a child frame in which the pointer drags a scroll bar or a resize handle, and the place of its
    /// viewport in the viewport of this frame. For a deeper frame, the result is the child frame that contains it.
    fn part_frame(&mut self) -> Option<(u32, Point)> {
        if self.input.part.is_some() {
            return Some((self.frame, Point::default()));
        }
        if crate::guard::stack_low() {
            return None;
        }
        let id = self.child_ids().into_iter().find(|id| self.in_frame(*id, |page| page.part_frame().is_some()) == Some(true))?;
        let element = self.c.frames.iter().find(|f| f.id == id)?.element;
        let content = self.box_of(element)?.content();
        Some((id, Point::new(content.x, content.y)))
    }

    fn child_ids(&self) -> Vec<u32> {
        let me = self.frame;
        self.c.frames.iter().filter(|f| f.parent == me && f.realm.is_some()).map(|f| f.id).collect()
    }

    /// Gives an input event to the frame that it belongs to: a pointer event goes to the frame at its point, and
    /// a keyboard event goes to the frame whose `iframe` element has the focus. Returns false for a wheel event
    /// that scrolled nothing.
    pub(crate) fn route_event(&mut self, event: InputEvent) -> bool {
        // The hit test needs the layout of the current tree.
        self.update_layout();
        // An action of the user in a frame is also an action in each frame around it (`Page::may_navigate`).
        // The release of the mouse is none: the press can be in another document (HTML Standard, "activation
        // triggering input event"). A finger has its own rule (`Page::activate_frames`), and the mouse events of its tap are
        // no second action.
        if matches!(&event, InputEvent::PointerDown { .. } if self.touch.tap.is_none()) || matches!(&event, InputEvent::KeyDown { key, .. } if *key != crate::page::Key::Escape) {
            self.c.activated = self.c.hosts.clock.now();
            self.c.picker_spent = false;
            self.downloads = 0;
            self.print_spent = false;
        }
        match event {
            InputEvent::Touch { id, x, y, phase } => {
                self.touch(id, x, y, phase);
                true
            }
            // The document in which the user drags a scroll bar or a resize handle gets the events.
            InputEvent::PointerMove { x, y } | InputEvent::PointerUp { x, y, .. } if self.touch.tap.is_none() && self.part_frame().is_some() => {
                let Some((id, origin)) = self.part_frame() else { return false };
                if id == self.frame {
                    return self.handle_local(event);
                }
                let (x, y) = (x - origin.x, y - origin.y);
                let inner = match event {
                    InputEvent::PointerUp { button, .. } => InputEvent::PointerUp { x, y, button },
                    _ => InputEvent::PointerMove { x, y },
                };
                self.in_frame(id, move |page| page.route_event(inner)).unwrap_or(false)
            }
            // The element that captured the mouse gets the events, also over a child frame.
            InputEvent::PointerMove { .. } | InputEvent::PointerUp { .. } if self.touch.tap.is_none() && self.captured(MOUSE).is_some() => self.handle_local(event),
            InputEvent::PointerMove { x, y } | InputEvent::PointerDown { x, y, .. } | InputEvent::PointerUp { x, y, .. } | InputEvent::Wheel { x, y, .. } => {
                let Some((id, element, at)) = self.frame_at(x, y) else {
                    // The pointer is not in a child frame: no element of a child frame has the pointer.
                    let end = match event {
                        InputEvent::PointerMove { .. } => Some(InputEvent::PointerLeave),
                        InputEvent::PointerUp { .. } => Some(InputEvent::PointerCancel),
                        _ => None,
                    };
                    if let Some(end) = end {
                        for child in self.child_ids() {
                            let end = end.clone();
                            self.in_frame(child, move |page| page.route_event(end));
                        }
                    }
                    return self.handle_local(event);
                };
                let inner = match event.clone() {
                    InputEvent::PointerMove { .. } => {
                        self.set_hover(Some(element));
                        self.mouse_moves_over(Some(element), x, y);
                        InputEvent::PointerMove { x: at.x, y: at.y }
                    }
                    InputEvent::PointerDown { button, .. } => {
                        self.clear_validation();
                        self.focus_by_press(Some(element), false);
                        InputEvent::PointerDown { x: at.x, y: at.y, button }
                    }
                    InputEvent::PointerUp { button, .. } => {
                        // A press that started in this document ends.
                        self.pointer_cancel_default();
                        InputEvent::PointerUp { x: at.x, y: at.y, button }
                    }
                    InputEvent::Wheel { dx, dy, .. } => InputEvent::Wheel { x: at.x, y: at.y, dx, dy },
                    other => other,
                };
                let used = self.in_frame(id, move |page| page.route_event(inner)).unwrap_or(false);
                if let (false, InputEvent::Wheel { dx, dy, .. }) = (used, &event) {
                    // The frame did not scroll: the document around it scrolls.
                    return self.wheel(x, y, *dx, *dy);
                }
                true
            }
            InputEvent::PointerLeave | InputEvent::PointerCancel => {
                for child in self.child_ids() {
                    let event = event.clone();
                    self.in_frame(child, move |page| page.route_event(event));
                }
                self.handle_local(event)
            }
            InputEvent::KeyDown { .. } | InputEvent::KeyUp { .. } | InputEvent::Text(_) | InputEvent::Composition { .. } | InputEvent::CompositionEnd => {
                let Some((id, _)) = self.focused_frame() else { return self.handle_local(event) };
                self.in_frame(id, move |page| page.route_event(event));
                // The Tab key went past the last element of the frame: the focus goes on in this document.
                if let Some(backward) = self.tab_out.take() {
                    self.focus_next(backward);
                }
                true
            }
        }
    }

    /// The state for the on-screen keyboard: the text control with the focus in the frame that has the focus,
    /// in the coordinates of the viewport of the current frame.
    pub(crate) fn text_input_in_frames(&mut self) -> Option<crate::input::TextInputState> {
        let Some((id, element)) = self.focused_frame() else { return self.compute_text_input() };
        let origin = self.box_of(element)?.content();
        let mut state = self.in_frame(id, |page| page.text_input_in_frames()).flatten()?;
        state.rect = state.rect.translate(origin.x, origin.y);
        state.caret = state.caret.translate(origin.x, origin.y);
        Some(state)
    }
}
