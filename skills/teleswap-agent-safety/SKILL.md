---
name: teleswap-agent-safety
description: The safety contract for LLM agents driving the TeleSwap CLI — autonomy levels, dry-run defaults, confirmation gates, and error-envelope handling.
---

# Agent safety contract

## Goal
Let agents use every read-only capability freely while keeping humans in
control of anything that moves funds.

## Autonomy levels
1. **Free (no approval needed):** networks, tokens, price, quote, fees,
   status, history, waiting, utxos, rpc, contracts,
   wallet addresses/balances, config show/path, commands, version.
2. **Prepare-only (default for fund-moving intents):**
   - `wrap ... --psbt-only --yes` → unsigned PSBT for external signing.
   - `unwrap ... --inputs-only` → raw contract call (no key needed).
   These are safe: nothing is signed with a hot key and nothing is sent.
3. **Execute (explicit human approval of the exact quote required):**
   `wrap`/`unwrap` with `--yes`. Never invent `--yes`; quote first, show the
   human the itemized fees and min-output, and only then execute.

## Invocation contract
```sh
teleswap <cmd> -o json 2>/dev/null   # stdout = exactly one JSON document
```
Exit codes: 0 ok · 1 api/network/on-chain · 2 usage/validation · 3 key/config
· 4 aborted/confirmation-missing.

Errors in JSON mode land on **stdout** as
`{"error", "message", "retryable", "suggestion"?}` — branch on `error` and
`retryable` (full semantics in `agents/error-catalog.json`).

## Hard rules
- Never place key material on argv; use env vars or `--*-key-stdin`.
- Never retry an EVM send on timeout — check `teleswap status <txhash>` first.
- Respect exit 4: it means the human-in-the-loop gate fired. Surface the
  pending action to the human instead of forcing `--yes`.
- Treat `wrap` and `unwrap` without dry-run flags as irreversible.
