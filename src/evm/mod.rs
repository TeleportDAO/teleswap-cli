//! EVM layer: provider construction, ERC-20 helpers, and transaction
//! submission via alloy.
//!
//! RPC URL resolution: explicit `--rpc-url` override wins; otherwise the
//! public RPC list from `GET /v1/utils/get-evm-networks-rpc` is used.
//! EVM sends are never auto-retried — a timeout after submission does not
//! mean the transaction failed.

pub mod encode;

use alloy::network::{EthereumWallet, TransactionBuilder};
use alloy::primitives::{Address, Bytes, U256};
use alloy::providers::{DynProvider, Provider, ProviderBuilder};
use alloy::rpc::types::TransactionRequest;
use alloy::signers::local::PrivateKeySigner;
use serde_json::{Value, json};

use crate::assets;
use crate::errors::{Result, TeleswapError};
use crate::output::verbose;

/// Gas safety margin applied on top of `eth_estimateGas` (percent).
const GAS_MARGIN_PCT: u64 = 20;

fn parse_rpc_url(rpc_url: &str) -> Result<reqwest::Url> {
    let url: reqwest::Url = rpc_url
        .parse()
        .map_err(|e| TeleswapError::Validation(format!("invalid RPC URL {rpc_url:?}: {e}")))?;
    if url.scheme() != "https" && url.scheme() != "http" {
        return Err(TeleswapError::Validation(format!(
            "RPC URL must be http(s), got {rpc_url:?}"
        )));
    }
    Ok(url)
}

/// The chain id the RPC endpoint is serving (`eth_chainId`).
pub async fn chain_id(provider: &DynProvider) -> Result<u64> {
    provider
        .get_chain_id()
        .await
        .map_err(|e| evm_error("failed to read chain id from the RPC", &e.to_string()))
}

/// Read-only provider.
pub fn read_provider(rpc_url: &str) -> Result<DynProvider> {
    let url = parse_rpc_url(rpc_url)?;
    Ok(ProviderBuilder::new().connect_http(url).erased())
}

/// Provider with a local wallet attached (fills nonce/gas/chain-id, signs
/// locally, submits raw transactions).
pub fn wallet_provider(rpc_url: &str, signer: PrivateKeySigner) -> Result<DynProvider> {
    let url = parse_rpc_url(rpc_url)?;
    Ok(ProviderBuilder::new()
        .wallet(EthereumWallet::from(signer))
        .connect_http(url)
        .erased())
}

/// Overrides for gas parameters from CLI flags.
#[derive(Debug, Default, Clone)]
pub struct GasOverrides {
    pub gas_limit: Option<u64>,
    pub max_fee_per_gas: Option<u128>,
    pub max_priority_fee_per_gas: Option<u128>,
    pub nonce: Option<u64>,
}

/// One ERC-20 read call (balanceOf / allowance / decimals / symbol).
async fn erc20_call(
    provider: &DynProvider,
    token: Address,
    method: &str,
    args: &[Value],
) -> Result<Vec<alloy::dyn_abi::DynSolValue>> {
    let function = encode::find_function(assets::ERC20_ABI, method, args.len())?;
    let calldata = encode::encode_call(&function, args)?;
    let tx = TransactionRequest::default()
        .with_to(token)
        .with_input(Bytes::from(calldata));
    let out = provider
        .call(tx)
        .await
        .map_err(|e| evm_error(&format!("{method} call failed"), &e.to_string()))?;
    use alloy::dyn_abi::FunctionExt;
    function
        .abi_decode_output(&out)
        .map_err(|e| TeleswapError::Parse(format!("cannot decode {method} output: {e}")))
}

pub async fn erc20_balance_of(
    provider: &DynProvider,
    token: Address,
    owner: Address,
) -> Result<U256> {
    let out = erc20_call(provider, token, "balanceOf", &[json!(owner.to_string())]).await?;
    first_uint(&out, "balanceOf")
}

pub async fn erc20_allowance(
    provider: &DynProvider,
    token: Address,
    owner: Address,
    spender: Address,
) -> Result<U256> {
    let out = erc20_call(
        provider,
        token,
        "allowance",
        &[json!(owner.to_string()), json!(spender.to_string())],
    )
    .await?;
    first_uint(&out, "allowance")
}

pub async fn erc20_decimals(provider: &DynProvider, token: Address) -> Result<u32> {
    let out = erc20_call(provider, token, "decimals", &[]).await?;
    let v = first_uint(&out, "decimals")?;
    Ok(u32::try_from(v).unwrap_or(18))
}

pub async fn erc20_symbol(provider: &DynProvider, token: Address) -> Result<String> {
    let out = erc20_call(provider, token, "symbol", &[]).await?;
    match out.first() {
        Some(alloy::dyn_abi::DynSolValue::String(s)) => Ok(s.clone()),
        _ => Ok("?".to_string()),
    }
}

fn first_uint(out: &[alloy::dyn_abi::DynSolValue], what: &str) -> Result<U256> {
    match out.first() {
        Some(alloy::dyn_abi::DynSolValue::Uint(v, _)) => Ok(*v),
        _ => Err(TeleswapError::Parse(format!(
            "unexpected {what} return shape"
        ))),
    }
}

/// The outcome of a submitted transaction.
pub struct TxOutcome {
    pub tx_hash: String,
    pub status_ok: bool,
    pub gas_used: Option<u64>,
    pub block_number: Option<u64>,
}

/// Estimate gas (with margin), then sign + submit a contract call and await
/// the receipt. Never auto-retries after submission.
pub async fn send_contract_call(
    provider: &DynProvider,
    from: Address,
    to: Address,
    calldata: Vec<u8>,
    value: U256,
    overrides: &GasOverrides,
    verbose_on: bool,
) -> Result<TxOutcome> {
    let mut tx = TransactionRequest::default()
        .with_from(from)
        .with_to(to)
        .with_input(Bytes::from(calldata))
        .with_value(value);

    let gas_limit = match overrides.gas_limit {
        Some(g) => g,
        None => {
            let estimated = provider.estimate_gas(tx.clone()).await.map_err(|e| {
                evm_error(
                    "gas estimation failed (the call would revert on-chain)",
                    &e.to_string(),
                )
            })?;
            estimated + estimated * GAS_MARGIN_PCT / 100
        }
    };
    tx = tx.with_gas_limit(gas_limit);
    if let Some(max_fee) = overrides.max_fee_per_gas {
        tx = tx.with_max_fee_per_gas(max_fee);
        // EIP-1559 requires a priority fee alongside the fee cap.
        tx = tx.with_max_priority_fee_per_gas(
            overrides
                .max_priority_fee_per_gas
                .unwrap_or(max_fee.min(1_500_000_000)),
        );
    } else if let Some(priority) = overrides.max_priority_fee_per_gas {
        // Priority-only override: the fee cap is filled from the network.
        tx = tx.with_max_priority_fee_per_gas(priority);
    }
    if let Some(nonce) = overrides.nonce {
        tx = tx.with_nonce(nonce);
    }
    verbose(
        verbose_on,
        &format!("submitting tx to {to} (gas limit {gas_limit}, value {value})"),
    );
    let pending = provider
        .send_transaction(tx)
        .await
        .map_err(|e| evm_error("transaction submission failed", &e.to_string()))?;
    let tx_hash = format!("{:#x}", pending.tx_hash());
    verbose(
        verbose_on,
        &format!("tx {tx_hash} submitted; awaiting receipt"),
    );
    let receipt = pending.get_receipt().await.map_err(|e| {
        evm_error(
            &format!("tx {tx_hash} submitted but receipt not retrieved"),
            &e.to_string(),
        )
    })?;
    Ok(TxOutcome {
        tx_hash,
        status_ok: receipt.status(),
        gas_used: Some(receipt.gas_used),
        block_number: receipt.block_number,
    })
}

/// Map a node error string to `TeleswapError::Evm`, decoding a
/// `Error(string)` revert payload when one is embedded.
pub fn evm_error(context: &str, node_message: &str) -> TeleswapError {
    TeleswapError::Evm {
        message: format!("{context}: {node_message}"),
        revert: decode_revert_reason(node_message),
    }
}

/// Best-effort extraction of a Solidity `Error(string)` revert reason from
/// an error string that embeds `0x08c379a0…` data.
pub fn decode_revert_reason(message: &str) -> Option<String> {
    let start = message.find("0x08c379a0")?;
    let hex_str: String = message[start + 2..]
        .chars()
        .take_while(|c| c.is_ascii_hexdigit())
        .collect();
    let bytes = alloy::hex::decode(&hex_str).ok()?;
    // selector(4) + offset(32) + len(32) + data
    if bytes.len() < 68 {
        return None;
    }
    let len = usize::try_from(U256::from_be_slice(&bytes[36..68])).ok()?;
    let end = 68usize.checked_add(len)?;
    if bytes.len() < end {
        return None;
    }
    String::from_utf8(bytes[68..end].to_vec()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_standard_revert_reason() {
        // Error(string) with "SlippageExceeded"
        let payload = concat!(
            "0x08c379a0",
            "0000000000000000000000000000000000000000000000000000000000000020",
            "0000000000000000000000000000000000000000000000000000000000000010",
            "536c697070616765457863656564656400000000000000000000000000000000",
        );
        let msg = format!("execution reverted, data: {payload}");
        assert_eq!(
            decode_revert_reason(&msg).as_deref(),
            Some("SlippageExceeded")
        );
    }

    #[test]
    fn revert_decoding_tolerates_garbage() {
        assert_eq!(decode_revert_reason("plain error"), None);
        assert_eq!(decode_revert_reason("0x08c379a0ff"), None);
    }

    #[test]
    fn rpc_url_validation() {
        assert!(read_provider("https://example.com/rpc").is_ok());
        assert!(read_provider("ftp://example.com").is_err());
        assert!(read_provider("not a url").is_err());
    }
}
