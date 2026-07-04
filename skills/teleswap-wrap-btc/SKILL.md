---
name: teleswap-wrap-btc
description: Execute a wrap (BTC → teleBTC/token on an EVM chain) safely — quote, confirm, sign a PSBT locally, broadcast, and track. Includes the agent-safe --psbt-only path.
---

# Wrapping BTC to an EVM chain

## Goal
Move BTC into teleBTC or any supported token on Polygon/BSC/Ethereum/L2s.

## Prerequisites
- A funded Bitcoin key (`TELESWAP_BTC_PRIVATE_KEY` WIF or `TELESWAP_BTC_MNEMONIC`).
- A recipient EVM address (or a configured EVM key to default to).
- UTXOs visible: `teleswap wallet btc utxos -o json`.

## Steps
1. Quote first and check the numbers:
   ```sh
   teleswap quote wrap --amount 0.001 --to polygon --token USDC -o json
   ```
2. **Agent-safe path (recommended for automation):** build the PSBT only,
   then have a human sign in their own wallet:
   ```sh
   teleswap wrap --amount 0.001 --to polygon --token USDC \
     --recipient 0xYourAddress --psbt-only --yes -o json | jq -r '.cli.psbt'
   ```
3. Or sign locally but keep the send manual:
   ```sh
   teleswap wrap ... --no-broadcast --yes -o json | jq -r '.cli.rawTransaction'
   ```
4. Full execution (interactive confirmation unless `--yes`):
   ```sh
   teleswap wrap --amount 0.001 --to polygon --token USDC --recipient 0x...
   ```
   The CLI displays the full quote + itemized fees + min-output guard, asks
   for confirmation, fetches the unsigned PSBT, verifies it, signs all inputs
   locally, checks the txid against the API's `possibleTxId`, and broadcasts.
5. Track: `teleswap status <txid> --watch` — completes after 4 Bitcoin
   confirmations + teleporter submission (typically 40–60 min).

## Safety rails
- Slippage: default min-output is 0.5% under the estimate; tighten with
  `--max-slippage 0.3` or pin exactly with `--min-output <units>`.
- The signer refuses PSBTs whose inputs don't belong to your key, and aborts
  if the locally-computed txid disagrees with the API's prediction.
- `--fee-rate <sat/vB>` pins the Bitcoin fee rate.

## Confirmation gate
Broadcast is irreversible. Default answer is No; `--yes` only after a human
approved the exact quoted operation.
