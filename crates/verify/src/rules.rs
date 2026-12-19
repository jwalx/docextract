//! A small, safe expression language for business rules (`x-rules`).
//!
//! ```text
//! sum(line_items[].amount) + tax == total
//! exists(iban) || exists(account_number)
//! due_date >= invoice_date
//! count(line_items[]) > 0
//! ```
//!
//! No loops, no side effects and no access outside the extracted data. A rule
//! that touches a missing (null) value is skipped rather than failed, because
//! a missing value is already reported on its own.

use dx_schema::{RuleSpec, values_at};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Ident(String),
    Op(&'static str),
    LParen,
    RParen,
    Comma,
}

fn lex(s: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch.is_ascii_digit() || (ch == '.' && c.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let st = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            let t: String = c[st..i].iter().collect();
            out.push(Tok::Num(t.parse().map_err(|_| format!("bad number {t}"))?));
            continue;
        }
        if ch == '"' || ch == '\'' {
            let q = ch;
            let st = i + 1;
            i += 1;
            while i < c.len() && c[i] != q {
                i += 1;
            }
            if i >= c.len() {
                return Err("unterminated string".into());
            }
            out.push(Tok::Str(c[st..i].iter().collect()));
            i += 1;
            continue;
        }
        if ch.is_alphabetic() || ch == '_' {
            let st = i;
            while i < c.len() && (c[i].is_alphanumeric() || matches!(c[i], '_' | '.' | '[' | ']')) {
                i += 1;
            }
            out.push(Tok::Ident(c[st..i].iter().collect()));
            continue;
        }
        let two: String = c[i..(i + 2).min(c.len())].iter().collect();
        let op2 = ["==", "!=", "<=", ">=", "&&", "||"]
            .into_iter()
            .find(|o| *o == two);
        if let Some(o) = op2 {
            out.push(Tok::Op(o));
            i += 2;
            continue;
        }
        let t = match ch {
            '(' => Tok::LParen,
            ')' => Tok::RParen,
            ',' => Tok::Comma,
            '+' => Tok::Op("+"),
            '-' => Tok::Op("-"),
            '*' => Tok::Op("*"),
            '/' => Tok::Op("/"),
            '<' => Tok::Op("<"),
            '>' => Tok::Op(">"),
            '!' => Tok::Op("!"),
            _ => return Err(format!("unexpected character {ch}")),
        };
        out.push(t);
        i += 1;
    }
    Ok(out)
}

/// Parsed expression.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Num(f64),
    Str(String),
    Bool(bool),
    Null,
    Path(String),
    Call(String, Vec<Expr>),
    Unary(&'static str, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        self.pos += 1;
        t
    }
    fn eat_op(&mut self, ops: &[&'static str]) -> Option<&'static str> {
        if let Some(Tok::Op(o)) = self.peek() {
            if let Some(f) = ops.iter().find(|x| *x == o) {
                self.pos += 1;
                return Some(f);
            }
        }
        None
    }
    fn binary(
        &mut self,
        ops: &[&'static str],
        next: fn(&mut Self) -> Result<Expr, String>,
    ) -> Result<Expr, String> {
        let mut l = next(self)?;
        while let Some(op) = self.eat_op(ops) {
            let r = next(self)?;
            l = Expr::Binary(op, Box::new(l), Box::new(r));
        }
        Ok(l)
    }
    fn or(&mut self) -> Result<Expr, String> {
        self.binary(&["||"], Self::and)
    }
    fn and(&mut self) -> Result<Expr, String> {
        self.binary(&["&&"], Self::cmp)
    }
    fn cmp(&mut self) -> Result<Expr, String> {
        let l = self.add()?;
        if let Some(op) = self.eat_op(&["==", "!=", "<=", ">=", "<", ">"]) {
            let r = self.add()?;
            return Ok(Expr::Binary(op, Box::new(l), Box::new(r)));
        }
        Ok(l)
    }
    fn add(&mut self) -> Result<Expr, String> {
        self.binary(&["+", "-"], Self::mul)
    }
    fn mul(&mut self) -> Result<Expr, String> {
        self.binary(&["*", "/"], Self::unary)
    }
    fn unary(&mut self) -> Result<Expr, String> {
        if let Some(op) = self.eat_op(&["-", "!"]) {
            return Ok(Expr::Unary(op, Box::new(self.unary()?)));
        }
        self.primary()
    }
    fn primary(&mut self) -> Result<Expr, String> {
        match self.next() {
            Some(Tok::Num(n)) => Ok(Expr::Num(n)),
            Some(Tok::Str(s)) => Ok(Expr::Str(s)),
            Some(Tok::LParen) => {
                let e = self.or()?;
                match self.next() {
                    Some(Tok::RParen) => Ok(e),
                    _ => Err("missing )".into()),
                }
            }
            Some(Tok::Ident(id)) => match id.as_str() {
                "true" => Ok(Expr::Bool(true)),
                "false" => Ok(Expr::Bool(false)),
                "null" => Ok(Expr::Null),
                _ if self.peek() == Some(&Tok::LParen) => {
                    self.pos += 1;
                    let mut args = Vec::new();
                    if self.peek() != Some(&Tok::RParen) {
                        loop {
                            args.push(self.or()?);
                            match self.next() {
                                Some(Tok::Comma) => continue,
                                Some(Tok::RParen) => break,
                                _ => return Err(format!("bad arguments to {id}")),
                            }
                        }
                    } else {
                        self.pos += 1;
                    }
                    if !FUNCTIONS.contains(&id.as_str()) {
                        return Err(format!("unknown function {id}"));
                    }
                    Ok(Expr::Call(id, args))
                }
                _ => Ok(Expr::Path(id)),
            },
            t => Err(format!("unexpected {t:?}")),
        }
    }
}

const FUNCTIONS: &[&str] = &[
    "sum",
    "count",
    "min",
    "max",
    "abs",
    "round",
    "exists",
    "len",
    "lower",
    "upper",
    "d",
    "days",
    "all_found",
];

/// Parses a rule expression.
pub fn parse(src: &str) -> Result<Expr, String> {
    let mut p = Parser {
        toks: lex(src)?,
        pos: 0,
    };
    let e = p.or()?;
    if p.pos != p.toks.len() {
        return Err(format!("unexpected trailing input in {src}"));
    }
    Ok(e)
}

/// Runtime value. `Missing` poisons the result so the rule is skipped.
#[derive(Debug, Clone, PartialEq)]
enum V {
    Num(f64),
    Str(String),
    Bool(bool),
    List(Vec<V>),
    Missing,
}

fn from_json(v: &Value) -> V {
    match v {
        Value::Number(n) => V::Num(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => V::Str(s.clone()),
        Value::Bool(b) => V::Bool(*b),
        Value::Array(a) => V::List(a.iter().map(from_json).collect()),
        Value::Null | Value::Object(_) => V::Missing,
    }
}

struct Eval<'a> {
    data: &'a Value,
    tol: f64,
    fields: Vec<String>,
}

impl Eval<'_> {
    fn eval(&mut self, e: &Expr) -> V {
        match e {
            Expr::Num(n) => V::Num(*n),
            Expr::Str(s) => V::Str(s.clone()),
            Expr::Bool(b) => V::Bool(*b),
            Expr::Null => V::Missing,
            Expr::Path(p) => {
                self.fields.push(p.clone());
                if p.ends_with("[]") {
                    // A list of items: count them as present items.
                    let vals = values_at(self.data, p);
                    V::List(
                        vals.iter()
                            .map(|v| {
                                if v.is_null() {
                                    V::Missing
                                } else {
                                    V::Bool(true)
                                }
                            })
                            .collect(),
                    )
                } else if p.contains("[]") {
                    V::List(values_at(self.data, p).into_iter().map(from_json).collect())
                } else {
                    values_at(self.data, p)
                        .first()
                        .map(|v| from_json(v))
                        .unwrap_or(V::Missing)
                }
            }
            Expr::Unary(op, x) => match (*op, self.eval(x)) {
                ("-", V::Num(n)) => V::Num(-n),
                ("!", V::Bool(b)) => V::Bool(!b),
                _ => V::Missing,
            },
            Expr::Call(f, args) => self.call(f, args),
            Expr::Binary(op, l, r) => {
                let (a, b) = (self.eval(l), self.eval(r));
                self.binop(op, a, b)
            }
        }
    }

    fn call(&mut self, f: &str, args: &[Expr]) -> V {
        if f == "exists" {
            let v = args.first().map(|a| self.eval(a)).unwrap_or(V::Missing);
            return V::Bool(match v {
                V::Missing => false,
                V::Str(s) => !s.trim().is_empty(),
                V::List(l) => !l.is_empty(),
                _ => true,
            });
        }
        let vals: Vec<V> = args.iter().map(|a| self.eval(a)).collect();
        let nums = |v: &V| -> Option<Vec<f64>> {
            match v {
                V::List(l) => l
                    .iter()
                    .map(|x| if let V::Num(n) = x { Some(*n) } else { None })
                    .collect(),
                V::Num(n) => Some(vec![*n]),
                _ => None,
            }
        };
        match (f, vals.as_slice()) {
            ("sum", [v]) => nums(v)
                .map(|n| V::Num(n.iter().sum()))
                .unwrap_or(V::Missing),
            ("count", [V::List(l)]) => {
                V::Num(l.iter().filter(|x| **x != V::Missing).count() as f64)
            }
            ("count", [V::Missing]) => V::Num(0.0),
            ("min", [v]) => nums(v)
                .and_then(|n| n.into_iter().reduce(f64::min))
                .map(V::Num)
                .unwrap_or(V::Missing),
            ("max", [v]) => nums(v)
                .and_then(|n| n.into_iter().reduce(f64::max))
                .map(V::Num)
                .unwrap_or(V::Missing),
            ("abs", [V::Num(n)]) => V::Num(n.abs()),
            ("round", [V::Num(n)]) => V::Num(n.round()),
            ("round", [V::Num(n), V::Num(d)]) => {
                let m = 10f64.powi(*d as i32);
                V::Num((n * m).round() / m)
            }
            ("len", [V::Str(s)]) => V::Num(s.chars().count() as f64),
            ("len", [V::List(l)]) => V::Num(l.len() as f64),
            ("lower", [V::Str(s)]) => V::Str(s.to_lowercase()),
            // d(x): a date as ISO text, so dates compare correctly.
            ("d", [V::Str(s)]) => as_date(s)
                .map(|d| V::Str(d.to_string()))
                .unwrap_or(V::Missing),
            // days(a, b): whole days from a to b.
            ("days", [V::Str(a), V::Str(b)]) => match (as_date(a), as_date(b)) {
                (Some(x), Some(y)) => V::Num((y - x).num_days() as f64),
                _ => V::Missing,
            },
            // all_found(xs, ys, tol): every number in xs appears in ys within tol.
            ("all_found", [xs, ys, V::Num(tol)]) => match (nums(xs), list_nums(ys)) {
                (Some(a), b) if !a.is_empty() => V::Bool(
                    a.iter()
                        .all(|x| b.iter().any(|y| (x - y).abs() <= *tol + 1e-9)),
                ),
                _ => V::Missing,
            },
            ("upper", [V::Str(s)]) => V::Str(s.to_uppercase()),
            _ => V::Missing,
        }
    }

    fn binop(&self, op: &str, a: V, b: V) -> V {
        use V::*;
        match (op, a, b) {
            ("&&", Bool(x), Bool(y)) => Bool(x && y),
            ("||", Bool(x), Bool(y)) => Bool(x || y),
            ("||", Bool(true), _) | ("||", _, Bool(true)) => Bool(true),
            ("&&", Bool(false), _) | ("&&", _, Bool(false)) => Bool(false),
            (_, Missing, _) | (_, _, Missing) => Missing,
            ("+", Num(x), Num(y)) => Num(x + y),
            ("-", Num(x), Num(y)) => Num(x - y),
            ("*", Num(x), Num(y)) => Num(x * y),
            ("/", Num(x), Num(y)) if y != 0.0 => Num(x / y),
            ("+", Str(x), Str(y)) => Str(x + &y),
            ("==", Num(x), Num(y)) => Bool((x - y).abs() <= self.tol),
            ("!=", Num(x), Num(y)) => Bool((x - y).abs() > self.tol),
            ("<", Num(x), Num(y)) => Bool(x < y - self.tol),
            ("<=", Num(x), Num(y)) => Bool(x <= y + self.tol),
            (">", Num(x), Num(y)) => Bool(x > y + self.tol),
            (">=", Num(x), Num(y)) => Bool(x >= y - self.tol),
            ("==", Str(x), Str(y)) => Bool(x == y),
            ("!=", Str(x), Str(y)) => Bool(x != y),
            // ISO dates and other strings compare lexicographically.
            ("<", Str(x), Str(y)) => Bool(x < y),
            ("<=", Str(x), Str(y)) => Bool(x <= y),
            (">", Str(x), Str(y)) => Bool(x > y),
            (">=", Str(x), Str(y)) => Bool(x >= y),
            ("==", Bool(x), Bool(y)) => Bool(x == y),
            ("!=", Bool(x), Bool(y)) => Bool(x != y),
            _ => Missing,
        }
    }
}

fn as_date(s: &str) -> Option<chrono::NaiveDate> {
    crate::normalize::parse_date(s, crate::normalize::DateOrder::DayFirst).map(|(d, _)| d)
}

/// Numbers in a list, skipping missing entries.
fn list_nums(v: &V) -> Vec<f64> {
    match v {
        V::List(l) => l
            .iter()
            .filter_map(|x| if let V::Num(n) = x { Some(*n) } else { None })
            .collect(),
        V::Num(n) => vec![*n],
        _ => vec![],
    }
}

/// Outcome of one rule.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Passed,
    Failed,
    /// A value the rule needs is missing, or types did not fit.
    Skipped,
}

/// Evaluates a rule against extracted data. Returns the outcome and the
/// field paths the rule touched.
pub fn evaluate(rule: &RuleSpec, data: &Value) -> Result<(Outcome, Vec<String>), String> {
    let expr = parse(&rule.expr)?;
    let mut ev = Eval {
        data,
        tol: rule.tolerance.unwrap_or(0.005),
        fields: vec![],
    };
    let out = match ev.eval(&expr) {
        V::Bool(true) => Outcome::Passed,
        V::Bool(false) => Outcome::Failed,
        _ => Outcome::Skipped,
    };
    let mut f = ev.fields;
    f.dedup();
    Ok((out, f))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rule(expr: &str) -> RuleSpec {
        RuleSpec {
            id: "r".into(),
            expr: expr.into(),
            message: None,
            tolerance: Some(0.01),
        }
    }

    #[test]
    fn evaluates_common_rules() {
        let d = json!({
            "total": 130.0, "tax": 10.0, "invoice_date": "2025-04-01", "due_date": "2025-05-01",
            "line_items": [{"amount": 100.0}, {"amount": 20.0}], "iban": null, "account_number": "123"
        });
        let ok = |e: &str| evaluate(&rule(e), &d).unwrap().0;
        assert_eq!(
            ok("sum(line_items[].amount) + tax == total"),
            Outcome::Passed
        );
        assert_eq!(ok("sum(line_items[].amount) == total"), Outcome::Failed);
        assert_eq!(ok("due_date >= invoice_date"), Outcome::Passed);
        assert_eq!(ok("count(line_items[]) == 2"), Outcome::Passed);
        assert_eq!(
            ok("exists(iban) || exists(account_number)"),
            Outcome::Passed
        );
        assert_eq!(ok("iban == 'X'"), Outcome::Skipped);
        assert_eq!(ok("round(total / 3, 2) == 43.33"), Outcome::Passed);
        assert_eq!(
            ok("!(total < 0) && max(line_items[].amount) == 100"),
            Outcome::Passed
        );
        assert_eq!(ok("line_items[0].amount == 100"), Outcome::Passed);
        assert_eq!(ok("days(invoice_date, due_date) == 30"), Outcome::Passed);
        assert_eq!(ok("d(due_date) >= '2025-04-15'"), Outcome::Passed);
        assert_eq!(
            ok("all_found(line_items[].amount, line_items[].amount, 0.01)"),
            Outcome::Passed
        );
    }

    #[test]
    fn rejects_unknown_functions_and_bad_syntax() {
        assert!(parse("system('rm')").is_err());
        assert!(parse("a ==").is_err());
        assert!(parse("(a").is_err());
        assert!(parse("a b").is_err());
    }
}
