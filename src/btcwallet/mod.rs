//! Bitcoin key handling: WIF/mnemonic parsing, address + public-key
//! derivation for the four supported address types, and address validation.
//!
//! Private keys never leave this process. The only key-derived values that
//! reach the network are the public key and address (sent to the TeleSwap
//! API so it can build a spendable unsigned transaction).

pub mod psbt;

use std::fmt;
use std::str::FromStr;

use bitcoin::bip32::{DerivationPath, Xpriv};
use bitcoin::key::CompressedPublicKey;
use bitcoin::secp256k1::{All, Secp256k1, SecretKey};
use bitcoin::{Address, Network, NetworkKind, PrivateKey, PublicKey};
use serde_json::{Value, json};

use crate::assets;
use crate::config::SecretValue;
use crate::errors::{Result, TeleswapError};

/// Supported Bitcoin address types (TeleSwap signer `addressType` values).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum BtcAddressType {
    #[default]
    P2wpkh,
    P2pkh,
    #[value(name = "p2sh-p2wpkh")]
    P2shP2wpkh,
    P2tr,
}

impl BtcAddressType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::P2wpkh => "p2wpkh",
            Self::P2pkh => "p2pkh",
            Self::P2shP2wpkh => "p2sh-p2wpkh",
            Self::P2tr => "p2tr",
        }
    }
}

impl fmt::Display for BtcAddressType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A resolved Bitcoin signer: secret key + derived identity.
///
/// `Debug` is hand-written and never prints key material.
pub struct BtcSigner {
    pub(crate) secret_key: SecretKey,
    pub public_key: PublicKey,
    pub address: Address,
    pub address_type: BtcAddressType,
    pub network: Network,
}

impl fmt::Debug for BtcSigner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BtcSigner")
            .field("secret_key", &"[REDACTED]")
            .field("address", &self.address.to_string())
            .field("address_type", &self.address_type)
            .field("network", &self.network)
            .finish()
    }
}

impl BtcSigner {
    /// Build a signer from a WIF-encoded private key.
    pub fn from_wif(
        wif: &SecretValue,
        address_type: BtcAddressType,
        network: Network,
    ) -> Result<Self> {
        let pk = PrivateKey::from_wif(wif.expose().trim())
            .map_err(|e| TeleswapError::KeyManagement(format!("invalid WIF key: {e}")))?;
        let wif_kind = pk.network;
        let want_kind = NetworkKind::from(network);
        if wif_kind != want_kind {
            return Err(TeleswapError::KeyManagement(format!(
                "WIF key is for {} but the CLI is targeting {}; \
                 pass --testnet or use a matching key",
                kind_name(wif_kind),
                kind_name(want_kind),
            )));
        }
        if !pk.compressed && address_type != BtcAddressType::P2pkh {
            return Err(TeleswapError::KeyManagement(format!(
                "uncompressed WIF keys cannot be used with {address_type}; \
                 use a compressed key or --btc-address-type p2pkh"
            )));
        }
        Self::from_secret_key(pk.inner, address_type, network)
    }

    /// Build a signer from a BIP39 mnemonic + derivation path.
    ///
    /// When `path` is None the default from `@teleportdao/configs` is used
    /// (e.g. m/84'/0'/0' for p2wpkh) with `/0/0` appended for the first
    /// address; on testnet the coin type is switched to 1' per BIP44.
    pub fn from_mnemonic(
        mnemonic: &SecretValue,
        path: Option<&str>,
        address_type: BtcAddressType,
        network: Network,
    ) -> Result<Self> {
        let parsed = bip39::Mnemonic::parse_normalized(mnemonic.expose().trim())
            .map_err(|e| TeleswapError::KeyManagement(format!("invalid BIP39 mnemonic: {e}")))?;
        let seed = parsed.to_seed("");
        let full_path = match path {
            Some(p) => p.to_string(),
            None => default_btc_path(address_type, network)?,
        };
        let derivation = DerivationPath::from_str(&full_path).map_err(|e| {
            TeleswapError::KeyManagement(format!("invalid derivation path {full_path:?}: {e}"))
        })?;
        let secp = Secp256k1::new();
        let master = Xpriv::new_master(NetworkKind::from(network), &seed)
            .map_err(|e| TeleswapError::KeyManagement(format!("BIP32 master key: {e}")))?;
        let child = master
            .derive_priv(&secp, &derivation)
            .map_err(|e| TeleswapError::KeyManagement(format!("BIP32 derivation: {e}")))?;
        Self::from_secret_key(child.private_key, address_type, network)
    }

    fn from_secret_key(
        secret_key: SecretKey,
        address_type: BtcAddressType,
        network: Network,
    ) -> Result<Self> {
        let secp = Secp256k1::new();
        let public_key = PublicKey::new(secret_key.public_key(&secp));
        let address = derive_address(&secp, &public_key, address_type, network)?;
        Ok(Self {
            secret_key,
            public_key,
            address,
            address_type,
            network,
        })
    }

    /// Compressed public key as lowercase hex (33 bytes).
    pub fn public_key_hex(&self) -> String {
        self.public_key.to_string()
    }

    /// The TeleSwap `signer` object for `wrap-and-swap-unsigned`.
    pub fn signer_json(&self) -> Value {
        json!({
            "addressType": self.address_type.as_str(),
            "publicKey": self.public_key_hex(),
            "address": self.address.to_string(),
        })
    }
}

/// Default full derivation path (`<purpose-path>/0/0`) for an address type.
pub fn default_btc_path(address_type: BtcAddressType, network: Network) -> Result<String> {
    let base = assets::btc_hd_path(address_type.as_str()).ok_or_else(|| {
        TeleswapError::KeyManagement(format!("no default derivation path for {address_type}"))
    })?;
    let base = if network == Network::Bitcoin {
        base
    } else {
        // BIP44 testnet coin type.
        base.replacen("/0'/", "/1'/", 1)
    };
    Ok(format!("{base}/0/0"))
}

fn derive_address(
    secp: &Secp256k1<All>,
    public_key: &PublicKey,
    address_type: BtcAddressType,
    network: Network,
) -> Result<Address> {
    let compressed = CompressedPublicKey::try_from(*public_key)
        .map_err(|_| TeleswapError::KeyManagement("public key is not compressed".into()))?;
    Ok(match address_type {
        BtcAddressType::P2pkh => Address::p2pkh(*public_key, network),
        BtcAddressType::P2wpkh => Address::p2wpkh(&compressed, network),
        BtcAddressType::P2shP2wpkh => Address::p2shwpkh(&compressed, network),
        BtcAddressType::P2tr => {
            let (xonly, _) = public_key.inner.x_only_public_key();
            Address::p2tr(secp, xonly, None, network)
        }
    })
}

fn kind_name(kind: NetworkKind) -> &'static str {
    match kind {
        NetworkKind::Main => "mainnet",
        NetworkKind::Test => "testnet",
    }
}

/// Validate a Bitcoin address string against the expected network.
pub fn validate_btc_address(address: &str, network: Network) -> Result<Address> {
    let parsed = address
        .parse::<Address<bitcoin::address::NetworkUnchecked>>()
        .map_err(|e| TeleswapError::Validation(format!("invalid Bitcoin address: {e}")))?;
    parsed.require_network(network).map_err(|_| {
        TeleswapError::Validation(format!(
            "Bitcoin address {address} is not valid for {network}; \
             check the --testnet flag matches the address"
        ))
    })
}

/// Validate an EVM address: hex shape plus EIP-55 checksum when mixed-case.
pub fn validate_evm_address(address: &str) -> Result<alloy::primitives::Address> {
    let err = || {
        TeleswapError::Validation(format!(
            "invalid EVM address {address}: bad hex or EIP-55 checksum mismatch"
        ))
    };
    if let Ok(addr) = alloy::primitives::Address::parse_checksummed(address, None) {
        return Ok(addr);
    }
    // Accept all-lowercase / all-uppercase forms (they carry no checksum
    // information); reject mixed-case that failed the checksum above.
    let body = address.strip_prefix("0x").ok_or_else(err)?;
    if body == body.to_lowercase() || body == body.to_uppercase() {
        return address.to_lowercase().parse().map_err(|_| err());
    }
    Err(err())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Well-known BIP39 test vector: "abandon" x11 + "about".
    const TEST_MNEMONIC: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

    fn secret(s: &str) -> SecretValue {
        SecretValue::new(s.to_string())
    }

    #[test]
    fn mnemonic_p2wpkh_matches_bip84_vector() {
        // BIP84 reference vector for m/84'/0'/0'/0/0.
        let signer = BtcSigner::from_mnemonic(
            &secret(TEST_MNEMONIC),
            None,
            BtcAddressType::P2wpkh,
            Network::Bitcoin,
        )
        .unwrap();
        assert_eq!(
            signer.address.to_string(),
            "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu"
        );
        assert_eq!(
            signer.public_key_hex(),
            "0330d54fd0dd420a6e5f8d3624f5f3482cae350f79d5f0753bf5beef9c2d91af3c"
        );
    }

    #[test]
    fn mnemonic_p2pkh_matches_bip44_vector() {
        let signer = BtcSigner::from_mnemonic(
            &secret(TEST_MNEMONIC),
            None,
            BtcAddressType::P2pkh,
            Network::Bitcoin,
        )
        .unwrap();
        assert_eq!(
            signer.address.to_string(),
            "1LqBGSKuX5yYUonjxT5qGfpUsXKYYWeabA"
        );
        assert_eq!(
            signer.public_key_hex(),
            "03aaeb52dd7494c361049de67cc680e83ebcbbbdbeb13637d92cd845f70308af5e"
        );
    }

    #[test]
    fn mnemonic_p2sh_p2wpkh_matches_bip49_vector() {
        let signer = BtcSigner::from_mnemonic(
            &secret(TEST_MNEMONIC),
            None,
            BtcAddressType::P2shP2wpkh,
            Network::Bitcoin,
        )
        .unwrap();
        assert_eq!(
            signer.address.to_string(),
            "37VucYSaXLCAsxYyAPfbSi9eh4iEcbShgf"
        );
    }

    #[test]
    fn mnemonic_p2tr_uses_configs_path() {
        // @teleportdao/configs maps p2tr to m/84'/0'/0' (not BIP86's 86'),
        // so the p2tr address is the taproot encoding of the BIP84 key.
        let signer = BtcSigner::from_mnemonic(
            &secret(TEST_MNEMONIC),
            None,
            BtcAddressType::P2tr,
            Network::Bitcoin,
        )
        .unwrap();
        assert!(signer.address.to_string().starts_with("bc1p"));
        assert_eq!(
            signer.public_key_hex(),
            "0330d54fd0dd420a6e5f8d3624f5f3482cae350f79d5f0753bf5beef9c2d91af3c"
        );
    }

    #[test]
    fn mnemonic_custom_path_bip86_vector() {
        // With an explicit BIP86 path the reference taproot vector holds.
        let signer = BtcSigner::from_mnemonic(
            &secret(TEST_MNEMONIC),
            Some("m/86'/0'/0'/0/0"),
            BtcAddressType::P2tr,
            Network::Bitcoin,
        )
        .unwrap();
        assert_eq!(
            signer.address.to_string(),
            "bc1p5cyxnuxmeuwuvkwfem96lqzszd02n6xdcjrs20cac6yqjjwudpxqkedrcr"
        );
    }

    #[test]
    fn wif_roundtrip_and_network_check() {
        // WIF for the BIP84 first key (derived from the test mnemonic).
        let signer = BtcSigner::from_mnemonic(
            &secret(TEST_MNEMONIC),
            None,
            BtcAddressType::P2wpkh,
            Network::Bitcoin,
        )
        .unwrap();
        let wif = PrivateKey::new(signer.secret_key, NetworkKind::Main).to_wif();
        let from_wif =
            BtcSigner::from_wif(&secret(&wif), BtcAddressType::P2wpkh, Network::Bitcoin).unwrap();
        assert_eq!(from_wif.address, signer.address);

        // Same WIF on testnet must hard-fail.
        let err = BtcSigner::from_wif(&secret(&wif), BtcAddressType::P2wpkh, Network::Testnet)
            .unwrap_err();
        assert!(err.to_string().contains("mainnet"), "{err}");
    }

    #[test]
    fn testnet_mnemonic_derives_testnet_address() {
        let signer = BtcSigner::from_mnemonic(
            &secret(TEST_MNEMONIC),
            None,
            BtcAddressType::P2wpkh,
            Network::Testnet,
        )
        .unwrap();
        assert!(signer.address.to_string().starts_with("tb1q"));
    }

    #[test]
    fn invalid_mnemonic_rejected() {
        let err = BtcSigner::from_mnemonic(
            &secret("not a real mnemonic phrase at all"),
            None,
            BtcAddressType::P2wpkh,
            Network::Bitcoin,
        )
        .unwrap_err();
        assert!(matches!(err, TeleswapError::KeyManagement(_)));
    }

    #[test]
    fn signer_json_shape() {
        let signer = BtcSigner::from_mnemonic(
            &secret(TEST_MNEMONIC),
            None,
            BtcAddressType::P2wpkh,
            Network::Bitcoin,
        )
        .unwrap();
        let v = signer.signer_json();
        assert_eq!(v["addressType"], "p2wpkh");
        assert_eq!(v["address"], "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu");
        assert_eq!(v["publicKey"].as_str().unwrap().len(), 66);
    }

    #[test]
    fn debug_never_prints_key_material() {
        let signer = BtcSigner::from_mnemonic(
            &secret(TEST_MNEMONIC),
            None,
            BtcAddressType::P2wpkh,
            Network::Bitcoin,
        )
        .unwrap();
        let dbg = format!("{signer:?}");
        assert!(dbg.contains("[REDACTED]"));
        let key_hex = signer.secret_key.display_secret().to_string();
        assert!(!dbg.contains(&key_hex), "secret key leaked in Debug");
    }

    #[test]
    fn btc_address_validation_by_network() {
        assert!(
            validate_btc_address(
                "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu",
                Network::Bitcoin
            )
            .is_ok()
        );
        assert!(
            validate_btc_address(
                "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu",
                Network::Testnet
            )
            .is_err()
        );
        assert!(
            validate_btc_address("1LqBGSKuX5yYUonjxT5qGfpUsXKYYWeabA", Network::Bitcoin).is_ok()
        );
        assert!(validate_btc_address("garbage", Network::Bitcoin).is_err());
    }

    #[test]
    fn evm_address_validation() {
        // Correct EIP-55 checksum.
        assert!(validate_evm_address("0x9Ba93c495BECaCb63fc2B9cDBB6e8A2208A13663").is_ok());
        // All-lowercase accepted (no checksum info).
        assert!(validate_evm_address("0x9ba93c495becacb63fc2b9cdbb6e8a2208a13663").is_ok());
        // Broken checksum (mixed case, one letter flipped) rejected.
        assert!(validate_evm_address("0x9bA93c495BECaCb63fc2B9cDBB6e8A2208A13663").is_err());
        // Not hex / wrong length rejected.
        assert!(validate_evm_address("0x1234").is_err());
        assert!(validate_evm_address("nothex").is_err());
    }
}
