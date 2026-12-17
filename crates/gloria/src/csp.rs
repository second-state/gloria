//! Content Security Policy Level 3 (<https://w3c.github.io/webappsec-csp/>): the parser of a policy and the
//! match of a request, of inline code, and of a string that becomes code. This module has no state of the page:
//! `crate::policy` has the checks of the page, the console messages, and the events.
//!
//! A part of a policy that the module does not understand fails safe. A source expression that is not valid
//! matches nothing, so the directive permits less. A directive that the module does not know has no effect, as
//! the standard says, and the page writes a warning.

use crate::ascii::trim_http_tab_space;
use crate::dom::{Dom, DomTree, NodeId};
use crate::js::digest::{digest, Algorithm};
use crate::net::http::forgiving_base64_decode;
use crate::net::url::{percent_decode, Url};
use crate::page::{DocOrigin, Sandbox};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

/// The largest number of policies of one document, and the largest number of bytes of their text. A document
/// with more gets a policy that permits nothing.
const MAX_POLICIES: usize = 64;
const MAX_POLICY_BYTES: usize = 256 << 10;

/// The largest number of bytes of the names of the policies of Trusted Types that a global scope keeps. Above it, each
/// new name counts as a name that exists.
const MAX_NAME_BYTES: usize = 1 << 20;

/// The largest number of characters in the sample of a violation.
const SAMPLE_CHARS: usize = 40;

/// The origin for `'self'`, and the scheme for a host without a scheme: the origin of the response, or of the
/// document that has the `meta` element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SelfOrigin {
    Tuple { scheme: String, host: String, port: Option<u16> },
    /// A document of a local file. `'self'` matches each local file.
    Local,
    /// An opaque origin: `'self'` matches nothing.
    Opaque,
}

impl SelfOrigin {
    /// The origin that a URL gives. A text that is not a URL is the path of a local file.
    pub(crate) fn of_url(url: &str) -> SelfOrigin {
        match Url::parse(url, None) {
            Ok(u) if matches!(u.scheme(), "http" | "https") => SelfOrigin::Tuple { scheme: u.scheme().to_string(), host: u.hostname(), port: u.port_number() },
            Ok(u) if u.scheme() == "file" => SelfOrigin::Local,
            Ok(_) => SelfOrigin::Opaque,
            Err(_) => SelfOrigin::Local,
        }
    }

    fn scheme(&self) -> &str {
        match self {
            SelfOrigin::Tuple { scheme, .. } => scheme,
            SelfOrigin::Local => "file",
            SelfOrigin::Opaque => "",
        }
    }
}

/// A source expression.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Source {
    /// `*`
    Any,
    SelfOrigin,
    UnsafeInline,
    UnsafeEval,
    WasmUnsafeEval,
    StrictDynamic,
    UnsafeHashes,
    ReportSample,
    /// `'trusted-types-eval'`: a string can become code if the policies need a trusted value for it.
    TrustedTypesEval,
    Nonce(String),
    Hash(Algorithm, Vec<u8>),
    Scheme(String),
    Host { scheme: Option<String>, wildcard: bool, host: String, port: Port, path: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Port {
    /// The expression has no port: the default port of the scheme of the URL.
    Default,
    Any,
    Number(u16),
}

/// True if an expression with the scheme `a` matches a URL with the scheme `b`. A URL with a more secure scheme
/// matches also (CSP, "scheme-part matches").
fn scheme_matches(a: &str, b: &str) -> bool {
    a == b || matches!((a, b), ("http", "https") | ("ws", "wss" | "http" | "https") | ("wss", "https"))
}

fn default_port(scheme: &str) -> Option<u16> {
    crate::net::url::default_port(scheme)
}

/// "path-part matches". An empty path, and the path `/`, match each path: `/` is a directory.
fn path_matches(pattern: &str, path: &str) -> bool {
    if pattern.is_empty() || (pattern == "/" && path.is_empty()) {
        return true;
    }
    let exact = !pattern.ends_with('/');
    let mut wanted: Vec<&str> = pattern.split('/').collect();
    let given: Vec<&str> = path.split('/').collect();
    if wanted.len() > given.len() || (exact && wanted.len() != given.len()) {
        return false;
    }
    if !exact {
        wanted.pop();
    }
    wanted.iter().zip(&given).all(|(a, b)| percent_decode(a.as_bytes()) == percent_decode(b.as_bytes()))
}

impl Source {
    /// Reads one token of a source list. `None`: the token is not a source expression.
    fn parse(token: &str) -> Option<Source> {
        if token == "*" {
            return Some(Source::Any);
        }
        if let Some(inner) = token.strip_prefix('\'') {
            return Source::parse_quoted(inner.strip_suffix('\'')?);
        }
        let scheme_text = |s: &str| s.starts_with(|c: char| c.is_ascii_alphabetic()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'));
        if let Some(scheme) = token.strip_suffix(':').filter(|s| scheme_text(s)) {
            return Some(Source::Scheme(scheme.to_ascii_lowercase()));
        }
        let (scheme, rest) = match token.split_once("://") {
            Some((scheme, rest)) if scheme_text(scheme) => (Some(scheme.to_ascii_lowercase()), rest),
            Some(_) => return None,
            None => (None, token),
        };
        let at = rest.find('/').unwrap_or(rest.len());
        let (authority, path) = rest.split_at(at);
        // The query and the fragment are not a part of a source expression. The page ignores them.
        let path = path.split(['?', '#']).next().unwrap_or("").to_string();
        // An IPv6 address has colons in brackets.
        let colon = authority.rfind(':').filter(|i| !authority[*i..].contains(']'));
        let (host, port) = match colon {
            Some(i) => {
                let port = match &authority[i + 1..] {
                    "*" => Port::Any,
                    text if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) => Port::Number(text.parse().ok()?),
                    _ => return None,
                };
                (&authority[..i], port)
            }
            None => (authority, Port::Default),
        };
        let (wildcard, host) = match host {
            "*" => (true, ""),
            _ => match host.strip_prefix("*.") {
                Some(rest) if !rest.is_empty() => (true, rest),
                Some(_) => return None,
                None => (false, host),
            },
        };
        let host_text = |s: &str| {
            let address = s.starts_with('[') && s.ends_with(']');
            s.split('.').all(|label| !label.is_empty()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') || (address && matches!(b, b'[' | b']' | b':')))
        };
        if (host.is_empty() && !wildcard) || (!host.is_empty() && !host_text(host)) {
            return None;
        }
        Some(Source::Host { scheme, wildcard, host: host.to_ascii_lowercase(), port, path })
    }

    fn parse_quoted(inner: &str) -> Option<Source> {
        let lower = inner.to_ascii_lowercase();
        Some(match lower.as_str() {
            "self" => Source::SelfOrigin,
            "unsafe-inline" => Source::UnsafeInline,
            "unsafe-eval" => Source::UnsafeEval,
            "wasm-unsafe-eval" => Source::WasmUnsafeEval,
            "strict-dynamic" => Source::StrictDynamic,
            "unsafe-hashes" => Source::UnsafeHashes,
            "report-sample" => Source::ReportSample,
            "trusted-types-eval" => Source::TrustedTypesEval,
            _ => {
                let (kind, _) = lower.split_once('-')?;
                let value = &inner[kind.len() + 1..];
                let body = value.trim_end_matches('=');
                let base64 = !body.is_empty() && value.len() - body.len() <= 2 && body.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'-' | b'_'));
                if !base64 {
                    return None;
                }
                let algorithm = match kind {
                    "nonce" => return Some(Source::Nonce(value.to_string())),
                    "sha256" => Algorithm::Sha256,
                    "sha384" => Algorithm::Sha384,
                    "sha512" => Algorithm::Sha512,
                    _ => return None,
                };
                let bytes = forgiving_base64_decode(&body.replace('-', "+").replace('_', "/"))?;
                // A digest with another length matches nothing: it is not a valid expression.
                if bytes.len() != digest(algorithm, b"").len() {
                    return None;
                }
                Source::Hash(algorithm, bytes)
            }
        })
    }

    /// "Does url match expression in origin with redirect count".
    fn matches_url(&self, url: &Url, own: &SelfOrigin, redirects: u32) -> bool {
        let scheme = url.scheme();
        match self {
            Source::Any => matches!(scheme, "http" | "https" | "ws" | "wss") || scheme_matches(own.scheme(), scheme),
            Source::Scheme(s) => scheme_matches(s, scheme),
            Source::SelfOrigin => match own {
                SelfOrigin::Opaque => false,
                SelfOrigin::Local => scheme == "file",
                SelfOrigin::Tuple { scheme: s, host, port } => {
                    let same_port = port.or(default_port(s)) == url.port_or_default();
                    let both_default = port.is_none() && url.port_number().is_none();
                    *host == url.hostname() && ((s == scheme && same_port) || ((same_port || both_default) && (matches!(scheme, "https" | "wss") || (s == "http" && scheme == "ws"))))
                }
            },
            Source::Host { scheme: wanted, wildcard, host, port, path } => {
                let name = url.hostname();
                if name.is_empty() || !scheme_matches(wanted.as_deref().unwrap_or(own.scheme()), scheme) {
                    return false;
                }
                let host_ok = match (wildcard, host.is_empty()) {
                    (true, true) => true,
                    (true, false) => name.strip_suffix(host.as_str()).is_some_and(|start| start.ends_with('.')),
                    _ => *host == name,
                };
                let given = url.port_or_default();
                let port_ok = match port {
                    Port::Any => true,
                    Port::Default => given == default_port(scheme),
                    // The port 80 of an expression matches the port 443 of a URL with a secure scheme.
                    Port::Number(n) => given == Some(*n) || (*n == 80 && given == Some(443) && matches!(scheme, "https" | "wss")),
                };
                // After a redirect, the path does not count: the result must not tell a script the path of a
                // page of another origin.
                host_ok && port_ok && (redirects > 0 || path_matches(path, &url.pathname()))
            }
            _ => false,
        }
    }
}

/// One directive of a policy.
#[derive(Clone, Debug, PartialEq)]
struct Directive {
    name: String,
    sources: Vec<Source>,
    /// The name and the value, for the console messages.
    text: String,
}

/// The kind of a thing that a fetch directive controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Script,
    ScriptAttribute,
    Style,
    StyleAttribute,
    Image,
    Font,
    Connect,
    Frame,
    Worker,
    Media,
}

impl Kind {
    /// The directives for the kind. A policy uses the first one that it has. The first name is the effective
    /// directive of a violation.
    fn directives(self) -> &'static [&'static str] {
        match self {
            Kind::Script => &["script-src-elem", "script-src", "default-src"],
            Kind::ScriptAttribute => &["script-src-attr", "script-src", "default-src"],
            Kind::Style => &["style-src-elem", "style-src", "default-src"],
            Kind::StyleAttribute => &["style-src-attr", "style-src", "default-src"],
            Kind::Image => &["img-src", "default-src"],
            Kind::Font => &["font-src", "default-src"],
            Kind::Connect => &["connect-src", "default-src"],
            Kind::Frame => &["frame-src", "child-src", "default-src"],
            Kind::Worker => &["worker-src", "child-src", "script-src", "default-src"],
            Kind::Media => &["media-src", "default-src"],
        }
    }

    pub(crate) fn directive(self) -> &'static str {
        self.directives()[0]
    }
}

/// The facts of a request for the match with a policy.
#[derive(Clone, Copy)]
pub(crate) struct Facts<'a> {
    pub(crate) kind: Kind,
    pub(crate) url: &'a Url,
    /// The number of redirects before this URL.
    pub(crate) redirects: u32,
    /// The cryptographic nonce of the element, or the empty text.
    pub(crate) nonce: &'a str,
    /// The integrity metadata of the element, or the empty text.
    pub(crate) integrity: &'a str,
    /// True if the parser put the script into the document.
    pub(crate) parser_inserted: bool,
}

/// The type of inline code (CSP, "Should element's inline type behavior be blocked").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Inline {
    Script,
    /// An event handler attribute.
    ScriptAttribute,
    /// A `javascript:` URL.
    Navigation,
    Style,
    StyleAttribute,
}

impl Inline {
    pub(crate) fn kind(self) -> Kind {
        match self {
            Inline::Script | Inline::Navigation => Kind::Script,
            Inline::ScriptAttribute => Kind::ScriptAttribute,
            Inline::Style => Kind::Style,
            Inline::StyleAttribute => Kind::StyleAttribute,
        }
    }
}

/// The value of the directive `trusted-types`.
#[derive(Clone, Debug, Default, PartialEq)]
struct PolicyNames {
    names: Vec<String>,
    /// `*`
    any: bool,
    /// `'allow-duplicates'`
    duplicates: bool,
}

/// True for a name that the directive `trusted-types` can have (`tt-policy-name`). `*` permits only such names.
fn is_policy_name(name: &str) -> bool {
    name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'#' | b'=' | b'_' | b'/' | b'@' | b'.' | b'%'))
}

/// One policy.
#[derive(Debug, PartialEq)]
pub(crate) struct Policy {
    directives: Vec<Directive>,
    /// The value of `trusted-types`, if the policy has the directive.
    names: Option<PolicyNames>,
    /// True for `Content-Security-Policy-Report-Only`: a violation gives an event and a console message only.
    pub(crate) report_only: bool,
    /// The text of the policy, for `originalPolicy` of the event.
    pub(crate) text: String,
    own: SelfOrigin,
}

/// The directives whose value is a source list.
const SOURCE_LISTS: &[&str] = &[
    "default-src", "script-src", "script-src-elem", "script-src-attr", "style-src", "style-src-elem", "style-src-attr", "img-src", "font-src", "connect-src", "frame-src", "child-src",
    "worker-src", "media-src", "object-src", "manifest-src", "base-uri", "form-action", "frame-ancestors",
];

/// The directives that a `meta` element cannot have.
const NOT_IN_META: &[&str] = &["frame-ancestors", "sandbox", "report-uri", "report-to"];

impl Policy {
    /// Reads one serialized policy. The result is `None` if the text has no directive that the page knows.
    /// `notes` gets the warnings for the console.
    fn parse(text: &str, report_only: bool, meta: bool, own: &SelfOrigin, notes: &mut Vec<String>) -> Option<Policy> {
        let text = trim_http_tab_space(text.trim_ascii());
        let mut directives: Vec<Directive> = Vec::new();
        let mut names = None;
        for part in text.split(';') {
            let mut tokens = part.split_ascii_whitespace();
            let Some(name) = tokens.next() else { continue };
            let name = name.to_ascii_lowercase();
            if directives.iter().any(|d| d.name == name) {
                notes.push(format!("The Content Security Policy has the directive '{name}' more than one time. The page uses the first one."));
                continue;
            }
            if meta && NOT_IN_META.contains(&name.as_str()) {
                notes.push(format!("The page ignores the directive '{name}' of the Content Security Policy in a 'meta' element."));
                continue;
            }
            let mut sources = Vec::new();
            if SOURCE_LISTS.contains(&name.as_str()) {
                let values: Vec<&str> = tokens.collect();
                for token in &values {
                    if token.eq_ignore_ascii_case("'none'") {
                        if values.len() > 1 {
                            notes.push(format!("The page ignores 'none' in the directive '{name}' of the Content Security Policy: the directive has other sources."));
                        }
                        continue;
                    }
                    match Source::parse(token) {
                        Some(source) => sources.push(source),
                        None => notes.push(format!("The source '{token}' of the directive '{name}' of the Content Security Policy is not valid. It matches nothing.")),
                    }
                }
            } else if name == "trusted-types" {
                let mut value = PolicyNames::default();
                for token in tokens {
                    match token {
                        "*" => value.any = true,
                        _ if token.eq_ignore_ascii_case("'allow-duplicates'") => value.duplicates = true,
                        _ if token.eq_ignore_ascii_case("'none'") => {}
                        _ if is_policy_name(token) => value.names.push(token.to_string()),
                        _ => notes.push(format!("'{token}' in the directive 'trusted-types' of the Content Security Policy is not a name of a policy. The page ignores it.")),
                    }
                }
                names = Some(value);
            } else if name == "require-trusted-types-for" {
                // The directive has an effect only for the group of the sinks `'script'`.
                let mut script = false;
                for token in tokens {
                    if token == "'script'" {
                        script = true;
                    } else {
                        notes.push(format!("'{token}' in the directive 'require-trusted-types-for' of the Content Security Policy is not a group of sinks. The page ignores it."));
                    }
                }
                if !script {
                    continue;
                }
            } else if !matches!(name.as_str(), "sandbox" | "report-uri" | "report-to" | "upgrade-insecure-requests" | "block-all-mixed-content") {
                notes.push(format!("The Content Security Policy has the unknown directive '{name}'. It has no effect."));
                continue;
            }
            if name == "sandbox" && report_only {
                notes.push("The page ignores the directive 'sandbox' of a report-only Content Security Policy.".to_string());
                continue;
            }
            directives.push(Directive { name, sources, text: part.trim_ascii().to_string() });
        }
        (!directives.is_empty()).then(|| Policy { directives, names, report_only, text: text.to_string(), own: own.clone() })
    }

    /// A policy that permits nothing.
    fn closed() -> Policy {
        let names = ["default-src", "base-uri", "form-action"];
        let directives = names.map(|name| Directive { name: name.to_string(), sources: Vec::new(), text: format!("{name} 'none'") }).to_vec();
        Policy { directives, names: None, report_only: false, text: "default-src 'none'; base-uri 'none'; form-action 'none'".to_string(), own: SelfOrigin::Opaque }
    }

    fn directive(&self, name: &str) -> Option<&Directive> {
        self.directives.iter().find(|d| d.name == name)
    }

    fn for_kind(&self, kind: Kind) -> Option<&Directive> {
        kind.directives().iter().find_map(|name| self.directive(name))
    }

    /// The directive that a request violates, or `None`.
    fn blocks_request(&self, facts: &Facts) -> Option<&Directive> {
        let directive = self.for_kind(facts.kind)?;
        let sources = &directive.sources;
        let nonce = || !facts.nonce.is_empty() && sources.iter().any(|s| matches!(s, Source::Nonce(n) if n == facts.nonce));
        // A worker whose policy has no `worker-src` and no `child-src` uses the rules of a script.
        let script = facts.kind == Kind::Script || (facts.kind == Kind::Worker && directive.name == "script-src");
        if script {
            if nonce() || hashes_match(sources, facts.integrity) {
                return None;
            }
            if sources.contains(&Source::StrictDynamic) {
                return facts.parser_inserted.then_some(directive);
            }
        } else if facts.kind == Kind::Style && nonce() {
            return None;
        }
        let ok = sources.iter().any(|s| s.matches_url(facts.url, &self.own, facts.redirects));
        (!ok).then_some(directive)
    }

    /// The directive that inline code violates, or `None`. `nonce` is the nonce of the element; it is empty if
    /// the element has none or if it is not nonceable.
    fn blocks_inline(&self, inline: Inline, text: &str, nonce: &str) -> Option<&Directive> {
        let directive = self.for_kind(inline.kind())?;
        let sources = &directive.sources;
        let script = matches!(inline, Inline::Script | Inline::ScriptAttribute | Inline::Navigation);
        let closed = sources.iter().any(|s| matches!(s, Source::Nonce(_) | Source::Hash(..)) || (script && *s == Source::StrictDynamic));
        if !closed && sources.contains(&Source::UnsafeInline) {
            return None;
        }
        let element = matches!(inline, Inline::Script | Inline::Style);
        if element && !nonce.is_empty() && sources.iter().any(|s| matches!(s, Source::Nonce(n) if n == nonce)) {
            return None;
        }
        if element || sources.contains(&Source::UnsafeHashes) {
            let mut known: Vec<(Algorithm, Vec<u8>)> = Vec::new();
            for source in sources {
                let Source::Hash(algorithm, wanted) = source else { continue };
                if !known.iter().any(|(a, _)| a == algorithm) {
                    known.push((*algorithm, digest(*algorithm, text.as_bytes())));
                }
                if known.iter().any(|(a, value)| a == algorithm && value == wanted) {
                    return None;
                }
            }
        }
        Some(directive)
    }

    /// The directive that forbids a string as code, or `None`. `trusted`: the document needs a trusted value for it.
    fn blocks_eval(&self, trusted: bool) -> Option<&Directive> {
        let directive = self.directive("script-src").or_else(|| self.directive("default-src"))?;
        let ok = directive.sources.contains(&Source::UnsafeEval) || (trusted && directive.sources.contains(&Source::TrustedTypesEval));
        (!ok).then_some(directive)
    }

    /// The directive that forbids the compilation of WebAssembly, or `None` (CSP 3, section 4.5).
    fn blocks_wasm(&self) -> Option<&Directive> {
        let directive = self.directive("script-src").or_else(|| self.directive("default-src"))?;
        let ok = directive.sources.contains(&Source::UnsafeEval) || directive.sources.contains(&Source::WasmUnsafeEval);
        (!ok).then_some(directive)
    }

    /// The directive that forbids a new policy of Trusted Types with this name, or `None`. `again`: the global scope
    /// has a policy with the name.
    fn blocks_name(&self, name: &str, again: bool) -> Option<&Directive> {
        let value = self.names.as_ref()?;
        let ok = value.names.iter().any(|n| n == name) || (value.any && is_policy_name(name));
        if ok && (!again || (value.duplicates && name != "default")) {
            return None;
        }
        self.directive("trusted-types")
    }

    /// The directive with this name that forbids a URL (`base-uri`, `form-action`), or `None`.
    fn blocks_url(&self, name: &str, url: &Url, redirects: u32) -> Option<&Directive> {
        let directive = self.directive(name)?;
        (!directive.sources.iter().any(|s| s.matches_url(url, &self.own, redirects))).then_some(directive)
    }

    /// True if `frame-ancestors` forbids a frame in documents with these origins. `None` for an ancestor: its
    /// URL is not valid. An opaque origin matches nothing.
    fn blocks_ancestors(&self, ancestors: &[Option<Url>]) -> bool {
        self.directive("frame-ancestors").is_some_and(|d| !ancestors.iter().all(|a| a.as_ref().is_some_and(|a| !a.origin().is_opaque() && d.sources.iter().any(|s| s.matches_url(a, &self.own, 1)))))
    }

    /// The text of the directive `sandbox`, without its name.
    fn sandbox(&self) -> Option<&str> {
        let directive = self.directive("sandbox").filter(|_| !self.report_only)?;
        Some(&directive.text["sandbox".len()..])
    }

    /// The sample of a violation: the start of the text, if the directive has `'report-sample'`.
    fn sample(&self, directive: &Directive, text: &str) -> String {
        if directive.sources.contains(&Source::ReportSample) { text.chars().take(SAMPLE_CHARS).collect() } else { String::new() }
    }
}

/// True if the integrity metadata has at least one digest, and if each digest is a hash source of the list.
fn hashes_match(sources: &[Source], integrity: &str) -> bool {
    if integrity.is_empty() || !sources.iter().any(|s| matches!(s, Source::Hash(..))) {
        return false;
    }
    let digests: Vec<Source> = integrity.split_ascii_whitespace().filter_map(|item| Source::parse_quoted(item.split('?').next().unwrap_or(""))).filter(|s| matches!(s, Source::Hash(..))).collect();
    !digests.is_empty() && digests.iter().all(|d| sources.contains(d))
}

/// A policy that something violated.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Hit {
    pub(crate) policy: Rc<Policy>,
    /// The effective directive, for the event.
    pub(crate) effective: &'static str,
    /// The directive of the policy that does not permit the thing, for the console.
    pub(crate) text: String,
    pub(crate) sample: String,
}

/// True if one of the policies is not report-only: the page does not do the thing.
pub(crate) fn blocks(hits: &[Hit]) -> bool {
    hits.iter().any(|h| !h.policy.report_only)
}

/// The policies of one document or of one worker. The document, its style cascade, and its open requests share
/// one object: a `meta` element adds a policy while they use it. No function removes a policy.
#[derive(Debug, PartialEq)]
pub(crate) struct Policies {
    list: RefCell<Vec<Rc<Policy>>>,
    /// The origin for a policy of a `meta` element: the origin of the document.
    own: SelfOrigin,
    /// The status of the response of the document, for the event. 0: the document has no response.
    pub(crate) status: u16,
    /// True if a policy came with a header: the page hides the `nonce` attributes then.
    header: Cell<bool>,
    /// `upgrade-insecure-requests` and `block-all-mixed-content` of a policy that is not report-only.
    upgrade: Cell<bool>,
    block_mixed: Cell<bool>,
    /// `require-trusted-types-for 'script'` of a policy: `trusted` for each policy, and `trusted_enforced` for a policy
    /// that is not report-only.
    trusted: Cell<bool>,
    trusted_enforced: Cell<bool>,
    /// The names of the policies of Trusted Types that the scripts made.
    names: RefCell<PolicyList>,
    /// The warnings of the parser for the console (`take_notes`).
    notes: RefCell<Vec<String>>,
    /// The elements whose `style` attribute a policy blocked, until the page reports them
    /// (`policy::report_styles`).
    styles: RefCell<Vec<(NodeId, Vec<Hit>)>>,
}

/// The names of the policies of Trusted Types of a global scope.
#[derive(Clone, Debug, Default, PartialEq)]
struct PolicyList {
    names: HashSet<String>,
    bytes: usize,
}

/// The largest number of warnings and of blocked `style` attributes that wait for the page.
const MAX_WAITING: usize = 200;

impl Default for Policies {
    fn default() -> Policies {
        Policies { list: RefCell::default(), own: SelfOrigin::Opaque, status: 0, header: Cell::new(false), upgrade: Cell::new(false), block_mixed: Cell::new(false), trusted: Cell::new(false), trusted_enforced: Cell::new(false), names: RefCell::default(), notes: RefCell::default(), styles: RefCell::default() }
    }
}

impl Policies {
    /// The policies of the headers of a response.
    pub(crate) fn from_headers(headers: &[(String, String)], url: &str) -> Policies {
        let policies = Policies::default();
        let mut notes = Vec::new();
        let mut own = None;
        for (name, value) in headers {
            let report_only = name.eq_ignore_ascii_case("content-security-policy-report-only");
            if !report_only && !name.eq_ignore_ascii_case("content-security-policy") {
                continue;
            }
            let own = own.get_or_insert_with(|| SelfOrigin::of_url(url));
            for text in value.split(',') {
                if let Some(policy) = Policy::parse(text, report_only, false, own, &mut notes) {
                    policies.add(policy);
                    policies.header.set(true);
                }
            }
        }
        notes.into_iter().for_each(|note| policies.note(note));
        policies
    }

    /// Keeps a warning for the console.
    pub(crate) fn note(&self, text: String) {
        let mut notes = self.notes.borrow_mut();
        if notes.len() < MAX_WAITING {
            notes.push(text);
        }
    }

    pub(crate) fn take_notes(&self) -> Vec<String> {
        std::mem::take(&mut *self.notes.borrow_mut())
    }

    /// Decides if the page can use the text of a `style` attribute, and keeps the violations for the page: the
    /// cascade has no access to its state.
    pub(crate) fn style_attribute_ok(&self, node: NodeId, text: &str) -> bool {
        self.keep_style(node, self.inline_hits(Inline::StyleAttribute, text, ""))
    }

    pub(crate) fn take_styles(&self) -> Vec<(NodeId, Vec<Hit>)> {
        std::mem::take(&mut *self.styles.borrow_mut())
    }

    /// Sets the origin of the document, for the policies of its `meta` elements. `url` gives the origin.
    pub(crate) fn set_own(&mut self, origin: &DocOrigin, url: &str) {
        self.own = match origin {
            DocOrigin::Tuple(_) => SelfOrigin::of_url(url),
            // A document without a server has an opaque origin too; `'self'` has a meaning for it.
            DocOrigin::Opaque(_) => Some(SelfOrigin::of_url(url)).filter(|o| matches!(o, SelfOrigin::Local)).unwrap_or(SelfOrigin::Opaque),
        };
    }

    /// The policies that a `style` element violates. The result is true if its sheet can apply.
    pub(crate) fn style_element_ok(&self, dom: &Dom, node: NodeId) -> bool {
        let hits = self.inline_hits(Inline::Style, &dom.text_content(node), &crate::policy::element_nonce(dom, node));
        self.keep_style(node, hits)
    }

    fn keep_style(&self, node: NodeId, hits: Vec<Hit>) -> bool {
        let ok = !blocks(&hits);
        let mut styles = self.styles.borrow_mut();
        if !hits.is_empty() && styles.len() < MAX_WAITING {
            styles.push((node, hits));
        }
        ok
    }

    /// The sandbox flags of a document with these policies. `around`: the flags without the policies.
    pub(crate) fn sandbox(&self, around: Sandbox) -> Sandbox {
        self.list.borrow().iter().filter_map(|p| p.sandbox().map(str::to_string)).fold(around, |flags, text| Sandbox::parse(Some(&text), flags))
    }

    /// Adds the policy of a `meta` element. Returns true if the document has a new policy.
    pub(crate) fn add_meta(&self, text: &str) -> bool {
        let mut notes = Vec::new();
        let policy = Policy::parse(text, false, true, &self.own, &mut notes);
        notes.into_iter().for_each(|note| self.note(note));
        policy.is_some_and(|policy| self.add(policy))
    }

    /// True if the page hides the `nonce` attributes of the document (HTML Standard, "nonce attributes").
    pub(crate) fn hides_nonces(&self) -> bool {
        self.header.get()
    }

    /// The text of the policies in bytes.
    pub(crate) fn bytes(&self) -> usize {
        self.list.borrow().iter().map(|p| p.text.len()).sum()
    }

    fn hits<'a>(&self, effective: &'static str, sample: &str, check: impl Fn(&Policy) -> Option<&Directive> + 'a) -> Vec<Hit> {
        let list = self.list.borrow();
        list.iter().filter_map(|policy| check(policy).map(|d| Hit { policy: policy.clone(), effective, text: d.text.clone(), sample: policy.sample(d, sample) })).collect()
    }

    /// The policies that a request violates. `report_only`: the report-only policies, or the others.
    pub(crate) fn request_hits(&self, facts: &Facts, report_only: bool) -> Vec<Hit> {
        self.hits(facts.kind.directive(), "", |p| if p.report_only == report_only { p.blocks_request(facts) } else { None })
    }

    /// The policies that inline code violates. `nonce`: see `Policy::blocks_inline`.
    pub(crate) fn inline_hits(&self, inline: Inline, text: &str, nonce: &str) -> Vec<Hit> {
        self.hits(inline.kind().directive(), text, |p| p.blocks_inline(inline, text, nonce))
    }

    /// The policies that forbid a string as code.
    pub(crate) fn eval_hits(&self, text: &str) -> Vec<Hit> {
        let trusted = self.trusted_enforced.get();
        self.hits("script-src", text, |p| p.blocks_eval(trusted))
    }

    /// The policies that forbid the compilation of WebAssembly.
    pub(crate) fn wasm_hits(&self) -> Vec<Hit> {
        self.hits("script-src", "", Policy::blocks_wasm)
    }

    /// True if a sink of Trusted Types must check its value, also if the policies only report.
    pub(crate) fn trusted_types(&self) -> bool {
        self.trusted.get()
    }

    /// The policies that a string in a sink of Trusted Types violates. `text` is the string.
    pub(crate) fn trusted_hits(&self, sink: &str, text: &str) -> Vec<Hit> {
        let sample = format!("{sink}|{}", text.chars().take(SAMPLE_CHARS).collect::<String>());
        let mut hits = self.hits("require-trusted-types-for", "", |p| p.directive("require-trusted-types-for"));
        hits.iter_mut().for_each(|h| h.sample = sample.clone());
        hits
    }

    /// The policies that forbid a new policy of Trusted Types.
    pub(crate) fn policy_name_hits(&self, name: &str) -> Vec<Hit> {
        let again = self.has_policy_name(name);
        let mut hits = self.hits("trusted-types", "", |p| p.blocks_name(name, again));
        hits.iter_mut().for_each(|h| h.sample = name.chars().take(SAMPLE_CHARS).collect());
        hits
    }

    pub(crate) fn has_policy_name(&self, name: &str) -> bool {
        let list = self.names.borrow();
        list.names.contains(name) || (list.bytes + name.len() > MAX_NAME_BYTES && name != "default")
    }

    pub(crate) fn add_policy_name(&self, name: String) {
        let mut list = self.names.borrow_mut();
        // A name costs a block too.
        let bytes = name.len() + 64;
        if list.bytes + name.len() <= MAX_NAME_BYTES || name == "default" {
            list.bytes += if list.names.insert(name) { bytes } else { 0 };
        }
    }

    /// The policies whose directive `name` (`base-uri`, `form-action`) forbids a URL.
    pub(crate) fn url_hits(&self, name: &'static str, url: &Url, redirects: u32) -> Vec<Hit> {
        self.hits(name, "", |p| p.blocks_url(name, url, redirects))
    }

    /// Tells whether `frame-ancestors` forbids a frame in the documents around it. `None`: no policy has the
    /// directive. A report-only policy forbids nothing.
    pub(crate) fn blocks_ancestors(&self, ancestors: &[Option<Url>]) -> Option<bool> {
        let list = self.list.borrow();
        let mut with = list.iter().filter(|p| !p.report_only && p.directive("frame-ancestors").is_some()).peekable();
        with.peek()?;
        Some(with.any(|p| p.blocks_ancestors(ancestors)))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.list.borrow().is_empty()
    }

    fn list(&self) -> Vec<Rc<Policy>> {
        self.list.borrow().clone()
    }

    /// Adds a policy. The same policy two times has no new effect: the result is false.
    fn add(&self, policy: Policy) -> bool {
        let mut list = self.list.borrow_mut();
        if list.iter().any(|p| **p == policy) {
            return false;
        }
        let bytes: usize = list.iter().map(|p| p.text.len()).sum();
        let policy = if list.len() >= MAX_POLICIES || bytes + policy.text.len() > MAX_POLICY_BYTES {
            list.truncate(MAX_POLICIES);
            Policy::closed()
        } else {
            policy
        };
        if list.iter().any(|p| **p == policy) {
            return false;
        }
        if policy.directive("require-trusted-types-for").is_some() {
            self.trusted.set(true);
            self.trusted_enforced.set(self.trusted_enforced.get() || !policy.report_only);
        }
        if !policy.report_only {
            self.upgrade.set(self.upgrade.get() || policy.directive("upgrade-insecure-requests").is_some());
            self.block_mixed.set(self.block_mixed.get() || policy.directive("block-all-mixed-content").is_some());
        }
        list.push(Rc::new(policy));
        true
    }

    /// The policies for a document that inherits them (`about:blank`, `about:srcdoc`) and for a worker with a
    /// local URL. The copy does not change when the first document gets a new policy.
    pub(crate) fn inherit(&self) -> Policies {
        Policies { list: RefCell::new(self.list()), own: self.own.clone(), status: 0, header: self.header.clone(), upgrade: self.upgrade.clone(), block_mixed: self.block_mixed.clone(), trusted: self.trusted.clone(), trusted_enforced: self.trusted_enforced.clone(), names: RefCell::default(), notes: RefCell::default(), styles: RefCell::default() }
    }

    /// The policies for a document that the page itself makes around a response: an image, a text, or an error. The
    /// server wrote no HTML, and its policy would forbid the elements of the page. Only `sandbox` stays.
    pub(crate) fn for_made_document(&self) -> Policies {
        let sandbox = |p: &Rc<Policy>| {
            let directive = p.directive("sandbox")?.clone();
            Some(Rc::new(Policy { text: directive.text.clone(), directives: vec![directive], names: None, report_only: p.report_only, own: p.own.clone() }))
        };
        Policies { list: RefCell::new(self.list().iter().filter_map(sandbox).collect()), status: self.status, ..Policies::default() }
    }

    /// The flags for the document of a frame or for a worker: `upgrade-insecure-requests` and
    /// `block-all-mixed-content` of a document are also for the documents in it.
    pub(crate) fn inherit_flags(&self, parent: &Policies) {
        self.upgrade.set(self.upgrade.get() || parent.upgrade.get());
        self.block_mixed.set(self.block_mixed.get() || parent.block_mixed.get());
    }

    pub(crate) fn upgrades(&self) -> bool {
        self.upgrade.get()
    }

    pub(crate) fn blocks_mixed(&self) -> bool {
        self.block_mixed.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(text: &str, own: &str) -> Policy {
        Policy::parse(text, false, false, &SelfOrigin::of_url(own), &mut Vec::new()).unwrap()
    }

    fn url(text: &str) -> Url {
        Url::parse(text, None).unwrap()
    }

    fn image(sources: &str, own: &str, target: &str, redirects: u32) -> bool {
        let target = url(target);
        policy(&format!("img-src {sources}"), own).blocks_request(&Facts { kind: Kind::Image, url: &target, redirects, nonce: "", integrity: "", parser_inserted: false }).is_none()
    }

    #[test]
    fn a_source_matches_urls() {
        // (the sources, the document, the URL, true if the URL matches)
        let cases: &[(&str, &str, &str, bool)] = &[
            ("'none'", "https://a.test/", "https://a.test/x", false),
            ("'NONE'", "https://a.test/", "https://a.test/x", false),
            ("", "https://a.test/", "https://a.test/x", false),
            ("'none' https://a.test", "https://a.test/", "https://a.test/x", true),
            ("*", "https://a.test/", "http://b.test:81/x", true),
            ("*", "https://a.test/", "data:image/png,a", false),
            ("*", "https://a.test/", "blob:https://a.test/1", false),
            ("data:", "https://a.test/", "data:image/png,a", true),
            ("DATA:", "https://a.test/", "data:image/png,a", true),
            ("http:", "https://a.test/", "https://b.test/", true),
            ("https:", "https://a.test/", "http://b.test/", false),
            ("'self'", "https://a.test/", "https://a.test/x", true),
            ("'self'", "https://a.test/", "https://a.test:8443/x", false),
            ("'self'", "http://a.test/", "https://a.test/x", true),
            ("'self'", "https://a.test/", "http://a.test/x", false),
            ("'self'", "http://a.test:8080/", "https://a.test:8080/x", true),
            ("'self'", "http://a.test:8080/", "https://a.test/x", false),
            ("'self'", "https://a.test/", "https://b.a.test/x", false),
            ("'self'", "data:text/html,a", "data:text/html,b", false),
            ("'self'", "file:///a/b.html", "file:///a/c.png", true),
            ("'self'", "a/b.html", "file:///a/c.png", true),
            ("'self'", "a/b.html", "https://a.test/", false),
            ("a.test", "https://a.test/", "https://a.test/x", true),
            ("a.test", "https://b.test/", "http://a.test/x", false),
            ("a.test", "http://b.test/", "https://a.test/x", true),
            ("A.TEST", "http://b.test/", "http://a.test/x", true),
            ("a.test", "http://b.test/", "http://a.test:81/x", false),
            ("a.test:81", "http://b.test/", "http://a.test:81/x", true),
            ("a.test:*", "http://b.test/", "http://a.test:81/x", true),
            ("http://a.test:80", "http://b.test/", "https://a.test/x", true),
            ("http://a.test:81", "http://b.test/", "https://a.test/x", false),
            ("*.a.test", "http://b.test/", "http://x.a.test/", true),
            ("*.a.test", "http://b.test/", "http://y.x.a.test/", true),
            ("*.a.test", "http://b.test/", "http://a.test/", false),
            ("*.a.test", "http://b.test/", "http://xa.test/", false),
            ("https://*", "http://b.test/", "https://x.test/", true),
            ("https://*:*", "http://b.test/", "https://x.test:8/", true),
            ("https://*", "http://b.test/", "https://x.test:8/", false),
            ("127.0.0.1:8080", "http://b.test/", "http://127.0.0.1:8080/", true),
            ("http://[::1]:8080", "http://b.test/", "http://[::1]:8080/", true),
            ("a.test/img/", "http://b.test/", "http://a.test/img/x.png", true),
            ("a.test/img/", "http://b.test/", "http://a.test/img/a/x.png", true),
            ("a.test/img/", "http://b.test/", "http://a.test/img", false),
            ("a.test/img", "http://b.test/", "http://a.test/img/x.png", false),
            ("a.test/img", "http://b.test/", "http://a.test/img?a=b", true),
            ("a.test/%69mg", "http://b.test/", "http://a.test/img", true),
            ("a.test/img?x=y", "http://b.test/", "http://a.test/img", true),
            ("a.test/", "http://b.test/", "http://a.test/a/b", true),
            // A source that is not valid matches nothing.
            ("a..test", "http://b.test/", "http://a..test/", false),
            ("http://", "http://b.test/", "http://a.test/", false),
            ("a.test:x", "http://b.test/", "http://a.test/", false),
            ("'self", "http://b.test/", "http://b.test/", false),
            ("self", "http://b.test/", "http://b.test/", false),
            ("*a.test", "http://b.test/", "http://xa.test/", false),
        ];
        for (sources, own, target, ok) in cases {
            assert_eq!(image(sources, own, target, 0), *ok, "{sources} {own} {target}");
        }
        // The path has no meaning after a redirect.
        assert!(image("a.test/img/", "http://b.test/", "http://a.test/secret", 1));
        assert!(!image("a.test/img/", "http://b.test/", "http://c.test/img/", 1));
    }

    #[test]
    fn a_kind_uses_the_first_directive_that_the_policy_has() {
        let target = url("https://b.test/x");
        let check = |text: &str, kind: Kind| policy(text, "https://a.test/").blocks_request(&Facts { kind, url: &target, redirects: 0, nonce: "", integrity: "", parser_inserted: true }).map(|d| d.name.clone());
        let d = Some("default-src".to_string());
        for kind in [Kind::Script, Kind::Style, Kind::Image, Kind::Font, Kind::Connect, Kind::Frame, Kind::Worker, Kind::Media] {
            assert_eq!(check("default-src 'self'", kind), d, "{kind:?}");
            assert_eq!(check("default-src b.test", kind), None, "{kind:?}");
            assert_eq!(check(&format!("default-src 'none'; {} b.test", kind.directive()), kind), None, "{kind:?}");
            assert_eq!(check(&format!("default-src b.test; {} 'none'", kind.directive()), kind), Some(kind.directive().to_string()), "{kind:?}");
            assert_eq!(check("base-uri 'none'", kind), None);
        }
        assert_eq!(check("child-src 'none'", Kind::Frame), Some("child-src".to_string()));
        assert_eq!(check("child-src 'none'; script-src *", Kind::Worker), Some("child-src".to_string()));
        assert_eq!(check("child-src *; script-src 'none'", Kind::Worker), None);
        assert_eq!(check("script-src 'none'", Kind::Worker), Some("script-src".to_string()));
        assert_eq!(check("script-src 'none'; script-src-elem b.test", Kind::Script), None);
    }

    #[test]
    fn nonces_hashes_and_strict_dynamic_permit_a_script() {
        let target = url("https://b.test/x.js");
        let check = |sources: &str, nonce: &str, integrity: &str, parser_inserted: bool| {
            policy(&format!("script-src {sources}"), "https://a.test/").blocks_request(&Facts { kind: Kind::Script, url: &target, redirects: 0, nonce, integrity, parser_inserted }).is_none()
        };
        assert!(check("'nonce-abc'", "abc", "", true));
        assert!(!check("'nonce-abc'", "ABC", "", true));
        assert!(!check("'nonce-abc'", "", "", true));
        assert!(!check("'nonce-'", "", "", true));
        assert!(check("b.test 'strict-dynamic'", "", "", false));
        assert!(!check("b.test 'strict-dynamic'", "", "", true));
        assert!(check("b.test 'strict-dynamic' 'nonce-a'", "a", "", true));
        let hash = "sha256-LPJNul+wow4m6DsqxbninhsWHlwfp0JecwQzYpOLmCQ=";
        assert!(check(&format!("'{hash}'"), "", hash, true));
        assert!(check("'sha256-LPJNul-wow4m6DsqxbninhsWHlwfp0JecwQzYpOLmCQ='", "", hash, true));
        assert!(!check(&format!("'{hash}'"), "", "", true));
        assert!(!check(&format!("'{hash}'"), "", &format!("{hash} sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU="), true));
    }

    #[test]
    fn inline_code() {
        let hello = "'sha256-LPJNul+wow4m6DsqxbninhsWHlwfp0JecwQzYpOLmCQ='";
        let check = |sources: &str, inline: Inline, nonce: &str| policy(&format!("default-src {sources}"), "https://a.test/").blocks_inline(inline, "hello", nonce).is_none();
        for inline in [Inline::Script, Inline::ScriptAttribute, Inline::Navigation, Inline::Style, Inline::StyleAttribute] {
            assert!(!check("*", inline, ""), "{inline:?}");
            assert!(check("'unsafe-inline'", inline, ""), "{inline:?}");
            assert!(!check("'unsafe-inline' 'nonce-a'", inline, ""), "{inline:?}");
            assert!(!check("'unsafe-inline' 'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU='", inline, ""), "{inline:?}");
            let style = matches!(inline, Inline::Style | Inline::StyleAttribute);
            assert_eq!(check("'unsafe-inline' 'strict-dynamic'", inline, ""), style, "{inline:?}");
            let element = matches!(inline, Inline::Script | Inline::Style);
            assert_eq!(check("'nonce-a'", inline, "a"), element, "{inline:?}");
            assert_eq!(check(hello, inline, ""), element, "{inline:?}");
            assert!(check(&format!("{hello} 'unsafe-hashes'"), inline, ""), "{inline:?}");
        }
    }

    #[test]
    fn strings_as_code() {
        let blocks = |text: &str| policy(text, "https://a.test/").blocks_eval(false).is_some();
        assert!(blocks("script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'"));
        assert!(blocks("default-src *"));
        assert!(!blocks("default-src *; script-src 'unsafe-eval'"));
        assert!(!blocks("script-src-elem 'none'; img-src 'none'"));
        let wasm = |text: &str| policy(text, "https://a.test/").blocks_wasm().is_some();
        assert!(wasm("script-src 'self' 'unsafe-inline' 'trusted-types-eval'; default-src 'unsafe-eval'"));
        assert!(wasm("default-src *"));
        assert!(!wasm("script-src 'wasm-unsafe-eval'") && !wasm("default-src 'unsafe-eval'") && !wasm("img-src 'none'"));
    }

    #[test]
    fn the_parser_reads_lists_and_gives_warnings() {
        let header = |name: &str, value: &str| (name.to_string(), value.to_string());
        let list = Policies::from_headers(
            &[header("content-security-policy", "img-src a.test; img-src b.test, script-src 'self'"), header("Content-Security-Policy-Report-Only", "style-src 'none'; sandbox"), header("X", "default-src 'none'")],
            "https://a.test/",
        );
        let notes = list.take_notes();
        let texts: Vec<_> = list.list().iter().map(|p| (p.report_only, p.text.clone())).collect();
        assert_eq!(texts, [(false, "img-src a.test; img-src b.test".into()), (false, "script-src 'self'".into()), (true, "style-src 'none'; sandbox".into())]);
        assert_eq!(list.list()[0].directives.len(), 1);
        assert_eq!(notes.len(), 2, "{notes:?}");
        let warnings = |text: &str, meta: bool| {
            let mut notes = Vec::new();
            let policy = Policy::parse(text, false, meta, &SelfOrigin::Opaque, &mut notes);
            (policy.map(|p| p.directives.len()), notes.len())
        };
        assert_eq!(warnings("", false), (None, 0));
        assert_eq!(warnings(" ; ;", false), (None, 0));
        assert_eq!(warnings("no-such-directive a b", false), (None, 1));
        assert_eq!(warnings("require-trusted-types-for 'script'; IMG-SRC *", false), (Some(2), 0));
        assert_eq!(warnings("img-src 'no-such-keyword'", false), (Some(1), 1));
        assert_eq!(warnings("sandbox; frame-ancestors 'none'; report-uri /x; img-src *", true), (Some(1), 3));
        assert_eq!(warnings("sandbox; frame-ancestors 'none'; report-uri /x; img-src *", false), (Some(4), 0));
    }

    #[test]
    fn too_many_policies_close_the_document() {
        let list = Policies::default();
        for i in 0..1000 {
            list.add(policy(&format!("img-src {i}.test"), "https://a.test/"));
        }
        assert!(list.list().len() <= MAX_POLICIES + 1);
        assert_eq!(list.list().last().unwrap().text, Policy::closed().text);
        let list = Policies::default();
        list.add(policy(&format!("img-src {}", "a.test ".repeat(MAX_POLICY_BYTES)), "https://a.test/"));
        assert_eq!(list.list().len(), 1);
        assert_eq!(list.list()[0].text, Policy::closed().text);
        // The same policy again and again is one policy.
        let list = Policies::default();
        for _ in 0..1000 {
            list.add(policy("img-src a.test", "https://a.test/"));
        }
        assert_eq!(list.list().len(), 1);
    }

    #[test]
    fn the_flags_go_to_the_documents_in_a_document() {
        let parent = Policies::default();
        parent.add(policy("upgrade-insecure-requests; block-all-mixed-content", "https://a.test/"));
        let child = Policies::default();
        assert!(!child.upgrades() && !child.blocks_mixed());
        child.inherit_flags(&parent);
        assert!(child.upgrades() && child.blocks_mixed() && child.is_empty());
        // A report-only policy changes no request.
        let only = Policies::default();
        only.add(Policy::parse("upgrade-insecure-requests", true, false, &SelfOrigin::Opaque, &mut Vec::new()).unwrap());
        assert!(!only.upgrades());
    }
}
