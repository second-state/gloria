//! The Cookie Store API (`state.js`): the functions of `cookieStore` and the `change` events.
//!
//! Rust takes the URL, the origin, and the site of a document from `page::Core`. The jar gives only the cookies that
//! `document.cookie` gives too: an `HttpOnly` cookie is not in a list and not in an event.

use super::state::opt_string;
use crate::dom;
use super::{arg, core, dom_err, string, R};
use crate::net::cookie::{Cookie, ParsedSetCookie, SameSite, MAX_ATTRIBUTE_VALUE_LENGTH};
use crate::net::url::Url;
use crate::page::{Core, DocOrigin, Page};
use crate::worker::Home;
use gloria_js::{JsResult, Value, Vm};
use std::collections::{HashMap, HashSet};

/// The largest number of changes of cookies that wait for their event. The page drops the changes above it. The documents
/// whose origin is not the origin of the page have at most one half, so they cannot hide a change from the page.
const MAX_COOKIE_CHANGES: usize = 1000;

/// A document that read `cookieStore`, and the cookies that its scripts saw.
pub(crate) struct Watcher {
    home: Home,
    url: Url,
    same_site: bool,
    /// The origin of the document is not the origin of the page.
    foreign: bool,
    seen: Vec<Cookie>,
}

impl Watcher {
    pub(crate) fn is_for(&self, home: Home) -> bool {
        self.home == home
    }
}

/// A thing that waits for a task of its document.
pub(crate) enum Note {
    Changed(Box<Cookie>),
    Deleted(Box<Cookie>),
    /// The promise of the operation with this number gets its result, after the events of the operation.
    Done(f64),
}

fn same_cookie(a: &Cookie, b: &Cookie) -> bool {
    a.value == b.value && a.expiry == b.expiry && a.secure == b.secure && a.same_site == b.same_site
}

/// The identity of a cookie in the jar.
fn key(c: &Cookie) -> (&str, &str, bool, &str) {
    (&c.name, &c.domain, c.host_only, &c.path)
}

impl Core {
    /// The URL of the cookies of the current document. `None`: the document has no cookies.
    fn cookie_url(&self) -> Option<Url> {
        if matches!(self.origin, DocOrigin::Opaque(_)) {
            return None;
        }
        Url::parse(self.origin_url(), None).ok().filter(|u| matches!(u.scheme(), "http" | "https"))
    }

    /// Starts to look for the changes of the cookies of the current document.
    fn watch_cookies(&mut self, foreign: bool) {
        let (home, same_site) = (self.home(), !self.third_party);
        if self.cookie_watchers.iter().any(|w| w.home == home) {
            return;
        }
        let Some(url) = self.cookie_url() else { return };
        let now = self.hosts.clock.unix_time();
        let seen = self.cookies.script_cookies(&url, same_site, now);
        self.cookie_watchers.push(Watcher { home, url, same_site, foreign, seen });
    }

    /// The steps of a change of the jar: each watcher reads the full jar.
    pub(crate) fn cookie_steps(&self) -> u64 {
        (self.cookies.cookies().len() as u64 / 8 + 1) * (self.cookie_watchers.len() as u64 + 1)
    }

    /// Records the changes for each document with a `cookieStore`. Each function that changes the jar calls it, so that each
    /// change has an event. A page that does not read `cookieStore` has no work here.
    pub(crate) fn cookies_changed(&mut self) {
        if self.cookie_watchers.is_empty() {
            return;
        }
        let now = self.hosts.clock.unix_time();
        let foreign: Vec<Home> = self.cookie_watchers.iter().filter(|w| w.foreign).map(|w| w.home).collect();
        for w in &mut self.cookie_watchers {
            let new = self.cookies.script_cookies(&w.url, w.same_site, now);
            if new == w.seen {
                continue;
            }
            let old = std::mem::take(&mut w.seen);
            let before: HashMap<_, &Cookie> = old.iter().map(|c| (key(c), c)).collect();
            let after: HashSet<_> = new.iter().map(key).collect();
            let gone = old.iter().filter(|c| !after.contains(&key(c))).map(|c| Note::Deleted(Box::new(c.clone())));
            let changed = new.iter().filter(|c| !before.get(&key(c)).is_some_and(|o| same_cookie(o, c))).map(|c| Note::Changed(Box::new(c.clone())));
            let mut room = MAX_COOKIE_CHANGES.saturating_sub(self.cookie_notes.len());
            if w.foreign {
                let held = self.cookie_notes.iter().filter(|(home, _)| foreign.contains(home)).count();
                room = room.min((MAX_COOKIE_CHANGES / 2).saturating_sub(held));
            }
            self.cookie_notes.extend(gone.chain(changed).take(room).map(|note| (w.home, note)));
            drop(after);
            w.seen = new;
        }
    }
}

impl Page {
    /// Gives the documents the events of their cookies: one task for each event.
    pub(crate) fn give_cookie_events(&mut self) {
        if self.c.cookie_watchers.is_empty() && self.c.cookie_notes.is_empty() {
            return;
        }
        let frames = self.frame_ids();
        self.c.cookie_watchers.retain(|w| frames.contains(&w.home.frame));
        // The host can change the jar (`Page::cookies_mut`), and a cookie can expire.
        self.c.cookies_changed();
        for (home, note) in std::mem::take(&mut self.c.cookie_notes) {
            if !frames.contains(&home.frame) {
                continue;
            }
            self.in_owner(home.doc, home.frame, None, move |page| {
                page.task(move |vm| {
                    let (what, value) = match &note {
                        Note::Changed(c) => ("changed", item(vm, c, false)),
                        Note::Deleted(c) => ("deleted", item(vm, c, true)),
                        Note::Done(id) => ("done", Value::num(*id)),
                    };
                    let what = vm.str(what);
                    super::hook(vm, "cookieNote", &[what, value])
                });
            });
        }
    }
}

/// The values of a `CookieListItem`: the name, the value, the domain or null, the path, the expiry in milliseconds or null,
/// `secure`, and `sameSite`. A deleted cookie has no value and no expiry.
fn item(vm: &mut Vm, c: &Cookie, deleted: bool) -> Value {
    let same_site = match c.same_site {
        SameSite::None => Some("none"),
        SameSite::Strict => Some("strict"),
        SameSite::Lax => Some("lax"),
        SameSite::Default => (!deleted).then_some("lax"),
    };
    let values = vec![
        vm.str(&c.name),
        if deleted { Value::UNDEFINED } else { vm.str(&c.value) },
        if c.host_only { Value::NULL } else { vm.str(&c.domain) },
        vm.str(&c.path),
        match c.expiry {
            _ if deleted => Value::UNDEFINED,
            Some(t) => Value::num(t as f64 * 1000.0),
            None => Value::NULL,
        },
        Value::bool(c.secure),
        same_site.map_or(Value::UNDEFINED, |s| vm.str(s)),
    ];
    Value::obj(vm.new_array(values))
}

/// The URL of the cookies of the document of the script, or the exception.
fn place(vm: &mut Vm) -> JsResult<Url> {
    // A script can remove the frame of the document and use its store in the same task.
    let here = dom::state(vm).page.as_deref().is_some_and(|c| !c.dead && !crate::frames::left(vm, c, c.frame_id));
    let found = core(vm).filter(|_| here).map(|c| c.cookie_url());
    match found {
        Some(Some(url)) => {
            // The functions read the full jar.
            let steps = core(vm).map_or(0, |c| c.cookie_steps());
            vm.tick(steps)?;
            Ok(url)
        }
        Some(None) => dom_err(vm, "SecurityError", "The document has no cookies"),
        None => dom_err(vm, "InvalidStateError", "The document is not active"),
    }
}

/// `$.cookieList(name, url)`: the cookies as lists of `item`. An undefined name: each name. The URL must be the URL of the document.
fn cookie_list(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let own = place(vm)?;
    let name = opt_string(vm, arg(args, 0))?;
    if let Some(text) = opt_string(vm, arg(args, 1))? {
        let base = core(vm).and_then(|c| Url::parse(&c.base_url, None).ok());
        let without_fragment = |u: &Url| u.serialize(true);
        if !Url::parse(&text, base.as_ref()).is_ok_and(|u| without_fragment(&u) == without_fragment(&own)) {
            return vm.type_err("The URL is not the URL of the document");
        }
    }
    let Some(c) = core(vm) else { return Ok(Value::UNDEFINED) };
    let now = c.hosts.clock.unix_time();
    let mut list = c.cookies.script_cookies(&own, !c.third_party, now);
    if let Some(name) = name {
        let name = name.trim_matches(['\t', ' ']);
        list.retain(|c| c.name == name);
    }
    let items = list.iter().map(|c| item(vm, c, false)).collect();
    Ok(Value::obj(vm.new_array(items)))
}

/// `$.cookieSet(name, value, domain, path, expires, maxAge, sameSite)`: "Set a cookie" of the standard. `expires` is null or a time
/// in milliseconds, and `maxAge` is null or a number of seconds. A null value deletes the cookie.
fn cookie_set(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let url = place(vm)?;
    let trimmed = |text: String| text.trim_matches(['\t', ' ']).to_string();
    let name = trimmed(string(vm, arg(args, 0))?);
    let value = opt_string(vm, arg(args, 1))?.map(trimmed);
    let domain = opt_string(vm, arg(args, 2))?;
    let mut path = string(vm, arg(args, 3))?;
    let deleted = value.is_none();
    // A cookie without a name needs a value.
    let value = value.unwrap_or_else(|| "deleted".to_string());
    let bad = |text: &str| text.contains(|c: char| c == ';' || c.is_ascii_control());
    let starts = |prefix: &str| name.get(..prefix.len()).is_some_and(|s| s.eq_ignore_ascii_case(prefix));
    let problem = if bad(&name) || bad(&value) || bad(&path) || domain.as_deref().is_some_and(bad) {
        "A cookie cannot have a ';' or a control character"
    } else if name.contains('=') {
        "The name of a cookie cannot have a '='"
    } else if name.is_empty() && (value.is_empty() || value.contains('=')) {
        "A cookie without a name needs a value without a '='"
    } else if starts("__Http-") || starts("__Host-Http-") {
        "A script cannot set a cookie with this prefix"
    } else if domain.as_deref().is_some_and(|d| d.is_empty() || d.starts_with('.') || d.len() > MAX_ATTRIBUTE_VALUE_LENGTH) {
        "The domain of the cookie is not valid"
    } else if !path.is_empty() && !path.starts_with('/') {
        "The path of a cookie starts with '/'"
    } else if starts("__Host-") && (domain.is_some() || path != "/") {
        "A cookie with the prefix '__Host-' has the path '/' and no domain"
    } else {
        ""
    };
    if !problem.is_empty() {
        return vm.type_err(problem);
    }
    let host = url.hostname();
    // The only domain of a host without a dot is the host.
    let domain = domain.map(|d| d.to_ascii_lowercase()).filter(|d| *d != host || host.contains('.'));
    if !path.is_empty() {
        let mut place = url.clone();
        place.set_pathname(&path);
        path = place.pathname();
        if !path.ends_with('/') {
            path.push('/');
        }
        if path.len() > MAX_ATTRIBUTE_VALUE_LENGTH {
            return vm.type_err("The path of the cookie is too long");
        }
    }
    let seconds = |v: Value, unit: f64| v.as_num().map(|n| (n / unit).floor().clamp(-1e15, 1e15) as i64);
    let (expires, max_age) = (seconds(arg(args, 4), 1000.0), seconds(arg(args, 5), 1.0));
    let same_site = match string(vm, arg(args, 6))?.as_str() {
        "none" => SameSite::None,
        "lax" => SameSite::Lax,
        _ => SameSite::Strict,
    };
    let parsed = ParsedSetCookie { name, value, expires, max_age: if deleted { Some(0) } else { max_age }, domain, path: (!path.is_empty()).then_some(path), secure: true, http_only: false, same_site };
    let Some(c) = core(vm) else { return Ok(Value::UNDEFINED) };
    let now = c.hosts.clock.unix_time();
    let stored = c.cookies.try_store(parsed, &url, false, !c.third_party, now, &crate::navigate::no_public_suffix);
    c.cookies_changed();
    if stored.is_none() {
        return vm.type_err("The cookie is not valid for this document");
    }
    Ok(Value::UNDEFINED)
}

/// `$.cookieWatch()`: the document starts to get the changes of its cookies (`hooks.cookieNote`).
fn cookie_watch(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    super::with_core(vm, |vm, c| {
        let foreign = crate::frames::foreign_core(vm, c);
        c.watch_cookies(foreign);
    });
    Ok(Value::UNDEFINED)
}

/// `$.cookieDone(id)`: the hook gets the number after the changes that wait.
fn cookie_done(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    if let (Some(id), Some(c)) = (arg(args, 0).as_num(), core(vm)) {
        let home = c.home();
        c.cookie_notes.push((home, Note::Done(id)));
    }
    Ok(Value::UNDEFINED)
}

pub(super) fn install_internal(vm: &mut Vm, internal: gloria_js::ObjId) {
    let list: &[super::Method] = &[("cookieList", 2, cookie_list), ("cookieSet", 7, cookie_set), ("cookieWatch", 0, cookie_watch), ("cookieDone", 1, cookie_done)];
    for (name, length, f) in list {
        vm.method(internal, name, *length, *f);
    }
}
