#!/usr/bin/env bash
# Vendors TeleSwap ABIs and contract-address configs from the official
# @teleportdao npm packages into assets/ (checked into git and embedded
# into the binary via include_str!).
#
# Requirements: curl, tar, node (>= 16), jq, openssl.
# Usage: scripts/vendor-assets.sh [version]
#
# Supply-chain note: each tarball is verified against the integrity hash the
# npm registry publishes for that exact version BEFORE it is extracted or its
# code is `require`d below. This pins us to the authentic published artifact
# (defeating a tampered/MITM'd download). It does NOT sandbox the `require`
# calls themselves — run this script in a container/VM if you do not trust the
# @teleportdao packages' build-time code execution.
set -euo pipefail

VERSION="${1:-4.1.0}"
REGISTRY="https://registry.npmjs.org"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

fetch() { # pkg
    local pkg="$1"
    local url="$REGISTRY/@teleportdao/$pkg/-/$pkg-$VERSION.tgz"
    local meta_url="$REGISTRY/@teleportdao/$pkg/$VERSION"
    echo "Fetching @teleportdao/$pkg@$VERSION"
    curl -sSfL --retry 3 -m 120 "$url" -o "$WORK/$pkg.tgz"
    verify_integrity "$pkg" "$meta_url"
    mkdir -p "$WORK/$pkg"
    tar xzf "$WORK/$pkg.tgz" -C "$WORK/$pkg"
}

# Verify a downloaded tarball against the registry's published integrity hash
# (SRI "sha512-<base64>"), falling back to the legacy sha1 shasum. Fails hard
# on any mismatch or when no hash is published — before the tarball is trusted.
verify_integrity() { # pkg meta_url
    local pkg="$1" meta_url="$2" meta integrity shasum algo want got
    meta="$(curl -sSfL --retry 3 -m 60 "$meta_url")"
    integrity="$(printf '%s' "$meta" | jq -r '.dist.integrity // empty')"
    if [ -n "$integrity" ]; then
        algo="${integrity%%-*}"          # e.g. sha512
        want="${integrity#*-}"           # base64 digest
        got="$(openssl dgst "-$algo" -binary "$WORK/$pkg.tgz" | openssl base64 -A)"
        if [ "$got" != "$want" ]; then
            echo "INTEGRITY MISMATCH for $pkg: expected $integrity, got $algo-$got" >&2
            exit 1
        fi
        echo "  integrity OK ($algo)"
        return
    fi
    shasum="$(printf '%s' "$meta" | jq -r '.dist.shasum // empty')"
    got="$(sha1sum "$WORK/$pkg.tgz" | awk '{print $1}')"
    if [ -z "$shasum" ] || [ "$got" != "$shasum" ]; then
        echo "SHASUM MISMATCH for $pkg: expected ${shasum:-<none published>}, got $got" >&2
        exit 1
    fi
    echo "  shasum OK (sha1)"
}

fetch contracts-helper
fetch configs

mkdir -p "$ROOT/assets/abi" "$ROOT/assets/config"

# --- ABIs: dist files are CommonJS modules with `exports.default = [...]` ---
extract_abi() { # dist-relative-path output-name
    node -e "
        const abi = require('$WORK/contracts-helper/package/dist/abis/$1').default;
        process.stdout.write(JSON.stringify(abi, null, 2) + '\n');
    " > "$ROOT/assets/abi/$2.json"
    echo "Wrote assets/abi/$2.json ($(jq length "$ROOT/assets/abi/$2.json") entries)"
}

extract_abi teleswap/CCBurnRouter.js CCBurnRouter
extract_abi teleswap/EthConnectorLogic.js TeleswapEthConnector
extract_abi general/ERC20.js ERC20

# --- Contract addresses: evaluate the configs package and emit one JSON ---
node -e "
    const contracts = require('$WORK/configs/package/dist/teleswap/contracts-address.js');
    const connectors = require('$WORK/configs/package/dist/teleswap/connector-address.js');
    const tokens = require('$WORK/configs/package/dist/teleswap/tokens-address.js');
    const out = { source: '@teleportdao/configs@$VERSION', contracts: {}, connectors: {}, teleBTC: {} };
    for (const [net, byEnv] of Object.entries(contracts)) {
        if (byEnv && typeof byEnv === 'object' && byEnv.mainnet) out.contracts[net] = byEnv;
    }
    for (const [net, byEnv] of Object.entries(connectors)) {
        if (byEnv && typeof byEnv === 'object' && byEnv.mainnet) out.connectors[net] = byEnv;
    }
    const tele = tokens.teleBTC || tokens.telebtc || {};
    for (const [net, byEnv] of Object.entries(tele)) out.teleBTC[net] = byEnv;
    process.stdout.write(JSON.stringify(out, null, 2) + '\n');
" > "$ROOT/assets/config/contracts.json"
echo "Wrote assets/config/contracts.json"

# --- Chain IDs + HD wallet derivation paths ---
node -e "
    const { chainInfo } = require('$WORK/configs/package/dist/general/chain-info.js');
    const { hdWalletPath } = require('$WORK/configs/package/dist/general/hd-wallet-path.js');
    const { bitcoinAddressTypes } = require('$WORK/configs/package/dist/general/bitcoin-address-types.js');
    const chains = {};
    for (const [key, info] of Object.entries(chainInfo)) {
        if (key.endsWith('_testnet')) continue;
        chains[key] = { chainId: info.chainId, nativeToken: info.nativeToken };
    }
    const out = {
        source: '@teleportdao/configs@$VERSION',
        chains,
        hdWalletPath,
        addressTypesNumber: bitcoinAddressTypes.addressTypesNumber,
    };
    process.stdout.write(JSON.stringify(out, null, 2) + '\n');
" > "$ROOT/assets/config/chains.json"
echo "Wrote assets/config/chains.json"

# --- Sanity checks against well-known mainnet anchors ---
check() { # jq-expr expected label
    local got
    got=$(jq -r "$1" "$ROOT/assets/config/$3")
    if [ "$got" != "$2" ]; then
        echo "ANCHOR MISMATCH: $1 = $got, expected $2" >&2
        exit 1
    fi
}
check '.contracts.polygon.mainnet.ccBurnAddress' '0x0009876C47F6b2f0BCB41eb9729736757486c75f' contracts.json
check '.contracts.polygon.mainnet.lockerAddress' '0xf5D6D369A7F4147F720AEAdd4C4f903aE8046166' contracts.json
check '.connectors.ethereum.mainnet.connectorAddress' '0xFA1B28052Bd8087B1CF64eE9429FEB324e95B0ff' contracts.json
check '.chains.polygon.chainId' '137' chains.json
check '.chains.ethereum.chainId' '1' chains.json
echo "All anchors verified. Vendoring complete."
