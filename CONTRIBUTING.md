# Contributing

Thanks for helping improve teleswap-cli!

## Ground rules

1. **Every PR must pass the gates** (CI enforces them):
   ```sh
   cargo fmt --check
   cargo clippy --all-targets -- -D warnings
   cargo test --all
   ```
2. **No test may hit a live endpoint, sign with a real key, or broadcast
   anything.** New API behavior is tested with wiremock + fixtures captured
   into `tests/fixtures/` (capture once with `curl`, commit the JSON). Live
   verification belongs only in `scripts/smoke.sh` and must stay read-only.
3. **Secret safety is non-negotiable**: key material lives in `SecretValue`,
   every key-bearing struct hand-writes `Debug`, and nothing key-derived may
   be logged or sent anywhere except the derived public key/address to the
   TeleSwap API. Extend the secret-leak test when adding key paths.
4. **Keep the agent contract stable**: stdout in JSON mode is one JSON
   document; error categories are append-only; exit codes 0/1/2/3/4 are
   frozen. New commands must be added to `agents/tool-catalog.json`
   (a unit test enforces lockstep with the clap tree).
5. Prefer boring, readable Rust. No `unwrap()` outside tests; no `panic!`
   reachable from user input.

## Commit style

Conventional commits: `feat:`, `fix:`, `test:`, `docs:`, `ci:`, `chore:`,
`refactor:`. One logical change per commit.

## Refreshing vendored assets

`scripts/vendor-assets.sh [version]` re-extracts ABIs and contract addresses
from the `@teleportdao/*` npm packages into `assets/` (requires node + jq).
The script cross-checks known mainnet anchor addresses and fails loudly on
mismatch; commit the resulting diff separately.

## Release

Tag `vX.Y.Z` on main. The release workflow builds
linux/macos × x86_64/aarch64 tarballs, publishes SHA256SUMS, and `install.sh`
verifies checksums on install.
