//! The security policies of a document and of a worker: Content Security Policy (`crate::csp`), mixed content,
//! `upgrade-insecure-requests`, the blocked ports of the Fetch Standard, `X-Content-Type-Options`, and
//! `Cross-Origin-Resource-Policy` (docs/browser-design.md, section 9, "The security policies").
//!
//! Each decision reads its facts from `page::Core`. A request of a document or of a worker goes through
//! `Core::admit`, inline code through `inline_ok`, and a string that becomes code through `compile_strings`.

use crate::csp::{self, Facts, Hit, Inline, Kind, Policies};
use crate::dom::{DomTree, NodeId};
use crate::js;
use crate::net::http;
use crate::net::mime::MimeType;
use crate::net::url::{Host, Url};
use crate::page::{Core, DocOrigin, Load, LogLevel, Page, Pending};
use crate::worker::Home;
use gloria_js::heap::WEC;
use gloria_js::interp::ErrorType;
use gloria_js::{CodeString, Handle, JsResult, SourcePos, Value, Vm};
use std::rc::Rc;

/// The largest number of violations that wait for their event. The console log gets a line for each violation.
const MAX_VIOLATIONS: usize = 200;

/// The largest number of bytes of a blocked URL in an event and in a line of the console.
const MAX_URL_TEXT: usize = 4096;

/// The ports that the Fetch Standard blocks ("bad port"): the services behind them can read an HTTP request as
/// commands.
const BLOCKED_PORTS: &[u16] = &[
    1, 7, 9, 11, 13, 15, 17, 19, 20, 21, 22, 23, 25, 37, 42, 43, 53, 69, 77, 79, 87, 95, 101, 102, 103, 104, 109, 110, 111, 113, 115, 117, 119, 123, 135, 137, 139, 143, 161, 179, 389, 427, 465,
    512, 513, 514, 515, 526, 530, 531, 532, 540, 548, 554, 556, 563, 587, 601, 636, 989, 990, 993, 995, 1719, 1720, 1723, 2049, 3659, 4045, 4190, 5060, 5061, 6000, 6566, 6665, 6666, 6667, 6668,
    6669, 6679, 6697, 10080,
];

/// True if the page sends no request to this port. `page::SharedNetwork` asks for each request and for each stream.
pub(crate) fn port_is_blocked(port: u16) -> bool {
    port == 0 || BLOCKED_PORTS.binary_search(&port).is_ok()
}

/// The reason for which the network of the page refuses a URL, or `None`.
pub(crate) fn blocked_port(url: &str) -> Option<String> {
    // Most URLs have no port: the test is then one search in the text.
    let authority = url.split_once("://")?.1;
    let authority = authority.split(['/', '?', '#', '\\']).next().unwrap_or("");
    if !authority.contains(':') {
        return None;
    }
    let url = Url::parse(url, None).ok().filter(|u| matches!(u.scheme(), "http" | "https"))?;
    let port = url.port_number().filter(|p| port_is_blocked(*p))?;
    Some(format!("the port {port} is blocked"))
}

/// True if a URL is potentially trustworthy (Secure Contexts, sections 3.1 and 3.2): a scheme with TLS, or a host
/// that is this device. The URL parser writes each form of an IPv4 address as four numbers, so a domain such as
/// `127.evil.test` is not an address. This function is the one that decides it: for the secure contexts
/// (`frames::secure_context`), the Fetch Metadata headers, and the mixed content.
pub(crate) fn potentially_trustworthy(url: &Url) -> bool {
    let host = url.hostname();
    let name = host.strip_suffix('.').unwrap_or(&host);
    let this_device = || name == "localhost" || name.ends_with(".localhost") || host == "[::1]" || host.parse::<std::net::Ipv4Addr>().is_ok_and(|a| a.is_loopback());
    matches!(url.scheme(), "https" | "wss") || (matches!(url.scheme(), "http" | "ws") && this_device())
}

fn has_scheme(url: &str, scheme: &str) -> bool {
    url.get(..scheme.len()).is_some_and(|s| s.eq_ignore_ascii_case(scheme)) && url.as_bytes().get(scheme.len()) == Some(&b':')
}

/// Gives a URL with the scheme `http` the scheme `https`. The port 80 is the default port, so the URL has no
/// port then.
fn upgrade(url: &mut Url) {
    url.set_protocol("https");
}

/// The URL for a policy. A text that is not a URL is the path of a local file.
fn policy_url(url: &str) -> Url {
    Url::parse(url, None).unwrap_or_else(|_| Url::parse("file:///", None).expect("a URL"))
}

/// A URL in a report (CSP, "strip URL for use in reports"): no fragment, no user name, and no password. A URL of
/// another scheme than HTTP gives only its scheme.
pub(crate) fn report_url(url: &str) -> String {
    let Ok(mut url) = Url::parse(url, None) else { return "file".to_string() };
    if !matches!(url.scheme(), "http" | "https" | "ws" | "wss") {
        return url.scheme().to_string();
    }
    url.set_username("");
    url.set_password("");
    let mut text = url.serialize(true);
    crate::page::cut_text(&mut text, MAX_URL_TEXT);
    text
}

/// The origin of a URL for a report to a document that does not know the URL. A URL of another scheme than HTTP
/// gives its scheme.
fn report_origin(url: &str) -> String {
    Url::parse(url, None).ok().filter(|u| matches!(u.scheme(), "http" | "https")).map_or_else(|| report_url(url), |u| u.origin().serialize())
}

/// The global scope whose policies a request must respect: the document that asked for a navigation.
#[derive(Clone, Debug)]
pub(crate) struct Client {
    pub(crate) csp: Rc<Policies>,
    pub(crate) home: Home,
    /// The host of the URL of the document: `upgrade-insecure-requests` upgrades a navigation to this host.
    pub(crate) host: String,
    /// True for a form submission.
    pub(crate) form: bool,
}

/// Why a navigation ends before its document loads.
pub(crate) enum Stop {
    /// The document that asked must not navigate there: the frame keeps its document.
    Navigation,
    /// The frame must not show the document, with the reason.
    Frame(String),
}

/// True for a URL whose document has no response of a server: the document gets the policies of the document that
/// asked (HTML Standard, "requires storing the policy container in history" and "URL is local").
pub(crate) fn is_local(url: &str) -> bool {
    has_scheme(url, "about") || has_scheme(url, "data") || has_scheme(url, "blob")
}

/// The facts of a request before it goes to the network.
#[derive(Clone, Copy)]
pub(crate) struct Ask<'a> {
    pub(crate) kind: Kind,
    pub(crate) url: &'a str,
    /// The URL of the request before its redirects: a report does not show the target of a redirect.
    pub(crate) first: &'a str,
    pub(crate) redirects: u32,
    pub(crate) nonce: &'a str,
    pub(crate) integrity: &'a str,
    pub(crate) parser_inserted: bool,
    /// True if the image comes from `srcset` or from a `picture` element: such a request is not upgraded.
    pub(crate) image_set: bool,
}

impl<'a> Ask<'a> {
    pub(crate) fn new(kind: Kind, url: &'a str) -> Ask<'a> {
        Ask { kind, url, first: url, redirects: 0, nonce: "", integrity: "", parser_inserted: false, image_set: false }
    }
}

/// The answer for a request. `hits` has the violations, also if the page sends the request.
pub(crate) struct Answer {
    /// The URL that the page requests, if it is not the URL of the caller. The error is the reason of the refusal.
    pub(crate) result: Result<Option<String>, String>,
    hits: Vec<Hit>,
}

/// The checks of one request in the order of the Fetch Standard ("main fetch"): the report-only policies,
/// `upgrade-insecure-requests`, the upgrade of mixed content, the block of mixed content, and the policies.
/// `mixed` tells if a request to a URL is mixed content. The network checks the port.
pub(crate) fn check(csp: &Policies, ask: &Ask, mixed: impl FnOnce(&Url) -> bool) -> Answer {
    let insecure = has_scheme(ask.url, "http");
    if csp.is_empty() && !insecure {
        return Answer { result: Ok(None), hits: Vec::new() };
    }
    let mut url = policy_url(ask.url);
    let mut hits = if csp.is_empty() { Vec::new() } else { csp.request_hits(&facts(ask, &url), true) };
    let mut changed = false;
    if insecure && !potentially_trustworthy(&url) {
        if csp.upgrades() {
            upgrade(&mut url);
            changed = true;
        } else if mixed(&url) {
            let address = matches!(url.host_record(), Some(Host::Ipv4(_) | Host::Ipv6(_)));
            if matches!(ask.kind, Kind::Image | Kind::Media) && !ask.image_set && !address && !csp.blocks_mixed() {
                upgrade(&mut url);
                changed = true;
            } else {
                return Answer { result: Err("a document that came with HTTPS does not load content with HTTP (mixed content)".to_string()), hits };
            }
        }
    }
    if !csp.is_empty() {
        let found = csp.request_hits(&facts(ask, &url), false);
        if let Some(hit) = found.first() {
            let reason = format!("the Content Security Policy directive \"{}\" does not permit it", hit.text);
            hits.extend(found);
            return Answer { result: Err(reason), hits };
        }
    }
    Answer { result: Ok(changed.then(|| url.href())), hits }
}

fn facts<'a>(ask: &Ask<'a>, url: &'a Url) -> Facts<'a> {
    Facts { kind: ask.kind, url, redirects: ask.redirects, nonce: ask.nonce, integrity: ask.integrity, parser_inserted: ask.parser_inserted }
}

/// A violation that waits for its `securitypolicyviolation` event.
pub(crate) struct Violation {
    pub(crate) home: Home,
    /// The element whose inline code the policy blocked. `None`: the event goes to the document or to the worker.
    target: Option<Handle>,
    hit: Hit,
    blocked: String,
    pos: Option<SourcePos>,
}

impl Core {
    pub(crate) fn home(&self) -> Home {
        Home { doc: self.doc_id, frame: self.frame_id, worker: self.worker_id }
    }

    /// The current document as the document that asks for a navigation.
    pub(crate) fn client(&self, form: bool) -> Client {
        let host = Url::parse(self.origin_url(), None).map(|u| u.hostname()).unwrap_or_default();
        Client { csp: self.csp.clone(), home: self.home(), host, form }
    }

    /// True if a request to this URL is mixed content (Mixed Content, "Should fetching request be blocked as mixed
    /// content?"): the URL is not potentially trustworthy, and the document of the caller, or a document around
    /// it, came with HTTPS.
    pub(crate) fn is_mixed_content(&mut self, target: &Url) -> bool {
        !potentially_trustworthy(target) && self.is_secure()
    }

    /// True if the document or the worker came with HTTPS, or a document around it did (Mixed Content, "Does
    /// settings prohibit mixed security contexts?").
    pub(crate) fn is_secure(&mut self) -> bool {
        // The URL of a document with a sandboxed origin is in `url`, and the URL that gives the origin of an
        // `about:srcdoc` document is `origin_url`.
        if has_scheme(&self.url, "https") || has_scheme(self.origin_url(), "https") {
            return true;
        }
        // A worker with a `data:` URL has no URL of its owner.
        let worker = self.worker_id;
        if self.workers.rec(worker).is_some_and(|r| has_scheme(&r.owner_origin_url, "https")) {
            return true;
        }
        self.around_is_secure()
    }

    /// True if a document around the document of the current frame came with HTTPS. A document of the frame with
    /// HTTP is then mixed content.
    fn around_is_secure(&self) -> bool {
        if self.frame_id == 0 && self.worker_id == 0 {
            return false;
        }
        if has_scheme(&self.top_url, "https") {
            return true;
        }
        let mut around = self.ancestors(self.frame_id);
        around.push(self.frame_id);
        self.frames.iter().any(|f| around.contains(&f.id) && has_scheme(&f.parent_origin_url, "https"))
    }

    /// Decides if a request of the current document or worker can go to the network. The result is the URL of the
    /// request if the page must change it (`https` in the place of `http`), or the reason of the refusal. The
    /// function writes the console messages and records the violations. `pos` is the place in the script.
    pub(crate) fn admit(&mut self, ask: &Ask, pos: Option<SourcePos>) -> Result<Option<String>, String> {
        let csp = self.csp.clone();
        let answer = check(&csp, ask, |url| self.is_mixed_content(url));
        if let Err(reason) = &answer.result {
            if answer.hits.iter().all(|h| h.policy.report_only) {
                self.log_at(LogLevel::Error, format!("The page did not load {}: {reason}.", short(ask.url)), pos.clone());
            }
        }
        let home = self.home();
        self.report(home, answer.hits, &report_url(ask.first), pos, &format!("load {}", short(ask.url)));
        answer.result
    }

    /// True if `Cross-Origin-Resource-Policy` forbids a response of a request in the mode `no-cors`.
    pub(crate) fn resource_policy_blocks(&mut self, headers: &[(String, String)], url: &str) -> bool {
        let origin = match self.origin {
            DocOrigin::Tuple(_) => Url::parse(self.origin_url(), None).ok(),
            DocOrigin::Opaque(_) => None,
        };
        let blocked = resource_policy_blocks(headers, url, origin.as_ref());
        if blocked {
            self.log(LogLevel::Error, format!("The page did not load {}: the Cross-Origin-Resource-Policy header of the response does not permit this document.", short(url)));
        }
        blocked
    }

    /// The same decision without a report: the bindings asked `admit` before.
    pub(crate) fn admits(&mut self, ask: &Ask) -> bool {
        let csp = self.csp.clone();
        matches!(check(&csp, ask, |url| self.is_mixed_content(url)).result, Ok(None))
    }

    /// The checks of a request for a document: `form-action` of the document that asked, the upgrade, mixed
    /// content of a frame, and `frame-src` of the document around the frame. The navigation of the top frame and
    /// a form submission are not mixed content. The result is as for `admit`.
    pub(crate) fn admit_document(&mut self, client: Option<&Client>, url: &str, first: &str, redirects: u32) -> Result<Option<String>, Stop> {
        let mut target = policy_url(url);
        let mut changed = false;
        if let Some(client) = client {
            let form = client.form && !client.csp.is_empty();
            if form {
                let hits: Vec<Hit> = client.csp.url_hits("form-action", &target, redirects).into_iter().filter(|h| h.policy.report_only).collect();
                self.report(client.home, hits, &report_url(first), None, &format!("submit a form to {}", short(url)));
            }
            if client.csp.upgrades() && target.scheme() == "http" && !potentially_trustworthy(&target) && (client.form || self.frame_id != 0 || target.hostname() == client.host) {
                upgrade(&mut target);
                changed = true;
            }
            if form {
                let hits: Vec<Hit> = client.csp.url_hits("form-action", &target, redirects).into_iter().filter(|h| !h.policy.report_only).collect();
                if !hits.is_empty() {
                    self.report(client.home, hits, &report_url(first), None, &format!("submit a form to {}", short(url)));
                    return Err(Stop::Navigation);
                }
            }
        }
        let Some(rec) = self.frames.iter().find(|f| f.id == self.frame_id && f.id != 0) else {
            return Ok(changed.then(|| target.href()));
        };
        let (csp, home) = (rec.parent_csp.clone(), rec.parent_home);
        // A frame that navigates itself gives the document around it no URL of another origin: only the origin.
        let around = Url::parse(&rec.parent_origin_url, None).ok();
        let known = client.is_some_and(|c| c.home == home) || around.zip(Url::parse(first, None).ok()).is_some_and(|(a, u)| a.origin().same_origin(&u.origin()));
        let blocked = if known { report_url(first) } else { report_origin(first) };
        let href = if changed { target.href() } else { url.to_string() };
        let ask = Ask { first, redirects, ..Ask::new(Kind::Frame, &href) };
        let answer = check(&csp, &ask, |_| self.around_is_secure());
        let violated = answer.hits.iter().any(|h| !h.policy.report_only);
        self.report(home, answer.hits, &blocked, None, &format!("load {} into a frame", short(url)));
        let because = |reason: String| if violated { "the Content Security Policy of the document around the frame does not permit it".to_string() } else { reason };
        Ok(answer.result.map_err(|reason| Stop::Frame(because(reason)))?.or_else(|| changed.then_some(href)))
    }

    /// Writes the console messages of violations and records them for the events. `home` is the global scope whose
    /// policy it is, and `what` says what the page did not do.
    pub(crate) fn report(&mut self, home: Home, hits: Vec<Hit>, blocked: &str, pos: Option<SourcePos>, what: &str) {
        for hit in hits {
            self.report_one(home, hit, blocked, None, pos.clone(), what);
        }
    }

    /// Reports a violation of inline code of the current document. The result is the handle if the list of the
    /// violations is full: the caller frees it.
    fn report_at(&mut self, hit: Hit, target: Option<Handle>, what: &str, pos: Option<SourcePos>) -> Option<Handle> {
        let home = self.home();
        if self.report_one(home, hit, "inline", target, pos, what) { None } else { target }
    }

    /// False: the list of the violations is full.
    fn report_one(&mut self, home: Home, hit: Hit, blocked: &str, target: Option<Handle>, pos: Option<SourcePos>, what: &str) -> bool {
        let (level, start) = if hit.policy.report_only { (LogLevel::Warn, "[report only] The page would not") } else { (LogLevel::Error, "The page did not") };
        self.log_at(level, format!("{start} {what}: the Content Security Policy directive \"{}\" does not permit it.", hit.text), pos.clone());
        if self.violations.len() >= MAX_VIOLATIONS {
            return false;
        }
        self.violations.push(Violation { home, target, hit, blocked: blocked.to_string(), pos });
        true
    }

    /// True if the `base` element of the document can give this base URL (`base-uri`). Each new URL of the
    /// element gets its own check.
    pub(crate) fn base_permitted(&mut self, url: &str) -> bool {
        if self.csp.is_empty() {
            return true;
        }
        // The page reads the base URL again and again: one violation gives one event.
        if let Some((_, ok)) = self.base_checked.as_ref().filter(|(u, _)| u == url) {
            return *ok;
        }
        let hits = self.csp.url_hits("base-uri", &policy_url(url), 0);
        let ok = !csp::blocks(&hits);
        let home = self.home();
        self.report(home, hits, &report_url(url), None, &format!("use {} as the base URL", short(url)));
        self.base_checked = Some((url.to_string(), ok));
        ok
    }
}

/// The start of a text for a console message.
fn short(text: &str) -> String {
    let mut text = text.to_string();
    crate::page::cut_text(&mut text, MAX_URL_TEXT);
    text
}

/// The nonce of an element for a policy, or the empty text: the element has none, or it is not nonceable (CSP,
/// "Is element nonceable?"). An attribute with `<script` or `<style` is a sign of an injection that took the
/// nonce of an element after it.
pub(crate) fn element_nonce(dom: &Vm, node: NodeId) -> String {
    let Some(e) = dom.element(node) else { return String::new() };
    let Some(nonce) = e.policy.nonce.as_deref().filter(|n| !n.is_empty()) else { return String::new() };
    let hidden = |text: &str| {
        let text = text.to_ascii_lowercase();
        text.contains("<script") || text.contains("<style")
    };
    if e.policy.duplicate_attrs || (&*e.name.local == "script" && e.attrs.iter().any(|a| hidden(&a.name.local) || hidden(&a.value))) {
        return String::new();
    }
    nonce.to_string()
}

/// The text of the `style` attribute of an element, if the policies of its document permit it (CSP,
/// "style-src-attr"). The cascade and `element.style` read the attribute with this function. The answer stays
/// until the attribute changes. A style that a script sets through the CSSOM needs no permission
/// (`trust_style`).
pub(crate) fn style_text(dom: &Vm, node: NodeId) -> Option<&str> {
    let e = dom.element(node)?;
    let text = e.attr("style")?;
    let ok = match e.policy.style.get() {
        Some(ok) => ok,
        None => {
            let csp = &dom.doc_data(dom.owner_document(node)?).csp;
            if csp.is_empty() {
                return Some(text);
            }
            let ok = csp.style_attribute_ok(node, text);
            e.policy.style.set(Some(ok));
            ok
        }
    };
    ok.then_some(text)
}

/// The `style` attribute of an element has a value that a script or a command of the page set through the CSSOM.
pub(crate) fn trust_style(dom: &Vm, node: NodeId) {
    if let Some(e) = dom.element(node) {
        e.policy.style.set(Some(true));
    }
}

/// Reports the `style` elements and the `style` attributes that the cascade did not use. `core` is the state of the document.
pub(crate) fn report_styles(dom: &mut Vm, core: &mut Core) {
    for note in core.csp.take_notes() {
        core.log(LogLevel::Warn, note);
    }
    if core.csp.is_empty() {
        return;
    }
    for (node, hits) in core.csp.clone().take_styles() {
        for hit in hits {
            let target = dom.is_connected(node).then(|| dom.root(node.value()));
            let what = if hit.effective == "style-src-attr" { INLINE_STYLE } else { STYLE_SHEET };
            if let Some(target) = core.report_at(hit, target, what, None) {
                dom.unroot(target);
            }
        }
    }
}

const INLINE_STYLE: &str = "use the style of a 'style' attribute";
const STYLE_SHEET: &str = "use the style sheet of a 'style' element";

/// Decides if inline code can run (CSP, "Should element's inline type behavior be blocked"). `node` is the element
/// of the code. The policies of the current document decide, and the policies of the document that shows the element
/// decide too: a script of another frame can bring the element here.
pub(crate) fn inline_ok(vm: &mut Vm, inline: Inline, text: &str, node: Option<NodeId>) -> bool {
    let mine = js::core(vm).map(|c| c.csp.clone()).unwrap_or_default();
    let other = node.and_then(|n| vm.owner_document(n)).map(|d| vm.doc_data(d).csp.clone()).filter(|c| !Rc::ptr_eq(c, &mine));
    for csp in [Some(mine), other].into_iter().flatten().filter(|c| !c.is_empty()) {
        let nonce = node.map(|n| element_nonce(vm, n)).unwrap_or_default();
        let hits = csp.inline_hits(inline, text, &nonce);
        let ok = !csp::blocks(&hits);
        report_inline(vm, inline, hits, node);
        if !ok {
            return false;
        }
    }
    true
}

/// False if a script of another document gave the URL to the `Location` object or to the `open` function of this document, and
/// the policies of that document do not permit a `javascript:` URL. The policies of this document decide later (`Page::run_javascript_url`).
/// `caller` is the number of the realm of that script (`$.caller()`).
pub(crate) fn caller_permits_url(vm: &mut Vm, caller: gloria_js::Value, url: &str) -> bool {
    let Some(realm) = caller.as_num().map(|n| n as u16).filter(|r| crate::dom::state(vm).frames.contains_key(r)) else { return true };
    let Some(url) = js::core(vm).map(|c| crate::navigate::resolve(&c.base_url, url)).filter(|u| crate::navigate::is_javascript(u)) else { return true };
    let from = vm.enter_realm(realm);
    let ok = inline_ok(vm, Inline::Navigation, &url, None);
    vm.leave_realm(from);
    ok
}

/// Records the violations of inline code. The event goes to the element if it is in the document.
pub(crate) fn report_inline(vm: &mut Vm, inline: Inline, hits: Vec<Hit>, node: Option<NodeId>) {
    if hits.is_empty() {
        return;
    }
    let what = match inline {
        Inline::Script => "run an inline script",
        Inline::ScriptAttribute => "run the code of an event handler attribute",
        Inline::Navigation => "run a javascript: URL",
        Inline::Style => STYLE_SHEET,
        Inline::StyleAttribute => INLINE_STYLE,
    };
    // Without a script on the stack, the place is the element in the text of the document.
    let line = node.map_or(0, |n| vm.source_line(n));
    let pos = vm.current_pos().or_else(|| js::core(vm).filter(|_| line != 0).map(|c| SourcePos { file: c.url.clone(), line, column: 1 }));
    for hit in hits {
        let target = node.filter(|n| vm.is_connected(*n)).map(|n| vm.root(n.value()));
        let unused = match js::core(vm) {
            Some(c) => c.report_at(hit, target, what, pos.clone()),
            None => target,
        };
        if let Some(target) = unused {
            vm.unroot(target);
        }
    }
}

/// The hook of the engine for a string that becomes code (`Vm::set_compile_strings_hook`). The current realm is
/// the realm of `eval` or of the constructor, and its document has the policies. A document that the page
/// unloaded keeps its policies.
pub(crate) fn compile_strings(vm: &mut Vm, code: &CodeString) -> JsResult<()> {
    let text = code.text;
    if crate::dom::state(vm).page.as_deref().is_none_or(|c| c.csp.is_empty()) {
        return Ok(());
    }
    js::trusted::check_code(vm, code)?;
    let Some(c) = crate::dom::state_mut(vm).page.as_deref_mut() else { return Ok(()) };
    if c.csp.is_empty() {
        return Ok(());
    }
    let hits = c.csp.eval_hits(text);
    if hits.is_empty() {
        return Ok(());
    }
    match report_code(vm, hits, "eval", "use a string as code") {
        Some(directive) => vm.throw(ErrorType::Eval, &format!("The page does not use a string as code: the Content Security Policy directive \"{directive}\" does not permit it")),
        None => Ok(()),
    }
}

/// Reports the violations of code that the engine compiles. The result is the text of a directive that forbids the code.
fn report_code(vm: &mut Vm, hits: Vec<Hit>, blocked: &str, what: &str) -> Option<String> {
    let refused = hits.iter().find(|h| !h.policy.report_only).map(|h| h.text.clone());
    let pos = vm.current_pos();
    if let Some(c) = js::core(vm) {
        let home = c.home();
        c.report(home, hits, blocked, pos, what);
    }
    refused
}

/// The hook of the engine for the bytes of a WebAssembly module (`Vm::set_wasm_compile_hook`). The current realm is the
/// realm of the function of `WebAssembly`.
pub(crate) fn compile_wasm(vm: &mut Vm) -> Result<(), String> {
    let hits = crate::dom::state(vm).page.as_deref().filter(|c| !c.csp.is_empty()).map(|c| c.csp.wasm_hits()).unwrap_or_default();
    if hits.is_empty() {
        return Ok(());
    }
    match report_code(vm, hits, "wasm-eval", "compile a module of WebAssembly") {
        Some(directive) => Err(format!("the Content Security Policy directive \"{directive}\" does not permit the compilation")),
        None => Ok(()),
    }
}

impl Page {
    /// Decides if inline code of the current document can run (`inline_ok`).
    pub(crate) fn inline_permitted(&mut self, inline: Inline, text: &str, node: Option<NodeId>) -> bool {
        if self.c.csp.is_empty() {
            return true;
        }
        let text = text.to_string();
        self.task(move |vm| Ok(inline_ok(vm, inline, &text, node))).unwrap_or(false)
    }

    /// Dispatches the `securitypolicyviolation` events: one task for each event.
    pub(crate) fn give_violations(&mut self) {
        if self.c.violations.is_empty() {
            return;
        }
        for Violation { home, target, hit, blocked, pos } in std::mem::take(&mut self.c.violations) {
            let parent = (home.worker != 0).then_some(home.worker);
            let gone = home.worker == 0 && !self.frame_ids().contains(&home.frame);
            if !gone {
                let node = target.map(|t| self.dom.handle_value(t));
                self.in_owner(home.doc, home.frame, parent, move |page| {
                    let fields = [
                        ("documentURI", report_url(&page.c.url)),
                        ("referrer", if page.c.referrer.is_empty() { String::new() } else { report_url(&page.c.referrer) }),
                        ("blockedURI", blocked),
                        ("effectiveDirective", hit.effective.to_string()),
                        ("violatedDirective", hit.effective.to_string()),
                        ("originalPolicy", hit.policy.text.clone()),
                        ("disposition", if hit.policy.report_only { "report" } else { "enforce" }.to_string()),
                        ("sourceFile", pos.as_ref().map(|p| report_url(&p.file)).unwrap_or_default()),
                        ("sample", hit.sample.clone()),
                    ];
                    let numbers = [("statusCode", page.c.csp.status as u32), ("lineNumber", pos.as_ref().map_or(0, |p| p.line)), ("columnNumber", pos.as_ref().map_or(0, |p| p.column))];
                    page.task(move |vm| {
                        let init = js::events::event_init(vm);
                        for (name, value) in &fields {
                            let value = vm.str(value);
                            vm.data(init, name, value, WEC);
                        }
                        for (name, value) in numbers {
                            vm.data(init, name, Value::num(value as f64), WEC);
                        }
                        for name in ["bubbles", "composed"] {
                            vm.data(init, name, Value::TRUE, WEC);
                        }
                        js::hook(vm, "violationReport", &[Value::obj(init)])?;
                        // The element can be out of the document now: the event goes to the document then.
                        let node = node.and_then(|v| NodeId::from_value(vm, v)).filter(|n| vm.is_connected(*n) && vm.owner_document(*n) == Some(vm.document()));
                        let to = match node {
                            Some(n) => n.value(),
                            None if home.worker != 0 => Value::obj(vm.realm.global),
                            None => vm.document().value(),
                        };
                        js::events::fire_with(vm, to, "SecurityPolicyViolationEvent", "securitypolicyviolation", init, true)
                    });
                });
            }
            if let Some(target) = target {
                self.dom.unroot(target);
            }
        }
    }
}

// ---- The checks of a response ----

/// What the MIME type of a response must be if it has `X-Content-Type-Options: nosniff`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wanted {
    Script,
    Style,
}

/// "Should response to request be blocked due to nosniff?" of the Fetch Standard.
pub(crate) fn nosniff_blocks(headers: &[(String, String)], wanted: Wanted) -> bool {
    let first = headers.iter().find(|(n, _)| n.eq_ignore_ascii_case("x-content-type-options")).map(|(_, v)| v.split(',').next().unwrap_or(""));
    if !first.is_some_and(|v| crate::ascii::trim_http_tab_space(v).eq_ignore_ascii_case("nosniff")) {
        return false;
    }
    let values: Vec<&str> = headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case("content-type")).map(|(_, v)| v.as_str()).collect();
    let mime: Option<MimeType> = http::extract_mime_type(&values);
    match wanted {
        Wanted::Script => !mime.is_some_and(|m| m.is_javascript()),
        Wanted::Style => !mime.is_some_and(|m| m.essence() == "text/css"),
    }
}

/// The same check for a load of the page. The other kinds of resources have no check.
pub(crate) fn nosniff_blocks_load(headers: &[(String, String)], load: &Load) -> bool {
    match load.what {
        Pending::Script(_) | Pending::Module(_) => nosniff_blocks(headers, Wanted::Script),
        Pending::Sheet { .. } => nosniff_blocks(headers, Wanted::Style),
        _ => false,
    }
}

/// The check of `Cross-Origin-Resource-Policy` for a response of a request in the mode `no-cors` (Fetch Standard,
/// "cross-origin resource policy check"). `origin` is the URL that gives the origin of the document; an opaque
/// origin gives `None`. A value that the page does not know has no effect, as the standard says.
pub(crate) fn resource_policy_blocks(headers: &[(String, String)], url: &str, origin: Option<&Url>) -> bool {
    let values: Vec<&str> = headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case("cross-origin-resource-policy")).map(|(_, v)| crate::ascii::trim_http(v)).collect();
    let [value] = values[..] else { return false };
    let Ok(url) = Url::parse(url, None) else { return false };
    match value {
        "same-origin" => !origin.is_some_and(|o| o.origin().same_origin(&url.origin())),
        "same-site" => !origin.is_some_and(|o| {
            let (a, b) = (o.origin(), url.origin());
            a.same_origin(&b) || (a.schemelessly_same_site(&b, &crate::navigate::no_public_suffix) && (o.scheme() == "https" || url.scheme() != "https"))
        }),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ports_are_in_order_and_the_web_ports_are_not_blocked() {
        assert!(BLOCKED_PORTS.is_sorted());
        assert!(blocked_port("http://a.test:25/").is_some());
        assert!(blocked_port("https://a.test:6667/x").is_some());
        assert!(blocked_port("http://a.test:0/x").is_some());
        for url in ["http://a.test/", "http://a.test/:25", "http://a.test:8080/", "http://a.test:80/", "file:///a:25", "a/b:25", "ftp://a.test:25/", "http://[::1]/", "http://a.test?x=b:25"] {
            assert_eq!(blocked_port(url), None, "{url}");
        }
    }

    #[test]
    fn the_device_is_trustworthy() {
        let ok = |url: &str| potentially_trustworthy(&Url::parse(url, None).unwrap());
        for url in ["https://a.test/", "http://localhost:81/", "http://a.localhost/", "http://127.0.0.1/", "http://127.1.2.3/", "http://[::1]/", "wss://a.test/", "http://localhost./"] {
            assert!(ok(url), "{url}");
        }
        for url in ["http://a.test/", "http://127.0.0.1.a.test/", "http://127.a.test/", "http://localhost.a.test/", "http://192.168.1.1/", "ws://a.test/"] {
            assert!(!ok(url), "{url}");
        }
    }

    #[test]
    fn a_url_in_a_report_has_no_secret() {
        assert_eq!(report_url("https://u:p@a.test/x?y#z"), "https://a.test/x?y");
        assert_eq!(report_url("data:text/plain,secret"), "data");
        assert_eq!(report_url("blob:https://a.test/1"), "blob");
        assert_eq!(report_url("pages/a.html"), "file");
    }

    #[test]
    fn nosniff() {
        let headers = |list: &[(&str, &str)]| list.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect::<Vec<_>>();
        let with = |option: &str, mime: &str| headers(&[("X-Content-Type-Options", option), ("Content-Type", mime)]);
        assert!(nosniff_blocks(&with("nosniff", "text/plain"), Wanted::Script));
        assert!(nosniff_blocks(&with(" NoSniff , x", "text/html"), Wanted::Style));
        assert!(nosniff_blocks(&headers(&[("x-content-type-options", "nosniff")]), Wanted::Script));
        assert!(!nosniff_blocks(&with("nosniff", "text/javascript; charset=utf-8"), Wanted::Script));
        assert!(!nosniff_blocks(&with("nosniff", "text/css"), Wanted::Style));
        assert!(!nosniff_blocks(&with("x, nosniff", "text/plain"), Wanted::Script));
        assert!(!nosniff_blocks(&headers(&[("Content-Type", "text/plain")]), Wanted::Script));
    }

    #[test]
    fn resource_policy() {
        let blocks = |value: &str, url: &str, origin: Option<&str>| {
            let origin = origin.map(|o| Url::parse(o, None).unwrap());
            resource_policy_blocks(&[("Cross-Origin-Resource-Policy".to_string(), value.to_string())], url, origin.as_ref())
        };
        let a = Some("https://a.test/");
        assert!(!blocks("same-origin", "https://a.test/x", a));
        assert!(blocks("same-origin", "https://b.a.test/x", a));
        assert!(blocks("same-origin", "https://a.test/x", None));
        assert!(!blocks("same-site", "https://b.a.test/x", Some("https://a.test/")));
        assert!(blocks("same-site", "https://b.a.test/x", Some("http://a.test/")));
        assert!(blocks("same-site", "https://c.test/x", a));
        assert!(!blocks("cross-origin", "https://c.test/x", a));
        assert!(!blocks("no-such-value", "https://c.test/x", a));
        assert!(!blocks("same-origin, same-origin", "https://c.test/x", a));
    }
}
