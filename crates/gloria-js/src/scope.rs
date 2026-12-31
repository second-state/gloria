//! Two small analyses before compilation:
//! - Which names in a function an inner function mentions (these variables go into boxes).
//! - Which names a function body declares with `var`.

use std::collections::HashSet;
use std::rc::Rc;

use crate::ast::*;

/// The name of `this` when it is treated as a variable.
pub const THIS: &str = "%this";
/// The name of `new.target` when it is treated as a variable.
pub const NEW_TARGET: &str = "%nt";
/// A marker in the set of captured names: the function, or a function in it, contains a direct `eval`.
pub const EVAL_ANY: &str = "%eval";
/// A marker in the set of captured names: the function itself (not an inner function) contains a direct `eval`.
pub const EVAL_OWN: &str = "%evalown";
/// The name of the hidden variable that holds the active derived constructor. `super()` in an arrow function or in eval code reads it.
pub const ACTIVE_FN: &str = "%fn";

pub trait Visitor {
    fn ident(&mut self, _name: &Name) {}
    fn this(&mut self) {}
    fn new_target(&mut self) {}
    /// A direct `eval` call is found.
    fn direct_eval(&mut self) {}
    /// An inner function is found. The implementation decides whether to enter it (call `walk_function`).
    fn func(&mut self, f: &Rc<Function>);
    /// Names declared with `var`.
    fn var_name(&mut self, _name: &Name) {}
    /// Function declarations in blocks (not at the top level of the function body).
    fn block_func(&mut self, _name: &Name) {}
    /// An expression, before its parts. If the result is false, the walk does not go into its parts.
    fn expr(&mut self, _e: &Expr) -> bool {
        true
    }
    /// An expression that is the target of an assignment (in a pattern), before the walk goes into it.
    fn target(&mut self, _e: &Expr) {}
    /// A `with` statement is found.
    fn with(&mut self) {}
}

thread_local! {
    /// A function of this module did not read all of a tree, because the stack was low (`guard`).
    static TOO_DEEP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The stack is low: the caller must not go deeper into the tree. The functions that read the tree have no error
/// result. Thus this function records the event, and the compiler reads the record with `take_too_deep`.
pub(crate) fn too_deep() -> bool {
    let low = crate::guard::stack_low();
    if low {
        TOO_DEEP.with(|t| t.set(true));
    }
    low
}

/// Read and clear the record of `too_deep`. If it is true, the results of this module are not complete.
pub(crate) fn take_too_deep() -> bool {
    TOO_DEEP.with(|t| t.replace(false))
}

pub fn walk_function(v: &mut dyn Visitor, f: &Function) {
    if let Some(n) = &f.name {
        v.ident(n);
    }
    for p in &f.params {
        walk_pattern(v, &p.target, false);
        if let Some(d) = &p.default {
            walk_expr(v, d);
        }
    }
    if let Some(r) = &f.rest {
        walk_pattern(v, r, false);
    }
    walk_stmts(v, &f.body);
}

pub fn walk_stmts(v: &mut dyn Visitor, stmts: &[Stmt]) {
    for s in stmts {
        walk_stmt(v, s);
    }
}

fn walk_var_decl(v: &mut dyn Visitor, d: &VarDecl) {
    for decl in &d.decls {
        walk_pattern(v, &decl.target, d.kind == VarKind::Var);
        if let Some(i) = &decl.init {
            walk_expr(v, i);
        }
    }
}

fn walk_for_target(v: &mut dyn Visitor, t: &ForTarget) {
    match t {
        ForTarget::Decl { kind, target, init } => {
            walk_pattern(v, target, *kind == VarKind::Var);
            if let Some(i) = init {
                walk_expr(v, i);
            }
        }
        ForTarget::Pattern(p) => walk_pattern(v, p, false),
    }
}

pub fn walk_stmt(v: &mut dyn Visitor, s: &Stmt) {
    if too_deep() {
        return;
    }
    match s {
        Stmt::Empty | Stmt::Pos(_) | Stmt::Debugger | Stmt::Break(_) | Stmt::Continue(_) => {}
        Stmt::Expr(e) | Stmt::Throw(e) => walk_expr(v, e),
        Stmt::Block(b) => walk_stmts(v, b),
        Stmt::VarDecl(d) => walk_var_decl(v, d),
        Stmt::Function(f) => {
            if let Some(n) = &f.name {
                v.ident(n);
                v.block_func(n);
            }
            v.func(f);
        }
        Stmt::Class(c) => walk_class(v, c),
        Stmt::If { test, cons, alt } => {
            walk_expr(v, test);
            walk_stmt(v, cons);
            if let Some(a) = alt {
                walk_stmt(v, a);
            }
        }
        Stmt::For { init, test, update, body } => {
            match init {
                Some(ForInit::VarDecl(d)) => walk_var_decl(v, d),
                Some(ForInit::Expr(e)) => walk_expr(v, e),
                None => {}
            }
            if let Some(e) = test {
                walk_expr(v, e);
            }
            if let Some(e) = update {
                walk_expr(v, e);
            }
            walk_stmt(v, body);
        }
        Stmt::ForIn { left, right, body } | Stmt::ForOf { left, right, body, .. } => {
            walk_for_target(v, left);
            walk_expr(v, right);
            walk_stmt(v, body);
        }
        Stmt::While { test, body } | Stmt::DoWhile { body, test } => {
            walk_expr(v, test);
            walk_stmt(v, body);
        }
        Stmt::Return(e) => {
            if let Some(e) = e {
                walk_expr(v, e);
            }
        }
        Stmt::Try { block, handler, finalizer } => {
            walk_stmts(v, block);
            if let Some(h) = handler {
                if let Some(p) = &h.param {
                    walk_pattern(v, p, false);
                }
                walk_stmts(v, &h.body);
            }
            if let Some(f) = finalizer {
                walk_stmts(v, f);
            }
        }
        Stmt::Switch { disc, cases } => {
            walk_expr(v, disc);
            for c in cases {
                if let Some(t) = &c.test {
                    walk_expr(v, t);
                }
                walk_stmts(v, &c.body);
            }
        }
        Stmt::Labeled { body, .. } => walk_stmt(v, body),
        Stmt::With { object, body } => {
            v.with();
            walk_expr(v, object);
            walk_stmt(v, body);
        }
    }
}

pub fn walk_pattern(v: &mut dyn Visitor, p: &Pattern, is_var: bool) {
    if too_deep() {
        return;
    }
    match p {
        Pattern::Ident(n) => {
            v.ident(n);
            if is_var {
                v.var_name(n);
            }
        }
        Pattern::Expr(e) => {
            v.target(e);
            walk_expr(v, e)
        }
        Pattern::Array { elems, rest } => {
            for e in elems.iter().flatten() {
                walk_pattern(v, &e.target, is_var);
                if let Some(d) = &e.default {
                    walk_expr(v, d);
                }
            }
            if let Some(r) = rest {
                walk_pattern(v, r, is_var);
            }
        }
        Pattern::Object { props, rest } => {
            for pr in props {
                walk_prop_name(v, &pr.key);
                walk_pattern(v, &pr.target, is_var);
                if let Some(d) = &pr.default {
                    walk_expr(v, d);
                }
            }
            if let Some(r) = rest {
                walk_pattern(v, r, is_var);
            }
        }
    }
}

/// The name of the hidden variable that holds the private name `#x`.
pub fn private_var(n: &str) -> Name {
    format!("#{}", n.trim_start_matches('#')).into()
}

fn walk_prop_name(v: &mut dyn Visitor, k: &PropName) {
    if let PropName::Computed(e) = k {
        walk_expr(v, e);
    }
}

fn walk_class(v: &mut dyn Visitor, c: &Class) {
    if let Some(n) = &c.name {
        v.ident(n);
    }
    if let Some(s) = &c.super_class {
        walk_expr(v, s);
    }
    if let Some(f) = &c.constructor {
        v.func(f);
    }
    c.decorators.iter().for_each(|d| walk_expr(v, d));
    for m in &c.members {
        m.decorators.iter().for_each(|d| walk_expr(v, d));
        walk_prop_name(v, &m.key);
        match &m.kind {
            ClassMemberKind::Method(f)
            | ClassMemberKind::Getter(f)
            | ClassMemberKind::Setter(f)
            | ClassMemberKind::StaticBlock(f)
            | ClassMemberKind::Field(Some(f)) => v.func(f),
            ClassMemberKind::Field(None) => {}
            ClassMemberKind::Accessor { init, getter, setter, .. } => {
                if let Some(f) = init {
                    v.func(f);
                }
                v.func(getter);
                v.func(setter);
            }
        }
    }
}

fn walk_args(v: &mut dyn Visitor, args: &[Arg]) {
    for a in args {
        match a {
            Arg::Expr(e) | Arg::Spread(e) => walk_expr(v, e),
        }
    }
}

fn walk_member_prop(v: &mut dyn Visitor, p: &MemberProp) {
    if let MemberProp::Computed(e) = p {
        walk_expr(v, e);
    }
    if let MemberProp::Private(n) = p {
        // The private name is in a hidden variable of the class scope.
        v.ident(&private_var(n));
    }
}

pub fn walk_expr(v: &mut dyn Visitor, e: &Expr) {
    if too_deep() || !v.expr(e) {
        return;
    }
    match e {
        Expr::Num(_) | Expr::Str(_) | Expr::Bool(_) | Expr::Null | Expr::BigInt(_) | Expr::Regex { .. } | Expr::ImportMeta => {}
        Expr::Template { exprs, .. } => exprs.iter().for_each(|e| walk_expr(v, e)),
        Expr::TaggedTemplate { tag, exprs, .. } => {
            walk_expr(v, tag);
            exprs.iter().for_each(|e| walk_expr(v, e));
        }
        Expr::Ident(n) => v.ident(n),
        Expr::This => v.this(),
        Expr::NewTarget => v.new_target(),
        Expr::Array(elems) => {
            for el in elems {
                match el {
                    ArrayElem::Hole => {}
                    ArrayElem::Expr(e) | ArrayElem::Spread(e) => walk_expr(v, e),
                }
            }
        }
        Expr::Object(props) => {
            for p in props {
                match p {
                    Prop::Init { key, value, .. } => {
                        walk_prop_name(v, key);
                        walk_expr(v, value);
                    }
                    Prop::Method { key, func } | Prop::Getter { key, func } | Prop::Setter { key, func } => {
                        walk_prop_name(v, key);
                        v.func(func);
                    }
                    Prop::Spread(e) => walk_expr(v, e),
                }
            }
        }
        Expr::Function(f) => v.func(f),
        Expr::Class(c) => walk_class(v, c),
        Expr::Unary { arg, .. } | Expr::Update { arg, .. } | Expr::Await(arg) | Expr::ImportCall(arg) | Expr::OptionalChain(arg) => {
            walk_expr(v, arg)
        }
        Expr::Binary { .. } | Expr::Logical { .. } => walk_operators(v, e),
        Expr::Assign { .. } => {
            // A chain `a = b = c` is a loop: the value of each link is the next link.
            let mut x = e;
            while let Expr::Assign { target, value, .. } = x {
                walk_pattern(v, target, false);
                if !matches!(**value, Expr::Assign { .. }) {
                    walk_expr(v, value);
                } else if !too_deep() && v.expr(value) {
                    x = value;
                    continue;
                }
                break;
            }
        }
        Expr::Cond { .. } => {
            // A chain `a ? b : c ? d : e` is a loop: the third operand of each link is the next link.
            let mut x = e;
            while let Expr::Cond { test, cons, alt } = x {
                walk_expr(v, test);
                walk_expr(v, cons);
                if !matches!(**alt, Expr::Cond { .. }) {
                    walk_expr(v, alt);
                } else if v.expr(alt) {
                    x = alt;
                    continue;
                }
                break;
            }
        }
        Expr::Call { .. } | Expr::Member { .. } => {
            // A chain `a.b(c).d` is a loop: the object or the callee of each link is the link before it.
            let mut links = vec![e];
            let mut first = e;
            loop {
                if let Expr::Call { callee, optional, .. } = first {
                    if is_direct_eval(callee, *optional) {
                        v.direct_eval();
                    }
                }
                first = match first {
                    Expr::Call { callee, .. } => callee,
                    Expr::Member { object, .. } => object,
                    _ => unreachable!(),
                };
                if !matches!(first, Expr::Call { .. } | Expr::Member { .. }) {
                    walk_expr(v, first);
                    break;
                }
                if !v.expr(first) {
                    break;
                }
                links.push(first);
            }
            for link in links.iter().rev() {
                match link {
                    Expr::Call { args, .. } => walk_args(v, args),
                    Expr::Member { prop, .. } => walk_member_prop(v, prop),
                    _ => unreachable!(),
                }
            }
        }
        Expr::New { callee, args, .. } => {
            walk_expr(v, callee);
            walk_args(v, args);
        }
        Expr::SuperMember(p) => {
            v.this();
            walk_member_prop(v, p);
        }
        Expr::SuperCall(args) => {
            v.this();
            v.new_target();
            v.ident(&ACTIVE_FN.into());
            walk_args(v, args);
        }
        Expr::Seq(es) => es.iter().for_each(|e| walk_expr(v, e)),
        Expr::Yield { arg, .. } => {
            if let Some(a) = arg {
                walk_expr(v, a);
            }
        }
        Expr::PrivateIn { name, object } => {
            v.ident(&private_var(name));
            walk_expr(v, object);
        }
        Expr::ImportCallWithOptions { specifier, options } => {
            walk_expr(v, specifier);
            walk_expr(v, options);
        }
        Expr::ImportPhaseCall { specifier, options, .. } => {
            walk_expr(v, specifier);
            if let Some(o) = options {
                walk_expr(v, o);
            }
        }
    }
}

/// Walk a binary or logical expression `e`. `walk_expr` called `v.expr(e)`.
///
/// A chain is a loop, with the same order of the calls of `v` as a recursive walk. In `a + b + c`, the left side of
/// each link is the link before it. In `a ** b ** c`, the right side of each link is the next link: a list holds
/// the right sides that wait.
fn walk_operators<'e>(v: &mut dyn Visitor, e: &'e Expr) {
    // The expressions to walk. The pop takes the next one. `true`: the steps of `walk_expr` before the `match` did
    // not run for the item.
    let mut todo: Vec<(&'e Expr, bool)> = vec![(e, false)];
    while let Some((e, start)) = todo.pop() {
        let (Expr::Binary { left, right, .. } | Expr::Logical { left, right, .. }) = e else {
            walk_expr(v, e);
            continue;
        };
        if start && (too_deep() || !v.expr(e)) {
            continue;
        }
        // The right side of the outer link goes into the list first: the walk reads it last.
        todo.push((right, true));
        let mut first = &**left;
        while let Expr::Binary { left, right, .. } | Expr::Logical { left, right, .. } = first {
            if !v.expr(first) {
                break;
            }
            todo.push((right, true));
            first = left;
        }
        if !matches!(first, Expr::Binary { .. } | Expr::Logical { .. }) {
            walk_expr(v, first);
        }
    }
}

/// A call of the form `eval(...)` is a direct eval.
pub fn is_direct_eval(callee: &Expr, optional: bool) -> bool {
    !optional && matches!(callee, Expr::Ident(n) if &**n == "eval")
}

/// Eval code can use each of these names. Thus a direct eval mentions all of them.
fn eval_names(set: &mut HashSet<Name>) {
    for n in [EVAL_ANY, THIS, NEW_TARGET, ACTIVE_FN, "arguments"] {
        set.insert(n.into());
    }
}

/// The expression is `arguments.length`, without `?.`.
pub fn is_arguments_length(e: &Expr) -> bool {
    matches!(e, Expr::Member { object, prop: MemberProp::Name(p), optional: false, .. }
        if &**p == "length" && matches!(&**object, Expr::Ident(n) if &**n == "arguments"))
}

/// Find a use of `arguments` other than a read of `arguments.length`. The walk goes into arrow functions,
/// because they use the `arguments` of the function around them. It does not go into other functions.
struct OtherArgumentsUse(bool);

impl Visitor for OtherArgumentsUse {
    fn ident(&mut self, name: &Name) {
        if &**name == "arguments" {
            self.0 = true;
        }
    }
    fn direct_eval(&mut self) {
        self.0 = true;
    }
    fn with(&mut self) {
        self.0 = true;
    }
    fn target(&mut self, e: &Expr) {
        if is_arguments_length(e) {
            self.0 = true;
        }
    }
    fn expr(&mut self, e: &Expr) -> bool {
        // These forms use the object (a call gets it as `this`) or change the property.
        let other = match e {
            Expr::Update { arg, .. } | Expr::Unary { op: UnaryOp::Delete, arg } => is_arguments_length(arg),
            Expr::Call { callee, .. } | Expr::New { callee, .. } | Expr::TaggedTemplate { tag: callee, .. } => is_arguments_length(callee),
            _ => false,
        };
        if other {
            self.0 = true;
        }
        !is_arguments_length(e)
    }
    fn func(&mut self, f: &Rc<Function>) {
        if f.kind == FunctionKind::Arrow {
            walk_function(self, f);
            // The parser did not read the body: each mention of `arguments` counts.
            if f.body_skipped && (all_names(f).contains("arguments") || all_names(f).contains(EVAL_ANY)) {
                self.0 = true;
            }
        }
    }
}

/// The function uses its `arguments` object only to read `arguments.length`: in its parameters, in its body, and in
/// the arrow functions in it. Then a read of the count of the actual arguments can replace the object.
/// The caller also checks the conditions that this walk does not see: a direct `eval` in an inner function, and a
/// parameter with the name `arguments`.
pub fn arguments_only_length(f: &Function) -> bool {
    let mut v = OtherArgumentsUse(false);
    walk_function(&mut v, f);
    !v.0
}

/// Collect all names that a function subtree mentions.
struct AllNames<'a>(&'a mut HashSet<Name>);

impl Visitor for AllNames<'_> {
    fn ident(&mut self, name: &Name) {
        // One hash: a clone of the `Rc` costs less than a second lookup.
        self.0.insert(name.clone());
    }
    fn this(&mut self) {
        self.0.insert(THIS.into());
    }
    fn new_target(&mut self) {
        self.0.insert(NEW_TARGET.into());
    }
    fn direct_eval(&mut self) {
        eval_names(self.0);
    }
    fn func(&mut self, f: &Rc<Function>) {
        add_names(self.0, all_names(f));
    }
}

fn add_names(set: &mut HashSet<Name>, names: &HashSet<Name>) {
    for n in names {
        set.insert(n.clone());
    }
}

/// All names that the function `f` and the functions in it mention. The function keeps the set: the compiler asks
/// for the set of a function at each level around it (`captured_names`, `outer_names`), and without the kept set
/// each question walks the full tree again.
pub fn all_names(f: &Function) -> &HashSet<Name> {
    f.names.get_or_init(|| {
        let mut set = HashSet::new();
        walk_function(&mut AllNames(&mut set), f);
        set
    })
}

/// Give the function `f`, whose body the parser skipped, its names: the names of the body, and the names that its
/// name and its parameters mention.
pub fn set_skipped_names(f: &Function, mut body: HashSet<Name>) {
    walk_function(&mut AllNames(&mut body), f);
    let _ = f.names.set(body);
}

/// Walk at the level of the function itself. When an inner function is found, collect all names it mentions.
struct Captured<'a>(&'a mut HashSet<Name>);

impl Visitor for Captured<'_> {
    fn direct_eval(&mut self) {
        eval_names(self.0);
        self.0.insert(EVAL_OWN.into());
    }
    fn func(&mut self, f: &Rc<Function>) {
        add_names(self.0, all_names(f));
    }
}

/// The names in a function that inner functions mention. Over-approximate: the count is by name, and it does not matter if the inner function declares the name again.
pub fn captured_names(f: &Function) -> HashSet<Name> {
    let mut set = HashSet::new();
    walk_function(&mut Captured(&mut set), f);
    set
}

/// The names that the functions in the parameters of `f` mention. A direct `eval` in a default value can make a function
/// that mentions each name: it adds `EVAL_ANY`. Over-approximate, as `captured_names`.
pub fn captured_names_in_params(f: &Function) -> HashSet<Name> {
    let mut set = HashSet::new();
    if !f.simple_params {
        let mut v = Captured(&mut set);
        for p in &f.params {
            walk_pattern(&mut v, &p.target, false);
            if let Some(d) = &p.default {
                walk_expr(&mut v, d);
            }
        }
        if let Some(r) = &f.rest {
            walk_pattern(&mut v, r, false);
        }
    }
    set
}

/// The names that a strict function can read from the functions around it, in a fixed order, or `None` if the
/// function has a direct `eval`. Over-approximate: a name that only a block of the function declares is in the list.
pub fn outer_names(f: &Function, is_decl: bool) -> Option<Vec<Name>> {
    let mut set = all_names(f).clone();
    if set.contains(EVAL_ANY) {
        return None;
    }
    if f.kind != FunctionKind::Arrow {
        for n in [THIS, NEW_TARGET, ACTIVE_FN, "arguments"] {
            set.remove(n);
        }
    }
    let mut own = Vec::new();
    f.params.iter().for_each(|p| binding_names(&p.target, &mut own));
    if let Some(r) = &f.rest {
        binding_names(r, &mut own);
    }
    if !is_decl {
        own.extend(f.name.clone());
    }
    // A default value of a parameter does not see the declarations of the body.
    if f.simple_params {
        own.extend(var_names(&f.body).0);
        lexical_names(&f.body, true, &mut own);
    }
    own.iter().for_each(|n| {
        set.remove(n);
    });
    let mut names: Vec<Name> = set.into_iter().collect();
    names.sort_unstable();
    Some(names)
}

pub fn captured_names_in(stmts: &[Stmt]) -> HashSet<Name> {
    let mut set = HashSet::new();
    walk_stmts(&mut Captured(&mut set), stmts);
    set
}

struct Vars {
    vars: Vec<Name>,
    block_funcs: Vec<Name>,
}

impl Visitor for Vars {
    fn func(&mut self, _f: &Rc<Function>) {}
    fn var_name(&mut self, name: &Name) {
        if !self.vars.contains(name) {
            self.vars.push(name.clone());
        }
    }
    fn block_func(&mut self, name: &Name) {
        if !self.block_funcs.contains(name) {
            self.block_funcs.push(name.clone());
        }
    }
}

/// The names that a function body declares with `var`, and the names of function declarations in blocks. Function declarations at the top level of the function body do not count in the second set.
pub fn var_names(body: &[Stmt]) -> (Vec<Name>, Vec<Name>) {
    let mut v = Vars { vars: Vec::new(), block_funcs: Vec::new() };
    for s in body {
        if matches!(s, Stmt::Function(_)) {
            continue;
        }
        walk_stmt(&mut v, s);
    }
    (v.vars, v.block_funcs)
}

fn function_decl(s: &Stmt) -> Option<&Rc<Function>> {
    if too_deep() {
        return None;
    }
    match s {
        Stmt::Function(f) => Some(f),
        Stmt::Labeled { body, .. } => function_decl(body),
        _ => None,
    }
}

fn binding_names(p: &Pattern, out: &mut Vec<Name>) {
    if too_deep() {
        return;
    }
    match p {
        Pattern::Ident(n) => out.push(n.clone()),
        Pattern::Expr(_) => {}
        Pattern::Array { elems, rest } => {
            elems.iter().flatten().for_each(|e| binding_names(&e.target, out));
            if let Some(r) = rest {
                binding_names(r, out);
            }
        }
        Pattern::Object { props, rest } => {
            props.iter().for_each(|p| binding_names(&p.target, out));
            if let Some(r) = rest {
                binding_names(r, out);
            }
        }
    }
}

/// The names that a statement list declares lexically. Function declarations count only with `funcs`.
fn lexical_names(stmts: &[Stmt], funcs: bool, out: &mut Vec<Name>) {
    for s in stmts {
        match s {
            Stmt::VarDecl(d) if d.kind != VarKind::Var => d.decls.iter().for_each(|d| binding_names(&d.target, out)),
            Stmt::Class(c) => out.extend(c.name.clone()),
            _ => {
                if let (true, Some(f)) = (funcs, function_decl(s)) {
                    out.extend(f.name.clone());
                }
            }
        }
    }
}

/// Annex B.3.2: find the function declarations in blocks that also set a `var` of the same name.
struct BlockFuncs {
    /// The lexical names of the enclosing scopes. The first item is the top level of the function.
    lex: Vec<Vec<Name>>,
    names: Vec<Name>,
    blocked: Vec<*const Function>,
}

impl BlockFuncs {
    /// A function declaration. The last item of `lex` is the scope that holds it. That scope does not count.
    fn func(&mut self, f: &Rc<Function>) {
        let Some(n) = &f.name else { return };
        let outer = &self.lex[..self.lex.len() - 1];
        // A `var` of the same name must not be an early error. Only plain functions get the `var`.
        if f.is_async || f.is_generator || outer.iter().any(|s| s.contains(n)) {
            self.blocked.push(Rc::as_ptr(f));
        } else if !self.names.contains(n) {
            self.names.push(n.clone());
        }
    }

    fn list(&mut self, stmts: &[Stmt]) {
        for s in stmts {
            match function_decl(s) {
                Some(f) => self.func(f),
                None => self.stmt(s),
            }
        }
    }

    fn block(&mut self, stmts: &[Stmt]) {
        let mut names = Vec::new();
        lexical_names(stmts, true, &mut names);
        self.lex.push(names);
        self.list(stmts);
        self.lex.pop();
    }

    fn scoped(&mut self, names: Vec<Name>, body: &Stmt) {
        self.lex.push(names);
        self.stmt(body);
        self.lex.pop();
    }

    fn stmt(&mut self, s: &Stmt) {
        if too_deep() {
            return;
        }
        match s {
            Stmt::Block(b) => self.block(b),
            // A function that is the body of an `if`: it is in a block of its own.
            Stmt::Function(_) => self.block(std::slice::from_ref(s)),
            Stmt::If { cons, alt, .. } => {
                self.stmt(cons);
                if let Some(a) = alt {
                    self.stmt(a);
                }
            }
            Stmt::For { init, body, .. } => {
                let mut names = Vec::new();
                if let Some(ForInit::VarDecl(d)) = init {
                    if d.kind != VarKind::Var {
                        d.decls.iter().for_each(|d| binding_names(&d.target, &mut names));
                    }
                }
                self.scoped(names, body);
            }
            Stmt::ForIn { left, body, .. } | Stmt::ForOf { left, body, .. } => {
                let mut names = Vec::new();
                if let ForTarget::Decl { kind, target, .. } = left {
                    if *kind != VarKind::Var {
                        binding_names(target, &mut names);
                    }
                }
                self.scoped(names, body);
            }
            Stmt::While { body, .. } | Stmt::DoWhile { body, .. } | Stmt::Labeled { body, .. } | Stmt::With { body, .. } => self.stmt(body),
            Stmt::Try { block, handler, finalizer } => {
                self.block(block);
                if let Some(h) = handler {
                    // A simple `catch` parameter permits a `var` of the same name (Annex B.3.4).
                    let mut names = Vec::new();
                    if let Some(p) = &h.param {
                        if !matches!(p, Pattern::Ident(_)) {
                            binding_names(p, &mut names);
                        }
                    }
                    self.lex.push(names);
                    self.block(&h.body);
                    self.lex.pop();
                }
                if let Some(f) = finalizer {
                    self.block(f);
                }
            }
            Stmt::Switch { cases, .. } => {
                let mut names = Vec::new();
                cases.iter().for_each(|c| lexical_names(&c.body, true, &mut names));
                self.lex.push(names);
                cases.iter().for_each(|c| self.list(&c.body));
                self.lex.pop();
            }
            _ => {}
        }
    }
}

/// Annex B.3.2 for the body of a sloppy function or script. Return:
/// - the names of the function declarations in blocks that also set a `var` of the same name;
/// - the function declarations in blocks that do not, because that `var` would be an early error.
pub fn block_funcs(body: &[Stmt]) -> (Vec<Name>, Vec<*const Function>) {
    let mut top = Vec::new();
    lexical_names(body, false, &mut top);
    let mut st = BlockFuncs { lex: vec![top], names: Vec::new(), blocked: Vec::new() };
    for s in body {
        if function_decl(s).is_none() {
            st.stmt(s);
        }
    }
    (st.names, st.blocked)
}
