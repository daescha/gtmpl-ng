use crate::{FuncError, Value};
use std::collections::HashMap;

use super::conversion::{
    gtmpl_value_to_serde_json_value, gtmpl_value_to_serde_yaml_value,
    serde_json_value_to_gtmpl_value, serde_yaml_value_to_gtmpl_value,
};

pub fn dict(args: &[Value]) -> Result<Value, FuncError> {
    let mut dict = HashMap::new();
    let mut args = args.iter();
    while let Some(key) = args.next() {
        let value = args
            .next()
            .ok_or(FuncError::Generic("No value found".to_string()))?;
        dict.insert(key.to_string(), value.clone());
    }
    Ok(Value::from(dict))
}

pub fn list(args: &[Value]) -> Result<Value, FuncError> {
    Ok(Value::Array(args.to_vec()))
}

fn decoded(args: &[Value], yaml: bool) -> Result<Result<Value, String>, FuncError> {
    let text = args
        .first()
        .ok_or_else(|| {
            FuncError::ExactlyXArgs("This function requires exactly 1 argument.".to_owned(), 1)
        })?
        .to_string();
    Ok(if yaml {
        serde_yaml_neo::from_str(&text)
            .map(serde_yaml_value_to_gtmpl_value)
            .map_err(|e| e.to_string())
    } else {
        serde_json::from_str(&text)
            .map(serde_json_value_to_gtmpl_value)
            .map_err(|e| e.to_string())
    })
}

// Helm's decoders put a failure in the result, so charts can test `.Error` without aborting the render.
fn into_map(decoded: Result<Value, String>, null: Value) -> Value {
    match decoded {
        Ok(v @ (Value::Map(_) | Value::Object(_))) => v,
        Ok(Value::Nil) => null,
        Ok(_) => into_map(
            Err("cannot unmarshal a non-mapping into a map".to_owned()),
            null,
        ),
        Err(e) => Value::Map(HashMap::from([("Error".to_owned(), Value::String(e))])),
    }
}

fn into_array(decoded: Result<Value, String>, null: Value) -> Value {
    match decoded {
        Ok(v @ Value::Array(_)) => v,
        Ok(Value::Nil) => null,
        Ok(_) => into_array(
            Err("cannot unmarshal a non-sequence into an array".to_owned()),
            null,
        ),
        Err(e) => Value::Array(vec![Value::String(e)]),
    }
}

pub fn from_yaml(args: &[Value]) -> Result<Value, FuncError> {
    Ok(into_map(decoded(args, true)?, Value::Map(HashMap::new())))
}

pub fn from_yaml_array(args: &[Value]) -> Result<Value, FuncError> {
    Ok(into_array(decoded(args, true)?, Value::Array(Vec::new())))
}

pub fn from_json_array(args: &[Value]) -> Result<Value, FuncError> {
    Ok(into_array(decoded(args, false)?, Value::Nil))
}

fn yaml(args: &[Value], indent: usize) -> Result<Value, FuncError> {
    let value = &args.first().ok_or(FuncError::ExactlyXArgs(
        "This function requires exactly 1 argument.".to_string(),
        1,
    ))?;
    let value = gtmpl_value_to_serde_yaml_value(value)
        .map_err(|e| FuncError::Generic(format!("Error converting to yaml: {}", e)))?;
    let yaml = if indent == 0 {
        serde_yaml_neo::to_string(&value)
    } else {
        serde_yaml_neo::to_string_with_indent(&value, indent)
    }
    .map_err(|e| FuncError::Generic(e.to_string()))?;
    Ok(Value::String(
        yaml.strip_suffix('\n').unwrap_or(&yaml).to_owned(),
    ))
}

pub fn to_yaml(args: &[Value]) -> Result<Value, FuncError> {
    yaml(args, 0)
}

// libyaml writes a sequence under a mapping key at the key's column; Go's yaml.v3 indents it one level.
pub fn to_yaml_pretty(args: &[Value]) -> Result<Value, FuncError> {
    let text = yaml(args, 2)?.to_string();
    let lines: Vec<&str> = text.lines().collect();
    let mut blocks: Vec<usize> = Vec::new();
    let mut out = Vec::with_capacity(lines.len());
    for (i, line) in lines.iter().enumerate() {
        let body = line.trim_start_matches(' ');
        let col = line.len() - body.len();
        while blocks
            .last()
            .is_some_and(|&k| col < k || col == k && !body.starts_with("- "))
        {
            blocks.pop();
        }
        out.push(format!("{}{line}", "  ".repeat(blocks.len())));
        let key = body.trim_start_matches("- ");
        let key_col = line.len() - key.len();
        let next = lines.get(i + 1).copied().unwrap_or_default();
        if key.ends_with(':')
            && next.len() - next.trim_start_matches(' ').len() == key_col
            && next.trim_start().starts_with("- ")
        {
            blocks.push(key_col);
        }
    }
    Ok(Value::String(out.join("\n")))
}

pub fn from_json(args: &[Value]) -> Result<Value, FuncError> {
    Ok(into_map(decoded(args, false)?, Value::Nil))
}

pub fn must_from_json(args: &[Value]) -> Result<Value, FuncError> {
    decoded(args, false)?.map_err(FuncError::Generic)
}

fn json(args: &[Value], pretty: bool, escape_html: bool) -> Result<Value, FuncError> {
    let value = args.first().ok_or(FuncError::ExactlyXArgs(
        "This function requires exactly 1 argument.".to_string(),
        1,
    ))?;
    let value = gtmpl_value_to_serde_json_value(value)
        .map_err(|e| FuncError::Generic(format!("Error converting to json: {}", e)))?;
    let json = if pretty {
        serde_json::to_string_pretty(&value)
    } else {
        serde_json::to_string(&value)
    }
    .map_err(|e| FuncError::Generic(e.to_string()))?;
    // Go's encoder escapes these inside strings, the only place JSON output can hold them.
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        match c {
            '<' | '>' | '&' if escape_html => out.push_str(&format!("\\u{:04x}", c as u32)),
            '\u{2028}' | '\u{2029}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    Ok(Value::String(out))
}

pub fn to_json(args: &[Value]) -> Result<Value, FuncError> {
    json(args, false, true)
}

pub fn to_pretty_json(args: &[Value]) -> Result<Value, FuncError> {
    json(args, true, true)
}

pub fn to_raw_json(args: &[Value]) -> Result<Value, FuncError> {
    json(args, false, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn test_dict() {
        let result = dict(&[
            Value::String("key1".to_string()),
            Value::String("value1".to_string()),
            Value::String("key2".to_string()),
            Value::Number(42.into()),
        ])
        .unwrap();

        if let Value::Map(m) = result {
            assert_eq!(m.len(), 2);
            assert_eq!(m.get("key1").unwrap().to_string(), "value1");
            assert_eq!(m.get("key2").unwrap().to_string(), "42");
        } else {
            panic!("Expected map");
        }
    }

    #[test]
    fn test_list() {
        let result = list(&[
            Value::Number(1.into()),
            Value::Number(2.into()),
            Value::Number(3.into()),
        ])
        .unwrap();

        if let Value::Array(arr) = result {
            assert_eq!(arr.len(), 3);
            assert_eq!(arr[0].to_string(), "1");
        } else {
            panic!("Expected array");
        }
    }

    #[test]
    fn test_to_json_from_json() {
        let mut map = HashMap::new();
        map.insert("foo".to_string(), Value::String("bar".to_string()));
        let dict = Value::Map(map);

        let json_str = to_json(&[dict]).unwrap();
        let parsed = from_json(&[json_str]).unwrap();

        if let Value::Map(obj) = parsed {
            assert_eq!(obj.get("foo").unwrap().to_string(), "bar");
        } else {
            panic!("Expected map");
        }
    }

    #[test]
    fn test_to_yaml_from_yaml() {
        let mut map = HashMap::new();
        map.insert("foo".to_string(), Value::String("bar".to_string()));
        let dict = Value::Map(map);

        let yaml_str = to_yaml(&[dict]).unwrap();
        let parsed = from_yaml(&[yaml_str]).unwrap();

        if let Value::Map(obj) = parsed {
            assert_eq!(obj.get("foo").unwrap().to_string(), "bar");
        } else {
            panic!("Expected map");
        }
    }

    /// `toYaml` read numbers through `as_f64`, which answers only for the float
    /// variant, so it failed outright on any integer -- `{{ toYaml .ports }}` over a
    /// list of port numbers, which is most of what a chart passes it. Expectations
    /// from `gopkg.in/yaml.v3`, which is what Helm marshals with.
    #[test]
    fn to_yaml_sorts_map_keys() {
        let map: HashMap<String, Value> = ('a'..='p')
            .map(|c| (c.to_string(), Value::from(1u64)))
            .collect();
        let expected: Vec<String> = ('a'..='p').map(|c| format!("{c}: 1")).collect();
        assert_eq!(
            to_yaml(&[Value::Map(map)]).unwrap().to_string(),
            expected.join("\n")
        );
    }

    #[test]
    fn to_yaml_writes_integers() {
        for (value, expected) in [
            (Value::from(vec![1u64, 2, 3]), "- 1\n- 2\n- 3"),
            (Value::from(7u64), "7"),
            (Value::from(-5i64), "-5"),
            (Value::from(u64::MAX), "18446744073709551615"),
            (Value::from(1.5f64), "1.5"),
            (Value::from("s"), "s"),
        ] {
            assert_eq!(
                to_yaml(std::slice::from_ref(&value)).unwrap().to_string(),
                expected,
                "toYaml of {:?}",
                value
            );
        }
    }

    /// `serde_yaml` read a leading-zero integer as a string; `serde_yaml_neo` reads it
    /// as octal, which is what Go's YAML readers and Helm do -- so a file mode comes
    /// through as the number it means. Expectations from `gopkg.in/yaml.v3`.
    #[test]
    fn from_yaml_reads_a_leading_zero_integer_as_octal() {
        for (document, expected) in [
            ("mode: 0644", "420"),
            ("mode: 00123", "83"),
            ("mode: 0o644", "420"),
            ("mode: 0x1f", "31"),
            ("mode: 123", "123"),
        ] {
            let parsed = from_yaml(&[Value::from(document)]).unwrap();
            let mode = match parsed {
                Value::Map(ref fields) => fields.get("mode").cloned().unwrap(),
                ref other => panic!("expected an object, got {:?}", other),
            };
            assert_eq!(mode.to_string(), expected, "fromYaml of {:?}", document);
        }
    }

    #[test]
    fn to_json_writes_integers_as_integers() {
        for (value, expected) in [
            (Value::from(vec![1u64, 2, 3]), "[1,2,3]"),
            (Value::from(7u64), "7"),
            (Value::from(-5i64), "-5"),
            (Value::from(1.5f64), "1.5"),
        ] {
            assert_eq!(
                to_json(std::slice::from_ref(&value)).unwrap().to_string(),
                expected,
                "toJson of {:?}",
                value
            );
        }
    }

    /// JSON has no infinity, so there is nothing to write rather than something wrong.
    #[test]
    fn to_json_refuses_an_infinity() {
        assert!(to_json(&[Value::from(f64::INFINITY)]).is_err());
    }
}
