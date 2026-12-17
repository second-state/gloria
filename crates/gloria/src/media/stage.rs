//! The work of `Page::pump` for the media elements: the tasks in their order, the requests for the bytes, the events of
//! the players, and the time of the next wake.

use super::file::{MediaFile, MAX_PLACE};
use super::*;
use crate::download::FileData;
use crate::host::{CanPlay, MediaEvent};
use crate::paint::Image;
use crate::js;
use crate::navigate::header;
use crate::net::url::Url;
use crate::page::{DomEvent, Page};
use gloria_js::Value;

/// The largest number of steps of one element in one call of `pump`. The rest waits for the next call.
const MAX_STEPS: usize = 64;
/// The largest number of changes of the source in one call of `select`.
const MAX_CANDIDATES: usize = 1000;

/// The next thing that the page does for an element.
enum Step {
    /// Nothing until the next call.
    Rest,
    /// The state changed: look again.
    Again,
    Task(Task),
}

// ---- The choice of the source ----

/// The part of the "resource selection algorithm" after the stable state, up to a source that can load.
fn select(vm: &mut Dom, core: &mut Core, n: NodeId) {
    let e = state(vm, n);
    let first = e.select == Select::Start;
    if first {
        if vm.has_attr(n, "src") {
            let e = state(vm, n);
            e.network = NETWORK_LOADING;
            e.event("loadstart");
            return select_src(vm, core, n);
        }
        if !vm.children(n).any(|c| vm.is_html(c, "source")) {
            let e = state(vm, n);
            e.network = NETWORK_EMPTY;
            e.delays = false;
            e.select = Select::Idle;
            return;
        }
        state(vm, n).event("loadstart");
        state(vm, n).select = Select::Next(None);
    }
    let Select::Next(last) = state(vm, n).select else { return };
    let Some(source) = next_source(vm, n, last) else { return no_source(vm, core, n, last) };
    state(vm, n).network = NETWORK_LOADING;
    match candidate(vm, core, source) {
        Some(found) => {
            state(vm, n).current_src = found.url.clone();
            start_fetch(vm, core, n, found, false);
        }
        None => source_failed(vm, core, n, Some(source), String::new()),
    }
}

/// The `source` element after the last one that failed. A last one that went out of the element leaves the end of the
/// list.
fn next_source(vm: &Dom, n: NodeId, last: Option<NodeId>) -> Option<NodeId> {
    match last {
        None => vm.children(n).find(|c| vm.is_html(*c, "source")),
        Some(l) if vm.parent(l) == Some(n) => std::iter::successors(vm.next_sibling(l), |c| vm.next_sibling(*c)).find(|c| vm.is_html(*c, "source")),
        Some(_) => None,
    }
}

/// Each `source` element failed: the element waits for another one.
fn no_source(vm: &mut Dom, core: &mut Core, n: NodeId, last: Option<NodeId>) {
    let e = state(vm, n);
    e.network = NETWORK_NO_SOURCE;
    e.show_poster = true;
    e.delays = false;
    e.select = Select::Waiting(last);
    core.media_changed(vm, n);
}

fn select_src(vm: &mut Dom, core: &mut Core, n: NodeId) {
    let src = vm.attr(n, "src").unwrap_or_default().to_string();
    if src.is_empty() {
        return source_failed(vm, core, n, None, "MEDIA_ELEMENT_ERROR: Empty src attribute".to_string());
    }
    let Some(url) = absolute(core, &src) else {
        return source_failed(vm, core, n, None, "MEDIA_ELEMENT_ERROR: Media load rejected by URL safety check".to_string());
    };
    state(vm, n).current_src = url.clone();
    start_fetch(vm, core, n, Found { url, mime_type: String::new(), source: None }, false);
}

fn absolute(core: &Core, url: &str) -> Option<String> {
    let base = Url::parse(&core.base_url, None).ok();
    Url::parse(url, base.as_ref()).ok().map(|u| u.href())
}

/// The URL of a `source` element, if the host can play its type and its media query is true.
fn candidate(vm: &Dom, core: &Core, source: NodeId) -> Option<Found> {
    let src = vm.attr(source, "src").filter(|s| !s.is_empty())?;
    if vm.attr(source, "media").is_some_and(|m| !crate::css::sheet::MediaList::parse_str(m).matches(&core.device())) {
        return None;
    }
    let mime_type = vm.attr(source, "type").unwrap_or_default().to_string();
    if !mime_type.is_empty() && core.media.host.as_ref().is_none_or(|h| h.can_play(&mime_type) == CanPlay::No) {
        return None;
    }
    Some(Found { url: absolute(core, src)?, mime_type, source: Some(source) })
}

// ---- The bytes ----

/// The "resource fetch algorithm". `asked`: `play()` asked for a load that `preload` held.
pub(super) fn start_fetch(vm: &mut Dom, core: &mut Core, n: NodeId, found: Found, asked: bool) {
    let foreign = crate::frames::foreign_core(vm, core);
    let video = vm.is_html(n, "video");
    if core.media.host.is_none() {
        return source_failed(vm, core, n, found.source, "MEDIA_ELEMENT_ERROR: Format error".to_string());
    }
    let full = core.media.players.len() >= MAX_PLAYERS || (foreign && core.media.players.values().filter(|p| p.foreign).count() >= MAX_PLAYERS / 2);
    let waits = !asked && state(vm, n).paused && preload(vm, n) == Preload::None;
    if waits || (full && !asked) {
        let e = state(vm, n);
        e.network = NETWORK_IDLE;
        e.event("suspend");
        e.delays = false;
        e.select = Select::Deferred(Box::new(found));
        return;
    }
    if full {
        return source_failed(vm, core, n, found.source, format!("MEDIA_ELEMENT_ERROR: The page has {MAX_PLAYERS} players, which is the limit"));
    }
    core.media.next += 1;
    let id = PlayerId(core.media.next);
    let cors = crate::page::cors_mode(vm, n);
    let mut load = Download { url: found.url.clone(), cors, data_at: core.clock_now(), progress_at: core.clock_now(), room: u64::MAX, ..Default::default() };
    let mut file = MediaFile::default();
    let mut mime_type = found.mime_type.clone();
    let mut clean = false;
    let local = match local_file(core, &found.url, foreign) {
        Ok(local) => local,
        Err(()) => return source_failed(vm, core, n, found.source, "MEDIA_ELEMENT_ERROR: Media load rejected by URL safety check".to_string()),
    };
    if let Some((bytes, content_type)) = local {
        let size = bytes.bytes().len() as u64;
        if !file.put(0, bytes.bytes(), &core.media.held, foreign) {
            return source_failed(vm, core, n, found.source, "MEDIA_ELEMENT_ERROR: The file needs more memory than the limit of the page".to_string());
        }
        file.set_size(Some(size));
        (load.local, load.started, load.came, clean) = (true, true, true, true);
        if !content_type.is_empty() {
            mime_type = content_type;
        }
    }
    let local = load.local;
    core.media.players.insert(id, Player { node: n, doc: core.doc_id, foreign, video, mime_type, open: false, clean, file, load });
    let e = state(vm, n);
    e.player = Some(Handle { id, gone: core.media.gone.clone() });
    e.select = Select::Fetch;
    e.source = found.source;
    if local {
        open(vm, core, n, id);
    }
}

pub(crate) type Local = Option<(FileData, String)>;

/// The bytes and the type of a `data:` URL or of a `blob:` URL. `Ok(None)`: another URL. `Err`: the policies or the origin
/// do not permit the URL, the URL has no bytes, or the Blob budget has no room for them. The bytes are in the Blob budget:
/// the bytes of a `blob:` URL are the bytes of its Blob, and a `data:` URL takes a part. `foreign`: the document is a
/// foreign document.
pub(crate) fn local_file(core: &mut Core, url: &str, foreign: bool) -> Result<Local, ()> {
    let Ok(parsed) = Url::parse(url, None) else { return Err(()) };
    let found = match parsed.scheme() {
        "data" => crate::net::http::process_data_url(&parsed).and_then(|d| {
            let charge = crate::budget::Charge::take(&core.blob_held, d.body.len(), foreign)?;
            Some((FileData::new(d.body, Some(charge)), d.mime_type.serialize()))
        }),
        "blob" => {
            let key = url.split('#').next().unwrap_or(url);
            core.blobs.get(key).filter(|b| b.origin.same(&core.origin)).map(|b| (b.data.clone(), b.content_type.clone()))
        }
        "javascript" | "about" => None,
        _ => return Ok(None),
    };
    let found = found.ok_or(())?;
    if core.admit_data(crate::csp::Kind::Media, url, &LoadOptions::default()) { Ok(Some(found)) } else { Err(()) }
}

/// The host makes the player for the file.
fn open(vm: &mut Dom, core: &mut Core, n: NodeId, id: PlayerId) {
    let (Some(p), Some(host)) = (core.media.players.get_mut(&id), &mut core.media.host) else { return };
    let source = media_source(&p.load.url, &p.mime_type, p.video);
    if !host.open(id, &source) {
        p.load.failure = Some((ERR_NOT_SUPPORTED, "Format error".to_string()));
        return;
    }
    p.open = true;
    let e = state(vm, n);
    let volume = if e.muted { 0.0 } else { e.volume };
    let commands = [(e.rate != 1.0 || !e.preserves_pitch).then_some(MediaCommand::Rate { rate: e.rate, preserves_pitch: e.preserves_pitch }), (volume != 1.0).then_some(MediaCommand::Volume(volume)), (!e.paused).then_some(MediaCommand::Play)];
    for c in commands.into_iter().flatten() {
        core.media.command(Some(id), c);
    }
}

/// The number of bytes that the page loads after the place that the host reads.
fn goal(vm: &Dom, n: NodeId) -> u64 {
    let plays = dom::media(vm, n).is_some_and(|e| !e.paused);
    if plays || preload(vm, n) == Preload::Auto { AHEAD_PLAY } else { AHEAD_REST }
}

/// Starts, stops, and moves the request of a player. The page loads the bytes after the place that the host reads, and
/// it stops when it has enough of them: the Network interface cannot hold a request back.
fn drive(vm: &mut Dom, core: &mut Core, n: NodeId, id: PlayerId) {
    let now = core.clock_now();
    let goal = goal(vm, n);
    let network = state(vm, n).network;
    let Some(p) = core.media.players.get_mut(&id) else { return };
    while p.file.held() > KEEP_BYTES && p.file.forget_before(KEEP_BEHIND, &(0..0)) {}
    let (at, waits) = p.file.needs();
    let gap = p.file.gap(at);
    let complete = gap >= MAX_PLACE || p.file.size().is_some_and(|s| gap >= s);
    let ahead = gap - at;
    let mut stop = None;
    let mut start = None;
    if p.load.local || p.load.failure.is_some() {
    } else if let Some(request) = p.load.request {
        let next = p.load.next;
        if p.load.started && !complete && p.load.ranges && (gap < next || gap > next.saturating_add(SKIP_BYTES)) {
            (stop, start) = (Some(request), Some(gap));
        } else if p.load.started && !complete && !p.load.ranges && gap < next {
            (stop, start) = (Some(request), Some(0));
        } else if p.load.ranges && ahead >= goal {
            stop = Some(request);
        }
    } else if !complete && (waits || !p.load.started || ahead < goal.min(p.load.room) / 2) {
        start = Some(if p.load.ranges || !p.load.started { gap } else { 0 });
    }
    let again = p.load.started;
    if let Some(request) = stop {
        p.load.request = None;
        core.end_media_request(request);
    }
    if let Some(from) = start {
        let p = core.media.players.get_mut(&id).expect("the player");
        if again {
            p.load.restarts = p.load.restarts.saturating_add(u8::from(!p.load.ranges));
            if p.load.restarts > MAX_RESTARTS {
                p.load.failure = Some((ERR_NETWORK, "The server gives no part of the file".to_string()));
                return;
            }
        }
        p.load.next = from;
        p.load.data_at = now;
        p.load.stalled = false;
        let (url, options, what) = (p.load.url.clone(), load_options(&p.load, p.video), pending(id, from, p.video));
        let request = core.request_with(&url, what, options);
        core.media.players.get_mut(&id).expect("the player").load.request = Some(request);
    }
    // The events of the load.
    let Some(p) = core.media.players.get_mut(&id) else { return };
    let e = state(vm, n);
    let loading = p.load.request.is_some();
    if loading && network == NETWORK_IDLE {
        e.network = NETWORK_LOADING;
    }
    if p.load.came && (!loading || now - p.load.progress_at >= PROGRESS_MS) {
        p.load.came = false;
        p.load.progress_at = now;
        e.event("progress");
    }
    if !loading && p.load.started && e.network == NETWORK_LOADING && p.load.failure.is_none() {
        e.network = NETWORK_IDLE;
        e.event("suspend");
    }
    if loading && !p.load.stalled && now - p.load.data_at >= STALLED_MS {
        p.load.stalled = true;
        e.event("stalled");
    }
}

/// The place and the size of a `Content-Range` header.
fn content_range(text: &str) -> Option<(u64, Option<u64>)> {
    let rest = text.trim_ascii().strip_prefix("bytes")?.trim_ascii();
    let (range, size) = rest.split_once('/')?;
    let (from, _) = range.split_once('-')?;
    Some((from.trim_ascii().parse().ok()?, size.trim_ascii().parse().ok()))
}

impl Page {
    /// A response for a request of a player. `clean`: the document can read the bytes.
    pub(crate) fn media_response(&mut self, request: RequestId, status: u16, headers: &[(String, String)], url: &str) {
        let Some((id, from, clean)) = self.c.loads.get(&request).and_then(|l| if let Pending::Media { player, from, .. } = l.what { Some((player, from, !l.foreign || l.cors.is_some())) } else { None }) else { return };
        let Some(p) = self.c.media.players.get_mut(&id) else { return self.c.end_media_request(request) };
        let n = p.node;
        let origin = Url::parse(url, None).map(|u| u.origin().serialize()).unwrap_or_default();
        let length = header(headers, "content-length").and_then(|v| v.trim_ascii().parse::<u64>().ok()).filter(|_| header(headers, "content-encoding").is_none());
        let part = if status == 206 { header(headers, "content-range").and_then(content_range) } else { None };
        let (start, size) = match part {
            Some((start, size)) => (start, size),
            None => (0, length),
        };
        // The bytes must be the ones that the page asked for, and each part must come from one origin: a server could
        // mix its bytes with the bytes of another one.
        let wrong = (status == 206 && (part.is_none() || start != from)) || (p.load.started && (p.load.origin != origin || (size.is_some() && p.file.size().is_some() && size != p.file.size())));
        if wrong {
            p.load.request = None;
            p.load.failure = Some((ERR_NETWORK, "The response is not the part of the file that the page asked for".to_string()));
            self.c.end_media_request(request);
            return activate(&mut self.dom, n);
        }
        p.load.next = start;
        if !std::mem::replace(&mut p.load.started, true) {
            p.load.origin = origin;
            p.load.ranges = status == 206 || header(headers, "accept-ranges").is_some_and(|v| v.trim_ascii().eq_ignore_ascii_case("bytes"));
            p.clean = clean;
            p.file.set_size(size);
            let content_type = header(headers, "content-type").unwrap_or_default().trim_ascii();
            if !content_type.is_empty() {
                p.mime_type = content_type.to_string();
            }
            open(&mut self.dom, &mut self.c, n, id);
        } else {
            p.clean &= clean;
        }
        activate(&mut self.dom, n);
    }

    pub(crate) fn media_data(&mut self, request: RequestId, bytes: &[u8]) {
        let Some(Pending::Media { player: id, .. }) = self.c.loads.get(&request).map(|l| &l.what) else { return };
        let id = *id;
        let now = self.c.clock_now();
        let held = self.c.media.held.clone();
        let Some(p) = self.c.media.players.get_mut(&id) else { return self.c.end_media_request(request) };
        let mut no_room = false;
        // A part with these bytes stays: else the loop could forget and put the same bytes without an end.
        let spare = p.load.next..p.load.next.saturating_add(bytes.len() as u64);
        while !p.file.put(p.load.next, bytes, &held, p.foreign) {
            // The bytes that the host read go first, then the bytes that it reads last.
            if p.file.forget_before(0, &spare) {
                continue;
            }
            let (at, _) = p.file.needs();
            let gap = p.file.gap(at);
            if p.load.ranges && gap > at {
                if p.file.forget_after(gap, &spare) {
                    continue;
                }
                // The file has bytes for now: the page asks for the next ones when the host read a half of them.
                p.load.room = gap - at;
                no_room = true;
                break;
            }
            if !p.file.forget_after(at, &spare) {
                p.load.failure = Some((ERR_NETWORK, "The file needs more memory than the limit of the page".to_string()));
                break;
            }
        }
        p.load.next = p.load.next.saturating_add(bytes.len() as u64);
        (p.load.came, p.load.stalled, p.load.data_at) = (true, false, now);
        let n = p.node;
        // Enough bytes for now: the rest of the response does not come into the memory.
        let (at, _) = p.file.needs();
        let full = p.file.gap(at) - at >= goal(&self.dom, n);
        if full {
            p.load.room = u64::MAX;
        }
        if p.load.ranges && (full || no_room) {
            p.load.request = None;
            self.c.end_media_request(request);
        }
        activate(&mut self.dom, n);
    }

    /// A request of a player is at its end.
    pub(crate) fn media_load_ended(&mut self, id: PlayerId, ok: bool) {
        let Some(p) = self.c.media.players.get_mut(&id) else { return };
        p.load.request = None;
        if ok && p.file.size().is_none() {
            p.file.set_size(Some(p.load.next));
        }
        let complete = p.file.size().is_some_and(|s| p.file.gap(p.load.next) >= s);
        if !ok && !p.load.started {
            p.load.failure = Some((ERR_NOT_SUPPORTED, "Format error".to_string()));
        } else if !complete {
            // The connection ended early. `drive` asks for the rest, with a limit.
            p.load.restarts = p.load.restarts.saturating_add(1);
            if p.load.restarts > MAX_RESTARTS {
                p.load.failure = Some((ERR_NETWORK, "The connection to the server ended".to_string()));
            }
        }
        let n = p.node;
        activate(&mut self.dom, n);
    }

    // ---- The stage ----

    /// Does the selections that wait for a stable state. The `load` event of the document waits for the first data of each
    /// element that loads (`Core::media_delays`).
    pub(crate) fn media_select(&mut self) {
        if self.dom.document_data().media.nodes().next().is_none() {
            return;
        }
        flush(&mut self.dom, &mut self.c);
        for n in self.dom.document_data().media.active.clone() {
            let e = state(&mut self.dom, n);
            if matches!(e.tasks.front(), Some(Task::Select)) {
                e.tasks.pop_front();
                select(&mut self.dom, &mut self.c, n);
            }
            self.media_load(n);
        }
        self.flush_requests();
        self.count_media();
    }

    fn media_load(&mut self, n: NodeId) {
        if let Some(id) = state(&mut self.dom, n).player.as_ref().map(|h| h.id) {
            drive(&mut self.dom, &mut self.c, n, id);
        }
    }

    /// The work of `pump` for the media elements of the current document.
    pub(crate) fn media_stage(&mut self) {
        self.c.sweep_media();
        for (number, doc, bytes) in std::mem::take(&mut self.c.media.tracks) {
            if doc == self.c.doc_id {
                self.track_loaded(number, Some(bytes.bytes()));
            } else {
                // The stage of the frame that shows the document takes it.
                self.c.media.tracks.push((number, doc, bytes));
            }
        }
        if self.dom.document_data().media.nodes().next().is_none() {
            return;
        }
        let doc = self.c.doc_id;
        flush(&mut self.dom, &mut self.c);
        for n in self.dom.document_data().media.active.clone() {
            let mut looked = false;
            for _ in 0..MAX_STEPS {
                let step = self.media_step(n, &mut looked);
                match step {
                    Step::Rest => break,
                    Step::Again => {}
                    Step::Task(task) => {
                        self.media_task(n, task);
                        // A listener can make the document go away.
                        if self.c.doc_id != doc || self.c.dead {
                            return;
                        }
                        flush(&mut self.dom, &mut self.c);
                    }
                }
            }
        }
        self.flush_requests();
        self.count_media();
    }

    /// One step for an element: the next task of its queue, or a look at its load and at its player. `looked`: the
    /// position of this call is known.
    fn media_step(&mut self, n: NodeId, looked: &mut bool) -> Step {
        let (dom, core) = (&mut self.dom, &mut *self.c);
        // The list of the active elements keeps the node. The element can be in another document now.
        if dom.document_of(n) != dom.document() {
            return Step::Rest;
        }
        let e = state(dom, n);
        if std::mem::take(&mut e.left) && !dom.in_document(n) {
            stop(dom, core, n, REASON_REMOVED);
        }
        let e = state(dom, n);
        if let Some(task) = e.tasks.pop_front() {
            return Step::Task(task);
        }
        if matches!(e.select, Select::Next(_)) {
            for _ in 0..MAX_CANDIDATES {
                select(dom, core, n);
                let e = state(dom, n);
                if !e.tasks.is_empty() || !matches!(e.select, Select::Next(_)) {
                    break;
                }
            }
            return Step::Again;
        }
        if e.next_cue == f64::NEG_INFINITY {
            e.next_cue = f64::INFINITY;
            return Step::Task(Task::Cues);
        }
        let Some(id) = e.player.as_ref().map(|h| h.id) else { return Step::Rest };
        drive(dom, core, n, id);
        let Some(p) = core.media.players.get_mut(&id) else { return Step::Rest };
        if let Some((code, message)) = p.load.failure.take() {
            let e = state(dom, n);
            if e.ready == 0 {
                let source = e.source;
                source_failed(dom, core, n, source, format!("MEDIA_ELEMENT_ERROR: {message}"));
            } else {
                fatal(dom, core, n, code, message);
            }
            return Step::Again;
        }
        if !state(dom, n).tasks.is_empty() {
            return Step::Again;
        }
        if p.open {
            p.file.begin_poll();
            let event = core.media.host.as_mut().and_then(|h| h.poll(id, &mut p.file));
            if let Some(event) = event {
                self.media_event(n, event);
                return Step::Again;
            }
            // The poll can read: the request can go on.
            drive(dom, core, n, id);
        }
        // A text track that came to its end, or that started to load, changes the state of the data.
        set_ready(dom, core, n);
        if !state(dom, n).tasks.is_empty() || !std::mem::replace(looked, true) && self.media_look(n) {
            return Step::Again;
        }
        Step::Rest
    }

    /// An event of the player.
    fn media_event(&mut self, n: NodeId, event: MediaEvent) {
        let (dom, core) = (&mut self.dom, &mut *self.c);
        let e = state(dom, n);
        match event {
            MediaEvent::Metadata { duration, width, height } => {
                // A negative number and NaN are not a duration: the file has no known end.
                let duration = if duration >= 0.0 { duration } else { f64::INFINITY };
                let size = if width > MAX_SIDE || height > MAX_SIDE || width == 0 || height == 0 { (0, 0) } else { (width, height) };
                let first = e.ready == 0;
                if first {
                    e.ready = 1;
                }
                if e.duration != duration {
                    e.duration = duration;
                    e.position = e.position.min(duration);
                    e.event("durationchange");
                }
                let video = dom.is_html(n, "video");
                let e = state(dom, n);
                if video && e.size != size {
                    e.size = size;
                    e.event("resize");
                    core.media_changed(dom, n);
                }
                let e = state(dom, n);
                if first {
                    e.event("loadedmetadata");
                    // The cues have no effect before the metadata (`hooks.mediaCues`).
                    e.next_cue = f64::NEG_INFINITY;
                    // The default playback start position.
                    let start = std::mem::take(&mut e.default_start);
                    if start > 0.0 {
                        seek(dom, core, n, start);
                    }
                }
            }
            // The other events make no sense before the metadata.
            MediaEvent::Error(message) => {
                let id = e.player.as_ref().map(|h| h.id);
                if let Some(p) = id.and_then(|id| core.media.players.get_mut(&id)) {
                    let code = if e.ready == 0 { ERR_NOT_SUPPORTED } else { ERR_DECODE };
                    // The text of a decoder can have bytes of the file: a script reads it only if it can read the bytes.
                    let message: String = match (p.clean, code) {
                        (true, _) => message.chars().take(1000).collect(),
                        (false, ERR_NOT_SUPPORTED) => "Format error".to_string(),
                        (false, _) => "Decode error".to_string(),
                    };
                    p.load.failure = Some((code, message));
                }
            }
            _ if e.ready == 0 => {}
            MediaEvent::Ready(ready) => {
                e.host_ready = ready_number(ready);
                // The first frame shows with `loadeddata`.
                if e.frame.is_none() {
                    self.media_frame(n);
                }
                set_ready(&mut self.dom, &mut self.c, n);
            }
            MediaEvent::Seeked => {
                if std::mem::take(&mut e.seeking) {
                    e.host_ready = e.host_ready.max(2);
                    e.event("timeupdate");
                    e.event("seeked");
                    e.tasks.push_back(Task::Cues);
                    self.media_frame(n);
                    set_ready(&mut self.dom, &mut self.c, n);
                }
            }
            MediaEvent::Ended => {
                if e.paused || e.seeking || e.ready < 1 || e.error.is_some() {
                    return;
                }
                if !e.duration.is_finite() {
                    e.duration = e.position;
                    e.event("durationchange");
                }
                let end = e.duration;
                e.move_to(end);
                // The last cues of the file.
                e.tasks.push_back(Task::Cues);
                if dom.has_attr(n, "loop") {
                    state(dom, n).event("timeupdate");
                    seek(dom, core, n, 0.0);
                    return;
                }
                let e = state(dom, n);
                e.event("timeupdate");
                e.tasks.push_back(Task::EndPause);
                e.event("ended");
            }
        }
    }

    /// Reads the position of an element that plays. True: the element has a new task.
    fn media_look(&mut self, n: NodeId) -> bool {
        let (dom, core) = (&mut self.dom, &mut *self.c);
        // The control bar goes away.
        let e = state(dom, n);
        if e.hover_until > 0.0 && e.hover_until <= core.clock_now() {
            e.hover_until = 0.0;
            core.canvas_epoch += 1;
        }
        if !e.plays() {
            return false;
        }
        refresh(dom, core, n);
        let now = core.clock_now();
        let watched = core.media_is_seen(dom, n);
        let e = state(dom, n);
        if e.position >= e.next_cue {
            e.next_cue = f64::INFINITY;
            e.tasks.push_back(Task::Cues);
        }
        if now - e.updated >= UPDATE_MS {
            e.updated = now;
            e.event("timeupdate");
        }
        let due = e.frame.as_ref().is_none_or(|f| e.position >= f.until);
        if due && (watched || e.wants_frame) {
            self.media_frame(n);
        }
        !state(&mut self.dom, n).tasks.is_empty()
    }

    /// Takes the frame of the position from the host.
    fn media_frame(&mut self, n: NodeId) {
        if !self.dom.is_html(n, "video") {
            return;
        }
        let core = &mut *self.c;
        let Some(id) = state(&mut self.dom, n).player.as_ref().map(|h| h.id) else { return };
        let foreign = core.media.players.get(&id).is_some_and(|p| p.foreign);
        let Some(frame) = core.media.host.as_mut().and_then(|h| h.frame(id)) else { return };
        let (w, h) = (frame.width, frame.height);
        // The host can give a wrong frame: the page paints only a frame with the pixels that its size needs.
        if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || frame.rgba.len() != w as usize * h as usize * 4 {
            return;
        }
        let Some(charge) = core.pictures.reserve(frame.rgba.len(), foreign) else {
            let owner = core.image_owner();
            return core.pictures.refuse(&owner);
        };
        let image = ImageId(core.pictures.new_id());
        core.pictures.put(image.0, Image { width: w, height: h, rgba: frame.rgba }, charge);
        let gone = core.media.gone.clone();
        let e = state(&mut self.dom, n);
        let first = e.frame.is_none();
        let position = e.position;
        let time = if frame.time.is_finite() { frame.time.max(0.0) } else { position };
        // A frame that ends before the position ends at once: `wake` gives it a shortest time.
        let until = if frame.until.is_nan() { f64::INFINITY } else { frame.until };
        e.frame = Some(Frame { id: image, width: w, height: h, time, until, gone });
        e.frames = e.frames.wrapping_add(1);
        if e.wants_frame {
            e.tasks.push_back(Task::Frame);
        }
        core.sweep_media();
        if first {
            core.media_changed(&self.dom, n);
        }
        core.canvas_epoch += 1;
    }

    /// Does one task of an element.
    fn media_task(&mut self, n: NodeId, task: Task) {
        match task {
            Task::Select => select(&mut self.dom, &mut self.c, n),
            Task::Event(name) => {
                // The control bar shows the state.
                if crate::input::media::has_bar(&self.dom, n) {
                    self.c.canvas_epoch += 1;
                }
                self.dispatch_event(n, DomEvent::new(name, false, false));
            }
            Task::SourceError(source) => {
                // The event of the last one comes in the state without a source, as in Chrome.
                if let Select::Next(last) = state(&mut self.dom, n).select {
                    if next_source(&self.dom, n, last).is_none() {
                        no_source(&mut self.dom, &mut self.c, n, last);
                    }
                }
                self.dispatch_event(source, DomEvent::new("error", false, true));
            }
            Task::Resolve(list) => self.settle_media(list, None),
            Task::Reject(list, name, message) => self.settle_media(list, Some((name, message))),
            Task::Fail(message) => {
                let e = state(&mut self.dom, n);
                e.error = Some((ERR_NOT_SUPPORTED, message));
                e.network = NETWORK_NO_SOURCE;
                e.show_poster = true;
                e.delays = false;
                let pending = e.take_pending();
                if !pending.is_empty() {
                    e.tasks.push_front(Task::Reject(pending, "NotSupportedError", REASON_SOURCE));
                }
                self.c.media_changed(&self.dom, n);
                self.dispatch_event(n, DomEvent::new("error", false, false));
            }
            Task::EndPause => {
                let e = state(&mut self.dom, n);
                if e.at_end() && !e.paused {
                    e.paused = true;
                    let pending = e.take_pending();
                    if !pending.is_empty() {
                        e.tasks.push_front(Task::Reject(pending, "AbortError", REASON_END));
                    }
                    let player = e.player.as_ref().map(|h| h.id);
                    self.c.media.command(player, MediaCommand::Pause);
                    self.c.canvas_epoch += 1;
                    self.dispatch_event(n, DomEvent::new("pause", false, false));
                }
            }
            Task::Cues => {
                let e = state(&mut self.dom, n);
                let (from, to) = (std::mem::replace(&mut e.cue_from, e.position), e.position);
                let next = self.task(move |vm| {
                    let out = js::hook(vm, "mediaCues", &[n.value(), Value::num(from), Value::num(to)])?;
                    Ok(out.as_num())
                });
                let next = next.flatten().unwrap_or(f64::INFINITY);
                let e = state(&mut self.dom, n);
                e.next_cue = if next > e.position { next } else { f64::INFINITY };
            }
            Task::Frame => {
                let e = state(&mut self.dom, n);
                let Some(f) = e.frame.as_ref().filter(|_| std::mem::take(&mut e.wants_frame)) else { return };
                let values = [f.width as f64, f.height as f64, f.time, e.frames as f64];
                self.task(move |vm| {
                    let mut args = vec![n.value()];
                    args.extend(values.map(Value::num));
                    js::hook(vm, "mediaFrame", &args).map(|_| ())
                });
            }
        }
    }

    /// Settles promises of `play()`.
    fn settle_media(&mut self, list: Vec<u32>, error: Option<(&'static str, &'static str)>) {
        self.task(move |vm| {
            let numbers = list.iter().map(|n| Value::num(*n as f64)).collect();
            let list = Value::obj(vm.new_array(numbers));
            let (name, message) = match error {
                Some((name, message)) => (vm.str(name), vm.str(message)),
                None => (Value::NULL, Value::NULL),
            };
            js::hook(vm, "mediaSettle", &[list, name, message]).map(|_| ())
        });
    }

    /// Forgets the elements that rest, and counts the elements that delay the `load` event. The result is the time of the
    /// next wake.
    fn count_media(&mut self) -> f64 {
        let document = self.dom.document();
        let mut active = std::mem::take(&mut self.dom.document_data_mut().media.active);
        let (mut delays, mut wake) = (0, f64::INFINITY);
        active.retain(|&n| {
            // `flush` puts an element that came to another document into the list of that one.
            if self.dom.document_of(n) != document {
                return false;
            }
            let (busy, next) = busy(&mut self.dom, &self.c, n);
            let e = state(&mut self.dom, n);
            delays += usize::from(e.delays);
            wake = wake.min(next);
            e.active = busy;
            busy
        });
        // A task can make an element active again.
        self.dom.document_data_mut().media.active.extend(active);
        self.c.media_delays = delays;
        wake
    }

    /// The time at which a media element of the current document needs `pump`.
    pub(crate) fn media_next_timer(&mut self) -> Option<f64> {
        if !self.dom.document_data().media.noted.is_empty() || self.c.media.tracks.iter().any(|t| t.1 == self.c.doc_id) {
            return Some(self.c.clock_now());
        }
        if self.dom.document_data().media.active.is_empty() {
            return None;
        }
        // The update of this call decided which videos show.
        Some(self.count_media()).filter(|t| t.is_finite())
    }
}

impl Core {
    /// True if the user can see the frame of the element: a part of it is in the last display list, in the viewport.
    fn media_is_seen(&self, dom: &Dom, n: NodeId) -> bool {
        let Some(e) = dom::media(dom, n) else { return false };
        self.visible && e.frame.as_ref().is_some_and(|f| self.pictures.shows(f.id.0))
    }
}

/// True if something can happen to the element, and the time of the next wake. The time is infinite if the page waits for
/// the network, for the host, or for a script.
fn busy(dom: &mut Dom, core: &Core, n: NodeId) -> (bool, f64) {
    let seen = core.media_is_seen(dom, n);
    let now = core.clock_now();
    let e = state(dom, n);
    if !e.tasks.is_empty() || e.noted != 0 || e.next_cue == f64::NEG_INFINITY || matches!(e.select, Select::Next(_)) {
        return (true, now);
    }
    let Some(p) = e.player.as_ref().and_then(|h| core.media.players.get(&h.id)) else { return (false, f64::INFINITY) };
    if p.load.failure.is_some() {
        return (true, now);
    }
    let mut wake = f64::INFINITY;
    let loads = p.load.request.is_some();
    if loads && !p.load.stalled && e.network == NETWORK_LOADING {
        wake = p.load.data_at + STALLED_MS;
    }
    if e.plays() {
        wake = wake.min(e.updated + UPDATE_MS);
        if e.hover_until > 0.0 {
            wake = wake.min(e.hover_until);
        }
        if e.rate > 0.0 {
            let at = |position: f64| now + (position - e.position).max(0.0) / e.rate * 1000.0;
            if seen || e.wants_frame {
                wake = wake.min(e.frame.as_ref().map_or(f64::INFINITY, |f| at(f.until)).max(now + FRAME_MS));
            }
            // A host whose position does not move must not make the page run without a rest.
            wake = wake.min(at(e.next_cue).max(now + FRAME_MS)).min(if e.duration.is_finite() { at(e.duration).max(now + FRAME_MS) } else { f64::INFINITY });
        }
    }
    (loads || e.seeking || e.host_ready < 4 || !e.paused, wake)
}
