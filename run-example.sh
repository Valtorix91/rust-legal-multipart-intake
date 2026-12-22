#!/usr/bin/env sh
set -eu
cargo test --offline
cargo run --offline
