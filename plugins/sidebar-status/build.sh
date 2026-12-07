#!/bin/sh
# Rebuilds sidebar_status.wasm, the module sidebar.json points at.
set -eu
cd "$(dirname "$0")"
# Panic messages can retain source paths even in a stripped release module.
cargo_dir=${CARGO_HOME:-"$HOME/.cargo"}
CARGO_ENCODED_RUSTFLAGS=$(printf '%s\037%s' "--remap-path-prefix=$cargo_dir=/cargo" "--remap-path-prefix=$PWD=/sidebar-status") \
    cargo build --locked --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/sidebar_status.wasm sidebar_status.wasm
