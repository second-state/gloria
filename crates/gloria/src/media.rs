//! The media elements `audio` and `video` (HTML Standard, section 4.8.11, "Media elements").
//!
//! `gloria` decodes no media: the host does it (`crate::host::MediaHost`). This module has the state machine of an
//! element: the choice of the source, the requests for the bytes, `networkState`, `readyState`, the commands for the
//! player of the host, and the order of the events. The order follows Chrome.
//!
//! The state of an element is in its node (`Element`). A change of the tree or of an attribute is a note in the
//! record and in the list of the document (`DocMedia`), because the tree does not know the page. `flush` does the work
//! of the notes: each native function of the bindings calls it first, so a script sees the new state at once. All
//! other work is in `Page::media_stage`, a part of `Page::pump`: an element is in the list of the active elements
//! only while something can happen to it, so an element that rests costs nothing.

pub mod file;
pub(crate) mod stage;
pub(crate) mod webvtt;

pub(crate) use stage::local_file;

use crate::budget::Budget;
use crate::dom::{self, Dom, DomTree, NodeId};
use crate::host::{MediaCommand, MediaHost, MediaReady, MediaSource, PlayerId, RequestId};
use crate::page::{Core, LoadOptions, Pending};
use crate::paint::ImageId;
use file::MediaFile;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

pub(crate) const NETWORK_EMPTY: u8 = 0;
pub(crate) const NETWORK_IDLE: u8 = 1;
pub(crate) const NETWORK_LOADING: u8 = 2;
pub(crate) const NETWORK_NO_SOURCE: u8 = 3;

/// The codes of `MediaError`.
pub(crate) const ERR_NETWORK: u8 = 2;
pub(crate) const ERR_DECODE: u8 = 3;
pub(crate) const ERR_NOT_SUPPORTED: u8 = 4;

/// The largest number of players of a page. The documents of other origins have at most one half of them.
pub const MAX_PLAYERS: usize = 64;

/// The limit of the bytes of the media files of a page (`Page::set_media_limit`).
pub const DEFAULT_MEDIA_BYTES: usize = 64 << 20;

/// The page loads this number of bytes after the place that the host reads, if the element does not play.
const AHEAD_REST: u64 = 256 * 1024;
/// The same for an element that plays, or with `preload="auto"`.
const AHEAD_PLAY: u64 = 4 << 20;
/// A file that holds more bytes forgets the parts before the place that the host reads.
const KEEP_BYTES: usize = 16 << 20;
/// The bytes before that place that stay.
const KEEP_BEHIND: u64 = 1 << 20;
/// A request for a place this far after the place of the open request is a new request.
const SKIP_BYTES: u64 = 512 * 1024;
/// A file whose requests fail or start again this often fails.
const MAX_RESTARTS: u8 = 32;
/// The time between two `progress` events, and the time without data before `stalled`.
const PROGRESS_MS: f64 = 350.0;
const STALLED_MS: f64 = 3000.0;
/// The time between two `timeupdate` events.
const UPDATE_MS: f64 = 250.0;
/// The shortest time between two frames: a frame of the host with a shorter time does not wake the page more often.
const FRAME_MS: f64 = 4.0;
/// The largest side of a frame.
const MAX_SIDE: u32 = 16384;
/// The largest number of parts of `played`.
const MAX_RANGES: usize = 1024;

const REASON_PAUSE: &str = "The play() request was interrupted by a call to pause().";
const REASON_LOAD: &str = "The play() request was interrupted by a new load request.";
const REASON_REMOVED: &str = "The play() request was interrupted because the media was removed from the document.";
const REASON_END: &str = "The play() request was interrupted by the end of playback.";
const REASON_SOURCE: &str = "Failed to load because no supported source was found.";

/// The work that the tree left for an element (`Element::noted`).
pub(crate) mod noted {
    /// The `src` attribute got a value.
    pub const LOAD: u8 = 1;
    /// The same a second time.
    pub const AGAIN: u8 = 2;
    /// A `source` element came into the element.
    pub const SOURCE: u8 = 4;
    /// A `track` element came, went, or changed.
    pub const TRACKS: u8 = 8;
    /// The element went out of the document.
    pub const REMOVED: u8 = 16;
    /// The element came to another document.
    pub const ADOPTED: u8 = 32;
    /// `preload`, `autoplay`, or `controls` changed.
    pub const HINT: u8 = 64;
}

/// A thing that happens to an element in the order of its queue ("queue a media element task").
#[derive(Debug)]
pub(crate) enum Task {
    /// The choice of the source starts ("await a stable state"). The events before it see the state without a source.
    Select,
    Event(&'static str),
    /// `error` at a `source` element.
    SourceError(NodeId),
    Resolve(Vec<u32>),
    Reject(Vec<u32>, &'static str, &'static str),
    /// The source of the `src` attribute failed ("dedicated media source failure steps").
    Fail(String),
    /// The player came to the end: the element pauses, if it is still at the end.
    EndPause,
    /// The state of the text tracks for the position ("time marches on").
    Cues,
    /// The callbacks of `requestVideoFrameCallback` for a new frame.
    Frame,
}

/// The state of the choice of the source ("resource selection algorithm").
#[derive(Debug, Default, PartialEq)]
pub(crate) enum Select {
    #[default]
    Idle,
    /// The algorithm waits for a stable state.
    Start,
    /// The `source` elements after this one are the next candidates. `None`: from the first one.
    Next(Option<NodeId>),
    /// Each `source` element failed. A new one after this one starts the algorithm again.
    Waiting(Option<NodeId>),
    /// `preload` is `none`: `play()` starts the load of this URL.
    Deferred(Box<Found>),
    /// The element has a player.
    Fetch,
}

/// A source that the element uses.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Found {
    url: String,
    mime_type: String,
    /// The `source` element, or `None` for the `src` attribute.
    source: Option<NodeId>,
}

/// What the Drop of a node leaves for the page: the GC frees a node at any time.
#[derive(Debug, Default)]
pub(crate) struct Gone {
    players: Vec<PlayerId>,
    images: Vec<u32>,
}

/// The player of an element.
#[derive(Debug)]
pub(crate) struct Handle {
    id: PlayerId,
    gone: Rc<RefCell<Gone>>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.gone.borrow_mut().players.push(self.id);
    }
}

/// The frame that a video shows.
#[derive(Debug)]
pub(crate) struct Frame {
    pub id: ImageId,
    pub width: u32,
    pub height: u32,
    pub time: f64,
    until: f64,
    gone: Rc<RefCell<Gone>>,
}

impl Drop for Frame {
    fn drop(&mut self) {
        self.gone.borrow_mut().images.push(self.id.0);
    }
}

/// The state of a media element.
#[derive(Debug)]
pub(crate) struct Element {
    pub network: u8,
    pub ready: u8,
    pub paused: bool,
    pub seeking: bool,
    /// The autoplaying flag.
    autoplaying: bool,
    pub muted: bool,
    pub volume: f64,
    pub rate: f64,
    pub default_rate: f64,
    pub preserves_pitch: bool,
    pub current_src: String,
    position: f64,
    /// The default playback start position.
    default_start: f64,
    pub duration: f64,
    pub error: Option<(u8, String)>,
    show_poster: bool,
    /// `videoWidth` and `videoHeight`.
    pub size: (u32, u32),
    played: Vec<(f64, f64)>,
    /// The position at which the last part of `played` started.
    played_from: f64,
    /// The promises of `play()` that wait, by their numbers in `js/media.js`.
    pending: Vec<u32>,
    tasks: VecDeque<Task>,
    select: Select,
    /// The `source` element of the player.
    source: Option<NodeId>,
    player: Option<Handle>,
    /// The state of the data that the host gave. `ready` is lower during a seek and while a text track loads.
    host_ready: u8,
    /// The element had data for the position after the last load.
    had_data: bool,
    pub frame: Option<Frame>,
    /// The number of frames that the element showed, for `getVideoPlaybackQuality`.
    pub frames: u32,
    /// A script waits for the next frame (`requestVideoFrameCallback`).
    pub wants_frame: bool,
    /// The time of the last `timeupdate` event.
    updated: f64,
    /// The element delays the `load` event of the document.
    delays: bool,
    /// A text track that shows or that is hidden loads.
    pub tracks_load: bool,
    /// The position of the next change of the text tracks, and the position of the last look at them.
    next_cue: f64,
    cue_from: f64,
    /// The cues that the element shows over the video (`js/media.js` gives them).
    pub cues: Vec<webvtt::Shown>,
    /// The document of the last load (`Core::doc_id`).
    doc: u64,
    noted: u8,
    /// The element went out of the document, and the stage did not look at it.
    left: bool,
    active: bool,
    /// The time until which the page shows the control bar after the last move of the pointer.
    pub hover_until: f64,
}

impl Element {
    fn new(muted: bool) -> Element {
        Element {
            network: NETWORK_EMPTY,
            ready: 0,
            paused: true,
            seeking: false,
            autoplaying: true,
            muted,
            volume: 1.0,
            rate: 1.0,
            default_rate: 1.0,
            preserves_pitch: true,
            current_src: String::new(),
            position: 0.0,
            default_start: 0.0,
            duration: f64::NAN,
            error: None,
            show_poster: true,
            size: (0, 0),
            played: Vec::new(),
            played_from: 0.0,
            pending: Vec::new(),
            tasks: VecDeque::new(),
            select: Select::Idle,
            source: None,
            player: None,
            host_ready: 0,
            had_data: false,
            frame: None,
            frames: 0,
            wants_frame: false,
            updated: 0.0,
            delays: false,
            tracks_load: false,
            next_cue: f64::INFINITY,
            cue_from: 0.0,
            cues: Vec::new(),
            doc: 0,
            noted: 0,
            left: false,
            active: false,
            hover_until: 0.0,
        }
    }

    pub(crate) fn bytes(&self) -> usize {
        std::mem::size_of::<Element>()
            + self.current_src.capacity()
            + self.played.capacity() * 16
            + self.pending.capacity() * 4
            + self.tasks.capacity() * std::mem::size_of::<Task>()
            + self.cues.iter().map(webvtt::Shown::bytes).sum::<usize>()
    }

    /// The nodes that the state holds.
    pub(crate) fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        let select = match &self.select {
            Select::Next(n) | Select::Waiting(n) => *n,
            Select::Deferred(f) => f.source,
            _ => None,
        };
        self.tasks.iter().filter_map(|t| if let Task::SourceError(n) = t { Some(*n) } else { None }).chain(select).chain(self.source)
    }

    fn event(&mut self, name: &'static str) {
        self.tasks.push_back(Task::Event(name));
    }

    /// "Potentially playing".
    pub(crate) fn plays(&self) -> bool {
        !self.paused && !self.seeking && self.ready >= 3 && self.error.is_none() && !self.at_end()
    }

    /// The position is at the end of the media.
    pub(crate) fn at_end(&self) -> bool {
        self.ready >= 1 && self.duration.is_finite() && self.position >= self.duration
    }

    /// `currentTime`.
    pub(crate) fn time(&self) -> f64 {
        if self.ready == 0 && self.default_start > 0.0 { self.default_start } else { self.position }
    }

    /// `played`.
    pub(crate) fn played(&self) -> Vec<(f64, f64)> {
        self.played.clone()
    }

    /// True if the element shows the poster in the place of the frame.
    pub(crate) fn shows_poster(&self) -> bool {
        self.show_poster || self.frame.is_none()
    }

    fn take_pending(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.pending)
    }

    /// "Notify about playing".
    fn notify_playing(&mut self) {
        self.event("playing");
        let pending = self.take_pending();
        if !pending.is_empty() {
            self.tasks.push_back(Task::Resolve(pending));
        }
    }

    /// The position moved while the element plays.
    fn move_to(&mut self, position: f64) {
        self.position = position;
        add_range(&mut self.played, self.played_from, position);
    }
}

/// Adds a part to a list of parts that is in order and does not overlap.
fn add_range(list: &mut Vec<(f64, f64)>, start: f64, end: f64) {
    if end <= start {
        return;
    }
    let from = list.partition_point(|r| r.1 < start);
    let to = list.partition_point(|r| r.0 <= end);
    let joined = list[from..to].iter().fold((start, end), |a, r| (a.0.min(r.0), a.1.max(r.1)));
    list.splice(from..to, [joined]);
    if list.len() > MAX_RANGES {
        list.remove(0);
    }
}

/// The media elements of a document (`dom::DocumentData`). The nodes are roots.
#[derive(Default)]
pub(crate) struct DocMedia {
    /// The elements with a note.
    noted: Vec<NodeId>,
    /// The elements to which something can happen: a task waits, data comes, or the position moves.
    active: Vec<NodeId>,
}

impl DocMedia {
    pub(crate) fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.noted.iter().chain(&self.active).copied()
    }
}

/// The request for the bytes of a file.
#[derive(Debug, Default)]
struct Download {
    url: String,
    cors: Option<bool>,
    request: Option<RequestId>,
    /// The place of the next byte of the open request.
    next: u64,
    /// The server gives a part of the file.
    ranges: bool,
    /// The response of the first request came.
    started: bool,
    /// The bytes are in the page: a `data:` URL or a `blob:` URL.
    local: bool,
    /// The origin of the final URL of the first response. A later response of another origin fails.
    origin: String,
    restarts: u8,
    /// The bytes ahead for which the budget had room at the last request.
    room: u64,
    /// The time of the last data and of the last `progress` event. `came`: data came after that event.
    data_at: f64,
    progress_at: f64,
    came: bool,
    stalled: bool,
    failure: Option<(u8, String)>,
}

/// A player of the host, with the bytes of its file.
pub(crate) struct Player {
    node: NodeId,
    doc: u64,
    foreign: bool,
    video: bool,
    mime_type: String,
    /// The host made the player.
    open: bool,
    /// The document can read the pixels: the origin-clean flag.
    clean: bool,
    file: MediaFile,
    load: Download,
}

/// The players of all documents of a page.
pub(crate) struct Media {
    pub(crate) host: Option<Box<dyn MediaHost>>,
    pub(crate) held: Rc<Budget>,
    players: HashMap<PlayerId, Player>,
    next: u64,
    next_promise: u32,
    gone: Rc<RefCell<Gone>>,
    /// The files of text tracks from `data:` and `blob:` URLs: the number of the track, the document, and the bytes. The
    /// bytes are in the Blob budget.
    pub(crate) tracks: Vec<(u32, u64, crate::download::FileData)>,
}

impl Default for Media {
    fn default() -> Media {
        Media { host: None, held: Rc::new(Budget::new(DEFAULT_MEDIA_BYTES, usize::MAX)), players: HashMap::new(), next: 0, next_promise: 0, gone: Rc::default(), tracks: Vec::new() }
    }
}

impl Media {
    fn command(&mut self, player: Option<PlayerId>, command: MediaCommand) {
        let open = player.filter(|id| self.players.get(id).is_some_and(|p| p.open));
        if let (Some(id), Some(host)) = (open, &mut self.host) {
            host.command(id, command);
        }
    }
}

impl Core {
    /// Closes the players whose element went away, and forgets their frames.
    pub(crate) fn sweep_media(&mut self) {
        let Gone { players, images } = std::mem::take(&mut *self.media.gone.borrow_mut());
        for id in players {
            self.close_player(id);
        }
        // The display list can show the image until the next update.
        self.stale_images.extend(images);
    }

    fn close_player(&mut self, id: PlayerId) {
        let Some(player) = self.media.players.remove(&id) else { return };
        if let Some(request) = player.load.request {
            self.end_media_request(request);
        }
        if let (true, Some(host)) = (player.open, &mut self.media.host) {
            host.close(id);
        }
    }

    pub(crate) fn end_media_request(&mut self, request: RequestId) {
        self.hosts.network.cancel(request);
        self.outbox.retain(|o| o.0 != request);
        if let Some(mut load) = self.loads.remove(&request) {
            self.end_timing(load.timing.take(), false);
        }
    }

    /// The players of a document that goes away close. `None`: the players of all documents.
    pub(crate) fn close_media(&mut self, doc: Option<u64>) {
        let ids: Vec<PlayerId> = self.media.players.iter().filter(|(_, p)| doc.is_none_or(|d| p.doc == d)).map(|(id, _)| *id).collect();
        for id in ids {
            self.close_player(id);
        }
        self.media.tracks.retain(|t| doc.is_some_and(|d| t.1 != d));
    }
}

// ---- The notes of the tree ----

pub(crate) fn is_media(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, "video") || dom.is_html(n, "audio")
}

/// The state of an element. An element without a state gets one: it is muted if it has the `muted` attribute, because
/// the parser or a copy made it with its attributes.
pub(crate) fn state(vm: &mut Dom, n: NodeId) -> &mut Element {
    if dom::media(vm, n).is_none() {
        let muted = vm.has_attr(n, "muted");
        make_state(vm, n, muted);
    }
    dom::media_mut(vm, n).expect("the state of a media element")
}

fn make_state(vm: &mut Dom, n: NodeId, muted: bool) {
    *dom::media_slot(vm, n).expect("a media element") = Some(Box::new(Element::new(muted)));
    vm.note_host_bytes(std::mem::size_of::<Element>());
}

/// Keeps a note for `flush`. The elements of a document that no page shows do not load.
fn note(vm: &mut Dom, n: NodeId, what: u8) {
    if !dom::is_shown(vm, n) {
        return;
    }
    let e = state(vm, n);
    let before = e.noted;
    e.noted |= what;
    if what & before & noted::LOAD != 0 {
        e.noted |= noted::AGAIN;
    }
    // The list of the document that the element left can have it too.
    if before == 0 || what & noted::ADOPTED != 0 {
        dom::media_of(vm, n).noted.push(n);
    }
}

/// An element came into being with its attributes.
pub(crate) fn created(vm: &mut Dom, n: NodeId) {
    if vm.has_attr(n, "src") {
        note(vm, n, noted::LOAD);
    }
}

/// The number of the notes of the document of a node, for `forget_removed`.
pub(crate) fn note_count(vm: &Dom, n: NodeId) -> usize {
    vm.doc_data(vm.document_of(n)).media.noted.len()
}

/// A sanitizer changed a new fragment: the media elements that it removed load nothing. Their notes come after the first
/// `before` ones.
pub(crate) fn forget_removed(vm: &mut Dom, before: usize, fragment: NodeId) {
    let list = &mut dom::media_of(vm, fragment).noted;
    let new = list.split_off(before.min(list.len()));
    for n in new {
        // An element in a declarative shadow root stays.
        let mut root = n;
        while let Some(up) = vm.parent(root).or_else(|| vm.shadow_host(root)) {
            root = up;
        }
        if root == fragment {
            dom::media_of(vm, fragment).noted.push(n);
        } else {
            state(vm, n).noted = 0;
        }
    }
}

/// A node got a parent.
pub(crate) fn child_came(vm: &mut Dom, parent: NodeId, child: NodeId) {
    if is_media(vm, parent) {
        note(vm, parent, if vm.is_html(child, "source") { noted::SOURCE } else { noted::TRACKS });
    }
}

/// A `track` element lost its parent.
pub(crate) fn child_went(vm: &mut Dom, parent: NodeId) {
    if is_media(vm, parent) {
        note(vm, parent, noted::TRACKS);
    }
}

/// A media element left its document, or another document owns it now.
pub(crate) fn moved(vm: &mut Dom, n: NodeId, adopted: bool) {
    // No `flush` sees an element in a document that no page shows: it stops now, and its player closes.
    if adopted && !dom::is_shown(vm, n) {
        if dom::media(vm, n).is_some() {
            reset(vm, n);
        }
        return;
    }
    if adopted || dom::media(vm, n).is_some() {
        note(vm, n, if adopted { noted::ADOPTED } else { noted::REMOVED });
    }
}

/// An attribute of an element got a value (`value` is true) or went away. `had`: the element had it before.
pub(crate) fn attr_changed(vm: &mut Dom, n: NodeId, name: &str, value: bool, had: bool) {
    if vm.is_html(n, "track") {
        if let Some(parent) = vm.parent(n) {
            child_went(vm, parent);
        }
        return;
    }
    if !is_media(vm, n) {
        return;
    }
    match name {
        // The attribute gives the first value of `muted` only to an element that comes into being with it.
        "muted" if dom::media(vm, n).is_none() => make_state(vm, n, had),
        "src" if value => note(vm, n, noted::LOAD),
        "preload" | "autoplay" if dom::media(vm, n).is_some() => note(vm, n, noted::HINT),
        "controls" => note(vm, n, noted::HINT),
        _ => {}
    }
}

/// Does the work of the notes of the current document.
pub(crate) fn flush(vm: &mut Dom, core: &mut Core) {
    core.sweep_media();
    let document = vm.document();
    for n in std::mem::take(&mut vm.document_data_mut().media.noted) {
        let what = std::mem::take(&mut state(vm, n).noted);
        if what == 0 {
            continue;
        }
        // Another document can own the element now: it has the note `ADOPTED`.
        if vm.document_of(n) != document {
            if what & noted::ADOPTED != 0 {
                note(vm, n, what);
            }
            continue;
        }
        let src = vm.has_attr(n, "src");
        if what & noted::ADOPTED != 0 {
            // The element can be in the list of the document that it left, or still in the list of this one.
            state(vm, n).active = vm.document_data().media.active.contains(&n);
        }
        if what & noted::ADOPTED != 0 && state(vm, n).doc != core.doc_id {
            let old = state(vm, n);
            let was = old.network != NETWORK_EMPTY;
            let new = Element { volume: old.volume, active: old.active, ..Element::new(old.muted) };
            *old = new;
            core.sweep_media();
            if (was || src) && what & noted::LOAD == 0 {
                load(vm, core, n);
            }
        }
        if what & noted::LOAD != 0 {
            load(vm, core, n);
        }
        if what & noted::AGAIN != 0 {
            load(vm, core, n);
        }
        if what & noted::SOURCE != 0 && !src {
            let e = state(vm, n);
            match e.select {
                Select::Idle if e.network == NETWORK_EMPTY => start_selection(vm, core, n),
                Select::Waiting(last) => {
                    e.select = Select::Next(last);
                    e.delays = true;
                }
                _ => {}
            }
        }
        if what & noted::TRACKS != 0 {
            state(vm, n).next_cue = f64::NEG_INFINITY;
        }
        if what & noted::HINT != 0 {
            hint_changed(vm, core, n);
        }
        if what & noted::REMOVED != 0 {
            state(vm, n).left = true;
        }
        activate(vm, n);
    }
}

/// An element of a document that no page shows does not load and does not play: it has no media.
pub(crate) fn reset(vm: &mut Dom, n: NodeId) {
    let old = state(vm, n);
    if old.network != NETWORK_EMPTY {
        *old = Element { volume: old.volume, active: old.active, ..Element::new(old.muted) };
    }
}

/// The text tracks or their cues changed.
pub(crate) fn cues_changed(vm: &mut Dom, n: NodeId) {
    state(vm, n).next_cue = f64::NEG_INFINITY;
    activate(vm, n);
}

/// The text tracks load, or they are at the end of their load.
pub(crate) fn tracks_load(vm: &mut Dom, n: NodeId, loads: bool) {
    state(vm, n).tracks_load = loads;
    activate(vm, n);
}

/// The page shows these cues over the video.
pub(crate) fn show_cues(vm: &mut Dom, core: &mut Core, n: NodeId, cues: Vec<webvtt::Shown>) {
    let e = state(vm, n);
    if e.cues != cues {
        e.cues = cues;
        core.canvas_epoch += 1;
    }
}

/// Puts an element into the list of the active elements.
pub(crate) fn activate(vm: &mut Dom, n: NodeId) {
    if !std::mem::replace(&mut state(vm, n).active, true) {
        dom::media_of(vm, n).active.push(n);
    }
}

// ---- The algorithms ----

/// "Media element load algorithm".
pub(crate) fn load(vm: &mut Dom, core: &mut Core, n: NodeId) {
    let e = state(vm, n);
    e.doc = core.doc_id;
    // The promises of the old tasks settle first.
    e.tasks.retain(|t| matches!(t, Task::Resolve(_) | Task::Reject(..)));
    if matches!(e.network, NETWORK_LOADING | NETWORK_IDLE) {
        e.event("abort");
    }
    if e.network != NETWORK_EMPTY {
        e.event("emptied");
        e.player = None;
        e.frame = None;
        e.seeking = false;
        e.ready = 0;
        (e.host_ready, e.had_data) = (0, false);
        if !e.paused {
            e.paused = true;
            let pending = e.take_pending();
            if !pending.is_empty() {
                e.tasks.push_back(Task::Reject(pending, "AbortError", REASON_LOAD));
            }
        }
        if e.position != 0.0 {
            e.event("timeupdate");
        }
        e.position = 0.0;
        e.duration = f64::NAN;
        e.size = (0, 0);
        e.played.clear();
        e.cues.clear();
        e.next_cue = f64::INFINITY;
        e.cue_from = 0.0;
    }
    e.rate = e.default_rate;
    e.error = None;
    e.autoplaying = true;
    core.sweep_media();
    start_selection(vm, core, n);
}

/// The part of the "resource selection algorithm" before the stable state.
fn start_selection(vm: &mut Dom, core: &mut Core, n: NodeId) {
    let e = state(vm, n);
    e.doc = core.doc_id;
    e.network = NETWORK_NO_SOURCE;
    e.show_poster = true;
    e.delays = true;
    e.select = Select::Start;
    e.tasks.push_back(Task::Select);
    core.media_changed(vm, n);
    activate(vm, n);
}

impl Core {
    /// What the element shows changed.
    pub(crate) fn media_changed(&mut self, vm: &Dom, n: NodeId) {
        if vm.is_html(n, "video") && vm.is_connected(n) {
            self.layout_dirty = true;
            // The natural size of the video can be another one.
            self.clear_kept();
        }
        self.canvas_epoch += 1;
    }
}

/// `play()`. The result is the number of a new promise, or the name and the text of an error.
pub(crate) fn play(vm: &mut Dom, core: &mut Core, n: NodeId) -> Result<u32, (&'static str, &'static str)> {
    let allowed = may_sound(vm, core, n);
    let e = state(vm, n);
    if !allowed {
        return Err(("NotAllowedError", "play() failed because the user didn't interact with the document first."));
    }
    if e.error.as_ref().is_some_and(|x| x.0 == ERR_NOT_SUPPORTED) {
        e.paused = false;
        return Err(("NotSupportedError", "The element has no supported sources."));
    }
    core.media.next_promise = core.media.next_promise.wrapping_add(1).max(1);
    let promise = core.media.next_promise;
    e.pending.push(promise);
    start_play(vm, core, n);
    Ok(promise)
}

/// The "internal play steps".
pub(crate) fn start_play(vm: &mut Dom, core: &mut Core, n: NodeId) {
    if state(vm, n).network == NETWORK_EMPTY {
        start_selection(vm, core, n);
    }
    if state(vm, n).at_end() {
        seek(vm, core, n, 0.0);
    }
    let e = state(vm, n);
    if e.paused {
        e.paused = false;
        let posters = std::mem::take(&mut e.show_poster);
        e.event("play");
        if e.ready <= 2 { e.event("waiting") } else { e.notify_playing() }
        e.played_from = e.position;
        let player = e.player.as_ref().map(|h| h.id);
        core.media.command(player, MediaCommand::Play);
        if posters {
            core.media_changed(vm, n);
        }
    } else if e.ready >= 3 {
        let pending = e.take_pending();
        if !pending.is_empty() {
            e.tasks.push_back(Task::Resolve(pending));
        }
    }
    let e = state(vm, n);
    e.autoplaying = false;
    if matches!(e.select, Select::Deferred(_)) {
        resume_deferred(vm, core, n);
    }
    activate(vm, n);
}

/// `pause()`.
pub(crate) fn pause(vm: &mut Dom, core: &mut Core, n: NodeId) {
    if state(vm, n).network == NETWORK_EMPTY {
        start_selection(vm, core, n);
    }
    stop(vm, core, n, REASON_PAUSE);
}

/// The "internal pause steps".
pub(crate) fn stop(vm: &mut Dom, core: &mut Core, n: NodeId, reason: &'static str) {
    refresh(vm, core, n);
    let e = state(vm, n);
    e.autoplaying = false;
    if e.paused {
        return;
    }
    e.paused = true;
    e.event("timeupdate");
    e.event("pause");
    let pending = e.take_pending();
    if !pending.is_empty() {
        e.tasks.push_back(Task::Reject(pending, "AbortError", reason));
    }
    let player = e.player.as_ref().map(|h| h.id);
    core.media.command(player, MediaCommand::Pause);
    activate(vm, n);
}

/// The "seek" algorithm. The position is the new one at once, as in Chrome.
pub(crate) fn seek(vm: &mut Dom, core: &mut Core, n: NodeId, to: f64) {
    refresh(vm, core, n);
    let e = state(vm, n);
    let posters = std::mem::take(&mut e.show_poster);
    if e.ready == 0 {
        e.default_start = to.max(0.0);
    } else {
        // A loop is a seek from the end while the element plays.
        let played = !e.paused && !e.seeking && e.ready >= 3;
        let end = if e.duration.is_nan() { 0.0 } else { e.duration };
        let to = to.clamp(0.0, end.max(0.0));
        e.seeking = true;
        e.position = to;
        e.played_from = to;
        e.ready = e.ready.min(1);
        e.event("seeking");
        if played {
            e.event("waiting");
        }
        let player = e.player.as_ref().map(|h| h.id);
        core.media.command(player, MediaCommand::Seek(to));
    }
    if posters {
        core.media_changed(vm, n);
    }
    activate(vm, n);
}

/// Reads the position of an element that plays from the host.
pub(crate) fn refresh(vm: &mut Dom, core: &mut Core, n: NodeId) {
    let e = state(vm, n);
    if !e.plays() {
        return;
    }
    let (Some(id), Some(host)) = (e.player.as_ref().map(|h| h.id), &mut core.media.host) else { return };
    let position = host.position(id);
    // A position that is not a number, or that goes back, is not a position: only a seek goes back.
    if position.is_finite() && position > e.position {
        let end = if e.duration.is_nan() { f64::INFINITY } else { e.duration };
        e.move_to(position.min(end));
    }
}

pub(crate) fn set_muted(vm: &mut Dom, core: &mut Core, n: NodeId, muted: bool) {
    let e = state(vm, n);
    if e.muted == muted {
        return;
    }
    e.muted = muted;
    volume_changed(vm, core, n);
    // A muted element can play without an action of the user. It stops when it gets its sound.
    if !muted && !state(vm, n).paused && !may_sound(vm, core, n) {
        stop(vm, core, n, REASON_PAUSE);
    }
}

pub(crate) fn set_volume(vm: &mut Dom, core: &mut Core, n: NodeId, volume: f64) {
    let e = state(vm, n);
    if e.volume != volume {
        e.volume = volume;
        volume_changed(vm, core, n);
    }
}

fn volume_changed(vm: &mut Dom, core: &mut Core, n: NodeId) {
    let e = state(vm, n);
    e.event("volumechange");
    let volume = if e.muted { 0.0 } else { e.volume };
    let player = e.player.as_ref().map(|h| h.id);
    core.media.command(player, MediaCommand::Volume(volume));
    core.canvas_epoch += 1;
    activate(vm, n);
}

/// Sets `playbackRate` (`default` is false), or `defaultPlaybackRate`.
pub(crate) fn set_rate(vm: &mut Dom, core: &mut Core, n: NodeId, rate: f64, default: bool) {
    refresh(vm, core, n);
    let e = state(vm, n);
    let place = if default { &mut e.default_rate } else { &mut e.rate };
    if std::mem::replace(place, rate) == rate {
        return;
    }
    e.event("ratechange");
    send_rate(vm, core, n);
    activate(vm, n);
}

pub(crate) fn send_rate(vm: &mut Dom, core: &mut Core, n: NodeId) {
    let e = state(vm, n);
    let player = e.player.as_ref().map(|h| h.id);
    core.media.command(player, MediaCommand::Rate { rate: e.rate, preserves_pitch: e.preserves_pitch });
}

/// The policy for the sound: an element that is not muted plays only after an action of the user in the document.
fn may_sound(vm: &mut Dom, core: &Core, n: NodeId) -> bool {
    state(vm, n).muted || core.activated.is_finite()
}

/// `preload`, `autoplay`, or `controls` changed: a load that waits can start, and the bar can show.
fn hint_changed(vm: &mut Dom, core: &mut Core, n: NodeId) {
    core.canvas_epoch += 1;
    if matches!(state(vm, n).select, Select::Deferred(_)) && preload(vm, n) != Preload::None {
        resume_deferred(vm, core, n);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Preload {
    None,
    Metadata,
    Auto,
}

/// What the element says about the bytes before `play()`.
pub(crate) fn preload(vm: &Dom, n: NodeId) -> Preload {
    if vm.has_attr(n, "autoplay") {
        return Preload::Auto;
    }
    match vm.attr(n, "preload").unwrap_or("metadata").to_ascii_lowercase().as_str() {
        "none" => Preload::None,
        "auto" | "" => Preload::Auto,
        _ => Preload::Metadata,
    }
}

/// The load that `preload="none"` held starts.
fn resume_deferred(vm: &mut Dom, core: &mut Core, n: NodeId) {
    let e = state(vm, n);
    if let Select::Deferred(found) = std::mem::take(&mut e.select) {
        e.network = NETWORK_LOADING;
        stage::start_fetch(vm, core, n, *found, true);
    }
    activate(vm, n);
}

/// The source failed before the metadata, or there is none.
fn source_failed(vm: &mut Dom, core: &mut Core, n: NodeId, source: Option<NodeId>, message: String) {
    let e = state(vm, n);
    e.player = None;
    match source {
        Some(source) => {
            e.tasks.push_back(Task::SourceError(source));
            e.select = Select::Next(Some(source));
        }
        None => {
            e.select = Select::Idle;
            e.tasks.push_back(Task::Fail(message));
        }
    }
    core.sweep_media();
    activate(vm, n);
}

/// An error after the metadata: the element stops for good.
fn fatal(vm: &mut Dom, core: &mut Core, n: NodeId, code: u8, message: String) {
    let e = state(vm, n);
    e.error = Some((code, message));
    e.network = NETWORK_IDLE;
    e.delays = false;
    e.seeking = false;
    e.player = None;
    e.select = Select::Idle;
    e.event("error");
    core.sweep_media();
}

/// Changes `readyState`, with the events of the change ("ready states").
fn set_ready(vm: &mut Dom, core: &mut Core, n: NodeId) {
    let sound = may_sound(vm, core, n);
    let autoplay = vm.has_attr(n, "autoplay") && !(core.sandbox.present && core.sandbox.scripts);
    let now = core.clock_now();
    let e = state(vm, n);
    let old = e.ready;
    let new = if e.seeking || old == 0 { old } else if e.tracks_load { e.host_ready.min(2) } else { e.host_ready };
    if new == old {
        return;
    }
    let played = e.plays();
    e.ready = new;
    if new >= 2 && !std::mem::replace(&mut e.had_data, true) {
        e.event("loadeddata");
        e.delays = false;
    }
    if played && new <= 2 && !e.at_end() {
        e.event("timeupdate");
        e.event("waiting");
    }
    if old <= 2 && new >= 3 {
        e.event("canplay");
        e.updated = now;
        e.played_from = e.position;
        if !e.paused && !e.at_end() {
            e.notify_playing();
        }
    }
    if new == 4 {
        if e.autoplaying && e.paused && autoplay && sound {
            e.paused = false;
            e.autoplaying = false;
            e.show_poster = false;
            e.event("play");
            e.notify_playing();
            let player = e.player.as_ref().map(|h| h.id);
            core.media.command(player, MediaCommand::Play);
        }
        state(vm, n).event("canplaythrough");
    }
}

/// The state of the data that the host gives as a `readyState`.
fn ready_number(ready: MediaReady) -> u8 {
    match ready {
        MediaReady::Current => 2,
        MediaReady::Future => 3,
        MediaReady::Enough => 4,
    }
}

/// The pixels that a script can read: the image of the frame, its size, and the origin-clean flag.
pub(crate) fn picture(vm: &Dom, core: &Core, n: NodeId) -> Option<(ImageId, u32, u32, bool)> {
    let e = dom::media(vm, n).filter(|e| e.ready >= 2 || e.had_data)?;
    let player = core.media.players.get(&e.player.as_ref()?.id)?;
    e.frame.as_ref().map(|f| (f.id, f.width, f.height, player.clean))
}

/// `buffered` in seconds. The host does not say which time a byte has: the part of the bytes is the part of the time,
/// as Chrome calculates it.
pub(crate) fn buffered(vm: &Dom, core: &Core, n: NodeId) -> Vec<(f64, f64)> {
    let Some((e, p)) = dom::media(vm, n).and_then(|e| Some((e, core.media.players.get(&e.player.as_ref()?.id)?))) else { return Vec::new() };
    let Some(size) = p.file.size().filter(|s| *s > 0 && e.ready >= 1 && e.duration.is_finite()) else { return Vec::new() };
    let time = |b: u64| if b >= size { e.duration } else { b as f64 / size as f64 * e.duration };
    p.file.ranges().into_iter().map(|(a, b)| (time(a), time(b))).collect()
}

/// `seekable`: all of the media, if the page can get each byte of it.
pub(crate) fn seekable(vm: &Dom, core: &Core, n: NodeId) -> Vec<(f64, f64)> {
    let Some((e, p)) = dom::media(vm, n).and_then(|e| Some((e, core.media.players.get(&e.player.as_ref()?.id)?))) else { return Vec::new() };
    let all = p.load.ranges || p.file.size() == Some(p.file.gap(0));
    if all && e.ready >= 1 && e.duration.is_finite() { vec![(0.0, e.duration)] } else { Vec::new() }
}

/// The source that a player gets.
fn media_source(url: &str, mime_type: &str, video: bool) -> MediaSource {
    MediaSource { url: url.to_string(), mime_type: mime_type.to_string(), video }
}

/// The request for a part of a file names its first byte, and the bytes must come as the server has them.
pub(crate) fn range_headers(what: &Pending, request: &mut crate::host::Request) {
    if let Pending::Media { from, .. } = what {
        request.headers.push(("Accept-Encoding".to_string(), "identity".to_string()));
        request.headers.push(("Range".to_string(), format!("bytes={from}-")));
    }
}

/// The options of the request for a part of a file.
fn load_options(load: &Download, video: bool) -> LoadOptions {
    // The performance timeline has one entry for the file.
    LoadOptions { cors: load.cors, initiator: if video { "video" } else { "audio" }, hidden: load.started, ..Default::default() }
}

/// The `what` of a request of a player.
fn pending(player: PlayerId, from: u64, video: bool) -> Pending {
    Pending::Media { player, from, video }
}
