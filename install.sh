#!/usr/bin/env bash
# TeleSwap CLI installer — downloads the latest release for this platform,
# verifies its SHA-256 against the published SHA256SUMS, and installs to
# ~/.local/bin (or INSTALL_DIR).
#
#   curl -fsSL https://raw.githubusercontent.com/TeleportDAO/teleswap-cli/main/install.sh | bash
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

case "$(uname -s)" in
    Linux) os="unknown-linux-gnu" ;;
    Darwin) os="apple-darwin" ;;
    *) die "unsupported OS: $(uname -s). Build from source: cargo install --git https://github.com/$REPO" ;;
esac
case "$(uname -m)" in
    x86_64 | amd64) arch="x86_64" ;;
    aarch64 | arm64) arch="aarch64" ;;
    *) die "unsupported architecture: $(uname -m)" ;;
esac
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
curl -fsSL "$base/$name.tar.gz" -o "$tmp/$name.tar.gz" ||
    die "download failed — is there a $target build for $VERSION?"
curl -fsSL "$base/SHA256SUMS" -o "$tmp/SHA256SUMS" || die "SHA256SUMS download failed"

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
