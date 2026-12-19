#!/bin/bash
# A quick check that needs no Rattle toolchain: builds the port with rustc (the Rust dialect is Rust, minus
# its `#![dialect(Rust)]` line), then compares its SVG with the Python package's.
#
#     tools/native_check.sh [WORK_DIR]
#
# This checks the logic only. Rattle's own build is tools/build_stage0.sh, or Bazel with a full toolchain.

set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
repo=$(dirname "$here")
work=${1:-$(mktemp -d)}
mkdir -p "$work"

# Copy each crate, as .rs, without the dialect attribute.
for crate in linedream examples/golden examples/quickstart examples/example examples/bench examples/movie; do
  mkdir -p "$work/$crate/src"
  for file in "$here/$crate"/src/*.rt; do
    grep -v '^#!\[dialect(Rust)\]$' "$file" > "$work/$crate/src/$(basename "${file%.rt}").rs"
  done
done

cat > "$work/Cargo.toml" <<EOF
[package]
name = "linedream"
version = "0.4.0"
edition = "2024"

[lib]
path = "linedream/src/lib.rs"

[[bin]]
name = "golden"
path = "examples/golden/src/main.rs"

[[bin]]
name = "quickstart"
path = "examples/quickstart/src/main.rs"

[[bin]]
name = "example"
path = "examples/example/src/main.rs"

[[bin]]
name = "bench"
path = "examples/bench/src/main.rs"

[[bin]]
name = "movie"
path = "examples/movie/src/main.rs"
EOF

(cd "$work" && cargo build --quiet --release)
"$work/target/release/golden" "$work/golden.svg" > /dev/null
python3 "$here/tools/compare_svg.py" "$repo/tests/test_master_output.svg" "$work/golden.svg"
