#!/usr/bin/env bash
R=$(ls -d "$HOME"/.cargo/registry/src/*/meteora-damm-rust-sdk-0.1.0 2>/dev/null | head -1)
echo "root=$R"
ls "$R/src/instructions" 2>/dev/null
echo "===== swap.rs ====="
sed -n '1,120p' "$R/src/instructions/swap.rs" 2>/dev/null
