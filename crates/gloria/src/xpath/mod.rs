//! XPath 1.0 (docs/browser-design.md, section 12, "XPath"): the syntax tree of an expression. `parse` makes it from a
//! text, and `eval` calculates its value for a node of the DOM tree. The bindings are in `js/xpath.rs` and `js/xpath.js`.
//!
//! An expression is the text of a script, so its length and its depth have limits, and the evaluation counts its work
//! as steps of the task.

pub(crate) mod eval;
mod parse;

pub(crate) use parse::{parse, Error, Parsed};

/// A longer expression is a RangeError.
pub(crate) const MAX_BYTES: usize = 1 << 16;
/// The largest number of parentheses, predicates, and calls that are in each other.
pub(crate) const MAX_DEPTH: usize = 128;

/// The type of a value. The type of each expression is known without its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Type {
    Nodes,
    Number,
    String,
    Boolean,
}

#[derive(Debug)]
pub(crate) enum Expr {
    Or(Vec<Expr>),
    And(Vec<Expr>),
    /// Operators with the same precedence, from left to right. A list has no depth: `1 + 1 + 1 + ...`.
    Chain(Box<Expr>, Vec<(Op, Expr)>),
    /// A number after a list of minus signs. `true`: the number of the signs is odd.
    Negative(Box<Expr>, bool),
    Union(Vec<Expr>),
    /// The steps from a node. Without `from`, the first node is the context node, or the root of its tree (`root`).
    Path { from: Option<Box<Expr>>, root: bool, steps: Vec<Step> },
    Filter(Box<Expr>, Vec<Predicate>),
    String(String),
    Number(f64),
    Call(Function, Vec<Expr>),
}

impl Expr {
    pub(crate) fn kind(&self) -> Type {
        match self {
            Expr::Or(_) | Expr::And(_) => Type::Boolean,
            Expr::Chain(_, rest) => match rest.first() {
                Some((Op::Add | Op::Subtract | Op::Multiply | Op::Divide | Op::Modulo, _)) | None => Type::Number,
                Some(_) => Type::Boolean,
            },
            Expr::Negative(..) | Expr::Number(_) => Type::Number,
            Expr::Union(_) | Expr::Path { .. } | Expr::Filter(..) => Type::Nodes,
            Expr::String(_) => Type::String,
            Expr::Call(f, _) => f.kind(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Or,
    And,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Add,
    Subtract,
    Multiply,
    Divide,
    Modulo,
}

#[derive(Debug)]
pub(crate) struct Step {
    pub axis: Axis,
    pub test: Test,
    pub predicates: Vec<Predicate>,
}

#[derive(Debug)]
pub(crate) struct Predicate {
    pub expr: Expr,
    /// The predicate reads the position of the node: it is a number, or it calls `position()` or `last()`.
    pub position: bool,
    /// The predicate calls `last()`.
    pub last: bool,
    /// The predicate is this number: no node after that position is true.
    pub index: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Axis {
    Ancestor,
    AncestorOrSelf,
    Attribute,
    Child,
    Descendant,
    DescendantOrSelf,
    Following,
    FollowingSibling,
    Namespace,
    Parent,
    Preceding,
    PrecedingSibling,
    Same,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Test {
    Node,
    Text,
    Comment,
    Instruction(Option<String>),
    /// A name. `prefix` is the index of the namespace in the list of the prefixes, and `None` is a name without a
    /// prefix. Without `local`, each name matches (`*`, `a:*`).
    Name { prefix: Option<usize>, local: Option<String> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Function {
    Last,
    Position,
    Count,
    Id,
    LocalName,
    NamespaceUri,
    Name,
    String,
    Concat,
    StartsWith,
    Contains,
    SubstringBefore,
    SubstringAfter,
    Substring,
    StringLength,
    NormalizeSpace,
    Translate,
    Boolean,
    Not,
    True,
    False,
    Lang,
    Number,
    Sum,
    Floor,
    Ceiling,
    Round,
}

impl Function {
    /// The function with a name, with the smallest and the largest number of its arguments.
    fn find(name: &str) -> Option<(Function, usize, usize)> {
        use Function::*;
        Some(match name {
            "last" => (Last, 0, 0),
            "position" => (Position, 0, 0),
            "count" => (Count, 1, 1),
            "id" => (Id, 1, 1),
            "local-name" => (LocalName, 0, 1),
            "namespace-uri" => (NamespaceUri, 0, 1),
            "name" => (Name, 0, 1),
            "string" => (String, 0, 1),
            "concat" => (Concat, 2, usize::MAX),
            "starts-with" => (StartsWith, 2, 2),
            "contains" => (Contains, 2, 2),
            "substring-before" => (SubstringBefore, 2, 2),
            "substring-after" => (SubstringAfter, 2, 2),
            "substring" => (Substring, 2, 3),
            "string-length" => (StringLength, 0, 1),
            "normalize-space" => (NormalizeSpace, 0, 1),
            "translate" => (Translate, 3, 3),
            "boolean" => (Boolean, 1, 1),
            "not" => (Not, 1, 1),
            "true" => (True, 0, 0),
            "false" => (False, 0, 0),
            "lang" => (Lang, 1, 1),
            "number" => (Number, 0, 1),
            "sum" => (Sum, 1, 1),
            "floor" => (Floor, 1, 1),
            "ceiling" => (Ceiling, 1, 1),
            "round" => (Round, 1, 1),
            _ => return None,
        })
    }

    fn kind(self) -> Type {
        use Function::*;
        match self {
            Id => Type::Nodes,
            Last | Position | Count | StringLength | Number | Sum | Floor | Ceiling | Round => Type::Number,
            Boolean | Not | True | False | Lang | StartsWith | Contains => Type::Boolean,
            _ => Type::String,
        }
    }
}

/// The white space of XML: space, tab, CR, and LF. It is not the ASCII white space of HTML, which has FF too.
fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

/// The number of a text (XPath 1.0, section 4.4): digits with one point and one minus sign, with white space around.
pub(crate) fn number_of(text: &str) -> f64 {
    let t = text.trim_matches(is_space);
    let digits = t.strip_prefix('-').unwrap_or(t);
    let ok = digits.bytes().all(|b| b.is_ascii_digit() || b == b'.') && digits.bytes().any(|b| b.is_ascii_digit()) && digits.bytes().filter(|b| *b == b'.').count() <= 1;
    if ok { t.parse().unwrap_or(f64::NAN) } else { f64::NAN }
}

/// The text of a number (XPath 1.0, section 4.2): the shortest digits that give the number again, without an exponent.
pub(crate) fn number_text(n: f64) -> String {
    match n {
        _ if n.is_nan() => "NaN".to_string(),
        f64::INFINITY => "Infinity".to_string(),
        f64::NEG_INFINITY => "-Infinity".to_string(),
        // The number -0 has no sign in its text.
        0.0 => "0".to_string(),
        _ => n.to_string(),
    }
}
