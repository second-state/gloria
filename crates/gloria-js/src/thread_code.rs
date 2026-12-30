//! The compiled code of the static texts of the host, for all engines of a thread (docs/js-engine-design.md,
//! section 2c, "One compilation for each thread").
//!
//! The first engine of a thread compiles a text (`Vm::shared_code`). The engine then keeps a copy of the code without
//! the values of its heap in a table of the thread: each `Atom` is an index into the list of the names of the text,
//! the inline caches of the copy are empty, and the copy counts its bytes for no heap. The next engine copies the code into its own
//! heap: it interns the names, it changes each index into an `Atom` of its heap, and it makes new, empty inline
//! caches. The functions that compile at their first call stay so in the copy.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::bytecode::{CodeCounters, FunctionProto, Origin, RareConstants};
use crate::compiler::LaterCode;
use crate::heap::{Atom, Heap};

/// The key of a text: the address and the length of the static text, and the trust of its code.
pub(crate) type Key = (usize, usize, bool);

/// The code of one text without the values of a heap.
pub(crate) struct ThreadCode {
    /// The tree of functions. Each `Atom` in it is an index into `names`.
    pub(crate) root: Rc<FunctionProto>,
    pub(crate) names: Box<[Rc<[u16]>]>,
}

thread_local! {
    static CODE: RefCell<HashMap<Key, Rc<ThreadCode>>> = RefCell::new(HashMap::new());
    /// The number of trusted static texts that the engines of this thread compiled for the table.
    static COMPILES: Cell<usize> = const { Cell::new(0) };
}

/// The number of trusted static texts that the engines of this thread compiled for the table, not decoded from a
/// snapshot (`snapshot.rs`).
pub(crate) fn compiles() -> usize {
    COMPILES.with(|c| c.get())
}

/// The code of the text `key`, if an engine of this thread compiled it.
pub(crate) fn get(key: Key) -> Option<Rc<ThreadCode>> {
    CODE.with(|c| c.borrow().get(&key).cloned())
}

/// The table of the thread has the code of the text `key`.
pub(crate) fn has(key: Key) -> bool {
    CODE.with(|c| c.borrow().contains_key(&key))
}

/// Keep the code `root` of the text `key`, which the heap `heap` compiled, for the next engines of this thread.
pub(crate) fn keep(key: Key, heap: &Heap, root: &FunctionProto) {
    if key.2 {
        COMPILES.with(|c| c.set(c.get() + 1));
    }
    insert(key, ThreadCode::new(heap, root));
}

/// Keep the code `code` of the text `key` for the next engines of this thread.
pub(crate) fn insert(key: Key, code: ThreadCode) -> Rc<ThreadCode> {
    let code = Rc::new(code);
    CODE.with(|c| c.borrow_mut().insert(key, code.clone()));
    code
}

impl ThreadCode {
    pub(crate) fn new(heap: &Heap, root: &FunctionProto) -> ThreadCode {
        // The index of each `Atom` of the heap in `names`, or `u32::MAX`.
        let mut index: Vec<u32> = Vec::new();
        let mut names: Vec<Rc<[u16]>> = Vec::new();
        let o = &root.origin;
        // The copy counts its bytes for no heap.
        let mut origin = Origin::new(o.source.clone(), o.referrer.clone(), (o.line, o.column, o.is_eval), CodeCounters::default());
        origin.later = o.later;
        let origin = Rc::new(origin);
        let root = copy_tree(root, &origin, &mut |a| {
            let i = a.0 as usize;
            if i >= index.len() {
                index.resize(i + 1, u32::MAX);
            }
            if index[i] == u32::MAX {
                // A new string: the copy shares no memory with the heap.
                names.push(Rc::from(&heap.atom_data(a)[..]));
                index[i] = names.len() as u32 - 1;
            }
            Atom(index[i])
        });
        ThreadCode { root, names: names.into() }
    }

    /// Copy the code into the heap `heap`. The code counts for the account that is current in the heap.
    pub(crate) fn copy_into(&self, heap: &mut Heap) -> Rc<FunctionProto> {
        let atoms: Vec<Atom> = self.names.iter().map(|n| heap.atom_u16(n)).collect();
        let o = &self.root.origin;
        let referrer = heap.script_name("");
        let origin = heap.origin_with(o.source.clone(), referrer, (o.line, o.column, o.is_eval), o.later, &[]);
        let root = copy_tree(&self.root, &origin, &mut |a| atoms[a.0 as usize]);
        // The compiler charges each function that it makes (`Compiler::finish`).
        let mut work = vec![&root];
        while let Some(p) = work.pop() {
            heap.charge(p.bytes);
            work.extend(p.protos.iter());
        }
        root
    }
}

/// Copy the tree of functions `root` with the origin `origin`. `map` gives the new value of each `Atom`.
///
/// The nesting of functions has only the limit of the parser, so this uses a list of work, not recursion.
fn copy_tree(root: &FunctionProto, origin: &Rc<Origin>, map: &mut impl FnMut(Atom) -> Atom) -> Rc<FunctionProto> {
    // The functions in breadth-first order: the inner functions of one function are next to each other, after it.
    let mut order: Vec<&FunctionProto> = vec![root];
    let mut first: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < order.len() {
        let p = order[i];
        first.push(order.len());
        order.extend(p.protos.iter().map(|c| &**c));
        i += 1;
    }
    // Copy the inner functions before the function that has them.
    let mut made: Vec<Option<Rc<FunctionProto>>> = vec![None; order.len()];
    for i in (0..order.len()).rev() {
        let p = order[i];
        let protos = (first[i]..first[i] + p.protos.len()).map(|j| made[j].take().expect("an inner function is copied")).collect();
        made[i] = Some(Rc::new(copy_one(p, protos, origin, map)));
    }
    made[0].take().expect("the tree has a root")
}

fn copy_one(p: &FunctionProto, protos: Box<[Rc<FunctionProto>]>, origin: &Rc<Origin>, map: &mut impl FnMut(Atom) -> Atom) -> FunctionProto {
    let mut code = p.code.clone();
    for i in code.iter_mut() {
        i.map_atoms(map);
    }
    let rare = p.rare.as_ref().map(|r| Box::new(RareConstants { bigints: r.bigints.clone(), regexps: r.regexps.clone(), eval_sites: r.eval_sites.clone() }));
    let later = p.later.as_ref().map(|l| {
        Box::new(LaterCode {
            outer: l.outer.iter().map(|&(a, kind)| (map(a), kind)).collect(),
            name: l.name.map(&mut *map),
            kind: l.kind,
            is_decl: l.is_decl,
            start: l.start,
            params_at: l.params_at,
            code: Default::default(),
        })
    });
    origin.count(p.bytes);
    FunctionProto {
        code,
        // The inline caches of one heap name its shapes: they never go to another heap.
        caches: p.caches.iter().map(|_| Cell::new(crate::ic::IcEntry::EMPTY)).collect(),
        nums: p.nums.clone(),
        rare,
        protos,
        upvals: p.upvals.clone(),
        nregs: p.nregs,
        nparams: p.nparams,
        length: p.length,
        name: map(p.name),
        strict: p.strict,
        trusted: p.trusted,
        is_arrow: p.is_arrow,
        is_generator: p.is_generator,
        is_async: p.is_async,
        is_ctor: p.is_ctor,
        is_class_ctor: p.is_class_ctor,
        is_derived: p.is_derived,
        needs_args: p.needs_args,
        argc_reg: p.argc_reg,
        span: p.span,
        ntemplates: p.ntemplates,
        id: crate::compiler::next_proto_id(),
        positions: p.positions.clone(),
        origin: origin.clone(),
        later,
        bytes: p.bytes,
    }
}

/// A text that tells each part of the tree of functions `root` that a copy must keep, with the names of the heap
/// `heap`. Two trees with the same text have the same code. A test compares a copy with a new compile.
pub(crate) fn describe(heap: &Heap, root: &FunctionProto) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let name = |a: Atom| heap.atom_to_rust(a);
    let mut work = vec![root];
    while let Some(p) = work.pop() {
        let _ = writeln!(out, "function {:?} {:?} regs {} params {} length {} flags {:?} args {} {:?} templates {} caches {} filled {} bytes {}",
            name(p.name), p.span, p.nregs, p.nparams, p.length,
            (p.strict, p.trusted, p.is_arrow, p.is_generator, p.is_async, p.is_ctor, p.is_class_ctor, p.is_derived),
            p.needs_args, p.argc_reg, p.ntemplates, p.caches.len(), p.caches.iter().filter(|c| !c.get().is_empty()).count(), p.bytes);
        for i in p.code.iter() {
            let mut i = *i;
            let mut names = Vec::new();
            i.map_atoms(&mut |a| {
                names.push(name(a));
                Atom(0)
            });
            let _ = writeln!(out, "  {i:?} {names:?}");
        }
        let _ = writeln!(out, "  nums {:?} upvals {:?} positions {:?}", p.nums, p.upvals, p.positions);
        if let Some(r) = &p.rare {
            let _ = writeln!(out, "  bigints {:?} regexps {:?} eval sites {:?}", r.bigints, r.regexps.iter().map(|r| (&r.source, &r.flags)).collect::<Vec<_>>(), r.eval_sites);
        }
        if let Some(l) = &p.later {
            let outer: Vec<_> = l.outer.iter().map(|(a, kind)| (name(*a), kind)).collect();
            let _ = writeln!(out, "  later {outer:?} {:?} {:?} {} {} {}", l.name.map(name), l.kind, l.is_decl, l.start, l.params_at);
        }
        let _ = writeln!(out, "  origin {:?} {} {} {}", p.origin.referrer, p.origin.line, p.origin.column, p.origin.is_eval);
        work.extend(p.protos.iter().rev().map(|c| &**c));
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::{Engine, Value};

    const TEXT: &str = "(function () { 'use strict';
        globalThis.read = (o) => { return o.x + o.y + ' is the sum of the two properties'; };
        globalThis.write = (o, v) => { o.x = v; return 'the new value of the property is ' + o.x; }; })";

    /// The functions of the tree of the shared code of `TEXT` in the engine `e`, with the code of the later functions.
    fn caches(e: &mut Engine) -> Vec<crate::ic::IcEntry> {
        let key = (TEXT.as_ptr() as usize, TEXT.len(), true);
        let mut work = vec![e.vm().shared_code[&key].clone()];
        let mut out = Vec::new();
        while let Some(p) = work.pop() {
            out.extend(p.caches.iter().map(|c| c.get()));
            work.extend(p.protos.iter().cloned());
            work.extend(p.later.as_ref().and_then(|l| l.code().cloned()));
        }
        out
    }

    /// Load `TEXT`, and give the function of the file.
    fn load(e: &mut Engine) -> Value {
        e.vm().eval_shared_trusted_script(TEXT).map_err(|_| "the load failed").unwrap()
    }

    fn call(e: &mut Engine, f: Value) {
        e.vm().call(f, Value::UNDEFINED, &[]).map_err(|_| "the call failed").unwrap();
    }

    fn empty(c: &crate::ic::IcEntry) -> bool {
        format!("{c:?}") == format!("{:?}", crate::ic::IcEntry::EMPTY)
    }

    /// The inline caches of one heap name its shapes, so the copy of another engine starts with empty caches.
    #[test]
    fn the_copy_has_empty_inline_caches() {
        let mut first = Engine::new();
        let f = load(&mut first);
        call(&mut first, f);
        let run = "var o = { x: 1, y: 2 }; for (var i = 0; i < 5; i++) { read(o); write(o, i); } read(o)";
        assert_eq!(first.eval_script(run).unwrap(), "6 is the sum of the two properties");
        assert!(caches(&mut first).iter().any(|c| !empty(c)));
        let mut next = Engine::new();
        let f = load(&mut next);
        assert!(caches(&mut next).iter().all(empty));
        call(&mut next, f);
        assert_eq!(next.eval_script(run).unwrap(), "6 is the sum of the two properties");
        // The first engine keeps its own code.
        assert!(caches(&mut first).iter().any(|c| !empty(c)));
    }
}
