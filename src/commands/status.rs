//! Request lifecycle commands: `status`, `history`, `waiting`.

use serde_json::{Value, json};

use crate::AppContext;
use crate::amounts;
use crate::api::models::TeleportRequest;
use crate::assets;
use crate::errors::{Result, TeleswapError};
use crate::output::{CommandOutput, verbose};

fn format_token_amount(
    amount: &Option<String>,
    token: &Option<crate::api::models::TokenInfo>,
) -> String {
    let Some(amount) = amount else {
        return "-".into();
    };
    let decimals = token.as_ref().and_then(|t| t.decimal);
    let symbol = token
        .as_ref()
        .and_then(|t| t.symbol.clone())
        .unwrap_or_default();
    match decimals {
        Some(d) => format!("{} {symbol}", amounts::format_units(amount, d)),
        None => format!("{amount} {symbol}"),
    }
}

pub(crate) fn request_pairs(req: &TeleportRequest, testnet: bool) -> Vec<(&'static str, String)> {
    let mut pairs: Vec<(&'static str, String)> = Vec::new();
    let mut push = |k: &'static str, v: Option<String>| {
        if let Some(v) = v {
            pairs.push((k, v));
        }
    };
    push("Request ID", req.id.clone());
    push("Type", req.request_type.clone());
    push("State", req.state.clone());
    push("Status", req.status.clone());
    push(
        "From",
        Some(format!(
            "{} ({})",
            req.from_address.clone().unwrap_or_else(|| "-".into()),
            req.from_network
                .as_ref()
                .map(|n| n.name.clone())
                .unwrap_or_else(|| "?".into())
        )),
    );
    push(
        "To",
        Some(format!(
            "{} ({})",
            req.to_address.clone().unwrap_or_else(|| "-".into()),
            req.to_network
                .as_ref()
                .map(|n| n.name.clone())
                .unwrap_or_else(|| "?".into())
        )),
    );
    push(
        "Input",
        Some(format_token_amount(
            &req.input_token_amount,
            &req.input_token,
        )),
    );
    if let Some(usd) = &req.input_token_amount_usd {
        push("Input (USD)", Some(format!("${usd}")));
    }
    push(
        "Output",
        Some(format_token_amount(
            &req.output_token_amount,
            &req.output_token,
        )),
    );
    if let Some(usd) = &req.output_token_amount_usd {
        push("Output (USD)", Some(format!("${usd}")));
    }
    // Fees are denominated in the input token's smallest units.
    if let Some(total) = &req.total_fee {
        push(
            "Total fee",
            Some(format_token_amount(&Some(total.clone()), &req.input_token)),
        );
    }
    if let (Some(src), Some(net)) = (&req.source_transaction, &req.from_network)
        && let Some(txid) = &src.tx_id
    {
        push("Source tx", Some(txid.clone()));
        push(
            "Source explorer",
            Some(assets::explorer_tx_url(&net.name, txid, testnet)),
        );
    }
    if let Some(event) = &req.target_event
        && let Some(tx) = &event.target_transaction
        && let Some(txid) = &tx.tx_id
    {
        push("Target tx", Some(txid.clone()));
        if let Some(net) = &req.to_network {
            push(
                "Target explorer",
                Some(assets::explorer_tx_url(&net.name, txid, testnet)),
            );
        }
    }
    push("Created", req.created_at.clone());
    push("Updated", req.updated_at.clone());
    pairs
}

async fn fetch_status(
    ctx: &AppContext,
    txid: &str,
) -> Result<(Option<TeleportRequest>, Value, bool)> {
    let client = ctx.teleswap()?;
    let (req, raw) = client.request_by_tx(txid).await?;
    if let Some(req) = req {
        return Ok((Some(req), raw, false));
    }
    // Not found as a tracked request: check the waiting queue.
    let (waiting, raw_waiting) = client.waiting_by_tx(txid).await?;
    Ok((waiting, raw_waiting, true))
}

/// `teleswap status <TXID> [--watch] [--interval N]`
pub async fn status(
    ctx: &AppContext,
    txid: &str,
    watch: bool,
    interval_secs: u64,
) -> Result<CommandOutput> {
    let txid = txid.trim();
    if txid.is_empty() {
        return Err(TeleswapError::Validation("txid must not be empty".into()));
    }
    let interval = interval_secs.max(5);
    loop {
        let (req, raw, from_waiting) = fetch_status(ctx, txid).await?;
        let Some(req) = req else {
            if watch {
                verbose(
                    ctx.verbose,
                    &format!("request not indexed yet; polling again in {interval}s"),
                );
                tokio::time::sleep(std::time::Duration::from_secs(interval)).await;
                continue;
            }
            return Err(TeleswapError::api(format!(
                "no TeleSwap request found for transaction {txid}. New transactions can \
                 take a few minutes to be indexed; try again shortly or use --watch"
            )));
        };
        let pending = req.state.as_deref() == Some("Pending") || req.state.is_none();
        if watch && pending {
            eprintln!(
                "[watch] state={} status={} — next poll in {interval}s",
                req.state.clone().unwrap_or_else(|| "?".into()),
                req.status.clone().unwrap_or_else(|| "?".into()),
            );
            tokio::time::sleep(std::time::Duration::from_secs(interval)).await;
            continue;
        }
        let mut pairs = request_pairs(&req, ctx.testnet);
        if from_waiting {
            pairs.insert(0, ("Queue", "waiting (not yet finalized)".to_string()));
        }
        let data = json!({
            "request": raw,
            "cli": { "queriedTxId": txid, "fromWaitingQueue": from_waiting }
        });
        return Ok(CommandOutput::key_value(data, pairs));
    }
}

fn validate_date(label: &str, v: &str) -> Result<String> {
    // Accept YYYY-MM-DD or full RFC3339 and pass UTC ISO8601 to the API.
    parse_iso_to_utc(v).ok_or_else(|| {
        TeleswapError::Validation(format!("{label} must be YYYY-MM-DD or RFC3339, got {v:?}"))
    })
}

/// Parse `YYYY-MM-DD` or RFC3339 (`YYYY-MM-DDTHH:MM:SS[.frac][Z|±HH:MM]`)
/// and render it as UTC `YYYY-MM-DDTHH:MM:SS.mmmZ`. Hand-rolled so the CLI
/// needs no date-time crate for its only two date inputs.
fn parse_iso_to_utc(v: &str) -> Option<String> {
    if !v.is_ascii() || v.len() < 10 {
        return None;
    }
    let b = v.as_bytes();
    let num = |s: &str| s.parse::<i64>().ok();
    if b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let (year, month, day) = (num(&v[0..4])?, num(&v[5..7])?, num(&v[8..10])?);
    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return None;
    }
    if v.len() == 10 {
        return Some(format!("{year:04}-{month:02}-{day:02}T00:00:00.000Z"));
    }

    if b[10] != b'T' && b[10] != b't' && b[10] != b' ' {
        return None;
    }
    let time = &v[11..];
    let tb = time.as_bytes();
    if time.len() < 8 || tb[2] != b':' || tb[5] != b':' {
        return None;
    }
    let (hour, minute) = (num(&time[0..2])?, num(&time[3..5])?);
    // Fold a leap second into :59 rather than rejecting it.
    let second = num(&time[6..8])?.min(59);
    if hour > 23 || minute > 59 {
        return None;
    }

    let mut idx = 8;
    let mut millis = 0i64;
    if tb.get(idx) == Some(&b'.') {
        let frac_start = idx + 1;
        let mut frac_end = frac_start;
        while frac_end < time.len() && tb[frac_end].is_ascii_digit() {
            frac_end += 1;
        }
        if frac_end == frac_start {
            return None;
        }
        let frac = &time[frac_start..frac_end];
        millis = num(&format!("{:0<3}", &frac[..frac.len().min(3)]))?;
        idx = frac_end;
    }

    let offset_secs: i64 = match tb.get(idx) {
        Some(b'Z' | b'z') if idx + 1 == time.len() => 0,
        Some(sign @ (b'+' | b'-')) => {
            let off = &time[idx + 1..];
            if off.len() != 5 || off.as_bytes()[2] != b':' {
                return None;
            }
            let (oh, om) = (num(&off[0..2])?, num(&off[3..5])?);
            if oh > 23 || om > 59 {
                return None;
            }
            let secs = oh * 3600 + om * 60;
            if *sign == b'+' { secs } else { -secs }
        }
        _ => return None,
    };

    let epoch = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second
        - offset_secs;
    let (y, mo, d) = civil_from_days(epoch.div_euclid(86_400));
    let tod = epoch.rem_euclid(86_400);
    Some(format!(
        "{y:04}-{mo:02}-{d:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        tod / 3600,
        (tod % 3600) / 60,
        tod % 60
    ))
}

fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
    }
}

// Civil-date <-> epoch-day conversions (Howard Hinnant's algorithms).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// `teleswap history <ADDRESS>... [filters]`
#[allow(clippy::too_many_arguments)]
pub async fn history(
    ctx: &AppContext,
    addresses: &[String],
    request_type: Option<&str>,
    network: Option<&str>,
    filter: Option<&str>,
    token_type: Option<&str>,
    from_date: Option<&str>,
    to_date: Option<&str>,
    limit: Option<u32>,
    offset: Option<u32>,
    order: Option<&str>,
) -> Result<CommandOutput> {
    if addresses.is_empty() {
        return Err(TeleswapError::Validation(
            "at least one address is required".into(),
        ));
    }
    if let Some(f) = filter
        && !["all", "done", "pending"].contains(&f)
    {
        return Err(TeleswapError::Validation(format!(
            "--filter must be all, done or pending, got {f:?}"
        )));
    }
    if let Some(o) = order
        && !["asc", "desc"].contains(&o)
    {
        return Err(TeleswapError::Validation(format!(
            "--order must be asc or desc, got {o:?}"
        )));
    }
    let from_date = from_date
        .map(|d| validate_date("--from-date", d))
        .transpose()?;
    let to_date = to_date.map(|d| validate_date("--to-date", d)).transpose()?;
    let client = ctx.teleswap()?;
    let (requests, raw) = client
        .requests(
            addresses,
            filter,
            request_type,
            network,
            token_type,
            from_date.as_deref(),
            to_date.as_deref(),
            limit,
            offset,
            order,
        )
        .await?;
    let rows = requests
        .iter()
        .map(|r| {
            vec![
                r.created_at
                    .as_deref()
                    .map(|s| s.split('.').next().unwrap_or(s).replace('T', " "))
                    .unwrap_or_else(|| "-".into()),
                r.request_type.clone().unwrap_or_default(),
                format!(
                    "{}→{}",
                    r.from_network
                        .as_ref()
                        .map(|n| n.name.as_str())
                        .unwrap_or("?"),
                    r.to_network
                        .as_ref()
                        .map(|n| n.name.as_str())
                        .unwrap_or("?"),
                ),
                format_token_amount(&r.input_token_amount, &r.input_token),
                format_token_amount(&r.output_token_amount, &r.output_token),
                r.state.clone().unwrap_or_default(),
                r.status.clone().unwrap_or_default(),
                r.source_transaction
                    .as_ref()
                    .and_then(|t| t.tx_id.clone())
                    .unwrap_or_else(|| "-".into()),
            ]
        })
        .collect();
    let total = raw.get("total").cloned().unwrap_or(Value::Null);
    Ok(CommandOutput::new(
        raw,
        vec![
            "Created",
            "Type",
            "Route",
            "Input",
            "Output",
            "State",
            "Status",
            "Source TxID",
        ],
        rows,
    )
    .with_footer(match total {
        Value::Number(t) => vec![format!("Total matching requests: {t}")],
        _ => vec![],
    }))
}

/// `teleswap waiting <EVM_ADDRESS>`
pub async fn waiting(
    ctx: &AppContext,
    address: &str,
    limit: Option<u32>,
    offset: Option<u32>,
) -> Result<CommandOutput> {
    crate::btcwallet::validate_evm_address(address)?;
    let client = ctx.teleswap()?;
    let raw = client.waiting_requests(address, limit, offset).await?;
    let items = raw
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .or_else(|| raw.as_array().cloned())
        .unwrap_or_default();
    let rows: Vec<Vec<String>> = items
        .iter()
        .map(|item| {
            // Waiting entries are raw request-ish objects; render defensively.
            vec![
                super::s(item, "type"),
                super::s(item, "status"),
                super::s(item, "createdAt"),
                item.get("sourceTransaction")
                    .map(|t| super::s(t, "txId"))
                    .unwrap_or_else(|| "-".into()),
            ]
        })
        .collect();
    Ok(CommandOutput::new(
        raw,
        vec!["Type", "Status", "Created", "Source TxID"],
        rows,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_validation_accepts_both_forms() {
        assert_eq!(
            validate_date("--from-date", "2026-07-01").unwrap(),
            "2026-07-01T00:00:00.000Z"
        );
        assert_eq!(
            validate_date("--from-date", "2026-07-01T12:30:00Z").unwrap(),
            "2026-07-01T12:30:00.000Z"
        );
        assert!(validate_date("--from-date", "01/07/2026").is_err());
        assert!(validate_date("--from-date", "yesterday").is_err());
    }

    #[test]
    fn date_validation_normalizes_offsets_and_fractions() {
        // Offset conversion, including a day rollover.
        assert_eq!(
            validate_date("--from-date", "2026-07-01T23:30:00+02:00").unwrap(),
            "2026-07-01T21:30:00.000Z"
        );
        assert_eq!(
            validate_date("--from-date", "2026-01-01T00:30:00+02:00").unwrap(),
            "2025-12-31T22:30:00.000Z"
        );
        assert_eq!(
            validate_date("--from-date", "2026-07-01T12:30:00.5Z").unwrap(),
            "2026-07-01T12:30:00.500Z"
        );
        assert_eq!(
            validate_date("--from-date", "2026-07-01T12:30:00.123456Z").unwrap(),
            "2026-07-01T12:30:00.123Z"
        );
        // Leap day valid only in leap years.
        assert!(validate_date("--from-date", "2028-02-29").is_ok());
        assert!(validate_date("--from-date", "2026-02-29").is_err());
        // Missing/garbled offsets rejected.
        assert!(validate_date("--from-date", "2026-07-01T12:30:00").is_err());
        assert!(validate_date("--from-date", "2026-07-01T12:30:00+2:00").is_err());
    }
}
