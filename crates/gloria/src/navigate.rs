//! Navigation and loading: requests for documents, redirects, cookies, the decoding of a response, the kinds of
//! documents, error pages, the session history, and the events for the host.
//!
//! Redirects: the page follows a redirect itself when a response has a redirect status and a `Location` header.
//! A host that follows redirects in its `Network` gives the last response with the last URL: the page trusts
//! that URL. Then the host must also process the `Set-Cookie` headers of the hops that the page does not see.

use crate::budget::Charge;
use crate::dom::{Dom, DomTree, ElementState, NodeId};
use crate::forms::ValidationProblem;
use crate::geom::Point;
use crate::host::{NetworkEvent, Request, RequestId, ResourceKind};
use crate::net::cookie::{CookieJar, RequestContext};
use crate::net::encoding::{self, Encoding, EncodingLookup};
use crate::net::cache::{CacheMode, CacheUse};
use crate::net::http;
use crate::net::url::{percent_decode_to_string, Url, MAX_URL_LEN};
use crate::frames::HandOff;
use crate::policy::potentially_trustworthy;
use gloria_js::Value;
use crate::download::{name_for, Disposition, Download, FileData};
use crate::net::mime::MimeType;
use crate::page::{Core, DocOrigin, Initiator, Load, LogLevel, Page, Pending};
use std::cell::{Cell, Ref, RefCell};
use std::rc::{Rc, Weak};

/// What the page tells the host. `Page::take_events` returns the events in the order in which they occurred.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PageEvent {
    /// The page sent the request for a document.
    NavigationStarted { url: String },
    /// A response came from the HTTP cache of the page (`Page::set_http_cache`), and not from the Network
    /// interface. `validated`: the cache asked the server with a conditional request, and the answer was 304.
    FromCache { url: String, validated: bool },
    /// A response sent the navigation to another URL.
    Redirected { from: String, to: String },
    /// The page shows a new document. `status` is the status of the response, or 0 without a response.
    NavigationCommitted { url: String, status: u16 },
    /// The navigation ended and the page keeps its document: the response has no content, or the page cannot
    /// show its content.
    NavigationAborted { url: String },
    /// `Page::url` changed: a new document, or a new fragment in the same document.
    UrlChanged { url: String },
    TitleChanged { title: String },
    /// The document and its style sheets and images are complete.
    LoadFinished { url: String },
    /// The request for a document failed. The page shows an error page.
    LoadFailed { url: String, error: String },
    /// The response is not a document that the page can show. `Download` follows, if the page permits the download.
    UnsupportedContent { url: String, content_type: String },
    /// The page asks the host to save a file: the user activated a link with a `download` attribute, a response has
    /// `Content-Disposition: attachment`, or the page cannot show a response.
    Download(Box<crate::download::Download>),
    /// The page gave no `Download` for this URL: the sandbox of a frame does not allow it, or the page asked for
    /// too many files after one action of the user (`Page::set_download_limit`).
    DownloadBlocked { url: String, reason: String },
    /// A script of a document of `origin` called `window.print()`. A host that prints calls `Page::begin_print` and
    /// `Page::end_print`.
    PrintRequested { origin: String },
    /// A script asks for the full screen for an element of the document of `origin`. The host answers with
    /// `Page::set_fullscreen`. The event comes only after `Page::set_fullscreen_supported(true)`.
    FullscreenRequested { origin: String },
    /// The page left the full screen, or its document went away: the host shows its usual window again.
    FullscreenEnded,
    /// The icons, the theme color, or the manifest of the page changed (`Page::page_info`).
    PageInfoChanged,
    /// The load of an icon ended (`Page::request_icon`). `ok`: `Page::take_icon` gives its image.
    IconLoaded { url: String, ok: bool },
    /// The result of the text search changed (`Page::find`): the search read more of the page, or the page changed. A call of
    /// `find` or of `find_next` gives its result to the caller, and it gives no event.
    FindUpdated(crate::find::FindResult),
    /// The user activated a link with a scheme that the page does not load (`mailto:`, `tel:`, and others), or
    /// a script called `window.open(url)`. The page does not open a second view: the host decides.
    OpenUrlRequest { url: String },
    /// The document has an encoding without a decoder. The page decoded it as windows-1252.
    UnsupportedEncoding { url: String, encoding: String },
    /// `Page::text_input_state` changed.
    TextInputChanged,
    /// A script threw an error, or rejected a promise, and no code of the page handled it. The console log has
    /// the same message. `url` is the URL of the script if a script element runs, or the URL of the document.
    /// `line` and `column` are the position in the file `url`: for a script in the text of a document, the line
    /// is a line of the document. Both start at 1. They are `None` when the engine does not know the position
    /// (a promise that was rejected with a value that is not an Error object). `stack` is the text of
    /// `error.stack`: the message, then one line for each call.
    ScriptError { message: String, url: String, line: Option<u32>, column: Option<u32>, stack: Option<String> },
    /// A task of a script needed more memory than the heap limit of the page (`Page::set_heap_limit`), and the
    /// page stopped the task. The script cannot catch this end. The console log has a line. `url` is the URL
    /// of the document of the task. The memory that the documents hold stays: the host can navigate away.
    OutOfMemory { url: String },
    /// An image of the document `url` had no room in the image limit of the page (`Page::set_image_limit`), and the
    /// page does not show it. The event comes one time for each document. The page works as before without the image,
    /// so it is not `OutOfMemory`.
    ImageOutOfMemory { url: String },
    /// A script called `window.close()`. The host decides whether it closes the view.
    CloseRequest,
    /// A script changed `localStorage` of this origin. The host saves `Page::storage()`.
    StorageChanged { origin: String },
    /// A transaction changed the databases of IndexedDB of this origin. A host that keeps them saves
    /// `Databases::snapshot` of the origin (`Page::databases`).
    DatabasesChanged { origin: String },
    /// A form submission stopped because a control is not valid.
    ValidationFailed { node: NodeId, problem: ValidationProblem, message: String },
    /// The user activated a date field or a color well. A host that has a picker shows it and gives the value
    /// to `Page::set_picked_value`. `value` is the value of the control, and `rect` is its border box in the
    /// viewport of the page. A host without a picker ignores the event: the user types a date as text.
    /// For a file control, `value` is empty or a name, and the host answers with `Page::set_picked_files`.
    PickerRequested { node: NodeId, kind: crate::input::PickerKind, value: String, rect: crate::geom::Rect },
    /// The user asked for a context menu, and no listener canceled the `contextmenu` event. A host that has a menu shows
    /// it. For a long press on text, the page selected a word.
    ContextMenu(crate::input::ContextMenu),
    /// The page did not load a document into a frame, and the frame shows nothing: the URL has a scheme that a
    /// frame does not show, the page has too many frames, or a header of the response forbids a frame. A frame
    /// of another origin loads. `url` is the URL of the document and `reason` is a text for a person
    /// (`docs/browser-design.md`, section 9, "Frames", has the list). The console log has the same text.
    /// A sandboxed frame that called `window.open(url)` also gives this event: the page does not open a view that
    /// must keep the sandbox, and the frame keeps its document.
    FrameBlocked { url: String, reason: String },
}

/// The settings of the requests of a page.
#[derive(Clone, Debug, PartialEq)]
pub struct NavSettings {
    /// The value of the `User-Agent` header. An empty text sends no header.
    pub user_agent: String,
    /// The value of the `Accept-Language` header. An empty text sends no header.
    pub accept_language: String,
    /// The largest number of redirects of one request.
    pub max_redirects: u32,
    /// The longest time in milliseconds that a synchronous `XMLHttpRequest` without a `timeout` waits for the
    /// network. The page does nothing else during this time.
    pub sync_request_limit_ms: u32,
}

impl Default for NavSettings {
    fn default() -> Self {
        NavSettings { user_agent: format!("Mozilla/5.0 Gloria/{}", env!("CARGO_PKG_VERSION")), accept_language: "en".to_string(), max_redirects: 20, sync_request_limit_ms: 10_000 }
    }
}

/// A request for a document.
#[derive(Clone, Debug)]
pub struct NavRequest {
    pub url: String,
    pub method: String,
    pub body: Vec<u8>,
    /// The value of the `Content-Type` header of the body.
    pub content_type: Option<String>,
    /// The document that asked, if its policies have a word about the navigation (`Page::nav_request`).
    pub(crate) client: Option<crate::policy::Client>,
    /// The part of the message budget that the body of a form takes.
    pub(crate) held: Option<std::rc::Rc<crate::budget::Charge>>,
    pub(crate) start: NavStart,
}

/// What the Navigation API knows about the start of a navigation (`js/navigation.rs`).
#[derive(Clone, Debug, Default)]
pub(crate) struct NavStart {
    /// The element that started the navigation: a link, a submit button, or a form.
    pub(crate) source: Option<NodeId>,
    /// An action of the user on a link, a button, or a form started the navigation.
    pub(crate) user: bool,
    /// The host started the navigation (`Page::load`), or a document of another origin. The document learns of it only
    /// if the document stays.
    pub(crate) outside: bool,
    /// The document had its `navigate` event already (`navigation.navigate()`).
    pub(crate) announced: bool,
    /// The state of `navigation.navigate(url, { state })`.
    pub(crate) state: Option<Rc<HistoryState>>,
    /// The `download` attribute of the link: the navigation gives a file to the host.
    pub(crate) download: Option<String>,
    /// A form sends its entries in the body.
    pub(crate) post: bool,
}

impl NavRequest {
    pub fn get(url: &str) -> NavRequest {
        NavRequest { url: url.to_string(), method: "GET".to_string(), body: Vec::new(), content_type: None, client: None, held: None, start: NavStart::default() }
    }
}

/// What a navigation does to the session history.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum NavKind {
    /// A new entry after the current one. The entries after it go away.
    New,
    /// The current entry gets a new document.
    Reload,
    /// A new entry takes the place of the current one (`location.replace`).
    Replace,
    /// The entry with this index becomes the current one.
    Traverse(usize),
}

/// What a script can read about the navigation that made its document.
#[derive(Default)]
pub(crate) struct Navigation {
    /// `navigate`, `reload`, or `back_forward`.
    pub(crate) kind: &'static str,
    pub(crate) status: u16,
    pub(crate) url: String,
    /// `push`, `replace`, `reload`, or `traverse` (`navigation.activation`).
    pub(crate) how: &'static str,
    /// The entry that the frame showed before.
    pub(crate) from: Option<Rc<HistoryEntry>>,
    /// A script of the document read `window.navigation`. The page gives the events of the Navigation API only then.
    pub(crate) api: bool,
}

/// A navigation that waits for its response.
pub(crate) struct PendingNav {
    id: RequestId,
    kind: NavKind,
    request: NavRequest,
    /// The URL of the request before its redirects, for the report of a violation.
    first: String,
    /// The URL of the document that started the navigation, for `Referer` and `Origin`.
    initiator: String,
    /// The referrer policy of the request: the policy of the document that asked, or of its element.
    policy: ReferrerPolicy,
    /// True if the document that asked has an opaque origin (a sandboxed frame).
    opaque: bool,
    /// The sandbox of the document that asked forbids a download, and the user did something in that document.
    no_downloads: bool,
    active: bool,
    /// The response is a file for the host with more bytes than the page keeps.
    too_large: bool,
    /// The value of `Sec-Fetch-Site` of the requests of the navigation until now.
    site: Relation,
    redirects: u32,
    status: u16,
    headers: Vec<(String, String)>,
    data: Vec<u8>,
    /// The document around the frame and the entry of its performance timeline, if the `src` attribute of the frame
    /// started the navigation. The document does not learn of the other navigations of the frame.
    timing: Option<FrameTiming>,
}

/// True for the types of the documents that the page parses. A response without a type is HTML.
fn is_html_type(essence: &str) -> bool {
    matches!(essence, "" | "text/html" | "application/xhtml+xml")
}

/// True for the types that the page shows as text.
fn is_text_type(mime: &MimeType) -> bool {
    mime.essence().starts_with("text/") || mime.is_json() || mime.is_javascript() || mime.is_xml()
}

impl PendingNav {
    fn mime(&self) -> Option<MimeType> {
        http::extract_mime_type(&header_values(&self.headers, "content-type"))
    }

    fn mime_type(&self) -> String {
        self.mime().map(|m| m.essence()).unwrap_or_default()
    }

    /// The server asks for a download. An error response is not a file.
    fn is_attachment(&self) -> bool {
        self.status < 400 && header(&self.headers, "content-disposition").is_some_and(|h| Disposition::parse(h).attachment)
    }

    /// True if the response is a file for the host and not a document. The headers decide.
    fn is_file(&self) -> bool {
        let shows = |m: &MimeType| m.is_image() || is_html_type(&m.essence()) || is_text_type(m);
        !matches!(self.status, 204 | 205) && (self.is_attachment() || (self.status < 400 && self.mime().is_some_and(|m| !shows(&m))))
    }
}

/// The identity of a document (`Core::doc_id`), and the record of a request for it.
pub(crate) type FrameTiming = (u64, Box<crate::resource_timing::Record>);

/// The largest number of steps of the joint session history of the page (`crate::joint`). A script controls the number
/// of entries (`history.pushState` in a loop), and each entry can have a state. Firefox
/// (`browser.sessionhistory.max_entries`) and Chrome keep 50 entries: a new entry above the limit removes the oldest step.
pub(crate) const MAX_HISTORY_ENTRIES: usize = 50;

/// The largest number of bytes of the URLs and of the referrers of the entries of the session history of one
/// frame (`HistoryEntry::text_bytes`). A script controls them (`history.pushState`, `location.hash`), and one URL
/// can have 2 MiB (`MAX_URL_LEN`): without this limit, 50 entries of a frame held 100 MiB that no budget counts.
/// Usual entries have less than 1 KiB, so the limit removes entries only for long URLs. Above the limit the oldest
/// entries go away, as above `MAX_HISTORY_ENTRIES`. The current entry stays.
pub(crate) const MAX_HISTORY_TEXT_BYTES: usize = 2 << 20;

/// The largest size of the state of one history entry: the bytes of its JSON text. Firefox has the same limit
/// (`browser.history.maxStateObjectSize`). `history.pushState` with a larger state throws a `DataCloneError`.
pub(crate) const MAX_STATE_BYTES: usize = 16 << 20;

/// The state of a history entry (`history.pushState`): the JSON text of the structured clone. The text is in the
/// budget of the session history of the page (`Core::history_held`) while an entry, the action queue, or a
/// document holds it. The entries and the document share one copy.
///
/// A `pushState` without room discards the states of the oldest entries of other documents of its frame
/// (`js::state`): the text and the bytes go at once, and the page removes the entries after the task
/// (`Page::drop_discarded_entries`).
pub(crate) struct HistoryState {
    held: RefCell<Option<(String, Charge)>>,
    bytes: usize,
    foreign: bool,
}

impl HistoryState {
    pub(crate) fn new(text: String, charge: Charge, foreign: bool) -> Rc<HistoryState> {
        let bytes = charge.bytes();
        Rc::new(HistoryState { held: RefCell::new(Some((text, charge))), bytes, foreign })
    }

    /// The JSON text, or the empty text (no state) if the state was discarded.
    pub(crate) fn text(&self) -> Ref<'_, str> {
        Ref::map(self.held.borrow(), |h| h.as_ref().map_or("", |(text, _)| text.as_str()))
    }

    /// The bytes in the budget, and true if a foreign document holds them. `None` if the state was discarded.
    pub(crate) fn charge(&self) -> Option<(usize, bool)> {
        self.held.borrow().as_ref().map(|_| (self.bytes, self.foreign))
    }

    pub(crate) fn discarded(&self) -> bool {
        self.held.borrow().is_none()
    }

    pub(crate) fn discard(&self) {
        self.held.borrow_mut().take();
    }
}

impl PartialEq for HistoryState {
    fn eq(&self, other: &HistoryState) -> bool {
        *self.text() == *other.text()
    }
}

impl std::fmt::Debug for HistoryState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HistoryState({} bytes)", self.bytes)
    }
}

/// The names and the states of a history entry. The entry of the page and the copy for the scripts (`HistoryView`) share
/// them.
#[derive(Clone, Default)]
pub(crate) struct EntryFacts {
    /// The names of the place in the session history and of the entry in it (`NavigationHistoryEntry.key`, `id`).
    /// 0: no script read the name until now.
    pub(crate) key: Rc<Cell<u128>>,
    pub(crate) id: Cell<u128>,
    /// The state of `history.pushState`.
    pub(crate) state: RefCell<Option<Rc<HistoryState>>>,
    /// The state of the Navigation API (`getState()`), as a text of the same form.
    pub(crate) nav_state: RefCell<Option<Rc<HistoryState>>>,
}

impl EntryFacts {
    pub(crate) fn new(state: Option<Rc<HistoryState>>, nav_state: Option<Rc<HistoryState>>) -> EntryFacts {
        EntryFacts { state: RefCell::new(state), nav_state: RefCell::new(nav_state), ..EntryFacts::default() }
    }

    /// The two states.
    pub(crate) fn states(&self) -> impl Iterator<Item = Rc<HistoryState>> {
        self.state.borrow().clone().into_iter().chain(self.nav_state.borrow().clone())
    }
}

/// The session history as a script sees it in its task: `Page::lend` copies the entries of the page if they changed, and
/// `history.pushState` changes the copy at once (`js::state`). The page changes its own entries after the task.
#[derive(Default)]
pub(crate) struct HistoryView {
    pub(crate) entries: Vec<Rc<HistoryEntry>>,
    pub(crate) index: usize,
    /// `HistoryEntry::document` of the document.
    pub(crate) document: u64,
    /// Counts the changes: `navigation.js` keeps its list for one number.
    pub(crate) version: u64,
}

impl HistoryView {
    /// The change of the entries that `Page::push_state` makes after the task.
    pub(crate) fn push(&mut self, entry: Rc<HistoryEntry>, replace: bool) {
        self.version += 1;
        if replace {
            if let Some(current) = self.entries.get_mut(self.index) {
                *current = entry;
            }
            return;
        }
        self.entries.truncate(self.index + 1);
        self.entries.push(entry);
        let mut gone = self.entries.len().saturating_sub(MAX_HISTORY_ENTRIES);
        let mut over = self.entries[gone..].iter().map(|e| e.text_bytes()).sum::<usize>().saturating_sub(MAX_HISTORY_TEXT_BYTES);
        while over > 0 && gone + 1 < self.entries.len() {
            over = over.saturating_sub(self.entries[gone].text_bytes());
            gone += 1;
        }
        self.entries.drain(..gone);
        self.index = self.entries.len() - 1;
    }
}

/// One entry of the session history.
#[derive(Clone)]
pub(crate) struct HistoryEntry {
    pub facts: Rc<EntryFacts>,
    pub url: String,
    pub scroll: Point,
    /// `history.scrollRestoration` is `manual`: a traversal to the entry does not restore the scroll position.
    pub manual_scroll: bool,
    /// The number of the document. Two entries with one number differ only in the fragment.
    pub document: u64,
    /// `document.referrer` of the document of the entry.
    pub referrer: String,
    /// For an `about:` document or a `data:` document of a frame: its origin, the URL that gives the origin, and
    /// its policies. A traversal to the entry makes a document with this origin, so the state of the entry stays
    /// with the origin that wrote it.
    pub about_origin: Option<crate::page::Creator>,
    /// The step of the entry in the joint session history (`crate::joint`). Two entries of one frame have two steps,
    /// and a replacement keeps the step.
    pub step: u64,
    /// The number of the session histories of the frames of the document that the page keeps after the document went
    /// away (`Page::saved`), or 0.
    pub saved: u64,
}

/// The name of a frame in the frames of its parent document, for a document that comes back (`SavedFrame`). The HTML
/// Standard has no way to find the frame of a nested history in a new document ("nested history": "This will later
/// contain ways to identify a child navigable across reloads"). This is the way of Chrome: the `name` attribute of the
/// element when it gets its frame, if no other frame of the document has that name, or else the place of the frame in
/// the frames that the document made, in the order in which they came. A frame that a script made has no name: Chrome
/// does not give it its session history again, because a script can make it at another place the next time.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum FrameName {
    Named(String),
    Place(u32),
}

impl FrameName {
    /// A longer `name` attribute names the frame by its place: the saved session histories keep the names.
    const MAX_NAME_BYTES: usize = 256;

    /// The name of a new frame. `parser`: the parser of the document made its element. `place` is the number of the
    /// frames that the document made before, and `others` are the names of its other frames.
    pub(crate) fn of<'a>(parser: bool, attr: &str, place: u32, mut others: impl Iterator<Item = &'a FrameName>) -> Option<FrameName> {
        if !parser {
            return None;
        }
        let named = !attr.is_empty() && attr.len() <= Self::MAX_NAME_BYTES && !others.any(|n| matches!(n, FrameName::Named(other) if other == attr));
        Some(if named { FrameName::Named(attr.to_string()) } else { FrameName::Place(place) })
    }
}

/// The session history of a frame of a document that went away. A traversal to the document gives it to the frame
/// with the same name (`FrameRec::history_name`).
pub(crate) struct SavedFrame {
    pub(crate) name: FrameName,
    pub(crate) entries: Vec<Rc<HistoryEntry>>,
    pub(crate) index: usize,
    /// The number of the last document of the frame (`NavState::document`): the next document gets another number.
    pub(crate) document: u64,
}

/// The decision of the listeners of a `navigate` event.
#[derive(Clone, Copy, PartialEq)]
enum Verdict {
    Go,
    /// A listener canceled the navigation.
    Stop,
    /// A listener took the navigation (`intercept()`). The document stays, and it has the URL already.
    Intercepted,
}

impl HistoryEntry {
    /// The entry gets a new document. Its states stay only with their origin: a redirect can give the entry a document
    /// of another origin.
    fn enter(&mut self, document: u64, url: &str) {
        if !state_stays(&self.url, url) {
            self.facts = Rc::default();
            // The frames of the document of another origin do not get the session histories of the first one.
            self.saved = 0;
        }
        self.document = document;
        self.url = url.to_string();
        self.about_origin = None;
    }

    /// The bytes of the text of the entry for `MAX_HISTORY_TEXT_BYTES`.
    fn text_bytes(&self) -> usize {
        self.url.len() + self.referrer.len() + self.about_origin.as_ref().map_or(0, |c| c.origin_url.len() + c.csp.bytes())
    }
}

pub(crate) struct NavState {
    /// `document.referrer` of the document that the page commits next.
    next_referrer: String,
    /// The state of the Navigation API for the entry of that document.
    next_state: Option<Rc<HistoryState>>,
    /// True if the document that the page commits next comes from a reload (`Core::revalidate`).
    pub(crate) reload_commit: bool,
    /// True while the page dispatches `beforeunload`, `pagehide`, or `unload`: a script cannot start a navigation
    /// then, and the session history does not change (`Page::frame_work`).
    pub(crate) unloading: bool,
    pub entries: Vec<Rc<HistoryEntry>>,
    pub index: usize,
    /// The entries changed since the last copy for the scripts (`Core::history`).
    pub(crate) changed: bool,
    document: u64,
    pending: Option<PendingNav>,
    /// The time of the Clock and the URL of a `Refresh`.
    refresh: Option<(f64, String)>,
    /// The scroll offset that a history entry gets back after the layout.
    restore_scroll: Option<Point>,
    /// The page scrolls to the target of the fragment after the layout.
    scroll_to_target: bool,
    /// The page sends `LoadFinished` when no request is open.
    finish: bool,
    /// The step of the traversal that gives the frame another document: the frames of the new document get their
    /// entries for this step (`Page::restore_frame`).
    pub(crate) restore_step: Option<u64>,
}

impl NavState {
    pub fn new() -> NavState {
        NavState {
            next_referrer: String::new(),
            next_state: None,
            reload_commit: false,
            unloading: false,
            entries: Vec::new(),
            index: 0,
            changed: false,
            document: 0,
            pending: None,
            refresh: None,
            restore_scroll: None,
            scroll_to_target: false,
            finish: false,
            restore_step: None,
        }
    }

    /// The session history of a frame for its document that went away (`crate::joint`).
    pub(crate) fn save(&self, name: FrameName) -> SavedFrame {
        SavedFrame { name, entries: self.entries.clone(), index: self.index, document: self.document }
    }

    /// Gives a new frame the session history that its name had. The page goes to the entry `index` next.
    pub(crate) fn restore(&mut self, saved: SavedFrame) {
        self.entries = saved.entries;
        self.index = saved.index;
        self.document = saved.document;
        self.changed = true;
    }

    /// The entry of the step: the newest entry that is not newer than the step.
    pub(crate) fn index_for(&self, step: u64) -> Option<usize> {
        self.entries.iter().rposition(|e| e.step <= step)
    }

    /// The states of the entries of the other documents of the frame, the oldest first: a `pushState` without
    /// room can discard them (`Core::history_old`).
    pub(crate) fn old_states(&self) -> Vec<Weak<HistoryState>> {
        self.entries.iter().filter(|e| e.document != self.document).flat_map(|e| e.facts.states()).map(|s| Rc::downgrade(&s)).collect()
    }

    /// The entry with this index, for a change.
    fn entry_mut(&mut self, index: usize) -> &mut HistoryEntry {
        self.changed = true;
        Rc::make_mut(&mut self.entries[index])
    }

    /// Copies the entries for the scripts of the document.
    pub(crate) fn show(&mut self, view: &mut HistoryView) {
        if std::mem::take(&mut self.changed) {
            *view = HistoryView { entries: self.entries.clone(), index: self.index, document: self.document, version: view.version + 1 };
        }
    }
}

/// True if a navigation of a frame to this URL gives the URL to the host (`PageEvent::OpenUrlRequest`): the page
/// does not load its scheme (`tel:`, `mailto:`, the scheme of an application). The top frame (`frame` 0) gives a
/// `blob:` URL to the host also; a frame does not show it.
pub(crate) fn goes_to_host(url: &str, frame: u32) -> bool {
    match Url::parse(url, None) {
        Ok(u) => match u.scheme() {
            "http" | "https" | "file" | "data" | "about" | "javascript" => false,
            "blob" => frame == 0,
            _ => true,
        },
        Err(_) => false,
    }
}

/// Resolves a URL reference against a base URL with the URL Standard. A base that is not a URL (a path of a
/// local file) uses `resolve_path`.
pub fn resolve(base: &str, reference: &str) -> String {
    match Url::parse(base, None).and_then(|b| Url::parse(reference, Some(&b))) {
        Ok(url) => url.href(),
        Err(_) => match Url::parse(reference, None) {
            Ok(url) => url.href(),
            Err(_) => resolve_path(base, reference),
        },
    }
}

/// The largest sum of the bytes of the URLs in a `UrlMemo`. A style sheet controls the references.
pub(crate) const MAX_URL_MEMO_BYTES: usize = 256 * 1024;

/// The results of `resolve` for one base URL. The display list and the paint metrics look up the image of each
/// background in each paint, and the two parses of `resolve` cost more than the rest of the lookup.
#[derive(Default)]
pub(crate) struct UrlMemo {
    base: String,
    full: std::collections::HashMap<String, String>,
    bytes: usize,
}

impl UrlMemo {
    /// Calls `f` with `resolve(base, reference)`. `f` must not use the memo.
    pub(crate) fn with<R>(memo: &RefCell<UrlMemo>, base: &str, reference: &str, f: impl FnOnce(&str) -> R) -> R {
        let mut m = memo.borrow_mut();
        if m.base != base {
            *m = UrlMemo { base: base.to_string(), ..Default::default() };
        }
        if let Some(full) = m.full.get(reference) {
            return f(full);
        }
        let full = resolve(base, reference);
        let bytes = reference.len() + full.len();
        if m.bytes + bytes > MAX_URL_MEMO_BYTES {
            m.full.clear();
            m.bytes = 0;
        }
        if bytes > MAX_URL_MEMO_BYTES {
            return f(&full);
        }
        m.bytes += bytes;
        let full = m.full.entry(reference.to_string()).or_insert(full);
        f(full)
    }
}

/// Resolves a reference against a path of the file system. The reference backend gives such a path as the URL of
/// a document.
fn resolve_path(base: &str, reference: &str) -> String {
    let end = reference.find(['?', '#']).unwrap_or(reference.len());
    let (path, rest) = reference.split_at(end);
    if path.is_empty() {
        let keep = if rest.starts_with('?') { base.find(['?', '#']) } else { base.find('#') };
        return format!("{}{rest}", &base[..keep.unwrap_or(base.len())]);
    }
    let base_path = &base[..base.find(['?', '#']).unwrap_or(base.len())];
    let joined = if path.starts_with('/') { path.to_string() } else { format!("{}{path}", &base_path[..base_path.rfind('/').map_or(0, |i| i + 1)]) };
    let mut out: Vec<&str> = Vec::new();
    for segment in joined.split('/') {
        match segment {
            "." => {}
            ".." if out.last().is_some_and(|s| !s.is_empty() && *s != "..") => {
                out.pop();
            }
            s => out.push(s),
        }
    }
    format!("{}{rest}", out.join("/"))
}

pub(crate) fn is_javascript(url: &str) -> bool {
    Url::parse(url, None).is_ok_and(|u| u.scheme() == "javascript")
}

pub(crate) fn without_fragment(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

pub(crate) fn fragment_of(url: &str) -> Option<&str> {
    url.split_once('#').map(|(_, f)| f)
}

pub(crate) fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

fn header_values<'a>(headers: &'a [(String, String)], name: &str) -> Vec<&'a str> {
    headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()).collect()
}

/// The predicate for public suffixes. Gloria has no list: no domain is a public suffix.
pub(crate) fn no_public_suffix(_: &str) -> bool {
    false
}

/// True if the document at `url` can read the state of a history entry that a document at `entry` wrote:
/// the two have the same origin. Two URLs with an opaque origin must be equal up to the fragment.
fn state_stays(entry: &str, url: &str) -> bool {
    let bare = |u: &str| u.split('#').next().unwrap_or("").to_string();
    match (Url::parse(entry, None), Url::parse(url, None)) {
        (Ok(a), Ok(b)) => a.origin().same_origin(&b.origin()) || bare(entry) == bare(url),
        _ => entry == url,
    }
}

pub(crate) fn same_site(a: &Url, b: &Url) -> bool {
    a.origin().same_site(&b.origin(), &no_public_suffix)
}

/// The value of the `Referer` header for a request from one URL to another, with the policy
/// `strict-origin-when-cross-origin`: the full URL to the same origin, only the origin to another origin, and
/// nothing from HTTPS to HTTP.
pub fn referrer_for(from: &str, to: &Url) -> Option<String> {
    referrer_with(from, to, ReferrerPolicy::default())
}

/// The relation of the origin of a request and its URL for the `Sec-Fetch-Site` header. A later value is
/// "more distant": the value of a request after redirects is the largest value of the URLs on its way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Relation {
    /// The user started the request (a navigation of the host).
    None,
    #[default]
    SameOrigin,
    SameSite,
    CrossSite,
}

impl Relation {
    /// The relation of a document with the URL `from` and a URL. A document whose URL is not an HTTP URL has an
    /// opaque origin: each URL is of another site.
    pub(crate) fn between(from: &str, to: &Url) -> Relation {
        match Url::parse(from, None) {
            Ok(from) if !matches!(from.scheme(), "http" | "https") => Relation::CrossSite,
            Ok(from) if from.origin().same_origin(&to.origin()) => Relation::SameOrigin,
            Ok(from) if same_site(&from, to) => Relation::SameSite,
            _ => Relation::CrossSite,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Relation::None => "none",
            Relation::SameOrigin => "same-origin",
            Relation::SameSite => "same-site",
            Relation::CrossSite => "cross-site",
        }
    }
}

/// Adds the Fetch Metadata request headers (<https://w3c.github.io/webappsec-fetch-metadata/>). A header with
/// such a name that the list has already goes away: only the page writes them. Only a URL that is potentially
/// trustworthy gets the headers.
pub(crate) fn add_fetch_metadata(headers: &mut Vec<(String, String)>, target: &Url, site: Relation, mode: &str, dest: &str, user: bool) {
    headers.retain(|(name, _)| !name.get(..10).is_some_and(|start| start.eq_ignore_ascii_case("sec-fetch-")));
    if !potentially_trustworthy(target) {
        return;
    }
    headers.push(("Sec-Fetch-Dest".to_string(), dest.to_string()));
    headers.push(("Sec-Fetch-Mode".to_string(), mode.to_string()));
    headers.push(("Sec-Fetch-Site".to_string(), site.name().to_string()));
    if user {
        headers.push(("Sec-Fetch-User".to_string(), "?1".to_string()));
    }
}

/// The value of `Sec-Fetch-Dest` for a kind of resource.
fn destination(kind: ResourceKind) -> &'static str {
    match kind {
        ResourceKind::Document => "document",
        ResourceKind::StyleSheet => "style",
        ResourceKind::Image => "image",
        ResourceKind::Script => "script",
        ResourceKind::Font => "font",
        ResourceKind::Audio => "audio",
        ResourceKind::Video => "video",
        ResourceKind::Track => "track",
        ResourceKind::Other => "empty",
    }
}

/// A referrer policy (<https://w3c.github.io/webappsec-referrer-policy/>). The default is
/// `strict-origin-when-cross-origin`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReferrerPolicy {
    NoReferrer,
    NoReferrerWhenDowngrade,
    SameOrigin,
    Origin,
    StrictOrigin,
    OriginWhenCrossOrigin,
    #[default]
    StrictOriginWhenCrossOrigin,
    UnsafeUrl,
}

impl ReferrerPolicy {
    /// The policy of a token. The comparison ignores the case of ASCII letters. The empty text and a text that
    /// is not a policy give `None`.
    pub fn from_token(token: &str) -> Option<ReferrerPolicy> {
        Some(match token.to_ascii_lowercase().as_str() {
            "no-referrer" => ReferrerPolicy::NoReferrer,
            "no-referrer-when-downgrade" => ReferrerPolicy::NoReferrerWhenDowngrade,
            "same-origin" => ReferrerPolicy::SameOrigin,
            "origin" => ReferrerPolicy::Origin,
            "strict-origin" => ReferrerPolicy::StrictOrigin,
            "origin-when-cross-origin" => ReferrerPolicy::OriginWhenCrossOrigin,
            "strict-origin-when-cross-origin" => ReferrerPolicy::StrictOriginWhenCrossOrigin,
            "unsafe-url" => ReferrerPolicy::UnsafeUrl,
            _ => return None,
        })
    }

    /// The policy of the `Referrer-Policy` headers of a response: the last token that is a policy.
    pub fn from_headers(headers: &[(String, String)]) -> Option<ReferrerPolicy> {
        let values = headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("referrer-policy"));
        values.flat_map(|(_, value)| value.split(',')).filter_map(|token| ReferrerPolicy::from_token(crate::ascii::trim_http(token))).next_back()
    }

    /// The policy of the `content` attribute of `<meta name=referrer>`: a token, or one of the legacy values
    /// of the HTML Standard.
    pub fn from_meta(content: &str) -> Option<ReferrerPolicy> {
        let content = content.trim_ascii();
        match content.to_ascii_lowercase().as_str() {
            "never" => Some(ReferrerPolicy::NoReferrer),
            "default" => Some(ReferrerPolicy::default()),
            "always" => Some(ReferrerPolicy::UnsafeUrl),
            "origin-when-crossorigin" => Some(ReferrerPolicy::OriginWhenCrossOrigin),
            _ => ReferrerPolicy::from_token(content),
        }
    }
}

/// The value of the `Referer` header for a request from the URL `from` to the URL `to` with a policy
/// (Referrer Policy, "determine request's referrer"). The URL has no user name, no password, and no fragment.
/// Only an HTTP or HTTPS URL is a referrer. A downgrade is a request from HTTPS to a URL that is not HTTPS.
pub fn referrer_with(from: &str, to: &Url, policy: ReferrerPolicy) -> Option<String> {
    let mut from = Url::parse(from, None).ok()?;
    if !matches!(from.scheme(), "http" | "https") {
        return None;
    }
    let downgrade = from.scheme() == "https" && to.scheme() != "https";
    let same_origin = from.origin().same_origin(&to.origin());
    let origin = format!("{}/", from.origin().serialize());
    from.set_username("");
    from.set_password("");
    let full = from.serialize(true);
    // A long URL gives only its origin.
    let full = if full.len() > 4096 { origin.clone() } else { full };
    match policy {
        ReferrerPolicy::NoReferrer => None,
        ReferrerPolicy::NoReferrerWhenDowngrade => (!downgrade).then_some(full),
        ReferrerPolicy::SameOrigin => same_origin.then_some(full),
        ReferrerPolicy::Origin => Some(origin),
        ReferrerPolicy::StrictOrigin => (!downgrade).then_some(origin),
        ReferrerPolicy::OriginWhenCrossOrigin => Some(if same_origin { full } else { origin }),
        ReferrerPolicy::StrictOriginWhenCrossOrigin if same_origin => Some(full),
        ReferrerPolicy::StrictOriginWhenCrossOrigin => (!downgrade).then_some(origin),
        ReferrerPolicy::UnsafeUrl => Some(full),
    }
}

/// The text of a document and how the page decoded it.
pub struct Decoded {
    pub text: String,
    /// The name of the encoding that the page used.
    pub encoding: &'static str,
    /// The name of an encoding that the document asked for and that has no decoder.
    pub unsupported: Option<String>,
}

/// Decodes the bytes of a document. The encodings with data tables (GBK, Big5, Shift_JIS, and the others) use
/// `encoding_rs` (`encoding::decode_legacy`).
///
/// The order: a byte order mark, the `charset` of `Content-Type`, the `<meta>` prescan (for a document), then
/// UTF-8 if the bytes are valid UTF-8, then windows-1252. An encoding without a decoder gives windows-1252.
pub fn decode_bytes(bytes: &[u8], charset: Option<&str>, prescan: bool) -> Decoded {
    let own = |bytes: &[u8], found: Encoding| Decoded { text: encoding::decode_without_bom_handling(bytes, found), encoding: found.name(), unsupported: None };
    if let Some((found, length)) = encoding::sniff_bom(bytes) {
        return own(&bytes[length..], found);
    }
    let lookup = charset
        .and_then(encoding::encoding_for_label)
        .or_else(|| if prescan { encoding::prescan_meta_charset(bytes) } else { None });
    match lookup {
        Some(EncodingLookup::Supported(found)) => own(bytes, found),
        Some(EncodingLookup::NotSupported(name)) => match encoding::decode_legacy(bytes, name) {
            Some(text) => Decoded { text, encoding: name, unsupported: None },
            None => Decoded { unsupported: Some(name.to_string()), ..own(bytes, Encoding::Windows1252) },
        },
        None => match encoding::utf8_decode_without_bom_or_fail(bytes) {
            Some(text) => Decoded { text, encoding: "UTF-8", unsupported: None },
            None => own(bytes, Encoding::Windows1252),
        },
    }
}

/// Decodes the bytes of a style sheet or of a script. The order: a byte order mark, UTF-8 if the bytes are valid
/// UTF-8, then the encoding of the document. The page does not read the `charset` of the response or `@charset`.
pub(crate) fn decode_subresource(bytes: &[u8], document_encoding: &str) -> String {
    if let Some((found, length)) = encoding::sniff_bom(bytes) {
        return encoding::decode_without_bom_handling(&bytes[length..], found);
    }
    if let Some(text) = encoding::utf8_decode_without_bom_or_fail(bytes) {
        return text;
    }
    match encoding::encoding_for_label(document_encoding) {
        Some(EncodingLookup::Supported(found)) => encoding::decode_without_bom_handling(bytes, found),
        _ => encoding::decode_legacy(bytes, document_encoding).unwrap_or_else(|| String::from_utf8_lossy(bytes).into_owned()),
    }
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The last segment of the path of a URL, for the title of a document that has none.
fn file_name(url: &str) -> &str {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or(path)
}

fn error_page(url: &str, heading: &str, detail: &str) -> String {
    format!(
        "<!DOCTYPE html><html><head><meta name=\"viewport\" content=\"width=device-width\"><title>{heading}</title>\
         <style>body{{font-family:sans-serif;margin:32px 24px;color:#202124}}h1{{font-size:20px}}\
         p{{color:#5f6368;line-height:1.5;overflow-wrap:anywhere}}</style></head>\
         <body><h1>{heading}</h1><p>{}</p><p>{}</p></body></html>",
        escape_html(url),
        escape_html(detail)
    )
}

/// Tells whether the headers of a response forbid a frame with the document. `url` is the URL of the response,
/// and `ancestors` has the URL that gives the origin of each document around the frame.
/// `X-Frame-Options`: `DENY` forbids the frame, and `SAMEORIGIN` forbids it if a document around the frame has
/// another origin than the response. `frame-ancestors` of `Content-Security-Policy` is used in place of
/// `X-Frame-Options` if the response has the two: each document around the frame must match a source.
pub(crate) fn frame_forbidden(headers: &[(String, String)], csp: &crate::csp::Policies, url: &str, ancestors: &[String]) -> Option<&'static str> {
    let own = Url::parse(url, None).map(|u| u.origin().serialize()).unwrap_or_default();
    let parsed: Vec<Option<Url>> = ancestors.iter().map(|a| Url::parse(a, None).ok()).collect();
    match csp.blocks_ancestors(&parsed) {
        Some(true) => return Some("the frame-ancestors directive of the response forbids the frame"),
        Some(false) => return None,
        None => {}
    }
    let options: Vec<String> = header_values(headers, "x-frame-options").into_iter().flat_map(|v| v.split(',')).map(|t| crate::ascii::trim_http_tab_space(t).to_ascii_lowercase()).collect();
    if options.iter().any(|t| t == "deny") {
        return Some("the X-Frame-Options header of the response forbids the frame");
    }
    let same = parsed.iter().all(|a| a.as_ref().is_some_and(|a| !a.origin().is_opaque() && a.origin().serialize() == own));
    if options.iter().any(|t| t == "sameorigin") && !same {
        return Some("the X-Frame-Options header of the response permits only a frame in a document of its origin");
    }
    None
}

fn is_image_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x89, b'P', b'N', b'G']) || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
}

impl Core {
    /// Makes the element that a fragment names the target (`:target`): the element with that `id`, or the `a`
    /// element with that `name`.
    pub(crate) fn set_target(&mut self, dom: &mut Dom, fragment: Option<&str>) {
        if let Some(old) = self.target.take() {
            dom.set_state(old, ElementState::TARGET, false);
        }
        let Some(fragment) = fragment.filter(|f| !f.is_empty()) else { return };
        let decoded = percent_decode_to_string(fragment);
        let document = dom.document();
        // A script can navigate to a fragment in a loop: the tables of the document find the element, and a walk counts its steps.
        let by_id = |dom: &mut Dom, text: &str| crate::dom::id_element(dom, document, text).ok().flatten();
        let by_name = |dom: &mut Dom, text: &str| {
            crate::dom::indexed(dom, document, crate::dom::Table::Name, text).next()?;
            let (mut cur, mut steps) = (dom.first_child(document), 0);
            while let Some(n) = cur {
                steps += 1;
                if dom.is_html(n, "a") && dom.attr(n, "name") == Some(text) {
                    break;
                }
                cur = dom.next_in_tree(document, n, false);
            }
            let _ = dom.tick(steps);
            cur
        };
        let target = by_id(dom, fragment).or_else(|| by_id(dom, &decoded)).or_else(|| by_name(dom, fragment)).or_else(|| by_name(dom, &decoded));
        if let Some(n) = target {
            dom.set_state(n, ElementState::TARGET, true);
            self.target = Some(n);
        }
    }

    /// True if a navigation of the frame to a URL is a navigation to a fragment of its document, which the bindings
    /// do in the call: the document is the document of the current entry, or the first `about:blank` document of a
    /// frame (it has no entry), and the URL differs from its URL only in the fragment.
    pub(crate) fn fragment_navigation_ok(&self, url: &str) -> bool {
        let here = self.history.entries.is_empty() || self.history.entries.get(self.history.index).is_some_and(|e| e.document == self.history.document);
        here && fragment_of(url).is_some() && without_fragment(url) == without_fragment(&self.url) && self.url_has_own_origin(url)
    }

    /// Scrolls to the target of the fragment (HTML Standard, "scroll to the fragment"): to the target, or to the top
    /// of the document for an empty fragment and for `#top`. The layout must be current. The result is the work in steps.
    pub(crate) fn scroll_to_fragment(&mut self, dom: &mut Dom) -> u64 {
        use crate::scroll::{aligned, Around, Behavior, Intent};
        match self.target {
            Some(n) => {
                let how = aligned(dom, n, 0, 3);
                self.show_element(dom, n, how, Behavior::Auto, Intent::End, Around::SameOrigin)
            }
            None if matches!(fragment_of(&self.url), Some("" | "top")) => {
                let to = Point::new(self.view_scroll().x, 0.0);
                self.move_view(dom, to, Behavior::Auto, Intent::End)
            }
            None => 0,
        }
    }

    /// The headers that each request has.
    pub(crate) fn common_headers(&self, accept: &str) -> Vec<(String, String)> {
        let mut headers = vec![("Accept".to_string(), accept.to_string())];
        let settings = &self.settings;
        if !settings.accept_language.is_empty() {
            headers.push(("Accept-Language".to_string(), settings.accept_language.clone()));
        }
        if !settings.user_agent.is_empty() {
            headers.push(("User-Agent".to_string(), settings.user_agent.clone()));
        }
        headers
    }

    /// Stores the cookies of the `Set-Cookie` headers of a response.
    pub(crate) fn store_cookies(&mut self, url: &str, headers: &[(String, String)], top_level: bool) {
        let Ok(target) = Url::parse(url, None) else { return };
        let same = top_level || self.same_site_context(&target);
        let context = RequestContext { same_site: same, top_level_navigation: top_level, method: "GET" };
        let now = self.hosts.clock.unix_time();
        for value in header_values(headers, "set-cookie") {
            self.cookies.set_from_header(value, &target, &context, now, &no_public_suffix);
            self.cookies_changed();
        }
    }

    /// The value of the `Cookie` header for a request of the document to a URL, or `None`.
    pub(crate) fn cookie_header_for(&mut self, target: &Url, method: &str) -> Option<String> {
        if !matches!(target.scheme(), "http" | "https") {
            return None;
        }
        let context = RequestContext { same_site: self.same_site_context(target), top_level_navigation: false, method };
        let now = self.hosts.clock.unix_time();
        self.cookies.cookie_header(target, &context, now)
    }
}

/// The URL text and the `download` attribute of a link that gives a file.
pub(crate) fn link_download(dom: &Dom, n: NodeId) -> Option<(&str, &str)> {
    let link = (link_href(dom, n)?, dom.attr(n, "download")?);
    (!crate::editing::is_editable(dom, n)).then_some(link)
}

/// The URL text of a link: an `a` or an `area` element of HTML with `href`, or an `a` element of SVG with `href`
/// or `xlink:href`. This is the one function that decides if an element is a link that the user follows.
pub(crate) fn link_href(dom: &Dom, n: NodeId) -> Option<&str> {
    let e = dom.element(n)?;
    if e.name.ns == html5ever::ns!(svg) {
        return crate::svg::inline::href_text(dom, n).filter(|_| e.name.local == html5ever::local_name!("a"));
    }
    (e.is_html("a") || e.is_html("area")).then(|| e.attr("href")).flatten()
}

/// Removes the entries of the session history of a frame for which `gone` is true. The current entry and a traversal
/// that waits get the new index of their entry; a traversal whose entry went away makes a new entry. `later` has the
/// navigations that wait for the page.
pub(crate) fn remove_from(nav: &mut NavState, later: &mut [crate::page::Later], frame: u32, gone: impl Fn(usize, &HistoryEntry) -> bool) {
    if nav.entries.is_empty() {
        return;
    }
    let mut moved = Vec::with_capacity(nav.entries.len());
    let mut next = 0;
    for (i, e) in nav.entries.iter().enumerate() {
        moved.push((!gone(i, e)).then(|| {
            next += 1;
            next - 1
        }));
    }
    if next == nav.entries.len() {
        return;
    }
    nav.changed = true;
    let mut i = 0;
    nav.entries.retain(|_| {
        i += 1;
        moved[i - 1].is_some()
    });
    // The current entry is not removed: it is the new entry, or an entry of the current document.
    nav.index = moved[..=nav.index.min(moved.len() - 1)].iter().rev().flatten().next().copied().unwrap_or(0);
    let shift = |kind: &mut NavKind| {
        if let NavKind::Traverse(index) = kind {
            *index = moved.get(*index).copied().flatten().unwrap_or(usize::MAX);
        }
    };
    if let Some(pending) = nav.pending.as_mut() {
        shift(&mut pending.kind);
    }
    later.iter_mut().filter(|l| l.frame == frame).for_each(|l| shift(&mut l.kind));
}

impl Page {
    /// The events since the last call, in order.
    pub fn take_events(&mut self) -> Vec<PageEvent> {
        std::mem::take(&mut self.events)
    }

    /// The cookies of the page. The host saves them with `CookieJar::serialize`.
    pub fn cookies(&self) -> &CookieJar {
        &self.c.cookies
    }

    pub fn cookies_mut(&mut self) -> &mut CookieJar {
        &mut self.c.cookies
    }

    /// Gives the page its cookies, for example the result of `CookieJar::deserialize`.
    pub fn set_cookies(&mut self, cookies: CookieJar) {
        self.c.cookies = cookies;
    }

    pub fn settings(&self) -> &NavSettings {
        &self.c.settings
    }

    pub fn settings_mut(&mut self) -> &mut NavSettings {
        &mut self.c.settings
    }

    /// True if the joint session history of the page has a step before the current step.
    pub fn can_go_back(&self) -> bool {
        self.joint_place().1 > 0
    }

    /// True if the joint session history of the page has a step after the current step.
    pub fn can_go_forward(&self) -> bool {
        let (length, place) = self.joint_place();
        place + 1 < length
    }

    /// Goes to the step before the current one in the joint session history: the top frame, a frame, or more than
    /// one frame goes to another entry. The values of form controls do not come back.
    pub fn go_back(&mut self) {
        self.go_by(-1, None);
    }

    /// Goes to the step after the current one in the joint session history.
    pub fn go_forward(&mut self) {
        self.go_by(1, None);
    }

    /// `history.go(delta)`: goes to a step of the joint session history. A delta of zero loads the document again.
    pub(crate) fn traverse_by(&mut self, delta: i32) {
        if delta == 0 {
            self.reload_with(NavStart::default());
        } else {
            self.go_by(delta, Some(self.frame));
        }
    }

    /// Goes `delta` steps from the current step. `initiator` is the frame of the script, or `None` for the host.
    fn go_by(&mut self, delta: i32, initiator: Option<u32>) {
        let steps = self.joint_steps();
        let current = self.current_step();
        let place = steps.iter().rposition(|s| *s <= current).unwrap_or(0) as i64 + delta as i64;
        if let Some(&step) = usize::try_from(place).ok().and_then(|p| steps.get(p)) {
            let start = if initiator.is_none() { NavStart { outside: true, user: true, ..NavStart::default() } } else { NavStart::default() };
            self.apply_step(step, start, initiator);
        }
    }

    /// Loads the document of the current entry again, with a `GET` request.
    pub fn reload(&mut self) {
        self.reload_with(NavStart { outside: true, user: true, ..NavStart::default() });
    }

    pub(crate) fn reload_with(&mut self, start: NavStart) {
        if !self.c.url.is_empty() {
            // A document that a script opened again loads the file that it had first.
            let url = match &self.c.reload_url {
                Some((shown, loaded)) if *shown == self.c.url => loaded.clone(),
                _ => self.c.url.clone(),
            };
            self.navigate_with(NavRequest { start, ..NavRequest::get(&url) }, NavKind::Reload);
        }
    }

    /// Stops the navigation that waits for its response. The page keeps its document.
    pub fn stop(&mut self) {
        let url = self.nav.pending.as_ref().map(|p| p.request.url.clone());
        self.cancel_navigation();
        match url {
            Some(url) => self.aborted(url),
            None => self.tell_abort(),
        }
    }

    /// `window.stop()`: ends the navigations and the requests of the scripts of the document and of the frames in it.
    /// The other loads go on.
    pub(crate) fn stop_loading(&mut self) {
        let me = self.frame;
        // A frame that the script added starts its request first, as in Chrome.
        self.sync_frames();
        let frames: Vec<u32> = self.frame_ids().into_iter().filter(|id| *id == me || self.c.ancestors(*id).contains(&me)).collect();
        for id in frames {
            self.later.retain(|l| l.frame != id);
            self.in_frame(id, |page| {
                page.stop();
                let mut requests = page.c.open_fetches();
                requests.sort_unstable_by_key(|r| r.0);
                for request in requests {
                    page.c.hosts.network.cancel(request);
                    page.network_event(request, NetworkEvent::Error("The document stopped the request".to_string()));
                }
            });
        }
    }

    /// The URLs of the session history of the top frame, and the index of its current entry. The joint session history
    /// of the page has the steps of the frames too (`can_go_back`, `go_back`).
    pub fn history(&self) -> (Vec<&str>, usize) {
        (self.nav.entries.iter().map(|e| e.url.as_str()).collect(), self.nav.index)
    }

    /// Goes to the entry with this index. With `start.announced`, the document had its `navigate` event already.
    pub(crate) fn traverse(&mut self, index: usize, start: NavStart) {
        let entry = self.nav.entries[index].clone();
        // One more guard: the document gets the URL of the entry, and its cookies come from its URL.
        if self.is_here(&entry) {
            // The entry is another fragment of the document that the page shows. A form submission still goes.
            let mut held = false;
            if self.c.navigation.api && !start.announced {
                let verdict = self.navigate_event(&entry.url, NavKind::Traverse(index), &start, true);
                // A listener can change the session history.
                let found = self.nav.entries.iter().position(|e| Rc::ptr_eq(&e.facts, &entry.facts)).filter(|_| self.is_here(&entry));
                match (verdict, found) {
                    (Verdict::Stop, _) | (_, None) => return,
                    (verdict, Some(_)) => held = verdict == Verdict::Intercepted,
                }
            }
            let Some(index) = self.nav.entries.iter().position(|e| Rc::ptr_eq(&e.facts, &entry.facts)) else { return };
            held |= start.announced;
            self.end_pending();
            self.save_scroll();
            let old_url = self.c.url.clone();
            self.nav.index = index;
            self.nav.changed = true;
            self.set_url(&entry.url);
            self.c.set_target(&mut self.dom, fragment_of(&entry.url));
            self.nav.scroll_to_target = false;
            // A listener that took the navigation says when the page scrolls (`Page::nav_settled`).
            self.nav.restore_scroll = (!entry.manual_scroll && !held).then_some(entry.scroll);
            self.c.manual_scroll = entry.manual_scroll;
            self.c.paint_dirty = true;
            self.c.nav_state = entry.facts.state.borrow().clone();
            let text = self.c.nav_state.as_ref().map(|s| s.text().to_string()).unwrap_or_default();
            // The promises of the Navigation API run before `popstate`, but not after a `precommitHandler` (Chrome).
            if start.announced {
                self.state_event(&["popstate", &text, "traverse"]);
            } else {
                if self.c.navigation.api {
                    self.state_event(&["traversed"]);
                }
                self.state_event(&["popstate", &text]);
            }
            if without_fragment(&old_url) == without_fragment(&entry.url) && fragment_of(&old_url) != fragment_of(&entry.url) {
                self.state_event(&["hashchange", &old_url, &entry.url]);
            }
        } else {
            self.navigate_with(NavRequest { start, ..NavRequest::get(&entry.url) }, NavKind::Traverse(index));
        }
    }

    /// True if the document that the page shows is the document of the entry, and it can have the URL of the entry.
    fn is_here(&self, entry: &HistoryEntry) -> bool {
        entry.document == self.nav.document && self.nav.entries.get(self.nav.index).is_some_and(|e| e.document == entry.document) && self.c.url_has_own_origin(&entry.url)
    }

    /// Goes to the place in the session history that the Navigation API named (`navigation.traverseTo(key)`): to the
    /// step of the entry, which can change other frames too.
    pub(crate) fn traverse_to(&mut self, key: u128, announced: bool) {
        match self.nav.entries.iter().position(|e| e.facts.key.get() == key) {
            Some(index) if index != self.nav.index => {
                let step = self.nav.entries[index].step;
                self.apply_step(step, NavStart { announced, ..NavStart::default() }, Some(self.frame));
            }
            _ => {
                self.state_event(&["lost", &crate::js::navigation::uuid_text(key)]);
            }
        }
    }

    /// Dispatches the `navigate` event at the `navigation` object of the document (`navigation.js`), and gives the
    /// decision of its listeners. A document that did not read the object gets no event.
    fn navigate_event(&mut self, url: &str, kind: NavKind, start: &NavStart, same: bool) -> Verdict {
        if !self.c.is_here() || self.nav.entries.is_empty() {
            return Verdict::Go;
        }
        let (how, key) = match kind {
            NavKind::New => ("push", 0),
            NavKind::Replace => ("replace", 0),
            NavKind::Reload => ("reload", 0),
            NavKind::Traverse(index) => ("traverse", crate::js::navigation::key_of(&mut self.c, &self.nav.entries[index].facts)),
        };
        // The user can always leave a document: after one canceled traversal, the next one needs a new action of the
        // user. A traversal of a script in the document takes nothing from the user.
        let active = self.c.activated.is_finite() && self.c.activated != self.c.navigation_spent;
        let cancelable = key == 0 || (self.frame == 0 && (active || (same && !start.outside)));
        let hash = same && without_fragment(url) == without_fragment(&self.c.url) && fragment_of(url) != fragment_of(&self.c.url);
        let key = if key == 0 { String::new() } else { crate::js::navigation::uuid_text(key) };
        let (url, source, user) = (url.to_string(), start.source.filter(|n| self.dom.is_connected(*n) && self.dom.document_of(*n) == self.dom.document()), start.user);
        let (post, download) = (start.post, start.download.clone());
        let held: Vec<NodeId> = source.into_iter().collect();
        let out = self.holding(&held, |page| {
            page.task(move |vm| {
                let args = [vm.str(how), vm.str(&url), Value::bool(same), Value::bool(hash), vm.str(&key), Value::bool(cancelable), Value::bool(user), crate::js::nv(source), Value::bool(post), crate::js::opt_str(vm, download.as_deref())];
                let out = crate::js::hook(vm, "navigateEvent", &args)?;
                vm.to_number(out)
            })
        });
        match out {
            // 3: a listener has work before the navigation (`precommitHandler`). The bindings go on later, or never, so
            // this holds the user too.
            Some(1.0 | 3.0) => {
                if matches!(kind, NavKind::Traverse(_)) {
                    self.c.navigation_spent = self.c.activated;
                }
                Verdict::Stop
            }
            Some(2.0) => Verdict::Intercepted,
            _ => Verdict::Go,
        }
    }

    /// The end of a navigation that a listener of `navigate` took: the page scrolls as it does after a navigation
    /// (`restore`: to the offset of the entry), and the document gives the focus to its first `autofocus` element, or to
    /// no element.
    pub(crate) fn nav_settled(&mut self, scroll: Option<bool>, focus: bool) {
        match scroll {
            Some(true) => self.nav.restore_scroll = self.nav.entries.get(self.nav.index).map(|e| e.scroll),
            Some(false) => {
                let url = self.c.url.clone();
                self.c.set_target(&mut self.dom, fragment_of(&url));
                if self.c.target.is_none() && !fragment_of(&self.c.url).is_some_and(|f| !f.is_empty()) {
                    self.nav.restore_scroll = Some(Point::default());
                } else {
                    self.nav.scroll_to_target = true;
                    // The target of a fragment takes the focus away.
                    if self.c.target.is_some() {
                        self.focus_element(None, false);
                        self.input.autofocus = false;
                    }
                }
            }
            None => {}
        }
        if focus {
            self.focus_element(None, false);
            self.input.autofocus = true;
        }
        self.c.paint_dirty = true;
    }

    /// A navigation ended without a document.
    fn aborted(&mut self, url: String) {
        self.events.push(PageEvent::NavigationAborted { url });
        self.tell_abort();
    }

    /// Tells the Navigation API that the navigation that it waits for ended.
    fn tell_abort(&mut self) {
        if self.c.navigation.api {
            self.state_event(&["abort"]);
        }
    }

    /// Calls the function of `state.js` that dispatches an event of the session history or of the life of the
    /// document at the window. The result is true if a listener of `beforeunload` asked to keep the document.
    pub(crate) fn state_event(&mut self, args: &[&str]) -> bool {
        if !self.c.is_here() || self.nav.entries.is_empty() {
            return false;
        }
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        self.task(move |vm| {
            let values: Vec<gloria_js::Value> = args.iter().map(|a| vm.str(a)).collect();
            let out = crate::js::hook(vm, "stateEvent", &values)?;
            Ok(vm.to_boolean(out))
        })
        .unwrap_or(false)
    }

    /// `history.pushState`, `history.replaceState`, and the navigations to a fragment: the native function changed the
    /// URL of the document, the target, and the scroll offset already. `fragment`: a navigation to a fragment, which
    /// does not end the navigation to another document (Chrome). `scroll`: the page scrolls to the target after the
    /// layout, because the target was in an element that hides its content.
    pub(crate) fn push_state(&mut self, entry: Rc<HistoryEntry>, replace: bool, fragment: bool, scroll: bool) {
        if self.nav.entries.is_empty() {
            return;
        }
        if fragment {
            // The document scrolled to the target in the call: the old entry gets the offset from before.
            if let Some(old) = self.nav.entries.get_mut(self.nav.index).map(Rc::make_mut) {
                (old.scroll, old.manual_scroll) = (entry.scroll, entry.manual_scroll);
            }
        } else {
            self.save_scroll();
        }
        let (url, state) = (entry.url.clone(), entry.facts.state.borrow().clone());
        let current = &self.nav.entries[self.nav.index];
        let changed = current.url != url;
        let mut entry = HistoryEntry { document: self.nav.document, referrer: self.c.referrer.clone(), about_origin: current.about_origin.clone(), step: current.step, saved: current.saved, ..(*entry).clone() };
        if replace {
            // An action of the page before this one made a new entry (a navigation to a fragment, or an entry of a listener
            // of the Navigation API). The script knew only the old one. Two entries never have one key, and the copy of the
            // scripts gets a new entry object (a new id).
            if !Rc::ptr_eq(&entry.facts.key, &current.facts.key) {
                let facts = EntryFacts { key: current.facts.key.clone(), id: Cell::new(0), ..(*entry.facts).clone() };
                entry.facts = Rc::new(facts);
            }
            (entry.scroll, entry.manual_scroll) = (current.scroll, current.manual_scroll);
            *self.nav.entry_mut(self.nav.index) = entry;
        } else {
            (entry.scroll, entry.manual_scroll) = (self.c.scroll, self.c.manual_scroll);
            self.add_entry(entry);
        }
        self.c.nav_state = state;
        self.limit_history_text();
        if fragment {
            self.nav.scroll_to_target = scroll;
            self.nav.restore_scroll = None;
        }
        if changed {
            self.events.push(PageEvent::UrlChanged { url });
        }
    }

    /// Adds an entry after the current entry. The first entry of a frame gets the current step of the joint session
    /// history. Each other entry gets a new step, and the entries of all frames after the current step go away
    /// (`Page::clear_forward`). Above `MAX_HISTORY_ENTRIES` steps the oldest step goes away. A traversal that waits
    /// for an entry that went away makes a new entry (`remove_from`).
    fn add_entry(&mut self, mut entry: HistoryEntry) {
        let current = self.current_step();
        if self.nav.entries.is_empty() {
            entry.step = current;
        } else {
            self.clear_forward(current);
            entry.step = current + 1;
        }
        entry.saved = 0;
        self.nav.entries.push(Rc::new(entry));
        self.nav.changed = true;
        self.nav.index = self.nav.entries.len() - 1;
        self.limit_steps();
        self.limit_history_text();
    }

    /// Removes the oldest entries before the current entry while the text of the entries is above
    /// `MAX_HISTORY_TEXT_BYTES`. Each change of the URL of an entry calls this.
    fn limit_history_text(&mut self) {
        let mut over = self.nav.entries.iter().map(|e| e.text_bytes()).sum::<usize>().saturating_sub(MAX_HISTORY_TEXT_BYTES);
        let mut extra = 0;
        while over > 0 && extra < self.nav.index {
            over = over.saturating_sub(self.nav.entries[extra].text_bytes());
            extra += 1;
        }
        if extra > 0 {
            self.remove_entries(|i, _| i < extra);
        }
    }

    /// Removes the entries whose state a `pushState` without room discarded (`HistoryState::discard`). The
    /// page calls this before it does the actions of a frame.
    ///
    /// A script of another frame can discard a state of this frame, and a traversal can go to its entry before
    /// the frame does its actions. That entry is the current entry now: it stays without a state.
    pub(crate) fn drop_discarded_entries(&mut self) {
        let discarded = |e: &HistoryEntry| e.facts.states().any(|s| s.discarded());
        if self.nav.entries.get(self.nav.index).is_some_and(|e| discarded(e)) {
            let facts = &self.nav.entries[self.nav.index].facts;
            facts.state.borrow_mut().take_if(|s| s.discarded());
            facts.nav_state.borrow_mut().take_if(|s| s.discarded());
        }
        if self.nav.entries.iter().any(|e| discarded(e)) {
            self.remove_entries(|_, e| discarded(e));
        }
    }

    /// Removes the entries of the current frame for which `gone` is true (`remove_from`).
    fn remove_entries(&mut self, gone: impl Fn(usize, &HistoryEntry) -> bool) {
        remove_from(&mut self.nav, &mut self.later, self.frame, gone);
        self.collect_saved();
    }

    fn save_scroll(&mut self) {
        let (scroll, manual) = (self.c.scroll, self.c.manual_scroll);
        if let Some(entry) = self.nav.entries.get_mut(self.nav.index).map(Rc::make_mut) {
            entry.scroll = scroll;
            entry.manual_scroll = manual;
        }
    }

    fn set_url(&mut self, url: &str) {
        if self.c.url != url {
            // Without a `base` element the base URL is the URL of the document.
            if self.c.base_url == self.c.url {
                self.c.base_url = url.to_string();
            }
            self.c.url = url.to_string();
            self.events.push(PageEvent::UrlChanged { url: url.to_string() });
        }
    }

    /// The activation behavior of a link (`link_href`): the page navigates to the URL.
    /// The `target` attribute names the frame that navigates. A target that names no frame is this frame: the
    /// page has one view. A link with a `download` attribute gives a file to the host (`Page::download_link`).
    pub fn follow_link(&mut self, link: NodeId) {
        let Some(href) = link_href(&self.dom, link) else { return };
        let href = crate::ascii::trim_c0_space(href);
        if href.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("data:")) && self.dom.has_attr(link, "download") && !self.nav.unloading {
            // The URL can have many megabytes, and a script can click in a loop: the page knows the answer before it
            // parses the URL.
            let start: String = href.chars().take(crate::download::MAX_SHOWN_URL).collect();
            if self.download_refused(&start) {
                return;
            }
        }
        let Some(href) = link_href(&self.dom, link) else { return };
        let url = resolve(&self.c.base_url, crate::ascii::trim_c0_space(href));
        let target = self.dom.attr(link, "target").unwrap_or("").to_string();
        // `rel=noreferrer` and the `referrerpolicy` attribute give the policy of this navigation.
        let no_referrer = self.dom.attr(link, "rel").is_some_and(|rel| rel.split_ascii_whitespace().any(|t| t.eq_ignore_ascii_case("noreferrer")));
        self.nav_policy = if no_referrer { Some(ReferrerPolicy::NoReferrer) } else { crate::page::element_policy(&self.dom, link) };
        let mut start = NavStart { source: Some(link), user: self.nav_user, ..NavStart::default() };
        if let Some(name) = self.dom.attr(link, "download").map(str::to_string) {
            if self.c.navigation.api && !self.nav.unloading {
                start.download = Some(name.clone());
                if self.navigate_event(&url, NavKind::New, &start, false) != Verdict::Go {
                    self.nav_policy = None;
                    return;
                }
                start.announced = true;
            }
            if !self.nav.unloading && self.download_link(&url, &name, self.nav_policy) {
                self.nav_policy = None;
                return;
            }
        }
        self.navigate_target(&target, NavRequest { start, ..self.nav_request(&url) });
        self.nav_policy = None;
    }

    /// Starts a navigation that makes a new entry of the session history. A URL that differs from the URL of the
    /// document only in its fragment scrolls the document and loads nothing.
    pub(crate) fn start_navigation(&mut self, request: NavRequest) {
        self.navigate_with(request, NavKind::New);
    }

    pub(crate) fn navigate_with(&mut self, mut request: NavRequest, kind: NavKind) {
        // The URL parser refuses a URL that is longer than the limit. A text that is not a URL (the path of a
        // local file) and a `data:` URL do not go through that check.
        if request.url.len() > MAX_URL_LEN {
            self.c.log(LogLevel::Warn, "The page did not navigate: the URL is longer than 2 MiB.".to_string());
            return;
        }
        let url = request.url.clone();
        // A navigation that another document asked for comes here with such a URL only if it is the current
        // document: `Page::navigate_other` gives the URL to the host with the sandbox of the document that asked.
        if goes_to_host(&url, self.frame) {
            return self.hand_to_host(url, HandOff::OtherScheme { top: self.frame == 0 }, self.c.sandbox);
        }
        let scheme = Url::parse(&url, None).ok().map(|u| u.scheme().to_string());
        match scheme.as_deref() {
            // These navigations change the document at once. They wait until the page handles no event.
            Some("javascript" | "about" | "data" | "blob") if self.defer_navigation(&request, kind) => return,
            // A `javascript:` URL runs a script in the document. The page does not navigate.
            Some("javascript") => {
                self.run_javascript_url(&url);
                return;
            }
            _ => {}
        }
        // The origin check for the document of a frame, before the page sends a request.
        if self.frame != 0 {
            if let Err(reason) = self.c.frame_url_allowed(&url) {
                self.cancel_navigation();
                return self.block_frame(&url, reason);
            }
        }
        let is_get = request.method.eq_ignore_ascii_case("GET");
        if self.nav.unloading {
            return;
        }
        // The first `about:blank` document of a frame has no entry, and it navigates to a fragment too.
        let same = matches!(kind, NavKind::New | NavKind::Replace) && is_get && (!self.nav.entries.is_empty() || self.frame != 0) && fragment_of(&url).is_some() && without_fragment(&url) == without_fragment(&self.c.url);
        let start = std::mem::take(&mut request.start);
        // A navigation to a fragment does not end the navigation to another document. The bindings do it, as for
        // `location.hash` (`fragmentNavigation` in `navigation.js`): the URL, the entry, `:target`, the scroll offset,
        // the `navigate` event, and `popstate` change in one task, and `hashchange` comes in a task of its own.
        if same {
            if !self.c.is_here() {
                return;
            }
            let replace = kind == NavKind::Replace;
            let source = start.source.filter(|n| self.dom.is_connected(*n) && self.dom.document_of(*n) == self.dom.document());
            let (user, ask) = (start.user, !start.announced);
            let held: Vec<NodeId> = source.into_iter().collect();
            self.holding(&held, |page| {
                page.task(move |vm| {
                    let args = [vm.str(&url), Value::bool(replace), Value::bool(user), crate::js::nv(source), Value::bool(ask)];
                    crate::js::hook(vm, "fragmentNavigation", &args)?;
                    Ok(())
                })
            });
            return;
        }
        // A document that read `window.navigation` learns of the navigation, and it can take it (the Navigation API).
        let asks = self.c.navigation.api && !start.announced && (!start.outside || matches!(kind, NavKind::Traverse(_)));
        if asks && !matches!(kind, NavKind::Traverse(_)) && self.navigate_event(&url, kind, &start, false) != Verdict::Go {
            return;
        }
        // `beforeunload`: a listener can ask to keep the document. The host shows the question (`Dialogs::confirm`).
        // Without dialogs, or without the conditions of the question, the page leaves the document.
        if !self.nav.entries.is_empty() && !matches!(scheme.as_deref(), Some("javascript")) {
            let canceled = self.unload_events(&["beforeunload"]);
            if canceled {
                // The question needs a document that the user used (sticky activation: `activated` has a time) and
                // a sandbox with `allow-modals` (HTML Standard, "checking if unloading is canceled").
                let ask = self.c.activated.is_finite() && !self.c.sandbox.modals;
                let leave = match &mut self.c.dialogs {
                    Some(dialogs) if ask => dialogs.confirm("Leave this page? The page says that it has changes that are not saved."),
                    _ => true,
                };
                if !leave {
                    return self.aborted(url);
                }
            }
        }
        // A traversal has its event after `beforeunload`, as in Chrome. The document learns only of the entries of its
        // own origin.
        if let NavKind::Traverse(index) = kind {
            let shown = crate::js::navigation::visible(&self.c).is_some_and(|r| r.contains(&index));
            if asks && shown && self.navigate_event(&url, kind, &start, false) == Verdict::Stop {
                return;
            }
        }
        request.start.state = start.state;
        self.cancel_navigation();
        self.events.push(PageEvent::NavigationStarted { url: url.clone() });
        // A document with the URL `about:blank` or `about:srcdoc` sends the URL of its parent as the referrer.
        // Another document can ask for the navigation (`Page::run_later`, `Page::load_frame`): the request is
        // a request of that document.
        let Initiator { url: initiator, policy, opaque, no_downloads, active } = self.nav_initiator.take().unwrap_or_else(|| self.asker().initiator());
        // A document without a response gets the origin and the policies of the document that asked. Without a
        // document that asked from outside (`Page::run_later`), this document asked.
        let local = matches!(scheme.as_deref(), Some("about" | "data" | "blob"));
        if local && self.frame != 0 && self.about_asker.is_none() {
            self.about_asker = Some(self.asker().creator());
        }
        let first = request.url.clone();
        let mut pending = PendingNav { id: RequestId(0), kind, request, first, initiator, policy, opaque, no_downloads, active, too_large: false, site: Relation::None, redirects: 0, status: 0, headers: Vec::new(), data: Vec::new(), timing: self.frame_timing.take() };
        match scheme.as_deref() {
            Some("about") => {
                pending.status = 200;
                pending.headers.push(("content-type".to_string(), "text/html;charset=utf-8".to_string()));
                // A reload and the session history show the text of the `iframe` element again. The text belongs to the
                // document around the frame, so the new document has its origin, whoever asked.
                let element = self.c.frames.iter().find(|f| f.id == self.frame).map(|f| f.element);
                let text = element.filter(|_| crate::frames::without_fragment(&url) == "about:srcdoc").and_then(|e| self.dom.attr(e, "srcdoc"));
                if let Some(text) = text {
                    pending.data = text.as_bytes().to_vec();
                    self.about_asker = None;
                }
                self.document_done(pending);
                self.about_asker = None;
            }
            Some("data") => {
                if !self.permitted(&mut pending) {
                    self.about_asker = None;
                    return;
                }
                match Url::parse(&url, None).ok().and_then(|u| http::process_data_url(&u)) {
                    Some(data) => {
                        pending.status = 200;
                        pending.headers.push(("content-type".to_string(), data.mime_type.serialize()));
                        pending.data = data.body;
                        self.document_done(pending);
                    }
                    None => self.fail_navigation(pending, "the data URL is not valid"),
                }
                self.about_asker = None;
            }
            Some("blob") => {
                // A step in the session history and a reload use the origin that the document had.
                let entry = match kind {
                    NavKind::Traverse(index) => self.nav.entries.get(index),
                    NavKind::Reload => self.nav.entries.get(self.nav.index),
                    _ => None,
                };
                let asker = entry.and_then(|e| e.about_origin.as_ref()).or(self.about_asker.as_ref());
                let origin = asker.map_or(self.c.origin.clone(), |a| a.origin.clone());
                let blob = self.c.blob_of(&url, &origin).map(|b| (b.data.bytes().to_vec(), b.content_type.clone()));
                match blob {
                    _ if !self.permitted(&mut pending) => {}
                    Some((data, content_type)) => {
                        pending.status = 200;
                        if !content_type.is_empty() {
                            pending.headers.push(("content-type".to_string(), content_type));
                        }
                        pending.data = data;
                        self.document_done(pending);
                    }
                    None => self.block_frame(&url, "no document of this origin has the blob: URL"),
                }
                self.about_asker = None;
            }
            _ => self.fetch_document(pending),
        }
    }

    /// Stops the navigation that waits for its response, and a `Refresh` that waits for its time.
    fn cancel_navigation(&mut self) {
        self.drop_planned(self.frame);
        self.end_pending();
    }

    fn end_pending(&mut self) {
        self.nav.refresh = None;
        if let Some(pending) = self.nav.pending.take() {
            self.c.hosts.network.cancel(pending.id);
            self.c.loads.remove(&pending.id);
        }
    }

    /// The headers that each request has.
    fn common_headers(&self, accept: &str) -> Vec<(String, String)> {
        self.c.common_headers(accept)
    }

    /// A request for a navigation that the current document asks for.
    pub(crate) fn nav_request(&self, url: &str) -> NavRequest {
        NavRequest { client: (!self.c.csp.is_empty() || self.c.csp.upgrades()).then(|| self.c.client(false)), ..NavRequest::get(url) }
    }

    /// Asks the policies of the document that asked, and of the document around the frame, about the URL of a
    /// navigation (`Core::admit_document`). The function can change the URL to HTTPS. False: the navigation ends.
    /// A frame that must not show the document shows nothing, and the top frame keeps its document.
    fn permitted(&mut self, pending: &mut PendingNav) -> bool {
        match self.c.admit_document(pending.request.client.as_ref(), &pending.request.url, &pending.first, pending.redirects) {
            Ok(None) => true,
            Ok(Some(url)) => {
                pending.request.url = url;
                true
            }
            Err(stop) => {
                // Without a request there is no entry.
                if pending.redirects > 0 {
                    self.end_frame_timing(pending, true);
                }
                let url = pending.request.url.clone();
                match stop {
                    crate::policy::Stop::Frame(reason) => self.block_frame(&url, &reason),
                    crate::policy::Stop::Navigation => self.events.push(PageEvent::NavigationAborted { url }),
                }
                false
            }
        }
    }

    /// The request of a navigation, with its headers and cookies of now.
    fn document_request(&mut self, pending: &mut PendingNav) -> Request {
        let request = &pending.request;
        let mut headers = self.common_headers("text/html,application/xhtml+xml,application/xml;q=0.9,image/webp,image/png,image/jpeg,*/*;q=0.8");
        let has_body = !request.method.eq_ignore_ascii_case("GET") && !request.method.eq_ignore_ascii_case("HEAD");
        if has_body {
            if let Some(content_type) = &request.content_type {
                headers.push(("Content-Type".to_string(), content_type.clone()));
            }
        }
        if let Ok(target) = Url::parse(&request.url, None) {
            let initiator = Url::parse(&pending.initiator, None).ok();
            if has_body {
                let origin = initiator.as_ref().filter(|i| matches!(i.scheme(), "http" | "https")).map_or("null".to_string(), |i| i.origin().serialize());
                headers.push(("Origin".to_string(), origin));
            }
            if let Some(referrer) = referrer_with(&pending.initiator, &target, pending.policy) {
                headers.push(("Referer".to_string(), referrer));
            }
            // Without a document that asked, the user started the navigation.
            let by_user = pending.initiator.is_empty();
            let hop = match by_user {
                true => Relation::None,
                false if pending.opaque => Relation::CrossSite,
                false => Relation::between(&pending.initiator, &target),
            };
            pending.site = pending.site.max(hop);
            let active = self.c.hosts.clock.now() - self.c.activated <= crate::page::ACTIVATION_MS;
            let dest = if self.frame == 0 { "document" } else { "iframe" };
            add_fetch_metadata(&mut headers, &target, pending.site, "navigate", dest, self.frame == 0 && (by_user || active));
            if matches!(target.scheme(), "http" | "https") {
                // A navigation from the address bar or from `load_html` has no initiator: it is a same-site request.
                let context = RequestContext {
                    same_site: initiator.as_ref().is_none_or(|i| !matches!(i.scheme(), "http" | "https") || same_site(i, &target)) && self.frame_site_context(&target),
                    top_level_navigation: self.frame == 0,
                    method: &request.method,
                };
                let now = self.c.hosts.clock.unix_time();
                if let Some(cookie) = self.c.cookies.cookie_header(&target, &context, now) {
                    headers.push(("Cookie".to_string(), cookie));
                }
            }
        }
        let body = if has_body { request.body.clone() } else { Vec::new() };
        Request { url: request.url.clone(), method: request.method.to_ascii_uppercase(), headers, body, kind: ResourceKind::Document }
    }

    fn fetch_document(&mut self, mut pending: PendingNav) {
        if !self.permitted(&mut pending) {
            return;
        }
        let network_request = self.document_request(&mut pending);
        let request = &pending.request;
        let now = self.c.script_clock();
        if let Some((_, t)) = &mut pending.timing {
            t.request(&pending.request.url, pending.redirects > 0, now);
        }
        let id = self.c.new_request_id();
        pending.id = id;
        // The entry in `loads` makes `is_loading` true. The bytes of the document are in the pending navigation.
        self.c.loads.insert(id, Load { what: Pending::Document, url: request.url.clone(), data: Vec::new(), fetch_url: request.url.clone(), redirects: 0, status: 0, foreign: false, cors: None, integrity: String::new(), policy: None, site: Relation::SameOrigin, nonce: String::new(), parser_inserted: false, image_set: false, timing: None, copy: None, lazy: false });
        // The partition of the document of the top frame is its own origin. A reload validates the stored
        // response, and a step in the session history takes a stored response also if it is stale.
        let mode = match pending.kind {
            NavKind::Reload => CacheMode::NoCache,
            NavKind::Traverse(_) => CacheMode::ForceCache,
            _ => CacheMode::Default,
        };
        let top = if self.frame == 0 { network_request.url.clone() } else { self.c.top_url.clone() };
        let partition = crate::net::cache::partition_of(&top);
        let foreign = self.frame != 0 && !DocOrigin::of_url(&network_request.url, 0).same(&DocOrigin::of_url(&top, 0));
        self.nav.pending = Some(pending);
        self.c.hosts.network.start(id, network_request, CacheUse { partition, mode, foreign });
    }

    /// The request for a style sheet or an image of the document, with `Referer` and cookies.
    /// `cors`: the CORS mode of the element (`Load.cors`). `module`: the file of a module, which has CORS mode
    /// too. `chain`: the value of `Sec-Fetch-Site` of the requests before a redirect.
    pub(crate) fn subresource_request(&mut self, url: &str, kind: ResourceKind, cors: Option<bool>, policy: Option<ReferrerPolicy>, module: bool, chain: Relation) -> Request {
        let accept = match kind {
            ResourceKind::StyleSheet => "text/css,*/*;q=0.1",
            ResourceKind::Image => "image/webp,image/png,image/jpeg,image/*;q=0.8,*/*;q=0.5",
            _ => "*/*",
        };
        let mut headers = self.common_headers(accept);
        if let Ok(target) = Url::parse(url, None) {
            let policy = policy.unwrap_or_else(|| self.c.policy(&self.dom));
            if let Some(referrer) = referrer_with(self.c.origin_url(), &target, policy) {
                headers.push(("Referer".to_string(), referrer));
            }
            let document = Url::parse(self.c.origin_url(), None).ok();
            // A font file is a request in CORS mode with the credentials mode `same-origin` (CSS Fonts Level 4,
            // section 4.8.2): a request to another origin has the `Origin` header and no cookies.
            // An element with the `crossorigin` attribute asks for CORS mode too: `anonymous` has the credentials
            // mode `same-origin`, and `use-credentials` has `include`.
            let cross_origin = !document.as_ref().is_some_and(|d| d.origin().same_origin(&target.origin()));
            let no_credentials = cross_origin && (kind == ResourceKind::Font || cors == Some(false));
            if cross_origin && (kind == ResourceKind::Font || cors.is_some()) {
                let origin = document.as_ref().filter(|d| matches!(d.scheme(), "http" | "https")).map_or("null".to_string(), |d| d.origin().serialize());
                headers.push(("Origin".to_string(), origin));
            }
            if matches!(target.scheme(), "http" | "https") && !no_credentials {
                let context = RequestContext {
                    same_site: self.c.same_site_context(&target),
                    top_level_navigation: false,
                    method: "GET",
                };
                let now = self.c.hosts.clock.unix_time();
                if let Some(cookie) = self.c.cookies.cookie_header(&target, &context, now) {
                    headers.push(("Cookie".to_string(), cookie));
                }
            }
        }
        if let Ok(target) = Url::parse(url, None) {
            let mode = if kind == ResourceKind::Font || cors.is_some() || module { "cors" } else if kind == ResourceKind::Track { "same-origin" } else { "no-cors" };
            let site = chain.max(self.c.site_of(&target));
            add_fetch_metadata(&mut headers, &target, site, mode, destination(kind), false);
        }
        Request { url: url.to_string(), method: "GET".to_string(), headers, body: Vec::new(), kind }
    }

    /// Stores the cookies of the `Set-Cookie` headers of a response.
    fn store_cookies(&mut self, url: &str, headers: &[(String, String)], top_level: bool) {
        self.c.store_cookies(url, headers, top_level);
    }

    /// The location of a redirect response, or `None` if the response is not a redirect.
    fn redirect_target(status: u16, headers: &[(String, String)], url: &str) -> Option<Result<String, String>> {
        if !http::is_redirect_status(status) {
            return None;
        }
        let location = header(headers, "location")?;
        let Ok(base) = Url::parse(url, None) else { return Some(Err("the URL of the redirect is not valid".to_string())) };
        Some(match http::parse_location(location, &base, base.fragment()) {
            Ok(to) => Ok(to.href()),
            Err(_) => Err(format!("the location of the redirect is not valid: {location}")),
        })
    }

    /// Handles a network event before the page does. The result is the event if the page must handle it.
    /// The events of a document request stay here. A redirect of a style sheet or of an image starts a new request.
    pub(crate) fn network_event(&mut self, id: RequestId, event: NetworkEvent) -> Option<NetworkEvent> {
        if self.nav.pending.as_ref().is_some_and(|p| p.id == id) {
            self.document_event(event);
            return None;
        }
        if self.c.fetches.contains_key(&id) {
            // A request of a script (`fetch`, `XMLHttpRequest`): the event is one task of the script.
            if let Some(out) = self.c.fetch_event(id, event) {
                self.task(move |vm| {
                    let mut args = vec![gloria_js::Value::num(id.0 as f64)];
                    args.extend(crate::js::net::out_values(vm, out)?);
                    crate::js::hook(vm, "netEvent", &args)?;
                    Ok(())
                });
            }
            return None;
        }
        if let NetworkEvent::Response { status, headers, url } = &event {
            let Some(load) = self.c.loads.get(&id) else { return Some(event) };
            let from = if url.is_empty() { load.fetch_url.clone() } else { url.clone() };
            let (redirects, kind) = (load.redirects, load.what.kind());
            // A host can follow a redirect itself: the URL of the response tells the origin of the bytes.
            let foreign = self.c.other_origin(&from);
            if let Some(load) = self.c.loads.get_mut(&id) {
                load.foreign |= foreign;
            }
            self.store_cookies(&from, headers, false);
            let no_cors = self.c.loads.get(&id).is_some_and(|load| load.cors.is_none() && kind != ResourceKind::Font && !self.c.is_module(load));
            if no_cors && self.c.resource_policy_blocks(headers, &from) {
                self.c.hosts.network.cancel(id);
                return Some(NetworkEvent::Error("the Cross-Origin-Resource-Policy header".to_string()));
            }
            if let Some(Ok(to)) = Self::redirect_target(*status, headers, &from) {
                if redirects < self.c.settings.max_redirects {
                    let cache = self.c.hosts.network.cache_answer(id);
                    self.c.hosts.network.cancel(id);
                    let mut load = self.c.loads.remove(&id)?;
                    load.redirects += 1;
                    if let Some(t) = &mut load.timing {
                        let now = self.c.script_clock();
                        t.response(*status, headers, url, cache, now);
                        t.request(&to, true, now);
                    }
                    load.foreign |= self.c.other_origin(&to);
                    // The URL that gave the redirect is on the way of the next request.
                    if let Ok(from) = Url::parse(&load.fetch_url, None) {
                        load.site = load.site.max(self.c.site_of(&from));
                    }
                    load.fetch_url = to.clone();
                    load.data.clear();
                    let new_id = self.c.new_request_id();
                    // The policies see each URL on the way.
                    match self.c.admit_load(&load) {
                        Ok(changed) => {
                            if let Some((t, url)) = load.timing.as_mut().zip(changed.as_ref()) {
                                t.request(url, false, self.c.script_clock());
                            }
                            let to = changed.unwrap_or(to);
                            load.fetch_url = to.clone();
                            let module = self.c.is_module(&load);
                            let mut request = self.subresource_request(&to, kind, load.cors, load.policy, module, load.site);
                            crate::media::range_headers(&load.what, &mut request);
                            let how = self.resource_cache_use();
                            self.c.hosts.network.start(new_id, request, how);
                        }
                        Err(reason) => self.c.hosts.network.refuse(new_id, reason),
                    }
                    self.c.loads.insert(new_id, load);
                    return None;
                }
            }
        }
        Some(event)
    }

    fn document_event(&mut self, event: NetworkEvent) {
        let Some(mut pending) = self.nav.pending.take() else { return };
        match event {
            NetworkEvent::Response { status, headers, url } => {
                let (now, cache) = (self.c.script_clock(), self.c.hosts.network.cache_answer(pending.id));
                if let Some((_, t)) = &mut pending.timing {
                    t.response(status, &headers, &url, cache, now);
                }
                if !url.is_empty() && url != pending.request.url {
                    // The host followed a redirect.
                    self.events.push(PageEvent::Redirected { from: pending.request.url.clone(), to: url.clone() });
                    pending.request.url = url.clone();
                    pending.redirects += 1;
                    // The request is gone already: a URL that needs HTTPS now is a refusal too.
                    if !self.permitted(&mut pending) || pending.request.url != url {
                        self.c.hosts.network.cancel(pending.id);
                        self.c.loads.remove(&pending.id);
                        if pending.request.url != url {
                            self.fail_navigation(pending, "the document needs HTTPS");
                        }
                        return;
                    }
                }
                // The origin check for the document of a frame: the response, and the target of a redirect.
                // The page reads nothing of a response that fails the check, and it does not store its cookies.
                if self.frame != 0 {
                    let redirect = match Self::redirect_target(status, &headers, &pending.request.url) {
                        Some(Ok(to)) => Some(to),
                        _ => None,
                    };
                    let failed = [Some(pending.request.url.clone()), redirect].into_iter().flatten().find_map(|u| {
                        let local = crate::policy::is_local(&u).then_some("a response cannot send a frame to a document without a response");
                        self.c.frame_url_allowed(&u).err().or(local).map(|reason| (u, reason))
                    });
                    if let Some((url, reason)) = failed {
                        self.c.hosts.network.cancel(pending.id);
                        self.c.loads.remove(&pending.id);
                        self.end_frame_timing(&mut pending, true);
                        return self.block_frame(&url, reason);
                    }
                }
                // The response of a document for a frame is a cross-site response if a document around the
                // frame has another site.
                let frame_site = Url::parse(&pending.request.url, None).is_ok_and(|u| self.frame_site_context(&u));
                if self.frame == 0 {
                    self.store_cookies(&pending.request.url.clone(), &headers, true);
                } else {
                    let context = RequestContext { same_site: frame_site, top_level_navigation: false, method: "GET" };
                    let now = self.c.hosts.clock.unix_time();
                    if let Ok(target) = Url::parse(&pending.request.url, None) {
                        for value in header_values(&headers, "set-cookie") {
                            self.c.cookies.set_from_header(value, &target, &context, now, &no_public_suffix);
                            self.c.cookies_changed();
                        }
                    }
                }
                match Self::redirect_target(status, &headers, &pending.request.url) {
                    Some(Ok(to)) => {
                        self.c.hosts.network.cancel(pending.id);
                        self.c.loads.remove(&pending.id);
                        if pending.redirects >= self.c.settings.max_redirects {
                            self.fail_navigation(pending, "there are too many redirects");
                            return;
                        }
                        pending.redirects += 1;
                        if http::redirect_changes_method_to_get(status, &pending.request.method) {
                            pending.request.method = "GET".to_string();
                            pending.request.body.clear();
                            pending.request.held = None;
                            pending.request.content_type = None;
                        }
                        self.events.push(PageEvent::Redirected { from: pending.request.url.clone(), to: to.clone() });
                        pending.request.url = to;
                        self.fetch_document(pending);
                    }
                    Some(Err(error)) => {
                        self.c.hosts.network.cancel(pending.id);
                        self.c.loads.remove(&pending.id);
                        self.fail_navigation(pending, &error);
                    }
                    None => {
                        pending.status = status;
                        pending.headers = headers;
                        // The host sends the request of a file again, so the page does not read the response. The
                        // page reads the response of a form: a second request can repeat an action of the server.
                        if pending.request.method.eq_ignore_ascii_case("GET") && pending.is_file() {
                            self.c.hosts.network.cancel(pending.id);
                            self.c.loads.remove(&pending.id);
                            self.end_frame_timing(&mut pending, false);
                            return self.document_done(pending);
                        }
                        self.nav.pending = Some(pending);
                    }
                }
            }
            NetworkEvent::Data(bytes) => {
                pending.data.extend_from_slice(&bytes);
                if let Some((_, t)) = &mut pending.timing {
                    t.data(bytes.len());
                }
                if pending.data.len() > crate::download::MAX_RESPONSE_BYTES && pending.is_file() {
                    self.c.hosts.network.cancel(pending.id);
                    self.c.loads.remove(&pending.id);
                    self.end_frame_timing(&mut pending, false);
                    pending.too_large = true;
                    return self.document_done(pending);
                }
                self.nav.pending = Some(pending);
            }
            NetworkEvent::Done => {
                self.c.loads.remove(&pending.id);
                self.end_frame_timing(&mut pending, false);
                self.document_done(pending);
            }
            NetworkEvent::Error(error) => {
                self.c.loads.remove(&pending.id);
                self.fail_navigation(pending, &error);
            }
        }
    }

    /// The request of a navigation ended: the document around the frame gets its entry, if it started the navigation.
    fn end_frame_timing(&mut self, pending: &mut PendingNav, failed: bool) {
        self.frame_timings.extend(pending.timing.take().map(|(doc, t)| (doc, t, failed)));
    }

    /// Gives the response of a navigation to the host as a file.
    fn download_response(&mut self, pending: &mut PendingNav) {
        let url = pending.request.url.clone();
        let network = !url.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("data:"));
        let mime_type = pending.mime_type();
        let name = header(&pending.headers, "content-disposition").and_then(|h| Disposition::parse(h).file_name);
        let keep = !pending.too_large && (!network || !pending.request.method.eq_ignore_ascii_case("GET"));
        let data = keep.then(|| {
            // The page holds the bytes already, so it cannot refuse them.
            let charge = Charge::force(&self.c.blob_held, pending.data.len(), crate::frames::foreign_core(&self.dom, &self.c));
            FileData::new(std::mem::take(&mut pending.data), Some(charge))
        });
        // The length of a response with `Content-Encoding` is not the length of the file.
        let length = header(&pending.headers, "content-length").filter(|_| header(&pending.headers, "content-encoding").is_none()).and_then(|l| l.trim_ascii().parse().ok());
        let origin = match Url::parse(&pending.initiator, None) {
            _ if pending.opaque => "null".to_string(),
            Ok(url) => url.origin().serialize(),
            Err(_) => String::new(),
        };
        let allowed = !pending.no_downloads && !self.c.sandbox.downloads;
        let download = Download {
            file_name: name_for(name.as_deref(), &url, &mime_type),
            mime_type,
            length: data.as_ref().map(|d| d.bytes().len() as u64).or(length),
            origin,
            user_action: pending.active,
            data,
            request: network.then(|| self.document_request(pending)),
            url,
        };
        self.give_download(download, allowed);
    }

    /// Shows an error page for a navigation that has no response.
    fn fail_navigation(&mut self, mut pending: PendingNav, error: &str) {
        self.end_frame_timing(&mut pending, true);
        let url = pending.request.url.clone();
        self.events.push(PageEvent::LoadFailed { url: url.clone(), error: error.to_string() });
        let html = error_page(&url, "This page did not load", error);
        self.c.next_csp = None;
        self.commit(&html, &url, pending.kind, 0);
    }

    /// Selects what the page shows for a complete response.
    fn document_done(&mut self, mut pending: PendingNav) {
        // A script wrote the state of the new entry: a document of another origin does not get it.
        let url = &pending.request.url;
        let stays = without_fragment(url) == "about:blank" || (!pending.opaque && state_stays(&pending.initiator, url));
        self.nav.next_state = pending.request.start.state.take().filter(|_| stays);
        self.show_response(pending);
        // Without a new document, the state is not for the next one.
        self.nav.next_state = None;
    }

    fn show_response(&mut self, mut pending: PendingNav) {
        let url = pending.request.url.clone();
        let status = pending.status;
        if matches!(status, 204 | 205) {
            return self.aborted(url);
        }
        let mut csp = crate::csp::Policies::from_headers(&pending.headers, &url);
        csp.status = status;
        // A response can forbid a frame (`X-Frame-Options`, and `frame-ancestors` of `Content-Security-Policy`).
        if self.frame != 0 {
            if let Some(reason) = frame_forbidden(&pending.headers, &csp, &url, &self.ancestor_origin_urls()) {
                return self.block_frame(&url, reason);
            }
        }
        if pending.is_file() {
            let unknown = !pending.is_attachment();
            let content_type = pending.mime_type();
            if unknown {
                self.events.push(PageEvent::UnsupportedContent { url: url.clone(), content_type });
            }
            self.download_response(&mut pending);
            return self.aborted(url);
        }
        self.nav.next_referrer = Url::parse(&url, None).ok().and_then(|target| referrer_with(&pending.initiator, &target, pending.policy)).unwrap_or_default();
        self.c.next_policy = ReferrerPolicy::from_headers(&pending.headers);
        self.c.next_last_modified = header_values(&pending.headers, "last-modified").first().and_then(|v| crate::net::cookie::parse_cookie_date(v));
        let mime = http::extract_mime_type(&header_values(&pending.headers, "content-type"));
        let essence = mime.as_ref().map(|m| m.essence()).unwrap_or_default();
        let charset = mime.as_ref().and_then(|m| m.charset()).map(str::to_string);
        let data = &pending.data;
        let is_image = mime.as_ref().map_or(is_image_bytes(data), |m| m.is_image());
        let is_html = is_html_type(&essence);
        let is_text = mime.as_ref().is_some_and(is_text_type);

        let made = (status >= 400 && data.is_empty()) || is_image || !is_html;
        self.c.next_csp = Some(if made { csp.for_made_document() } else { csp });
        if status >= 400 && data.is_empty() {
            // An error status with a body shows the body. Without a body the page shows its own text.
            let html = error_page(&url, &format!("HTTP error {status}"), "The server sent no page for this error.");
            self.commit(&html, &url, pending.kind, status);
        } else if is_image {
            let name = escape_html(file_name(&url));
            let html = format!(
                "<!DOCTYPE html><html><head><meta name=\"viewport\" content=\"width=device-width\"><title>{name}</title></head>\
                 <body style=\"margin:0;background:#0e0e0e;text-align:center\"><img src=\"{}\" alt=\"{name}\" style=\"max-width:100%\"></body></html>",
                escape_html(&url)
            );
            self.commit(&html, &url, pending.kind, status);
            // The bytes of the image are here: the page does not ask for them again.
            let request = self.c.loads.iter().find(|(_, l)| matches!(l.what, Pending::Image) && l.url == url).map(|(id, _)| *id);
            if let Some(id) = request {
                self.c.hosts.network.cancel(id);
                self.c.loads.remove(&id);
            }
            self.c.install_image(&url, pending.data);
        } else if is_html {
            let decoded = decode_bytes(data, charset.as_deref(), true);
            if let Some(name) = decoded.unsupported {
                self.events.push(PageEvent::UnsupportedEncoding { url: url.clone(), encoding: name });
            }
            self.c.next_encoding = Some(decoded.encoding);
            self.commit(&decoded.text, &url, pending.kind, status);
        } else if is_text {
            let decoded = decode_bytes(data, charset.as_deref(), false);
            if let Some(name) = decoded.unsupported {
                self.events.push(PageEvent::UnsupportedEncoding { url: url.clone(), encoding: name });
            }
            let html = format!(
                "<!DOCTYPE html><html><head><meta name=\"viewport\" content=\"width=device-width\"><title>{}</title></head>\
                 <body><pre style=\"white-space:pre-wrap;overflow-wrap:anywhere\">{}</pre></body></html>",
                escape_html(file_name(&url)),
                escape_html(&decoded.text)
            );
            self.commit(&html, &url, pending.kind, status);
        } else {
            // The page keeps its document: the headers of this response are not for the next one.
            self.c.next_csp = None;
            self.c.next_policy = None;
            self.events.push(PageEvent::UnsupportedContent { url: url.clone(), content_type: essence });
            return self.aborted(url);
        }
        // The `Refresh` header. A `meta` element of the document does not replace it.
        if let Some(refresh) = header(&pending.headers, "refresh").and_then(http::parse_refresh) {
            self.schedule_refresh(&refresh);
        }
    }

    pub(crate) fn schedule_refresh(&mut self, refresh: &http::Refresh) {
        // A sandbox without `allow-scripts` sets the "sandboxed automatic features" flag too, and a document with
        // that flag does not refresh (HTML Standard, "shared declarative refresh steps").
        if self.c.sandbox.scripts {
            return;
        }
        let target = match &refresh.url {
            Some(reference) => resolve(&self.c.url, reference),
            None => self.c.url.clone(),
        };
        // A refresh runs no script (the same steps of the standard).
        if Url::parse(&target, None).is_ok_and(|u| u.scheme() == "javascript") {
            return;
        }
        let due = self.c.hosts.clock.now() + refresh.delay_seconds.min(86_400 * 365) as f64 * 1000.0;
        self.nav.refresh = Some((due, target));
    }

    /// Makes a document the document of the page, and changes the session history.
    pub(crate) fn commit(&mut self, html: &str, url: &str, kind: NavKind, status: u16) {
        let api_state = std::mem::take(&mut self.nav.next_state);
        self.cancel_navigation();
        // The origin check for the document of a frame. Each document of a frame comes through this function.
        if self.frame != 0 {
            if let Err(reason) = self.c.frame_url_allowed(url) {
                return self.block_frame(url, reason);
            }
        }
        self.save_scroll();
        // The names of an entry stay only with their origin (HTML Standard, "finalize a cross-document navigation").
        let new_origin = if crate::policy::is_local(url) { self.about_asker.as_ref().map(|a| a.origin.clone()) } else { Some(DocOrigin::of_url(url, 0)) };
        let same_origin = new_origin.is_some_and(|o| o.same(&self.c.origin)) || (!crate::policy::is_local(url) && without_fragment(url) == without_fragment(&self.c.url));
        let old_scroll = self.c.scroll;
        let old_title = std::mem::take(&mut self.c.title);
        let old_url = self.c.url.clone();
        if !self.nav.entries.is_empty() {
            // The old document goes away.
            self.unload_events(&["pagehide", "unload"]);
        }
        // The history entry of the new document. A script of the document reads its state and its referrer.
        let next_referrer = std::mem::take(&mut self.nav.next_referrer);
        let old_entry = match kind {
            NavKind::Traverse(index) => self.nav.entries.get(index),
            NavKind::Reload => self.nav.entries.get(self.nav.index),
            _ => None,
        };
        let (state, referrer) = match old_entry {
            // A redirect can give the entry a document of another origin. That document does not get the state:
            // a script of the first origin wrote it.
            Some(entry) => (entry.facts.state.borrow().clone().filter(|_| state_stays(&entry.url, url)), entry.referrer.clone()),
            None => (None, next_referrer),
        };
        // An `about:` document of a history entry of a frame gets the origin that the entry had.
        if let Some(origin) = old_entry.and_then(|e| e.about_origin.clone()) {
            self.about_asker = Some(origin);
        }
        self.c.nav_state = state.clone();
        let kind_name = match kind {
            NavKind::Reload => "reload",
            NavKind::Traverse(_) => "back_forward",
            _ => "navigate",
        };
        let how = match kind {
            NavKind::New => "push",
            NavKind::Replace => "replace",
            NavKind::Reload => "reload",
            NavKind::Traverse(_) => "traverse",
        };
        self.c.navigation = Navigation { kind: kind_name, status, url: url.to_string(), how, from: self.nav.entries.get(self.nav.index).cloned(), api: false };
        self.c.referrer = referrer.clone();
        // A `blob:` URL is no referrer, and the requests of the document have the origin of the document that made the URL.
        let policy = if crate::page::is_blob_url(url) { ReferrerPolicy::NoReferrer } else { ReferrerPolicy::default() };
        self.c.referrer_policy = self.c.next_policy.take().unwrap_or(policy);
        self.c.last_modified = self.c.next_last_modified.take();
        self.c.encoding = self.c.next_encoding.take().unwrap_or("UTF-8");
        // The session history changes before the first script of the new document runs. A script of the
        // parser can call `history.back()` or `history.pushState`: with the entries of the old document as
        // the current entries, the new document would get the URL and the state of an entry of the old
        // document, which can have another origin.
        self.nav.document += 1;
        let document = self.nav.document;
        self.nav.restore_scroll = None;
        self.c.manual_scroll = false;
        // The frames of the old document go away with it. Their session histories stay in the entry of the old document
        // for a traversal back to it. A reload and a replacement show the frames of the new document from the start.
        if matches!(kind, NavKind::New | NavKind::Traverse(_)) {
            self.save_children();
        }
        if !matches!(kind, NavKind::Traverse(_)) {
            self.nav.restore_step = None;
        }
        match kind {
            NavKind::Traverse(index) if index < self.nav.entries.len() => {
                self.nav.index = index;
                let entry = self.nav.entry_mut(index);
                entry.enter(document, url);
                let entry = entry.clone();
                self.nav.restore_scroll = (!entry.manual_scroll).then_some(entry.scroll);
                self.c.manual_scroll = entry.manual_scroll;
            }
            NavKind::Reload if !self.nav.entries.is_empty() => {
                let entry = self.nav.entry_mut(self.nav.index);
                entry.enter(document, url);
                entry.saved = 0;
                let entry = entry.clone();
                self.nav.restore_scroll = (!entry.manual_scroll).then_some(old_scroll);
                self.c.manual_scroll = entry.manual_scroll;
            }
            NavKind::Replace if !self.nav.entries.is_empty() => {
                let old = self.nav.entry_mut(self.nav.index);
                let key = if same_origin { old.facts.key.clone() } else { Rc::default() };
                let facts = EntryFacts { key, ..EntryFacts::new(state, api_state) };
                *old = HistoryEntry { facts: Rc::new(facts), url: url.to_string(), scroll: Point::default(), manual_scroll: false, document, referrer, about_origin: None, step: old.step, saved: 0 };
            }
            _ => self.add_entry(HistoryEntry { facts: Rc::new(EntryFacts::new(state, api_state)), url: url.to_string(), scroll: Point::default(), manual_scroll: false, document, referrer, about_origin: None, step: 0, saved: 0 }),
        }
        self.limit_history_text();
        self.nav.reload_commit = matches!(kind, NavKind::Reload);
        self.install_document(html, url);
        self.nav.reload_commit = false;
        self.about_asker = None;
        if self.frame != 0 && crate::policy::is_local(url) {
            let origin = self.asker().creator();
            self.nav.changed = true;
            for entry in self.nav.entries.iter_mut().filter(|e| e.document == document) {
                Rc::make_mut(entry).about_origin = Some(origin.clone());
            }
        }
        self.input.autofocus = true;
        self.events.push(PageEvent::NavigationCommitted { url: url.to_string(), status });
        if old_url != url {
            self.events.push(PageEvent::UrlChanged { url: url.to_string() });
        }
        // A script of the parser changed the URL (`history.pushState`): the host gets the URL of the document now.
        if self.nav.document == document && self.c.url != url {
            self.events.push(PageEvent::UrlChanged { url: self.c.url.clone() });
        }
        if old_title != self.c.title {
            self.events.push(PageEvent::TitleChanged { title: self.c.title.clone() });
        }
        self.nav.finish = true;
        if let Some(fragment) = fragment_of(url) {
            self.c.set_target(&mut self.dom, Some(fragment));
            self.nav.scroll_to_target = self.nav.restore_scroll.is_none();
        }
        // `<meta http-equiv="refresh">`: the first one in the document.
        let dom = &self.dom;
        let meta = dom
            .descendants(dom.document())
            .into_iter()
            .filter(|n| dom.is_html(*n, "meta") && dom.attr(*n, "http-equiv").is_some_and(|v| v.eq_ignore_ascii_case("refresh")))
            .find_map(|n| dom.attr(n, "content").and_then(http::parse_refresh));
        if let Some(refresh) = meta {
            self.schedule_refresh(&refresh);
        }
    }

    /// The work of `pump` before style and layout: a `Refresh` whose time came starts its navigation.
    pub(crate) fn nav_before_update(&mut self) {
        if let Some((due, _)) = &self.nav.refresh {
            if self.c.hosts.clock.now() >= *due {
                let (_, url) = self.nav.refresh.take().unwrap_or_default();
                // A refresh of the same URL loads the document again and makes no new history entry.
                let kind = if url == self.c.url { NavKind::Reload } else { NavKind::New };
                self.navigate_with(self.nav_request(&url), kind);
            }
        }
    }

    /// The work of `pump` after style and layout: the scroll to the target of the fragment, the scroll offset of
    /// a history entry, and the `LoadFinished` event.
    pub(crate) fn nav_after_update(&mut self) {
        if self.c.fragment.is_none() {
            return;
        }
        if std::mem::take(&mut self.nav.scroll_to_target) {
            // The target of a fragment shows, also in an element that hides its content (`Page::reveal`).
            if self.c.target.is_some_and(|n| self.reveal(n)) {
                self.update_layout();
            }
            self.c.scroll_to_fragment(&mut self.dom);
        }
        if let Some(to) = self.nav.restore_scroll {
            self.c.scroll_to(to.x, to.y);
            // An image that loads later can make the page longer: the offset stays until the load is complete.
            if self.c.loads_done() {
                self.nav.restore_scroll = None;
            }
        }
        if self.nav.finish && self.c.loads_done() && self.nav.pending.is_none() {
            self.nav.finish = false;
            self.events.push(PageEvent::LoadFinished { url: self.c.url.clone() });
        }
    }

    /// The time of a `Refresh` that waits.
    pub(crate) fn nav_next_timer(&self) -> Option<f64> {
        self.nav.refresh.as_ref().map(|(due, _)| *due)
    }
}

#[cfg(test)]
mod url_memo_tests {
    use super::{resolve, UrlMemo};

    #[test]
    fn the_memo_gives_the_result_of_resolve() {
        let memo = std::cell::RefCell::new(UrlMemo::default());
        let cases = [("https://a.example/x/y.html", "b.png"), ("https://a.example/x/y.html", "/c.png"), ("https://a.example/x/y.html", "https://d.example/e.png"), ("/tmp/page.html", "f.png"), ("https://g.example/", "b.png")];
        for _ in 0..2 {
            for (base, reference) in cases {
                assert_eq!(UrlMemo::with(&memo, base, reference, str::to_string), resolve(base, reference), "{base} {reference}");
            }
        }
    }

    #[test]
    fn the_memo_has_a_limit() {
        let memo = std::cell::RefCell::new(UrlMemo::default());
        let long = "x".repeat(1000);
        for i in 0..1000 {
            UrlMemo::with(&memo, "https://a.example/", &format!("{long}{i}"), |_| ());
        }
        assert!(memo.borrow().bytes <= super::MAX_URL_MEMO_BYTES);
    }
}
