#!/usr/bin/env bash
export PATH="$HOME/.cargo/bin:$HOME/.local/share/solana/install/active_release/bin:$PATH"
cd /mnt/d/fair/program || exit 1
cargo check --manifest-path programs/fair-core/Cargo.toml 2>&1 | grep -E "^(error|warning: unused|thread)|^  -->|^[0-9]+ \|" | head -60
echo "---- exit: ${PIPESTATUS[0]}"
