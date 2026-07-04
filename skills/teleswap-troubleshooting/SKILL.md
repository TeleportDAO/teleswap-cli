---
name: teleswap-troubleshooting
description: Diagnose common TeleSwap CLI failures — API errors, minimums, key problems, RPC issues, stuck requests — and the right next step for each.
---

# Troubleshooting

## Goal
Map each failure signature to its cause and fix.

## Playbook
1. **"below the protocol minimum"** (exit 2) — the amount is under
   `minInputAmountBTC`. Check the current floor:
   `teleswap quote wrap --amount 0.01 --to <net> -o json | jq .minInputAmountBTC`.
2. **"unknown token ... available: ..."** (exit 2) — the symbol isn't on that
   network; the message lists what is. For unlisted contract addresses pass
   smallest units with `--raw`.
3. **"no Bitcoin/EVM key configured"** (exit 3) — set
   `TELESWAP_BTC_PRIVATE_KEY`/`TELESWAP_EVM_PRIVATE_KEY` (or mnemonics), or
   run `teleswap config setup`. Verify with `teleswap config show -o json`.
4. **"WIF key is for mainnet but the CLI is targeting testnet"** (exit 3) —
   key/network mismatch; drop `--testnet` or use a matching key.
5. **HTTP 403 from the API** — the Cloudflare edge blocked the request.
   Usually transient; retry later. `--api-url` can point at another gateway.
6. **HTTP 5xx / 429** — already retried 3× with backoff. `"retryable": true`
   in the envelope; wait 30s+ and retry the command.
7. **"gas estimation failed (the call would revert)"** (exit 1) — usually
   insufficient token balance, missing allowance (did you pass
   `--no-approve`?), or a stale quote past its deadline. Re-quote and retry.
8. **Broadcast rejected** — the message carries the node's reason
   (`min relay fee not met`, `bad-txns-inputs-missingorspent` = UTXO already
   used). Rebroadcast of the identical tx is always safe.
9. **`status` says not found** — new transactions take a few minutes to be
   indexed; use `--watch`. Still missing after ~15 min: verify the txid on
   `https://mempool.space/tx/<txid>`.
10. **Request stuck Pending** — wraps need 4 BTC confirmations; check
    confirmations on the explorer link in the status output. Cross-chain
    routes add an Across-bridge leg (see `teleswap waiting <evm-address>`).
11. **Anything opaque** — add `-v`: every request/response line goes to
    stderr with secrets redacted; stdout stays machine-clean.
