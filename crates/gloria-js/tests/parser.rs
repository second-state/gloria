//! Parser tests: the shape of the syntax tree, and early errors.
//!
//! `show` prints the syntax tree as one line of S-expressions. The tests compare this line.

use gloria_js::ast::*;
use gloria_js::parser::{parse_module, parse_script, ParseError};

// ---- Print the syntax tree ----

fn s16(s: &[u16]) -> String {
    s.iter()
        .map(|&u| match char::from_u32(u as u32) {
            Some(c) if !c.is_control() => c.to_string(),
            _ => format!("\\u{u:04X}"),
        })
        .collect()
}

fn list<T>(items: &[T], f: impl Fn(&T) -> String) -> String {
    items.iter().map(f).collect::<Vec<_>>().join(" ")
}

fn key(k: &PropName) -> String {
    match k {
        PropName::Str(s) => s16(s),
        PropName::Num(n) => format!("{n}"),
        PropName::Computed(e) => format!("[{}]", expr(e)),
        PropName::Private(n) => format!("#{n}"),
    }
}

fn pat(p: &Pattern) -> String {
    match p {
        Pattern::Ident(n) => n.to_string(),
        Pattern::Expr(e) => expr(e),
        Pattern::Array { elems, rest } => {
            let mut parts: Vec<String> = elems
                .iter()
                .map(|e| match e {
                    None => "_".into(),
                    Some(e) => with_default(pat(&e.target), &e.default),
                })
                .collect();
            if let Some(r) = rest {
                parts.push(format!("...{}", pat(r)));
            }
            format!("[{}]", parts.join(" "))
        }
        Pattern::Object { props, rest } => {
            let mut parts: Vec<String> = props
                .iter()
                .map(|p| {
                    format!(
                        "{}:{}",
                        key(&p.key),
                        with_default(pat(&p.target), &p.default)
                    )
                })
                .collect();
            if let Some(r) = rest {
                parts.push(format!("...{}", pat(r)));
            }
            format!("{{{}}}", parts.join(" "))
        }
    }
}

fn with_default(target: String, default: &Option<Expr>) -> String {
    match default {
        Some(d) => format!("{target}={}", expr(d)),
        None => target,
    }
}

fn args(a: &[Arg]) -> String {
    list(a, |a| match a {
        Arg::Expr(e) => expr(e),
        Arg::Spread(e) => format!("...{}", expr(e)),
    })
}

fn member(p: &MemberProp) -> String {
    match p {
        MemberProp::Name(n) => n.to_string(),
        MemberProp::Computed(e) => format!("[{}]", expr(e)),
        MemberProp::Private(n) => format!("#{n}"),
    }
}

fn func(f: &Function) -> String {
    let mut head = String::new();
    if f.is_async {
        head.push_str("async ");
    }
    head.push_str(match f.kind {
        FunctionKind::Normal => "fn",
        FunctionKind::Arrow => "arrow",
        FunctionKind::Method => "method",
        FunctionKind::Getter => "getter",
        FunctionKind::Setter => "setter",
        FunctionKind::ClassConstructor => "ctor",
        FunctionKind::DerivedConstructor => "derived-ctor",
        FunctionKind::ClassFieldInit => "init",
    });
    if f.is_generator {
        head.push('*');
    }
    if let Some(n) = &f.name {
        head.push_str(&format!(" {n}"));
    }
    let mut params: Vec<String> = f
        .params
        .iter()
        .map(|p| with_default(pat(&p.target), &p.default))
        .collect();
    if let Some(r) = &f.rest {
        params.push(format!("...{}", pat(r)));
    }
    let mut flags = String::new();
    for (on, name) in [
        (f.strict, "strict"),
        (!f.simple_params, "complex"),
        (f.has_direct_eval, "eval"),
        (f.uses_arguments, "arguments"),
        (f.uses_this, "this"),
    ] {
        if on {
            flags.push_str(&format!(" +{name}"));
        }
    }
    format!("({head} ({}){flags} {})", params.join(" "), stmts(&f.body))
}

fn class(c: &Class) -> String {
    let mut out: String = c.decorators.iter().map(|d| format!("@{} ", expr(d))).collect();
    out.insert(0, '(');
    out.push_str("class");
    if let Some(n) = &c.name {
        out.push_str(&format!(" {n}"));
    }
    if let Some(s) = &c.super_class {
        out.push_str(&format!(" extends {}", expr(s)));
    }
    if let Some(f) = &c.constructor {
        out.push_str(&format!(" {}", func(f)));
    }
    for m in &c.members {
        let st = if m.is_static { "static " } else { "" };
        let body = match &m.kind {
            ClassMemberKind::Method(f) => format!("{}:{}", key(&m.key), func(f)),
            ClassMemberKind::Getter(f) => format!("get {}:{}", key(&m.key), func(f)),
            ClassMemberKind::Setter(f) => format!("set {}:{}", key(&m.key), func(f)),
            ClassMemberKind::Field(None) => format!("field {}", key(&m.key)),
            ClassMemberKind::Field(Some(f)) => format!("field {}={}", key(&m.key), func(f)),
            ClassMemberKind::StaticBlock(f) => format!("block {}", func(f)),
            ClassMemberKind::Accessor { init: None, .. } => format!("accessor {}", key(&m.key)),
            ClassMemberKind::Accessor { init: Some(f), .. } => format!("accessor {}={}", key(&m.key), func(f)),
        };
        let decorators: String = m.decorators.iter().map(|d| format!("@{} ", expr(d))).collect();
        out.push_str(&format!(" [{decorators}{st}{body}]"));
    }
    out.push(')');
    out
}

fn expr(e: &Expr) -> String {
    match e {
        Expr::Num(n) => format!("{n}"),
        Expr::Str(s) => format!("\"{}\"", s16(s)),
        Expr::Bool(b) => format!("{b}"),
        Expr::Null => "null".into(),
        Expr::BigInt(d) => format!("{d}n"),
        Expr::Regex { pattern, flags, .. } => format!("/{}/{}", s16(pattern), s16(flags)),
        Expr::Template { quasis, exprs } => {
            format!(
                "(template [{}] {})",
                list(quasis, |q| format!("\"{}\"", s16(q))),
                list(exprs, expr)
            )
        }
        Expr::TaggedTemplate {
            tag,
            cooked,
            raw,
            exprs,
        } => format!(
            "(tagged {} [{}] [{}] {})",
            expr(tag),
            list(cooked, |c| match c {
                Some(c) => format!("\"{}\"", s16(c)),
                None => "none".into(),
            }),
            list(raw, |r| format!("\"{}\"", s16(r))),
            list(exprs, expr)
        ),
        Expr::Ident(n) => n.to_string(),
        Expr::This => "this".into(),
        Expr::NewTarget => "new.target".into(),
        Expr::ImportMeta => "import.meta".into(),
        Expr::Array(elems) => format!(
            "[{}]",
            list(elems, |e| match e {
                ArrayElem::Hole => "_".into(),
                ArrayElem::Expr(e) => expr(e),
                ArrayElem::Spread(e) => format!("...{}", expr(e)),
            })
        ),
        Expr::Object(props) => format!(
            "{{{}}}",
            list(props, |p| match p {
                Prop::Init {
                    key: k,
                    value,
                    is_proto,
                } => {
                    format!(
                        "{}{}:{}",
                        if *is_proto { "proto " } else { "" },
                        key(k),
                        expr(value)
                    )
                }
                Prop::Method { key: k, func: f } => format!("{}:{}", key(k), func(f)),
                Prop::Getter { key: k, func: f } => format!("get {}:{}", key(k), func(f)),
                Prop::Setter { key: k, func: f } => format!("set {}:{}", key(k), func(f)),
                Prop::Spread(e) => format!("...{}", expr(e)),
            })
        ),
        Expr::Function(f) => func(f),
        Expr::Class(c) => class(c),
        Expr::Unary { op, arg } => format!("({op:?} {})", expr(arg)),
        Expr::Update { op, prefix, arg } => {
            format!(
                "({}{op:?} {})",
                if *prefix { "pre" } else { "post" },
                expr(arg)
            )
        }
        Expr::Binary { op, left, right } => format!("({op:?} {} {})", expr(left), expr(right)),
        Expr::Logical { op, left, right } => format!("({op:?} {} {})", expr(left), expr(right)),
        Expr::Assign { op, target, value } => {
            let op = match op {
                None => "=".to_string(),
                Some(AssignOp::Binary(b)) => format!("{b:?}="),
                Some(AssignOp::Logical(l)) => format!("{l:?}="),
            };
            format!("({op} {} {})", pat(target), expr(value))
        }
        Expr::Cond { test, cons, alt } => {
            format!("(? {} {} {})", expr(test), expr(cons), expr(alt))
        }
        Expr::Call {
            callee,
            args: a,
            optional,
            ..
        } => format!(
            "({} {} {})",
            if *optional { "?.call" } else { "call" },
            expr(callee),
            args(a)
        )
        .replace(" )", ")"),
        Expr::New { callee, args: a, .. } => {
            format!("(new {} {})", expr(callee), args(a)).replace(" )", ")")
        }
        Expr::Member {
            object,
            prop,
            optional,
            ..
        } => {
            format!(
                "({} {} {})",
                if *optional { "?." } else { "." },
                expr(object),
                member(prop)
            )
        }
        Expr::OptionalChain(e) => format!("(chain {})", expr(e)),
        Expr::SuperMember(p) => format!("(super. {})", member(p)),
        Expr::SuperCall(a) => format!("(super {})", args(a)).replace(" )", ")"),
        Expr::Seq(l) => format!("(seq {})", list(l, expr)),
        Expr::Yield { arg, delegate } => format!(
            "(yield{}{})",
            if *delegate { "*" } else { "" },
            arg.as_ref()
                .map(|a| format!(" {}", expr(a)))
                .unwrap_or_default()
        ),
        Expr::Await(a) => format!("(await {})", expr(a)),
        Expr::ImportCall(a) => format!("(import {})", expr(a)),
        Expr::ImportCallWithOptions { specifier, options } => {
            format!("(import {} {})", expr(specifier), expr(options))
        }
        Expr::ImportPhaseCall { phase, specifier, options } => {
            let name = if *phase == ImportPhase::Defer { "defer" } else { "source" };
            let options = options.as_ref().map(|o| format!(" {}", expr(o))).unwrap_or_default();
            format!("(import.{name} {}{options})", expr(specifier))
        }
        Expr::PrivateIn { name, object } => format!("(in #{name} {})", expr(object)),
    }
}

fn var_decl(d: &VarDecl) -> String {
    format!(
        "({} {})",
        format!("{:?}", d.kind).to_ascii_lowercase(),
        list(&d.decls, |d| with_default(pat(&d.target), &d.init))
    )
}

fn for_target(t: &ForTarget) -> String {
    match t {
        ForTarget::Decl { kind, target, init } => {
            format!(
                "({} {})",
                format!("{kind:?}").to_ascii_lowercase(),
                with_default(pat(target), init)
            )
        }
        ForTarget::Pattern(p) => pat(p),
    }
}

fn opt(e: &Option<Expr>) -> String {
    e.as_ref().map(expr).unwrap_or_else(|| "_".into())
}

fn stmt(s: &Stmt) -> String {
    match s {
        Stmt::Empty => ";".into(),
        Stmt::Pos(_) => unreachable!("`stmts` removes the position markers"),
        Stmt::Debugger => "debugger".into(),
        Stmt::Expr(e) => expr(e),
        Stmt::Block(b) => format!("{{{}}}", stmts(b)),
        Stmt::VarDecl(d) => var_decl(d),
        Stmt::Function(f) => func(f),
        Stmt::Class(c) => class(c),
        Stmt::If { test, cons, alt } => match alt {
            Some(a) => format!("(if {} {} {})", expr(test), stmt(cons), stmt(a)),
            None => format!("(if {} {})", expr(test), stmt(cons)),
        },
        Stmt::For {
            init,
            test,
            update,
            body,
        } => {
            let init = match init {
                None => "_".into(),
                Some(ForInit::VarDecl(d)) => var_decl(d),
                Some(ForInit::Expr(e)) => expr(e),
            };
            format!("(for {init} {} {} {})", opt(test), opt(update), stmt(body))
        }
        Stmt::ForIn { left, right, body } => format!(
            "(for-in {} {} {})",
            for_target(left),
            expr(right),
            stmt(body)
        ),
        Stmt::ForOf {
            left,
            right,
            body,
            is_await,
        } => format!(
            "(for-{}of {} {} {})",
            if *is_await { "await-" } else { "" },
            for_target(left),
            expr(right),
            stmt(body)
        ),
        Stmt::While { test, body } => format!("(while {} {})", expr(test), stmt(body)),
        Stmt::DoWhile { body, test } => format!("(do {} {})", stmt(body), expr(test)),
        Stmt::Return(e) => format!("(return {})", opt(e)),
        Stmt::Break(l) => format!("(break {})", l.as_deref().unwrap_or("_")),
        Stmt::Continue(l) => format!("(continue {})", l.as_deref().unwrap_or("_")),
        Stmt::Throw(e) => format!("(throw {})", expr(e)),
        Stmt::Try {
            block,
            handler,
            finalizer,
        } => {
            let mut out = format!("(try {{{}}}", stmts(block));
            if let Some(h) = handler {
                let p = h.param.as_ref().map(pat).unwrap_or_else(|| "_".into());
                out.push_str(&format!(" (catch {p} {{{}}})", stmts(&h.body)));
            }
            if let Some(f) = finalizer {
                out.push_str(&format!(" (finally {{{}}})", stmts(f)));
            }
            out.push(')');
            out
        }
        Stmt::Switch { disc, cases } => format!(
            "(switch {} {})",
            expr(disc),
            list(cases, |c| match &c.test {
                Some(t) => format!("(case {} {})", expr(t), stmts(&c.body)),
                None => format!("(default {})", stmts(&c.body)),
            })
        ),
        Stmt::Labeled { label, body } => format!("({label}: {})", stmt(body)),
        Stmt::With { object, body } => format!("(with {} {})", expr(object), stmt(body)),
    }
}

fn stmts(body: &[Stmt]) -> String {
    // The position markers are not statements of the source text.
    body.iter().filter(|s| !matches!(s, Stmt::Pos(_))).map(stmt).collect::<Vec<_>>().join(" ")
}

/// Parse with success and return the printed syntax tree.
#[track_caller]
fn show(src: &str) -> String {
    match parse_script(src, false) {
        Ok(p) => stmts(&p.body),
        Err(e) => panic!("failed to parse `{src}`: {e:?}"),
    }
}

#[track_caller]
fn ok(src: &str) {
    if let Err(e) = parse_script(src, false) {
        panic!("failed to parse `{src}`: {e:?}");
    }
}

/// The source parses in sloppy mode and in strict mode.
#[track_caller]
fn ok_both(src: &str) {
    ok(src);
    if let Err(e) = parse_script(src, true) {
        panic!("failed to parse `{src}` in strict mode: {e:?}");
    }
}

#[track_caller]
fn bad(src: &str) {
    match parse_script(src, false) {
        Err(ParseError::Syntax { name, .. }) => assert_eq!(name, "SyntaxError"),
        other => panic!(
            "`{src}` must be a syntax error, but the result is {:?}",
            other.map(|p| stmts(&p.body))
        ),
    }
}

/// The source parses in sloppy mode and is a syntax error in strict mode.
#[track_caller]
fn sloppy_only(src: &str) {
    ok(src);
    match parse_script(src, true) {
        Err(ParseError::Syntax { .. }) => {}
        other => panic!(
            "`{src}` must be a syntax error in strict mode, but the result is {:?}",
            other.map(|p| stmts(&p.body))
        ),
    }
    bad(&format!("'use strict'; {src}"));
    bad(&format!("function f() {{ 'use strict'; {src} }}"));
}

#[track_caller]
fn unsupported(src: &str) {
    match parse_script(src, false) {
        Err(ParseError::Unsupported(_)) => {}
        other => panic!(
            "`{src}` must be unsupported, but the result is {:?}",
            other.map(|p| stmts(&p.body))
        ),
    }
}

// ---- Lexer ----

#[test]
fn numbers() {
    assert_eq!(
        show("0; 1.5; .5; 5.; 1e3; 1E-2; 0x1F; 0o17; 0b101; 1_000_000; 0.000_1"),
        "0 1.5 0.5 5 1000 0.01 31 15 5 1000000 0.0001"
    );
    assert_eq!(
        show("017; 08; 09.5; 0x1fffffffffffff"),
        "15 8 9.5 9007199254740991"
    );
    // Hexadecimal numbers above 2^53 must round correctly.
    assert_eq!(
        show("0x20000000000001; 0x20000000000003"),
        "9007199254740992 9007199254740996"
    );
    assert_eq!(
        show("1n; 0n; 0x10n; 0b11n; 0o17n; 1_0n; 0xffffffffffffffffffffn"),
        "1n 0n 16n 3n 15n 10n 1208925819614629174706175n"
    );
    assert_eq!(show("1..toString()"), "(call (. 1 toString))");
    for src in [
        "1_", "1__0", "0_1", "1._5", "1e_5", "0x_1", "0x", "1e", "3in []", "3x", "1.5n", "01n",
        "08n", "1_n", "0b2", "0o8", "1a", "1\\u0061",
    ] {
        bad(src);
    }
    sloppy_only("017");
    sloppy_only("08");
    sloppy_only("({ 017: 1 })");
}

#[test]
fn strings() {
    assert_eq!(
        show(r#"'a\n\t\x41\u0042\u{1F600}\0'"#),
        "\"a\\u000A\\u0009AB\\uD83D\\uDE00\\u0000\""
    );
    // Keep a lone surrogate as it is.
    assert_eq!(
        show(r#"'\uD800'; '\uDC00x'; '\u{D800}'"#),
        "\"\\uD800\" \"\\uDC00x\" \"\\uD800\""
    );
    // Line continuation. A string can contain U+2028 directly.
    assert_eq!(show("'a\\\nb'; 'a\u{2028}b'"), "\"ab\" \"a\u{2028}b\"");
    assert_eq!(
        show(r#"'\101\7\08\9'"#),
        "\"A\\u0007\\u00008\\u0039\"".replace("\\u0039", "9")
    );
    for src in [
        "'abc",
        "'a\nb'",
        r"'\x4'",
        r"'\u00'",
        r"'\u{110000}'",
        r"'\u{}'",
    ] {
        bad(src);
    }
    sloppy_only(r"'\1'");
    sloppy_only(r"'\08'");
    sloppy_only(r"'\8'");
    ok_both(r"'\0'");
    // A legacy octal escape before `"use strict"` in the prologue is also an error.
    bad(r#"function f() { "\1"; "use strict"; }"#);
    ok(r#"function f() { "\1"; "use strict" + 1; }"#);
}

#[test]
fn identifiers_and_escapes() {
    assert_eq!(
        show("\\u0061b; a\\u{62}; \u{212E}; \u{4E2D}\u{6587}; $_; _$1"),
        "ab ab \u{212E} \u{4E2D}\u{6587} $_ _$1"
    );
    assert_eq!(show("a\u{200C}b"), "a\u{200C}b");
    // A keyword with an escape is not a keyword and is not permitted as an identifier.
    for src in [
        r"v\u0061r x",
        r"\u0074his",
        r"cl\u0061ss C {}",
        r"x = { \u0066unction(){} }.function; n\u0065w X",
        r"\u0061sync function f(){}",
        r"a\u0020b",
        r"\u0031a",
        "a\\u{110000}",
        "#x",
        "a#b",
    ] {
        bad(src);
    }
    ok(r"({ \u0066unction: 1 }).\u0066unction");
    ok(r"var l\u0065t; var yi\u0065ld; var \u0061sync");
    bad(r"'use strict'; var l\u0065t");
    bad(r"function* g() { yi\u0065ld 1 }");
    bad(r"function* g() { var yi\u0065ld }");
    bad(r"async function f() { aw\u0061it 1 }");
    // Characters added in Unicode 16 and 17.
    ok("var \u{10D4A}");
}

#[test]
fn comments_and_white_space() {
    assert_eq!(show("a /* x */ + // y\n b"), "(Add a b)");
    assert_eq!(show("a\u{A0}+\u{FEFF}b\u{2003}"), "(Add a b)");
    assert_eq!(show("#!/usr/bin/env node\na"), "a");
    bad(" #!x");
    bad("/* a");
    // The HTML comments of Annex B.
    assert_eq!(show("a <!-- b\nc"), "a c");
    assert_eq!(show("--> a\nb\n  /* x */ --> c\nd"), "b d");
    assert_eq!(show("/*\n*/ --> a\nb"), "b");
    assert_eq!(show("a --> b"), "(Gt (postDec a) b)");
    assert_eq!(show("a\n-->b"), "a");
}

#[test]
fn regular_expressions() {
    assert_eq!(show(r"/a\/b[/]c/gi"), r"/a\/b[/]c/gi");
    assert_eq!(show("a / b / c"), "(Div (Div a b) c)");
    assert_eq!(show("a /= b"), "(Div= a b)");
    assert_eq!(show("x = /=/"), "(= x /=/)");
    assert_eq!(show("a\n/b/g"), "(Div (Div a b) g)");
    assert_eq!(show("if (a) /b/.test(c)"), "(if a (call (. /b/ test) c))");
    assert_eq!(show("{}\n/b/g"), "{} /b/g");
    assert_eq!(show("a++ / 2"), "(Div (postInc a) 2)");
    assert_eq!(show("typeof /a/"), "(Typeof /a/)");
    assert_eq!(show("f(/a/, /b/dgimsuy)"), "(call f /a/ /b/dgimsuy)");
    for src in ["/a", "/a\n/", "/a/gg", "/a/x", "/a/uv", r"/a/\u0067", "/[/"] {
        bad(src);
    }
    ok("/a/v");
}

#[test]
fn templates() {
    assert_eq!(show("`a${b}c${d}`"), "(template [\"a\" \"c\" \"\"] b d)");
    assert_eq!(show("``"), "(template [\"\"] )");
    assert_eq!(
        show("`a\\n${`x${y}`}`"),
        "(template [\"a\\u000A\" \"\"] (template [\"x\" \"\"] y))"
    );
    assert_eq!(show("`${{a: 1}}`"), "(template [\"\" \"\"] {a:1})");
    // Tagged templates: cooked and raw. The cooked value of an invalid escape is none.
    assert_eq!(
        show(r"f`a\n${b}\u{`"),
        r#"(tagged f ["a\u000A" none] ["a\n" "\u{"] b)"#
    );
    assert_eq!(
        show(r"f`\1`.x`\xg${0}`"),
        r#"(tagged (. (tagged f [none] ["\1"] ) x) [none ""] ["\xg" ""] 0)"#
    );
    // CRLF becomes LF in raw.
    assert_eq!(
        show("f`a\r\nb\rc`"),
        r#"(tagged f ["a\u000Ab\u000Ac"] ["a\u000Ab\u000Ac"] )"#
    );
    assert_eq!(show("f`\\\r\n`"), r#"(tagged f [""] ["\\u000A"] )"#);
    for src in [
        "`a", "`${a`", r"`\1`", r"`\u{`", r"`\xg`", r"`\08`", "`${}`", "`${a b}`",
    ] {
        bad(src);
    }
    ok(r"`\0`");
}

#[test]
fn automatic_semicolon_insertion() {
    assert_eq!(show("a\nb"), "a b");
    assert_eq!(show("a\n++b"), "a (preInc b)");
    assert_eq!(show("a = b\n(c)"), "(= a (call b c))");
    assert_eq!(show("function f() { return\na }"), "(fn f () (return _) a)");
    assert_eq!(
        show("x: for (;;) { break\nx }"),
        "(x: (for _ _ _ {(break _) x}))"
    );
    assert_eq!(show("do ; while (0) a"), "(do ; 0) a");
    assert_eq!(show("{ a }"), "{a}");
    assert_eq!(show("var a = 1\nvar b"), "(var a=1) (var b)");
    for src in [
        "a b",
        "throw\na",
        "for (a\nb\nc) ;",
        "if (a)\nelse b",
        "a\n=> b",
        "var a = 1 var b",
    ] {
        bad(src);
    }
}

// ---- Expressions ----

#[test]
fn operator_precedence_and_associativity() {
    assert_eq!(show("a + b * c - d"), "(Sub (Add a (Mul b c)) d)");
    assert_eq!(show("a = b = c"), "(= a (= b c))");
    assert_eq!(show("a ? b : c ? d : e"), "(? a b (? c d e))");
    assert_eq!(
        show("a || b && c | d ^ e & f == g < h << i + j * k"),
        "(Or a (And b (BitOr c (BitXor d (BitAnd e (Eq f (Lt g (Shl h (Add i (Mul j k))))))))))"
    );
    assert_eq!(show("a ** b ** c"), "(Exp a (Exp b c))");
    assert_eq!(show("a * b ** c"), "(Mul a (Exp b c))");
    assert_eq!(
        show("(-a) ** b; a ** -b; ++a ** b; a++ ** b"),
        "(Exp (Neg a) b) (Exp a (Neg b)) (Exp (preInc a) b) (Exp (postInc a) b)"
    );
    assert_eq!(show("a ?? b ?? c"), "(Nullish (Nullish a b) c)");
    assert_eq!(
        show("(a || b) ?? c; a ?? (b && c); a ?? b | c"),
        "(Nullish (Or a b) c) (Nullish a (And b c)) (Nullish a (BitOr b c))"
    );
    assert_eq!(show("a in b instanceof c"), "(Instanceof (In a b) c)");
    assert_eq!(
        show("typeof a.b; void 0; !a; ~a; -a; +a; delete a.b"),
        "(Typeof (. a b)) (Void 0) (Not a) (BitNot a) (Neg a) (Plus a) (Delete (. a b))"
    );
    assert_eq!(show("a, b, c"), "(seq a b c)");
    assert_eq!(show("a >>>= b >>> c"), "(UShr= a (UShr b c))");
    assert_eq!(
        show("a &&= b; a ||= b; a ??= b; a **= b"),
        "(And= a b) (Or= a b) (Nullish= a b) (Exp= a b)"
    );
    for src in [
        "-a ** b",
        "!a ** b",
        "typeof a ** b",
        "a ?? b || c",
        "a || b ?? c",
        "a && b ?? c",
        "a ?? b && c",
        "a +",
        "a ? b",
        "a ? b :",
        "(a, )",
        "()",
        "a => b ? c : d => e ? f",
    ] {
        bad(src);
    }
    bad("async function f() { await a ** b }");
}

/// The parser reads a chain of `=` or of `**` with a loop (`parse_assign_tail`, `parse_exp_right`). The trees and
/// the early errors are the same as from a recursive read.
#[test]
fn chains_of_assignments_and_exponents() {
    assert_eq!(show("a = b += c ||= d.e = f"), "(= a (Add= b (Or= c (= (. d e) f))))");
    assert_eq!(show("a = [b] = {c} = d"), "(= a (= [b] (= {c:c} d)))");
    assert_eq!(show("a = b ** c ** d"), "(= a (Exp b (Exp c d)))");
    assert_eq!(show("a = (b) = c"), "(= a (= b c))");
    assert_eq!(show("a ** b ** c * d ** e"), "(Mul (Exp a (Exp b c)) (Exp d e))");
    assert_eq!(show("a ** (-b) ** c ** d"), "(Exp a (Exp (Neg b) (Exp c d)))");
    ok("function* g() { a = b = yield c = d }");
    ok("a = b = x => c = d");
    ok("a = b = async x => c = d");
    ok_both("a = b = c = 1");
    for src in [
        "a = b + c = d",
        "a = b = 1 = c",
        "a = b = (c = d) = e",
        "a = b = ([c]) = d",
        "a = b = {c = 1}",
        "a = b = {c = 1}.d = e",
        "a = b ** c = d",
        "a = [b] += c",
        "a = {b} ||= c",
        "a = b = c ?? d || e",
        "a ** b ** -c ** d",
        "a ** b ** typeof c ** d",
        "a ** b ** #c in d",
        "a = b = x => c = d = 1 = e",
    ] {
        bad(src);
    }
    sloppy_only("a = b = eval = c");
    sloppy_only("a = b = arguments += c");
    bad("async function f() { a = await b = c }");
    bad("async function f() { a ** b ** await c ** d }");
    // The error is at the same place as in a recursive read.
    for (src, at) in [("a = b = c + d = e", 8), ("a ** b ** -c ** d", 13), ("a = b = (c) = 1 = d", 14)] {
        match parse_script(src, false) {
            Err(ParseError::Syntax { pos, .. }) => assert_eq!(pos, at, "{src}"),
            other => panic!("`{src}`: {other:?}"),
        }
    }
}

#[test]
fn members_calls_and_optional_chains() {
    assert_eq!(
        show("a.b[c](d, ...e).f"),
        "(. (call (. (. a b) [c]) d ...e) f)"
    );
    assert_eq!(show("a.if.class.null"), "(. (. (. a if) class) null)");
    assert_eq!(show("a?.b"), "(chain (?. a b))");
    assert_eq!(
        show("a?.b.c(d)?.[e]?.(f)"),
        "(chain (?.call (?. (call (. (?. a b) c) d) [e]) f))"
    );
    assert_eq!(show("(a?.b).c"), "(. (chain (?. a b)) c)");
    assert_eq!(show("a?.5:1"), "(? a 0.5 1)");
    assert_eq!(
        show("new a.b(c); new a; new a().b; new new a()(); new (a())()"),
        "(new (. a b) c) (new a) (. (new a) b) (new (new a)) (new (call a))"
    );
    assert_eq!(show("new a`x`"), "(new (tagged a [\"x\"] [\"x\"]))");
    assert_eq!(show("f(a,)"), "(call f a)");
    assert_eq!(
        show("import('a'); import('a',); import('a', b); import('a', b,)"),
        "(import \"a\") (import \"a\") (import \"a\" b) (import \"a\" b)"
    );
    for src in [
        "a?.b = 1",
        "a?.b++",
        "new a?.b()",
        "a?.`x`",
        "a?.b`x`",
        "a.",
        "a.1",
        "f(a,,)",
        "new.x",
        "import.meta",
        "import()",
        "new import('a')",
        "import('a', b, c)",
        "import",
        "a?.b => c",
    ] {
        bad(src);
    }
    ok("new a()?.b");
    ok("import.source('a'); import.defer('a', b,).then(c)");
    for src in ["import.defer()", "import.source", "new import.defer('a')", "import.defer(...a)", "import.other('a')", "import.def\\u0065r('a')"] {
        bad(src);
    }
}

#[test]
fn array_and_object_literals() {
    assert_eq!(show("[, a, , ...b, ]"), "[_ a _ ...b]");
    assert_eq!(show("[,]; [,,]; [a,]"), "[_] [_ _] [a]");
    assert_eq!(
        show("({a, b: 1, 'c': 2, 3: 4, 0x10: 5, 1n: 6, [d]: 7, ...e})"),
        "{a:a b:1 c:2 3:4 16:5 1:6 [d]:7 ...e}"
    );
    assert_eq!(
        show("({if: 1, get: 2, set: 3, async: 4, static: 5, get, set, async})"),
        "{if:1 get:2 set:3 async:4 static:5 get:get set:set async:async}"
    );
    assert_eq!(
        show("({ m() {}, *g() {}, async a() {}, async *ag() {}, get x() {}, set x(v) {}, get() {}, set() {}, async() {}, 'q'() {}, 1() {}, [k]() {} })"),
        "{m:(method () ) g:(method* () ) a:(async method () ) ag:(async method* () ) get x:(getter () ) set x:(setter (v) ) get:(method () ) set:(method () ) async:(method () ) q:(method () ) 1:(method () ) [k]:(method () )}"
    );
    assert_eq!(
        show("({__proto__: a, ['__proto__']: b, __proto__() {}, __proto__})")
            .matches("proto ")
            .count(),
        1
    );
    assert_eq!(show("({'__proto__': a})"), "{proto __proto__:a}");
    for src in [
        "({a: 1, __proto__: b, '__proto__': c})",
        "({a = 1})",
        "({a = 1}).b",
        "[{a = 1}].b = 2",
        "({if})",
        "({a b})",
        "({get x(a) {}})",
        "({set x() {}})",
        "({set x(a, b) {}})",
        "({set x(...a) {}})",
        "({async\nf() {}})",
        "({get *x() {}})",
        "({async get x() {}})",
        "({a: 1 b: 2})",
        "({,})",
        "({1})",
        "({'a'})",
    ] {
        bad(src);
    }
    ok("({set x(a = 1) {}, set y([a]) {}})");
    // A pattern can contain `__proto__` more than one time.
    ok("({__proto__: a, __proto__: b} = c)");
    ok("({async, await, yield, let, of})");
    bad("'use strict'; ({yield})");
}

#[test]
fn assignment_targets() {
    assert_eq!(
        show("a = 1; a.b = 1; a[b] = 1; (a) = 1; (a.b) += 1; ((a)) = 1"),
        "(= a 1) (= (. a b) 1) (= (. a [b]) 1) (= a 1) (Add= (. a b) 1) (= a 1)"
    );
    assert_eq!(
        show("a++; --a.b; (a)++; ++(a[0])"),
        "(postInc a) (preDec (. a b)) (postInc a) (preInc (. a [0]))"
    );
    for src in [
        "1 = 2",
        "a + b = 1",
        "this = 1",
        "a++ = 1",
        "(a, b) = 1",
        "(a = 1) = 2",
        "new.target = 1",
        "a?.b = 1",
        "`a` = 1",
        "() => 1 = 2",
        "1++",
        "++1",
        "a++++",
        "++a++",
        "(a = 1)++",
        "this++",
        "a?.b++",
        "f() &&= 1",
        "f() ||= 1",
        "f() ??= 1",
        "[f()] = 1",
        "({a: f()} = 1)",
        "for (1 in a) ;",
        "for (a + b in c) ;",
        "for ((a, b) of c) ;",
        "[a] += 1",
        "({a}) = 1",
        "([a]) = 1",
        "({a} += 1)",
        "[a]++",
    ] {
        bad(src);
    }
    // In sloppy mode, a call as an assignment target is a runtime error.
    for src in [
        "f() = 1",
        "f() += 1",
        "f()++",
        "--f()",
        "for (f() in a) ;",
        "for (f() of a) ;",
    ] {
        ok(src);
        bad(&format!("'use strict'; {src}"));
    }
    sloppy_only("eval = 1");
    sloppy_only("arguments++");
    sloppy_only("--eval");
    sloppy_only("arguments += 1");
    sloppy_only("[eval] = a");
    sloppy_only("({a: arguments} = a)");
    sloppy_only("({eval} = a)");
    sloppy_only("({eval = 1} = a)");
    sloppy_only("for (eval in a) ;");
    ok_both("eval.x = 1; arguments[0] = 1; (eval).x++");
}

#[test]
fn destructuring_assignment() {
    assert_eq!(
        show("[a, b = 1, [c], {d}, ...e] = f"),
        "(= [a b=1 [c] {d:d} ...e] f)"
    );
    assert_eq!(
        show("[a.b, c[d], (e), (f.g)] = h"),
        "(= [(. a b) (. c [d]) e (. f g)] h)"
    );
    assert_eq!(
        show("({a, b: c, d = 1, e: f = 2, [g]: h, ...i} = j)"),
        "(= {a:a b:c d:d=1 e:f=2 [g]:h ...i} j)"
    );
    assert_eq!(
        show("({a: [b, {c}], ...d.e} = f)"),
        "(= {a:[b {c:c}] ...(. d e)} f)"
    );
    assert_eq!(
        show("[...[a, b]] = c; [, , a] = b; [] = a; ({} = a)"),
        "(= [...[a b]] c) (= [_ _ a] b) (= [] a) (= {} a)"
    );
    assert_eq!(show("[a = b = c] = d"), "(= [a=(= b c)] d)");
    assert_eq!(show("x = [a, b] = c"), "(= x (= [a b] c))");
    assert_eq!(
        show("for ([a, b] of c) ; for ({a, b = 1} in c) ; for (a.b of c) ;"),
        "(for-of [a b] c ;) (for-in {a:a b:b=1} c ;) (for-of (. a b) c ;)"
    );
    assert_eq!(show("[{a = 1}, [b = 2]] = c"), "(= [{a:a=1} [b=2]] c)");
    assert_eq!(show("[a = {b = 1} = c] = d"), "(= [a=(= {b:b=1} c)] d)");
    for src in [
        "[...a, b] = c",
        "[...a,] = c",
        "[...a = 1] = c",
        "({...a, b} = c)",
        "({...a,} = c)",
        "({...{a}} = c)",
        "({...[a]} = c)",
        "[(a = 1)] = b",
        "[([a])] = b",
        "[({a})] = b",
        "({a: (b = 1)} = c)",
        "({a: ({b})} = c)",
        "[a + b] = c",
        "[a()] = c",
        "({a() {}} = c)",
        "({get a() {}} = c)",
        "[1] = a",
        "({a: 1} = b)",
        "[a?.b] = c",
        "({a: b?.c} = d)",
        "({a = 1})",
        "x = {a = 1}",
        "f({a = 1})",
        "[{a = 1}]",
        "({a = 1}, b)",
        "[...(a, b)] = c",
        "({a: {b = 1}.c} = d)",
        "[[(a = 1)]] = b",
        "[(a), (b = 1)] = c",
        "[(a = 1), b = 2] = c",
        "({a = 1} + 2)",
        "({a = 1}) => 1 + 2 = 3",
    ] {
        bad(src);
    }
    ok("[(a), (b.c), ((d))] = e; ({a: (b), c: (d.e)} = f); [...(a)] = b; [...(a.b)] = c; ({...(a)} = b)");
    ok("[{a = 1}.b] = c".replace("{a = 1}", "{a: 1}").as_str());
}

#[test]
fn arrow_functions() {
    assert_eq!(show("x => x"), "(arrow (x) (return x))");
    assert_eq!(
        show("() => {}; (a) => a; (a, b) => { return a }"),
        "(arrow () ) (arrow (a) (return a)) (arrow (a b) (return a))"
    );
    assert_eq!(
        show("(a = 1, [b], {c, d: e = 2}, ...f) => 0"),
        "(arrow (a=1 [b] {c:c d:e=2} ...f) +complex (return 0))"
    );
    assert_eq!(
        show("(a, b,) => 0; (...[a, b]) => 0"),
        "(arrow (a b) (return 0)) (arrow (...[a b]) +complex (return 0))"
    );
    assert_eq!(
        show("a => b => c"),
        "(arrow (a) (return (arrow (b) (return c))))"
    );
    assert_eq!(
        show("x = a => a, b"),
        "(seq (= x (arrow (a) (return a))) b)"
    );
    assert_eq!(
        show("a ? b => c : d => e"),
        "(? a (arrow (b) (return c)) (arrow (d) (return e)))"
    );
    assert_eq!(show("x => ({})"), "(arrow (x) (return {}))");
    assert_eq!(
        show("f(a => a, (b) => b)"),
        "(call f (arrow (a) (return a)) (arrow (b) (return b)))"
    );
    assert_eq!(show("(a) => {}\n/b/g"), "(arrow (a) ) /b/g");
    assert_eq!(show("async x => x; async (a, b) => a; async () => {}; async (...a) => a"), "(async arrow (x) (return x)) (async arrow (a b) (return a)) (async arrow () ) (async arrow (...a) +complex (return a))");
    assert_eq!(
        show("async(a, b); async (a)\n.b; async\n(a); async; async.x"),
        "(call async a b) (. (call async a) b) (call async a) async (. async x)"
    );
    assert_eq!(show("async\nx => x"), "async (arrow (x) (return x))");
    assert_eq!(
        show("async x => await x"),
        "(async arrow (x) (return (await x)))"
    );
    assert_eq!(
        show("async ({a = 1}, [b]) => 0"),
        "(async arrow ({a:a=1} [b]) +complex (return 0))"
    );
    assert_eq!(
        show("x => { 'use strict'; }"),
        "(arrow (x) +strict \"use strict\")"
    );
    for src in [
        "(a, a) => 0",
        "a\n=> a",
        "(a)\n=> a",
        "async (a)\n=> a",
        "async a\n=> a",
        "(a + b) => 0",
        "(a.b) => 0",
        "((a)) => 0",
        "(a, (b)) => 0",
        "([(a)]) => 0",
        "({a: (b)}) => 0",
        "(a, ...b,) => 0",
        "(...a, b) => 0",
        "(...a = 1) => 0",
        "(a,,) => 0",
        "(,) => 0",
        "x => {} + 1",
        "x => {}()",
        "x => {}.a",
        "x => {} ? 1 : 2",
        "1 + x => x",
        "!x => x",
        "(...a)",
        "(a, ...b)",
        "(a,)",
        "([a.b]) => 0",
        "({a: b.c}) => 0",
        "(a = 1 = 2) => 0",
        "new x => x",
        "new (x) => x",
        "(a = 1, a) => 0",
        "([a], a) => 0",
        "async (a, a) => 0",
        "async (a, ...b,) => 0",
        "async (...a, b) => 0",
        "async ((a)) => 0",
        "async (a.b) => 0",
        "(x) => { 'use strict'; var eval; }",
        "(a = 1) => { 'use strict' }",
        "([a]) => { 'use strict' }",
        "(...a) => { 'use strict' }",
        "(eval) => { 'use strict' }",
        "eval => { 'use strict' }",
        "(yield) => { 'use strict' }",
        "(a, a) => { }",
        "x => { let x }",
        "(x) => { const x = 1 }",
        "({x}) => { let x }",
        "async (x) => { let x }",
        "(a?.b) => 0",
        "(1) => 0",
        "('a') => 0",
        "(this) => 0",
        "(f()) => 0",
        "async (f()) => 0",
        "(a) => b => (c) => d + e => f",
        "async await => 0",
        "async (await) => 0",
        "async ([await]) => 0",
        "async ({await}) => 0",
        "async (a = await) => 0",
        "async (a = await 1) => 0",
        "async (x = (await) => 0) => 0",
        "async (x = await => 0) => 0",
        "async (a = async () => await 1) => 0"
            .replace("async () => await 1", "await b")
            .as_str(),
        "function* g() { (a = yield) => 0 }",
        "function* g() { (yield) => 0 }",
        "function* g() { yield => 0 }",
        "function* g() { async (a = yield) => 0 }",
        "async function f() { (a = await 1) => 0 }",
        "async function f() { (await) => 0 }",
        "async function f() { await => 0 }",
        "async function f() { (a = await) => 0 }",
        "async x => { var await }",
        "async x => { function await() {} }"
            .replace("function await() {}", "let await")
            .as_str(),
        "(enum) => 0",
        "enum => 0",
        "async (enum) => 0",
        "async enum => 0",
        "'use strict'; (a, eval) => 0",
        "'use strict'; (static) => 0",
        "'use strict'; let => 0",
        "'use strict'; async (arguments) => 0",
        "x => x\n=> x",
    ] {
        bad(src);
    }
    ok("(yield) => 0; yield => 0; (await) => 0; await => 0; (a = yield) => 0; (a = await) => 0; (let) => 0; (async) => 0; async async => 0; (of, get, set, static) => 0");
    ok("async (a = async () => await 1) => 0");
    ok("function* g() { () => yield; x => { var yield } }");
    ok("async function f() { () => { var await }; x => await; }");
    ok("(a, b) => { var a, b; }; x => { var x }; (x = 1) => { var x }");
    ok("({a = 1}) => 0; ({a = 1}, {b = 2}, [c = 3]) => 0; ([{a = 1}]) => 0; (x = {a: 1}) => 0");
}

#[test]
fn function_flags() {
    // The use of `this` and `arguments` in an arrow function also counts for the outer non-arrow function.
    assert_eq!(
        show("function f() { return () => this }"),
        "(fn f () +this (return (arrow () +this (return this))))"
    );
    assert_eq!(show("function f() { () => () => arguments }"), "(fn f () +arguments (arrow () +arguments (return (arrow () +arguments (return arguments)))))");
    assert_eq!(
        show("function f() { function g() { this; arguments; eval('') } }"),
        "(fn f () (fn g () +eval +arguments +this this arguments (call eval \"\")))"
    );
    assert_eq!(
        show("function f(a = this, b = arguments) {}"),
        "(fn f (a=this b=arguments) +complex +arguments +this )"
    );
    assert_eq!(
        show("function f() { (a = this) => 0 }"),
        "(fn f () +this (arrow (a=this) +complex +this (return 0)))"
    );
    assert_eq!(
        show("function f() { (a = arguments, b) }"),
        "(fn f () +arguments (seq (= a arguments) b))"
    );
    assert_eq!(
        show("function f() { (a = eval('')) => 0; }"),
        "(fn f () +eval (arrow (a=(call eval \"\")) +complex +eval (return 0)))"
    );
    assert_eq!(show("function f() { async (a = this) => 0; async(arguments) }"), "(fn f () +arguments +this (async arrow (a=this) +complex +this (return 0)) (call async arguments))");
    assert_eq!(
        show(
            "function f() { eval(a); (eval)(a); eval?.(a); (0, eval)(a); new eval(a); x.eval(a) }"
        )
        .matches("+eval")
        .count(),
        1
    );
    assert_eq!(show("function f() { (0, eval)(a); eval?.(a); eval`a`; new eval(a) }"), "(fn f () (call (seq 0 eval) a) (chain (?.call eval a)) (tagged eval [\"a\"] [\"a\"] ) (new eval a))");
    assert_eq!(
        show("function f() { new.target }"),
        "(fn f () +this new.target)"
    );
    assert_eq!(
        show("({ m() { super.x; super[y] } })"),
        "{m:(method () +this (super. x) (super. [y]))}"
    );
    assert_eq!(
        show("function f() { ({ arguments }); ({ a: this }) }"),
        "(fn f () +arguments +this {arguments:arguments} {a:this})"
    );
    assert_eq!(
        show("function f() { arguments => 0 }"),
        "(fn f () (arrow (arguments) (return 0)))"
    );
    // Strict mode and simple parameters.
    assert_eq!(
        show("function f(a, b) { 'use strict' }"),
        "(fn f (a b) +strict \"use strict\")"
    );
    assert_eq!(
        show("'use strict'; function f() {}"),
        "\"use strict\" (fn f () +strict )"
    );
    assert_eq!(
        show("function f() { 'use strict'; function g() {} }"),
        "(fn f () +strict \"use strict\" (fn g () +strict ))"
    );
    assert_eq!(
        show("function f(a = 1) {} function g([a]) {} function h(...a) {} function i({a}) {}")
            .matches("+complex")
            .count(),
        4
    );
    assert_eq!(
        show("class C { m() {} }"),
        "(class C [m:(method () +strict )])"
    );
    let p = parse_script("'use strict'", false).unwrap();
    assert!(p.strict && !p.is_module);
    assert!(!parse_script("('use strict')", false).unwrap().strict);
    assert!(!parse_script("'use strict' + 1", false).unwrap().strict);
    assert!(!parse_script("'use\\x20strict'", false).unwrap().strict);
    assert!(!parse_script("a; 'use strict'", false).unwrap().strict);
    assert!(parse_script("'a'; \"use strict\"", false).unwrap().strict);
    assert!(parse_script("", true).unwrap().strict);
}

#[test]
fn function_spans() {
    let src = "x = function f(a) { return a }; class C { static m() {} get g() {} f = 1 } y = async (a) => a; z = b => b";
    let p = parse_script(src, false).unwrap();
    let text = |span: (u32, u32)| &src[span.0 as usize..span.1 as usize];
    // A position marker is before each statement.
    let body: Vec<&Stmt> = p.body.iter().filter(|s| !matches!(s, Stmt::Pos(_))).collect();
    assert!(matches!(p.body[0], Stmt::Pos(0)) && matches!(p.body[2], Stmt::Pos(32)));
    let Stmt::Expr(Expr::Assign { value, .. }) = body[0] else {
        panic!()
    };
    let Expr::Function(f) = &**value else {
        panic!()
    };
    assert_eq!(text(f.span), "function f(a) { return a }");
    let Stmt::Class(c) = body[1] else { panic!() };
    assert_eq!(text(c.span), "class C { static m() {} get g() {} f = 1 }");
    let ClassMemberKind::Method(m) = &c.members[0].kind else {
        panic!()
    };
    assert_eq!(text(m.span), "m() {}");
    let ClassMemberKind::Getter(g) = &c.members[1].kind else {
        panic!()
    };
    assert_eq!(text(g.span), "get g() {}");
    let ClassMemberKind::Field(Some(i)) = &c.members[2].kind else {
        panic!()
    };
    assert_eq!(text(i.span), "1");
    let Stmt::Expr(Expr::Assign { value, .. }) = body[2] else {
        panic!()
    };
    let Expr::Function(f) = &**value else {
        panic!()
    };
    assert_eq!(text(f.span), "async (a) => a");
    let Stmt::Expr(Expr::Assign { value, .. }) = body[3] else {
        panic!()
    };
    let Expr::Function(f) = &**value else {
        panic!()
    };
    assert_eq!(text(f.span), "b => b");
}

#[test]
fn functions() {
    assert_eq!(
        show("function f(a, b = 1, [c], {d}, ...e) {}"),
        "(fn f (a b=1 [c] {d:d} ...e) +complex )"
    );
    assert_eq!(show("x = function () {}; x = function g() {}; x = function* () {}; x = async function () {}; x = async function* h() {}"), "(= x (fn () )) (= x (fn g () )) (= x (fn* () )) (= x (async fn () )) (= x (async fn* h () ))");
    assert_eq!(show("function* g() { yield; yield a; yield* b; yield\na; x = yield yield c; yield a, b }"), "(fn* g () (yield) (yield a) (yield* b) (yield) a (= x (yield (yield c))) (seq (yield a) b))");
    assert_eq!(
        show("function* g() { yield /a/; [yield]; f(yield, yield); a ? yield : yield }"),
        "(fn* g () (yield /a/) [(yield)] (call f (yield) (yield)) (? a (yield) (yield)))"
    );
    assert_eq!(
        show("async function f() { await a; await await b; for await (x of y) ; -await c }"),
        "(async fn f () (await a) (await (await b)) (for-await-of x y ;) (Neg (await c)))"
    );
    assert_eq!(
        show("function f(a, a) {} function g(a,) {}"),
        "(fn f (a a) ) (fn g (a) )"
    );
    assert_eq!(
        show("function yield() {} function await() {} function let() {} function async() {}")
            .matches("(fn")
            .count(),
        4
    );
    bad("function* g() { function yield() {} }");
    ok("function f() { var yield, await; yield: await: 1 }");
    ok("async function f() { function g(await) { await } }");
    ok("function* g() { function h(yield) { yield } }");
    ok("x = function yield() {}; x = function await() {}; function* g() { x = function yield() {} }; async function f() { x = function await() {} }");
    for src in [
        "function f(a, a) { 'use strict' }",
        "'use strict'; function f(a, a) {}",
        "function f(a = 1, a) {}",
        "function f([a], a) {}",
        "function f(a, ...a) {}",
        "function f(a = 1) { 'use strict' }",
        "function f([a]) { 'use strict' }",
        "function f(...a) { 'use strict' }",
        "function f(...a, b) {}",
        "function f(...a = 1) {}",
        "function f(a,,) {}",
        "function f(,) {}",
        "function f(...a,) {}",
        "function f(a) { let a }",
        "function f(a) { const a = 1 }",
        "function f(a) { class a {} }",
        "function f([a]) { let a }",
        "function f(a = 1) { let a }",
        "function () {}",
        "function f {}",
        "function f() {",
        "x = function* yield() {}",
        "x = async function await() {}",
        "function* g(yield) {}",
        "function* g(a = yield) {}",
        "function* g() { var yield }",
        "function* g() { yield: 1 }",
        "function* g() { yield\n* 2 }",
        "function* g() { yield ? 1 : 2 }",
        "function* g() { 1 + yield }",
        "function* g() { function* yield() {} }"
            .replace("function* yield() {}", "x = function* yield() {}")
            .as_str(),
        "async function f(await) {}",
        "async function f(a = await 1) {}",
        "async function f() { var await }",
        "async function f() { await: 1 }",
        "async function f() { await }",
        "async function f() { function await() {} }"
            .replace("function await() {}", "class await {}")
            .as_str(),
        "async function* f() { yield\n* 2 }",
        "function f() { await 1 }",
        "function f() { for await (x of y) ; }",
        "await 1",
        "yield 1",
        "async function f() { for await (x in y) ; }",
        "async function f() { for await (;;) ; }",
        "async function f() { for await (var x = 1 of y) ; }",
        "function eval() { 'use strict' }",
        "function arguments() { 'use strict' }",
        "function static() { 'use strict' }",
        "x = function eval() { 'use strict' }",
        "'use strict'; function eval() {}",
        "'use strict'; function yield() {}",
        "function f(eval) { 'use strict' }",
        "function f(static) { 'use strict' }",
        "'use strict'; function f(arguments) {}",
        "'use strict'; function f(a = 010) {}",
        "function f() { 'use strict'; 010 }",
        "function f() { 'use strict'; with (a) ; }",
        "async\nfunction f() {}"
            .replace("async\nfunction f() {}", "x = async\nfunction () {}")
            .as_str(),
        "return",
        "function f() { class C { static { return } } }",
        "() => { return }"
            .replace("() => { return }", "{ return }")
            .as_str(),
        "function f() { break }",
        "function f() { continue }",
        "while (1) { function f() { break } }",
        "a: { function f() { break a } }",
        "while (1) { () => { continue } }",
    ] {
        bad(src);
    }
    ok("async\nfunction f() {}");
    sloppy_only("function f(a, a) {}");
    sloppy_only("function* g(a, a) {}");
    sloppy_only("async function f(a, a) {}");
    sloppy_only("x = function (eval, arguments) {}");
    ok("function f(a) { var a; function a() {} }");
}

#[test]
fn classes() {
    assert_eq!(show("class A {}"), "(class A)");
    assert_eq!(
        show("x = class {}; x = class B extends A {}; x = class extends f() {}"),
        "(= x (class)) (= x (class B extends A)) (= x (class extends (call f)))"
    );
    assert_eq!(
        show("class A extends B { constructor(a) { super(a); super.x } m() {} static s() {} get g() {} set g(v) {} *gen() {} async am() {} async *ag() {} }"),
        "(class A extends B (derived-ctor (a) +strict +this (super a) (super. x)) [m:(method () +strict )] [static s:(method () +strict )] [get g:(getter () +strict )] [set g:(setter (v) +strict )] [gen:(method* () +strict )] [am:(async method () +strict )] [ag:(async method* () +strict )])"
    );
    assert_eq!(
        show("class A { constructor() {} }"),
        "(class A (ctor () +strict ))"
    );
    assert_eq!(
        show("class A { a; b = 1; static c = this; #d; #e = 2; static #f; 'g'; 1; [h] = 3; static; get; set; async; static static; }"),
        "(class A [field a] [field b=(init () +strict (return 1))] [static field c=(init () +strict +this (return this))] [field #d] [field #e=(init () +strict (return 2))] [static field #f] [field g] [field 1] [field [h]=(init () +strict (return 3))] [field static] [field get] [field set] [field async] [static field static])"
    );
    assert_eq!(
        show("class A { a\n b\n static\n c\n get\n d() {} }"),
        "(class A [field a] [field b] [static field c] [get d:(getter () +strict )])"
    );
    assert_eq!(show("class A { static { var a; this.x = 1; } static {} }"), "(class A [static block (init () +strict +this (var a) (= (. this x) 1))] [static block (init () +strict )])");
    assert_eq!(show("class A { #a; m() { this.#a; #a in this; this?.#a; this.#a = 1; } }"), "(class A [field #a] [m:(method () +strict +this (. this #a) (in #a this) (chain (?. this #a)) (= (. this #a) 1))])");
    assert_eq!(
        show("class A { get #a() {} set #a(v) {} static get #b() {} static set #b(v) {} }")
            .matches("#")
            .count(),
        4
    );
    assert_eq!(show("class A { static() {} get() {} set() {} async() {} static static() {} static get() {} 'constructor'() {} static constructor() {} static prototype2() {} }").matches("method").count(), 8);
    assert_eq!(
        show("class A { static async *[k]() {} static get [k]() {} }"),
        "(class A [static [k]:(async method* () +strict )] [static get [k]:(getter () +strict )])"
    );
    ok("class A { m() { class B { n() { this.#a } } } #a }");
    ok("class A { #a; static m(o) { return #a in o && #a in o } }");
    ok("class A { x = () => this; y = function () { arguments }; static { function f() { arguments; await } } }");
    ok("class A { static { (() => { var await; }); (function await() {}); } }");
    ok("class A extends B { x = super.y; static { super.z } m() { super.w } }");
    ok("class A { x = new.target; static { new.target } }");
    ok("function f() { class A { [arguments]() {} [this.x] = 1 } }");
    ok("(class yield {}).x; (class await {}); (class async {})"
        .replace("(class yield {}).x; ", "")
        .as_str());
    for src in [
        "class {}",
        "class A",
        "class A { constructor() {} constructor() {} }",
        "class A { get constructor() {} }",
        "class A { *constructor() {} }",
        "class A { async constructor() {} }",
        "class A { constructor; }",
        "class A { 'constructor' = 1 }",
        "class A { static prototype() {} }",
        "class A { static prototype = 1 }",
        "class A { static 'prototype'; }",
        "class A { #constructor }",
        "class A { #a; #a }",
        "class A { #a; #a() {} }",
        "class A { get #a() {} get #a() {} }",
        "class A { get #a() {} static set #a(v) {} }",
        "class A { #a; get #a() {} }",
        "class A { m() { this.#b } }",
        "this.#a",
        "class A { #a } x.#a",
        "class A extends B.#a { #a }",
        "class A { m() { delete this.#a } #a }",
        "class A { m() { delete (this.#a) } #a }",
        "class A { m() { delete this?.#a } #a }",
        "class A { m() { delete this?.b.#a } #a }",
        "class A { #a; m() { #a } }",
        "class A { #a; m() { 1 + #a in this } }",
        "class A { #a; m() { #a in #a in this } }",
        "class A { #a; m() { #a + 1 } }",
        "class A { #a; m() { for (#a in this;;) ; } }",
        "class A { # a }",
        "class A { x = arguments }",
        "class A { x = () => arguments }",
        "class A { static { arguments } }",
        "class A { static { () => arguments } }",
        "class A { static { await } }",
        "class A { static { await 1 } }",
        "class A { static { var await } }",
        "class A { static { await => 0 } }",
        "class A { static { (await) => 0 } }",
        "class A { static { class await {} } }",
        "class A { static { return } }",
        "class A { static { yield } }",
        "class A { static { super() } }",
        "class A { static { let a; var a } }",
        "class A { static { a: a: ; } }",
        "class A { static { break } }",
        "class A { static {} async static {} }",
        "class A { constructor() { super() } }",
        "class A extends B { m() { super() } }",
        "class A extends B { x = super() }",
        "function f() { super.x }",
        "function f() { super() }",
        "super.x",
        "({ m() { super() } })",
        "class A extends B { constructor() { function f() { super() } } }",
        "class A { m() { function f() { super.x } } }",
        "class A { a b }",
        "class A { a = 1 b }",
        "class A { get a }",
        "class A { async a }",
        "class A { *a }",
        "class A { static async *prototype() {} }",
        "class A { m() {} = 1 }",
        "class A { a: 1 }",
        "class A { a, b }",
        "class let {}",
        "class static {}",
        "class yield {}",
        "class implements {}",
        "class A extends B, C {}",
        "class A extends b => c {}",
        "class A extends {}",
        "class A { m(a, a) {} }",
        "class A { set s(a, b) {} }",
        "class A { get g(a) {} }",
        "class A { m() { with (a) ; } }",
        "class A { m() { 010 } }",
        "class A { m(eval) {} }",
        "class A { [yield]() {} }"
            .replace("[yield]", "x = yield")
            .as_str(),
        "class A {} class A {}",
        "class A {} var A",
        "let A; class A {}",
        "new.target",
        "() => new.target",
        "if (a) class A {}",
        "a: class A {}",
        "class A { constructor() { new.target = 1 } }",
        "function* g() { class A { x = yield } }",
        "async function f() { class A { x = await 1 } }",
        "class A { x = yield }",
    ] {
        bad(src);
    }
    ok("function f() { new.target; () => new.target; class A { x = () => new.target } }");
    ok("function* g() { class A { [yield]() {} } }");
    ok(
        "async function f() { class A { [await 1]() {} x = () => { var await } } }"
            .replace(" x = () => { var await }", "")
            .as_str(),
    );
    ok("class A { x = await }");
    ok("class A { accessor; accessor\n x; accessor() {} accessor = 1 }");
}

#[test]
fn decorators_and_auto_accessors() {
    ok("@dec class A {}");
    ok("@a.b.c @d() @e.f(1, ...g) @(h ? i : j) class A {}");
    ok("x = @dec class {}; y = [@dec class B {}]");
    ok("class A { @dec m() {} @dec static m() {} @dec get x() { return 1 } @dec set x(v) {} @dec *g() {} @dec async f() {} }");
    ok("class A { @dec x; @dec static y = 1; @dec #z; @dec accessor w; @a @b() static accessor #v = 1 }");
    ok("class A { static #p() {} static { @A.#p class B {} } }");
    ok("var yield, await; @yield @await() @(yield) class A {}");
    ok("class A { accessor x; accessor y = 1; static accessor z; accessor #p = 2; accessor 'q'; accessor 1; accessor [k] = 3 }");
    ok("class A { accessor accessor; accessor static; accessor get; static accessor set }");
    assert!(parse_module("@dec class A {} @dec export class B {} export @dec class C {} @dec export default class {}").is_ok());
    assert!(parse_module("export default @dec class {}").is_ok());
    for src in [
        "@dec function f() {}",
        "@dec var a",
        "@dec",
        "@dec; class A {}",
        "@a[0] class A {}",
        "@a?.b class A {}",
        "@a()() class A {}",
        "@a().b class A {}",
        "@(a).b class A {}",
        "@this.a class A {}",
        "@new a class A {}",
        "@a.#b class A {}",
        "if (a) @dec class A {}",
        "class A { @dec constructor() {} }",
        "class A { @dec static {} }",
        "class A { @dec }",
        "class A { @dec; x }",
        "class A { @yield x }",
        "class A { accessor x() {} }",
        "class A { accessor get x() {} }",
        "class A { accessor *x() {} }",
        "class A { accessor async x() {} }",
        "class A { accessor constructor }",
        "class A { static accessor prototype }",
        "class A { acc\\u0065ssor x }",
        "class A { accessor #x; get #x() {} }",
        "class A { accessor #x; #x }",
        "class A { accessor #x; static accessor #x }",
    ] {
        bad(src);
    }
    bad_module("@dec export @dec class A {}");
    bad_module("@dec export default @dec class {}");
    bad_module("@dec export function f() {}");
    bad_module("@dec export default (class {})");
    bad_module("@dec export { a }; var a");
    bad_module("@dec import 'm'");
}

#[test]
fn statements() {
    assert_eq!(
        show("if (a) b; else if (c) d; else e"),
        "(if a b (if c d e))"
    );
    assert_eq!(show("for (;;) ; for (a; b; c) d; for (var a = 1, b; ;) ; for (let a = 1; ;) ; for (const a = 1; ;) ;"), "(for _ _ _ ;) (for a b c d) (for (var a=1 b) _ _ ;) (for (let a=1) _ _ ;) (for (const a=1) _ _ ;)");
    assert_eq!(show("for (a in b) ; for (var a in b) ; for (let [a] in b) ; for (const {a} in b) ; for (a.b in c) ;"), "(for-in a b ;) (for-in (var a) b ;) (for-in (let [a]) b ;) (for-in (const {a:a}) b ;) (for-in (. a b) c ;)");
    assert_eq!(show("for (a of b) ; for (var a of b) ; for (let a of b) ; for (const [a, b] of c) ; for (a of b, c) ;".replace(" for (a of b, c) ;", "").as_str()), "(for-of a b ;) (for-of (var a) b ;) (for-of (let a) b ;) (for-of (const [a b]) c ;)");
    assert_eq!(show("for (var a = 1 in b) ;"), "(for-in (var a=1) b ;)");
    assert_eq!(show("for (a in b, c) ; for (var a = (b in c); ;) ; for (a = b ? c in d : e; ;) ; for (a = [b in c]; ;) ; for (a = () => { b in c }; ;) ;").matches("In").count(), 4);
    assert_eq!(show("for (let in a) ; for (let; ;) ; for (let = 1; ;) ; for (let.a in b) ; for (let of of a) ; for (let of in a) ;"), "(for-in let a ;) (for let _ _ ;) (for (= let 1) _ _ ;) (for-in (. let a) b ;) (for-of (let of) a ;) (for-in (let of) a ;)");
    assert_eq!(show("for (async of => 0; ;) ; for (async.a of b) ; for (async in a) ; async function f() { for await (async of a) ; }"), "(for (async arrow (of) (return 0)) _ _ ;) (for-of (. async a) b ;) (for-in async a ;) (async fn f () (for-await-of async a ;))");
    assert_eq!(
        show("while (a) b; do a; while (b); do a; while (b) c"),
        "(while a b) (do a b) (do a b) c"
    );
    assert_eq!(
        show("a: b: for (;;) { continue a; break b; } c: { break c; }"),
        "(a: (b: (for _ _ _ {(continue a) (break b)}))) (c: {(break c)})"
    );
    assert_eq!(
        show("switch (a) { case 1: b; case 2: default: c; break; case 3: }"),
        "(switch a (case 1 b) (case 2 ) (default c (break _)) (case 3 ))"
    );
    assert_eq!(show("try { a } catch (e) { b } finally { c } try {} catch {} try {} finally {} try {} catch ([a, {b}]) {}"), "(try {a} (catch e {b}) (finally {c})) (try {} (catch _ {})) (try {} (finally {})) (try {} (catch [a {b:b}] {}))");
    assert_eq!(
        show("throw a; debugger; ; {} with (a) b; function f() { return; return a, b }"),
        "(throw a) debugger ; {} (with a b) (fn f () (return _) (return (seq a b)))"
    );
    assert_eq!(
        show("var a, b = 1, [c] = d, {e} = f; let g, h = 1; const i = 1, [j] = k;"),
        "(var a b=1 [c]=d {e:e}=f) (let g h=1) (const i=1 [j]=k)"
    );
    assert_eq!(
        show("let\na; let\n[b] = c; var let; let = 1; let\n= 2; let.a; let(); if (a) let\nb"),
        "(let a) (let [b]=c) (var let) (= let 1) (= let 2) (. let a) (call let) (if a let) b"
    );
    assert_eq!(
        show("if (a) function f() {} else function g() {}"),
        "(if a (fn f () ) (fn g () ))"
    );
    assert_eq!(show("a: function f() {}"), "(a: (fn f () ))");
    assert_eq!(
        show("yield: 1; await: 2; let: 3; async: 4; of: 5"),
        "(yield: 1) (await: 2) (let: 3) (async: 4) (of: 5)"
    );
    assert_eq!(
        show("async function f() {} async\nfunction g() {}"),
        "(async fn f () ) async (fn g () )"
    );
    for src in [
        "if (a) ",
        "if a b",
        "for (;;)",
        "for (a b c) ;",
        "for (var a, b in c) ;",
        "for (var a, b of c) ;",
        "for (let a = 1 in b) ;",
        "for (var a = 1 of b) ;",
        "for (var [a] = 1 in b) ;",
        "for (const a in b, c of d) ;",
        "for (a of b, c) ;",
        "for (let of a) ;",
        "for (let.a of b) ;",
        "for (async of a) ;",
        "for (let [a];;) ;",
        "for (const a;;) ;",
        "for (var {a};;) ;",
        "for (let let of a) ;",
        "for (let a, a;;) ;",
        "for (let a of b) { var a }",
        "for (let a;;) { var a }",
        "for (let a in b) var a",
        "for (const [a, a] of b) ;",
        "for (a in b) function f() {}",
        "for (;;) class A {}",
        "for (;;) let a",
        "for (;;) let\n[a] = b",
        "for (;;) const a = 1",
        "while (a) function f() {}",
        "do function f() {} while (a)",
        "with (a) function f() {}",
        "if (a) class A {}",
        "if (a) const b = 1",
        "if (a) let b",
        "if (a) let [b] = c",
        "if (a) function* g() {}",
        "if (a) async function f() {}",
        "a: function* g() {}",
        "a: async function f() {}",
        "a: let b",
        "a: const b = 1",
        "if (a) b: function f() {}",
        "while (a) b: function f() {}",
        "a: b: function* g() {}",
        "for (;;) a: b: function f() {}",
        "do a: function f() {} while (b)",
        "break",
        "continue",
        "a: { continue a }",
        "a: { continue }",
        "a: a: ;",
        "a: { a: ; }",
        "break a",
        "while (1) { break a }",
        "a: ; while (1) { continue a }",
        "a: while (1) { function f() { continue a } }",
        "switch (a) { case 1: continue }",
        "switch (a) { default: default: }",
        "switch (a) { b }",
        "try {}",
        "try {} catch (a, b) {}",
        "try {} catch () {}",
        "try {} catch (a = 1) {}",
        "try {} catch (e) { let e }",
        "try {} catch ([e]) { var e }",
        "try {} catch ([a, a]) {}",
        "try {} catch (e) { function e() {} }",
        "try {} catch ({e}) { var e }",
        "try a; catch {}",
        "try {} finally",
        "throw",
        "var",
        "var a =",
        "var 1",
        "var a.b",
        "var [a]",
        "var {a}",
        "const a",
        "let [a]",
        "let {a}",
        "const [a]",
        "let let",
        "const let = 1",
        "let [let] = a",
        "let a, a",
        "const a = 1, a = 2",
        "let a; var a",
        "var a; let a",
        "let a; let a",
        "let a; function a() {}",
        "function a() {} let a",
        "const a = 1; function a() {}",
        "{ let a; var a }",
        "{ var a; let a }",
        "let a; { var a }",
        "{ let a; { var a } }",
        "{ function a() {} var a }",
        "{ var a; function a() {} }",
        "{ function a() {} let a }",
        "{ function* a() {} function a() {} }",
        "{ async function a() {} function a() {} }",
        "{ class a {} function a() {} }",
        "switch (a) { case 1: let b; case 2: let b }",
        "switch (a) { case 1: let b; default: var b }",
        "switch (a) { case 1: function b() {} case 2: let b }",
        "function f() { let a; var a }",
        "function f() { var a; { let b; var b } }",
        "import a from 'b'",
        "import 'a'",
        "import {a} from 'b'",
        "export var a",
        "export default 1",
        "export {}",
        "{ import 'a' }",
        "var enum",
        "enum = 1",
        "a => { let a; var a }"
            .replace("a => { let a; var a }", "x => { let a; var a }")
            .as_str(),
        "var a; b: let a",
        "if (a) { let b; var b }",
        "label: { label: ; }",
    ] {
        bad(src);
    }
    for src in [
        "with (a) b",
        "if (a) function f() {}",
        "a: function f() {}",
        "{ function a() {} function a() {} }",
        "switch (a) { case 1: function b() {} case 2: function b() {} }",
        "var yield",
        "var let",
        "var static, implements, interface, package, private, protected, public",
        "yield: 1",
        "let: 1",
        "for (var a = 1 in b) ;",
        "for (let in a) ;",
        "var eval, arguments",
        "function f(eval) {}",
        "try {} catch (eval) {}",
        "let\nyield"
            .replace("let\nyield", "var a; a\nyield")
            .as_str(),
        "delete a",
        "delete (a)",
        "delete ((a))",
        "(yield)",
        "static = 1",
    ] {
        sloppy_only(src);
    }
    for src in [
        "var a; var a",
        "var a; function a() {}",
        "function a() {} function a() {}",
        "function a() {} var a",
        "{ let a } let a",
        "{ let a } var a",
        "let a; { let a }",
        "try {} catch (e) { var e }",
        "try {} catch (e) { { let e } }",
        "try {} catch (e) { for (var e in a) ; for (var e;;) ; for (var e of a) ; }",
        "for (let a;;) { let a }",
        "for (let a of b) { let a }",
        "function f(a) { var a }",
        "function f(a) { { let a } }",
        "function f() { let a } let a",
        "let a; function f() { var a }",
        "{ let a; function f() { var a } }",
        "{ function* a() {} } { function a() {} }",
        "var a; { function a() {} }",
        "function f() { var a; { function a() {} } }"
            .replace("{ function a() {} }", "{ { function a() {} } }")
            .as_str(),
        "a: { break a } a: ;",
        "a: while (1) b: while (1) continue a",
        "a: b: c: for (;;) { continue b }",
        "a: { b: { break a } }",
        "function f() { a: ; } a: ;",
        "switch (a) { case 1: break }",
        "while (1) { switch (a) { case 1: continue } }",
        "let [a, b] = c, {d, e: [f]} = g",
        "delete a.b; delete a[b]; delete a(); delete 1",
        "var a = b\n++c",
        "if (a) ; else ;",
        "for (var a in b, c) ;",
        "for (a.b in c) ;",
        "for ((a) of b) ;",
        "for ((a.b) in c) ;",
        "import('a').then(b); import('a')\n",
    ] {
        ok_both(src);
    }
}

#[test]
fn not_done_yet() {
    assert!(parse_module("import defer * as a from 'm'; import defer from 'm'; export { a }").is_ok());
    assert!(matches!(parse_module("import defer a from 'm'"), Err(ParseError::Syntax { .. })));
    assert!(matches!(parse_module("import defer { a } from 'm'"), Err(ParseError::Syntax { .. })));
    assert!(parse_module("import source a from 'm'; import source from from 'm'; import source source from 'm'").is_ok());
    assert!(parse_module("import source from 'm'").is_ok());
    assert!(parse_module("import source, { b } from 'm'").is_ok());
    assert!(matches!(parse_module("import source { a } from 'm'"), Err(ParseError::Syntax { .. })));
    // The parser implements all syntax. A limit of the engine is "not implemented", not a syntax error:
    // here, a regular expression with groups nested more than 250 levels.
    // The count is the limit only on a large stack (`gloria_js::guard`), so the thread states one.
    const STACK: usize = 64 << 20;
    let run = || {
        gloria_js::guard::set_stack_budget(STACK - (1 << 20));
        unsupported(&format!("/{}{}/", "(".repeat(251), ")".repeat(251)));
        ok(&format!("/{}{}/", "(".repeat(250), ")".repeat(250)));
    };
    std::thread::Builder::new().stack_size(STACK).spawn(run).expect("a thread").join().expect("the test");
}

#[test]
fn using_declarations() {
    ok("{ using a = b, c = d }");
    ok("function f() { using a = b }");
    ok("async function f() { await using a = b }");
    ok("for (using a of b) ; for (using a = b;;) ; for (using of = b;;) ;");
    ok("async function f() { for (await using a of b) ; for (await using of of b) ; }");
    ok("class C { static { using a = b } }");
    assert!(parse_module("using a = b; await using c = d").is_ok());
    bad("using a = b");
    bad("{ using a }");
    bad("{ using {a} = b }");
    bad("{ using a = b, {c} = d }");
    bad("{ using let = b }");
    bad("{ using a = b; var a }");
    bad("for (using a in b) ;");
    bad("switch (a) { case 0: using b = c }");
    bad("if (a) using b = c");
    bad("function f() { await using a = b }");
    ok("using; using = 1; using\na; using.a; using(a); for (using of a) ; for (using in a) ; for (using;;) ; using in a; using instanceof a");
    ok("async function f() { await using; await using\na; }");
}

// ---- Modules ----

#[track_caller]
fn module(src: &str) -> Module {
    match parse_module(src) {
        Ok(m) => m,
        Err(e) => panic!("failed to parse the module `{src}`: {e:?}"),
    }
}

#[track_caller]
fn bad_module(src: &str) {
    match parse_module(src) {
        Err(ParseError::Syntax { name, .. }) => assert_eq!(name, "SyntaxError"),
        other => panic!("the module `{src}` must be a syntax error, but the result is {:?}", other.map(|m| stmts(&m.program.body))),
    }
}

#[test]
fn module_imports() {
    let m = module("import a, { b, c as d, 'e f' as g, default as h } from 'm'; import * as ns from 'n'; import 'm'; import x from 'm' with { type: 'json' };");
    let specifiers: Vec<&str> = m.requests.iter().map(|r| &*r.specifier).collect();
    assert_eq!(specifiers, ["m", "n", "m"]);
    assert_eq!(m.requests[2].attributes.len(), 1);
    let imports: Vec<String> = m.imports.iter().map(|i| format!("{}:{}={}", i.request, i.name.as_deref().unwrap_or("*"), i.local)).collect();
    assert_eq!(imports, ["0:default=a", "0:b=b", "0:c=d", "0:e f=g", "0:default=h", "1:*=ns", "2:default=x"]);
    // These words are identifiers in other positions.
    module("import from from 'm'; import { as as as } from 'm'; import defer from 'm'; import source from 'm';");
}

#[test]
fn module_exports() {
    let m = module(
        "import { a } from 'm'; import * as ns from 'm'; var v; export { a, ns, v as w }; export * from 'm'; export * as all from 'm'; \
         export { x as 'y z' } from 'm'; export let l = 1; export function f() {} export class C {} export default 1;",
    );
    let exports: Vec<String> = m
        .exports
        .iter()
        .map(|e| match e {
            ExportEntry::Local { export, local } => format!("{export}={local}"),
            ExportEntry::Indirect { export, name, .. } => format!("{export}<-{}", name.as_deref().unwrap_or("*")),
            ExportEntry::Star { .. } => "*".into(),
        })
        .collect();
    assert_eq!(exports, ["a<-a", "ns<-*", "w=v", "*", "all<-*", "y z<-x", "l=l", "f=f", "C=C", "default=default"]);
    assert!(!m.has_tla);
    assert!(module("export default function () {}").exports.len() == 1);
    assert!(module("await 1;").has_tla);
    assert!(module("for await (const x of y) ;").has_tla);
    assert!(!module("async function f() { await 1; }").has_tla);
}

#[test]
fn module_early_errors() {
    for src in [
        "export { a };",
        "var a; export { a, a };",
        "var a; export { a as b }; export var b;",
        "export default 1; export default 2;",
        "import { a } from 'm'; let a;",
        "import { a, a } from 'm';",
        "import { 'a' } from 'm';",
        "var a; export { a as '\\uD800' };",
        "export { 'a' };",
        "var await;",
        "function f() { await; }",
        "<!-- comment",
        "with (a) ;",
        "{ import 'm'; }",
        "{ export var a; }",
        "function f() {} var f;",
        "import 'm' with { a: '1', a: '2' };",
        "import.meta = 1;",
        "return;",
        "new.target;",
    ] {
        bad_module(src);
    }
    bad("import.meta");
    bad("import 'm'");
    bad("export var a");
    module("import.meta; import('m'); export { a }; var a;");
}
