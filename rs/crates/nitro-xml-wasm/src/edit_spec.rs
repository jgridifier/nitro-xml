// SPDX-License-Identifier: MIT
//! Shared `applyEdit` spec parsing: one place for the JSON/`command` error wording (#531).

use serde_json::Value;

/// Parse an `applyEdit` spec into `(command, args)` where `args` is the spec minus `command`.
pub fn parse_edit_spec(spec: &str) -> Result<(String, Value), String> {
    let mut v: Value = serde_json::from_str(spec)
        .map_err(|e| format!("applyEdit: spec is not valid JSON: {e}; expected e.g. {EXAMPLE}"))?;
    let command = v
        .get("command")
        .and_then(|c| c.as_str())
        .ok_or_else(|| format!("applyEdit: spec needs a string `command` field, e.g. {EXAMPLE}"))?
        .to_owned();
    if let Some(obj) = v.as_object_mut() {
        obj.remove("command");
    }
    Ok((command, v))
}

const EXAMPLE: &str = r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"hi"}"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_json_error_names_applyedit_not_bare_serde() {
        // Catches: applyEdit surfaced raw serde text ("key must be a string at line 1 column 2") with no hint it came from applyEdit.
        let err = parse_edit_spec("{command: 1}").unwrap_err();
        assert!(
            err.starts_with("applyEdit: spec is not valid JSON: "),
            "{err}"
        );
        let err = parse_edit_spec(r#"{"sheet":0}"#).unwrap_err();
        assert!(err.contains("`command`"), "{err}");
        let (c, args) = parse_edit_spec(r#"{"command":"x","a":1}"#).unwrap();
        assert_eq!(c, "x");
        assert!(args.get("command").is_none() && args["a"] == 1);
    }
}
