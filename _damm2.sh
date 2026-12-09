#!/usr/bin/env bash
R="$HOME/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/meteora-damm-rust-sdk-0.1.0/src/instructions"
for f in swap add_liquidity create_position permanent_lock_position claim_position_fee; do
  echo "########## $f"
  grep -n "DISCRIMINATOR" "$R/$f.rs" | head -3
  echo "--- account pushes:"
  grep -nE "AccountMeta::(new|new_readonly)\(\s*$|self\.[a-z_]+,$|(true|false)$" "$R/$f.rs" | head -80
done
