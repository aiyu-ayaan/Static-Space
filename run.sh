#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/cargo-target/static-space}"

profile="debug"
build_flags=()
if [[ "${1:-}" == "--release" ]]; then
    profile="release"
    build_flags+=(--release)
    shift
fi

cargo build --manifest-path "$ROOT/Cargo.toml" --workspace "${build_flags[@]}"

bin_dir="$CARGO_TARGET_DIR/$profile"
export PATH="$bin_dir:$PATH"

exec "$bin_dir/static-space" "$@"
