#!/usr/bin/env bash
# Example: poll the BTC price and the effective wrap rate to Polygon USDC,
# printing one CSV line per sample. Read-only; no keys needed.
#
#   agents/examples/price-monitor.sh [interval_seconds] [samples]
set -euo pipefail

INTERVAL="${1:-60}"
SAMPLES="${2:-10}"

echo "timestamp,btc_usd,usdc_out_for_0.001_btc,total_fee_btc"
for _ in $(seq 1 "$SAMPLES"); do
    price=$(teleswap price BTC -o json 2>/dev/null | jq -r '.prices[0].priceUSD')
    quote=$(teleswap quote wrap --amount 0.001 --to polygon --token USDC -o json 2>/dev/null)
    out=$(echo "$quote" | jq -r '.cli.outputAmountFormatted')
    fee=$(echo "$quote" | jq -r '.teleswapFee.totalFeeBTC')
    echo "$(date -u +%FT%TZ),$price,$out,$fee"
    sleep "$INTERVAL"
done
