#!/bin/sh
# Packs the release binaries into static-space-<version>-linux-x86_64.tar.gz and its checksum.
#   cargo build --release --locked --workspace && scripts/package-linux.sh <out-dir>
set -eu
cd "$(dirname "$0")/.."
out="${1:?usage: package-linux.sh <out-dir>}"
version="$(sed -n '/^\[workspace\.package\]/,/^version/s/^version = "\(.*\)"/\1/p' Cargo.toml)"
bin="${CARGO_TARGET_DIR:-target}/release"
name="static-space-$version-linux-x86_64"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/$name/icons" "$out"
cp "$bin/static-space" "$bin/static-spaced" "$bin/static-space-player" LICENSE README.md "$stage/$name/"
cp assets/brand/icons/static-space-*.png "$stage/$name/icons/"
cp assets/brand/app-icon.svg "$stage/$name/icons/static-space.svg"
tar -C "$stage" -czf "$out/$name.tar.gz" "$name"
(cd "$out" && sha256sum "$name.tar.gz" >"$name.tar.gz.sha256")
echo "$out/$name.tar.gz"
