#!/usr/bin/env bash
set -euo pipefail
if [ "$#" != 2 ]; then
    echo "Usage: bash rerun.sh /path/to/94901546 /path/to/candidate" >&2
    exit 2
fi
head_dir="$(realpath "$1")"
branch_dir="$(realpath "$2")"
pack="$(cd "$(dirname "$0")" && pwd)"
temp="$(mktemp -d)"
trap 'rm -rf -- "$temp"' EXIT
cp "$pack"/{Cargo.toml,Cargo.lock,assemble.py,boilerplate.rs,workload.rs,generate.py,long_summary.py} "$temp/"
mkdir "$temp/src"
cp "$pack"/src/{tree,cache_routing}.rs "$temp/src/"
cd "$temp"
export CARGO_TARGET_DIR="${MATRIX_TARGET:-$temp/target}"
rustc --version
cargo --version
python3 --version
python3 generate.py
for variant in head branch; do
    checkout="$head_dir"
    if [ "$variant" = "branch" ]; then checkout="$branch_dir"; fi
    cmp "$checkout/src/tree.rs" src/tree.rs
    echo "$variant"
    (cd "$checkout" && sha256sum src/policies/{cache_aware,mod}.rs)
    python3 assemble.py "$checkout"
    cargo build --locked --release
    cp "$CARGO_TARGET_DIR/release/cache_harness" "$variant"
    pids=()
    for concurrent in 1 8; do
        for warm in forced dynamic; do
            (
                for address in http fixture; do
                    for group in distinct shared; do
                        for seed in 1 2; do
                            file="long-$variant-$concurrent-$warm-$address-$group-$seed.log"
                            "./$variant" "long-$seed.bin" "$concurrent" "$group" "$address" "$warm" > "$file"
                        done
                    done
                done
            ) &
            pids+=("$!")
        done
    done
    for pid in "${pids[@]}"; do wait "$pid"; done
done
python3 long_summary.py branch
cmp long-windows.csv "$pack/long-windows.csv"
cmp long-totals.csv "$pack/long-totals.csv"
sha256sum long-windows.csv long-totals.csv
echo "PASS. All 640 window rows and 128 cumulative rows match byte-for-byte."
