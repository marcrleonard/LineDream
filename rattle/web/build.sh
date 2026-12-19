#!/bin/bash
# Builds tide.wasm: the movie's scene (examples/movie/src/scene.rt) and the linedream crate, compiled from
# the same sources by rustc for the web. Rattle has no WebAssembly target yet, so this is the Rust side of
# the dialect: no Rattle proofs apply to it.
#
#     web/build.sh        writes web/tide.wasm
#
# Needs rustup's wasm32-unknown-unknown target.

set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(dirname "$here")
work=$root/build/web
rm -rf "$work"
mkdir -p "$work/linedream/src" "$work/tide/src"

strip() { grep -v '^#!\[dialect(Rust)\]$' "$1"; }
for file in "$root"/linedream/src/*.rt; do strip "$file" > "$work/linedream/src/$(basename "${file%.rt}").rs"; done
strip "$root/examples/movie/src/scene.rt" > "$work/tide/src/scene.rs"
cp "$here/tide.rs" "$work/tide/src/lib.rs"

cat > "$work/linedream/Cargo.toml" <<TOML
[package]
name = "linedream"
version = "0.4.0"
edition = "2024"
TOML

cat > "$work/tide/Cargo.toml" <<TOML
[package]
name = "tide"
version = "0.1.0"
edition = "2024"

[lib]
crate-type = ["cdylib"]

[dependencies]
linedream = { path = "../linedream" }

[profile.release]
opt-level = "s"
lto = true
codegen-units = 1
panic = "abort"
strip = true
TOML

(cd "$work/tide" && cargo build --quiet --release --target wasm32-unknown-unknown)
cp "$work/tide/target/wasm32-unknown-unknown/release/tide.wasm" "$here/tide.wasm"
echo "wrote $here/tide.wasm ($(wc -c < "$here/tide.wasm") bytes)"
