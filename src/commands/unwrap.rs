//! `teleswap unwrap` — ERC-20/native token -> BTC.
//!
//! Flow: quote → confirm → fetch contract-call inputs from the API →
//! (if needed) ERC-20 approval → dyn-abi-encode the call → submit with the
//! API-provided `value` attached. `--inputs-only` prints the raw call spec
//! and stops (for external signers / multisigs).

use alloy::primitives::{Address, U256};
use serde_json::json;

use super::confirm_or_abort;
use super::quote::{fetch_unwrap_quote, unwrap_quote_pairs};
use crate::AppContext;
use crate::amounts;
use crate::assets;
use crate::btcwallet::validate_btc_address;
use crate::errors::{Result, TeleswapError};
use crate::evm::{self, GasOverrides, encode};
use crate::output::{CommandOutput, verbose};
use crate::wallet::require_evm_signer;

pub struct UnwrapArgs {
    pub amount: String,
    pub from_network: String,
    pub token: Option<String>,
    pub btc_address: Option<String>,
    pub min_btc: Option<String>,
    pub raw_units: bool,
    pub fixed_output: bool,
    pub inputs_only: bool,
    pub no_approve: bool,
    pub gas_limit: Option<u64>,
    pub max_fee_per_gas: Option<u128>,
    pub max_priority_fee_per_gas: Option<u128>,
}

pub async fn execute(ctx: &AppContext, args: UnwrapArgs) -> Result<CommandOutput> {
    if args.from_network == "ton" {
        return Err(TeleswapError::Validation(
            "unwrap execution from TON is not supported by this CLI (quotes only); \
             use an EVM source network"
                .into(),
        ));
    }

    // 1. Destination BTC address: explicit flag, or the wallet's own.
    let (btc_address, btc_defaulted) = match &args.btc_address {
        Some(a) => (a.clone(), false),
        None => {
            match crate::wallet::resolve_btc_signer(&ctx.key_flags, &ctx.config, ctx.testnet)? {
                Some(w) => (w.signer.address.to_string(), true),
                None => {
                    return Err(TeleswapError::Validation(
                        "--btc-address is required (no Bitcoin key is configured to default to)"
                            .into(),
                    ));
                }
            }
        }
    };
    validate_btc_address(&btc_address, ctx.btc_network())?;

    // 2. Quote and display.
    let quote = fetch_unwrap_quote(
        ctx,
        &args.amount,
        &args.from_network,
        args.token.as_deref(),
        args.raw_units,
        args.fixed_output,
    )
    .await?;
    let min_btc = match &args.min_btc {
        Some(m) => Some(amounts::format_decimal(amounts::parse_btc(m)?)),
        None => None,
    };

    // 3. Contract-call inputs from the API.
    let client = ctx.teleswap()?;
    let (inputs, raw_inputs) = client
        .unwrap_inputs(
            quote.exchange_info.clone(),
            &btc_address,
            &args.from_network,
            min_btc.as_deref(),
        )
        .await?;
    let call_value = U256::from_str_radix(inputs.inputs.value.as_deref().unwrap_or("0"), 10)
        .map_err(|_| TeleswapError::Parse("invalid value field from API".into()))?;
    let input_amount_units = U256::from_str_radix(&quote.input_amount, 10)
        .map_err(|_| TeleswapError::Parse("invalid input amount".into()))?;

    let mut pairs = unwrap_quote_pairs(&quote, &args.from_network);
    pairs.insert(
        0,
        (
            "BTC destination",
            if btc_defaulted {
                format!("{btc_address} (your wallet address)")
            } else {
                btc_address.clone()
            },
        ),
    );
    pairs.push(("Contract", inputs.contract_address.clone()));
    pairs.push(("Method", inputs.method.clone()));
    if let Some(locker) = &inputs.locker
        && let Some(addr) = &locker.source_address
    {
        pairs.push(("Assigned locker", addr.clone()));
    }
    if !call_value.is_zero() {
        pairs.push((
            "Native value attached",
            format!(
                "{} (wei: {call_value})",
                amounts::format_units(&call_value.to_string(), 18)
            ),
        ));
    }
    if let Some(m) = &min_btc {
        pairs.push(("Min BTC out (guard)", format!("{m} BTC")));
    }
    if ctx.testnet {
        pairs.push(("Network mode", "TESTNET".into()));
    }

    // 4. --inputs-only: print the raw call spec and stop. No key needed.
    if args.inputs_only {
        let data = json!({
            "inputs": raw_inputs,
            "cli": {
                "mode": "inputs-only",
                "contractAddress": inputs.contract_address,
                "method": inputs.method,
                "params": inputs.inputs.params,
                "value": inputs.inputs.value,
                "network": args.from_network,
            }
        });
        let mut out_pairs = vec![
            ("Contract", inputs.contract_address.clone()),
            ("Method", inputs.method.clone()),
            (
                "Params (positional)",
                serde_json::to_string(&inputs.inputs.params).unwrap_or_default(),
            ),
            (
                "Value (wei)",
                inputs.inputs.value.clone().unwrap_or_else(|| "0".into()),
            ),
        ];
        if let Some(raw_params) = &inputs.inputs.raw_params {
            out_pairs.push(("Params (named)", raw_params.to_string()));
        }
        return Ok(CommandOutput::key_value(data, out_pairs).with_footer(vec![
            "Submit this call from your own signer. ERC-20 inputs require a prior \
             approve(contract, amount) when no native value carries the funds."
                .into(),
        ]));
    }

    // 5. Resolve the EVM signer + provider.
    let wallet = require_evm_signer(&ctx.key_flags, &ctx.config)?;
    let from = wallet.address();
    pairs.insert(1, ("From (EVM)", from.to_string()));
    for (k, v) in &pairs {
        eprintln!("  {k:<28} {v}");
    }
    let rpc_url = ctx.rpc_url_for(&args.from_network).await?;
    verbose(ctx.verbose, &format!("using RPC {rpc_url}"));
    let provider = evm::wallet_provider(&rpc_url, wallet.signer.clone())?;

    let contract: Address = inputs
        .contract_address
        .parse()
        .map_err(|_| TeleswapError::Parse("invalid contract address from API".into()))?;

    // 6. Approval when the funds are pulled via transferFrom. The API
    //    signals a native-carried route by attaching a value exactly equal
    //    to the input amount (observed for ETH-as-WETH on cross-chain
    //    routes); any other ERC-20 input needs sufficient allowance —
    //    a non-zero value below the amount is a bridge/relayer fee, not
    //    the funds themselves.
    let needs_approve = quote.token.contract_address.is_some() && call_value != input_amount_units;
    let mut approve_tx: Option<String> = None;
    if needs_approve {
        let token_addr: Address = quote
            .token
            .contract_address
            .as_deref()
            .unwrap_or_default()
            .parse()
            .map_err(|_| TeleswapError::Parse("invalid token address".into()))?;
        let allowance = evm::erc20_allowance(&provider, token_addr, from, contract).await?;
        if allowance < input_amount_units {
            if args.no_approve {
                return Err(TeleswapError::Validation(format!(
                    "allowance {allowance} is below the required {input_amount_units} and \
                     --no-approve was set; approve {} for {} yourself or drop --no-approve",
                    inputs.contract_address, quote.token.symbol
                )));
            }
            eprintln!("  Approval needed: allowance {allowance} < required {input_amount_units}");
            confirm_or_abort(
                ctx,
                &format!(
                    "Send ERC-20 approve({}, {input_amount_units}) on {}",
                    inputs.contract_address, args.from_network
                ),
            )?;
            let approve_fn = encode::find_function(assets::ERC20_ABI, "approve", 2)?;
            let calldata = encode::encode_call(
                &approve_fn,
                &[
                    json!(inputs.contract_address),
                    json!(input_amount_units.to_string()),
                ],
            )?;
            let outcome = evm::send_contract_call(
                &provider,
                from,
                token_addr,
                calldata,
                U256::ZERO,
                &GasOverrides::default(),
                ctx.verbose,
            )
            .await?;
            if !outcome.status_ok {
                return Err(TeleswapError::Evm {
                    message: format!("approve transaction {} reverted", outcome.tx_hash),
                    revert: None,
                });
            }
            eprintln!("  Approval confirmed: {}", outcome.tx_hash);
            approve_tx = Some(outcome.tx_hash);
        } else {
            verbose(
                ctx.verbose,
                "existing allowance is sufficient; skipping approve",
            );
        }
    }

    // 7. Encode the unwrap call: prefer the API's inline methodABI, fall
    //    back to the vendored ABI for the contract family.
    let function = match &inputs.method_abi {
        Some(fragment) => encode::function_from_fragment(fragment)?,
        None => {
            let is_base = assets::network_kind(&args.from_network) == "base";
            let abi_json = if is_base {
                assets::CCBURN_ROUTER_ABI
            } else {
                assets::ETH_CONNECTOR_ABI
            };
            encode::find_function(abi_json, &inputs.method, inputs.inputs.params.len())?
        }
    };
    let calldata = encode::encode_call(&function, &inputs.inputs.params)?;
    verbose(
        ctx.verbose,
        &format!(
            "calldata: {} bytes, selector 0x{}",
            calldata.len(),
            alloy::hex::encode(&calldata[..4.min(calldata.len())])
        ),
    );

    // 8. Confirm and send.
    confirm_or_abort(
        ctx,
        &format!(
            "Submit {} on {} moving {} {}",
            inputs.method,
            args.from_network,
            amounts::format_units(&quote.input_amount, quote.token.decimals),
            quote.token.symbol
        ),
    )?;
    let overrides = GasOverrides {
        gas_limit: args.gas_limit,
        max_fee_per_gas: args.max_fee_per_gas,
        max_priority_fee_per_gas: args.max_priority_fee_per_gas,
        nonce: None,
    };
    let outcome = evm::send_contract_call(
        &provider,
        from,
        contract,
        calldata,
        call_value,
        &overrides,
        ctx.verbose,
    )
    .await?;
    if !outcome.status_ok {
        return Err(TeleswapError::Evm {
            message: format!(
                "unwrap transaction {} was mined but reverted; no funds moved",
                outcome.tx_hash
            ),
            revert: None,
        });
    }

    let explorer = assets::explorer_tx_url(&args.from_network, &outcome.tx_hash, ctx.testnet);
    let result_pairs = vec![
        ("Submitted", "OK".to_string()),
        ("Tx hash", outcome.tx_hash.clone()),
        ("Explorer", explorer.clone()),
        (
            "Gas used",
            outcome
                .gas_used
                .map(|g| g.to_string())
                .unwrap_or_else(|| "-".into()),
        ),
        ("BTC destination", btc_address.clone()),
        (
            "Estimated BTC out",
            quote
                .estimate
                .output_amount_btc
                .clone()
                .map(|b| format!("{b} BTC"))
                .unwrap_or_else(|| "-".into()),
        ),
    ];
    let data = json!({
        "quote": quote.raw,
        "inputs": raw_inputs,
        "cli": {
            "mode": "submitted",
            "txHash": outcome.tx_hash,
            "explorer_url": explorer,
            "approveTxHash": approve_tx,
            "btcAddress": btc_address,
            "network": args.from_network,
            "gasUsed": outcome.gas_used,
            "blockNumber": outcome.block_number,
        }
    });
    Ok(
        CommandOutput::key_value(data, result_pairs).with_footer(vec![
            "The locker sends native BTC after the burn proof finalizes \
         (typically under an hour)."
                .into(),
            format!("Track it with: teleswap status {} --watch", outcome.tx_hash),
        ]),
    )
}
