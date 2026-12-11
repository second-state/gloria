//! The compiler: the tree of `Node` becomes a flat program of `Inst`.
//!
//! The matcher runs the program with a backtrack stack. The program has no recursion, thus a deep pattern
//! does not use the Rust stack at match time.
//!
//! A lookbehind matches from right to left (ES2025 22.2.2.3, `direction` is backward). The compiler writes the
//! parts of a sequence in the opposite order for it, and each instruction that reads a character has a `back` flag.

use super::charset::{contains, CharSet};
use super::parser::{Node, Parsed, INF};

/// A test of one character.
#[derive(Debug, Clone, Copy)]
pub(super) enum Single {
    Char(u32),
    /// An index into `Program::sets`.
    Set(usize),
    Any,
    /// All characters but line terminators.
    Dot,
}

#[derive(Debug)]
pub(super) enum Inst {
    /// Read one character and test it. `back` reads the character before the position.
    One { s: Single, back: bool },
    /// A quantifier on one character, from left to right. The matcher runs it as one loop.
    Repeat1 { s: Single, min: u32, max: u32, greedy: bool },
    Jmp(usize),
    /// Continue at `first`. If that fails, continue at `second`.
    Split { first: usize, second: usize },
    /// Write the position to a register.
    SavePos(usize),
    /// Set the capture of a group: from the position in the register to the current position.
    GroupEnd { group: usize, reg: usize },
    /// Set the captures of the groups `from..to` to undefined.
    ClearCaps { from: usize, to: usize },
    LineStart { multiline: bool },
    LineEnd { multiline: bool },
    WordB { negate: bool, extra: bool },
    BackRef { groups: Vec<usize>, icase: bool, back: bool },
    /// The start of a lookahead or a lookbehind. `cont` is the instruction after its `LookEnd`.
    LookBegin { negate: bool, cont: usize },
    LookEnd { negate: bool },
    /// Set a counter register to 0.
    ZeroReg(usize),
    IncReg(usize),
    /// The decision of a counted loop. The counter is in `reg`.
    Loop { reg: usize, min: u32, max: u32, greedy: bool, body: usize, exit: usize },
    /// Fail if the position is equal to the position in `pos_reg`: the iteration matched the empty string.
    /// With `count`, fail only if the counter register has reached the minimum.
    EmptyCheck { pos_reg: usize, count: Option<(usize, u32)> },
    Match,
}

#[derive(Debug)]
pub(super) struct SetData {
    ranges: Vec<(u32, u32)>,
    /// One bit for each ASCII character.
    ascii: u128,
    invert: bool,
}

impl SetData {
    fn new(set: &CharSet, invert: bool) -> SetData {
        let mut ascii = 0u128;
        for c in 0..128u32 {
            if set.contains(c) {
                ascii |= 1 << c;
            }
        }
        SetData { ranges: set.ranges().to_vec(), ascii, invert }
    }

    #[inline]
    pub fn matches(&self, c: u32) -> bool {
        let inside = if c < 128 { self.ascii >> c & 1 == 1 } else { contains(&self.ranges, c) };
        inside != self.invert
    }
}

#[derive(Debug)]
pub(super) struct Program {
    pub insts: Vec<Inst>,
    pub sets: Vec<SetData>,
    /// The number of groups, with group 0.
    pub groups: usize,
    /// The number of registers.
    pub regs: usize,
    /// The u flag or the v flag: a character is a code point.
    pub unicode: bool,
}

impl Program {
    /// The bytes of the instructions and of the character sets.
    pub fn bytes(&self) -> usize {
        let insts = self.insts.capacity() * std::mem::size_of::<Inst>();
        let lists: usize = self.insts.iter().map(|i| if let Inst::BackRef { groups, .. } = i { groups.capacity() * 8 } else { 0 }).sum();
        let sets: usize = self.sets.iter().map(|s| std::mem::size_of::<SetData>() + s.ranges.capacity() * 8).sum();
        insts + lists + sets
    }
}

struct Compiler<'a> {
    insts: Vec<Inst>,
    sets: Vec<SetData>,
    regs: usize,
    named_refs: &'a [Vec<usize>],
    /// The compiler stopped at the stack guard. The program is not complete.
    too_deep: bool,
}

/// `None`: the pattern is nested too deep for the stack of the thread (`guard`).
pub(super) fn compile(parsed: &Parsed, unicode: bool) -> Option<Program> {
    let mut c = Compiler { insts: Vec::new(), sets: Vec::new(), regs: 0, named_refs: &parsed.named_refs, too_deep: false };
    let reg = c.reg();
    c.emit(Inst::SavePos(reg));
    c.node(&parsed.node, false);
    c.emit(Inst::GroupEnd { group: 0, reg });
    c.emit(Inst::Match);
    if c.too_deep {
        return None;
    }
    Some(Program { insts: c.insts, sets: c.sets, groups: parsed.group_count + 1, regs: c.regs, unicode })
}

/// The node can match the empty string. The answer `true` is always safe.
fn can_be_empty(n: &Node) -> bool {
    if crate::guard::stack_low() {
        return true;
    }
    match n {
        Node::Char(_) | Node::Set { .. } | Node::Dot | Node::Any => false,
        Node::Seq(items) => items.iter().all(can_be_empty),
        Node::Alt(items) => items.iter().any(can_be_empty),
        Node::Group { node, .. } => can_be_empty(node),
        Node::Repeat { min, node, .. } => *min == 0 || can_be_empty(node),
        _ => true,
    }
}

impl Compiler<'_> {
    fn emit(&mut self, i: Inst) -> usize {
        self.insts.push(i);
        self.insts.len() - 1
    }

    fn pc(&self) -> usize {
        self.insts.len()
    }

    fn reg(&mut self) -> usize {
        self.regs += 1;
        self.regs - 1
    }

    fn single(&mut self, n: &Node) -> Option<Single> {
        Some(match n {
            Node::Char(c) => Single::Char(*c),
            Node::Set { set, invert } => {
                self.sets.push(SetData::new(set, *invert));
                Single::Set(self.sets.len() - 1)
            }
            Node::Dot => Single::Dot,
            Node::Any => Single::Any,
            _ => return None,
        })
    }

    /// Set the second target of the `Split` at `at`, or the target of the `Jmp` at `at`, to the current end.
    fn patch(&mut self, at: usize) {
        let pc = self.pc();
        match &mut self.insts[at] {
            Inst::Split { second, .. } => *second = pc,
            Inst::Jmp(t) => *t = pc,
            Inst::Loop { exit, .. } => *exit = pc,
            Inst::LookBegin { cont, .. } => *cont = pc,
            _ => {}
        }
    }

    /// Write a choice between the code that follows and a target that `patch` sets later.
    /// With `prefer_next`, the matcher tries the code that follows first.
    fn split(&mut self, prefer_next: bool) -> usize {
        let pc = self.pc();
        self.emit(if prefer_next { Inst::Split { first: pc + 1, second: 0 } } else { Inst::Split { first: 0, second: pc + 1 } })
    }

    fn patch_split(&mut self, at: usize) {
        let pc = self.pc();
        if let Inst::Split { first, second } = &mut self.insts[at] {
            if *first == at + 1 {
                *second = pc;
            } else {
                *first = pc;
            }
        }
    }

    fn node(&mut self, n: &Node, back: bool) {
        if crate::guard::stack_low() {
            self.too_deep = true;
            return;
        }
        match n {
            Node::Empty => {}
            Node::Char(_) | Node::Set { .. } | Node::Dot | Node::Any => {
                if let Some(s) = self.single(n) {
                    self.emit(Inst::One { s, back });
                }
            }
            Node::Seq(items) => {
                if back {
                    for item in items.iter().rev() {
                        self.node(item, back);
                    }
                } else {
                    for item in items {
                        self.node(item, back);
                    }
                }
            }
            Node::Alt(items) => {
                let mut jumps = Vec::new();
                for (k, item) in items.iter().enumerate() {
                    if k + 1 < items.len() {
                        let split = self.split(true);
                        self.node(item, back);
                        jumps.push(self.emit(Inst::Jmp(0)));
                        self.patch_split(split);
                    } else {
                        self.node(item, back);
                    }
                }
                for j in jumps {
                    self.patch(j);
                }
            }
            Node::Group { index, node } => {
                let reg = self.reg();
                self.emit(Inst::SavePos(reg));
                self.node(node, back);
                self.emit(Inst::GroupEnd { group: *index, reg });
            }
            Node::BackRef { groups, icase } => {
                self.emit(Inst::BackRef { groups: groups.clone(), icase: *icase, back });
            }
            Node::NamedRef { id, icase } => {
                self.emit(Inst::BackRef { groups: self.named_refs[*id].clone(), icase: *icase, back });
            }
            Node::LineStart { multiline } => {
                self.emit(Inst::LineStart { multiline: *multiline });
            }
            Node::LineEnd { multiline } => {
                self.emit(Inst::LineEnd { multiline: *multiline });
            }
            Node::WordB { negate, extra } => {
                self.emit(Inst::WordB { negate: *negate, extra: *extra });
            }
            Node::Look { behind, negate, node } => {
                let begin = self.emit(Inst::LookBegin { negate: *negate, cont: 0 });
                self.node(node, *behind);
                self.emit(Inst::LookEnd { negate: *negate });
                self.patch(begin);
            }
            Node::Repeat { min, max, greedy, node, first_group, group_count } => {
                self.repeat(*min, *max, *greedy, node, (*first_group, *group_count), back);
            }
        }
    }

    fn repeat(&mut self, min: u32, max: u32, greedy: bool, node: &Node, groups: (usize, usize), back: bool) {
        if max == 0 {
            return;
        }
        if !back {
            if let Some(s) = self.single(node) {
                self.emit(Inst::Repeat1 { s, min, max, greedy });
                return;
            }
        }
        let clear = (groups.1 > 0).then_some(Inst::ClearCaps { from: groups.0, to: groups.0 + groups.1 });
        let empty = can_be_empty(node);
        if min == 1 && max == INF && !empty {
            // `x+` where x cannot be empty: the body, then a choice to do it again.
            let start = self.pc();
            self.insts.extend(clear);
            self.node(node, back);
            self.emit(if greedy { Inst::Split { first: start, second: self.pc() + 1 } } else { Inst::Split { first: self.pc() + 1, second: start } });
            return;
        }
        if min == 0 && (max == 1 || max == INF) {
            // `x?` and `x*`: a choice, then the body.
            let start = self.pc();
            let split = self.split(greedy);
            self.insts.extend(clear);
            let pos_reg = empty.then(|| self.reg());
            if let Some(r) = pos_reg {
                self.emit(Inst::SavePos(r));
            }
            self.node(node, back);
            if let Some(r) = pos_reg {
                self.emit(Inst::EmptyCheck { pos_reg: r, count: None });
            }
            if max == INF {
                self.emit(Inst::Jmp(start));
            }
            self.patch_split(split);
            return;
        }
        // The general form: a loop with a counter.
        let reg = self.reg();
        self.emit(Inst::ZeroReg(reg));
        let head = self.emit(Inst::Loop { reg, min, max, greedy, body: self.pc() + 1, exit: 0 });
        self.insts.extend(clear);
        let pos_reg = empty.then(|| self.reg());
        if let Some(r) = pos_reg {
            self.emit(Inst::SavePos(r));
        }
        self.node(node, back);
        if let Some(r) = pos_reg {
            self.emit(Inst::EmptyCheck { pos_reg: r, count: Some((reg, min)) });
        }
        self.emit(Inst::IncReg(reg));
        self.emit(Inst::Jmp(head));
        self.patch(head);
    }
}
