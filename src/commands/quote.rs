//! Quote commands: `quote wrap` (BTC -> token) and `quote unwrap`
//! (token -> BTC). The same fetch/display path is reused by the executing
//! `wrap` / `unwrap` commands so what you confirm is what was quoted.

use serde_json::{Value, json};

use super::{ResolvedToken, resolve_token};
use crate::AppContext;
use crate::amounts;
use crate::api::models::{TeleswapFee, UnwrapEstimate, WrapEstimate};
use crate::errors::{Result, TeleswapError};
use crate::output::CommandOutput;

/// Everything needed to display (and later execute) a wrap.
pub(crate) struct WrapQuote {
    pub estimate: WrapEstimate,
    pub raw: Value,
    pub token: ResolvedToken,
    pub amount_btc: String,
}

/// Everything needed to display (and later execute) an unwrap.
pub(crate) struct UnwrapQuote {
    pub estimate: UnwrapEstimate,
    pub raw: Value,
    pub token: ResolvedToken,
    /// Input amount in smallest units, as sent to the API.
    pub input_amount: String,
    pub exchange_info: Value,
}

pub(crate) async fn fetch_wrap_quote(
    ctx: &AppContext,
    amount: &str,
    to_network: &str,
    token: Option<&str>,
) -> Result<WrapQuote> {
    let amount_btc = amounts::format_decimal(amounts::parse_btc(amount)?);
    let client = ctx.teleswap()?;
    let (nt, _) = client.network_and_tokens().await?;
    let resolved = resolve_token(&nt, to_network, token, false)?;
    let (estimate, raw) = client
        .wrap_estimate(
            &amount_btc,
            to_network,
            resolved.contract_address.as_deref(),
        )
        .await?;
    check_minimum(&amount_btc, estimate.min_input_amount_btc.as_deref())?;
    Ok(WrapQuote {
        estimate,
        raw,
        token: resolved,
        amount_btc,
    })
}

pub(crate) async fn fetch_unwrap_quote(
    ctx: &AppContext,
    amount: &str,
    from_network: &str,
    token: Option<&str>,
    raw_units: bool,
    fixed_output: bool,
) -> Result<UnwrapQuote> {
    let client = ctx.teleswap()?;
    let (nt, _) = client.network_and_tokens().await?;
    let resolved = resolve_token(&nt, from_network, token, raw_units)?;
    let input_amount = if raw_units {
        amounts::parse_raw_units(amount)?.to_string()
    } else {
        amounts::parse_token_amount(amount, resolved.decimals)?.to_string()
    };
    let mut exchange_info = json!({
        "inputAmount": input_amount,
        "isFixedToken": !fixed_output,
    });
    if let Some(ref addr) = resolved.contract_address {
        exchange_info["inputToken"] = json!(addr);
    }
    let (estimate, raw) = client
        .unwrap_estimate(exchange_info.clone(), from_network)
        .await?;
    Ok(UnwrapQuote {
        estimate,
        raw,
        token: resolved,
        input_amount,
        exchange_info,
    })
}

fn check_minimum(amount_btc: &str, min: Option<&str>) -> Result<()> {
    let (Ok(amount), Some(Ok(min_val))) = (
        amount_btc.parse::<rust_decimal::Decimal>(),
        min.map(|m| m.parse::<rust_decimal::Decimal>()),
    ) else {
        return Ok(());
    };
    if amount < min_val {
        return Err(TeleswapError::Validation(format!(
            "amount {amount_btc} BTC is below the protocol minimum of {} BTC",
            min.unwrap_or("?")
        )));
    }
    Ok(())
}

pub(crate) fn fee_rows(fee: Option<&TeleswapFee>) -> Vec<(&'static str, String)> {
    let Some(fee) = fee else { return Vec::new() };
    let mut rows = Vec::new();
    let mut push = |label: &'static str, v: &Option<String>| {
        if let Some(v) = v {
            rows.push((label, format!("{v} BTC")));
        }
    };
    push("Fee: network", &fee.network_fee_btc);
    push("Fee: locker", &fee.locker_fee_btc);
    push("Fee: protocol", &fee.protocol_fee_btc);
    push("Fee: third-party", &fee.third_party_fee_btc);
    if fee.filler_fee_btc.as_deref().is_some_and(|f| f != "0") {
        push("Fee: filler", &fee.filler_fee_btc);
    }
    push("Fee: TOTAL", &fee.total_fee_btc);
    rows
}

pub(crate) fn wrap_quote_pairs(q: &WrapQuote, to_network: &str) -> Vec<(&'static str, String)> {
    let mut pairs: Vec<(&'static str, String)> = vec![
        (
            "Direction",
            format!("BTC (bitcoin) → {} ({to_network})", q.token.symbol),
        ),
        ("Input", format!("{} BTC", q.amount_btc)),
    ];
    if let Some(out) = &q.estimate.output_amount {
        let human = amounts::format_units(out, q.token.decimals);
        pairs.push(("Estimated output", format!("{human} {}", q.token.symbol)));
        pairs.push(("Output (smallest units)", out.clone()));
    }
    if let Some(min) = &q.estimate.min_input_amount_btc {
        pairs.push(("Protocol minimum", format!("{min} BTC")));
    }
    if let Some(chain) = &q.estimate.intermediary_chain_name {
        pairs.push(("Route", format!("cross-chain via {chain} (Across bridge)")));
    }
    if let Some(ex) = &q.estimate.internal_exchange
        && let Some(path) = &ex.path
    {
        pairs.push(("Exchange path", path.clone()));
    }
    if let Some(bridge) = &q.estimate.internal_bridge {
        if let Some(path) = &bridge.path {
            pairs.push(("Bridge path", path.clone()));
        }
        if let Some(fee) = &bridge.fee {
            pairs.push(("Bridge fee (smallest units)", fee.clone()));
        }
    }
    pairs.extend(fee_rows(q.estimate.teleswap_fee.as_ref()));
    pairs
}

pub(crate) fn unwrap_quote_pairs(
    q: &UnwrapQuote,
    from_network: &str,
) -> Vec<(&'static str, String)> {
    let human_in = amounts::format_units(&q.input_amount, q.token.decimals);
    let mut pairs: Vec<(&'static str, String)> = vec![
        (
            "Direction",
            format!("{} ({from_network}) → BTC (bitcoin)", q.token.symbol),
        ),
        ("Input", format!("{human_in} {}", q.token.symbol)),
        ("Input (smallest units)", q.input_amount.clone()),
    ];
    if let Some(out) = &q.estimate.output_amount_btc {
        pairs.push(("Estimated output", format!("{out} BTC")));
    }
    if let Some(min) = &q.estimate.min_input_amount_btc {
        pairs.push(("Protocol minimum output", format!("{min} BTC")));
    }
    if let Some(ex) = &q.estimate.internal_exchange
        && let Some(path) = &ex.path
    {
        pairs.push(("Exchange path", path.clone()));
    }
    pairs.extend(fee_rows(q.estimate.teleswap_fee.as_ref()));
    pairs
}

/// `teleswap quote wrap --amount <BTC> --to <net> [--token <t>]`
pub async fn quote_wrap(
    ctx: &AppContext,
    amount: &str,
    to_network: &str,
    token: Option<&str>,
) -> Result<CommandOutput> {
    let q = fetch_wrap_quote(ctx, amount, to_network, token).await?;
    let pairs = wrap_quote_pairs(&q, to_network);
    let mut data = q.raw.clone();
    if let Some(obj) = data.as_object_mut() {
        obj.insert(
            "cli".into(),
            json!({
                "direction": "wrap",
                "network": to_network,
                "token": q.token.symbol,
                "tokenAddress": q.token.contract_address,
                "tokenDecimals": q.token.decimals,
                "outputAmountFormatted": q.estimate.output_amount.as_ref()
                    .map(|o| amounts::format_units(o, q.token.decimals)),
            }),
        );
    }
    Ok(CommandOutput::key_value(data, pairs))
}

/// `teleswap quote unwrap --amount <AMT> --from <net> [--token <t>]`
pub async fn quote_unwrap(
    ctx: &AppContext,
    amount: &str,
    from_network: &str,
    token: Option<&str>,
    raw_units: bool,
    fixed_output: bool,
) -> Result<CommandOutput> {
    let q = fetch_unwrap_quote(ctx, amount, from_network, token, raw_units, fixed_output).await?;
    let pairs = unwrap_quote_pairs(&q, from_network);
    let mut data = q.raw.clone();
    if let Some(obj) = data.as_object_mut() {
        obj.insert(
            "cli".into(),
            json!({
                "direction": "unwrap",
                "network": from_network,
                "token": q.token.symbol,
                "tokenAddress": q.token.contract_address,
                "tokenDecimals": q.token.decimals,
                "inputAmountFormatted": amounts::format_units(&q.input_amount, q.token.decimals),
            }),
        );
    }
    Ok(CommandOutput::key_value(data, pairs))
}
