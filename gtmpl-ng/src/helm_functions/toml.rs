//! `toToml` and `fromToml`, writing the layout of BurntSushi/toml v1.6.0, the encoder Helm uses.

use std::collections::HashMap;

use gtmpl_value_ng::{FuncError, NumberKind, Time, Value, RFC3339_NANO};

use crate::printf::sprintf;

type Out = Result<(), String>;

fn quote(s: &str) -> String {
    let mut out = String::from('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            '\0'..='\u{1f}' | '\u{7f}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out + "\""
}

fn bare(k: &str) -> String {
    let plain = !k.is_empty()
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if plain {
        k.to_owned()
    } else {
        quote(k)
    }
}

fn is_table(v: &Value) -> Result<bool, String> {
    match v {
        Value::Map(_) | Value::Object(_) => Ok(true),
        Value::Array(a) if !a.is_empty() => {
            if a.iter().any(|e| matches!(e, Value::Nil)) {
                return Err("toml: cannot encode array with nil element".to_owned());
            }
            Ok(a.iter()
                .all(|e| matches!(e, Value::Map(_) | Value::Object(_))))
        }
        _ => Ok(false),
    }
}

fn sorted(m: &HashMap<String, Value>) -> Result<[Vec<(&String, &Value)>; 2], String> {
    let (mut direct, mut sub) = (Vec::new(), Vec::new());
    for (k, v) in m {
        if is_table(v)? {
            sub.push((k, v))
        } else {
            direct.push((k, v))
        }
    }
    direct.sort_by_key(|e| e.0);
    sub.sort_by_key(|e| e.0);
    Ok([direct, sub])
}

fn element(out: &mut String, v: &Value) -> Out {
    match v {
        Value::String(s) => out.push_str(&quote(s)),
        Value::Bool(b) => out.push_str(&b.to_string()),
        Value::Number(n) => match n.kind() {
            NumberKind::Float(f) if f.is_nan() => out.push_str("nan"),
            NumberKind::Float(f) if f.is_infinite() => {
                out.push_str(if f < 0.0 { "-inf" } else { "inf" })
            }
            NumberKind::Float(f) => {
                let g = sprintf("%g", &[Value::from(f)]);
                let exact = g.contains(['e', '.']);
                out.push_str(&g);
                if !exact {
                    out.push_str(".0");
                }
            }
            _ => out.push_str(&n.to_string()),
        },
        Value::Array(a) => {
            out.push('[');
            for (i, e) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                element(out, e)?;
            }
            out.push(']');
        }
        Value::Map(m) | Value::Object(m) => {
            let [direct, sub] = sorted(m)?;
            let trail = !sub.is_empty();
            out.push('{');
            for (keys, last) in [(direct, !trail), (sub, true)] {
                let n = keys.len();
                for (i, (k, v)) in keys.into_iter().enumerate() {
                    if matches!(v, Value::Nil) {
                        continue;
                    }
                    out.push_str(&format!("{} = ", bare(k)));
                    element(out, v)?;
                    if !last || i + 1 != n {
                        out.push_str(", ");
                    }
                }
            }
            out.push('}');
        }
        Value::Time(t) => {
            let local = match t.format("MST").as_str() {
                "datetime-local" => Some("2006-01-02T15:04:05.999999999"),
                "date-local" => Some("2006-01-02"),
                "time-local" => Some("15:04:05.999999999"),
                _ => None,
            };
            out.push_str(&match local {
                Some(layout) => t.in_zone("UTC").unwrap().format(layout),
                None => t.format(RFC3339_NANO),
            })
        }
        other => return Err(format!("toml: unsupported type: {other:?}")),
    }
    Ok(())
}

fn newline(out: &mut String) {
    if !out.is_empty() {
        out.push('\n');
    }
}

fn table(out: &mut String, key: &[&str], m: &HashMap<String, Value>) -> Out {
    for (k, v) in sorted(m)?.into_iter().flatten() {
        let mut path = key.to_vec();
        path.push(k);
        encode(out, &path, v)?;
    }
    Ok(())
}

fn encode(out: &mut String, key: &[&str], v: &Value) -> Out {
    let indent = "  ".repeat(key.len() - 1);
    let header = key.iter().map(|k| bare(k)).collect::<Vec<_>>().join(".");
    match v {
        Value::Nil => {}
        Value::Map(m) | Value::Object(m) => {
            if key.len() == 1 {
                newline(out);
            }
            out.push_str(&format!("{indent}[{header}]"));
            newline(out);
            table(out, key, m)?;
        }
        Value::Array(a) if is_table(v)? => {
            for e in a {
                if let Value::Map(m) | Value::Object(m) = e {
                    newline(out);
                    out.push_str(&format!("{indent}[[{header}]]"));
                    newline(out);
                    table(out, key, m)?;
                }
            }
        }
        _ => {
            out.push_str(&format!("{indent}{} = ", bare(key[key.len() - 1])));
            element(out, v)?;
            newline(out);
        }
    }
    Ok(())
}

/// Encodes a map as TOML; on failure it returns the error text, as Helm does.
pub fn to_toml(args: &[Value]) -> Result<Value, FuncError> {
    let mut out = String::new();
    let result = match args.first() {
        Some(Value::Map(m) | Value::Object(m)) => table(&mut out, &[], m),
        Some(Value::Nil) => Ok(()),
        Some(v) if is_table(v).unwrap_or(false) => {
            Err("toml: top-level values must be Go maps or structs".to_owned())
        }
        Some(v) => element(&mut out, v),
        None => return Err(FuncError::ExactlyXArgs("toToml".to_owned(), 1)),
    };
    Ok(Value::String(result.err().unwrap_or(out)))
}

fn from_toml_value(v: toml::Value) -> Value {
    match v {
        toml::Value::String(s) => Value::String(s),
        toml::Value::Integer(i) => Value::from(i),
        toml::Value::Float(f) => Value::from(f),
        toml::Value::Boolean(b) => Value::Bool(b),
        toml::Value::Datetime(d) => {
            let (layout, zone) = match (d.date, d.time, d.offset) {
                (_, _, Some(_)) => (RFC3339_NANO, None),
                (Some(_), Some(_), None) => {
                    ("2006-01-02T15:04:05.999999999", Some("datetime-local"))
                }
                (Some(_), None, None) => ("2006-01-02", Some("date-local")),
                _ => ("15:04:05.999999999", Some("time-local")),
            };
            match Time::parse_in_local(layout, &d.to_string()) {
                Ok(t) => Value::Time(zone.map_or(t.clone(), |z| t.with_zone_name(z))),
                Err(_) => Value::String(d.to_string()),
            }
        }
        toml::Value::Array(a) => Value::Array(a.into_iter().map(from_toml_value).collect()),
        toml::Value::Table(t) => Value::Map(
            t.into_iter()
                .map(|(k, v)| (k, from_toml_value(v)))
                .collect(),
        ),
    }
}

/// Decodes TOML into a map; on failure the map holds the message under `Error`, as Helm does.
pub fn from_toml(args: &[Value]) -> Result<Value, FuncError> {
    let text = args
        .first()
        .ok_or_else(|| FuncError::ExactlyXArgs("fromToml".to_owned(), 1))?;
    Ok(match text.to_string().parse::<toml::Table>() {
        Ok(t) => from_toml_value(toml::Value::Table(t)),
        Err(e) => Value::Map(HashMap::from([(
            "Error".to_owned(),
            Value::String(e.to_string()),
        )])),
    })
}
