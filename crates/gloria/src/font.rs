//! Web fonts: the font faces of a document, the faces that its text uses, and the fonts that the host has.
//!
//! The design is in docs/browser-design.md, section 6, "Web fonts".
//!
//! - `FontSet` has the `@font-face` rules of one document and the state of each face. `FontSet::scan` reads the
//!   fragment tree after a layout and finds the faces that text uses and that the page did not ask for.
//! - `PageText` is the Text interface that the page uses. It gives each `FontQuery` the fonts of the document
//!   of the current frame, and it removes the fonts of a document that went away.
//! - The `FontFace` objects of a script are faces of the `FontSet` too (`add_script_face`): a face that the
//!   script put into `document.fonts` takes part in the font matching as a face of a rule does. Each face has a
//!   number (`FaceId`) that the bindings use (`crate::js::fonts`).
//!
//! The engine does not read a font file. The host gets the bytes (`TextHost::add_font`).

use crate::count::Kept;
use crate::css::font_face::{FontDisplay, FontFaceRule, FontSource};
use crate::css::sheet::MediaList;
use crate::host::{FontAbilities, FontError, FontFormats, FontId, FontMetrics, FontQuery, FontSettings, Glyph, TextHost, WebFontFace, WebFontId};
use crate::dom::{Dom, DomTree};
use crate::layout::fragment::{BoxContent, FragKind, Fragment};
use crate::paint::DisplayItem;
use crate::style::{ComputedStyle, Display, FontProps, FontSizeAdjust};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

/// The largest number of `@font-face` rules of one style sheet, and of one document. A later rule is not read.
pub const MAX_FONT_FACE_RULES: usize = 256;

/// The bytes of the `@font-face` rules that a document keeps without a count after their sheet went away
/// (`FontSet::release_rules`).
const MAX_RELEASED_RULES: usize = 64 << 10;
/// The largest size of one font file, in bytes. A larger file is a font that failed.
pub const MAX_FONT_FILE_BYTES: usize = 2 * 1024 * 1024;
/// The largest number of font files that one document asks for. Text that needs one more face has the fallback font.
pub const MAX_FONT_FILES: usize = 16;
/// The largest sum of the sizes of the font files of one document, in bytes.
pub const MAX_FONT_BYTES: usize = 8 * 1024 * 1024;

/// The largest number of `FontFace` objects of one document that a script can hold at one time.
pub const MAX_SCRIPT_FACES: usize = 1024;

/// The number of a face of a document. The faces of the rules and the faces of the scripts have numbers of one
/// series; a number is never used again in the document.
pub(crate) type FaceId = u32;

/// The state of a face, as `FontFace.status` gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FaceStatus {
    Unloaded = 0,
    Loading = 1,
    Loaded = 2,
    Error = 3,
}

/// The time that `font-display: optional` gives a font to arrive, in milliseconds.
const OPTIONAL_PERIOD_MS: f64 = 100.0;
/// The time that `font-display: fallback` gives a font to arrive: the block period and the swap period.
const FALLBACK_PERIOD_MS: f64 = 3100.0;

/// The family names that each host has: a font of a page that comes after one of them in a list is not used.
const GENERIC: [&str; 14] = [
    "serif", "sans-serif", "monospace", "cursive", "fantasy", "system-ui", "ui-serif", "ui-sans-serif", "ui-monospace", "ui-rounded", "emoji",
    "math", "-apple-system", "blinkmacsystemfont",
];

/// What the font matching compares: the width in percent, the style, and the weight.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Wanted {
    pub width: f32,
    pub italic: bool,
    pub weight: u16,
}

impl Wanted {
    pub(crate) fn of(style: &ComputedStyle) -> Wanted {
        Wanted { width: style.inherited.font.stretch.0, italic: style.font_style.is_slanted(), weight: style.font_weight }
    }
}

/// How well a face fits: a smaller value is a better fit (CSS Fonts Level 4, section 5.2). The width counts first,
/// then the style, then the weight.
fn rank(face_width: (f32, f32), face_weight: (u16, u16), face_italic: bool, wanted: &Wanted) -> (u8, u32, bool, u8, u16) {
    let Wanted { width, italic, weight } = *wanted;
    let narrower = width <= 100.0;
    // A normal or narrow width takes a narrower face first, and a wide one takes a wider face first.
    let (width_class, width_distance) = if width < face_width.0 {
        (if narrower { 2 } else { 1 }, face_width.0 - width)
    } else if width > face_width.1 {
        (if narrower { 1 } else { 2 }, width - face_width.1)
    } else {
        (0, 0.0)
    };
    let (low, high) = face_weight;
    let (class, distance) = if (low..=high).contains(&weight) {
        (0, 0)
    } else if (400..=500).contains(&weight) {
        // First the weights up to 500, then the lighter ones, then the heavier ones.
        if low > weight && low <= 500 {
            (1, low - weight)
        } else if high < weight {
            (2, weight - high)
        } else {
            (3, low - weight)
        }
    } else if weight < 400 {
        if high < weight { (1, weight - high) } else { (2, low - weight) }
    } else if low > weight {
        (1, low - weight)
    } else {
        (2, weight - high)
    };
    (width_class, (width_distance * 100.0) as u32, face_italic != italic, class, distance)
}

/// A font of the document that the host has.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LoadedFace {
    id: WebFontId,
    /// The family name in lower case.
    family: String,
    width: (f32, f32),
    weight: (u16, u16),
    italic: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum FaceState {
    /// No text used the face.
    Unloaded,
    /// The request is open. The number is the time of its start.
    Loading(f64),
    Loaded(WebFontId),
    /// The file did not arrive, the host did not take it, a limit stopped it, or it came too late for its
    /// `font-display`. The page does not ask again.
    Failed,
}

struct Face {
    id: FaceId,
    rule: Kept<FontFaceRule>,
    state: FaceState,
    /// The number of entries of `src` that the page used or passed. After a file that failed, the page asks
    /// for the next entry.
    tried: usize,
    /// For a face of a script: the face is alive while its `FontFace` object is (`crate::js::fonts`).
    script: Option<Weak<()>>,
    /// For a face of a script: true while the face is in the set of the document (`document.fonts`).
    in_set: bool,
}

impl Face {
    fn status(&self) -> FaceStatus {
        match self.state {
            FaceState::Unloaded => FaceStatus::Unloaded,
            FaceState::Loading(_) => FaceStatus::Loading,
            FaceState::Loaded(_) => FaceStatus::Loaded,
            FaceState::Failed => FaceStatus::Error,
        }
    }
}

/// The font faces of one document.
#[derive(Default)]
pub(crate) struct FontSet {
    /// The rules of the last `set_rules`.
    rules: Vec<Kept<FontFaceRule>>,
    /// One face for each rule. Two rules with the same descriptors are one face.
    faces: Vec<Face>,
    /// The faces of the `FontFace` objects of the scripts. The faces in the set of the document are in the
    /// order in which the script put them into the set.
    script: Vec<Face>,
    /// The indexes of the faces of each family that take part in the font matching: the faces of the rules, then
    /// the faces of the scripts in the set (an index after the faces of the rules is an index of `script`). The
    /// key is the family name in lower case.
    families: HashMap<String, Vec<usize>>,
    /// The number of the next face.
    next_id: FaceId,
    /// The fonts that the host has, in the order of the rules. `PageText` has a copy of the pointer.
    loaded: Rc<Vec<LoadedFace>>,
    /// The fonts of this document are alive while the token is.
    token: Rc<()>,
    /// The number of files that the document asked for, and the sum of the sizes of the files that arrived.
    files: usize,
    bytes: usize,
}

impl FontSet {
    /// Takes the rules out of the count, because the sheet of a rule can go away: the font set must not take the room of the
    /// next parse of the sheet. The rules of a normal page are small, and they stay with their fonts, so the document needs
    /// no new load. A rule after the first `MAX_RELEASED_RULES` bytes keeps its count, or it goes away if `all` is true.
    pub(crate) fn release_rules(&mut self, all: bool, text: &mut PageText) {
        use crate::count::Deep;
        if self.rules.is_empty() {
            return;
        }
        let _outside = crate::count::outside();
        let mut room = MAX_RELEASED_RULES;
        let mut kept = Vec::new();
        for rule in &self.rules {
            let bytes = rule.deep() + rule.media.iter().map(|m| m.deep()).sum::<usize>();
            if bytes > room {
                if all {
                    break;
                }
                kept.push(rule.clone());
                continue;
            }
            room -= bytes;
            let mut copy = FontFaceRule::clone(rule);
            copy.media = copy.media.iter().map(|m| Kept::new(MediaList::clone(m))).collect();
            kept.push(Kept::new(copy));
        }
        if kept.len() < self.rules.len() {
            self.set_rules(&kept, text);
        }
        for face in &mut self.faces {
            if let Some(rule) = kept.iter().find(|r| **r == face.rule) {
                face.rule = rule.clone();
            }
        }
        self.rules = kept;
    }

    /// Makes the rules of the document the rules of the cascade. A rule that stays keeps its state and its font.
    /// Returns true if the host lost a font: then the text needs a new layout.
    pub(crate) fn set_rules(&mut self, rules: &[Kept<FontFaceRule>], text: &mut PageText) -> bool {
        let rules = &rules[..rules.len().min(MAX_FONT_FACE_RULES)];
        if self.rules.len() == rules.len() && self.rules.iter().zip(rules).all(|(a, b)| Kept::ptr_eq(a, b)) {
            return false;
        }
        self.rules = rules.to_vec();
        let mut old = std::mem::take(&mut self.faces);
        for rule in rules {
            if self.faces.iter().any(|f| f.rule == *rule) {
                continue;
            }
            // The same rule, or a rule with the same text in a sheet that the page parsed again.
            let found = old.iter().position(|f| Kept::ptr_eq(&f.rule, rule)).or_else(|| old.iter().position(|f| f.rule == *rule));
            let (id, state, tried) = match found {
                Some(at) => {
                    let face = old.swap_remove(at);
                    (face.id, face.state, face.tried)
                }
                None => {
                    self.next_id += 1;
                    (self.next_id, FaceState::Unloaded, 0)
                }
            };
            self.faces.push(Face { id, rule: rule.clone(), state, tried, script: None, in_set: true });
        }
        let mut lost = false;
        for face in old {
            if let FaceState::Loaded(id) = face.state {
                text.remove(id);
                lost = true;
            }
        }
        self.refresh(text);
        lost
    }

    /// The face at an index of `families`.
    fn at(&self, index: usize) -> &Face {
        self.faces.get(index).unwrap_or_else(|| &self.script[index - self.faces.len()])
    }

    fn at_mut(&mut self, index: usize) -> &mut Face {
        let rules = self.faces.len();
        self.faces.get_mut(index).unwrap_or_else(|| &mut self.script[index - rules])
    }

    /// The faces that take part in the font matching, with their indexes: the faces of the rules, then the
    /// faces of the scripts in the set of the document.
    fn matched(&self) -> impl Iterator<Item = (usize, &Face)> {
        self.faces.iter().chain(&self.script).enumerate().filter(|(_, f)| f.in_set)
    }

    fn index_of(&self, id: FaceId) -> Option<usize> {
        self.faces.iter().chain(&self.script).position(|f| f.id == id)
    }

    /// Makes the index of the families and the list of the fonts that the host has, and gives the list to the
    /// Text interface.
    fn refresh(&mut self, text: &mut PageText) {
        let mut families: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, face) in self.matched() {
            families.entry(face.rule.family.to_ascii_lowercase()).or_default().push(i);
        }
        self.families = families;
        let loaded = self.matched().map(|(_, f)| f).filter_map(|f| match f.state {
            FaceState::Loaded(id) => Some(LoadedFace { id, family: f.rule.family.to_ascii_lowercase(), width: f.rule.width, weight: f.rule.weight, italic: f.rule.italic }),
            _ => None,
        });
        self.loaded = Rc::new(loaded.collect());
        text.set_faces(&self.loaded);
    }

    /// The fonts of the document that the host has. `Core::swap_frame` gives them to the Text interface.
    pub(crate) fn loaded(&self) -> &Rc<Vec<LoadedFace>> {
        &self.loaded
    }

    /// True if a face waits for text that uses it, and the document can ask for one more file.
    pub(crate) fn can_load(&self) -> bool {
        self.files < MAX_FONT_FILES && self.bytes < MAX_FONT_BYTES && self.matched().any(|(_, f)| f.state == FaceState::Unloaded)
    }

    /// The faces of a family list that fit best: for each family of the document before the
    /// first generic family, the faces with the best rank.
    fn best(&self, families: &[String], wanted: &Wanted) -> Vec<usize> {
        let mut out = Vec::new();
        for name in families {
            let name = name.to_ascii_lowercase();
            if GENERIC.contains(&name.as_str()) {
                break;
            }
            let Some(faces) = self.families.get(&name) else { continue };
            let of = |i: &usize| rank(self.at(*i).rule.width, self.at(*i).rule.weight, self.at(*i).rule.italic, wanted);
            let Some(best) = faces.iter().map(&of).min() else { continue };
            out.extend(faces.iter().copied().filter(|i| of(i) == best));
        }
        out
    }

    /// Finds the faces that the text of a fragment tree uses and that the page did not ask for. The walk
    /// reads the text fragments and the text of the `svg` elements: text without a box (`display: none`) asks for
    /// no font. Returns the faces in the order of the set, not more than the document can load.
    pub(crate) fn scan(&self, root: &Fragment, dom: &Dom) -> Vec<FaceId> {
        let mut wanted: Vec<usize> = Vec::new();
        // The faces of each font selection that are not loaded. The key has the address of the family list.
        let mut selections: HashMap<(usize, u16, bool, u32), Vec<usize>> = HashMap::new();
        let mut add = |style: &ComputedStyle, text: &str| {
            let query = Wanted::of(style);
            let key = (style.font_family.address(), query.weight, query.italic, query.width.to_bits());
            let faces = selections.entry(key).or_insert_with(|| {
                let mut faces = self.best(&style.font_family, &query);
                faces.retain(|i| self.at(*i).state == FaceState::Unloaded);
                faces
            });
            faces.retain(|i| {
                let uses = text.chars().any(|c| self.at(*i).rule.has_char(c));
                if uses {
                    wanted.push(*i);
                }
                !uses
            });
        };
        // A list of work, not recursion: the tree can be deep.
        let mut work: Vec<&Fragment> = vec![root];
        while let Some(f) = work.pop() {
            work.extend(f.children.iter());
            match &f.kind {
                FragKind::Text(t) => add(&t.style, &t.text),
                FragKind::Box(b) if matches!(b.content, BoxContent::Svg) => {
                    for n in b.node.into_iter().flat_map(|n| dom.descendants(n)) {
                        let style = dom.parent(n).and_then(|p| dom.style(p)).filter(|s| s.display != Display::None);
                        if let (Some(text), Some(style)) = (dom.text(n), style) {
                            add(style, text);
                        }
                    }
                }
                _ => {}
            }
        }
        wanted.sort_unstable();
        wanted.dedup();
        wanted.truncate(MAX_FONT_FILES.saturating_sub(self.files));
        wanted.into_iter().map(|i| self.at(i).id).collect()
    }

    /// The faces of the set that a font and a text select (CSS Font Loading, "find the matching font faces"):
    /// for each family before the first generic family, the faces with the best fit whose ranges have a
    /// character of the text. The faces are in the order of the set.
    pub(crate) fn matching(&self, families: &[String], wanted: &Wanted, text: &str) -> Vec<FaceId> {
        // The characters in order: a range finds a character with a binary search, so a long text with many
        // faces does not take long.
        let mut chars: Vec<u32> = text.chars().map(|c| c as u32).collect();
        chars.sort_unstable();
        chars.dedup();
        let has = |(first, last): &(u32, u32)| chars.get(chars.partition_point(|c| c < first)).is_some_and(|c| c <= last);
        let mut found = self.best(families, wanted);
        found.retain(|i| self.at(*i).rule.ranges.iter().any(has));
        found.sort_unstable();
        found.dedup();
        found.into_iter().map(|i| self.at(i).id).collect()
    }

    /// The faces of the rules, in the order of the rules.
    pub(crate) fn rule_faces(&self) -> impl Iterator<Item = (FaceId, &FontFaceRule, FaceStatus)> {
        self.faces.iter().map(|f| (f.id, &*f.rule, f.status()))
    }

    /// The state of each face of the document: the faces of the rules and the faces of the scripts.
    pub(crate) fn states(&self) -> impl Iterator<Item = (FaceId, FaceStatus)> + '_ {
        self.faces.iter().chain(&self.script).map(|f| (f.id, f.status()))
    }

    /// The state of a face. `None`: the document has no such face.
    pub(crate) fn status(&self, id: FaceId) -> Option<FaceStatus> {
        self.index_of(id).map(|i| self.at(i).status())
    }

    /// True if the face is a face of a script of the document.
    pub(crate) fn is_script_face(&self, id: FaceId) -> bool {
        self.script.iter().any(|f| f.id == id)
    }

    /// Adds the face of a new `FontFace` object of a script. The face is alive while `token` is. `None`: the
    /// document has `MAX_SCRIPT_FACES` faces of scripts that are alive.
    pub(crate) fn add_script_face(&mut self, rule: FontFaceRule, token: &Rc<()>, text: &mut PageText) -> Option<FaceId> {
        self.sweep(text);
        if self.script.len() >= MAX_SCRIPT_FACES {
            return None;
        }
        self.next_id += 1;
        let id = self.next_id;
        self.script.push(Face { id, rule: Kept::new(rule), state: FaceState::Unloaded, tried: 0, script: Some(Rc::downgrade(token)), in_set: false });
        Some(id)
    }

    /// Removes the faces of the `FontFace` objects that the collector freed. The host loses their fonts.
    fn sweep(&mut self, text: &mut PageText) {
        let before = self.script.len();
        self.script.retain(|f| {
            let alive = f.script.as_ref().is_some_and(|t| t.strong_count() > 0);
            if let (false, FaceState::Loaded(id)) = (alive, f.state) {
                text.remove(id);
            }
            alive
        });
        if self.script.len() != before {
            self.refresh(text);
        }
    }

    /// Gives the host the bytes of the face of a script whose source is binary data. `Ok(n)`: the host has the
    /// font, and it holds `n` bytes for it (the bytes, or the font of a WOFF 2 file). The face is then loaded,
    /// or else it failed.
    pub(crate) fn load_script_bytes(&mut self, id: FaceId, bytes: &[u8], text: &mut PageText) -> Result<usize, &'static str> {
        let Some(face) = self.script.iter_mut().find(|f| f.id == id) else { return Err("the face is not a face of the document") };
        face.state = FaceState::Failed;
        if bytes.len() > MAX_FONT_FILE_BYTES {
            return Err("the data is larger than the limit of a font file");
        }
        let decoded;
        let bytes = if crate::woff2::is_woff2(bytes) && !text.font_formats().contains(FontFormats::WOFF2) {
            decoded = crate::woff2::decode(bytes, MAX_FONT_BYTES).map_err(|_| "the WOFF 2 data is not correct, or the font is larger than the limit")?;
            &decoded[..]
        } else {
            bytes
        };
        let descriptor = WebFontFace { family: &face.rule.family, weight: face.rule.weight, italic: face.rule.italic, unicode_ranges: &face.rule.ranges };
        let id = text.add(&self.token, &descriptor, bytes).map_err(|_| "the data is not a font that the host can use")?;
        face.state = FaceState::Loaded(id);
        let held = bytes.len();
        self.refresh(text);
        Ok(held)
    }

    /// Puts the face of a script into the set of the document, or takes it out. A face that goes into the set
    /// comes after the other faces of the set. Returns true if the font matching changed.
    pub(crate) fn set_member(&mut self, id: FaceId, member: bool, text: &mut PageText) -> bool {
        let Some(at) = self.script.iter().position(|f| f.id == id) else { return false };
        if self.script[at].in_set == member {
            return false;
        }
        let mut face = self.script.remove(at);
        face.in_set = member;
        self.script.push(face);
        self.refresh(text);
        true
    }

    /// The family of a face, for a message.
    pub(crate) fn family(&self, id: FaceId) -> Option<String> {
        self.index_of(id).map(|i| self.at(i).rule.family.clone())
    }

    /// The rule of a face of a script, for a change of a descriptor.
    pub(crate) fn script_rule(&self, id: FaceId) -> Option<&FontFaceRule> {
        self.script.iter().find(|f| f.id == id).map(|f| &*f.rule)
    }

    /// Gives the face of a script the descriptors of a new rule. The host keeps the ranges that it got with the
    /// font. Returns true if the font matching changed.
    pub(crate) fn set_script_rule(&mut self, id: FaceId, rule: FontFaceRule, text: &mut PageText) -> bool {
        let Some(face) = self.script.iter_mut().find(|f| f.id == id) else { return false };
        face.rule = Kept::new(rule);
        let changed = face.in_set;
        self.refresh(text);
        changed
    }

    /// The rule of a face, and the first file of its `src` that the host reads. A file whose format is not
    /// known counts as one that the host reads, if the host reads a format. `None` for the file: the face does
    /// not wait, or it failed now. A face fails also when the document asked for `MAX_FONT_FILES` files or
    /// got `MAX_FONT_BYTES` bytes (`scan` gives no more faces than the document can load).
    pub(crate) fn begin(&mut self, id: FaceId, formats: FontFormats, now: f64) -> Option<(Kept<FontFaceRule>, FontSource)> {
        let index = self.index_of(id)?;
        if self.at(index).state != FaceState::Unloaded {
            return None;
        }
        let full = self.files >= MAX_FONT_FILES || self.bytes >= MAX_FONT_BYTES;
        let face = self.at_mut(index);
        if full {
            face.state = FaceState::Failed;
            return None;
        }
        let supported = |s: &&FontSource| match s.format() {
            Some(format) => formats.contains(format),
            None => formats != FontFormats::NONE,
        };
        let next = face.rule.sources.iter().enumerate().skip(face.tried).find(|(_, s)| supported(s)).map(|(at, s)| (at, s.clone()));
        match next {
            Some((at, source)) => {
                face.tried = at + 1;
                face.state = FaceState::Loading(now);
                let rule = face.rule.clone();
                self.files += 1;
                Some((rule, source))
            }
            None => {
                face.state = FaceState::Failed;
                None
            }
        }
    }

    /// The file of a face arrived (`bytes`), or its request failed (`None`). Returns true if the host has a new
    /// font: then the text needs a new layout.
    pub(crate) fn finish(&mut self, id: FaceId, bytes: Option<&[u8]>, now: f64, text: &mut PageText) -> Result<bool, &'static str> {
        // The face can be gone: a script removed the sheet of its rule while the request was open, or the
        // collector freed its `FontFace` object.
        let Some(face) = self.faces.iter_mut().chain(&mut self.script).find(|f| f.id == id && matches!(f.state, FaceState::Loading(_))) else { return Ok(false) };
        let FaceState::Loading(start) = face.state else { return Ok(false) };
        // A file that fails makes the face wait again: the page then asks for the next entry of `src`. `begin`
        // makes the face fail when no entry is left.
        face.state = if face.tried < face.rule.sources.len() { FaceState::Unloaded } else { FaceState::Failed };
        let Some(bytes) = bytes else { return Err("the request failed") };
        if bytes.len() > MAX_FONT_FILE_BYTES || self.bytes + bytes.len() > MAX_FONT_BYTES {
            return Err("the file is larger than the limit");
        }
        self.bytes += bytes.len();
        // The page decodes a WOFF 2 file for a host that reads only the font file that it contains.
        let decoded;
        let bytes = if crate::woff2::is_woff2(bytes) && !text.font_formats().contains(FontFormats::WOFF2) {
            decoded = crate::woff2::decode(bytes, MAX_FONT_BYTES).map_err(|_| "the WOFF 2 file is not correct, or the font is larger than the limit")?;
            &decoded[..]
        } else {
            bytes
        };
        // The text shows in the fallback font while the file loads. A font that comes after the end of the
        // swap period of its `font-display` does not replace the fallback font.
        let limit = match face.rule.display {
            FontDisplay::Optional => OPTIONAL_PERIOD_MS,
            FontDisplay::Fallback => FALLBACK_PERIOD_MS,
            FontDisplay::Auto | FontDisplay::Block | FontDisplay::Swap => f64::INFINITY,
        };
        if now - start > limit {
            face.state = FaceState::Failed;
            return Ok(false);
        }
        let descriptor = WebFontFace { family: &face.rule.family, weight: face.rule.weight, italic: face.rule.italic, unicode_ranges: &face.rule.ranges };
        match text.add(&self.token, &descriptor, bytes) {
            Ok(id) => {
                face.state = FaceState::Loaded(id);
                self.refresh(text);
                Ok(true)
            }
            Err(FontError::NotSupported) => Err("the host does not read the format of the file"),
            Err(FontError::Invalid) => Err("the file is not a font that the host can use"),
        }
    }
}

/// The formats that the page asks for. The page decodes WOFF 2 itself (`crate::woff2`), so a host that reads
/// TrueType and OpenType files gets the fonts of WOFF 2 files too.
pub(crate) fn page_formats(host: FontFormats) -> FontFormats {
    if host.contains(FontFormats::SFNT) {
        host.with(FontFormats::WOFF2)
    } else {
        host
    }
}

/// The Text interface of the host, with the fonts of the documents of the page.
pub(crate) struct PageText {
    host: Box<dyn TextHost>,
    /// The fonts of the document of the current frame.
    faces: Rc<Vec<LoadedFace>>,
    /// Each font that the page gave to the host, and the token of its document.
    owned: Vec<(WebFontId, Weak<()>)>,
    /// The fonts of text with `font-size-adjust`: the font of the host and the factor of the size. The id of an
    /// entry is `ADJUSTED` and its index. `finish` replaces it in a display list, so the host does not see it.
    adjusted: Vec<(FontId, f32)>,
}

const ADJUSTED: u32 = 1 << 31;
/// The largest number of entries of `PageText::adjusted`: each text with the property searches the list. With a full
/// list, a font gets its entry with the nearest factor, or its own size.
const MAX_ADJUSTED: usize = 1024;

/// The font of a style.
pub(crate) fn font_of(host: &mut dyn TextHost, style: &ComputedStyle) -> FontId {
    let italic = style.font_style.is_slanted();
    select(host, &style.font_family, style.font_weight, italic, &style.inherited.font)
}

/// The font for the font properties of a style.
pub(crate) fn select(host: &mut dyn TextHost, families: &[String], weight: u16, italic: bool, props: &FontProps) -> FontId {
    let query = FontQuery { families, weight, italic, web_fonts: &[] };
    let font = match props.settings() {
        Some(settings) => host.font_with(&query, &settings),
        None => host.font(&query),
    };
    match props.size_adjust {
        FontSizeAdjust::ExHeight(v) => host.adjusted(font, v),
        _ => font,
    }
}

impl PageText {
    pub(crate) fn new(host: Box<dyn TextHost>) -> PageText {
        crate::css::properties::set_font_abilities(host.font_abilities(), host.font_formats());
        PageText { host, faces: Rc::default(), owned: Vec::new(), adjusted: Vec::new() }
    }

    /// The interface for the code that measures text.
    pub(crate) fn as_mut(&mut self) -> &mut dyn TextHost {
        self
    }

    /// The interface without the web fonts of the document: for the text of an SVG file.
    pub(crate) fn plain(&mut self) -> &mut dyn TextHost {
        &mut *self.host
    }

    /// Makes the fonts of a document the fonts of the queries that follow. The page calls it when the current
    /// frame changes. The fonts of a document that went away leave the host here.
    pub(crate) fn set_faces(&mut self, faces: &Rc<Vec<LoadedFace>>) {
        if !Rc::ptr_eq(&self.faces, faces) {
            self.faces = faces.clone();
        }
        if !self.owned.is_empty() {
            self.sweep();
        }
    }

    /// The font of the host and the size for a text of the page.
    fn real(&self, font: FontId, size: f32) -> (FontId, f32) {
        match font.0.checked_sub(ADJUSTED).and_then(|i| self.adjusted.get(i as usize)) {
            Some((font, factor)) => (*font, crate::css::values::limit_px(size * factor)),
            None => (font, size),
        }
    }

    /// Gives the text items of a display list the fonts of the host.
    pub(crate) fn finish(&self, items: &mut [DisplayItem]) {
        if self.adjusted.is_empty() {
            return;
        }
        for item in items {
            if let DisplayItem::Text { font, size, .. } = item {
                (*font, *size) = self.real(*font, *size);
            }
        }
    }

    /// The fonts of the document for a query: for each family in order, the fonts with the best rank. A later rule
    /// comes first: it draws the characters that two rules have (CSS Fonts Level 4, section 4.5).
    fn faces_for(&self, query: &FontQuery, width: f32) -> Vec<WebFontId> {
        let wanted = Wanted { width, italic: query.italic, weight: query.weight };
        let mut ids: Vec<WebFontId> = Vec::new();
        for name in if self.faces.is_empty() { &[] } else { query.families } {
            let name = name.to_ascii_lowercase();
            let of = |f: &LoadedFace| rank(f.width, f.weight, f.italic, &wanted);
            let Some(best) = self.faces.iter().filter(|f| f.family == name).map(of).min() else { continue };
            ids.extend(self.faces.iter().rev().filter(|f| f.family == name && of(f) == best).map(|f| f.id));
        }
        ids
    }

    fn sweep(&mut self) {
        let host = &mut self.host;
        self.owned.retain(|(id, token)| {
            let alive = token.strong_count() > 0;
            if !alive {
                host.remove_font(*id);
            }
            alive
        });
    }

    fn add(&mut self, token: &Rc<()>, face: &WebFontFace, bytes: &[u8]) -> Result<WebFontId, FontError> {
        self.sweep();
        let id = self.host.add_font(face, bytes)?;
        self.owned.push((id, Rc::downgrade(token)));
        Ok(id)
    }

    fn remove(&mut self, id: WebFontId) {
        self.owned.retain(|(owned, _)| *owned != id);
        self.host.remove_font(id);
    }
}

impl Drop for PageText {
    /// The host can live longer than the page: it does not keep the fonts of the page.
    fn drop(&mut self) {
        for (id, _) in std::mem::take(&mut self.owned) {
            self.host.remove_font(id);
        }
    }
}

impl TextHost for PageText {
    fn font(&mut self, query: &FontQuery) -> FontId {
        let web_fonts = &self.faces_for(query, 100.0);
        self.host.font(&FontQuery { web_fonts, ..*query })
    }
    fn font_with(&mut self, query: &FontQuery, settings: &FontSettings) -> FontId {
        let query = FontQuery { web_fonts: &self.faces_for(query, settings.width), ..*query };
        if self.host.font_abilities() == FontAbilities::NONE { self.host.font(&query) } else { self.host.font_with(&query, settings) }
    }
    fn font_abilities(&self) -> FontAbilities {
        self.host.font_abilities()
    }
    fn adjusted(&mut self, font: FontId, ex_height: f32) -> FontId {
        const SIZE: f32 = 100.0;
        let factor = ex_height * SIZE / self.host.metrics(font, SIZE).x_height.max(1.0);
        let same = self.adjusted.iter().position(|a| *a == (font, factor));
        let index = if same.is_none() && self.adjusted.len() >= MAX_ADJUSTED {
            let far = |i: &usize| (self.adjusted[*i].1 - factor).abs();
            let nearest = (0..self.adjusted.len()).filter(|i| self.adjusted[*i].0 == font).min_by(|a, b| far(a).total_cmp(&far(b)));
            let Some(nearest) = nearest else { return font };
            nearest
        } else {
            same.unwrap_or_else(|| {
                self.adjusted.push((font, factor));
                self.adjusted.len() - 1
            })
        };
        FontId(ADJUSTED + index as u32)
    }
    fn metrics(&mut self, font: FontId, size: f32) -> FontMetrics {
        let (font, size) = self.real(font, size);
        self.host.metrics(font, size)
    }
    fn cap_height(&mut self, font: FontId, size: f32) -> f32 {
        let (font, size) = self.real(font, size);
        self.host.cap_height(font, size)
    }
    fn average_width(&mut self, font: FontId, size: f32) -> f32 {
        let (font, size) = self.real(font, size);
        self.host.average_width(font, size)
    }
    fn measure(&mut self, font: FontId, size: f32, text: &str) -> f32 {
        let (font, size) = self.real(font, size);
        self.host.measure(font, size, text)
    }
    fn shape(&mut self, font: FontId, size: f32, text: &str) -> Vec<Glyph> {
        let (font, size) = self.real(font, size);
        self.host.shape(font, size, text)
    }
    fn font_formats(&self) -> FontFormats {
        self.host.font_formats()
    }
    fn outline(&mut self, font: FontId, size: f32, text: &str, letter_spacing: f32, word_spacing: f32) -> Option<Vec<crate::host::OutlineCommand>> {
        let (font, size) = self.real(font, size);
        self.host.outline(font, size, text, letter_spacing, word_spacing)
    }
}

#[cfg(test)]
mod tests {
    use super::{rank, Wanted};

    #[test]
    fn the_rank_follows_the_font_matching_of_css() {
        let wanted = |width: f32, weight: u16, italic: bool| Wanted { width, italic, weight };
        const NORMAL: (f32, f32) = (100.0, 100.0);
        let pick = |faces: &[(u16, u16)], weight: u16| *faces.iter().min_by_key(|f| rank(NORMAL, **f, false, &wanted(100.0, weight, false))).unwrap();
        let all = [(100, 100), (300, 300), (400, 400), (500, 500), (700, 700), (900, 900)];
        assert_eq!(pick(&all, 400), (400, 400));
        assert_eq!(pick(&all, 600), (700, 700));
        assert_eq!(pick(&all, 200), (100, 100));
        // 400 goes to 500 before it goes to a lighter weight, and 500 goes to 400 before a heavier one.
        assert_eq!(pick(&[(300, 300), (500, 500)], 400), (500, 500));
        assert_eq!(pick(&[(400, 400), (700, 700)], 500), (400, 400));
        assert_eq!(pick(&[(300, 300), (700, 700)], 450), (300, 300));
        // A bold text takes a heavier face first, a light text a lighter one.
        assert_eq!(pick(&[(400, 400), (900, 900)], 700), (900, 900));
        assert_eq!(pick(&[(400, 400), (600, 600)], 700), (600, 600));
        assert_eq!(pick(&[(100, 100), (400, 400)], 300), (100, 100));
        // A range has each of its weights.
        assert_eq!(pick(&[(100, 900), (700, 700)], 650), (100, 900));
        // The style counts before the weight.
        assert!(rank(NORMAL, (400, 400), true, &wanted(100.0, 700, true)) < rank(NORMAL, (700, 700), false, &wanted(100.0, 700, true)));
        // The width counts before the style. A narrow width takes a narrower face first, a wide one a wider face.
        let width = |faces: &[f32], w: f32| *faces.iter().min_by_key(|f| rank((**f, **f), (400, 400), false, &wanted(w, 400, false))).unwrap();
        assert_eq!(width(&[50.0, 100.0], 75.0), 50.0);
        assert_eq!(width(&[50.0, 100.0], 110.0), 100.0);
        assert_eq!(width(&[75.0, 125.0], 100.0), 75.0);
        assert_eq!(width(&[75.0, 125.0], 101.0), 125.0);
        assert!(rank((75.0, 75.0), (400, 400), false, &wanted(75.0, 400, true)) < rank(NORMAL, (400, 400), true, &wanted(75.0, 400, true)));
    }
}
