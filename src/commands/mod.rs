//! Command implementations. Each command is an async `execute(...)` that
//! returns a [`CommandOutput`]; rendering and process exit are handled by
//! the dispatcher in `lib.rs`.

pub mod config_cmds;
pub mod info;
pub mod quote;
pub mod status;
pub mod unwrap;
pub mod utility;
pub mod wallet_cmds;
pub mod wrap;

use std::io::IsTerminal;

use serde_json::Value;

use crate::AppContext;
use crate::api::models::{NetworkAndTokens, Pair, TokenInfo};
use crate::errors::{Result, TeleswapError};

/// Ask the user to confirm a fund-moving action. `--yes` skips the prompt.
/// Non-interactive stdin without `--yes` aborts (exit 4) rather than hanging
/// on a prompt no one can answer.
pub(crate) fn confirm_or_abort(ctx: &AppContext, action: &str) -> Result<()> {
    if ctx.yes {
        return Ok(());
    }
    if ctx.mcp_mode || !std::io::stdin().is_terminal() {
        crate::output::warn(&format!(
            "{action}: confirmation required but stdin is not interactive; \
             aborting. Re-run with --yes to proceed."
        ));
        return Err(TeleswapError::Aborted);
    }
    let confirmed = dialoguer::Confirm::new()
        .with_prompt(format!("{action} — proceed?"))
        .default(false)
        .interact()
        .map_err(|e| TeleswapError::Other(anyhow::anyhow!("prompt failed: {e}")))?;
    if confirmed {
        Ok(())
    } else {
        Err(TeleswapError::Aborted)
    }
}

/// A resolved token on a target network.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedToken {
    /// None = the network's native token.
    pub contract_address: Option<String>,
    pub symbol: String,
    pub decimals: u32,
}

/// All tokens available on `network`, deduplicated.
pub(crate) fn tokens_on_network<'a>(nt: &'a NetworkAndTokens, network: &str) -> Vec<&'a TokenInfo> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let mut push = |token: &'a Option<TokenInfo>| {
        if let Some(t) = token {
            let key = (
                t.symbol.clone().unwrap_or_default(),
                t.contract_address.clone().unwrap_or_default(),
            );
            if seen.insert(key) {
                out.push(t);
            }
        }
    };
    for pair in &nt.pairs {
        if pair.target_network == network {
            push(&pair.target_token);
        }
        if pair.source_network == network {
            push(&pair.source_token);
        }
    }
    out
}

/// Resolve `--token` (symbol or contract address) on a network. `None`
/// means the native token. Symbol matching is case-insensitive.
pub(crate) fn resolve_token(
    nt: &NetworkAndTokens,
    network: &str,
    token: Option<&str>,
    allow_unknown_address: bool,
) -> Result<ResolvedToken> {
    let tokens = tokens_on_network(nt, network);
    if tokens.is_empty() {
        let mut nets: Vec<String> = nt
            .pairs
            .iter()
            .map(|p: &Pair| p.target_network.clone())
            .collect();
        nets.sort();
        nets.dedup();
        return Err(TeleswapError::Validation(format!(
            "unknown network {network:?}; networks with tokens: {}",
            nets.join(", ")
        )));
    }
    match token {
        None => {
            // Native token: known per network from the vendored chain data,
            // falling back to sensible defaults.
            let native_symbol = crate::assets::chains()["chains"][network]["nativeToken"]
                .as_str()
                .map(|s| s.split('-').next().unwrap_or(s).to_string());
            let decimals = match network {
                "ton" => 9,
                _ => 18,
            };
            let native = native_symbol.as_deref().and_then(|sym| {
                tokens.iter().find(|t| {
                    t.symbol.as_deref().is_some_and(|s| {
                        s.eq_ignore_ascii_case(sym) || s.eq_ignore_ascii_case(&format!("W{sym}"))
                    })
                })
            });
            Ok(ResolvedToken {
                contract_address: None,
                symbol: native_symbol.unwrap_or_else(|| "native".into()),
                decimals: native.and_then(|t| t.decimal).unwrap_or(decimals),
            })
        }
        Some(query) => {
            let by_address = tokens.iter().find(|t| {
                t.contract_address
                    .as_deref()
                    .is_some_and(|a| a.eq_ignore_ascii_case(query))
            });
            let by_symbol = tokens.iter().find(|t| {
                t.symbol
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(query))
            });
            if let Some(t) = by_address.or(by_symbol) {
                return Ok(ResolvedToken {
                    contract_address: t.contract_address.clone(),
                    symbol: t.symbol.clone().unwrap_or_else(|| query.to_string()),
                    decimals: t.decimal.unwrap_or(18),
                });
            }
            // Unknown contract addresses pass through only with --raw
            // (the API is the source of truth for whether they work, but
            // without a known decimals value the CLI cannot convert
            // human-unit amounts).
            if query.starts_with("0x") && query.len() == 42 {
                if allow_unknown_address {
                    return Ok(ResolvedToken {
                        contract_address: Some(query.to_string()),
                        symbol: format!("token {}…", &query[..10]),
                        decimals: 0, // display fallback; amounts are raw units
                    });
                }
                return Err(TeleswapError::Validation(format!(
                    "token {query} is not in the TeleSwap token list for {network}; \
                     if this is intentional pass the amount in smallest units with --raw"
                )));
            }
            let available: Vec<String> = tokens.iter().filter_map(|t| t.symbol.clone()).collect();
            Err(TeleswapError::Validation(format!(
                "unknown token {query:?} on {network}; available: {}",
                available.join(", ")
            )))
        }
    }
}

/// Pull a string field out of a JSON value with a fallback.
pub(crate) fn s(value: &Value, key: &str) -> String {
    match &value[key] {
        Value::String(v) => v.clone(),
        Value::Null => "-".into(),
        other => other.to_string(),
    }
}
