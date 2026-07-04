//! Serde models for TeleSwap API responses.
//!
//! Every field here was observed in a captured fixture (`tests/fixtures/`)
//! or in the official SDK README. Fields the CLI does not render are kept
//! as `serde_json::Value` passthroughs; unknown fields are always tolerated
//! so live API drift degrades gracefully instead of breaking parsing.

use serde::{Deserialize, Serialize};

/// A network as returned by `/v1/general/network-and-tokens`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkInfo {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub chain_id: Option<i64>,
    #[serde(default)]
    pub status: Option<String>,
}

/// The `coin` object nested inside tokens (carries the USD price).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoinInfo {
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default, rename = "priceUSD")]
    pub price_usd: Option<String>,
}

/// A token as returned inside pairs / requests.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenInfo {
    #[serde(default)]
    pub contract_address: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub symbol: Option<String>,
    #[serde(default, rename = "type")]
    pub token_type: Option<String>,
    #[serde(default)]
    pub decimal: Option<u32>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub coin: Option<CoinInfo>,
    #[serde(default)]
    pub network: Option<NetworkInfo>,
}

/// One bridgeable pair from `/v1/general/network-and-tokens`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pair {
    pub source_network: String,
    pub target_network: String,
    #[serde(default)]
    pub source_symbol: Option<String>,
    #[serde(default)]
    pub target_symbol: Option<String>,
    #[serde(default)]
    pub source_token: Option<TokenInfo>,
    #[serde(default)]
    pub target_token: Option<TokenInfo>,
    #[serde(default)]
    pub swap_from_source: Option<bool>,
    #[serde(default)]
    pub swap_from_target: Option<bool>,
}

/// Full payload of `/v1/general/network-and-tokens`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkAndTokens {
    #[serde(default)]
    pub pairs: Vec<Pair>,
    #[serde(default)]
    pub source_networks: Vec<NetworkInfo>,
    #[serde(default)]
    pub target_networks: Vec<NetworkInfo>,
}

/// Itemized TeleSwap fee block, BTC-denominated decimal strings.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeleswapFee {
    #[serde(default, rename = "networkFeeBTC")]
    pub network_fee_btc: Option<String>,
    #[serde(default, rename = "protocolFeeBTC")]
    pub protocol_fee_btc: Option<String>,
    #[serde(default, rename = "lockerFeeBTC")]
    pub locker_fee_btc: Option<String>,
    #[serde(default, rename = "thirdPartyFeeBTC")]
    pub third_party_fee_btc: Option<String>,
    #[serde(default, rename = "fillerFeeBTC")]
    pub filler_fee_btc: Option<String>,
    #[serde(default, rename = "totalFeeBTC")]
    pub total_fee_btc: Option<String>,
}

/// Internal DEX leg of an estimate.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InternalExchange {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub input_amount: Option<String>,
    #[serde(default)]
    pub output_amount: Option<String>,
}

/// Across bridge leg of a cross-chain estimate.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InternalBridge {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub fee: Option<String>,
    #[serde(default)]
    pub input_decimal: Option<u32>,
    #[serde(default)]
    pub output_decimal: Option<u32>,
}

/// Response of `wrap-and-swap-estimate` (BTC -> token).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WrapEstimate {
    #[serde(default)]
    pub intermediary_chain_name: Option<String>,
    #[serde(default, rename = "minInputAmountBTC")]
    pub min_input_amount_btc: Option<String>,
    #[serde(default, rename = "inputAmountBTC")]
    pub input_amount_btc: Option<String>,
    /// Output amount in the target token's smallest units.
    #[serde(default)]
    pub output_amount: Option<String>,
    #[serde(default)]
    pub teleswap_fee: Option<TeleswapFee>,
    #[serde(default)]
    pub internal_exchange: Option<InternalExchange>,
    #[serde(default)]
    pub internal_bridge: Option<InternalBridge>,
}

/// Response of `swap-and-unwrap-estimate` (token -> BTC).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnwrapEstimate {
    /// Input amount in the source token's smallest units.
    #[serde(default)]
    pub input_amount: Option<String>,
    #[serde(default, rename = "outputAmountBTC")]
    pub output_amount_btc: Option<String>,
    #[serde(default, rename = "minInputAmountBTC")]
    pub min_input_amount_btc: Option<String>,
    #[serde(default)]
    pub teleswap_fee: Option<TeleswapFee>,
    #[serde(default)]
    pub internal_exchange: Option<InternalExchange>,
    #[serde(default)]
    pub internal_bridge: Option<InternalBridge>,
}

/// A UTXO from `/v1/proxy/get-utxo/{address}`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Utxo {
    #[serde(default)]
    pub address: Option<String>,
    pub tx_id: String,
    pub index: u32,
    /// Value in satoshis.
    pub value: u64,
    #[serde(default)]
    pub block_number: Option<serde_json::Value>,
}

/// Transaction reference inside a request.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TxRef {
    #[serde(default)]
    pub tx_id: Option<String>,
    #[serde(default)]
    pub block_number: Option<serde_json::Value>,
}

/// Target-chain event inside a request.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetEvent {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub target_transaction: Option<TxRef>,
}

/// A TeleSwap request (wrap/unwrap lifecycle object).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeleportRequest {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default, rename = "type")]
    pub request_type: Option<String>,
    /// `Pending | Done | Failed`
    #[serde(default)]
    pub state: Option<String>,
    /// `NotProcessed | Pending | Confirmed | Submitted | ExchangeFailed | Failed | Withdrawn`
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub from_address: Option<String>,
    #[serde(default)]
    pub to_address: Option<String>,
    #[serde(default)]
    pub from_network: Option<NetworkInfo>,
    #[serde(default)]
    pub to_network: Option<NetworkInfo>,
    #[serde(default)]
    pub input_token: Option<TokenInfo>,
    #[serde(default)]
    pub output_token: Option<TokenInfo>,
    #[serde(default)]
    pub input_token_amount: Option<String>,
    #[serde(default, rename = "inputTokenAmountUSD")]
    pub input_token_amount_usd: Option<String>,
    #[serde(default)]
    pub output_token_amount: Option<String>,
    #[serde(default, rename = "outputTokenAmountUSD")]
    pub output_token_amount_usd: Option<String>,
    #[serde(default)]
    pub network_fee: Option<String>,
    #[serde(default)]
    pub locker_fee: Option<String>,
    #[serde(default)]
    pub protocol_fee: Option<String>,
    #[serde(default)]
    pub third_party_fee: Option<String>,
    #[serde(default)]
    pub bridge_fee: Option<String>,
    #[serde(default)]
    pub total_fee: Option<String>,
    #[serde(default)]
    pub token_type: Option<String>,
    #[serde(default)]
    pub source_transaction: Option<TxRef>,
    #[serde(default)]
    pub target_event: Option<TargetEvent>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
}

/// One input of an unsigned wrap transaction.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnsignedInput {
    pub hash: String,
    pub index: u32,
    pub value: u64,
    #[serde(default)]
    pub signer_info: Option<serde_json::Value>,
}

/// One output of an unsigned wrap transaction (address- or script-form).
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct UnsignedOutput {
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub script: Option<String>,
    pub value: u64,
}

/// Change output info of an unsigned wrap transaction.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ChangeInfo {
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub value: Option<u64>,
}

/// Response of `wrap-and-swap-unsigned`: a PSBT plus its decomposition.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnsignedWrapResponse {
    /// Base64-encoded PSBT.
    pub unsigned_transaction: String,
    #[serde(default)]
    pub inputs: Vec<UnsignedInput>,
    #[serde(default)]
    pub outputs: Vec<UnsignedOutput>,
    #[serde(default)]
    pub fee: Option<u64>,
    #[serde(default)]
    pub fee_rate: Option<serde_json::Value>,
    #[serde(default)]
    pub change: Option<ChangeInfo>,
    /// Expected txid of the final transaction; used to cross-check local signing.
    #[serde(default)]
    pub possible_tx_id: Option<String>,
}

/// Locker reference inside `swap-and-unwrap-inputs`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LockerRef {
    #[serde(default)]
    pub source_address: Option<String>,
    #[serde(default)]
    pub target_address: Option<String>,
    #[serde(default)]
    pub locking_script: Option<String>,
}

/// The positional-params block of `swap-and-unwrap-inputs`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContractInputs {
    /// Positional arguments, encoded dynamically against the method ABI.
    pub params: Vec<serde_json::Value>,
    /// Named mirror of `params` (display only).
    #[serde(default)]
    pub raw_params: Option<serde_json::Value>,
    /// Native value (wei) to attach to the call.
    #[serde(default)]
    pub value: Option<String>,
}

/// Response of `swap-and-unwrap-inputs`: everything needed for the EVM call.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnwrapInputsResponse {
    #[serde(default)]
    pub locker: Option<LockerRef>,
    pub inputs: ContractInputs,
    pub contract_address: String,
    pub method: String,
    /// ABI fragment for `method`, when the API provides it (observed on
    /// cross-chain networks). Preferred over the vendored ABI when present.
    #[serde(default, rename = "methodABI")]
    pub method_abi: Option<serde_json::Value>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> serde_json::Value {
        let raw = std::fs::read_to_string(format!(
            "{}/tests/fixtures/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap_or_else(|e| panic!("fixture {name} missing: {e}"));
        serde_json::from_str(&raw).unwrap()
    }

    fn data(name: &str) -> serde_json::Value {
        fixture(name)["data"].clone()
    }

    #[test]
    fn parses_network_and_tokens_fixture() {
        let nt: NetworkAndTokens = serde_json::from_value(data("networks_and_tokens")).unwrap();
        assert!(!nt.pairs.is_empty());
        assert!(nt.source_networks.iter().any(|n| n.name == "bitcoin"));
        assert!(nt.target_networks.iter().any(|n| n.name == "polygon"));
        let telebtc = nt
            .pairs
            .iter()
            .find(|p| p.target_network == "polygon")
            .and_then(|p| p.target_token.as_ref())
            .unwrap();
        assert!(telebtc.decimal.is_some());
    }

    #[test]
    fn parses_wrap_estimate_fixture() {
        let est: WrapEstimate = serde_json::from_value(data("wrap_estimate_polygon_usdc")).unwrap();
        assert_eq!(est.input_amount_btc.as_deref(), Some("0.001"));
        assert!(est.output_amount.is_some());
        let fee = est.teleswap_fee.unwrap();
        assert!(fee.total_fee_btc.is_some());
    }

    #[test]
    fn parses_cross_chain_estimate_with_bridge() {
        let est: WrapEstimate =
            serde_json::from_value(data("wrap_estimate_ethereum_native")).unwrap();
        assert_eq!(est.intermediary_chain_name.as_deref(), Some("polygon"));
        assert!(est.internal_bridge.is_some());
    }

    #[test]
    fn parses_unwrap_estimate_fixture() {
        let est: UnwrapEstimate =
            serde_json::from_value(data("unwrap_estimate_polygon_usdt")).unwrap();
        assert_eq!(est.input_amount.as_deref(), Some("100000000"));
        assert!(est.output_amount_btc.is_some());
    }

    #[test]
    fn parses_utxos_fixture() {
        let utxos: Vec<Utxo> = serde_json::from_value(data("utxos_locker")).unwrap();
        assert!(!utxos.is_empty());
        assert!(utxos[0].value > 0);
        assert_eq!(utxos[0].tx_id.len(), 64);
    }

    #[test]
    fn parses_request_fixture_with_target_event() {
        let req: TeleportRequest = serde_json::from_value(data("request_done")).unwrap();
        assert_eq!(req.state.as_deref(), Some("Done"));
        assert_eq!(req.request_type.as_deref(), Some("WrapAndSwap"));
        let target = req.target_event.unwrap().target_transaction.unwrap();
        assert!(target.tx_id.unwrap().starts_with("0x"));
        assert_eq!(req.input_token.unwrap().symbol.as_deref(), Some("TELEBTC"));
    }

    #[test]
    fn parses_pending_request_with_null_target() {
        let req: TeleportRequest = serde_json::from_value(data("request_by_tx")).unwrap();
        assert_eq!(req.status.as_deref(), Some("Pending"));
        assert!(req.target_event.is_none());
    }

    #[test]
    fn parses_unsigned_wrap_fixture() {
        let unsigned: UnsignedWrapResponse =
            serde_json::from_value(data("wrap_unsigned_polygon")).unwrap();
        assert!(unsigned.unsigned_transaction.starts_with("cHNidP8"));
        assert_eq!(unsigned.inputs.len(), 1);
        assert_eq!(unsigned.inputs[0].value, 500_000);
        assert_eq!(unsigned.outputs.len(), 2);
        assert_eq!(unsigned.fee, Some(468));
        assert!(unsigned.possible_tx_id.is_some());
        assert_eq!(unsigned.change.unwrap().value, Some(399_532));
    }

    #[test]
    fn parses_unwrap_inputs_base_network() {
        let inputs: UnwrapInputsResponse =
            serde_json::from_value(data("unwrap_inputs_polygon_usdt")).unwrap();
        assert_eq!(
            inputs.contract_address,
            "0x0009876C47F6b2f0BCB41eb9729736757486c75f"
        );
        assert_eq!(inputs.method, "swapAndUnwrap");
        assert_eq!(inputs.inputs.params.len(), 9);
        assert_eq!(inputs.inputs.value.as_deref(), Some("0"));
    }

    #[test]
    fn parses_unwrap_inputs_cross_chain_with_method_abi() {
        let inputs: UnwrapInputsResponse =
            serde_json::from_value(data("unwrap_inputs_ethereum")).unwrap();
        assert_eq!(
            inputs.contract_address,
            "0xFA1B28052Bd8087B1CF64eE9429FEB324e95B0ff"
        );
        assert_eq!(inputs.inputs.params.len(), 8);
        assert!(inputs.method_abi.is_some());
        assert_eq!(inputs.inputs.value.as_deref(), Some("50000000000000000"));
    }
}
