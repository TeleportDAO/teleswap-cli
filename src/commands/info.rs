//! Public-data commands: networks, tokens, price, fees, rpc, contracts,
//! utxos.

use serde_json::{Value, json};

use super::tokens_on_network;
use crate::AppContext;
use crate::amounts;
use crate::assets;
use crate::errors::{Result, TeleswapError};
use crate::output::CommandOutput;

/// `teleswap networks`
pub async fn networks(ctx: &AppContext) -> Result<CommandOutput> {
    let client = ctx.teleswap()?;
    let (nt, raw) = client.network_and_tokens().await?;
    let mut rows = Vec::new();
    for n in &nt.source_networks {
        rows.push(vec![
            n.name.clone(),
            n.title.clone().unwrap_or_default(),
            n.chain_id
                .map(|c| c.to_string())
                .unwrap_or_else(|| "-".into()),
            assets::network_kind(&n.name).to_string(),
            n.status.clone().unwrap_or_default(),
        ]);
    }
    let mut targets = nt.target_networks.clone();
    targets.sort_by(|a, b| a.name.cmp(&b.name));
    for n in &targets {
        rows.push(vec![
            n.name.clone(),
            n.title.clone().unwrap_or_default(),
            n.chain_id
                .map(|c| c.to_string())
                .unwrap_or_else(|| "-".into()),
            assets::network_kind(&n.name).to_string(),
            n.status.clone().unwrap_or_default(),
        ]);
    }
    Ok(CommandOutput::new(
        raw,
        vec!["Name", "Title", "Chain ID", "Type", "Status"],
        rows,
    ))
}

/// `teleswap tokens [--network <net>]`
pub async fn tokens(ctx: &AppContext, network: Option<&str>) -> Result<CommandOutput> {
    let client = ctx.teleswap()?;
    let (nt, _raw) = client.network_and_tokens().await?;
    let mut networks: Vec<String> = match network {
        Some(n) => vec![n.to_string()],
        None => {
            let mut all: Vec<String> = nt.target_networks.iter().map(|n| n.name.clone()).collect();
            all.sort();
            all
        }
    };
    networks.dedup();
    let mut rows = Vec::new();
    let mut json_tokens = Vec::new();
    for net in &networks {
        for t in tokens_on_network(&nt, net) {
            rows.push(vec![
                net.clone(),
                t.symbol.clone().unwrap_or_default(),
                t.name.clone().unwrap_or_default(),
                t.contract_address.clone().unwrap_or_else(|| "-".into()),
                t.decimal
                    .map(|d| d.to_string())
                    .unwrap_or_else(|| "-".into()),
                t.coin
                    .as_ref()
                    .and_then(|c| c.price_usd.clone())
                    .map(|p| format!("${p}"))
                    .unwrap_or_else(|| "-".into()),
            ]);
            json_tokens.push(json!({
                "network": net,
                "symbol": t.symbol,
                "name": t.name,
                "contractAddress": t.contract_address,
                "decimals": t.decimal,
                "priceUSD": t.coin.as_ref().and_then(|c| c.price_usd.clone()),
            }));
        }
    }
    if rows.is_empty() && network.is_some() {
        return Err(TeleswapError::Validation(format!(
            "no tokens found for network {:?}; run `teleswap networks` for the list",
            network.unwrap_or_default()
        )));
    }
    Ok(CommandOutput::new(
        json!({"tokens": json_tokens}),
        vec![
            "Network",
            "Symbol",
            "Name",
            "Contract",
            "Decimals",
            "Price (USD)",
        ],
        rows,
    ))
}

/// `teleswap price [SYMBOL...]` — asset prices from the token list.
pub async fn price(ctx: &AppContext, symbols: &[String]) -> Result<CommandOutput> {
    let client = ctx.teleswap()?;
    let (nt, _raw) = client.network_and_tokens().await?;
    // Collect unique coins and remember which token symbols map to them.
    let mut coins: std::collections::BTreeMap<String, (String, Option<String>)> =
        std::collections::BTreeMap::new();
    let mut symbol_to_coin: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    for pair in &nt.pairs {
        for token in [&pair.source_token, &pair.target_token]
            .into_iter()
            .flatten()
        {
            let Some(coin) = &token.coin else { continue };
            let Some(slug) = &coin.slug else { continue };
            coins.entry(slug.clone()).or_insert((
                coin.title.clone().unwrap_or_default(),
                coin.price_usd.clone(),
            ));
            if let Some(sym) = &token.symbol {
                symbol_to_coin.insert(sym.to_uppercase(), slug.clone());
            }
        }
    }
    let wanted: Vec<String> = if symbols.is_empty() {
        vec!["BTC".to_string()]
    } else if symbols.len() == 1 && symbols[0].eq_ignore_ascii_case("all") {
        coins.keys().cloned().collect()
    } else {
        symbols.to_vec()
    };
    let mut rows = Vec::new();
    let mut out = Vec::new();
    for want in &wanted {
        let upper = want.to_uppercase();
        let slug = if coins.contains_key(&upper) {
            Some(upper.clone())
        } else {
            symbol_to_coin.get(&upper).cloned()
        };
        match slug.and_then(|sl| coins.get(&sl).map(|c| (sl, c.clone()))) {
            Some((slug, (title, price))) => {
                rows.push(vec![
                    slug.clone(),
                    title.clone(),
                    price
                        .clone()
                        .map(|p| format!("${p}"))
                        .unwrap_or_else(|| "-".into()),
                ]);
                out.push(json!({"symbol": slug, "title": title, "priceUSD": price}));
            }
            None => {
                return Err(TeleswapError::Validation(format!(
                    "unknown asset {want:?}; known: {}",
                    coins.keys().cloned().collect::<Vec<_>>().join(", ")
                )));
            }
        }
    }
    Ok(CommandOutput::new(
        json!({"prices": out}),
        vec!["Asset", "Name", "Price (USD)"],
        rows,
    ))
}

/// `teleswap fees --network <net>`
pub async fn fees(ctx: &AppContext, network: &str) -> Result<CommandOutput> {
    let client = ctx.teleswap()?;
    let raw = client.fee_params(network).await?;

    // Some networks answer 200 with a bare {"message": ...} body instead of
    // fee parameters (observed for cross-chain networks like ethereum).
    if let Some(msg) = raw.get("message").and_then(Value::as_str) {
        return Err(TeleswapError::Api {
            message: format!(
                "no fee parameters for {network}: {msg}. Fee parameters exist for \
                 base networks (polygon, bsc, ton, ...); cross-chain networks \
                 route through a base network"
            ),
            status: None,
            retryable: false,
            suggestion: Some("try `teleswap fees --network polygon`".into()),
        });
    }

    // Numeric fields arrive as numbers or as numeric strings depending on
    // the network (TON uses strings, and some values can be "NaN").
    let num = |key: &str| -> Option<f64> {
        let v = raw.get(key)?;
        v.as_f64()
            .or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
            .filter(|f| f.is_finite())
    };
    let int = |key: &str| -> Option<u128> {
        let v = raw.get(key)?;
        v.as_u64()
            .map(u128::from)
            .or_else(|| v.as_str().and_then(|s| s.parse::<u128>().ok()))
    };
    let mut pairs: Vec<(&str, String)> = Vec::new();
    if let Some(wei) = int("gasPrice") {
        pairs.push(("Gas price", format!("{} gwei", wei / 1_000_000_000)));
    }
    if let Some(v) = int("gasUsedWrap") {
        pairs.push(("Gas used (wrap)", v.to_string()));
    }
    if let Some(v) = int("gasUsedWrapAndSwap") {
        pairs.push(("Gas used (wrap+swap)", v.to_string()));
    }
    if let Some(wei) = int("wrapNetworkFeeWei") {
        pairs.push((
            "Wrap network fee (native)",
            format!(
                "{} (wei: {wei})",
                amounts::format_units(&wei.to_string(), 18)
            ),
        ));
    }
    // TON gas fees are denominated in nanotons (9 decimals).
    if let Some(v) = int("wrapTonGasFee") {
        pairs.push((
            "Wrap gas fee (TON)",
            format!("{} TON", amounts::format_units(&v.to_string(), 9)),
        ));
    }
    if let Some(v) = int("unwrapTonGasFee") {
        pairs.push((
            "Unwrap gas fee (TON)",
            format!("{} TON", amounts::format_units(&v.to_string(), 9)),
        ));
    }
    let mut pct_row = |label: &'static str, key: &str| {
        if let Some(p) = num(key) {
            pairs.push((label, format!("{p}%")));
        }
    };
    pct_row("Locker fee", "lockerPercentageFee");
    pct_row("Protocol fee", "protocolPercentageFee");
    pct_row("Protocol fee (swap)", "protocolPercentageFeeCCExchange");
    pct_row("Protocol fee (unwrap)", "protocolPercentageFeeCCBurn");
    pct_row("Protocol fee (transfer)", "protocolPercentageFeeCCTransfer");
    let mut sat_row = |label: &'static str, key: &str| {
        if let Some(v) = int(key)
            && let Ok(sats) = u64::try_from(v)
        {
            pairs.push((
                label,
                format!("{sats} sats ({} BTC)", amounts::sats_to_btc_string(sats)),
            ));
        }
    };
    sat_row("Unwrap Bitcoin-side fee", "burnBitcoinFeeSatoshi");
    sat_row("Unwrap network fee", "unwrapNetworkFeeSatoshi");
    if let Some(v) = raw
        .get("unwrapMinimumReceiveAmount")
        .and_then(Value::as_str)
    {
        pairs.push(("Unwrap minimum receive", format!("{v} BTC")));
    }
    if let Some(v) = raw.get("nativeTokenBTCRate").and_then(Value::as_str) {
        pairs.push(("Native token / BTC rate", v.to_string()));
    }
    if pairs.is_empty() {
        return Err(TeleswapError::api(format!(
            "fee-params response for {network} had no recognizable fields; \
             base networks (polygon, bsc, ton) publish fee parameters"
        )));
    }
    Ok(CommandOutput::key_value(raw, pairs))
}

/// `teleswap utxos <BTC_ADDRESS>`
pub async fn utxos(ctx: &AppContext, address: &str) -> Result<CommandOutput> {
    crate::btcwallet::validate_btc_address(address, ctx.btc_network())?;
    let client = ctx.teleswap()?;
    let (utxos, raw) = client.utxos(address).await?;
    let total: u64 = utxos.iter().map(|u| u.value).sum();
    let rows = utxos
        .iter()
        .map(|u| {
            vec![
                u.tx_id.clone(),
                u.index.to_string(),
                format!("{} BTC", amounts::sats_to_btc_string(u.value)),
                u.value.to_string(),
            ]
        })
        .collect();
    Ok(CommandOutput::new(
        json!({"utxos": raw, "cli": {"count": utxos.len(), "total_sats": total,
              "total_btc": amounts::sats_to_btc_string(total)}}),
        vec!["TxID", "Index", "Value", "Sats"],
        rows,
    )
    .with_footer(vec![format!(
        "{} UTXOs, total {} BTC",
        utxos.len(),
        amounts::sats_to_btc_string(total)
    )]))
}

/// `teleswap rpc`
pub async fn rpc(ctx: &AppContext) -> Result<CommandOutput> {
    let client = ctx.teleswap()?;
    let raw = client.evm_rpcs().await?;
    let mut rows: Vec<Vec<String>> = raw
        .as_object()
        .map(|m| {
            m.iter()
                .map(|(net, url)| vec![net.clone(), url.as_str().unwrap_or("-").to_string()])
                .collect()
        })
        .unwrap_or_default();
    rows.sort();
    Ok(CommandOutput::new(raw, vec!["Network", "RPC URL"], rows))
}

/// `teleswap contracts [--network <net>]` — vendored addresses.
pub fn contracts(ctx: &AppContext, network: Option<&str>) -> Result<CommandOutput> {
    let env = if ctx.testnet { "testnet" } else { "mainnet" };
    let vendored = assets::contracts();
    let mut rows = Vec::new();
    let mut push_section = |section: &str, label: &str| {
        if let Some(nets) = vendored[section].as_object() {
            for (net, by_env) in nets {
                if let Some(filter) = network
                    && filter != net
                {
                    continue;
                }
                if let Some(contracts) = by_env[env].as_object() {
                    for (name, addr) in contracts {
                        let addr = addr.as_str().unwrap_or_default();
                        if addr.is_empty() {
                            continue;
                        }
                        rows.push(vec![
                            net.clone(),
                            format!("{label}{name}"),
                            addr.to_string(),
                        ]);
                    }
                }
            }
        }
    };
    push_section("contracts", "");
    push_section("connectors", "");
    rows.sort();
    if rows.is_empty() {
        return Err(TeleswapError::Validation(format!(
            "no vendored {env} contracts for network {:?}; try `teleswap contracts`",
            network.unwrap_or("<all>")
        )));
    }
    Ok(CommandOutput::new(
        json!({"environment": env, "source": vendored["source"],
               "contracts": vendored["contracts"], "connectors": vendored["connectors"]}),
        vec!["Network", "Contract", "Address"],
        rows,
    )
    .with_footer(vec![
        "Note: execution always uses the contract address returned by the live API; \
         these vendored addresses are for reference and validation."
            .to_string(),
    ]))
}
