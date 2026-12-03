//! `semver` and `semverCompare`, ported from Masterminds semver v3.3.0, the version Sprig v3.3.0 pins.

use std::cmp::Ordering;
use std::collections::HashMap;

use gtmpl_value_ng::{FuncError, Value};
use lazy_static::lazy_static;
use regex::Regex;

use super::string::arg;

const S: &str = r"[\t\n\f\r ]";
const OPS: &str = r"=||!=|>|<|>=|=>|<=|=<|~|~>|\^";
const CV: &str = r"v?([0-9|x|X|\*]+)(\.[0-9|x|X|\*]+)?(\.[0-9|x|X|\*]+)?(-([0-9A-Za-z\-]+(\.[0-9A-Za-z\-]+)*))?(\+([0-9A-Za-z\-]+(\.[0-9A-Za-z\-]+)*))?";

lazy_static! {
    static ref VERSION: Regex = Regex::new(
        r"^v?([0-9]+)(\.[0-9]+)?(\.[0-9]+)?(-([0-9A-Za-z\-]+(\.[0-9A-Za-z\-]+)*))?(\+([0-9A-Za-z\-]+(\.[0-9A-Za-z\-]+)*))?$"
    )
    .unwrap();
    static ref CONSTRAINT: Regex = Regex::new(&format!(r"^{S}*({OPS}){S}*({CV}){S}*$")).unwrap();
    static ref RANGE: Regex = Regex::new(&format!(r"{S}*({CV}){S}+-{S}+({CV}){S}*")).unwrap();
    static ref FIND: Regex = Regex::new(&format!(r"({OPS}){S}*({CV})")).unwrap();
    static ref VALID: Regex = Regex::new(&format!(
        r"^({S}*({OPS}){S}*({CV}){S}*)((?:{S}+|,{S}*)({OPS}){S}*({CV}){S}*)*$"
    ))
    .unwrap();
}

struct Version {
    major: u64,
    minor: u64,
    patch: u64,
    pre: String,
    meta: String,
}

fn parse(v: &str) -> Result<Version, FuncError> {
    let fail = |m: &str| FuncError::Generic(m.to_owned());
    let m = VERSION
        .captures(v)
        .ok_or_else(|| fail("Invalid Semantic Version"))?;
    let seg = |i: usize| match m.get(i) {
        Some(s) => s
            .as_str()
            .trim_start_matches('.')
            .parse::<u64>()
            .map_err(|e| FuncError::Generic(format!("Error parsing version segment: {e}"))),
        None => Ok(0),
    };
    let field = |i: usize| m.get(i).map_or("", |s| s.as_str()).to_owned();
    let version = Version {
        major: seg(1)?,
        minor: seg(2)?,
        patch: seg(3)?,
        pre: field(5),
        meta: field(8),
    };
    let ident = |p: &str| p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    for p in version.pre.split('.').filter(|_| !version.pre.is_empty()) {
        if p.bytes().all(|b| b.is_ascii_digit()) && p.len() > 1 && p.starts_with('0') {
            return Err(fail("Version segment starts with 0"));
        }
        if !ident(p) {
            return Err(fail("Invalid Prerelease string"));
        }
    }
    if !version.meta.is_empty() && !version.meta.split('.').all(ident) {
        return Err(fail("Invalid Metadata string"));
    }
    Ok(version)
}

fn compare_pre_part(s: &str, o: &str) -> Ordering {
    if s == o {
        return Ordering::Equal;
    }
    if s.is_empty() {
        return Ordering::Less;
    }
    if o.is_empty() {
        return Ordering::Greater;
    }
    match (s.parse::<u64>(), o.parse::<u64>()) {
        (Ok(si), Ok(oi)) if si > oi => Ordering::Greater,
        (Ok(_), Ok(_)) => Ordering::Less,
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        (Err(_), Err(_)) if s > o => Ordering::Greater,
        (Err(_), Err(_)) => Ordering::Less,
    }
}

fn compare_pre(s: &str, o: &str) -> Ordering {
    let (sp, op): (Vec<&str>, Vec<&str>) = (s.split('.').collect(), o.split('.').collect());
    (0..sp.len().max(op.len()))
        .map(|i| compare_pre_part(sp.get(i).unwrap_or(&""), op.get(i).unwrap_or(&"")))
        .find(|d| d.is_ne())
        .unwrap_or(Ordering::Equal)
}

fn compare(v: &Version, o: &Version) -> Ordering {
    (v.major, v.minor, v.patch)
        .cmp(&(o.major, o.minor, o.patch))
        .then_with(|| match (v.pre.is_empty(), o.pre.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => compare_pre(&v.pre, &o.pre),
        })
}

struct Constraint {
    op: String,
    con: Version,
    dirty: bool,
    minor_dirty: bool,
    patch_dirty: bool,
}

fn parse_constraint(c: &str) -> Result<Constraint, FuncError> {
    let m = CONSTRAINT
        .captures(c)
        .ok_or_else(|| FuncError::Generic(format!("improper constraint: {c}")))?;
    let g = |i: usize| m.get(i).map_or("", |s| s.as_str());
    let is_x = |s: &str| matches!(s.trim_start_matches('.'), "x" | "X" | "*");
    let (major, pre) = (g(3), g(6));
    let (ver, minor_dirty, patch_dirty) = if is_x(major) {
        (format!("0.0.0{pre}"), false, false)
    } else if is_x(g(4)) || g(4).is_empty() {
        (format!("{major}.0.0{pre}"), true, false)
    } else if is_x(g(5)) || g(5).is_empty() {
        (format!("{major}{}.0{pre}", g(4)), false, true)
    } else {
        (g(2).to_owned(), false, false)
    };
    let con = parse(&ver).map_err(|_| FuncError::Generic("constraint Parser Error".to_owned()))?;
    let dirty = is_x(major) || minor_dirty || patch_dirty;
    Ok(Constraint {
        op: g(1).to_owned(),
        con,
        dirty,
        minor_dirty,
        patch_dirty,
    })
}

fn check(v: &Version, c: &Constraint) -> bool {
    let k = &c.con;
    let release_only = !v.pre.is_empty() && k.pre.is_empty();
    let tilde = || {
        compare(v, k).is_ge()
            && ((k.major, k.minor, k.patch) == (0, 0, 0) && !c.minor_dirty && !c.patch_dirty
                || v.major == k.major && (v.minor == k.minor || c.minor_dirty))
    };
    if c.op == "!=" {
        if c.dirty {
            if release_only {
                return false;
            }
            if k.major != v.major || k.minor != v.minor && !c.minor_dirty {
                return true;
            }
            if c.minor_dirty {
                return false;
            }
            if k.patch != v.patch && !c.patch_dirty {
                return true;
            }
            if c.patch_dirty {
                return (!v.pre.is_empty() || !k.pre.is_empty())
                    && compare_pre(&v.pre, &k.pre).is_ne();
            }
        }
        return compare(v, k).is_ne();
    }
    if release_only {
        return false;
    }
    match c.op.as_str() {
        "" | "=" if c.dirty => tilde(),
        "" | "=" => compare(v, k).is_eq(),
        ">" if c.dirty && v.major != k.major => v.major > k.major,
        ">" if c.minor_dirty => false,
        ">" if c.patch_dirty => v.minor > k.minor,
        ">" => compare(v, k).is_gt(),
        "<" => compare(v, k).is_lt(),
        ">=" | "=>" => compare(v, k).is_ge(),
        "<=" | "=<" if c.dirty => {
            v.major < k.major || v.major == k.major && (v.minor <= k.minor || c.minor_dirty)
        }
        "<=" | "=<" => compare(v, k).is_le(),
        "~" | "~>" => tilde(),
        _ => {
            compare(v, k).is_ge()
                && if k.major > 0 || c.minor_dirty {
                    v.major == k.major
                } else if v.major > 0 {
                    false
                } else if k.minor > 0 || c.patch_dirty {
                    v.minor == k.minor
                } else {
                    v.minor == 0 && v.patch == k.patch
                }
        }
    }
}

fn text<'a>(args: &'a [Value], index: usize, function: &str) -> Result<&'a str, FuncError> {
    match arg(
        args,
        index,
        function,
        if function == "semver" { 1 } else { 2 },
    )? {
        Value::String(s) => Ok(s),
        _ => Err(FuncError::UnableToConvertFromValue),
    }
}

/// Reports whether a version meets a constraint such as `>=1.20-0`, `~1.2`, `^2` or `1.x || 2.x`.
pub fn semver_compare(args: &[Value]) -> Result<Value, FuncError> {
    let mut ranges = text(args, 0, "semverCompare")?.to_owned();
    for m in RANGE.captures_iter(&ranges.clone()) {
        ranges = ranges.replacen(&m[0], &format!(">= {}, <= {} ", &m[1], &m[11]), 1);
    }
    let ors = ranges
        .split("||")
        .map(|or| {
            if !VALID.is_match(or) {
                return Err(FuncError::Generic(format!("improper constraint: {or}")));
            }
            FIND.find_iter(or)
                .map(|c| parse_constraint(c.as_str()))
                .collect()
        })
        .collect::<Result<Vec<Vec<Constraint>>, _>>()?;
    let v = parse(text(args, 1, "semverCompare")?)?;
    Ok(Value::Bool(
        ors.iter().any(|and| and.iter().all(|c| check(&v, c))),
    ))
}

/// Parses a version into a map with `Major`, `Minor`, `Patch`, `Prerelease`, `Metadata` and `Original`.
pub fn semver(args: &[Value]) -> Result<Value, FuncError> {
    let original = text(args, 0, "semver")?;
    let v = parse(original)?;
    Ok(Value::Map(HashMap::from([
        ("Major".to_owned(), Value::from(v.major)),
        ("Minor".to_owned(), Value::from(v.minor)),
        ("Patch".to_owned(), Value::from(v.patch)),
        ("Prerelease".to_owned(), Value::String(v.pre)),
        ("Metadata".to_owned(), Value::String(v.meta)),
        ("Original".to_owned(), Value::String(original.to_owned())),
    ])))
}
