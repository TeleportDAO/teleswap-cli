//! `teleswap wrap` — BTC -> teleBTC/token on an EVM chain.
//!
//! Flow: quote → confirm → request unsigned PSBT from the API → verify the
//! PSBT against the quote → sign locally → broadcast. Dry-run modes:
//! `--psbt-only` (print the unsigned PSBT and stop, for external wallets)
//! and `--no-broadcast` (sign, print raw hex, do not send).

use rust_decimal::Decimal;
use serde_json::json;

use super::confirm_or_abort;
use super::quote::{fetch_wrap_quote, wrap_quote_pairs};
use crate::AppContext;
use crate::amounts;
use crate::assets;
use crate::btcwallet::psbt::{WrapPolicy, parse_psbt, sign_and_finalize, validate_wrap_psbt};
use crate::btcwallet::validate_evm_address;

/// Upper bound on an acceptable Bitcoin network fee for a wrap. A wrap is a
/// small (few-input, three-output) transaction, so even in a congested
/// mempool the honest fee is far below this; the cap exists only to stop a
/// compromised API from draining the surplus above the wrap amount into the
/// miner fee. 0.01 BTC.
const MAX_WRAP_FEE_SATS: u64 = 1_000_000;
use crate::errors::{Result, TeleswapError};
use crate::output::{CommandOutput, verbose, warn};
use crate::wallet::require_btc_signer;

pub struct WrapArgs {
    pub amount: String,
    pub to_network: String,
    pub token: Option<String>,
    pub recipient: Option<String>,
    pub min_output: Option<String>,
    pub max_slippage: Option<Decimal>,
    pub fee_rate: Option<u64>,
    pub speed: bool,
    pub change_address: Option<String>,
    pub full_amount: bool,
    pub psbt_only: bool,
    pub no_broadcast: bool,
}

pub async fn execute(ctx: &AppContext, args: WrapArgs) -> Result<CommandOutput> {
    if args.to_network == "ton" {
        return Err(TeleswapError::Validation(
            "wrap execution to TON is not supported by this CLI (quotes only); \
             use an EVM target network"
                .into(),
        ));
    }
    // 1. Resolve the Bitcoin signer.
    let wallet = require_btc_signer(&ctx.key_flags, &ctx.config, ctx.testnet)?;
    let signer = &wallet.signer;

    // 2. Recipient: explicit flag, or the wallet's own EVM address.
    let (recipient, recipient_defaulted) = match &args.recipient {
        Some(r) => (r.clone(), false),
        None => match crate::wallet::resolve_evm_signer(&ctx.key_flags, &ctx.config)? {
            Some(evm) => (evm.address().to_string(), true),
            None => {
                return Err(TeleswapError::Validation(
                    "--recipient is required (no EVM key is configured to default to)".into(),
                ));
            }
        },
    };
    let recipient_addr = validate_evm_address(&recipient)?;
    let change_script = match &args.change_address {
        Some(change) => {
            Some(crate::btcwallet::validate_btc_address(change, ctx.btc_network())?.script_pubkey())
        }
        None => None,
    };

    // 3. Quote and display it.
    let quote =
        fetch_wrap_quote(ctx, &args.amount, &args.to_network, args.token.as_deref()).await?;
    let mut pairs = wrap_quote_pairs(&quote, &args.to_network);
    pairs.insert(0, ("From (Bitcoin)", signer.address.to_string()));
    pairs.insert(
        1,
        (
            "Recipient (EVM)",
            if recipient_defaulted {
                format!("{recipient} (your wallet address)")
            } else {
                recipient.clone()
            },
        ),
    );

    // 4. min output: explicit > slippage-derived > estimate (exact).
    let estimated_out = quote.estimate.output_amount.clone();
    let min_output = match (&args.min_output, &args.max_slippage) {
        (Some(explicit), _) => explicit.clone(),
        (None, Some(slippage)) => {
            let base = estimated_out
                .as_deref()
                .ok_or_else(|| TeleswapError::api("estimate did not include an output amount"))?;
            amounts::apply_slippage(base, *slippage)?
        }
        (None, None) => {
            // Default guard: 0.5% below the estimate.
            let base = estimated_out
                .as_deref()
                .ok_or_else(|| TeleswapError::api("estimate did not include an output amount"))?;
            amounts::apply_slippage(base, Decimal::new(5, 1))?
        }
    };
    pairs.push((
        "Min output (slippage guard)",
        format!(
            "{} {} ({min_output} units)",
            amounts::format_units(&min_output, quote.token.decimals),
            quote.token.symbol
        ),
    ));
    if args.speed {
        // The estimate endpoint takes no speed parameter, so the quote
        // excludes filler fees; warn so the slippage guard can be widened.
        warn(
            "--speed requested: the displayed estimate excludes filler fees; \
             consider a wider --max-slippage or an explicit --min-output",
        );
    }
    if ctx.testnet {
        pairs.push(("Network mode", "TESTNET".into()));
    }

    for (k, v) in &pairs {
        eprintln!("  {k:<28} {v}");
    }

    // 5. Confirm before doing anything else (PSBT building is harmless but
    //    the confirmation covers the whole intent).
    let mode = if args.psbt_only {
        "Build unsigned wrap PSBT"
    } else if args.no_broadcast {
        "Sign wrap transaction (no broadcast)"
    } else {
        "Broadcast Bitcoin wrap transaction"
    };
    confirm_or_abort(ctx, &format!("{mode} for {} BTC", quote.amount_btc))?;

    // 6. Build the unsigned PSBT via the API.
    let client = ctx.teleswap()?;
    let (unsigned, raw_unsigned) = client
        .wrap_unsigned(
            &recipient,
            &quote.amount_btc,
            signer.signer_json(),
            &args.to_network,
            quote.token.contract_address.as_deref(),
            Some(min_output.as_str()),
            Some(args.speed),
            args.change_address.as_deref(),
            args.fee_rate,
            if args.full_amount { Some(true) } else { None },
        )
        .await?;

    let btc_fee = unsigned.fee.map(amounts::sats_to_btc_string);
    verbose(
        ctx.verbose,
        &format!(
            "unsigned tx: {} inputs, {} outputs, fee {:?} sats, possibleTxId {:?}",
            unsigned.inputs.len(),
            unsigned.outputs.len(),
            unsigned.fee,
            unsigned.possible_tx_id
        ),
    );

    // 7. Fail-closed PSBT policy check: the API decides the outputs, so
    //    independently verify the parsed transaction pays the locker exactly
    //    what was approved, returns change to us, commits the mint to our EVM
    //    recipient, and keeps the fee sane — before we ever sign, and even for
    //    --psbt-only (an externally-signed malicious PSBT is just as harmful).
    let mut psbt = parse_psbt(&unsigned.unsigned_transaction)?;
    let policy = WrapPolicy {
        signer,
        change_script,
        amount_sats: amounts::btc_to_sats(amounts::parse_btc(&quote.amount_btc)?)?,
        recipient_evm: recipient_addr.into_array(),
        full_amount: args.full_amount,
        max_fee_sats: MAX_WRAP_FEE_SATS,
    };
    validate_wrap_psbt(&psbt, &policy)?;

    // 8. --psbt-only: print and stop.
    if args.psbt_only {
        let pairs = vec![
            ("PSBT (base64)", unsigned.unsigned_transaction.clone()),
            ("Inputs", unsigned.inputs.len().to_string()),
            (
                "Bitcoin fee",
                btc_fee
                    .clone()
                    .map(|f| format!("{f} BTC"))
                    .unwrap_or_else(|| "-".into()),
            ),
            (
                "Expected txid",
                unsigned
                    .possible_tx_id
                    .clone()
                    .unwrap_or_else(|| "-".into()),
            ),
        ];
        let data = json!({
            "unsigned": raw_unsigned,
            "cli": {
                "mode": "psbt-only",
                "psbt": unsigned.unsigned_transaction,
                "recipient": recipient,
                "network": args.to_network,
            }
        });
        return Ok(CommandOutput::key_value(data, pairs).with_footer(vec![
            "Sign this PSBT with your wallet, then broadcast it yourself.".into(),
            "After broadcast, track it with: teleswap status <txid>".into(),
        ]));
    }

    // 9. Sign locally and sanity-check against the API's prediction.
    let signed = sign_and_finalize(&mut psbt, signer)?;
    if let Some(expected) = &unsigned.possible_tx_id
        && expected != &signed.txid
        && signer.address_type != crate::btcwallet::BtcAddressType::P2pkh
    {
        // For segwit inputs the txid is witness-independent, so a mismatch
        // means we signed something other than what the API described.
        return Err(TeleswapError::Bitcoin(format!(
            "signed txid {} does not match the API's expected txid {expected}; \
             aborting before broadcast",
            signed.txid
        )));
    }
    if let (Some(api_fee), Some(local_fee)) = (unsigned.fee, signed.fee_sats)
        && api_fee != local_fee
    {
        warn(&format!(
            "API-reported fee ({api_fee} sats) differs from locally computed fee \
             ({local_fee} sats)"
        ));
    }

    // 10. --no-broadcast: print raw hex and stop.
    if args.no_broadcast {
        let pairs = vec![
            ("Signed txid", signed.txid.clone()),
            ("Raw transaction hex", signed.raw_hex.clone()),
            ("Virtual size", format!("{} vB", signed.vsize)),
            (
                "Bitcoin fee",
                signed
                    .fee_sats
                    .map(|f| format!("{} BTC", amounts::sats_to_btc_string(f)))
                    .unwrap_or_else(|| "-".into()),
            ),
        ];
        let data = json!({
            "unsigned": raw_unsigned,
            "cli": {
                "mode": "no-broadcast",
                "txid": signed.txid,
                "rawTransaction": signed.raw_hex,
                "vsize": signed.vsize,
            }
        });
        return Ok(CommandOutput::key_value(data, pairs).with_footer(vec![
            "Broadcast yourself, e.g.:".into(),
            format!(
                "  curl -X POST --data-binary '<hex>' {}/tx",
                ctx.btc_api_url
            ),
        ]));
    }

    // 11. Broadcast.
    let btc = ctx.bitcoin()?;
    let txid = btc.broadcast(&signed.raw_hex, &signed.txid).await?;
    let explorer = assets::explorer_tx_url("bitcoin", &txid, ctx.testnet);
    let pairs = vec![
        ("Broadcast", "OK".to_string()),
        ("TxID", txid.clone()),
        ("Explorer", explorer.clone()),
        (
            "Bitcoin fee",
            signed
                .fee_sats
                .map(|f| format!("{} BTC", amounts::sats_to_btc_string(f)))
                .unwrap_or_else(|| "-".into()),
        ),
        ("Recipient", recipient.clone()),
        (
            "Estimated output",
            estimated_out
                .as_deref()
                .map(|o| {
                    format!(
                        "{} {}",
                        amounts::format_units(o, quote.token.decimals),
                        quote.token.symbol
                    )
                })
                .unwrap_or_else(|| "-".into()),
        ),
    ];
    let data = json!({
        "quote": quote.raw,
        "cli": {
            "mode": "broadcast",
            "txid": txid,
            "explorer_url": explorer,
            "recipient": recipient,
            "network": args.to_network,
            "minOutputAmount": min_output,
        }
    });
    Ok(CommandOutput::key_value(data, pairs).with_footer(vec![
        "The wrap completes after 4 Bitcoin confirmations plus teleporter submission \
         (typically 40-60 minutes)."
            .into(),
        format!("Track it with: teleswap status {txid} --watch"),
    ]))
}
