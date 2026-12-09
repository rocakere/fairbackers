#!/usr/bin/env bash
export PATH="$HOME/.cargo/bin:$HOME/.local/share/solana/install/active_release/bin:$PATH"
cd /mnt/d/fair/program || exit 1
cargo build-sbf --manifest-path programs/fair-core/Cargo.toml --features local-fast-vest > /mnt/d/fair/program/_err.log 2>&1
echo "exit=$?"
grep -n "^error" -A 8 /mnt/d/fair/program/_err.log | head -60
