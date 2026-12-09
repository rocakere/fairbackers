#!/usr/bin/env bash
R="$HOME/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/meteora-damm-rust-sdk-0.1.0/src/instructions"
for f in create_position claim_position_fee; do
  echo "### $f args:"
  grep -n "InstructionArgs" -A 20 "$R/$f.rs" | head -30
done
echo "=========== DBC IDL candidates:"
ls -la /mnt/d/flpwe3/flp-curve-lab/node_modules/@meteora-ag/dynamic-bonding-curve-sdk/dist/ 2>/dev/null | head -20
find /mnt/d/flpwe3/flp-curve-lab/node_modules/@meteora-ag/dynamic-bonding-curve-sdk -maxdepth 3 -iname "*idl*" 2>/dev/null | head -10
