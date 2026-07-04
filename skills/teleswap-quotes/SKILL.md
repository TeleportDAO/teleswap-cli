---
name: teleswap-quotes
description: Get and compare TeleSwap quotes (BTC→token and token→BTC) with itemized fees, minimums, and cross-chain routes — no wallet needed.
---

# Getting TeleSwap quotes

## Goal
Accurate cost/output preview for any wrap or unwrap, before touching keys.

## Prerequisites
None — quotes are public data.

## Steps
1. Discover networks and tokens:
   ```sh
   teleswap networks -o json | jq -r '.targetNetworks[].name'
   teleswap tokens --network polygon -o json | jq -r '.tokens[].symbol'
   ```
2. Wrap quote (BTC → token). Omit `--token` for the native token:
   ```sh
   teleswap quote wrap --amount 0.001 --to polygon --token USDC -o json
   ```
   Key fields: `outputAmount` (smallest units), `cli.outputAmountFormatted`,
   `teleswapFee.totalFeeBTC`, `minInputAmountBTC`, and for cross-chain routes
   `intermediaryChainName` + `internalBridge`.
3. Unwrap quote (token → BTC). Amounts are human units; the CLI converts via
   token decimals (`--raw` to pass smallest units directly):
   ```sh
   teleswap quote unwrap --amount 100 --from polygon --token USDT -o json
   ```
   Key fields: `outputAmountBTC`, `teleswapFee`, `minInputAmountBTC`.
4. Respect minimums: quotes below `minInputAmountBTC` are rejected client-side
   with exit 2 — increase the amount.
5. Compare routes across networks: `agents/examples/quote-compare-networks.sh`.

## Notes
- Fees are BTC-denominated decimal strings; totals in `totalFeeBTC`.
- TON quotes work (`--to ton`, `--from ton`); TON *execution* is out of scope.
