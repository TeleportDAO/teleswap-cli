---
name: teleswap-setup
description: Install and configure the TeleSwap CLI — output format, network, and (optionally) signing keys, with the env-var-first security model.
---

# TeleSwap CLI setup

## Goal
Get from zero to a working `teleswap` with the right security posture.

## Prerequisites
- The `teleswap` binary on PATH (`install.sh` on Linux/macOS, `install.ps1` on
  Windows, `cargo install`, or Docker).

## Steps
1. Verify the install and API reachability (no keys needed):
   ```sh
   teleswap version -o json
   teleswap networks -o json | jq '.targetNetworks | length'
   ```
2. Decide whether keys are needed at all. Quotes, fees, status,
   history, and UTXOs work with **no keys**. Only add keys for `wrap`
   (Bitcoin key) or `unwrap` (EVM key).
3. Preferred key source — environment variables (never on argv):
   ```sh
   export TELESWAP_BTC_MNEMONIC="word1 ... word12"   # or TELESWAP_BTC_PRIVATE_KEY (WIF)
   export TELESWAP_EVM_PRIVATE_KEY="0x..."           # or TELESWAP_EVM_MNEMONIC
   ```
4. Confirm derivation (offline; prints addresses, never keys):
   ```sh
   teleswap wallet btc address -o json
   teleswap wallet evm address -o json
   ```
   Non-default Bitcoin address type: add `--btc-address-type p2pkh|p2sh-p2wpkh|p2tr`
   or persist it with `teleswap config set keys.btc_address_type p2tr`.
5. Optional interactive wizard (TTY only): `teleswap config setup`.
   Storing keys in the config file is offered but env vars are recommended;
   the file is plaintext with 0600 permissions.
6. Sanity-check the whole setup: `teleswap config show -o json` reports every
   resolved setting and which key sources are active (keys never printed).

## Confirmation gates
None of the steps above move funds. `wrap`/`unwrap` always show a full quote
and require confirmation (or `--yes`).
