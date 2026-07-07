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

Push a `vX.Y.Z` tag on main and let the workflow do the rest — **do not
pre-create or publish the release in the GitHub UI.** The workflow builds
Linux (x86_64/aarch64, glibc + static musl), macOS (x86_64/aarch64), and
Windows (x86_64) artifacts — `.tar.gz` on unix, `.zip` on Windows — publishes
`SHA256SUMS`, and `install.sh` / `install.ps1` verify checksums on install.
`install.sh` installs the static **musl** build on Linux by default (glibc
builds are pinned to the builder's glibc and fail on older distros), so keep the
`*-unknown-linux-musl` targets for both arches in the matrix.

The workflow attaches every binary to a **draft** release and only flips it to
published+latest once all assets are uploaded. This is deliberate: a release
that is visible before its assets exist makes `install.sh`'s "latest" lookup
resolve to it and then 404 on download. Pre-publishing the release by hand
reopens that window, so don't.
