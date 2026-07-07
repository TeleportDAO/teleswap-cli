//! Embedded vendored assets: TeleSwap contract addresses, chain metadata,
//! and contract ABIs, extracted from the official `@teleportdao` npm
//! packages by `scripts/vendor-assets.sh`.
//!
//! Vendored addresses are used for validation and the `contracts` command;
//! at execution time the contract address always comes from the live API
//! response.

use std::sync::OnceLock;

use serde_json::Value;

pub const CCBURN_ROUTER_ABI: &str = include_str!("../assets/abi/CCBurnRouter.json");
pub const ETH_CONNECTOR_ABI: &str = include_str!("../assets/abi/TeleswapEthConnector.json");
pub const ERC20_ABI: &str = include_str!("../assets/abi/ERC20.json");
pub const CONTRACTS_JSON: &str = include_str!("../assets/config/contracts.json");
pub const CHAINS_JSON: &str = include_str!("../assets/config/chains.json");
pub const TOOL_CATALOG_JSON: &str = include_str!("../agents/tool-catalog.json");

fn parse_static(name: &str, raw: &str, cell: &'static OnceLock<Value>) -> &'static Value {
    cell.get_or_init(|| {
        serde_json::from_str(raw).unwrap_or_else(|e| {
            // Assets are validated at build time by tests; a parse failure
            // here means a corrupted binary, so failing loudly is correct.
            panic!("embedded asset {name} is not valid JSON: {e}")
        })
    })
}

pub fn contracts() -> &'static Value {
    static CELL: OnceLock<Value> = OnceLock::new();
    parse_static("contracts.json", CONTRACTS_JSON, &CELL)
}

pub fn chains() -> &'static Value {
    static CELL: OnceLock<Value> = OnceLock::new();
    parse_static("chains.json", CHAINS_JSON, &CELL)
}

/// Networks with directly-deployed TeleSwap contracts (BurnRouter et al).
pub fn base_networks() -> Vec<String> {
    let mut nets: Vec<String> = contracts()["contracts"]
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    nets.sort();
    nets
}

/// Networks reached through the EthConnector + Across bridge.
pub fn cross_chain_networks() -> Vec<String> {
    let base = base_networks();
    let mut nets: Vec<String> = contracts()["connectors"]
        .as_object()
        .map(|m| {
            m.keys()
                .filter(|k| !base.contains(k) && *k != "ton")
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    nets.sort();
    nets
}

/// Classify a network for display: `base`, `cross-chain`, or `unknown`.
pub fn network_kind(name: &str) -> &'static str {
    if name == "bitcoin" {
        return "source";
    }
    if name == "ton" {
        return "base";
    }
    if base_networks().iter().any(|n| n == name) {
        "base"
    } else if cross_chain_networks().iter().any(|n| n == name) {
        "cross-chain"
    } else {
        "unknown"
    }
}

/// Chain ID for an EVM network name, from vendored chain metadata.
pub fn chain_id(network: &str) -> Option<u64> {
    chains()["chains"][network]["chainId"].as_u64()
}

/// The contract address the API is expected to return for an unwrap on
/// `network`, pinned to vendored config. Base-classified networks burn
/// directly through their `ccBurnAddress`; cross-chain networks route through
/// their `connectorAddress`.
///
/// Returns `None` when no address is pinned for this network/env (e.g. the
/// testnet entries that ship empty) — the caller must warn rather than trust
/// silently, since there is nothing to compare against.
pub fn expected_unwrap_contract(network: &str, testnet: bool) -> Option<String> {
    let env = if testnet { "testnet" } else { "mainnet" };
    let c = contracts();
    let addr = match network_kind(network) {
        "base" => c["contracts"][network][env]["ccBurnAddress"].as_str(),
        "cross-chain" => c["connectors"][network][env]["connectorAddress"].as_str(),
        _ => None,
    };
    addr.filter(|s| !s.is_empty()).map(str::to_string)
}

/// TeleSwap script-type numbers (`addressTypesNumber` in @teleportdao/configs).
pub fn address_type_number(address_type: &str) -> Option<u8> {
    chains()["addressTypesNumber"][address_type]
        .as_u64()
        .map(|n| n as u8)
}

/// Default HD derivation path prefix for a Bitcoin address type.
pub fn btc_hd_path(address_type: &str) -> Option<String> {
    chains()["hdWalletPath"]["bitcoin"][address_type]
        .as_str()
        .map(String::from)
}

/// Block-explorer transaction URL for a network.
pub fn explorer_tx_url(network: &str, txid: &str, testnet: bool) -> String {
    if network == "bitcoin" {
        return if testnet {
            format!("https://mempool.space/testnet/tx/{txid}")
        } else {
            format!("https://mempool.space/tx/{txid}")
        };
    }
    let base = match network {
        "ethereum" => "https://etherscan.io",
        "polygon" => "https://polygonscan.com",
        "bsc" => "https://bscscan.com",
        "arbitrum" => "https://arbiscan.io",
        "optimism" => "https://optimistic.etherscan.io",
        "base" => "https://basescan.org",
        "unichain" => "https://uniscan.xyz",
        "bob" => "https://explorer.gobob.xyz",
        "bsquared" => "https://explorer.bsquared.network",
        "ton" => "https://tonviewer.com",
        _ => return txid.to_string(),
    };
    if network == "ton" {
        format!("{base}/transaction/{txid}")
    } else {
        format!("{base}/tx/{txid}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_assets_parse() {
        assert!(contracts()["contracts"]["polygon"]["mainnet"]["ccBurnAddress"].is_string());
        assert!(chains()["chains"]["polygon"]["chainId"].is_u64());
        let abi: Value = serde_json::from_str(CCBURN_ROUTER_ABI).unwrap();
        assert!(abi.is_array());
        let abi: Value = serde_json::from_str(ETH_CONNECTOR_ABI).unwrap();
        assert!(abi.is_array());
        let abi: Value = serde_json::from_str(ERC20_ABI).unwrap();
        assert!(abi.is_array());
    }

    #[test]
    fn known_mainnet_anchors() {
        assert_eq!(
            contracts()["contracts"]["polygon"]["mainnet"]["ccBurnAddress"],
            "0x0009876C47F6b2f0BCB41eb9729736757486c75f"
        );
        assert_eq!(
            contracts()["connectors"]["ethereum"]["mainnet"]["connectorAddress"],
            "0xFA1B28052Bd8087B1CF64eE9429FEB324e95B0ff"
        );
    }

    #[test]
    fn chain_ids_match_spec() {
        assert_eq!(chain_id("ethereum"), Some(1));
        assert_eq!(chain_id("optimism"), Some(10));
        assert_eq!(chain_id("bsc"), Some(56));
        assert_eq!(chain_id("unichain"), Some(130));
        assert_eq!(chain_id("polygon"), Some(137));
        assert_eq!(chain_id("base"), Some(8453));
        assert_eq!(chain_id("arbitrum"), Some(42161));
    }

    #[test]
    fn address_type_numbers_match_spec() {
        assert_eq!(address_type_number("p2pk"), Some(0));
        assert_eq!(address_type_number("p2pkh"), Some(1));
        assert_eq!(address_type_number("p2sh"), Some(2));
        assert_eq!(address_type_number("p2wpkh"), Some(3));
        assert_eq!(address_type_number("p2wsh"), Some(4));
        assert_eq!(address_type_number("p2tr"), Some(5));
    }

    #[test]
    fn expected_unwrap_contract_pins_known_routes() {
        // Base network → ccBurnAddress; cross-chain → connectorAddress.
        assert_eq!(
            expected_unwrap_contract("polygon", false).unwrap(),
            "0x0009876C47F6b2f0BCB41eb9729736757486c75f"
        );
        assert_eq!(
            expected_unwrap_contract("ethereum", false).unwrap(),
            "0xFA1B28052Bd8087B1CF64eE9429FEB324e95B0ff"
        );
        // Polygon ships a testnet ccBurn address.
        assert_eq!(
            expected_unwrap_contract("polygon", true).unwrap(),
            "0x53ADA34D465c80e38B8d8188023c3F9F08602b1F"
        );
        // Unknown network and empty testnet connectors are unpinnable.
        assert_eq!(expected_unwrap_contract("notachain", false), None);
        assert!(expected_unwrap_contract("ethereum", true).is_some());
        assert_eq!(expected_unwrap_contract("arbitrum", true), None);
    }

    #[test]
    fn network_classification() {
        assert_eq!(network_kind("polygon"), "base");
        assert_eq!(network_kind("bsc"), "base");
        assert_eq!(network_kind("ethereum"), "cross-chain");
        assert_eq!(network_kind("arbitrum"), "cross-chain");
        assert_eq!(network_kind("bitcoin"), "source");
        assert_eq!(network_kind("ton"), "base");
        assert_eq!(network_kind("notachain"), "unknown");
    }

    #[test]
    fn hd_paths_match_configs_package() {
        assert_eq!(btc_hd_path("p2wpkh").unwrap(), "m/84'/0'/0'");
        assert_eq!(btc_hd_path("p2pkh").unwrap(), "m/44'/0'/0'");
        assert_eq!(btc_hd_path("p2sh-p2wpkh").unwrap(), "m/49'/0'/0'");
    }

    #[test]
    fn explorer_urls() {
        assert_eq!(
            explorer_tx_url("bitcoin", "abc", false),
            "https://mempool.space/tx/abc"
        );
        assert_eq!(
            explorer_tx_url("bitcoin", "abc", true),
            "https://mempool.space/testnet/tx/abc"
        );
        assert_eq!(
            explorer_tx_url("polygon", "0x1", false),
            "https://polygonscan.com/tx/0x1"
        );
    }
}
