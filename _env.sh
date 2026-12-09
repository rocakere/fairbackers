#!/usr/bin/env bash
export PATH="$HOME/.cargo/bin:$HOME/.local/share/solana/install/active_release/bin:$HOME/.avm/bin:$PATH"
echo "cargo : $(cargo --version 2>&1)"
echo "rustc : $(rustc --version 2>&1)"
echo "anchor: $(anchor --version 2>&1)"
echo "solana: $(solana --version 2>&1)"
echo "sbf   : $(cargo build-sbf --version 2>&1 | head -3)"
