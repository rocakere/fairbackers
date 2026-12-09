#!/usr/bin/env bash
export PATH="$HOME/.cargo/bin:$HOME/.local/share/solana/install/active_release/bin:$PATH"
cd /mnt/d/fair/program || exit 1
cargo build-sbf --manifest-path programs/fair-core/Cargo.toml 2>&1 | tail -25
