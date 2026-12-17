//! Trusted Types (<https://w3c.github.io/trusted-types/>): the trusted values and the check of each sink
//! (docs/browser-design.md, section 9, "Trusted Types"; `trusted.js` has the policies).
//!
//! A sink is a member that gives a text of a script to the parser of HTML, to the engine, or to a load of a script.
//! The directive `require-trusted-types-for` of a policy forbids strings in the sinks. `required` reads the
//! policies of `page::Core` and of the document of the element. Without the directive, a sink converts its value
//! to a string as before.

use super::{arg, core, define, js, string, R};
use crate::csp::Policies;
use crate::dom::{self, DomTree, NodeId};
use gloria_js::heap::{HostObject, Tracer};
use gloria_js::interp::ErrorType;
use gloria_js::{CodeMaker, CodeString, JsResult, ObjId, Value, Vm};
use std::collections::HashMap;
use std::rc::Rc;

/// The type of a trusted value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Html,
    Script,
    ScriptUrl,
}

impl Kind {
    const ALL: [Kind; 3] = [Kind::Html, Kind::Script, Kind::ScriptUrl];

    /// The name of the interface.
    fn name(self) -> &'static str {
        ["TrustedHTML", "TrustedScript", "TrustedScriptURL"][self as usize]
    }
}

/// The host data of a trusted value. No function changes it.
struct Trusted {
    kind: Kind,
    /// A JavaScript string.
    text: Value,
}

impl HostObject for Trusted {
    fn trace(&self, tracer: &mut Tracer) {
        tracer.mark(self.text);
    }
}

/// The event handler content attributes: the names of `globalHandlers` and `windowHandlers` in `dom.js`, and of the
/// handlers that other files add to elements. `tests/trusted_types.rs` compares the list with the interfaces.
pub(crate) const HANDLERS: &[&str] = &[
    "onabort", "onafterprint", "onanimationcancel", "onanimationend", "onanimationiteration", "onanimationstart", "onauxclick", "onbeforecopy", "onbeforecut", "onbeforeinput",
    "onbeforematch", "onbeforepaste", "onbeforeprint", "onbeforetoggle", "onbeforeunload", "onbegin", "onblur", "oncancel", "oncanplay", "oncanplaythrough", "onchange", "onclick", "onclose",
    "oncommand", "oncontextlost", "oncontextmenu", "oncontextrestored", "oncopy", "oncuechange", "oncut", "ondblclick", "ondrag", "ondragend", "ondragenter", "ondragleave",
    "ondragover", "ondragstart", "ondrop", "ondurationchange", "onemptied", "onencrypted", "onend", "onended", "onerror", "onfocus", "onfocusin", "onfocusout", "onformdata",
    "onfullscreenchange", "onfullscreenerror", "ongotpointercapture", "onhashchange", "oninput", "oninvalid", "onkeydown", "onkeypress", "onkeyup", "onlanguagechange", "onload",
    "onloadeddata", "onloadedmetadata", "onloadstart", "onlostpointercapture", "onmessage", "onmessageerror", "onmousedown", "onmouseenter", "onmouseleave", "onmousemove",
    "onmouseout", "onmouseover", "onmouseup", "onmousewheel", "onoffline", "ononline", "onpagehide", "onpageshow", "onpaste", "onpause", "onplay", "onplaying",
    "onpointercancel", "onpointerdown", "onpointerenter", "onpointerleave", "onpointermove", "onpointerout", "onpointerover", "onpointerrawupdate", "onpointerup",
    "onpopstate", "onprogress", "onratechange", "onrejectionhandled", "onrepeat", "onreset", "onresize", "onscroll", "onscrollend", "onscrollsnapchange", "onscrollsnapchanging",
    "onsearch", "onsecuritypolicyviolation", "onseeked", "onseeking", "onselect", "onselectionchange", "onselectstart", "onslotchange", "onstalled", "onstorage", "onsubmit",
    "onsuspend", "ontimeupdate", "ontoggle", "ontouchcancel", "ontouchend", "ontouchmove", "ontouchstart", "ontransitioncancel", "ontransitionend", "ontransitionrun",
    "ontransitionstart", "onunhandledrejection", "onunload", "onvolumechange", "onwaiting", "onwaitingforkey", "onwebkitanimationend", "onwebkitanimationiteration",
    "onwebkitanimationstart", "onwebkitfullscreenchange", "onwebkitfullscreenerror", "onwebkittransitionend", "onwheel",
];

/// True if `name` is an event handler content attribute. No other attribute is a script.
pub(crate) fn is_handler(name: &str) -> bool {
    name.starts_with("on") && HANDLERS.binary_search(&name).is_ok()
}

const XLINK: &str = "http://www.w3.org/1999/xlink";

/// A row for a property or for an attribute of an HTML element: the local name, the interface, the property, and the
/// kind. The attribute has the name of the property in lower case, if `ATTRIBUTES` says that it is a sink.
const PROPERTIES: &[(&str, &str, &str, Kind)] = &[
    ("embed", "HTMLEmbedElement", "src", Kind::ScriptUrl),
    ("iframe", "HTMLIFrameElement", "srcdoc", Kind::Html),
    ("object", "HTMLObjectElement", "codeBase", Kind::ScriptUrl),
    ("object", "HTMLObjectElement", "data", Kind::ScriptUrl),
    ("script", "HTMLScriptElement", "innerText", Kind::Script),
    ("script", "HTMLScriptElement", "src", Kind::ScriptUrl),
    ("script", "HTMLScriptElement", "text", Kind::Script),
    ("script", "HTMLScriptElement", "textContent", Kind::Script),
];

/// The content attributes of `PROPERTIES` (in lower case).
const ATTRIBUTES: &[&str] = &["src", "srcdoc", "codebase", "data"];

/// "Get Trusted Type data for attribute": the kind and the interface of the sink. `element` is the namespace and the
/// local name of the element.
fn attribute_kind(element: (&str, &str), ns: &str, local: &str) -> Option<(Kind, &'static str)> {
    let (html, svg, math) = (&*html5ever::ns!(html), &*html5ever::ns!(svg), &*html5ever::ns!(mathml));
    if element.0 == svg && element.1 == "script" && local == "href" && (ns.is_empty() || ns == XLINK) {
        return Some((Kind::ScriptUrl, "SVGScriptElement"));
    }
    if !ns.is_empty() || ![html, svg, math].contains(&element.0) {
        return None;
    }
    if is_handler(local) {
        return Some((Kind::Script, "Element"));
    }
    if element.0 != html || !ATTRIBUTES.contains(&local) {
        return None;
    }
    PROPERTIES.iter().find(|p| p.0 == element.1 && p.2.eq_ignore_ascii_case(local)).map(|p| (p.3, p.1))
}

/// "Get Trusted Type for property".
fn property_kind(element: (&str, &str), name: &str) -> Option<Kind> {
    if matches!(name, "innerHTML" | "outerHTML") {
        return Some(Kind::Html);
    }
    if element.0 == &*html5ever::ns!(svg) {
        return (element.1 == "script" && name == "href").then_some(Kind::ScriptUrl);
    }
    (element.0 == &*html5ever::ns!(html)).then(|| PROPERTIES.iter().find(|p| p.0 == element.1 && p.2 == name).map(|p| p.3))?
}

// ---- The check ----

/// The value that a script gave to a sink, after the conversion of Web IDL.
pub(crate) enum Input {
    Trusted(Kind, String),
    Text(String),
}

impl Input {
    /// `null_is_empty`: the argument has `[LegacyNullToEmptyString]`.
    pub(crate) fn read(vm: &mut Vm, v: Value, null_is_empty: bool) -> JsResult<Input> {
        if null_is_empty && v.is_null() {
            return Ok(Input::Text(String::new()));
        }
        // The text of a trusted value comes from the host data. `toString` of a script has no effect.
        match vm.host_data::<Trusted>(v).map(|t| (t.kind, t.text)) {
            Some((kind, text)) => Ok(Input::Trusted(kind, string(vm, text)?)),
            None => Ok(Input::Text(string(vm, v)?)),
        }
    }

    pub(crate) fn into_text(self) -> String {
        match self {
            Input::Trusted(_, text) | Input::Text(text) => text,
        }
    }
}

/// The policies that a sink must ask.
type Lists = Vec<Rc<Policies>>;

/// The policies of the current document or worker, and of the document of the element, if one of them has
/// `require-trusted-types-for`. `None`: the sink accepts each string. A document that the page unloaded keeps its
/// policies. The documents that a script made have no policies of their own.
fn required(vm: &Vm, node: Option<NodeId>) -> Option<Lists> {
    let mine = dom::state(vm).page.as_deref().map(|c| &c.csp);
    let of_node = node.and_then(|n| vm.owner_document(n)).map(|d| &vm.doc_data(d).csp).filter(|c| !mine.is_some_and(|m| Rc::ptr_eq(m, c)));
    let lists: Lists = [mine, of_node].into_iter().flatten().filter(|c| c.trusted_types()).cloned().collect();
    (!lists.is_empty()).then_some(lists)
}

/// True if the sinks of an element need a trusted value.
pub(crate) fn active(vm: &Vm, node: NodeId) -> bool {
    required(vm, Some(node)).is_some()
}

/// The answer for a string in a sink that needs a trusted value.
enum Answer {
    /// The text that the sink uses: the text of the default policy, or the same text if the policies only report.
    Use(String),
    /// The sink must not use the text. `policy`: 0 if there is no default policy, 1 if it has no function for the
    /// kind, 2 if its function gave null.
    Refused { policy: u8 },
}

/// "Process value with a default policy", and "Should sink type mismatch violation be blocked by CSP?". The error is the
/// exception of the function of the default policy.
fn ask(vm: &mut Vm, lists: &Lists, kind: Kind, text: String, sink: &str) -> JsResult<Answer> {
    let args = [Value::int(kind as i32), vm.str(&text), vm.str(sink)];
    let given = super::hook(vm, "trustedDefault", &args)?;
    if given.is_string() {
        return Ok(Answer::Use(string(vm, given)?));
    }
    let policy = given.as_int().unwrap_or(0) as u8;
    // The text of a new function has a start that is always the same: the report does not show it.
    let starts = ["(function anonymous", "(function* anonymous", "(async function anonymous", "(async function* anonymous"];
    let shown = starts.iter().filter(|_| sink == "Function").find_map(|s| text.strip_prefix(s)).unwrap_or(&text);
    let pos = vm.current_pos();
    let mut refused = false;
    for csp in lists {
        let hits = csp.trusted_hits(sink, shown);
        refused |= crate::csp::blocks(&hits);
        if let Some(c) = core(vm) {
            let home = c.home();
            c.report(home, hits, "trusted-types-sink", pos.clone(), &format!("use a string in the sink '{sink}'"));
        }
    }
    Ok(if refused { Answer::Refused { policy } } else { Answer::Use(text) })
}

/// "Get Trusted Type compliant string". `node` is the element or the document of the sink. The call can run a
/// script of the page (the default policy): the caller checks its nodes after it.
pub(crate) fn comply(vm: &mut Vm, kind: Kind, input: Input, sink: &str, node: Option<NodeId>) -> JsResult<String> {
    let Some(lists) = required(vm, node) else { return Ok(input.into_text()) };
    let text = match input {
        Input::Trusted(k, text) if k == kind => return Ok(text),
        other => other.into_text(),
    };
    match ask(vm, &lists, kind, text, sink)? {
        Answer::Use(text) => Ok(text),
        Answer::Refused { policy } => {
            let name = kind.name();
            let why = match policy {
                0 => String::new(),
                1 => format!(" and no 'default' policy for '{name}' has been defined"),
                _ => " and the 'default' policy failed to execute".to_string(),
            };
            vm.type_err(&format!("{sink}: this document requires '{name}' assignment{why}"))
        }
    }
}

/// `comply` for the value of a script.
pub(crate) fn accept(vm: &mut Vm, kind: Kind, v: Value, null_is_empty: bool, sink: &str, node: Option<NodeId>) -> JsResult<String> {
    let input = Input::read(vm, v, null_is_empty)?;
    comply(vm, kind, input, sink, node)
}

/// "Get Trusted Type compliant attribute value": the text for the attribute `local` with the namespace `ns`.
pub(crate) fn attribute(vm: &mut Vm, el: NodeId, ns: &str, local: &str, input: Input) -> JsResult<String> {
    attribute_for(vm, el, ns, local, local, input)
}

/// The text for the property `name` that reflects the attribute `attr`.
pub(crate) fn property(vm: &mut Vm, el: NodeId, name: &str, attr: &str, input: Input) -> JsResult<String> {
    attribute_for(vm, el, "", attr, name, input)
}

/// `shown`: the name in the report.
fn attribute_for(vm: &mut Vm, el: NodeId, ns: &str, local: &str, shown: &str, input: Input) -> JsResult<String> {
    if required(vm, Some(el)).is_none() {
        return Ok(input.into_text());
    }
    let sink = vm.element(el).and_then(|e| attribute_kind((&e.name.ns, &e.name.local), ns, local));
    match sink {
        Some((kind, interface)) => comply(vm, kind, input, &format!("{interface} {shown}"), Some(el)),
        None => Ok(input.into_text()),
    }
}

// ---- The text of a script element ----

/// The text of a script element came from a trusted value, from the default policy, or from the parser. The element
/// keeps a digest of it, so that `script_text` finds a later change. A page without the directive does no work.
pub(crate) fn trust_script(vm: &mut Vm, script: NodeId) {
    if required(vm, Some(script)).is_some() {
        let digest = super::digest::digest(super::digest::Algorithm::Sha256, vm.text_content(script).as_bytes());
        vm.set_trusted_script(script, digest);
    }
}

/// "Prepare the script text" (HTML Standard): the text of a script element that a script put into the document. `None`:
/// the script must not run. The text of the result is different from the text of the element if the default policy
/// changed it. An exception of the default policy is not reported, as in Chrome.
pub(crate) fn script_text(vm: &mut Vm, script: NodeId) -> JsResult<Option<String>> {
    let text = vm.text_content(script);
    let Some(lists) = required(vm, Some(script)) else { return Ok(Some(text)) };
    let trusted = vm.element(script).and_then(|e| e.policy.script_digest()).map_or(text.is_empty(), |d| d == super::digest::digest(super::digest::Algorithm::Sha256, text.as_bytes()));
    if trusted {
        return Ok(Some(text));
    }
    used(vm, &lists, text, "HTMLScriptElement text")
}

/// The text that the page can run, or `None`. Only a fatal error of the engine (a limit) is an error.
fn used(vm: &mut Vm, lists: &Lists, text: String, sink: &str) -> JsResult<Option<String>> {
    match ask(vm, lists, Kind::Script, text, sink) {
        Ok(Answer::Use(text)) => Ok(Some(text)),
        Err(e) if vm.fatal.is_some() => Err(e),
        _ => Ok(None),
    }
}

/// The text of a `javascript:` URL after its percent decoding. `None`: the page does not run it.
pub(crate) fn url_script(vm: &mut Vm, text: String) -> JsResult<Option<String>> {
    match required(vm, None) {
        Some(lists) => used(vm, &lists, text, "Location href"),
        None => Ok(Some(text)),
    }
}

// ---- Strings that become code ----

/// The hook of the engine for an object that is code (`Vm::set_code_object_hook`).
pub(crate) fn code_of_object(vm: &Vm, v: Value) -> Option<Value> {
    vm.host_data::<Trusted>(v).filter(|t| t.kind == Kind::Script).map(|t| t.text)
}

/// The part of `policy::compile_strings` for Trusted Types (CSP, "EnsureCSPDoesNotBlockStringCompilation"). The default
/// policy can only permit a string: code of another text does not run.
pub(crate) fn check_code(vm: &mut Vm, code: &CodeString) -> JsResult<()> {
    if code.trusted {
        return Ok(());
    }
    let Some(lists) = required(vm, None) else { return Ok(()) };
    let (text, sink) = match code.maker {
        CodeMaker::Function => (format!("({})", code.text), "Function"),
        CodeMaker::Eval | CodeMaker::ShadowRealm => (code.text.to_string(), "eval"),
    };
    match ask(vm, &lists, Kind::Script, text.clone(), sink) {
        Ok(Answer::Use(used)) if used == text => Ok(()),
        // The limits of the page (steps, memory) are not exceptions of the policy.
        Err(e) if vm.fatal.is_some() => Err(e),
        _ => vm.throw(ErrorType::Eval, "The page does not use a string as code: this document requires a 'TrustedScript'"),
    }
}

// ---- The functions of the bindings ----

fn kind_arg(vm: &mut Vm, v: Value) -> JsResult<Kind> {
    match v.as_int().and_then(|i| Kind::ALL.get(i as usize)) {
        Some(kind) => Ok(*kind),
        None => vm.type_err("not a kind of a trusted value"),
    }
}

/// `$.trusted(kind, value, sink, node)`: the text for a sink that is a function of the bindings. The bindings call
/// it in the place of `str`.
fn trusted(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let v = arg(args, 1);
    let node = NodeId::from_value(vm, arg(args, 3));
    if required(vm, node).is_none() && v.is_string() {
        return Ok(v);
    }
    let kind = kind_arg(vm, arg(args, 0))?;
    let input = vm.in_script_view(|vm| Input::read(vm, v, false))?;
    let sink = string(vm, arg(args, 2))?;
    let text = comply(vm, kind, input, &sink, node)?;
    Ok(vm.str(&text))
}

/// `$.trustedAttribute(element, name, value)`: the text for an attribute without a namespace.
fn trusted_attribute(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let el = super::node_arg(vm, arg(args, 0))?;
    let name = string(vm, arg(args, 1))?;
    let v = arg(args, 2);
    let input = vm.in_script_view(|vm| Input::read(vm, v, false))?;
    let text = attribute(vm, el, "", &name, input)?;
    Ok(vm.str(&text))
}

/// `$.trustedMake(kind, text)`: a new trusted value. Only a policy calls it, and the timers for the text that they checked.
fn trusted_make(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let kind = kind_arg(vm, arg(args, 0))?;
    let text = vm.to_str(arg(args, 1))?;
    let proto = js(vm).proto(kind.name());
    Ok(Value::obj(vm.new_host_object(proto, Box::new(Trusted { kind, text }))))
}

/// `$.trustedKind(value)`: the number of the kind of a trusted value, or -1.
fn trusted_kind(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    Ok(Value::int(vm.host_data::<Trusted>(arg(args, 0)).map_or(-1, |t| t.kind as i32)))
}

/// `$.trustedPolicy(name)`: "Should Trusted Type policy creation be blocked by CSP?". The function throws if the page
/// does not permit the policy, and it keeps the name.
fn trusted_policy(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let name = string(vm, arg(args, 0))?;
    let Some(csp) = dom::state(vm).page.as_deref().map(|c| c.csp.clone()) else { return Ok(Value::UNDEFINED) };
    let again = csp.has_policy_name(&name);
    let hits = csp.policy_name_hits(&name);
    let refused = crate::csp::blocks(&hits);
    let pos = vm.current_pos();
    if let Some(c) = core(vm).filter(|_| !hits.is_empty()) {
        let home = c.home();
        let mut shown = name.clone();
        crate::page::cut_text(&mut shown, 200);
        c.report(home, hits, "trusted-types-policy", pos, &format!("make the policy '{shown}' of Trusted Types"));
    }
    if again && (refused || name == "default") {
        return vm.type_err(&format!("A policy with the name \"{name}\" exists already"));
    }
    if refused {
        return vm.type_err(&format!("The Content Security Policy does not permit the policy \"{name}\""));
    }
    csp.add_policy_name(name);
    Ok(Value::UNDEFINED)
}

/// `$.trustedSink(element, elementNamespace, name, attributeNamespace)`: the name of the type of an attribute, or null.
/// Without the last argument, `name` is a property. An empty namespace of an element is HTML.
fn trusted_sink(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let local = string(vm, arg(args, 0))?.to_ascii_lowercase();
    let mut ns = string(vm, arg(args, 1))?;
    let name = string(vm, arg(args, 2))?;
    if ns.is_empty() {
        ns = html5ever::ns!(html).to_string();
    }
    let kind = match arg(args, 3) {
        v if v.is_undefined() => property_kind((&ns, &local), &name),
        v => {
            let attribute_ns = string(vm, v)?;
            attribute_kind((&ns, &local), &attribute_ns, &name.to_ascii_lowercase()).map(|k| k.0)
        }
    };
    Ok(kind.map_or(Value::NULL, |k| vm.str(k.name())))
}

/// `$.trustedTable()`: the sinks as a flat list for `getTypeMapping`: the element, 0 for a property and 1 for an
/// attribute, the name, and the type.
fn trusted_table(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    let mut rows: Vec<(&str, i32, String, Kind)> = Vec::new();
    for (element, _, name, kind) in PROPERTIES {
        rows.push((element, 0, name.to_string(), *kind));
        let name = name.to_ascii_lowercase();
        if ATTRIBUTES.contains(&&*name) {
            rows.push((element, 1, name, *kind));
        }
    }
    rows.extend([0, 1].map(|at| ("script", at, "href".to_string(), Kind::ScriptUrl)));
    rows.extend(HANDLERS.iter().map(|name| ("*", 1, name.to_string(), Kind::Script)));
    rows.extend(["innerHTML", "outerHTML"].map(|name| ("*", 0, name.to_string(), Kind::Html)));
    let mut list = Vec::with_capacity(rows.len() * 4);
    for (element, at, name, kind) in rows {
        list.extend([vm.str(element), Value::int(at), vm.str(&name), vm.str(kind.name())]);
    }
    Ok(Value::obj(vm.new_array(list)))
}

/// `$.scriptText(script, value, property)`: the setters `text`, `textContent`, and `innerText` of a script element.
fn set_script_text(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let el = super::this_el(vm, arg(args, 0))?;
    if !vm.is_html(el, "script") {
        return vm.type_err("Illegal invocation");
    }
    let property = string(vm, arg(args, 2))?;
    let v = arg(args, 1);
    let input = vm.in_script_view(|vm| Input::read(vm, v, property != "text"))?;
    let text = comply(vm, Kind::Script, input, &format!("HTMLScriptElement {property}"), Some(el))?;
    let child = (!text.is_empty()).then(|| vm.create_text(&text));
    super::node::replace_all(vm, el, child)?;
    trust_script(vm, el);
    Ok(Value::UNDEFINED)
}

/// `toString` and `toJSON` of one interface. `K` is the number of the kind.
fn to_text<const K: usize>(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    match vm.host_data::<Trusted>(this).filter(|t| t.kind as usize == K) {
        Some(t) => Ok(t.text),
        None => vm.type_err("Illegal invocation"),
    }
}

pub(crate) fn install(vm: &mut Vm, protos: &HashMap<&'static str, ObjId>) {
    define(vm, protos["TrustedHTML"], &[("toJSON", 0, to_text::<0>), ("toString", 0, to_text::<0>)], &[]);
    define(vm, protos["TrustedScript"], &[("toJSON", 0, to_text::<1>), ("toString", 0, to_text::<1>)], &[]);
    define(vm, protos["TrustedScriptURL"], &[("toJSON", 0, to_text::<2>), ("toString", 0, to_text::<2>)], &[]);
    vm.set_code_object_hook(code_of_object);
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let functions: &[super::Method] = &[
        ("trusted", 4, trusted),
        ("trustedAttribute", 3, trusted_attribute),
        ("trustedMake", 2, trusted_make),
        ("trustedKind", 1, trusted_kind),
        ("trustedPolicy", 1, trusted_policy),
        ("trustedSink", 4, trusted_sink),
        ("trustedTable", 0, trusted_table),
        ("scriptText", 3, set_script_text),
    ];
    super::define(vm, internal, functions, &[]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_of_the_handlers_are_in_order() {
        assert!(HANDLERS.is_sorted());
        assert!(HANDLERS.iter().all(|n| n.starts_with("on") && n.bytes().all(|b| b.is_ascii_lowercase())));
    }

    #[test]
    fn the_sinks_of_attributes() {
        let (html, svg) = ((&*html5ever::ns!(html)), (&*html5ever::ns!(svg)));
        let name = |e, ns, local| attribute_kind(e, ns, local).map(|(k, i)| format!("{i} {}", k.name()));
        assert_eq!(name((html, "script"), "", "src").as_deref(), Some("HTMLScriptElement TrustedScriptURL"));
        assert_eq!(name((html, "object"), "", "codebase").as_deref(), Some("HTMLObjectElement TrustedScriptURL"));
        assert_eq!(name((svg, "script"), XLINK, "href").as_deref(), Some("SVGScriptElement TrustedScriptURL"));
        assert_eq!(name((svg, "rect"), "", "onclick").as_deref(), Some("Element TrustedScript"));
        // `text` is a property only, and an unknown name is not a handler.
        for (e, ns, local) in [((html, "script"), "", "text"), ((html, "div"), "", "onfoo"), ((html, "div"), "urn:x", "onclick"), ((svg, "script"), "", "src"), ((html, "img"), "", "src")] {
            assert_eq!(name(e, ns, local), None, "{local}");
        }
    }
}
