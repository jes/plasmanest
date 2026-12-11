#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
PLASMANEST_BUILD_TIME=$(date -u +%Y-%m-%dT%H:%M:%SZ)
export PLASMANEST_BUILD_TIME
cargo build --locked --release --target x86_64-unknown-linux-musl
mkdir -p dist
build_binary=$(mktemp dist/.plasmanest.XXXXXX)
trap 'rm -f "$build_binary"' EXIT
cp target/x86_64-unknown-linux-musl/release/plasmanest "$build_binary"
chmod 755 "$build_binary"
if readelf -l "$build_binary" | rg -q INTERP; then
    echo "Unexpected dynamic loader in portable build" >&2
    exit 1
fi
if readelf -d "$build_binary" | rg -q NEEDED; then
    echo "Unexpected shared-library dependency in portable build" >&2
    exit 1
fi
mv -f "$build_binary" dist/plasmanest
file dist/plasmanest
sha256sum dist/plasmanest > dist/SHA256SUMS
echo "Portable binary: dist/plasmanest"
