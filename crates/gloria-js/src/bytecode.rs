//! Bytecode: register-based, three-address. See section 4 of docs/js-engine-design.md.

use std::rc::Rc;

use crate::ast::BinaryOp;
use crate::heap::Atom;

pub type Reg = u16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrKind {
    Type,
    Reference,
    Syntax,
    Range,
}

#[derive(Debug, Clone, Copy)]
pub enum Instr {
    Nop,
    Move { dst: Reg, src: Reg },
    LoadInt { dst: Reg, v: i32 },
    /// Get `nums[idx]` of the function.
    LoadNum { dst: Reg, idx: u32 },
    LoadStr { dst: Reg, atom: Atom },
    /// Get `bigints[idx]` of the function.
    LoadBigInt { dst: Reg, idx: u32 },
    /// Create a new RegExp object from `regexps[idx]` of the function.
    NewRegExp { dst: Reg, idx: u32 },
    LoadUndef { dst: Reg },
    LoadNull { dst: Reg },
    LoadBool { dst: Reg, v: bool },
    LoadEmpty { dst: Reg },
    LoadThis { dst: Reg },
    LoadNewTarget { dst: Reg },
    LoadCallee { dst: Reg },

    // Boxes: variables that inner functions use.
    /// `reg` = new box. The box holds the old value of `reg`.
    MakeBox { reg: Reg },
    /// `reg` = new box. The content is the same as the old box. A loop gives `let` a new binding in each iteration.
    CopyBox { reg: Reg },
    GetBox { dst: Reg, boxr: Reg },
    SetBox { boxr: Reg, src: Reg },
    GetUpval { dst: Reg, idx: u16 },
    SetUpval { idx: u16, src: Reg },
    /// If `src` is a hole, throw ReferenceError (the variable is not initialized yet).
    CheckTdz { src: Reg, name: Atom },
    Throw { src: Reg },
    /// If `src` is not a hole, throw ReferenceError (`super()` was called twice).
    ThrowIfNotEmpty { src: Reg },
    /// Set `[[HomeObject]]` of the function.
    SetHome { func: Reg, home: Reg },
    /// Throw a new error. The message is `msg`.
    ThrowError { kind: ErrKind, msg: Atom },

    // Dynamic scopes: the object of a `with` statement, and the object that holds the variables that a sloppy eval adds to a function.
    /// `dst` = ToObject(`src`).
    ToObject { dst: Reg, src: Reg },
    /// `dst` = a new object without a prototype. It holds the variables that eval code adds.
    NewScopeObject { dst: Reg },
    /// Does the scope object in `env+2` have the binding `name`? If it does: `env` = the object, `env+1` = the `this` value
    /// for a call (the object), and jump to `found`. The object is the object of a `with` statement: `Symbol.unscopables` applies.
    WithHas { env: Reg, name: Atom, found: u32 },
    /// The same for the object that holds the variables that eval code adds. `env+1` = `undefined`.
    DynHas { env: Reg, name: Atom, found: u32 },
    /// Read the binding `name` of the scope object `env`.
    DynGet { dst: Reg, env: Reg, name: Atom },
    /// Write the binding `name` of the scope object `env`.
    DynSet { env: Reg, name: Atom, src: Reg },
    /// Eval code declares `var name` in the scope object `obj`: create the binding if it does not exist.
    DeclEvalVar { obj: Reg, name: Atom },
    /// Set the binding `name` in the scope object `obj` directly. Create it if it does not exist.
    SetEvalVar { obj: Reg, name: Atom, src: Reg },
    /// The checks of EvalDeclarationInstantiation and GlobalDeclarationInstantiation for the global scope.
    /// `kind`: 0 is "a global `let` has this name" (SyntaxError), 1 is CanDeclareGlobalFunction and 2 is CanDeclareGlobalVar
    /// (TypeError), 3 is "a `let` of a script: a global `let` or a property that is not configurable has this name" (SyntaxError).
    EvalGlobalCheck { name: Atom, kind: u8 },
    /// Eval code declares a global `var`: the property is configurable.
    DeclEvalGlobalVar { name: Atom },
    /// Eval code declares a global function: the property is configurable.
    DeclEvalGlobalFunc { name: Atom, src: Reg },
    /// Annex B.3.2.3 for the global scope: if a `var name` can be declared, declare it. `flag` gets the answer.
    EvalGlobalAnnexB { name: Atom, flag: Reg },
    /// Connect the element `index` of the arguments object `args` to the box in `boxr` (a mapped arguments object).
    MapArgument { args: Reg, index: u16, boxr: Reg },

    // Globals.
    /// `ic` is the index of the cache cell of the instruction in `FunctionProto::caches` (see `ic.rs`).
    GetGlobal { dst: Reg, name: Atom, ic: u16 },
    SetGlobal { name: Atom, src: Reg, ic: u16 },
    /// Put in `dst` whether the global scope has a binding with this name.
    HasGlobal { dst: Reg, name: Atom },
    /// `SetGlobal` in strict code. Throw a ReferenceError if `had` is false: `HasGlobal` did not find the binding
    /// before the value was evaluated.
    SetGlobalChecked { name: Atom, src: Reg, had: Reg },
    TypeofGlobal { dst: Reg, name: Atom },
    DeleteGlobal { dst: Reg, name: Atom },
    DeclGlobalVar { name: Atom },
    DeclGlobalFunc { name: Atom, src: Reg },
    DeclGlobalLex { name: Atom, is_const: bool },
    InitGlobalLex { name: Atom, src: Reg },

    // Operations.
    Bin { op: BinaryOp, dst: Reg, a: Reg, b: Reg },
    Neg { dst: Reg, src: Reg },
    /// Unary `+`: convert to number.
    ToNumber { dst: Reg, src: Reg },
    /// For `++` and `--`: convert to number or BigInt.
    ToNumeric { dst: Reg, src: Reg },
    Not { dst: Reg, src: Reg },
    BitNot { dst: Reg, src: Reg },
    Typeof { dst: Reg, src: Reg },
    Inc { dst: Reg, src: Reg },
    Dec { dst: Reg, src: Reg },
    ToString { dst: Reg, src: Reg },
    ToPropertyKey { dst: Reg, src: Reg },
    /// If `src` is `undefined` or `null`, throw TypeError.
    RequireCoercible { src: Reg },
    /// Before `obj[key]` is read and then written: if `key` is an object, convert it to a property key.
    /// If `obj` is `undefined` or `null`, throw TypeError before the conversion.
    KeyOnce { obj: Reg, key: Reg },

    // Jumps.
    Jmp { target: u32 },
    JmpTrue { cond: Reg, target: u32 },
    JmpFalse { cond: Reg, target: u32 },
    /// Jump if the comparison `a op b` is false. The compiler makes it for the test of `if`, of a loop, and of `?:`.
    CmpJmpFalse { op: BinaryOp, a: Reg, b: Reg, target: u32 },
    /// `CmpJmpFalse` where the right operand is the int `imm`.
    CmpJmpFalseI { op: BinaryOp, a: Reg, imm: i16, target: u32 },
    /// `Bin` where the right operand is the int `imm`.
    BinI { op: BinaryOp, dst: Reg, a: Reg, imm: i32 },
    JmpNullish { src: Reg, target: u32 },
    JmpNotUndef { src: Reg, target: u32 },

    // Objects.
    NewObject { dst: Reg },
    NewArray { dst: Reg },
    ArrayPush { arr: Reg, src: Reg },
    ArrayPushHole { arr: Reg },
    /// Add all values that `src` iterates to the end of the array.
    ArraySpread { arr: Reg, src: Reg },
    /// `ic` is the index of the cache cell of the instruction in `FunctionProto::caches` (see `ic.rs`).
    GetNamed { dst: Reg, obj: Reg, name: Atom, ic: u16 },
    SetNamed { obj: Reg, name: Atom, src: Reg, ic: u16 },
    /// `obj.length`. The compiler makes it from `GetNamed`: the length of an array or a string is not in a shape.
    GetLength { dst: Reg, obj: Reg },
    GetIndexed { dst: Reg, obj: Reg, key: Reg },
    SetIndexed { obj: Reg, key: Reg, src: Reg },
    /// `a: 1` in an object literal: define an own property. Do not call a setter.
    DefineNamed { obj: Reg, name: Atom, src: Reg },
    DefineIndexed { obj: Reg, key: Reg, src: Reg },
    /// `flags` are the attributes of the property. This instruction also sets `name` and `[[HomeObject]]` of a function.
    DefineMethod { obj: Reg, key: Reg, func: Reg, flags: u8 },
    DefineGetter { obj: Reg, key: Reg, func: Reg, flags: u8 },
    DefineSetter { obj: Reg, key: Reg, func: Reg, flags: u8 },
    /// Set `name` of an anonymous function that is assigned to a name. `key` is the value of the property key.
    SetFuncName { func: Reg, key: Reg },
    SetProto { obj: Reg, src: Reg },
    /// Object spread `{...src}`.
    CopyProps { obj: Reg, src: Reg },
    /// Destructuring rest `{a, ...rest}`: copy the properties of `src` to the new object `dst`. Skip the keys in the `excluded` array.
    CopyRest { dst: Reg, src: Reg, excluded: Reg },
    DeleteNamed { dst: Reg, obj: Reg, name: Atom },
    DeleteIndexed { dst: Reg, obj: Reg, key: Reg },
    /// `dst` = the prototype of the home object of the function (the base of `super.x`).
    SuperBase { dst: Reg },
    /// `super[key]` with the base from `SuperBase`. The instruction converts `key` to a property key.
    GetSuper { dst: Reg, base: Reg, key: Reg, this: Reg },
    SetSuper { base: Reg, key: Reg, this: Reg, src: Reg },

    // Calls. `base` is the called function. `base+1` is `this`. `argc` arguments follow.
    Call { dst: Reg, base: Reg, argc: u16 },
    /// `base` is the constructor. `base+1` is not used. The arguments follow.
    New { dst: Reg, base: Reg, argc: u16 },
    CallSpread { dst: Reg, callee: Reg, this: Reg, args: Reg },
    NewSpread { dst: Reg, callee: Reg, args: Reg },
    /// `super(...)`: `args` is the array of arguments. The result is the new `this`.
    SuperCall { dst: Reg, args: Reg },
    /// `eval(...)`: `base`, `base+1` and the arguments are as for `Call`. If the called value is the built-in `eval`,
    /// run the source as a direct eval with the scope chain that `eval_sites[idx]` describes. If not, call it.
    DirectEval { dst: Reg, base: Reg, argc: u16, idx: u32 },
    /// `eval(...args)` with a spread: `args` is the array of arguments.
    DirectEvalSpread { dst: Reg, base: Reg, args: Reg, idx: u32 },
    /// `super(...)` in an arrow function or in eval code. `func` is the derived constructor. `func+1` is `new.target`.
    SuperCallIn { dst: Reg, args: Reg, func: Reg },
    /// Run the field initializers of the constructor `func` on `this_reg`.
    InitFieldsOf { this_reg: Reg, func: Reg },
    Return { src: Reg },
    /// Return from a derived-class constructor: if `src` is an object, return it. If `src` is `undefined`, return `this_reg` (it must be initialized).
    ReturnDerived { src: Reg, this_reg: Reg },

    // Exceptions.
    PushHandler { target: u32, dst: Reg },
    PopHandler,

    // Functions and classes.
    Closure { dst: Reg, idx: u32 },
    /// `Closure` for a method of a class or of an object literal. In the bindings of a host, `dst` can get a later
    /// value (`later.rs`): the next `DefineMethod`, `DefineGetter`, or `DefineSetter` is the only reader of `dst`.
    LaterClosure { dst: Reg, idx: u32 },
    /// Create a class: `ctor` is the closure of the constructor. `parent` is the parent class (a hole when there is no `extends`).
    /// Result: the prototype chain of `ctor` is set. `proto` = the prototype object.
    ClassSetup { ctor: Reg, parent: Reg, proto: Reg },
    /// Record the field initializer function `func` on the constructor `ctor`.
    SetFields { ctor: Reg, func: Reg },
    /// Call the decorators of a class definition. See `builtins::decorators::apply`. `derived`: the class has
    /// `extends`. Result: `class` = the class that the class decorators give, `elements` = the extra initializers
    /// of the static methods, `class_decorators` = the extra initializers of the class.
    ApplyDecorators { elements: Reg, class: Reg, class_decorators: Reg, derived: bool },
    /// Call each function of the array `list` with `this`.
    RunInitializers { list: Reg, this: Reg },
    /// The initializers of the decorators of a static field. `done` false: give `value` to the initializers, and put
    /// the result in `value`. `done` true: run the extra initializers. `slot`: see `builtins::decorators::apply`.
    FieldInitializers { slot: Reg, this: Reg, value: Reg, done: bool },
    /// Run the field initializers of the current constructor on `this_reg`.
    InitFields { this_reg: Reg },
    /// `unmapped` is true for a strict function and for a function with parameters that are not simple.
    CreateArguments { dst: Reg, unmapped: bool },
    CreateRest { dst: Reg, start: u16 },

    // Generators.
    /// After all arguments of a generator function are ready: create the generator object, store the frame in it, and return the object to the caller.
    GenStart,
    /// Yield `src` and store the frame in the generator. After resume: `dst` is the sent value. `dst+1` is the resume mode
    /// (0 is next, 1 is return, 2 is throw). `kind`: 0 is a yield; 1 is a yield of a result object
    /// (do not wrap it again); 2 is an await.
    Yield { dst: Reg, src: Reg, kind: u8 },
    /// `yield*` in an async generator, first half. In: `val` is the received value, `val+1` is the resume mode.
    /// Call next, throw, or return of the inner iterator. Out: `val` is the call result and `val+1` is 0.
    /// If the mode is return and there is no return method: `val` stays and `val+1` is 2.
    YieldStarCall { iter: Reg, val: Reg },
    /// `yield*` in an async generator, second half. In: `val` is the awaited result, `smode` is the mode of the call.
    /// Out `val+1`: 0 is "yield `val`" (the value of the result), 1 is "the inner iterator is done, `val` is its value",
    /// 2 is "return `val`".
    YieldStarCheck { val: Reg, smode: Reg },
    /// Get the async iterator of `src`. If there is none, wrap the sync iterator.
    GetAsyncIterator { iter: Reg, src: Reg },
    /// Call next of the iterator. `dst` gets the result (a promise, usually).
    IterCallNext { dst: Reg, iter: Reg },
    /// Read an awaited iterator result. If it is done, jump to `done`. If not, `dst` gets the value.
    IterUnpack { dst: Reg, src: Reg, done: u32 },
    /// Start to close an async iterator: call its return method. `dst` gets the result.
    /// Jump to `skip` if there is no return method, or, with `suppress`, if an error occurs.
    IterCloseAsyncStart { dst: Reg, iter: Reg, skip: u32, suppress: bool },
    ThrowIfNotObject { src: Reg },

    // Private names.
    /// Create the private name of one class evaluation. `atom` is its description (`#x`).
    NewPrivateName { dst: Reg, atom: Atom },
    GetPrivate { dst: Reg, obj: Reg, key: Reg },
    SetPrivate { obj: Reg, key: Reg, src: Reg },
    /// `kind`: 0 is a field, 1 is a method, 2 is a getter, 3 is a setter.
    DefinePrivate { obj: Reg, key: Reg, src: Reg, kind: u8 },
    /// `#x in obj`.
    HasPrivate { dst: Reg, obj: Reg, key: Reg },
    /// After a yield, check the resume mode: for next, jump to `target`. For throw, throw `val`. For return, continue (the return code follows).
    JmpResumeNext { val: Reg, target: u32 },
    /// One step of `yield*`. On entry, `val` is the sent value and `val+1` is the resume mode.
    /// On exit, `val+1` is: 0 = yield `val` (a result object). 1 = the inner iterator is finished and `val` is its value. 2 = return `val`.
    YieldStarStep { iter: Reg, val: Reg },

    // Iteration.
    /// `dst` = the state object of for-in.
    ForInPrep { dst: Reg, src: Reg },
    /// Get the next key and put it in `dst`. If there are no more keys, jump to `done`.
    ForInNext { dst: Reg, iter: Reg, done: u32 },
    /// `iter` = the iterator. `iter+1` = its `next` method.
    GetIterator { iter: Reg, src: Reg },
    /// Get the next value and put it in `dst`. If the iterator is finished, jump to `done`.
    IterNext { dst: Reg, iter: Reg, done: u32 },
    /// Call `return` of the iterator. With `suppress`, ignore the error that it throws (an error is already in flight).
    IterClose { iter: Reg, suppress: bool },
    /// `import(spec)`. `spec + 1` is the options argument when `has_options` is set. The referrer is the
    /// name of the function that runs (`FunctionProto::referrer`).
    ImportCall { dst: Reg, spec: Reg, has_options: bool, phase: crate::ast::ImportPhase },
    /// `import.meta` of the module whose name is the name of the function that runs (`FunctionProto::referrer`).
    ImportMeta { dst: Reg },
    /// A `using` declaration: add the value `src` to the array of resources `stack`. With `is_await`, the declaration is `await using`.
    UsingAdd { stack: Reg, src: Reg, is_await: bool },
    /// DisposeResources. `base` is the array of resources, `base+1` the error in flight (or a hole), `base+2` the flags,
    /// `base+3` the error of the last await (or a hole). Dispose resources until one needs an await: then `val` gets the
    /// value to await, and the next instruction runs. When no resource remains: throw the error, or jump to `done`.
    DisposeStep { base: Reg, val: Reg, done: u32 },
    /// Template object: the two arrays `cooked` and `raw`. It is created only once for each site and stored in `templates[idx]` of the function.
    GetTemplate { dst: Reg, cooked: Reg, raw: Reg, idx: u32 },
}

impl Instr {
    /// Change each `Atom` of the instruction with `map` (`thread_code.rs`). The match has no `_` arm: a new variant
    /// must be in one of its arms, and a new variant with an `Atom` must change it.
    pub(crate) fn map_atoms(&mut self, map: &mut impl FnMut(Atom) -> Atom) {
        match self {
            Instr::LoadStr { atom, .. } | Instr::NewPrivateName { atom, .. } => *atom = map(*atom),
            Instr::CheckTdz { name, .. } | Instr::WithHas { name, .. } | Instr::DynHas { name, .. } |
            Instr::DynGet { name, .. } | Instr::DynSet { name, .. } | Instr::DeclEvalVar { name, .. } |
            Instr::SetEvalVar { name, .. } | Instr::EvalGlobalCheck { name, .. } |
            Instr::DeclEvalGlobalVar { name, .. } | Instr::DeclEvalGlobalFunc { name, .. } |
            Instr::EvalGlobalAnnexB { name, .. } | Instr::GetGlobal { name, .. } | Instr::SetGlobal { name, .. } |
            Instr::HasGlobal { name, .. } | Instr::SetGlobalChecked { name, .. } | Instr::TypeofGlobal { name, .. } |
            Instr::DeleteGlobal { name, .. } | Instr::DeclGlobalVar { name, .. } | Instr::DeclGlobalFunc { name, .. } |
            Instr::DeclGlobalLex { name, .. } | Instr::InitGlobalLex { name, .. } | Instr::GetNamed { name, .. } |
            Instr::SetNamed { name, .. } | Instr::DefineNamed { name, .. } | Instr::DeleteNamed { name, .. } => *name = map(*name),
            Instr::ThrowError { msg, .. } => *msg = map(*msg),
            Instr::Nop | Instr::Move { .. } | Instr::LoadInt { .. } | Instr::LoadNum { .. } |
            Instr::LoadBigInt { .. } | Instr::NewRegExp { .. } | Instr::LoadUndef { .. } | Instr::LoadNull { .. } |
            Instr::LoadBool { .. } | Instr::LoadEmpty { .. } | Instr::LoadThis { .. } | Instr::LoadNewTarget { .. } |
            Instr::LoadCallee { .. } | Instr::MakeBox { .. } | Instr::CopyBox { .. } | Instr::GetBox { .. } |
            Instr::SetBox { .. } | Instr::GetUpval { .. } | Instr::SetUpval { .. } | Instr::Throw { .. } |
            Instr::ThrowIfNotEmpty { .. } | Instr::SetHome { .. } | Instr::ToObject { .. } |
            Instr::NewScopeObject { .. } | Instr::MapArgument { .. } | Instr::Bin { .. } | Instr::Neg { .. } |
            Instr::ToNumber { .. } | Instr::ToNumeric { .. } | Instr::Not { .. } | Instr::BitNot { .. } |
            Instr::Typeof { .. } | Instr::Inc { .. } | Instr::Dec { .. } | Instr::ToString { .. } |
            Instr::ToPropertyKey { .. } | Instr::RequireCoercible { .. } | Instr::KeyOnce { .. } | Instr::Jmp { .. } |
            Instr::JmpTrue { .. } | Instr::JmpFalse { .. } | Instr::CmpJmpFalse { .. } | Instr::CmpJmpFalseI { .. } |
            Instr::BinI { .. } | Instr::JmpNullish { .. } | Instr::JmpNotUndef { .. } | Instr::NewObject { .. } |
            Instr::NewArray { .. } | Instr::ArrayPush { .. } | Instr::ArrayPushHole { .. } |
            Instr::ArraySpread { .. } | Instr::GetLength { .. } | Instr::GetIndexed { .. } | Instr::SetIndexed { .. } |
            Instr::DefineIndexed { .. } | Instr::DefineMethod { .. } | Instr::DefineGetter { .. } |
            Instr::DefineSetter { .. } | Instr::SetFuncName { .. } | Instr::SetProto { .. } | Instr::CopyProps { .. } |
            Instr::CopyRest { .. } | Instr::DeleteIndexed { .. } | Instr::SuperBase { .. } | Instr::GetSuper { .. } |
            Instr::SetSuper { .. } | Instr::Call { .. } | Instr::New { .. } | Instr::CallSpread { .. } |
            Instr::NewSpread { .. } | Instr::SuperCall { .. } | Instr::DirectEval { .. } |
            Instr::DirectEvalSpread { .. } | Instr::SuperCallIn { .. } | Instr::InitFieldsOf { .. } |
            Instr::Return { .. } | Instr::ReturnDerived { .. } | Instr::PushHandler { .. } | Instr::PopHandler |
            Instr::Closure { .. } | Instr::LaterClosure { .. } | Instr::ClassSetup { .. } | Instr::SetFields { .. } |
            Instr::ApplyDecorators { .. } | Instr::RunInitializers { .. } | Instr::FieldInitializers { .. } |
            Instr::InitFields { .. } | Instr::CreateArguments { .. } | Instr::CreateRest { .. } | Instr::GenStart |
            Instr::Yield { .. } | Instr::YieldStarCall { .. } | Instr::YieldStarCheck { .. } |
            Instr::GetAsyncIterator { .. } | Instr::IterCallNext { .. } | Instr::IterUnpack { .. } |
            Instr::IterCloseAsyncStart { .. } | Instr::ThrowIfNotObject { .. } | Instr::GetPrivate { .. } |
            Instr::SetPrivate { .. } | Instr::DefinePrivate { .. } | Instr::HasPrivate { .. } |
            Instr::JmpResumeNext { .. } | Instr::YieldStarStep { .. } | Instr::ForInPrep { .. } |
            Instr::ForInNext { .. } | Instr::GetIterator { .. } | Instr::IterNext { .. } | Instr::IterClose { .. } |
            Instr::ImportCall { .. } | Instr::ImportMeta { .. } | Instr::UsingAdd { .. } | Instr::DisposeStep { .. } |
            Instr::GetTemplate { .. } => {}
        }
    }
}

/// Where the closure gets its N-th box.
#[derive(Debug, Clone, Copy)]
pub struct UpvalDesc {
    /// True: the box in register `index` of the outer function. False: the `index`-th box of the outer function itself.
    pub from_local: bool,
    pub index: u16,
}

impl Drop for FunctionProto {
    /// Free the inner functions with a list of work, not with recursion. The nesting of functions has only the
    /// limit of the parser, and a collection can free a function when the stack is almost full.
    fn drop(&mut self) {
        self.origin.uncount(self.bytes);
        let mut work = std::mem::take(&mut self.protos).into_vec();
        work.extend(self.later.take().and_then(|l| l.into_code()));
        while let Some(p) = work.pop() {
            if let Ok(mut p) = Rc::try_unwrap(p) {
                work.extend(std::mem::take(&mut p.protos));
                work.extend(p.later.take().and_then(|l| l.into_code()));
            }
        }
    }
}

/// The source text of a compilation. All its functions share it.
#[derive(Clone, Debug)]
pub enum SourceText {
    Heap(Rc<str>),
    /// A text of the program of the host. It is not in the heap, and the count does not have it.
    Static(&'static str),
}

impl std::ops::Deref for SourceText {
    type Target = str;
    fn deref(&self) -> &str {
        match self {
            SourceText::Heap(s) => s,
            SourceText::Static(s) => s,
        }
    }
}

impl SourceText {
    /// The bytes of the text in the heap.
    pub(crate) fn heap_bytes(&self) -> usize {
        match self {
            SourceText::Heap(s) => s.len(),
            SourceText::Static(_) => 0,
        }
    }
}

impl From<&str> for SourceText {
    fn from(s: &str) -> SourceText {
        SourceText::Heap(Rc::from(s))
    }
}

/// The compiled form of a function. The realms of an engine can share it (`Vm::eval_shared_trusted_script`):
/// nothing in it belongs to one realm.
#[derive(Debug)]
pub struct FunctionProto {
    pub code: Box<[Instr]>,
    /// The inline cache cells of the instructions. See `ic.rs`. The interpreter changes them while the function runs.
    pub caches: Box<[std::cell::Cell<crate::ic::IcEntry>]>,
    pub nums: Box<[f64]>,
    /// The constants that few functions have.
    pub rare: Option<Box<RareConstants>>,
    pub protos: Box<[Rc<FunctionProto>]>,
    pub upvals: Box<[UpvalDesc]>,
    pub nregs: u16,
    pub nparams: u16,
    /// The value of the `length` property.
    pub length: u16,
    pub name: Atom,
    pub strict: bool,
    /// The function is trusted code: the host compiled it with `Vm::eval_trusted_script`.
    /// See docs/js-engine-design.md, section 2c.
    pub trusted: bool,
    pub is_arrow: bool,
    pub is_generator: bool,
    pub is_async: bool,
    /// Whether `new` is allowed.
    pub is_ctor: bool,
    /// It is a class constructor: a call without `new` throws TypeError.
    pub is_class_ctor: bool,
    pub is_derived: bool,
    /// At call time, keep a separate copy of all arguments (the function uses `arguments` or a rest parameter).
    pub needs_args: bool,
    /// The call puts the count of the actual arguments into this register. The function reads `arguments.length`
    /// and uses `arguments` for nothing else, so it has no arguments object (`scope::arguments_only_length`).
    pub argc_reg: Option<Reg>,
    /// The place of the function in the source text (`Origin::source`).
    pub span: (u32, u32),
    /// The number of cache slots for template objects.
    pub ntemplates: u32,
    /// The number of this function in the whole process. The cache of template objects uses it as the key.
    pub id: u32,
    /// The position table: for an instruction, the position in the source text of the code that made it.
    /// It is a list of pairs: the difference of the instruction index, and the difference of the position.
    /// Each number is a variable-length integer. Only an error report reads the table.
    pub positions: Box<[u8]>,
    /// The source text and its file. All functions of one compilation share it.
    pub origin: Rc<Origin>,
    /// The function has no code: the first call compiles it (docs/js-engine-design.md, section 5, "Functions that
    /// compile at the first call"). `code`, `caches`, `nums`, `rare`, `protos`, `positions`, `nregs`, `needs_args`,
    /// and `argc_reg` have no value then.
    pub later: Option<Box<crate::compiler::LaterCode>>,
    /// The bytes that this function holds, without the source text and without the functions in `protos`.
    /// The heap counts them while this function lives (`Origin::count`).
    pub bytes: usize,
}

/// The constants of `FunctionProto::rare`.
#[derive(Debug, Default)]
pub struct RareConstants {
    /// The values of the BigInt literals.
    pub bigints: Vec<Rc<crate::bigint::BigInt>>,
    /// The regular expression literals. The parser compiled each pattern one time.
    pub regexps: Vec<crate::builtins::regexp::RegExpData>,
    /// The direct `eval` call sites of this function. `DirectEval` refers to them.
    pub eval_sites: Vec<Rc<crate::compiler::EvalSite>>,
}

impl RareConstants {
    /// The bytes of the constants. 0 if there is no constant.
    pub(crate) fn bytes(&self) -> usize {
        if self.bigints.is_empty() && self.regexps.is_empty() && self.eval_sites.is_empty() {
            return 0;
        }
        std::mem::size_of::<RareConstants>()
            + self.bigints.iter().map(|b| 32 + b.len() * 4).sum::<usize>()
            + self.regexps.iter().map(|r| std::mem::size_of_val(r) + r.bytes()).sum::<usize>()
            + self.eval_sites.len() * 64
    }
}

/// The counters of the bytes of code of a heap (`Heap::code_bytes`). The count has the bytes of a function from
/// the compilation to the drop of the function. The mark phase does not read the code of each closure for the
/// count: that read was one cache miss for each closure.
#[derive(Debug, Default)]
pub struct CodeCounters {
    pub(crate) all: Rc<std::cell::Cell<usize>>,
    /// The counter of the guest account, if a guest realm compiled the code.
    pub(crate) guest: Option<Rc<std::cell::Cell<usize>>>,
}

/// Which functions of a source text compile at their first call, and how the parser reads such a function again
/// (docs/js-engine-design.md, section 5, "Functions that compile at the first call").
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Later {
    /// None: all functions compile at once.
    Never,
    /// The functions in a function of a shared text of the host. The parser does not read their bodies before that.
    Host,
    /// The functions of a script. The parser read them in full.
    Script,
    /// The functions of a module. The parser read them in full.
    Module,
}

/// The source text of one compilation, and where it is in its file.
#[derive(Debug)]
pub struct Origin {
    /// Source text. `toString` uses it.
    pub source: SourceText,
    /// The name of the script or module of the source text.
    /// Code that `eval` or `Function` compiles while a function of the text runs gets the same name.
    pub referrer: Rc<str>,
    /// The number of lines in the file before the first line of the source text. An inline script of an
    /// HTML document has the line of its element here.
    pub line: u32,
    /// The number of UTF-16 code units in the file before the first character of the source text, in its line.
    pub column: u32,
    /// The source text is the argument of `eval` or of the Function constructor.
    pub is_eval: bool,
    /// Which functions of the text compile at their first call.
    pub(crate) later: Later,
    /// See `ast::Program::regexps`.
    pub(crate) regexps: Box<[u32]>,
    /// The offset of the start of each line. The first report that needs a line number makes the list.
    line_starts: std::cell::OnceCell<Box<[u32]>>,
    /// The number of UTF-16 code units before each block of `UNITS_BLOCK` bytes of the source text. A column
    /// needs it: a file that a tool made small has one line of many thousand characters, and a page can read
    /// the stack of an error many times.
    units: std::cell::OnceCell<Box<[u32]>>,
    /// The heap counts the bytes of the functions, and the bytes of the source text one time while a function
    /// of the compilation lives.
    counters: CodeCounters,
}

impl Drop for Origin {
    fn drop(&mut self) {
        self.uncount(self.source.heap_bytes() + std::mem::size_of_val(&self.regexps[..]));
    }
}

/// The number of bytes of the source text for one item of `Origin::units`.
const UNITS_BLOCK: usize = 256;

/// The number of UTF-16 code units of the characters that start in `bytes`.
fn utf16_units(bytes: &[u8]) -> u32 {
    // A byte that continues a character is 10xxxxxx. A character of 4 bytes has 2 code units.
    bytes.iter().map(|b| if b & 0xC0 == 0x80 { 0 } else if *b >= 0xF0 { 2 } else { 1 }).sum()
}

impl Origin {
    /// `at`: the lines and the UTF-16 code units before the text, and whether it is the text of an `eval`.
    pub fn new(source: SourceText, referrer: Rc<str>, at: (u32, u32, bool), counters: CodeCounters) -> Origin {
        let o = Origin { source, referrer, line: at.0, column: at.1, is_eval: at.2, later: Later::Never, regexps: Default::default(), line_starts: Default::default(), units: Default::default(), counters };
        o.count(o.source.heap_bytes());
        o
    }

    /// The code of the text counts for the guest account.
    pub(crate) fn of_guest(&self) -> bool {
        self.counters.guest.is_some()
    }

    /// Adds the bytes of code to the count of the heap.
    pub(crate) fn count(&self, bytes: usize) {
        for c in [Some(&self.counters.all), self.counters.guest.as_ref()].into_iter().flatten() {
            c.set(c.get() + bytes);
        }
    }

    fn uncount(&self, bytes: usize) {
        for c in [Some(&self.counters.all), self.counters.guest.as_ref()].into_iter().flatten() {
            c.set(c.get() - bytes);
        }
    }

    /// The line and the column of the byte `offset` of the text. Both start at 1. The column counts UTF-16 code units.
    pub fn line_col(&self, offset: u32) -> (u32, u32) {
        let source: &str = &self.source;
        let starts = self.line_starts.get_or_init(|| {
            let mut v = vec![0u32];
            let b = source.as_bytes();
            let mut i = 0;
            while i < b.len() {
                // The line terminators of ECMAScript: LF, CR, CR LF, U+2028, U+2029.
                let n = match b[i] {
                    b'\n' => 1,
                    b'\r' if b.get(i + 1) == Some(&b'\n') => 2,
                    b'\r' => 1,
                    0xE2 if b.get(i + 1) == Some(&0x80) && matches!(b.get(i + 2), Some(0xA8 | 0xA9)) => 3,
                    _ => 0,
                };
                if n > 0 {
                    v.push((i + n) as u32);
                }
                i += n.max(1);
            }
            v.into()
        });
        let offset = offset.min(source.len() as u32);
        let line = starts.partition_point(|s| *s <= offset) - 1;
        let start = starts[line] as usize;
        let mut end = offset as usize;
        while !source.is_char_boundary(end) {
            end -= 1;
        }
        let units = self.units.get_or_init(|| {
            let mut total = 0;
            let before_block = |block| {
                let before = total;
                total += utf16_units(block);
                before
            };
            source.as_bytes().chunks(UNITS_BLOCK).map(before_block).collect()
        });
        // The code units before a byte offset: the count of its block, and the characters of the block before it.
        let before = |at: usize| {
            let block = at / UNITS_BLOCK;
            units.get(block).copied().unwrap_or(0) + utf16_units(&source.as_bytes()[(block * UNITS_BLOCK).min(at)..at])
        };
        let col = before(end) - before(start);
        let first = if line == 0 { self.column } else { 0 };
        (self.line + line as u32 + 1, first + col + 1)
    }
}

/// Make the position table of a function from the pairs (instruction index, position). The indexes do not decrease.
pub fn encode_positions(pairs: &[(u32, u32)]) -> Box<[u8]> {
    fn put(out: &mut Vec<u8>, mut v: u32) {
        while v >= 0x80 {
            out.push(v as u8 | 0x80);
            v >>= 7;
        }
        out.push(v as u8);
    }
    let mut out = Vec::with_capacity(pairs.len() * 2);
    let (mut pc, mut pos) = (0u32, 0u32);
    for &(p, at) in pairs {
        put(&mut out, p.saturating_sub(pc));
        let d = at as i64 - pos as i64;
        put(&mut out, ((d << 1) ^ (d >> 63)) as u32);
        pc = p.max(pc);
        pos = at;
    }
    out.into()
}

/// Read a position table: the position of the code of the instruction `pc`.
pub fn lookup_position(table: &[u8], pc: u32) -> Option<u32> {
        let mut bytes = table.iter();
        let mut get = || {
            let (mut v, mut shift) = (0u32, 0);
            loop {
                let b = *bytes.next()?;
                v |= ((b & 0x7F) as u32) << shift;
                if b < 0x80 {
                    return Some(v);
                }
                shift += 7;
            }
        };
        let (mut at, mut pos, mut found) = (0u32, 0u32, None);
        while let (Some(d), Some(z)) = (get(), get()) {
            at += d;
            if at > pc {
                break;
            }
            pos = (pos as i64 + ((z >> 1) as i64 ^ -((z & 1) as i64))) as u32;
            found = Some(pos);
        }
        found
}

impl FunctionProto {
    /// The bytes that a function with these parts holds (`FunctionProto::bytes`), without its `LaterCode`. The
    /// arguments are the numbers of the instructions, the cache entries, the numbers, the bytes of the rare
    /// constants, the inner functions, the upvalues, and the bytes of the position table.
    pub(crate) fn bytes_of(code: usize, caches: usize, nums: usize, rare: usize, protos: usize, upvals: usize, positions: usize) -> usize {
        std::mem::size_of::<FunctionProto>()
            + code * std::mem::size_of::<Instr>()
            + caches * std::mem::size_of::<std::cell::Cell<crate::ic::IcEntry>>()
            + nums * 8
            + rare
            + protos * 8
            + upvals * std::mem::size_of::<UpvalDesc>()
            + positions
    }

    /// The position in the source text of the code of the instruction `pc`.
    pub fn position(&self, pc: u32) -> u32 {
        lookup_position(&self.positions, pc).unwrap_or(self.span.0)
    }

    /// The line and the column of the instruction `pc`. Both start at 1.
    pub fn line_col(&self, pc: u32) -> (u32, u32) {
        self.origin.line_col(self.position(pc))
    }
}

/// One function call in the stack of an error: the function, and the index of the instruction after the one that ran.
#[derive(Debug, Clone)]
pub struct TraceFrame {
    pub proto: Rc<FunctionProto>,
    pub pc: u32,
}

/// What an Error object records when the engine makes it.
#[derive(Debug, Default)]
pub struct ErrorData {
    /// The calls that were active, the innermost first.
    pub frames: Box<[TraceFrame]>,
    /// A SyntaxError of a script of the host: the name of the script, the line, and the column of the error.
    pub site: Option<(Rc<str>, u32, u32)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_column_counts_utf16_code_units_in_a_long_line() {
        // A line of more than one block, with characters of 1, 2, 3, and 4 bytes.
        let line: String = "aé中𝒳".repeat(200);
        let source = format!("first\n{line}\nlast");
        let origin = Origin::new(source.as_str().into(), "".into(), (0, 0, false), Default::default());
        for (at, c) in line.char_indices() {
            let want = line[..at].encode_utf16().count() as u32 + 1;
            assert_eq!(origin.line_col((6 + at) as u32), (2, want), "{c} at {at}");
        }
        assert_eq!(origin.line_col(source.len() as u32), (3, 5));
        assert_eq!(origin.line_col(0), (1, 1));
        // An offset in a character gives the column of the character.
        assert_eq!(origin.line_col(8), origin.line_col(7));
    }

    #[test]
    fn an_instruction_is_12_bytes() {
        // The interpreter reads one instruction for each step. A larger instruction makes all code slower.
        assert_eq!(std::mem::size_of::<Instr>(), 12);
    }

    #[test]
    fn a_line_and_a_column_start_at_1() {
        let src = "a\nbc\r\n\u{10000}d\u{2028}e";
        let o = Origin::new(src.into(), "".into(), (0, 0, false), Default::default());
        assert_eq!(o.line_col(0), (1, 1));
        assert_eq!(o.line_col(3), (2, 2));
        assert_eq!(o.line_col(10), (3, 3));
        assert_eq!(o.line_col(14), (4, 1));
        // An inline script: the element is on line 8, and the text starts after 20 code units.
        let o = Origin::new(src.into(), "".into(), (7, 20, false), Default::default());
        assert_eq!(o.line_col(1), (8, 22));
        assert_eq!(o.line_col(2), (9, 1));
    }

    #[test]
    fn the_position_table_gives_the_last_entry_before_an_instruction() {
        let table = encode_positions(&[(0, 500), (3, 20), (3, 700), (10, 0)]);
        let f = |pc| lookup_position(&table, pc);
        assert_eq!((f(0), f(2), f(3), f(9), f(10), f(99)), (Some(500), Some(500), Some(700), Some(700), Some(0), Some(0)));
        assert_eq!(lookup_position(&encode_positions(&[(2, 9)]), 1), None);
    }
}
