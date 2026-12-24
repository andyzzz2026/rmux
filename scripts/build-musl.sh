#!/usr/bin/env bash
set -euo pipefail

# Build a static musl binary of rmux for Linux VPS deployment.
# Usage:
#   ./scripts/build-musl.sh                          # x86_64-unknown-linux-musl
#   ./scripts/build-musl.sh aarch64-unknown-linux-musl

TARGET="${1:-x86_64-unknown-linux-musl}"

if ! rustup target list --installed | grep -qx "${TARGET}"; then
    echo "Installing Rust target ${TARGET}..."
    rustup target add "${TARGET}"
fi

cargo build --release --target "${TARGET}" -p rmux-cli --bin rmux

BIN="target/${TARGET}/release/rmux"
ls -lh "${BIN}"
if command -v ldd >/dev/null 2>&1; then
    ldd "${BIN}" 2>&1 || true
fi
