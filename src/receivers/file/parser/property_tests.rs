// SPDX-License-Identifier: Apache-2.0

//! Property tests for the file receiver parsers: no-panic on arbitrary
//! input, agreement with the `serde_json` oracle for the JSON parser, and
//! the structural invariants the nginx parsers guarantee on a match.
//!
//! Deliberately hostile inputs (NUL bytes, astral-plane unicode, control
//! characters, unbalanced quotes) are covered by the `.*` strategies; the
//! hand-picked edge cases at the bottom pin the boundary inputs proptest's
//! sampler is unlikely to draw.

use super::JsonParser;
use super::Parser;
use super::nginx::{access_parser, auto_access_parser, error_parser, json_access_parser};
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// The JSON parser agrees with serde_json exactly: an object parses,
    /// other valid JSON errors in strict mode (and yields an empty log in
    /// lenient mode), invalid JSON errors in strict mode.
    #[test]
    fn json_parse_agrees_with_the_serde_oracle(line in ".*") {
        let strict = JsonParser::new().parse(&line);
        let lenient = JsonParser::lenient().parse(&line);
        let oracle: Result<serde_json::Value, _> = serde_json::from_str(&line);
        match oracle {
            Ok(serde_json::Value::Object(_)) => {
                prop_assert!(strict.is_ok(), "valid JSON object errored: {:?}", line);
                prop_assert!(lenient.is_ok());
            }
            Ok(_) => {
                prop_assert!(strict.is_err(),
                    "non-object JSON must error in strict mode: {:?}", line);
                let lenient = lenient.unwrap();
                prop_assert!(lenient.attributes.is_empty(),
                    "lenient parse of non-object JSON must be empty");
                prop_assert!(lenient.timestamp.is_none());
            }
            Err(_) => {
                prop_assert!(strict.is_err(), "invalid JSON parsed in strict mode: {:?}", line);
                prop_assert!(lenient.is_ok());
                prop_assert!(lenient.unwrap().attributes.is_empty());
            }
        }
    }

    /// Every distinct key of a JSON object comes back exactly once as an
    /// attribute, and nothing else does.
    #[test]
    fn json_object_preserves_its_keys(keys in proptest::collection::vec("[a-zA-Z_][a-zA-Z0-9_]{0,11}", 0..16)) {
        let mut unique: Vec<String> = Vec::new();
        for k in keys {
            if !unique.contains(&k) {
                unique.push(k);
            }
        }
        let obj = format!(
            "{{ {} }}",
            unique.iter().map(|k| format!("{:?}: 1", k)).collect::<Vec<_>>().join(",")
        );
        let parsed = JsonParser::new().parse(&obj).unwrap();
        prop_assert_eq!(parsed.attributes.len(), unique.len(),
            "attribute count must match the distinct key count for {:?}", obj);
        for k in &unique {
            prop_assert!(parsed.attributes.iter().any(|kv| &kv.key == k),
                "key {:?} missing from the parsed attributes", k);
        }
    }

    /// No line, however malformed, may panic any of the nginx parsers.
    #[test]
    fn nginx_parsers_never_panic(line in ".*") {
        let access = access_parser().unwrap();
        let error = error_parser().unwrap();
        let auto = auto_access_parser().unwrap();
        let json = json_access_parser();
        let _ = access.parse(&line);
        let _ = error.parse(&line);
        let _ = auto.parse(&line);
        let _ = json.parse(&line);
    }

    /// A line the access parser accepts carries the documented fields:
    /// remote_addr/status verbatim, source=nginx, and the timestamp from
    /// time_local.
    #[test]
    fn nginx_access_match_has_the_documented_fields(
        addr in "[0-9a-f.]{1,20}",
        user in "[a-zA-Z0-9_-]{1,10}",
        status in 100u16..=599,
        path in "[^\"\\x00]{0,20}",
        bytes in 0u64..=1_000_000,
        referer in "[^\"\\x00]{0,15}",
    ) {
        let status_str = status.to_string();
        let line = format!(
            "{addr} - {user} [17/Dec/2025:10:15:32 +0000] \"GET {path} HTTP/1.1\" \
             {status_str} {bytes} \"{referer}\" \"prop-test-agent\""
        );
        let parser = access_parser().unwrap();
        let parsed = parser.parse(&line).unwrap();

        let find = |key: &str| {
            parsed
                .attributes
                .iter()
                .find(|kv| kv.key == key)
                .and_then(|kv| kv.value.as_ref())
                .map(|av| match &av.value {
                    Some(opentelemetry_proto::tonic::common::v1::any_value::Value::StringValue(s)) =>
                        s.clone(),
                    other => panic!("attribute {:?} is not a string: {:?}", key, other),
                })
        };

        let addr_val = find("remote_addr");
        let status_val = find("status");
        let source_val = find("source");
        prop_assert_eq!(addr_val.as_deref(), Some(addr.as_str()));
        prop_assert_eq!(status_val.as_deref(), Some(status_str.as_str()));
        prop_assert_eq!(source_val.as_deref(), Some("nginx"));
        prop_assert!(parsed.timestamp.is_some(),
            "an access-line match must carry the time_local timestamp");
    }

    /// The auto parser routes JSON-shaped lines to the JSON parser and keeps
    /// the nginx marker on every accepted line.
    #[test]
    fn nginx_auto_parser_tags_source_on_json(json_line in r#"\{("[a-z]{1,8}":[0-9](,)?){1,6}\}"#) {
        let parser = auto_access_parser().unwrap();
        if let Ok(parsed) = parser.parse(&json_line) {
            let source = parsed
                .attributes
                .iter()
                .find(|kv| kv.key == "source")
                .map(|kv| kv.value.as_ref().map(|av| match &av.value {
                    Some(opentelemetry_proto::tonic::common::v1::any_value::Value::StringValue(s)) =>
                        s.clone(),
                    _ => String::new(),
                }))
                .flatten();
            prop_assert_eq!(source.as_deref(), Some("nginx"),
                "auto parser must tag source=nginx on an accepted JSON line");
        }
    }
}

/// Hand-picked boundary inputs the random sampler rarely draws.
#[test]
fn parser_boundary_inputs_do_not_panic() {
    let inputs: Vec<String> = vec![
        String::new(),
        "\u{0}".to_string(),
        "}".to_string(),
        "{\"a\":}".to_string(),
        "{\"a\":1".to_string(),
        "[1,2,3]".to_string(),
        "\"just a string\"".to_string(),
        "\u{10FFFF}".to_string(),
        "\u{0}combined \u{7} log \" with quotes".to_string(),
        format!("{} - {} [{}] \"{}\" {} {} \"{}\" \"{}\"", "1.2.3.4", "-", "", "", 0, 0, "", ""),
        "2025/12/17 10:15:32 [error] abc#def: *x not-a-number".to_string(),
    ];
    let access = access_parser().unwrap();
    let error = error_parser().unwrap();
    let auto = auto_access_parser().unwrap();
    let json = json_access_parser();
    let strict = JsonParser::new();
    for line in &inputs {
        let _ = access.parse(line);
        let _ = error.parse(line);
        let _ = auto.parse(line);
        let _ = json.parse(line);
        let _ = strict.parse(line);
    }
}
