//! `teleswap wallet btc|evm ...` — derived addresses and balances for the
//! configured keys. Key material is never printed; only derived identities.

use alloy::primitives::Address;
use serde_json::json;

use crate::AppContext;
use crate::amounts;
use crate::api::bitcoin::balance_sats;
use crate::errors::{Result, TeleswapError};
use crate::evm;
use crate::output::CommandOutput;
use crate::wallet::{require_btc_signer, require_evm_signer};

/// `teleswap wallet btc address`
pub fn btc_address(ctx: &AppContext) -> Result<CommandOutput> {
    let wallet = require_btc_signer(&ctx.key_flags, &ctx.config, ctx.testnet)?;
    let pairs = vec![
        ("Address", wallet.signer.address.to_string()),
        ("Address type", wallet.signer.address_type.to_string()),
        ("Public key", wallet.signer.public_key_hex()),
        (
            "Network",
            if ctx.testnet {
                "testnet".into()
            } else {
                "mainnet".into()
            },
        ),
        ("Key source", wallet.source.to_string()),
    ];
    let data = json!({
        "address": wallet.signer.address.to_string(),
        "addressType": wallet.signer.address_type.as_str(),
        "publicKey": wallet.signer.public_key_hex(),
        "network": if ctx.testnet { "testnet" } else { "mainnet" },
        "source": wallet.source.to_string(),
    });
    Ok(CommandOutput::key_value(data, pairs))
}

/// `teleswap wallet btc balance`
pub async fn btc_balance(ctx: &AppContext) -> Result<CommandOutput> {
    let wallet = require_btc_signer(&ctx.key_flags, &ctx.config, ctx.testnet)?;
    let address = wallet.signer.address.to_string();
    let btc = ctx.bitcoin()?;
    let stats = btc.address_stats(&address).await?;
    let (confirmed, mempool) = balance_sats(&stats).ok_or_else(|| {
        TeleswapError::Parse("unexpected balance response from the Bitcoin API".into())
    })?;
    let fmt = |sats: i64| {
        let sign = if sats < 0 { "-" } else { "" };
        format!(
            "{sign}{} BTC ({sats} sats)",
            amounts::sats_to_btc_string(sats.unsigned_abs())
        )
    };
    let pairs = vec![
        ("Address", address.clone()),
        ("Confirmed", fmt(confirmed)),
        ("In mempool", fmt(mempool)),
        ("Total", fmt(confirmed + mempool)),
    ];
    let data = json!({
        "address": address,
        "confirmed_sats": confirmed,
        "mempool_sats": mempool,
        "stats": stats,
    });
    Ok(CommandOutput::key_value(data, pairs))
}

/// `teleswap wallet btc utxos`
pub async fn btc_utxos(ctx: &AppContext) -> Result<CommandOutput> {
    let wallet = require_btc_signer(&ctx.key_flags, &ctx.config, ctx.testnet)?;
    super::info::utxos(ctx, &wallet.signer.address.to_string()).await
}

/// `teleswap wallet evm address`
pub fn evm_address(ctx: &AppContext) -> Result<CommandOutput> {
    let wallet = require_evm_signer(&ctx.key_flags, &ctx.config)?;
    let pairs = vec![
        ("Address", wallet.address().to_string()),
        ("Key source", wallet.source.to_string()),
    ];
    let data = json!({
        "address": wallet.address().to_string(),
        "source": wallet.source.to_string(),
    });
    Ok(CommandOutput::key_value(data, pairs))
}

/// `teleswap wallet evm balance [--network <net>] [--token <t>]`
pub async fn evm_balance(
    ctx: &AppContext,
    network: &str,
    token: Option<&str>,
) -> Result<CommandOutput> {
    let wallet = require_evm_signer(&ctx.key_flags, &ctx.config)?;
    let owner = wallet.address();
    let rpc_url = ctx.rpc_url_for(network).await?;
    let provider = evm::read_provider(&rpc_url)?;

    match token {
        None => {
            let balance = alloy::providers::Provider::get_balance(&provider, owner)
                .await
                .map_err(|e| evm::evm_error("balance query failed", &e.to_string()))?;
            let native = crate::assets::chains()["chains"][network]["nativeToken"]
                .as_str()
                .map(|s| s.split('-').next().unwrap_or(s).to_string())
                .unwrap_or_else(|| "native".into());
            let pairs = vec![
                ("Address", owner.to_string()),
                ("Network", network.to_string()),
                (
                    "Balance",
                    format!(
                        "{} {native}",
                        amounts::format_units(&balance.to_string(), 18)
                    ),
                ),
                ("Balance (wei)", balance.to_string()),
            ];
            let data = json!({
                "address": owner.to_string(),
                "network": network,
                "balance_wei": balance.to_string(),
                "symbol": native,
            });
            Ok(CommandOutput::key_value(data, pairs))
        }
        Some(query) => {
            // Resolve symbol via the API token list; accept raw addresses too.
            let token_addr: Address = if query.starts_with("0x") && query.len() == 42 {
                query.parse().map_err(|_| {
                    TeleswapError::Validation(format!("invalid token address {query}"))
                })?
            } else {
                let client = ctx.teleswap()?;
                let (nt, _) = client.network_and_tokens().await?;
                let resolved = super::resolve_token(&nt, network, Some(query), false)?;
                resolved
                    .contract_address
                    .ok_or_else(|| {
                        TeleswapError::Validation(format!(
                            "{query} resolves to the native token; omit --token for native balance"
                        ))
                    })?
                    .parse()
                    .map_err(|_| TeleswapError::Parse("bad token address from API".into()))?
            };
            let balance = evm::erc20_balance_of(&provider, token_addr, owner).await?;
            let decimals = evm::erc20_decimals(&provider, token_addr).await?;
            let symbol = evm::erc20_symbol(&provider, token_addr).await?;
            let pairs = vec![
                ("Address", owner.to_string()),
                ("Network", network.to_string()),
                ("Token", format!("{symbol} ({token_addr})")),
                (
                    "Balance",
                    format!(
                        "{} {symbol}",
                        amounts::format_units(&balance.to_string(), decimals)
                    ),
                ),
                ("Balance (smallest units)", balance.to_string()),
            ];
            let data = json!({
                "address": owner.to_string(),
                "network": network,
                "token": token_addr.to_string(),
                "symbol": symbol,
                "decimals": decimals,
                "balance": balance.to_string(),
            });
            Ok(CommandOutput::key_value(data, pairs))
        }
    }
}
