//! The parser of XPath 1.0 expressions (sections 2, 3, and 3.7).

use super::*;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Error {
    /// The text is not an expression. The value is the byte offset.
    Syntax(usize),
    /// The text is longer than `MAX_BYTES` or deeper than `MAX_DEPTH`, or the stack has no room.
    TooLarge,
}

/// An expression, the prefixes that it names, and its size in memory. The caller finds the namespace of each prefix.
pub(crate) struct Parsed {
    pub expr: Expr,
    pub prefixes: Vec<String>,
    pub bytes: usize,
}

/// The GC drops an expression at any depth of the stack, so the drop has no recursion.
impl Drop for Parsed {
    fn drop(&mut self) {
        let mut work = vec![std::mem::replace(&mut self.expr, Expr::Number(0.0))];
        while let Some(e) = work.pop() {
            match e {
                Expr::Or(list) | Expr::And(list) | Expr::Union(list) | Expr::Call(_, list) => work.extend(list),
                Expr::Chain(first, rest) => {
                    work.push(*first);
                    work.extend(rest.into_iter().map(|r| r.1));
                }
                Expr::Negative(e, _) => work.push(*e),
                Expr::Path { from, steps, .. } => {
                    work.extend(from.map(|e| *e));
                    work.extend(steps.into_iter().flat_map(|s| s.predicates).map(|p| p.expr));
                }
                Expr::Filter(e, predicates) => {
                    work.push(*e);
                    work.extend(predicates.into_iter().map(|p| p.expr));
                }
                Expr::String(_) | Expr::Number(_) => {}
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Open,
    Close,
    OpenBracket,
    CloseBracket,
    Dot,
    Dots,
    At,
    Comma,
    Slash,
    Slashes,
    Pipe,
    Op(Op),
    Literal(String),
    Number(f64),
    Variable,
    Axis(Axis),
    /// The name of a node type or of a function before a parenthesis.
    Call(String),
    /// A name test. The prefix and the local name; without the local name, the test is `*`.
    Name(Option<String>, Option<String>),
}

/// The name rules of XML 1.0 (fifth edition), without the colon.
fn starts_name(c: char) -> bool {
    matches!(c, 'A'..='Z' | 'a'..='z' | '_' | '\u{c0}'..='\u{d6}' | '\u{d8}'..='\u{f6}' | '\u{f8}'..='\u{2ff}' | '\u{370}'..='\u{37d}'
        | '\u{37f}'..='\u{1fff}' | '\u{200c}'..='\u{200d}' | '\u{2070}'..='\u{218f}' | '\u{2c00}'..='\u{2fef}' | '\u{3001}'..='\u{d7ff}'
        | '\u{f900}'..='\u{fdcf}' | '\u{fdf0}'..='\u{fffd}' | '\u{10000}'..='\u{effff}')
}

fn in_name(c: char) -> bool {
    starts_name(c) || matches!(c, '0'..='9' | '-' | '.' | '\u{b7}' | '\u{300}'..='\u{36f}' | '\u{203f}'..='\u{2040}')
}

/// The name at the start of a text, or an empty text.
fn name_at(text: &str) -> &str {
    if !text.starts_with(starts_name) {
        return "";
    }
    &text[..text.find(|c| !in_name(c)).unwrap_or(text.len())]
}

fn axis_of(name: &str) -> Option<Axis> {
    Some(match name {
        "ancestor" => Axis::Ancestor,
        "ancestor-or-self" => Axis::AncestorOrSelf,
        "attribute" => Axis::Attribute,
        "child" => Axis::Child,
        "descendant" => Axis::Descendant,
        "descendant-or-self" => Axis::DescendantOrSelf,
        "following" => Axis::Following,
        "following-sibling" => Axis::FollowingSibling,
        "namespace" => Axis::Namespace,
        "parent" => Axis::Parent,
        "preceding" => Axis::Preceding,
        "preceding-sibling" => Axis::PrecedingSibling,
        "self" => Axis::Same,
        _ => return None,
    })
}

/// The tokens of a text with their byte offsets.
fn tokens(text: &str) -> Result<Vec<(Token, usize)>, Error> {
    let mut out: Vec<(Token, usize)> = Vec::new();
    let mut at = 0;
    let skip = |at: usize| at + text[at..].find(|c| !is_space(c)).unwrap_or(text.len() - at);
    loop {
        at = skip(at);
        let rest = &text[at..];
        let Some(c) = rest.chars().next() else { return Ok(out) };
        // After a token that ends an operand, `*` and a name are operators (section 3.7).
        let after_operand = out.last().is_some_and(|(t, _)| {
            matches!(t, Token::Close | Token::CloseBracket | Token::Dot | Token::Dots | Token::Literal(_) | Token::Number(_) | Token::Variable | Token::Name(..))
        });
        let digit = |s: &str| s.starts_with(|c: char| c.is_ascii_digit());
        let (token, length) = match c {
            '(' => (Token::Open, 1),
            ')' => (Token::Close, 1),
            '[' => (Token::OpenBracket, 1),
            ']' => (Token::CloseBracket, 1),
            '@' => (Token::At, 1),
            ',' => (Token::Comma, 1),
            '|' => (Token::Pipe, 1),
            '+' => (Token::Op(Op::Add), 1),
            '-' => (Token::Op(Op::Subtract), 1),
            '=' => (Token::Op(Op::Equal), 1),
            '!' if rest.starts_with("!=") => (Token::Op(Op::NotEqual), 2),
            '<' if rest.starts_with("<=") => (Token::Op(Op::LessEqual), 2),
            '<' => (Token::Op(Op::Less), 1),
            '>' if rest.starts_with(">=") => (Token::Op(Op::GreaterEqual), 2),
            '>' => (Token::Op(Op::Greater), 1),
            '/' if rest.starts_with("//") => (Token::Slashes, 2),
            '/' => (Token::Slash, 1),
            '.' if rest.starts_with("..") => (Token::Dots, 2),
            '.' if !digit(&rest[1..]) => (Token::Dot, 1),
            '.' | '0'..='9' => {
                let whole = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
                let mut length = whole;
                if rest[whole..].starts_with('.') {
                    let part = &rest[whole + 1..];
                    length = whole + 1 + part.find(|c: char| !c.is_ascii_digit()).unwrap_or(part.len());
                }
                (Token::Number(rest[..length].parse().map_err(|_| Error::Syntax(at))?), length)
            }
            '"' | '\'' => {
                let end = rest[1..].find(c).ok_or(Error::Syntax(at))?;
                (Token::Literal(rest[1..1 + end].to_string()), end + 2)
            }
            '*' if after_operand => (Token::Op(Op::Multiply), 1),
            '*' => (Token::Name(None, None), 1),
            '$' => {
                let first = name_at(&rest[1..]);
                if first.is_empty() {
                    return Err(Error::Syntax(at));
                }
                (Token::Variable, 1 + first.len())
            }
            _ => {
                let first = name_at(rest);
                if first.is_empty() {
                    return Err(Error::Syntax(at));
                }
                if after_operand {
                    let op = match first {
                        "or" => Op::Or,
                        "and" => Op::And,
                        "div" => Op::Divide,
                        "mod" => Op::Modulo,
                        _ => return Err(Error::Syntax(at)),
                    };
                    (Token::Op(op), first.len())
                } else {
                    let next = skip(at + first.len());
                    if text[next..].starts_with("::") {
                        (Token::Axis(axis_of(first).ok_or(Error::Syntax(at))?), next + 2 - at)
                    } else if let Some(tail) = rest[first.len()..].strip_prefix(':') {
                        // No function has a prefix.
                        let local = name_at(tail);
                        let length = first.len() + 1 + if local.is_empty() { 1 } else { local.len() };
                        if (local.is_empty() && !tail.starts_with('*')) || text[skip(at + length)..].starts_with('(') {
                            return Err(Error::Syntax(at));
                        }
                        (Token::Name(Some(first.to_string()), (!local.is_empty()).then(|| local.to_string())), length)
                    } else if text[next..].starts_with('(') {
                        (Token::Call(first.to_string()), first.len())
                    } else {
                        (Token::Name(None, Some(first.to_string())), first.len())
                    }
                }
            }
        };
        out.push((token, at));
        at += length;
    }
}

struct Parser {
    tokens: Vec<(Token, usize)>,
    at: usize,
    end: usize,
    depth: usize,
    prefixes: Vec<String>,
    /// The index of each prefix in `prefixes`.
    places: std::collections::HashMap<String, usize>,
    /// For each open predicate: it calls `position()`, and it calls `last()`.
    reads: Vec<(bool, bool)>,
}

pub(crate) fn parse(text: &str) -> Result<Parsed, Error> {
    if text.len() > MAX_BYTES {
        return Err(Error::TooLarge);
    }
    let tokens = tokens(text)?;
    // Each token makes at most one expression, one step, and one predicate.
    let bytes = text.len() + tokens.len() * (std::mem::size_of::<Expr>() + std::mem::size_of::<Step>());
    let mut p = Parser { tokens, at: 0, end: text.len(), depth: 0, prefixes: Vec::new(), places: Default::default(), reads: vec![(false, false)] };
    let expr = p.expr()?;
    if p.at < p.tokens.len() {
        return Err(p.error());
    }
    Ok(Parsed { expr, prefixes: std::mem::take(&mut p.prefixes), bytes })
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at).map(|t| &t.0)
    }

    fn eat(&mut self, token: &Token) -> bool {
        let found = self.peek() == Some(token);
        self.at += usize::from(found);
        found
    }

    fn expect(&mut self, token: &Token) -> Result<(), Error> {
        if self.eat(token) { Ok(()) } else { Err(self.error()) }
    }

    fn error(&self) -> Error {
        Error::Syntax(self.tokens.get(self.at).map_or(self.end, |t| t.1))
    }

    /// An expression with each binary operator. The waiting operators are in a list, so a long expression has no depth.
    fn expr(&mut self) -> Result<Expr, Error> {
        if self.depth >= MAX_DEPTH || crate::guard::stack_low() {
            return Err(Error::TooLarge);
        }
        self.depth += 1;
        let (mut operands, mut ops): (Vec<Expr>, Vec<Op>) = (Vec::new(), Vec::new());
        loop {
            let mut signs = 0;
            while self.eat(&Token::Op(Op::Subtract)) {
                signs += 1;
            }
            let operand = self.union()?;
            operands.push(if signs > 0 { Expr::Negative(Box::new(operand), signs % 2 == 1) } else { operand });
            let next = if let Some(Token::Op(op)) = self.peek() { Some(*op) } else { None };
            let level = next.map_or(0, precedence);
            while let Some(op) = ops.pop_if(|op| precedence(*op) >= level) {
                let right = operands.pop().expect("an operand");
                let left = operands.pop().expect("an operand");
                operands.push(join(left, op, right));
            }
            let Some(op) = next else { break };
            self.at += 1;
            ops.push(op);
        }
        self.depth -= 1;
        Ok(operands.pop().expect("an operand"))
    }

    fn union(&mut self) -> Result<Expr, Error> {
        let first = self.path()?;
        if self.peek() != Some(&Token::Pipe) {
            return Ok(first);
        }
        let mut list = vec![first];
        while self.eat(&Token::Pipe) {
            list.push(self.path()?);
        }
        if list.iter().any(|e| e.kind() != Type::Nodes) {
            return Err(self.error());
        }
        Ok(Expr::Union(list))
    }

    fn path(&mut self) -> Result<Expr, Error> {
        let mut steps = Vec::new();
        let mut from = None;
        let root = matches!(self.peek(), Some(Token::Slash | Token::Slashes));
        if root {
            if self.eat(&Token::Slash) && !self.at_step() {
                return Ok(Expr::Path { from, root, steps });
            }
        } else if !self.at_step() {
            let primary = self.primary()?;
            let predicates = self.predicates()?;
            let more = matches!(self.peek(), Some(Token::Slash | Token::Slashes));
            if (more || !predicates.is_empty()) && primary.kind() != Type::Nodes {
                return Err(self.error());
            }
            let filter = if predicates.is_empty() { primary } else { Expr::Filter(Box::new(primary), predicates) };
            if !more {
                return Ok(filter);
            }
            from = Some(Box::new(filter));
            self.eat(&Token::Slash);
        }
        loop {
            if self.eat(&Token::Slashes) {
                let predicates = Vec::new();
                steps.push(Step { axis: Axis::DescendantOrSelf, test: Test::Node, predicates });
            }
            let step = self.step()?;
            // `//a` is `/descendant-or-self::node()/child::a`. Without a position, `/descendant::a` has the same nodes,
            // and the evaluation visits each node one time.
            let all = |s: &Step| s.axis == Axis::DescendantOrSelf && s.test == Test::Node && s.predicates.is_empty();
            if step.axis == Axis::Child && steps.last().is_some_and(all) && step.predicates.iter().all(|p| !p.position) {
                steps.pop();
                steps.push(Step { axis: Axis::Descendant, ..step });
            } else {
                steps.push(step);
            }
            if !self.eat(&Token::Slash) && self.peek() != Some(&Token::Slashes) {
                return Ok(Expr::Path { from, root, steps });
            }
        }
    }

    /// True if the next token starts a step of a location path. A name before a parenthesis is a step if it is the
    /// name of a node type.
    fn at_step(&self) -> bool {
        match self.peek() {
            Some(Token::Dot | Token::Dots | Token::At | Token::Axis(_) | Token::Name(..)) => true,
            Some(Token::Call(name)) => matches!(&**name, "node" | "text" | "comment" | "processing-instruction"),
            _ => false,
        }
    }

    fn step(&mut self) -> Result<Step, Error> {
        for (token, axis) in [(Token::Dot, Axis::Same), (Token::Dots, Axis::Parent)] {
            // These two have no predicates.
            if self.eat(&token) {
                return Ok(Step { axis, test: Test::Node, predicates: Vec::new() });
            }
        }
        let axis = match self.peek() {
            Some(Token::At) => Axis::Attribute,
            Some(Token::Axis(axis)) => *axis,
            _ => Axis::Child,
        };
        if matches!(self.peek(), Some(Token::At | Token::Axis(_))) {
            self.at += 1;
        }
        let error = self.error();
        let Some(token) = self.tokens.get(self.at).map(|t| t.0.clone()) else { return Err(error) };
        self.at += 1;
        let test = match token {
            Token::Name(prefix, local) => {
                let prefix = prefix.map(|p| {
                    let next = self.prefixes.len();
                    let place = *self.places.entry(p.clone()).or_insert(next);
                    if place == next {
                        self.prefixes.push(p);
                    }
                    place
                });
                Test::Name { prefix, local }
            }
            Token::Call(name) => {
                self.expect(&Token::Open)?;
                let test = match &*name {
                    "node" => Test::Node,
                    "text" => Test::Text,
                    "comment" => Test::Comment,
                    "processing-instruction" => {
                        let target = if let Some(Token::Literal(t)) = self.peek() { Some(t.clone()) } else { None };
                        self.at += usize::from(target.is_some());
                        Test::Instruction(target)
                    }
                    _ => return Err(error),
                };
                self.expect(&Token::Close)?;
                test
            }
            _ => return Err(error),
        };
        Ok(Step { axis, test, predicates: self.predicates()? })
    }

    fn predicates(&mut self) -> Result<Vec<Predicate>, Error> {
        let mut out = Vec::new();
        while self.eat(&Token::OpenBracket) {
            self.reads.push((false, false));
            let expr = self.expr()?;
            self.expect(&Token::CloseBracket)?;
            let (position, last) = self.reads.pop().unwrap_or_default();
            let index = if let Expr::Number(n) = expr { Some(n) } else { None };
            out.push(Predicate { position: position || last || expr.kind() == Type::Number, last, index, expr });
        }
        Ok(out)
    }

    fn primary(&mut self) -> Result<Expr, Error> {
        let error = self.error();
        let Some(token) = self.tokens.get(self.at).map(|t| t.0.clone()) else { return Err(error) };
        self.at += 1;
        match token {
            Token::Open => {
                let inner = self.expr()?;
                self.expect(&Token::Close)?;
                Ok(inner)
            }
            Token::Literal(s) => Ok(Expr::String(s)),
            Token::Number(n) => Ok(Expr::Number(n)),
            // The DOM interfaces give an expression no variables. The value is the empty string, as in Chrome.
            Token::Variable => Ok(Expr::String(String::new())),
            Token::Call(name) => {
                let (function, least, most) = Function::find(&name).ok_or(error)?;
                self.expect(&Token::Open)?;
                let mut args = Vec::new();
                if !self.eat(&Token::Close) {
                    loop {
                        args.push(self.expr()?);
                        if !self.eat(&Token::Comma) {
                            break;
                        }
                    }
                    self.expect(&Token::Close)?;
                }
                if args.len() < least || args.len() > most || (function == Function::Count && args[0].kind() != Type::Nodes) {
                    return Err(self.error());
                }
                let reads = self.reads.last_mut().expect("the expression itself");
                reads.0 |= function == Function::Position;
                reads.1 |= function == Function::Last;
                Ok(Expr::Call(function, args))
            }
            _ => Err(error),
        }
    }
}

fn precedence(op: Op) -> u8 {
    match op {
        Op::Or => 1,
        Op::And => 2,
        Op::Equal | Op::NotEqual => 3,
        Op::Less | Op::LessEqual | Op::Greater | Op::GreaterEqual => 4,
        Op::Add | Op::Subtract => 5,
        Op::Multiply | Op::Divide | Op::Modulo => 6,
    }
}

/// `left op right`. An operator with the same precedence goes into the list of `left`.
fn join(left: Expr, op: Op, right: Expr) -> Expr {
    match (op, left) {
        (Op::Or, Expr::Or(mut list)) => {
            list.push(right);
            Expr::Or(list)
        }
        (Op::Or, left) => Expr::Or(vec![left, right]),
        (Op::And, Expr::And(mut list)) => {
            list.push(right);
            Expr::And(list)
        }
        (Op::And, left) => Expr::And(vec![left, right]),
        (_, Expr::Chain(first, mut rest)) if rest.first().is_some_and(|(o, _)| precedence(*o) == precedence(op)) => {
            rest.push((op, right));
            Expr::Chain(first, rest)
        }
        (_, left) => Expr::Chain(Box::new(left), vec![(op, right)]),
    }
}
