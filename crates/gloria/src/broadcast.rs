//! `BroadcastChannel` (HTML Standard, section 9.5, "Broadcasting to other browsing contexts").
//!
//! The channels of a page are records of Rust (`Channels`, in `page::Core::channels`). A channel object of a script
//! knows only the number of its record. The record has the name, the origin, and the global scope of the channel.
//! The origin and the global scope come from the state of the caller (`page::Core`), never from the bindings.
//!
//! A message is text and bytes. `postMessage` gives it to Rust, and Rust puts one entry for each other open channel
//! with the same name and the same origin into one queue of the page. `Page::give_broadcasts` gives each entry to the
//! global scope of its channel in a task. No value of one heap or of one realm goes to another.
//!
//! The design is in docs/browser-design.md, section 9, "BroadcastChannel".

use crate::budget::{Budget, Charge};
use crate::js::{self, BYTES_PER_STEP};
use crate::page::{DocOrigin, Page};
use crate::worker::{Home, Hub, Life, Message, MAX_QUEUE, MAX_QUEUE_BYTES};
use gloria_js::Value;
use std::collections::VecDeque;
use std::rc::Rc;

/// The largest number of open channels of a page. The foreign global scopes together get one half.
pub(crate) const MAX_CHANNELS: usize = 1024;

/// The largest number of tasks of messages of channels in one `Page::pump`. The other messages wait for the next call.
const MAX_TASKS: usize = 1024;

/// One open channel.
struct Channel {
    id: u32,
    name: String,
    origin: DocOrigin,
    home: Home,
    foreign: bool,
    /// The number of the messages for this channel in the queue of the page, and their bytes.
    waiting: usize,
    waiting_bytes: usize,
    /// The bytes of `name` in the budget of the messages: the name is text of a script that Rust holds.
    _charge: Charge,
}

/// One message of `postMessage`. All receivers share it, and its bytes count one time in the budget of the
/// messages (`Hub::memory`) until the last receiver has it.
struct Post {
    /// The records of the structured clone as JSON text, and the bytes of the ArrayBuffer objects.
    text: String,
    buffers: Vec<Vec<u8>>,
    /// The origin of the sender, as `MessageEvent.origin` gives it.
    origin: String,
    bytes: usize,
    _charge: Charge,
}

/// The channels of a page and the messages that wait for them.
#[derive(Default)]
pub(crate) struct Channels {
    /// The open channels, in the order of their creation, which is the order of their numbers.
    list: Vec<Channel>,
    /// The number of the last channel. The first channel has the number 1.
    last: u32,
    /// The messages that wait, in the order of their tasks: the number of the receiver and the message.
    queue: VecDeque<(u32, Rc<Post>)>,
}

impl Channels {
    /// `new BroadcastChannel(name)`. The error is the reason for which the page makes no channel.
    pub(crate) fn open(&mut self, name: String, origin: DocOrigin, home: Home, foreign: bool, memory: &Rc<Budget>) -> Result<u32, &'static str> {
        if self.list.len() >= MAX_CHANNELS {
            return Err("The page has too many open BroadcastChannel objects.");
        }
        if foreign && self.list.iter().filter(|c| c.foreign).count() >= MAX_CHANNELS / 2 {
            return Err("The documents of other origins have too many open BroadcastChannel objects.");
        }
        let Some(charge) = Charge::take(memory, name.len(), foreign) else {
            return Err("The page has no memory for the name of the channel.");
        };
        self.last += 1;
        let id = self.last;
        self.list.push(Channel { id, name, origin, home, foreign, waiting: 0, waiting_bytes: 0, _charge: charge });
        Ok(id)
    }

    /// `postMessage` of the channel `id` of the global scope `doc`. The message goes to each other open channel with
    /// the same name and the same origin, in the order of their creation. A channel of a worker that is not running
    /// gets nothing. The message has no ports. Returns false if a queue of a receiver is full, or if the page has no memory for the message:
    /// then no channel gets it. A channel number that is not a channel of the caller sends nothing.
    pub(crate) fn post(&mut self, id: u32, doc: u64, message: Message, origin: String, foreign: bool, hub: &Hub) -> bool {
        let Message { text, buffers, .. } = message;
        let Some(from) = self.list.iter().find(|c| c.id == id && c.home.doc == doc) else { return true };
        let running = |worker: u32| worker == 0 || hub.recs.iter().any(|r| r.id == worker && r.life == Life::Running);
        let to: Vec<usize> = (0..self.list.len())
            .filter(|&i| {
                let c = &self.list[i];
                c.id != from.id && c.name == from.name && c.origin.same(&from.origin) && running(c.home.worker)
            })
            .collect();
        if to.is_empty() {
            return true;
        }
        let bytes = text.len() + buffers.iter().map(Vec::len).sum::<usize>() + origin.len();
        if to.iter().any(|&i| self.list[i].waiting >= MAX_QUEUE || self.list[i].waiting_bytes + bytes > MAX_QUEUE_BYTES) {
            return false;
        }
        // The sender pays.
        let Some(charge) = Charge::take(&hub.memory, bytes, foreign) else { return false };
        let post = Rc::new(Post { text, buffers, origin, bytes, _charge: charge });
        for i in to {
            let c = &mut self.list[i];
            c.waiting += 1;
            c.waiting_bytes += bytes;
            self.queue.push_back((c.id, post.clone()));
        }
        true
    }

    /// `close()` of the channel `id` of the global scope `doc`. Its messages that wait go away.
    pub(crate) fn close(&mut self, id: u32, doc: u64) {
        let Some(c) = self.list.iter().find(|c| c.id == id && c.home.doc == doc) else { return };
        let waits = c.waiting > 0;
        self.list.retain(|c| c.id != id);
        if waits {
            self.queue.retain(|(to, _)| *to != id);
        }
    }

    /// The steps of `post` of the channel `id` (`Vm::tick`): one step for each open channel, and one step for each
    /// `BYTES_PER_STEP` bytes of the names that `post` compares. Thus the step budget of the task limits the work
    /// that a script gives to Rust with many channels or with a long name.
    pub(crate) fn post_steps(&self, id: u32) -> u64 {
        let name = self.list.iter().find(|c| c.id == id).map_or(0, |c| c.name.len());
        let channels = self.list.len() as u64;
        channels + channels * name as u64 / BYTES_PER_STEP
    }

    /// The steps of `close` of the channel `id`: one step for each open channel, and one step for each message in
    /// the queue if a message waits for the channel.
    pub(crate) fn close_steps(&self, id: u32) -> u64 {
        let waits = self.list.iter().any(|c| c.id == id && c.waiting > 0);
        self.list.len() as u64 + if waits { self.queue.len() as u64 } else { 0 }
    }

    /// The global scope `doc` went away: a document of a frame, or a worker. Its channels close.
    pub(crate) fn forget(&mut self, doc: u64) {
        let gone: Vec<u32> = self.list.iter().filter(|c| c.home.doc == doc).map(|c| c.id).collect();
        if !gone.is_empty() {
            self.list.retain(|c| c.home.doc != doc);
            // `list` has the order of the numbers, so `gone` is sorted: a search keeps the removal linear in the queue.
            self.queue.retain(|(to, _)| {
                let compare = |id: &u32| {
                    crate::work::items(1);
                    id.cmp(to)
                };
                gone.binary_search_by(compare).is_err()
            });
        }
    }

    /// The place of the open channel `id` in `list`. The list has the order of the numbers.
    fn index(&self, id: u32) -> Option<usize> {
        let key = |c: &Channel| {
            crate::work::items(1);
            c.id
        };
        self.list.binary_search_by_key(&id, key).ok()
    }

    /// All global scopes of the page went away.
    pub(crate) fn clear(&mut self) {
        self.list.clear();
        self.queue.clear();
    }

    /// True if a message waits.
    pub(crate) fn has_work(&self) -> bool {
        !self.queue.is_empty()
    }

    /// True if the worker `id` has an open channel.
    pub(crate) fn held_by_worker(&self, id: u32) -> bool {
        self.list.iter().any(|c| c.home.worker == id)
    }
}

impl Page {
    /// Gives the messages of the channels to their global scopes: one task for each message, in the order of the
    /// queue. A worker in a task that runs in slices gets its messages after the task, and its later messages wait
    /// behind them. A message that a task of this call sends waits for the next call.
    pub(crate) fn give_broadcasts(&mut self) {
        if !self.c.channels.has_work() {
            return;
        }
        let mut pending = std::mem::take(&mut self.c.channels.queue).into_iter();
        let long = self.long_workers();
        let mut waiting = VecDeque::new();
        let mut tasks = 0;
        // The queue can have about one million messages. The loop reads only the messages up to the last task, and
        // it finds each channel with a binary search. The other messages wait in their order.
        while tasks < MAX_TASKS {
            let Some((to, post)) = pending.next() else { break };
            crate::work::items(1);
            let Some(at) = self.c.channels.index(to) else { continue };
            let home = self.c.channels.list[at].home;
            // A worker in a task that runs in slices gets the message after the task.
            if home.worker != 0 && long.contains(&home.worker) {
                waiting.push_back((to, post));
                continue;
            }
            let c = &mut self.c.channels.list[at];
            c.waiting -= 1;
            c.waiting_bytes -= post.bytes;
            // A worker that called `close()` or that ended runs no more tasks.
            if home.worker != 0 && self.c.workers.rec(home.worker).is_none_or(|r| r.life != Life::Running) {
                continue;
            }
            tasks += 1;
            let run = move |page: &mut Page| {
                if page.c.doc_id != home.doc || page.c.dead {
                    return;
                }
                page.task(move |vm| {
                    let mut buffers = Vec::with_capacity(post.buffers.len());
                    for bytes in &post.buffers {
                        buffers.push(Value::obj(vm.new_array_buffer(bytes)?));
                    }
                    let args = [Value::num(to as f64), vm.str(&post.text), Value::obj(vm.new_array(buffers)), vm.str(&post.origin)];
                    js::hook(vm, "broadcast", &args)?;
                    Ok(())
                });
            };
            if home.worker != 0 {
                self.in_worker(home.worker, run);
            } else {
                self.in_frame(home.frame, run);
            }
        }
        // The messages that the tasks sent come after the messages that wait.
        waiting.extend(pending);
        waiting.append(&mut self.c.channels.queue);
        self.c.channels.queue = waiting;
    }
}
