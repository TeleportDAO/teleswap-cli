# Disclaimer

**Read this before using `teleswap` with real funds.**

## Real-money risk

`wrap` and `unwrap` move real bitcoin and real on-chain tokens. Transactions
on Bitcoin and EVM chains are **irreversible**. A wrong address, a wrong
network flag, a mistyped amount, or a stale quote can permanently lose funds.
Always test with small amounts first, and read every confirmation prompt.

## Bridge-protocol risk

TeleSwap is a cross-chain bridge with on-chain light clients, collateralized
lockers, relayers, AMM integrations, and (for some routes) the Across bridge.
Bridges carry protocol risk beyond this CLI's control: smart-contract bugs,
locker undercollateralization, oracle failures, chain reorganizations,
liquidity shortfalls, and governance actions. This CLI cannot protect you
from protocol-level failures.

## Keys are your responsibility

Private keys and mnemonics you configure are used to sign locally and are
never transmitted by this tool — but *you* are responsible for the machine
they live on. Prefer environment variables over flags, never commit keys,
and treat any key that has touched a shared machine as compromised. For
meaningful amounts, use the dry-run flags (`--psbt-only`, `--inputs-only`)
and sign with a hardware wallet instead of a hot key.

## AI-agent usage warning

This CLI is deliberately friendly to LLM agents. If you wire it into an
agent: keep the agent on read-only commands and the dry-run flags, never
give an agent standing access to funded keys with `--yes`, and require a
human to approve every quoted fund-moving operation. The exit-4 confirmation
gate exists precisely so automation cannot silently spend your money.

## No warranty

This software is provided "as is", without warranty of any kind, express or
implied. In no event shall the authors be liable for any claim, damages, or
other liability arising from its use. See [LICENSE](LICENSE).

## Accuracy

Quotes, fees, and balances come from public APIs (TeleSwap, mempool.space,
public RPCs) and can be stale, rate-limited, or wrong. Verify independently
before large transfers.
