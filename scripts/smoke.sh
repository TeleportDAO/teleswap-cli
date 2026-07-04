#!/usr/bin/env bash
# Live read-only smoke test against the real TeleSwap mainnet API.
#
# Runs every public command with -o json and validates the response shape
# with jq. Strictly read-only: zero keys, zero signing, zero broadcasts.
#
# Usage: scripts/smoke.sh [path-to-teleswap-binary]
set -uo pipefail

BIN="${1:-./target/release/teleswap}"
if [ ! -x "$BIN" ]; then
    BIN="$(command -v teleswap || true)"
fi
if [ -z "${BIN:-}" ] || [ ! -x "$BIN" ]; then
    echo "FATAL: teleswap binary not found (build with 'make build' first)" >&2
    exit 1
fi
command -v jq >/dev/null || { echo "FATAL: jq is required" >&2; exit 1; }

PASS=0
FAIL=0
declare -a FAILURES=()

check() { # name command... -- jq-assertion
    local name="$1"; shift
    local args=()
    while [ "$1" != "--" ]; do args+=("$1"); shift; done
    shift
    local assertion="$1"
    local out
    if ! out="$("$BIN" "${args[@]}" -o json 2>/tmp/smoke-stderr.txt)"; then
        FAIL=$((FAIL + 1))
        FAILURES+=("$name: command failed: $(tail -1 /tmp/smoke-stderr.txt)")
        echo "✗ $name (command failed)"
        return
    fi
    if echo "$out" | jq -e "$assertion" >/dev/null 2>&1; then
        PASS=$((PASS + 1))
        echo "✓ $name"
    else
        FAIL=$((FAIL + 1))
        FAILURES+=("$name: assertion '$assertion' failed on: $(echo "$out" | head -c 200)")
        echo "✗ $name (assertion failed)"
    fi
}

echo "Smoke-testing $BIN against the live TeleSwap mainnet API"
echo "──────────────────────────────────────────────────────────"

check "networks" networks -- \
    '.targetNetworks | type == "array" and length > 0'

check "tokens --network polygon" tokens --network polygon -- \
    '.tokens | map(select(.symbol == "TELEBTC")) | length > 0'

check "price BTC" price BTC -- \
    '.prices[0].priceUSD | tonumber > 0'

check "quote wrap 0.001 BTC -> polygon USDC" \
    quote wrap --amount 0.001 --to polygon --token USDC -- \
    '(.teleswapFee.totalFeeBTC | tonumber >= 0) and (.outputAmount | tonumber > 0)'

check "quote wrap 0.001 BTC -> ethereum (cross-chain)" \
    quote wrap --amount 0.001 --to ethereum -- \
    '(.teleswapFee.totalFeeBTC | length > 0) and (.internalBridge != null)'

check "quote unwrap 100 USDT (polygon) -> BTC" \
    quote unwrap --amount 100 --from polygon --token USDT -- \
    '(.outputAmountBTC | tonumber > 0) and (.teleswapFee.totalFeeBTC | length > 0)'

check "fees --network polygon" fees --network polygon -- \
    '.lockerPercentageFee != null'

check "rpc" rpc -- \
    '.polygon | startswith("https://")'

check "contracts" contracts --network polygon -- \
    '.contracts.polygon.mainnet.ccBurnAddress == "0x0009876C47F6b2f0BCB41eb9729736757486c75f"'

# Harvest a real deposit address + txid for the status/history/utxos checks.
# The CLI no longer exposes locker browsing, so source the fixture data
# directly from the public API (read-only).
API_BASE="${TELESWAP_API_URL:-https://api.teleportdao.xyz/api}"
LOCKER_ADDR="$(curl -sS -m 20 "$API_BASE/v1/teleswap/select-locker/polygon?amount=0.001&type=wrap" | jq -r '.data.preferred.sourceAddress // empty')"
if [ -n "$LOCKER_ADDR" ] && [ "$LOCKER_ADDR" != "null" ]; then
    check "utxos <locker>" utxos "$LOCKER_ADDR" -- \
        '.cli.count >= 0'
    # The utxos payload is an array or an {items,total} object depending on
    # whether the API sends a total sibling; handle both shapes.
    TXID="$("$BIN" utxos "$LOCKER_ADDR" -o json 2>/dev/null | jq -r '.utxos | (if type == "array" then . else (.items // []) end) | (.[0].txId // empty)')"
    if [ -n "$TXID" ]; then
        check "status <real txid>" status "$TXID" -- \
            '.request.type | length > 0'
        USER_ADDR="$("$BIN" status "$TXID" -o json 2>/dev/null | jq -r '.request.fromAddress // empty')"
        if [ -n "$USER_ADDR" ]; then
            check "history <real user>" history "$USER_ADDR" --filter all --limit 3 -- \
                '.items | type == "array"'
        else
            echo "~ history: skipped (no user address harvested)"
        fi
        EVM_ADDR="$("$BIN" status "$TXID" -o json 2>/dev/null | jq -r '.request.toAddress // empty')"
        if [ -n "$EVM_ADDR" ] && [[ "$EVM_ADDR" == 0x* ]]; then
            check "waiting <evm user>" waiting "$EVM_ADDR" -- \
                'type == "object" or type == "array"'
        fi
    else
        echo "~ status/history: skipped (no txid harvested)"
    fi
else
    echo "~ utxos/status/history: skipped (no locker address)"
fi

check "version" version -- \
    '.version | length > 0'

check "commands catalog" commands -- \
    '.schema_version >= 1'

echo "──────────────────────────────────────────────────────────"
echo "Smoke result: $PASS passed, $FAIL failed"
if [ "$FAIL" -gt 0 ]; then
    printf '%s\n' "${FAILURES[@]}" >&2
    exit 1
fi
