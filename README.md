# Teleswap CLI

[![CI](https://github.com/TeleportDAO/teleswap-cli/actions/workflows/ci.yml/badge.svg)](https://github.com/TeleportDAO/teleswap-cli/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)

The official, agent-friendly command-line interface for **[TeleSwap](https://teleswap.xyz)** — the trustless protocol for bridging and swapping BTC between **Bitcoin** and **EVM chains** (Polygon, BSC, Ethereum, Arbitrum, Optimism, Base, Unichain — plus TON quotes).

TeleSwap works without custodians you have to trust blindly: an on-chain Bitcoin light client verifies Bitcoin transactions on the EVM side, collateralized **Lockers** custody BTC, **Teleporters** relay proofs, and **teleBTC** (1:1 wrapped BTC) plugs into AMMs so any supported token can be the input or output.

> **⚠️ Real-money warning.** This CLI moves real money over a live bridge protocol. Read [DISCLAIMER.md](DISCLAIMER.md) before using it with funds.

![teleswap-cli demo: install, TUI dashboard, interactive quote](docs/demo.gif)

*Real recording (no mockups): install, browsing the live TUI dashboard, and a live 0.002 BTC → USDC-on-Ethereum quote in the interactive shell. Regenerate with [`docs/record-demo.py`](docs/record-demo.py).*

## Features at a glance

- **No wallet needed** for market data: quotes with itemized fees, networks, tokens, prices, fee parameters, request status, account history, UTXOs.
- **Wrap** (BTC → teleBTC/ERC-20/native token): builds the transaction via the TeleSwap API, **signs the PSBT locally** (p2wpkh, p2pkh, p2sh-p2wpkh, p2tr), broadcasts via mempool.space (blockstream fallback), and verifies the signed txid against the API's prediction before sending.
- **Unwrap** (token → native BTC): fetches the contract call from the API, handles the ERC-20 approval, ABI-encodes dynamically against vendored TeleSwap ABIs, and submits via any EVM RPC.
- **Dry-run everything**: `--psbt-only`, `--no-broadcast`, `--inputs-only` — prepare transactions without hot-key signing or sending.
- **Keys never leave your machine** and are never sent to any API (enforced by a test that scans every mocked request for key material).
- **Agent-first output**: `-o json` prints exactly one JSON document on stdout; stable error categories with `retryable` + `suggestion`; machine-readable command catalog (`teleswap commands`).
- **🎮 Interactive TUI** — full-screen dashboard (`teleswap tui`) with live network stats, token prices, and a quote explorer, all in TeleSwap's brand colors.
- **Interactive shell** — `teleswap interactive` REPL with history: every command, no prefix.
- Testnet support, affiliate `--third-party-id`, shell completions, Docker image.

## Install

**Shell installer** (Linux/macOS, verifies SHA-256):

```sh
curl -fsSL https://raw.githubusercontent.com/TeleportDAO/teleswap-cli/main/install.sh | bash
```

**Windows** (PowerShell, verifies SHA-256):

```powershell
irm https://raw.githubusercontent.com/TeleportDAO/teleswap-cli/main/install.ps1 | iex
```

Prebuilt binaries are published for Linux (x86_64/aarch64), macOS (Intel +
Apple Silicon), and Windows (x86_64; ARM64 runs the x86_64 build under
emulation). The installers auto-detect your OS and architecture. On Linux the
installer uses a **static musl** build by default, so it runs on any distro
regardless of glibc version (and on Alpine); pass `LIBC=gnu` for a
glibc-dynamic build.

**From source** (Rust 1.91+):

```sh
git clone https://github.com/TeleportDAO/teleswap-cli
cd teleswap-cli
cargo build --release          # binary at target/release/teleswap
```

**Docker**:

```sh
docker build -t teleswap-cli .
docker run --rm teleswap-cli quote wrap --amount 0.001 --to polygon -o json
```

## Quick start (no wallet required)

Running bare `teleswap` shows a branded welcome screen with these
quick-start commands (help lives at `teleswap --help`; the splash goes to
stderr so pipes stay clean).

```sh
# What can I bridge to?
teleswap networks

# What does 0.001 BTC get me on Polygon, in USDC, after all fees?
teleswap quote wrap --amount 0.001 --to polygon --token USDC
```

```text
┌─────────────────────────┬───────────────────────────────────────────────────┐
│ Field                   ┆ Value                                             │
╞═════════════════════════╪═══════════════════════════════════════════════════╡
│ Direction               ┆ BTC (bitcoin) → USDC (polygon)                    │
│ Input                   ┆ 0.001 BTC                                         │
│ Estimated output        ┆ 62.463769 USDC                                    │
│ Output (smallest units) ┆ 62463769                                          │
│ Protocol minimum        ┆ 0.00003000 BTC                                    │
│ Exchange path           ┆ BTC-TELEBTC(polygon)->0x3c49…c3359(polygon)       │
│ Fee: network            ┆ 0.00000035 BTC                                    │
│ Fee: locker             ┆ 0.00000100 BTC                                    │
│ Fee: protocol           ┆ 0.00000000 BTC                                    │
│ Fee: third-party        ┆ 0.00000000 BTC                                    │
│ Fee: TOTAL              ┆ 0.00000135 BTC                                    │
└─────────────────────────┴───────────────────────────────────────────────────┘
```

```sh
# The other direction: 100 USDT on Polygon → native BTC
teleswap quote unwrap --amount 100 --from polygon --token USDT

# Track any wrap/unwrap by its Bitcoin txid, EVM tx hash, or TON txid
teleswap status <txid> --watch

# Full account history (BTC and EVM addresses can be mixed)
teleswap history bc1q... 0x... --filter all --limit 10
```

Every command accepts `-o json` for machine consumption:

```sh
teleswap quote wrap --amount 0.001 --to ethereum -o json | jq '.teleswapFee'
```

## Wallet setup

Keys are **optional** — only `wrap` needs a Bitcoin key and only `unwrap` needs an EVM key. Precedence: **flag > environment > config file**.

**Environment variables (recommended):**

```sh
export TELESWAP_BTC_PRIVATE_KEY="<WIF>"          # or TELESWAP_BTC_MNEMONIC="word1 … word12"
export TELESWAP_EVM_PRIVATE_KEY="0x<hex>"        # or TELESWAP_EVM_MNEMONIC="word1 … word12"
```

**Flags** (for scripts; `--btc-key`/`--evm-key` warn because argv leaks into process listings — prefer the `-stdin`/`-file` variants):

```sh
teleswap wallet evm address --evm-key-stdin < key.txt
teleswap wallet btc address --btc-key-file ~/.keys/btc.wif
```

**Config file** (`~/.config/teleswap/config.toml` on Linux, `~/Library/Application Support/teleswap/config.toml` on macOS — `teleswap config path` prints yours; written atomically with `0600` permissions): run the interactive wizard `teleswap config setup`. Storing keys there requires explicit consent — env vars are safer.

Mnemonic derivation defaults follow `@teleportdao/configs`: Bitcoin `m/84'/0'/0'/0/0` (p2wpkh), `m/44'/0'/0'/0/0` (p2pkh), `m/49'/0'/0'/0/0` (p2sh-p2wpkh); Ethereum `m/44'/60'/0'/0/0`. Override with `--btc-derivation-path` / `--evm-derivation-path`. On `--testnet` the coin type switches to `1'` and mainnet keys/addresses are rejected.

Check what's configured (keys are never printed, only derived addresses):

```sh
teleswap config show
teleswap wallet btc address
teleswap wallet evm balance --network polygon --token USDT
```

## Global flags

| Flag | Env | Description |
|---|---|---|
| `-o, --output <table\|json>` | — | Output format (default `table`) |
| `-v, --verbose` | — | Request/response detail on stderr (secrets redacted) |
| `--testnet` | — | Testnet API, chains, and explorers |
| `--api-url <URL>` | `TELESWAP_API_URL` | Override the TeleSwap API base (https only) |
| `--btc-api-url <URL>` | `TELESWAP_BTC_API_URL` | Override the Bitcoin API (mempool.space-compatible) |
| `--rpc-url <URL>` | `TELESWAP_RPC_URL` | Override the EVM RPC |
| `--third-party-id <u32>` | `TELESWAP_THIRD_PARTY_ID` | Affiliate id |
| `--yes` (alias `--force`) | — | Skip confirmation prompts |
| `--timeout <secs>` | — | HTTP timeout (default 30) |
| key flags | `TELESWAP_{BTC,EVM}_{PRIVATE_KEY,MNEMONIC}` | See [Wallet setup](#wallet-setup) |

## Commands

### Market data (no keys)

#### `teleswap networks`
Supported networks with chain ids and routing class.
Output columns: `Name`, `Title`, `Chain ID`, `Type` (source / base / cross-chain), `Status`.
Base networks (`polygon`, `bsc`, `bob`, `bsquared`) host TeleSwap contracts directly; cross-chain networks (`ethereum`, `arbitrum`, `optimism`, `base`, `unichain`) route through a base network via the Across bridge.

#### `teleswap tokens [--network <net>]`
Bridgeable tokens per network.
Output columns: `Network`, `Symbol`, `Name`, `Contract`, `Decimals`, `Price (USD)`.

#### `teleswap price [SYMBOL…]`
USD prices (defaults to BTC; `all` for every asset).
Output columns: `Asset`, `Name`, `Price (USD)`.

#### `teleswap quote wrap --amount <BTC> --to <net> [--token <SYMBOL|0x…>]`
Full wrap quote: estimated output, protocol minimum, exchange path, bridge leg (cross-chain), itemized fees. Omit `--token` for the native token.

#### `teleswap quote unwrap --amount <AMT> --from <net> [--token <SYMBOL|0x…>] [--raw] [--fixed-output]`
Full unwrap quote. `--amount` is human units, converted exactly via the token's decimals; `--raw` passes smallest units through.

#### `teleswap fees --network <net>`
Protocol fee parameters, human-readable: gas price, wrap network fee, locker %, protocol %, unwrap satoshi fees, minimums.

#### `teleswap utxos <BTC_ADDRESS>`
UTXOs via the TeleSwap proxy. Output columns: `TxID`, `Index`, `Value`, `Sats`; footer totals.

#### `teleswap rpc`
The public EVM RPC endpoints TeleSwap publishes per network.

#### `teleswap contracts [--network <net>]`
Vendored TeleSwap contract addresses (from `@teleportdao/configs`) for reference and validation. **Execution always uses the contract address returned by the live API.**

### Tracking (no keys)

#### `teleswap status <TXID> [--watch] [--interval <secs>]`
Request lifecycle by source *or* target txid; falls back to the waiting queue. `--watch` polls until `state` leaves `Pending` (new transactions can take a few minutes to be indexed — watch mode rides that out).
Key fields: `state` (Pending/Done/Failed), `status` (NotProcessed/Pending/Confirmed/Submitted/ExchangeFailed/Failed/Withdrawn), amounts with USD values, itemized fees, source/target explorer links.

#### `teleswap history <ADDRESS>… [filters]`
All requests for one or more addresses. Filters: `--type`, `--network`, `--filter all|done|pending` (API default **done**), `--token-type BTC|Rune|BRC20`, `--from-date`/`--to-date` (YYYY-MM-DD or RFC3339), `--limit`/`--offset`, `--order asc|desc`.
Output columns: `Created`, `Type`, `Route`, `Input`, `Output`, `State`, `Status`, `Source TxID`.

#### `teleswap waiting <EVM_ADDRESS> [--limit] [--offset]`
Cross-chain requests not yet finalized for an address.

### Execution (moves funds — read [DISCLAIMER.md](DISCLAIMER.md))

Both commands (1) fetch and display the **full quote with itemized fees** before doing anything, (2) prompt for confirmation (default **No**) unless `--yes`, (3) support dry-run modes, (4) print explorer URLs and the `teleswap status` follow-up.

#### `teleswap wrap` — BTC → EVM chain

```sh
teleswap wrap --amount 0.001 --to polygon --token USDC --recipient 0x…
```

| Flag | Description |
|---|---|
| `--amount <BTC>` | BTC to wrap |
| `--to <net>` | Target network |
| `--token <SYMBOL\|0x…>` | Output token (omit = native) |
| `--recipient <0x…>` | EVM recipient; defaults to your own EVM wallet address when an EVM key is configured (stated in output) |
| `--min-output <units>` | Exact slippage floor in smallest units |
| `--max-slippage <pct>` | Derive the floor from the estimate (default 0.5%) |
| `--fee-rate <sat/vB>` | Pin the Bitcoin fee rate |
| `--speed` | Request fast processing (filler service) |
| `--change-address <addr>` | Custom change address |
| `--full-amount` | Wrap the wallet's full spendable amount |
| `--psbt-only` | **Dry-run**: print the unsigned PSBT and exit (sign with Sparrow/Electrum/hardware wallets) |
| `--no-broadcast` | **Dry-run**: sign locally, print raw hex, don't send |

Flow: quote → confirm → `wrap-and-swap-unsigned` (PSBT) → local signing (SIGHASH_ALL; taproot key-spend tweak for p2tr) → txid cross-check against the API's `possibleTxId` → broadcast → explorer link + status hint. The wrap completes after 4 Bitcoin confirmations plus teleporter submission (typically 40–60 minutes).

#### `teleswap unwrap` — EVM chain → native BTC

```sh
teleswap unwrap --amount 100 --from polygon --token USDT --btc-address bc1q…
```

| Flag | Description |
|---|---|
| `--amount <AMT>` | Token amount (human units; `--raw` for smallest units) |
| `--from <net>` | Source network |
| `--token <SYMBOL\|0x…>` | Input token (omit = native) |
| `--btc-address <addr>` | BTC destination; defaults to your own BTC wallet address when a BTC key is configured |
| `--min-btc <BTC>` | Minimum BTC out guard |
| `--fixed-output` | Advanced: pass `isFixedToken=false` to the API (amount stays in input-token units) |
| `--inputs-only` | **Dry-run, keyless**: print `{contract, method, params, value}` and exit |
| `--no-approve` | Fail instead of sending an ERC-20 approval |
| `--gas-limit`, `--max-fee-per-gas`, `--max-priority-fee-per-gas` | Gas overrides |

Flow: quote → `swap-and-unwrap-inputs` → allowance check (+ `approve(contract, amount)` with its own confirmation when short) → dynamic ABI encoding of the API's positional params against the vendored **BurnRouter**/**EthConnector** ABI (or the API's inline `methodABI`) → gas estimate +20% → submit with the API-specified native `value` attached → receipt → explorer link. Base networks call the BurnRouter directly; cross-chain networks call the EthConnector, which bridges via Across to a base network.

### Wallet & config

```sh
teleswap wallet btc address|balance|utxos
teleswap wallet evm address|balance [--network <net>] [--token <SYMBOL|0x…>]
teleswap config setup|show|set|unset|path
teleswap completions <bash|zsh|fish|powershell>
teleswap commands        # machine-readable JSON catalog of every command
teleswap version
```

## JSON mode & agents

- `-o json` prints **exactly one JSON document on stdout**; all diagnostics go to stderr. Errors in JSON mode go to stdout as `{"error": "<category>", "message": "…", "retryable": bool, "suggestion": "…"}` with a non-zero exit code.
- CLI-computed additions (txids, explorer URLs, formatted amounts) live under the `cli` key, keeping the raw API payload intact.
- Machine catalogs: [`agents/tool-catalog.json`](agents/tool-catalog.json) (also embedded: `teleswap commands -o json`) and [`agents/error-catalog.json`](agents/error-catalog.json).
- Agent guidance, autonomy levels, and safety rules: [AGENTS.md](AGENTS.md) and [`skills/`](skills/).
- Example scripts: [`agents/examples/`](agents/examples/).

### Interactive TUI

```sh
teleswap tui              # full-screen dashboard, opens on the Overview view
teleswap tui tokens       # or: quote
```

A live, read-only terminal dashboard in TeleSwap's brand palette (the site's
green `#22c55e` on near-black, Bitcoin-orange accents):

- **Overview** — BTC price, network list with routing class and status, and a
  polygon fee snapshot. Auto-refreshes every 60 seconds.
- **Tokens** — every bridgeable token with decimals and USD price; `n` cycles
  the network filter.
- **Quote** — an interactive form: pick direction (wrap/unwrap), cycle
  networks and tokens with `←/→`, type an amount, press `Enter` for a live
  quote with itemized fees. Nothing in the TUI can move funds.

Keys: `1-3`/`Tab` switch views · `r` refresh · `?` help · `q` quit.
Requires a real terminal (refuses cleanly when piped).

### Interactive shell

```sh
teleswap interactive      # alias: teleswap shell
```

A REPL with persistent history (`~/.config/teleswap/history`, 0600): every
CLI command works without the `teleswap` prefix, including `-o json` and
per-line flag overrides.

```text
teleswap> price BTC
teleswap> quote wrap --amount 0.001 --to polygon --token USDC
teleswap> wallet btc address
teleswap> exit
```

`mcp` and the stdin-key flags are rejected in-shell (they need exclusive
stdio); everything else behaves exactly like the one-shot CLI.

### MCP server

```sh
teleswap mcp                     # read-only tools over stdio (MCP protocol)
teleswap mcp --allow-dangerous   # additionally expose wrap/unwrap
```

Runs a Model Context Protocol stdio server whose tools are derived from the same catalog as `teleswap commands`. Read-only tools only, by default. With `--allow-dangerous`, `wrap`/`unwrap` appear but are **forced into their dry-run forms** (`--psbt-only` / `--inputs-only`) unless the call sets `acknowledge_fund_moving: true` — the human-approval gate survives into MCP. Signing keys are taken from the server process's environment/config; they cannot be passed through tool calls.

Claude Desktop / MCP client config:

```json
{ "mcpServers": { "teleswap": { "command": "teleswap", "args": ["mcp"] } } }
```

## Networks & tokens

| Network | Chain ID | Type | Example tokens |
|---|---|---|---|
| bitcoin | — | source | BTC |
| polygon | 137 | base | TELEBTC, USDT, USDC, USDC.e, WBTC, WETH, WMATIC |
| bsc | 56 | base | TELEBTC, USDT, USDC, ETH, BTCB, WBNB |
| ethereum | 1 | cross-chain | ETH, WETH, USDT, USDC, WBTC, cbBTC |
| arbitrum | 42161 | cross-chain | ETH, USDT, USDC, WBTC |
| optimism | 10 | cross-chain | ETH, USDT, USDC, WBTC |
| base | 8453 | cross-chain | ETH, USDC, WBTC |
| unichain | 130 | cross-chain | ETH, USDC |
| ton | 1100 | base (quotes only) | TON, USD₮, TELEBTC |

Live list: `teleswap networks` / `teleswap tokens` — the CLI never hardcodes token lists.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Success |
| 1 | API, network, or on-chain failure |
| 2 | Usage or validation error |
| 3 | Key or config error |
| 4 | Aborted (confirmation declined or missing) |

## Development

```sh
make lint          # cargo fmt --check + clippy -D warnings
make test          # unit + wiremock + assert_cmd (never hits live endpoints)
make build         # release build
make smoke         # live READ-ONLY smoke test against the mainnet API
make audit         # cargo audit + cargo deny check licenses
make docker-test   # the full pipeline inside a container
scripts/vendor-assets.sh   # re-vendor ABIs/configs from @teleportdao npm packages
```

The interactive extras are cargo features, all enabled by default: `tui`
(dashboard), `shell` (REPL), `mcp` (MCP server). For a lean, scripting-only
binary:

```sh
cargo build --release --no-default-features
```

Architecture and conventions: [CLAUDE.md](CLAUDE.md).

## Testing

- **Unit tests**: amount math, address validation, key-derivation vectors (BIP39 reference mnemonic), PSBT signing against captured API fixtures (the signed txid must equal the API's `possibleTxId`), dynamic ABI encoding against captured `swap-and-unwrap-inputs` fixtures.
- **Wiremock integration**: every endpoint mocked with fixtures captured from the real API; retry/backoff behavior; full wrap flow (mock TeleSwap + mock Bitcoin API, asserting the exact broadcast bytes); full unwrap flow (mock JSON-RPC node, decoding the submitted EIP-1559 transaction and asserting calldata); a secret-leak test that scans every outbound request for key material.
- **CLI tests**: help/usage/exit codes/JSON contract/config lifecycle via assert_cmd with scrubbed environments.
- **No test ever hits a live endpoint, signs with a real key, or broadcasts anything.** The only live checks are the explicitly read-only `make smoke` and the Docker pipeline that wraps it.

## Disclaimer & license

This software interacts with a live bridge protocol — see [DISCLAIMER.md](DISCLAIMER.md). Licensed [MIT](LICENSE).
