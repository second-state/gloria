//! Web Locks (`navigator.locks`): the locks and the requests of the documents and of the workers of a page.
//!
//! A lock belongs to an origin and a name. The state is in Rust (`Locks`, in `page::Core::locks`), and a global scope
//! knows only the numbers of its requests. The origin and the global scope come from `page::Core` of the caller.
//! `Page::give_locks` gives each answer to the global scope of the request in a task.
//!
//! The design is in docs/browser-design.md, section 9, "Web Locks".

use crate::budget::{Budget, Charge};
use crate::js;
use crate::page::Page;
use crate::worker::{Home, Life};
use gloria_js::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

/// The largest number of locks and of requests of a page. The foreign global scopes together get one half.
const MAX_REQUESTS: usize = 1 << 13;
/// The largest number of tasks of locks in one `Page::pump`.
const MAX_TASKS: usize = 1024;
/// The bytes that a request counts in the budget of the messages in addition to its name.
const REQUEST_BYTES: usize = 256;

/// A name of a lock: the text as the script gave it, also with a surrogate without its partner.
pub(crate) type Name = Rc<[u16]>;

/// The origin and the name of a lock. The requests of one name share one `Key`, so a comparison of two requests reads no
/// text: a script selects the length of the names and the number of the requests.
type Key = Rc<(String, Name)>;

/// A request that waits, or a lock.
struct Request {
    id: u64,
    home: Home,
    foreign: bool,
    key: Key,
    exclusive: bool,
    _charge: Charge,
}

/// What a script asks for.
pub(crate) struct Ask {
    pub(crate) origin: String,
    pub(crate) name: Name,
    pub(crate) exclusive: bool,
    pub(crate) if_available: bool,
    pub(crate) steal: bool,
}

/// An answer for a global scope.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Answer {
    Granted,
    /// `ifAvailable`, and the lock is not free.
    Busy,
    /// Another request with `steal` took the lock.
    Stolen,
    /// The result of a `query` can go to the script: the answers before it came first.
    Listed,
}

/// One entry of `navigator.locks.query()`: the name, the mode, and the client.
pub(crate) struct Info {
    pub(crate) name: Name,
    pub(crate) exclusive: bool,
    pub(crate) client: String,
}

#[derive(Default)]
pub(crate) struct Locks {
    last: u64,
    /// The keys of the locks and of the requests.
    keys: HashSet<Key>,
    held: Vec<Request>,
    /// The requests that wait, in the order in which they get their locks.
    queue: Vec<Request>,
    answers: VecDeque<(Home, u64, Answer)>,
    /// The `clientId` of each global scope that made a request.
    clients: HashMap<u64, String>,
}

impl Locks {
    /// A new request. `client` makes the identifier of a global scope. `None`: the page has too many requests.
    pub(crate) fn request(&mut self, home: Home, foreign: bool, ask: Ask, memory: &Rc<Budget>, client: impl FnOnce() -> String) -> Option<u64> {
        let all = || self.held.iter().chain(&self.queue);
        if all().count() + self.answers.len() >= MAX_REQUESTS || (foreign && all().filter(|r| r.foreign).count() >= MAX_REQUESTS / 2) {
            return None;
        }
        let charge = Charge::take(memory, REQUEST_BYTES + 2 * ask.name.len() + ask.origin.len(), foreign)?;
        self.clients.entry(home.doc).or_insert_with(client);
        self.last += 1;
        let Ask { origin, name, exclusive, if_available, steal } = ask;
        let key = Rc::new((origin, name));
        let key = self.keys.get(&key).cloned().unwrap_or_else(|| {
            self.keys.insert(key.clone());
            key
        });
        let request = Request { id: self.last, home, foreign, key: key.clone(), exclusive, _charge: charge };
        if steal {
            let (held, answers) = (&mut self.held, &mut self.answers);
            held.retain(|r| {
                let stays = !Rc::ptr_eq(&r.key, &key);
                if !stays {
                    answers.push_back((r.home, r.id, Answer::Stolen));
                }
                stays
            });
            self.grant(request);
        } else if if_available && (self.queue.iter().any(|r| Rc::ptr_eq(&r.key, &key)) || !self.is_free(&request)) {
            self.answers.push_back((home, request.id, Answer::Busy));
        } else {
            self.queue.push(request);
            self.advance(&key);
        }
        drop(key);
        self.drop_keys();
        Some(self.last)
    }

    /// True if no lock stands against the request.
    fn is_free(&self, request: &Request) -> bool {
        !self.held.iter().any(|r| (request.exclusive || r.exclusive) && Rc::ptr_eq(&r.key, &request.key))
    }

    fn grant(&mut self, request: Request) {
        self.answers.push_back((request.home, request.id, Answer::Granted));
        self.held.push(request);
    }

    /// Gives the lock of a name to the first requests that can have it.
    fn advance(&mut self, key: &Key) {
        while let Some(at) = self.queue.iter().position(|r| Rc::ptr_eq(&r.key, key)) {
            if !self.is_free(&self.queue[at]) {
                return;
            }
            let request = self.queue.remove(at);
            self.grant(request);
        }
    }

    /// Drops the keys that no request has.
    fn drop_keys(&mut self) {
        self.keys.retain(|key| Rc::strong_count(key) > 1);
    }

    /// The lock `id` of the global scope `doc` ends, or its request ends.
    pub(crate) fn release(&mut self, doc: u64, id: u64) {
        let place = |list: &[Request]| list.iter().position(|r| r.id == id && r.home.doc == doc);
        let ended = match (place(&self.held), place(&self.queue)) {
            (Some(at), _) => self.held.remove(at),
            (None, Some(at)) => self.queue.remove(at),
            (None, None) => return,
        };
        self.advance(&ended.key);
        drop(ended);
        self.drop_keys();
    }

    /// The steps of one call (`Vm::tick`).
    pub(crate) fn steps(&self) -> u64 {
        (self.held.len() + self.queue.len()) as u64 + 1
    }

    /// The code units of the names that `query` gives.
    pub(crate) fn name_units(&self, origin: &str) -> usize {
        self.held.iter().chain(&self.queue).filter(|r| r.key.0 == origin).map(|r| r.key.1.len()).sum()
    }

    /// The locks and the requests of an origin now, and the number of the answer that permits to show them.
    /// `None`: too many answers wait.
    pub(crate) fn query(&mut self, home: Home, origin: &str) -> Option<(u64, [Vec<Info>; 2])> {
        if self.held.len() + self.queue.len() + self.answers.len() >= MAX_REQUESTS {
            return None;
        }
        self.last += 1;
        self.answers.push_back((home, self.last, Answer::Listed));
        let lists = [&self.held, &self.queue].map(|list| {
            let of = |r: &Request| Info { name: r.key.1.clone(), exclusive: r.exclusive, client: self.clients.get(&r.home.doc).cloned().unwrap_or_default() };
            list.iter().filter(|r| r.key.0 == origin).map(of).collect()
        });
        Some((self.last, lists))
    }

    /// The global scope `doc` went away: its locks and its requests end.
    pub(crate) fn forget(&mut self, doc: u64) {
        self.answers.retain(|(home, _, _)| home.doc != doc);
        if self.clients.remove(&doc).is_none() {
            return;
        }
        self.queue.retain(|r| r.home.doc != doc);
        while let Some(at) = self.held.iter().position(|r| r.home.doc == doc) {
            self.held.remove(at);
        }
        self.drop_keys();
        let mut keys: Vec<Key> = self.queue.iter().map(|r| r.key.clone()).collect();
        keys.sort_by_key(Rc::as_ptr);
        keys.dedup_by(|a, b| Rc::ptr_eq(a, b));
        for key in keys {
            self.advance(&key);
        }
    }

    pub(crate) fn clear(&mut self) {
        *self = Locks { last: self.last, ..Locks::default() };
    }

    pub(crate) fn has_work(&self) -> bool {
        !self.answers.is_empty()
    }

    pub(crate) fn held_by_worker(&self, id: u32) -> bool {
        self.held.iter().chain(&self.queue).any(|r| r.home.worker == id) || self.answers.iter().any(|(h, _, _)| h.worker == id)
    }
}

impl Page {
    /// Gives the answers of the locks to their global scopes: one task for each answer. An answer that a task of
    /// this call makes waits for the next call. A worker in a task that runs in slices gets its answers after it.
    pub(crate) fn give_locks(&mut self) {
        if !self.c.locks.has_work() {
            return;
        }
        let long = self.long_workers();
        let mut from = 0;
        for _ in 0..self.c.locks.answers.len().min(MAX_TASKS) {
            while self.c.locks.answers.get(from).is_some_and(|(home, _, _)| long.contains(&home.worker)) {
                from += 1;
            }
            let Some((home, id, answer)) = self.c.locks.answers.remove(from) else { break };
            let run = move |page: &mut Page| {
                if page.c.doc_id != home.doc || page.c.dead {
                    return;
                }
                let kind = match answer {
                    Answer::Granted => "granted",
                    Answer::Busy => "busy",
                    Answer::Stolen => "stolen",
                    Answer::Listed => "listed",
                };
                page.task(move |vm| {
                    let args = [vm.str(kind), Value::num(id as f64)];
                    js::hook(vm, "lockAnswer", &args)
                });
            };
            if home.worker == 0 {
                self.in_frame(home.frame, run);
            } else if self.c.workers.rec(home.worker).is_some_and(|r| r.life == Life::Running) {
                self.in_worker(home.worker, run);
            } else {
                self.c.locks.forget(home.doc);
            }
        }
    }
}
