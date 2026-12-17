//! A media host for tests: it plays one trivial format, so that a page shows the full way without a codec.
//!
//! The format has no compression and no sound. All numbers are `u32` in little endian:
//!
//! - the text `GRM1`, the width, the height, the number of frames, and the time of a frame in milliseconds;
//! - for each frame, `width * height * 3` bytes of RGB. A file with the width 0 is silent audio without these bytes.
//!
//! The MIME types are `video/x-gloria-raw` and `audio/x-gloria-raw`.

use gloria::host::{CanPlay, Clock, MediaCommand, MediaEvent, MediaFile, MediaFrame, MediaHost, MediaRead, MediaReady, MediaSource, PlayerId};
use std::collections::HashMap;

pub const VIDEO_TYPE: &str = "video/x-gloria-raw";
pub const AUDIO_TYPE: &str = "audio/x-gloria-raw";
const HEAD: usize = 20;
/// The largest number of pixels of a frame.
const MAX_PIXELS: u64 = 4096 * 4096;

/// Makes a file. `frames` has the RGB bytes of each frame.
pub fn raw_media(width: u32, height: u32, frame_ms: u32, frames: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"GRM1".to_vec();
    for n in [width, height, frames.len() as u32, frame_ms] {
        out.extend(n.to_le_bytes());
    }
    for frame in frames {
        assert_eq!(frame.len(), width as usize * height as usize * 3);
        out.extend(frame);
    }
    out
}

#[derive(Clone, Copy)]
struct Head {
    width: u32,
    height: u32,
    frames: u32,
    frame_ms: u32,
}

impl Head {
    /// The header of a file. The bytes come from the network: each number can be wrong.
    fn read(bytes: &[u8; HEAD]) -> Option<Head> {
        let n = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
        let head = Head { width: n(4), height: n(8), frames: n(12), frame_ms: n(16) };
        let size = u64::from(head.width) * u64::from(head.height);
        (&bytes[..4] == b"GRM1" && head.frames > 0 && head.frame_ms > 0 && size <= MAX_PIXELS).then_some(head)
    }

    fn duration(&self) -> f64 {
        f64::from(self.frames) * f64::from(self.frame_ms) / 1000.0
    }

    fn frame_bytes(&self) -> usize {
        self.width as usize * self.height as usize * 3
    }
}

#[derive(Default)]
struct Player {
    head: Option<Head>,
    /// The frame in work: its number, and the bytes that came.
    loading: Option<(u32, Vec<u8>)>,
    /// The frame that shows, and true after the page took it.
    shown: Option<(u32, Vec<u8>, bool)>,
    playing: bool,
    seeking: bool,
    ended: bool,
    ready: bool,
    /// The position in seconds at the time `since` of the clock.
    position: f64,
    since: f64,
    rate: f64,
}

impl Player {
    fn now(&self, now: f64) -> f64 {
        let end = self.head.map_or(0.0, |h| h.duration());
        let moves = self.playing && self.ready && !self.seeking;
        (self.position + if moves { (now - self.since) / 1000.0 * self.rate } else { 0.0 }).min(end)
    }

    /// The position goes on from its place of now.
    fn settle(&mut self, now: f64) {
        self.position = self.now(now);
        self.since = now;
    }

    fn wanted(&self, head: &Head) -> u32 {
        ((self.position * 1000.0 / f64::from(head.frame_ms) + 1e-6) as u32).min(head.frames - 1)
    }

    /// Reads the frame of the position. True: the player has it.
    fn load(&mut self, head: &Head, file: &mut MediaFile) -> bool {
        let want = self.wanted(head);
        if head.frame_bytes() == 0 || self.shown.as_ref().is_some_and(|s| s.0 == want) {
            return true;
        }
        let (_, mut bytes) = self.loading.take().filter(|l| l.0 == want).unwrap_or((want, Vec::new()));
        let start = HEAD as u64 + u64::from(want) * head.frame_bytes() as u64;
        let mut part = [0; 16 * 1024];
        while bytes.len() < head.frame_bytes() {
            let room = part.len().min(head.frame_bytes() - bytes.len());
            match file.read(start + bytes.len() as u64, &mut part[..room]) {
                MediaRead::Bytes(n) => bytes.extend(&part[..n]),
                MediaRead::Wait => {
                    self.loading = Some((want, bytes));
                    return false;
                }
                // The file is shorter than its header says: the rest of the frame is black.
                MediaRead::End => bytes.resize(head.frame_bytes(), 0),
            }
        }
        self.shown = Some((want, bytes, false));
        true
    }
}

/// The media host for the format of this module. The clock is the clock of the page.
pub struct RawMedia {
    clock: Box<dyn Clock>,
    players: HashMap<PlayerId, Player>,
}

impl RawMedia {
    pub fn new(clock: Box<dyn Clock>) -> RawMedia {
        RawMedia { clock, players: HashMap::new() }
    }
}

impl MediaHost for RawMedia {
    fn can_play(&self, mime_type: &str) -> CanPlay {
        let essence = mime_type.split(';').next().unwrap_or_default().trim();
        if [VIDEO_TYPE, AUDIO_TYPE].iter().any(|t| t.eq_ignore_ascii_case(essence)) { CanPlay::Probably } else { CanPlay::No }
    }

    fn open(&mut self, player: PlayerId, _source: &MediaSource) -> bool {
        // The header says if the player can play the file: a server can give a wrong type.
        self.players.insert(player, Player { rate: 1.0, ..Default::default() });
        true
    }

    fn poll(&mut self, player: PlayerId, file: &mut MediaFile) -> Option<MediaEvent> {
        let now = self.clock.now();
        let p = self.players.get_mut(&player)?;
        let Some(head) = p.head else {
            let mut bytes = [0; HEAD];
            let mut have = 0;
            while have < HEAD {
                match file.read(have as u64, &mut bytes[have..]) {
                    MediaRead::Bytes(n) => have += n,
                    MediaRead::Wait => return None,
                    MediaRead::End => break,
                }
            }
            let Some(head) = Head::read(&bytes) else { return Some(MediaEvent::Error("The file is not in the format GRM1".to_string())) };
            p.head = Some(head);
            return Some(MediaEvent::Metadata { duration: head.duration(), width: head.width, height: head.height });
        };
        p.settle(now);
        let loaded = p.load(&head, file);
        if p.seeking {
            if !loaded {
                return None;
            }
            p.seeking = false;
            return Some(MediaEvent::Seeked);
        }
        if loaded != p.ready {
            p.ready = loaded;
            return Some(MediaEvent::Ready(if loaded { MediaReady::Enough } else { MediaReady::Current }));
        }
        if p.playing && !p.ended && p.position >= head.duration() {
            p.ended = true;
            return Some(MediaEvent::Ended);
        }
        None
    }

    fn command(&mut self, player: PlayerId, command: MediaCommand) {
        let now = self.clock.now();
        let Some(p) = self.players.get_mut(&player) else { return };
        p.settle(now);
        match command {
            MediaCommand::Play => (p.playing, p.ended) = (true, false),
            MediaCommand::Pause => p.playing = false,
            MediaCommand::Seek(to) => (p.position, p.seeking, p.ended) = (to, true, false),
            MediaCommand::Rate { rate, .. } => p.rate = rate,
            // The format has no sound.
            MediaCommand::Volume(_) => {}
        }
    }

    fn position(&mut self, player: PlayerId) -> f64 {
        let now = self.clock.now();
        self.players.get(&player).map_or(0.0, |p| p.now(now))
    }

    fn frame(&mut self, player: PlayerId) -> Option<MediaFrame> {
        let p = self.players.get_mut(&player)?;
        let head = p.head?;
        let (index, bytes, taken) = p.shown.as_mut()?;
        if std::mem::replace(taken, true) {
            return None;
        }
        let rgba = bytes.as_chunks::<3>().0.iter().flat_map(|c| [c[0], c[1], c[2], 255]).collect();
        let time = |n: u32| f64::from(n) * f64::from(head.frame_ms) / 1000.0;
        Some(MediaFrame { width: head.width, height: head.height, rgba, time: time(*index), until: time(*index + 1) })
    }

    fn close(&mut self, player: PlayerId) {
        self.players.remove(&player);
    }
}
