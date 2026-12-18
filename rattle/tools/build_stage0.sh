#!/bin/bash
# Compiles one of the examples to an x86-64 Linux executable with Rattle's stage-0 compiler: AnTT running
# the reference front end and the verified bootstrap backend. This needs only a built AnTT, not the
# self-hosted `rattle` compiler, which takes hours and 32 GiB to bootstrap.
#
#     RATTLE=/path/to/anthropics/rattle/rattle tools/build_stage0.sh golden [OUTPUT]
#
# First build AnTT, from $RATTLE:
#
#     (cd ../antt && rustup target add x86_64-unknown-linux-musl)
#     bash -c 'source bootstrap/steps.sh && build_antt'
#
# Stage 0 proves nothing about the program (`--unproved`): no contract of the MIR is checked, and the
# reference front end checks no borrows. Its backend's proof is checked, and its output is a real Rattle
# executable. The library crates are compiled once per work folder, so later runs are faster.

set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
example=${1:?usage: build_stage0.sh EXAMPLE [OUTPUT]}
output=$(realpath -m "${2:-$here/build/$example}")
: "${RATTLE:?set RATTLE to the rattle/ folder of a checkout of anthropics/rattle}"
RATTLE=$(realpath "$RATTLE")

work=${WORK:-$here/build/stage0-$example}
mkdir -p "$work" "$(dirname "$output")"

cd "$RATTLE"
source bootstrap/steps.sh
command -v antt > /dev/null || { echo "error: build AnTT first (see the top of this file)" >&2; exit 2; }

# Each line is a crate's name, its root and the crates that it uses. The last one has main.
{
  for crate in $(crates library/std); do
    echo "$(name "$crate") $PWD/$(root "$crate")" $(for dependency in $(dependencies "$crate"); do name "$dependency"; done)
  done
  echo "linedream $here/linedream/src/lib.rt core std"
  echo "$example $here/examples/$example/src/main.rt core std linedream"
} > "$work.crates"

# Each job takes about 4 GiB.
fit=$(awk '/^MemAvailable/ { print ($2 < 4.3e6 ? 1 : int($2 / 4.3e6)) }' /proc/meminfo)
export JOBS=${JOBS:-$((fit < $(nproc) ? fit : $(nproc)))} WORK=$work
export ANTT_CACHE_DIR=${ANTT_CACHE_DIR:-$here/build/antt-cache}
reference/stage0/stage0.sh --unproved "$work.crates" "$output"
echo "built $output"
