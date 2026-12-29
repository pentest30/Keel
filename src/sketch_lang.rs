//! The language of sketch files: expressions, statements, templates and `for` bindings
//! (docs/sketch-format.md, section 3).
//!
//! The language is closed: no arithmetic, no numbers, no order on indices, and no
//! function but the run predicates. A parse error gives the column in the string (from 1),
//! so that `keel sketch check` can point at the faulty character.
//!
//! A library (`format: 2`, `library`) uses the same grammar with a few forms more
//! (`Grammar::Library`): `more(x)`, sums of the problem's constants, and calls of a named
//! list of statements.

/// Byte offsets in the parsed string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ExprKind {
    Bool(bool),
    None,
    New,
    SelfIdx,
    Name(String),
    Index(Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    SetLit(Vec<Expr>),
    Comp {
        var: String,
        index: String,
        body: Box<Expr>,
    },
    Quant {
        all: bool,
        var: String,
        index: String,
        body: Box<Expr>,
    },
    Running(RunRef),
    AtFirst(RunRef),
    At(RunRef, String),
    Str(Template),
    /// `more(x)`: one more, for a counter that stops at `many` (libraries).
    More(Box<Expr>),
    /// `sum f in op if P: x`: numbers added over an index (libraries).
    Sum {
        var: String,
        index: String,
        cond: Option<Box<Expr>>,
        body: Box<Expr>,
    },
}

/// Which file the text comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Grammar {
    #[default]
    Sketch,
    Library,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Or,
    And,
    Implies,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    Union,
    Diff,
}

/// A run, with the index it serves when it has `per`.
#[derive(Clone, Debug, PartialEq)]
pub struct RunRef {
    pub run: String,
    pub arg: Option<Box<Expr>>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stmt {
    Let(String, Expr),
    Assign {
        target: String,
        index: Option<Expr>,
        value: Expr,
    },
    If(Expr, Box<Stmt>),
    Start(RunRef),
    Stop(RunRef),
    /// `publish(self)`: a named list of statements (libraries).
    Call(String, Expr),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Template(pub Vec<Piece>);

#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Text(String),
    Hole(Expr),
    For {
        var: String,
        index: String,
        cond: Option<Expr>,
        item: Template,
        sep: Template,
        empty: Option<Template>,
    },
}

/// A parse error: the column (from 1) and what is wrong there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub column: usize,
    pub reason: String,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "column {}: {}", self.column, self.reason)
    }
}

type R<T> = Result<T, ParseError>;

pub fn parse_expr(s: &str) -> R<Expr> {
    parse_expr_in(Grammar::Sketch, s)
}

pub fn parse_expr_in(g: Grammar, s: &str) -> R<Expr> {
    let mut p = Parser::new(g, s, false);
    let e = p.expr()?;
    p.end()?;
    Ok(e)
}

pub fn parse_stmt(s: &str) -> R<Stmt> {
    parse_stmt_in(Grammar::Sketch, s)
}

pub fn parse_stmt_in(g: Grammar, s: &str) -> R<Stmt> {
    let mut p = Parser::new(g, s, false);
    let st = p.stmt()?;
    p.end()?;
    Ok(st)
}

pub fn parse_template(s: &str) -> R<Template> {
    parse_template_in(Grammar::Sketch, s)
}

pub fn parse_template_in(g: Grammar, s: &str) -> R<Template> {
    let mut p = Parser::new(g, s, true);
    p.template_body(None)
}

/// `"c in conn"`: the variable and the index.
pub fn parse_binding(s: &str) -> R<(String, String)> {
    let mut p = Parser::new(Grammar::Sketch, s, false);
    let b = p.binding()?;
    p.end()?;
    Ok(b)
}

/// `client(c)`, `cache`, `reconciler`: a name with an optional argument, as an actor or a
/// run is written.
pub fn parse_ref(s: &str) -> R<RunRef> {
    let mut p = Parser::new(Grammar::Sketch, s, false);
    let r = p.run_ref()?;
    p.end()?;
    Ok(r)
}

/// Operators, longest first.
const OPS: &[&str] = &[
    "||", "&&", "=>", "==", "!=", "<=", ">=", "<", ">", "!", "?", ":", "+", "-", "(", ")", "[",
    "]", "{", "}", ",", "|", "=", "'",
];

struct Parser<'a> {
    s: &'a str,
    b: &'a [u8],
    pos: usize,
    in_template: bool,
    library: bool,
}

impl<'a> Parser<'a> {
    fn new(g: Grammar, s: &'a str, in_template: bool) -> Self {
        Parser {
            s,
            b: s.as_bytes(),
            pos: 0,
            in_template,
            library: g == Grammar::Library,
        }
    }

    fn err<T>(&self, at: usize, reason: impl Into<String>) -> R<T> {
        Err(ParseError {
            column: at + 1,
            reason: reason.into(),
        })
    }

    fn ws(&mut self) {
        while self.pos < self.b.len() && self.b[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn at_end(&mut self) -> bool {
        self.ws();
        self.pos >= self.b.len()
    }

    fn end(&mut self) -> R<()> {
        if self.at_end() {
            Ok(())
        } else {
            let found = self.found();
            self.err(self.pos, format!("unexpected {found}"))
        }
    }

    /// What is at the current position, for an error message.
    fn found(&self) -> String {
        match self.s[self.pos..].chars().next() {
            None => "the end".into(),
            Some(c) if c.is_ascii_alphanumeric() || c == '_' => {
                format!("'{}'", self.peek_word().unwrap_or_default())
            }
            Some(c) => format!("'{c}'"),
        }
    }

    /// The operator at the current position, after white space.
    fn peek_op(&mut self) -> Option<&'static str> {
        self.ws();
        let rest = &self.b[self.pos..];
        OPS.iter()
            .copied()
            .find(|op| rest.starts_with(op.as_bytes()))
    }

    fn eat_op(&mut self, op: &str) -> bool {
        if self.peek_op() == Some(op) {
            self.pos += op.len();
            true
        } else {
            false
        }
    }

    fn expect_op(&mut self, op: &str) -> R<()> {
        if self.eat_op(op) {
            Ok(())
        } else {
            let found = self.found();
            self.err(self.pos, format!("expected '{op}', found {found}"))
        }
    }

    /// The identifier at the current position, without taking it.
    fn peek_word(&self) -> Option<String> {
        let mut i = self.pos;
        while i < self.b.len() && self.b[i].is_ascii_whitespace() {
            i += 1;
        }
        let start = i;
        if i < self.b.len() && (self.b[i].is_ascii_alphabetic() || self.b[i] == b'_') {
            while i < self.b.len() && (self.b[i].is_ascii_alphanumeric() || self.b[i] == b'_') {
                i += 1;
            }
            Some(self.s[start..i].to_string())
        } else {
            None
        }
    }

    fn word(&mut self) -> Option<String> {
        self.ws();
        let w = self.peek_word()?;
        self.pos += w.len();
        Some(w)
    }

    fn eat_word(&mut self, k: &str) -> bool {
        if self.peek_word().as_deref() == Some(k) {
            self.ws();
            self.pos += k.len();
            true
        } else {
            false
        }
    }

    fn expect_word(&mut self, what: &str) -> R<String> {
        self.ws();
        match self.word() {
            Some(w) => Ok(w),
            None => {
                let found = self.found();
                self.err(self.pos, format!("expected {what}, found {found}"))
            }
        }
    }

    fn expect_keyword(&mut self, k: &str) -> R<()> {
        if self.eat_word(k) {
            Ok(())
        } else {
            let found = self.found();
            self.err(self.pos, format!("expected '{k}', found {found}"))
        }
    }

    fn binding(&mut self) -> R<(String, String)> {
        let var = self.expect_word("a variable")?;
        self.expect_keyword("in")?;
        let index = self.expect_word("an index")?;
        Ok((var, index))
    }

    fn mk(&self, kind: ExprKind, start: usize) -> Expr {
        Expr {
            kind,
            span: Span {
                start,
                end: self.pos,
            },
        }
    }

    fn bin(&self, op: BinOp, a: Expr, b: Expr, start: usize) -> Expr {
        self.mk(ExprKind::Bin(op, Box::new(a), Box::new(b)), start)
    }

    fn start(&mut self) -> usize {
        self.ws();
        self.pos
    }

    fn expr(&mut self) -> R<Expr> {
        let start = self.start();
        let c = self.implies()?;
        if self.eat_op("?") {
            let a = self.expr()?;
            self.expect_op(":")?;
            let b = self.expr()?;
            return Ok(self.mk(ExprKind::Cond(Box::new(c), Box::new(a), Box::new(b)), start));
        }
        Ok(c)
    }

    fn implies(&mut self) -> R<Expr> {
        let start = self.start();
        let a = self.or()?;
        if self.eat_op("=>") {
            let b = self.implies()?;
            return Ok(self.bin(BinOp::Implies, a, b, start));
        }
        Ok(a)
    }

    fn or(&mut self) -> R<Expr> {
        let start = self.start();
        let mut a = self.and()?;
        while self.eat_op("||") {
            let b = self.and()?;
            a = self.bin(BinOp::Or, a, b, start);
        }
        Ok(a)
    }

    fn and(&mut self) -> R<Expr> {
        let start = self.start();
        let mut a = self.not()?;
        while self.eat_op("&&") {
            let b = self.not()?;
            a = self.bin(BinOp::And, a, b, start);
        }
        Ok(a)
    }

    fn not(&mut self) -> R<Expr> {
        let start = self.start();
        if self.eat_op("!") {
            let a = self.not()?;
            return Ok(self.mk(ExprKind::Not(Box::new(a)), start));
        }
        self.cmp()
    }

    fn cmp(&mut self) -> R<Expr> {
        let start = self.start();
        let a = self.sum()?;
        let op = match self.peek_op() {
            Some("==") => Some(BinOp::Eq),
            Some("!=") => Some(BinOp::Ne),
            Some("<=") => Some(BinOp::Le),
            Some(">=") => Some(BinOp::Ge),
            Some("<") => Some(BinOp::Lt),
            Some(">") => Some(BinOp::Gt),
            _ if self.peek_word().as_deref() == Some("in") => Some(BinOp::In),
            _ => None,
        };
        let Some(op) = op else { return Ok(a) };
        match op {
            BinOp::In => {
                self.eat_word("in");
            }
            BinOp::Eq | BinOp::Ne | BinOp::Le | BinOp::Ge => self.pos += 2,
            _ => self.pos += 1,
        }
        let b = self.sum()?;
        Ok(self.bin(op, a, b, start))
    }

    fn sum(&mut self) -> R<Expr> {
        let start = self.start();
        let mut a = self.atom()?;
        loop {
            let op = if self.eat_op("+") {
                BinOp::Union
            } else if self.eat_op("-") {
                BinOp::Diff
            } else {
                return Ok(a);
            };
            let b = self.atom()?;
            a = self.bin(op, a, b, start);
        }
    }

    fn atom(&mut self) -> R<Expr> {
        let start = self.start();
        let Some(&c) = self.b.get(self.pos) else {
            return self.err(self.pos, "expected an expression, found the end");
        };
        if c.is_ascii_digit() {
            let reason = if self.library {
                "no numbers in the file: a number is a constant of the problem"
            } else {
                "no numbers: the language has no arithmetic and no order on indices"
            };
            return self.err(self.pos, reason);
        }
        match self.peek_op() {
            Some("(") => {
                self.pos += 1;
                let e = self.expr()?;
                self.expect_op(")")?;
                return Ok(e);
            }
            Some("{") => return self.set(start),
            Some("'") => {
                if !self.in_template {
                    return self.err(self.pos, "a string appears only inside a template");
                }
                let t = self.quoted()?;
                return Ok(self.mk(ExprKind::Str(t), start));
            }
            _ => {}
        }
        let Some(w) = self.word() else {
            let found = self.found();
            return self.err(self.pos, format!("expected an expression, found {found}"));
        };
        let kind = match w.as_str() {
            "true" => ExprKind::Bool(true),
            "false" => ExprKind::Bool(false),
            "none" => ExprKind::None,
            "new" => ExprKind::New,
            "self" => ExprKind::SelfIdx,
            "exists" | "forall" => {
                let (var, index) = self.binding()?;
                self.expect_op(":")?;
                let body = self.expr()?;
                ExprKind::Quant {
                    all: w == "forall",
                    var,
                    index,
                    body: Box::new(body),
                }
            }
            "more" if self.library && self.peek_op() == Some("(") => {
                self.pos += 1;
                let x = self.expr()?;
                self.expect_op(")")?;
                ExprKind::More(Box::new(x))
            }
            "sum" if self.library && self.peek_word().is_some_and(|w| w != "in") => {
                let (var, index) = self.binding()?;
                let cond = if self.eat_word("if") {
                    Some(Box::new(self.expr()?))
                } else {
                    None
                };
                self.expect_op(":")?;
                ExprKind::Sum {
                    var,
                    index,
                    cond,
                    body: Box::new(self.atom()?),
                }
            }
            "running" | "at_first" | "at" if self.peek_op() == Some("(") => {
                self.pos += 1;
                let r = self.run_ref()?;
                let kind = match w.as_str() {
                    "running" => ExprKind::Running(r),
                    "at_first" => ExprKind::AtFirst(r),
                    _ => {
                        self.expect_op(",")?;
                        let key = self.key()?;
                        ExprKind::At(r, key)
                    }
                };
                self.expect_op(")")?;
                kind
            }
            _ => match self.peek_op() {
                Some("(") => {
                    return self.err(
                        start,
                        format!(
                            "unknown function '{w}': the only functions are running, at_first and at"
                        ),
                    );
                }
                Some("[") => {
                    let name = self.mk(ExprKind::Name(w), start);
                    self.pos += 1;
                    let i = self.expr()?;
                    self.expect_op("]")?;
                    ExprKind::Index(Box::new(name), Box::new(i))
                }
                _ => ExprKind::Name(w),
            },
        };
        Ok(self.mk(kind, start))
    }

    /// A step key in `at`: names joined by dots.
    fn key(&mut self) -> R<String> {
        self.ws();
        let start = self.pos;
        while self.pos < self.b.len()
            && (self.b[self.pos].is_ascii_alphanumeric()
                || self.b[self.pos] == b'_'
                || self.b[self.pos] == b'.')
        {
            self.pos += 1;
        }
        if self.pos == start {
            let found = self.found();
            return self.err(start, format!("expected a step key, found {found}"));
        }
        Ok(self.s[start..self.pos].to_string())
    }

    fn set(&mut self, start: usize) -> R<Expr> {
        self.expect_op("{")?;
        if self.eat_op("}") {
            return Ok(self.mk(ExprKind::SetLit(Vec::new()), start));
        }
        // A comprehension: `{v in I | body}`.
        let save = self.pos;
        if let Some(var) = self.word()
            && self.eat_word("in")
            && let Some(index) = self.word()
            && self.peek_op() == Some("|")
        {
            self.pos += 1;
            let body = self.expr()?;
            self.expect_op("}")?;
            return Ok(self.mk(
                ExprKind::Comp {
                    var,
                    index,
                    body: Box::new(body),
                },
                start,
            ));
        }
        self.pos = save;
        let mut items = vec![self.expr()?];
        while self.eat_op(",") {
            items.push(self.expr()?);
        }
        self.expect_op("}")?;
        Ok(self.mk(ExprKind::SetLit(items), start))
    }

    fn run_ref(&mut self) -> R<RunRef> {
        let start = self.start();
        let run = self.expect_word("a run")?;
        let arg = if self.eat_op("(") {
            let e = self.expr()?;
            self.expect_op(")")?;
            Some(Box::new(e))
        } else {
            None
        };
        Ok(RunRef {
            run,
            arg,
            span: Span {
                start,
                end: self.pos,
            },
        })
    }

    fn stmt(&mut self) -> R<Stmt> {
        let start = self.start();
        match self.peek_word().as_deref() {
            Some("let") => {
                self.eat_word("let");
                let name = self.expect_word("a name")?;
                self.expect_op("=")?;
                Ok(Stmt::Let(name, self.expr()?))
            }
            Some("if") => {
                self.eat_word("if");
                let c = self.expr()?;
                self.expect_op(":")?;
                Ok(Stmt::If(c, Box::new(self.stmt()?)))
            }
            Some("start") => {
                self.eat_word("start");
                Ok(Stmt::Start(self.run_ref()?))
            }
            Some("stop") => {
                self.eat_word("stop");
                Ok(Stmt::Stop(self.run_ref()?))
            }
            Some(_) => {
                let target = self.expect_word("a name")?;
                if self.library && self.eat_op("(") {
                    let arg = self.expr()?;
                    self.expect_op(")")?;
                    return Ok(Stmt::Call(target, arg));
                }
                let index = if self.eat_op("[") {
                    let i = self.expr()?;
                    self.expect_op("]")?;
                    Some(i)
                } else {
                    None
                };
                self.expect_op("=")?;
                Ok(Stmt::Assign {
                    target,
                    index,
                    value: self.expr()?,
                })
            }
            None => self.err(start, "expected a statement"),
        }
    }

    /// A string in single quotes: a template.
    fn quoted(&mut self) -> R<Template> {
        self.expect_op("'")?;
        self.template_body(Some(self.pos - 1))
    }

    /// Template text up to the end of the string, or up to the closing quote when `quote`
    /// gives the position of the opening one.
    fn template_body(&mut self, quote: Option<usize>) -> R<Template> {
        let mut pieces = Vec::new();
        let mut text = String::new();
        let mut from = self.pos;
        loop {
            let Some(&c) = self.b.get(self.pos) else {
                if let Some(q) = quote {
                    return self.err(q, "a string is not closed");
                }
                text.push_str(&self.s[from..self.pos]);
                break;
            };
            match c {
                b'\'' if quote.is_some() => {
                    text.push_str(&self.s[from..self.pos]);
                    self.pos += 1;
                    break;
                }
                // A library also writes a brace as text: `\\{`.
                b'\\'
                    if quote.is_some()
                        && matches!(self.b.get(self.pos + 1), Some(b'\'' | b'\\'))
                        || self.library
                            && matches!(self.b.get(self.pos + 1), Some(b'{' | b'}')) =>
                {
                    text.push_str(&self.s[from..self.pos]);
                    text.push(self.b[self.pos + 1] as char);
                    self.pos += 2;
                    from = self.pos;
                }
                b'{' => {
                    text.push_str(&self.s[from..self.pos]);
                    if !text.is_empty() {
                        pieces.push(Piece::Text(std::mem::take(&mut text)));
                    }
                    pieces.push(self.hole()?);
                    from = self.pos;
                }
                b'}' => return self.err(self.pos, "a '}' with no '{' before it"),
                _ => self.pos += 1,
            }
        }
        if !text.is_empty() {
            pieces.push(Piece::Text(text));
        }
        Ok(Template(pieces))
    }

    fn hole(&mut self) -> R<Piece> {
        let open = self.pos;
        self.pos += 1;
        let saved = self.in_template;
        self.in_template = true;
        let piece = if self.eat_word("for") {
            let (var, index) = self.binding()?;
            let cond = if self.eat_word("if") {
                Some(self.expr()?)
            } else {
                None
            };
            self.expect_op(":")?;
            let item = self.quoted()?;
            self.expect_keyword("sep")?;
            let sep = self.quoted()?;
            let empty = if self.eat_word("else") {
                Some(self.quoted()?)
            } else {
                None
            };
            Piece::For {
                var,
                index,
                cond,
                item,
                sep,
                empty,
            }
        } else {
            Piece::Hole(self.expr()?)
        };
        self.in_template = saved;
        if self.at_end() {
            return self.err(open, "the hole opened here is not closed");
        }
        self.expect_op("}")?;
        Ok(piece)
    }
}
