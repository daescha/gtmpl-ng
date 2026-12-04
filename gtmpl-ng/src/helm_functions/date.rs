//! Sprig v3.3.0's date functions, over [`Time`] and Go's `time.Duration` text.

use gtmpl_value_ng::{FuncError, Time, Value};

use super::string::arg;

const SECOND: i64 = 1_000_000_000;

fn text<'a>(
    args: &'a [Value],
    i: usize,
    function: &str,
    count: usize,
) -> Result<&'a str, FuncError> {
    match arg(args, i, function, count)? {
        Value::String(s) => Ok(s),
        _ => Err(FuncError::UnableToConvertFromValue),
    }
}

fn time<'a>(args: &'a [Value], i: usize, function: &str) -> Result<&'a Time, FuncError> {
    match arg(args, i, function, 2)? {
        Value::Time(t) => Ok(t),
        _ => Err(FuncError::UnableToConvertFromValue),
    }
}

fn int(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Number(n)) if n.as_f64().is_none() => n.as_i64(),
        _ => None,
    }
}

fn instant(v: Option<&Value>) -> Time {
    match (v, int(v)) {
        (Some(Value::Time(t)), _) => t.clone(),
        (_, Some(secs)) => Time::from_unix(secs, 0),
        _ => Time::now(),
    }
}

fn since(t: &Time) -> i64 {
    let d = Time::now().unix_nano() - t.unix_nano();
    d.clamp(i64::MIN.into(), i64::MAX.into()) as i64
}

/// Writes a duration in nanoseconds as Go's `Duration.String` does, such as `1h2m0.5s` or `1.5µs`.
pub fn format_duration(d: i64) -> String {
    let mut u = d.unsigned_abs();
    let frac = |u: &mut u64, prec: u32| {
        let p = 10u64.pow(prec);
        let f = format!("{:0w$}", *u % p, w = prec as usize);
        *u /= p;
        let f = f.trim_end_matches('0');
        if f.is_empty() {
            String::new()
        } else {
            format!(".{f}")
        }
    };
    let body = if u == 0 {
        return "0s".to_owned();
    } else if u < SECOND as u64 {
        let (prec, unit) = match u {
            0..1_000 => (0, "ns"),
            1_000..1_000_000 => (3, "µs"),
            _ => (6, "ms"),
        };
        let f = frac(&mut u, prec);
        format!("{u}{f}{unit}")
    } else {
        let f = frac(&mut u, 9);
        let (s, m, h) = (u % 60, u / 60 % 60, u / 3600);
        match (h, m) {
            (0, 0) => format!("{s}{f}s"),
            (0, _) => format!("{m}m{s}{f}s"),
            _ => format!("{h}h{m}m{s}{f}s"),
        }
    };
    if d < 0 {
        format!("-{body}")
    } else {
        body
    }
}

/// Parses Go's duration text such as `-1h30m` or `1.5s` into nanoseconds, as `time.ParseDuration` does.
pub fn parse_duration(s: &str) -> Result<i64, String> {
    let invalid = || format!("time: invalid duration {s:?}");
    let (neg, mut rest) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    if rest == "0" {
        return Ok(0);
    }
    if rest.is_empty() {
        return Err(invalid());
    }
    let mut total: u128 = 0;
    while !rest.is_empty() {
        let int_len = rest.bytes().take_while(u8::is_ascii_digit).count();
        let (whole, after) = rest.split_at(int_len);
        let (fraction, after) = match after.strip_prefix('.') {
            Some(a) => a.split_at(a.bytes().take_while(u8::is_ascii_digit).count()),
            None => ("", after),
        };
        if whole.is_empty() && fraction.is_empty() {
            return Err(invalid());
        }
        let unit_len = after
            .find(|c: char| c == '.' || c.is_ascii_digit())
            .unwrap_or(after.len());
        let (unit, after) = after.split_at(unit_len);
        let scale: u128 = match unit {
            "" => return Err(format!("time: missing unit in duration {s:?}")),
            "ns" => 1,
            "us" | "µs" | "μs" => 1_000,
            "ms" => 1_000_000,
            "s" => SECOND as u128,
            "m" => 60 * SECOND as u128,
            "h" => 3600 * SECOND as u128,
            _ => return Err(format!("time: unknown unit {unit:?} in duration {s:?}")),
        };
        let w: u128 = if whole.is_empty() {
            0
        } else {
            whole.parse().map_err(|_| invalid())?
        };
        let digits = &fraction[..fraction.len().min(30)];
        let f = if digits.is_empty() {
            0
        } else {
            digits.parse::<u128>().unwrap() * scale / 10u128.pow(digits.len() as u32)
        };
        total = w
            .checked_mul(scale)
            .and_then(|v| v.checked_add(f))
            .and_then(|v| v.checked_add(total))
            .filter(|v| *v <= 1 << 63)
            .ok_or_else(invalid)?;
        rest = after;
    }
    if !neg && total == 1 << 63 {
        return Err(invalid());
    }
    Ok(if neg {
        (total as i128).wrapping_neg() as i64
    } else {
        total as i64
    })
}

pub fn now(_args: &[Value]) -> Result<Value, FuncError> {
    Ok(Value::Time(Time::now()))
}

fn in_zone(t: Time, layout: &str, zone: &str) -> Value {
    let t = t.in_zone(zone).or_else(|| t.in_zone("UTC")).unwrap();
    Value::String(t.format(layout))
}

pub fn date_in_zone(args: &[Value]) -> Result<Value, FuncError> {
    let layout = text(args, 0, "dateInZone", 3)?;
    let zone = text(args, 2, "dateInZone", 3)?;
    Ok(in_zone(instant(args.get(1)), layout, zone))
}

pub fn date(args: &[Value]) -> Result<Value, FuncError> {
    let layout = text(args, 0, "date", 2)?;
    arg(args, 1, "date", 2)?;
    Ok(in_zone(instant(args.get(1)), layout, "Local"))
}

pub fn html_date(args: &[Value]) -> Result<Value, FuncError> {
    arg(args, 0, "htmlDate", 1)?;
    Ok(in_zone(instant(args.first()), "2006-01-02", "Local"))
}

pub fn html_date_in_zone(args: &[Value]) -> Result<Value, FuncError> {
    let zone = text(args, 1, "htmlDateInZone", 2)?;
    Ok(in_zone(instant(args.first()), "2006-01-02", zone))
}

/// Adds a duration such as `-1.5h` to a time; it returns the time unchanged when the duration is invalid.
pub fn date_modify(args: &[Value]) -> Result<Value, FuncError> {
    let d = text(args, 0, "dateModify", 2)?;
    let t = time(args, 1, "dateModify")?;
    Ok(Value::Time(
        parse_duration(d).map_or_else(|_| t.clone(), |d| t.add(d)),
    ))
}

pub fn must_date_modify(args: &[Value]) -> Result<Value, FuncError> {
    let d = parse_duration(text(args, 0, "mustDateModify", 2)?).map_err(FuncError::Generic)?;
    Ok(Value::Time(time(args, 1, "mustDateModify")?.add(d)))
}

pub fn to_date(args: &[Value]) -> Result<Value, FuncError> {
    let (layout, s) = (text(args, 0, "toDate", 2)?, text(args, 1, "toDate", 2)?);
    Ok(Value::Time(
        Time::parse_in_local(layout, s).unwrap_or_else(|_| Time::zero()),
    ))
}

pub fn must_to_date(args: &[Value]) -> Result<Value, FuncError> {
    let (layout, s) = (
        text(args, 0, "mustToDate", 2)?,
        text(args, 1, "mustToDate", 2)?,
    );
    Time::parse_in_local(layout, s)
        .map(Value::Time)
        .map_err(FuncError::Generic)
}

pub fn unix_epoch(args: &[Value]) -> Result<Value, FuncError> {
    match arg(args, 0, "unixEpoch", 1)? {
        Value::Time(t) => Ok(Value::String(t.unix().to_string())),
        _ => Err(FuncError::UnableToConvertFromValue),
    }
}

pub fn ago(args: &[Value]) -> Result<Value, FuncError> {
    arg(args, 0, "ago", 1)?;
    let d = since(&instant(args.first()));
    let r = d % SECOND;
    let rounded = if r.abs() * 2 >= SECOND {
        d - r + r.signum() * SECOND
    } else {
        d - r
    };
    Ok(Value::String(format_duration(rounded)))
}

pub fn duration(args: &[Value]) -> Result<Value, FuncError> {
    let v = arg(args, 0, "duration", 1)?;
    let secs = match v {
        Value::String(s) => s.parse().unwrap_or(0),
        v => int(Some(v)).unwrap_or(0),
    };
    Ok(Value::String(format_duration(secs.wrapping_mul(SECOND))))
}

/// A duration, nanosecond count or time since, rounded down to its largest unit, such as `2y` or `3mo`.
pub fn duration_round(args: &[Value]) -> Result<Value, FuncError> {
    let v = arg(args, 0, "durationRound", 1)?;
    let d = match v {
        Value::String(s) => parse_duration(s).unwrap_or(0),
        Value::Time(t) => since(t),
        v => int(Some(v)).unwrap_or(0),
    };
    let u = d.unsigned_abs();
    let hour = 3600 * SECOND as u64;
    let units = [
        (hour * 24 * 365, "y"),
        (hour * 24 * 30, "mo"),
        (hour * 24, "d"),
        (hour, "h"),
        (60 * SECOND as u64, "m"),
        (SECOND as u64, "s"),
    ];
    Ok(Value::String(
        units
            .iter()
            .find(|(n, _)| u > *n)
            .map_or("0s".to_owned(), |(n, unit)| format!("{}{unit}", u / n)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_print_like_go() {
        for (d, s) in [
            (0, "0s"),
            (1, "1ns"),
            (1_100, "1.1µs"),
            (2_200_000, "2.2ms"),
            (SECOND + SECOND / 2, "1.5s"),
            (-(3600 + 120) * SECOND, "-1h2m0s"),
            (i64::MIN, "-2562047h47m16.854775808s"),
        ] {
            assert_eq!(format_duration(d), s);
        }
    }

    #[test]
    fn durations_parse_like_go() {
        for (s, d) in [
            ("0", Ok(0)),
            ("1h30m", Ok(5400 * SECOND)),
            ("-1.5h", Ok(-5400 * SECOND)),
            ("+.5s", Ok(SECOND / 2)),
            ("1µs", Ok(1_000)),
            ("1", Err("time: missing unit in duration \"1\"".to_owned())),
            (
                "1d",
                Err("time: unknown unit \"d\" in duration \"1d\"".to_owned()),
            ),
            ("-9223372036854775808ns", Ok(i64::MIN)),
            (
                "9223372036854775808ns",
                Err("time: invalid duration \"9223372036854775808ns\"".to_owned()),
            ),
            ("", Err("time: invalid duration \"\"".to_owned())),
        ] {
            assert_eq!(parse_duration(s), d, "{s}");
        }
    }

    #[test]
    fn now_is_recent() {
        let ago = ago(&[now(&[]).unwrap()]).unwrap();
        assert_eq!(ago, Value::from("0s"));
    }
}
