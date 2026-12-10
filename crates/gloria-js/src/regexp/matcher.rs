//! The matcher: it runs a `Program` on an input with backtracking.
//!
//! All state is in three vectors: the captures, the registers and the backtrack stack.
//! Each change of a capture or a register puts the old value on the stack. A failure pops the stack
//! to the last choice and puts the old values back.

use super::charset::case_table;
use super::compiler::{Inst, Program, Single};
use super::StepLimit;

const NONE: usize = usize::MAX;

#[derive(Clone, Copy)]
enum Frame {
    /// A choice: continue at `pc` with the position `pos`.
    Branch { pc: usize, pos: usize },
    /// The old capture of a group.
    Slot { group: usize, old: (usize, usize) },
    /// The old value of a register.
    Reg { reg: usize, old: usize },
    /// The start of a lookahead or a lookbehind.
    Look { negate: bool, cont: usize, pos: usize },
    /// A greedy `Repeat1` that can give back characters: the match can end at each character border from `lo` to `pos`.
    Greedy { pc: usize, lo: usize, pos: usize },
    /// A lazy `Repeat1` at `pc` that can take one more character at `pos`.
    Lazy { pc: usize, pos: usize, count: u32 },
}

pub(super) struct Matcher<'a> {
    prog: &'a Program,
    input: &'a [u16],
    slots: Vec<(usize, usize)>,
    regs: Vec<usize>,
    stack: Vec<Frame>,
}

fn is_lead(u: u16) -> bool {
    (0xD800..0xDC00).contains(&u)
}

fn is_trail(u: u16) -> bool {
    (0xDC00..0xE000).contains(&u)
}

fn is_line_terminator(c: u32) -> bool {
    matches!(c, 0xA | 0xD | 0x2028 | 0x2029)
}

fn is_word(u: u16, extra: bool) -> bool {
    matches!(u, 0x30..=0x39 | 0x41..=0x5A | 0x5F | 0x61..=0x7A) || (extra && (u == 0x17F || u == 0x212A))
}

impl<'a> Matcher<'a> {
    pub fn new(prog: &'a Program, input: &'a [u16]) -> Matcher<'a> {
        Matcher { prog, input, slots: vec![(NONE, NONE); prog.groups], regs: vec![0; prog.regs], stack: Vec::new() }
    }

    /// With the u or v flag, a position between the two halves of a surrogate pair moves to the start of the pair.
    pub fn align(&self, pos: usize) -> usize {
        if self.mid_pair(pos) {
            pos - 1
        } else {
            pos
        }
    }

    fn mid_pair(&self, pos: usize) -> bool {
        self.prog.unicode && pos > 0 && pos < self.input.len() && is_trail(self.input[pos]) && is_lead(self.input[pos - 1])
    }

    /// The position after the character at `pos`.
    pub fn advance(&self, pos: usize) -> usize {
        self.next(pos).map_or(pos + 1, |(_, p)| p)
    }

    pub fn captures(&self) -> Vec<Option<(usize, usize)>> {
        self.slots.iter().map(|&s| (s.0 != NONE).then_some(s)).collect()
    }

    #[inline]
    fn next(&self, pos: usize) -> Option<(u32, usize)> {
        let u = *self.input.get(pos)?;
        if self.prog.unicode && is_lead(u) {
            if let Some(&t) = self.input.get(pos + 1) {
                if is_trail(t) {
                    return Some((0x10000 + ((u as u32 - 0xD800) << 10) + (t as u32 - 0xDC00), pos + 2));
                }
            }
        }
        Some((u as u32, pos + 1))
    }

    #[inline]
    fn prev(&self, pos: usize) -> Option<(u32, usize)> {
        if pos == 0 {
            return None;
        }
        let u = self.input[pos - 1];
        if self.prog.unicode && is_trail(u) && pos >= 2 && is_lead(self.input[pos - 2]) {
            let l = self.input[pos - 2];
            return Some((0x10000 + ((l as u32 - 0xD800) << 10) + (u as u32 - 0xDC00), pos - 2));
        }
        Some((u as u32, pos - 1))
    }

    #[inline]
    fn test(&self, s: &Single, c: u32) -> bool {
        match *s {
            Single::Char(x) => c == x,
            Single::Set(i) => self.prog.sets[i].matches(c),
            Single::Any => true,
            Single::Dot => !is_line_terminator(c),
        }
    }

    fn canon(&self, c: u32) -> u32 {
        if c < 128 {
            // The two modes fold ASCII in opposite directions. Each one is consistent.
            if self.prog.unicode {
                if (0x41..=0x5A).contains(&c) {
                    c + 32
                } else {
                    c
                }
            } else if (0x61..=0x7A).contains(&c) {
                c - 32
            } else {
                c
            }
        } else {
            case_table(self.prog.unicode).canon(c)
        }
    }

    /// Compare the capture `s..e` with the input at `pos`. Return the new position.
    fn backref(&self, (s, e): (usize, usize), pos: usize, icase: bool, back: bool) -> Option<usize> {
        let len = e - s;
        if len == 0 {
            return Some(pos);
        }
        let start = if back { pos.checked_sub(len)? } else { pos };
        let end = start + len;
        if end > self.input.len() || self.mid_pair(start) || self.mid_pair(end) {
            return None;
        }
        if !icase {
            if self.input[s..e] != self.input[start..end] {
                return None;
            }
        } else {
            let (mut a, mut b) = (s, start);
            while a < e {
                let (ca, na) = self.next(a)?;
                let (cb, nb) = self.next(b)?;
                if na - a != nb - b || self.canon(ca) != self.canon(cb) {
                    return None;
                }
                a = na;
                b = nb;
            }
        }
        Some(if back { start } else { end })
    }

    fn set_reg(&mut self, reg: usize, value: usize) {
        self.stack.push(Frame::Reg { reg, old: self.regs[reg] });
        self.regs[reg] = value;
    }

    fn set_slot(&mut self, group: usize, value: (usize, usize)) {
        self.stack.push(Frame::Slot { group, old: self.slots[group] });
        self.slots[group] = value;
    }

    /// Pop the stack to the last choice. Return the instruction and the position to continue with.
    fn backtrack(&mut self) -> Option<(usize, usize)> {
        let prog = self.prog;
        loop {
            match self.stack.pop()? {
                Frame::Branch { pc, pos } => return Some((pc, pos)),
                Frame::Slot { group, old } => self.slots[group] = old,
                Frame::Reg { reg, old } => self.regs[reg] = old,
                // The body of a negative lookaround failed: the lookaround is successful.
                Frame::Look { negate: true, cont, pos } => return Some((cont, pos)),
                Frame::Look { negate: false, .. } => {}
                Frame::Greedy { pc, lo, pos } => {
                    let pair = prog.unicode && pos >= lo + 2 && is_trail(self.input[pos - 1]) && is_lead(self.input[pos - 2]);
                    let new = pos - if pair { 2 } else { 1 };
                    if new > lo {
                        self.stack.push(Frame::Greedy { pc, lo, pos: new });
                    }
                    return Some((pc, new));
                }
                Frame::Lazy { pc, pos, count } => {
                    if let Inst::Repeat1 { s, max, .. } = &prog.insts[pc] {
                        if let Some((c, p)) = self.next(pos) {
                            if self.test(s, c) {
                                if count + 1 < *max {
                                    self.stack.push(Frame::Lazy { pc, pos: p, count: count + 1 });
                                }
                                return Some((pc + 1, p));
                            }
                        }
                    }
                }
            }
        }
    }

    /// Match at exactly `start`. On success, `captures` gives the result.
    pub fn run(&mut self, start: usize, budget: &mut u64) -> Result<bool, StepLimit> {
        let prog = self.prog;
        let insts = &prog.insts;
        self.stack.clear();
        self.slots.fill((NONE, NONE));
        self.regs.fill(0);
        let mut pc = 0;
        let mut pos = start;
        loop {
            if *budget == 0 {
                return Err(StepLimit);
            }
            *budget -= 1;
            let ok = match &insts[pc] {
                Inst::One { s, back } => {
                    let r = if *back { self.prev(pos) } else { self.next(pos) };
                    match r {
                        Some((c, p)) if self.test(s, c) => {
                            pos = p;
                            pc += 1;
                            true
                        }
                        _ => false,
                    }
                }
                Inst::Repeat1 { s, min, max, greedy } => {
                    // Take the minimum for a lazy quantifier, the maximum for a greedy one.
                    let limit = if *greedy { *max } else { *min };
                    let mut n = 0u32;
                    let mut p = pos;
                    let mut lo = pos;
                    while n < limit {
                        match self.next(p) {
                            Some((c, q)) if self.test(s, c) => {
                                p = q;
                                n += 1;
                                if n == *min {
                                    lo = p;
                                }
                            }
                            _ => break,
                        }
                        if *budget == 0 {
                            return Err(StepLimit);
                        }
                        *budget -= 1;
                    }
                    if n < *min {
                        false
                    } else {
                        if *greedy {
                            if p > lo {
                                self.stack.push(Frame::Greedy { pc: pc + 1, lo, pos: p });
                            }
                        } else if min < max {
                            self.stack.push(Frame::Lazy { pc, pos: p, count: n });
                        }
                        pos = p;
                        pc += 1;
                        true
                    }
                }
                Inst::Jmp(t) => {
                    pc = *t;
                    true
                }
                Inst::Split { first, second } => {
                    self.stack.push(Frame::Branch { pc: *second, pos });
                    pc = *first;
                    true
                }
                Inst::SavePos(reg) => {
                    self.set_reg(*reg, pos);
                    pc += 1;
                    true
                }
                Inst::GroupEnd { group, reg } => {
                    let a = self.regs[*reg];
                    self.set_slot(*group, (a.min(pos), a.max(pos)));
                    pc += 1;
                    true
                }
                Inst::ClearCaps { from, to } => {
                    for g in *from..*to {
                        if self.slots[g].0 != NONE {
                            self.set_slot(g, (NONE, NONE));
                        }
                    }
                    pc += 1;
                    true
                }
                Inst::LineStart { multiline } => {
                    pc += 1;
                    pos == 0 || (*multiline && is_line_terminator(self.input[pos - 1] as u32))
                }
                Inst::LineEnd { multiline } => {
                    pc += 1;
                    pos == self.input.len() || (*multiline && is_line_terminator(self.input[pos] as u32))
                }
                Inst::WordB { negate, extra } => {
                    let a = pos > 0 && is_word(self.input[pos - 1], *extra);
                    let b = pos < self.input.len() && is_word(self.input[pos], *extra);
                    pc += 1;
                    (a != b) != *negate
                }
                Inst::BackRef { groups, icase, back } => {
                    // With groups that have the same name, at most one has a capture.
                    let cap = groups.iter().map(|&g| self.slots[g]).find(|c| c.0 != NONE);
                    match cap {
                        None => {
                            pc += 1;
                            true
                        }
                        Some(c) => match self.backref(c, pos, *icase, *back) {
                            Some(p) => {
                                pos = p;
                                pc += 1;
                                true
                            }
                            None => false,
                        },
                    }
                }
                Inst::LookBegin { negate, cont } => {
                    self.stack.push(Frame::Look { negate: *negate, cont: *cont, pos });
                    pc += 1;
                    true
                }
                Inst::LookEnd { negate: false } => {
                    // The body matched. Remove its choices, keep its captures, and go back to the start position.
                    let mut k = self.stack.len();
                    let mut start_pos = pos;
                    while k > 0 {
                        k -= 1;
                        if let Frame::Look { pos: p, .. } = self.stack[k] {
                            start_pos = p;
                            break;
                        }
                    }
                    let mut w = k;
                    for r in k + 1..self.stack.len() {
                        if let Frame::Slot { .. } | Frame::Reg { .. } = self.stack[r] {
                            self.stack[w] = self.stack[r];
                            w += 1;
                        }
                    }
                    self.stack.truncate(w);
                    pos = start_pos;
                    pc += 1;
                    true
                }
                Inst::LookEnd { negate: true } => {
                    // The body matched, thus the negative lookaround fails. Undo all changes of the body.
                    while let Some(f) = self.stack.pop() {
                        match f {
                            Frame::Slot { group, old } => self.slots[group] = old,
                            Frame::Reg { reg, old } => self.regs[reg] = old,
                            Frame::Look { .. } => break,
                            _ => {}
                        }
                    }
                    false
                }
                Inst::ZeroReg(reg) => {
                    self.set_reg(*reg, 0);
                    pc += 1;
                    true
                }
                Inst::IncReg(reg) => {
                    self.set_reg(*reg, self.regs[*reg].saturating_add(1));
                    pc += 1;
                    true
                }
                Inst::Loop { reg, min, max, greedy, body, exit } => {
                    let count = self.regs[*reg];
                    if count < *min as usize {
                        pc = *body;
                    } else if *max != u32::MAX && count >= *max as usize {
                        pc = *exit;
                    } else if *greedy {
                        self.stack.push(Frame::Branch { pc: *exit, pos });
                        pc = *body;
                    } else {
                        self.stack.push(Frame::Branch { pc: *body, pos });
                        pc = *exit;
                    }
                    true
                }
                Inst::EmptyCheck { pos_reg, count } => {
                    pc += 1;
                    let optional = count.is_none_or(|(reg, min)| self.regs[reg] >= min as usize);
                    !(optional && pos == self.regs[*pos_reg])
                }
                Inst::Match => return Ok(true),
            };
            if !ok {
                match self.backtrack() {
                    Some((p, q)) => {
                        pc = p;
                        pos = q;
                    }
                    None => return Ok(false),
                }
            }
        }
    }
}
