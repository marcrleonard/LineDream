#!/usr/bin/env bash
# Builds terrain_kernels.wasm, which worker.mjs loads. Needs rustup's wasm32-unknown-unknown target:
#   rustup target add wasm32-unknown-unknown
# The .wasm is committed, so the site deploys without a Rust toolchain; rebuild it after changing src/.
set -euo pipefail
cd "$(dirname "$0")"
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/terrain_kernels.wasm terrain_kernels.wasm
ls -l terrain_kernels.wasm
