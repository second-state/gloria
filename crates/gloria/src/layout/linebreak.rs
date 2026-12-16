//! Line breaking for the inline layout: white space processing (CSS Text 3, section 4), and the break
//! opportunities of the Unicode Line Breaking Algorithm (`crate::linebreak`) with the tailorings of the
//! `word-break`, `line-break`, and `hyphens` properties (CSS Text 3, section 5).

use crate::linebreak::{self, Break, Class, Entry};
use crate::style::{ComputedStyle, Hyphens, LineBreak, WordBreak};

/// True for a character that is 1 em wide in East Asian text: ideographs, kana, hangul, full-width forms.
pub fn is_wide(c: char) -> bool {
    let c = c as u32;
    (0x1100..=0x115F).contains(&c)
        || (0x2E80..=0x303E).contains(&c)
        || (0x3041..=0x33FF).contains(&c)
        || (0x3400..=0x4DBF).contains(&c)
        || (0x4E00..=0x9FFF).contains(&c)
        || (0xA000..=0xA4CF).contains(&c)
        || (0xAC00..=0xD7A3).contains(&c)
        || (0xF900..=0xFAFF).contains(&c)
        || (0xFE30..=0xFE4F).contains(&c)
        || (0xFF00..=0xFF60).contains(&c)
        || (0xFFE0..=0xFFE6).contains(&c)
        || (0x1F300..=0x1FAFF).contains(&c)
        || (0x20000..=0x3FFFD).contains(&c)
}

/// True for a character that has no width: combining marks and format characters.
pub fn is_zero_width(c: char) -> bool {
    let c = c as u32;
    (0x0300..=0x036F).contains(&c)
        || (0x200B..=0x200F).contains(&c)
        || (0x2060..=0x2064).contains(&c)
        || c == 0xFEFF
        || c == 0x00AD
        || (0xFE00..=0xFE0F).contains(&c)
}

/// How white space behaves, from the `white-space` property.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpaceMode {
    /// White space collapses to one space.
    pub collapse: bool,
    /// A line feed makes a new line.
    pub keep_newlines: bool,
    /// Lines can wrap.
    pub wrap: bool,
    /// `white-space-collapse: break-spaces` in text whose lines wrap: each preserved space is a segment of its
    /// own, because a line can break after each of them.
    pub break_spaces: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegKind {
    /// Text without white space. `Finder::finish` gives the break opportunities inside it.
    Word,
    /// One collapsible space, or one run of preserved spaces. A line can break after it (if lines can wrap).
    Space,
    /// A forced line break.
    Newline,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seg {
    pub kind: SegKind,
    pub text: String,
    /// True if `white-space` lets a line break before this segment. The line breaks there only if the place
    /// is a break opportunity too.
    pub break_before: bool,
    /// For a word: the index of its first character in the list of `Finder`. Each character of the word has
    /// one entry there.
    pub first: u32,
    /// The byte range of the segment in the text that `segments` got. The white space that collapsed into a
    /// space is not in the range of that space.
    pub at: (usize, usize),
}

/// The state that goes from one text box to the next in the same inline formatting context.
#[derive(Clone, Copy, Debug, Default)]
pub struct SegState {
    /// The last character was a collapsible space (or the context is at its start): the next collapsible space is dropped.
    pub after_space: bool,
    /// True if the last segment was a word: the next character continues it.
    pub in_word: bool,
    /// True if a line can break after the last space: `white-space` of the text that has the space decides
    /// this, not the text of the word that follows (CSS Text 3, section 5.1). `None`: no space came yet.
    pub space_wraps: Option<bool>,
}

/// True for a character that forces a line break with each `white-space` (CSS Text 3, section 5.1: the classes
/// BK and NL of UAX 14). The line feed and the carriage return are white space of the document.
fn is_forced_break(c: char) -> bool {
    matches!(c, '\u{000B}' | '\u{0085}' | '\u{2028}' | '\u{2029}')
}

/// True if a line can break between two characters when it breaks in a word (`overflow-wrap`): a combining mark
/// stays with its base, and a zero width joiner joins two characters.
pub fn cluster_start(before: char, c: char) -> bool {
    before != '\u{200D}' && (c.is_ascii() || !matches!(linebreak::entry(c).class(), Class::CM | Class::ZWJ | Class::EM))
}

/// How the properties of a text change the classes of its characters (CSS Text 3, sections 5.2 to 5.4).
#[derive(Clone, Copy, Debug)]
pub struct Tailor {
    /// `word-break: break-all`: a letter or a digit is an ideograph.
    break_all: bool,
    /// `word-break: keep-all`: no break between two letters.
    keep_all: bool,
    /// `line-break: anywhere`.
    anywhere: bool,
    strict: bool,
    loose: bool,
    /// The content language is Chinese or Japanese.
    cjk: bool,
    /// `hyphens: none`: a soft hyphen is not a break opportunity.
    no_hyphens: bool,
    /// No property changes a class of an ASCII character.
    plain: bool,
}

impl Tailor {
    pub fn new(style: &ComputedStyle, cjk: bool) -> Tailor {
        let break_all = style.word_break == WordBreak::BreakAll;
        let keep_all = style.word_break == WordBreak::KeepAll;
        let anywhere = style.line_break == LineBreak::Anywhere;
        Tailor {
            break_all,
            keep_all,
            anywhere,
            strict: style.line_break == LineBreak::Strict,
            loose: style.line_break == LineBreak::Loose,
            cjk,
            no_hyphens: style.hyphens == Hyphens::None,
            plain: !break_all && !keep_all && !anywhere,
        }
    }

    /// The entry of a character for the algorithm. `before` is the context of the characters before it.
    #[inline]
    fn entry(&self, c: char, before: &mut Before) -> Entry {
        use Class::*;
        let e = linebreak::entry(c);
        if c.is_ascii() && self.plain {
            *before = Before::default();
            return e;
        }
        let class = e.class();
        if matches!(class, CM | ZWJ) {
            // The mark is a part of the character before it.
            return if self.keep_all { e.keep() } else { e };
        }
        if c == '\u{00AD}' {
            // The algorithm ignores a soft hyphen that is not a break opportunity.
            return if self.no_hyphens { e.with_class(CM) } else { e };
        }
        let was_in = std::mem::replace(&mut before.inseparable, class == IN);
        let mut to = class;
        if self.anywhere {
            // A break opportunity is around each typographic character unit. The classes that make one unit
            // from more than one character stay.
            if !matches!(class, EB | EM | RI | JL | JV | JT | H2 | H3 | AK | AS | AP | VI | VF | ZW) {
                to = ID;
            }
        } else {
            let u = c as u32;
            if class == CJ {
                // A small kana or a prolonged sound mark.
                to = if self.strict { NS } else { ID };
            } else if !self.strict && self.cjk && matches!(u, 0x301C | 0x30A0) {
                to = ID;
            } else if self.loose {
                if matches!(u, 0x2010 | 0x2013) {
                    // A hyphen after an ideograph.
                    if before.ideograph {
                        to = ID;
                    }
                } else if matches!(u, 0x3005 | 0x303B | 0x309D | 0x309E | 0x30FD | 0x30FE) || (class == IN && was_in) {
                    // An iteration mark, and the second of two inseparable characters.
                    to = ID;
                } else if self.cjk
                    && (matches!(u, 0x30FB | 0xFF1A | 0xFF1B | 0xFF65 | 0x203C | 0x2047 | 0x2048 | 0x2049 | 0xFF01 | 0xFF1F)
                        || linebreak::is_wide_affix(c))
                {
                    // A centered punctuation mark, a suffix, and a prefix.
                    to = ID;
                }
            }
            if self.break_all && matches!(to, AL | HL | NU | DC | XA) {
                to = ID;
            }
        }
        before.ideograph = matches!(to, ID | XP);
        let e = if to == class { e } else { e.with_class(to) };
        // A typographic letter unit, or a character of the classes NU, AL, AI, and ID.
        if self.keep_all && (matches!(to, AL | HL | NU | ID | DC | XP | XA) || gloria_js::unicode::is_alphanumeric(c)) {
            return e.keep();
        }
        e
    }
}

/// What `Tailor::entry` reads of the characters before a character.
#[derive(Clone, Copy, Debug, Default)]
struct Before {
    /// The last character has the class ID after the tailoring.
    ideograph: bool,
    /// The last character has the class IN.
    inseparable: bool,
}

/// Collects the characters of an inline formatting context after the white space processing, and finds the
/// break opportunities between them. A break opportunity is a property of the text: the boundary of an inline
/// box does not change it. A forced line break and an atomic inline end a text.
pub struct Finder {
    /// The entries of the text in work.
    entries: Vec<Entry>,
    /// The break before each character of the texts that are complete.
    breaks: Vec<Break>,
    before: Before,
    /// The text in work starts after an atomic inline.
    after_atom: bool,
    /// The last character joins the thing after it to itself: the classes GL (not U+00A0), WJ, and ZWJ.
    glue: bool,
    first_glue: bool,
    /// For each atomic inline: true if a line can break before it.
    atoms: Vec<bool>,
}

/// The bytes of a `Finder` for each character.
pub const FINDER_BYTES_PER_CHAR: usize = 2;

impl Finder {
    pub fn new() -> Finder {
        Finder { entries: Vec::new(), breaks: Vec::new(), before: Before::default(), after_atom: false, glue: false, first_glue: false, atoms: Vec::new() }
    }

    /// The number of characters that the finder has.
    pub fn count(&self) -> usize {
        self.breaks.len() + self.entries.len()
    }

    fn push(&mut self, e: Entry, glue: bool) -> u32 {
        if self.entries.is_empty() {
            self.first_glue = glue;
        }
        self.glue = glue;
        self.entries.push(e);
        (self.count() - 1) as u32
    }

    fn char(&mut self, c: char, tailor: &Tailor) -> u32 {
        let e = tailor.entry(c, &mut self.before);
        let glue = !c.is_ascii() && c != '\u{00A0}' && matches!(linebreak::entry(c).class(), Class::GL | Class::WJ | Class::ZWJ);
        self.push(e, glue)
    }

    fn space(&mut self) {
        self.before = Before::default();
        self.push(Entry::new(Class::SP, false), false);
    }

    /// Takes away the space at the end of the text in work: the white space at the end of a ruby base goes away.
    pub fn drop_space(&mut self) {
        if self.entries.last().is_some_and(|e| e.class() == Class::SP) {
            self.entries.pop();
        }
    }

    /// Ends the text in work: a forced line break is here.
    pub fn boundary(&mut self) {
        let start = self.breaks.len();
        linebreak::find_breaks(&self.entries, &mut self.breaks);
        // For Web compatibility, a line can break after an atomic inline, also before a character that
        // forbids a break. The characters that join are the exception (CSS Text 3, section 5.1).
        if self.after_atom && !self.entries.is_empty() && !self.first_glue {
            self.breaks[start] = Break::Allowed;
        }
        self.entries.clear();
        self.before = Before::default();
        self.after_atom = false;
        self.glue = false;
    }

    /// An atomic inline is here.
    pub fn atom(&mut self) {
        let glue = self.glue;
        self.boundary();
        self.atoms.push(!glue);
        self.after_atom = true;
    }

    /// Ends the content. Then `breaks` and `atoms` have their values.
    pub fn finish(&mut self) {
        self.boundary();
    }

    /// The break before each character.
    pub fn breaks(&self) -> &[Break] {
        &self.breaks
    }

    /// For each atomic inline: true if a line can break before it.
    pub fn atoms(&self) -> &[bool] {
        &self.atoms
    }

    /// Makes the finder empty for the next inline formatting context. It keeps its lists, if they are small.
    pub fn clear(&mut self) {
        const KEEP: usize = 16 * 1024;
        if self.entries.capacity() > KEEP || self.breaks.capacity() > KEEP || self.atoms.capacity() > KEEP {
            *self = Finder::new();
            return;
        }
        self.entries.clear();
        self.breaks.clear();
        self.atoms.clear();
        self.before = Before::default();
        self.after_atom = false;
        self.glue = false;
    }
}

impl Default for Finder {
    fn default() -> Self {
        Finder::new()
    }
}

/// The break before each character of one paragraph of text that keeps its white space: the text of a text
/// control (`crate::input::text`). A space and a tab are spaces of the algorithm.
pub fn plain_breaks(text: &str, tailor: &Tailor) -> Vec<Break> {
    let mut before = Before::default();
    let entries: Vec<Entry> = text
        .chars()
        .map(|c| {
            if matches!(c, ' ' | '\t' | '\r' | '\x0C') {
                before = Before::default();
                Entry::new(Class::SP, false)
            } else {
                tailor.entry(c, &mut before)
            }
        })
        .collect();
    let mut breaks = Vec::new();
    linebreak::find_breaks(&entries, &mut breaks);
    breaks
}

/// The text of a preserved tab.
pub const TAB: &str = "\t";

/// Splits text into words, spaces, and forced breaks, and gives each character that is not white space to
/// the finder. A word has no white space; it can have break opportunities.
pub fn segments(text: &str, mode: SpaceMode, tailor: &Tailor, state: &mut SegState, finder: &mut Finder) -> Vec<Seg> {
    let mut out: Vec<Seg> = Vec::new();
    // The byte range of the word in work, and the index of its first character in the finder.
    let mut word: Option<(usize, usize, u32)> = None;
    let mut chars = text.char_indices().peekable();

    fn flush(text: &str, word: &mut Option<(usize, usize, u32)>, break_before: bool, out: &mut Vec<Seg>) {
        if let Some((start, end, first)) = word.take() {
            out.push(Seg { kind: SegKind::Word, text: text[start..end].to_string(), break_before, first, at: (start, end) });
        }
    }
    // The first word continues a word of the text box before this one, or it is after a space: the space can
    // be in a text box before this one, with another `white-space`.
    let mut word_break_before = if state.in_word { mode.wrap } else { state.space_wraps.unwrap_or(mode.wrap) };

    while let Some((index, c)) = chars.next() {
        let here = (index, index + c.len_utf8());
        let is_space = matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C');
        if is_space || is_forced_break(c) {
            flush(text, &mut word, word_break_before, &mut out);
            state.in_word = false;
            if c == '\r' && (chars.peek().is_some_and(|p| p.1 == '\n') || (!mode.keep_newlines && mode.collapse)) {
                if !mode.keep_newlines && !state.after_space && mode.collapse {
                    // A lone carriage return is white space.
                    out.push(Seg { kind: SegKind::Space, text: " ".to_string(), break_before: false, first: 0, at: here });
                    finder.space();
                    state.after_space = true;
                    state.space_wraps = Some(mode.wrap);
                }
            } else if ((c == '\n' || c == '\r') && mode.keep_newlines) || is_forced_break(c) {
                // Collapsible spaces before a forced break are removed.
                if mode.collapse {
                    while out.last().is_some_and(|s| s.kind == SegKind::Space) {
                        out.pop();
                    }
                }
                out.push(Seg { kind: SegKind::Newline, text: String::new(), break_before: false, first: 0, at: here });
                finder.boundary();
                state.after_space = true;
                state.space_wraps = None;
            } else if mode.collapse {
                if !state.after_space {
                    out.push(Seg { kind: SegKind::Space, text: " ".to_string(), break_before: false, first: 0, at: here });
                    finder.space();
                    state.after_space = true;
                    state.space_wraps = Some(mode.wrap);
                }
            } else {
                // Preserved white space. Each tab is a segment: its width comes from its place in the line.
                let piece = if c == '\t' { TAB } else { " " };
                match out.last_mut() {
                    Some(s) if s.kind == SegKind::Space && !mode.break_spaces && s.text != TAB && piece != TAB => {
                        s.text.push_str(piece);
                        s.at.1 = here.1;
                    }
                    _ => out.push(Seg { kind: SegKind::Space, text: piece.to_string(), break_before: false, first: 0, at: here }),
                }
                finder.space();
                state.after_space = false;
                state.space_wraps = Some(mode.wrap);
            }
            word_break_before = state.space_wraps.unwrap_or(mode.wrap);
            continue;
        }
        state.after_space = false;
        state.in_word = true;
        let at = finder.char(c, tailor);
        match &mut word {
            Some(w) => w.1 = here.1,
            None => word = Some((here.0, here.1, at)),
        }
    }
    flush(text, &mut word, word_break_before, &mut out);
    out
}

/// One part of a word between two break opportunities.
pub struct Piece {
    /// The byte range in the word.
    pub at: (usize, usize),
    /// The text without the soft hyphens.
    pub text: String,
    /// The part ends with a soft hyphen: a hyphen shows if the line ends after the part.
    pub soft_hyphen: bool,
    pub break_before: bool,
}

/// The parts of a word of `segments`. `breaks` is the list of the finder, and `first` is the index of the
/// first character of the word there. `wrap` is false for text whose lines do not wrap.
pub fn pieces(word: &str, breaks: &[Break], first: u32, wrap: bool, mut add: impl FnMut(Piece)) {
    const SOFT_HYPHEN: char = '\u{00AD}';
    let mut start = 0;
    let mut break_before = breaks.get(first as usize).is_some_and(|b| *b != Break::No);
    let mut part = |start: usize, end: usize, break_before: bool| -> bool {
        let piece = &word[start..end];
        // A soft hyphen is not drawn.
        let text = if piece.contains(SOFT_HYPHEN) { piece.replace(SOFT_HYPHEN, "") } else { piece.to_string() };
        if text.is_empty() {
            return false;
        }
        add(Piece { at: (start, end), text, soft_hyphen: piece.ends_with(SOFT_HYPHEN), break_before });
        true
    };
    for (k, (index, _)) in word.char_indices().enumerate() {
        if k > 0 && wrap && breaks.get(first as usize + k).is_some_and(|b| *b != Break::No) {
            if part(start, index, break_before) {
                break_before = true;
            }
            start = index;
        }
    }
    part(start, word.len(), break_before);
}

#[cfg(test)]
mod tests {
    use super::*;

    const NORMAL: SpaceMode = SpaceMode { collapse: true, keep_newlines: false, wrap: true, break_spaces: false };

    fn start() -> SegState {
        SegState { after_space: true, in_word: false, space_wraps: None }
    }

    /// The words (with `|` where a line can break before one), the spaces, and the forced breaks of the texts
    /// of one inline formatting context.
    fn words_of(texts: &[(&str, SpaceMode, &ComputedStyle)]) -> Vec<String> {
        let mut state = start();
        let mut finder = Finder::new();
        let mut segs = Vec::new();
        for (text, mode, style) in texts {
            let tailor = Tailor::new(style, false);
            segs.extend(segments(text, *mode, &tailor, &mut state, &mut finder).into_iter().map(|s| (s, mode.wrap, style.hyphens)));
        }
        finder.finish();
        let breaks = finder.breaks();
        let mut out = Vec::new();
        for (s, wrap, hyphens) in segs {
            match s.kind {
                SegKind::Word => pieces(&s.text, breaks, s.first, wrap, |p| {
                    let shy = if p.soft_hyphen && hyphens != Hyphens::None { "~" } else { "" };
                    out.push(format!("{}{}{}", if p.break_before && s.break_before { "|" } else { "" }, p.text, shy));
                }),
                SegKind::Space => out.push("_".repeat(s.text.len())),
                SegKind::Newline => out.push("\\n".to_string()),
            }
        }
        // `pieces` gives `break_before` of the word to its first part only.
        out
    }

    fn words(text: &str, mode: SpaceMode) -> Vec<String> {
        words_of(&[(text, mode, &ComputedStyle::initial())])
    }

    fn styled(text: &str, change: impl FnOnce(&mut ComputedStyle)) -> Vec<String> {
        let mut style = ComputedStyle::initial();
        change(&mut style);
        words_of(&[(text, NORMAL, &style)])
    }

    #[test]
    fn collapses_spaces() {
        assert_eq!(words("  a  b\n c ", NORMAL), ["a", "_", "|b", "_", "|c", "_"]);
    }

    #[test]
    fn breaks_between_ideographs_but_not_before_closing_punctuation() {
        assert_eq!(words("你好，世界。", NORMAL), ["你", "|好，", "|世", "|界。"]);
        assert_eq!(words("「你」a", NORMAL), ["「你」", "|a"]);
    }

    #[test]
    fn breaks_after_hyphen_and_slash() {
        assert_eq!(words("well-known a/b 1-2", NORMAL), ["well-", "|known", "_", "|a/", "|b", "_", "|1-2"]);
    }

    #[test]
    fn keeps_spaces_and_newlines_in_pre() {
        let pre = SpaceMode { collapse: false, keep_newlines: true, wrap: false, break_spaces: false };
        assert_eq!(words("a  b\n c", pre), ["a", "__", "b", "\\n", "_", "c"]);
        let pre_line = SpaceMode { collapse: true, keep_newlines: true, wrap: true, break_spaces: false };
        assert_eq!(words("a  \n  b", pre_line), ["a", "\\n", "b"]);
    }

    #[test]
    fn no_break_in_nowrap_and_at_nbsp() {
        let nowrap = SpaceMode { collapse: true, keep_newlines: false, wrap: false, break_spaces: false };
        assert_eq!(words("a b", nowrap), ["a", "_", "b"]);
        assert_eq!(words("a\u{00A0}b c", NORMAL), ["a\u{00A0}b", "_", "|c"]);
    }

    #[test]
    fn the_text_with_the_space_decides_the_break_after_it() {
        let nowrap = SpaceMode { collapse: true, keep_newlines: false, wrap: false, break_spaces: false };
        let style = ComputedStyle::initial();
        // The space is in text that wraps, and the next word is in text that does not: a line can break.
        assert_eq!(words_of(&[("a ", NORMAL, &style), ("b c", nowrap, &style)]), ["a", "_", "|b", "_", "c"]);
        // The space is in text that does not wrap: no line break after it.
        assert_eq!(words_of(&[("a ", nowrap, &style), ("d e", NORMAL, &style)]), ["a", "_", "d", "_", "|e"]);
    }

    #[test]
    fn a_break_opportunity_follows_the_text_across_text_boxes() {
        let style = ComputedStyle::initial();
        // The closing parenthesis is in another text box: no break before it, also after a space.
        assert_eq!(words_of(&[("(a", NORMAL, &style), (") b", NORMAL, &style)]), ["(a", ")", "_", "|b"]);
        assert_eq!(words_of(&[("你", NORMAL, &style), ("。好", NORMAL, &style)]), ["你", "。", "|好"]);
        assert_eq!(words_of(&[("a ", NORMAL, &style), ("! b", NORMAL, &style)]), ["a", "_", "!", "_", "|b"]);
    }

    #[test]
    fn a_forced_break_with_each_white_space() {
        assert_eq!(words("a\u{2028}b", NORMAL), ["a", "\\n", "b"]);
    }

    #[test]
    fn word_break() {
        assert_eq!(styled("ab 你好", |s| s.word_break = WordBreak::BreakAll), ["a", "|b", "_", "|你", "|好"]);
        assert_eq!(styled("(ab)", |s| s.word_break = WordBreak::BreakAll), ["(a", "|b)"]);
        assert_eq!(styled("ab 你好，世界 c-d", |s| s.word_break = WordBreak::KeepAll), ["ab", "_", "|你好，", "|世界", "_", "|c-", "|d"]);
    }

    #[test]
    fn line_break() {
        let kana = "きゃく";
        assert_eq!(styled(kana, |_| {}), ["き", "|ゃ", "|く"]);
        assert_eq!(styled(kana, |s| s.line_break = LineBreak::Strict), ["きゃ", "|く"]);
        assert_eq!(styled(kana, |s| s.line_break = LineBreak::Loose), ["き", "|ゃ", "|く"]);
        // An iteration mark, and two inseparable characters.
        assert_eq!(styled("人々", |_| {}), ["人々"]);
        assert_eq!(styled("人々", |s| s.line_break = LineBreak::Loose), ["人", "|々"]);
        assert_eq!(styled("あ……", |_| {}), ["あ……"]);
        assert_eq!(styled("あ……", |s| s.line_break = LineBreak::Loose), ["あ…", "|…"]);
        // A hyphen after an ideograph.
        assert_eq!(styled("漢\u{2010}字", |_| {}), ["漢\u{2010}", "|字"]);
        assert_eq!(styled("漢\u{2010}字", |s| s.line_break = LineBreak::Loose), ["漢", "|\u{2010}", "|字"]);
        assert_eq!(styled("a\u{2010}b", |s| s.line_break = LineBreak::Loose), ["a\u{2010}", "|b"]);
        assert_eq!(styled("a(b) c\u{00A0}d", |s| s.line_break = LineBreak::Anywhere), ["a", "|(", "|b", "|)", "_", "|c", "|\u{00A0}", "|d"]);
        assert_eq!(styled("e\u{0301}a", |s| s.line_break = LineBreak::Anywhere), ["e\u{0301}", "|a"]);
    }

    #[test]
    fn line_break_with_the_content_language() {
        let mut style = ComputedStyle::initial();
        let run = |style: &ComputedStyle, cjk: bool, text: &str| {
            let mut finder = Finder::new();
            let segs = segments(text, NORMAL, &Tailor::new(style, cjk), &mut start(), &mut finder);
            finder.finish();
            let mut out = Vec::new();
            pieces(&segs[0].text, finder.breaks(), segs[0].first, true, |p| out.push(p.text));
            out
        };
        assert_eq!(run(&style, false, "あ〜い"), ["あ〜", "い"]);
        assert_eq!(run(&style, true, "あ〜い"), ["あ", "〜", "い"]);
        assert_eq!(run(&style, true, "何？100％"), ["何？", "100％"]);
        style.line_break = LineBreak::Loose;
        assert_eq!(run(&style, true, "何？100％"), ["何", "？", "100", "％"]);
        assert_eq!(run(&style, false, "何？100％"), ["何？", "100％"]);
        style.line_break = LineBreak::Strict;
        assert_eq!(run(&style, true, "あ〜い"), ["あ〜", "い"]);
    }

    #[test]
    fn soft_hyphen() {
        assert_eq!(styled("soft\u{00AD}hyphen", |_| {}), ["soft~", "|hyphen"]);
        assert_eq!(styled("soft\u{00AD}hyphen", |s| s.hyphens = Hyphens::None), ["softhyphen"]);
    }

    #[test]
    fn atomic_inlines() {
        let style = ComputedStyle::initial();
        let tailor = Tailor::new(&style, false);
        let mut finder = Finder::new();
        let mut state = start();
        // "a)" atom ")b" atom "\u{2060}c\u{2060}" atom "\u{00A0}"
        for text in ["a)", ")b", "\u{2060}c\u{2060}", "\u{00A0}"] {
            segments(text, NORMAL, &tailor, &mut state, &mut finder);
            finder.atom();
        }
        finder.finish();
        let atoms = finder.atoms();
        let allowed: Vec<bool> = finder.breaks().iter().map(|b| *b != Break::No).collect();
        // A break is before and after an atomic inline, but not at a word joiner.
        assert_eq!(atoms, [true, true, false, true]);
        assert_eq!(allowed, [false, false, true, false, false, false, false, true]);
    }

    #[test]
    fn clusters() {
        assert!(cluster_start('a', 'b'));
        assert!(!cluster_start('e', '\u{0301}'));
        assert!(!cluster_start('\u{200D}', '👩'));
        assert!(!cluster_start('👍', '🏽'));
    }
}
