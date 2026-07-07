#!/usr/bin/env bash
# TeleSwap CLI installer — downloads the latest release for this platform,
# verifies its SHA-256 against the published SHA256SUMS, and installs to
# ~/.local/bin (or INSTALL_DIR).
#
#   curl -fsSL https://raw.githubusercontent.com/TeleportDAO/teleswap-cli/main/install.sh | bash
#
# Windows users: run install.ps1 in PowerShell instead (see README).
set -euo pipefail

REPO="TeleportDAO/teleswap-cli"
INSTALL_DIR="${INSTALL_DIR:-$HOME/.local/bin}"
VERSION="${VERSION:-latest}"

say() { printf '%s\n' "$*" >&2; }
die() { say "ERROR: $*"; exit 1; }

command -v curl >/dev/null || die "curl is required"
command -v tar >/dev/null || die "tar is required"
if command -v sha256sum >/dev/null; then
    SHA_CMD="sha256sum"
elif command -v shasum >/dev/null; then
    SHA_CMD="shasum -a 256"
else
    die "sha256sum or shasum is required for checksum verification"
fi

# curl with retries — rides out transient CDN blips and the brief window right
# after a release is published but its assets are still uploading (both surface
# as a 404 that a moment later succeeds). Returns non-zero only after retries.
fetch() { # url outfile
    curl -fsSL --retry 5 --retry-delay 2 --retry-connrefused "$1" -o "$2" 2>/dev/null && return 0
    # Older curl lacks --retry-all-errors, so retry 404s ourselves.
    local i
    for i in 1 2 3 4 5; do
        sleep 2
        curl -fsSL "$1" -o "$2" 2>/dev/null && return 0
    done
    return 1
}

case "$(uname -s)" in
    Linux) os="unknown-linux-gnu" ;;
    Darwin) os="apple-darwin" ;;
    MINGW* | MSYS* | CYGWIN* | Windows_NT)
        die "this is the POSIX installer. On Windows, run in PowerShell:
  irm https://raw.githubusercontent.com/$REPO/main/install.ps1 | iex" ;;
    *) die "unsupported OS: $(uname -s). Build from source: cargo install --git https://github.com/$REPO" ;;
esac
case "$(uname -m)" in
    x86_64 | amd64) arch="x86_64" ;;
    aarch64 | arm64) arch="aarch64" ;;
    *) die "unsupported architecture: $(uname -m). Build from source: cargo install --git https://github.com/$REPO" ;;
esac

# On musl systems (Alpine, etc.) the glibc build cannot run at all. Detect musl
# and pick the static build; a prebuilt static binary exists only for x86_64.
if [ "$os" = "unknown-linux-gnu" ] &&
    { ldd --version 2>&1 | grep -qi musl || [ -e /lib/ld-musl-"$arch".so.1 ]; }; then
    if [ "$arch" = "x86_64" ]; then
        os="unknown-linux-musl"
    else
        die "no prebuilt musl binary for $arch. Build from source: cargo install --git https://github.com/$REPO"
    fi
fi
target="$arch-$os"

if [ "$VERSION" = "latest" ]; then
    VERSION="$(curl -fsSL "https://api.github.com/repos/$REPO/releases/latest" |
        grep -o '"tag_name": *"[^"]*"' | head -1 | cut -d'"' -f4)"
    [ -n "$VERSION" ] || die "could not determine the latest release tag"
fi

name="teleswap-$VERSION-$target"
base="https://github.com/$REPO/releases/download/$VERSION"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

say "Downloading $name.tar.gz ..."
if ! fetch "$base/$name.tar.gz" "$tmp/$name.tar.gz"; then
    # Distinguish "still uploading" from "this platform was not built" by
    # listing what the release actually has, so the message is actionable.
    avail="$(curl -fsSL "https://api.github.com/repos/$REPO/releases/tags/$VERSION" 2>/dev/null |
        grep -o '"name": *"[^"]*"' | cut -d'"' -f4 | grep -E '\.(tar\.gz|zip)$' || true)"
    say "Could not download $name.tar.gz from $VERSION."
    if [ -z "$avail" ]; then
        say "The release has no assets yet — it may still be publishing. Try again in a minute."
    else
        say "No asset for $target in $VERSION. Available assets:"
        printf '%s\n' "$avail" | sed 's/^/  - /' >&2
    fi
    die "Alternatively build from source: cargo install --git https://github.com/$REPO"
fi
fetch "$base/SHA256SUMS" "$tmp/SHA256SUMS" || die "SHA256SUMS download failed"

say "Verifying checksum ..."
expected="$(grep " $name.tar.gz\$" "$tmp/SHA256SUMS" | awk '{print $1}')"
[ -n "$expected" ] || die "no checksum entry for $name.tar.gz"
actual="$(cd "$tmp" && $SHA_CMD "$name.tar.gz" | awk '{print $1}')"
[ "$expected" = "$actual" ] || die "checksum mismatch: expected $expected got $actual"

tar -C "$tmp" -xzf "$tmp/$name.tar.gz"
mkdir -p "$INSTALL_DIR"
install -m 0755 "$tmp/$name/teleswap" "$INSTALL_DIR/teleswap"

say "Installed teleswap $VERSION to $INSTALL_DIR/teleswap"
case ":$PATH:" in
    *":$INSTALL_DIR:"*) ;;
    *) say "NOTE: $INSTALL_DIR is not on your PATH — add: export PATH=\"$INSTALL_DIR:\$PATH\"" ;;
esac
"$INSTALL_DIR/teleswap" --version >&2 || true
say ""
say "Try:  teleswap quote wrap --amount 0.001 --to polygon"
