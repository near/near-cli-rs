//! A lenient view of the NEAR ABI that a contract embeds (`__contract_abi`).
//!
//! The CLI only shows, saves and lists ABI functions. It reads the fields it shows
//! and keeps every other part as the contract's original JSON text, so new schema
//! versions and fields (such as `body_schema` for whole-body JSON input) appear as
//! they are, in their original order.

use serde::Deserialize;
use serde_json::value::RawValue;

/// ABI schema versions (`major.minor`) this CLI has been tested with.
const KNOWN_SCHEMA_VERSIONS: &[&str] = &["0.4"];

#[derive(Debug, Deserialize)]
pub struct ContractAbi {
    #[serde(default)]
    pub schema_version: Option<String>,
    pub body: AbiBody,
}

#[derive(Debug, Deserialize)]
pub struct AbiBody {
    pub functions: Vec<AbiFunction>,
}

#[derive(Debug, Deserialize)]
pub struct AbiFunction {
    pub name: String,
    /// `"view"` or `"call"` in ABI 0.4.
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub modifiers: Vec<String>,
    #[serde(default)]
    pub doc: Option<String>,
    /// Input description, kept as the contract's JSON text.
    #[serde(default)]
    pub params: Option<Box<RawValue>>,
    /// Return value description, kept as the contract's JSON text.
    #[serde(default)]
    pub result: Option<Box<RawValue>>,
}

impl ContractAbi {
    /// True when the schema version is one this CLI has been tested with.
    pub fn has_known_schema_version(&self) -> bool {
        self.schema_version.as_deref().is_some_and(|version| {
            let mut parts = version.split('.');
            let major_minor = format!(
                "{}.{}",
                parts.next().unwrap_or_default(),
                parts.next().unwrap_or_default()
            );
            KNOWN_SCHEMA_VERSIONS.contains(&major_minor.as_str())
        })
    }
}

impl AbiFunction {
    /// True when the function takes no input: `params` is absent, or every field
    /// besides `serialization_type` is an empty list (e.g. `"args": []`).
    pub fn takes_no_arguments(&self) -> bool {
        let Some(params) = &self.params else {
            return true;
        };
        match serde_json::from_str::<serde_json::Value>(params.get()) {
            Ok(serde_json::Value::Null) => true,
            Ok(serde_json::Value::Object(fields)) => fields.iter().all(|(key, value)| {
                key == "serialization_type" || value.as_array().is_some_and(Vec::is_empty)
            }),
            _ => false,
        }
    }
}

/// Indents JSON text the way `serde_json::to_string_pretty` does, without parsing
/// values: object keys keep their order and numbers and strings keep their exact
/// spelling. `json` must be valid JSON.
pub fn indent_json(json: &str) -> String {
    let mut output = String::with_capacity(json.len() * 2);
    let mut depth = 0usize;
    let mut chars = json.chars().peekable();
    let mut in_string = false;
    let mut escaped = false;
    let newline = |output: &mut String, depth: usize| {
        output.push('\n');
        output.push_str(&"  ".repeat(depth));
    };
    while let Some(c) = chars.next() {
        if in_string {
            output.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                output.push(c);
            }
            '{' | '[' => {
                let close = if c == '{' { '}' } else { ']' };
                while chars.next_if(|next| next.is_ascii_whitespace()).is_some() {}
                output.push(c);
                if chars.next_if_eq(&close).is_some() {
                    output.push(close);
                } else {
                    depth += 1;
                    newline(&mut output, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                newline(&mut output, depth);
                output.push(c);
            }
            ',' => {
                output.push(c);
                newline(&mut output, depth);
            }
            ':' => output.push_str(": "),
            c if c.is_ascii_whitespace() => {}
            c => output.push(c),
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indent_json_matches_serde_json_pretty() {
        let values = [
            serde_json::json!({"a": 1, "b": [true, null, -1.5e-7], "c": {}, "d": [], "e": {"f": "g"}}),
            serde_json::json!(["x", {"y": [[]]}, 0]),
            serde_json::json!("scalar"),
            serde_json::json!({"quote \" brace { colon : comma ,": "\\ [ ] \u{1F600} \n"}),
        ];
        for value in values {
            let expected = serde_json::to_string_pretty(&value).unwrap();
            assert_eq!(
                indent_json(&serde_json::to_string(&value).unwrap()),
                expected
            );
            assert_eq!(indent_json(&expected), expected, "already indented input");
        }
    }

    #[test]
    fn indent_json_keeps_key_order_and_number_spelling() {
        assert_eq!(
            indent_json(r#"{"z":1E+2,"a":{ "y" : 10000000000000000000001 }}"#),
            "{\n  \"z\": 1E+2,\n  \"a\": {\n    \"y\": 10000000000000000000001\n  }\n}"
        );
    }

    #[test]
    fn reads_unknown_versions_and_fields() {
        let abi: ContractAbi = serde_json::from_str(
            r##"{"schema_version":"0.5.0","metadata":{},"body":{"root_schema":{},"functions":[
                {"name":"execute","kind":"call","future":1,
                 "params":{"serialization_type":"json","body_schema":{"$ref":"#/definitions/Request"}}},
                {"name":"ping","kind":"view","params":{"serialization_type":"json","args":[]}}]}}"##,
        )
        .unwrap();
        assert!(!abi.has_known_schema_version());
        let [execute, ping] = &abi.body.functions[..] else {
            panic!("{abi:?}");
        };
        assert_eq!(
            execute.params.as_ref().unwrap().get(),
            r##"{"serialization_type":"json","body_schema":{"$ref":"#/definitions/Request"}}"##
        );
        assert!(!execute.takes_no_arguments());
        assert!(ping.takes_no_arguments());
    }

    #[test]
    fn recognizes_known_schema_versions() {
        let abi = |version: &str| ContractAbi {
            schema_version: Some(version.to_owned()),
            body: AbiBody {
                functions: Vec::new(),
            },
        };
        assert!(abi("0.4.0").has_known_schema_version());
        assert!(abi("0.4.7").has_known_schema_version());
        assert!(!abi("0.40.0").has_known_schema_version());
        assert!(!abi("1.4.0").has_known_schema_version());
    }
}
