# Security Policy

`teleswap` signs Bitcoin transactions and submits EVM transactions with
user-provided keys, so security reports are taken seriously.

## Reporting a vulnerability

Please **do not open a public issue** for security-sensitive reports.
Use GitHub's private vulnerability reporting on this repository
(Security → Report a vulnerability), and include:

- the affected command/flow (e.g. wrap signing, unwrap approval, key
  resolution, MCP server),
- reproduction steps or a proof of concept,
- the impact you believe it has (key exposure, funds at risk, spoofed
  output, etc.).

You should receive an acknowledgement within a few days. Please allow
time for a fix and release before public disclosure.

## Scope notes

- **In scope:** anything in this repository — key handling and redaction,
  PSBT signing, transaction encoding/submission, confirmation gates, the
  MCP server's dangerous-tool gating, dependency issues with a concrete
  impact on the CLI.
- **Out of scope:** the TeleSwap protocol contracts, the TeleSwap API,
  lockers/teleporters, and third-party endpoints (mempool.space, public
  RPCs). Protocol-level findings should go to TeleportDAO through the
  channels listed at https://docs.teleswap.xyz.

## Handling keys safely

The CLI never transmits private keys and redacts them from all output;
still, prefer environment variables or `--*-key-file` over flags, use the
dry-run modes (`--psbt-only`, `--inputs-only`) with hardware wallets for
meaningful amounts, and treat any key that has touched a shared machine
as compromised.
