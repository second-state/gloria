//! IndexedDB (Indexed Database API 3.0): the databases, the connections, the transactions, and the events.
//!
//! `Databases` is a handle of the host: the databases of each origin, in memory. The pages of a host can share one
//! handle. All state is in Rust: an object of a script knows only numbers and the bytes of keys. Rust takes the
//! origin and the global scope of the caller from `page::Core`, and it checks each number against them
//! (`State::tx_of`), so a number is not a fact.
//!
//! Each request has one event in the queue of the page (`Event::Done`), and `Page::run_databases` gives each event
//! to its global scope in a task. That task does the operation of the request too, so its work counts as steps of
//! the task, and only one result is in memory. An upgrade transaction does its operations in the call of the script:
//! a change of the object stores and of the indexes comes after the operations before it.
//!
//! The design is in docs/browser-design.md, section 9, "IndexedDB".

pub(crate) mod fuel;
pub(crate) mod key;
pub(crate) mod record;
mod snapshot;
pub(crate) mod store;

use crate::budget::{Budget, Charge};
use crate::page::{DocOrigin, Page};
use crate::worker::{Home, Life};
use fuel::Fuel;
pub use snapshot::LoadError;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::rc::Rc;
use store::{Answer, Database, Failure, Live, Log, Memory, Name, Op, Store, Undo};

/// The largest number of bytes of the databases of one origin, if the host sets no other number
/// (`Databases::set_quota`).
pub const DEFAULT_QUOTA: usize = 64 << 20;
/// The largest number of bytes of all databases, if the host sets no other number (`Databases::set_limit`).
pub const DEFAULT_LIMIT: usize = 256 << 20;

/// The largest number of databases of an origin, of object stores of a database, and of indexes of an object store.
pub(crate) const MAX_DATABASES: usize = 256;
pub(crate) const MAX_STORES: usize = 1024;
pub(crate) const MAX_INDEXES: usize = 256;
/// The largest number of connections of a page, with the requests for a connection that wait.
pub(crate) const MAX_CONNECTIONS: usize = 1024;
/// The largest number of transactions of a page that are not at their end, and of their requests that wait. The
/// foreign global scopes together get one half of each number.
pub(crate) const MAX_TRANSACTIONS: usize = 1 << 16;
pub(crate) const MAX_REQUESTS: usize = 1 << 20;
/// The largest number of code units of a name.
pub(crate) const MAX_NAME: usize = 1 << 12;
/// The object stores in the scope of a transaction that count as one more transaction.
const STORES_PER_COUNT: usize = 16;
/// The largest number of bytes that the requests hold while they wait: the keys of their operations, and the results
/// of upgrade transactions (one entry of a list counts as `size_of::<store::Row>()`). The values count in the quota of
/// their origin.
const MAX_WAITING: usize = 64 << 20;

/// The largest number of tasks of databases in one `Page::pump`. The other events wait for the next call.
const MAX_TASKS: usize = 1024;
/// The steps of the tasks of databases after which the other events wait for the next `Page::pump`. An event that a
/// task makes comes in the same call, so a script that asks again in each event could keep the page in one call.
const MAX_STEPS: u64 = 20_000_000;

/// A global scope of a page that uses the databases.
#[derive(Clone, Copy)]
pub(crate) struct Place {
    page: u64,
    home: Home,
    foreign: bool,
}

impl Place {
    fn is(&self, other: &Place) -> bool {
        self.page == other.page && self.home.doc == other.home.doc
    }
}

/// The state of a transaction. A transaction at its end has no record.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum TxState {
    Active,
    Inactive,
    Committing,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Mode {
    Read,
    Write,
    Upgrade,
}

struct Tx {
    place: Place,
    conn: u64,
    db: u64,
    mode: Mode,
    /// The object stores of the scope. An upgrade transaction has all of them.
    scope: BTreeSet<u64>,
    state: TxState,
    /// False while the transaction waits for the end of another one.
    started: bool,
    /// The operations of the first requests of `requests`, one for each. An upgrade transaction has none.
    waiting: VecDeque<(Op, Charge)>,
    /// The requests whose events wait, in their order.
    requests: VecDeque<u64>,
    log: Log,
    /// The page aborts the transaction later (`Event::Fail`).
    failing: bool,
}

impl Tx {
    /// What the transaction counts in `MAX_TRANSACTIONS`. The scope is a list that a script controls.
    fn weight(&self) -> isize {
        (1 + self.scope.len() / STORES_PER_COUNT) as isize
    }
}

/// The events of one page in their order: a queue for the documents (0) and one for each worker, with a number that gives
/// the order of all. A worker in a long task takes no event, and the others do not search behind its events.
#[derive(Default)]
struct Events {
    last: u64,
    queues: BTreeMap<u32, VecDeque<(u64, Place, Event)>>,
}

impl Events {
    fn push(&mut self, place: Place, event: Event) {
        self.last += 1;
        self.queues.entry(place.home.worker).or_default().push_back((self.last, place, event));
    }

    /// The next event that is not for a worker of `long`.
    fn pop(&mut self, long: &[u32]) -> Option<(Place, Event)> {
        let fronts = self.queues.iter().filter(|(worker, _)| !long.contains(worker)).filter_map(|(worker, q)| Some((q.front()?.0, *worker)));
        let (_, worker) = fronts.min()?;
        let queue = self.queues.get_mut(&worker)?;
        let (_, place, event) = queue.pop_front()?;
        if queue.is_empty() {
            self.queues.remove(&worker);
        }
        Some((place, event))
    }

    fn is_empty(&self) -> bool {
        self.queues.values().all(VecDeque::is_empty)
    }
}

struct Conn {
    place: Place,
    db: u64,
    /// `close` was called: the connection ends with its last transaction.
    closing: bool,
    txs: BTreeSet<u64>,
}

/// A request of `open` or of `deleteDatabase`.
struct Opening {
    id: u64,
    place: Place,
    origin: Rc<str>,
    name: Name,
    /// `open` with this version, `open` without a version, or `deleteDatabase`.
    what: Wanted,
    stage: Stage,
}

#[derive(Clone, Copy, PartialEq)]
enum Wanted {
    Version(u64),
    Any,
    Delete,
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Waiting,
    /// The number of `versionchange` events that are not dispatched.
    Told(usize),
    /// The other connections got their event. The request waits until they close.
    Blocked,
    /// The upgrade transaction runs.
    Upgrading { tx: u64, conn: u64 },
}

/// One task for a global scope.
pub(crate) enum Event {
    /// A request of a transaction. `result` is `None` if the task does the operation (`State::perform`). An event
    /// whose transaction is gone gives an `AbortError`.
    Done { request: u64, tx: u64, result: Option<Outcome> },
    /// The transaction aborts now: an index cannot have the records that exist.
    Fail { tx: u64, name: Failure },
    /// A transaction is at its end. `abort` has the name of the error, if the abort has one.
    Finish { tx: u64, abort: Option<Option<Failure>> },
    VersionChange { conn: u64, old: u64, new: Option<u64>, opening: u64 },
    Blocked { opening: u64, old: u64, new: Option<u64> },
    Upgrade { opening: u64, conn: u64, tx: u64, old: u64, new: u64 },
    Opened { opening: u64, conn: u64 },
    Deleted { opening: u64, old: u64 },
    OpenFailed { opening: u64, name: Failure },
    /// The host took the databases of the origin away.
    Closed { conn: u64 },
}

/// The result of an operation, or the name of the exception, with its part of `MAX_WAITING`.
pub(crate) struct Outcome {
    pub(crate) result: Result<Answer, Failure>,
    _room: Option<Charge>,
}

/// The numbers of the things of a page: all of them, and the ones of the foreign global scopes.
#[derive(Default)]
struct Count([usize; 2]);

impl Count {
    fn add(&mut self, foreign: bool, n: isize) {
        for count in self.0.iter_mut().take(foreign as usize + 1) {
            *count = count.saturating_add_signed(n);
        }
    }

    fn has_room(&self, foreign: bool, limit: usize) -> bool {
        self.0[0] < limit && (!foreign || self.0[1] < limit / 2)
    }
}

struct Origin {
    names: BTreeMap<Name, u64>,
    held: Rc<Budget>,
}

pub(crate) struct State {
    origins: BTreeMap<Rc<str>, Origin>,
    dbs: BTreeMap<u64, Database>,
    conns: BTreeMap<u64, Conn>,
    txs: BTreeMap<u64, Tx>,
    openings: Vec<Opening>,
    events: HashMap<u64, Events>,
    /// The transactions and the requests of each page that are not at their end.
    count: HashMap<u64, (Count, Count)>,
    held: Rc<Budget>,
    /// The bytes of the requests that wait (`MAX_WAITING`).
    waiting: Rc<Budget>,
    /// The transactions that can start now, if no other one stands against them (`start_free`).
    free: VecDeque<u64>,
    quota: usize,
    last: u64,
    /// The origins whose databases changed since the last `take_changes`.
    changed: BTreeSet<Rc<str>>,
}

/// The databases of IndexedDB of all origins, in memory.
///
/// A host gives one handle to each page that shares the databases (`Page::set_databases`). A clone is the same
/// handle. A host that keeps the databases across its runs saves `snapshot` of an origin after
/// `PageEvent::DatabasesChanged`, and gives the bytes to `load` at the next start.
#[derive(Clone)]
pub struct Databases(Rc<RefCell<State>>);

impl Default for Databases {
    fn default() -> Databases {
        Databases::new()
    }
}

impl Databases {
    /// No database.
    pub fn new() -> Databases {
        Databases(Rc::new(RefCell::new(State {
            origins: BTreeMap::new(),
            dbs: BTreeMap::new(),
            conns: BTreeMap::new(),
            txs: BTreeMap::new(),
            openings: Vec::new(),
            events: HashMap::new(),
            count: HashMap::new(),
            held: Rc::new(Budget::new(DEFAULT_LIMIT, usize::MAX)),
            waiting: Rc::new(Budget::new(MAX_WAITING, MAX_WAITING)),
            free: VecDeque::new(),
            quota: DEFAULT_QUOTA,
            last: 0,
            changed: BTreeSet::new(),
        })))
    }

    /// Sets the largest number of bytes of the databases of one origin. The number is the sum of the keys and the
    /// values with a part for each record. A script that needs more gets a `QuotaExceededError`. Databases that
    /// exist stay.
    pub fn set_quota(&self, bytes: usize) {
        let mut s = self.0.borrow_mut();
        s.quota = bytes;
        for o in s.origins.values() {
            o.held.set_limit(bytes);
        }
    }

    /// Sets the largest number of bytes of the databases of all origins. The documents that are foreign in their
    /// page write at most one half of it.
    pub fn set_limit(&self, bytes: usize) {
        self.0.borrow().held.set_limit(bytes);
    }

    /// The origins that have a database.
    pub fn origins(&self) -> Vec<String> {
        let s = self.0.borrow();
        s.origins.iter().filter(|(_, o)| !o.names.is_empty()).map(|(name, _)| name.to_string()).collect()
    }

    /// The number of bytes of the databases of an origin.
    pub fn usage(&self, origin: &str) -> usize {
        self.0.borrow().origins.get(origin).map_or(0, |o| o.held.get())
    }

    /// The databases of an origin as bytes, for `load`. The bytes have the changes of the transactions that are
    /// complete, and no change of a transaction that is not at its end.
    ///
    /// The bytes are data of the user. They can have secrets: a `CryptoKey` of a page that a script cannot export
    /// is in them.
    pub fn snapshot(&self, origin: &str) -> Vec<u8> {
        snapshot::save(&self.0.borrow(), origin)
    }

    /// Gives an origin the databases of a snapshot, in the place of its databases. Call it before a page opens a
    /// database of the origin. Bytes that are damaged, or that another version of the format made, give an error
    /// and change nothing.
    pub fn load(&self, origin: &str, bytes: &[u8]) -> Result<(), LoadError> {
        snapshot::load(&mut self.0.borrow_mut(), origin, bytes)
    }

    /// Removes the databases of an origin: the user deleted the data of a site. The connections close with a
    /// `close` event, and their transactions abort.
    pub fn remove(&self, origin: &str) {
        self.0.borrow_mut().remove_origin(origin);
    }

    pub(crate) fn state(&self) -> std::cell::RefMut<'_, State> {
        self.0.borrow_mut()
    }
}

/// The use of the databases by one page. The connections and the transactions of the page end with it.
pub(crate) struct Attachment {
    pub(crate) databases: Databases,
    pub(crate) page: u64,
    /// The transactions that a script made since the last microtask checkpoint: the worker (0 for a document) and
    /// the transaction. They are active until the checkpoint.
    pub(crate) fresh: Vec<(u32, u64)>,
}

impl Attachment {
    pub(crate) fn new(databases: Databases) -> Attachment {
        let page = databases.state().next();
        Attachment { databases, page, fresh: Vec::new() }
    }
}

impl Default for Attachment {
    fn default() -> Attachment {
        Attachment::new(Databases::new())
    }
}

impl Drop for Attachment {
    fn drop(&mut self) {
        self.databases.state().forget(self.page, None);
    }
}

/// An error of a call: the name and the message of the exception.
pub(crate) type CallError = (&'static str, &'static str);

const NOT_ACTIVE: CallError = ("TransactionInactiveError", "The transaction is not active");
const AT_END: CallError = ("InvalidStateError", "The transaction is at its end");
const NOT_THERE: CallError = ("InvalidStateError", "The object store or the index was deleted");
const NO_UPGRADE: CallError = ("InvalidStateError", "The database is not in an upgrade transaction");
const NO_ROOM: CallError = ("QuotaExceededError", "The databases of the origin have no more memory");
const NO_WAITING_ROOM: CallError = ("QuotaExceededError", "The requests that wait have no more memory for their keys");
const TOO_MANY: CallError = ("QuotaExceededError", "The page has too many connections, transactions, or requests of databases");

impl State {
    fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    fn push(&mut self, place: Place, event: Event) {
        self.events.entry(place.page).or_default().push(place, event);
    }

    /// The origins that changed, without the ones that have no page that saves them.
    pub(crate) fn take_changes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.changed).into_iter().map(|o| o.to_string()).collect()
    }

    pub(crate) fn has_changes(&self) -> bool {
        !self.changed.is_empty()
    }

    fn has_events(&self, page: u64) -> bool {
        self.events.get(&page).is_some_and(|q| !q.is_empty())
    }

    /// True if the worker of a page has a connection or an event that waits.
    fn held_by_worker(&self, page: u64, worker: u32) -> bool {
        let of = |p: &Place| p.page == page && p.home.worker == worker;
        self.openings.iter().any(|o| of(&o.place)) || self.txs.values().any(|t| of(&t.place)) || self.events.get(&page).is_some_and(|e| e.queues.get(&worker).is_some_and(|q| !q.is_empty()))
    }

    /// The bytes of an origin, and its quota.
    pub(crate) fn estimate(&self, origin: &str) -> (usize, usize) {
        (self.origins.get(origin).map_or(0, |o| o.held.get()), self.quota.min(self.held.limit()))
    }

    // ---- open and deleteDatabase ----

    fn opening(&mut self, place: Place, origin: &str, name: Name, what: Wanted) -> Result<u64, CallError> {
        let used = |foreign: bool| {
            let of = |p: &Place| p.page == place.page && (!foreign || p.foreign);
            self.conns.values().filter(|c| of(&c.place)).count() + self.openings.iter().filter(|o| of(&o.place) && !matches!(o.stage, Stage::Upgrading { .. })).count()
        };
        if used(false) >= MAX_CONNECTIONS || (place.foreign && used(true) >= MAX_CONNECTIONS / 2) {
            return Err(TOO_MANY);
        }
        let origin: Rc<str> = Rc::from(origin);
        let id = self.next();
        self.openings.push(Opening { id, place, origin: origin.clone(), name: name.clone(), what, stage: Stage::Waiting });
        self.advance(&origin, &name);
        Ok(id)
    }

    /// `open`. The result is the number of the request.
    pub(crate) fn open(&mut self, place: Place, origin: &str, name: Name, version: Option<u64>) -> Result<u64, CallError> {
        self.opening(place, origin, name, version.map_or(Wanted::Any, Wanted::Version))
    }

    pub(crate) fn delete(&mut self, place: Place, origin: &str, name: Name) -> Result<u64, CallError> {
        self.opening(place, origin, name, Wanted::Delete)
    }

    /// The names and the versions of the databases of an origin.
    pub(crate) fn list(&self, origin: &str) -> Vec<(Name, u64)> {
        let Some(o) = self.origins.get(origin) else { return Vec::new() };
        o.names.iter().filter_map(|(name, id)| self.dbs.get(id).map(|db| (name.clone(), self.committed_version(db)))).filter(|(_, v)| *v != 0).collect()
    }

    /// The version of a database without the change of an upgrade transaction that runs.
    fn committed_version(&self, db: &Database) -> u64 {
        db.live.all().filter_map(|t| self.txs.get(&t)).find(|t| t.mode == Mode::Upgrade).and_then(|t| t.log.version()).unwrap_or(db.version)
    }

    fn database(&self, origin: &str, name: &Name) -> Option<u64> {
        self.origins.get(origin).and_then(|o| o.names.get(name)).copied()
    }

    fn make_database(&mut self, origin: &Rc<str>, name: &Name, foreign: bool) -> Option<u64> {
        let quota = self.quota;
        let o = self.origins.entry(origin.clone()).or_insert_with(|| Origin { names: BTreeMap::new(), held: Rc::new(Budget::new(quota, usize::MAX)) });
        if o.names.len() >= MAX_DATABASES {
            return None;
        }
        let memory = Memory { origin: o.held.clone(), all: self.held.clone() };
        let hold = memory.thing(name, None, foreign)?;
        self.last += 1;
        let id = self.last;
        o.names.insert(name.clone(), id);
        self.dbs.insert(id, Database { origin: origin.clone(), name: name.clone(), version: 0, stores: BTreeMap::new(), live: Live::default(), memory, _hold: hold });
        Some(id)
    }

    fn drop_database(&mut self, id: u64) {
        if let Some(db) = self.dbs.remove(&id) {
            if let Some(o) = self.origins.get_mut(&db.origin) {
                if o.names.get(&db.name) == Some(&id) {
                    o.names.remove(&db.name);
                }
            }
        }
    }

    /// Goes on with the first request for the connections of a database, and then with the next ones.
    fn advance(&mut self, origin: &Rc<str>, name: &Name) {
        loop {
            let Some(at) = self.openings.iter().position(|o| o.origin == *origin && o.name == *name) else { return };
            let Opening { id, place, what, stage, .. } = self.openings[at];
            let db = self.database(origin, name);
            let old = db.and_then(|db| self.dbs.get(&db)).map_or(0, |db| db.version);
            let wanted = match what {
                Wanted::Version(v) => v,
                Wanted::Any => old.max(1),
                Wanted::Delete => 0,
            };
            let others: Vec<u64> = self.conns.iter().filter(|(_, c)| Some(c.db) == db).map(|(id, _)| *id).collect();
            let new = (what != Wanted::Delete).then_some(wanted);
            match stage {
                Stage::Upgrading { .. } => return,
                Stage::Waiting => {
                    if what != Wanted::Delete && wanted < old {
                        self.openings.remove(at);
                        self.push(place, Event::OpenFailed { opening: id, name: "VersionError" });
                        continue;
                    }
                    if what != Wanted::Delete && wanted == old {
                        self.openings.remove(at);
                        let conn = self.connect(place, db.expect("the database has a version"));
                        self.push(place, Event::Opened { opening: id, conn });
                        continue;
                    }
                    let mut told = 0;
                    for conn in &others {
                        let c = &self.conns[conn];
                        if !c.closing {
                            let to = c.place;
                            self.push(to, Event::VersionChange { conn: *conn, old, new, opening: id });
                            told += 1;
                        }
                    }
                    self.openings[at].stage = Stage::Told(told);
                }
                Stage::Told(0) if !others.is_empty() => {
                    self.openings[at].stage = Stage::Blocked;
                    self.push(place, Event::Blocked { opening: id, old, new });
                    return;
                }
                Stage::Told(1..) => return,
                Stage::Blocked if !others.is_empty() => return,
                Stage::Told(_) | Stage::Blocked => {
                    if what == Wanted::Delete {
                        self.openings.remove(at);
                        if let Some(db) = db {
                            self.drop_database(db);
                            self.changed.insert(origin.clone());
                        }
                        self.push(place, Event::Deleted { opening: id, old });
                        continue;
                    }
                    let Some(db) = db.or_else(|| self.make_database(origin, name, place.foreign)) else {
                        self.openings.remove(at);
                        self.push(place, Event::OpenFailed { opening: id, name: "QuotaExceededError" });
                        continue;
                    };
                    let conn = self.connect(place, db);
                    let tx = self.start_tx(place, conn, db, Mode::Upgrade, BTreeSet::new());
                    let d = self.dbs.get_mut(&db).expect("the database exists");
                    d.version = wanted;
                    self.txs.get_mut(&tx).expect("the transaction exists").log.push(Undo::Version(old));
                    self.openings[at].stage = Stage::Upgrading { tx, conn };
                    self.push(place, Event::Upgrade { opening: id, conn, tx, old, new: wanted });
                    return;
                }
            }
        }
    }

    fn connect(&mut self, place: Place, db: u64) -> u64 {
        let id = self.next();
        self.conns.insert(id, Conn { place, db, closing: false, txs: BTreeSet::new() });
        id
    }

    /// The request `opening` got the answer of one connection: the page dispatched its `versionchange` event, or the
    /// global scope of the connection went away.
    pub(crate) fn told(&mut self, opening: u64) {
        let Some(o) = self.openings.iter_mut().find(|o| o.id == opening) else { return };
        if let Stage::Told(n) = &mut o.stage {
            *n = n.saturating_sub(1);
            if *n == 0 {
                let (origin, name) = (o.origin.clone(), o.name.clone());
                self.advance(&origin, &name);
            }
        }
    }

    /// True if the connection is open: an event can go to it.
    pub(crate) fn is_open(&self, conn: u64) -> bool {
        self.conns.get(&conn).is_some_and(|c| !c.closing)
    }

    pub(crate) fn close(&mut self, place: &Place, conn: u64) {
        if let Some(c) = self.conns.get_mut(&conn).filter(|c| c.place.is(place)) {
            c.closing = true;
            self.end_connection(conn);
        }
    }

    /// Ends a connection that closes and that has no transaction.
    fn end_connection(&mut self, conn: u64) {
        let Some(c) = self.conns.get(&conn) else { return };
        if !c.closing || !c.txs.is_empty() {
            return;
        }
        let db = c.db;
        self.conns.remove(&conn);
        if let Some((origin, name)) = self.dbs.get(&db).map(|db| (db.origin.clone(), db.name.clone())) {
            self.advance(&origin, &name);
        }
    }

    // ---- Transactions ----

    fn start_tx(&mut self, place: Place, conn: u64, db: u64, mode: Mode, scope: BTreeSet<u64>) -> u64 {
        let id = self.next();
        let started = mode == Mode::Upgrade || self.dbs[&db].live.is_free(id, &scope, mode == Mode::Write);
        let tx = Tx {
            place,
            conn,
            db,
            mode,
            scope,
            state: if mode == Mode::Upgrade { TxState::Inactive } else { TxState::Active },
            started,
            waiting: VecDeque::new(),
            requests: VecDeque::new(),
            log: Log::default(),
            failing: false,
        };
        self.count.entry(place.page).or_default().0.add(place.foreign, tx.weight());
        self.dbs.get_mut(&db).expect("the database exists").live.add(id, &tx.scope, mode == Mode::Write);
        self.txs.insert(id, tx);
        self.conns.get_mut(&conn).expect("the connection exists").txs.insert(id);
        id
    }

    /// `transaction` of a connection of the caller. `scope` has the numbers of the object stores.
    pub(crate) fn transaction(&mut self, place: &Place, conn: u64, scope: &[u64], write: bool) -> Result<u64, CallError> {
        let db = match self.conns.get(&conn).filter(|c| c.place.is(place) && !c.closing) {
            Some(c) => c.db,
            None => return Err(("InvalidStateError", "The connection is closed")),
        };
        let d = &self.dbs[&db];
        if d.live.all().next().is_some_and(|t| self.txs[&t].mode == Mode::Upgrade) {
            return Err(("InvalidStateError", "An upgrade transaction runs"));
        }
        if scope.iter().any(|s| !d.stores.contains_key(s)) {
            return Err(("NotFoundError", "The database does not have the object store"));
        }
        if !self.count.entry(place.page).or_default().0.has_room(place.foreign, MAX_TRANSACTIONS) {
            return Err(TOO_MANY);
        }
        Ok(self.start_tx(*place, conn, db, if write { Mode::Write } else { Mode::Read }, scope.iter().copied().collect()))
    }

    /// Starts the transactions that waited for a transaction that ended. Two transactions with a common object store
    /// do not run at the same time if one of them writes. A transaction without a request ends at once, and others
    /// can wait for it: the list is a loop and no recursion, because a script selects the length of such a chain.
    fn start_free(&mut self) {
        while let Some(id) = self.free.pop_front() {
            let Some(t) = self.txs.get_mut(&id).filter(|t| !t.started) else { continue };
            if !self.dbs.get(&t.db).is_some_and(|d| d.live.is_free(id, &t.scope, t.mode == Mode::Write)) {
                continue;
            }
            t.started = true;
            let (place, requests) = (t.place, t.requests.clone());
            for request in requests {
                self.push(place, Event::Done { request, tx: id, result: None });
            }
            self.end_idle(id);
        }
    }

    /// Does the operation of the next request of a transaction.
    pub(crate) fn perform(&mut self, id: u64, fuel: &Fuel) -> Result<Answer, Failure> {
        let t = self.txs.get_mut(&id).ok_or("AbortError")?;
        let (op, _room) = t.waiting.pop_front().ok_or("AbortError")?;
        let d = self.dbs.get_mut(&t.db).ok_or("AbortError")?;
        d.run(op, &mut t.log, t.place.foreign, fuel)
    }

    /// The transaction of the caller with this number.
    fn tx_of(&mut self, place: &Place, id: u64) -> Option<&mut Tx> {
        self.txs.get_mut(&id).filter(|t| t.place.is(place))
    }

    /// The state of a transaction of the caller. `None`: the transaction is at its end.
    pub(crate) fn tx_state(&mut self, place: &Place, id: u64) -> Option<TxState> {
        self.tx_of(place, id).map(|t| t.state)
    }

    /// Changes the state of a transaction between active and inactive.
    pub(crate) fn set_active(&mut self, id: u64, active: bool) {
        if let Some(t) = self.txs.get_mut(&id).filter(|t| t.state != TxState::Committing) {
            t.state = if active { TxState::Active } else { TxState::Inactive };
        }
    }

    /// The checks before a request: the object store and the index exist, the transaction is active, and it can write.
    pub(crate) fn check(&mut self, place: &Place, id: u64, at: store::Source, write: bool) -> Result<(), CallError> {
        let Some((db, mode, state, scoped)) = self.tx_of(place, id).map(|t| (t.db, t.mode, t.state, t.mode == Mode::Upgrade || t.scope.contains(&at.store))) else { return Err(NOT_ACTIVE) };
        let there = self.dbs.get(&db).and_then(|d| d.stores.get(&at.store)).is_some_and(|s| at.index == 0 || s.indexes.contains_key(&at.index));
        if !there || !scoped {
            return Err(NOT_THERE);
        }
        if state != TxState::Active {
            return Err(NOT_ACTIVE);
        }
        if write && mode == Mode::Read {
            return Err(("ReadOnlyError", "The transaction is read-only"));
        }
        Ok(())
    }

    /// The memory of the database of a transaction, for the value of a record.
    pub(crate) fn memory(&self, id: u64) -> Option<Memory> {
        self.txs.get(&id).and_then(|t| self.dbs.get(&t.db)).map(|d| d.memory.clone())
    }

    /// The key path and the key generator of an object store of a transaction.
    pub(crate) fn key_source(&self, id: u64, store: u64) -> Option<(Option<record::KeyPath>, bool)> {
        self.txs.get(&id).and_then(|t| self.dbs.get(&t.db)).and_then(|d| d.stores.get(&store)).map(|s| (s.path.clone(), s.auto))
    }

    /// Makes a request of a transaction. The caller called `check`. The result is the number of the request. An
    /// upgrade transaction does the operation now.
    pub(crate) fn request(&mut self, id: u64, op: Op, fuel: &Fuel) -> Result<u64, CallError> {
        let request = self.next();
        let room = Charge::take(&self.waiting, op.key_bytes(), self.txs.get(&id).is_some_and(|t| t.place.foreign)).ok_or(NO_WAITING_ROOM)?;
        let Some(t) = self.txs.get_mut(&id) else { return Err(NOT_ACTIVE) };
        let place = t.place;
        let count = &mut self.count.entry(place.page).or_default().1;
        if !count.has_room(place.foreign, MAX_REQUESTS) {
            return Err(TOO_MANY);
        }
        count.add(place.foreign, 1);
        t.requests.push_back(request);
        let result = if t.mode == Mode::Upgrade {
            let result = match self.dbs.get_mut(&t.db) {
                Some(d) => d.run(op, &mut t.log, place.foreign, fuel),
                None => Err("AbortError"),
            };
            let size = result.as_ref().map_or(0, Answer::size);
            let room = Charge::take(&self.waiting, size, place.foreign);
            Some(Outcome { result: if room.is_some() { result } else { Err("QuotaExceededError") }, _room: room })
        } else {
            t.waiting.push_back((op, room));
            None
        };
        if t.started {
            self.push(place, Event::Done { request, tx: id, result });
        }
        Ok(request)
    }

    /// `commit`.
    pub(crate) fn commit(&mut self, place: &Place, id: u64) -> Result<(), CallError> {
        match self.tx_of(place, id) {
            None => Err(AT_END),
            Some(t) if t.state != TxState::Active => Err(("InvalidStateError", "The transaction is not active")),
            Some(t) => {
                t.state = TxState::Committing;
                self.settle(id);
                Ok(())
            }
        }
    }

    /// `abort` of a script.
    pub(crate) fn abort_call(&mut self, place: &Place, id: u64) -> Result<(), CallError> {
        match self.tx_of(place, id) {
            Some(t) if t.state != TxState::Committing => {
                self.abort(id, None);
                Ok(())
            }
            _ => Err(AT_END),
        }
    }

    /// The events of a request of a transaction start now: the request does not wait any more.
    /// False: the transaction aborted.
    pub(crate) fn begin_done(&mut self, id: u64, request: u64) -> bool {
        let Some(t) = self.txs.get_mut(&id) else { return false };
        if t.requests.front() == Some(&request) {
            t.requests.pop_front();
            self.count.entry(t.place.page).or_default().1.add(t.place.foreign, -1);
        }
        self.set_active(id, true);
        true
    }

    /// Ends a transaction without an error if nothing can come from it: it has no request, and no script can make
    /// one.
    pub(crate) fn settle(&mut self, id: u64) {
        self.end_idle(id);
        self.start_free();
    }

    fn end_idle(&mut self, id: u64) {
        let Some(t) = self.txs.get(&id) else { return };
        if t.state == TxState::Active || !t.started || t.failing || !t.requests.is_empty() {
            return;
        }
        let t = self.txs.remove(&id).expect("the transaction exists");
        self.push(t.place, Event::Finish { tx: id, abort: None });
        if !t.log.is_empty() {
            if let Some(d) = self.dbs.get(&t.db) {
                self.changed.insert(d.origin.clone());
            }
        }
        self.end_tx(id, &t, false);
    }

    /// Aborts a transaction: its changes go back, each request that waits gets an error, and then the transaction
    /// gets its `abort` event.
    pub(crate) fn abort(&mut self, id: u64, name: Option<Failure>) {
        let Some(mut t) = self.txs.remove(&id) else { return };
        if let Some(d) = self.dbs.get_mut(&t.db) {
            d.roll_back(std::mem::take(&mut t.log));
        }
        // The events of the requests of a transaction that started are in the queue: they give an `AbortError` now.
        if !t.started {
            for request in &t.requests {
                self.push(t.place, Event::Done { request: *request, tx: id, result: None });
            }
        }
        self.push(t.place, Event::Finish { tx: id, abort: Some(name) });
        self.end_tx(id, &t, true);
        self.start_free();
    }

    /// The work after the end of a transaction.
    fn end_tx(&mut self, id: u64, t: &Tx, aborted: bool) {
        if let Some(d) = self.dbs.get_mut(&t.db) {
            d.live.remove(id, &t.scope, t.mode == Mode::Write);
        }
        if let Some((txs, requests)) = self.count.get_mut(&t.place.page) {
            txs.add(t.place.foreign, -t.weight());
            requests.add(t.place.foreign, -(t.requests.len() as isize));
        }
        if let Some(c) = self.conns.get_mut(&t.conn) {
            c.txs.remove(&id);
            c.closing |= aborted && t.mode == Mode::Upgrade;
        }
        if t.mode == Mode::Upgrade {
            if let Some(at) = self.openings.iter().position(|o| matches!(o.stage, Stage::Upgrading { tx, .. } if tx == id)) {
                let o = self.openings.remove(at);
                let conn = t.conn;
                self.push(o.place, if aborted { Event::OpenFailed { opening: o.id, name: "AbortError" } } else { Event::Opened { opening: o.id, conn } });
            }
            // The database of the upgrade was new.
            if self.dbs.get(&t.db).is_some_and(|d| d.version == 0) {
                self.conns.remove(&t.conn);
                let (origin, name) = { let d = &self.dbs[&t.db]; (d.origin.clone(), d.name.clone()) };
                self.drop_database(t.db);
                self.advance(&origin, &name);
                return;
            }
        }
        self.end_connection(t.conn);
        if let Some(d) = self.dbs.get(&t.db) {
            self.free.extend(d.live.next(id, &t.scope, t.mode == Mode::Write));
        }
        if t.mode == Mode::Upgrade {
            if let Some((origin, name)) = self.dbs.get(&t.db).map(|d| (d.origin.clone(), d.name.clone())) {
                self.advance(&origin, &name);
            }
        }
    }

    // ---- The changes of an upgrade transaction ----

    /// The database and the log of an upgrade transaction of the caller that is active.
    fn upgrade(&mut self, place: &Place, id: u64) -> Result<(&mut Database, &mut Log), CallError> {
        let t = self.txs.get_mut(&id).filter(|t| t.place.is(place));
        let Some(t) = t else { return Err(NOT_ACTIVE) };
        if t.mode != Mode::Upgrade {
            return Err(NO_UPGRADE);
        }
        if t.state != TxState::Active {
            return Err(NOT_ACTIVE);
        }
        let d = self.dbs.get_mut(&t.db).ok_or(NO_UPGRADE)?;
        Ok((d, &mut t.log))
    }

    pub(crate) fn make_store(&mut self, place: &Place, tx: u64, name: Name, path: Option<record::KeyPath>, auto: bool) -> Result<u64, CallError> {
        let id = self.next();
        let (d, log) = self.upgrade(place, tx)?;
        if d.stores.len() >= MAX_STORES {
            return Err(("QuotaExceededError", "The database has too many object stores"));
        }
        if d.stores.values().any(|s| s.name == name) {
            return Err(("ConstraintError", "The database has an object store with this name"));
        }
        let hold = d.memory.thing(&name, path.as_ref(), place.foreign).ok_or(NO_ROOM)?;
        d.stores.insert(id, Store::new(name, path, auto, hold));
        log.push(Undo::StoreMade(id));
        Ok(id)
    }

    pub(crate) fn delete_store(&mut self, place: &Place, tx: u64, store: u64) -> Result<(), CallError> {
        let (d, log) = self.upgrade(place, tx)?;
        let old = d.stores.remove(&store).ok_or(NOT_THERE)?;
        log.push(Undo::StoreGone(store, Box::new(old)));
        Ok(())
    }

    pub(crate) fn rename_store(&mut self, place: &Place, tx: u64, store: u64, name: Name) -> Result<(), CallError> {
        let (d, log) = self.upgrade(place, tx)?;
        if d.stores.iter().any(|(id, s)| *id != store && s.name == name) {
            return Err(("ConstraintError", "The database has an object store with this name"));
        }
        let memory = d.memory.clone();
        let s = d.stores.get_mut(&store).ok_or(NOT_THERE)?;
        let hold = memory.thing(&name, s.path.as_ref(), place.foreign).ok_or(NO_ROOM)?;
        log.push(Undo::StoreName(store, std::mem::replace(&mut s.name, name), std::mem::replace(&mut s._hold, hold)));
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn make_index(&mut self, place: &Place, tx: u64, store: u64, name: Name, path: record::KeyPath, unique: bool, multi: bool, fuel: &Fuel) -> Result<u64, CallError> {
        let id = self.next();
        let (d, log) = self.upgrade(place, tx)?;
        let s = d.stores.get(&store).ok_or(NOT_THERE)?;
        if s.indexes.len() >= MAX_INDEXES {
            return Err(("QuotaExceededError", "The object store has too many indexes"));
        }
        if s.indexes.values().any(|i| i.name == name) {
            return Err(("ConstraintError", "The object store has an index with this name"));
        }
        let hold = d.memory.thing(&name, Some(&path), place.foreign).ok_or(NO_ROOM)?;
        let failed = d.make_index(hold, store, id, name, path, unique, multi, place.foreign, fuel).err();
        log.push(Undo::IndexMade { store, index: id });
        if let Some(name) = failed {
            self.txs.get_mut(&tx).expect("the transaction exists").failing = true;
            self.push(*place, Event::Fail { tx, name });
        }
        Ok(id)
    }

    pub(crate) fn delete_index(&mut self, place: &Place, tx: u64, store: u64, index: u64) -> Result<(), CallError> {
        let (d, log) = self.upgrade(place, tx)?;
        let old = d.stores.get_mut(&store).and_then(|s| s.indexes.remove(&index)).ok_or(NOT_THERE)?;
        log.push(Undo::IndexGone { store, index, old: Box::new(old) });
        Ok(())
    }

    pub(crate) fn rename_index(&mut self, place: &Place, tx: u64, store: u64, index: u64, name: Name) -> Result<(), CallError> {
        let (d, log) = self.upgrade(place, tx)?;
        let memory = d.memory.clone();
        let s = d.stores.get_mut(&store).ok_or(NOT_THERE)?;
        if s.indexes.iter().any(|(id, i)| *id != index && i.name == name) {
            return Err(("ConstraintError", "The object store has an index with this name"));
        }
        let i = s.indexes.get_mut(&index).ok_or(NOT_THERE)?;
        let hold = memory.thing(&name, Some(&i.path), place.foreign).ok_or(NO_ROOM)?;
        log.push(Undo::IndexName { store, index, old: std::mem::replace(&mut i.name, name), hold: std::mem::replace(&mut i._hold, hold) });
        Ok(())
    }

    /// The object stores of the database of a connection.
    pub(crate) fn schema(&self, conn: u64) -> Option<(&Database, u64)> {
        self.conns.get(&conn).and_then(|c| self.dbs.get(&c.db)).map(|d| (d, d.version))
    }

    // ---- The end of a global scope ----

    /// The global scope `doc` of a page went away, or all of them (`None`). Its requests, its transactions, and
    /// its connections end, and nothing tells it.
    pub(crate) fn forget(&mut self, page: u64, doc: Option<u64>) {
        let gone = |p: &Place| p.page == page && doc.is_none_or(|d| p.home.doc == d);
        let mut touched: Vec<(Rc<str>, Name)> = Vec::new();
        self.openings.retain(|o| {
            let stays = !gone(&o.place) || matches!(o.stage, Stage::Upgrading { .. });
            if !stays {
                touched.push((o.origin.clone(), o.name.clone()));
            }
            stays
        });
        let txs: Vec<u64> = self.txs.iter().filter(|(_, t)| gone(&t.place)).map(|(id, _)| *id).collect();
        for id in txs {
            self.abort(id, None);
        }
        let conns: Vec<u64> = self.conns.iter().filter(|(_, c)| gone(&c.place)).map(|(id, _)| *id).collect();
        for id in conns {
            if let Some(c) = self.conns.get_mut(&id) {
                c.closing = true;
            }
            self.end_connection(id);
        }
        // The answers of the events that do not come. An answer can give other global scopes an event.
        let mut answers = Vec::new();
        for queue in self.events.get_mut(&page).into_iter().flat_map(|e| e.queues.values_mut()) {
            queue.retain(|(_, place, event)| {
                if gone(place) {
                    if let Event::VersionChange { opening, .. } = event {
                        answers.push(*opening);
                    }
                    return false;
                }
                true
            });
        }
        if doc.is_none() {
            self.events.remove(&page);
            self.count.remove(&page);
        }
        for opening in answers {
            self.told(opening);
        }
        for (origin, name) in touched {
            self.advance(&origin, &name);
        }
    }

    fn remove_origin(&mut self, origin: &str) {
        let Some(o) = self.origins.get_mut(origin) else { return };
        // The names go first: a request that waits for the end of a connection then makes a new database, and it gets
        // no connection to a database that goes away.
        let dbs: Vec<u64> = std::mem::take(&mut o.names).into_values().collect();
        for db in dbs {
            let conns: Vec<u64> = self.conns.iter().filter(|(_, c)| c.db == db).map(|(id, _)| *id).collect();
            for id in conns {
                let (place, txs, open) = { let c = &self.conns[&id]; (c.place, c.txs.clone(), !c.closing) };
                for tx in txs {
                    self.abort(tx, Some("AbortError"));
                }
                if open && self.conns.contains_key(&id) {
                    self.push(place, Event::Closed { conn: id });
                }
                self.conns.remove(&id);
            }
            if let Some((origin, name)) = self.dbs.get(&db).map(|d| (d.origin.clone(), d.name.clone())) {
                self.drop_database(db);
                self.advance(&origin, &name);
            }
        }
    }
}

/// The global scope of the caller, and the key of its databases: the origin. `None`: the origin is opaque, so the
/// document has no databases. The local files of the top frame share one key, as for `localStorage`.
pub(crate) fn place(c: &crate::page::Core, foreign: bool) -> (Place, Option<String>) {
    let home = Home { doc: c.doc_id, frame: c.frame_id, worker: c.worker_id };
    let key = match &c.origin {
        DocOrigin::Tuple(text) => Some(text.clone()),
        DocOrigin::Opaque(_) if c.frame_id == 0 && c.worker_id == 0 && !c.sandbox.origin && c.origin_url().starts_with("file:") => Some("file://".to_string()),
        DocOrigin::Opaque(_) => None,
    };
    (Place { page: c.idb.page, home, foreign }, key)
}

impl crate::page::Core {
    /// True if the worker `id` has work of a database: the page does not end it.
    pub(crate) fn databases_hold_worker(&self, id: u32) -> bool {
        self.idb.databases.state().held_by_worker(self.idb.page, id)
    }

    /// The global scope `doc` went away.
    pub(crate) fn forget_databases(&mut self, doc: u64) {
        self.idb.databases.state().forget(self.idb.page, Some(doc));
    }

    /// Each global scope of the page went away.
    pub(crate) fn clear_databases(&mut self) {
        self.idb.fresh.clear();
        self.idb.databases.state().forget(self.idb.page, None);
    }
}

impl Page {
    /// The databases of IndexedDB that the page uses. A page starts with databases of its own.
    pub fn databases(&self) -> &Databases {
        &self.c.idb.databases
    }

    /// Gives the page the databases of IndexedDB. More than one page can have the same databases: a clone of the
    /// handle. Call it before the first navigation.
    pub fn set_databases(&mut self, databases: Databases) {
        self.c.idb = Attachment::new(databases);
    }

    /// True if an event of a database waits for this page. An operation of another page with the same databases can
    /// make it: a host that shares the databases calls `pump` for each page whose answer is true.
    pub fn has_database_events(&self) -> bool {
        self.c.idb.databases.state().has_events(self.c.idb.page)
    }

    /// Gives the events of the databases to their global scopes: one task for each event. An event that a task of
    /// this call makes comes in this call too, up to a number of tasks. A worker in a task that runs in slices
    /// gets its events after the task.
    pub(crate) fn run_databases(&mut self) {
        let page = self.c.idb.page;
        if !self.has_database_events() {
            return;
        }
        let long = self.long_workers();
        let mut steps = 0;
        for _ in 0..MAX_TASKS {
            if steps > MAX_STEPS {
                break;
            }
            let next = {
                let mut s = self.c.idb.databases.state();
                s.events.get_mut(&page).and_then(|events| events.pop(&long))
            };
            let Some((place, event)) = next else { break };
            let home = place.home;
            let told = if let Event::VersionChange { opening, .. } = &event { Some(*opening) } else { None };
            let tx = match &event {
                Event::Done { tx, .. } | Event::Fail { tx, .. } | Event::Upgrade { tx, .. } => Some(*tx),
                _ => None,
            };
            let run = move |page: &mut Page| {
                if page.c.doc_id != home.doc || page.c.dead {
                    return None;
                }
                let done = page.task(move |vm| crate::js::idb::deliver(vm, event));
                Some((done, page.dom.steps))
            };
            // A worker that ended runs no more tasks.
            let done = if home.worker == 0 {
                self.in_frame(home.frame, run)
            } else if self.c.workers.rec(home.worker).is_some_and(|r| r.life == Life::Running) {
                self.in_worker(home.worker, run)
            } else {
                self.c.forget_databases(home.doc);
                None
            };
            let (done, used) = done.flatten().unwrap_or((None, 0));
            steps += used;
            let mut s = self.c.idb.databases.state();
            if done.is_none() {
                // The page stopped the task: the transaction cannot go on.
                if let Some(tx) = tx {
                    s.abort(tx, Some("AbortError"));
                }
            }
            // The request that waits for the event goes on in each case.
            if let Some(opening) = told {
                s.told(opening);
            }
        }
        self.report_databases();
    }

    /// Tells the host which databases changed.
    pub(crate) fn report_databases(&mut self) {
        let mut s = self.c.idb.databases.state();
        if s.has_changes() {
            let origins = s.take_changes();
            drop(s);
            self.events.extend(origins.into_iter().map(|origin| crate::navigate::PageEvent::DatabasesChanged { origin }));
        }
    }
}
