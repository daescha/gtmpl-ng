//! Renders each case of `helm_conformance.txt` with the Helm registry and compares it with Go's output.
#![cfg(feature = "helm-functions")]

use gtmpl_ng::helm_functions::{conversion::serde_json_value_to_gtmpl_value, HELM_FUNCTIONS};
use gtmpl_ng::{Context, Template};

const FIXTURE: &str = include_str!("helm_conformance.txt");
const VALUES: &str = include_str!("helm_conformance/values.json");

// Rust's `{:?}` writes `\u{a0}` where Go's `%q` writes `\u00a0`.
fn go_quote(s: &str) -> String {
    let rust = format!("{s:?}");
    let mut out = String::new();
    let mut rest = rust.as_str();
    while let Some(i) = rest.find("\\u{") {
        let end = i + rest[i..].find('}').unwrap();
        let hex = &rest[i + 3..end];
        out.push_str(&rest[..i]);
        out.push_str(&if hex.len() <= 4 {
            format!("\\u{hex:0>4}")
        } else {
            format!("\\U{hex:0>8}")
        });
        rest = &rest[end + 1..];
    }
    out + rest
}

#[test]
fn helm_rendering_matches_go() {
    std::env::set_var("TZ", "Asia/Kolkata");
    let values = serde_json_value_to_gtmpl_value(serde_json::from_str(VALUES).unwrap());
    let context = Context::from(values);
    let mut failures = Vec::new();
    let mut checked = 0;
    for line in FIXTURE
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
    {
        let fields: Vec<&str> = line.split('\t').collect();
        assert_eq!(fields.len(), 3, "malformed fixture line: {line:?}");
        let (source, outcome, expected) = (fields[0], fields[1], fields[2]);
        checked += 1;
        let mut tmpl = Template::default();
        tmpl.name = "t".into();
        tmpl.add_funcs(HELM_FUNCTIONS);
        let rendered = tmpl
            .parse(source.replace("\\n", "\n"))
            .map_err(|e| e.to_string())
            .and_then(|()| tmpl.render(&context).map_err(|e| e.to_string()))
            .map(|out| out.replace("<no value>", ""));
        match (rendered, outcome) {
            (Ok(out), "OK") if go_quote(&out) == expected => {}
            (Err(_), "ERR") => {}
            (got, _) => failures.push(format!(
                "{source}\n  expected {outcome} {expected}\n  actual   {got:?}"
            )),
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {checked} cases differ:\n\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

#[test]
fn endless_include_recursion_is_an_error() {
    let mut tmpl = Template::default();
    tmpl.add_funcs(HELM_FUNCTIONS);
    tmpl.parse(r#"{{ define "loop" }}{{ include "loop" . }}{{ end }}{{ include "loop" . }}"#)
        .unwrap();
    assert!(tmpl.render(&Context::empty()).is_err());
}

#[test]
fn endless_tpl_recursion_is_an_error() {
    let mut tmpl = Template::default();
    tmpl.add_funcs(HELM_FUNCTIONS);
    tmpl.parse(r#"{{ tpl "{{ tpl . . }}" "{{ tpl . . }}" }}"#)
        .unwrap();
    assert!(tmpl.render(&Context::empty()).is_err());
}
