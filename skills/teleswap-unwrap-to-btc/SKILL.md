---
name: teleswap-unwrap-to-btc
description: Execute an unwrap (ERC-20/native token → native BTC) safely — quote, approve if needed, submit the contract call, and track. Includes the keyless --inputs-only path.
---

# Unwrapping tokens back to BTC

## Goal
Swap/burn a token on an EVM chain and receive native BTC at your address.

## Prerequisites
- A funded EVM key (`TELESWAP_EVM_PRIVATE_KEY` or `TELESWAP_EVM_MNEMONIC`)
  with gas for the transaction (native value is attached on cross-chain routes).
- A destination Bitcoin address (or a configured BTC key to default to).

## Steps
1. Quote first:
   ```sh
   teleswap quote unwrap --amount 100 --from polygon --token USDT -o json
   ```
2. **Keyless inspection (safe):** fetch the exact contract call without any key:
   ```sh
   teleswap unwrap --amount 100 --from polygon --token USDT \
     --btc-address bc1qYourAddress --inputs-only -o json
   ```
   Returns `{contractAddress, method, params, value}` — submit from a
   multisig/external signer if you prefer.
3. Full execution:
   ```sh
   teleswap unwrap --amount 100 --from polygon --token USDT --btc-address bc1q...
   ```
   The CLI quotes, shows the assigned locker + contract + attached value,
   checks ERC-20 allowance (sending an `approve` for exactly the input amount
   if short — separate confirmation), encodes the call against the vendored
   ABI (or the API's inline `methodABI`), estimates gas +20%, submits, and
   waits for the receipt.
4. Track: `teleswap status <txhash> --watch`. The locker sends native BTC
   after the burn proof finalizes (typically under an hour).

## Safety rails
- `--min-btc <BTC>` sets the on-chain minimum-received guard.
- `--no-approve` fails instead of sending an approval (for pre-approved flows).
- Gas overrides: `--gas-limit`, `--max-fee-per-gas`, `--max-priority-fee-per-gas`.
- Failed/reverted transactions are reported with decoded revert reasons when
  the node provides them; the CLI never auto-retries an EVM send.

## Confirmation gate
Two prompts can appear: the ERC-20 approval and the unwrap itself. Both
default to No; `--yes` covers both only after human approval.
