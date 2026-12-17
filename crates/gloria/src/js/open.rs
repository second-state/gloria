//! `document.open`, `document.write`, and `document.close` (HTML Standard, section 8.4).
//!
//! A document that a page shows has its parser in `page::Core`: the text of a call is parsed in the call, and the page
//! goes on with the parser when a script with a file blocks it. Another document (`createHTMLDocument`) has its
//! parser in `DocumentData`, and its scripts do not run.

use super::events::fire;
use super::{arg, core, hook, js, string, with_core, R};
use crate::dom::{self, Dom, DomTree, NodeId, NodeKind, QuirksMode, ReadyState};
use crate::html::{DocumentParser, ParseStep};
use crate::page::{Action, Core, DocOrigin, LogLevel, Phase};
use gloria_js::{JsResult, Value, Vm};

/// The document of the code that called: its address becomes the address of the document that opens.
struct Caller {
    origin: DocOrigin,
    url: String,
    origin_source: Option<String>,
    base: String,
}

fn caller_of(vm: &Vm) -> Option<Caller> {
    // The two kinds of state have the same fields.
    macro_rules! facts {
        ($c:expr) => {
            Caller { origin: $c.origin.clone(), url: $c.url.clone(), origin_source: $c.origin_source.clone(), base: $c.base_url.clone() }
        };
    }
    let state = dom::state(vm);
    match vm.cross_realm_caller().filter(|r| *r != state.current) {
        Some(realm) => state.frames.get(&realm).filter(|e| !e.core.dead).map(|e| facts!(e.core)),
        None => state.page.as_ref().filter(|c| !c.dead).map(|c| facts!(c)),
    }
}

/// Runs `f` in the realm of a document. The second argument of `f` is the caller, or `None` for a document that no page
/// shows. The result is the name of an exception, or an empty string.
fn in_document(vm: &mut Vm, args: &[Value], f: impl FnOnce(&mut Vm, NodeId, Option<Caller>) -> JsResult<()>) -> R {
    let document = super::node::this_doc(vm, arg(args, 0))?;
    if !vm.doc_data(document).html {
        return Ok(vm.str("InvalidStateError"));
    }
    let caller = caller_of(vm);
    let frame = with_core(vm, |vm, c| crate::frames::frame_of_document(vm, c, document).and_then(|id| c.realm_of(id)));
    match frame {
        // The document of the script went away. It changes no document that a page shows.
        None if dom::is_shown_document(vm, document) => Ok(Value::UNDEFINED),
        None | Some(None) => f(vm, document, None).map(|_| Value::UNDEFINED),
        Some(Some(realm)) => {
            let Some(caller) = caller else { return Ok(Value::UNDEFINED) };
            let from = vm.enter_realm(realm);
            let result = match core(vm).is_some_and(|c| !c.dead && c.origin.same(&caller.origin)) {
                true => f(vm, document, Some(caller)).map(|_| Value::UNDEFINED),
                false => Ok(vm.str("SecurityError")),
            };
            vm.leave_realm(from);
            result
        }
    }
}

/// `$.docOpen(document)`.
fn doc_open(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    in_document(vm, args, |vm, document, caller| match caller {
        Some(caller) => open(vm, document, &caller).map(|_| ()),
        None => open_loose(vm, document),
    })
}

/// `$.docWrite(document, text)`.
fn doc_write(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let text = string(vm, arg(args, 1))?;
    vm.tick(text.len() as u64 / 32)?;
    in_document(vm, args, |vm, document, caller| match caller {
        Some(caller) => write(vm, document, &caller, &text),
        None => write_loose(vm, document, &text),
    })
}

/// `$.docClose(document)`.
fn doc_close(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    in_document(vm, args, |vm, document, caller| {
        if caller.is_none() {
            return close_loose(vm, document);
        }
        let Some(parser) = core(vm).and_then(|c| c.parser.as_mut()).filter(|p| p.is_open()) else { return Ok(()) };
        parser.close();
        if parser.is_open() { Ok(()) } else { complete(vm, document) }
    })
}

/// Removes the listeners and the event handlers of the window, of the document, and of each node in it.
fn erase_listeners(vm: &mut Vm, document: NodeId, window: bool) -> JsResult<()> {
    let nodes = vm.composed_descendants(document);
    vm.tick(nodes.len() as u64)?;
    let window = window.then(|| Value::obj(vm.realm.global));
    for target in nodes.iter().chain([&document]).map(|n| n.value()).chain(window) {
        if dom::js_data(vm, target).is_some_and(|d| !d.listeners.is_empty()) {
            for listener in dom::js_data_mut(vm, target).map(|d| std::mem::take(&mut d.listeners)).unwrap_or_default() {
                // A dispatch that runs now has a copy of the list.
                listener.removed.set(true);
            }
        }
    }
    // An event handler attribute gives no handler again.
    for n in nodes {
        super::events::drop_handler_attributes(vm, n);
    }
    Ok(())
}

/// Removes the content of a document that opens.
fn clear(vm: &mut Vm, document: NodeId) -> JsResult<()> {
    vm.doc_data_mut(document).parser_nodes.clear();
    super::node::replace_all(vm, document, None)?;
    vm.set_quirks_mode_of(document, QuirksMode::NoQuirks);
    vm.doc_data_mut(document).ready_state = ReadyState::Loading;
    Ok(())
}

/// The document open steps for the document of the current realm. False: the call has no effect.
fn open(vm: &mut Vm, document: NodeId, caller: &Caller) -> JsResult<bool> {
    let may = core(vm).is_some_and(|c| !c.ignore_opens && !c.parser.as_ref().is_some_and(|p| p.script_runs()));
    if !may {
        return Ok(false);
    }
    erase_listeners(vm, document, true)?;
    if let Some(c) = core(vm) {
        c.forget_parse();
        if !matches!(c.actions.back(), Some(Action::EndNavigation)) {
            c.actions.push_back(Action::EndNavigation);
        }
    }
    clear(vm, document)?;
    with_core(vm, |vm, c| {
        take_address(c, caller);
        // The frame shows this document: the page does not load the file of the `iframe` element.
        let me = c.frame_id;
        if let Some(f) = c.frames.iter_mut().find(|f| f.id == me) {
            f.key = Some((vm.attr(f.element, "src").map(str::to_string), vm.attr(f.element, "srcdoc").map(str::to_string)));
        }
        // The first document of a frame makes no shadow root from a `template` element, as in Chrome.
        let loaded = c.reload_url.as_ref().map_or(&c.url, |(_, loaded)| loaded);
        let mut parser = DocumentParser::opened(document, !c.sandbox.scripts, loaded != "about:blank");
        parser.set_spare(c.spare());
        c.parser = Some(parser);
    });
    Ok(true)
}

/// Gives the document of a frame the address of the caller. The origin is the same. The session history keeps its entry,
/// and a reload loads the file of that entry. The document of the top frame keeps its address, because the host
/// shows it.
fn take_address(c: &mut Core, caller: &Caller) {
    let url = crate::frames::without_fragment(&caller.url).to_string();
    if c.frame_id == 0 || crate::frames::without_fragment(&c.url) == url {
        return;
    }
    let loaded = match c.reload_url.take() {
        Some((shown, loaded)) if shown == c.url => loaded,
        _ => c.url.clone(),
    };
    c.reload_url = Some((url.clone(), loaded));
    if url.starts_with("about:") {
        c.fallback_base = Some(caller.base.clone());
    }
    c.base_url = if url.starts_with("about:") { caller.base.clone() } else { url.clone() };
    c.url = url;
    c.origin_source = caller.origin_source.clone();
}

/// The document write steps for the document of the current realm: the parser reads the text before the call returns, so
/// the script sees the new nodes. An inline script in the text runs in the call. A script with `src` in the text stops
/// the parser: it reads the rest of the text after the page ran that script.
fn write(vm: &mut Vm, document: NodeId, caller: &Caller, text: &str) -> JsResult<()> {
    let Some(c) = core(vm) else { return Ok(()) };
    if !c.parser.as_ref().is_some_and(|p| p.in_script()) {
        if c.ignore_writes > 0 {
            c.log(LogLevel::Warn, "document.write did nothing: a script that loaded after the parser cannot write into a document that is not open.".to_string());
            return Ok(());
        }
        if !open(vm, document, caller)? {
            return Ok(());
        }
    }
    let foreign = crate::frames::foreign_document(vm);
    let Some(c) = core(vm) else { return Ok(()) };
    let opens = c.opens;
    let budget = c.workers.memory.clone();
    let Some(parser) = c.parser.as_mut() else { return Ok(()) };
    if !parser.hold(&budget, text.len(), foreign) {
        c.log(LogLevel::Error, "document.write did nothing: the page has no memory for the text.".to_string());
        return Ok(());
    }
    parser.write(text);
    let was_open = parser.is_open();
    loop {
        // The parser leaves the state of the page for the step: the step changes the tree through the VM.
        let Some(mut parser) = core(vm).and_then(|c| c.parser.take()) else { break };
        parser.observe(js(vm).observing);
        let script = parser.step_written(vm);
        let changes = parser.take_changes();
        let mut waits = script.map(|s| kind_of(vm, s));
        // A script without a file waits for the style sheets of the text too.
        let inline = script.is_some_and(|s| matches!(waits, Some(Wait::Now)) && vm.is_connected(s) && !vm.has_attr(s, "src"));
        if inline && with_core(vm, |vm, c| c.sheets_block_scripts(vm)).unwrap_or(false) {
            waits = Some(Wait::Blocks);
        }
        // The text of a script that the parser made is in a text that Trusted Types permitted.
        if let Some(s) = script {
            super::trusted::trust_script(vm, s);
        }
        match (script, waits) {
            (Some(s), Some(Wait::Blocks)) => parser.block_on(s),
            (Some(_), Some(Wait::Now)) => parser.enter_script(),
            _ => {}
        }
        if let Some(c) = core(vm) {
            c.parser = Some(parser);
            if let (Some(s), Some(Wait::Later)) = (script, waits) {
                c.dynamic_scripts.push_back(s);
            }
        }
        super::node::parser_records(vm, changes)?;
        // The parser runs no script: the new custom elements get their constructors now.
        if js(vm).custom {
            hook(vm, "upgradeDocument", &[])?;
        }
        match waits {
            Some(Wait::Later) => continue,
            Some(Wait::Now) => {}
            Some(Wait::Blocks) | None => break,
        }
        let result = super::window::prepare_script(vm, script.expect("a script waits"));
        if let Some(p) = core(vm).filter(|c| c.opens == opens).and_then(|c| c.parser.as_mut()) {
            p.leave_script();
        }
        result?;
    }
    let Some(c) = core(vm).filter(|c| c.opens == opens) else { return Ok(()) };
    let Some(parser) = c.parser.as_mut() else { return Ok(()) };
    parser.hold(&budget, 0, foreign);
    parser.end_open();
    if was_open && !parser.is_open() { complete(vm, document) } else { Ok(()) }
}

/// What the parser does at a script of the text.
#[derive(Clone, Copy)]
enum Wait {
    /// The script runs in the call, or it does not run.
    Now,
    /// The parser waits for the file of the script.
    Blocks,
    /// The page starts the script after the task, and the parser goes on (`defer`, `async`, and a module).
    Later,
}

fn kind_of(vm: &Dom, script: NodeId) -> Wait {
    let ty = vm.attr(script, "type").map(|t| t.trim_ascii().to_ascii_lowercase());
    let classic = ty.as_deref().is_none_or(|t| t.is_empty() || crate::net::mime::is_javascript_mime_type_essence_match(t));
    let module = ty.as_deref() == Some("module");
    let file = vm.has_attr(script, "src");
    if !vm.is_connected(script) || vm.kind(script) != NodeKind::Element {
        Wait::Now
    } else if module || (classic && file && (vm.has_attr(script, "async") || vm.has_attr(script, "defer"))) {
        Wait::Later
    } else if classic && file && !vm.has_attr(script, "nomodule") {
        Wait::Blocks
    } else {
        Wait::Now
    }
}

/// The end of a document that `document.close` closed. The events come in the call if the document waits for nothing. Else
/// the page goes on after the task (`Page::advance`).
fn complete(vm: &mut Vm, document: NodeId) -> JsResult<()> {
    let Some(c) = core(vm) else { return Ok(()) };
    let ready = c.phase == Phase::Parsing && !c.waits_for_script() && c.parser.as_ref().is_some_and(|p| !p.in_script() && !p.is_blocked());
    let Some(mut parser) = c.parser.take_if(|_| ready) else { return Ok(()) };
    let opens = c.opens;
    // The parser read all the text before `document.close` ended it.
    parser.end(vm);
    let spare = parser.into_spare();
    let Some(c) = core(vm) else { return Ok(()) };
    c.keep_spare(spare);
    c.phase = Phase::Deferred;
    if js(vm).custom {
        hook(vm, "upgradeDocument", &[])?;
    }
    vm.doc_data_mut(document).ready_state = ReadyState::Interactive;
    let window = Value::obj(vm.realm.global);
    let same = |vm: &mut Vm, phase: Phase| core(vm).is_some_and(|c| c.opens == opens && c.phase == phase);
    fire(vm, document.value(), "Event", "readystatechange", false, false, false)?;
    let Some(c) = core(vm).filter(|c| c.opens == opens && c.phase == Phase::Deferred) else { return Ok(()) };
    if !c.no_script_waits() {
        return Ok(());
    }
    c.phase = Phase::Settling;
    vm.doc_data_mut(document).parser_nodes.clear();
    fire(vm, document.value(), "Event", "DOMContentLoaded", true, false, false)?;
    if !same(vm, Phase::Settling) {
        return Ok(());
    }
    // The style can name more resources.
    let has_frames = !vm.composed_elements(document, |e| e.is_html("iframe")).is_empty();
    if has_frames || !with_core(vm, |vm, c| c.settled(vm)).unwrap_or(false) {
        return Ok(());
    }
    let Some(c) = core(vm) else { return Ok(()) };
    c.phase = Phase::Complete;
    c.fonts_changed = true;
    vm.doc_data_mut(document).ready_state = ReadyState::Complete;
    fire(vm, document.value(), "Event", "readystatechange", false, false, false)?;
    if !same(vm, Phase::Complete) {
        return Ok(());
    }
    for kind in ["load", "pageshow"] {
        fire(vm, window, "Event", kind, false, false, false)?;
        if !same(vm, Phase::Complete) {
            return Ok(());
        }
    }
    let Some(c) = core(vm) else { return Ok(()) };
    if c.print_asked {
        c.actions.push_back(Action::Print);
    }
    frame_load(vm)
}

/// Dispatches `load` at the `iframe` element of the document. The page does it after the task if the document around the
/// frame has another origin: its listener must not run in a call of this document.
fn frame_load(vm: &mut Vm) -> JsResult<()> {
    let Some(c) = core(vm) else { return Ok(()) };
    if c.frame_id == 0 || std::mem::replace(&mut c.load_reported, true) {
        return Ok(());
    }
    let (me, origin) = (c.frame_id, c.origin.clone());
    let around = c.frames.iter().find(|f| f.id == me).map(|f| (f.element, f.parent));
    let Some((element, realm)) = around.and_then(|(element, parent)| Some((element, c.realm_of(parent)?))) else { return Ok(()) };
    if !vm.is_connected(element) {
        return Ok(());
    }
    let from = vm.enter_realm(realm);
    let same = core(vm).is_some_and(|c| !c.dead && c.origin.same(&origin));
    let result = if same { fire(vm, element.value(), "Event", "load", false, false, false) } else { Ok(true) };
    vm.leave_realm(from);
    if let Some(c) = core(vm).filter(|_| !same) {
        c.report_load = true;
    }
    result.map(|_| ())
}

// ---- A document that no page shows ----

/// Gives the parser the spare VM of the page for `f`. The parser does not keep it: a script can make many such documents.
fn with_spare(vm: &mut Vm, parser: &mut DocumentParser, f: impl FnOnce(&mut Vm, &mut DocumentParser)) {
    parser.set_spare(core(vm).map_or_else(|| Box::new(Vm::new()), |c| c.spare()));
    f(vm, parser);
    if let (Some(spare), Some(c)) = (parser.take_spare(), core(vm)) {
        c.keep_spare(spare);
    }
}

fn open_loose(vm: &mut Vm, document: NodeId) -> JsResult<()> {
    erase_listeners(vm, document, false)?;
    vm.doc_data_mut(document).opened = None;
    clear(vm, document)?;
    let parser = DocumentParser::opened(document, false, false);
    vm.doc_data_mut(document).opened = Some(Box::new(parser));
    Ok(())
}

fn write_loose(vm: &mut Vm, document: NodeId, text: &str) -> JsResult<()> {
    if vm.doc_data(document).opened.is_none() {
        open_loose(vm, document)?;
    }
    let budget = core(vm).map(|c| c.workers.memory.clone());
    let foreign = crate::frames::foreign_document(vm);
    let Some(mut parser) = vm.doc_data_mut(document).opened.take() else { return Ok(()) };
    let mut changes = Vec::new();
    if budget.as_ref().is_none_or(|b| parser.hold(b, text.len(), foreign)) {
        parser.write(text);
        parser.observe(js(vm).observing);
        with_spare(vm, &mut parser, |vm, parser| while let ParseStep::Script(_) = parser.step(vm) {});
        changes = parser.take_changes();
        budget.inspect(|b| {
            parser.hold(b, 0, foreign);
        });
    }
    vm.doc_data_mut(document).opened = Some(parser);
    super::node::parser_records(vm, changes)
}

fn close_loose(vm: &mut Vm, document: NodeId) -> JsResult<()> {
    if let Some(mut parser) = vm.doc_data_mut(document).opened.take() {
        with_spare(vm, &mut parser, |vm, parser| parser.end(vm));
        let data = vm.doc_data_mut(document);
        data.parser_nodes.clear();
        data.ready_state = ReadyState::Complete;
    }
    Ok(())
}

pub(super) fn install_internal(vm: &mut Vm, internal: gloria_js::ObjId) {
    for (name, length, f) in [("docOpen", 1, doc_open as gloria_js::NativeFn), ("docWrite", 2, doc_write), ("docClose", 1, doc_close)] {
        vm.method(internal, name, length, f);
    }
}
