//! Dedicated workers (HTML Standard, section 10).
//!
//! A worker is an engine of its own with a heap of its own. It runs on the thread of the page: the page runs the
//! tasks of its workers in `Page::pump`, between its own tasks. The design is in docs/browser-design.md, section 9a.
//!
//! The parts:
//!
//! - `Hub` is the part of the state that the native functions reach (`page::Core::workers`): one record for each
//!   worker, with the messages that wait in the two directions. A script of the owner and a script of the worker
//!   change only the record.
//! - `WorkerVm` is the engine of a worker and the state of its global scope. The page owns it.
//! - `Page::in_worker` makes a worker the current context: the engine of the worker takes the place of the engine
//!   of the page, and the state of the global scope takes the place of the state of the document of the frame.
//!   Thus the code of the page for tasks, timers, requests, and module files runs for a worker without a copy.
//!
//! No value of one heap goes to the other heap: a message is text and bytes (`Message`).
//!
//! A `MessagePort` that goes to another heap becomes an end of a pipe of the hub (`End`). The port object of
//! each heap knows only the number of its end, and the page carries the messages between the two ends.

use crate::budget::{Budget, Charge, DEFAULT_MESSAGE_BYTES};
use crate::csp::Policies;
use crate::dom;
use crate::host::RequestId;
use crate::js;
use crate::page::{DocOrigin, FrameCore, Page, Sandbox};
use gloria_js::{Engine, Value};
use std::collections::{HashSet, VecDeque};
use std::rc::Rc;

/// The largest number of workers of a page, if the host sets no other number (`Page::set_worker_limit`).
/// A worker has an engine of its own: its start costs time and memory (docs/browser-design.md, section 9a).
pub(crate) const DEFAULT_WORKERS: usize = 8;

/// The largest number of workers of a page that a host can set.
pub(crate) const MAX_WORKERS: usize = 64;

/// The largest number of workers around a worker: a worker of a document can make workers, and those cannot.
pub(crate) const MAX_WORKER_DEPTH: u32 = 1;

/// The largest number of messages that wait for one worker, or for the owner of one worker.
pub(crate) const MAX_QUEUE: usize = 1024;

/// The largest number of bytes of the messages that wait for one worker, or for the owner of one worker.
pub(crate) const MAX_QUEUE_BYTES: usize = 64 << 20;

/// The largest number of tasks of one worker, and of events for one owner, in one `Page::pump`.
const MAX_TASKS: usize = 64;

/// The largest number of ends of pipes of a page: two for each message port that went to another heap.
pub(crate) const MAX_ENDS: usize = 1024;

/// A message between a worker and its owner, or between the two ends of a pipe: the records of the structured
/// clone as JSON text, the bytes of the ArrayBuffer objects of the message, and the ends of the message ports
/// that go with the message.
pub(crate) struct Message {
    pub text: String,
    pub buffers: Vec<Vec<u8>>,
    pub ports: Vec<u32>,
    /// The numbers of the `OffscreenCanvas` objects that go with the message (`Hub::surfaces`).
    pub surfaces: Vec<u32>,
}

/// The largest number of `OffscreenCanvas` objects of a page that are in messages between two heaps.
pub(crate) const MAX_SURFACES: usize = 1024;

/// An `OffscreenCanvas` in a message between two heaps: its size, and its connection to a placeholder.
pub(crate) struct Transit {
    pub width: u32,
    pub height: u32,
    pub link: Option<Rc<crate::canvas::bitmap::Surface>>,
    /// The global scope whose object left, and that did not put the canvas into a message yet.
    sender: Option<u64>,
    /// The global scope that gets, in the current task, the message with this canvas.
    claim: Option<u64>,
}

/// The things of a message that only its receiver can take: the ends of its ports and its canvases.
#[derive(Clone, Default)]
pub(crate) struct Claims {
    ports: Vec<u32>,
    surfaces: Vec<u32>,
}

/// The global scope that has the port object of an end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Home {
    /// The identity of the document, or of the global scope of the worker.
    pub doc: u64,
    pub frame: u32,
    /// The id of the worker. 0: a document.
    pub worker: u32,
}

/// One end of a pipe. The ends `2n` and `2n + 1` are one pipe: a message that a script posts at one end waits in
/// the queue of the other end.
#[derive(Default)]
pub(crate) struct End {
    /// `None`: the port is in a message that waits, or the end is closed.
    pub home: Option<Home>,
    pub queue: Queue<Message>,
    pub closed: bool,
    /// The other end closed. The page tells the port of this end after its last message, and then the pipe goes away.
    pub peer_gone: bool,
    /// The global scope whose port object left this end, and that did not put the end into a message yet: only
    /// that global scope can send the end.
    pub sender: Option<u64>,
    /// The global scope that gets, in the current task, the message with this end: only that global scope can
    /// make the port object of the end.
    pub claim: Option<u64>,
    /// A foreign global scope made the pipe (see `Rec::foreign`).
    pub foreign: bool,
}

impl Message {
    pub(crate) fn claims(&self) -> Claims {
        Claims { ports: self.ports.clone(), surfaces: self.surfaces.clone() }
    }

    fn bytes(&self) -> usize {
        self.text.len() + self.buffers.iter().map(Vec::len).sum::<usize>()
    }
}

/// A thing that the `Worker` object of the owner gets.
pub(crate) enum Out {
    Message(Message),
    /// An error that no script of the worker handled. A line of 0 says that the position is not known.
    Error { message: String, file: String, line: u32, column: u32 },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Life {
    /// The owner loads the script.
    Loading,
    /// The owner has the script. The page makes the engine in the next `pump`.
    Ready,
    Running,
    /// The worker called `close()`: it runs no more tasks. The owner gets the messages that wait.
    Closing,
    /// The owner called `terminate()`, the owner went away, or the script did not load.
    Dead,
}

/// The messages that wait for one receiver. Each message has a part of the budget of the page for the messages
/// (`Hub::memory`): the part goes back when the message leaves the queue.
pub(crate) struct Queue<T> {
    items: VecDeque<(T, usize, Charge)>,
    bytes: usize,
}

impl<T> Default for Queue<T> {
    fn default() -> Queue<T> {
        Queue { items: VecDeque::new(), bytes: 0 }
    }
}

impl<T> Queue<T> {
    /// Adds a message. `foreign` is true if a foreign global scope sends it. The message comes back if the
    /// queue is full, or if the page has no memory for the message.
    fn push(&mut self, item: T, bytes: usize, memory: &Rc<Budget>, foreign: bool) -> Result<(), T> {
        if self.items.len() >= MAX_QUEUE || self.bytes + bytes > MAX_QUEUE_BYTES {
            return Err(item);
        }
        let Some(charge) = Charge::take(memory, bytes, foreign) else { return Err(item) };
        self.bytes += bytes;
        self.items.push_back((item, bytes, charge));
        Ok(())
    }

    fn pop(&mut self) -> Option<T> {
        let (item, bytes, _) = self.items.pop_front()?;
        self.bytes -= bytes;
        Some(item)
    }

    /// Removes all messages and returns them.
    fn take(&mut self) -> Vec<T> {
        self.bytes = 0;
        self.items.drain(..).map(|(item, ..)| item).collect()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// One worker, as the native functions see it.
pub(crate) struct Rec {
    pub id: u32,
    /// The identity of the document, or of the global scope of the worker, that made the worker.
    pub owner_doc: u64,
    /// The frame of the document at the start of the chain of owners.
    pub owner_frame: u32,
    /// The worker that made this worker. `None`: a document made it.
    pub parent: Option<u32>,
    /// The number of workers around this worker.
    pub depth: u32,
    /// The identity of the global scope of the worker (`page::Core::doc_id` while the worker runs).
    pub doc_id: u64,
    pub life: Life,
    pub module: bool,
    pub name: String,
    /// The bytes of `name` in the budget of the messages: the name is text of a script that Rust holds.
    name_charge: Option<Charge>,
    /// The facts of the owner at the time of the constructor: the worker gets its origin from them.
    pub owner_origin: DocOrigin,
    pub owner_origin_url: String,
    pub owner_origin_has_source: bool,
    pub third_party: bool,
    pub sandbox: Sandbox,
    /// The policies of the owner. A worker without a response (`data:`, `blob:`) has a copy of them.
    pub csp: Rc<Policies>,
    /// The policies of the headers of the script, when its response came.
    pub header_csp: Option<Policies>,
    /// True if the owner is a secure context: then the worker is one, with each URL (HTML, "secure contexts").
    pub secure: bool,
    /// True if the worker is foreign: the document at the start of its chain of owners is a document of a frame
    /// whose origin is not the origin of the document of the page (`frames::foreign_document`). The foreign
    /// global scopes together get at most one half of the workers and of the pipes of the page, so a frame of
    /// another origin cannot take them all from the page.
    pub foreign: bool,
    /// The text of the script and its URL after redirects, while `life` is `Ready`.
    pub script: Option<(String, String)>,
    /// The messages for the worker.
    pub inbox: Queue<Message>,
    /// The messages and the errors for the `Worker` object of the owner.
    pub outbox: Queue<Out>,
    /// True while the owner holds the `Worker` object for the page (see `Page::hold_workers`).
    pub held: bool,
    /// True after the script of the worker ran. For a module worker, that is after the module and its imports
    /// ran: the files of the imports come from the network. The messages wait until then.
    pub evaluated: bool,
}

/// The workers of a page, as the native functions see them.
pub(crate) struct Hub {
    pub recs: Vec<Rec>,
    next_id: u32,
    /// The largest number of workers of the page.
    pub limit: usize,
    /// The number of workers that the page started, and the size of the heap of the last one after its script.
    pub started: usize,
    pub last_start_heap: usize,
    /// The ends of the pipes, by their numbers.
    pub ends: std::collections::BTreeMap<u32, End>,
    next_pipe: u32,
    /// The budget of the page for the messages that wait: the queues of the workers, of their owners, and of
    /// the ends, and the messages for the windows of other origins (`page::CrossMessage`).
    pub memory: Rc<Budget>,
    /// The `OffscreenCanvas` objects that are in messages between two heaps, by their numbers.
    pub surfaces: std::collections::BTreeMap<u32, Transit>,
    next_surface: u32,
}

impl Default for Hub {
    fn default() -> Hub {
        Hub {
            recs: Vec::new(),
            next_id: 1,
            limit: DEFAULT_WORKERS,
            started: 0,
            last_start_heap: 0,
            ends: Default::default(),
            next_pipe: 1,
            memory: Rc::new(Budget::new(DEFAULT_MESSAGE_BYTES, usize::MAX)),
            surfaces: Default::default(),
            next_surface: 1,
        }
    }
}

/// The facts of the context that calls the constructor.
pub(crate) struct Creator {
    pub doc: u64,
    pub frame: u32,
    /// The id of the worker, if a worker calls.
    pub worker: u32,
    pub origin: DocOrigin,
    pub origin_url: String,
    pub origin_has_source: bool,
    pub third_party: bool,
    pub sandbox: Sandbox,
    pub csp: Rc<Policies>,
    pub secure: bool,
    pub foreign: bool,
}

impl Hub {
    pub(crate) fn rec(&mut self, id: u32) -> Option<&mut Rec> {
        self.recs.iter_mut().find(|r| r.id == id && r.life != Life::Dead)
    }

    /// The record of a worker of this owner. A script of another document does not reach the worker.
    pub(crate) fn owned(&mut self, id: u32, owner_doc: u64) -> Option<&mut Rec> {
        self.rec(id).filter(|r| r.owner_doc == owner_doc)
    }

    fn live(&self) -> usize {
        self.recs.iter().filter(|r| r.life != Life::Dead).count()
    }

    /// `new Worker(url)`: makes the record. The error is the reason for which the page makes no worker.
    pub(crate) fn create(&mut self, by: Creator, doc_id: u64, module: bool, name: String) -> Result<u32, String> {
        let (depth, secure) = match by.worker {
            0 => (0, by.secure),
            id => self.rec(id).map_or((0, false), |r| (r.depth + 1, r.secure)),
        };
        if depth > MAX_WORKER_DEPTH {
            return Err("A worker of a worker cannot make a worker.".to_string());
        }
        if self.live() >= self.limit {
            return Err(format!("The page has {} workers. It makes no more.", self.limit));
        }
        if by.foreign && self.recs.iter().filter(|r| r.life != Life::Dead && r.foreign).count() >= self.limit / 2 {
            return Err(format!("The documents of other origins have {} workers. The page gives them no more.", self.limit / 2));
        }
        let Some(name_charge) = Charge::take(&self.memory, name.len(), by.foreign) else {
            return Err("The page has no memory for the name of the worker.".to_string());
        };
        let id = self.next_id;
        self.next_id += 1;
        self.recs.push(Rec {
            id,
            owner_doc: by.doc,
            owner_frame: by.frame,
            parent: (by.worker != 0).then_some(by.worker),
            depth,
            doc_id,
            life: Life::Loading,
            module,
            name,
            name_charge: Some(name_charge),
            owner_origin: by.origin,
            owner_origin_url: by.origin_url,
            owner_origin_has_source: by.origin_has_source,
            third_party: by.third_party,
            sandbox: by.sandbox,
            csp: by.csp,
            header_csp: None,
            secure,
            foreign: by.foreign,
            script: None,
            inbox: Queue::default(),
            outbox: Queue::default(),
            held: true,
            evaluated: false,
        });
        Ok(id)
    }

    /// The owner has the script of the worker.
    pub(crate) fn start(&mut self, id: u32, owner_doc: u64, source: String, url: String) {
        if let Some(r) = self.owned(id, owner_doc).filter(|r| r.life == Life::Loading) {
            r.script = Some((source, url));
            r.life = Life::Ready;
        }
    }

    /// `worker.terminate()`, and the end of a worker whose script did not load.
    pub(crate) fn terminate(&mut self, id: u32, owner_doc: u64) {
        if self.owned(id, owner_doc).is_some() {
            self.kill(id);
        }
    }

    /// `worker.postMessage()`. Returns false if the queue of the worker is full, or if the page has no memory
    /// for the message. A worker that ended takes each message and does nothing with it.
    pub(crate) fn post(&mut self, id: u32, owner_doc: u64, message: Message) -> bool {
        let message = self.accept(owner_doc, message);
        let bytes = message.bytes();
        let memory = self.memory.clone();
        // A worker and its owner are foreign together.
        let result = match self.owned(id, owner_doc).filter(|r| r.life != Life::Closing) {
            Some(r) => r.inbox.push(message, bytes, &memory, r.foreign),
            None => {
                self.discard(vec![message]);
                return true;
            }
        };
        match result {
            Ok(()) => true,
            Err(message) => {
                self.discard(vec![message]);
                false
            }
        }
    }

    /// `postMessage()` of the global scope of a worker, and the report of an error. Returns false if the queue
    /// of the owner is full, or if the page has no memory for the message.
    pub(crate) fn send(&mut self, id: u32, out: Out) -> bool {
        let out = match (out, self.rec(id).map(|r| r.doc_id)) {
            (Out::Message(message), Some(doc)) => Out::Message(self.accept(doc, message)),
            (Out::Message(mut message), None) => {
                message.ports.clear();
                message.surfaces.clear();
                Out::Message(message)
            }
            (out, _) => out,
        };
        let bytes = match &out {
            Out::Message(m) => m.bytes(),
            Out::Error { message, file, .. } => message.len() + file.len(),
        };
        let memory = self.memory.clone();
        let (out, full) = match self.rec(id) {
            Some(r) => match r.outbox.push(out, bytes, &memory, r.foreign) {
                Ok(()) => return true,
                Err(out) => (out, true),
            },
            None => (out, false),
        };
        if let Out::Message(message) = out {
            self.discard(vec![message]);
        }
        !full
    }

    /// `close()` of the global scope of a worker.
    pub(crate) fn close(&mut self, id: u32) {
        let Some(r) = self.rec(id) else { return };
        r.life = Life::Closing;
        let dropped = r.inbox.take();
        self.discard(dropped);
    }

    /// Ends a worker: its messages go away, and the ends of its ports close.
    pub(crate) fn kill(&mut self, id: u32) {
        let Some(r) = self.recs.iter_mut().find(|r| r.id == id) else { return };
        r.life = Life::Dead;
        r.script = None;
        // The record stays until the next `pump`. It does not keep the text of the script.
        r.name = String::new();
        r.name_charge = None;
        let mut dropped = r.inbox.take();
        dropped.extend(r.outbox.take().into_iter().filter_map(|out| match out {
            Out::Message(m) => Some(m),
            Out::Error { .. } => None,
        }));
        self.discard(dropped);
        let ends: Vec<u32> = self.ends.iter().filter(|(_, e)| e.home.is_some_and(|h| h.worker == id)).map(|(n, _)| *n).collect();
        for end in ends {
            self.close_end(end);
        }
    }

    /// Closes the ends of the ports of messages that no script gets.
    fn discard(&mut self, messages: Vec<Message>) {
        let mut ends = Vec::new();
        let drop_message = |hub: &mut Hub, m: Message, ends: &mut Vec<u32>| {
            for id in m.surfaces {
                hub.surfaces.remove(&id);
            }
            ends.extend(m.ports);
        };
        for m in messages {
            drop_message(self, m, &mut ends);
        }
        while let Some(end) = ends.pop() {
            for m in self.take_end(end) {
                drop_message(self, m, &mut ends);
            }
        }
    }

    /// An `OffscreenCanvas` of the global scope `doc` goes into a message for another heap. The result is its
    /// number, or 0 if the page has too many canvases in messages.
    pub(crate) fn surface_leave(&mut self, doc: u64, width: u32, height: u32, link: Option<Rc<crate::canvas::bitmap::Surface>>) -> u32 {
        if self.surfaces.len() >= MAX_SURFACES || self.next_surface == u32::MAX {
            return 0;
        }
        let id = self.next_surface;
        self.next_surface += 1;
        self.surfaces.insert(id, Transit { width, height, link, sender: Some(doc), claim: None });
        id
    }

    /// An `OffscreenCanvas` came out of a message into the global scope `doc`. `None`: the current task of that
    /// global scope did not get a message with this canvas.
    pub(crate) fn surface_arrive(&mut self, id: u32, doc: u64) -> Option<Transit> {
        if self.surfaces.get(&id).is_some_and(|t| t.claim == Some(doc)) {
            return self.surfaces.remove(&id);
        }
        None
    }

    /// Removes the canvases that no script can get: a canvas that left its global scope and went into no
    /// message, or whose message is not in a queue. `suspended` has the global scopes whose task is suspended.
    pub(crate) fn sweep_surfaces(&mut self, suspended: &[u64]) {
        if self.surfaces.is_empty() {
            return;
        }
        let mut reached: HashSet<u32> = HashSet::new();
        for r in self.recs.iter().filter(|r| r.life != Life::Dead) {
            reached.extend(r.inbox.items.iter().flat_map(|(m, ..)| m.surfaces.iter().copied()));
            reached.extend(r.outbox.items.iter().flat_map(|(out, ..)| match out {
                Out::Message(m) => m.surfaces.clone(),
                Out::Error { .. } => Vec::new(),
            }));
        }
        for e in self.ends.values() {
            reached.extend(e.queue.items.iter().flat_map(|(m, ..)| m.surfaces.iter().copied()));
        }
        self.surfaces.retain(|id, t| reached.contains(id) || t.sender.is_some_and(|doc| suspended.contains(&doc)));
    }

    /// Closes an end and returns the messages that waited for it. A pipe with two closed ends goes away.
    fn take_end(&mut self, end: u32) -> Vec<Message> {
        let Some(e) = self.ends.get_mut(&end) else { return Vec::new() };
        e.closed = true;
        e.home = None;
        let dropped = e.queue.take();
        match self.ends.get_mut(&(end ^ 1)).filter(|other| !other.closed) {
            Some(other) => other.peer_gone = true,
            None => {
                self.ends.remove(&end);
                self.ends.remove(&(end ^ 1));
            }
        }
        dropped
    }

    pub(crate) fn close_end(&mut self, end: u32) {
        let dropped = self.take_end(end);
        self.discard(dropped);
    }

    /// Takes the ends of a message that the global scope `doc` sends. The list of the ends comes from the
    /// bindings, and a script can change what the bindings give (it can replace `Array.prototype.map`): the
    /// page keeps only the ends whose port object left the caller for this message. Thus a script cannot send, or
    /// close, the end of another global scope.
    fn accept(&mut self, doc: u64, mut message: Message) -> Message {
        let mut ports = Vec::new();
        for end in std::mem::take(&mut message.ports) {
            if ports.contains(&end) {
                continue;
            }
            if let Some(e) = self.ends.get_mut(&end).filter(|e| e.home.is_none() && !e.closed && e.sender == Some(doc)) {
                e.sender = None;
                ports.push(end);
            }
        }
        message.ports = ports;
        // The same for the canvases: only the ones that left the caller for this message.
        let mut surfaces = Vec::new();
        for id in std::mem::take(&mut message.surfaces) {
            if surfaces.contains(&id) {
                continue;
            }
            if let Some(t) = self.surfaces.get_mut(&id).filter(|t| t.sender == Some(doc)) {
                t.sender = None;
                surfaces.push(id);
            }
        }
        message.surfaces = surfaces;
        message
    }

    /// The global scope `doc` gets a message with these ends in the task that comes: it can make their port objects.
    pub(crate) fn claim(&mut self, claims: &Claims, doc: u64) {
        for end in &claims.ports {
            if let Some(e) = self.ends.get_mut(end).filter(|e| e.home.is_none() && !e.closed && e.sender.is_none()) {
                e.claim = Some(doc);
            }
        }
        for id in &claims.surfaces {
            if let Some(t) = self.surfaces.get_mut(id).filter(|t| t.sender.is_none()) {
                t.claim = Some(doc);
            }
        }
    }

    /// The task of a message ended. An end of the message that got no port object closes: no script has it.
    pub(crate) fn unclaimed(&mut self, claims: &Claims) {
        for end in &claims.ports {
            if self.ends.get(end).is_some_and(|e| e.claim.is_some()) {
                self.close_end(*end);
            }
        }
        // A canvas of the message that got no object goes away: its placeholder keeps its last frame.
        for id in &claims.surfaces {
            self.surfaces.remove(id);
        }
    }

    /// Closes the ends that no script can get. Such an end has no port object, and it is in no message that
    /// goes to a global scope: its port object left a global scope and went into no message, or the message
    /// with the end waits at an end that is lost also (a port that a script sent through its own channel).
    /// `suspended` has the global scopes whose task is suspended: such a task can be between the call that took
    /// a port object from its end and the call that sends the message, so its ends stay.
    pub(crate) fn sweep_ends(&mut self, suspended: &[u64]) {
        if !self.ends.values().any(|e| e.home.is_none() && !e.closed) {
            return;
        }
        let mut work: Vec<u32> = self.ends.iter().filter(|(_, e)| e.home.is_some() || e.sender.is_some_and(|doc| suspended.contains(&doc))).map(|(n, _)| *n).collect();
        for r in self.recs.iter().filter(|r| r.life != Life::Dead) {
            work.extend(r.inbox.items.iter().flat_map(|(m, ..)| m.ports.iter().copied()));
            work.extend(r.outbox.items.iter().flat_map(|(out, ..)| match out {
                Out::Message(m) => m.ports.clone(),
                Out::Error { .. } => Vec::new(),
            }));
        }
        let mut reached = HashSet::new();
        while let Some(end) = work.pop() {
            if !reached.insert(end) {
                continue;
            }
            if let Some(e) = self.ends.get(&end) {
                work.extend(e.queue.items.iter().flat_map(|(m, ..)| m.ports.iter().copied()));
            }
        }
        let lost: Vec<u32> = self.ends.iter().filter(|(n, e)| e.home.is_none() && !e.closed && !reached.contains(n)).map(|(n, _)| *n).collect();
        for end in lost {
            self.close_end(end);
        }
    }

    /// True if the end exists and its port object is in the global scope `doc`.
    fn at_home(&self, end: u32, doc: u64) -> bool {
        self.ends.get(&end).is_some_and(|e| e.home.is_some_and(|h| h.doc == doc))
    }

    /// True if the caller can make `count` pipes now (see `pipe`).
    pub(crate) fn pipe_room(&self, count: usize, foreign: bool) -> bool {
        let ends = count.saturating_mul(2);
        if foreign && self.ends.values().filter(|e| e.foreign).count().saturating_add(ends) > MAX_ENDS / 2 {
            return false;
        }
        self.ends.len().saturating_add(ends) <= MAX_ENDS && (self.next_pipe as usize).saturating_add(count) <= (u32::MAX / 2) as usize
    }

    /// Makes a pipe. The result is the number of the end that the caller has; the other end is the next number,
    /// and it has no home yet. The result is 0 if the page has too many ends, or if the caller is foreign and the
    /// foreign global scopes have one half of the ends.
    pub(crate) fn pipe(&mut self, home: Home, foreign: bool) -> u32 {
        // The numbers of the ends do not come again: the page makes no pipe when it has no number left.
        if !self.pipe_room(1, foreign) {
            return 0;
        }
        let end = self.next_pipe * 2;
        self.next_pipe += 1;
        self.ends.insert(end, End { home: Some(home), foreign, ..Default::default() });
        self.ends.insert(end + 1, End { sender: Some(home.doc), foreign, ..Default::default() });
        end
    }

    /// A port came out of a message: the caller has its port object now.
    pub(crate) fn home_end(&mut self, end: u32, home: Home) {
        if let Some(e) = self.ends.get_mut(&end).filter(|e| e.home.is_none() && !e.closed && e.claim == Some(home.doc)) {
            e.home = Some(home);
            e.claim = None;
        }
    }

    /// A port goes into a message. `waiting` has the messages that the port got and did not dispatch: they come
    /// before the messages that wait in the hub. `fits` is false if the caller did not copy all of them, because
    /// they are larger than one queue. Returns false if the queue of the end or the budget of the page
    /// has no room for them: the end closes with its messages, and the caller throws.
    pub(crate) fn leave_end(&mut self, end: u32, doc: u64, waiting: Vec<Message>, fits: bool) -> bool {
        let waiting: Vec<Message> = waiting.into_iter().map(|m| self.accept(doc, m)).collect();
        // The end is the end of a port object of the caller, or the new end of a pipe that the caller made.
        let ours = self.at_home(end, doc) || self.ends.get(&end).is_some_and(|e| e.home.is_none() && !e.closed && e.sender == Some(doc) && e.queue.is_empty());
        let memory = self.memory.clone();
        let Some(e) = self.ends.get_mut(&end).filter(|_| ours) else {
            self.discard(waiting);
            return true;
        };
        e.home = None;
        e.sender = Some(doc);
        if !fits {
            self.discard(waiting);
            self.close_end(end);
            return false;
        }
        let later = e.queue.take();
        let foreign = e.foreign;
        let mut refused = Vec::new();
        for message in waiting.into_iter().chain(later) {
            let bytes = message.bytes();
            // The budget of the page counts the messages again with a check: the port can be in a message that
            // never goes (`serialize` throws, or the queue of the receiver is full), and then the end waits for
            // `sweep_ends` with its messages.
            if let Err(message) = e.queue.push(message, bytes, &memory, foreign) {
                refused.push(message);
            }
        }
        if refused.is_empty() {
            return true;
        }
        self.discard(refused);
        self.close_end(end);
        false
    }

    /// `postMessage` of a port whose other port is in another heap. Returns false if the queue is full, or if
    /// the page has no memory for the message.
    pub(crate) fn post_end(&mut self, from: u32, doc: u64, message: Message) -> bool {
        let message = self.accept(doc, message);
        let bytes = message.bytes();
        if !self.at_home(from, doc) {
            self.discard(vec![message]);
            return true;
        }
        let memory = self.memory.clone();
        // The two ends of a pipe are foreign together.
        let result = match self.ends.get_mut(&(from ^ 1)).filter(|e| !e.closed) {
            Some(e) => e.queue.push(message, bytes, &memory, e.foreign),
            None => {
                self.discard(vec![message]);
                return true;
            }
        };
        match result {
            Ok(()) => true,
            Err(message) => {
                self.discard(vec![message]);
                false
            }
        }
    }
}

/// The engine of a worker and the state of its global scope.
pub(crate) struct WorkerVm {
    pub id: u32,
    /// `None` while the worker is the current context: the engine is in `Page::dom` then.
    engine: Option<Box<Engine>>,
    /// The part of the state of the page that belongs to the global scope. While the worker is the current
    /// context, the value has the state of the document of the top frame.
    pub core: Box<FrameCore>,
    /// The number of collections of the engine at the last search for `Worker` objects that the GC freed.
    gc_seen: usize,
    /// The task that runs in slices, and the network events that wait for its end (`crate::worker_task`).
    pub(crate) long: crate::worker_task::Long,
}

/// Numbers about the workers of a page, for tests and for measurements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkerStats {
    /// The workers that exist: they load, they run, or their last messages wait for the owner.
    pub live: usize,
    /// The workers that have an engine now.
    pub engines: usize,
    /// The number of engines that the page made for workers since its start.
    pub started: usize,
    /// The number of heap items of the engine of the last worker, after its script ran.
    pub last_start_heap: usize,
    /// The number of heap items of the engine of the page.
    pub page_heap: usize,
    /// The ends of the pipes for message ports that went to another heap. A pipe has two ends.
    pub port_ends: usize,
}

impl WorkerVm {
    pub(crate) fn set_step_limit(&mut self, steps: u64) {
        if let Some(engine) = &mut self.engine {
            engine.set_step_limit(steps);
        }
    }
    pub(crate) fn set_heap_limit(&mut self, bytes: usize) {
        if let Some(engine) = &mut self.engine {
            engine.set_heap_limit(bytes);
        }
    }
    /// The bytes that the heap of the worker holds now, and the largest value of that number.
    pub(crate) fn heap_memory(&mut self) -> (usize, usize) {
        self.engine.as_mut().map_or((0, 0), |e| (e.heap_bytes(), e.heap_bytes_peak()))
    }
}

impl Page {
    /// Sets the largest number of workers of the page. The default is 8, and the largest number is 64.
    /// A worker above the limit does not start: its `Worker` object gets an `error` event, and the console log
    /// gets a line. With 0, the page starts no worker.
    pub fn set_worker_limit(&mut self, workers: usize) {
        self.c.workers.limit = workers.min(MAX_WORKERS);
    }

    pub fn worker_stats(&mut self) -> WorkerStats {
        let hub = &self.c.workers;
        WorkerStats { live: hub.recs.iter().filter(|r| r.life != Life::Dead).count(), engines: self.workers.len(), started: hub.started, last_start_heap: hub.last_start_heap, port_ends: hub.ends.len(), page_heap: self.dom.engine().heap_size() }
    }

    /// Runs a function with a worker as the current context: `self.dom` is the engine of the worker, and `self.c`
    /// has the state of its global scope. Only `task`, `run_timers`, `net_event`, and `flush_requests` are for
    /// this context: the other functions of the page are for a document.
    pub(crate) fn in_worker<T>(&mut self, id: u32, f: impl FnOnce(&mut Page) -> T) -> Option<T> {
        debug_assert!(self.frame == 0 && self.frame_stack.is_empty() && self.worker.is_none(), "the page goes into a worker from its top frame");
        let at = self.workers.iter().position(|w| w.id == id)?;
        let page_realm = self.c.realm;
        {
            let w = &mut self.workers[at];
            self.c.swap_frame(&mut w.core);
            std::mem::swap(self.dom.slot(), &mut w.engine);
        }
        self.c.realm = self.dom.current_realm();
        self.worker = Some(id);
        let out = f(self);
        self.worker = None;
        self.c.realm = page_realm;
        // The list can change in the call: the worker can make a worker. No call removes an item.
        let w = &mut self.workers[at];
        std::mem::swap(self.dom.slot(), &mut w.engine);
        self.c.swap_frame(&mut w.core);
        Some(out)
    }

    /// The worker that sent a request.
    pub(crate) fn worker_of_request(&self, id: RequestId) -> Option<u32> {
        self.workers.iter().find(|w| w.core.loads.contains_key(&id) || w.core.fetches.contains_key(&id)).map(|w| w.id)
    }

    /// True if a request of a worker is not complete.
    pub(crate) fn workers_loading(&self) -> bool {
        self.workers.iter().any(|w| !w.core.loads.is_empty() || js::net::fetching(&w.core.fetches))
    }

    /// The time of the next task of a worker: now if a message or a script waits, or the time of a timer.
    pub(crate) fn workers_next_timer(&self) -> Option<f64> {
        let hub = &self.c.workers;
        // A task that runs in slices continues in the next `pump`, and the events of requests wait for their turn.
        if self.workers.iter().any(|w| w.long.has_work() || (w.core.fonts_watched && w.core.fonts_changed) || w.core.timings.due()) {
            return Some(self.c.clock_now());
        }
        if hub.recs.iter().any(|r| r.life == Life::Ready || r.life == Life::Dead || !r.outbox.is_empty() || (r.life == Life::Running && r.evaluated && !r.inbox.is_empty()))
            || hub.ends.values().any(|e| e.home.is_some() && (!e.queue.is_empty() || e.peer_gone))
        {
            return Some(self.c.clock_now());
        }
        self.workers.iter().flat_map(|w| w.core.timers.values().map(|t| t.due)).reduce(f64::min)
    }

    /// Ends all workers: the document of the page goes away.
    pub(crate) fn drop_workers(&mut self) {
        for r in &mut self.c.workers.recs {
            r.life = Life::Dead;
        }
        self.c.workers.ends.clear();
        self.c.workers.surfaces.clear();
        self.remove_dead_workers();
    }

    /// The work of `pump` for the workers: the page ends the workers whose owner went away, starts the workers
    /// whose script came, runs the timers and the messages of each worker, and gives each owner its events.
    pub(crate) fn run_workers(&mut self) {
        if self.c.workers.recs.is_empty() && self.c.workers.ends.is_empty() && self.c.workers.surfaces.is_empty() {
            return;
        }
        self.end_orphan_workers();
        self.remove_dead_workers();
        let ready: Vec<u32> = self.c.workers.recs.iter().filter(|r| r.life == Life::Ready).map(|r| r.id).collect();
        for id in ready {
            self.start_worker(id);
        }
        let running: Vec<u32> = self.workers.iter().map(|w| w.id).collect();
        for id in running {
            self.run_worker(id);
        }
        self.give_worker_events();
        self.give_port_messages();
        let suspended: Vec<u64> = self.long_workers().into_iter().filter_map(|id| self.c.workers.rec(id).map(|r| r.doc_id)).collect();
        self.c.workers.sweep_ends(&suspended);
        self.c.workers.sweep_surfaces(&suspended);
        self.hold_workers();
        self.remove_dead_workers();
    }

    /// Ends each worker whose owner is not there any more: the document of a frame that went away or that shows
    /// another document, and a worker that ended.
    fn end_orphan_workers(&mut self) {
        let mut documents = HashSet::new();
        for frame in self.frame_ids() {
            if let Some(Some(doc)) = self.in_frame(frame, |page| (!page.c.dead).then_some(page.c.doc_id)) {
                documents.insert(doc);
            }
        }
        // An owner comes before its workers in the list.
        let hub = &mut self.c.workers;
        for i in 0..hub.recs.len() {
            let recs = &hub.recs;
            if recs[i].life == Life::Dead {
                continue;
            }
            let alive = match recs[i].parent {
                None => documents.contains(&recs[i].owner_doc),
                Some(parent) => recs[..i].iter().any(|p| p.id == parent && p.life == Life::Running),
            };
            if !alive {
                let id = recs[i].id;
                hub.kill(id);
            }
        }
        // The ports of a document that went away.
        let gone: Vec<u32> = hub.ends.iter().filter(|(_, e)| e.home.is_some_and(|h| h.worker == 0 && !documents.contains(&h.doc))).map(|(n, _)| *n).collect();
        for end in gone {
            hub.close_end(end);
        }
    }

    /// Removes the workers that ended: the engine goes away, and the requests stop. A worker that called
    /// `close()` keeps its record until the owner has its last messages.
    fn remove_dead_workers(&mut self) {
        // A worker that called `close()` in a task that runs in slices keeps its engine to the end of the task.
        let long = self.long_workers();
        let hub = &mut self.c.workers;
        let closed: Vec<u32> = hub.recs.iter().filter(|r| r.life == Life::Closing && r.outbox.is_empty() && !long.contains(&r.id)).map(|r| r.id).collect();
        for id in closed {
            hub.kill(id);
        }
        let gone: Vec<u32> = hub.recs.iter().filter(|r| r.life != Life::Running && !(r.life == Life::Closing && long.contains(&r.id))).map(|r| r.id).collect();
        hub.recs.retain(|r| r.life != Life::Dead);
        let mut i = 0;
        let mut swept = false;
        while i < self.workers.len() {
            if gone.contains(&self.workers[i].id) {
                let w = self.workers.remove(i);
                self.c.release(*w.core);
                swept = true;
            } else {
                i += 1;
            }
        }
        if swept {
            // The host removes the web fonts of the font sets of the workers that went away.
            let faces = self.c.fonts.loaded().clone();
            self.c.hosts.text.get_mut().set_faces(&faces);
        }
    }

    /// Makes the engine of a worker and runs its script as the first task.
    fn start_worker(&mut self, id: u32) {
        let Some(r) = self.c.workers.rec(id) else { return };
        let Some((source, url)) = r.script.take() else { return };
        r.life = Life::Running;
        let (module, doc_id, frame_id, third_party, sandbox) = (r.module, r.doc_id, r.owner_frame, r.third_party, r.sandbox);
        // The origin (HTML Standard, "set up a worker environment settings object"): the origin of the owner.
        // A script of a `data:` URL has an opaque origin of its own.
        let data = url.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:"));
        let own_url = !data && !r.owner_origin_has_source && !url.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("blob:"));
        let (origin, origin_source) = if data {
            (DocOrigin::Opaque(doc_id), Some("about:blank".to_string()))
        } else if own_url {
            (r.owner_origin.clone(), None)
        } else {
            (r.owner_origin.clone(), Some(r.owner_origin_url.clone()))
        };
        // HTML Standard, "run a worker": the policies of the response, or the policies of the owner if the script
        // came without a response. The directive `sandbox` has no effect for a worker.
        let inherited = if crate::policy::is_local(&url) { None } else { r.header_csp.take() };
        let mut csp = inherited.unwrap_or_else(|| r.csp.inherit());
        csp.inherit_flags(&r.csp);
        csp.set_own(&origin, origin_source.as_deref().unwrap_or(&url));
        let secure = self.c.workers.rec(id).is_some_and(|r| r.secure);
        let mut engine = crate::page::new_worker_engine(&mut self.c, &mut self.engine_setup, self.step_budget, self.worker_heap_limit, secure);
        engine.set_script_origin(&url, 0, 0);
        let trampoline = js::js(engine.vm()).trampoline;
        let core = FrameCore {
            frame_id,
            doc_id,
            worker_id: id,
            origin,
            origin_source,
            third_party,
            sandbox,
            csp: Rc::new(csp),
            trampoline,
            url: url.clone(),
            base_url: url.clone(),
            time_origin: self.c.time.now_ms(),
            ..Default::default()
        };
        self.workers.push(WorkerVm { id, engine: Some(engine), core: Box::new(core), gc_seen: 0, long: Default::default() });
        self.c.workers.started += 1;
        if !module {
            // The script is the first task of the worker. It runs in slices (`run_worker`), and the heap is measured
            // at its end (`Page::long_ended`).
            if let Some(w) = self.workers.last_mut() {
                w.long.set_script(source, url);
            }
            return;
        }
        // The evaluation of a module cannot suspend: the task runs whole.
        let heap = self.in_worker(id, move |page| {
            page.task(move |vm| {
                match vm.start_module(&source, &url, 0, 0) {
                    Ok(start) => {
                        let on_fulfilled = vm.make_native_closure("", 1, module_ran, Vec::new());
                        let on_rejected = vm.make_native_closure("", 1, module_failed, Vec::new());
                        vm.promise_then(start.promise, on_fulfilled, on_rejected);
                    }
                    Err(e) => {
                        evaluated(vm);
                        js::events::report(vm, e)?;
                    }
                }
                Ok(())
            });
            page.dom.engine().heap_size()
        });
        self.c.workers.last_start_heap = heap.unwrap_or(0);
    }

    /// Runs the tasks of a worker that are due: the task that is suspended, the script, the events of its
    /// requests, its timers, then its messages. These tasks run in slices (`crate::worker_task`). The tasks of
    /// one call use at most one slice together, so that the page gets its turn. While a task is suspended, the
    /// worker runs no other task.
    fn run_worker(&mut self, id: u32) {
        let mut left = self.worker_slice_steps();
        self.in_worker(id, |page| {
            if !page.continue_long_task(id, &mut left) || !page.script_task(id, &mut left) || !page.worker_net_tasks(id, &mut left) || !page.worker_fonts(id, &mut left) || !page.worker_timings(id, &mut left) {
                return;
            }
            let running = |page: &mut Page| page.c.workers.rec(id).is_some_and(|r| r.life == Life::Running);
            let evaluated = |page: &mut Page| page.c.workers.rec(id).is_some_and(|r| r.evaluated);
            if running(page) && !page.worker_timers(id, &mut left) {
                return;
            }
            for _ in 0..MAX_TASKS {
                if left == 0 || !running(page) || !evaluated(page) {
                    break;
                }
                let Some(message) = page.c.workers.rec(id).and_then(|r| r.inbox.pop()) else { break };
                // Only this global scope makes the port objects of the ends of the message, and only in the
                // first part of the task, which makes the values of the message (`Page::deliver`).
                let claims = message.claims();
                let doc = page.c.doc_id;
                page.c.workers.claim(&claims, doc);
                let done = page.message_task(id, message, &mut left);
                page.c.workers.unclaimed(&claims);
                if !done {
                    break;
                }
            }
        });
    }

    /// Gives each owner the messages and the errors of its workers: one task for one event.
    fn give_worker_events(&mut self) {
        // A worker in a task that runs in slices gets the events of its workers after the task.
        let long = self.long_workers();
        let ids: Vec<u32> = self.c.workers.recs.iter().filter(|r| !r.outbox.is_empty() && !r.parent.is_some_and(|p| long.contains(&p))).map(|r| r.id).collect();
        for id in ids {
            let Some(r) = self.c.workers.rec(id) else { continue };
            let (owner_doc, frame, parent) = (r.owner_doc, r.owner_frame, r.parent);
            let mut events = Vec::new();
            while events.len() < MAX_TASKS {
                match r.outbox.pop() {
                    Some(out) => events.push(out),
                    None => break,
                }
            }
            let closed = r.life == Life::Closing && r.outbox.is_empty() && !long.contains(&id);
            self.in_owner(owner_doc, frame, parent, move |page| {
                for out in events {
                    let claims = match &out {
                        Out::Message(message) => message.claims(),
                        Out::Error { .. } => Claims::default(),
                    };
                    page.deliver(&claims, move |vm| {
                        let mut args = vec![Value::num(id as f64)];
                        match out {
                            Out::Message(message) => {
                                args.push(vm.str("message"));
                                args.extend(message_values(vm, message)?);
                            }
                            Out::Error { message, file, line, column } => {
                                args.extend([vm.str("error"), vm.str(&message), vm.str(&file), Value::num(line as f64), Value::num(column as f64)]);
                            }
                        }
                        js::hook(vm, "workerEvent", &args)?;
                        Ok(())
                    });
                }
                if closed {
                    page.task(move |vm| {
                        let kind = vm.str("closed");
                        js::hook(vm, "workerEvent", &[Value::num(id as f64), kind])?;
                        Ok(())
                    });
                }
            });
        }
    }

    /// Gives each port its messages from the port of another heap: one task for one message.
    fn give_port_messages(&mut self) {
        let ends: Vec<(u32, Home)> = self.c.workers.ends.iter().filter(|(_, e)| !e.queue.is_empty() || e.peer_gone).filter_map(|(n, e)| e.home.map(|h| (*n, h))).collect();
        for (end, home) in ends {
            // A worker that called `close()` runs no more tasks, and a worker in a task that runs in slices gets
            // the message after the task.
            if home.worker != 0 && (self.c.workers.rec(home.worker).is_none_or(|r| r.life != Life::Running) || self.workers.iter().any(|w| w.id == home.worker && w.long.is_active())) {
                continue;
            }
            let Some(e) = self.c.workers.ends.get_mut(&end) else { continue };
            let mut messages = Vec::new();
            while messages.len() < MAX_TASKS {
                match e.queue.pop() {
                    Some(message) => messages.push(message),
                    None => break,
                }
            }
            // The other end closed, and this end has its last message: the port object gets to know it.
            let gone = e.peer_gone && e.queue.is_empty();
            self.in_owner(home.doc, home.frame, (home.worker != 0).then_some(home.worker), move |page| {
                for message in messages {
                    let claims = message.claims();
                    page.deliver(&claims, move |vm| {
                        let mut args = vec![Value::num(end as f64)];
                        args.extend(message_values(vm, message)?);
                        js::hook(vm, "portMessage", &args)?;
                        Ok(())
                    });
                }
                if gone {
                    page.task(move |vm| {
                        js::hook(vm, "portGone", &[Value::num(end as f64)])?;
                        Ok(())
                    });
                }
            });
            if gone {
                self.c.workers.close_end(end);
            }
        }
    }

    /// Runs the task that gives a message to the global scope that is the current context. Only this global
    /// scope, and only this task, can make the port objects of the ends of the message.
    fn deliver(&mut self, claims: &Claims, f: impl FnOnce(&mut dom::Dom) -> gloria_js::JsResult<()> + 'static) {
        let doc = self.c.doc_id;
        self.c.workers.claim(claims, doc);
        self.task(f);
        self.c.workers.unclaimed(claims);
    }

    /// Runs a function in the context of the owner of a worker, if the owner is there.
    pub(crate) fn in_owner(&mut self, owner_doc: u64, frame: u32, parent: Option<u32>, f: impl FnOnce(&mut Page)) {
        let run = move |page: &mut Page| {
            if page.c.doc_id == owner_doc && !page.c.dead {
                f(page);
            }
        };
        match parent {
            Some(worker) => {
                self.in_worker(worker, run);
            }
            None => {
                self.in_frame(frame, run);
            }
        }
    }

    /// Tells each owner which of its `Worker` objects it holds for the page, and ends the workers whose object
    /// the GC freed (HTML Standard, "protected worker" and "permissible worker", as far as a script can see it).
    ///
    /// The owner holds the object while the worker can send a message: it loads, it has a message, a timer, or a
    /// request, or it has a worker of its own. When the worker has no work, the owner holds the object weakly:
    /// if no script has the object, the GC frees it, no message can go to the worker, and the page ends the worker.
    fn hold_workers(&mut self) {
        let mut changes = Vec::new();
        let long = self.long_workers();
        let hub = &self.c.workers;
        for r in &hub.recs {
            // An owner in a task that runs in slices gets to know the change after the task.
            if r.life == Life::Dead || r.parent.is_some_and(|p| long.contains(&p)) {
                continue;
            }
            let state = self.workers.iter().find(|w| w.id == r.id).map(|w| &w.core);
            let has_child = hub.recs.iter().any(|c| c.parent == Some(r.id) && c.life != Life::Dead)
                || hub.ends.values().any(|e| e.home.is_some_and(|h| h.worker == r.id))
                || self.c.channels.held_by_worker(r.id)
                || self.c.databases_hold_worker(r.id)
                || self.c.locks.held_by_worker(r.id)
                || self.c.violations.iter().any(|v| v.home.worker == r.id)
                || self.c.sockets.held_by_worker(r.id);
            let busy = r.life != Life::Running
                || !r.inbox.is_empty()
                || !r.outbox.is_empty()
                || has_child
                || long.contains(&r.id)
                || state.is_none_or(|c| !c.timers.is_empty() || !c.fetches.is_empty() || !c.loads.is_empty() || (c.fonts_watched && c.fonts_changed) || c.timings.due());
            if busy != r.held {
                changes.push((r.id, busy));
            }
        }
        for (id, busy) in changes {
            let Some(r) = self.c.workers.rec(id) else { continue };
            r.held = busy;
            let (owner_doc, frame, parent) = (r.owner_doc, r.owner_frame, r.parent);
            self.in_owner(owner_doc, frame, parent, move |page| {
                page.task(move |vm| {
                    js::hook(vm, "workerHold", &[Value::num(id as f64), Value::bool(busy)])?;
                    Ok(())
                });
            });
        }
        // The owners that hold a `Worker` object weakly, and whose engine collected since the last search.
        let weak: Vec<(u64, u32, Option<u32>)> = {
            let mut owners: Vec<(u64, u32, Option<u32>)> =
                self.c.workers.recs.iter().filter(|r| !r.held && r.life == Life::Running && !r.parent.is_some_and(|p| long.contains(&p))).map(|r| (r.owner_doc, r.owner_frame, r.parent)).collect();
            owners.dedup();
            owners
        };
        for (owner_doc, frame, parent) in weak {
            let count = match parent {
                Some(worker) => self.workers.iter().find(|w| w.id == worker).and_then(|w| w.engine.as_ref()).map_or(0, |e| e.gc_count()),
                None => self.dom.engine().gc_count(),
            };
            let seen = match parent {
                Some(worker) => self.workers.iter_mut().find(|w| w.id == worker).map(|w| std::mem::replace(&mut w.gc_seen, count)),
                None => Some(std::mem::replace(&mut self.workers_gc_seen, count)),
            };
            if seen == Some(count) {
                continue;
            }
            let freed: std::rc::Rc<std::cell::RefCell<Vec<u32>>> = Default::default();
            let out = freed.clone();
            self.in_owner(owner_doc, frame, parent, move |page| {
                let ids = page.task(|vm| {
                    let list = js::hook(vm, "workerSweep", &[])?;
                    let mut ids = Vec::new();
                    for v in js::net::list(vm, list)? {
                        ids.push(vm.to_number(v)? as u32);
                    }
                    Ok(ids)
                });
                *out.borrow_mut() = ids.unwrap_or_default();
            });
            for id in freed.take() {
                self.c.workers.terminate(id, owner_doc);
            }
        }
    }
}

/// Records that the script of the worker of this global scope ran.
fn evaluated(vm: &mut dom::Dom) {
    if let Some(c) = js::core(vm) {
        let id = c.worker_id;
        if let Some(r) = c.workers.rec(id) {
            r.evaluated = true;
        }
    }
}

/// The handlers for the promise of the module of a worker.
fn module_ran(vm: &mut dom::Dom, _: Value, _: &[Value]) -> gloria_js::JsResult<Value> {
    evaluated(vm);
    Ok(Value::UNDEFINED)
}

fn module_failed(vm: &mut dom::Dom, this: Value, args: &[Value]) -> gloria_js::JsResult<Value> {
    evaluated(vm);
    crate::page::module_failed(vm, this, args)
}

/// The values of a message for the prelude: the text, and an array of ArrayBuffer objects.
pub(crate) fn message_values(vm: &mut dom::Dom, message: Message) -> gloria_js::JsResult<Vec<Value>> {
    let text = vm.str(&message.text);
    let mut buffers = Vec::with_capacity(message.buffers.len());
    for bytes in &message.buffers {
        buffers.push(Value::obj(vm.new_array_buffer(bytes)?));
    }
    Ok(vec![text, Value::obj(vm.new_array(buffers))])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The number of an `OffscreenCanvas` in a message is not a fact: only the global scope that made the record
    /// sends it, and only the global scope that has the message in its task takes it, one time.
    #[test]
    fn only_the_sender_and_the_receiver_of_a_message_reach_its_canvas() {
        let mut hub = Hub::default();
        let id = hub.surface_leave(1, 30, 20, None);
        assert_ne!(id, 0);
        let message = |surfaces: Vec<u32>| Message { text: String::new(), buffers: Vec::new(), ports: Vec::new(), surfaces };
        // The record has no receiver before a message of its sender has it.
        assert!(hub.surface_arrive(id, 1).is_none() && hub.surface_arrive(id, 2).is_none());
        // Another global scope names the number in its message: the page removes the number.
        assert!(hub.accept(2, message(vec![id, id + 1])).surfaces.is_empty());
        let claims = message(vec![id]).claims();
        hub.claim(&claims, 2);
        assert!(hub.surface_arrive(id, 2).is_none(), "a record that is in no message has no receiver");
        // The sender names the number two times: the message has it one time, and no second message has it.
        let sent = hub.accept(1, message(vec![id, id]));
        assert_eq!(sent.surfaces, vec![id]);
        assert!(hub.accept(1, message(vec![id])).surfaces.is_empty());
        // Only the receiver takes the canvas, in the task of the message.
        assert!(hub.surface_arrive(id, 3).is_none());
        let claims = sent.claims();
        hub.claim(&claims, 3);
        assert!(hub.surface_arrive(id, 1).is_none() && hub.surface_arrive(id, 2).is_none());
        let transit = hub.surface_arrive(id, 3).expect("the receiver gets the canvas");
        assert_eq!((transit.width, transit.height), (30, 20));
        assert!(hub.surface_arrive(id, 3).is_none());
        // A canvas that the receiver did not take goes away at the end of the task.
        let id = hub.surface_leave(1, 1, 1, None);
        let sent = hub.accept(1, message(vec![id]));
        let claims = sent.claims();
        hub.claim(&claims, 3);
        hub.unclaimed(&claims);
        assert!(hub.surfaces.is_empty());
        // A record that no queue names goes away.
        hub.surface_leave(1, 1, 1, None);
        hub.sweep_surfaces(&[1]);
        assert_eq!(hub.surfaces.len(), 1);
        hub.sweep_surfaces(&[]);
        assert!(hub.surfaces.is_empty());
    }
}
