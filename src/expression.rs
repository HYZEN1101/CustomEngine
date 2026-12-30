//! Original expression front end and bounded evaluator. Runtime-dependent
//! queries are explicitly supplied by a context; compiling a trigger must
//! never imply that its gameplay semantics are already implemented.
use std::{fmt, sync::Arc};

pub const MAX_SOURCE: usize = 16 * 1024;
const MAX_TOKENS: usize = 2048;
const MAX_NODES: usize = 2048;
const MAX_DEPTH: usize = 96;
const MAX_ARGS: usize = 16;
const MAX_EVAL_STEPS: usize = 8192;
const MAX_CONTROLLER_STEPS: usize = 32768;
type NodeId = u32;
pub type EntityId = u32;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Int(i32),
    Float(f64),
    Text(Arc<str>),
    /// A DEF name lookup; None represents an absent character, not an empty string.
    Name(Option<Arc<str>>),
}
impl Value {
    pub fn text(s: impl AsRef<str>) -> Self {
        Self::Text(Arc::from(s.as_ref()))
    }
    pub fn number(&self) -> Result<f64, EvalError> {
        match self {
            Self::Int(n) => Ok(f64::from(*n)),
            Self::Float(n) if n.is_finite() => Ok(*n),
            _ => Err(EvalError::new("Expected a finite number")),
        }
    }
    pub fn integer(&self) -> Result<i32, EvalError> {
        match self {
            Self::Int(n) => Ok(*n),
            Self::Float(n)
                if n.is_finite()
                    && n.trunc() >= i32::MIN as f64
                    && n.trunc() <= i32::MAX as f64 =>
            {
                Ok(*n as i32)
            }
            _ => Err(EvalError::new("Expected an integer in i32 range")),
        }
    }
    pub fn truth(&self) -> Result<bool, EvalError> {
        Ok(self.number()? != 0.)
    }
    fn boolean(v: bool) -> Self {
        Self::Int(i32::from(v))
    }
}
impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Int(n) => write!(f, "{n}"),
            Self::Float(n) => write!(f, "{n}"),
            Self::Text(s) => write!(f, "{s:?}"),
            Self::Name(Some(s)) => write!(f, "{s:?}"),
            Self::Name(None) => f.write_str("(absent name)"),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompileError {
    pub offset: usize,
    pub message: String,
}
impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "byte {}: {}", self.offset + 1, self.message)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvalError(pub String);
impl EvalError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}
impl fmt::Display for EvalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Assign,
    Or,
    Xor,
    And,
    BitOr,
    BitXor,
    BitAnd,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Not,
    BitNot,
}
impl Op {
    // Left/right binding powers. Assignment binds above the logical
    // operators: var(0) := 0 || 1 keeps the assignment's zero value.
    fn binding(self) -> Option<(u8, u8)> {
        let p = match self {
            Self::Or => 1,
            Self::Xor => 3,
            Self::And => 5,
            Self::Assign => return Some((7, 7)),
            Self::BitOr => 9,
            Self::BitXor => 11,
            Self::BitAnd => 13,
            Self::Eq | Self::Ne => 15,
            Self::Lt | Self::Le | Self::Gt | Self::Ge => 17,
            Self::Add | Self::Sub => 19,
            Self::Mul | Self::Div | Self::Mod => 21,
            Self::Pow => return Some((23, 23)),
            Self::Not | Self::BitNot => return None,
        };
        Some((p, p + 1))
    }
    fn comparison(self) -> bool {
        matches!(
            self,
            Self::Eq | Self::Ne | Self::Lt | Self::Le | Self::Gt | Self::Ge
        )
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind<'a> {
    Number(&'a str),
    Ident(&'a str),
    Quoted(&'a str),
    Op(Op),
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    End,
}
#[derive(Clone, Copy, Debug)]
struct Token<'a> {
    kind: Kind<'a>,
    offset: usize,
}
fn err(offset: usize, message: impl Into<String>) -> CompileError {
    CompileError {
        offset,
        message: message.into(),
    }
}
fn lex(source: &str) -> Result<Vec<Token<'_>>, CompileError> {
    if source.len() > MAX_SOURCE {
        return Err(err(0, "Expression exceeds source budget"));
    }
    let b = source.as_bytes();
    let mut v = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if v.len() >= MAX_TOKENS {
            return Err(err(i, "Expression token budget exceeded"));
        }
        let start = i;
        let ch = b[i];
        i += 1;
        let kind = match ch {
            b'0'..=b'9' | b'.' if ch != b'.' || b.get(i).is_some_and(u8::is_ascii_digit) => {
                if ch == b'0' && matches!(b.get(i), Some(b'x' | b'X')) {
                    i += 1;
                    while b.get(i).is_some_and(u8::is_ascii_hexdigit) {
                        i += 1;
                    }
                } else {
                    while b.get(i).is_some_and(u8::is_ascii_digit) {
                        i += 1;
                    }
                    if ch != b'.' && b.get(i) == Some(&b'.') {
                        i += 1;
                        while b.get(i).is_some_and(u8::is_ascii_digit) {
                            i += 1;
                        }
                    }
                    if matches!(b.get(i), Some(b'e' | b'E')) {
                        i += 1;
                        if matches!(b.get(i), Some(b'+' | b'-')) {
                            i += 1;
                        }
                        while b.get(i).is_some_and(u8::is_ascii_digit) {
                            i += 1;
                        }
                    }
                }
                Kind::Number(&source[start..i])
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                while b
                    .get(i)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'.')
                {
                    i += 1;
                }
                Kind::Ident(&source[start..i])
            }
            b'"' => {
                let mut closed = false;
                while i < b.len() {
                    if b[i] == b'\\' && matches!(b.get(i + 1), Some(b'"' | b'\\')) {
                        i += 2;
                        continue;
                    }
                    if b[i] == b'"' {
                        closed = true;
                        break;
                    }
                    i += 1;
                }
                if !closed {
                    return Err(err(start, "Unterminated string"));
                }
                let s = &source[start + 1..i];
                i += 1;
                Kind::Quoted(s)
            }
            b'(' => Kind::LParen,
            b')' => Kind::RParen,
            b'[' => Kind::LBracket,
            b']' => Kind::RBracket,
            b',' => Kind::Comma,
            _ => {
                let next = b.get(i).copied();
                let (op, extra) = match (ch, next) {
                    (b':', Some(b'=')) => (Op::Assign, true),
                    (b'|', Some(b'|')) => (Op::Or, true),
                    (b'^', Some(b'^')) => (Op::Xor, true),
                    (b'&', Some(b'&')) => (Op::And, true),
                    (b'=', Some(b'=')) => (Op::Eq, true),
                    (b'!', Some(b'=')) => (Op::Ne, true),
                    (b'<', Some(b'=')) => (Op::Le, true),
                    (b'>', Some(b'=')) => (Op::Ge, true),
                    (b'*', Some(b'*')) => (Op::Pow, true),
                    (b'|', _) => (Op::BitOr, false),
                    (b'^', _) => (Op::BitXor, false),
                    (b'&', _) => (Op::BitAnd, false),
                    (b'=', _) => (Op::Eq, false),
                    (b'<', _) => (Op::Lt, false),
                    (b'>', _) => (Op::Gt, false),
                    (b'+', _) => (Op::Add, false),
                    (b'-', _) => (Op::Sub, false),
                    (b'*', _) => (Op::Mul, false),
                    (b'/', _) => (Op::Div, false),
                    (b'%', _) => (Op::Mod, false),
                    (b'!', _) => (Op::Not, false),
                    (b'~', _) => (Op::BitNot, false),
                    _ => {
                        return Err(err(
                            start,
                            format!(
                                "Unexpected character {:?}",
                                source[start..].chars().next().unwrap()
                            ),
                        ));
                    }
                };
                i += usize::from(extra);
                Kind::Op(op)
            }
        };
        v.push(Token {
            kind,
            offset: start,
        });
    }
    v.push(Token {
        kind: Kind::End,
        offset: b.len(),
    });
    Ok(v)
}
#[derive(Debug)]
enum Node {
    Literal(Value),
    Query {
        name: Arc<str>,
        args: Box<[NodeId]>,
    },
    Redirect {
        selector: Arc<str>,
        index: Option<NodeId>,
        body: NodeId,
    },
    Unary(Op, NodeId),
    Binary(Op, NodeId, NodeId),
    Range {
        low: NodeId,
        high: NodeId,
        low_closed: bool,
        high_closed: bool,
    },
}
#[derive(Debug)]
pub struct Program {
    nodes: Vec<Node>,
    root: NodeId,
    // Conservative retained allocation estimate (node buffer, query arguments
    // and strings). The importer's aggregate budget also caps node count.
    bytes: usize,
}
impl Program {
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }
    pub fn estimated_bytes(&self) -> usize {
        self.bytes
    }
    /// Static result branches only, never constants in predicates or indices.
    pub(crate) fn static_integer_choices(&self) -> Vec<i32> {
        let mut work = vec![self.root];
        let mut result = Vec::new();
        while let Some(id) = work.pop() {
            match &self.nodes[id as usize] {
                Node::Literal(value) => {
                    if let Ok(v) = value.integer() {
                        result.push(v);
                    }
                }
                Node::Query { name, args }
                    if matches!(name.as_ref(), "ifelse" | "cond") && args.len() == 3 =>
                {
                    work.push(args[2]);
                    work.push(args[1]);
                }
                _ => {}
            }
        }
        result
    }
    pub fn queries(&self) -> impl Iterator<Item = &str> {
        self.nodes.iter().filter_map(|node| match node {
            Node::Query { name, .. } => Some(name.as_ref()),
            Node::Redirect { selector, .. } => Some(selector.as_ref()),
            _ => None,
        })
    }
    /// Required adapter names, excluding math, conditionals and the seeded
    /// RNG handled by the evaluator. The flag distinguishes selectors.
    pub fn context_requirements(&self) -> impl Iterator<Item = (&str, bool)> {
        self.nodes.iter().filter_map(|node| match node {
            Node::Redirect { selector, .. } => Some((selector.as_ref(), true)),
            Node::Query { name, args }
                if !matches!(name.as_ref(), "cond" | "ifelse")
                    && !(name.as_ref() == "random" && args.is_empty())
                    && !matches!(
                        name.as_ref(),
                        "abs"
                            | "floor"
                            | "ceil"
                            | "exp"
                            | "ln"
                            | "log"
                            | "sin"
                            | "cos"
                            | "tan"
                            | "asin"
                            | "acos"
                            | "atan"
                            | "sqrt"
                            | "min"
                            | "max"
                            | "atan2"
                            | "pow"
                    ) =>
            {
                Some((name.as_ref(), false))
            }
            _ => None,
        })
    }
}

struct Parser<'a> {
    tokens: Vec<Token<'a>>,
    pos: usize,
    nodes: Vec<Node>,
    depth: usize,
}
impl<'a> Parser<'a> {
    fn kind(&self) -> Kind<'a> {
        self.tokens[self.pos].kind
    }
    fn error(&self, m: impl Into<String>) -> CompileError {
        err(self.tokens[self.pos].offset, m)
    }
    fn next(&mut self) -> Kind<'a> {
        let k = self.kind();
        if k != Kind::End {
            self.pos += 1;
        }
        k
    }
    fn accept(&mut self, k: Kind<'a>) -> bool {
        if self.kind() == k {
            self.next();
            true
        } else {
            false
        }
    }
    fn expect(&mut self, k: Kind<'a>) -> Result<(), CompileError> {
        if self.accept(k) {
            Ok(())
        } else {
            Err(self.error(format!("Expected {k:?}")))
        }
    }
    fn push(&mut self, n: Node) -> Result<NodeId, CompileError> {
        if self.nodes.len() >= MAX_NODES {
            return Err(self.error("Expression node budget exceeded"));
        }
        let id = self.nodes.len() as NodeId;
        self.nodes.push(n);
        Ok(id)
    }
    fn literal(&mut self, v: Value) -> Result<NodeId, CompileError> {
        self.push(Node::Literal(v))
    }
    fn query(&mut self, name: &str, args: Vec<NodeId>) -> Result<NodeId, CompileError> {
        self.push(Node::Query {
            name: Arc::from(name),
            args: args.into_boxed_slice(),
        })
    }
    fn binary(&mut self, op: Op, l: NodeId, r: NodeId) -> Result<NodeId, CompileError> {
        self.push(Node::Binary(op, l, r))
    }
    fn expr(&mut self, min: u8, delim: bool) -> Result<NodeId, CompileError> {
        if self.depth >= MAX_DEPTH {
            return Err(self.error("Expression nesting limit exceeded"));
        }
        self.depth += 1;
        let result = self.expr_inner(min, delim);
        self.depth -= 1;
        result
    }
    fn expr_inner(&mut self, min: u8, delim: bool) -> Result<NodeId, CompileError> {
        let mut left = self.prefix(delim)?;
        while let Kind::Op(op) = self.kind() {
            let Some((l, r)) = op.binding() else { break };
            if l < min {
                break;
            }
            self.next();
            let right = self.expr(r, delim)?;
            left = self.binary(op, left, right)?;
        }
        Ok(left)
    }
    fn prefix(&mut self, delim: bool) -> Result<NodeId, CompileError> {
        let offset = self.tokens[self.pos].offset;
        match self.next() {
            Kind::Number(s) => {
                let v = if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                    Value::Int(
                        u32::from_str_radix(h, 16)
                            .map_err(|_| err(offset, "Invalid hex integer"))?
                            as i32,
                    )
                } else if s.contains(['.', 'e', 'E']) {
                    let n = s
                        .parse::<f64>()
                        .ok()
                        .filter(|n| n.is_finite())
                        .ok_or_else(|| err(offset, "Invalid float"))?;
                    Value::Float(n)
                } else {
                    Value::Int(
                        s.parse::<u32>()
                            .map_err(|_| err(offset, "Integer exceeds 32 bits"))?
                            as i32,
                    )
                };
                self.literal(v)
            }
            Kind::Quoted(s) => {
                let mut out = String::new();
                let mut chars = s.chars().peekable();
                while let Some(c) = chars.next() {
                    if c == '\\' && matches!(chars.peek(), Some('"' | '\\')) {
                        out.push(chars.next().unwrap());
                    } else {
                        out.push(c);
                    }
                }
                self.literal(Value::text(out))
            }
            Kind::Op(op @ (Op::Add | Op::Sub | Op::Not | Op::BitNot)) => {
                let v = self.expr(25, delim)?;
                self.push(Node::Unary(op, v))
            }
            Kind::LParen | Kind::LBracket => {
                let closed = self.tokens[self.pos - 1].kind == Kind::LBracket;
                // Parentheses can group the legacy comma-time syntax, e.g.
                // (animelem = 1, 0), as well as ordinary intervals.
                let lo = self.expr(0, closed)?;
                if self.accept(Kind::Comma) {
                    let hi = self.expr(0, true)?;
                    let high_closed = match self.next() {
                        Kind::RBracket => true,
                        Kind::RParen => false,
                        _ => return Err(self.error("Expected interval closing bracket")),
                    };
                    self.push(Node::Range {
                        low: lo,
                        high: hi,
                        low_closed: closed,
                        high_closed,
                    })
                } else if !closed {
                    self.expect(Kind::RParen)?;
                    Ok(lo)
                } else {
                    Err(self.error("Expected interval comma"))
                }
            }
            Kind::Ident(s) => self.identifier(s, delim),
            _ => Err(err(offset, "Expected expression operand")),
        }
    }
    fn comparison_tail(&mut self, left: NodeId, delim: bool) -> Result<NodeId, CompileError> {
        let op = match self.kind() {
            Kind::Op(op) if op.comparison() => {
                self.next();
                op
            }
            _ => Op::Eq,
        };
        let rhs = self.expr(18, delim)?;
        self.binary(op, left, rhs)
    }
    fn comma_tail(&self, delim: bool) -> bool {
        self.kind() == Kind::Comma
            && (!delim
                || matches!(self.tokens.get(self.pos+1).map(|t|t.kind),Some(Kind::Op(op)) if op.comparison()))
    }
    fn identifier(&mut self, s: &str, delim: bool) -> Result<NodeId, CompileError> {
        let mut name = s.to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "pos"
                | "vel"
                | "screenpos"
                | "p2dist"
                | "p2bodydist"
                | "parentdist"
                | "rootdist"
                | "hitvel"
                | "stagefrontedge"
                | "stagebackedge"
        ) && let Kind::Ident(axis) = self.kind()
            && matches!(axis.to_ascii_lowercase().as_str(), "x" | "y" | "z")
        {
            self.next();
            name.push(' ');
            name.push_str(&axis.to_ascii_lowercase());
        }
        let mut args = Vec::new();
        let mut has_call = false;
        if self.accept(Kind::LParen) {
            has_call = true;
            if !self.accept(Kind::RParen) {
                loop {
                    if args.len() >= MAX_ARGS {
                        return Err(self.error("Too many function arguments"));
                    }
                    // Names in these legacy queries are symbolic fields,
                    // not separate triggers to evaluate.
                    let value =
                        if matches!(name.as_str(), "const" | "gethitvar" | "stagevar" | "hitvar")
                            && let Kind::Ident(field) = self.kind()
                        {
                            self.next();
                            self.literal(Value::text(field.to_ascii_lowercase()))?
                        } else {
                            self.expr(0, true)?
                        };
                    args.push(value);
                    if self.accept(Kind::RParen) {
                        break;
                    }
                    self.expect(Kind::Comma)?;
                }
            }
        }
        let redirect = matches!(
            name.as_str(),
            "root"
                | "parent"
                | "enemy"
                | "enemynear"
                | "helper"
                | "target"
                | "partner"
                | "playerid"
                | "p2"
        );
        if redirect && self.accept(Kind::Comma) {
            if args.len() > 1 {
                return Err(self.error("Redirection accepts at most one selector argument"));
            }
            // Only the next operand is evaluated in the target context.
            // Arithmetic and comparisons around it belong to the caller.
            let body = self.expr(25, delim)?;
            return self.push(Node::Redirect {
                selector: Arc::from(name),
                index: args.first().copied(),
                body,
            });
        }
        // Legacy numeric constants are values, not entity-dependent queries.
        if !has_call {
            match name.as_str() {
                "pi" => return self.literal(Value::Float(f64::from(std::f32::consts::PI))),
                "e" => return self.literal(Value::Float(f64::from(std::f32::consts::E))),
                _ => {}
            }
        }
        if !has_call
            && matches!(
                name.as_str(),
                "s" | "c"
                    | "a"
                    | "l"
                    | "i"
                    | "h"
                    | "u"
                    | "n"
                    | "single"
                    | "simul"
                    | "turns"
                    | "tag"
            )
        {
            return self.literal(Value::text(name));
        }
        // These legacy trigger forms have comma operands without ordinary
        // function-call syntax. Normalize them to explicit context queries.
        let cmp = match self.kind() {
            Kind::Op(op @ (Op::Eq | Op::Ne)) => Some(op),
            _ => None,
        };
        if !has_call && name == "animelem" && cmp == Some(Op::Eq) {
            self.next();
            let index = self.expr(18, true)?;
            let time = self.query("animelemtime", vec![index])?;
            // Legacy AnimElem performs its comparison only for an existing
            // element. Explicit AnimElemTime retains its numeric-zero fallback.
            let valid = self.query("animelemvalid", vec![index])?;
            let comparison = if self.comma_tail(delim) {
                self.next();
                self.comparison_tail(time, delim)?
            } else {
                let zero = self.literal(Value::Int(0))?;
                self.binary(Op::Eq, time, zero)?
            };
            return self.binary(Op::And, valid, comparison);
        }
        if !has_call
            && name == "timemod"
            && let Some(op) = cmp
        {
            self.next();
            let divisor = self.expr(18, true)?;
            self.expect(Kind::Comma)?;
            let rem = self.expr(18, delim)?;
            let time = self.query("time", vec![])?;
            let modulo = self.binary(Op::Mod, time, divisor)?;
            return self.binary(op, modulo, rem);
        }
        if !has_call
            && name == "command"
            && let Some(op) = cmp
        {
            self.next();
            let value = self.expr(18, delim)?;
            let query = self.query("command", vec![value])?;
            return if op == Op::Ne {
                self.push(Node::Unary(Op::Not, query))
            } else {
                Ok(query)
            };
        }
        if !has_call
            && name == "hitdefattr"
            && let Some(op) = cmp
        {
            self.next();
            let state = if let Kind::Ident(s) = self.kind() {
                self.next();
                s.to_ascii_lowercase()
            } else {
                String::new()
            };
            self.expect(Kind::Comma)?;
            let mut parts = vec![self.literal(Value::text(state))?];
            loop {
                let Kind::Ident(attr) = self.next() else {
                    return Err(self.error("Expected hit attribute"));
                };
                let a = attr.to_ascii_lowercase();
                if !attack_attr(&a) {
                    return Err(self.error("Unrecognized hit attribute"));
                }
                parts.push(self.literal(Value::text(a))?);
                if parts.len() > MAX_ARGS {
                    return Err(self.error("Too many hit attributes"));
                }
                if self.kind() != Kind::Comma
                    || !matches!(self.tokens.get(self.pos+1).map(|t|t.kind),Some(Kind::Ident(s)) if attack_attr(&s.to_ascii_lowercase()))
                {
                    break;
                }
                self.next();
            }
            let query = self.query("hitdefattr", parts)?;
            return if op == Op::Ne {
                self.push(Node::Unary(Op::Not, query))
            } else {
                Ok(query)
            };
        }
        for stem in ["projhit", "projcontact", "projguarded"] {
            if name == stem
                || name
                    .strip_prefix(stem)
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            {
                if name != stem {
                    if has_call {
                        return Err(self.error("Projectile ID specified twice"));
                    }
                    let id = name[stem.len()..]
                        .parse::<u32>()
                        .map_err(|_| self.error("Invalid projectile ID"))?;
                    args.push(self.literal(Value::Int(id as i32))?);
                }
                if args.is_empty() {
                    args.push(self.literal(Value::Int(0))?);
                }
                if args.len() != 1 {
                    return Err(self.error("Projectile trigger requires one ID"));
                }
                let id = args[0];
                let flag = self.query(stem, args)?;
                if let Some(op) = cmp {
                    self.next();
                    let value = self.expr(18, true)?;
                    let first = self.binary(op, flag, value)?;
                    if self.comma_tail(delim) {
                        self.next();
                        let time = self.query(&format!("{stem}time"), vec![id])?;
                        let second = self.comparison_tail(time, delim)?;
                        let zero = self.literal(Value::Int(0))?;
                        let exists = self.binary(Op::Ge, time, zero)?;
                        let matches = self.binary(Op::And, exists, second)?;
                        return self.binary(op, matches, value);
                    }
                    return Ok(first);
                }
                return Ok(flag);
            }
        }
        self.query(&name, args)
    }
}
fn attack_attr(a: &str) -> bool {
    matches!(
        a,
        "na" | "sa" | "ha" | "np" | "sp" | "hp" | "nt" | "st" | "ht" | "aa" | "ap" | "at"
    )
}

/// Let the expression grammar consume redirections and nested commas
/// before deciding where the next controller parameter starts.
pub(crate) fn parameter_boundary(source: &str) -> Option<usize> {
    let mut p = Parser {
        tokens: lex(source).ok()?,
        pos: 0,
        nodes: Vec::new(),
        depth: 0,
    };
    p.expr(0, true).ok()?;
    (p.kind() == Kind::Comma).then(|| p.tokens[p.pos].offset)
}

pub fn compile(source: &str) -> Result<Program, CompileError> {
    let mut p = Parser {
        tokens: lex(source)?,
        pos: 0,
        nodes: Vec::new(),
        depth: 0,
    };
    let root = p.expr(0, false)?;
    if p.kind() != Kind::End {
        return Err(p.error("Unexpected trailing expression text"));
    }
    // A range has no standalone scalar meaning. Assignment LHS validation
    // is performed structurally as well as at execution time.
    let mut compared_ranges = vec![false; p.nodes.len()];
    for node in &p.nodes {
        if let Node::Binary(Op::Assign, left, _) = node
            && !assignable(&p.nodes, *left)
        {
            return Err(err(0, "Assignment target must be var/fvar/sysvar/sysfvar"));
        }
        if let Node::Binary(Op::Eq | Op::Ne, _, right) = node {
            if matches!(p.nodes[*right as usize], Node::Range { .. }) {
                compared_ranges[*right as usize] = true;
            }
        }
    }
    if p.nodes
        .iter()
        .enumerate()
        .any(|(i, n)| matches!(n, Node::Range { .. }) && !compared_ranges[i])
    {
        return Err(err(
            0,
            "Interval requires equality or inequality comparison",
        ));
    }
    let bytes = p.nodes.capacity() * std::mem::size_of::<Node>()
        + p.nodes
            .iter()
            .map(|n| match n {
                Node::Query { name, args } => {
                    name.len() + 32 + args.len() * std::mem::size_of::<NodeId>()
                }
                Node::Redirect { selector, .. } => selector.len() + 32,
                Node::Literal(Value::Text(s)) => s.len() + 32,
                _ => 0,
            })
            .sum::<usize>();
    Ok(Program {
        nodes: p.nodes,
        root,
        bytes,
    })
}
fn assignable(nodes: &[Node], mut id: NodeId) -> bool {
    loop {
        match &nodes[id as usize] {
            Node::Redirect { body, .. } => id = *body,
            Node::Query { name, args } => {
                return matches!(name.as_ref(), "var" | "fvar" | "sysvar" | "sysfvar")
                    && args.len() == 1;
            }
            _ => return false,
        }
    }
}

/// The evaluator deliberately cannot manufacture absent entities, commands,
/// hit data or game queries. A future battle runtime implements this trait.
pub trait Context {
    fn query(&mut self, entity: EntityId, name: &str, args: &[Value]) -> Result<Value, EvalError>;
    fn redirect(
        &mut self,
        _entity: EntityId,
        selector: &str,
        _index: Option<i32>,
    ) -> Result<EntityId, EvalError> {
        Err(EvalError::new(format!(
            "Unavailable entity selector: {selector}"
        )))
    }
    /// A context implementing a legacy numeric bottom may opt in for a
    /// failed read redirect. Never use this for redirected assignment.
    fn missing_redirect_value(&self, _selector: &str, _error: &EvalError) -> Option<Value> {
        None
    }
    fn set_var(
        &mut self,
        _entity: EntityId,
        _name: &str,
        _index: i32,
        _value: Value,
    ) -> Result<Value, EvalError> {
        Err(EvalError::new(
            "Variable assignment is unavailable in this context",
        ))
    }
}

/// Explicit seed, replayable state, no OS entropy or frame-clock dependence.
#[derive(Clone, Debug)]
pub struct Evaluator {
    random: u64,
    remaining: usize,
    tick_remaining: Option<usize>,
}
impl Evaluator {
    pub fn new(seed: u64) -> Self {
        Self {
            random: seed,
            remaining: MAX_EVAL_STEPS,
            tick_remaining: None,
        }
    }
    fn random(&mut self) -> i32 {
        self.random_below(1000) as i32
    }
    pub(crate) fn random_below(&mut self, upper: u32) -> u32 {
        self.random_span(u64::from(upper.max(1))) as u32
    }
    pub(crate) fn random_span(&mut self, upper: u64) -> u64 {
        // SplitMix64: fixed integer operations, independent of platform.
        self.random = self.random.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.random;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        (z ^ (z >> 31)) % upper.max(1)
    }
    pub fn eval(
        &mut self,
        p: &Program,
        ctx: &mut impl Context,
        entity: EntityId,
    ) -> Result<Value, EvalError> {
        self.remaining = MAX_EVAL_STEPS;
        self.eval_next(p, ctx, entity)
    }
    pub(crate) fn begin_controller(&mut self) {
        self.remaining = MAX_CONTROLLER_STEPS;
    }
    pub(crate) fn eval_next(
        &mut self,
        p: &Program,
        ctx: &mut impl Context,
        entity: EntityId,
    ) -> Result<Value, EvalError> {
        let v = self.node(p, p.root, ctx, entity, 0)?;
        if matches!(&v,Value::Float(n) if !n.is_finite()) {
            return Err(EvalError::new("Non-finite context value"));
        }
        Ok(v)
    }
    pub(crate) fn begin_tick(&mut self, budget: usize) {
        self.tick_remaining = Some(budget);
    }
    pub(crate) fn end_tick(&mut self) {
        self.tick_remaining = None;
    }
    pub(crate) fn tick_exhausted(&self) -> bool {
        self.tick_remaining == Some(0)
    }
    fn charge(&mut self, depth: usize) -> Result<(), EvalError> {
        if depth >= MAX_DEPTH || self.remaining == 0 {
            return Err(EvalError::new("Expression evaluation budget exceeded"));
        }
        if let Some(left) = &mut self.tick_remaining {
            if *left == 0 {
                return Err(EvalError::new("Tick expression budget exceeded"));
            }
            *left -= 1;
        }
        self.remaining -= 1;
        Ok(())
    }
    fn node(
        &mut self,
        p: &Program,
        id: NodeId,
        ctx: &mut impl Context,
        entity: EntityId,
        depth: usize,
    ) -> Result<Value, EvalError> {
        self.charge(depth)?;
        let d = depth + 1;
        match &p.nodes[id as usize] {
            Node::Literal(v) => Ok(v.clone()),
            Node::Range { .. } => Err(EvalError::new("Interval requires = or !=")),
            Node::Redirect {
                selector,
                index,
                body,
            } => {
                let which = index
                    .map(|i| self.node(p, i, ctx, entity, d).and_then(|v| v.integer()))
                    .transpose()?;
                match ctx.redirect(entity, selector, which) {
                    Ok(target) => self.node(p, *body, ctx, target, d),
                    Err(error) => ctx.missing_redirect_value(selector, &error).ok_or(error),
                }
            }
            Node::Unary(op, id) => {
                let v = self.node(p, *id, ctx, entity, d)?;
                match op {
                    Op::Add => {
                        v.number()?;
                        Ok(v)
                    }
                    Op::Sub => match v {
                        Value::Int(n) => Ok(Value::Int(n.wrapping_neg())),
                        _ => finite(-v.number()?),
                    },
                    Op::Not => Ok(Value::boolean(!v.truth()?)),
                    Op::BitNot => Ok(Value::Int(!v.integer()?)),
                    _ => Err(EvalError::new("Invalid unary operator")),
                }
            }
            Node::Binary(op, left, right) => {
                if *op == Op::Assign {
                    let v = self.node(p, *right, ctx, entity, d)?;
                    return self.assign(p, *left, ctx, entity, d, v);
                }
                let a = self.node(p, *left, ctx, entity, d)?;
                if *op == Op::And && !a.truth()? {
                    return Ok(Value::Int(0));
                }
                if *op == Op::Or && a.truth()? {
                    return Ok(Value::Int(1));
                }
                if let Node::Range {
                    low,
                    high,
                    low_closed,
                    high_closed,
                } = &p.nodes[*right as usize]
                {
                    if !matches!(op, Op::Eq | Op::Ne) {
                        return Err(EvalError::new("Interval requires = or !="));
                    }
                    let n = a.number()?;
                    let lo = self.node(p, *low, ctx, entity, d)?.number()?;
                    let hi = self.node(p, *high, ctx, entity, d)?.number()?;
                    let inside = (if *low_closed { n >= lo } else { n > lo })
                        && (if *high_closed { n <= hi } else { n < hi });
                    return Ok(Value::boolean(if *op == Op::Ne { !inside } else { inside }));
                }
                let b = self.node(p, *right, ctx, entity, d)?;
                binary(*op, a, b)
            }
            Node::Query { name, args } => {
                if name.as_ref() == "random" && args.is_empty() {
                    return Ok(Value::Int(self.random()));
                }
                if name.as_ref() == "cond" || name.as_ref() == "ifelse" {
                    if args.len() != 3 {
                        return Err(EvalError::new("Conditional requires three arguments"));
                    }
                    let truth = self.node(p, args[0], ctx, entity, d)?.truth()?;
                    if name.as_ref() == "cond" {
                        return self.node(p, args[if truth { 1 } else { 2 }], ctx, entity, d);
                    }
                    // IfElse is eager; Cond only evaluates the selected branch.
                    let a = self.node(p, args[1], ctx, entity, d)?;
                    let b = self.node(p, args[2], ctx, entity, d)?;
                    return Ok(if truth { a } else { b });
                }
                // The common zero/one/two-argument query path allocates no
                // argument Vec at evaluation time.
                let mut stack: [Value; 4] = std::array::from_fn(|_| Value::Int(0));
                let mut heap = Vec::new();
                let output = if args.len() <= stack.len() {
                    for (i, id) in args.iter().enumerate() {
                        stack[i] = self.node(p, *id, ctx, entity, d)?;
                    }
                    &stack[..args.len()]
                } else {
                    for id in args.iter() {
                        heap.push(self.node(p, *id, ctx, entity, d)?);
                    }
                    &heap[..]
                };
                if let Some(v) = builtin(name, output)? {
                    Ok(v)
                } else {
                    ctx.query(entity, name, output)
                }
            }
        }
    }
    fn assign(
        &mut self,
        p: &Program,
        id: NodeId,
        ctx: &mut impl Context,
        entity: EntityId,
        depth: usize,
        value: Value,
    ) -> Result<Value, EvalError> {
        self.charge(depth)?;
        match &p.nodes[id as usize] {
            Node::Query { name, args }
                if args.len() == 1
                    && matches!(name.as_ref(), "var" | "fvar" | "sysvar" | "sysfvar") =>
            {
                let index = self.node(p, args[0], ctx, entity, depth + 1)?.integer()?;
                ctx.set_var(entity, name, index, value)
            }
            Node::Redirect {
                selector,
                index,
                body,
            } => {
                let which = index
                    .map(|i| {
                        self.node(p, i, ctx, entity, depth + 1)
                            .and_then(|v| v.integer())
                    })
                    .transpose()?;
                let target = ctx.redirect(entity, selector, which)?;
                self.assign(p, *body, ctx, target, depth + 1, value)
            }
            _ => Err(EvalError::new("Invalid assignment target")),
        }
    }
}
fn finite(n: f64) -> Result<Value, EvalError> {
    if n.is_finite() {
        Ok(Value::Float(n))
    } else {
        Err(EvalError::new("Non-finite numeric result"))
    }
}
fn binary(op: Op, a: Value, b: Value) -> Result<Value, EvalError> {
    match op {
        Op::Or | Op::And | Op::Xor => {
            let (a, b) = (a.truth()?, b.truth()?);
            return Ok(Value::boolean(match op {
                Op::Or => a || b,
                Op::And => a && b,
                _ => a ^ b,
            }));
        }
        Op::BitOr | Op::BitAnd | Op::BitXor => {
            let (a, b) = (a.integer()?, b.integer()?);
            return Ok(Value::Int(match op {
                Op::BitOr => a | b,
                Op::BitAnd => a & b,
                _ => a ^ b,
            }));
        }
        Op::Eq | Op::Ne
            if matches!(
                (&a, &b),
                (Value::Name(_), Value::Text(_))
                    | (Value::Text(_), Value::Name(_))
                    | (Value::Name(_), Value::Name(_))
            ) =>
        {
            fn name(v: &Value) -> Option<&str> {
                match v {
                    Value::Text(s) | Value::Name(Some(s)) => Some(s),
                    _ => None,
                }
            }
            let same = name(&a)
                .zip(name(&b))
                .is_some_and(|(x, y)| x.eq_ignore_ascii_case(y));
            return Ok(Value::boolean(same == (op == Op::Eq)));
        }
        Op::Eq | Op::Ne if matches!((&a, &b), (Value::Text(_), Value::Text(_))) => {
            return Ok(Value::boolean((a == b) == (op == Op::Eq)));
        }
        Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge => {
            let (a, b) = (a.number()?, b.number()?);
            return Ok(Value::boolean(match op {
                Op::Eq => a == b,
                Op::Ne => a != b,
                Op::Lt => a < b,
                Op::Le => a <= b,
                Op::Gt => a > b,
                _ => a >= b,
            }));
        }
        _ => {}
    }
    if let (Value::Int(x), Value::Int(y)) = (&a, &b) {
        let (x, y) = (*x, *y);
        let n = match op {
            Op::Add => x.wrapping_add(y),
            Op::Sub => x.wrapping_sub(y),
            Op::Mul => x.wrapping_mul(y),
            Op::Div if y != 0 => x.wrapping_div(y),
            Op::Mod if y != 0 => x.wrapping_rem(y),
            Op::Pow if y >= 0 => x.wrapping_pow(y as u32),
            Op::Div | Op::Mod => return Err(EvalError::new("Division by zero")),
            Op::Pow => return finite(f64::from(x).powf(f64::from(y))),
            _ => return Err(EvalError::new("Invalid binary operator")),
        };
        return Ok(Value::Int(n));
    }
    let (x, y) = (a.number()?, b.number()?);
    finite(match op {
        Op::Add => x + y,
        Op::Sub => x - y,
        Op::Mul => x * y,
        Op::Div if y != 0. => x / y,
        Op::Mod if y != 0. => x % y,
        Op::Pow => x.powf(y),
        Op::Div | Op::Mod => return Err(EvalError::new("Division by zero")),
        _ => return Err(EvalError::new("Invalid binary operator")),
    })
}
fn builtin(name: &str, args: &[Value]) -> Result<Option<Value>, EvalError> {
    let unary = matches!(
        name,
        "abs"
            | "floor"
            | "ceil"
            | "exp"
            | "ln"
            | "log"
            | "sin"
            | "cos"
            | "tan"
            | "asin"
            | "acos"
            | "atan"
            | "sqrt"
    );
    let double = matches!(name, "min" | "max" | "atan2" | "pow");
    if !unary && !double {
        return Ok(None);
    }
    if name == "log" && args.len() == 2 {
        return finite(args[1].number()?.log(args[0].number()?)).map(Some);
    }
    if args.len() != if unary { 1 } else { 2 } {
        return Err(EvalError::new(format!("Wrong argument count for {name}")));
    }
    if name == "abs"
        && let Value::Int(n) = args[0]
    {
        return Ok(Some(Value::Int(n.wrapping_abs())));
    }
    let n = args[0].number()?;
    if matches!(name, "floor" | "ceil") {
        let n = if name == "floor" { n.floor() } else { n.ceil() };
        return Value::Float(n).integer().map(|v| Some(Value::Int(v)));
    }
    let v = match name {
        "abs" => n.abs(),
        "exp" => n.exp(),
        "ln" => n.ln(),
        "log" => n.log10(),
        "sin" => n.sin(),
        "cos" => n.cos(),
        "tan" => n.tan(),
        "asin" => n.asin(),
        "acos" => n.acos(),
        "atan" => n.atan(),
        "sqrt" => n.sqrt(),
        "min" => n.min(args[1].number()?),
        "max" => n.max(args[1].number()?),
        "atan2" => n.atan2(args[1].number()?),
        "pow" => n.powf(args[1].number()?),
        _ => unreachable!(),
    };
    finite(v).map(Some)
}
