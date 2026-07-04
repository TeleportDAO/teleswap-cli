//! Unified key resolution: flags > environment > config file.
//!
//! Read-only commands never touch this module. Key-requiring commands call
//! `require_btc_signer` / `require_evm_signer`, which fail with an
//! actionable `key_management` error when nothing is configured. A key that
//! is configured but malformed is always a hard error — it never silently
//! falls through to a lower-precedence source.

use alloy::signers::local::PrivateKeySigner;
use bitcoin::Network;

use crate::btcwallet::{BtcAddressType, BtcSigner};
use crate::config::{self, SecretValue, TeleswapConfig};
use crate::errors::{Result, TeleswapError};

pub const DEFAULT_EVM_DERIVATION_PATH: &str = "m/44'/60'/0'/0/0";

pub const ENV_BTC_KEY: &str = "TELESWAP_BTC_PRIVATE_KEY";
pub const ENV_BTC_MNEMONIC: &str = "TELESWAP_BTC_MNEMONIC";
pub const ENV_EVM_KEY: &str = "TELESWAP_EVM_PRIVATE_KEY";
pub const ENV_EVM_MNEMONIC: &str = "TELESWAP_EVM_MNEMONIC";

/// Raw key-source inputs collected from global CLI flags.
#[derive(Default)]
pub struct KeyFlags {
    pub btc_key: Option<SecretValue>,
    pub btc_mnemonic: Option<SecretValue>,
    pub btc_derivation_path: Option<String>,
    pub btc_address_type: Option<BtcAddressType>,
    pub evm_key: Option<SecretValue>,
    pub evm_mnemonic: Option<SecretValue>,
    pub evm_derivation_path: Option<String>,
}

impl std::fmt::Debug for KeyFlags {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyFlags")
            .field("btc_key", &self.btc_key.as_ref().map(|_| "[REDACTED]"))
            .field(
                "btc_mnemonic",
                &self.btc_mnemonic.as_ref().map(|_| "[REDACTED]"),
            )
            .field("btc_derivation_path", &self.btc_derivation_path)
            .field("btc_address_type", &self.btc_address_type)
            .field("evm_key", &self.evm_key.as_ref().map(|_| "[REDACTED]"))
            .field(
                "evm_mnemonic",
                &self.evm_mnemonic.as_ref().map(|_| "[REDACTED]"),
            )
            .field("evm_derivation_path", &self.evm_derivation_path)
            .finish()
    }
}

/// Where a resolved key came from (shown in `config show` and confirmations).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySource {
    Flag,
    Env,
    Config,
}

impl std::fmt::Display for KeySource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Flag => write!(f, "command-line flag"),
            Self::Env => write!(f, "environment variable"),
            Self::Config => write!(f, "config file"),
        }
    }
}

/// A resolved EVM signer plus provenance.
pub struct EvmWallet {
    pub signer: PrivateKeySigner,
    pub source: KeySource,
}

impl EvmWallet {
    pub fn address(&self) -> alloy::primitives::Address {
        self.signer.address()
    }
}

impl std::fmt::Debug for EvmWallet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EvmWallet")
            .field("address", &self.address())
            .field("source", &self.source)
            .field("signer", &"[REDACTED]")
            .finish()
    }
}

/// A resolved BTC signer plus provenance.
pub struct BtcWallet {
    pub signer: BtcSigner,
    pub source: KeySource,
}

impl std::fmt::Debug for BtcWallet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BtcWallet")
            .field("address", &self.signer.address.to_string())
            .field("source", &self.source)
            .field("signer", &"[REDACTED]")
            .finish()
    }
}

fn btc_network(testnet: bool) -> Network {
    if testnet {
        Network::Testnet
    } else {
        Network::Bitcoin
    }
}

/// Resolve the BTC signing key. `Ok(None)` means "nothing configured";
/// a configured-but-invalid key is an error.
pub fn resolve_btc_signer(
    flags: &KeyFlags,
    cfg: &TeleswapConfig,
    testnet: bool,
) -> Result<Option<BtcWallet>> {
    let network = btc_network(testnet);
    let address_type = flags
        .btc_address_type
        .or_else(|| {
            cfg.keys
                .btc_address_type
                .as_deref()
                .and_then(parse_address_type)
        })
        .unwrap_or_default();
    let path = flags
        .btc_derivation_path
        .clone()
        .or_else(|| cfg.keys.btc_derivation_path.clone());

    let build_wif = |wif: &SecretValue, source| -> Result<Option<BtcWallet>> {
        Ok(Some(BtcWallet {
            signer: BtcSigner::from_wif(wif, address_type, network)?,
            source,
        }))
    };
    let build_mnemonic = |m: &SecretValue, source| -> Result<Option<BtcWallet>> {
        Ok(Some(BtcWallet {
            signer: BtcSigner::from_mnemonic(m, path.as_deref(), address_type, network)?,
            source,
        }))
    };

    if let Some(ref wif) = flags.btc_key {
        return build_wif(wif, KeySource::Flag);
    }
    if let Some(ref m) = flags.btc_mnemonic {
        return build_mnemonic(m, KeySource::Flag);
    }
    if let Some(wif) = config::env_value(ENV_BTC_KEY) {
        return build_wif(&SecretValue::new(wif), KeySource::Env);
    }
    if let Some(m) = config::env_value(ENV_BTC_MNEMONIC) {
        return build_mnemonic(&SecretValue::new(m), KeySource::Env);
    }
    if let Some(ref wif) = cfg.keys.btc_private_key {
        return build_wif(&SecretValue::new(wif.clone()), KeySource::Config);
    }
    if let Some(ref m) = cfg.keys.btc_mnemonic {
        return build_mnemonic(&SecretValue::new(m.clone()), KeySource::Config);
    }
    Ok(None)
}

/// Resolve the EVM signing key. Same contract as [`resolve_btc_signer`].
pub fn resolve_evm_signer(flags: &KeyFlags, cfg: &TeleswapConfig) -> Result<Option<EvmWallet>> {
    let path = flags
        .evm_derivation_path
        .clone()
        .or_else(|| cfg.keys.evm_derivation_path.clone())
        .unwrap_or_else(|| DEFAULT_EVM_DERIVATION_PATH.to_string());

    let build_key = |key: &SecretValue, source| -> Result<Option<EvmWallet>> {
        let signer = key
            .expose()
            .trim()
            .trim_start_matches("0x")
            .parse::<PrivateKeySigner>()
            .map_err(|e| TeleswapError::KeyManagement(format!("invalid EVM private key: {e}")))?;
        Ok(Some(EvmWallet { signer, source }))
    };
    // BIP39 seed + BIP32 derivation via the bitcoin crate (the curve is the
    // same secp256k1); only the final 32-byte key ever reaches alloy.
    let build_mnemonic = |m: &SecretValue, source| -> Result<Option<EvmWallet>> {
        let mnemonic = bip39::Mnemonic::parse_normalized(m.expose().trim())
            .map_err(|e| TeleswapError::KeyManagement(format!("invalid EVM mnemonic: {e}")))?;
        let derivation: bitcoin::bip32::DerivationPath = path.parse().map_err(|e| {
            TeleswapError::KeyManagement(format!("invalid EVM derivation path {path:?}: {e}"))
        })?;
        let master = bitcoin::bip32::Xpriv::new_master(Network::Bitcoin, &mnemonic.to_seed(""))
            .map_err(|e| TeleswapError::KeyManagement(format!("invalid EVM mnemonic: {e}")))?;
        let child = master
            .derive_priv(&bitcoin::secp256k1::Secp256k1::signing_only(), &derivation)
            .map_err(|e| TeleswapError::KeyManagement(format!("EVM key derivation failed: {e}")))?;
        let signer = PrivateKeySigner::from_slice(&child.private_key.secret_bytes())
            .map_err(|e| TeleswapError::KeyManagement(format!("derived EVM key invalid: {e}")))?;
        Ok(Some(EvmWallet { signer, source }))
    };

    if let Some(ref key) = flags.evm_key {
        return build_key(key, KeySource::Flag);
    }
    if let Some(ref m) = flags.evm_mnemonic {
        return build_mnemonic(m, KeySource::Flag);
    }
    if let Some(key) = config::env_value(ENV_EVM_KEY) {
        return build_key(&SecretValue::new(key), KeySource::Env);
    }
    if let Some(m) = config::env_value(ENV_EVM_MNEMONIC) {
        return build_mnemonic(&SecretValue::new(m), KeySource::Env);
    }
    if let Some(ref key) = cfg.keys.evm_private_key {
        return build_key(&SecretValue::new(key.clone()), KeySource::Config);
    }
    if let Some(ref m) = cfg.keys.evm_mnemonic {
        return build_mnemonic(&SecretValue::new(m.clone()), KeySource::Config);
    }
    Ok(None)
}

/// Like [`resolve_btc_signer`] but "not configured" is an error.
pub fn require_btc_signer(
    flags: &KeyFlags,
    cfg: &TeleswapConfig,
    testnet: bool,
) -> Result<BtcWallet> {
    resolve_btc_signer(flags, cfg, testnet)?.ok_or_else(|| {
        TeleswapError::KeyManagement(format!(
            "no Bitcoin key configured. Set {ENV_BTC_KEY} (WIF) or {ENV_BTC_MNEMONIC}, \
             pass --btc-key/--btc-mnemonic (or the -stdin/-file variants), \
             or run `teleswap config setup`"
        ))
    })
}

/// Like [`resolve_evm_signer`] but "not configured" is an error.
pub fn require_evm_signer(flags: &KeyFlags, cfg: &TeleswapConfig) -> Result<EvmWallet> {
    resolve_evm_signer(flags, cfg)?.ok_or_else(|| {
        TeleswapError::KeyManagement(format!(
            "no EVM key configured. Set {ENV_EVM_KEY} (0x-hex) or {ENV_EVM_MNEMONIC}, \
             pass --evm-key/--evm-mnemonic (or the -stdin/-file variants), \
             or run `teleswap config setup`"
        ))
    })
}

pub fn parse_address_type(s: &str) -> Option<BtcAddressType> {
    match s.to_lowercase().as_str() {
        "p2wpkh" => Some(BtcAddressType::P2wpkh),
        "p2pkh" => Some(BtcAddressType::P2pkh),
        "p2sh-p2wpkh" | "p2shp2wpkh" => Some(BtcAddressType::P2shP2wpkh),
        "p2tr" => Some(BtcAddressType::P2tr),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_MNEMONIC: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
    // Hardhat/Foundry well-known throwaway key #0.
    const TEST_EVM_KEY: &str = "0xac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80";

    fn flags_with_evm_key(key: &str) -> KeyFlags {
        KeyFlags {
            evm_key: Some(SecretValue::new(key.into())),
            ..Default::default()
        }
    }

    #[test]
    fn evm_key_from_flag_resolves() {
        let wallet = resolve_evm_signer(
            &flags_with_evm_key(TEST_EVM_KEY),
            &TeleswapConfig::default(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            wallet.address().to_string(),
            "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266"
        );
        assert_eq!(wallet.source, KeySource::Flag);
    }

    #[test]
    fn evm_mnemonic_default_path_matches_known_vector() {
        // "test test ... junk" is the canonical hardhat mnemonic; account 0
        // must equal the address of TEST_EVM_KEY.
        let flags = KeyFlags {
            evm_mnemonic: Some(SecretValue::new(
                "test test test test test test test test test test test junk".into(),
            )),
            ..Default::default()
        };
        let wallet = resolve_evm_signer(&flags, &TeleswapConfig::default())
            .unwrap()
            .unwrap();
        assert_eq!(
            wallet.address().to_string(),
            "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266"
        );
    }

    #[test]
    fn invalid_evm_key_is_hard_error_not_fallthrough() {
        let cfg = TeleswapConfig {
            keys: crate::config::KeysConfig {
                evm_private_key: Some(TEST_EVM_KEY.trim_start_matches("0x").into()),
                ..Default::default()
            },
            ..Default::default()
        };
        // Flag has a broken key AND config has a valid one: must error.
        let err = resolve_evm_signer(&flags_with_evm_key("0xnothex"), &cfg).unwrap_err();
        assert!(matches!(err, TeleswapError::KeyManagement(_)));
        // Config-only resolution works.
        let wallet = resolve_evm_signer(&KeyFlags::default(), &cfg).unwrap();
        // Env vars may leak into test runs; only assert when clean.
        if std::env::var(ENV_EVM_KEY).is_err() && std::env::var(ENV_EVM_MNEMONIC).is_err() {
            assert_eq!(wallet.unwrap().source, KeySource::Config);
        }
    }

    #[test]
    fn btc_mnemonic_from_flag_resolves_with_address_type() {
        let flags = KeyFlags {
            btc_mnemonic: Some(SecretValue::new(TEST_MNEMONIC.into())),
            btc_address_type: Some(BtcAddressType::P2wpkh),
            ..Default::default()
        };
        let wallet = resolve_btc_signer(&flags, &TeleswapConfig::default(), false)
            .unwrap()
            .unwrap();
        assert_eq!(
            wallet.signer.address.to_string(),
            "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu"
        );
    }

    #[test]
    fn nothing_configured_resolves_to_none_and_require_errors() {
        // NB: assumes TELESWAP_* env vars are not set in the test runner.
        if std::env::var(ENV_BTC_KEY).is_ok() || std::env::var(ENV_BTC_MNEMONIC).is_ok() {
            return;
        }
        let none =
            resolve_btc_signer(&KeyFlags::default(), &TeleswapConfig::default(), false).unwrap();
        assert!(none.is_none());
        let err = require_btc_signer(&KeyFlags::default(), &TeleswapConfig::default(), false)
            .unwrap_err();
        assert_eq!(err.exit_code(), 3);
        assert!(err.to_string().contains("TELESWAP_BTC_PRIVATE_KEY"));
    }

    #[test]
    fn address_type_parsing() {
        assert_eq!(parse_address_type("p2wpkh"), Some(BtcAddressType::P2wpkh));
        assert_eq!(parse_address_type("P2TR"), Some(BtcAddressType::P2tr));
        assert_eq!(
            parse_address_type("p2sh-p2wpkh"),
            Some(BtcAddressType::P2shP2wpkh)
        );
        assert_eq!(parse_address_type("bogus"), None);
    }

    #[test]
    fn debug_output_redacts_everything() {
        let flags = KeyFlags {
            btc_key: Some(SecretValue::new("cVt4o7BGAig1UXywgGSmARhxMdzP5qvQs".into())),
            evm_key: Some(SecretValue::new(TEST_EVM_KEY.into())),
            ..Default::default()
        };
        let dbg = format!("{flags:?}");
        assert!(!dbg.contains("cVt4o7"), "BTC key leaked: {dbg}");
        assert!(!dbg.contains("ac0974"), "EVM key leaked: {dbg}");
    }
}
