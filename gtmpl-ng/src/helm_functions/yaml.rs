//! YAML as Helm writes and reads it: yaml.v2's YAML 1.1 scalar rules over libyaml events, via a JSON round trip.

use std::collections::HashMap;

use gtmpl_value_ng::{Number, NumberKind, Time, Value, RFC3339_NANO};
use lazy_static::lazy_static;
use libyaml_safer::{
    Emitter, Encoding, Event, EventData, MappingStyle, Parser, ScalarStyle, SequenceStyle,
};
use regex::Regex;

use crate::printf::sprintf;

lazy_static! {
    static ref BASE60: Regex =
        Regex::new(r"^[-+]?[0-9][0-9_]*(?::[0-5]?[0-9])+(?:\.[0-9_]*)?$").unwrap();
    static ref FLOAT: Regex =
        Regex::new(r"^[-+]?(\.[0-9]+|[0-9]+(\.[0-9]*)?)([eE][-+]?[0-9]+)?$").unwrap();
}

#[derive(Debug, PartialEq)]
enum Scalar {
    Str,
    Null,
    Bool(bool),
    Int(i128),
    Float(f64),
}

fn go_int(s: &str) -> Option<i128> {
    let (neg, body) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let lower = body.to_ascii_lowercase();
    let (radix, digits) = match lower.as_bytes() {
        [b'0', b'x', ..] => (16, &body[2..]),
        [b'0', b'o', ..] => (8, &body[2..]),
        [b'0', b'b', ..] => (2, &body[2..]),
        [b'0', _, ..] => (8, &body[1..]),
        _ => (10, body),
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    let n = i128::from_str_radix(digits, radix).ok()?;
    let n = if neg { -n } else { n };
    (i128::from(i64::MIN)..=i128::from(u64::MAX))
        .contains(&n)
        .then_some(n)
}

fn timestamp(s: &str) -> bool {
    let year = s.bytes().take_while(u8::is_ascii_digit).count();
    year == 4
        && s.as_bytes().get(4) == Some(&b'-')
        && [
            "2006-1-2T15:4:5.999999999Z07:00",
            "2006-1-2t15:4:5.999999999Z07:00",
            "2006-1-2 15:4:5.999999999",
            "2006-1-2",
        ]
        .iter()
        .any(|layout| Time::parse_in_local(layout, s).is_ok())
}

/// The type yaml.v2 gives a plain scalar, as its `resolve` does.
fn resolve(s: &str) -> Scalar {
    match s {
        "y" | "Y" | "yes" | "Yes" | "YES" | "true" | "True" | "TRUE" | "on" | "On" | "ON" => {
            return Scalar::Bool(true)
        }
        "n" | "N" | "no" | "No" | "NO" | "false" | "False" | "FALSE" | "off" | "Off" | "OFF" => {
            return Scalar::Bool(false)
        }
        "" | "~" | "null" | "Null" | "NULL" => return Scalar::Null,
        ".nan" | ".NaN" | ".NAN" => return Scalar::Float(f64::NAN),
        ".inf" | ".Inf" | ".INF" | "+.inf" | "+.Inf" | "+.INF" => {
            return Scalar::Float(f64::INFINITY)
        }
        "-.inf" | "-.Inf" | "-.INF" => return Scalar::Float(f64::NEG_INFINITY),
        _ => {}
    }
    match s.as_bytes()[0] {
        b'.' => s.parse().map_or(Scalar::Str, Scalar::Float),
        b'0'..=b'9' | b'+' | b'-' => {
            if timestamp(s) {
                return Scalar::Str;
            }
            let plain = s.replace('_', "");
            if let Some(n) = go_int(&plain) {
                return Scalar::Int(n);
            }
            if FLOAT.is_match(&plain) {
                if let Ok(f) = plain.parse() {
                    return Scalar::Float(f);
                }
            }
            match plain
                .strip_prefix("-0b")
                .map(|b| (true, b))
                .or(plain.strip_prefix("0b").map(|b| (false, b)))
            {
                Some((neg, b)) => i128::from_str_radix(b, 2)
                    .map_or(Scalar::Str, |n| Scalar::Int(if neg { -n } else { n })),
                None => Scalar::Str,
            }
        }
        _ => Scalar::Str,
    }
}

fn quoted(s: &str) -> bool {
    let timestamp_like = matches!(s.as_bytes().first(), Some(b'0'..=b'9')) && timestamp(s);
    resolve(s) != Scalar::Str || timestamp_like || BASE60.is_match(s)
}

// yaml.v2's `keyList.Less`: non-letters before letters, and digit runs compare as numbers.
fn key_order(a: &str, b: &str) -> std::cmp::Ordering {
    let (ar, br): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    for i in 0..ar.len().min(br.len()) {
        if ar[i] == br[i] {
            continue;
        }
        let (al, bl) = (ar[i].is_alphabetic(), br[i].is_alphabetic());
        if al && bl {
            return ar[i].cmp(&br[i]);
        }
        if al || bl {
            return if bl {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Greater
            };
        }
        let mut lead = 0;
        if ar[i] == '0' || br[i] == '0' {
            let nonzero = ar[..i]
                .iter()
                .rev()
                .take_while(|c| c.is_ascii_digit())
                .any(|c| *c != '0');
            lead = i64::from(nonzero);
        }
        let run = |r: &[char]| {
            let n = r[i..].iter().take_while(|c| c.is_ascii_digit()).count();
            let v = r[i..i + n].iter().fold(lead, |v, c| {
                v.wrapping_mul(10).wrapping_add(i64::from(*c as u8 - b'0'))
            });
            (v, i + n)
        };
        let ((an, ai), (bn, bi)) = (run(&ar), run(&br));
        return an.cmp(&bn).then(ai.cmp(&bi)).then(ar[i].cmp(&br[i]));
    }
    ar.len().cmp(&br.len())
}

fn scalar(value: &str, style: ScalarStyle) -> Event {
    Event::scalar(None, None, value, true, true, style)
}

fn string(s: &str) -> Event {
    let style = if s.contains('\n') {
        ScalarStyle::Literal
    } else if quoted(s) {
        ScalarStyle::DoubleQuoted
    } else {
        ScalarStyle::Plain
    };
    scalar(s, style)
}

fn events(v: &Value, out: &mut Vec<Event>) -> Result<(), String> {
    match v {
        Value::Nil | Value::NoValue => out.push(scalar("null", ScalarStyle::Plain)),
        Value::Bool(b) => out.push(scalar(&b.to_string(), ScalarStyle::Plain)),
        Value::String(s) => out.push(string(s)),
        Value::Time(t) => out.push(string(&t.format(RFC3339_NANO))),
        Value::Number(n) => {
            let text = match n.kind() {
                NumberKind::Float(f) if !f.is_finite() => {
                    return Err(format!(
                        "json: unsupported value: {}",
                        sprintf("%v", std::slice::from_ref(v))
                    ))
                }
                NumberKind::Float(f)
                    if f.fract() == 0.0 && f.abs() < 1e21 && f.abs() <= u64::MAX as f64 =>
                {
                    format!("{f:.0}")
                }
                NumberKind::Float(_) => sprintf("%g", std::slice::from_ref(v)),
                _ => n.to_string(),
            };
            out.push(scalar(&text, ScalarStyle::Plain));
        }
        Value::Array(a) => {
            out.push(Event::sequence_start(
                None,
                None,
                true,
                SequenceStyle::Block,
            ));
            for e in a {
                events(e, out)?;
            }
            out.push(Event::sequence_end());
        }
        Value::Map(m) | Value::Object(m) => {
            out.push(Event::mapping_start(None, None, true, MappingStyle::Block));
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort_by(|a, b| key_order(a, b));
            for k in keys {
                out.push(string(k));
                events(&m[k], out)?;
            }
            out.push(Event::mapping_end());
        }
        Value::Function(_) => return Err("json: unsupported type: func".to_owned()),
    }
    Ok(())
}

/// Writes a value as Helm's `toYaml` does; `pretty` drops the 80-column wrap, as yaml.v3 does.
pub fn encode(v: &Value, pretty: bool) -> Result<String, String> {
    let mut list = vec![
        Event::stream_start(Encoding::Utf8),
        Event::document_start(None, &[], true),
    ];
    events(v, &mut list)?;
    list.extend([Event::document_end(true), Event::stream_end()]);
    let mut buf = Vec::new();
    {
        let mut emitter = Emitter::new();
        emitter.set_output_string(&mut buf);
        emitter.set_unicode(true);
        if pretty {
            emitter.set_width(-1);
        }
        for e in list {
            emitter.emit(e).map_err(|e| e.to_string())?;
        }
    }
    let text = String::from_utf8(buf).map_err(|e| e.to_string())?;
    let text = text
        .strip_suffix("...\n")
        .filter(|t| t.ends_with('\n'))
        .unwrap_or(&text);
    Ok(text.strip_suffix('\n').unwrap_or(text).to_owned())
}

fn key(v: Value) -> Result<String, String> {
    match v {
        Value::String(s) => Ok(s),
        Value::Nil => Ok("null".to_owned()),
        v @ (Value::Bool(_) | Value::Number(_)) => Ok(sprintf("%v", &[v])),
        v => Err(format!("unsupported map key: {v}")),
    }
}

struct Reader<'a> {
    parser: Parser<&'a mut &'a [u8]>,
    anchors: HashMap<String, Value>,
}

impl Reader<'_> {
    fn next(&mut self) -> Result<EventData, String> {
        self.parser
            .parse()
            .map(|e| e.data)
            .map_err(|e| e.to_string())
    }

    fn node(&mut self, event: EventData) -> Result<Value, String> {
        let (anchor, value) = match event {
            EventData::Alias { anchor } => {
                let v = self.anchors.get(&anchor).cloned();
                return v.ok_or_else(|| format!("yaml: unknown anchor '{anchor}' referenced"));
            }
            EventData::Scalar {
                anchor,
                tag,
                value,
                style,
                ..
            } => {
                let plain = style == ScalarStyle::Plain;
                let v = match tag.as_deref() {
                    Some("tag:yaml.org,2002:str") => Value::String(value),
                    _ if !plain && tag.is_none() => Value::String(value),
                    _ => match resolve(&value) {
                        Scalar::Str => Value::String(value),
                        Scalar::Null => Value::Nil,
                        Scalar::Bool(b) => Value::Bool(b),
                        Scalar::Int(n) => Value::Number(Number::float(n as f64)),
                        Scalar::Float(f) if f.is_finite() => Value::Number(Number::float(f)),
                        Scalar::Float(f) => {
                            let v = Value::from(f);
                            return Err(format!(
                                "json: unsupported value: {}",
                                sprintf("%v", &[v])
                            ));
                        }
                    },
                };
                (anchor, v)
            }
            EventData::SequenceStart { anchor, .. } => {
                let mut items = Vec::new();
                loop {
                    match self.next()? {
                        EventData::SequenceEnd => break,
                        e => items.push(self.node(e)?),
                    }
                }
                (anchor, Value::Array(items))
            }
            EventData::MappingStart { anchor, .. } => {
                let mut map = HashMap::new();
                let mut merged = Vec::new();
                loop {
                    let k = match self.next()? {
                        EventData::MappingEnd => break,
                        EventData::Scalar {
                            ref value,
                            style: ScalarStyle::Plain,
                            tag: None,
                            ..
                        } if value == "<<" => {
                            let e = self.next()?;
                            match self.node(e)? {
                                Value::Map(m) => merged.push(m),
                                Value::Array(a) => {
                                    for m in a {
                                        match m {
                                            Value::Map(m) => merged.push(m),
                                            _ => return Err("yaml: map merge requires map or sequence of maps as the value".to_owned()),
                                        }
                                    }
                                }
                                _ => return Err(
                                    "yaml: map merge requires map or sequence of maps as the value"
                                        .to_owned(),
                                ),
                            }
                            continue;
                        }
                        e => key(self.node(e)?)?,
                    };
                    let e = self.next()?;
                    map.insert(k, self.node(e)?);
                }
                for m in merged {
                    for (k, v) in m {
                        map.entry(k).or_insert(v);
                    }
                }
                (anchor, Value::Map(map))
            }
            other => return Err(format!("yaml: unexpected event {other:?}")),
        };
        if let Some(a) = anchor {
            self.anchors.insert(a, value.clone());
        }
        Ok(value)
    }
}

/// Reads the first YAML document as Helm's `fromYaml` does: YAML 1.1 scalars, string keys and float numbers.
pub fn decode(text: &str) -> Result<Value, String> {
    let mut bytes = text.as_bytes();
    let mut parser = Parser::new();
    parser.set_input_string(&mut bytes);
    let mut reader = Reader {
        parser,
        anchors: HashMap::new(),
    };
    let convert = |e: String| format!("error converting YAML to JSON: {e}");
    loop {
        match reader.next().map_err(convert)? {
            EventData::StreamStart { .. } | EventData::DocumentStart { .. } => {}
            EventData::StreamEnd => return Ok(Value::Nil),
            e => return reader.node(e).map_err(convert),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_yaml_1_1_scalars() {
        for (s, want) in [
            ("y", Scalar::Bool(true)),
            ("OFF", Scalar::Bool(false)),
            ("~", Scalar::Null),
            ("017", Scalar::Int(15)),
            ("0o17", Scalar::Int(15)),
            ("1_000", Scalar::Int(1000)),
            ("-0b101", Scalar::Int(-5)),
            ("08", Scalar::Float(8.0)),
            ("+.5", Scalar::Float(0.5)),
            ("1.2.3", Scalar::Str),
            ("._", Scalar::Str),
            ("<<", Scalar::Str),
            ("true1", Scalar::Str),
        ] {
            assert_eq!(resolve(s), want, "{s}");
        }
    }

    #[test]
    fn orders_keys_like_yaml_v2() {
        let mut keys = vec![
            "item10", "item9", "b", "~", "1", "a b", "A", "x01", "x1", "10", "9",
        ];
        keys.sort_by(|a, b| key_order(a, b));
        assert_eq!(
            keys,
            ["~", "1", "9", "10", "A", "a b", "b", "item9", "item10", "x1", "x01"]
        );
    }

    #[test]
    fn decodes_anchors_and_merges() {
        let v = decode("base: &b {a: 1, b: 2}\nc:\n  <<: *b\n  b: 3\n").unwrap();
        let Value::Map(m) = v else { panic!() };
        let Value::Map(c) = &m["c"] else { panic!() };
        assert_eq!(c["a"], Value::Number(Number::float(1.0)));
        assert_eq!(c["b"], Value::Number(Number::float(3.0)));
    }
}
