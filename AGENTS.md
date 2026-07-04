# AGENTS.md — driving teleswap-cli as an LLM agent

This file is the invocation contract for autonomous tools. The same content
serves as CONTEXT.md; a terse index lives in [llms.txt](llms.txt).

## Invocation contract

```sh
teleswap <command> [flags] -o json 2>/dev/null
```

- stdout carries **exactly one JSON document** (success payload or error
  envelope); everything else is on stderr.
- The raw API payload is preserved; CLI-computed fields (txids, explorer
  URLs, formatted amounts) are under the `cli` key.
- Discover the full command surface at runtime: `teleswap commands -o json`
  (same content as [agents/tool-catalog.json](agents/tool-catalog.json)).

## Exit codes and error envelope

| Exit | Meaning | Agent action |
|---|---|---|
| 0 | success | proceed |
| 1 | api / network / on-chain failure | check `retryable`; back off and retry if true |
| 2 | usage / validation | fix the input (message lists valid options) |
| 3 | key / config missing or invalid | escalate to the human; never invent keys |
| 4 | aborted / confirmation missing | human-in-the-loop gate — surface, don't force |

JSON-mode errors (stdout): `{"error": "<category>", "message": "…",
"retryable": bool, "suggestion": "…", "status"?: int, "revert"?: string}`.
Categories and per-category guidance: [agents/error-catalog.json](agents/error-catalog.json).

## Backoff table

| Situation | Behavior |
|---|---|
| GET / estimate / unsigned / inputs | CLI already retried 3× (500ms→1s→2s, honours Retry-After). On persistent failure wait ≥30s. |
| 429 / 5xx | `retryable: true` — retry the whole command later. |
| Bitcoin broadcast | Idempotent; retrying is always safe (same txid). |
| **EVM send** | **Never auto-retried.** After any ambiguity, check `teleswap status <txhash>` and the account nonce before considering a resend. |

## Environment variables

| Variable | Purpose |
|---|---|
| `TELESWAP_BTC_PRIVATE_KEY` / `TELESWAP_BTC_MNEMONIC` | Bitcoin signing key (WIF / BIP39) |
| `TELESWAP_EVM_PRIVATE_KEY` / `TELESWAP_EVM_MNEMONIC` | EVM signing key (0x-hex / BIP39) |
| `TELESWAP_API_URL` | TeleSwap API base override |
| `TELESWAP_BTC_API_URL` | Bitcoin API base override |
| `TELESWAP_RPC_URL` | EVM RPC override |
| `TELESWAP_THIRD_PARTY_ID` | Affiliate id |
| `NO_COLOR` | Disable ANSI colors |

Empty-string env vars are treated as unset. Never place key material on argv.

## Dangerous commands

| Command | Moves funds | Safe dry-run |
|---|---|---|
| `wrap` | yes — signs & broadcasts a Bitcoin transaction | `--psbt-only` (build unsigned PSBT; nothing signed) or `--no-broadcast` (sign, don't send) |
| `unwrap` | yes — sends an EVM transaction (+ possible ERC-20 approve) | `--inputs-only` (print the contract call; **no key needed**) |

Everything else is read-only (wallet commands read balances; config commands
touch only the local config file). `tui` and `interactive` are terminal-bound
(they refuse non-TTY use and are not exposed over MCP) — agents should stick
to `teleswap <cmd> -o json`.

## Autonomy guidance

1. **Default to dry-runs.** For any fund-moving intent, produce the artifact
   (`--psbt-only` / `--inputs-only`), show the human the full quote —
   itemized fees, min output, route — and stop.
2. **Execution requires explicit human approval of the exact quoted
   operation.** Only then add `--yes`. Both `wrap` and `unwrap` re-display
   the quote before acting, so what was approved is what runs.
3. Non-interactive sessions without `--yes` exit 4 by design; that is the
   gate working, not an error to engineer around.
4. Verify outcomes with `teleswap status <txid> --watch` instead of assuming
   success; a wrap takes 4 Bitcoin confirmations (≈40–60 min).
5. Amounts: human units by default (`0.001` BTC, `100` USDT); use `--raw`
   only when you already have smallest units. Below-minimum amounts fail
   client-side with the current floor in the message.

Task playbooks: [skills/](skills/) — setup, quotes, wrap, unwrap, tracking,
agent safety, troubleshooting.
