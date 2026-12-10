#!/bin/sh
# Rebuilds the current plugin without changing the files in the signed 0.1.1 catalog.
set -eu
cd "$(dirname "$0")"
# Panic messages can retain source paths even in a stripped release module.
cargo_dir=${CARGO_HOME:-"$HOME/.cargo"}
version=$(sed -n 's/^version = "\([^"]*\)"$/\1/p' Cargo.toml)
CARGO_ENCODED_RUSTFLAGS=$(printf '%s\037%s' "--remap-path-prefix=$cargo_dir=/cargo" "--remap-path-prefix=$PWD=/sidebar-status") \
    cargo build --locked --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/sidebar_status.wasm "versions/$version/sidebar_status.wasm"
