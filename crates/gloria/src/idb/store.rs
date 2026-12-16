//! The data of a database: the object stores, the indexes, and the records, with the operations and the undo list
//! of a transaction (Indexed Database API 3.0, section 2 and section 6).

use super::key::{Key, Range};
use super::record::{Clone as Text, KeyPath};
use crate::budget::{Budget, Charge};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Bound;
use std::rc::Rc;

/// The name of a database, of an object store, or of an index: code units, in the order of the standard.
pub(crate) type Name = Rc<[u16]>;

/// The name of the exception that ends an operation.
pub(crate) type Failure = &'static str;

/// The bytes that a record and an entry of an index count in the budgets in addition to their keys and values.
const RECORD_BYTES: usize = 128;
const ENTRY_BYTES: usize = 64;
/// The bytes that a database, an object store, and an index count in addition to the name and the key path.
const THING_BYTES: usize = 256;
/// The largest number of a key generator.
const MAX_GENERATED: u64 = 1 << 53;

/// A part of the two budgets: the quota of the origin, and the limit of all databases.
pub(crate) struct Hold(#[allow(dead_code)] Charge, #[allow(dead_code)] Charge);

/// The two budgets of the databases of an origin.
#[derive(Clone)]
pub(crate) struct Memory {
    pub(crate) origin: Rc<Budget>,
    pub(crate) all: Rc<Budget>,
}

impl Memory {
    pub(crate) fn take(&self, bytes: usize, foreign: bool) -> Option<Hold> {
        Some(Hold(Charge::take(&self.origin, bytes, false)?, Charge::take(&self.all, bytes, foreign)?))
    }

    /// The part of a database, of an object store, or of an index without records.
    pub(crate) fn thing(&self, name: &Name, path: Option<&KeyPath>, foreign: bool) -> Option<Rc<Hold>> {
        let path = match path {
            None => 0,
            Some(KeyPath::One(p)) => p.len(),
            Some(KeyPath::Many(list)) => list.iter().map(|p| p.len() + size_of::<String>()).sum(),
        };
        self.take(THING_BYTES + name.len() * 2 + path, foreign).map(Rc::new)
    }
}

/// The value of a record: the text and the buffers of the structured clone (`super::record`).
pub(crate) struct Data {
    pub(crate) text: String,
    pub(crate) buffers: Vec<Rc<[u8]>>,
    /// The part of the value in the budgets, and the part of the entries of the indexes.
    _hold: Hold,
    _entries: Option<Hold>,
}

impl Data {
    /// `None`: the budgets have no room.
    pub(crate) fn new(text: String, buffers: Vec<Rc<[u8]>>, memory: &Memory, foreign: bool) -> Option<Data> {
        let hold = memory.take(text.len() + buffers.iter().map(|b| b.len()).sum::<usize>() + RECORD_BYTES, foreign)?;
        Some(Data { text, buffers, _hold: hold, _entries: None })
    }

    /// The steps of one read of the value.
    pub(crate) fn steps(&self) -> u64 {
        self.text.len() as u64 / 64 + 1
    }

    fn keys(&self, path: &KeyPath, multi: bool) -> Vec<Key> {
        Text::new(&self.text, &self.buffers).map_or_else(Vec::new, |t| t.index_keys(path, multi))
    }
}

#[derive(Clone)]
pub(crate) struct Index {
    pub(crate) name: Name,
    pub(crate) path: KeyPath,
    pub(crate) unique: bool,
    pub(crate) multi: bool,
    /// The key of the index and the key of the record.
    pub(crate) entries: BTreeSet<(Key, Key)>,
    /// The part of the name and of the key path.
    pub(crate) _hold: Rc<Hold>,
    /// The part of the entries of the records that were there before the index.
    _entries: Option<Rc<Hold>>,
}

impl Index {
    /// The first entry with a key, and the other entries with this key.
    fn same(&self, key: &Key) -> impl Iterator<Item = &(Key, Key)> {
        self.entries.range((key.clone(), Key::least())..=(key.clone(), Key::most()))
    }
}

#[derive(Clone)]
pub(crate) struct Store {
    pub(crate) name: Name,
    pub(crate) path: Option<KeyPath>,
    pub(crate) auto: bool,
    /// The next number of the key generator.
    pub(crate) next_key: u64,
    pub(crate) _hold: Rc<Hold>,
    pub(crate) records: BTreeMap<Key, Rc<Data>>,
    pub(crate) indexes: BTreeMap<u64, Index>,
}

/// One change of a transaction, as the abort takes it back.
#[derive(Clone)]
pub(crate) enum Undo {
    /// `hold` is the part of the key of a new record.
    Record { store: u64, key: Key, old: Option<Rc<Data>>, _hold: Option<Rc<Hold>> },
    Generator { store: u64, old: u64 },
    Cleared { store: u64, records: BTreeMap<Key, Rc<Data>>, entries: BTreeMap<u64, BTreeSet<(Key, Key)>> },
    StoreMade(u64),
    StoreGone(u64, Box<Store>),
    StoreName(u64, Name, Rc<Hold>),
    IndexMade { store: u64, index: u64 },
    IndexGone { store: u64, index: u64, old: Box<Index> },
    IndexName { store: u64, index: u64, old: Name, hold: Rc<Hold> },
    Version(u64),
}

/// The changes of a transaction, in their order.
#[derive(Clone, Default)]
pub(crate) struct Log {
    changes: Vec<Undo>,
    /// The records that `changes` has since the last change of another kind: the abort needs only the first value.
    touched: HashSet<(u64, Key)>,
}

impl Log {
    pub(crate) fn push(&mut self, change: Undo) {
        if let Undo::Record { store, key, .. } = &change {
            if !self.touched.insert((*store, key.clone())) {
                return;
            }
        } else if !matches!(change, Undo::Generator { .. }) {
            self.touched.clear();
        }
        self.changes.push(change);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }
}

/// An operation that a request does.
pub(crate) enum Op {
    Put { store: u64, data: Data, key: Option<Key>, overwrite: bool },
    Delete { store: u64, range: Range },
    Clear { store: u64 },
    Get { at: Source, range: Range, what: What },
    GetAll { at: Source, range: Range, what: What, direction: Direction, count: usize },
    Count { at: Source, range: Range },
    Cursor { at: Source, range: Range, direction: Direction, from: Position, count: usize, what: What },
    /// The request ends with this error: the budgets have no room for a value.
    Fail(Failure),
}

/// An object store, or an index of it (`index` is not 0).
#[derive(Clone, Copy)]
pub(crate) struct Source {
    pub(crate) store: u64,
    pub(crate) index: u64,
}

/// What a read gives of a record.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum What {
    Value,
    Key,
    Record,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Direction {
    Next,
    NextUnique,
    Prev,
    PrevUnique,
}

/// Where a cursor is, and where it goes.
#[derive(Default)]
pub(crate) struct Position {
    /// The key and the key of the record of the cursor now.
    pub(crate) now: Option<(Key, Key)>,
    /// The key, and the key of the record, that a script gave to `continue` and to `continuePrimaryKey`.
    pub(crate) key: Option<Key>,
    pub(crate) primary: Option<Key>,
}

/// A record that a read found: the key, the key of the record, and the value.
pub(crate) type Row = (Key, Key, Option<Rc<Data>>);

/// The result of a request.
pub(crate) enum Answer {
    Nothing,
    Number(f64),
    Key(Key),
    Value(Rc<Data>),
    Keys(Vec<Key>),
    Values(Vec<Rc<Data>>),
    Records(Vec<Row>),
    Cursor(Option<Row>),
}

impl Answer {
    /// The bytes of a list, without the keys and the values.
    pub(crate) fn size(&self) -> usize {
        match self {
            Answer::Keys(l) => l.len() * size_of::<Row>(),
            Answer::Values(l) => l.len() * size_of::<Row>(),
            Answer::Records(l) => l.len() * size_of::<Row>(),
            _ => 0,
        }
    }
}

/// The live transactions of a database. A number is larger than the number of each transaction before it.
#[derive(Clone, Default)]
pub(crate) struct Live {
    all: BTreeSet<u64>,
    /// The transactions of each object store: the ones that only read, and the ones that write.
    stores: HashMap<u64, [BTreeSet<u64>; 2]>,
}

impl Live {
    pub(crate) fn all(&self) -> impl Iterator<Item = u64> + '_ {
        self.all.iter().copied()
    }

    pub(crate) fn add(&mut self, id: u64, scope: &BTreeSet<u64>, write: bool) {
        self.all.insert(id);
        for s in scope {
            self.stores.entry(*s).or_default()[write as usize].insert(id);
        }
    }

    pub(crate) fn remove(&mut self, id: u64, scope: &BTreeSet<u64>, write: bool) {
        self.all.remove(&id);
        for s in scope {
            if let Some(sets) = self.stores.get_mut(s) {
                sets[write as usize].remove(&id);
                if sets.iter().all(BTreeSet::is_empty) {
                    self.stores.remove(s);
                }
            }
        }
    }

    /// True if no transaction before `id` has an object store of the scope, or if both only read it.
    pub(crate) fn is_free(&self, id: u64, scope: &BTreeSet<u64>, write: bool) -> bool {
        let before = |set: &BTreeSet<u64>| set.first().is_some_and(|first| *first < id);
        scope.iter().filter_map(|s| self.stores.get(s)).all(|[read, written]| !before(written) && !(write && before(read)))
    }

    /// The transactions that can start after the end of a transaction with this scope.
    pub(crate) fn next(&self, scope: &BTreeSet<u64>, write: bool) -> BTreeSet<u64> {
        let mut out = BTreeSet::new();
        for [read, written] in scope.iter().filter_map(|s| self.stores.get(s)) {
            let writer = written.first().copied();
            out.extend(writer);
            // The end of a transaction that read changes nothing for the others that read.
            if write {
                out.extend(read.range(..writer.unwrap_or(u64::MAX)));
            }
        }
        out
    }
}

#[derive(Clone)]
pub(crate) struct Database {
    pub(crate) origin: Rc<str>,
    pub(crate) name: Name,
    /// 0: an `open` makes the database now, and its transaction is not at its end.
    pub(crate) version: u64,
    pub(crate) stores: BTreeMap<u64, Store>,
    pub(crate) live: Live,
    pub(crate) memory: Memory,
    pub(crate) _hold: Rc<Hold>,
}

/// The bounds of a search: the key and the key of the record.
type Pair = (Key, Key);

impl Database {
    pub(crate) fn store(&mut self, id: u64) -> Result<&mut Store, Failure> {
        self.stores.get_mut(&id).ok_or("InvalidStateError")
    }

    /// Takes the changes of a transaction back.
    pub(crate) fn roll_back(&mut self, log: Log) {
        for change in log.changes.into_iter().rev() {
            match change {
                Undo::Record { store, key, old, .. } => {
                    if let Some(s) = self.stores.get_mut(&store) {
                        s.remove(&key);
                        if let Some(old) = old {
                            s.insert(key, old);
                        }
                    }
                }
                Undo::Generator { store, old } => {
                    if let Some(s) = self.stores.get_mut(&store) {
                        s.next_key = old;
                    }
                }
                Undo::Cleared { store, records, entries } => {
                    if let Some(s) = self.stores.get_mut(&store) {
                        s.records = records;
                        for (id, entries) in entries {
                            if let Some(i) = s.indexes.get_mut(&id) {
                                i.entries = entries;
                            }
                        }
                    }
                }
                Undo::StoreMade(id) => {
                    self.stores.remove(&id);
                }
                Undo::StoreGone(id, store) => {
                    self.stores.insert(id, *store);
                }
                Undo::StoreName(id, name, hold) => {
                    if let Some(s) = self.stores.get_mut(&id) {
                        s.name = name;
                        s._hold = hold;
                    }
                }
                Undo::IndexMade { store, index } => {
                    if let Some(s) = self.stores.get_mut(&store) {
                        s.indexes.remove(&index);
                    }
                }
                Undo::IndexGone { store, index, old } => {
                    if let Some(s) = self.stores.get_mut(&store) {
                        s.indexes.insert(index, *old);
                    }
                }
                Undo::IndexName { store, index, old, hold } => {
                    if let Some(i) = self.stores.get_mut(&store).and_then(|s| s.indexes.get_mut(&index)) {
                        i.name = old;
                        i._hold = hold;
                    }
                }
                Undo::Version(version) => self.version = version,
            }
        }
    }

    /// Makes an index and its entries for the records that exist. `ConstraintError`: two records have the same key
    /// in a unique index.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn make_index(&mut self, hold: Rc<Hold>, store: u64, id: u64, name: Name, path: KeyPath, unique: bool, multi: bool, foreign: bool) -> Result<(), Failure> {
        let memory = self.memory.clone();
        let s = self.store(store)?;
        let mut index = Index { name, path, unique, multi, entries: BTreeSet::new(), _hold: hold, _entries: None };
        let mut bytes = 0;
        let mut twice = false;
        for (primary, data) in &s.records {
            for key in data.keys(&index.path, multi) {
                twice |= unique && index.same(&key).next().is_some();
                bytes += key.bytes().len() + primary.bytes().len() + ENTRY_BYTES;
                index.entries.insert((key, primary.clone()));
            }
        }
        let hold = memory.take(bytes, foreign);
        let failure = if twice { Some("ConstraintError") } else if hold.is_none() { Some("QuotaExceededError") } else { None };
        if failure.is_some() {
            index.entries.clear();
        }
        index._entries = hold.map(Rc::new);
        s.indexes.insert(id, index);
        failure.map_or(Ok(()), Err)
    }

    /// The steps of an operation (`Vm::tick`): the records that it can read, and the bytes of the value.
    pub(crate) fn steps(&self, op: &Op) -> u64 {
        let size = |store: &u64| self.stores.get(store).map_or(0, |s| s.records.len() as u64);
        let part = |at: &Source, range: &Range| {
            let s = self.stores.get(&at.store);
            let all = if at.index == 0 { size(&at.store) } else { s.and_then(|s| s.indexes.get(&at.index)).map_or(0, |i| i.entries.len() as u64) };
            if at.index == 0 && range.is_one() { 1 } else { all }
        };
        1 + match op {
            Op::Put { store, data, .. } => data.steps() * (1 + self.stores.get(store).map_or(0, |s| s.indexes.len() as u64)),
            Op::Delete { store, range } => part(&Source { store: *store, index: 0 }, range),
            Op::Clear { .. } | Op::Get { .. } | Op::Fail(_) => 0,
            Op::GetAll { at, range, count, .. } => part(at, range).min(*count as u64),
            Op::Count { at, range } => part(at, range),
            Op::Cursor { at, range, count, .. } => if *count > 1 { part(at, range).min(*count as u64) } else { 0 },
        }
    }

    /// Does an operation. An operation that fails changes nothing.
    pub(crate) fn run(&mut self, op: Op, log: &mut Log, foreign: bool) -> Result<Answer, Failure> {
        let memory = self.memory.clone();
        match op {
            Op::Fail(name) => Err(name),
            Op::Put { store, data, key, overwrite } => self.store(store)?.put(store, data, key, overwrite, log, &memory, foreign).map(Answer::Key),
            Op::Delete { store, range } => {
                let s = self.store(store)?;
                let Some(bounds) = key_bounds(&range) else { return Ok(Answer::Nothing) };
                let keys: Vec<Key> = s.records.range(bounds).map(|(k, _)| k.clone()).collect();
                for key in keys {
                    let old = s.remove(&key);
                    log.push(Undo::Record { store, key, old, _hold: None });
                }
                Ok(Answer::Nothing)
            }
            Op::Clear { store } => {
                let s = self.store(store)?;
                if !s.records.is_empty() {
                    let entries = s.indexes.iter_mut().map(|(id, i)| (*id, std::mem::take(&mut i.entries))).collect();
                    log.push(Undo::Cleared { store, records: std::mem::take(&mut s.records), entries });
                }
                Ok(Answer::Nothing)
            }
            Op::Get { at, range, what } => {
                let s = self.store(at.store)?;
                let Some(row) = s.step(at.index, &range, Direction::Next, &Position::default())? else { return Ok(Answer::Nothing) };
                Ok(if what == What::Key { Answer::Key(row.1) } else { s.records.get(&row.1).cloned().map_or(Answer::Nothing, Answer::Value) })
            }
            Op::GetAll { at, range, what, direction, count } => {
                let s = self.store(at.store)?;
                let rows = s.rows(at.index, &range, direction, count)?;
                let data = |primary: &Key| s.records.get(primary).cloned();
                Ok(match what {
                    What::Key => Answer::Keys(rows.into_iter().map(|r| r.1).collect()),
                    What::Value => Answer::Values(rows.into_iter().filter_map(|r| data(&r.1)).collect()),
                    What::Record => Answer::Records(rows.into_iter().map(|(k, p)| { let d = data(&p); (k, p, d) }).collect()),
                })
            }
            Op::Count { at, range } => {
                let s = self.store(at.store)?;
                let count = if at.index == 0 {
                    key_bounds(&range).map_or(0, |b| s.records.range(b).count())
                } else {
                    pair_bounds(&range).map_or(0, |b| s.index(at.index).map_or(0, |i| i.entries.range(b).count()))
                };
                Ok(Answer::Number(count as f64))
            }
            Op::Cursor { at, range, direction, from, count, what } => {
                let s = self.store(at.store)?;
                let mut row = None;
                let mut from = from;
                for _ in 0..count {
                    row = s.step(at.index, &range, direction, &from)?;
                    if row.is_none() {
                        break;
                    }
                    from = Position { now: row.clone(), key: None, primary: None };
                }
                Ok(Answer::Cursor(row.map(|(k, p)| {
                    let data = if what == What::Key { None } else { s.records.get(&p).cloned() };
                    (k, p, data)
                })))
            }
        }
    }
}

impl Store {
    pub(crate) fn new(name: Name, path: Option<KeyPath>, auto: bool, hold: Rc<Hold>) -> Store {
        Store { name, path, auto, _hold: hold, next_key: 1, records: BTreeMap::new(), indexes: BTreeMap::new() }
    }

    fn index(&self, id: u64) -> Result<&Index, Failure> {
        self.indexes.get(&id).ok_or("InvalidStateError")
    }

    fn remove(&mut self, key: &Key) -> Option<Rc<Data>> {
        let old = self.records.remove(key)?;
        for i in self.indexes.values_mut() {
            for k in old.keys(&i.path, i.multi) {
                i.entries.remove(&(k, key.clone()));
            }
        }
        Some(old)
    }

    /// Puts a record whose keys in the indexes were checked already.
    pub(crate) fn insert(&mut self, key: Key, data: Rc<Data>) {
        for i in self.indexes.values_mut() {
            for k in data.keys(&i.path, i.multi) {
                i.entries.insert((k, key.clone()));
            }
        }
        self.records.insert(key, data);
    }

    #[allow(clippy::too_many_arguments)]
    fn put(&mut self, id: u64, mut data: Data, key: Option<Key>, overwrite: bool, log: &mut Log, memory: &Memory, foreign: bool) -> Result<Key, Failure> {
        let mut next_key = self.next_key;
        let key = match key {
            Some(key) => {
                // A number that is not smaller than the number of the key generator moves the key generator.
                if let Some(n) = key.as_number().filter(|n| self.auto && *n >= next_key as f64) {
                    next_key = (n as u64).min(MAX_GENERATED) + 1;
                }
                key
            }
            None => {
                if next_key > MAX_GENERATED {
                    return Err("ConstraintError");
                }
                if let Some(KeyPath::One(path)) = &self.path {
                    let text = Text::new(&data.text, &data.buffers).and_then(|t| t.with_key(path, next_key as f64)).ok_or("DataError")?;
                    data.text = text;
                }
                next_key += 1;
                Key::number((next_key - 1) as f64)
            }
        };
        if !overwrite && self.records.contains_key(&key) {
            return Err("ConstraintError");
        }
        // The keys for the indexes. The entries of the record that goes away do not count.
        let mut bytes = key.bytes().len();
        for i in self.indexes.values() {
            for k in data.keys(&i.path, i.multi) {
                if i.unique && i.same(&k).any(|(_, primary)| *primary != key) {
                    return Err("ConstraintError");
                }
                bytes += k.bytes().len() + key.bytes().len() + ENTRY_BYTES;
            }
        }
        data._entries = Some(memory.take(bytes, foreign).ok_or("QuotaExceededError")?);
        let hold = memory.take(key.bytes().len() + ENTRY_BYTES, foreign).ok_or("QuotaExceededError")?;
        if next_key != self.next_key {
            log.push(Undo::Generator { store: id, old: self.next_key });
            self.next_key = next_key;
        }
        let old = self.remove(&key);
        log.push(Undo::Record { store: id, key: key.clone(), old, _hold: Some(Rc::new(hold)) });
        self.insert(key.clone(), Rc::new(data));
        Ok(key)
    }

    /// The first pair in the bounds, or the last one.
    fn edge(&self, index: u64, lower: Bound<Pair>, upper: Bound<Pair>, first: bool) -> Result<Option<Pair>, Failure> {
        let Some((lower, upper)) = checked(lower, upper) else { return Ok(None) };
        if index == 0 {
            let of = |b: Bound<Pair>| b.map(|(key, _)| key);
            let Some(bounds) = checked(of(lower), of(upper)) else { return Ok(None) };
            let mut all = self.records.range(bounds).map(|(k, _)| k);
            return Ok(if first { all.next() } else { all.next_back() }.map(|k| (k.clone(), k.clone())));
        }
        let mut all = self.index(index)?.entries.range((lower, upper));
        Ok(if first { all.next() } else { all.next_back() }.cloned())
    }

    /// One step of a cursor ("iterate a cursor").
    fn step(&self, index: u64, range: &Range, direction: Direction, from: &Position) -> Result<Option<Pair>, Failure> {
        let Some((mut lower, mut upper)) = pair_bounds(range) else { return Ok(None) };
        let forward = matches!(direction, Direction::Next | Direction::NextUnique);
        let unique = matches!(direction, Direction::NextUnique | Direction::PrevUnique);
        let mut limits = Vec::new();
        if let Some(key) = &from.key {
            limits.push(Bound::Included((key.clone(), from.primary.clone().unwrap_or_else(if forward { Key::least } else { Key::most }))));
        }
        if let Some((key, primary)) = &from.now {
            let primary = match (unique, forward) {
                (false, _) => primary.clone(),
                (true, true) => Key::most(),
                (true, false) => Key::least(),
            };
            limits.push(Bound::Excluded((key.clone(), primary)));
        }
        for limit in limits {
            if forward {
                lower = tighter(lower, limit, true);
            } else {
                upper = tighter(upper, limit, false);
            }
        }
        let found = self.edge(index, lower, upper, forward)?;
        match found {
            // The first record with the key.
            Some((key, _)) if direction == Direction::PrevUnique => {
                self.edge(index, Bound::Included((key.clone(), Key::least())), Bound::Included((key, Key::most())), true)
            }
            found => Ok(found),
        }
    }

    fn rows(&self, index: u64, range: &Range, direction: Direction, count: usize) -> Result<Vec<Pair>, Failure> {
        let mut out = Vec::new();
        if index != 0 && matches!(direction, Direction::NextUnique | Direction::PrevUnique) {
            let mut from = Position::default();
            while out.len() < count {
                let Some(row) = self.step(index, range, direction, &from)? else { break };
                from.now = Some(row.clone());
                out.push(row);
            }
            return Ok(out);
        }
        let forward = matches!(direction, Direction::Next | Direction::NextUnique);
        fn part<'a, T: 'a>(all: impl DoubleEndedIterator<Item = T> + 'a, forward: bool, count: usize) -> Vec<T> {
            if forward { all.take(count).collect() } else { all.rev().take(count).collect() }
        }
        if index == 0 {
            if let Some(bounds) = key_bounds(range) {
                out = part(self.records.range(bounds).map(|(k, _)| (k.clone(), k.clone())), forward, count);
            }
        } else if let Some(bounds) = pair_bounds(range) {
            out = part(self.index(index)?.entries.range(bounds).cloned(), forward, count);
        }
        Ok(out)
    }
}

/// The bounds, if a range with them is not empty. `BTreeMap::range` panics for bounds in the wrong order.
fn checked<T: Ord>(lower: Bound<T>, upper: Bound<T>) -> Option<(Bound<T>, Bound<T>)> {
    let ok = match (&lower, &upper) {
        (Bound::Included(a), Bound::Included(b)) => a <= b,
        (Bound::Included(a) | Bound::Excluded(a), Bound::Included(b) | Bound::Excluded(b)) => a < b,
        _ => true,
    };
    ok.then_some((lower, upper))
}

/// The bound that permits less. `low`: the two bounds are lower bounds.
fn tighter(a: Bound<Pair>, b: Bound<Pair>, low: bool) -> Bound<Pair> {
    let first = match (&a, &b) {
        (Bound::Unbounded, _) => false,
        (_, Bound::Unbounded) => true,
        (Bound::Included(x) | Bound::Excluded(x), Bound::Included(y) | Bound::Excluded(y)) => {
            if x == y { matches!(a, Bound::Excluded(_)) } else { (x > y) == low }
        }
    };
    if first { a } else { b }
}

fn key_bounds(range: &Range) -> Option<(Bound<Key>, Bound<Key>)> {
    let bound = |b: &Option<(Key, bool)>| match b {
        None => Bound::Unbounded,
        Some((k, true)) => Bound::Excluded(k.clone()),
        Some((k, false)) => Bound::Included(k.clone()),
    };
    checked(bound(&range.lower), bound(&range.upper))
}

fn pair_bounds(range: &Range) -> Option<(Bound<Pair>, Bound<Pair>)> {
    let lower = match &range.lower {
        None => Bound::Unbounded,
        Some((k, true)) => Bound::Excluded((k.clone(), Key::most())),
        Some((k, false)) => Bound::Included((k.clone(), Key::least())),
    };
    let upper = match &range.upper {
        None => Bound::Unbounded,
        Some((k, true)) => Bound::Excluded((k.clone(), Key::least())),
        Some((k, false)) => Bound::Included((k.clone(), Key::most())),
    };
    checked(lower, upper)
}

impl Log {
    /// The version of the database before the transaction, if the transaction changed it.
    pub(crate) fn version(&self) -> Option<u64> {
        match self.changes.first() {
            Some(Undo::Version(v)) => Some(*v),
            _ => None,
        }
    }
}
