//! Tool derivation: turn the embedded `agents/tool-catalog.json` into MCP
//! tool descriptors and map tool calls back onto CLI argv.

use serde_json::{Map, Value, json};

use crate::errors::{Result, TeleswapError};

/// Commands never exposed over MCP: interactive, process-local, or config
/// mutation. MCP stays read-only on the local machine.
const EXCLUDED: &[&str] = &[
    "mcp",
    "completions",
    "config setup",
    "config set",
    "config unset",
    "tui",
    "interactive",
];

/// Parameters handled specially rather than copied into schemas.
const HIDDEN_FLAGS: &[&str] = &["yes"];

fn catalog() -> Result<Value> {
    serde_json::from_str(crate::assets::TOOL_CATALOG_JSON)
        .map_err(|e| TeleswapError::Parse(format!("embedded tool catalog: {e}")))
}

pub(crate) fn mcp_name(command_name: &str) -> String {
    command_name.replace(' ', "_")
}

/// Property name for a catalog parameter entry.
fn property_name(param: &Value) -> Option<String> {
    if let Some(arg) = param.get("arg").and_then(Value::as_str) {
        return Some(
            arg.trim_end_matches("...")
                .trim_end_matches('…')
                .to_lowercase(),
        );
    }
    let flag = param.get("flag").and_then(Value::as_str)?;
    let name = flag
        .trim_start_matches('-')
        .split([' ', '<'])
        .next()?
        .trim_end_matches('-');
    Some(name.replace('-', "_"))
}

fn json_type(param: &Value) -> (&'static str, Option<&'static str>) {
    let ty = param
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("string");
    match ty {
        "bool" => ("boolean", None),
        "int" => ("integer", None),
        "string[]" => ("array", Some("string")),
        // Decimal amounts travel as strings to keep them exact.
        _ => ("string", None),
    }
}

fn is_positional(param: &Value) -> bool {
    param.get("arg").is_some()
}

fn is_array(param: &Value) -> bool {
    param
        .get("arg")
        .and_then(Value::as_str)
        .is_some_and(|a| a.ends_with("...") || a.ends_with('…'))
        || param.get("type").and_then(Value::as_str) == Some("string[]")
}

/// Build the MCP tool list.
pub(crate) fn build_tools(allow_dangerous: bool) -> Result<Vec<Value>> {
    let catalog = catalog()?;
    let mut tools = Vec::new();
    for group in catalog["groups"].as_array().into_iter().flatten() {
        for command in group["commands"].as_array().into_iter().flatten() {
            let name = command["name"].as_str().unwrap_or_default();
            if EXCLUDED.contains(&name) {
                continue;
            }
            let dangerous = command["dangerous"].as_bool().unwrap_or(false);
            if dangerous && !allow_dangerous {
                continue;
            }
            let mut properties = Map::new();
            let mut required: Vec<String> = Vec::new();
            for param in command["parameters"].as_array().into_iter().flatten() {
                let Some(prop) = property_name(param) else {
                    continue;
                };
                if HIDDEN_FLAGS.contains(&prop.as_str()) {
                    continue;
                }
                let (ty, items) = json_type(param);
                let mut schema = json!({ "type": ty });
                if let Some(items_ty) = items {
                    schema["items"] = json!({ "type": items_ty });
                } else if is_array(param) {
                    schema = json!({ "type": "array", "items": { "type": "string" } });
                }
                if let Some(desc) = param.get("description").and_then(Value::as_str) {
                    schema["description"] = json!(desc);
                }
                if param.get("required").and_then(Value::as_bool) == Some(true) {
                    required.push(prop.clone());
                }
                properties.insert(prop, schema);
            }
            let mut description = command["description"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            if dangerous {
                properties.insert(
                    "acknowledge_fund_moving".into(),
                    json!({
                        "type": "boolean",
                        "description": "Set true ONLY with explicit human approval of the exact \
                                        quote; otherwise the call runs in dry-run mode.",
                    }),
                );
                description.push_str(
                    " DANGEROUS: moves funds. Without acknowledge_fund_moving=true this \
                     runs in dry-run mode and nothing is broadcast or sent.",
                );
            }
            tools.push(json!({
                "name": mcp_name(name),
                "description": description,
                "inputSchema": {
                    "type": "object",
                    "properties": properties,
                    "required": required,
                },
            }));
        }
    }
    Ok(tools)
}

/// Translate an MCP tool call into CLI argv (validated later by clap).
pub(crate) fn argv_for_call(
    tool_name: &str,
    arguments: &Value,
    allow_dangerous: bool,
) -> Result<Vec<String>> {
    let catalog = catalog()?;
    let mut found: Option<(String, bool, Vec<Value>)> = None;
    for group in catalog["groups"].as_array().into_iter().flatten() {
        for command in group["commands"].as_array().into_iter().flatten() {
            let name = command["name"].as_str().unwrap_or_default();
            if mcp_name(name) == tool_name && !EXCLUDED.contains(&name) {
                found = Some((
                    name.to_string(),
                    command["dangerous"].as_bool().unwrap_or(false),
                    command["parameters"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default(),
                ));
            }
        }
    }
    let Some((command_name, dangerous, parameters)) = found else {
        return Err(TeleswapError::Validation(format!(
            "unknown tool {tool_name:?}"
        )));
    };
    if dangerous && !allow_dangerous {
        return Err(TeleswapError::Validation(format!(
            "tool {tool_name:?} requires the server to run with --allow-dangerous"
        )));
    }

    let mut argv: Vec<String> = vec!["teleswap".into()];
    argv.extend(command_name.split(' ').map(String::from));

    let args_obj = arguments.as_object().cloned().unwrap_or_default();
    let value_to_string = |v: &Value| -> Option<String> {
        match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            Value::Bool(b) => Some(b.to_string()),
            _ => None,
        }
    };

    for param in &parameters {
        let Some(prop) = property_name(param) else {
            continue;
        };
        if HIDDEN_FLAGS.contains(&prop.as_str()) {
            continue;
        }
        let Some(value) = args_obj.get(&prop) else {
            if param.get("required").and_then(Value::as_bool) == Some(true) {
                return Err(TeleswapError::Validation(format!(
                    "missing required argument {prop:?} for tool {tool_name:?}"
                )));
            }
            continue;
        };
        if is_positional(param) {
            if is_array(param) {
                for item in value.as_array().cloned().unwrap_or_default() {
                    if let Some(s) = value_to_string(&item) {
                        argv.push(s);
                    }
                }
            } else if let Some(s) = value_to_string(value) {
                argv.push(s);
            }
            continue;
        }
        // Flag parameter.
        let flag = format!("--{}", prop.replace('_', "-"));
        match value {
            Value::Bool(true) => argv.push(flag),
            Value::Bool(false) | Value::Null => {}
            other => {
                if let Some(s) = value_to_string(other) {
                    argv.push(flag);
                    argv.push(s);
                }
            }
        }
    }

    if dangerous {
        let acknowledged = args_obj
            .get("acknowledge_fund_moving")
            .and_then(Value::as_bool)
            == Some(true);
        if !acknowledged {
            // Force the strictest dry-run form. For wrap that is
            // --psbt-only: even --no-broadcast is stripped, because it would
            // sign with the hot key and hand a broadcastable transaction to
            // the caller without acknowledgement.
            match command_name.as_str() {
                "wrap" => {
                    argv.retain(|a| a != "--no-broadcast" && a != "--psbt-only");
                    argv.push("--psbt-only".into());
                }
                "unwrap" if !argv.iter().any(|a| a == "--inputs-only") => {
                    argv.push("--inputs-only".into());
                }
                _ => {}
            }
        }
        // Prompts cannot run over stdio; the gate is acknowledge_fund_moving.
        argv.push("--yes".into());
    }
    Ok(argv)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_tools_exclude_dangerous_by_default() {
        let tools = build_tools(false).unwrap();
        let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"quote_wrap"));
        assert!(names.contains(&"status"));
        assert!(names.contains(&"wallet_btc_address"));
        assert!(!names.contains(&"wrap"), "wrap must be gated");
        assert!(!names.contains(&"unwrap"), "unwrap must be gated");
        assert!(!names.contains(&"mcp"));
        assert!(!names.contains(&"completions"));
        assert!(!names.contains(&"config_set"));
    }

    #[test]
    fn allow_dangerous_exposes_wrap_with_acknowledge_property() {
        let tools = build_tools(true).unwrap();
        let wrap = tools
            .iter()
            .find(|t| t["name"] == "wrap")
            .expect("wrap tool");
        assert!(
            wrap["inputSchema"]["properties"]["acknowledge_fund_moving"].is_object(),
            "wrap must carry the acknowledgement property"
        );
        assert!(wrap["description"].as_str().unwrap().contains("DANGEROUS"));
    }

    #[test]
    fn quote_wrap_call_maps_to_argv() {
        let argv = argv_for_call(
            "quote_wrap",
            &json!({"amount": "0.001", "to": "polygon", "token": "USDC"}),
            false,
        )
        .unwrap();
        assert_eq!(
            argv,
            vec![
                "teleswap", "quote", "wrap", "--amount", "0.001", "--to", "polygon", "--token",
                "USDC"
            ]
        );
    }

    #[test]
    fn history_positional_array_expands() {
        let argv = argv_for_call(
            "history",
            &json!({"addresses": ["0xabc", "bc1q"], "filter": "all", "limit": 5}),
            false,
        )
        .unwrap();
        assert_eq!(
            argv,
            vec![
                "teleswap", "history", "0xabc", "bc1q", "--filter", "all", "--limit", "5"
            ]
        );
    }

    #[test]
    fn unacknowledged_wrap_is_forced_to_psbt_only() {
        let argv = argv_for_call(
            "wrap",
            &json!({"amount": "0.001", "to": "polygon", "recipient": "0xabc"}),
            true,
        )
        .unwrap();
        assert!(argv.contains(&"--psbt-only".to_string()));
        assert!(argv.contains(&"--yes".to_string()));
    }

    #[test]
    fn unacknowledged_wrap_cannot_smuggle_no_broadcast() {
        // no_broadcast would sign with the hot key; without acknowledgement
        // it must be stripped and replaced by --psbt-only.
        let argv = argv_for_call(
            "wrap",
            &json!({
                "amount": "0.001", "to": "polygon", "recipient": "0xabc",
                "no_broadcast": true
            }),
            true,
        )
        .unwrap();
        assert!(argv.contains(&"--psbt-only".to_string()));
        assert!(
            !argv.contains(&"--no-broadcast".to_string()),
            "no-broadcast must be stripped without acknowledgement: {argv:?}"
        );
    }

    #[test]
    fn acknowledged_unwrap_keeps_execution_form() {
        let argv = argv_for_call(
            "unwrap",
            &json!({
                "amount": "100", "from": "polygon", "token": "USDT",
                "btc_address": "bc1q", "acknowledge_fund_moving": true
            }),
            true,
        )
        .unwrap();
        assert!(!argv.contains(&"--inputs-only".to_string()));
        assert!(argv.contains(&"--yes".to_string()));
    }

    #[test]
    fn dangerous_call_rejected_without_server_flag() {
        let err = argv_for_call("wrap", &json!({}), false).unwrap_err();
        assert!(err.to_string().contains("--allow-dangerous"));
    }

    #[test]
    fn missing_required_argument_is_reported() {
        let err = argv_for_call("quote_wrap", &json!({"amount": "0.1"}), false).unwrap_err();
        assert!(err.to_string().contains("\"to\""));
    }

    #[test]
    fn unknown_tool_is_reported() {
        assert!(argv_for_call("definitely_not_a_tool", &json!({}), false).is_err());
    }
}
