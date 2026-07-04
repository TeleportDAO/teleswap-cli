# CLAUDE.md — working on teleswap-cli

## Build & test commands

```sh
cargo build --release                      # binary: target/release/teleswap
cargo test --all                           # unit + wiremock + assert_cmd; fully offline
cargo fmt --check && cargo clippy --all-targets -- -D warnings
make smoke                                 # live READ-ONLY mainnet checks (needs network + jq)
make audit                                 # cargo audit + cargo deny check licenses
scripts/vendor-assets.sh                   # refresh assets/ from @teleportdao npm (needs node)
```

MSRV: **1.91** (tracks alloy). Edition 2024. TLS: **rustls only** — never add OpenSSL.

**Cargo features** (all default-on): `tui` (ratatui dashboard), `shell`
(rustyline REPL), `mcp` (stdio MCP server + tokio io-std/io-util).
`--no-default-features` builds the plain CLI (~24 fewer crates, smaller
binary) — CI-gate both configurations: `cargo clippy/test` and
`cargo clippy/test --no-default-features`.

**Dependency rules**: reqwest is pinned to the same minor alloy's HTTP
transport uses (currently 0.13) so only one HTTP stack is compiled — check
`cargo tree -d` after bumping either. Use `alloy::hex` (never add the `hex`
crate), `reqwest::Url` (never add `url`), and ANSI codes via `brand.rs`
(never add `colored`). Dates are hand-rolled in `src/commands/status.rs` /
`build.rs` (no chrono). EVM mnemonics derive via `bip39` +
`bitcoin::bip32` (`src/wallet.rs`) — don't re-enable alloy's
`signer-mnemonic` feature (it drags in a second BIP39 stack).

## Architecture map

```
src/main.rs            thin: parse Cli → resolve URLs/keys/config → AppContext → dispatch → exit code
src/lib.rs             Cli/Command clap tree, AppContext, execute_command() → CommandOutput, dispatch()
src/api/teleswap.rs    TeleSwap REST client: retry, envelope normalization, typed endpoints
src/api/bitcoin.rs     mempool.space-compatible client: balance, fees, broadcast (+ blockstream fallback)
src/api/models.rs      serde models — every field observed in tests/fixtures/*.json
src/btcwallet/mod.rs   WIF/mnemonic parsing, 4 address types, address validation (BTC + EIP-55)
src/btcwallet/psbt.rs  manual PSBT signing/finalizing per input type + txid cross-check
src/evm/mod.rs         alloy provider factory, ERC-20 helpers, tx submission (never auto-retried)
src/evm/encode.rs      dyn-abi encoding of {method, params} against vendored/inline ABIs
src/wallet.rs          key resolution flag > env > config; SecretValue provenance
src/commands/*.rs      one async execute(...) -> Result<CommandOutput> per command family
src/tui/               ratatui dashboard (feature `tui`): app.rs (state/keys/fetch tasks), views.rs, theme.rs
src/shell.rs           rustyline REPL (feature `shell`): parses lines through the same clap tree
src/brand.rs           TeleSwap palette (#22c55e green, #f7931a orange) feeding TUI/help/tables
src/output/            CommandOutput → table (comfy-table) or single-line JSON
src/errors.rs          TeleswapError: stable categories, retryable, suggestion, exit codes
src/config.rs          ~/.config/teleswap/config.toml, atomic 0600 writes, SecretValue
src/assets.rs          include_str! embeds of assets/ + agents/tool-catalog.json
assets/                vendored ABIs + contract addresses (checked in; scripts/vendor-assets.sh)
tests/fixtures/        captured live-API responses — the source of truth for shapes
```

Key pattern: `execute_command(ctx, cmd) -> Result<CommandOutput>` is pure (no
rendering, no exiting) and shared by CLI, tests, and the future MCP server;
`dispatch()` renders. Clients take base-URL overrides so wiremock can point
them anywhere.

## Conventions

- **CommandOutput contract**: `data` is the raw API payload; CLI-computed
  fields go under a `cli` key inside it. Table rows/headers are strings.
  Stdout in JSON mode is exactly one JSON document; everything else → stderr.
- **SecretValue rules**: key material lives in `SecretValue`
  (zeroizing, `Debug`/`Display` = `[REDACTED]`); every struct holding key
  fields hand-writes `Debug`. `config show` prints derived addresses only.
- **Money math**: `rust_decimal::Decimal` for BTC-side; `U256` for EVM-side;
  `f64` is never used for money.
- **Retry policy**: GETs + pure-computation POSTs retry ≤3 on
  timeout/connect/5xx/429 (honours `Retry-After`); Bitcoin broadcast retries
  are safe (same txid, blockstream fallback); **EVM sends are never
  auto-retried**.
- **Errors**: add variants to `TeleswapError` with a stable category string,
  mirror them in `agents/error-catalog.json`, and keep the exit-code contract
  (0/1/2/3/4) intact.
- **Fixture-based tests**: every rendered field must come from a fixture or a
  live response actually observed. **No test may hit a live endpoint, sign
  with a real key, or broadcast** — live verification happens only in
  `scripts/smoke.sh` (read-only).
- **TUI rendering is TestBackend-tested**: views are pure functions of
  `&App`; tests inject fixture data via `Msg` and assert the drawn buffer.
  Fetches run as tokio tasks reporting through an unbounded channel — the
  render loop never awaits the network.
- **Catalog lockstep**: `agents/tool-catalog.json` is embedded via
  `include_str!` and a unit test walks the clap tree asserting 1:1 coverage —
  adding a command means updating the catalog.

## API endpoint ↔ command map

| Endpoint | Command |
|---|---|
| POST /v2/teleswap/utils/wrap-and-swap-estimate | `quote wrap` (+ inside `wrap`) |
| POST /v2/teleswap/utils/wrap-and-swap-unsigned | `wrap` |
| POST /v2/teleswap/utils/swap-and-unwrap-estimate(-ton) | `quote unwrap` (+ inside `unwrap`) |
| POST /v2/teleswap/utils/swap-and-unwrap-inputs | `unwrap` |
| GET /v2/teleswap/requests | `history` |
| GET /v2/teleswap/requests/tx/{txId} | `status` |
| GET /v2/teleswap/requests/waiting/tx/{txId} | `status` (fallback) |
| GET /v1/teleswap/cross-chain/waiting-request/{addr} | `waiting` |
| GET /v1/teleswap/utils/fee-params/{network} | `fees` |
| GET /v1/general/network-and-tokens | `networks`, `tokens`, `price`, token resolution |
| GET /v1/proxy/get-utxo/{address} | `utxos`, `wallet btc utxos` |
| GET /v1/utils/get-evm-networks-rpc | `rpc`, RPC discovery for `unwrap`/`wallet evm balance` |

## Gotchas (learned from the live API)

- **Envelope drift**: responses are `{"data":…, "success":true}` or bare;
  some carry extra top-level keys (`total`, `speed`).
  `normalize_envelope` unwraps and preserves `total` as `{items, total}` —
  use `items_of()` when a client method expects an array.
- **`userAddresses` is a comma-separated string**, not `userAddresses[]`
  array syntax (the API rejects the array form with a Joi error).
- **`wrap-and-swap-unsigned` effectively requires `minOutputAmount`**
  (`speed` defaults on server-side: "when speed is true you should set min
  output amount"). The CLI always sends one (estimate − slippage).
- **`staticUTXO` items are `{hash, index, value, signerInfo}`** (`hash`, not
  `txId`), and for **p2pkh** the API must fetch the real previous tx (it
  errors on unknown outpoints) because legacy inputs need `non_witness_utxo`.
- **PSBTs carry no `bip32_derivation`**, so `bitcoin::Psbt::sign`'s key
  lookup finds nothing — signing is manual per input type
  (`src/btcwallet/psbt.rs`). For segwit types the signed txid must equal the
  API's `possibleTxId`; p2sh-p2wpkh/p2pkh predictions are not provided.
- **Decimal handling**: BTC-side amounts are decimal strings (8dp);
  EVM-side amounts are smallest-unit integer strings.
- **Cross-chain unwrap** responses include an inline `methodABI` (preferred
  over the vendored ABI) and a non-zero `value` — for the observed
  WETH-on-Ethereum route, `value == inputAmount` (funds travel as native ETH,
  so no ERC-20 approval). The approval heuristic is:
  ERC-20 input && `value != inputAmount` (exact equality signals
  native-carry; anything else is a relayer fee and needs allowance).
- **Ethereum's intermediary chain is BSC** for unwraps (path tokens are BSC
  addresses), while wrap estimates to Ethereum route via Polygon — trust the
  API response, not assumptions.
- **Cloudflare 403s** happen at the API edge (no JSON body) — surfaced with a
  clear message + `--api-url` suggestion.
- **addressTypesNumber** (script types in contract params): p2pk=0, p2pkh=1,
  p2sh=2, p2wpkh=3, p2wsh=4, p2tr=5.
- **HD paths**: `@teleportdao/configs` maps **p2tr to m/84'/0'/0'** (not
  BIP86's 86') — we follow the SDK; users can override with
  `--btc-derivation-path m/86'/0'/0'/0/0`.
- Dependency drift vs the original spec: alloy is pinned at **2.x**
  (spec said 0.9) and dialoguer at 0.12 — resolved to current stable
  equivalents. The spec's `colored`, `chrono`, `hex`, and `url` crates were
  dropped in the 2026-07 dependency slim-down (see "Dependency rules"
  above); `/v1/general/swap-token-data` and `/v1/proxy/get-across-fee` have
  no client methods (dead code removed — `price` reads
  `network-and-tokens`).
