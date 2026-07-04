use std::process;

use clap::Parser;

use teleswap_cli::config::{self, SecretValue};
use teleswap_cli::errors::TeleswapError;
use teleswap_cli::output::OutputFormat;
use teleswap_cli::wallet::KeyFlags;
use teleswap_cli::{AppContext, Cli, api, validate_base_url};

fn exit_with(format: OutputFormat, err: &TeleswapError) -> ! {
    teleswap_cli::output::render_error(format, err);
    process::exit(err.exit_code());
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();

    // Config file feeds defaults; flags and env vars override it.
    let cfg = config::load().unwrap_or_else(|e| {
        teleswap_cli::output::warn(&format!("config file ignored: {e}"));
        config::TeleswapConfig::default()
    });

    let format = cli
        .output
        .or(match cfg.settings.output.as_deref() {
            Some("json") => Some(OutputFormat::Json),
            Some("table") => Some(OutputFormat::Table),
            _ => None,
        })
        .unwrap_or_default();

    // Raw key flags leak into argv / shell history; warn once.
    if cli.btc_key.is_some() {
        teleswap_cli::output::warn(
            "--btc-key on the command line is visible in process listings and shell \
             history; prefer --btc-key-stdin, --btc-key-file, or TELESWAP_BTC_PRIVATE_KEY.",
        );
    }
    if cli.evm_key.is_some() {
        teleswap_cli::output::warn(
            "--evm-key on the command line is visible in process listings and shell \
             history; prefer --evm-key-stdin, --evm-key-file, or TELESWAP_EVM_PRIVATE_KEY.",
        );
    }
    if cli.btc_mnemonic.is_some() || cli.evm_mnemonic.is_some() {
        teleswap_cli::output::warn(
            "passing a mnemonic on the command line is visible in process listings; \
             prefer the TELESWAP_*_MNEMONIC environment variables.",
        );
    }

    // stdin/file key sources.
    let read = |from_stdin: bool,
                file: &Option<std::path::PathBuf>,
                flag: &Option<String>|
     -> Result<Option<SecretValue>, TeleswapError> {
        if from_stdin {
            return Ok(Some(config::read_secret_from_stdin()?));
        }
        if let Some(path) = file {
            return Ok(Some(config::read_secret_from_file(path)?));
        }
        Ok(flag.as_ref().map(|v| SecretValue::new(v.clone())))
    };
    let btc_key = match read(cli.btc_key_stdin, &cli.btc_key_file, &cli.btc_key) {
        Ok(v) => v,
        Err(e) => exit_with(format, &e),
    };
    let evm_key = match read(cli.evm_key_stdin, &cli.evm_key_file, &cli.evm_key) {
        Ok(v) => v,
        Err(e) => exit_with(format, &e),
    };

    let key_flags = KeyFlags {
        btc_key,
        btc_mnemonic: cli
            .btc_mnemonic
            .as_ref()
            .map(|m| SecretValue::new(m.clone())),
        btc_derivation_path: cli.btc_derivation_path.clone(),
        btc_address_type: cli.btc_address_type,
        evm_key,
        evm_mnemonic: cli
            .evm_mnemonic
            .as_ref()
            .map(|m| SecretValue::new(m.clone())),
        evm_derivation_path: cli.evm_derivation_path.clone(),
    };

    let testnet = cli.testnet || cfg.settings.testnet.unwrap_or(false);

    // URL precedence: flag > env > config > default.
    let resolve_url = |flag: &Option<String>,
                       env_name: &str,
                       config_value: &Option<String>,
                       default: &str|
     -> Result<String, TeleswapError> {
        let candidate = flag
            .clone()
            .or_else(|| config::env_value(env_name))
            .or_else(|| config_value.clone())
            .unwrap_or_else(|| default.to_string());
        validate_base_url(&candidate)
    };
    let api_url = match resolve_url(
        &cli.api_url,
        "TELESWAP_API_URL",
        &cfg.settings.api_url,
        if testnet {
            api::teleswap::TESTNET_API_URL
        } else {
            api::teleswap::MAINNET_API_URL
        },
    ) {
        Ok(v) => v,
        Err(e) => exit_with(format, &e),
    };
    let btc_default = if testnet {
        api::bitcoin::TESTNET_BTC_API_URL
    } else {
        api::bitcoin::MAINNET_BTC_API_URL
    };
    let btc_api_url = match resolve_url(
        &cli.btc_api_url,
        "TELESWAP_BTC_API_URL",
        &cfg.settings.btc_api_url,
        btc_default,
    ) {
        Ok(v) => v,
        Err(e) => exit_with(format, &e),
    };
    // The blockstream fallback only applies when the primary is the default
    // mempool.space endpoint; explicit overrides are used verbatim.
    let btc_fallback_url = if btc_api_url == btc_default {
        Some(
            if testnet {
                api::bitcoin::TESTNET_BTC_FALLBACK_URL
            } else {
                api::bitcoin::MAINNET_BTC_FALLBACK_URL
            }
            .to_string(),
        )
    } else {
        None
    };
    let rpc_url = match cli
        .rpc_url
        .clone()
        .or_else(|| config::env_value("TELESWAP_RPC_URL"))
        .or_else(|| cfg.settings.rpc_url.clone())
        .map(|u| validate_base_url(&u))
        .transpose()
    {
        Ok(v) => v,
        Err(e) => exit_with(format, &e),
    };
    let third_party_id = cli
        .third_party_id
        .or_else(|| config::env_value("TELESWAP_THIRD_PARTY_ID").and_then(|v| v.parse().ok()))
        .or(cfg.settings.third_party_id);
    let timeout_secs = cli.timeout.or(cfg.settings.timeout).unwrap_or(30);

    let ctx = AppContext {
        format,
        verbose: cli.verbose,
        testnet,
        api_url,
        btc_api_url,
        btc_fallback_url,
        rpc_url,
        third_party_id,
        yes: cli.yes,
        timeout_secs,
        key_flags,
        config: cfg,
        mcp_mode: false,
    };

    match cli.command {
        Some(command) => {
            if let Err(e) = teleswap_cli::dispatch(&ctx, command).await {
                exit_with(ctx.format, &e);
            }
        }
        None => {
            // Bare `teleswap`: the branded welcome splash (stderr, so stdout
            // stays clean for pipes); `--help` still prints the full help.
            teleswap_cli::splash::print();
        }
    }
}
