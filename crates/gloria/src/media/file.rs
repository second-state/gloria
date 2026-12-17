//! The bytes of a media file: the parts that the page has, for the host that decodes them.
//!
//! The page puts the bytes of its requests here, and the host reads them at each place that it wants. A read of a
//! place without bytes says `MediaRead::Wait`, and the page then asks the server for this place. The parts are in
//! the budget of the media files (`Page::set_media_limit`).

use crate::budget::{Budget, Charge};
use std::ops::Range;
use std::rc::Rc;

/// The largest number of bytes of one part. An eviction removes whole parts.
const PART_BYTES: usize = 256 * 1024;
/// A file has no bytes at this place or after it: a read there gives `MediaRead::End`. A host can read at each place
/// that a file names, and the sums of the places must not overflow.
pub(crate) const MAX_PLACE: u64 = 1 << 53;

/// The result of `MediaFile::read`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaRead {
    /// The number of bytes that the function copied. It can be smaller than the buffer, and it is 0 only for an empty
    /// buffer.
    Bytes(usize),
    /// The page does not have the bytes yet. It asks the server for them. Read again in a later `MediaHost::poll`.
    Wait,
    /// The place is at the end of the file or after it, or it is not less than 2^53.
    End,
}

#[derive(Debug)]
struct Part {
    start: u64,
    data: Vec<u8>,
    charges: Vec<Charge>,
}

impl Part {
    fn end(&self) -> u64 {
        self.start + self.data.len() as u64
    }

    /// True if the part has a byte of the range.
    fn meets(&self, range: &Range<u64>) -> bool {
        self.start < range.end && range.start < self.end()
    }
}

/// The bytes of a media file (`MediaHost::poll`).
#[derive(Debug, Default)]
pub struct MediaFile {
    /// The parts in the order of their places. They do not overlap.
    parts: Vec<Part>,
    size: Option<u64>,
    /// The end of the last read.
    at: u64,
    /// The place of the last read that had to wait.
    want: Option<u64>,
    /// The lowest place of the reads of the last poll that read, and true until the current poll reads.
    low: u64,
    fresh: bool,
}

impl MediaFile {
    /// A file that is complete, for the tests of a host.
    pub fn from_bytes(bytes: Vec<u8>) -> MediaFile {
        let size = Some(bytes.len() as u64);
        let parts = if bytes.is_empty() { Vec::new() } else { vec![Part { start: 0, data: bytes, charges: Vec::new() }] };
        MediaFile { parts, size, ..MediaFile::default() }
    }

    /// The number of bytes of the file. `None`: the server did not give it.
    pub fn size(&self) -> Option<u64> {
        self.size
    }

    /// Copies the bytes at `offset` into `to`.
    pub fn read(&mut self, offset: u64, to: &mut [u8]) -> MediaRead {
        if offset >= MAX_PLACE || self.size.is_some_and(|s| offset >= s) {
            return MediaRead::End;
        }
        if to.is_empty() {
            return MediaRead::Bytes(0);
        }
        self.low = if std::mem::take(&mut self.fresh) { offset } else { self.low.min(offset) };
        let Some(part) = self.part_at(offset).map(|i| &self.parts[i]) else {
            self.want = Some(offset);
            return MediaRead::Wait;
        };
        let from = &part.data[(offset - part.start) as usize..];
        let count = from.len().min(to.len());
        to[..count].copy_from_slice(&from[..count]);
        self.at = offset + count as u64;
        self.want = None;
        MediaRead::Bytes(count)
    }

    /// The index of the part that has the byte at `offset`.
    fn part_at(&self, offset: u64) -> Option<usize> {
        let i = self.parts.partition_point(|p| p.start <= offset).checked_sub(1)?;
        (offset < self.parts[i].end()).then_some(i)
    }

    /// A new poll of the host starts. A host can read at more than one place in a poll (the sound and the pictures).
    pub(crate) fn begin_poll(&mut self) {
        self.fresh = true;
    }

    pub(crate) fn set_size(&mut self, size: Option<u64>) {
        self.size = size;
    }

    /// The place that the host needs next, and true if a read waits for it.
    pub(crate) fn needs(&self) -> (u64, bool) {
        (self.want.unwrap_or(self.at), self.want.is_some())
    }

    /// The first place at `from` or after it that has no bytes.
    pub(crate) fn gap(&self, from: u64) -> u64 {
        let mut at = from;
        let mut i = self.parts.partition_point(|p| p.end() <= from);
        while self.parts.get(i).is_some_and(|p| p.start <= at) {
            at = self.parts[i].end();
            i += 1;
        }
        at
    }

    /// The place of the first bytes after `from`.
    fn next_start(&self, from: u64) -> Option<u64> {
        self.parts.get(self.parts.partition_point(|p| p.start <= from)).map(|p| p.start)
    }

    /// The bytes that the page has, as pairs of a start and an end.
    pub(crate) fn ranges(&self) -> Vec<(u64, u64)> {
        let mut out: Vec<(u64, u64)> = Vec::new();
        for p in &self.parts {
            match out.last_mut() {
                Some(last) if last.1 == p.start => last.1 = p.end(),
                _ => out.push((p.start, p.end())),
            }
        }
        out
    }

    pub(crate) fn held(&self) -> usize {
        self.parts.iter().map(|p| p.data.len()).sum()
    }

    /// Puts bytes at `offset`. The bytes of a place that the file has already stay. False: the budget has no room for
    /// them.
    pub(crate) fn put(&mut self, mut offset: u64, mut bytes: &[u8], held: &Rc<Budget>, foreign: bool) -> bool {
        while !bytes.is_empty() {
            let gap = self.gap(offset);
            let skip = (gap - offset).min(bytes.len() as u64) as usize;
            bytes = &bytes[skip..];
            offset = gap;
            let room = self.next_start(offset).map_or(u64::MAX, |n| n - offset);
            let before = self.parts.partition_point(|p| p.start < offset);
            let last = before.checked_sub(1).filter(|i| self.parts[*i].end() == offset && self.parts[*i].data.len() < PART_BYTES);
            let free = last.map_or(PART_BYTES, |i| PART_BYTES - self.parts[i].data.len());
            let count = bytes.len().min(free).min(usize::try_from(room).unwrap_or(usize::MAX));
            if count == 0 {
                break;
            }
            let Some(charge) = Charge::take(held, count, foreign) else { return false };
            match last {
                Some(i) => {
                    self.parts[i].data.extend_from_slice(&bytes[..count]);
                    self.parts[i].charges.push(charge);
                }
                None => self.parts.insert(before, Part { start: offset, data: bytes[..count].to_vec(), charges: vec![charge] }),
            }
            bytes = &bytes[count..];
            offset += count as u64;
        }
        true
    }

    /// Removes the part that is farthest before the places that the host needs, if it is more than `keep` bytes before
    /// them. A part with a byte of `spare` stays. The result is false if there is no such part.
    pub(crate) fn forget_before(&mut self, keep: u64, spare: &Range<u64>) -> bool {
        let limit = self.needs().0.min(self.low).saturating_sub(keep);
        let first = self.parts.first().is_some_and(|p| p.end() <= limit && !p.meets(spare));
        if first {
            self.parts.remove(0);
        }
        first
    }

    /// Removes the last part of the file, if it starts after `at`. A part with a byte of `spare` stays.
    pub(crate) fn forget_after(&mut self, at: u64, spare: &Range<u64>) -> bool {
        let last = self.parts.last().is_some_and(|p| p.start > at && !p.meets(spare));
        if last {
            self.parts.pop();
        }
        last
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn budget(bytes: usize) -> Rc<Budget> {
        Rc::new(Budget::new(bytes, usize::MAX))
    }

    #[test]
    fn parts_join_and_do_not_overlap() {
        let held = budget(1 << 20);
        let mut f = MediaFile::default();
        assert!(f.put(10, b"klmno", &held, false));
        assert!(f.put(0, b"abcdefghijKLMNOpq", &held, false));
        assert_eq!(f.ranges(), [(0, 17)]);
        let mut out = [0; 17];
        let mut at = 0;
        while at < 17 {
            match f.read(at as u64, &mut out[at..]) {
                MediaRead::Bytes(n) => at += n,
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(&out, b"abcdefghijklmnopq");
        assert_eq!(held.get(), 17);
    }

    #[test]
    fn a_read_without_bytes_waits_and_names_the_place() {
        let held = budget(1 << 20);
        let mut f = MediaFile::default();
        f.set_size(Some(100));
        f.put(0, b"abc", &held, false);
        let mut b = [0; 2];
        assert_eq!(f.read(50, &mut b), MediaRead::Wait);
        assert_eq!(f.needs(), (50, true));
        assert_eq!(f.read(100, &mut b), MediaRead::End);
        assert_eq!(f.read(1, &mut b), MediaRead::Bytes(2));
        assert_eq!(f.needs(), (3, false));
        assert_eq!(f.gap(1), 3);
        assert_eq!(f.gap(40), 40);
    }

    #[test]
    fn the_places_of_one_poll_stay() {
        let held = budget(1 << 20);
        let mut f = MediaFile::default();
        f.put(0, &[1; 300], &held, false);
        f.put(500, &[1; 300], &held, false);
        let mut b = [0; 1];
        f.begin_poll();
        f.read(10, &mut b);
        f.read(600, &mut b);
        assert!(!f.forget_before(0, &(0..0)));
        f.begin_poll();
        f.read(600, &mut b);
        // The part with the bytes that the page puts now stays.
        assert!(!f.forget_before(0, &(299..300)));
        assert!(f.forget_before(0, &(0..0)));
        assert_eq!(f.ranges(), [(500, 800)]);
    }

    #[test]
    fn the_budget_limits_the_file() {
        let held = budget(8);
        let mut f = MediaFile::default();
        assert!(!f.put(0, &[1; 9], &held, false));
        assert!(f.put(0, &[1; 8], &held, false));
        assert!(!f.put(8, &[1; 1], &held, false));
        drop(f);
        assert_eq!(held.get(), 0);
    }
}
