//! Go's `time.Time` for templates: an instant with its zone, formatted and parsed with Go reference layouts.

use std::fmt;

use crate::{FuncError, Function, Value};

use jiff::civil::DateTime;
use jiff::tz::{Offset, TimeZone};
use jiff::Timestamp;

pub const DEFAULT_LAYOUT: &str = "2006-01-02 15:04:05.999999999 -0700 MST";
pub const RFC3339_NANO: &str = "2006-01-02T15:04:05.999999999Z07:00";

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// An instant in a zone, like Go's `time.Time`; `name` is set for a fixed zone, empty when it is unnamed.
#[derive(Clone, Debug, PartialEq)]
pub struct Time {
    ts: Timestamp,
    tz: TimeZone,
    name: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Std {
    LongMonth,
    Month,
    NumMonth,
    ZeroMonth,
    LongWeekDay,
    WeekDay,
    Day,
    UnderDay,
    ZeroDay,
    UnderYearDay,
    ZeroYearDay,
    Hour,
    Hour12,
    ZeroHour12,
    Minute,
    ZeroMinute,
    Second,
    ZeroSecond,
    LongYear,
    Year,
    PM,
    Pm,
    Tz,
    Iso(Zone),
    Num(Zone),
    Frac { nine: bool, digits: usize, sep: u8 },
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Zone {
    Seconds,
    ColonSeconds,
    Plain,
    Colon,
    Short,
}

const ZONES: [(&str, Zone); 5] = [
    ("070000", Zone::Seconds),
    ("07:00:00", Zone::ColonSeconds),
    ("0700", Zone::Plain),
    ("07:00", Zone::Colon),
    ("07", Zone::Short),
];

fn lower_at(s: &[u8], i: usize) -> bool {
    s.get(i).is_some_and(u8::is_ascii_lowercase)
}

fn digit_at(s: &[u8], i: usize) -> bool {
    s.get(i).is_some_and(u8::is_ascii_digit)
}

/// Splits a layout at its first element, as Go's `nextStdChunk` does: prefix, element and the rest.
fn next_std(layout: &str) -> (&str, Option<Std>, &str) {
    let l = layout.as_bytes();
    let at = |i: usize, s: &str| layout[i..].starts_with(s);
    for i in 0..l.len() {
        let (std, len) = match l[i] {
            b'J' if at(i, "January") => (Std::LongMonth, 7),
            b'J' if at(i, "Jan") && !lower_at(l, i + 3) => (Std::Month, 3),
            b'M' if at(i, "Monday") => (Std::LongWeekDay, 6),
            b'M' if at(i, "Mon") && !lower_at(l, i + 3) => (Std::WeekDay, 3),
            b'M' if at(i, "MST") => (Std::Tz, 3),
            b'0' if (b'1'..=b'6').contains(l.get(i + 1).unwrap_or(&0)) => {
                let s = [
                    Std::ZeroMonth,
                    Std::ZeroDay,
                    Std::ZeroHour12,
                    Std::ZeroMinute,
                    Std::ZeroSecond,
                    Std::Year,
                ];
                (s[(l[i + 1] - b'1') as usize], 2)
            }
            b'0' if at(i, "002") => (Std::ZeroYearDay, 3),
            b'1' if at(i, "15") => (Std::Hour, 2),
            b'1' => (Std::NumMonth, 1),
            b'2' if at(i, "2006") => (Std::LongYear, 4),
            b'2' => (Std::Day, 1),
            b'_' if at(i, "_2006") => {
                return (&layout[..i + 1], Some(Std::LongYear), &layout[i + 5..])
            }
            b'_' if at(i, "_2") => (Std::UnderDay, 2),
            b'_' if at(i, "__2") => (Std::UnderYearDay, 3),
            b'3' => (Std::Hour12, 1),
            b'4' => (Std::Minute, 1),
            b'5' => (Std::Second, 1),
            b'P' if at(i, "PM") => (Std::PM, 2),
            b'p' if at(i, "pm") => (Std::Pm, 2),
            c @ (b'-' | b'Z') => match ZONES.iter().find(|(z, _)| at(i + 1, z)) {
                Some(&(z, zone)) if c == b'-' => (Std::Num(zone), z.len() + 1),
                Some(&(z, zone)) => (Std::Iso(zone), z.len() + 1),
                None => continue,
            },
            c @ (b'.' | b',') if matches!(l.get(i + 1), Some(b'0' | b'9')) => {
                let ch = l[i + 1];
                let j = (i + 1..l.len()).find(|&j| l[j] != ch).unwrap_or(l.len());
                if digit_at(l, j) {
                    continue;
                }
                let std = Std::Frac {
                    nine: ch == b'9',
                    digits: j - i - 1,
                    sep: c,
                };
                (std, j - i)
            }
            _ => continue,
        };
        return (&layout[..i], Some(std), &layout[i + len..]);
    }
    (layout, None, "")
}

fn pad(out: &mut String, n: i64, width: usize) {
    if n < 0 {
        out.push('-');
    }
    out.push_str(&format!("{:0width$}", n.unsigned_abs()));
}

fn system() -> TimeZone {
    TimeZone::try_system().unwrap_or(TimeZone::UTC)
}

impl Time {
    fn local(ts: Timestamp) -> Time {
        Time {
            ts,
            tz: system(),
            name: None,
        }
    }

    pub fn now() -> Time {
        Time::local(Timestamp::now())
    }

    pub fn zero() -> Time {
        Time::from_unix(-62_135_596_800, 0).in_zone("UTC").unwrap()
    }

    pub fn from_unix(secs: i64, nanos: i64) -> Time {
        let ns = i128::from(secs) * 1_000_000_000 + i128::from(nanos);
        let ts = Timestamp::from_nanosecond(ns).unwrap_or(if ns < 0 {
            Timestamp::MIN
        } else {
            Timestamp::MAX
        });
        Time::local(ts)
    }

    pub fn unix(&self) -> i64 {
        self.ts.as_second()
    }

    pub fn unix_nano(&self) -> i128 {
        self.ts.as_nanosecond()
    }

    pub fn add(&self, nanos: i64) -> Time {
        let ns = self.ts.as_nanosecond() + i128::from(nanos);
        Time {
            ts: Timestamp::from_nanosecond(ns).unwrap_or(self.ts),
            ..self.clone()
        }
    }

    /// The same instant in a zone, as Go's `LoadLocation` names it: `""` and `UTC` are UTC, `Local` the system zone.
    pub fn in_zone(&self, zone: &str) -> Option<Time> {
        let tz = match zone {
            "" | "UTC" => TimeZone::UTC,
            "Local" => system(),
            name => TimeZone::get(name).ok()?,
        };
        Some(Time {
            ts: self.ts,
            tz,
            name: None,
        })
    }

    fn offset(&self) -> (i32, String) {
        let info = self.tz.to_offset_info(self.ts);
        let name = self
            .name
            .clone()
            .unwrap_or_else(|| info.abbreviation().to_owned());
        (info.offset().seconds(), name)
    }

    pub fn format(&self, layout: &str) -> String {
        let dt = self.tz.to_datetime(self.ts);
        let (offset, name) = self.offset();
        let (year, month, day) = (i64::from(dt.year()), dt.month() as usize, dt.day());
        let (hour, minute, second) = (i64::from(dt.hour()), dt.minute(), dt.second());
        let mut out = String::new();
        let mut rest = layout;
        while !rest.is_empty() {
            let (prefix, std, suffix) = next_std(rest);
            out.push_str(prefix);
            rest = suffix;
            let Some(std) = std else { break };
            match std {
                Std::Year => pad(&mut out, year % 100, 2),
                Std::LongYear => pad(&mut out, year, 4),
                Std::Month => out.push_str(&MONTHS[month - 1][..3]),
                Std::LongMonth => out.push_str(MONTHS[month - 1]),
                Std::NumMonth => pad(&mut out, month as i64, 0),
                Std::ZeroMonth => pad(&mut out, month as i64, 2),
                Std::WeekDay => {
                    out.push_str(&DAYS[dt.weekday().to_sunday_zero_offset() as usize][..3])
                }
                Std::LongWeekDay => {
                    out.push_str(DAYS[dt.weekday().to_sunday_zero_offset() as usize])
                }
                Std::Day => pad(&mut out, day.into(), 0),
                Std::UnderDay => out.push_str(&format!("{day:>2}")),
                Std::ZeroDay => pad(&mut out, day.into(), 2),
                Std::UnderYearDay => out.push_str(&format!("{:>3}", dt.day_of_year())),
                Std::ZeroYearDay => pad(&mut out, dt.day_of_year().into(), 3),
                Std::Hour => pad(&mut out, hour, 2),
                Std::Hour12 | Std::ZeroHour12 => {
                    let h = if hour % 12 == 0 { 12 } else { hour % 12 };
                    pad(&mut out, h, if std == Std::Hour12 { 0 } else { 2 })
                }
                Std::Minute => pad(&mut out, minute.into(), 0),
                Std::ZeroMinute => pad(&mut out, minute.into(), 2),
                Std::Second => pad(&mut out, second.into(), 0),
                Std::ZeroSecond => pad(&mut out, second.into(), 2),
                Std::PM => out.push_str(if hour >= 12 { "PM" } else { "AM" }),
                Std::Pm => out.push_str(if hour >= 12 { "pm" } else { "am" }),
                Std::Iso(_) if offset == 0 => out.push('Z'),
                Std::Iso(z) | Std::Num(z) => {
                    out.push(if offset < 0 { '-' } else { '+' });
                    let a = i64::from(offset.abs());
                    pad(&mut out, a / 3600, 2);
                    let colon = matches!(z, Zone::Colon | Zone::ColonSeconds);
                    if z != Zone::Short {
                        out.push_str(if colon { ":" } else { "" });
                        pad(&mut out, a / 60 % 60, 2);
                    }
                    if matches!(z, Zone::Seconds | Zone::ColonSeconds) {
                        out.push_str(if colon { ":" } else { "" });
                        pad(&mut out, a % 60, 2);
                    }
                }
                Std::Tz if !name.is_empty() => out.push_str(&name),
                Std::Tz => {
                    out.push(if offset < 0 { '-' } else { '+' });
                    let a = i64::from(offset.abs()) / 60;
                    pad(&mut out, a / 60, 2);
                    pad(&mut out, a % 60, 2);
                }
                Std::Frac { nine, digits, sep } => {
                    let ns = format!("{:09}", dt.subsec_nanosecond());
                    let mut frac = &ns[..digits.min(9)];
                    if nine {
                        frac = frac.trim_end_matches('0');
                    }
                    if !frac.is_empty() {
                        out.push(sep as char);
                        out.push_str(frac);
                    }
                }
            }
        }
        out
    }

    /// The same instant at its current offset under another zone name, as Go's `time.FixedZone(name, offset)`.
    pub fn with_zone_name(&self, name: &str) -> Time {
        let offset = self.tz.to_offset(self.ts);
        Time {
            ts: self.ts,
            tz: TimeZone::fixed(offset),
            name: Some(name.to_owned()),
        }
    }

    /// Parses like Go's `time.ParseInLocation(layout, value, time.Local)`.
    pub fn parse_in_local(layout: &str, value: &str) -> Result<Time, String> {
        let fail = |elem: &str, rest: &str, msg: &str| {
            if msg.is_empty() {
                format!("parsing time {value:?} as {layout:?}: cannot parse {rest:?} as {elem:?}")
            } else {
                format!("parsing time {value:?}{msg}")
            }
        };
        let (mut year, mut month, mut day, mut yday) = (0i64, -1i64, -1i64, -1i64);
        let (mut hour, mut min, mut sec, mut nsec) = (0i64, 0i64, 0i64, 0i64);
        let (mut pm, mut am, mut utc) = (false, false, false);
        let (mut zone_offset, mut zone_name) = (None::<i32>, None::<String>);
        let mut v = value;
        let mut rest = layout;
        loop {
            let (prefix, std, suffix) = next_std(rest);
            let elem = &rest[prefix.len()..rest.len() - suffix.len()];
            v = skip(v, prefix).ok_or_else(|| fail(prefix, v, ""))?;
            let Some(std) = std else {
                if !v.is_empty() {
                    return Err(fail("", "", &format!(": extra text: {v:?}")));
                }
                break;
            };
            rest = suffix;
            let hold = v;
            let bad = || fail(elem, hold, "");
            let range = |what: &str| fail("", "", &format!(": {what} out of range"));
            match std {
                Std::Year => {
                    let n = fixed(&mut v, 2).ok_or_else(bad)?;
                    year = n + if n >= 69 { 1900 } else { 2000 };
                }
                Std::LongYear => year = fixed(&mut v, 4).ok_or_else(bad)?,
                Std::Month | Std::LongMonth => {
                    let i = MONTHS
                        .iter()
                        .position(|m| {
                            let m = if std == Std::Month { &m[..3] } else { m };
                            v.get(..m.len()).is_some_and(|p| p.eq_ignore_ascii_case(m))
                        })
                        .ok_or_else(bad)?;
                    v = &v[if std == Std::Month {
                        3
                    } else {
                        MONTHS[i].len()
                    }..];
                    month = i as i64 + 1;
                }
                Std::NumMonth | Std::ZeroMonth => {
                    month = getnum(&mut v, std == Std::ZeroMonth).ok_or_else(bad)?;
                    if !(1..=12).contains(&month) {
                        return Err(range("month"));
                    }
                }
                Std::WeekDay | Std::LongWeekDay => {
                    let n = DAYS
                        .iter()
                        .map(|d| if std == Std::WeekDay { &d[..3] } else { d })
                        .find(|d| v.get(..d.len()).is_some_and(|p| p.eq_ignore_ascii_case(d)))
                        .ok_or_else(bad)?
                        .len();
                    v = &v[n..];
                }
                Std::Day | Std::UnderDay | Std::ZeroDay => {
                    if std == Std::UnderDay && v.starts_with(' ') {
                        v = &v[1..];
                    }
                    day = getnum(&mut v, std == Std::ZeroDay).ok_or_else(bad)?;
                }
                Std::UnderYearDay | Std::ZeroYearDay => {
                    if std == Std::UnderYearDay {
                        v = v.trim_start_matches(' ');
                    }
                    yday = getnum3(&mut v, std == Std::ZeroYearDay).ok_or_else(bad)?;
                    if !(1..=366).contains(&yday) {
                        return Err(range("day-of-year"));
                    }
                }
                Std::Hour => {
                    hour = getnum(&mut v, false).ok_or_else(bad)?;
                    if hour > 23 {
                        return Err(range("hour"));
                    }
                }
                Std::Hour12 | Std::ZeroHour12 => {
                    hour = getnum(&mut v, std == Std::ZeroHour12).ok_or_else(bad)?;
                    if hour > 12 {
                        return Err(range("hour"));
                    }
                }
                Std::Minute | Std::ZeroMinute => {
                    min = getnum(&mut v, std == Std::ZeroMinute).ok_or_else(bad)?;
                    if min > 59 {
                        return Err(range("minute"));
                    }
                }
                Std::Second | Std::ZeroSecond => {
                    sec = getnum(&mut v, std == Std::ZeroSecond).ok_or_else(bad)?;
                    if sec > 59 {
                        return Err(range("second"));
                    }
                    let b = v.as_bytes();
                    let frac_next = matches!(next_std(rest).1, Some(Std::Frac { .. }));
                    if matches!(b.first(), Some(b'.' | b',')) && digit_at(b, 1) && !frac_next {
                        let n = 1 + b[1..].iter().take_while(|c| c.is_ascii_digit()).count();
                        nsec = nanos(&v[1..n]);
                        v = &v[n..];
                    }
                }
                Std::PM | Std::Pm => {
                    let (p, a) = if std == Std::PM {
                        ("PM", "AM")
                    } else {
                        ("pm", "am")
                    };
                    match v.get(..2) {
                        Some(s) if s == p => pm = true,
                        Some(s) if s == a => am = true,
                        _ => return Err(bad()),
                    }
                    v = &v[2..];
                }
                Std::Iso(_) if v.starts_with('Z') => {
                    v = &v[1..];
                    utc = true;
                }
                Std::Iso(z) | Std::Num(z) => {
                    let b = v.as_bytes();
                    let colon = matches!(z, Zone::Colon | Zone::ColonSeconds);
                    let width = match z {
                        Zone::Short => 3,
                        Zone::Plain => 5,
                        Zone::Colon => 6,
                        Zone::Seconds => 7,
                        Zone::ColonSeconds => 9,
                    };
                    let ok = b.len() >= width
                        && matches!(b[0], b'+' | b'-')
                        && (!colon || b[3] == b':' && (z != Zone::ColonSeconds || b[6] == b':'));
                    if !ok {
                        return Err(bad());
                    }
                    let digits: String = v[1..width].chars().filter(|c| *c != ':').collect();
                    if !digits.bytes().all(|c| c.is_ascii_digit()) {
                        return Err(bad());
                    }
                    let part = |i: usize| {
                        digits
                            .get(i..i + 2)
                            .map_or(0, |s| s.parse::<i32>().unwrap())
                    };
                    let secs = part(0) * 3600 + part(2) * 60 + part(4);
                    zone_offset = Some(if b[0] == b'-' { -secs } else { secs });
                    v = &v[width..];
                }
                Std::Tz if v.starts_with("UTC") => {
                    v = &v[3..];
                    utc = true;
                }
                Std::Tz => {
                    let n = v.bytes().take_while(u8::is_ascii_uppercase).count();
                    if !(3..=5).contains(&n) {
                        return Err(bad());
                    }
                    zone_name = Some(v[..n].to_owned());
                    v = &v[n..];
                }
                Std::Frac {
                    nine,
                    digits,
                    sep: _,
                } => {
                    let b = v.as_bytes();
                    if !matches!(b.first(), Some(b'.' | b',')) || !digit_at(b, 1) {
                        if nine {
                            continue;
                        }
                        return Err(bad());
                    }
                    let n = if nine {
                        1 + b[1..].iter().take_while(|c| c.is_ascii_digit()).count()
                    } else {
                        digits + 1
                    };
                    if b.len() < n || !b[1..n].iter().all(u8::is_ascii_digit) {
                        return Err(bad());
                    }
                    nsec = nanos(&v[1..n]);
                    v = &v[n..];
                }
            }
        }
        if pm && hour < 12 {
            hour += 12;
        } else if am && hour == 12 {
            hour = 0;
        }
        let leap = |y: i64| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
        if yday >= 0 {
            let dim = |m: i64| match m {
                2 if leap(year) => 29,
                2 => 28,
                4 | 6 | 9 | 11 => 30,
                _ => 31,
            };
            let (mut m, mut d) = (1, yday);
            while m < 12 && d > dim(m) {
                d -= dim(m);
                m += 1;
            }
            if month >= 0 && month != m || day >= 0 && day != d || d > dim(m) {
                return Err(format!(
                    "parsing time {value:?}: day-of-year does not match"
                ));
            }
            (month, day) = (m, d);
        }
        let (month, day) = (month.max(1), day.max(1));
        let civil = DateTime::new(
            year as i16,
            month as i8,
            day as i8,
            hour as i8,
            min as i8,
            sec as i8,
            nsec as i32,
        )
        .map_err(|_| format!("parsing time {value:?}: day out of range"))?;
        let at = |tz: &TimeZone| tz.to_ambiguous_timestamp(civil).compatible().ok();
        let utc_ts =
            at(&TimeZone::UTC).ok_or_else(|| format!("parsing time {value:?}: out of range"))?;
        let local = system();
        if utc {
            return Ok(Time {
                ts: utc_ts,
                tz: TimeZone::UTC,
                name: None,
            });
        }
        if let Some(off) = zone_offset {
            let ts = utc_ts - jiff::SignedDuration::from_secs(off.into());
            if local.to_offset(ts).seconds() == off {
                return Ok(Time {
                    ts,
                    tz: local,
                    name: None,
                });
            }
            let tz = TimeZone::fixed(Offset::from_seconds(off).map_err(|e| e.to_string())?);
            return Ok(Time {
                ts,
                tz,
                name: Some(String::new()),
            });
        }
        if let Some(name) = zone_name {
            let ts = at(&local).unwrap_or(utc_ts);
            if local.to_offset_info(ts).abbreviation() == name {
                return Ok(Time {
                    ts,
                    tz: local,
                    name: None,
                });
            }
            return Ok(Time {
                ts: utc_ts,
                tz: TimeZone::UTC,
                name: Some(name),
            });
        }
        Ok(Time {
            ts: at(&local).unwrap_or(utc_ts),
            tz: local,
            name: None,
        })
    }
}

fn recv(args: &[Value], i: usize) -> Result<&Time, FuncError> {
    match args.get(i) {
        Some(Value::Time(t)) => Ok(t),
        _ => Err(FuncError::UnableToConvertFromValue),
    }
}

fn int(args: &[Value], i: usize) -> Result<i64, FuncError> {
    match args.get(i) {
        Some(Value::Number(n)) if n.as_f64().is_none() => {
            n.as_i64().ok_or(FuncError::UnableToConvertFromValue)
        }
        _ => Err(FuncError::UnableToConvertFromValue),
    }
}

fn civil(args: &[Value]) -> Result<DateTime, FuncError> {
    let t = recv(args, 0)?;
    Ok(t.tz.to_datetime(t.ts))
}

fn time(t: Time) -> Result<Value, FuncError> {
    Ok(Value::Time(t))
}

fn add_date(args: &[Value]) -> Result<Value, FuncError> {
    let t = recv(args, 0)?;
    let dt = t.tz.to_datetime(t.ts);
    let months =
        i64::from(dt.year()) * 12 + i64::from(dt.month()) - 1 + int(args, 1)? * 12 + int(args, 2)?;
    let fail = |e: jiff::Error| FuncError::Generic(e.to_string());
    let first = DateTime::new(
        months.div_euclid(12) as i16,
        (months.rem_euclid(12) + 1) as i8,
        1,
        0,
        0,
        0,
        0,
    )
    .map_err(fail)?;
    let days = i64::from(dt.day()) - 1 + int(args, 3)?;
    let civil = first
        .checked_add(jiff::Span::new().days(days))
        .map_err(fail)?
        .with()
        .hour(dt.hour())
        .minute(dt.minute())
        .second(dt.second())
        .subsec_nanosecond(dt.subsec_nanosecond())
        .build()
        .map_err(fail)?;
    let ts =
        t.tz.to_ambiguous_timestamp(civil)
            .compatible()
            .map_err(fail)?;
    time(Time { ts, ..t.clone() })
}

macro_rules! methods {
    ($($name:literal, $arity:literal => $f:expr,)*) => {
        /// The `time.Time` method a template calls as `.Name`; it receives the time first, then the arguments.
        pub fn method(name: &str) -> Option<&'static Value> {
            match name {
                $($name => {
                    static M: Value = Value::Function(Function {
                        f: |a| match a.len() - 1 {
                            $arity => {
                                let f: crate::Func = $f;
                                f(a)
                            }
                            got => Err(FuncError::Generic(format!(
                                "wrong number of args for {}: want {} got {got}",
                                $name, $arity
                            ))),
                        },
                    });
                    Some(&M)
                })*
                _ => None,
            }
        }
    };
}

methods! {
    "Format", 1 => |a| match a.get(1) {
        Some(Value::String(layout)) => Ok(Value::String(recv(a, 0)?.format(layout))),
        _ => Err(FuncError::UnableToConvertFromValue),
    },
    "String", 0 => |a| Ok(Value::String(recv(a, 0)?.to_string())),
    "Unix", 0 => |a| Ok(Value::from(recv(a, 0)?.unix())),
    "UnixMilli", 0 => |a| Ok(Value::from((recv(a, 0)?.unix_nano() / 1_000_000) as i64)),
    "UnixNano", 0 => |a| Ok(Value::from(recv(a, 0)?.unix_nano() as i64)),
    "Year", 0 => |a| Ok(Value::from(i64::from(civil(a)?.year()))),
    "Month", 0 => |a| Ok(Value::from(MONTHS[civil(a)?.month() as usize - 1])),
    "Day", 0 => |a| Ok(Value::from(i64::from(civil(a)?.day()))),
    "Hour", 0 => |a| Ok(Value::from(i64::from(civil(a)?.hour()))),
    "Minute", 0 => |a| Ok(Value::from(i64::from(civil(a)?.minute()))),
    "Second", 0 => |a| Ok(Value::from(i64::from(civil(a)?.second()))),
    "Nanosecond", 0 => |a| Ok(Value::from(i64::from(civil(a)?.subsec_nanosecond()))),
    "YearDay", 0 => |a| Ok(Value::from(i64::from(civil(a)?.day_of_year()))),
    "Weekday", 0 => |a| Ok(Value::from(DAYS[civil(a)?.weekday().to_sunday_zero_offset() as usize])),
    "UTC", 0 => |a| time(recv(a, 0)?.in_zone("UTC").unwrap()),
    "Local", 0 => |a| time(recv(a, 0)?.in_zone("Local").unwrap()),
    "Add", 1 => |a| time(recv(a, 0)?.add(int(a, 1)?)),
    "AddDate", 3 => add_date,
    "Before", 1 => |a| Ok(Value::Bool(recv(a, 0)?.ts < recv(a, 1)?.ts)),
    "After", 1 => |a| Ok(Value::Bool(recv(a, 0)?.ts > recv(a, 1)?.ts)),
    "Equal", 1 => |a| Ok(Value::Bool(recv(a, 0)?.ts == recv(a, 1)?.ts)),
    "Compare", 1 => |a| Ok(Value::from(recv(a, 0)?.ts.cmp(&recv(a, 1)?.ts) as i64)),
    "IsZero", 0 => |a| Ok(Value::Bool(recv(a, 0)?.ts == Time::zero().ts)),
}

fn skip<'a>(mut v: &'a str, mut prefix: &str) -> Option<&'a str> {
    while let Some(c) = prefix.chars().next() {
        if c == ' ' {
            if !v.is_empty() && !v.starts_with(' ') {
                return None;
            }
            prefix = prefix.trim_start_matches(' ');
            v = v.trim_start_matches(' ');
            continue;
        }
        v = v.strip_prefix(c)?;
        prefix = &prefix[c.len_utf8()..];
    }
    Some(v)
}

fn fixed(v: &mut &str, n: usize) -> Option<i64> {
    let s = v
        .get(..n)
        .filter(|s| s.bytes().all(|c| c.is_ascii_digit()))?;
    *v = &v[n..];
    s.parse().ok()
}

fn getnum(v: &mut &str, fixed_width: bool) -> Option<i64> {
    let b = v.as_bytes();
    if !digit_at(b, 0) {
        return None;
    }
    let n = if digit_at(b, 1) {
        2
    } else if fixed_width {
        return None;
    } else {
        1
    };
    fixed(v, n)
}

fn getnum3(v: &mut &str, fixed_width: bool) -> Option<i64> {
    let n = v.bytes().take(3).take_while(u8::is_ascii_digit).count();
    if n == 0 || fixed_width && n != 3 {
        return None;
    }
    fixed(v, n)
}

fn nanos(digits: &str) -> i64 {
    format!("{:0<9}", &digits[..digits.len().min(9)])
        .parse()
        .unwrap()
}

impl fmt::Display for Time {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format(DEFAULT_LAYOUT))
    }
}

#[cfg(feature = "serde")]
impl serde::Serialize for Time {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.format(RFC3339_NANO))
    }
}
