//! The databases of an origin as bytes (`Databases::snapshot`, `Databases::load`).
//!
//! The format: the mark, the version of the format, and then the databases. A number is little-endian, and a list
//! starts with its length. The entries of the indexes are not in the bytes: `load` makes them from the values.
//! The bytes come from the host, so `load` checks each one, and it changes nothing before all checks pass.

use super::fuel::{Fuel, OVER};
use super::key::Key;
use super::record::{Clone as Text, KeyPath};
use super::store::{Data, Database, Live, Memory, Name, Store};
use super::{Origin, State, MAX_DATABASES, MAX_INDEXES, MAX_NAME, MAX_STORES};
use crate::budget::Budget;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::rc::Rc;

const MARK: &[u8] = b"GLORIADB";
const FORMAT: u32 = 1;
/// The largest version of a database, and the largest number of a key generator.
const MAX_NUMBER: u64 = 1 << 53;
/// The steps of one `load`. Small bytes can ask for much work: the values of an array can share one large array, and
/// a key path can read one object again and again.
const MIN_LOAD_STEPS: u64 = 1 << 24;
const LOAD_STEPS_PER_BYTE: u64 = 64;

/// The reason for which `Databases::load` did not take the bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LoadError {
    /// The bytes are not a snapshot, or they are damaged.
    Damaged,
    /// Another version of the format made the bytes.
    Version(u32),
    /// The databases need more memory than the quota of an origin or the limit of all databases.
    TooLarge,
    /// A page uses a database of the origin now.
    InUse,
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Damaged => f.write_str("the bytes are not a snapshot of databases"),
            LoadError::Version(v) => write!(f, "the snapshot has the format version {v}, and this version is {FORMAT}"),
            LoadError::TooLarge => f.write_str("the databases need more memory than the limit"),
            LoadError::InUse => f.write_str("a page uses a database of the origin"),
        }
    }
}

impl std::error::Error for LoadError {}

#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    fn u32(&mut self, n: usize) {
        self.0.extend_from_slice(&(n as u32).to_le_bytes());
    }

    fn u64(&mut self, n: u64) {
        self.0.extend_from_slice(&n.to_le_bytes());
    }

    fn bytes(&mut self, b: &[u8]) {
        self.u32(b.len());
        self.0.extend_from_slice(b);
    }

    fn name(&mut self, name: &Name) {
        self.u32(name.len());
        for unit in name.iter() {
            self.0.extend_from_slice(&unit.to_le_bytes());
        }
    }

    fn path(&mut self, path: Option<&KeyPath>) {
        match path {
            None => self.0.push(0),
            Some(KeyPath::One(p)) => {
                self.0.push(1);
                self.bytes(p.as_bytes());
            }
            Some(KeyPath::Many(list)) => {
                self.0.push(2);
                self.u32(list.len());
                for p in list {
                    self.bytes(p.as_bytes());
                }
            }
        }
    }
}

pub(super) fn save(s: &State, origin: &str) -> Vec<u8> {
    let mut out = Out(MARK.to_vec());
    out.u32(FORMAT as usize);
    let empty = BTreeMap::new();
    let names = s.origins.get(origin).map_or(&empty, |o| &o.names);
    let mut dbs = Vec::new();
    for id in names.values() {
        let Some(db) = s.dbs.get(id) else { continue };
        // The bytes have no change of a transaction that can abort.
        let logs: Vec<_> = db.live.all().filter_map(|t| s.txs.get(&t)).map(|t| &t.log).filter(|log| !log.is_empty()).collect();
        let db = if logs.is_empty() {
            Cow::Borrowed(db)
        } else {
            let mut db = db.clone();
            for log in logs {
                db.roll_back(log.clone());
            }
            Cow::Owned(db)
        };
        if db.version != 0 {
            dbs.push(db);
        }
    }
    out.u32(dbs.len());
    for db in &dbs {
        out.name(&db.name);
        out.u64(db.version);
        out.u32(db.stores.len());
        for store in db.stores.values() {
            out.name(&store.name);
            out.path(store.path.as_ref());
            out.0.push(store.auto as u8);
            out.u64(store.next_key);
            out.u32(store.records.len());
            for (key, data) in &store.records {
                out.bytes(key.bytes());
                out.bytes(data.text.as_bytes());
                out.u32(data.buffers.len());
                for b in &data.buffers {
                    out.bytes(b);
                }
            }
            out.u32(store.indexes.len());
            for index in store.indexes.values() {
                out.name(&index.name);
                out.path(Some(&index.path));
                out.0.push(index.unique as u8);
                out.0.push(index.multi as u8);
            }
        }
    }
    out.0
}

struct In<'a>(&'a [u8]);

impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], LoadError> {
        if n > self.0.len() {
            return Err(LoadError::Damaged);
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }

    fn u8(&mut self) -> Result<u8, LoadError> {
        Ok(self.take(1)?[0])
    }

    fn bool(&mut self) -> Result<bool, LoadError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(LoadError::Damaged),
        }
    }

    fn u32(&mut self) -> Result<usize, LoadError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().expect("4 bytes")) as usize)
    }

    /// A number from 1 to 2^53 + 1: a version, or the next number of a key generator.
    fn number(&mut self) -> Result<u64, LoadError> {
        let n = u64::from_le_bytes(self.take(8)?.try_into().expect("8 bytes"));
        if (1..=MAX_NUMBER + 1).contains(&n) { Ok(n) } else { Err(LoadError::Damaged) }
    }

    /// The length of a list that has at most `max` items.
    fn count(&mut self, max: usize) -> Result<usize, LoadError> {
        self.u32().and_then(|n| if n <= max { Ok(n) } else { Err(LoadError::Damaged) })
    }

    fn bytes(&mut self) -> Result<&'a [u8], LoadError> {
        let n = self.u32()?;
        self.take(n)
    }

    fn text(&mut self) -> Result<&'a str, LoadError> {
        std::str::from_utf8(self.bytes()?).map_err(|_| LoadError::Damaged)
    }

    fn name(&mut self) -> Result<Name, LoadError> {
        let n = self.count(MAX_NAME)?;
        Ok(self.take(n * 2)?.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect())
    }

    fn path(&mut self) -> Result<Option<KeyPath>, LoadError> {
        let path = match self.u8()? {
            0 => return Ok(None),
            1 => KeyPath::One(self.text()?.to_string()),
            2 => {
                let n = self.u32()?;
                let mut list = Vec::new();
                for _ in 0..n {
                    list.push(self.text()?.to_string());
                }
                KeyPath::Many(list)
            }
            _ => return Err(LoadError::Damaged),
        };
        if path.is_valid() { Ok(Some(path)) } else { Err(LoadError::Damaged) }
    }
}

pub(super) fn load(s: &mut State, origin: &str, bytes: &[u8]) -> Result<(), LoadError> {
    if bytes.len() < MARK.len() + 4 || &bytes[..MARK.len()] != MARK {
        return Err(LoadError::Damaged);
    }
    let mut data = In(&bytes[MARK.len()..]);
    let format = data.u32()? as u32;
    if format != FORMAT {
        return Err(LoadError::Version(format));
    }
    let used = |db: &Database| s.conns.values().any(|c| s.dbs.get(&c.db).is_some_and(|d| std::ptr::eq(d, db)));
    if s.openings.iter().any(|o| &*o.origin == origin) || s.dbs.values().any(|d| &*d.origin == origin && used(d)) {
        return Err(LoadError::InUse);
    }
    let fuel = Fuel::new(MIN_LOAD_STEPS + bytes.len() as u64 * LOAD_STEPS_PER_BYTE);
    let key: Rc<str> = Rc::from(origin);
    let held = Rc::new(Budget::new(s.quota, usize::MAX));
    let memory = Memory { origin: held.clone(), all: s.held.clone() };
    let mut next = s.last;
    let mut id = || {
        next += 1;
        next
    };
    let mut names = BTreeMap::new();
    let mut dbs = Vec::new();
    for _ in 0..data.count(MAX_DATABASES)? {
        let name = data.name()?;
        let version = data.number()?;
        let hold = memory.thing(&name, None, false).ok_or(LoadError::TooLarge)?;
        let mut db = Database { origin: key.clone(), name: name.clone(), version, stores: BTreeMap::new(), live: Live::default(), memory: memory.clone(), _hold: hold };
        for _ in 0..data.count(MAX_STORES)? {
            let store_name = data.name()?;
            let path = data.path()?;
            let auto = data.bool()?;
            if db.stores.values().any(|s| s.name == store_name) || (auto && !matches!(&path, None | Some(KeyPath::One(_)))) {
                return Err(LoadError::Damaged);
            }
            let hold = memory.thing(&store_name, path.as_ref(), false).ok_or(LoadError::TooLarge)?;
            let mut store = Store::new(store_name, path, auto, hold);
            store.next_key = data.number()?;
            for _ in 0..data.u32()? {
                let key = Key::parse(data.bytes()?).ok_or(LoadError::Damaged)?;
                let text = data.text()?.to_string();
                let mut buffers = Vec::new();
                for _ in 0..data.u32()? {
                    buffers.push(Rc::from(data.bytes()?));
                }
                if store.records.contains_key(&key) || Text::new(&text, &buffers, &fuel).is_none() {
                    return Err(LoadError::Damaged);
                }
                let mut value = Data::new(text, buffers, &memory, false).ok_or(LoadError::TooLarge)?;
                value.hold_key(&key, &memory, false).ok_or(LoadError::TooLarge)?;
                store.load(key, value);
            }
            let store_id = id();
            db.stores.insert(store_id, store);
            for _ in 0..data.count(MAX_INDEXES)? {
                let name = data.name()?;
                let path = data.path()?.ok_or(LoadError::Damaged)?;
                let (unique, multi) = (data.bool()?, data.bool()?);
                if db.stores[&store_id].indexes.values().any(|i| i.name == name) {
                    return Err(LoadError::Damaged);
                }
                let hold = memory.thing(&name, Some(&path), false).ok_or(LoadError::TooLarge)?;
                db.make_index(hold, store_id, id(), name, path, unique, multi, false, &fuel).map_err(|e| match e {
                    "QuotaExceededError" | OVER => LoadError::TooLarge,
                    _ => LoadError::Damaged,
                })?;
            }
        }
        let db_id = id();
        if names.insert(name, db_id).is_some() {
            return Err(LoadError::Damaged);
        }
        dbs.push((db_id, db));
    }
    if !data.0.is_empty() {
        return Err(LoadError::Damaged);
    }
    s.last = next;
    s.dbs.retain(|_, d| &*d.origin != origin);
    s.dbs.extend(dbs);
    s.origins.insert(key, Origin { names, held });
    Ok(())
}
