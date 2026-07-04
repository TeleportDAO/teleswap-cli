//! Configuration management for `~/.config/teleswap/config.toml`.
//!
//! The config file is written atomically with 0600 permissions from creation.
//! Key material may live here only after explicit consent in
//! `teleswap config setup`; the recommended path is environment variables.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::errors::{Result, TeleswapError};

/// Wrapper that keeps secrets out of Debug/Display output and zeroizes the
/// backing memory on drop. Only `.expose()` yields the value.
pub struct SecretValue(Zeroizing<String>);

impl SecretValue {
    pub fn new(val: String) -> Self {
        Self(Zeroizing::new(val))
    }

    /// Read-only access to the secret. Callers must never log the result.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl Clone for SecretValue {
    fn clone(&self) -> Self {
        Self::new(self.0.to_string())
    }
}

impl std::fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl std::fmt::Display for SecretValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// On-disk configuration format.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct TeleswapConfig {
    #[serde(default)]
    pub keys: KeysConfig,
    #[serde(default)]
    pub settings: SettingsConfig,
}

/// Key material section. All fields optional; `Debug` never prints values.
#[derive(Default, Serialize, Deserialize)]
pub struct KeysConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub btc_private_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub btc_mnemonic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub btc_address_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub btc_derivation_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evm_private_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evm_mnemonic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evm_derivation_path: Option<String>,
}

impl std::fmt::Debug for KeysConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fn redact(v: &Option<String>) -> &'static str {
            if v.is_some() { "[REDACTED]" } else { "None" }
        }
        f.debug_struct("KeysConfig")
            .field("btc_private_key", &redact(&self.btc_private_key))
            .field("btc_mnemonic", &redact(&self.btc_mnemonic))
            .field("btc_address_type", &self.btc_address_type)
            .field("btc_derivation_path", &self.btc_derivation_path)
            .field("evm_private_key", &redact(&self.evm_private_key))
            .field("evm_mnemonic", &redact(&self.evm_mnemonic))
            .field("evm_derivation_path", &self.evm_derivation_path)
            .finish()
    }
}

/// General settings section.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SettingsConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub testnet: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub btc_api_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rpc_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub third_party_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
}

/// Returns the config directory path: `~/.config/teleswap/`.
pub fn config_dir() -> Result<PathBuf> {
    let base = dirs::config_dir()
        .ok_or_else(|| TeleswapError::Config("Cannot determine config directory".into()))?;
    Ok(base.join("teleswap"))
}

/// Returns the full path to the config file.
pub fn config_path() -> Result<PathBuf> {
    Ok(config_dir()?.join("config.toml"))
}

/// Load configuration from disk. Returns defaults if the file does not exist.
pub fn load() -> Result<TeleswapConfig> {
    let path = config_path()?;
    if !path.exists() {
        return Ok(TeleswapConfig::default());
    }
    let contents = fs::read_to_string(&path)?;
    Ok(toml::from_str(&contents)?)
}

/// Save configuration atomically with 0600 permissions from creation.
pub fn save(cfg: &TeleswapConfig) -> Result<()> {
    let dir = config_dir()?;
    fs::create_dir_all(&dir)?;
    let path = dir.join("config.toml");
    let contents = toml::to_string_pretty(cfg)
        .map_err(|e| TeleswapError::Config(format!("TOML serialize error: {e}")))?;
    atomic_write_restricted(&path, contents.as_bytes())
}

#[cfg(unix)]
fn atomic_write_restricted(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let dir = path
        .parent()
        .ok_or_else(|| TeleswapError::Config("config path has no parent directory".into()))?;
    let tmp_path = dir.join(".config.toml.tmp");

    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp_path)?;
    file.write_all(data)?;
    file.sync_all()?;
    fs::rename(&tmp_path, path)?;
    Ok(())
}

#[cfg(not(unix))]
fn atomic_write_restricted(path: &Path, data: &[u8]) -> Result<()> {
    fs::write(path, data)?;
    Ok(())
}

/// Normalize a raw `env::var` result: both unset and empty-string count as
/// absent. Plugin hosts pass empty strings for blank fields; treating those
/// as real values would shadow the config file with a broken credential.
pub fn env_value(name: &str) -> Option<String> {
    env::var(name).ok().filter(|s| !s.is_empty())
}

/// Read a secret from stdin (one line, trimmed).
pub fn read_secret_from_stdin() -> Result<SecretValue> {
    let mut buf = String::new();
    let n = std::io::stdin()
        .read_line(&mut buf)
        .map_err(TeleswapError::Io)?;
    let trimmed = buf.trim().to_string();
    if n == 0 || trimmed.is_empty() {
        return Err(TeleswapError::KeyManagement(
            "Empty key received from stdin — did you forget to pipe input?".into(),
        ));
    }
    Ok(SecretValue::new(trimmed))
}

/// Read a secret from a file path.
pub fn read_secret_from_file(path: &Path) -> Result<SecretValue> {
    let contents = fs::read_to_string(path)?;
    let trimmed = contents.trim().to_string();
    if trimmed.is_empty() {
        return Err(TeleswapError::KeyManagement(format!(
            "Empty key read from file: {}",
            path.display()
        )));
    }
    Ok(SecretValue::new(trimmed))
}

/// Mask for display: last 4 characters only (`****wxyz`), or `****` for
/// short values. Never used on raw private keys — only on addresses or
/// values the user asked to inspect.
pub fn mask_string(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= 8 {
        return "****".to_string();
    }
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("****{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_value_debug_and_display_are_redacted() {
        let secret =
            SecretValue::new("cVt4o7BGAig1UXywgGSmARhxMdzP5qvQsxKkSsc1XEkw3tDTQFpy".into());
        assert_eq!(format!("{secret:?}"), "[REDACTED]");
        assert_eq!(format!("{secret}"), "[REDACTED]");
    }

    #[test]
    fn keys_config_debug_never_prints_material() {
        let keys = KeysConfig {
            btc_private_key: Some("L1aW4aubDFB7yfras2S1mN3bqg9nwySY8nkoLmJebSLD5BWv3ENZ".into()),
            btc_mnemonic: Some("abandon abandon about".into()),
            evm_private_key: Some("0xdeadbeef".into()),
            evm_mnemonic: Some("legal winner thank".into()),
            ..Default::default()
        };
        let debug = format!("{keys:?}");
        assert!(!debug.contains("L1aW4aub"), "WIF leaked: {debug}");
        assert!(!debug.contains("abandon"), "mnemonic leaked: {debug}");
        assert!(!debug.contains("deadbeef"), "hex key leaked: {debug}");
        assert!(!debug.contains("winner"), "mnemonic leaked: {debug}");
        assert!(debug.contains("[REDACTED]"));
    }

    #[test]
    fn mask_string_behaviour() {
        assert_eq!(mask_string("short"), "****");
        assert_eq!(mask_string("exactly8"), "****");
        assert_eq!(mask_string("0x9Ba93c495BECaCb"), "****CaCb");
    }

    #[test]
    fn config_roundtrip_preserves_sections() {
        let cfg = TeleswapConfig {
            keys: KeysConfig {
                btc_address_type: Some("p2wpkh".into()),
                ..Default::default()
            },
            settings: SettingsConfig {
                output: Some("json".into()),
                third_party_id: Some(42),
                testnet: Some(true),
                ..Default::default()
            },
        };
        let s = toml::to_string_pretty(&cfg).unwrap();
        let back: TeleswapConfig = toml::from_str(&s).unwrap();
        assert_eq!(back.keys.btc_address_type.as_deref(), Some("p2wpkh"));
        assert_eq!(back.settings.output.as_deref(), Some("json"));
        assert_eq!(back.settings.third_party_id, Some(42));
        assert_eq!(back.settings.testnet, Some(true));
    }

    #[test]
    fn empty_config_file_parses_to_defaults() {
        let cfg: TeleswapConfig = toml::from_str("").unwrap();
        assert!(cfg.keys.btc_private_key.is_none());
        assert!(cfg.settings.output.is_none());
    }
}
