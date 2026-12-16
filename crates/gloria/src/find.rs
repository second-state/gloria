//! The text search of the host ("find in page"): `Page::find`.
//!
//! A search reads the text of each document in the order of the flat tree, with the styles of the last layout. The
//! text of one inline formatting context is one piece: a match goes across inline elements, and never across a block,
//! a `br` element, or an element that is one piece (an image). The result goes only to the host: the matches of a
//! document of another origin are in it, and no script sees the search. `docs/browser-design.md`, section 12, "The
//! text search", has the rules.

use crate::budget::Charge;
use crate::dom::{Dom, DomTree, NodeId, NodeKind, Pos};
use crate::editing::geom::Map;
use crate::geom::{Color, Point, Rect};
use crate::host::TextHost;
use crate::input::{text_control_kind, TextInputKind};
use crate::navigate::PageEvent;
use crate::page::{Core, DomEvent, Page};
use crate::style::{ComputedStyle, Display, TextCase, TextTransform, Visibility, WhiteSpaceCollapse};
use gloria_js::normalize::{normalize, Form};
use gloria_js::unicode;
use std::collections::HashMap;

/// How `Page::find` compares the text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindOptions {
    /// Upper case, lower case, and accents are different. Without it, `resume` finds `Résumé`.
    pub match_case: bool,
    /// A match starts and ends at the boundary of a word.
    pub whole_word: bool,
    /// The search goes to the start of the page: the first active match is the one before the start of the search.
    pub backward: bool,
}

/// The state of a text search.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindResult {
    /// The number of the matches that the search found in all frames.
    pub matches: usize,
    /// The number of the active match. The first match of the page has the number 1.
    pub active: Option<usize>,
    /// False while the search did not read all of the text. `Page::pump` continues it.
    pub complete: bool,
    /// The page has more matches than the limit of the search.
    pub limited: bool,
}

/// The largest length of the folded text to find, in bytes. A longer text finds nothing.
const MAX_NEEDLE: usize = 4096;
/// The largest numbers of matches and of parts of matches in all frames.
const MAX_MATCHES: usize = 100_000;
const MAX_PARTS: usize = 400_000;
/// The steps of one call: each node, each byte of text, and each candidate is at least one step.
const WORK: usize = 1 << 20;
/// The work for the rectangles of the matches of one document.
const MAX_MARK_WORK: usize = 4 << 20;
/// The buffer searches its text when it has this number of bytes.
const FLUSH: usize = 64 << 10;
/// The bytes after a match that the rules read (`Buffer::accepts`).
const CONTEXT: usize = 16;
/// The largest number of characters that keep their folded text.
const MAX_FOLDED: usize = 4096;

/// The colors of the matches: the background and the text. The first pair is for the active match.
const LIGHT: [(Color, Color); 2] = [(Color::rgb(0xff, 0x96, 0x32), Color::BLACK), (Color::rgb(0xff, 0xff, 0x00), Color::BLACK)];
const DARK: [(Color, Color); 2] = [(Color::rgb(0xff, 0x96, 0x32), Color::BLACK), (Color::rgb(0x7a, 0x6a, 0x00), Color::WHITE)];

/// The background and the text color of a match.
pub(crate) fn colors(active: bool, dark: bool) -> (Color, Color) {
    (if dark { DARK } else { LIGHT })[usize::from(!active)]
}

/// A mark that a search without `match_case` ignores: the accents, and the points of Hebrew and Arabic.
fn is_accent(c: char) -> bool {
    matches!(c as u32, 0x300..=0x36F | 0x591..=0x5BD | 0x5BF | 0x5C1..=0x5C2 | 0x5C4..=0x5C5 | 0x5C7 | 0x610..=0x61A | 0x64B..=0x65F | 0x670
        | 0x6D6..=0x6DC | 0x6DF..=0x6E4 | 0x6E7..=0x6E8 | 0x6EA..=0x6ED | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
}

/// A character that has no effect on a search: the soft hyphen and the characters without a width.
fn is_ignored(c: char) -> bool {
    matches!(c as u32, 0xAD | 0x61C | 0x180E | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0xFE00..=0xFE0F | 0xFEFF)
}

/// Makes the form of the text in which two equal texts have equal bytes.
#[derive(Default)]
struct Folder {
    match_case: bool,
    known: HashMap<char, Box<str>>,
}

impl Folder {
    fn new(match_case: bool) -> Folder {
        Folder { match_case, known: HashMap::new() }
    }

    fn push(&mut self, c: char, out: &mut String) {
        if c.is_ascii() {
            out.push(if self.match_case { c } else { c.to_ascii_lowercase() });
        } else if matches!(c as u32, 0x4E00..=0x9FFF) {
            out.push(c);
        } else {
            if self.known.len() >= MAX_FOLDED {
                self.known.clear();
            }
            let match_case = self.match_case;
            out.push_str(self.known.entry(c).or_insert_with(|| fold(c, match_case).into()));
        }
    }
}

/// The folded text of one character that is not ASCII.
fn fold(c: char, match_case: bool) -> String {
    let c = match c {
        _ if is_ignored(c) => return String::new(),
        '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' => '\'',
        '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' => '"',
        '\u{A0}' => ' ',
        c => c,
    };
    let mut units = [0; 2];
    let parts = normalize(c.encode_utf16(&mut units), if match_case { Form::Nfd } else { Form::Nfkd });
    let parts = char::decode_utf16(parts).filter_map(Result::ok);
    if match_case {
        return parts.collect();
    }
    let mut out = String::new();
    for c in parts.filter(|c| !is_accent(*c)) {
        // A katakana letter is the hiragana letter of the same sound.
        let c = match c as u32 {
            n @ 0x30A1..=0x30F6 => char::from_u32(n - 0x60).unwrap_or(c),
            _ => c,
        };
        for upper in unicode::uppercase(c) {
            out.extend(unicode::lowercase(upper));
        }
    }
    out
}

/// What a search looks for.
pub(crate) struct Query {
    needle: String,
    whole_word: bool,
    folder: Folder,
}

impl Query {
    pub(crate) fn new(text: &str, options: FindOptions) -> Query {
        let mut folder = Folder::new(options.match_case);
        let mut needle = String::new();
        for c in text.chars() {
            folder.push(if matches!(c, '\n' | '\r') { ' ' } else { c }, &mut needle);
            if needle.len() > MAX_NEEDLE {
                needle.clear();
                break;
            }
        }
        Query { needle, whole_word: options.whole_word, folder }
    }
}

/// A part of the folded text that comes from a part of one node.
struct Run {
    /// The place in the text of the document.
    at: u64,
    len: u32,
    node: NodeId,
    src: u32,
    src_len: u32,
    /// Each character has the same length in the two texts. Otherwise the run is one character of the source.
    linear: bool,
}

/// One match: its place in the folded text of the document, and its first part.
struct Match {
    place: u64,
    part: u32,
}

/// The folded text that the search did not finish.
#[derive(Default)]
struct Buffer {
    text: String,
    /// The place of the first byte of `text`.
    base: u64,
    runs: Vec<Run>,
    /// The offset in `text` at which the next match can start.
    next: usize,
    /// The last character is a collapsed space, or the text has no character.
    space: bool,
}

impl Buffer {
    fn end(&self) -> u64 {
        self.base + self.text.len() as u64
    }

    /// Adds the folded text of the bytes `src..src + src_len` of a node.
    fn push(&mut self, node: NodeId, src: usize, src_len: usize, folded: &str) {
        let (at, src, src_len) = (self.end(), src as u32, src_len as u32);
        if folded.is_empty() {
            // An accent belongs to the character before it.
            if let Some(last) = self.runs.last_mut().filter(|r| r.node == node && r.src + r.src_len == src) {
                let tail = self.text.chars().next_back().map_or(0, |c| c.len_utf8() as u32);
                if !last.linear || last.len == tail {
                    last.linear = false;
                    last.src_len += src_len;
                } else {
                    last.len -= tail;
                    last.src_len -= tail;
                    let one = Run { at: at - u64::from(tail), len: tail, node, src: src - tail, src_len: tail + src_len, linear: false };
                    self.runs.push(one);
                }
            }
            return;
        }
        let len = folded.len() as u32;
        let linear = len == src_len && folded.chars().nth(1).is_none();
        self.text.push_str(folded);
        match self.runs.last_mut() {
            Some(last) if linear && last.linear && last.node == node && last.src + last.src_len == src && last.len < 1 << 30 => {
                last.len += len;
                last.src_len += len;
            }
            _ => self.runs.push(Run { at, len, node, src, src_len, linear }),
        }
    }

    /// The index of the run that has a place.
    fn run_at(&self, place: u64) -> usize {
        self.runs.partition_point(|r| r.at + u64::from(r.len) <= place)
    }

    /// True if the candidate `a..b` is a match.
    fn accepts(&self, a: usize, b: usize, query: &Query) -> bool {
        // A match has whole characters of the source.
        let (start, end) = (self.base + a as u64, self.base + b as u64);
        let (first, last) = (&self.runs[self.run_at(start)], &self.runs[self.run_at(end - 1)]);
        if (!first.linear && first.at != start) || (!last.linear && last.at + u64::from(last.len) != end) {
            return false;
        }
        let after = self.text[b..].chars().next();
        if query.folder.match_case && after.is_some_and(|c| !c.is_ascii() && unicode::in_category("M", c)) {
            return false;
        }
        !query.whole_word || (!joins(&self.text, a) && !joins(&self.text, b))
    }

    /// Finds the matches of the text. `last`: no more text comes to this piece. Returns false if the work is at its end.
    fn search(&mut self, query: &Query, last: bool, work: &mut usize, found: &mut Found) -> bool {
        let needle = query.needle.as_str();
        loop {
            if found.limited {
                return true;
            }
            if *work == 0 {
                return false;
            }
            let Some(a) = self.text[self.next..].find(needle).map(|i| i + self.next) else { break };
            let b = a + needle.len();
            if !last && b + CONTEXT > self.text.len() {
                self.next = a;
                break;
            }
            *work = work.saturating_sub(needle.len() / 4 + 1);
            if self.accepts(a, b, query) {
                self.add(a, b, found);
                self.next = b;
            } else {
                self.next = a + self.text[a..].chars().next().map_or(1, char::len_utf8);
            }
        }
        if last {
            // The next piece of text has other places.
            self.base = self.end() + 1;
            self.text.clear();
            self.runs.clear();
            self.next = 0;
            self.space = true;
            return true;
        }
        if !self.text[self.next..].starts_with(needle) {
            self.next = crate::input::edit::floor_boundary(&self.text, self.next.max((self.text.len() + 1).saturating_sub(needle.len())));
        }
        // The rules read some characters before a match.
        let cut = crate::input::edit::floor_boundary(&self.text, self.next.saturating_sub(CONTEXT));
        self.text.drain(..cut);
        self.base += cut as u64;
        self.next -= cut;
        self.runs.drain(..self.run_at(self.base));
        true
    }

    fn add(&self, a: usize, b: usize, found: &mut Found) {
        let (start, end) = (self.base + a as u64, self.base + b as u64);
        let part = found.parts.len();
        for r in &self.runs[self.run_at(start)..] {
            if r.at >= end {
                break;
            }
            let (from, to) = if r.linear {
                (r.src + start.saturating_sub(r.at) as u32, r.src + (end.min(r.at + u64::from(r.len)) - r.at) as u32)
            } else {
                (r.src, r.src + r.src_len)
            };
            match found.parts[part..].last_mut() {
                Some(p) if p.0 == r.node => p.2 = to,
                _ => found.parts.push((r.node, from, to)),
            }
        }
        found.matches.push(Match { place: start, part: part as u32 });
        found.limited = found.matches.len() >= found.room.0 || found.parts.len() >= found.room.1;
    }
}

/// True if the characters at the two sides of a byte offset are in one word. A letter of Chinese or of Japanese is a word.
fn joins(text: &str, at: usize) -> bool {
    let (before, after) = (&text[..at], &text[at..]);
    let single = |c: char| matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3FFFF);
    let is_word = |c: char| c == '_' || (unicode::is_alphanumeric(c) && !single(c)) || (!c.is_ascii() && unicode::in_category("M", c));
    let (mut left, mut right) = (before.chars().rev(), after.chars());
    let (Some(l), Some(r)) = (left.next(), right.next()) else { return false };
    let inside = |before: Option<char>, c: char, after: Option<char>| {
        let both = |f: &dyn Fn(char) -> bool| before.is_some_and(f) && after.is_some_and(f);
        (c == '\'' && both(&unicode::is_alphabetic)) || (matches!(c, '.' | ',') && both(&|c| c.is_ascii_digit()))
    };
    (is_word(l) && is_word(r)) || (is_word(l) && inside(Some(l), r, right.next())) || (is_word(r) && inside(left.next(), l, Some(r)))
}

/// The matches of one document.
#[derive(Default)]
struct Found {
    matches: Vec<Match>,
    /// The parts of the matches: a node, and a byte range of its text. The node of the text of a control is the element.
    parts: Vec<(NodeId, u32, u32)>,
    limited: bool,
    /// The largest numbers of matches and of parts.
    room: (usize, usize),
}

impl Found {
    fn parts_of(&self, i: usize) -> &[(NodeId, u32, u32)] {
        let end = self.matches.get(i + 1).map_or(self.parts.len(), |m| m.part as usize);
        &self.parts[self.matches[i].part as usize..end]
    }
}

/// What the walk does next.
enum Step {
    Node(NodeId),
    /// The text of a node from a byte offset, with the element that has its style.
    Text { node: NodeId, parent: NodeId, from: usize },
    /// The end of a piece of text.
    Break,
}

/// The marks of the matches for the paint of one document.
#[derive(Default)]
pub(crate) struct Marks {
    /// The marks of the text fragments, with the keys of `paint::build::SelectionPaint`.
    pub text: HashMap<(NodeId, u32, u32), Vec<Mark>>,
    /// The parts of the values of the text controls in order: two byte offsets, and the index of the match.
    pub controls: HashMap<NodeId, Vec<(u32, u32, u32)>>,
    /// The matches with marks.
    range: std::ops::Range<usize>,
}

pub(crate) struct Mark {
    /// The distances from the start of the fragment (`editing::geom::Covered::x`).
    pub from: f32,
    pub to: f32,
    pub index: u32,
}

/// The document, the layout, and the values that a search read.
type Key = (u64, u64, u64);

/// The search in one document.
pub(crate) struct FrameFind {
    key: Key,
    /// The version of the tree that has the nodes of `steps`.
    tree: u64,
    steps: Vec<Step>,
    buffer: Buffer,
    found: Found,
    complete: bool,
    /// The place of the start of the selection when the walk comes to it.
    start: Option<(Pos, Option<u64>)>,
    marks: Option<(Marks, Charge)>,
    /// The index of the active match.
    active: Option<u32>,
}

impl FrameFind {
    fn new(dom: &Dom, key: Key, start: bool) -> FrameFind {
        let selection = if start { dom.doc_selection() } else { None };
        let first = selection.map(|(a, f)| if crate::editing::compare(dom, a, f) == std::cmp::Ordering::Greater { f } else { a });
        FrameFind {
            key,
            tree: dom.tree_version(),
            steps: dom.root_element().map(Step::Node).into_iter().collect(),
            buffer: Buffer { space: true, ..Buffer::default() },
            found: Found::default(),
            complete: false,
            start: first.map(|p| (p, None)),
            marks: None,
            active: None,
        }
    }

    /// Continues the search until its end or until the end of the work.
    fn run(&mut self, dom: &Dom, query: &mut Query, work: &mut usize) {
        let mut inert = crate::toplayer::InertNodes::default();
        while *work > 0 && !self.complete {
            if self.found.limited {
                break;
            }
            let Some(step) = self.steps.pop() else {
                if self.buffer.search(query, true, work, &mut self.found) {
                    break;
                }
                return;
            };
            *work -= 1;
            match step {
                Step::Break => {
                    if !self.end_piece(query, work) {
                        self.steps.push(Step::Break);
                    }
                }
                Step::Node(n) => self.node(dom, n, &mut inert),
                Step::Text { node, parent, from } => self.text(dom, query, node, parent, from, work),
            }
        }
        self.complete |= self.steps.is_empty() || self.found.limited;
        if self.complete {
            self.steps = Vec::new();
            self.buffer = Buffer::default();
        }
    }

    /// The end of a piece of text. Returns false if the work is at its end: then the caller does it again.
    fn end_piece(&mut self, query: &Query, work: &mut usize) -> bool {
        if self.buffer.space && !self.buffer.text.is_empty() && self.buffer.text.len() > self.buffer.next {
            // The space at the end of a block takes no place.
            self.buffer.text.pop();
            if let Some(r) = self.buffer.runs.last_mut() {
                r.len -= 1;
                r.src_len -= 1;
                if r.len == 0 {
                    self.buffer.runs.pop();
                }
            }
            self.buffer.space = false;
        }
        self.buffer.search(query, true, work, &mut self.found)
    }

    fn node(&mut self, dom: &Dom, n: NodeId, inert: &mut crate::toplayer::InertNodes) {
        if let Some((p, place @ None)) = &mut self.start {
            if p.node == n && dom.text(n).is_none() {
                *place = Some(self.buffer.end());
            }
        }
        if dom.text(n).is_some() {
            if let Some(parent) = dom.flat_parent_element(n).filter(|_| dom.kind(n) == NodeKind::Text) {
                self.steps.push(Step::Text { node: n, parent, from: 0 });
            }
            return;
        }
        let Some(style) = dom.style(n) else { return };
        if style.display == Display::None || inert.has(dom, n) {
            return;
        }
        if dom.is_html(n, "wbr") {
            return;
        }
        let html = dom.element(n).is_some_and(|e| ["br", "img", "canvas", "video", "audio", "iframe", "embed", "object", "meter", "progress", "input", "textarea"].iter().any(|name| e.is_html(name)));
        let piece = html || crate::svg::inline::is_svg(dom, n, "svg") || (dom.is_html(n, "select") && !is_list_box(dom, n));
        let inline = style.display == Display::Contents || (style.display.is_inline_box() && !style.is_out_of_flow() && !style.is_floating());
        // An annotation of ruby is text of its own.
        let apart = piece || !inline || matches!(style.display, Display::RubyText | Display::RubyTextContainer);
        if apart {
            self.steps.push(Step::Break);
        }
        if piece {
            let shown = match text_control_kind(dom, n) {
                Some(kind) => kind != TextInputKind::Password || dom.control_value(n).is_empty(),
                None => crate::layout::tree::button_label(dom, n).is_some(),
            };
            if shown && style.visibility == Visibility::Visible {
                self.steps.push(Step::Text { node: n, parent: n, from: 0 });
            }
        } else if !style.skips_content(style.display.is_inline_box()) || is_until_found(dom, n) {
            let first = self.steps.len();
            self.steps.extend(dom.flat_children(n).map(Step::Node));
            self.steps[first..].reverse();
        }
        if apart {
            self.steps.push(Step::Break);
        }
    }

    /// Adds the text of a node to the buffer.
    fn text(&mut self, dom: &Dom, query: &mut Query, node: NodeId, parent: NodeId, from: usize, work: &mut usize) {
        let Some(style) = dom.style(parent).cloned().filter(|s| s.visibility == Visibility::Visible) else { return };
        let control = if node == parent { shown_text(dom, node) } else { None };
        let value = node == parent && text_control_kind(dom, node).is_some();
        let Some(text) = control.as_deref().or(dom.text(node)) else { return };
        let keeps = value || style.keeps_spaces();
        let breaks = value || !matches!(style.white_space_collapse, WhiteSpaceCollapse::Collapse | WhiteSpaceCollapse::PreserveSpaces);
        let case = if query.folder.match_case && !value { style.text_transform.case } else { TextCase::None };
        // The letter before this one is in the same word (`text-transform: capitalize`).
        let mut inside = false;
        let mut folded = String::new();
        for (i, c) in text[from..].char_indices() {
            let i = i + from;
            if let Some((p, place @ None)) = &mut self.start {
                if p.node == node && p.offset <= i {
                    *place = Some(self.buffer.end());
                }
            }
            if *work == 0 {
                self.steps.push(Step::Text { node, parent, from: i });
                return;
            }
            *work = work.saturating_sub(c.len_utf8());
            if c == '\n' && breaks {
                // The lines are in one step: the value of a control is a copy for each step.
                inside = false;
                if !self.end_piece(query, work) {
                    self.steps.push(Step::Text { node, parent, from: i + 1 });
                    self.steps.push(Step::Break);
                    return;
                }
                if self.found.limited {
                    return;
                }
                continue;
            }
            let len = c.len_utf8();
            if !keeps && matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C') {
                if !self.buffer.space {
                    self.buffer.push(node, i, len, " ");
                    self.buffer.space = true;
                }
                inside = false;
                continue;
            }
            folded.clear();
            if case == TextCase::None || (case == TextCase::Capitalize && inside) {
                query.folder.push(c, &mut folded);
            } else {
                let mut one = [0; 4];
                for c in crate::layout::tree::transform_text(c.encode_utf8(&mut one), TextTransform { case, ..TextTransform::NONE }).chars() {
                    query.folder.push(c, &mut folded);
                }
            }
            inside = unicode::is_alphanumeric(c) || c == '\'';
            self.buffer.push(node, i, len, &folded);
            self.buffer.space &= folded.is_empty();
            if self.buffer.text.len() - self.buffer.next > FLUSH + query.needle.len() && !self.buffer.search(query, false, work, &mut self.found) {
                self.steps.push(Step::Text { node, parent, from: i + len });
                return;
            }
            if self.found.limited {
                return;
            }
        }
    }

    /// The index of the match at a place, or of the next match.
    fn at(&self, place: u64) -> usize {
        self.found.matches.partition_point(|m| m.place < place)
    }

    pub(crate) fn marks(&self, key: Key) -> Option<(&Marks, Option<u32>)> {
        self.marks.as_ref().filter(|_| self.key == key).map(|m| (&m.0, self.active))
    }
}

/// True for a `select` element that shows its options as a list.
fn is_list_box(dom: &Dom, n: NodeId) -> bool {
    dom.has_attr(n, "multiple") || dom.attr(n, "size").and_then(|s| s.trim_ascii().parse::<u32>().ok()).is_some_and(|s| s > 1)
}

/// True for an element with `hidden=until-found`.
pub(crate) fn is_until_found(dom: &Dom, n: NodeId) -> bool {
    dom.element(n).is_some_and(|e| e.name.ns == html5ever::ns!(html)) && dom.attr(n, "hidden").is_some_and(|v| v.eq_ignore_ascii_case("until-found"))
}

/// The text that a control shows: its value, its placeholder, or the label of a button.
pub(crate) fn shown_text(dom: &Dom, n: NodeId) -> Option<String> {
    if let Some(kind) = text_control_kind(dom, n) {
        let value = dom.control_value(n);
        return match value.is_empty() {
            true => dom.attr(n, "placeholder").map(str::to_string),
            false => (kind != TextInputKind::Password).then_some(value),
        };
    }
    crate::layout::tree::button_label(dom, n)
}

impl Core {
    pub(crate) fn find_key(&self, dom: &Dom) -> Key {
        (self.doc_id, self.layout_count, dom.document_data().shown_values)
    }

    /// The marks for the paint: the parts of the text with a match, and the index of the active match.
    pub(crate) fn find_marks(&self, dom: &Dom) -> Option<(&Marks, Option<u32>)> {
        self.find.as_ref()?.marks(self.find_key(dom))
    }

    /// Makes the marks of the matches.
    fn mark_matches(&mut self, dom: &Dom) {
        let key = self.find_key(dom);
        let Some(find) = self.find.as_ref().filter(|f| f.key == key && f.marks.is_none() && !f.found.matches.is_empty()) else { return };
        let Some(map) = self.current_fragment(dom).map(|root| Map::build_all(dom, root)) else { return };
        let mut marks = Marks::default();
        let mut work = MAX_MARK_WORK;
        let mut count = 0;
        // The display list of the next paint has the items of the marks and one more copy of the text for each mark. The
        // matches of a large page must not use the memory that the page needs to show.
        let foreign = crate::frames::foreign_core(dom, self);
        let room = self.layout_held.room(foreign) / 8;
        let host: &mut dyn TextHost = self.hosts.text.get_mut().as_mut();
        // The active match is the first one, then the matches around it: very many matches do not all get marks.
        let (first, end) = (find.active.unwrap_or(0) as usize, find.found.matches.len());
        let (mut from, mut to) = (first, first);
        let bytes = |work: usize, count: usize| MAX_MARK_WORK - work + count * 4 * std::mem::size_of::<crate::paint::DisplayItem>();
        while work > 0 && to - from < end && (count == 0 || bytes(work, count) < room) {
            let index = if to < end && (from == 0 || to - first <= first - from) {
                to += 1;
                to - 1
            } else {
                from -= 1;
                from
            };
            work -= 1;
            for &(node, from, to) in find.found.parts_of(index) {
                if text_control_kind(dom, node).is_some() {
                    marks.controls.entry(node).or_default().push((from, to, index as u32));
                    count += 1;
                    continue;
                }
                map.covered(dom, host, node, (from as usize, to as usize), &mut work, &mut |c, _| {
                    marks.text.entry(c.key).or_default().push(Mark { from: c.x.0, to: c.x.1, index: index as u32 });
                    count += 1;
                });
            }
        }
        marks.controls.values_mut().for_each(|m| m.sort_unstable());
        marks.range = from..to;
        let charge = Charge::force(&self.layout_held, count * 64, foreign);
        if let Some(find) = &mut self.find {
            find.marks = Some((marks, charge));
        }
    }
}

/// The match that a search must make active.
struct Want {
    frame: u32,
    /// The place in the document at which the search starts. `None`: the start of the selection.
    place: Option<u64>,
    /// The first part of the active match before the document changed: the same match stays active.
    same: Option<(NodeId, u32)>,
    backward: bool,
    /// The match at the place counts.
    inclusive: bool,
    /// The match comes into the view.
    show: bool,
}

/// The text search of a page.
pub(crate) struct Find {
    query: Query,
    /// The frame and the place of the active match.
    active: Option<(u32, u64)>,
    want: Option<Want>,
    /// The active match must come into the view.
    show: bool,
    result: FindResult,
}

impl Page {
    /// Starts a text search in the page and in all its frames, and makes a match active: the first one at the active match
    /// of the search before, or at the selection of the page, or at the start of the page. The matches get a highlight,
    /// and the active match scrolls into the view. An empty text finds nothing. `end_find` ends the search, and a new
    /// document of the page ends it too.
    ///
    /// A large page needs more than one call: `pump` continues the search, and `PageEvent::FindUpdated` gives each new
    /// result.
    pub fn find(&mut self, text: &str, options: FindOptions) -> FindResult {
        let old = self.find.take().and_then(|f| f.active);
        for id in self.frame_ids() {
            self.in_frame(id, |page| page.drop_find());
        }
        let want = Want { frame: old.map_or(0, |o| o.0), place: old.map(|o| o.1), same: None, backward: options.backward, inclusive: true, show: true };
        self.find = Some(Find { query: Query::new(text, options), active: None, want: Some(want), show: false, result: FindResult::default() });
        self.find_now()
    }

    /// Makes the next match of the search active, or the match before the active one. The search goes on at the other end
    /// of the page after the last match.
    pub fn find_next(&mut self, backward: bool) -> FindResult {
        let Some(find) = &mut self.find else { return FindResult::default() };
        match find.active {
            Some((frame, place)) => find.want = Some(Want { frame, place: Some(place), same: None, backward, inclusive: false, show: true }),
            None => {
                if let Some(want) = &mut find.want {
                    want.backward = backward;
                }
            }
        }
        self.find_now()
    }

    /// The result of the search that runs.
    pub fn find_result(&self) -> Option<FindResult> {
        self.find.as_ref().map(|f| f.result)
    }

    /// Ends the search and removes the highlights. `select`: the active match becomes the selection of its document, if
    /// it is not in a form control. A search does not change a selection before this call.
    pub fn end_find(&mut self, select: bool) {
        if select && self.find.is_some() {
            // The places of the matches must be places of the document of now.
            self.find_now();
        }
        let Some(find) = self.find.take() else { return };
        for id in self.frame_ids() {
            let place = find.active.filter(|a| select && a.0 == id).map(|a| a.1);
            self.in_frame(id, |page| {
                if let Some(range) = place.and_then(|p| page.find_range(p)) {
                    page.set_user_selection(Some(range));
                }
                page.drop_find();
            });
        }
    }

    fn drop_find(&mut self) {
        self.c.paint_dirty |= self.c.find.take().is_some();
    }

    /// The range of the match at a place in the current document.
    fn find_range(&self, place: u64) -> Option<(Pos, Pos)> {
        let f = self.c.find.as_ref().filter(|f| f.key == self.c.find_key(&self.dom))?;
        let parts = f.found.matches.get(f.at(place)).filter(|m| m.place == place).map(|_| f.found.parts_of(f.at(place)))?;
        let (first, last) = (parts.first()?, parts.last()?);
        let ends = (Pos::new(first.0, first.1 as usize), Pos::new(last.0, last.2 as usize));
        [first.0, last.0].iter().all(|n| self.dom.text(*n).is_some()).then_some(ends)
    }

    /// The search of a call of the host.
    fn find_now(&mut self) -> FindResult {
        self.run_later();
        self.busy += 1;
        self.run_find();
        self.busy -= 1;
        self.run_later();
        self.find_result().unwrap_or_default()
    }

    /// The search of `pump`: it continues, and it follows the changes of the page.
    pub(crate) fn pump_find(&mut self) {
        let Some(old) = self.find_result() else { return };
        self.run_find();
        if let Some(new) = self.find_result().filter(|r| *r != old) {
            self.events.push(PageEvent::FindUpdated(new));
        }
    }

    /// True if the search has work for the next call of `pump`.
    pub(crate) fn find_waits(&self) -> bool {
        self.find.as_ref().is_some_and(|f| !f.result.complete || f.show)
    }

    /// The ids of the frames in the order of the search: the matches of a document, then the matches of its frames.
    fn find_order(&self) -> Vec<u32> {
        let mut out = Vec::new();
        let mut stack = vec![0];
        while let Some(id) = stack.pop() {
            out.push(id);
            let mut kids: Vec<u32> = self.c.frames.iter().filter(|f| f.parent == id && f.realm.is_some()).map(|f| f.id).collect();
            kids.sort_unstable_by(|a, b| b.cmp(a));
            stack.extend(kids);
        }
        out
    }

    fn run_find(&mut self) {
        let mut work = WORK;
        // The listeners of `beforematch` can change the page: then the search runs again.
        for _ in 0..4 {
            self.each_frame(false, |page| page.update_layout());
            let Some(mut find) = self.find.take() else { return };
            self.search_frames(&mut find, &mut work);
            let target = find.active.filter(|_| find.show);
            find.show &= target.is_none();
            self.find = Some(find);
            let Some((frame, place)) = target else { return };
            let hidden = self.in_frame(frame, |page| {
                let node = page.c.find.as_ref().and_then(|f| Some(f.found.parts_of(f.active? as usize).first()?.0));
                node.is_some_and(|n| page.reveal(n))
            });
            if hidden != Some(true) {
                self.show_match(frame, place);
                return;
            }
            if let Some(find) = &mut self.find {
                find.show = true;
            }
        }
        if let Some(find) = &mut self.find {
            find.show = false;
        }
    }

    /// Searches all frames until the end of the work, and finds the active match.
    fn search_frames(&mut self, find: &mut Find, work: &mut usize) {
        let order = self.find_order();
        let (mut matches, mut parts) = (0, 0);
        let mut states: Vec<(u32, bool)> = Vec::new();
        let mut limited = false;
        for &id in &order {
            let active = find.active.filter(|a| a.0 == id).map(|a| a.1);
            let from_selection = find.want.as_ref().is_some_and(|w| w.place.is_none());
            let mut lost = None;
            let state = self.in_frame(id, |page| {
                let key = page.c.find_key(&page.dom);
                let old = page.c.find.take();
                let (mut f, fresh) = match old {
                    Some(f) if f.key == key && (f.complete || f.tree == page.dom.tree_version()) => (f, false),
                    old => {
                        let same = old.as_ref().and_then(|f| f.active.map(|a| f.found.parts_of(a as usize)[0])).map(|p| (p.0, p.1));
                        lost = active.map(|place| (place, same));
                        (Box::new(FrameFind::new(&page.dom, key, from_selection)), true)
                    }
                };
                if !f.complete && !find.query.needle.is_empty() {
                    f.found.room = (MAX_MATCHES.saturating_sub(matches).max(1), MAX_PARTS.saturating_sub(parts).max(1));
                    f.marks = None;
                    f.run(&page.dom, &mut find.query, work);
                } else {
                    f.complete = true;
                }
                let state = (f.complete, f.found.matches.len(), f.found.parts.len(), f.found.limited);
                page.c.paint_dirty |= fresh;
                page.c.find = Some(f);
                state
            });
            if let Some((place, same)) = lost {
                find.active = None;
                find.want.get_or_insert(Want { frame: id, place: Some(place), same, backward: false, inclusive: true, show: false });
            }
            let Some((complete, m, p, l)) = state else { continue };
            matches += m;
            parts += p;
            limited |= l;
            states.push((id, complete));
        }
        if find.active.is_some_and(|a| !order.contains(&a.0)) {
            find.active = None;
            find.want = Some(Want { frame: 0, place: Some(0), same: None, backward: false, inclusive: true, show: false });
        }
        let complete = states.iter().all(|s| s.1);
        if let Some(active) = find.want.as_ref().and_then(|w| self.find_wanted(w, &states)) {
            find.show |= find.want.take().is_some_and(|w| w.show) && active.is_some();
            find.active = active;
        }
        let mut number = None;
        let mut before = 0;
        for &(id, _) in &states {
            let place = find.active.filter(|a| a.0 == id).map(|a| a.1);
            self.in_frame(id, |page| {
                let core = &mut *page.c;
                let Some(f) = &mut core.find else { return };
                let active = place.map(|p| f.at(p) as u32);
                core.paint_dirty |= f.active != active || (f.marks.is_none() && !f.found.matches.is_empty());
                f.active = active;
                // The marks of very many matches are around the active match of before.
                if active.is_some_and(|a| f.marks.as_ref().is_some_and(|m| !m.0.range.contains(&(a as usize)))) {
                    f.marks = None;
                }
                number = number.or(active.map(|a| before + a as usize + 1));
                before += f.found.matches.len();
                page.c.mark_matches(&page.dom);
            });
        }
        // While the search reads the page again, the host keeps the old numbers.
        find.result = match !complete && find.result.matches > matches {
            true => FindResult { complete: false, ..find.result },
            false => FindResult { matches, active: number, complete, limited },
        };
    }

    /// The match that the search must make active. `None`: the search did not read enough text.
    fn find_wanted(&mut self, want: &Want, states: &[(u32, bool)]) -> Option<Option<(u32, u64)>> {
        // Without a place, the search starts at the first document with a selection.
        let mut start = None;
        if want.place.is_none() {
            for &(id, complete) in states {
                let (selected, place) = self.in_frame(id, |page| page.c.find.as_ref().and_then(|f| f.start).map_or((false, None), |s| (true, s.1)))?;
                if selected {
                    if place.is_none() && !complete {
                        return None;
                    }
                    start = Some((id, place.unwrap_or(0)));
                    break;
                }
                if !complete {
                    return None;
                }
            }
        }
        let (frame, place) = start.unwrap_or((want.frame, want.place.unwrap_or(0)));
        let first = states.iter().position(|s| s.0 == frame).unwrap_or(0);
        let count = states.len();
        for i in 0..=count {
            let (id, complete) = states[if want.backward { (first + count * 2 - i) % count } else { (first + i) % count }];
            let found = self.in_frame(id, |page| {
                let f = page.c.find.as_ref()?;
                let all = &f.found.matches;
                let place_of = |i: usize| all.get(i).map(|m| m.place);
                if i > 0 {
                    return if want.backward { all.last().map(|m| m.place).filter(|_| complete) } else { place_of(0) };
                }
                if let Some((node, from)) = want.same {
                    let near = |m: &&Match| f.found.parts.get(m.part as usize).is_some_and(|p| (p.0, p.1) == (node, from));
                    if let Some(m) = all.iter().find(near) {
                        return Some(m.place);
                    }
                    if !complete {
                        return None;
                    }
                }
                let at = f.at(place);
                let exact = place_of(at) == Some(place);
                match (want.backward, want.inclusive && exact) {
                    (_, true) => Some(place),
                    (false, false) => place_of(at + usize::from(exact)),
                    (true, false) => at.checked_sub(1).and_then(place_of).filter(|_| complete || at < all.len()),
                }
            });
            if let Some(place) = found? {
                return Some(Some((id, place)));
            }
            if !complete {
                return None;
            }
        }
        Some(None)
    }

    /// Shows the content that a closed `details` element or `hidden=until-found` hides around a node (HTML Standard,
    /// "ancestor revealing algorithm"). Returns true if the document changed.
    pub(crate) fn reveal(&mut self, node: NodeId) -> bool {
        let dom = &self.dom;
        let mut hidden = Vec::new();
        let mut at = node;
        loop {
            if is_until_found(dom, at) {
                hidden.push((at, true));
            }
            let Some(parent) = dom.flat_parent_element(at) else { break };
            if dom.is_html(parent, "details") && !dom.has_attr(parent, "open") && dom.children(parent).find(|c| dom.is_html(*c, "summary")) != Some(at) {
                hidden.push((parent, false));
            }
            at = parent;
        }
        let changed = !hidden.is_empty();
        let document = self.c.doc_id;
        for (n, until_found) in hidden {
            if self.c.doc_id != document || !self.dom.is_connected(n) {
                break;
            }
            if until_found {
                if !is_until_found(&self.dom, n) {
                    break;
                }
                self.dispatch_event(n, DomEvent::new("beforematch", true, false));
                if self.c.doc_id != document || !self.dom.is_connected(n) || !is_until_found(&self.dom, n) {
                    break;
                }
                self.dom.remove_attr(n, "hidden");
                self.task(|_| Ok(()));
            } else if self.dom.has_attr(n, "open") {
                break;
            } else {
                self.dom.set_attr(n, "open", "");
                self.task(|_| Ok(()));
            }
        }
        changed
    }

    /// Scrolls the active match into the view: in the scroll containers around it, and in the frames around its document.
    fn show_match(&mut self, frame: u32, place: u64) {
        let target = self.in_frame(frame, |page| {
            let f = page.c.find.as_ref()?;
            let parts = f.found.parts_of(f.active.filter(|a| f.found.matches[*a as usize].place == place)? as usize).to_vec();
            let (node, from, _) = parts[0];
            if text_control_kind(&page.dom, node).is_some() {
                page.show_in_control(node, from as usize);
                return Some((node, page.dom.layout_rect(node)?));
            }
            let map = Map::build_all(&page.dom, page.c.current_fragment(&page.dom)?);
            let mut rect: Option<Rect> = None;
            let mut work = MAX_MARK_WORK;
            let host = page.c.hosts.text.get_mut().as_mut();
            for (n, a, b) in parts {
                map.covered(&page.dom, host, n, (a as usize, b as usize), &mut work, &mut |c, _| rect = Some(rect.map_or(c.rect, |r| r.union(&c.rect))));
            }
            Some((node, rect?))
        });
        let Some(Some((mut node, mut rect))) = target else { return };
        let mut id = frame;
        loop {
            let shown = self.in_frame(id, |page| page.show_rect(node, rect));
            let Some(f) = self.c.frames.iter().find(|f| f.id == id) else { return };
            let (parent, element) = (f.parent, f.element);
            let Some(inner) = shown else { return };
            let outer = self.in_frame(parent, |page| {
                let style: std::rc::Rc<ComputedStyle> = page.dom.style(element)?.clone();
                let border = page.dom.layout_rect(element)?;
                let content = page.box_of(element).map(|b| (b.content(), b.rect)).map_or(Point::default(), |(c, r)| Point::new(c.x - r.x, c.y - r.y));
                let full = border.inset(&style.border_widths());
                let at = inner.translate(border.x + content.x, border.y + content.y);
                Some(at.intersect(&full)).filter(|r| r.width > 0.0 && r.height > 0.0).or(Some(full))
            });
            let Some(Some(outer)) = outer else { return };
            (id, node, rect) = (parent, element, outer);
        }
    }

    /// Scrolls each scroll container around a node, and then the viewport, so that a rectangle of the layout shows. A
    /// rectangle that does not show moves to the center. Returns the rectangle in the viewport.
    fn show_rect(&mut self, node: NodeId, rect: Rect) -> Rect {
        use crate::scroll::{Behavior, Intent};
        let axis = |start: f32, size: f32, view: f32, now: f32| if start >= now && start + size <= now + view { now } else { start + (size - view) / 2.0 };
        let mut inner = rect;
        let mut at = self.dom.flat_parent_element(node);
        while let Some(p) = at {
            at = self.dom.flat_parent_element(p);
            let Some(style) = self.dom.style(p).cloned().filter(|s| s.scrolls()) else { continue };
            let Some(port) = self.c.snapport(&self.dom, Some(p), &style) else { continue };
            let now = self.dom.scroll_offset(p);
            let to = Point::new(axis(rect.x - port.x, rect.width, port.width, now.x), axis(rect.y - port.y, rect.height, port.height, now.y));
            self.c.move_scroll(&mut self.dom, Some(p), to, Behavior::Instant, Intent::End);
            let now = self.dom.scroll_offset(p);
            inner = inner.translate(-now.x, -now.y);
        }
        // The user sees the visual viewport: with a zoom, it is smaller than the layout viewport.
        let (port, now) = (self.c.view_port(&self.dom), self.c.view_scroll());
        let to = Point::new(axis(inner.x - port.x, inner.width, port.width, now.x), axis(inner.y - port.y, inner.height, port.height, now.y));
        self.c.move_view(&mut self.dom, to, Behavior::Instant, Intent::End);
        inner.translate(-self.c.scroll.x, -self.c.scroll.y)
    }

    /// Scrolls the text of a control so that a byte offset of its value shows.
    fn show_in_control(&mut self, n: NodeId, offset: usize) {
        let Some(geom) = self.box_of(n) else { return };
        let Some((layout, _)) = self.text_layout(n, &geom) else { return };
        let (line, x) = layout.place(self.c.hosts.text.get_mut().as_mut(), layout.to_display(offset));
        let (content, y, now) = (geom.content(), layout.lines[line].y, self.dom.scroll_offset(n));
        let axis = |at: f32, size: f32, view: f32, now: f32| if at >= now && at + size <= now + view { now } else { at + (size - view) / 2.0 };
        let Some(range) = self.c.text_ranges.get(&n).copied() else { return };
        let to = range.clamp(Point::new(axis(x, layout.size, content.width, now.x), axis(y, layout.line_height, content.height, now.y)));
        self.c.scroll_node(&mut self.dom, n, to);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{FixedText, ManualClock, ScriptedNetwork, TestEntropy};
    use crate::page::{Hosts, Viewport};

    /// The matches do not depend on the places at which the work of a call ends.
    #[test]
    fn small_parts_give_the_same_matches() {
        let hosts = Hosts { text: Box::new(FixedText::new()), network: Box::new(ScriptedNetwork::new()), clock: Box::new(ManualClock::new()), entropy: Box::new(TestEntropy::new()) };
        let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
        page.load_html("<p>aab <b>a\u{301}a</b>b  aa \u{df}aab</p><pre>aa\nab aab</pre><input value='xaab'><p>a<br>ab<i>aab </i> <ruby>aab<rt>aab</ruby>", "http://portal.test/");
        page.pump();
        let dom = &page.dom;
        for (text, whole_word) in [("aab", false), ("aa", false), ("aab", true), (" ", false), ("s", false), ("ss", false)] {
            let options = FindOptions { whole_word, ..FindOptions::default() };
            let all = |work: usize| {
                let mut query = Query::new(text, options);
                let mut f = FrameFind::new(dom, (0, 0, 0), false);
                f.found.room = (MAX_MATCHES, MAX_PARTS);
                let mut calls = 0;
                while !f.complete {
                    f.run(dom, &mut query, &mut { work });
                    calls += 1;
                    assert!(calls < 10_000);
                }
                (f.found.matches.iter().map(|m| (m.place, m.part)).collect::<Vec<_>>(), f.found.parts)
            };
            let whole = all(usize::MAX);
            assert!(!whole.0.is_empty() || text == "s", "{text}");
            // A step of the walk and the search after it need one step each.
            for work in 2..40 {
                assert!(all(work) == whole, "{text} {work}");
            }
        }
    }

    #[test]
    fn a_buffer_that_flushes_finds_each_match() {
        let options = FindOptions { whole_word: true, ..FindOptions::default() };
        for size in FLUSH - 40..FLUSH + 40 {
            let query = Query::new("needle", options);
            let mut buffer = Buffer { space: true, ..Buffer::default() };
            let mut found = Found { room: (MAX_MATCHES, MAX_PARTS), ..Found::default() };
            let text = format!("{}needle xneedle needle", " ".repeat(size));
            let mut work = usize::MAX;
            for (i, c) in text.char_indices() {
                buffer.push(NodeId(1), i, 1, c.encode_utf8(&mut [0; 4]));
                if buffer.text.len() - buffer.next > FLUSH {
                    assert!(buffer.search(&query, false, &mut work, &mut found));
                }
            }
            assert!(buffer.search(&query, true, &mut work, &mut found));
            assert_eq!(found.parts, [(NodeId(1), size as u32, size as u32 + 6), (NodeId(1), size as u32 + 15, size as u32 + 21)]);
        }
    }
}
