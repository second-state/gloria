//! The count of the bytes of the computed styles (docs/browser-design.md, section 9, "The layout limit").
//!
//! An allocation that belongs to a style counts its bytes when the code makes it, and it gives them back when it
//! goes away. The owners of the allocation have no part in the count: a value that many styles share is one
//! allocation, and it counts one time. Each type of this module is such an allocation:
//!
//! - `Fixed<T>` is a field of a structure with a known size: a `ComputedStyle`, and the block of a group of a style.
//! - `Kept<T>` is a shared value that does not change, in the place of `Rc<T>`.
//! - `List<T>` is a shared list that does not change, in the place of `Rc<[T]>`.
//! - `Text` is a shared string, in the place of `Rc<str>`.
//!
//! The bytes go to a `Counter`. Each document of a page has one, and it changes the layout budget of the page
//! directly, so `Budget::get` is the bytes that exist now. The page makes its counter the current counter of the
//! thread while it works for the document (`enter`). A new allocation takes the current counter. A copy of a
//! value takes the counter of its source, also outside of the work of the page.
//!
//! An allocation without a counter counts nothing. These are the values of the thread: the initial style, the style
//! sheet of the engine, and the other tables. A value that a parser of CSS makes for a document (a rule of a sheet, a
//! declaration of a `style` attribute) is made with the counter of that document, as each other value is: a style that
//! has such a value shares it with the sheet, and the value lives as long as one of the two.

use crate::budget::Budget;
use crate::layout::meter::{self, BLOCK};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::marker::PhantomData;
use std::rc::Rc;

/// The two numbers of an `Rc` before its value.
const RC: usize = 2 * std::mem::size_of::<usize>();

/// The bytes of the styles of one document, in the layout budget of its page.
pub(crate) struct Counter {
    budget: Rc<Budget>,
    foreign: Cell<bool>,
    bytes: Cell<usize>,
    /// True if a parser stopped because the counter was full (`full`), and no code read the fact (`take_cut`).
    cut: Cell<bool>,
}

impl Counter {
    /// A counter for a document. `foreign` is true for a foreign document: its bytes are also in the part of the
    /// foreign documents.
    pub(crate) fn new(budget: &Rc<Budget>, foreign: bool) -> Rc<Counter> {
        Rc::new(Counter { budget: budget.clone(), foreign: Cell::new(foreign), bytes: Cell::new(0), cut: Cell::new(false) })
    }

    /// The bytes that exist now.
    pub(crate) fn bytes(&self) -> usize {
        self.bytes.get()
    }

    /// True if the document of the counter is a foreign document. The document of a frame is one until the page
    /// knows its origin.
    pub(crate) fn foreign(&self) -> bool {
        self.foreign.get()
    }

    /// Tells the counter if its document is a foreign document now.
    pub(crate) fn set_foreign(&self, foreign: bool) {
        if self.foreign.replace(foreign) != foreign {
            self.budget.shrink(self.bytes.get(), !foreign);
            self.budget.grow(self.bytes.get(), foreign);
        }
    }

    /// True if the budget is above its limit for the document of the counter.
    fn is_over(&self) -> bool {
        self.budget.is_over(self.foreign.get())
    }

    /// True if a parser stopped for this counter after the last call (`full`). The values that the parser made can be
    /// gone, and the counter can have room again: the caller must not use what the parser gave.
    pub(crate) fn take_cut(&self) -> bool {
        self.cut.replace(false)
    }

    fn add(&self, bytes: usize) {
        self.bytes.set(self.bytes.get().saturating_add(bytes));
        self.budget.grow(bytes, self.foreign.get());
        // The old results that go away here can have styles of this counter: the numbers above are complete.
        meter::make_room(bytes, self.is_over());
        meter::style_made(bytes, self.is_over());
    }

    fn sub(&self, bytes: usize) {
        self.bytes.set(self.bytes.get().saturating_sub(bytes));
        self.budget.shrink(bytes, self.foreign.get());
        meter::style_freed(bytes);
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Rc<Counter>>> = const { RefCell::new(None) };
}

/// The time in which a counter is the current counter of the thread. The counter before it comes back at the end.
pub(crate) struct Scope(Option<Rc<Counter>>);

impl Drop for Scope {
    fn drop(&mut self) {
        CURRENT.set(self.0.take());
    }
}

/// Makes `counter` the current counter: each new allocation of a style counts there.
#[must_use]
pub(crate) fn enter(counter: &Rc<Counter>) -> Scope {
    Scope(CURRENT.replace(Some(counter.clone())))
}

/// Makes the counter of the document of `dom` the current counter. A document without a counter counts nothing.
#[must_use]
pub(crate) fn enter_document(dom: &crate::dom::Dom) -> Scope {
    use crate::dom::DomTree;
    Scope(CURRENT.replace(dom.document_data().styles.clone()))
}

/// No counter is the current counter: the code makes a value of the thread.
#[must_use]
pub(crate) fn outside() -> Scope {
    Scope(CURRENT.replace(None))
}

/// The bytes of the current counter: a measure of what a piece of work adds. Without a counter the result is 0.
pub(crate) fn current_bytes() -> usize {
    CURRENT.with_borrow(|c| c.as_ref().map_or(0, |c| c.bytes()))
}

/// True if the budget of the current counter is above its limit: the document of the counter has no room for one
/// more value. A parser of a style sheet stops then (`css::sheet`). Without a counter the result is false.
///
/// The counter records the answer "true" (`Counter::take_cut`), and a pass that counts its bytes ends
/// (`meter::over`). The code that called the parser reads one of the two, not this function again: a rule that a
/// parser cut can be not valid, its values go away, and the counter then has room.
pub(crate) fn full() -> bool {
    let full = CURRENT.with_borrow(|c| {
        let over = c.as_ref().filter(|c| c.is_over());
        over.is_some_and(|c| {
            c.cut.set(true);
            true
        })
    });
    if full {
        meter::style_made(0, true);
    }
    full
}

/// `Counter::take_cut` of the current counter. Without a counter the result is false.
pub(crate) fn take_cut() -> bool {
    CURRENT.with_borrow(|c| c.as_ref().is_some_and(|c| c.take_cut()))
}

/// The number of bytes that the document of the current counter can take now. Without a counter there is no limit.
pub(crate) fn room() -> usize {
    CURRENT.with_borrow(|c| c.as_ref().map_or(usize::MAX, |c| c.budget.room(c.foreign())))
}

/// True if the document of the current counter has room for `bytes` more bytes. A parser asks before it reads a text
/// that it cannot stop in, for example a list of selectors. The counter records the answer "false", as in `full`.
pub(crate) fn fits(bytes: usize) -> bool {
    bytes <= room() || cut()
}

/// `fits` for a value that no owner counts, because it goes away soon: it is at most as large as the limit of the document,
/// so the document is not refused because it has other values.
pub(crate) fn fits_alone(bytes: usize) -> bool {
    bytes <= CURRENT.with_borrow(|c| c.as_ref().map_or(usize::MAX, |c| if c.foreign() { c.budget.foreign_limit() } else { c.budget.limit() })) || cut()
}

/// Records that a value did not fit.
fn cut() -> bool {
    CURRENT.with_borrow(|c| if let Some(c) = c { c.cut.set(true) });
    meter::style_made(0, true);
    false
}

fn current() -> Option<Rc<Counter>> {
    CURRENT.with_borrow(Clone::clone)
}

/// The bytes of one allocation in a counter, or of the allocations of one owner (a parsed style sheet, a rule set). They
/// go back when the value drops.
pub(crate) struct Tally {
    counter: Option<Rc<Counter>>,
    bytes: usize,
}

/// A tally of 0 bytes for the current counter.
impl Default for Tally {
    fn default() -> Tally {
        Tally::new(0)
    }
}

impl Tally {
    fn new(bytes: usize) -> Tally {
        let counter = current();
        if let Some(c) = &counter {
            c.add(bytes);
        }
        Tally { counter, bytes }
    }
}

impl Tally {
    /// The owner has `bytes` more bytes.
    pub(crate) fn add(&mut self, bytes: usize) {
        if let Some(c) = &self.counter {
            c.add(bytes);
        }
        self.bytes += bytes;
    }

    /// The owner has `bytes` fewer bytes.
    pub(crate) fn sub(&mut self, bytes: usize) {
        self.resize(self.bytes.saturating_sub(bytes));
    }

    /// Gives the allocation another size.
    pub(crate) fn resize(&mut self, bytes: usize) {
        if let Some(c) = &self.counter {
            c.sub(self.bytes);
            c.add(bytes);
        }
        self.bytes = bytes;
    }
}

impl Drop for Tally {
    fn drop(&mut self) {
        if let Some(c) = &self.counter {
            c.sub(self.bytes);
        }
    }
}

/// The count of a structure `T` that has this value as a field: `T` and one block of the allocator. A copy of the
/// structure counts again, for the counter of the structure that it is a copy of.
pub(crate) struct Fixed<T>(Option<Rc<Counter>>, PhantomData<fn() -> T>);

impl<T> Fixed<T> {
    pub(crate) const BYTES: usize = std::mem::size_of::<T>() + BLOCK;

    pub(crate) fn new() -> Fixed<T> {
        Fixed::with(current())
    }

    fn with(counter: Option<Rc<Counter>>) -> Fixed<T> {
        if let Some(c) = &counter {
            c.add(Self::BYTES);
        }
        Fixed(counter, PhantomData)
    }

    /// True if a counter has the bytes of the structure.
    pub(crate) fn is_counted(&self) -> bool {
        self.0.is_some()
    }
}

impl<T> Clone for Fixed<T> {
    fn clone(&self) -> Fixed<T> {
        Fixed::with(self.0.clone().or_else(current))
    }
}

impl<T> Drop for Fixed<T> {
    fn drop(&mut self) {
        if let Some(c) = &self.0 {
            c.sub(Self::BYTES);
        }
    }
}

/// The count is not a property: two structures with different counters are equal.
impl<T> PartialEq for Fixed<T> {
    fn eq(&self, _: &Fixed<T>) -> bool {
        true
    }
}

impl<T> std::fmt::Debug for Fixed<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Fixed({})", self.is_counted())
    }
}

/// The bytes that a value owns in plain containers (`String`, `Vec`, `Box`), outside of its own size. A `Kept` and a
/// `List` count them with the value, which does not change after that. A value of the types of this module counts
/// itself: it gives 0 here.
pub trait Deep {
    fn deep(&self) -> usize {
        0
    }
}

macro_rules! plain {
    ($($t:ty),* $(,)?) => { $(impl $crate::count::Deep for $t {})* };
}
pub(crate) use plain;

plain!(bool, u8, u16, u32, u64, usize, i32, f32, f64, char, &'static str, Text);

impl Deep for String {
    fn deep(&self) -> usize {
        if self.capacity() == 0 { 0 } else { self.capacity() + BLOCK }
    }
}

/// The bytes of an `Rc<str>` with the text. The owner that made the text counts them: `Deep` of an `Rc` is 0.
pub(crate) fn shared_text(text: &str) -> usize {
    text.len() + RC + BLOCK
}

/// The bytes of the block of a hash table with entries of `entry` bytes. The table has one byte more for each entry, and
/// at most 7 of 8 entries are in use.
fn table(capacity: usize, entry: usize) -> usize {
    let entries = match capacity {
        0 => return 0,
        1..8 => capacity + 1,
        _ => capacity.saturating_mul(8) / 7,
    };
    entries.saturating_mul(entry + 1) + BLOCK + BLOCK
}

impl<K: Deep, V: Deep, S> Deep for HashMap<K, V, S> {
    fn deep(&self) -> usize {
        table(self.capacity(), std::mem::size_of::<(K, V)>()) + self.iter().map(|(k, v)| k.deep() + v.deep()).sum::<usize>()
    }
}

impl<T: Deep, S> Deep for HashSet<T, S> {
    fn deep(&self) -> usize {
        table(self.capacity(), std::mem::size_of::<T>()) + self.iter().map(Deep::deep).sum::<usize>()
    }
}

impl<T: Deep> Deep for Option<T> {
    fn deep(&self) -> usize {
        self.as_ref().map_or(0, Deep::deep)
    }
}

impl<T: Deep> Deep for Box<T> {
    fn deep(&self) -> usize {
        std::mem::size_of::<T>() + BLOCK + T::deep(self)
    }
}

impl<T: Deep> Deep for Vec<T> {
    fn deep(&self) -> usize {
        if self.capacity() == 0 {
            return 0;
        }
        self.capacity() * std::mem::size_of::<T>() + BLOCK + self.iter().map(Deep::deep).sum::<usize>()
    }
}

impl<T: ?Sized> Deep for Rc<T> {}

impl<T: Deep, const N: usize> Deep for [T; N] {
    fn deep(&self) -> usize {
        self.iter().map(Deep::deep).sum()
    }
}

impl<A: Deep, B: Deep> Deep for (A, B) {
    fn deep(&self) -> usize {
        self.0.deep() + self.1.deep()
    }
}

impl<A: Deep, B: Deep, C: Deep> Deep for (A, B, C) {
    fn deep(&self) -> usize {
        self.0.deep() + self.1.deep() + self.2.deep()
    }
}

impl<T> Deep for Kept<T> {}
impl<T> Deep for List<T> {}

struct Block<T> {
    _tally: Tally,
    value: T,
}

/// A shared value that does not change, in the place of `Rc<T>`. It counts `T`, the bytes of `Deep`, and its block.
pub struct Kept<T>(Rc<Block<T>>);

impl<T: Deep> Kept<T> {
    pub fn new(value: T) -> Kept<T> {
        let bytes = std::mem::size_of::<Block<T>>() + RC + BLOCK + value.deep();
        Kept(Rc::new(Block { _tally: Tally::new(bytes), value }))
    }

    /// The value. A value with more than one owner gives a copy.
    pub fn take(self) -> T
    where
        T: Clone,
    {
        Rc::try_unwrap(self.0).map_or_else(|shared| shared.value.clone(), |block| block.value)
    }

    /// Changes the value. A value with more than one owner gets a copy first. The count follows the new value.
    pub fn edit(&mut self, change: impl FnOnce(&mut T))
    where
        T: Clone,
    {
        match Rc::get_mut(&mut self.0) {
            Some(block) => {
                change(&mut block.value);
                block._tally.resize(std::mem::size_of::<Block<T>>() + RC + BLOCK + block.value.deep());
            }
            None => {
                let mut value = self.0.value.clone();
                change(&mut value);
                *self = Kept::new(value);
            }
        }
    }
}

impl<T> Kept<T> {
    /// True if the two are the same allocation.
    pub fn ptr_eq(a: &Kept<T>, b: &Kept<T>) -> bool {
        Rc::ptr_eq(&a.0, &b.0)
    }

    /// The address of the allocation: a key for a table.
    pub fn address(&self) -> usize {
        Rc::as_ptr(&self.0) as *const u8 as usize
    }

    /// The number of the owners.
    pub fn owners(&self) -> usize {
        Rc::strong_count(&self.0)
    }
}

impl<T> Clone for Kept<T> {
    fn clone(&self) -> Kept<T> {
        Kept(self.0.clone())
    }
}

impl<T> std::ops::Deref for Kept<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0.value
    }
}

impl<T: PartialEq> PartialEq for Kept<T> {
    fn eq(&self, other: &Kept<T>) -> bool {
        Rc::ptr_eq(&self.0, &other.0) || self.0.value == other.0.value
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Kept<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.value.fmt(f)
    }
}

impl<T: Deep + Default> Default for Kept<T> {
    fn default() -> Kept<T> {
        Kept::new(T::default())
    }
}

/// A shared list that does not change, in the place of `Rc<[T]>`. It counts its items, their bytes of `Deep`, and
/// its two blocks. An empty list has no allocation.
pub struct List<T>(Option<Rc<Block<Box<[T]>>>>);

impl<T> List<T> {
    /// True if the two are the same allocation, or if both are empty.
    pub fn ptr_eq(a: &List<T>, b: &List<T>) -> bool {
        match (&a.0, &b.0) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }

    /// The address of the allocation: a key for a table. An empty list has 0.
    pub fn address(&self) -> usize {
        self.0.as_ref().map_or(0, |b| Rc::as_ptr(b) as *const u8 as usize)
    }

    /// The number of the owners. An empty list has 0.
    pub fn owners(&self) -> usize {
        self.0.as_ref().map_or(0, Rc::strong_count)
    }
}

impl<T: Deep> List<T> {
    /// Puts a changed copy of the list in the place of the list.
    pub fn edit(&mut self, change: impl FnOnce(&mut [T]))
    where
        T: Clone,
    {
        if !self.is_empty() {
            let mut items = self.to_vec();
            change(&mut items);
            *self = items.into();
        }
    }
}

impl<T: Deep> From<Vec<T>> for List<T> {
    fn from(items: Vec<T>) -> List<T> {
        if items.is_empty() {
            return List(None);
        }
        let items = items.into_boxed_slice();
        let deep: usize = items.iter().map(Deep::deep).sum();
        let bytes = std::mem::size_of::<Block<Box<[T]>>>() + RC + BLOCK + std::mem::size_of_val(&*items) + BLOCK + deep;
        List(Some(Rc::new(Block { _tally: Tally::new(bytes), value: items })))
    }
}

impl<T: Deep, const N: usize> From<[T; N]> for List<T> {
    fn from(items: [T; N]) -> List<T> {
        Vec::from(items).into()
    }
}

impl<T: Deep + Clone> From<&[T]> for List<T> {
    fn from(items: &[T]) -> List<T> {
        items.to_vec().into()
    }
}

impl<T: Deep> FromIterator<T> for List<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> List<T> {
        iter.into_iter().collect::<Vec<T>>().into()
    }
}

impl<T> Default for List<T> {
    fn default() -> List<T> {
        List(None)
    }
}

impl<T> Clone for List<T> {
    fn clone(&self) -> List<T> {
        List(self.0.clone())
    }
}

impl<T> std::ops::Deref for List<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        match &self.0 {
            Some(block) => &block.value,
            None => &[],
        }
    }
}

impl<'a, T> IntoIterator for &'a List<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<T: PartialEq> PartialEq for List<T> {
    fn eq(&self, other: &List<T>) -> bool {
        List::ptr_eq(self, other) || **self == **other
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for List<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

/// A shared string, in the place of `Rc<str>`: one pointer. It counts its bytes and its blocks.
pub struct Text(Rc<Block<Rc<str>>>);

impl Text {
    fn with(text: Rc<str>, bytes: usize) -> Text {
        Text(Rc::new(Block { _tally: Tally::new(std::mem::size_of::<Block<Rc<str>>>() + RC + BLOCK + bytes), value: text }))
    }

    /// True if the two are the same allocation.
    pub fn ptr_eq(a: &Text, b: &Text) -> bool {
        Rc::ptr_eq(&a.0, &b.0) || Rc::ptr_eq(&a.0.value, &b.0.value)
    }

    /// The address of the bytes, to compare two texts.
    pub fn address(&self) -> usize {
        self.0.value.as_ptr() as usize
    }

    pub fn as_str(&self) -> &str {
        &self.0.value
    }
}

impl Default for Text {
    /// The empty text.
    fn default() -> Text {
        Text::from("")
    }
}

impl From<&str> for Text {
    fn from(text: &str) -> Text {
        Text::with(Rc::from(text), text.len() + RC + BLOCK)
    }
}

impl From<String> for Text {
    fn from(text: String) -> Text {
        Text::from(&*text)
    }
}

impl From<std::borrow::Cow<'_, str>> for Text {
    fn from(text: std::borrow::Cow<'_, str>) -> Text {
        Text::from(&*text)
    }
}

impl From<&String> for Text {
    fn from(text: &String) -> Text {
        Text::from(&**text)
    }
}

impl Clone for Text {
    fn clone(&self) -> Text {
        Text(self.0.clone())
    }
}

impl std::ops::Deref for Text {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0.value
    }
}

impl std::borrow::Borrow<str> for Text {
    fn borrow(&self) -> &str {
        &self.0.value
    }
}

impl AsRef<str> for Text {
    fn as_ref(&self) -> &str {
        &self.0.value
    }
}

impl PartialEq for Text {
    fn eq(&self, other: &Text) -> bool {
        Text::ptr_eq(self, other) || self.0.value == other.0.value
    }
}

impl Eq for Text {}

impl PartialEq<str> for Text {
    fn eq(&self, other: &str) -> bool {
        &*self.0.value == other
    }
}

impl PartialEq<Rc<str>> for Text {
    fn eq(&self, other: &Rc<str>) -> bool {
        *self.0.value == **other
    }
}

impl PartialEq<Text> for Rc<str> {
    fn eq(&self, other: &Text) -> bool {
        **self == *other.0.value
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        &*self.0.value == *other
    }
}

impl std::hash::Hash for Text {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.value.hash(state);
    }
}

impl std::fmt::Debug for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.value.fmt(f)
    }
}

impl std::fmt::Display for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.value.fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counter(limit: usize) -> (Rc<Budget>, Rc<Counter>) {
        let budget = Rc::new(Budget::new(limit, usize::MAX));
        let counter = Counter::new(&budget, false);
        (budget, counter)
    }

    #[test]
    fn an_allocation_counts_one_time_for_each_number_of_owners() {
        let (budget, c) = counter(1 << 20);
        let scope = enter(&c);
        let list: List<u32> = vec![1, 2, 3].into();
        let one = budget.get();
        assert!(one >= 12);
        let copies: Vec<List<u32>> = (0..10).map(|_| list.clone()).collect();
        let text = Text::from("abc");
        let texts: Vec<Text> = (0..10).map(|_| text.clone()).collect();
        let kept = Kept::new(vec![String::from("abcdef")]);
        let with_all = budget.get();
        assert!(with_all >= one + 3 + 6 + std::mem::size_of::<String>());
        drop(scope);
        // A copy outside of the work of the page shares the allocation. A new value there has no counter.
        let later = list.clone();
        let free: List<u32> = vec![1].into();
        assert_eq!(budget.get(), with_all);
        drop((list, copies, text, free));
        assert_eq!(budget.get(), with_all);
        drop((later, texts, kept));
        assert_eq!((budget.get(), c.bytes()), (0, 0));
        // An empty list has no allocation.
        let _scope = enter(&c);
        let empty: List<u32> = Vec::new().into();
        assert_eq!((budget.get(), empty.len()), (0, 0));
    }

    #[test]
    fn a_copy_of_a_structure_counts_for_the_counter_of_its_source() {
        struct S;
        let (budget, c) = counter(1 << 20);
        let free: Fixed<S> = Fixed::new();
        let scope = enter(&c);
        let a: Fixed<S> = Fixed::new();
        let from_free = free.clone();
        assert_eq!(budget.get(), 2 * Fixed::<S>::BYTES);
        drop(scope);
        let b = a.clone();
        assert_eq!(budget.get(), 3 * Fixed::<S>::BYTES);
        drop((a, b, from_free, free));
        assert_eq!(budget.get(), 0);
    }

    #[test]
    fn a_text_counts_its_bytes_for_each_owner_that_goes_away() {
        let (budget, c) = counter(1 << 20);
        let scope = enter(&c);
        let text = Text::from("a text of a sheet");
        let one = budget.get();
        assert!(one > text.len() && one < text.len() + 100, "{one}");
        // The sheet goes away, and a style keeps the text: the bytes stay in the count.
        let kept = text.clone();
        drop((text, scope));
        assert_eq!(budget.get(), one);
        drop(kept);
        assert_eq!(budget.get(), 0);
    }

    #[test]
    fn a_style_above_the_limit_ends_the_pass() {
        let (budget, c) = counter(100);
        let _scope = enter(&c);
        meter::begin(budget.room(false));
        let a: List<u8> = vec![0; 10].into();
        assert!(!meter::over());
        let b: List<u8> = vec![0; 100].into();
        assert!(meter::over());
        drop((a, b));
        assert_eq!(meter::end(), (0, true));
        // The bytes of the pass that are not of a style have the room that the styles leave.
        meter::begin(budget.room(false));
        let a: List<u8> = vec![0; 10].into();
        meter::add(100 - budget.get());
        assert!(!meter::over());
        meter::add(1);
        assert!(meter::over());
        drop(a);
        meter::end();
    }

    #[test]
    fn a_counter_is_full_when_its_budget_is_above_the_limit() {
        let (budget, c) = counter(100);
        assert!(!full());
        let _scope = enter(&c);
        let a: List<u8> = vec![0; 10].into();
        assert!(!full());
        // A foreign document has one half of the limit.
        c.set_foreign(true);
        assert!(full());
        c.set_foreign(false);
        let b: List<u8> = vec![0; 100].into();
        assert!(full());
        drop(b);
        assert!(!full());
        let _outside = outside();
        budget.set_limit(1);
        assert!(!full());
        drop(a);
    }

    /// The parser of a sheet stops between two rules, two declarations, or two keyframes when its counter is full: a
    /// sheet whose values count 5 MB counts the limit and at most two values more. The initial value of an `@property`
    /// rule has no case: it counts when the page makes the rule set.
    #[test]
    fn the_parser_of_a_sheet_stops_when_its_counter_is_full() {
        let value = "x".repeat(10_000);
        let each = |one: &dyn Fn(usize) -> String| (0..500).map(one).collect::<String>();
        for (name, css) in [
            ("rules", each(&|i| format!(".a{i} {{ --v: {value} }} "))),
            ("declarations", format!(".a {{ {} }}", each(&|i| format!("--v{i}: {value}; ")))),
            ("nested rules", format!("@media all {{ @layer l {{ .a {{ {} }} }} }}", each(&|i| format!("& .b{i} {{ --v: {value} }} ")))),
            ("keyframes", format!("@keyframes k {{ {} }}", each(&|i| format!("{}% {{ --v: {value} }} ", i as f32 / 5.0)))),
            ("rules of keyframes", each(&|i| format!("@keyframes k{i} {{ from {{ --v: {value} }} }} "))),
        ] {
            let (free, c) = counter(usize::MAX);
            let scope = enter(&c);
            let all = crate::css::sheet::parse_stylesheet(&css, false);
            assert!(free.get() > 5_000_000, "{name}: {}", free.get());
            drop((all, scope));
            let (budget, c) = counter(1 << 20);
            let _scope = enter(&c);
            let sheet = crate::css::sheet::parse_stylesheet(&css, false);
            assert!(full(), "{name}");
            assert!(budget.get() > 1 << 20 && budget.get() < (1 << 20) + 2 * value.len() + 1024, "{name}: {}", budget.get());
            drop(sheet);
            assert_eq!(budget.get(), 0, "{name}");
        }
    }

    /// The parser stops in the block of a keyframe or of an `@position-try` rule. The rule parser drops the block,
    /// the values go out of the count, and the parser reads the rest of the sheet. The counter is not full at the
    /// end, and it says that a parser stopped.
    #[test]
    fn a_counter_records_that_a_parser_stopped() {
        let value = "x".repeat(300_000);
        for (name, css) in [
            ("a keyframe", format!("@keyframes k {{ from {{ --junk: {value} !important; top: 1px }} to {{ top: 2px }} }} .a {{ top: 0 }}")),
            ("a position-try rule", format!("@position-try --t {{ --junk: {value}; left: 5px }} .a {{ top: 0 }}")),
        ] {
            let (budget, c) = counter(100_000);
            let _scope = enter(&c);
            assert!(!take_cut());
            let sheet = crate::css::sheet::parse_stylesheet(&css, false);
            assert_eq!((sheet.rules.len(), budget.is_over(false)), (1, false), "{name}");
            assert!(take_cut(), "{name}");
            assert!(!take_cut(), "{name}");
            // A sheet that fits records nothing.
            drop(crate::css::sheet::parse_stylesheet(".a { --v: x } @keyframes k { from { top: 1px } }", false));
            assert!(!take_cut(), "{name}");
        }
    }

    #[test]
    fn a_foreign_document_counts_in_the_part_of_the_foreign_documents() {
        let (budget, c) = counter(1 << 20);
        let _scope = enter(&c);
        let list: List<u32> = vec![1, 2, 3].into();
        assert_eq!(budget.foreign(), 0);
        c.set_foreign(true);
        assert_eq!((budget.foreign(), budget.get()), (c.bytes(), c.bytes()));
        drop(list);
        assert_eq!((budget.foreign(), budget.get()), (0, 0));
    }
}
