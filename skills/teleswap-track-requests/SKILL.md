---
name: teleswap-track-requests
description: Track TeleSwap wraps/unwraps — status by txid with watch mode, account history with filters, and the waiting queue.
---

# Tracking requests

## Goal
Answer "where is my transfer?" for any wrap/unwrap.

## Prerequisites
None — tracking is public data. You need a txid or an address.

## Steps
1. One-shot status (works with the Bitcoin txid, the EVM tx hash, or a TON txid):
   ```sh
   teleswap status <txid> -o json | jq '{state: .request.state, status: .request.status}'
   ```
   `state`: Pending | Done | Failed.
   `status`: NotProcessed | Pending | Confirmed | Submitted | ExchangeFailed | Failed | Withdrawn.
2. Watch until final (polls every 30s; `--interval` to change):
   ```sh
   teleswap status <txid> --watch
   ```
   Freshly-broadcast transactions may take a few minutes to be indexed;
   `--watch` keeps polling through the not-found window.
3. Account history (BTC and EVM addresses can be mixed):
   ```sh
   teleswap history bc1q... 0xABC... --filter all --limit 20 -o json
   ```
   Filters: `--type WrapAndSwap`, `--network polygon`, `--from-date 2026-01-01`,
   `--order asc`, paging via `--limit/--offset`. Note the API's default
   filter is `done` — pass `--filter all` to include in-flight requests.
4. Waiting queue for an EVM address (cross-chain requests not yet finalized):
   ```sh
   teleswap waiting 0xABC... -o json
   ```

## Interpreting results
- A wrap is credited after 4 BTC confirmations + teleporter submission.
- `targetEvent.targetTransaction.txId` is the destination-chain transaction;
  both explorer links are included in the output.
- `state=Failed` or `status=ExchangeFailed`: funds follow the protocol's
  refund path (teleBTC delivered instead of the swapped token, or withdrawable).
