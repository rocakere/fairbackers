#!/usr/bin/env bash
export PATH="$HOME/.local/share/solana/install/active_release/bin:$PATH"
set -e
KP=/mnt/d/fair/keys/program/fair-core-devnet.json
if [ -f "$KP" ]; then
  echo "exists"
else
  solana-keygen new --no-bip39-passphrase --silent -o "$KP" >/dev/null
fi
echo "pubkey: $(solana-keygen pubkey "$KP")"
