//! The Unicode Bidirectional Algorithm (UAX 9, Unicode 17.0.0).
//!
//! `resolve` gives the embedding levels of one paragraph (rules P2 to I2). `line_levels` applies rule L1 to one
//! line, and `visual_order` gives the visual order of a line (rule L2). The layout does rule L3 (it has no
//! combining marks of its own) and rule L4 (the host mirrors the glyphs of a run with the direction right to left).
//!
//! The functions read classes, not characters: the layout gives the inline boxes as the classes of the
//! formatting characters (CSS Writing Modes 3, section 2.4.2), and an atomic inline as `ON` (U+FFFC).
//! No function recurses. The embedding levels have a stack with at most 125 entries (rule BD2).

mod tables;

pub use tables::UNICODE_VERSION;

/// The Bidi_Class of a character.
#[allow(clippy::upper_case_acronyms)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    L,
    R,
    AL,
    EN,
    ES,
    ET,
    AN,
    CS,
    NSM,
    BN,
    B,
    S,
    WS,
    ON,
    LRE,
    LRO,
    RLE,
    RLO,
    PDF,
    LRI,
    RLI,
    FSI,
    PDI,
}

use Class::*;

/// The deepest embedding level (rule BD2).
pub const MAX_DEPTH: u8 = 125;

/// The Bidi_Class of a character.
pub fn class(c: char) -> Class {
    let cp = c as u32;
    let table = tables::CLASSES;
    match table.binary_search_by(|&(first, last, _)| {
        if last < cp {
            std::cmp::Ordering::Less
        } else if first > cp {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    }) {
        Ok(i) => table[i].2,
        Err(_) => L,
    }
}

/// The Bidi_Mirroring_Glyph of a character (rule L4).
pub fn mirror(c: char) -> Option<char> {
    let table = tables::MIRRORS;
    table.binary_search_by_key(&(c as u32), |&(cp, _)| cp).ok().and_then(|i| char::from_u32(table[i].1))
}

/// The paired bracket data of a character for rule N0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bracket {
    None,
    /// An opening bracket. The number identifies the pair.
    Open(u32),
    /// A closing bracket. The number is the number of its opening bracket.
    Close(u32),
}

/// The Bidi_Paired_Bracket_Type of a character. U+2329 and U+3008 are canonical equivalents, and U+232A and
/// U+3009 are too: they get the same number (rule BD16).
pub fn bracket(c: char) -> Bracket {
    let table = tables::BRACKETS;
    let Ok(i) = table.binary_search_by_key(&(c as u32), |&(cp, _, _)| cp) else { return Bracket::None };
    let (cp, pair, open) = table[i];
    let canonical = |cp: u32| match cp {
        0x2329 => 0x3008,
        0x232A => 0x3009,
        cp => cp,
    };
    if open {
        Bracket::Open(canonical(cp))
    } else {
        Bracket::Close(canonical(pair))
    }
}

/// The level of a paragraph from its first strong character (rules P2 and P3). The search skips the characters
/// between an isolate initiator and its matching PDI. `None` if the text has no strong character.
pub fn first_strong(classes: impl IntoIterator<Item = Class>) -> Option<u8> {
    let mut depth = 0usize;
    for c in classes {
        match c {
            L if depth == 0 => return Some(0),
            R | AL if depth == 0 => return Some(1),
            LRI | RLI | FSI => depth += 1,
            PDI if depth > 0 => depth -= 1,
            B => break,
            _ => {}
        }
    }
    None
}

/// True for the classes that rule X9 removes.
pub fn removed_by_x9(c: Class) -> bool {
    matches!(c, LRE | RLE | LRO | RLO | PDF | BN)
}

fn is_isolate_initiator(c: Class) -> bool {
    matches!(c, LRI | RLI | FSI)
}

/// For each isolate initiator, the index of its matching PDI (rule BD9), or `classes.len()` if it has none.
/// For each other character, `usize::MAX`.
fn matching_pdis(classes: &[Class]) -> Vec<usize> {
    let mut out = vec![usize::MAX; classes.len()];
    let mut open: Vec<usize> = Vec::new();
    for (i, c) in classes.iter().enumerate() {
        match c {
            LRI | RLI | FSI => open.push(i),
            PDI => {
                if let Some(start) = open.pop() {
                    out[start] = i;
                }
            }
            B => {
                // A paragraph separator ends all isolates (rule BD9).
                for start in open.drain(..) {
                    out[start] = classes.len();
                }
            }
            _ => {}
        }
    }
    for start in open {
        out[start] = classes.len();
    }
    out
}

/// The result of `resolve`.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    /// The paragraph embedding level.
    pub level: u8,
    /// The level of each character. A character that rule X9 removes has the level of the character before it
    /// (or the paragraph level): then it does not split a run of text.
    pub levels: Vec<u8>,
}

#[derive(Clone, Copy)]
struct Entry {
    level: u8,
    /// `L` or `R` for an override, else `ON`.
    over: Class,
    isolate: bool,
}

fn least_odd_above(level: u8) -> u8 {
    if level.is_multiple_of(2) {
        level + 1
    } else {
        level + 2
    }
}

fn least_even_above(level: u8) -> u8 {
    if level.is_multiple_of(2) {
        level + 2
    } else {
        level + 1
    }
}

/// The direction of a level: `L` for an even level, `R` for an odd level.
fn direction(level: u8) -> Class {
    if level.is_multiple_of(2) {
        L
    } else {
        R
    }
}

/// Resolves the embedding levels of one paragraph (rules P2 and P3, X1 to X10, W1 to W7, N0 to N2, I1 and I2).
///
/// `classes` has the class of each character, and `brackets` has its paired bracket data (or is empty: then no
/// character is a bracket). `base` is the paragraph level, or `None` for the first strong character (rules P2
/// and P3, with level 0 if the text has no strong character). A `B` other than the last character ends the
/// embeddings as rule X8 says; the caller splits the text into paragraphs first (rule P1).
pub fn resolve(classes: &[Class], brackets: &[Bracket], base: Option<u8>) -> Resolved {
    let n = classes.len();
    let level = base.map(|l| l.min(1)).unwrap_or_else(|| first_strong(classes.iter().copied()).unwrap_or(0));
    let pdis = matching_pdis(classes);
    let mut types = classes.to_vec();
    let mut levels = vec![level; n];

    // Rules X1 to X8: the explicit levels and directions.
    let mut stack: Vec<Entry> = Vec::with_capacity(MAX_DEPTH as usize + 2);
    stack.push(Entry { level, over: ON, isolate: false });
    let mut overflow_isolates = 0usize;
    let mut overflow_embeddings = 0usize;
    let mut valid_isolates = 0usize;
    for i in 0..n {
        let top = *stack.last().expect("the stack has the paragraph entry");
        match classes[i] {
            RLE | LRE | RLO | LRO => {
                levels[i] = top.level;
                let new = if matches!(classes[i], RLE | RLO) { least_odd_above(top.level) } else { least_even_above(top.level) };
                if new <= MAX_DEPTH && overflow_isolates == 0 && overflow_embeddings == 0 {
                    let over = match classes[i] {
                        RLO => R,
                        LRO => L,
                        _ => ON,
                    };
                    stack.push(Entry { level: new, over, isolate: false });
                } else if overflow_isolates == 0 {
                    overflow_embeddings += 1;
                }
            }
            RLI | LRI | FSI => {
                levels[i] = top.level;
                if top.over != ON {
                    types[i] = top.over;
                }
                let rtl = match classes[i] {
                    RLI => true,
                    LRI => false,
                    _ => {
                        let end = pdis[i].min(n);
                        first_strong(classes[i + 1..end].iter().copied()) == Some(1)
                    }
                };
                let new = if rtl { least_odd_above(top.level) } else { least_even_above(top.level) };
                if new <= MAX_DEPTH && overflow_isolates == 0 && overflow_embeddings == 0 {
                    valid_isolates += 1;
                    stack.push(Entry { level: new, over: ON, isolate: true });
                } else {
                    overflow_isolates += 1;
                }
            }
            PDI => {
                if overflow_isolates > 0 {
                    overflow_isolates -= 1;
                } else if valid_isolates > 0 {
                    overflow_embeddings = 0;
                    while stack.last().is_some_and(|e| !e.isolate) {
                        stack.pop();
                    }
                    stack.pop();
                    valid_isolates -= 1;
                }
                let top = *stack.last().expect("the stack has the paragraph entry");
                levels[i] = top.level;
                if top.over != ON {
                    types[i] = top.over;
                }
            }
            PDF => {
                levels[i] = top.level;
                if overflow_isolates > 0 {
                } else if overflow_embeddings > 0 {
                    overflow_embeddings -= 1;
                } else if !top.isolate && stack.len() >= 2 {
                    stack.pop();
                }
            }
            B => {
                // Rule X8: the end of a paragraph ends all embeddings, overrides, and isolates.
                levels[i] = level;
                stack.truncate(1);
                overflow_isolates = 0;
                overflow_embeddings = 0;
                valid_isolates = 0;
            }
            BN => levels[i] = top.level,
            _ => {
                levels[i] = top.level;
                if top.over != ON {
                    types[i] = top.over;
                }
            }
        }
    }

    // Rule X9: the removed characters take part in no run. Rule X10: the isolating run sequences.
    let kept: Vec<usize> = (0..n).filter(|&i| !removed_by_x9(classes[i])).collect();
    // The level runs, as ranges of `kept`.
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut start = 0;
    for k in 1..=kept.len() {
        if k == kept.len() || levels[kept[k]] != levels[kept[k - 1]] {
            runs.push((start, k));
            start = k;
        }
    }
    // The run that each kept character is in, to find the run of a matching PDI.
    let mut run_of = vec![usize::MAX; n];
    for (r, &(s, e)) in runs.iter().enumerate() {
        for &i in &kept[s..e] {
            run_of[i] = r;
        }
    }
    // A run that starts with the matching PDI of an isolate initiator at the end of a run continues the
    // sequence of that run.
    let mut continues = vec![false; runs.len()];
    for &(_, e) in &runs {
        let last = kept[e - 1];
        if is_isolate_initiator(classes[last]) && pdis[last] < n {
            let r = run_of[pdis[last]];
            if kept[runs[r].0] == pdis[last] {
                continues[r] = true;
            }
        }
    }
    // The sequences compare with the explicit levels of the characters around them (rule X10), not with the
    // levels that rules I1 and I2 give.
    let explicit = levels.clone();
    let mut sequence: Vec<usize> = Vec::new();
    for r in 0..runs.len() {
        if continues[r] {
            continue;
        }
        sequence.clear();
        let mut cur = r;
        loop {
            let (s, e) = runs[cur];
            sequence.extend_from_slice(&kept[s..e]);
            let last = kept[e - 1];
            if is_isolate_initiator(classes[last]) && pdis[last] < n && continues[run_of[pdis[last]]] {
                cur = run_of[pdis[last]];
            } else {
                break;
            }
        }
        resolve_sequence(classes, brackets, &explicit, &mut types, &mut levels, &sequence, level);
    }

    // The removed characters get the level of the character before them.
    let mut prev = level;
    for i in 0..n {
        if removed_by_x9(classes[i]) {
            levels[i] = prev;
        } else {
            prev = levels[i];
        }
    }
    Resolved { level, levels }
}

/// Rules W1 to W7, N0 to N2, and I1 and I2 for one isolating run sequence. `seq` has the indices of its
/// characters in order.
fn resolve_sequence(
    classes: &[Class],
    brackets: &[Bracket],
    explicit: &[u8],
    types: &mut [Class],
    levels: &mut [u8],
    seq: &[usize],
    para: u8,
) {
    let n = classes.len();
    let first = seq[0];
    let last = *seq.last().expect("a sequence is not empty");
    let seq_level = levels[first];
    // The level of the character before the sequence and after it, without the removed characters.
    let before = (0..first).rev().find(|&i| !removed_by_x9(classes[i])).map_or(para, |i| explicit[i]);
    // A sequence that ends with an isolate initiator compares with the paragraph level.
    let after = if is_isolate_initiator(classes[last]) {
        para
    } else {
        (last + 1..n).find(|&i| !removed_by_x9(classes[i])).map_or(para, |i| explicit[i])
    };
    let sos = direction(seq_level.max(before));
    let eos = direction(seq_level.max(after));
    let len = seq.len();
    let t = |k: usize, types: &[Class]| types[seq[k]];

    // W1: a non-spacing mark gets the type of the character before it.
    for k in 0..len {
        if types[seq[k]] == NSM {
            types[seq[k]] = if k == 0 {
                sos
            } else {
                match t(k - 1, types) {
                    LRI | RLI | FSI | PDI => ON,
                    other => other,
                }
            };
        }
    }
    // W2: a European number after an Arabic letter is an Arabic number. W3: an Arabic letter is R.
    let mut strong = sos;
    for k in 0..len {
        match t(k, types) {
            EN if strong == AL => types[seq[k]] = AN,
            c @ (L | R | AL) => strong = c,
            _ => {}
        }
    }
    for &i in seq {
        if types[i] == AL {
            types[i] = R;
        }
    }
    // W4: one separator between two numbers of the same kind.
    for k in 1..len.saturating_sub(1) {
        let (a, c, b) = (t(k - 1, types), t(k, types), t(k + 1, types));
        if c == ES && a == EN && b == EN {
            types[seq[k]] = EN;
        } else if c == CS && a == b && matches!(a, EN | AN) {
            types[seq[k]] = a;
        }
    }
    // W5: a sequence of terminators next to a European number.
    let mut k = 0;
    while k < len {
        if t(k, types) != ET {
            k += 1;
            continue;
        }
        let s = k;
        while k < len && t(k, types) == ET {
            k += 1;
        }
        let touches = (s > 0 && t(s - 1, types) == EN) || (k < len && t(k, types) == EN);
        if touches {
            for &i in &seq[s..k] {
                types[i] = EN;
            }
        }
    }
    // W6: the other separators and terminators are neutral.
    for &i in seq {
        if matches!(types[i], ES | ET | CS) {
            types[i] = ON;
        }
    }
    // W7: a European number after L is L.
    let mut strong = sos;
    for &i in seq {
        match types[i] {
            EN if strong == L => types[i] = L,
            c @ (L | R) => strong = c,
            _ => {}
        }
    }

    // N0: the paired brackets.
    if !brackets.is_empty() {
        resolve_brackets(classes, brackets, types, seq, sos, seq_level);
    }

    // N1 and N2: the neutrals and the isolate formatting characters.
    let is_ni = |c: Class| matches!(c, B | S | WS | ON | LRI | RLI | FSI | PDI);
    let strong_of = |c: Class| match c {
        L => L,
        R | EN | AN => R,
        _ => ON,
    };
    let e = direction(seq_level);
    let mut k = 0;
    while k < len {
        if !is_ni(t(k, types)) {
            k += 1;
            continue;
        }
        let s = k;
        while k < len && is_ni(t(k, types)) {
            k += 1;
        }
        let prev = if s == 0 { sos } else { strong_of(t(s - 1, types)) };
        let next = if k == len { eos } else { strong_of(t(k, types)) };
        let value = if prev == next && prev != ON { prev } else { e };
        for &i in &seq[s..k] {
            types[i] = value;
        }
    }

    // I1 and I2: the implicit levels.
    for &i in seq {
        let level = levels[i];
        levels[i] = match (level.is_multiple_of(2), types[i]) {
            (true, R) => level + 1,
            (true, AN | EN) => level + 2,
            (false, L | EN | AN) => level + 1,
            _ => level,
        };
    }
}

/// Rule N0 for one isolating run sequence.
fn resolve_brackets(classes: &[Class], brackets: &[Bracket], types: &mut [Class], seq: &[usize], sos: Class, level: u8) {
    // BD16: the bracket pairs, as positions in `seq`, in the order of their opening brackets.
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    let mut stack: Vec<(u32, usize)> = Vec::new();
    for (k, &i) in seq.iter().enumerate() {
        if types[i] != ON {
            continue;
        }
        match brackets.get(i).copied().unwrap_or(Bracket::None) {
            Bracket::Open(id) => {
                if stack.len() == 63 {
                    // BD16: the stack is full. The sequence has no more pairs.
                    break;
                }
                stack.push((id, k));
            }
            Bracket::Close(id) => {
                if let Some(depth) = stack.iter().rposition(|&(open, _)| open == id) {
                    pairs.push((stack[depth].1, k));
                    stack.truncate(depth);
                }
            }
            Bracket::None => {}
        }
    }
    pairs.sort_unstable();
    let e = direction(level);
    let strong_of = |c: Class| match c {
        L => L,
        R | EN | AN => R,
        _ => ON,
    };
    for (open, close) in pairs {
        let mut found_e = false;
        let mut found_o = false;
        for &i in &seq[open + 1..close] {
            match strong_of(types[i]) {
                ON => {}
                c if c == e => {
                    found_e = true;
                    break;
                }
                _ => found_o = true,
            }
        }
        let value = if found_e {
            e
        } else if found_o {
            // The context before the opening bracket.
            let context = seq[..open].iter().rev().map(|&i| strong_of(types[i])).find(|&c| c != ON).unwrap_or(sos);
            if context != e {
                context
            } else {
                e
            }
        } else {
            continue;
        };
        for k in [open, close] {
            types[seq[k]] = value;
            // The non-spacing marks after a bracket take its new type.
            for &i in &seq[k + 1..] {
                if classes[i] != NSM {
                    break;
                }
                types[i] = value;
            }
        }
    }
}

/// Rule L1 for one line: `classes` and `levels` are the parts of the paragraph on the line. A segment separator,
/// a paragraph separator, the white space and isolate formatting characters before them, and those at the end of
/// the line get the paragraph level. The characters that rule X9 removes do not end a sequence of white space.
pub fn line_levels(classes: &[Class], levels: &mut [u8], para: u8) {
    let mut trailing = true;
    for i in (0..classes.len()).rev() {
        match classes[i] {
            S | B => {
                levels[i] = para;
                trailing = true;
            }
            WS | LRI | RLI | FSI | PDI if trailing => levels[i] = para,
            c if removed_by_x9(c) && trailing => levels[i] = para,
            _ => trailing = false,
        }
    }
}

/// Rule L2: the visual order of a line, from left to right, as indices into `levels`. The characters with
/// `skip` true (the characters that rule X9 removes) are not in the result.
pub fn visual_order(levels: &[u8], skip: impl Fn(usize) -> bool) -> Vec<usize> {
    let mut order: Vec<usize> = (0..levels.len()).filter(|&i| !skip(i)).collect();
    reorder(&mut order, |i| levels[i]);
    order
}

/// Rule L2 on a list of items in logical order: from the highest level to the lowest odd level, each sequence
/// of items at that level or higher is reversed.
pub fn reorder<T: Copy>(items: &mut [T], level: impl Fn(T) -> u8) {
    let Some(highest) = items.iter().map(|&i| level(i)).max() else { return };
    let lowest_odd = items.iter().map(|&i| level(i)).filter(|l| !l.is_multiple_of(2)).min().unwrap_or(highest + 1);
    let mut l = highest;
    while l >= lowest_odd && l > 0 {
        let mut k = 0;
        while k < items.len() {
            if level(items[k]) < l {
                k += 1;
                continue;
            }
            let s = k;
            while k < items.len() && level(items[k]) >= l {
                k += 1;
            }
            items[s..k].reverse();
        }
        l -= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn levels_of(text: &str, base: Option<u8>) -> Vec<u8> {
        let classes: Vec<Class> = text.chars().map(class).collect();
        let brackets: Vec<Bracket> = text.chars().map(bracket).collect();
        resolve(&classes, &brackets, base).levels
    }

    #[test]
    fn classes_come_from_the_table() {
        assert_eq!(class('a'), L);
        assert_eq!(class('\u{05D0}'), R);
        assert_eq!(class('\u{0627}'), AL);
        assert_eq!(class('1'), EN);
        assert_eq!(class('\u{0661}'), AN);
        assert_eq!(class(' '), WS);
        assert_eq!(class('\u{2067}'), RLI);
        // An unassigned code point in the Hebrew block is R (an `@missing` line).
        assert_eq!(class('\u{05FF}'), R);
        assert_eq!(mirror('('), Some(')'));
        assert_eq!(bracket('\u{2329}'), Bracket::Open(0x3008));
        assert_eq!(bracket('\u{3009}'), Bracket::Close(0x3008));
    }

    #[test]
    fn mixed_text_gets_levels() {
        assert_eq!(levels_of("ab \u{05D0}\u{05D1}", None), vec![0, 0, 0, 1, 1]);
        assert_eq!(levels_of("\u{05D0}\u{05D1} 12", None), vec![1, 1, 1, 2, 2]);
        assert_eq!(levels_of("a(b)c", Some(1)), vec![2, 2, 2, 2, 2]);
    }

    #[test]
    fn reorder_reverses_runs() {
        assert_eq!(visual_order(&[0, 0, 1, 1, 2, 2, 1], |_| false), vec![0, 1, 6, 4, 5, 3, 2]);
    }
}
