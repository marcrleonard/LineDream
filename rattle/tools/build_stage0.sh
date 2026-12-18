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

# stage0.sh goes on from where the last run in $work stopped. When the port's sources change, drop what
# depends on them (its crates' steps, the MIR batches from its first item on, and everything after the
# MIR), and keep the library's.
sources=$(cat "$work.crates" <(cd "$here" && find linedream "examples/$example" -name '*.rt' | sort | xargs cat) | sha256sum)
if [ -e "$work/Crate_linedream" ] && [ "$(cat "$work/sources.sha" 2> /dev/null)" != "$sources" ]; then
  echo "the port changed: dropping its steps from $work" >&2
  first=$(head -c 200 "$work/Crate_linedream" | sed -En '1s/^[^=]*= \[\]; count = ([0-9]+).*/\1/p')
  cuts=$(ls "$work" | sed -En 's/^Mir([0-9]+)$/\1/p' | sort -n)
  stale=$( (echo "$cuts" | awk -v first="$first" '$1 >= first'; echo "$cuts" | awk -v first="$first" '$1 < first' | tail -1) | sed 's/^/Mir/')
  stale+=" $(ls "$work" | grep -E "_(linedream|$example)$|^(Seen_($example|linedream)|Every|Ends|BuiltIn|Definers|Main|Whole|Survey.*|_.*|items|statics|seen|new|stubs|Uncompiled|uncompiled|skipped|calls|errors|made)$" | xargs)"
  for step in $stale; do
    rm -f "$work/$step" "$work/$step".{log,out,lines} "$work/src/$step.antt" "$work/src/Step$step.antt"
    sed -i "/^pub mod \(Step\)\?$step\$/d" "$work/src/Lib.antt"
  done
  rm -f "$work"/src/{Every,Whole}.antt
fi
echo "$sources" > "$work/sources.sha"

# Each job takes about 4 GiB.
fit=$(awk '/^MemAvailable/ { print ($2 < 4.3e6 ? 1 : int($2 / 4.3e6)) }' /proc/meminfo)
export JOBS=${JOBS:-$((fit < $(nproc) ? fit : $(nproc)))} WORK=$work
export ANTT_CACHE_DIR=${ANTT_CACHE_DIR:-$here/build/antt-cache}
reference/stage0/stage0.sh --unproved "$work.crates" "$output"
echo "built $output"
