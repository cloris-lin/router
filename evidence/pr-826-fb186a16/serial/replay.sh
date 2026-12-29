#!/usr/bin/env bash
set -euo pipefail
head_dir=$(realpath "$1")
branch_dir=$(realpath "$2")
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
cp -r "$here"/../matrix/. "$tmp/"
cp "$here"/workload.rs "$tmp/"
cd "$tmp"
python3 generate.py
for variant in head branch; do
  src="$head_dir"
  if [ "$variant" = branch ]; then src="$branch_dir"; fi
  python3 assemble.py "$src"
  cargo build --release --locked
  for seed in 1 2; do
    for opening in distinct shared; do
      echo "$variant $seed $opening"
      "${CARGO_TARGET_DIR:-target}/release/cache_harness" long-$seed.bin 1 "$opening" fixture forced | sed -n '1,5p'
    done
  done
done
python3 "$here"/print_cases.py "$branch_dir"
cargo run --release --locked
