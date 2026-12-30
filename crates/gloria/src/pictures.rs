//! The images of a page and their memory limit (docs/browser-design.md, section 6, "The memory of images").
//!
//! The page keeps the file of an image, and it decodes the pixels when a part of the viewport shows the image. Above a
//! part of the limit, it frees the pixels of the images that do not show, the oldest use first. Such an image gets its
//! pixels again when it shows again.
//!
//! An id never names other pixels, also after a navigation: a host can keep its own form of an image by the id. A
//! picture that shows smaller than its pixels gets a second image with fewer pixels, and that image has its own id.
//!
//! An animated image (`crate::animated`) has the pixels of the frame that shows. The first frame has the id of the file,
//! because each play starts with the same pixels. Each other frame gets a new id, and `show` and `tick` put it into the
//! display list. The page keeps the file and the frame that shows, not all frames, and it decodes the next frame when
//! its time comes and the image shows.

use crate::animated::{Dispose, Frame};
use crate::budget::{Budget, Charge};
use crate::geom::{Point, Rect, Size};
use crate::image::{decode, decode_reduced, header, reduce_image, sniff, Format, Header, MAX_SHIFT};
use crate::paint::{DisplayItem, DisplayList, Filter, Image, ImageId, Sampling};
use crate::svg::Tf;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The pixels of an image that does not show stay while the images hold at most this part of the limit.
const KEEP_PART: usize = 2;
/// A file decodes when it arrives if its decoder needs at most this number of bytes. Thus a small file that is not valid
/// gets an `error` event. A larger file gets its `load` event after its header, as in other browsers.
const EAGER_BYTES: usize = 1 << 20;
/// A picture with fewer bytes of pixels never gets a smaller form.
const REDUCE_FROM: usize = 1 << 20;
/// The files hold at most this part of the limit, so that there is room for the pixels of what shows: 3 of 4.
const FILES_PART: [usize; 2] = [3, 4];
/// The memory of the records of one file.
const RECORD: usize = 512;

/// The document that asked for an image.
pub(crate) struct Owner {
    pub url: String,
    pub foreign: bool,
    /// The host knows that an image of the document had no room.
    told: Cell<bool>,
}

impl Owner {
    pub fn new(url: String, foreign: bool) -> Rc<Owner> {
        Rc::new(Owner { url, foreign, told: Cell::new(false) })
    }
}

/// What gives the pixels of an image each time that the page needs them.
enum Source {
    File(Box<[u8]>),
    /// Another image as a mask with one color.
    Tint(u32, [u8; 4]),
}

struct File {
    source: Source,
    header: Header,
    owner: Rc<Owner>,
    /// The image with fewer pixels, and its shift (`image::decode_reduced`).
    small: Option<(u32, u8)>,
    /// The data after the header is not valid.
    broken: bool,
    /// The number of the last use.
    used: u64,
    /// The state of an animated image.
    play: Option<Box<Play>>,
    _charges: [Charge; 2],
}

/// The state of an animated image.
struct Play {
    /// The number of plays. `None`: no end.
    plays: Option<u32>,
    /// The place of the first frame in the file.
    first: usize,
    /// The frame that shows.
    frame: Frame,
    /// The id of the pixels of the frame that shows: the id of the file for the first frame.
    shows: u32,
    /// The pixels of the rectangle of the frame that shows from before the frame (`Dispose::Previous`).
    saved: Option<(Vec<u8>, Charge)>,
    /// The time of the next frame on the clock of the host. `None`: the frame did not show yet.
    due: Option<f64>,
    /// The number of plays that ended.
    ended: u32,
    /// The animation is at its end, a frame is not valid, or the page had no room for a frame.
    stopped: bool,
}

impl Play {
    /// Goes back to the first frame.
    fn restart(&mut self, id: u32, first: Frame) {
        (self.frame, self.shows, self.saved) = (first, id, None);
    }
}

/// The time of the next frame after a frame with this delay. The time does not go back to frames that the page did not
/// show: after a long pause, the next frame has its full delay.
fn next_due(due: Option<f64>, now: f64, delay: f64) -> Option<f64> {
    let at = due.unwrap_or(now) + delay;
    Some(if at <= now { now + delay } else { at })
}

struct Pixels {
    image: Rc<Image>,
    used: u64,
    foreign: bool,
    /// The page can make the pixels again.
    again: bool,
    charge: Charge,
}

pub(crate) struct Pictures {
    pub held: Rc<Budget>,
    /// The part of `held` that the files and the documents of SVG files have.
    file_bytes: Rc<Budget>,
    /// The last id.
    last: u32,
    files: HashMap<u32, File>,
    pixels: HashMap<u32, Pixels>,
    /// The images that a part of the viewport shows. Their pixels stay until the next display list.
    shown: HashSet<u32>,
    /// The ids of the files of the animated images that the last display list shows.
    playing: Vec<u32>,
    clock: u64,
    /// The URLs of the documents that need a `PageEvent::ImageOutOfMemory`.
    pub ends: Vec<String>,
    /// A file had no room.
    full: bool,
    /// The number of the files that came, and this number at the last search for files that no document uses.
    came: u64,
    searched: u64,
    /// The pixels that the decoders made since the last call of `take_work`.
    work: u64,
}

impl Pictures {
    pub fn new() -> Pictures {
        let pictures = Pictures {
            held: Rc::new(Budget::new(0, usize::MAX)),
            file_bytes: Rc::new(Budget::new(0, usize::MAX)),
            // The first id is 0.
            last: u32::MAX,
            files: HashMap::new(),
            pixels: HashMap::new(),
            shown: HashSet::new(),
            playing: Vec::new(),
            clock: 0,
            ends: Vec::new(),
            full: false,
            came: 0,
            searched: 0,
            work: 0,
        };
        pictures.set_limit(crate::budget::DEFAULT_IMAGE_BYTES);
        pictures
    }

    pub fn set_limit(&self, bytes: usize) {
        self.held.set_limit(bytes);
        self.file_bytes.set_limit(bytes / FILES_PART[1] * FILES_PART[0]);
    }

    /// The number of bytes that a new file of a document can take at most.
    pub fn room_for_file(&self, foreign: bool) -> usize {
        self.available(foreign).min(self.file_bytes.room(foreign))
    }

    /// Takes the memory of a file. `None`: the page has no room.
    pub fn reserve_file(&mut self, bytes: usize, foreign: bool) -> Option<[Charge; 2]> {
        let file = Charge::take(&self.file_bytes, bytes, foreign)?;
        Some([self.reserve(bytes, foreign)?, file])
    }

    /// A new document comes: all images go away. The ids do not come again.
    pub fn clear(&mut self) {
        self.files.clear();
        self.pixels.clear();
        self.shown.clear();
        self.playing.clear();
        self.ends.clear();
        self.full = false;
    }

    pub fn new_id(&mut self) -> u32 {
        // After 2^32 images, the numbers start again.
        loop {
            self.last = self.last.wrapping_add(1);
            if !self.pixels.contains_key(&self.last) && !self.files.contains_key(&self.last) {
                return self.last;
            }
        }
    }

    /// The id for the image of a new file.
    pub fn new_file(&mut self) -> u32 {
        self.came += 1;
        self.new_id()
    }

    /// Records that an image of a document had no room.
    pub fn refuse(&mut self, owner: &Owner) {
        self.full = true;
        if !owner.told.replace(true) {
            self.ends.push(owner.url.clone());
        }
    }

    /// Keeps the file of an image. `more` is the memory of the URL. The result has the id and the size. `None`: the page
    /// does not decode the file, or the image is larger than the limit.
    pub fn add(&mut self, data: Vec<u8>, more: usize, owner: &Rc<Owner>) -> Option<(u32, u32, u32)> {
        let mut header = header(&data)?;
        let bytes = data.len() + more + RECORD;
        let limit = if owner.foreign { self.held.foreign_limit() } else { self.held.limit() };
        if header.work(MAX_SHIFT).saturating_add(bytes) > limit {
            self.refuse(owner);
            return None;
        }
        // The first image of an ICO file can be not valid: then the decoder gives another one, with another size.
        let ico = sniff(&data) == Some(Format::Ico);
        let mut first = None;
        if ico || header.work(0) <= EAGER_BYTES {
            if let Some(working) = self.reserve(header.work(0), owner.foreign) {
                let image = decode(&data)?;
                drop(working);
                if (image.width, image.height) != (header.width, header.height) {
                    header = Header::new(image.width as usize, image.height as usize, header.work(0), header.work(0));
                }
                first = Some(image);
            }
        }
        let Some(charges) = self.reserve_file(bytes, owner.foreign) else {
            self.refuse(owner);
            return None;
        };
        let id = self.new_file();
        let (width, height) = (header.width as usize, header.height as usize);
        let play = crate::animated::animation(&data, width, height).and_then(|a| {
            let frame = crate::animated::frame(&data, a.first, width, height)?;
            Some(Box::new(Play { plays: a.plays, first: a.first, frame, shows: id, saved: None, due: None, ended: 0, stopped: false }))
        });
        self.files.insert(id, File { source: Source::File(data.into_boxed_slice()), header, owner: owner.clone(), small: None, broken: false, used: self.clock, play, _charges: charges });
        if let Some(image) = first {
            if let Some(charge) = Charge::take(&self.held, image.rgba.len(), owner.foreign) {
                self.keep(id, Rc::new(image), charge, true);
            }
        }
        Some((id, header.width, header.height))
    }

    /// The image `from` as a mask: each pixel has the color times the alpha of the image. `None`: there is no such image.
    pub fn add_tint(&mut self, from: u32, color: [u8; 4]) -> Option<u32> {
        let file = self.files.get(&from)?;
        let (header, owner) = (file.header, file.owner.clone());
        let charges = self.reserve_file(RECORD, owner.foreign)?;
        let id = self.new_id();
        self.files.insert(id, File { source: Source::Tint(from, color), header, owner, small: None, broken: false, used: self.clock, play: None, _charges: charges });
        Some(id)
    }

    /// The size of the image of a file in pixels.
    pub fn size(&self, id: u32) -> Option<(u32, u32)> {
        self.files.get(&id).map(|f| (f.header.width, f.header.height)).or_else(|| self.pixels.get(&id).map(|p| (p.image.width, p.image.height)))
    }

    /// The pixels of an image, if the page has them now.
    pub fn get(&self, id: u32) -> Option<&Image> {
        self.pixels.get(&id).map(|p| &*p.image)
    }

    /// True if the page knows that the data of the file is not valid.
    pub fn is_broken(&self, id: u32) -> bool {
        self.files.get(&id).is_some_and(|f| f.broken)
    }

    /// The pixels that the decoders made since the last call.
    pub fn take_work(&mut self) -> u64 {
        std::mem::take(&mut self.work)
    }

    /// Takes memory from the budget. The pixels of images that do not show make room, the oldest use first. `None`: the
    /// page has no room, and it frees nothing.
    pub fn reserve(&mut self, bytes: usize, foreign: bool) -> Option<Charge> {
        if self.held.room(foreign) < bytes {
            if self.available(foreign) < bytes {
                return None;
            }
            let mut old = self.unused();
            old.sort_unstable();
            // A foreign document first uses the pixels of the foreign documents again.
            for pass in [true, false] {
                for (_, id, of_foreign, _) in &old {
                    if self.held.room(foreign) < bytes && (*of_foreign || !(foreign && pass)) {
                        self.pixels.remove(id);
                    }
                }
            }
        }
        Charge::take(&self.held, bytes, foreign)
    }

    /// The number of bytes that a new image of a document can take at most.
    pub fn available(&self, foreign: bool) -> usize {
        let sum = |foreign: bool| self.unused().iter().filter(|o| o.2 || !foreign).map(|o| o.3).sum::<usize>();
        let room = self.held.limit().saturating_sub(self.held.get().saturating_sub(sum(false)));
        if foreign { room.min(self.held.foreign_limit().saturating_sub(self.held.foreign().saturating_sub(sum(true)))) } else { room }
    }

    /// The pixels that the page can free now: the last use, the id, true for a foreign document, and the bytes.
    fn unused(&self) -> Vec<(u64, u32, bool, usize)> {
        // Pixels that another thing reads now do not give memory back.
        let free = self.pixels.iter().filter(|(id, p)| p.again && !self.shown.contains(id) && Rc::strong_count(&p.image) == 1);
        free.map(|(id, p)| (p.used, *id, p.foreign, p.charge.bytes())).collect()
    }

    fn keep(&mut self, id: u32, image: Rc<Image>, charge: Charge, again: bool) {
        self.clock += 1;
        self.pixels.insert(id, Pixels { image, used: self.clock, foreign: charge.foreign(), again, charge });
    }

    /// Gives an id the pixels of a drawing or of a canvas. They stay until `remove`.
    pub fn put(&mut self, id: u32, image: Image, charge: Charge) {
        self.keep(id, Rc::new(image), charge, false);
    }

    /// Gives the pixels of an image to another id.
    pub fn move_to(&mut self, from: u32, to: u32) {
        if let Some(pixels) = self.pixels.remove(&from) {
            self.pixels.insert(to, pixels);
        }
    }

    pub fn remove(&mut self, id: u32) {
        self.pixels.remove(&id);
        let Some(file) = self.files.remove(&id) else { return };
        if let Some((small, _)) = file.small {
            self.pixels.remove(&small);
        }
        if let Some(play) = file.play {
            self.pixels.remove(&play.shows);
            self.playing.retain(|p| *p != id);
        }
    }

    /// All pixels of the image of a file, for a canvas or for a drawing of SVG. An animated image gives the frame that
    /// shows, as in Chrome. `None`: the data is not valid, or the page has no room.
    pub fn full(&mut self, id: u32) -> Option<Rc<Image>> {
        self.clock += 1;
        if let Some(file) = self.files.get_mut(&id) {
            file.used = self.clock;
            if let Some(pixels) = file.play.as_ref().filter(|p| p.shows != id).and_then(|p| self.pixels.get_mut(&p.shows)) {
                pixels.used = self.clock;
                return Some(pixels.image.clone());
            }
        }
        if !self.pixels.contains_key(&id) {
            self.decode(id, 0, id);
        }
        let pixels = self.pixels.get_mut(&id)?;
        pixels.used = self.clock;
        Some(pixels.image.clone())
    }

    /// Makes the pixels of the file `id` with a shift, for the id `to`. Returns false if there are none.
    fn decode(&mut self, id: u32, shift: u8, to: u32) -> bool {
        let Some(file) = self.files.get(&id).filter(|f| !f.broken) else { return false };
        let (header, owner) = (file.header, file.owner.clone());
        // A mask has the pixels of another image.
        let (base, color) = match file.source {
            Source::Tint(from, color) => (from, Some(color)),
            Source::File(_) => (id, None),
        };
        let full = self.pixels.get(&base).map(|p| p.image.clone());
        let need = if full.is_some() { header.bytes(shift) } else { header.work(shift) };
        let Some(working) = self.reserve(need, owner.foreign) else {
            self.refuse(&owner);
            return false;
        };
        let image = match (full, self.files.get(&base).map(|f| &f.source)) {
            (Some(full), _) => Some(reduce_image(&full, shift)),
            (None, Some(Source::File(data))) => decode_reduced(data, shift),
            _ => None,
        };
        drop(working);
        let pixels = u64::from(header.width) * u64::from(header.height);
        self.work += pixels;
        crate::work::items(pixels);
        let Some(mut image) = image.filter(|i| i.rgba.len() == header.bytes(shift)) else {
            if let Some(file) = self.files.get_mut(&id) {
                file.broken = true;
            }
            return false;
        };
        if let Some(color) = color {
            tint(&mut image, color);
        }
        // The decoder held at least these bytes.
        let charge = Charge::force(&self.held, image.rgba.len(), owner.foreign);
        self.keep(to, Rc::new(image), charge, true);
        true
    }

    /// True if the last display list shows the image in the viewport.
    pub fn shows(&self, id: u32) -> bool {
        self.shown.contains(&id)
    }

    /// Makes the pixels of the images that a part of the viewport shows, and puts the ids of the smaller images and of the
    /// frames of animated images into the list. `ratio` is the number of device pixels for each CSS pixel of the list.
    /// `now` is the time on the clock of the host: an animated image that shows for the first time starts at it.
    pub fn show(&mut self, list: &mut DisplayList, viewport: Size, ratio: f32, now: f64) {
        self.shown.clear();
        self.playing.clear();
        if self.files.is_empty() && self.pixels.is_empty() {
            return;
        }
        let mut uses = Uses::default();
        Shown::at(viewport).walk(&list.items, &mut uses);
        self.clock += 1;
        // The images that have their pixels are the first ones: they do not make room for another image.
        let mut wanted: Vec<(u32, u8)> = Vec::new();
        let mut small: HashMap<u32, (u32, u8)> = HashMap::new();
        for id in &uses.order {
            self.shown.insert(*id);
            let Some(file) = self.files.get_mut(id) else { continue };
            file.used = self.clock;
            if let (Some(play), Source::File(data)) = (file.play.as_mut(), &file.source) {
                // An animated image shows all pixels of its frame.
                self.playing.push(*id);
                if play.shows != *id && !self.pixels.contains_key(&play.shows) {
                    // The page freed the frame while the image did not show: the animation starts again.
                    let first = crate::animated::frame(data, play.first, file.header.width as usize, file.header.height as usize);
                    play.restart(*id, first.unwrap_or(play.frame));
                    play.stopped |= first.is_none();
                    play.due = None;
                }
                play.due = play.due.or(Some(now + play.frame.delay));
                if play.shows == *id {
                    wanted.push((*id, 0));
                } else {
                    small.insert(*id, (play.shows, 0));
                }
                continue;
            }
            let shift = if file.header.bytes(0) >= REDUCE_FROM { uses.of[id].shift(&file.header, ratio) } else { 0 };
            self.shown.extend(file.small.map(|s| s.0));
            wanted.push((*id, shift));
        }
        wanted.retain(|&(id, shift)| {
            let here = self.files.get(&id).and_then(|f| f.small).filter(|s| s.1 <= shift && shift > 0 && self.pixels.contains_key(&s.0));
            if let Some(s) = here {
                small.insert(id, s);
            }
            here.is_none() && (shift > 0 || !self.pixels.contains_key(&id))
        });
        for (id, shift) in wanted {
            if shift == 0 {
                if !self.decode(id, 0, id) {
                    // Without room, the image shows the pixels that it has.
                    small.extend(self.small_now(id).map(|s| (id, s)));
                }
                continue;
            }
            let old = self.files.get(&id).and_then(|f| f.small);
            let to = match old {
                Some((to, s)) if s == shift => to,
                _ => self.new_id(),
            };
            if self.decode(id, shift, to) {
                if let Some(file) = self.files.get_mut(&id) {
                    file.small = Some((to, shift));
                }
                if let Some((old, _)) = old.filter(|o| o.0 != to) {
                    self.pixels.remove(&old);
                }
                self.shown.insert(to);
                small.insert(id, (to, shift));
            } else if !self.pixels.contains_key(&id) {
                small.extend(self.small_now(id).map(|s| (id, s)));
            }
        }
        // An image shows one of its two forms. The other one can go.
        self.shown = uses.order.iter().map(|id| small.get(id).map_or(*id, |s| s.0)).collect();
        for id in &self.shown {
            if let Some(pixels) = self.pixels.get_mut(id) {
                pixels.used = self.clock;
            }
        }
        if !small.is_empty() {
            for item in &mut list.items {
                use_small(item, &small);
            }
        }
        self.trim();
    }

    /// The smaller form of an image, if it has pixels now.
    fn small_now(&self, id: u32) -> Option<(u32, u8)> {
        self.files.get(&id)?.small.filter(|s| self.pixels.contains_key(&s.0))
    }

    /// Shows the next frame of each animated image of the last display list whose time came, and puts the ids of the new
    /// frames into the list. Returns true if the list changed. The host must show the page: a hidden page does not call
    /// this.
    pub fn tick(&mut self, now: f64, list: &mut DisplayList) -> bool {
        let mut moved: HashMap<u32, (u32, u8)> = HashMap::new();
        // The frames are work of the page, not of a script: `take_work` does not give it.
        let work = self.work;
        for id in self.playing.clone() {
            let due = self.files.get(&id).and_then(|f| f.play.as_ref()).filter(|p| !p.stopped).and_then(|p| p.due);
            if !due.is_some_and(|due| due <= now) {
                continue;
            }
            if let Some((old, new)) = self.advance(id, now).filter(|(old, new)| old != new) {
                self.shown.remove(&old);
                self.shown.insert(new);
                moved.insert(old, (new, 0));
            }
        }
        self.work = work;
        if moved.is_empty() {
            return false;
        }
        for item in &mut list.items {
            use_small(item, &moved);
        }
        true
    }

    /// The time of the next frame of an animated image of the last display list.
    pub fn next_wake(&self) -> Option<f64> {
        let plays = self.playing.iter().filter_map(|id| self.files.get(id)?.play.as_ref());
        plays.filter(|p| !p.stopped).filter_map(|p| p.due).reduce(f64::min)
    }

    /// Makes the next frame of the animated image of the file `id`. Returns the id of the pixels of the frame that showed
    /// and the id of the new frame.
    fn advance(&mut self, id: u32, now: f64) -> Option<(u32, u32)> {
        let file = self.files.get_mut(&id)?;
        let Source::File(data) = &file.source else { return None };
        let (width, height) = (file.header.width as usize, file.header.height as usize);
        let owner = file.owner.clone();
        let play = file.play.as_mut()?;
        let old = play.shows;
        let Some(frame) = crate::animated::frame(data, play.frame.next, width, height) else {
            // The end of a play.
            play.ended = play.ended.saturating_add(1);
            let first = crate::animated::frame(data, play.first, width, height);
            match first.filter(|_| play.plays.is_none_or(|n| play.ended < n)) {
                Some(first) => {
                    play.restart(id, first);
                    play.due = next_due(play.due, now, first.delay);
                }
                None => play.stopped = true,
            }
            if play.stopped {
                return None;
            }
            // The first frame is the picture of the file.
            if old != id {
                self.pixels.remove(&old);
            }
            if !self.pixels.contains_key(&id) && !self.decode(id, 0, id) {
                self.stop(id);
            }
            return Some((old, id));
        };
        // The pixels of the frame that shows become the next frame. Another thing can read them now: then the page
        // copies them.
        let Some(current) = self.pixels.remove(&old) else {
            self.stop(id);
            return None;
        };
        let shared = Rc::strong_count(&current.image) > 1;
        let image = if shared {
            let copy = (*current.image).clone();
            self.pixels.insert(old, current);
            Ok(copy)
        } else {
            Err(current)
        };
        let saved = if frame.dispose == Dispose::Previous { frame.saved_bytes(width, height) } else { 0 };
        let need = frame.work() + saved + if shared { width * height * 4 } else { 0 };
        let Some(working) = self.reserve(need, owner.foreign) else {
            if let Err(current) = image {
                self.pixels.insert(old, current);
            }
            self.refuse(&owner);
            self.stop(id);
            return None;
        };
        let (mut canvas, charge) = match image {
            Ok(copy) => (copy, None),
            Err(current) => (Rc::try_unwrap(current.image).unwrap_or_else(|i| (*i).clone()), Some(current.charge)),
        };
        let file = self.files.get_mut(&id)?;
        let Source::File(data) = &file.source else { return None };
        let play = file.play.as_ref()?;
        let mut kept = None;
        let drawn = crate::animated::draw(data, &frame, &mut canvas, |canvas| {
            crate::animated::dispose(canvas, &play.frame, play.saved.as_ref().map(|s| &s.0[..]));
            if frame.dispose == Dispose::Previous {
                kept = Some(crate::animated::save(canvas, &frame));
            }
        });
        drop(working);
        crate::work::items((frame.width * frame.height) as u64);
        if drawn.is_none() {
            // The canvas did not change.
            if let Some(charge) = charge {
                self.keep(old, Rc::new(canvas), charge, true);
            }
            self.stop(id);
            return None;
        }
        let charge = charge.unwrap_or_else(|| Charge::force(&self.held, canvas.rgba.len(), owner.foreign));
        let saved = kept.map(|s| {
            let charge = Charge::force(&self.held, s.len(), owner.foreign);
            (s, charge)
        });
        let new = self.new_id();
        self.keep(new, Rc::new(canvas), charge, true);
        let play = self.files.get_mut(&id)?.play.as_mut()?;
        (play.frame, play.shows, play.saved) = (frame, new, saved);
        play.due = next_due(play.due, now, frame.delay);
        Some((old, new))
    }

    /// Stops the animation of the file `id`.
    fn stop(&mut self, id: u32) {
        if let Some(play) = self.files.get_mut(&id).and_then(|f| f.play.as_mut()) {
            play.stopped = true;
        }
    }

    /// Frees the pixels of images that do not show while the images hold more than a part of the limit.
    fn trim(&mut self) {
        if !self.holds_much() {
            return;
        }
        let much = |held: &Budget| held.get() > held.limit() / KEEP_PART;
        let much_foreign = |held: &Budget| held.foreign() > held.foreign_limit() / KEEP_PART;
        let mut old = self.unused();
        old.sort_unstable();
        for (_, id, foreign, _) in old {
            if much(&self.held) || (foreign && much_foreign(&self.held)) {
                self.pixels.remove(&id);
            }
        }
    }

    /// True if the images hold more than the part of the limit in which the pixels of all images stay.
    pub fn holds_much(&self) -> bool {
        self.held.get() > self.held.limit() / KEEP_PART || self.held.foreign() > self.held.foreign_limit() / KEEP_PART
    }

    /// True if an image had no room since the last call of `wants_search`.
    pub fn refused(&self) -> bool {
        self.full
    }

    /// Sets `refused`, and returns the old value.
    pub fn set_refused(&mut self, to: bool) -> bool {
        std::mem::replace(&mut self.full, to)
    }

    /// True if the files need so much memory that the page searches for the files that no document uses.
    pub fn wants_search(&mut self) -> bool {
        let much = |held: &Budget| held.get() > held.limit() / 4 * 3 || held.foreign() > held.foreign_limit() / 4 * 3;
        let full = std::mem::take(&mut self.full) || much(&self.held) || much(&self.file_bytes);
        // Without a new file, the last search found all of them.
        full && std::mem::replace(&mut self.searched, self.came) != self.came
    }

    /// The last use of an image.
    pub fn used(&self, id: u32) -> u64 {
        self.files.get(&id).map_or(0, |f| f.used)
    }
}

/// Gives each pixel a color times its alpha value.
pub(crate) fn tint(image: &mut Image, [r, g, b, a]: [u8; 4]) {
    for pixel in image.rgba.as_chunks_mut::<4>().0 {
        let alpha = (pixel[3] as u32 * a as u32 + 127) / 255;
        *pixel = [r, g, b, alpha as u8];
    }
}

/// Puts the smaller image into an item. `small` has the id and the shift for the id of each image that has one.
fn use_small(item: &mut DisplayItem, small: &HashMap<u32, (u32, u8)>) {
    match item {
        DisplayItem::Image { image, source, .. } => {
            if let Some((id, shift)) = small.get(&image.0) {
                let k = 1.0 / (1u32 << shift) as f32;
                (*image, *source) = (ImageId(*id), Rect::new(source.x * k, source.y * k, source.width * k, source.height * k));
            }
        }
        DisplayItem::PushEffect { mask: Some(mask), .. } => {
            // A layer has no group.
            for item in mask.layers.iter_mut().flat_map(|l| &mut l.items) {
                if matches!(item, DisplayItem::Image { .. }) {
                    use_small(item, small);
                }
            }
        }
        _ => {}
    }
}

/// How the viewport shows an image.
#[derive(Clone, Copy, Default)]
struct Use {
    /// The largest number of CSS pixels for each pixel of the image.
    scale: f32,
    /// The size of the largest part of the image that an item shows.
    part: [f32; 2],
    /// The image must have all pixels.
    whole: bool,
}

impl Use {
    /// The largest shift that leaves one pixel for each device pixel.
    fn shift(&self, header: &Header, ratio: f32) -> u8 {
        // An image that shows only in small parts is a sheet of icons: a smaller form mixes the icons at their borders.
        let sheet = self.part[0] * 2.0 < header.width as f32 || self.part[1] * 2.0 < header.height as f32;
        if self.whole || sheet || !self.scale.is_finite() {
            return 0;
        }
        (0..=MAX_SHIFT).rev().find(|s| self.scale * ratio * (1u32 << s) as f32 <= 1.001).unwrap_or(0)
    }
}

/// The images that a part of the viewport shows, in paint order.
#[derive(Default)]
pub(crate) struct Uses {
    of: HashMap<u32, Use>,
    order: Vec<u32>,
}

impl Uses {
    pub fn ids(self) -> HashSet<u32> {
        self.order.into_iter().collect()
    }
}

/// The part of the viewport that an item of a display list can change: the clip in the coordinates of the viewport, and
/// the transform to them.
#[derive(Clone, Copy)]
pub(crate) struct Shown {
    clip: Rect,
    tf: Tf,
    /// A filter or a projection moves the pixels: each item can show.
    all: bool,
    /// A projection: the scale of an item is not known.
    turned: bool,
}

impl Shown {
    pub fn at(viewport: Size) -> Shown {
        Shown { clip: Rect::new(0.0, 0.0, viewport.width, viewport.height), tf: Tf::IDENTITY, all: false, turned: false }
    }

    /// The part of the clip that contains the points.
    fn cut(&self, points: impl Iterator<Item = (f32, f32)>) -> Rect {
        let around = crate::svg::box_of(points.map(|(x, y)| self.tf.apply(x, y)));
        around.map_or(Rect::new(0.0, 0.0, 0.0, 0.0), |[x, y, w, h]| self.clip.intersect(&Rect::new(x, y, w, h)))
    }

    fn cut_rect(&self, r: &Rect) -> Rect {
        self.cut([(r.x, r.y), (r.right(), r.y), (r.x, r.bottom()), (r.right(), r.bottom())].into_iter())
    }

    /// The scales of the two axes.
    fn scales(&self) -> [f32; 2] {
        [self.tf.a.hypot(self.tf.b), self.tf.c.hypot(self.tf.d)]
    }

    /// A filter moves the pixels by at most `by` CSS pixels.
    fn spread(&mut self, by: f32) {
        let [x, y] = self.scales();
        let by = by * x.max(y);
        self.clip = Rect::new(self.clip.x - by, self.clip.y - by, self.clip.width + 2.0 * by, self.clip.height + 2.0 * by);
        self.all |= !by.is_finite();
    }

    /// Finds the images that show.
    pub fn walk(self, items: &[DisplayItem], out: &mut Uses) {
        let mut around = Vec::new();
        let mut now = self;
        for item in items {
            let mut inner = now;
            match item {
                DisplayItem::Image { rect, image, source, sampling, .. } => {
                    if now.all || !now.cut_rect(rect).is_empty() {
                        now.add(rect, image.0, source, *sampling, out);
                    }
                    continue;
                }
                DisplayItem::PushClip { rect, .. } => inner.clip = now.cut_rect(rect),
                DisplayItem::PushClipPolygon { points, .. } => inner.clip = now.cut(points.iter().map(|p| (p.x, p.y))),
                DisplayItem::PushTransform { matrix: [a, b, c, d, e, f] } => inner.tf = now.tf.then(&Tf { a: *a, b: *b, c: *c, d: *d, e: *e, f: *f }),
                DisplayItem::PushProjection { .. } => (inner.all, inner.turned) = (true, true),
                // The blur has three times its standard deviation, which is one half of the radius.
                DisplayItem::PushBlur { radius, .. } => inner.spread(radius * 1.5 + 1.0),
                DisplayItem::PushOpacity { .. } => {}
                DisplayItem::PushEffect { filters, mask, .. } => {
                    for layer in mask.iter().flat_map(|m| &m.layers) {
                        // A layer has no group.
                        now.walk(&layer.items, out);
                    }
                    for filter in filters {
                        match filter {
                            Filter::Blur(dev) => inner.spread(dev * 3.0 + 1.0),
                            Filter::DropShadow { offset: Point { x, y }, std_dev, .. } => inner.spread(std_dev * 3.0 + x.abs().max(y.abs()) + 1.0),
                            Filter::Svg { .. } => inner.all = true,
                            _ => {}
                        }
                    }
                }
                DisplayItem::PopClip | DisplayItem::PopTransform | DisplayItem::PopProjection | DisplayItem::PopOpacity | DisplayItem::PopBlur | DisplayItem::PopEffect => {
                    now = around.pop().unwrap_or(self);
                    continue;
                }
                _ => continue,
            }
            around.push(std::mem::replace(&mut now, inner));
        }
    }

    fn add(&self, rect: &Rect, id: u32, source: &Rect, sampling: Sampling, out: &mut Uses) {
        let [x, y] = self.scales();
        let scale = (rect.width * x / source.width).max(rect.height * y / source.height);
        let used = out.of.entry(id).or_insert_with(|| {
            out.order.push(id);
            Use::default()
        });
        // `max` drops a value that is not a number.
        used.scale = used.scale.max(scale);
        used.part = [used.part[0].max(source.width), used.part[1].max(source.height)];
        used.whole |= self.turned || sampling != Sampling::Smooth;
    }
}
