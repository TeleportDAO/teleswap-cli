//! TeleSwap CLI library crate.
//!
//! `execute_command` is the pure command path (returns a [`CommandOutput`]);
//! `dispatch` renders it. CLI invocations, integration tests, and the MCP
//! server all share the same execution path.

pub mod amounts;
pub mod api;
pub mod assets;
pub mod brand;
pub mod btcwallet;
pub mod commands;
pub mod config;
pub mod errors;
pub mod evm;
#[cfg(feature = "mcp")]
pub mod mcp;
pub mod output;
#[cfg(feature = "shell")]
pub mod shell;
pub mod splash;
#[cfg(feature = "tui")]
pub mod tui;
pub mod wallet;

use clap::{Parser, Subcommand};
use rust_decimal::Decimal;

use crate::api::bitcoin::BitcoinClient;
use crate::api::teleswap::TeleswapClient;
use crate::config::TeleswapConfig;
use crate::errors::{Result, TeleswapError};
use crate::output::{CommandOutput, OutputFormat, render};

/// Runtime context assembled from global flags, environment, and config.
pub struct AppContext {
    pub format: OutputFormat,
    pub verbose: bool,
    pub testnet: bool,
    pub api_url: String,
    pub btc_api_url: String,
    pub btc_fallback_url: Option<String>,
    pub rpc_url: Option<String>,
    pub third_party_id: Option<u32>,
    pub yes: bool,
    pub timeout_secs: u64,
    pub key_flags: wallet::KeyFlags,
    pub config: TeleswapConfig,
    /// True when running as an MCP server: interactive prompts are disabled.
    pub mcp_mode: bool,
}

impl AppContext {
    pub fn teleswap(&self) -> Result<TeleswapClient> {
        TeleswapClient::new(
            &self.api_url,
            self.timeout_secs,
            self.third_party_id,
            self.verbose,
        )
    }

    pub fn bitcoin(&self) -> Result<BitcoinClient> {
        BitcoinClient::new(
            &self.btc_api_url,
            self.btc_fallback_url.as_deref(),
            self.timeout_secs,
            self.verbose,
        )
    }

    pub fn btc_network(&self) -> bitcoin::Network {
        if self.testnet {
            bitcoin::Network::Testnet
        } else {
            bitcoin::Network::Bitcoin
        }
    }

    /// RPC URL for an EVM network: explicit override, else the public list
    /// from the TeleSwap API.
    pub async fn rpc_url_for(&self, network: &str) -> Result<String> {
        if let Some(ref url) = self.rpc_url {
            return Ok(url.clone());
        }
        let rpcs = self.teleswap()?.evm_rpcs().await?;
        rpcs.get(network)
            .and_then(serde_json::Value::as_str)
            .map(String::from)
            .ok_or_else(|| {
                let known: Vec<String> = rpcs
                    .as_object()
                    .map(|m| m.keys().cloned().collect())
                    .unwrap_or_default();
                TeleswapError::Validation(format!(
                    "no public RPC known for network {network:?} (available: {}); \
                     pass --rpc-url",
                    known.join(", ")
                ))
            })
    }
}

/// teleswap — official CLI for the TeleSwap protocol.
#[derive(Parser)]
#[command(
    name = "teleswap",
    version,
    styles = crate::brand::CLAP_STYLES,
    about = "Official CLI for TeleSwap: trustless BTC bridging & swapping between Bitcoin and EVM chains",
    long_about = "Official CLI for the TeleSwap protocol (teleswap.xyz).\n\n\
        Quotes, fees, status and history need no keys at all.\n\
        `wrap` moves BTC to an EVM chain (needs a Bitcoin key); `unwrap` moves\n\
        tokens back to native BTC (needs an EVM key). Keys never leave this machine.",
    after_help = "EXAMPLES:\n    \
        teleswap quote wrap --amount 0.001 --to polygon\n    \
        teleswap quote unwrap --amount 100 --from polygon --token USDT\n    \
        teleswap status <txid> --watch\n    \
        teleswap wrap --amount 0.001 --to polygon --recipient 0x... --psbt-only\n\n\
        Full documentation: https://github.com/TeleportDAO/teleswap-cli"
)]
pub struct Cli {
    /// Output format: table (default) or json.
    #[arg(short, long, value_enum, global = true)]
    pub output: Option<OutputFormat>,

    /// Show request/response detail on stderr (secrets always redacted).
    #[arg(short, long, global = true)]
    pub verbose: bool,

    /// Use the testnet API, chains, and explorers.
    #[arg(long, global = true)]
    pub testnet: bool,

    /// Override the TeleSwap API base URL (env: TELESWAP_API_URL).
    #[arg(long, global = true)]
    pub api_url: Option<String>,

    /// Override the Bitcoin API base URL (env: TELESWAP_BTC_API_URL).
    #[arg(long, global = true)]
    pub btc_api_url: Option<String>,

    /// Override the EVM RPC URL for the target network (env: TELESWAP_RPC_URL).
    #[arg(long, global = true)]
    pub rpc_url: Option<String>,

    /// Affiliate third-party id (env: TELESWAP_THIRD_PARTY_ID).
    #[arg(long, global = true)]
    pub third_party_id: Option<u32>,

    /// Skip confirmation prompts.
    #[arg(long, alias = "force", global = true)]
    pub yes: bool,

    /// HTTP timeout in seconds.
    #[arg(long, global = true)]
    pub timeout: Option<u64>,

    /// Bitcoin private key in WIF (prefer --btc-key-stdin or env TELESWAP_BTC_PRIVATE_KEY).
    #[arg(long, global = true, conflicts_with_all = ["btc_key_stdin", "btc_key_file", "btc_mnemonic"])]
    pub btc_key: Option<String>,

    /// Read the Bitcoin WIF key from stdin.
    #[arg(long, global = true, conflicts_with_all = ["btc_key", "btc_key_file", "btc_mnemonic"])]
    pub btc_key_stdin: bool,

    /// Read the Bitcoin WIF key from a file.
    #[arg(long, global = true, value_name = "PATH", conflicts_with_all = ["btc_key", "btc_key_stdin", "btc_mnemonic"])]
    pub btc_key_file: Option<std::path::PathBuf>,

    /// Bitcoin BIP39 mnemonic (prefer env TELESWAP_BTC_MNEMONIC).
    #[arg(long, global = true, value_name = "PHRASE")]
    pub btc_mnemonic: Option<String>,

    /// Derivation path for --btc-mnemonic (default from address type, e.g. m/84'/0'/0'/0/0).
    #[arg(long, global = true, value_name = "PATH")]
    pub btc_derivation_path: Option<String>,

    /// Bitcoin address type for the configured key.
    #[arg(long, global = true, value_enum)]
    pub btc_address_type: Option<btcwallet::BtcAddressType>,

    /// EVM private key 0x-hex (prefer --evm-key-stdin or env TELESWAP_EVM_PRIVATE_KEY).
    #[arg(long, global = true, conflicts_with_all = ["evm_key_stdin", "evm_key_file", "evm_mnemonic"])]
    pub evm_key: Option<String>,

    /// Read the EVM private key from stdin.
    #[arg(long, global = true, conflicts_with_all = ["evm_key", "evm_key_file", "evm_mnemonic"])]
    pub evm_key_stdin: bool,

    /// Read the EVM private key from a file.
    #[arg(long, global = true, value_name = "PATH", conflicts_with_all = ["evm_key", "evm_key_stdin", "evm_mnemonic"])]
    pub evm_key_file: Option<std::path::PathBuf>,

    /// EVM BIP39 mnemonic (prefer env TELESWAP_EVM_MNEMONIC).
    #[arg(long, global = true, value_name = "PHRASE")]
    pub evm_mnemonic: Option<String>,

    /// Derivation path for --evm-mnemonic (default m/44'/60'/0'/0/0).
    #[arg(long, global = true, value_name = "PATH")]
    pub evm_derivation_path: Option<String>,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand)]
pub enum Command {
    /// List supported networks (source, base, and cross-chain targets).
    Networks,

    /// List bridgeable tokens with addresses, decimals and USD prices.
    Tokens {
        /// Only show tokens on this network.
        #[arg(long)]
        network: Option<String>,
    },

    /// Show asset prices in USD (defaults to BTC; pass `all` for everything).
    Price {
        /// Asset symbols (e.g. BTC ETH USDT).
        symbols: Vec<String>,
    },

    /// Get a quote (fees, output amount, route) without any keys.
    Quote {
        #[command(subcommand)]
        cmd: QuoteCommand,
    },

    /// Show protocol/locker/network fee parameters for a network.
    Fees {
        /// Target network (e.g. polygon, bsc, ethereum).
        #[arg(long)]
        network: String,
    },

    /// Show the status of a wrap/unwrap by its source or target txid.
    Status {
        /// Bitcoin, EVM, or TON transaction id.
        txid: String,
        /// Poll until the request leaves the Pending state.
        #[arg(long)]
        watch: bool,
        /// Poll interval in seconds (with --watch).
        #[arg(long, default_value_t = 30)]
        interval: u64,
    },

    /// Account history: all TeleSwap requests for one or more addresses.
    History {
        /// Bitcoin and/or EVM addresses.
        #[arg(required = true)]
        addresses: Vec<String>,
        /// Filter by request type (Wrap, Unwrap, WrapAndSwap, SwapAndUnwrap).
        #[arg(long = "type")]
        request_type: Option<String>,
        /// Filter by network name.
        #[arg(long)]
        network: Option<String>,
        /// all | done | pending (API default: done).
        #[arg(long)]
        filter: Option<String>,
        /// Token type filter (BTC, Rune, BRC20).
        #[arg(long)]
        token_type: Option<String>,
        /// Only requests created after this date (YYYY-MM-DD or RFC3339).
        #[arg(long)]
        from_date: Option<String>,
        /// Only requests created before this date (YYYY-MM-DD or RFC3339).
        #[arg(long)]
        to_date: Option<String>,
        /// Page size (API default 10).
        #[arg(long)]
        limit: Option<u32>,
        /// Page offset.
        #[arg(long)]
        offset: Option<u32>,
        /// asc or desc.
        #[arg(long)]
        order: Option<String>,
    },

    /// Waiting (not-yet-final) cross-chain requests for an EVM address.
    Waiting {
        /// EVM address.
        address: String,
        #[arg(long)]
        limit: Option<u32>,
        #[arg(long)]
        offset: Option<u32>,
    },

    /// List Bitcoin UTXOs for an address (via the TeleSwap proxy).
    Utxos {
        /// Bitcoin address.
        address: String,
    },

    /// Show the public EVM RPC endpoints TeleSwap publishes.
    Rpc,

    /// Show vendored TeleSwap contract addresses.
    Contracts {
        /// Filter by network.
        #[arg(long)]
        network: Option<String>,
    },

    /// Wrap: send BTC, receive teleBTC or any supported token on an EVM chain. MOVES FUNDS.
    Wrap {
        /// BTC amount to wrap (e.g. 0.001).
        #[arg(long)]
        amount: String,
        /// Target network (polygon, bsc, ethereum, arbitrum, ...).
        #[arg(long)]
        to: String,
        /// Output token symbol or contract address (omit = native token).
        #[arg(long)]
        token: Option<String>,
        /// EVM recipient address (defaults to your own EVM wallet address).
        #[arg(long)]
        recipient: Option<String>,
        /// Minimum acceptable output in smallest units (overrides --max-slippage).
        #[arg(long)]
        min_output: Option<String>,
        /// Maximum slippage percent used to derive the min output (default 0.5).
        #[arg(long)]
        max_slippage: Option<Decimal>,
        /// Bitcoin fee rate in sat/vB (default: API-chosen).
        #[arg(long)]
        fee_rate: Option<u64>,
        /// Request fast processing (filler service) when available.
        #[arg(long)]
        speed: bool,
        /// Bitcoin change address (default: back to your own address).
        #[arg(long)]
        change_address: Option<String>,
        /// Wrap the wallet's full spendable amount.
        #[arg(long)]
        full_amount: bool,
        /// Print the unsigned PSBT and exit (sign with an external wallet).
        #[arg(long)]
        psbt_only: bool,
        /// Sign locally and print the raw tx hex, but do not broadcast.
        #[arg(long, conflicts_with = "psbt_only")]
        no_broadcast: bool,
    },

    /// Unwrap: burn/swap a token on an EVM chain, receive native BTC. MOVES FUNDS.
    Unwrap {
        /// Token amount to unwrap (human units unless --raw).
        #[arg(long)]
        amount: String,
        /// Source network (polygon, bsc, ethereum, arbitrum, ...).
        #[arg(long)]
        from: String,
        /// Input token symbol or contract address (omit = native token).
        #[arg(long)]
        token: Option<String>,
        /// Bitcoin address to receive BTC (defaults to your own BTC wallet address).
        #[arg(long)]
        btc_address: Option<String>,
        /// Minimum acceptable BTC out (decimal BTC).
        #[arg(long)]
        min_btc: Option<String>,
        /// Treat --amount as raw smallest units.
        #[arg(long)]
        raw: bool,
        /// Fix the BTC output amount instead of the token input amount.
        #[arg(long)]
        fixed_output: bool,
        /// Print the contract call inputs and exit (no key needed).
        #[arg(long)]
        inputs_only: bool,
        /// Fail instead of sending an ERC-20 approval when allowance is short.
        #[arg(long)]
        no_approve: bool,
        /// Gas limit override.
        #[arg(long)]
        gas_limit: Option<u64>,
        /// EIP-1559 max fee per gas (wei).
        #[arg(long)]
        max_fee_per_gas: Option<u128>,
        /// EIP-1559 max priority fee per gas (wei).
        #[arg(long)]
        max_priority_fee_per_gas: Option<u128>,
    },

    /// Wallet info derived from configured keys (addresses, balances, UTXOs).
    Wallet {
        #[command(subcommand)]
        cmd: WalletCommand,
    },

    /// Manage CLI configuration (~/.config/teleswap/config.toml).
    Config {
        #[command(subcommand)]
        cmd: ConfigCommand,
    },

    /// Generate shell completions.
    Completions {
        /// Shell to generate for.
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },

    /// Print the machine-readable command catalog (JSON).
    Commands,

    /// Show version, commit, build date, and target triple.
    Version,

    /// Full-screen interactive dashboard: network stats, tokens,
    /// and a live quote explorer (read-only).
    #[cfg(feature = "tui")]
    Tui {
        /// Initial view.
        #[arg(value_enum, default_value_t = tui::TuiView::Overview)]
        view: tui::TuiView,
    },

    /// Interactive REPL shell with history — every command, no prefix.
    #[cfg(feature = "shell")]
    #[command(alias = "shell")]
    Interactive,

    /// Run as an MCP (Model Context Protocol) stdio server.
    #[cfg(feature = "mcp")]
    Mcp {
        /// Also expose fund-moving tools (wrap/unwrap execution).
        #[arg(long)]
        allow_dangerous: bool,
    },
}

#[derive(Subcommand)]
pub enum QuoteCommand {
    /// Quote BTC -> token on an EVM/TON network.
    Wrap {
        /// BTC amount (e.g. 0.001).
        #[arg(long)]
        amount: String,
        /// Target network.
        #[arg(long)]
        to: String,
        /// Output token symbol or contract address (omit = native token).
        #[arg(long)]
        token: Option<String>,
    },
    /// Quote token -> BTC from an EVM/TON network.
    Unwrap {
        /// Token amount (human units unless --raw).
        #[arg(long)]
        amount: String,
        /// Source network.
        #[arg(long)]
        from: String,
        /// Input token symbol or contract address (omit = native token).
        #[arg(long)]
        token: Option<String>,
        /// Treat --amount as raw smallest units.
        #[arg(long)]
        raw: bool,
        /// Advanced: request an isFixedToken=false quote (see TeleSwap API
        /// semantics; the amount is still given in input-token units).
        #[arg(long)]
        fixed_output: bool,
    },
}

#[derive(Subcommand)]
pub enum WalletCommand {
    /// Bitcoin wallet info.
    Btc {
        #[command(subcommand)]
        cmd: BtcWalletCommand,
    },
    /// EVM wallet info.
    Evm {
        #[command(subcommand)]
        cmd: EvmWalletCommand,
    },
}

#[derive(Subcommand)]
pub enum BtcWalletCommand {
    /// Show the derived Bitcoin address and public key.
    Address,
    /// Show the Bitcoin balance (confirmed + mempool).
    Balance,
    /// List the wallet's UTXOs.
    Utxos,
}

#[derive(Subcommand)]
pub enum EvmWalletCommand {
    /// Show the derived EVM address.
    Address,
    /// Show native or ERC-20 balance.
    Balance {
        /// EVM network (default polygon).
        #[arg(long, default_value = "polygon")]
        network: String,
        /// ERC-20 token symbol or address (omit = native balance).
        #[arg(long)]
        token: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum ConfigCommand {
    /// Interactive first-run wizard.
    Setup,
    /// Show resolved settings and key status (keys never printed).
    Show,
    /// Set a config value (e.g. settings.output json).
    Set { key: String, value: String },
    /// Remove a config value.
    Unset { key: String },
    /// Print the config file path.
    Path,
}

/// Execute a command and return its output without rendering. This is the
/// path shared by the CLI, tests, and the MCP server.
pub async fn execute_command(ctx: &AppContext, command: Command) -> Result<CommandOutput> {
    use commands::*;
    match command {
        Command::Networks => info::networks(ctx).await,
        Command::Tokens { network } => info::tokens(ctx, network.as_deref()).await,
        Command::Price { symbols } => info::price(ctx, &symbols).await,
        Command::Quote { cmd } => match cmd {
            QuoteCommand::Wrap { amount, to, token } => {
                quote::quote_wrap(ctx, &amount, &to, token.as_deref()).await
            }
            QuoteCommand::Unwrap {
                amount,
                from,
                token,
                raw,
                fixed_output,
            } => {
                quote::quote_unwrap(ctx, &amount, &from, token.as_deref(), raw, fixed_output).await
            }
        },
        Command::Fees { network } => info::fees(ctx, &network).await,
        Command::Status {
            txid,
            watch,
            interval,
        } => status::status(ctx, &txid, watch, interval).await,
        Command::History {
            addresses,
            request_type,
            network,
            filter,
            token_type,
            from_date,
            to_date,
            limit,
            offset,
            order,
        } => {
            status::history(
                ctx,
                &addresses,
                request_type.as_deref(),
                network.as_deref(),
                filter.as_deref(),
                token_type.as_deref(),
                from_date.as_deref(),
                to_date.as_deref(),
                limit,
                offset,
                order.as_deref(),
            )
            .await
        }
        Command::Waiting {
            address,
            limit,
            offset,
        } => status::waiting(ctx, &address, limit, offset).await,
        Command::Utxos { address } => info::utxos(ctx, &address).await,
        Command::Rpc => info::rpc(ctx).await,
        Command::Contracts { network } => info::contracts(ctx, network.as_deref()),
        Command::Wrap {
            amount,
            to,
            token,
            recipient,
            min_output,
            max_slippage,
            fee_rate,
            speed,
            change_address,
            full_amount,
            psbt_only,
            no_broadcast,
        } => {
            wrap::execute(
                ctx,
                wrap::WrapArgs {
                    amount,
                    to_network: to,
                    token,
                    recipient,
                    min_output,
                    max_slippage,
                    fee_rate,
                    speed,
                    change_address,
                    full_amount,
                    psbt_only,
                    no_broadcast,
                },
            )
            .await
        }
        Command::Unwrap {
            amount,
            from,
            token,
            btc_address,
            min_btc,
            raw,
            fixed_output,
            inputs_only,
            no_approve,
            gas_limit,
            max_fee_per_gas,
            max_priority_fee_per_gas,
        } => {
            unwrap::execute(
                ctx,
                unwrap::UnwrapArgs {
                    amount,
                    from_network: from,
                    token,
                    btc_address,
                    min_btc,
                    raw_units: raw,
                    fixed_output,
                    inputs_only,
                    no_approve,
                    gas_limit,
                    max_fee_per_gas,
                    max_priority_fee_per_gas,
                },
            )
            .await
        }
        Command::Wallet { cmd } => match cmd {
            WalletCommand::Btc { cmd } => match cmd {
                BtcWalletCommand::Address => wallet_cmds::btc_address(ctx),
                BtcWalletCommand::Balance => wallet_cmds::btc_balance(ctx).await,
                BtcWalletCommand::Utxos => wallet_cmds::btc_utxos(ctx).await,
            },
            WalletCommand::Evm { cmd } => match cmd {
                EvmWalletCommand::Address => wallet_cmds::evm_address(ctx),
                EvmWalletCommand::Balance { network, token } => {
                    wallet_cmds::evm_balance(ctx, &network, token.as_deref()).await
                }
            },
        },
        Command::Config { cmd } => match cmd {
            ConfigCommand::Setup => config_cmds::setup(ctx),
            ConfigCommand::Show => config_cmds::show(ctx),
            ConfigCommand::Set { key, value } => config_cmds::set(ctx, &key, &value),
            ConfigCommand::Unset { key } => config_cmds::unset(&key),
            ConfigCommand::Path => config_cmds::path(),
        },
        Command::Commands => utility::commands_catalog(),
        Command::Version => utility::version(),
        // Handled by dispatch() before reaching here; returning an error
        // (rather than panicking) keeps embedders like the MCP server safe.
        Command::Completions { .. } => Err(terminal_bound_error()),
        #[cfg(feature = "mcp")]
        Command::Mcp { .. } => Err(terminal_bound_error()),
        #[cfg(feature = "tui")]
        Command::Tui { .. } => Err(terminal_bound_error()),
        #[cfg(feature = "shell")]
        Command::Interactive => Err(terminal_bound_error()),
    }
}

fn terminal_bound_error() -> TeleswapError {
    TeleswapError::Validation(
        "completions, mcp, tui and interactive are terminal-bound and cannot be \
         executed through this interface"
            .into(),
    )
}

/// Execute and render a command.
pub async fn dispatch(ctx: &AppContext, command: Command) -> Result<()> {
    match command {
        Command::Completions { shell } => {
            commands::utility::completions(shell);
            Ok(())
        }
        #[cfg(feature = "mcp")]
        Command::Mcp { allow_dangerous } => mcp::serve(ctx, allow_dangerous).await,
        #[cfg(feature = "tui")]
        Command::Tui { view } => tui::run(ctx, view).await,
        #[cfg(feature = "shell")]
        Command::Interactive => shell::run(ctx).await,
        other => {
            let output = execute_command(ctx, other).await?;
            render(ctx.format, &output);
            Ok(())
        }
    }
}

/// Validate an API base-URL override: https required, plain http allowed
/// only for loopback (tests, local proxies).
pub fn validate_base_url(url: &str) -> Result<String> {
    let parsed = reqwest::Url::parse(url)
        .map_err(|e| TeleswapError::Validation(format!("invalid URL {url:?}: {e}")))?;
    match parsed.scheme() {
        "https" => Ok(url.trim_end_matches('/').to_string()),
        "http" => {
            let host = parsed.host_str().unwrap_or_default();
            if host == "127.0.0.1" || host == "localhost" || host == "::1" || host == "[::1]" {
                Ok(url.trim_end_matches('/').to_string())
            } else {
                Err(TeleswapError::Validation(format!(
                    "plain http is only allowed for loopback hosts, got {url:?}"
                )))
            }
        }
        other => Err(TeleswapError::Validation(format!(
            "URL scheme must be https, got {other:?}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_parses_and_has_all_commands() {
        use clap::CommandFactory;
        let cmd = Cli::command();
        let names: Vec<&str> = cmd.get_subcommands().map(|c| c.get_name()).collect();
        let expected = [
            "networks",
            "tokens",
            "price",
            "quote",
            "fees",
            "status",
            "history",
            "waiting",
            "utxos",
            "rpc",
            "contracts",
            "wrap",
            "unwrap",
            "wallet",
            "config",
            "completions",
            "commands",
            "version",
        ]
        .into_iter()
        .chain(cfg!(feature = "mcp").then_some("mcp"))
        .chain(cfg!(feature = "tui").then_some("tui"))
        .chain(cfg!(feature = "shell").then_some("interactive"));
        for expected in expected {
            assert!(names.contains(&expected), "missing subcommand {expected}");
        }
        cmd.clone().debug_assert();
    }

    #[test]
    fn base_url_validation() {
        assert!(validate_base_url("https://api.teleportdao.xyz/api").is_ok());
        assert!(validate_base_url("http://127.0.0.1:8080").is_ok());
        assert!(validate_base_url("http://localhost:8080").is_ok());
        assert!(validate_base_url("http://evil.example.com").is_err());
        assert!(validate_base_url("ftp://x").is_err());
        assert!(validate_base_url("not a url").is_err());
        assert_eq!(
            validate_base_url("https://x.example/api/").unwrap(),
            "https://x.example/api"
        );
    }
}
