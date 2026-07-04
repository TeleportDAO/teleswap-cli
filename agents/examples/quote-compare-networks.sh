#!/usr/bin/env bash
# Example: compare what 0.01 BTC yields as USDC across target networks,
# including fees, to pick the cheapest route. Read-only; no keys needed.
#
#   agents/examples/quote-compare-networks.sh [btc_amount]
set -euo pipefail

AMOUNT="${1:-0.01}"
NETWORKS=(polygon bsc ethereum arbitrum optimism base)

printf '%-10s %-16s %-14s %s\n' "network" "usdc_out" "total_fee_btc" "route"
for net in "${NETWORKS[@]}"; do
    quote=$(teleswap quote wrap --amount "$AMOUNT" --to "$net" --token USDC -o json 2>/dev/null) || {
        printf '%-10s %s\n' "$net" "(no USDC route)"
        continue
    }
    out=$(echo "$quote" | jq -r '.cli.outputAmountFormatted // "-"')
    fee=$(echo "$quote" | jq -r '.teleswapFee.totalFeeBTC // "-"')
    bridge=$(echo "$quote" | jq -r 'if .internalBridge then "cross-chain via \(.intermediaryChainName)" else "direct" end')
    printf '%-10s %-16s %-14s %s\n' "$net" "$out" "$fee" "$bridge"
done
