//! MCP (Model Context Protocol) stdio server.
//!
//! A dependency-free implementation of the MCP stdio transport: JSON-RPC
//! 2.0, one message per line. Tools are derived from the embedded
//! `agents/tool-catalog.json`, so the surface stays in lockstep with the
//! CLI automatically (a unit test enforces catalog↔clap coverage).
//!
//! Safety model:
//! - Read-only tools are always exposed.
//! - `wrap` / `unwrap` are exposed only with `--allow-dangerous`, and even
//!   then they are forced into their dry-run modes (`--psbt-only` /
//!   `--inputs-only`) unless the call sets `acknowledge_fund_moving: true`.
//! - Interactive commands (config setup) and process-local ones
//!   (completions, mcp itself) are never exposed.

mod tools;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::errors::{Result, TeleswapError};
use crate::{AppContext, execute_command};

const PROTOCOL_VERSION: &str = "2025-06-18";

pub async fn serve(ctx: &AppContext, allow_dangerous: bool) -> Result<()> {
    let tool_list = tools::build_tools(allow_dangerous)?;
    let stdin = BufReader::new(tokio::io::stdin());
    let mut lines = stdin.lines();
    let mut stdout = tokio::io::stdout();

    eprintln!(
        "teleswap MCP server ready on stdio ({} tools{})",
        tool_list.len(),
        if allow_dangerous {
            ", fund-moving tools ENABLED"
        } else {
            ""
        }
    );

    while let Some(line) = lines
        .next_line()
        .await
        .map_err(|e| TeleswapError::Io(std::io::Error::other(e)))?
    {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                write_message(
                    &mut stdout,
                    &error_response(Value::Null, -32700, &format!("parse error: {e}")),
                )
                .await?;
                continue;
            }
        };
        let id = message.get("id").cloned().unwrap_or(Value::Null);
        let method = message.get("method").and_then(Value::as_str).unwrap_or("");

        // Notifications (no id) never get responses.
        let is_notification = message.get("id").is_none();
        let response = match method {
            "initialize" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": message["params"]["protocolVersion"]
                        .as_str()
                        .unwrap_or(PROTOCOL_VERSION),
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "teleswap",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "instructions": server_instructions(allow_dangerous),
                }
            })),
            "notifications/initialized" | "notifications/cancelled" => None,
            "ping" => Some(json!({"jsonrpc": "2.0", "id": id, "result": {}})),
            "tools/list" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tool_list }
            })),
            "tools/call" => {
                let name = message["params"]["name"].as_str().unwrap_or("");
                let arguments = message["params"]["arguments"].clone();
                Some(handle_tool_call(ctx, allow_dangerous, name, arguments, id).await)
            }
            _ if is_notification => None,
            other => Some(error_response(
                id,
                -32601,
                &format!("method {other:?} not supported"),
            )),
        };
        if let Some(resp) = response {
            write_message(&mut stdout, &resp).await?;
        }
    }
    Ok(())
}

fn server_instructions(allow_dangerous: bool) -> String {
    let mut s = String::from(
        "Official TeleSwap CLI tools: quotes, lockers, fees, status, history \
         and wallet info for BTC<->EVM bridging. All amounts are human units \
         (e.g. 0.001 BTC, 100 USDT). ",
    );
    if allow_dangerous {
        s.push_str(
            "Fund-moving tools (wrap/unwrap) are enabled but run in dry-run \
             mode (--psbt-only / --inputs-only) unless the call sets \
             acknowledge_fund_moving=true — only do that with explicit human \
             approval of the exact quote.",
        );
    } else {
        s.push_str(
            "Fund-moving tools are disabled (start the server with \
             --allow-dangerous to expose them in dry-run form).",
        );
    }
    s
}

async fn handle_tool_call(
    ctx: &AppContext,
    allow_dangerous: bool,
    name: &str,
    arguments: Value,
    id: Value,
) -> Value {
    let argv = match tools::argv_for_call(name, &arguments, allow_dangerous) {
        Ok(argv) => argv,
        Err(e) => return tool_error(id, &e.to_string()),
    };
    // Re-parse through clap so every validation the CLI does also guards MCP.
    let cli = match <crate::Cli as clap::Parser>::try_parse_from(&argv) {
        Ok(cli) => cli,
        Err(e) => return tool_error(id, &format!("invalid arguments: {e}")),
    };
    let Some(command) = cli.command else {
        return tool_error(id, "no command parsed");
    };
    let mcp_ctx = AppContext {
        format: crate::output::OutputFormat::Json,
        verbose: false,
        yes: cli.yes,
        mcp_mode: true,
        // Inherit connection/config settings from the server context.
        testnet: ctx.testnet,
        api_url: ctx.api_url.clone(),
        btc_api_url: ctx.btc_api_url.clone(),
        btc_fallback_url: ctx.btc_fallback_url.clone(),
        rpc_url: ctx.rpc_url.clone(),
        third_party_id: ctx.third_party_id,
        timeout_secs: ctx.timeout_secs,
        key_flags: crate::wallet::KeyFlags::default(),
        config: crate::config::load().unwrap_or_default(),
    };
    match execute_command(&mcp_ctx, command).await {
        Ok(output) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "content": [{
                    "type": "text",
                    "text": serde_json::to_string(&output.data)
                        .unwrap_or_else(|_| "{}".into()),
                }],
                "isError": false,
            }
        }),
        Err(e) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "content": [{
                    "type": "text",
                    "text": serde_json::to_string(&e.to_json_envelope())
                        .unwrap_or_else(|_| "{}".into()),
                }],
                "isError": true,
            }
        }),
    }
}

fn tool_error(id: Value, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "content": [{"type": "text", "text": json!({
                "error": "validation", "message": message,
            }).to_string()}],
            "isError": true,
        }
    })
}

fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message }
    })
}

async fn write_message(stdout: &mut tokio::io::Stdout, message: &Value) -> Result<()> {
    let mut bytes = serde_json::to_vec(message)?;
    bytes.push(b'\n');
    stdout.write_all(&bytes).await.map_err(TeleswapError::Io)?;
    stdout.flush().await.map_err(TeleswapError::Io)?;
    Ok(())
}
