#!/usr/bin/env bash
# Example: the recommended agent-safe wrap workflow.
#
#  1. quote  (read-only)
#  2. build the unsigned PSBT with --psbt-only  (read-only, nothing signed)
#  3. hand the PSBT to a HUMAN or external signer for approval + broadcast
#  4. track the resulting txid until completion
#
# This script never signs and never broadcasts. It requires a configured
# Bitcoin key only for step 2's signer identity (public key + address).
#
#   TELESWAP_BTC_MNEMONIC=... agents/examples/wrap-status-tracking.sh 0.001 polygon 0xRecipient
set -euo pipefail

AMOUNT="${1:?usage: wrap-status-tracking.sh <btc_amount> <network> <recipient_0x>}"
NETWORK="${2:?missing network}"
RECIPIENT="${3:?missing recipient}"

echo "==> Quote" >&2
teleswap quote wrap --amount "$AMOUNT" --to "$NETWORK" -o json | jq '{
    input: .inputAmountBTC, output: .outputAmount, fees: .teleswapFee}'

echo "==> Building unsigned PSBT (no signing, no broadcast)" >&2
psbt_json=$(teleswap wrap --amount "$AMOUNT" --to "$NETWORK" \
    --recipient "$RECIPIENT" --psbt-only --yes -o json)
echo "$psbt_json" | jq '{psbt: .cli.psbt, expected_txid: .unsigned.possibleTxId}'

cat >&2 <<'EOF'
==> Next steps (human):
    1. Import the PSBT into your wallet (Sparrow, Electrum, hardware wallet).
    2. Verify the outputs: locker deposit + OP_RETURN payload + your change.
    3. Sign and broadcast from the wallet.
    4. Track completion:
         teleswap status <txid> --watch
EOF
