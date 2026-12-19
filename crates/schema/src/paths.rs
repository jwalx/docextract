use serde_json::{Map, Value};

/// One step of a concrete path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Key(String),
    Index(usize),
}

/// Parses `line_items[2].amount` into steps. `[]` (no index) is rejected.
pub fn parse_path(p: &str) -> Option<Vec<Step>> {
    let mut steps = Vec::new();
    for part in p.split('.') {
        let (key, mut rest) = match part.find('[') {
            Some(i) => (&part[..i], &part[i..]),
            None => (part, ""),
        };
        if !key.is_empty() {
            steps.push(Step::Key(key.to_string()));
        }
        while let Some(r) = rest.strip_prefix('[') {
            let end = r.find(']')?;
            steps.push(Step::Index(r[..end].parse().ok()?));
            rest = &r[end + 1..];
        }
    }
    (!steps.is_empty()).then_some(steps)
}

/// Accepts JSON-Pointer-style paths too: `earnings/0/amount` becomes
/// `earnings[0].amount`; dotted paths are returned unchanged.
pub fn dotted(p: &str) -> String {
    if !p.contains('/') {
        return p.to_string();
    }
    let mut out = String::new();
    for seg in p.trim_start_matches('/').split('/') {
        if seg.chars().all(|c| c.is_ascii_digit()) && !seg.is_empty() {
            out.push_str(&format!("[{seg}]"));
        } else {
            if !out.is_empty() {
                out.push('.');
            }
            out.push_str(seg);
        }
    }
    out
}

/// `line_items[0].amount` → `line_items/0/amount` (the JSON-Pointer style
/// used for field keys in results, without the leading slash).
pub fn pointer(p: &str) -> String {
    if p.contains('/') {
        return p.to_string();
    }
    p.replace("][", "/")
        .replace(['[', '.'], "/")
        .replace(']', "")
}

/// Reads the value at a concrete path (dotted or pointer style).
pub fn get_at<'a>(data: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = data;
    for s in parse_path(&dotted(path))? {
        cur = match s {
            Step::Key(k) => cur.get(&k)?,
            Step::Index(i) => cur.get(i)?,
        };
    }
    Some(cur)
}

/// Writes a value at a concrete path, creating objects and padding arrays
/// with empty objects as needed.
pub fn set_at(data: &mut Value, path: &str, value: Value) -> bool {
    let Some(steps) = parse_path(path) else {
        return false;
    };
    let mut cur = data;
    for (i, s) in steps.iter().enumerate() {
        let last = i + 1 == steps.len();
        match s {
            Step::Key(k) => {
                if !cur.is_object() {
                    *cur = Value::Object(Map::new());
                }
                let m = cur.as_object_mut().expect("object");
                if last {
                    m.insert(k.clone(), value);
                    return true;
                }
                cur = m.entry(k.clone()).or_insert(Value::Null);
            }
            Step::Index(idx) => {
                if !cur.is_array() {
                    *cur = Value::Array(vec![]);
                }
                let a = cur.as_array_mut().expect("array");
                while a.len() <= *idx {
                    a.push(Value::Object(Map::new()));
                }
                if last {
                    a[*idx] = value;
                    return true;
                }
                cur = &mut a[*idx];
            }
        }
    }
    false
}

/// Values at a path that may mix generic (`[]`, all items) and concrete
/// (`[0]`) indices, flattening arrays: `line_items[].amount`, `earnings[0].amount`.
pub fn values_at<'a>(data: &'a Value, path: &str) -> Vec<&'a Value> {
    let mut cur: Vec<&Value> = vec![data];
    for part in path.split('.') {
        let (key, rest) = match part.find('[') {
            Some(i) => (&part[..i], &part[i..]),
            None => (part, ""),
        };
        let mut next = Vec::new();
        for v in cur {
            let v = if key.is_empty() { Some(v) } else { v.get(key) };
            let Some(v) = v else { continue };
            let mut level = vec![v];
            let mut r = rest;
            while let Some(inner) = r.strip_prefix('[') {
                let Some(end) = inner.find(']') else { break };
                let idx = &inner[..end];
                level = if idx.is_empty() {
                    level
                        .into_iter()
                        .filter_map(Value::as_array)
                        .flatten()
                        .collect()
                } else {
                    match idx.parse::<usize>() {
                        Ok(i) => level.into_iter().filter_map(|x| x.get(i)).collect(),
                        Err(_) => vec![],
                    }
                };
                r = &inner[end + 1..];
            }
            next.extend(level);
        }
        cur = next;
    }
    cur
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn get_set_and_collect() {
        let mut d = json!({});
        assert!(set_at(&mut d, "items[1].amount", json!(5)));
        assert!(set_at(&mut d, "vendor.name", json!("Acme")));
        assert_eq!(
            d,
            json!({"items": [{}, {"amount": 5}], "vendor": {"name": "Acme"}})
        );
        assert_eq!(get_at(&d, "items[1].amount"), Some(&json!(5)));
        set_at(&mut d, "items[0].amount", json!(2));
        let vals: Vec<_> = values_at(&d, "items[].amount")
            .into_iter()
            .cloned()
            .collect();
        assert_eq!(vals, vec![json!(2), json!(5)]);
        assert!(parse_path("a[x]").is_none());
        assert_eq!(dotted("earnings/0/amount"), "earnings[0].amount");
        assert_eq!(pointer("line_items[2].amount"), "line_items/2/amount");
        assert_eq!(pointer("vendor.name"), "vendor/name");
        assert_eq!(dotted(&pointer("a[1][2].b")), "a[1][2].b");
        assert_eq!(get_at(&d, "items/1/amount"), Some(&json!(5)));
        assert_eq!(values_at(&d, "items[1].amount"), vec![&json!(5)]);
    }
}
