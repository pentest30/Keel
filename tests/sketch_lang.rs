//! The sketch language: expressions, statements, templates and bindings
//! (docs/sketch-format.md, section 3).

use keel::sketch_lang::{
    BinOp, Expr, ExprKind, Grammar, Piece, RunRef, Stmt, Template, parse_binding, parse_expr,
    parse_expr_in, parse_stmt, parse_stmt_in, parse_template, parse_template_in,
};

/// An expression as an s-expression, for compact assertions.
fn show(e: &Expr) -> String {
    match &e.kind {
        ExprKind::Bool(b) => b.to_string(),
        ExprKind::None => "none".into(),
        ExprKind::New => "new".into(),
        ExprKind::SelfIdx => "self".into(),
        ExprKind::Name(n) => n.clone(),
        ExprKind::Index(a, i) => format!("{}[{}]", show(a), show(i)),
        ExprKind::Not(a) => format!("(! {})", show(a)),
        ExprKind::Bin(op, a, b) => format!("({} {} {})", op_name(*op), show(a), show(b)),
        ExprKind::Cond(c, a, b) => format!("(? {} {} {})", show(c), show(a), show(b)),
        ExprKind::SetLit(v) => format!("{{{}}}", v.iter().map(show).collect::<Vec<_>>().join(", ")),
        ExprKind::Comp { var, index, body } => format!("{{{var} in {index} | {}}}", show(body)),
        ExprKind::Quant {
            all,
            var,
            index,
            body,
        } => format!(
            "({} {var} {index} {})",
            if *all { "forall" } else { "exists" },
            show(body)
        ),
        ExprKind::Running(r) => format!("running({})", run(r)),
        ExprKind::AtFirst(r) => format!("at_first({})", run(r)),
        ExprKind::At(r, k) => format!("at({}, {k})", run(r)),
        ExprKind::Str(t) => format!("'{}'", template(t)),
        ExprKind::More(a) => format!("(more {})", show(a)),
        ExprKind::Sum {
            var,
            index,
            cond,
            body,
        } => format!(
            "(sum {var} {index}{} {})",
            cond.as_ref()
                .map(|c| format!(" if {}", show(c)))
                .unwrap_or_default(),
            show(body)
        ),
    }
}

fn run(r: &RunRef) -> String {
    match &r.arg {
        Some(a) => format!("{}({})", r.run, show(a)),
        None => r.run.clone(),
    }
}

fn template(t: &Template) -> String {
    t.0.iter()
        .map(|p| match p {
            Piece::Text(s) => s.clone(),
            Piece::Hole(e) => format!("<{}>", show(e)),
            Piece::For {
                var,
                index,
                cond,
                item,
                sep,
                empty,
            } => format!(
                "<for {var} in {index}{}: {} sep {}{}>",
                cond.as_ref()
                    .map(|c| format!(" if {}", show(c)))
                    .unwrap_or_default(),
                template(item),
                template(sep),
                empty
                    .as_ref()
                    .map(|e| format!(" else {}", template(e)))
                    .unwrap_or_default()
            ),
        })
        .collect()
}

fn op_name(op: BinOp) -> &'static str {
    match op {
        BinOp::Or => "||",
        BinOp::And => "&&",
        BinOp::Implies => "=>",
        BinOp::Eq => "==",
        BinOp::Ne => "!=",
        BinOp::Lt => "<",
        BinOp::Le => "<=",
        BinOp::Gt => ">",
        BinOp::Ge => ">=",
        BinOp::In => "in",
        BinOp::Union => "+",
        BinOp::Diff => "-",
    }
}

fn e(s: &str) -> String {
    show(&parse_expr(s).unwrap_or_else(|err| panic!("{s}: {err:?}")))
}

fn st(s: &str) -> Stmt {
    parse_stmt(s).unwrap_or_else(|err| panic!("{s}: {err:?}"))
}

fn t(s: &str) -> String {
    template(&parse_template(s).unwrap_or_else(|err| panic!("{s}: {err:?}")))
}

#[test]
fn precedence_and_associativity() {
    assert_eq!(e("a || b && c"), "(|| a (&& b c))");
    assert_eq!(e("a => b => c"), "(=> a (=> b c))");
    assert_eq!(e("x ? y : z ? u : v"), "(? x y (? z u v))");
    assert_eq!(e("!a == b"), "(! (== a b))");
    assert_eq!(e("s - (e ? {self} : {})"), "(- s (? e {self} {}))");
    assert_eq!(e("a + b - c"), "(- (+ a b) c)");
    assert_eq!(e("c in s && x"), "(&& (in c s) x)");
    assert_eq!(e("a => b || c"), "(=> a (|| b c))");
}

#[test]
fn quantifier_body_runs_right() {
    assert_eq!(
        e("exists c in conn: live[c] && x"),
        "(exists c conn (&& live[c] x))"
    );
    assert_eq!(
        e("(forall c in conn: live[c]) ? a : b"),
        "(? (forall c conn live[c]) a b)"
    );
}

#[test]
fn set_forms() {
    assert_eq!(e("{}"), "{}");
    assert_eq!(e("{self}"), "{self}");
    assert_eq!(e("{a, b}"), "{a, b}");
    assert_eq!(
        e("{c in conn | entries[c] == fresh}"),
        "{c in conn | (== entries[c] fresh)}"
    );
}

#[test]
fn run_predicates() {
    assert_eq!(e("running(heartbeat(self))"), "running(heartbeat(self))");
    assert_eq!(e("at_first(heartbeat(c))"), "at_first(heartbeat(c))");
    assert_eq!(e("at(read(r), reader.fill)"), "at(read(r), reader.fill)");
    let r = parse_expr("running(reconciler)").unwrap();
    match r.kind {
        ExprKind::Running(r) => assert!(r.arg.is_none()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn statements() {
    match st("let gone = expired_seen") {
        Stmt::Let(n, v) => assert_eq!((n.as_str(), show(&v).as_str()), ("gone", "expired_seen")),
        other => panic!("{other:?}"),
    }
    match st("entries[gone] = absent") {
        Stmt::Assign {
            target,
            index: Some(i),
            value,
        } => assert_eq!(
            (target.as_str(), show(&i).as_str(), show(&value).as_str()),
            ("entries", "gone", "absent")
        ),
        other => panic!("{other:?}"),
    }
    match st("if tomb: closed[self] = true") {
        Stmt::If(c, s) => {
            assert_eq!(show(&c), "tomb");
            assert!(matches!(*s, Stmt::Assign { ref target, .. } if target == "closed"));
        }
        other => panic!("{other:?}"),
    }
    match st("if !hit && fill == lease: leases = leases + {self}") {
        Stmt::If(c, s) => {
            assert_eq!(show(&c), "(&& (! hit) (== fill lease))");
            match *s {
                Stmt::Assign { value, index, .. } => {
                    assert!(index.is_none());
                    assert_eq!(show(&value), "(+ leases {self})");
                }
                other => panic!("{other:?}"),
            }
        }
        other => panic!("{other:?}"),
    }
    match st("start heartbeat(c)") {
        Stmt::Start(r) => assert_eq!(run(&r), "heartbeat(c)"),
        other => panic!("{other:?}"),
    }
    match st("stop reconciler") {
        Stmt::Stop(r) => assert_eq!(run(&r), "reconciler"),
        other => panic!("{other:?}"),
    }
    match st("phase[self] = live[self] ? idle : close") {
        Stmt::Assign {
            target,
            index: Some(i),
            value,
        } => {
            assert_eq!(target, "phase");
            assert_eq!(show(&i), "self");
            assert_eq!(show(&value), "(? live[self] idle close)");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn templates() {
    assert_eq!(
        t("(its own {{self}} left out)"),
        "(its own <{self}> left out)"
    );
    assert_eq!(t("{tomb ? 'a{x}' : ''}"), "<(? tomb 'a<x>' '')>");
    assert_eq!(
        t("{for c in conn if live[c]: '{c}' sep ', ' else 'none'}"),
        "<for c in conn if live[c]: <c> sep ,  else none>"
    );
    assert_eq!(
        t("{for c in conn: '{c} {entries[c]}' sep ', '}"),
        "<for c in conn: <c> <entries[c]> sep , >"
    );
    assert_eq!(t("{'it\\'s'}"), "<'it's'>");
    assert_eq!(t("{run}: fill refused"), "<run>: fill refused");
    assert_eq!(t("plain text"), "plain text");
}

#[test]
fn bindings() {
    assert_eq!(
        parse_binding("c in conn").unwrap(),
        ("c".to_string(), "conn".to_string())
    );
    assert!(parse_binding("c conn").is_err());
}

#[test]
fn errors_give_the_column() {
    let err = parse_expr("live[c] &&").unwrap_err();
    assert_eq!(err.column, 11, "{err:?}");
    assert!(err.reason.contains("expected an expression"), "{err:?}");
    let err = parse_template("fresh {x").unwrap_err();
    assert_eq!(err.column, 7, "{err:?}");
    assert!(err.reason.contains("not closed"), "{err:?}");
    let err = parse_expr("first(conn)").unwrap_err();
    assert!(err.reason.contains("unknown function 'first'"), "{err:?}");
    let err = parse_expr("a + 1").unwrap_err();
    assert!(err.reason.contains("no numbers"), "{err:?}");
    let err = parse_expr("a b").unwrap_err();
    assert_eq!(err.column, 3, "{err:?}");
    let err = parse_template("a } b").unwrap_err();
    assert_eq!(err.column, 3, "{err:?}");
    let err = parse_expr("'text'").unwrap_err();
    assert!(err.reason.contains("only inside a template"), "{err:?}");
}

/// Every string of the two sketch files parses as what its field holds.
#[test]
fn both_sketch_files_parse() {
    const EXPR: &[&str] = &[
        "if", "end_if", "guard", "when", "while", "value", "converge", "always",
    ];
    const STMTS: &[&str] = &["do", "end"];
    const TEMPLATES: &[&str] = &["label", "title", "describe"];
    fn walk(v: &serde_json::Value, key: &str, path: &str, n: &mut usize) {
        match v {
            serde_json::Value::Object(m) => {
                for (k, x) in m {
                    if path == "report" {
                        if let Some(s) = x.as_str() {
                            parse_template(s).unwrap_or_else(|e| panic!("report.{k}: {s}: {e:?}"));
                            *n += 1;
                        }
                        continue;
                    }
                    if k == "constraints" {
                        for c in x.as_array().unwrap() {
                            let s = c.as_str().unwrap();
                            parse_expr(s).unwrap_or_else(|e| panic!("constraint {s}: {e:?}"));
                            *n += 1;
                        }
                        continue;
                    }
                    walk(x, k, k, n);
                }
            }
            serde_json::Value::Array(a) => {
                for x in a {
                    walk(x, key, path, n);
                }
            }
            serde_json::Value::String(s) => {
                let r = if EXPR.contains(&key) {
                    parse_expr(s).map(|_| ())
                } else if STMTS.contains(&key) {
                    parse_stmt(s).map(|_| ())
                } else if TEMPLATES.contains(&key) {
                    parse_template(s).map(|_| ())
                } else if key == "for" {
                    parse_binding(s).map(|_| ())
                } else {
                    return;
                };
                r.unwrap_or_else(|e| panic!("{key}: {s}: {e:?}"));
                *n += 1;
            }
            _ => {}
        }
    }
    for f in [
        "docs/sketches/presence.sketch.json",
        "docs/sketches/cache-aside.sketch.json",
    ] {
        let text = std::fs::read_to_string(f).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let mut n = 0;
        walk(&v, "", "", &mut n);
        assert!(
            n > 100 || f.contains("cache"),
            "{f}: only {n} strings parsed"
        );
        assert!(n > 30, "{f}: only {n} strings parsed");
    }
}

#[test]
fn refs() {
    let r = keel::sketch_lang::parse_ref("client(c)").unwrap();
    assert_eq!(run(&r), "client(c)");
    let r = keel::sketch_lang::parse_ref("cache").unwrap();
    assert!(r.arg.is_none());
    assert!(keel::sketch_lang::parse_ref("client(c) x").is_err());
}

/// What format 2 adds, and that a sketch file (format 1) still refuses with the message it
/// always had.
#[test]
fn the_grammar_of_a_library() {
    let lib = |s: &str| show(&parse_expr_in(Grammar::Library, s).unwrap());
    assert_eq!(
        lib("more(published[e]) > consumed[e]"),
        "(> (more published[e]) consumed[e])"
    );
    assert_eq!(
        lib("stock - sum f in op if done[f] && key[f] == key[self]: quantity[f] < quantity[self]"),
        "(< (- stock (sum f op if (&& done[f] (== key[f] key[self])) quantity[f])) quantity[self])"
    );
    assert_eq!(lib("sum f in op: quantity[f]"), "(sum f op quantity[f])");
    // A brace as text.
    let text = |g| parse_template_in(g, r"take \{id\} {x ? 'a \{b\}' : ''}");
    assert_eq!(
        template(&text(Grammar::Library).unwrap()),
        "take {id} <(? x 'a {b}' '')>"
    );
    assert!(text(Grammar::Sketch).is_err());
    // `sum` and `more` stay plain names where they are not used as such.
    assert_eq!(lib("sum || more"), "(|| sum more)");
    match parse_stmt_in(Grammar::Library, "publish(self)").unwrap() {
        Stmt::Call(name, arg) => {
            assert_eq!((name.as_str(), show(&arg)), ("publish", "self".into()))
        }
        other => panic!("{other:?}"),
    }
    let err = |r: Result<Expr, _>| match r {
        Err(e) => format!("{e}"),
        Ok(e) => panic!("{}", show(&e)),
    };
    assert_eq!(
        err(parse_expr("more(x)")),
        "column 1: unknown function 'more': the only functions are running, at_first and at"
    );
    assert_eq!(
        err(parse_expr("a - sum f in s: x")),
        "column 9: unexpected 'f'"
    );
    assert_eq!(
        format!("{}", parse_stmt("publish(self)").unwrap_err()),
        "column 8: expected '=', found '('"
    );
    assert_eq!(
        err(parse_expr_in(Grammar::Library, "stock - 1")),
        "column 9: no numbers in the file: a number is a constant of the problem"
    );
}
