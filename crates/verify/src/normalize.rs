//! Normalisers: turn printed text into typed, canonical values.

use chrono::{Datelike, NaiveDate};
use serde_json::{Value, json};

/// Locale hints for ambiguous text.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum DateOrder {
    /// 03/04/2025 is 3 April (most of the world).
    #[default]
    DayFirst,
    /// 03/04/2025 is 4 March (United States).
    MonthFirst,
}

/// A normalised value.
#[derive(Debug, Clone, PartialEq)]
pub struct Normalized {
    pub value: Value,
    /// The text could be read more than one way (date order, decimal mark,
    /// currency symbol).
    pub ambiguous: bool,
    /// Why the value could not be normalised.
    pub issue: Option<String>,
}

impl Normalized {
    fn ok(value: Value) -> Self {
        Self {
            value,
            ambiguous: false,
            issue: None,
        }
    }
    fn ambiguous(value: Value) -> Self {
        Self {
            value,
            ambiguous: true,
            issue: None,
        }
    }
    fn fail(value: Value, why: impl Into<String>) -> Self {
        Self {
            value,
            ambiguous: false,
            issue: Some(why.into()),
        }
    }
}

/// Normalises a raw value for a leaf of the given kind and format.
pub fn normalize(raw: &Value, kind: &str, format: Option<&str>, order: DateOrder) -> Normalized {
    if raw.is_null() {
        return Normalized::ok(Value::Null);
    }
    match (kind, format) {
        ("number", _) | ("integer", _) | (_, Some("amount" | "percent")) => {
            number(raw, kind == "integer", format)
        }
        ("boolean", _) => boolean(raw),
        ("string", Some("date")) => date(raw, order),
        ("string", Some("currency")) => currency(raw),
        ("string", Some("email")) => text(raw)
            .map(|s| s.to_lowercase())
            .map_or_else(not_text, |s| email(&s)),
        ("string", Some("iban")) => text(raw).map_or_else(not_text, |s| iban(&s)),
        // Kept when the check character fails, but marked: it gets a second
        // look and goes to review.
        ("string", Some("gstin")) => text(raw).map_or_else(not_text, |s| {
            let (v, ok) = crate::gstin::repair(&s);
            if ok {
                Normalized::ok(json!(v))
            } else {
                Normalized::ambiguous(json!(v))
            }
        }),
        ("string", Some("phone")) => text(raw).map_or_else(not_text, |s| phone(&s)),
        ("string", _) => match raw {
            Value::String(s) => Normalized::ok(Value::String(collapse(s))),
            Value::Number(n) => Normalized::ok(Value::String(n.to_string())),
            Value::Bool(b) => Normalized::ok(Value::String(b.to_string())),
            other => Normalized::fail(other.clone(), "expected text"),
        },
        ("list", _) => match raw {
            Value::Array(a) => Normalized::ok(Value::Array(
                a.iter()
                    // Tolerate items wrapped as {"value": ...} by a model that over-cites.
                    .map(|v| v.get("value").filter(|_| v.is_object()).unwrap_or(v))
                    .filter(|v| !v.is_null())
                    .map(|v| {
                        v.as_str()
                            .map(|s| json!(collapse(s).trim_end_matches([',', ';']).to_string()))
                            .unwrap_or(v.clone())
                    })
                    .collect(),
            )),
            Value::String(s) => Normalized::ok(Value::Array(
                s.split([',', ';', '\n'])
                    .map(str::trim)
                    .filter(|x| !x.is_empty())
                    .map(|x| json!(x))
                    .collect(),
            )),
            other => Normalized::fail(other.clone(), "expected a list"),
        },
        _ => Normalized::ok(raw.clone()),
    }
}

fn not_text() -> Normalized {
    Normalized::fail(Value::Null, "expected text")
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(collapse)
}

/// Trims and collapses runs of whitespace.
pub fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parses a printed amount: `1,234.56`, `1.234,56`, `(120.00)`, `120.00-`,
/// `$ 1 234`, `₹1,20,000.00`, `12.5%`.
/// Numeric dates on a page (`07/01/1976`, `25.03.2026`, `3-4-26`) as
/// (first, second, year) number triples.
fn numeric_dates(text: &str) -> Vec<(u32, u32, i32)> {
    let mut out = Vec::new();
    for tok in text.split(|c: char| c.is_whitespace() || c == '|' || c == ',' || c == ';') {
        let t = tok.trim_matches(|c: char| !c.is_ascii_digit());
        let parts: Vec<&str> = t.split(['/', '.', '-']).collect();
        if parts.len() != 3
            || parts
                .iter()
                .any(|p| p.is_empty() || !p.chars().all(|c| c.is_ascii_digit()))
        {
            continue;
        }
        // Year last only: ISO dates (year first) carry no order question.
        if parts[0].len() > 2 || parts[1].len() > 2 || !matches!(parts[2].len(), 2 | 4) {
            continue;
        }
        let (Ok(a), Ok(b), Ok(y)) = (
            parts[0].parse::<u32>(),
            parts[1].parse::<u32>(),
            parts[2].parse::<i32>(),
        ) else {
            continue;
        };
        let y = if y < 100 { 2000 + y } else { y };
        out.push((a, b, y));
    }
    out
}

/// The date order a page itself shows, from dates that can only be read one
/// way (`25/03/2026` is day first, `03/25/2026` month first). `None` when the
/// page shows neither or both.
pub fn page_date_order(text: &str) -> Option<DateOrder> {
    let (mut day, mut month) = (0u32, 0u32);
    for (a, b, _) in numeric_dates(text) {
        if (13..=31).contains(&a) && (1..=12).contains(&b) {
            day += 1;
        } else if (1..=12).contains(&a) && (13..=31).contains(&b) {
            month += 1;
        }
    }
    match (day, month) {
        (d, 0) if d > 0 => Some(DateOrder::DayFirst),
        (0, m) if m > 0 => Some(DateOrder::MonthFirst),
        _ => None,
    }
}

/// Corrects an ISO date the reader took in the wrong order: when the page is
/// known to write `order` and shows this date only as the swapped reading
/// (07/01/1976 on a day-first page read as 1 July), returns the page's
/// reading. `None` when nothing needs changing.
pub fn fix_date_order(iso: &str, text: &str, order: DateOrder) -> Option<String> {
    let d = NaiveDate::parse_from_str(iso, "%Y-%m-%d").ok()?;
    let (y, m, day) = (d.year(), d.month(), d.day());
    if m == day || m > 12 || day > 12 {
        return None;
    }
    let dates = numeric_dates(text);
    let shown = |first: u32, second: u32| {
        dates
            .iter()
            .any(|&(a, b, yy)| a == first && b == second && yy == y)
    };
    // As printed on the page, in the page's order, the model's value would be:
    let (as_is, swapped) = match order {
        DateOrder::DayFirst => (shown(day, m), shown(m, day)),
        DateOrder::MonthFirst => (shown(m, day), shown(day, m)),
    };
    if swapped && !as_is {
        NaiveDate::from_ymd_opt(y, day, m).map(|n| n.format("%Y-%m-%d").to_string())
    } else {
        None
    }
}

/// Which decimal mark a page uses, judged from numbers that can only be read
/// one way (`1.234,56`, `12,50`, `1,234.56`, `12.50`). `None` when the page
/// gives no evidence either way.
pub fn decimal_comma(text: &str) -> Option<bool> {
    let (mut comma, mut dot) = (0u32, 0u32);
    for tok in text.split_whitespace() {
        let t = tok.trim_matches(|c: char| !c.is_ascii_digit());
        if t.is_empty()
            || !t
                .chars()
                .all(|c| c.is_ascii_digit() || c == '.' || c == ',')
        {
            continue;
        }
        let dots = t.matches('.').count();
        let commas = t.matches(',').count();
        let tail = |sep: char| t.len() - t.rfind(sep).unwrap() - 1;
        match (dots, commas) {
            (0, 0) => {}
            (d, c) if d > 0 && c > 0 => {
                if t.rfind(',') > t.rfind('.') {
                    comma += 1
                } else {
                    dot += 1
                }
            }
            (0, 1) if (1..=2).contains(&tail(',')) => comma += 1,
            (1, 0) if (1..=2).contains(&tail('.')) => dot += 1,
            (d, 0) if d > 1 && t.split('.').skip(1).all(|g| g.len() == 3) => comma += 1,
            (0, c) if c > 1 && t.split(',').skip(1).all(|g| g.len() == 3) => dot += 1,
            _ => {}
        }
    }
    match comma.cmp(&dot) {
        std::cmp::Ordering::Greater => Some(true),
        std::cmp::Ordering::Less => Some(false),
        std::cmp::Ordering::Equal => None,
    }
}

/// Rewrites a number written with one ambiguous separator (`1,003`,
/// `1.200`) in the page's own style, so the general parser reads it right.
/// Returns `None` when the text is not such a number.
pub fn apply_decimal_style(s: &str, comma_decimal: bool) -> Option<String> {
    let first = s.find(|c: char| c.is_ascii_digit())?;
    let last = s.rfind(|c: char| c.is_ascii_digit())?;
    let core = &s[first..=last];
    let dots = core.matches('.').count();
    let commas = core.matches(',').count();
    let fixed = match (dots, commas, comma_decimal) {
        (0, 1, true) => core.replace(',', "."),
        (1, 0, true) => core.replace('.', ""),
        (0, 1, false) => core.replace(',', ""),
        (1, 0, false) => core.to_string(),
        _ => return None,
    };
    Some(format!("{}{}{}", &s[..first], fixed, &s[last + 1..]))
}

pub fn parse_amount(s: &str) -> Option<(f64, bool)> {
    let t = s.trim();
    // The number runs from the first digit to the last; anything around it
    // (currency, "Rs.", a closing full stop) is not part of it.
    let first = t.find(|c: char| c.is_ascii_digit())?;
    let last = t.rfind(|c: char| c.is_ascii_digit())?;
    let before = &t[..first];
    let after = &t[last + 1..];
    let negative = before.contains(['-', '−'])
        || after.trim_start().starts_with('-')
        || (before.contains('(') && after.contains(')'));
    let digits: String = t[first..=last]
        .chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '\''))
        .collect();
    let dots = digits.matches('.').count();
    let commas = digits.matches(',').count();
    let mut ambiguous = false;
    let canonical = match (dots, commas) {
        (0, 0) => digits.replace('\'', ""),
        (_, 0) if dots > 1 => digits.replace(['.', '\''], ""),
        (0, _) if commas > 1 => digits.replace([',', '\''], ""),
        (1, 0) => {
            // 1.234 could be one thousand two hundred thirty-four (de) or 1.234.
            let after = digits.len() - digits.find('.').unwrap() - 1;
            ambiguous = after == 3;
            digits.replace('\'', "")
        }
        (0, 1) => {
            let after = digits.len() - digits.find(',').unwrap() - 1;
            if after == 3 {
                ambiguous = true;
                digits.replace([',', '\''], "")
            } else {
                digits.replace('\'', "").replace(',', ".")
            }
        }
        _ => {
            // Both present: the last one is the decimal mark.
            let last_dot = digits.rfind('.').unwrap();
            let last_comma = digits.rfind(',').unwrap();
            if last_dot > last_comma {
                digits.replace([',', '\''], "")
            } else {
                digits.replace(['.', '\''], "").replace(',', ".")
            }
        }
    };
    let v: f64 = canonical.parse().ok()?;
    Some((if negative { -v } else { v }, ambiguous))
}

fn number(raw: &Value, integer: bool, format: Option<&str>) -> Normalized {
    let (v, ambiguous) = match raw {
        Value::Number(n) => (n.as_f64().unwrap_or(0.0), false),
        Value::String(s) => match parse_amount(s) {
            Some(x) => x,
            None => return Normalized::fail(Value::Null, format!("not a number: {s}")),
        },
        Value::Bool(_) | Value::Array(_) | Value::Object(_) | Value::Null => {
            return Normalized::fail(Value::Null, "expected a number");
        }
    };
    let v = if format == Some("amount") {
        (v * 100.0).round() / 100.0
    } else {
        v
    };
    let value = if integer {
        if v.fract().abs() > 1e-9 {
            return Normalized::fail(json!(v), "expected a whole number");
        }
        json!(v as i64)
    } else {
        json!(v)
    };
    Normalized {
        value,
        ambiguous,
        issue: None,
    }
}

fn boolean(raw: &Value) -> Normalized {
    match raw {
        Value::Bool(b) => Normalized::ok(json!(b)),
        Value::String(s) => match s.trim().to_lowercase().as_str() {
            "yes" | "y" | "true" | "x" | "✓" | "✔" | "checked" | "1" => {
                Normalized::ok(json!(true))
            }
            "no" | "n" | "false" | "unchecked" | "0" | "" => Normalized::ok(json!(false)),
            other => Normalized::fail(Value::Null, format!("not a yes/no value: {other}")),
        },
        Value::Number(n) => Normalized::ok(json!(n.as_f64() != Some(0.0))),
        _ => Normalized::fail(Value::Null, "expected yes/no"),
    }
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

/// Parses a printed date into `YYYY-MM-DD`.
pub fn parse_date(s: &str, order: DateOrder) -> Option<(NaiveDate, bool)> {
    let t = s.trim().to_lowercase().replace(',', " ");
    // ISO first.
    if let Ok(d) = NaiveDate::parse_from_str(t.get(..10).unwrap_or(&t), "%Y-%m-%d") {
        return Some((d, false));
    }
    // Month names: "3 April 2025", "April 3 2025", "03-Apr-25".
    let words: Vec<String> = t
        .split(|c: char| c.is_whitespace() || c == '-' || c == '/' || c == '.')
        .filter(|w| !w.is_empty())
        .map(|w| {
            // Strip ordinal suffixes (3rd, 21st) from numbers only.
            if w.starts_with(|c: char| c.is_ascii_digit()) {
                w.trim_end_matches(['s', 't', 'n', 'd', 'h', 'r'])
                    .to_string()
            } else {
                w.to_string()
            }
        })
        .collect();
    if let Some(mi) = words
        .iter()
        .position(|w| MONTHS.iter().any(|m| w.starts_with(m)))
    {
        let month = MONTHS.iter().position(|m| words[mi].starts_with(m))? as u32 + 1;
        let nums: Vec<i32> = words.iter().filter_map(|w| w.parse().ok()).collect();
        if nums.len() >= 2 {
            let (day, year) = if nums[0] > 31 {
                (nums[1], nums[0])
            } else {
                (nums[0], nums[1])
            };
            let year = if year < 100 { 2000 + year } else { year };
            return NaiveDate::from_ymd_opt(year, month, day as u32).map(|d| (d, false));
        }
        return None;
    }
    // Numeric: d/m/y, m/d/y, y/m/d with / . - separators.
    let nums: Vec<&str> = t
        .split(['/', '.', '-', ' '])
        .filter(|x| !x.is_empty())
        .collect();
    if nums.len() != 3 || !nums.iter().all(|n| n.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    let n: Vec<i32> = nums.iter().map(|x| x.parse().unwrap_or(0)).collect();
    if nums[0].len() == 4 {
        return NaiveDate::from_ymd_opt(n[0], n[1] as u32, n[2] as u32).map(|d| (d, false));
    }
    let year = if nums[2].len() <= 2 {
        2000 + n[2]
    } else {
        n[2]
    };
    let (a, b) = (n[0] as u32, n[1] as u32);
    let ambiguous = a <= 12 && b <= 12 && a != b;
    let (day, month) = match order {
        DateOrder::DayFirst if a <= 31 && b <= 12 => (a, b),
        DateOrder::MonthFirst if a <= 12 && b <= 31 => (b, a),
        _ if a > 12 => (a, b),
        _ => (b, a),
    };
    NaiveDate::from_ymd_opt(year, month, day).map(|d| (d, ambiguous))
}

fn date(raw: &Value, order: DateOrder) -> Normalized {
    let Some(s) = raw.as_str() else {
        return Normalized::fail(Value::Null, "expected a date");
    };
    match parse_date(s, order) {
        Some((d, amb)) => {
            let v = json!(d.format("%Y-%m-%d").to_string());
            if amb {
                Normalized::ambiguous(v)
            } else {
                Normalized::ok(v)
            }
        }
        None => Normalized::fail(Value::Null, format!("not a date: {s}")),
    }
}

/// Maps symbols and names to ISO 4217 codes. `$` and `¥` are ambiguous.
pub fn parse_currency(s: &str) -> Option<(&'static str, bool)> {
    let t = s.trim().to_uppercase();
    const CODES: [&str; 16] = [
        "USD", "EUR", "GBP", "INR", "JPY", "CNY", "CAD", "AUD", "CHF", "SGD", "AED", "SAR", "ZAR",
        "BRL", "MXN", "HKD",
    ];
    if let Some(c) = CODES.iter().find(|c| t.contains(*c)) {
        return Some((c, false));
    }
    let map: [(&str, &str, bool); 9] = [
        ("€", "EUR", false),
        ("£", "GBP", false),
        ("₹", "INR", false),
        ("RS", "INR", false),
        ("US$", "USD", false),
        ("C$", "CAD", false),
        ("A$", "AUD", false),
        ("$", "USD", true),
        ("¥", "JPY", true),
    ];
    map.iter()
        .find(|(sym, _, _)| t.contains(sym))
        .map(|(_, c, amb)| (*c, *amb))
}

fn currency(raw: &Value) -> Normalized {
    let Some(s) = raw.as_str() else {
        return Normalized::fail(Value::Null, "expected a currency");
    };
    match parse_currency(s) {
        Some((c, amb)) => Normalized {
            value: json!(c),
            ambiguous: amb,
            issue: None,
        },
        None => Normalized::fail(json!(collapse(s)), format!("unknown currency: {s}")),
    }
}

fn email(s: &str) -> Normalized {
    let s = s.replace(' ', "");
    let ok = s
        .split_once('@')
        .is_some_and(|(a, b)| !a.is_empty() && b.contains('.') && !b.starts_with('.'));
    if ok {
        Normalized::ok(json!(s))
    } else {
        Normalized::fail(json!(s), "not an email address")
    }
}

/// IBAN with ISO 13616 mod-97 check.
fn iban(s: &str) -> Normalized {
    let c: String = s
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_uppercase();
    if c.len() < 15 || c.len() > 34 || !c.chars().all(|x| x.is_ascii_alphanumeric()) {
        return Normalized::fail(json!(c), "not an IBAN");
    }
    let rearranged = format!("{}{}", &c[4..], &c[..4]);
    let mut rem: u32 = 0;
    for ch in rearranged.chars() {
        let d = ch.to_digit(36).unwrap_or(0);
        rem = if d >= 10 {
            (rem * 100 + d) % 97
        } else {
            (rem * 10 + d) % 97
        };
    }
    if rem == 1 {
        Normalized::ok(json!(c))
    } else {
        Normalized::fail(json!(c), "IBAN check digits do not match")
    }
}

fn phone(s: &str) -> Normalized {
    let plus = s.trim_start().starts_with('+');
    let digits: String = s.chars().filter(char::is_ascii_digit).collect();
    if !(7..=15).contains(&digits.len()) {
        return Normalized::fail(json!(collapse(s)), "not a phone number");
    }
    Normalized::ok(json!(if plus { format!("+{digits}") } else { digits }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_decimal_style() {
        assert_eq!(
            decimal_comma("Total 1.234,56 EUR Freight 12,50"),
            Some(true)
        );
        assert_eq!(
            decimal_comma("Total 1,234.56 USD Freight 12.50"),
            Some(false)
        );
        assert_eq!(decimal_comma("Invoice 2024 date 15.03.2024"), None);
        assert_eq!(apply_decimal_style("1,003", true).as_deref(), Some("1.003"));
        assert_eq!(
            apply_decimal_style("1.200 kg", true).as_deref(),
            Some("1200 kg")
        );
        assert_eq!(apply_decimal_style("1,200", false).as_deref(), Some("1200"));
        assert_eq!(apply_decimal_style("1.234,56", true), None);
        assert_eq!(parse_amount("1.003").map(|x| x.0), Some(1.003));
    }

    #[test]
    fn amounts() {
        assert_eq!(parse_amount("1,234.56"), Some((1234.56, false)));
        assert_eq!(parse_amount("1.234,56"), Some((1234.56, false)));
        assert_eq!(parse_amount("(120.00)"), Some((-120.0, false)));
        assert_eq!(parse_amount("₹1,20,000.00"), Some((120000.0, false)));
        assert_eq!(parse_amount("1,234"), Some((1234.0, true)));
        assert_eq!(parse_amount("12,5"), Some((12.5, false)));
        assert_eq!(parse_amount("CHF 1'234.50"), Some((1234.5, false)));
        assert_eq!(parse_amount("n/a"), None);
        assert_eq!(parse_amount("S$-389.87"), Some((-389.87, false)));
        assert_eq!(parse_amount("₹17,75,000.00."), Some((1775000.0, false)));
        assert_eq!(parse_amount("Rs. 1,250.50"), Some((1250.5, false)));
        assert_eq!(parse_amount("120.00-"), Some((-120.0, false)));
    }

    #[test]
    fn page_date_order_and_fix() {
        let dmy = "Issued 25/03/2026. Date of birth 07/01/1976";
        assert_eq!(page_date_order(dmy), Some(DateOrder::DayFirst));
        // Read as 1 July: the page writes day first, so it is 7 January.
        assert_eq!(
            fix_date_order("1976-07-01", dmy, DateOrder::DayFirst).as_deref(),
            Some("1976-01-07")
        );
        // Already right.
        assert_eq!(fix_date_order("1976-01-07", dmy, DateOrder::DayFirst), None);
        let mdy = "Issued 03/25/2026. Born 07/01/1976";
        assert_eq!(page_date_order(mdy), Some(DateOrder::MonthFirst));
        assert_eq!(
            fix_date_order("1976-07-01", mdy, DateOrder::MonthFirst),
            None
        );
        assert_eq!(page_date_order("Born 07/01/1976"), None);
        // Both orders shown: no verdict.
        assert_eq!(page_date_order("25/03/2026 and 03/25/2026"), None);
        // ISO on the page carries no order.
        assert_eq!(page_date_order("2026-03-25"), None);
    }

    #[test]
    fn dates() {
        let d = |s, o| parse_date(s, o).map(|(d, a)| (d.to_string(), a));
        assert_eq!(
            d("2025-04-03", DateOrder::DayFirst),
            Some(("2025-04-03".into(), false))
        );
        assert_eq!(
            d("03/04/2025", DateOrder::DayFirst),
            Some(("2025-04-03".into(), true))
        );
        assert_eq!(
            d("03/04/2025", DateOrder::MonthFirst),
            Some(("2025-03-04".into(), true))
        );
        assert_eq!(
            d("25/04/2025", DateOrder::MonthFirst),
            Some(("2025-04-25".into(), false))
        );
        assert_eq!(
            d("3rd April, 2025", DateOrder::DayFirst),
            Some(("2025-04-03".into(), false))
        );
        assert_eq!(
            d("April 3 2025", DateOrder::DayFirst),
            Some(("2025-04-03".into(), false))
        );
        assert_eq!(
            d("03-Apr-25", DateOrder::DayFirst),
            Some(("2025-04-03".into(), false))
        );
        assert_eq!(d("31/02/2025", DateOrder::DayFirst), None);
    }

    #[test]
    fn other_formats() {
        let n = |v: Value, k, f| normalize(&v, k, f, DateOrder::DayFirst);
        assert_eq!(
            n(json!("Rs. 500"), "string", Some("currency")).value,
            json!("INR")
        );
        assert!(n(json!("$"), "string", Some("currency")).ambiguous);
        assert_eq!(
            n(json!("GB82 WEST 1234 5698 7654 32"), "string", Some("iban")).issue,
            None
        );
        assert!(
            n(json!("GB82 WEST 1234 5698 7654 33"), "string", Some("iban"))
                .issue
                .is_some()
        );
        assert_eq!(
            n(json!("+44 (0)20 7946 0018"), "string", Some("phone")).value,
            json!("+4402079460018")
        );
        assert_eq!(n(json!(" A  b "), "string", None).value, json!("A b"));
        assert_eq!(n(json!("12"), "integer", None).value, json!(12));
        assert!(n(json!("12.5"), "integer", None).issue.is_some());
        assert_eq!(n(json!("Yes"), "boolean", None).value, json!(true));
        assert_eq!(n(json!("a, b"), "list", None).value, json!(["a", "b"]));
    }
}
