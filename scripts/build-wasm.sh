#!/bin/bash
# Build the account decoder for the browser into wasm/pkg (gitignored).
# Needs: rustup target add wasm32-unknown-unknown; cargo install wasm-bindgen-cli --version 0.2.130
set -euo pipefail
cd "$(dirname "$0")/.."
# The compiler embeds source paths (in panic messages); keep the home folder and checkout path out of them.
RUSTFLAGS="--remap-path-prefix=$PWD=. --remap-path-prefix=$HOME=~" \
  cargo build --release -p pqtlsn-explorer-wasm --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir wasm/pkg target/wasm32-unknown-unknown/release/pqtlsn_explorer_wasm.wasm
