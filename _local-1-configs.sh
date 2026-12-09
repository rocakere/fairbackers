#!/usr/bin/env bash
export PATH="$HOME/.cargo/bin:$HOME/.local/share/solana/install/active_release/bin:$PATH"
cd /mnt/d/fair/program || exit 1
export RPC=http://127.0.0.1:8899
export PAYER_KEY=/mnt/d/flpwe3/flp-curve-lab/keys/admin.json
export FAIR_KEYS_DIR=$HOME/.fair-keys-v1-local
export CONFIRM=1
mkdir -p "$FAIR_KEYS_DIR"
node scripts/create-configs.mjs 2>&1 | tail -20
echo '--- result ---'
cat "$FAIR_KEYS_DIR/result-v1.json" 2>/dev/null
