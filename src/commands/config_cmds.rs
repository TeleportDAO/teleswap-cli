//! `teleswap config ...` — setup wizard, show, set/unset, path.
//!
//! Key material in `config show` output is never printed; only *derived
//! addresses* and the active source are shown. Storing keys in the config
//! file requires explicit consent after a displayed warning.

use std::io::IsTerminal;

use serde_json::json;

use crate::AppContext;
use crate::config::{self, SecretValue, TeleswapConfig};
use crate::errors::{Result, TeleswapError};
use crate::output::CommandOutput;
use crate::wallet;

const SETTING_KEYS: &[&str] = &[
    "settings.output",
    "settings.testnet",
    "settings.api_url",
    "settings.btc_api_url",
    "settings.rpc_url",
    "settings.third_party_id",
    "settings.timeout",
];
const KEY_KEYS: &[&str] = &[
    "keys.btc_private_key",
    "keys.btc_mnemonic",
    "keys.btc_address_type",
    "keys.btc_derivation_path",
    "keys.evm_private_key",
    "keys.evm_mnemonic",
    "keys.evm_derivation_path",
];

/// `teleswap config path`
pub fn path() -> Result<CommandOutput> {
    let p = config::config_path()?;
    Ok(CommandOutput::key_value(
        json!({"path": p.display().to_string()}),
        vec![("Config path", p.display().to_string())],
    ))
}

/// `teleswap config show` — settings + which key sources are active.
pub fn show(ctx: &AppContext) -> Result<CommandOutput> {
    let cfg = &ctx.config;
    let mut pairs: Vec<(&str, String)> = vec![
        ("Config file", config::config_path()?.display().to_string()),
        ("API URL", ctx.api_url.clone()),
        ("Bitcoin API URL", ctx.btc_api_url.clone()),
        (
            "RPC override",
            ctx.rpc_url.clone().unwrap_or_else(|| "(from API)".into()),
        ),
        ("Testnet", ctx.testnet.to_string()),
        (
            "Third-party ID",
            ctx.third_party_id
                .map(|v| v.to_string())
                .unwrap_or_else(|| "(none)".into()),
        ),
        ("Timeout", format!("{}s", ctx.timeout_secs)),
    ];

    // Key status: derived addresses only, never material.
    let btc = wallet::resolve_btc_signer(&ctx.key_flags, cfg, ctx.testnet);
    pairs.push((
        "Bitcoin key",
        match &btc {
            Ok(Some(w)) => format!(
                "configured via {} → {} ({})",
                w.source, w.signer.address, w.signer.address_type
            ),
            Ok(None) => "not configured".into(),
            Err(e) => format!("INVALID: {e}"),
        },
    ));
    let evm = wallet::resolve_evm_signer(&ctx.key_flags, cfg);
    pairs.push((
        "EVM key",
        match &evm {
            Ok(Some(w)) => format!("configured via {} → {}", w.source, w.address()),
            Ok(None) => "not configured".into(),
            Err(e) => format!("INVALID: {e}"),
        },
    ));

    let data = json!({
        "config_path": config::config_path()?.display().to_string(),
        "api_url": ctx.api_url,
        "btc_api_url": ctx.btc_api_url,
        "rpc_url": ctx.rpc_url,
        "testnet": ctx.testnet,
        "third_party_id": ctx.third_party_id,
        "timeout": ctx.timeout_secs,
        "btc_key": match &btc {
            Ok(Some(w)) => json!({
                "configured": true,
                "source": w.source.to_string(),
                "address": w.signer.address.to_string(),
                "address_type": w.signer.address_type.as_str(),
            }),
            Ok(None) => json!({"configured": false}),
            Err(e) => json!({"configured": true, "error": e.to_string()}),
        },
        "evm_key": match &evm {
            Ok(Some(w)) => json!({
                "configured": true,
                "source": w.source.to_string(),
                "address": w.address().to_string(),
            }),
            Ok(None) => json!({"configured": false}),
            Err(e) => json!({"configured": true, "error": e.to_string()}),
        },
    });
    Ok(CommandOutput::key_value(data, pairs))
}

fn is_key_field(key: &str) -> bool {
    matches!(
        key,
        "keys.btc_private_key" | "keys.btc_mnemonic" | "keys.evm_private_key" | "keys.evm_mnemonic"
    )
}

fn apply_set(cfg: &mut TeleswapConfig, key: &str, value: &str) -> Result<()> {
    match key {
        "settings.output" => {
            if !["table", "json"].contains(&value) {
                return Err(TeleswapError::Validation(
                    "settings.output must be table or json".into(),
                ));
            }
            cfg.settings.output = Some(value.into());
        }
        "settings.testnet" => {
            cfg.settings.testnet = Some(value.parse().map_err(|_| {
                TeleswapError::Validation("settings.testnet must be true or false".into())
            })?);
        }
        "settings.api_url" => cfg.settings.api_url = Some(value.into()),
        "settings.btc_api_url" => cfg.settings.btc_api_url = Some(value.into()),
        "settings.rpc_url" => cfg.settings.rpc_url = Some(value.into()),
        "settings.third_party_id" => {
            cfg.settings.third_party_id = Some(value.parse().map_err(|_| {
                TeleswapError::Validation("settings.third_party_id must be an integer".into())
            })?);
        }
        "settings.timeout" => {
            cfg.settings.timeout = Some(value.parse().map_err(|_| {
                TeleswapError::Validation("settings.timeout must be an integer (seconds)".into())
            })?);
        }
        "keys.btc_private_key" => cfg.keys.btc_private_key = Some(value.into()),
        "keys.btc_mnemonic" => cfg.keys.btc_mnemonic = Some(value.into()),
        "keys.btc_address_type" => {
            if wallet::parse_address_type(value).is_none() {
                return Err(TeleswapError::Validation(
                    "keys.btc_address_type must be one of p2wpkh, p2pkh, p2sh-p2wpkh, p2tr".into(),
                ));
            }
            cfg.keys.btc_address_type = Some(value.to_lowercase());
        }
        "keys.btc_derivation_path" => cfg.keys.btc_derivation_path = Some(value.into()),
        "keys.evm_private_key" => cfg.keys.evm_private_key = Some(value.into()),
        "keys.evm_mnemonic" => cfg.keys.evm_mnemonic = Some(value.into()),
        "keys.evm_derivation_path" => cfg.keys.evm_derivation_path = Some(value.into()),
        _ => {
            return Err(TeleswapError::Validation(format!(
                "unknown config key {key:?}; valid keys: {}",
                SETTING_KEYS
                    .iter()
                    .chain(KEY_KEYS.iter())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
    }
    Ok(())
}

fn apply_unset(cfg: &mut TeleswapConfig, key: &str) -> Result<()> {
    match key {
        "settings.output" => cfg.settings.output = None,
        "settings.testnet" => cfg.settings.testnet = None,
        "settings.api_url" => cfg.settings.api_url = None,
        "settings.btc_api_url" => cfg.settings.btc_api_url = None,
        "settings.rpc_url" => cfg.settings.rpc_url = None,
        "settings.third_party_id" => cfg.settings.third_party_id = None,
        "settings.timeout" => cfg.settings.timeout = None,
        "keys.btc_private_key" => cfg.keys.btc_private_key = None,
        "keys.btc_mnemonic" => cfg.keys.btc_mnemonic = None,
        "keys.btc_address_type" => cfg.keys.btc_address_type = None,
        "keys.btc_derivation_path" => cfg.keys.btc_derivation_path = None,
        "keys.evm_private_key" => cfg.keys.evm_private_key = None,
        "keys.evm_mnemonic" => cfg.keys.evm_mnemonic = None,
        "keys.evm_derivation_path" => cfg.keys.evm_derivation_path = None,
        _ => {
            return Err(TeleswapError::Validation(format!(
                "unknown config key {key:?}"
            )));
        }
    }
    Ok(())
}

/// `teleswap config set <key> <value>`
pub fn set(ctx: &AppContext, key: &str, value: &str) -> Result<CommandOutput> {
    if is_key_field(key) {
        crate::output::warn(
            "The key value was passed on the command line and is visible in \
             process listings and shell history. It will be stored in \
             plaintext (0600). Environment variables are the recommended \
             alternative: TELESWAP_BTC_PRIVATE_KEY / TELESWAP_EVM_PRIVATE_KEY.",
        );
        if !ctx.yes {
            super::confirm_or_abort(ctx, "Store this key in the config file")?;
        }
    }
    let mut cfg = config::load()?;
    apply_set(&mut cfg, key, value)?;
    config::save(&cfg)?;
    let shown = if is_key_field(key) {
        "[REDACTED]"
    } else {
        value
    };
    Ok(CommandOutput::message(&format!("Set {key} = {shown}")))
}

/// `teleswap config unset <key>`
pub fn unset(key: &str) -> Result<CommandOutput> {
    let mut cfg = config::load()?;
    apply_unset(&mut cfg, key)?;
    config::save(&cfg)?;
    Ok(CommandOutput::message(&format!("Unset {key}")))
}

/// `teleswap config setup` — interactive first-run wizard.
pub fn setup(_ctx: &AppContext) -> Result<CommandOutput> {
    if !std::io::stdin().is_terminal() {
        return Err(TeleswapError::Validation(
            "config setup is interactive; use `teleswap config set <key> <value>` \
             or environment variables in scripts"
                .into(),
        ));
    }
    eprintln!("TeleSwap CLI setup");
    eprintln!("──────────────────");
    eprintln!("All quote/status/history commands work with no keys at all.");
    eprintln!("Keys are only needed to execute wrap (Bitcoin key) or unwrap (EVM key).");
    eprintln!();
    eprintln!("Key storage options, most secure first:");
    eprintln!(
        "  1. environment variables ({} / {})",
        wallet::ENV_BTC_KEY,
        wallet::ENV_EVM_KEY
    );
    eprintln!("  2. this config file (plaintext on disk, 0600 permissions)");
    eprintln!();

    let mut cfg = config::load()?;

    let output: String = dialoguer::Select::new()
        .with_prompt("Default output format")
        .items(["table", "json"])
        .default(0)
        .interact()
        .map(|i| {
            if i == 0 {
                "table".into()
            } else {
                "json".into()
            }
        })
        .map_err(prompt_err)?;
    cfg.settings.output = Some(output);

    let testnet = dialoguer::Confirm::new()
        .with_prompt("Use testnet by default?")
        .default(false)
        .interact()
        .map_err(prompt_err)?;
    cfg.settings.testnet = Some(testnet);

    if dialoguer::Confirm::new()
        .with_prompt("Store a Bitcoin key in the config file? (env vars are safer)")
        .default(false)
        .interact()
        .map_err(prompt_err)?
    {
        let kind = dialoguer::Select::new()
            .with_prompt("Bitcoin key type")
            .items(["WIF private key", "BIP39 mnemonic"])
            .default(0)
            .interact()
            .map_err(prompt_err)?;
        let secret: String = dialoguer::Password::new()
            .with_prompt(if kind == 0 {
                "WIF key (input hidden)"
            } else {
                "Mnemonic (input hidden)"
            })
            .interact()
            .map_err(prompt_err)?;
        let types = ["p2wpkh", "p2pkh", "p2sh-p2wpkh", "p2tr"];
        let at = dialoguer::Select::new()
            .with_prompt("Address type")
            .items(types)
            .default(0)
            .interact()
            .map_err(prompt_err)?;
        // Validate before persisting.
        let network = if testnet {
            bitcoin::Network::Testnet
        } else {
            bitcoin::Network::Bitcoin
        };
        let at_parsed = wallet::parse_address_type(types[at]).expect("static list");
        let sv = SecretValue::new(secret.clone());
        let signer = if kind == 0 {
            crate::btcwallet::BtcSigner::from_wif(&sv, at_parsed, network)?
        } else {
            crate::btcwallet::BtcSigner::from_mnemonic(&sv, None, at_parsed, network)?
        };
        eprintln!("  Derived address: {}", signer.address);
        if kind == 0 {
            cfg.keys.btc_private_key = Some(secret);
        } else {
            cfg.keys.btc_mnemonic = Some(secret);
        }
        cfg.keys.btc_address_type = Some(types[at].to_string());
    }

    if dialoguer::Confirm::new()
        .with_prompt("Store an EVM key in the config file? (env vars are safer)")
        .default(false)
        .interact()
        .map_err(prompt_err)?
    {
        let kind = dialoguer::Select::new()
            .with_prompt("EVM key type")
            .items(["hex private key", "BIP39 mnemonic"])
            .default(0)
            .interact()
            .map_err(prompt_err)?;
        let secret: String = dialoguer::Password::new()
            .with_prompt(if kind == 0 {
                "Private key 0x… (input hidden)"
            } else {
                "Mnemonic (input hidden)"
            })
            .interact()
            .map_err(prompt_err)?;
        let flags = wallet::KeyFlags {
            evm_key: (kind == 0).then(|| SecretValue::new(secret.clone())),
            evm_mnemonic: (kind == 1).then(|| SecretValue::new(secret.clone())),
            ..Default::default()
        };
        let resolved =
            wallet::resolve_evm_signer(&flags, &TeleswapConfig::default())?.expect("key provided");
        eprintln!("  Derived address: {}", resolved.address());
        if kind == 0 {
            cfg.keys.evm_private_key = Some(secret);
        } else {
            cfg.keys.evm_mnemonic = Some(secret);
        }
    }

    config::save(&cfg)?;
    Ok(CommandOutput::message(&format!(
        "Configuration saved to {}",
        config::config_path()?.display()
    )))
}

fn prompt_err(e: dialoguer::Error) -> TeleswapError {
    TeleswapError::Other(anyhow::anyhow!("prompt failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_and_unset_roundtrip_in_memory() {
        let mut cfg = TeleswapConfig::default();
        apply_set(&mut cfg, "settings.output", "json").unwrap();
        assert_eq!(cfg.settings.output.as_deref(), Some("json"));
        apply_set(&mut cfg, "settings.third_party_id", "42").unwrap();
        assert_eq!(cfg.settings.third_party_id, Some(42));
        apply_unset(&mut cfg, "settings.output").unwrap();
        assert!(cfg.settings.output.is_none());
    }

    #[test]
    fn set_validates_values() {
        let mut cfg = TeleswapConfig::default();
        assert!(apply_set(&mut cfg, "settings.output", "yaml").is_err());
        assert!(apply_set(&mut cfg, "settings.testnet", "maybe").is_err());
        assert!(apply_set(&mut cfg, "keys.btc_address_type", "p2sh").is_err());
        assert!(apply_set(&mut cfg, "not.a.key", "v").is_err());
    }

    #[test]
    fn key_fields_detected_for_redaction() {
        assert!(is_key_field("keys.btc_private_key"));
        assert!(is_key_field("keys.evm_mnemonic"));
        assert!(!is_key_field("settings.output"));
        assert!(!is_key_field("keys.btc_address_type"));
    }
}
