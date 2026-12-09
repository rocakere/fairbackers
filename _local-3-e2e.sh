#!/usr/bin/env bash
export PATH="$HOME/.cargo/bin:$HOME/.local/share/solana/install/active_release/bin:$PATH"
cd /mnt/d/fair/program || exit 1
export RPC=http://127.0.0.1:8899
export PAYER_KEY=/mnt/d/flpwe3/flp-curve-lab/keys/admin.json
export FAIR_KEYS_DIR=$HOME/.fair-keys-v1-local
export DAMM_CONFIG=A8gMrEPJkacWkcb3DGwtJwTe16HktSEfvwtuDh2MCtck
export DBC_MOTHER_CONFIG=6dR9DxZBCVFcfhGtwJdQmZmnJfKTaR1XPqopMzvmU7j4
export CONFIRM=1
node scripts/local-mother-e2e.mjs 2>&1
node scripts/_probe-use.mjs 2>&1
