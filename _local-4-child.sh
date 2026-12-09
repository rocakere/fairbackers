#!/usr/bin/env bash
export PATH="$HOME/.cargo/bin:$HOME/.local/share/solana/install/active_release/bin:$PATH"
cd /mnt/d/fair/program || exit 1
export RPC=http://127.0.0.1:8899
export PAYER_KEY=/mnt/d/flpwe3/flp-curve-lab/keys/admin.json
export FAIR_KEYS_DIR=$HOME/.fair-keys-v1-local
export DAMM_CONFIG=A8gMrEPJkacWkcb3DGwtJwTe16HktSEfvwtuDh2MCtck
export DBC_CHILD_CONFIG=4zqFW9ABrV8M4QdgdpKXythdmZcXVLSeBio4Z8cDzWoL
node scripts/local-child-e2e.mjs
