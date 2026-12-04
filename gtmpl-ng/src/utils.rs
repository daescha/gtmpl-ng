use gtmpl_value_ng::Value;
use std::char;

pub fn unquote_char(s: &str, quote: char) -> Option<char> {
    if s.len() < 2 || !s.starts_with(quote) || !s.ends_with(quote) {
        return None;
    }
    let raw = &s[1..s.len() - 1];
    match unqote(raw)? {
        (c, l) if l == raw.len() => match String::from_utf8(c) {
            Ok(c) if c.chars().count() == 1 => c.chars().next(),
            Err(e) if e.as_bytes().len() == 1 => Some(char::from(e.as_bytes()[0])),
            _ => None,
        },
        _ => None,
    }
}

pub fn unquote_str(s: &str) -> Option<String> {
    if s.len() < 2 {
        return None;
    }
    let quote = &s[0..1];
    if !s.ends_with(quote) {
        return None;
    }
    let raw = &s[1..s.len() - 1];
    if quote == "`" {
        return Some(raw.replace('\r', ""));
    }
    let mut r = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        let (bytes, len) = unqote(&raw[i..])?;
        r.extend(bytes);
        i += len;
    }
    String::from_utf8(r).ok()
}

// One character or escape, as bytes because a `\x` or octal escape is a single byte of a UTF-8 sequence.
fn unqote(raw: &str) -> Option<(Vec<u8>, usize)> {
    let Some(rest) = raw.strip_prefix('\\') else {
        let c = raw.chars().next()?;
        return Some((c.to_string().into_bytes(), c.len_utf8()));
    };
    let hex = |n: usize| {
        let digits = rest
            .get(1..=n)
            .filter(|d| d.bytes().all(|b| b.is_ascii_hexdigit()))?;
        u32::from_str_radix(digits, 16).ok()
    };
    let simple = |b: u8| Some((vec![b], 2));
    match rest.as_bytes().first()? {
        b'x' => Some((vec![hex(2)? as u8], 4)),
        b'u' => char::from_u32(hex(4)?).map(|c| (c.to_string().into_bytes(), 6)),
        b'U' => char::from_u32(hex(8)?).map(|c| (c.to_string().into_bytes(), 10)),
        b'0'..=b'7' => {
            let digits = rest
                .get(..3)
                .filter(|d| d.bytes().all(|b| (b'0'..=b'7').contains(&b)))?;
            let n = u32::from_str_radix(digits, 8).ok().filter(|n| *n <= 255)?;
            Some((vec![n as u8], 4))
        }
        b'a' => simple(7),
        b'b' => simple(8),
        b'f' => simple(12),
        b'n' => simple(b'\n'),
        b'r' => simple(b'\r'),
        b't' => simple(b'\t'),
        b'v' => simple(11),
        c @ (b'\\' | b'\'' | b'"') => simple(*c),
        _ => None,
    }
}

/// Whether `val` is *absent*: a lookup that found nothing, which Go represents as an
/// invalid value and renders as `<no value>`.
///
/// Absent is not the same as nil, and the difference is load-bearing. A field access
/// on an absent receiver yields another absent value, however deep the chain, while a
/// field access on nil is an error -- Go draws the same line between an invalid
/// `reflect.Value` and a nil interface. Anything deciding emptiness or truthiness,
/// on the other hand, treats the two alike; use [`is_absent_or_nil`] there.
pub fn is_absent(val: &Value) -> bool {
    matches!(val, Value::NoValue)
}

/// Whether `val` carries no data, either because a lookup found nothing or because it
/// is explicitly nil. This is the right test for emptiness and truthiness; see
/// [`is_absent`] for the cases that have to tell the two apart.
pub fn is_absent_or_nil(val: &Value) -> bool {
    matches!(val, Value::NoValue | Value::Nil)
}

pub fn is_true(val: &Value) -> bool {
    match *val {
        Value::Bool(ref b) => *b,
        Value::String(ref s) => !s.is_empty(),
        Value::Array(ref a) => !a.is_empty(),
        Value::Object(ref o) => !o.is_empty(),
        Value::Map(ref m) => !m.is_empty(),
        Value::Function(_) | Value::Time(_) => true,
        Value::NoValue | Value::Nil => false,
        Value::Number(ref n) => n.as_u64().map(|u| u != 0).unwrap_or_else(|| true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_unquote_char() {
        let s = "'→'";
        let c = unquote_char(s, '\'');
        assert_eq!(c, Some('→'));
        let s = "'→←'";
        let c = unquote_char(s, '\'');
        assert_eq!(c, None);
        let s = r"'\xf0\x9f\x92\xa9'";
        let c = unquote_char(s, '\'');
        assert_eq!(c, None);
        let s = r"'\xf0\x9f\x92\xa'";
        let c = unquote_char(s, '\'');
        assert_eq!(c, None);
        let s = r"'\xf0\x9f\x92\xa99'";
        let c = unquote_char(s, '\'');
        assert_eq!(c, None);
        let s = r"'\u263a'";
        let c = unquote_char(s, '\'');
        assert_eq!(c, Some('☺'));
        let s = r"'\uD83D\uDCA9'";
        let c = unquote_char(s, '\'');
        assert_eq!(c, None);
        let s = r"'\uD83\uDCA9'";
        let c = unquote_char(s, '\'');
        assert_eq!(c, None);
        let s = r"'\uD83D\uDCA9B'";
        let c = unquote_char(s, '\'');
        assert_eq!(c, None);
        let s = r"'\U0001F4A9'";
        let c = unquote_char(s, '\'');
        assert_eq!(c, Some('💩'));
        let s = r"'\U0001F4A'";
        let c = unquote_char(s, '\'');
        assert_eq!(c, None);
        let s = r"'\U0001F4A99'";
        let c = unquote_char(s, '\'');
        assert_eq!(c, None);
    }

    #[test]
    fn test_unquote_str() {
        let s = r#""Fran & Freddie's Diner""#;
        let u = unquote_str(s);
        assert_eq!(u, Some("Fran & Freddie's Diner".to_owned()));
        let s = r#""Fran & Freddie's Diner\t\u263a""#;
        let u = unquote_str(s);
        assert_eq!(u, Some("Fran & Freddie's Diner\t☺".to_owned()));
        let s = r#""a\x0ab\101\xe2\x86\x92\U0001F4A9\v""#;
        assert_eq!(unquote_str(s), Some("a\nbA→💩\u{b}".to_owned()));
        assert_eq!(unquote_str(r#""\xff""#), None);
        assert_eq!(unquote_str(r"`a\n`"), Some(r"a\n".to_owned()));
    }

    #[test]
    fn test_is_true() {
        let t = Value::from(1i8);
        assert!(is_true(&t));
        let t = Value::from(0u32);
        assert!(!is_true(&t));
    }
}
